import { isCleanup, residualKind } from "./cleanup";
import { mark, t, tx } from "./i18n";
import { named } from "./naming";
import type { DehydrateReport, LabOptions, LabProfile, Operation, PlannedStep, StepState, StepUpdate } from "./types";

export type Page = "labs" | "overview" | "options" | "hydrate" | "dehydrate" | "desktop" | "agent" | "signals" | "webapp" | "identity" | "playbooks" | "connect" | "readiness" | "settings";

/** The pages that need the lab's options saved: what they show is the lab. */
const LAB_PAGES: Page[] = ["overview", "hydrate", "dehydrate", "desktop", "agent", "signals", "webapp", "identity", "playbooks"];

/** Groups planned steps by stage, keeping catalog order. */
export function groupByStage(steps: PlannedStep[]): { stage: string; steps: PlannedStep[] }[] {
  const groups: { stage: string; steps: PlannedStep[] }[] = [];
  for (const step of steps) {
    const last = groups[groups.length - 1];
    if (last && last.stage === step.info.stage) last.steps.push(step);
    else groups.push({ stage: step.info.stage, steps: [step] });
  }
  return groups;
}

export interface PlanSummary {
  done: number;
  needed: number;
  blocked: number;
  waiting: number;
  failed: number;
  monthlyUsd: number;
}

/** Counts for the plan header. Cost counts every step that is or will be in place. */
export function summarizePlan(steps: PlannedStep[], live: Record<string, StepState> = {}): PlanSummary {
  const summary: PlanSummary = { done: 0, needed: 0, blocked: 0, waiting: 0, failed: 0, monthlyUsd: 0 };
  for (const step of steps) {
    const state = live[step.info.id] ?? step.state;
    if (state === "waiting_for_user") summary.waiting += 1;
    else if (state === "failed") summary.failed += 1;
    else if (step.inspection.status === "done" || state === "done") summary.done += 1;
    else if (step.inspection.status === "blocked") summary.blocked += 1;
    else summary.needed += 1;
    if (step.inspection.status !== "blocked") summary.monthlyUsd += step.info.estMonthlyUsd;
  }
  return summary;
}

/** The pages a lab can reach, based on how far its setup has come. */
export function reachablePages(lab: LabProfile | null, signedIn: boolean): Set<Page> {
  const pages = new Set<Page>(["labs", "readiness", "settings"]);
  if (!lab) return pages;
  pages.add("connect");
  if (!signedIn || !lab.subscriptionId) return pages;
  pages.add("options");
  if (lab.options) for (const page of LAB_PAGES) pages.add(page);
  return pages;
}

/** Where opening a lab leads: what is still to set up first, else its Overview. */
export function landingPage(lab: LabProfile | undefined, signedIn: boolean): Page {
  if (!signedIn || !lab?.subscriptionId) return "connect";
  return lab.options ? "overview" : "options";
}

/** The page that shows an operation while it runs: Dehydrate for the cleanups and the leftover search, Hydrate for the rest. */
function operationPage(kind: Operation["kind"]): Page {
  return isCleanup(kind) || kind === "sweep" ? "dehydrate" : "hydrate";
}

/**
 * Where "open the running operation" leads: its page, on the lab it runs
 * for. The window may be on another lab meanwhile (Open lab stays open during
 * a run) or on none, and that lab's page shows nothing of the run. Without a
 * sign-in for the run's lab, its page asks for one.
 * An app update belongs to no lab: the window stays on its own lab, and
 * opens the page only where that lab can reach it.
 */
export function operationTarget(operation: Operation, labs: LabProfile[], reachable: Set<Page>): { labId: string | null; page: Page } | null {
  const page = operationPage(operation.kind);
  if (labs.some(lab => lab.labId === operation.labId)) return { labId: operation.labId, page };
  return reachable.has(page) ? { labId: null, page } : null;
}

/**
 * The saved labs as just read, with every lab that reads the same as before
 * kept as the object it was. The list is read again whenever the window comes
 * back to the front: a read that changed nothing then starts nothing over on
 * the pages that follow their lab (the licenses on Lab options, the
 * permission notices).
 */
export function keepUnchanged(previous: LabProfile[], next: LabProfile[]): LabProfile[] {
  const before = new Map(previous.map(lab => [lab.labId, lab]));
  const kept = next.map(lab => {
    const was = before.get(lab.labId);
    return was && JSON.stringify(was) === JSON.stringify(lab) ? was : lab;
  });
  return kept.length === previous.length && kept.every((lab, index) => lab === previous[index]) ? previous : kept;
}

/**
 * What Lab options shows after the lab's saved options changed while the
 * page was open (a save from the command line or another window, seen when
 * the window comes back to the front): the saved ones, unless something was
 * changed on the page since it last took them. Edits under way stay, and
 * Save then writes them as before.
 */
export function followSavedOptions(shown: LabOptions | null, taken: LabOptions | null, saved: LabOptions | null): LabOptions | null {
  if (!saved) return shown;
  return shown === null || JSON.stringify(shown) === JSON.stringify(taken) ? saved : shown;
}

/**
 * Lab options as the page holds them: what the form shows, and what it
 * would show had nothing been changed on it. That is the saved options the
 * page last took or, for a lab that has none, the defaults and the
 * recommended license, which the page fills in by itself. The two read the
 * same until you change something: options saved elsewhere are followed
 * for as long, and an edit of yours stays, in whichever order the
 * defaults, the tenant's licenses and a save made elsewhere arrive.
 */
export interface OptionsForm {
  /** Null until the defaults or the saved options are read. */
  shown: LabOptions | null;
  /** What the page took or chose by itself: what it shows while nothing was changed on it. */
  taken: LabOptions | null;
  /** The lab's saved options were taken: the defaults and the recommended license are for a lab that has none. */
  saved: boolean;
  /** The license the tenant's list recommends, once it is read. */
  recommended?: string;
}

/** Lab options as the page opens: the lab's saved options, or nothing yet for a lab that has none. */
export function optionsForm(saved: LabOptions | null): OptionsForm {
  return { shown: saved, taken: saved, saved: !!saved };
}

/**
 * The defaults of a lab with no saved options were read. They fill a page
 * that shows nothing yet, with the recommended license when the tenant's
 * list was read before them. They never replace options saved meanwhile,
 * nor what the page shows already.
 */
export function withDefaultOptions(form: OptionsForm, defaults: LabOptions): OptionsForm {
  if (form.saved || form.shown) return form;
  const filled = form.recommended && !defaults.licenseSkuId ? { ...defaults, licenseSkuId: form.recommended } : defaults;
  return { ...form, shown: filled, taken: filled };
}

/**
 * The tenant's list of licenses recommends one. Only a lab with no saved
 * options gets it, and only once: saved options keep their choice, Don't
 * assign licenses included, and so does a choice you made after it. It is
 * the page's choice, not an edit of yours, so it goes into both.
 */
export function withRecommendedLicense(form: OptionsForm, skuId: string): OptionsForm {
  if (form.saved || form.recommended) return form;
  const fill = (options: LabOptions | null) => options && !options.licenseSkuId ? { ...options, licenseSkuId: skuId } : options;
  return { ...form, recommended: skuId, shown: fill(form.shown), taken: fill(form.taken) };
}

/** The lab's saved options as the window just read them: followed unless something was changed on the page (followSavedOptions). */
export function withSavedOptions(form: OptionsForm, saved: LabOptions | null): OptionsForm {
  // Nothing saved yet, or the very ones the page took already.
  if (!saved || saved === form.taken) return form;
  return { ...form, shown: followSavedOptions(form.shown, form.taken, saved), taken: saved, saved: true };
}

/** The permission notices of one lab, as the window shows them. */
export interface LabGaps { labId: string; gaps: string[] }

/** After a read of a lab's permission notices failed: it says nothing, so what was showing for that lab stays. */
export function gapsUnread(shown: LabGaps, labId: string): LabGaps {
  return shown.labId === labId ? shown : { labId, gaps: [] };
}

/** A time as the engine keeps it, such as 1900. */
const SHUTDOWN_TIME = /^([01]\d|2[0-3])[0-5]\d$/;

/** The options with the VM on or off. The shutdown time cannot be changed while
 *  it is off, so one left empty goes back to the default instead of blocking Save. */
export function withVm(options: LabOptions, includeVm: boolean): LabOptions {
  return { ...options, includeVm, shutdownTime: SHUTDOWN_TIME.test(options.shutdownTime) ? options.shutdownTime : "1900" };
}

/** Client-side mirror of the backend checks, so the form can explain problems before saving. */
export function optionProblems(options: LabOptions): string[] {
  const problems: string[] = [];
  if (!/^[a-z0-9]+$/.test(options.region)) problems.push(t("Region must be an Azure region name such as eastus2."));
  if (!/^Standard_[A-Za-z0-9_]+$/.test(options.vmSize)) problems.push(t("VM size must look like Standard_D4s_v5."));
  if (!SHUTDOWN_TIME.test(options.shutdownTime)) problems.push(t("Choose a time for the daily shutdown."));
  if (options.includeVm && !options.timeZone.trim()) problems.push(t("Choose a time zone for the shutdown schedule."));
  if (!(options.budgetUsd >= 10 && options.budgetUsd <= 5000)) problems.push(t("Budget must be between US$10 and US$5,000 a month."));
  if (!options.personas.length) problems.push(t("Pick at least one persona."));
  problems.push(...juiceProblems(options));
  problems.push(...juiceWafProblems(options));
  problems.push(...targetsProblems(options));
  if (options.easm && !(options.juiceShop && (options.juiceDomain ?? "").trim() && (options.juiceHost ?? "").trim())) problems.push(t("Defender EASM starts from the lab's own host names, so it needs Juice Shop with your domain: turn Juice Shop on with your domain and host name, or turn Defender EASM off."));
  return problems;
}

const DNS_LABEL = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/;

/** The Juice Shop fields, by the same rules as the engine (engine/juice.rs check_options). */
export function juiceProblems(options: LabOptions): string[] {
  const domain = (options.juiceDomain ?? "").trim().replace(/\.$/, "");
  const host = (options.juiceHost ?? "").trim();
  const token = (options.juiceToken ?? "").trim();
  const problems: string[] = [];
  if (domain && /:\/\/|[/:]/.test(domain)) problems.push(t("Enter the domain alone, such as contoso.com, without https:// or a path."));
  else if (domain && (domain.length > 253 || domain.split(".").length < 2 || !domain.split(".").every(label => DNS_LABEL.test(label)))) problems.push(t("Enter a domain such as contoso.com: lowercase letters, digits and hyphens, with a dot."));
  if (host && !DNS_LABEL.test(host)) problems.push(t("Enter one host name label, such as juice: lowercase letters, digits and hyphens, no dots."));
  if (!domain !== !host) problems.push(t("Enter both the domain and the host name for Juice Shop, or leave both empty."));
  if (token.length > 255 || !/^[!#-~]*$/.test(token)) problems.push(t("Paste Perception's token as it is shown: at most 255 characters, no spaces or quotes."));
  return problems;
}

/** The Juice Shop behind WAF fields, by the same rules as the engine (engine/juice_waf.rs check_options). */
export function juiceWafProblems(options: LabOptions): string[] {
  const host = (options.juiceWafHost ?? "").trim();
  const token = (options.juiceWafToken ?? "").trim();
  const tier = (options.juiceWafTier ?? "").trim().toLowerCase();
  const problems: string[] = [];
  if (host && !DNS_LABEL.test(host)) problems.push(t("Enter one host name label for Juice Shop behind WAF, such as juice-waf: lowercase letters, digits and hyphens, no dots."));
  if (!["", "standard", "premium"].includes(tier)) problems.push(t("Front Door's tier must be standard or premium."));
  if (token.length > 255 || !/^[!#-~]*$/.test(token)) problems.push(t("Paste Perception's token as it is shown: at most 255 characters, no spaces or quotes."));
  if (options.juiceWaf) {
    if (!options.juiceShop) problems.push(t("Juice Shop behind Azure WAF needs Juice Shop: turn Juice Shop on too, or turn Juice Shop behind Azure WAF off."));
    else if (!(options.juiceDomain ?? "").trim()) problems.push(t("Juice Shop behind Azure WAF needs your domain: enter the domain and host name for Juice Shop."));
    else if (juiceWafLabel(options) === (options.juiceHost ?? "").trim().toLowerCase()) problems.push(t("Choose a host name for Juice Shop behind WAF other than Juice Shop's own, such as juice-waf."));
  }
  return problems;
}

/** The lab's public IPv4 address rule (engine/targets.rs public_address). */
function publicAddress(value: string): boolean {
  const parts = value.split(".");
  if (parts.length !== 4 || !parts.every(part => /^(0|[1-9]\d{0,2})$/.test(part) && Number(part) <= 255)) return false;
  const [a, b, c] = parts.map(Number);
  const own = a === 0 || a === 10 || a === 127 || a >= 224 || (a === 100 && b >= 64 && b < 128) || (a === 169 && b === 254) || (a === 172 && b >= 16 && b < 32) || (a === 192 && b === 168);
  const examples = (a === 192 && b === 0 && c === 2) || (a === 198 && b === 51 && c === 100) || (a === 203 && b === 0 && c === 113);
  return !own && !examples && value !== "168.63.129.16";
}

/** The DVWA and WebGoat fields, by the same rules as the engine (engine/targets.rs check_options). */
export function targetsProblems(options: LabOptions): string[] {
  const problems: string[] = [];
  if ([options.dvwaToken, options.webgoatToken].some(token => (token ?? "").trim().length > 255 || !/^[!#-~]*$/.test((token ?? "").trim()))) problems.push(t("Paste Perception's token as it is shown: at most 255 characters, no spaces or quotes."));
  const callback = (options.targetsCallback ?? "").trim();
  if (callback && !publicAddress(callback)) problems.push(t("Enter one public IPv4 address for the pen test tool, such as the one your tool's server has on the internet, or leave it empty."));
  if (!options.dvwa && !options.webgoat) return problems;
  if (!options.juiceShop || !juiceHostName(options)) return [...problems, t("DVWA and WebGoat get their host names under Juice Shop's domain: turn Juice Shop on with your domain and host name, or turn both off.")];
  const label = targetsLabel(options);
  if (!DNS_LABEL.test(label)) problems.push(t("Enter one name for the vulnerable web apps, such as lab: lowercase letters, digits and hyphens, no dots."));
  else if (label === (options.juiceHost ?? "").trim().toLowerCase() || (options.juiceWaf && label === juiceWafLabel(options))) problems.push(t("The name {label} is already a Juice Shop's host name. Choose another one for the vulnerable web apps, such as lab.", { label }));
  else if (`webgoat.${targetsZone(options)}`.length > 64) problems.push(t("The host names of the vulnerable web apps would be longer than the 64 characters a certificate allows. Choose a shorter name."));
  return problems;
}

/** The name DVWA's and WebGoat's host names are under, "lab" when none is entered (engine/targets.rs label). */
export function targetsLabel(options: LabOptions | null | undefined): string {
  return (options?.targetsLabel ?? "").trim().toLowerCase() || "lab";
}

/** Their DNS zone, such as lab.contoso.com, once the domain is set. */
export function targetsZone(options: LabOptions | null | undefined): string {
  const domain = (options?.juiceDomain ?? "").trim().replace(/\.$/, "").toLowerCase();
  return domain ? `${targetsLabel(options)}.${domain}` : "";
}

/** The WAF host name label: the one entered, or Juice Shop's own with -waf (engine/juice_waf.rs label). */
export function juiceWafLabel(options: LabOptions | null | undefined): string {
  const own = (options?.juiceWafHost ?? "").trim().toLowerCase();
  if (own) return own;
  const juice = (options?.juiceHost ?? "").trim().toLowerCase();
  return juice ? `${juice}-waf` : "juice-waf";
}

/** The full WAF host name Perception tests, such as juice-waf.contoso.com, once the domain is set. */
export function juiceWafHostName(options: LabOptions | null | undefined): string {
  const domain = (options?.juiceDomain ?? "").trim().replace(/\.$/, "");
  return domain ? `${juiceWafLabel(options)}.${domain}`.toLowerCase() : "";
}

/** Front Door's base fee and the second Juice Shop, a month (engine/juice_waf.rs). */
export const FRONT_DOOR_MONTHLY_USD = { standard: 35, premium: 330 } as const;

/** What the options cost a month (the same numbers as the engine: juice.rs, scenarios.rs, identity.rs, mcp.rs, easm.rs, targets.rs MONTHLY_USD, session_host.rs). */
export const JUICE_MONTHLY_USD = 12;
export const SCENARIO_MONTHLY_USD = 39;
export const IDENTITY_MONTHLY_USD = 288;
export const MCP_MONTHLY_USD = 6;
export const EASM_MONTHLY_USD = 2;
export const VM_MONTHLY_USD = 60;
/** DVWA and WebGoat: their isolated network, and each app (engine/targets.rs). */
export const TARGETS_NETWORK_MONTHLY_USD = 31;
export const TARGET_MONTHLY_USD = 12;
/** The workspace, Sentinel, the Entra logs and the model, which every lab has. */
export const BASE_MONTHLY_USD = 23;

/** The lab's Azure cost a month with these options, before licenses, Perception runs and subscription-wide Defender plans. */
export function monthlyEstimate(options: LabOptions): number {
  const frontDoor = options.juiceWafTier === "premium" ? FRONT_DOOR_MONTHLY_USD.premium : FRONT_DOOR_MONTHLY_USD.standard;
  return BASE_MONTHLY_USD
    + (options.includeVm ? VM_MONTHLY_USD : 0)
    + (options.mcpGateway ? MCP_MONTHLY_USD : 0)
    + (options.juiceShop ? JUICE_MONTHLY_USD : 0)
    + (options.juiceShop && options.juiceWaf ? frontDoor + JUICE_MONTHLY_USD : 0)
    + (options.juiceShop && (options.dvwa || options.webgoat) ? TARGETS_NETWORK_MONTHLY_USD + (options.dvwa ? TARGET_MONTHLY_USD : 0) + (options.webgoat ? TARGET_MONTHLY_USD : 0) : 0)
    + (options.juiceShop && options.easm ? EASM_MONTHLY_USD : 0)
    + (options.perceptionScenarios ? SCENARIO_MONTHLY_USD : 0)
    + (options.identity ? IDENTITY_MONTHLY_USD : 0);
}

/** An option that starts from your domain is on, but the domain is not filled in yet. */
export function needsDomain(options: LabOptions): boolean {
  return !!options.juiceShop && !!(options.juiceWaf || options.easm || options.dvwa || options.webgoat) && !juiceHostName(options);
}

/** The options for someone with no domain: Juice Shop at its Azure address, without what needs one. */
export function withoutDomainOptions(options: LabOptions): LabOptions {
  return { ...options, juiceDomain: "", juiceHost: "", juiceWaf: false, dvwa: false, webgoat: false, easm: false };
}

/** The full host name Perception tests, such as juice.contoso.com, when both fields are set. */
export function juiceHostName(options: LabOptions | null | undefined): string {
  const domain = (options?.juiceDomain ?? "").trim().replace(/\.$/, "");
  const host = (options?.juiceHost ?? "").trim();
  return domain && host ? `${host}.${domain}`.toLowerCase() : "";
}

/** Human label for a tenant in lists. */
export function labLabel(lab: LabProfile): string {
  return lab.tenantName || lab.defaultDomain || lab.tenant;
}

/** A portal guide's line in the window's language, with this lab's names in its placeholders. */
export function fillGuide(text: string, lab: { labId: string; defaultDomain: string }): string {
  return fillValue(tx(text), lab);
}

/** A value to type or paste: the lab's names filled in, the words left as they are. */
export function fillValue(text: string, lab: { labId: string; defaultDomain: string }): string {
  return text
    .replaceAll("{lab}", lab.labId)
    .replaceAll("{title}", named(lab.labId, "ME7 Lab"))
    .replaceAll("{slug}", named(lab.labId, "me7lab"))
    .replaceAll("{group}", named(lab.labId, `LAB-ME7-${lab.labId}`))
    .replaceAll("{workspace}", named(lab.labId, `law-me7lab-${lab.labId}`))
    .replaceAll("{domain}", lab.defaultDomain)
    .replaceAll("{you}", t("your admin account"));
}

/** Where a step stands right now, from the plan and the live updates. */
export type StepStatus = "done" | "running" | "waiting" | "failed" | "blocked" | "todo";

export function stepStatus(step: PlannedStep, live: Record<string, StepState> = {}): StepStatus {
  const state = live[step.info.id] ?? step.state;
  if (state === "running") return "running";
  if (state === "failed") return "failed";
  if (state === "waiting_for_user") return "waiting";
  if (state === "done" || step.inspection.status === "done") return "done";
  // The question about the tenant is asked when you choose Hydrate: nothing is in the way of that.
  if (step.inspection.status === "blocked") return step.inspection.reason.startsWith(TENANT_ASK) ? "todo" : "blocked";
  return "todo";
}

/** Typical minutes a step takes, for "usually …" and the time left. */
const TYPICAL_MINUTES: Record<string, [number, number]> = {
  "session-host": [10, 15],
  "intune-enrollment": [5, 20],
  sentinel: [1, 2],
  "log-analytics": [1, 2],
  "resource-group": [0, 2],
};

/**
 * A step Lab options turned off while what an earlier run built for it is
 * still in the lab: it counts as done (a run does nothing there), but its
 * evidence says what stays, what it costs and how to remove it.
 */
export function isLeftBehind(step: PlannedStep): boolean {
  if (step.inspection.status !== "done") return false;
  return step.leftBehind ?? (step.inspection.evidence.startsWith("Not chosen") && step.inspection.evidence.includes("earlier run"));
}

/** The plan's steps that are off in Lab options and still in the lab, unless a run is working on them now. */
export function leftBehind(plan: PlannedStep[], live: Record<string, StepState> = {}): PlannedStep[] {
  return plan.filter(step => isLeftBehind(step) && stepStatus(step, live) === "done");
}

export function typicalMinutes(stepId: string): [number, number] {
  return TYPICAL_MINUTES[stepId] ?? [0, 1];
}

/** A step the run is working on, and since when. */
export interface RunningStep { id: string; since: number }

/**
 * The steps a run is working on, oldest first, after one more update. While a
 * step that waits on Microsoft is under way, the run looks back and builds
 * the steps that became ready, so two can be under way at once. The pill and
 * the banner name the newest, which is the one the Hydrate page names (a step
 * built while looking back comes before the waiting one in the plan). When it
 * ends they go back to the one before it, with the time that one has taken.
 */
export function stepsUnderWay(running: RunningStep[], update: { stepId: string; state: StepState }, now: number): RunningStep[] {
  const known = running.some(step => step.id === update.stepId);
  if (update.state === "running") return known ? running : [...running, { id: update.stepId, since: now }];
  // No longer under way: it ended, or went to Your turn.
  return known ? running.filter(step => step.id !== update.stepId) : running;
}

/** The one thing the Hydrate page tells the user, and the one button it offers. */
export type RunKind = "reading" | "error" | "ready" | "blocked" | "running" | "microsoft" | "portal" | "cleanup" | "turn" | "failed" | "done";

export interface RunStatus {
  kind: RunKind;
  /** Blocked: other steps can still be built, so the run may go on. */
  canContinue?: boolean;
  /** The step this is about (running, waiting for you, failed). */
  step: PlannedStep | null;
  done: number;
  total: number;
  /** Minutes the remaining steps usually take: [low, high]. */
  remaining: [number, number];
}

/** The first step: reads your admin role and Azure subscription, and stops Hydrate while it is blocked. */
/** How the engine's message for a lab whose sign-in app is gone begins (auth::app_missing_message); the client ID is its first value. */
const APP_MISSING = /The sign-in app this computer uses for the lab \(client ID ([^)\s]+)\) is no longer in tenant /;
/** The end of that message's last sentence. */
const APP_MISSING_END = "and then signs you in.";

/**
 * The engine says the lab's sign-in app is no longer in the tenant: the
 * message as the engine wrote it (without anything a step put around it)
 * and the client ID it names. Null for any other error.
 */
export function appMissing(value: unknown): { clientId: string; message: string } | null {
  const text = value instanceof Error ? value.message : typeof value === "string" ? value : "";
  const found = APP_MISSING.exec(text);
  if (!found) return null;
  const rest = text.slice(found.index);
  const end = rest.indexOf(APP_MISSING_END);
  return { clientId: found[1].toLowerCase(), message: end < 0 ? rest : rest.slice(0, end + APP_MISSING_END.length) };
}

export const PREFLIGHT_STEP = "preflight";

/** How the pre-flight's own stop begins (engine::preflight::STOP); a read that timed out is not one. */
export const PREFLIGHT_STOP = "Hydrate does not go on until this is fixed";

/** The pre-flight found what only you can fix: nothing else may be built until it is. */
export function isPreflightStop(step: PlannedStep): boolean {
  return step.info.id === PREFLIGHT_STEP && step.inspection.status === "blocked" && step.inspection.reason.startsWith(PREFLIGHT_STOP);
}

/** How the pre-flight's question about the tenant begins (engine::preflight::ASK). */
export const TENANT_ASK = "Hydrate asks you before it goes on in this tenant;";

export interface TenantQuestion {
  /** The tenant's default domain: the answer is kept under it. */
  domain: string;
  /** What the app saw, one engine sentence each. */
  signs: string[];
}

/**
 * What to ask before a lab's first Hydrate in a tenant that looks like a
 * production one (engine::preflight writes the sentences); null when there is
 * nothing to ask.
 */
export function tenantQuestion(plan: PlannedStep[] | null): TenantQuestion | null {
  const inspection = plan?.find(step => step.info.id === PREFLIGHT_STEP)?.inspection;
  if (inspection?.status !== "blocked" || !inspection.reason.startsWith(TENANT_ASK)) return null;
  const domain = /To go on in (\S+), choose Hydrate lab/.exec(inspection.reason)?.[1];
  if (!domain) return null;
  const between = /This may be a production tenant\. (.*?) Hydrate adds lab users,/s.exec(inspection.reason)?.[1] ?? "";
  return { domain, signs: between.split(/(?<=\.) (?=Its? )/).filter(Boolean) };
}

/** A block that only waits for an earlier step; the run itself clears it. */
export function isDependencyBlock(step: PlannedStep): boolean {
  return step.inspection.status === "blocked" && step.inspection.reason.startsWith("Waits for");
}

export const INTERRUPTED_MESSAGE = mark("Interrupted when the app closed. Choose Continue hydrating: it checks what already exists first.");

/** A run leaves a step blocked by a missing role or license to do, with this before the reason. */
export const BLOCKED_PREFIX = "Blocked: ";

/** The reason a run left this step blocked, or null. */
export function blockedReason(update: { state: StepState; message: string }): string | null {
  return update.state === "pending" && update.message.startsWith(BLOCKED_PREFIX) ? update.message.slice(BLOCKED_PREFIX.length) : null;
}

/** A step message as the window shows it: a blocked step's reason without the prefix. */
export function shownMessage(message: string): string {
  return message.startsWith(BLOCKED_PREFIX) ? message.slice(BLOCKED_PREFIX.length) : message;
}

/**
 * With no operation running, a step the journal still calls running was cut off (the app
 * closed mid-run). Show it as failed so the user can try again instead of a spinner forever.
 */
export function settleInterrupted(plan: PlannedStep[], live: Record<string, StepState>): { plan: PlannedStep[]; live: Record<string, StepState> } {
  const settledLive: Record<string, StepState> = Object.fromEntries(Object.entries(live).map(([id, state]) => [id, state === "running" ? "failed" : state]));
  const settledPlan = plan.map(step => (live[step.info.id] ?? step.state) === "running" ? { ...step, state: "failed" as const, message: INTERRUPTED_MESSAGE } : step);
  return { plan: settledPlan, live: settledLive };
}

export function runStatus(plan: PlannedStep[] | null, live: Record<string, StepState>, operation: Operation | null, planError: string | null = null): RunStatus {
  const empty = { step: null, done: 0, total: 0, remaining: [0, 0] as [number, number] };
  // Dehydrate, Save cost and the leftover search are not about a hydrate step.
  if (operation && (isCleanup(operation.kind) || operation.kind === "sweep")) return { ...empty, kind: "cleanup" };
  if (!plan) return { ...empty, kind: operation ? "running" : planError ? "error" : "reading" };
  if (!operation) ({ plan, live } = settleInterrupted(plan, live));
  const statuses = plan.map(step => ({ step, status: stepStatus(step, live) }));
  const done = statuses.filter(item => item.status === "done").length;
  const left = statuses.filter(item => item.status !== "done");
  const remaining = left.reduce<[number, number]>((sum, item) => {
    const [low, high] = typicalMinutes(item.step.info.id);
    return [sum[0] + low, sum[1] + high];
  }, [0, 0]);
  const base = { done, total: plan.length, remaining };
  const find = (status: StepStatus) => statuses.find(item => item.status === status)?.step ?? null;
  if (operation && operation.kind === "portal") {
    // "Do it for me" first waits for the user to sign in to the app's Defender window.
    return { ...base, kind: "portal", step: find("running") ?? find("waiting") ?? left[0]?.step ?? null };
  }
  if (operation) {
    // The first step that is not done is the one being worked on.
    const step = find("running") ?? left[0]?.step ?? null;
    return { ...base, kind: step && step.info.mode === "wait" ? "microsoft" : "running", step };
  }
  // The pre-flight found something only you can fix: Hydrate does not start
  // until it is fixed, whatever an earlier run left.
  const preflight = statuses.find(item => item.status === "blocked" && isPreflightStop(item.step));
  if (preflight) return { ...base, kind: "blocked", step: preflight.step, canContinue: false };
  // A run goes on past steps that need you and stops at the first failure, so the first
  // failed step in order is where it stopped; otherwise the first step that needs you.
  const stop = statuses.find(item => item.status === "failed") ?? statuses.find(item => item.status === "waiting");
  // A step the run can build now (all it needs is done), while another waits for you.
  const doneIds = new Set(statuses.filter(item => item.status === "done").map(item => item.step.info.id));
  const inPlan = new Set(plan.map(step => step.info.id));
  const buildable = statuses.some(item => item.status === "todo" && item.step.info.dependsOn.every(dep => doneIds.has(dep) || !inPlan.has(dep)));
  if (stop) return { ...base, kind: stop.status === "failed" ? "failed" : "turn", step: stop.step, canContinue: buildable };
  if (left.length === 0) return { ...base, kind: "done", step: null };
  // A step blocked for its own reason (a role, a license, a read error) needs the user first;
  // one that only waits for an earlier step is cleared by the run itself.
  const ownBlock = statuses.find(item => item.status === "blocked" && !isDependencyBlock(item.step));
  const todo = statuses.find(item => item.status === "todo");
  // The run builds what it can and leaves the blocked step (and what needs it) for later.
  // A tenant that already holds another computer's lab: building the rest
  // would make a second lab that bills too, so the way on is Sign in again.
  const otherLab = statuses.some(item => item.step.inspection.status === "blocked" && /which another computer made in this tenant/.test(item.step.inspection.reason));
  if (ownBlock) return { ...base, kind: "blocked", step: ownBlock.step, canContinue: !!todo && !otherLab };
  // Only blocked steps left: say what blocks them instead of offering to continue.
  if (!todo) return { ...base, kind: "blocked", step: find("blocked") };
  return { ...base, kind: "ready", step: todo.step };
}

/** The deck headline. Never ends in an empty step title. */
export function runHeadline(run: RunStatus, operationLabel: string | null = null, liveMessage = ""): string {
  const title = tx(run.step?.info.title ?? "");
  const about = (prefix: string) => title ? t("{state}: {step}", { state: prefix, step: title }) : prefix;
  switch (run.kind) {
    case "reading": return t("Reading your tenant");
    case "error": return t("Could not read the tenant");
    case "ready": return run.done === 0 ? t("Ready to build your lab") : t("Ready to continue");
    case "blocked": return about(t("Blocked"));
    // After sign-in the step reports what it is doing; until then the user has to sign in.
    case "portal": return liveMessage ? about(t("Working in Defender")) : t("Sign in to the Defender window the app opened");
    case "cleanup": return operationLabel ? tx(operationLabel) : t("Cleaning up");
    case "running": return title || (operationLabel ? tx(operationLabel) : t("Working"));
    case "microsoft": return about(t("Waiting on Microsoft"));
    case "turn": return about(t("Your turn"));
    // A run goes on past a failed step (to the steps that do not need it); only a closed app stops it there.
    case "failed": return !title ? t("A step failed") : run.step?.message === INTERRUPTED_MESSAGE ? t("Stopped at: {step}", { step: title }) : t("Failed: {step}", { step: title });
    case "done": return t("Your lab is ready");
  }
}

/** Recurring monthly cost of the steps a hydrate run would still build. */
/** The plan's message for a step that was built and no longer matches Lab options or the tenant. */
export const CHANGED_PREFIX = "Changed since it was built";

/** Whether the step's plan has a "Cost: about US$… a month" line, which the engine adds only where a run builds something that bills. */
function statesCost(step: PlannedStep): boolean {
  return step.inspection.status === "needed" && step.inspection.changes.some(change => change.startsWith("Cost: about US$"));
}

export function remainingCost(plan: PlannedStep[], live: Record<string, StepState> = {}): { steps: { title: string; usd: number }[]; total: number } {
  const steps = plan
    // A blocked step counts too, and one that waits for it: the run looks again,
    // and builds both when what was in the way is gone.
    // A step built before and only changed since (a new shutdown time, say) already bills: it adds nothing.
    // Unless its plan states a price: the change builds something billable (Front Door made again as Premium, say).
    .filter(step => step.info.estMonthlyUsd > 0 && stepStatus(step, live) !== "done" && (!(step.message ?? "").startsWith(CHANGED_PREFIX) || statesCost(step)))
    .map(step => ({ title: step.info.title, usd: step.info.estMonthlyUsd }));
  return { steps, total: steps.reduce((sum, step) => sum + step.usd, 0) };
}

export function minutesText([low, high]: [number, number]): string {
  if (high <= 1) return t("about a minute");
  if (low === high || low === 0) return t("up to {high} minutes", { high });
  return t("{low}–{high} minutes", { low, high });
}

export function clock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/**
 * Whether the operation is a Hydrate, which looks back at the steps left to
 * you. A scenario action (Send the signals again, Reset the scenario) takes
 * the same kind under a label of its own, builds its one step and ends: no
 * run looks at a step that waits for you then. The engine's label is in
 * English; one that runs elsewhere has more after the lab's id. A run of
 * chosen steps from the command line (hydrate --only, retry --step) carries
 * a Hydrate's label and is taken for one.
 */
export function runLooksBack(operation: Operation | null): boolean {
  return operation?.kind === "hydrate" && operation.label.startsWith("Hydrating lab ");
}

/**
 * The note under a portal step's clicks: who checks the step, and what
 * builds the steps that wait for it. While a Hydrate of this lab is going
 * only the run looks (the page's own 20-second check waits for the run to
 * end): between two of its steps. Inside a step it looks only in some of
 * those that wait on Microsoft, and in none it builds after a step you
 * finished, so the note promises the look between steps and says a long
 * step can delay it. The run builds what waited itself, so the note names
 * neither the 20 seconds nor Continue hydrating, which is off then.
 * While anything else holds the lab (`held`: a scenario action, a cleanup,
 * Do it for me, another lab's operation) no Hydrate looks at the step and
 * the page's own check waits until that has ended: the note says so, and
 * that the 20 seconds start then if the step still waits for you (a
 * Dehydrate that ends clean puts every step back to To do, and the page
 * checks only steps that wait). It does not say that nothing checks the
 * step: Do it for me checks the one it works on.
 * The text is the English one: show it with t().
 */
export function checkNote(step: { selfAttested: boolean; appBuilt: boolean }, hydrating: boolean, held = false): string {
  if (step.selfAttested) return mark("Microsoft offers no way for the app to check this one, so choose \"I've done it\" when you finish.");
  if (hydrating) return mark("The run looks at this step between its steps, so a long step can delay that; it marks it done once it sees the change and then builds the steps that wait for it.");
  if (held) return step.appBuilt
    ? mark("While another operation is running, the app does not check this step every 20 seconds. Once that has ended, if this step still waits for you, the app checks every 20 seconds and marks it done once it sees the change; Continue hydrating then builds the rest.")
    : mark("While another operation is running, the app does not check this step every 20 seconds. Once that has ended, if this step still waits for you, the app checks every 20 seconds and marks it done once it sees the change; Continue hydrating then builds the steps that wait for it.");
  return step.appBuilt
    ? mark("The app checks every 20 seconds and marks this step done once it sees the change; Continue hydrating then builds the rest.")
    : mark("The app checks every 20 seconds and marks this step done once it sees the change; Continue hydrating then builds the steps that wait for it.");
}

/** What a command returned: its value, or the error it was rejected with. */
export type CommandResult = { ok: true; value: unknown } | { ok: false; error: string };
/** Runs a command that works in the lab, followed by the window until it ends (App.tsx). */
export type RunOperation = (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
export type EndTone = "done" | "turn" | "warning" | "error";
export interface EndNotice { tone: EndTone; text: string; items: string[] }

function isReport(value: unknown): value is DehydrateReport {
  return !!value && typeof value === "object" && Array.isArray((value as DehydrateReport).residuals);
}

/**
 * How an operation ended: from a failed step, then from the command's own result, then from the steps.
 * The engine's words (the label, step names, messages) are shown in the window's language.
 */
export function operationOutcome(english: string, steps: StepUpdate[], result: CommandResult | null, englishName: (stepId: string) => string = id => id, own = true): EndNotice {
  const label = tx(english);
  const name = (stepId: string) => tx(englishName(stepId));
  // The user's own Stop is not a failure.
  if (result && !result.ok && /^Stopped at your request/.test(result.error)) {
    const next = /Continue hydrating/.test(result.error) ? t("Continue hydrating picks up from there.") : t("Nothing in the tenant was changed.");
    return { tone: "turn", text: t("{operation} stopped, as you asked.", { operation: label }) + " " + next, items: [] };
  }
  // Another computer ran the lab while this one slept: its own words say what to do.
  if (result && !result.ok && /^Stopped because another computer ran this lab/.test(result.error)) {
    const why = result.error.replace(/^Stopped because another computer ran this lab[^:]*: /, "");
    return { tone: "turn", text: t("{operation} stopped.", { operation: label }) + " " + tx(why), items: [] };
  }
  // The run went on past failed steps, unless the network or the sign-in was lost.
  const failures = steps.filter(item => item.state === "failed");
  if (failures.length > 0) {
    const lost = !!result && !result.ok && /^The network or your sign-in was lost/.test(result.error);
    if (lost && result && !result.ok) return { tone: "error", text: t("{operation} stopped: {error}", { operation: label, error: tx(result.error) }), items: [] };
    if (failures.length === 1) return { tone: "error", text: t("{operation} finished, but {step} failed: {error}", { operation: label, step: name(failures[0].stepId), error: tx(failures[0].message) }), items: [] };
    return { tone: "error", text: t("{operation} finished, but {count} steps failed. The steps that do not need them were built:", { operation: label, count: failures.length }), items: failures.map(item => `${name(item.stepId)}: ${tx(item.message)}`) };
  }
  // A portal action ran, but the step still waits for you: your turn, not a failure.
  if (result && !result.ok && result.error.startsWith("Not confirmed yet: ")) return { tone: "turn", text: t("{operation}: not confirmed yet.", { operation: label }) + " " + tx(result.error.slice("Not confirmed yet: ".length)), items: [] };
  if (result && !result.ok) return { tone: "error", text: t("{operation} stopped: {error}", { operation: label, error: tx(result.error) }), items: [] };
  if (result && isReport(result.value) && result.value.residuals.length > 0) {
    const residuals = result.value.residuals;
    // What you chose to keep, notes and portal-only reminders are not left
    // behind by mistake: the verdict below the banner calls them fine too.
    const open = residuals.filter(residual => !["kept", "kept-billing", "note", "portal", "left-on"].includes(residualKind(residual)));
    const line = (residual: { label: string; reason: string }) => residual.reason ? `${tx(residual.label)}: ${tx(residual.reason)}` : tx(residual.label);
    if (open.length > 0) {
      return { tone: "warning", text: open.length === 1 ? t("{operation} finished, but 1 item was left in place:", { operation: label }) : t("{operation} finished, but {count} items were left in place:", { operation: label, count: open.length }), items: open.map(line) };
    }
    return { tone: "done", text: t("{operation} finished. Kept or left for you, as listed below:", { operation: label }), items: residuals.map(line) };
  }
  const waiting = steps.find(item => item.state === "waiting_for_user");
  if (waiting) return { tone: "turn", text: t("{operation} needs you: {step}", { operation: label, step: name(waiting.stepId) }), items: [] };
  // A missing role or license is your turn, not a failure: the rest was built.
  const blocked = steps.find(item => blockedReason(item) !== null);
  if (blocked) return { tone: "turn", text: t("{operation} built what it could. {step} needs you first: {reason}", { operation: label, step: name(blocked.stepId), reason: tx(blockedReason(blocked)) }), items: [] };
  // Started from the command line or another window: this window never saw its result.
  if (!own) return { tone: "done", text: t("{operation} ended. It was started outside this window, so open its page to see where the lab stands.", { operation: label }), items: [] };
  return { tone: "done", text: t("{operation} finished.", { operation: label }), items: [] };
}

export function notificationTitle(tone: EndTone): string {
  return tone === "error" ? t("Stopped") : tone === "turn" ? t("Your turn") : tone === "warning" ? t("Finished, items left") : t("Finished");
}

/** "about US$83 a month" */
export function monthlyUsdText(usd: number): string {
  return t("about US${amount} a month", { amount: usd });
}

/** Live step updates that arrived after a plan read started; older ones are
 *  replaced by what the plan read. */
export function keepNewer<T>(live: Record<string, T>, arrivedAt: Record<string, number>, started: number): Record<string, T> {
  return Object.fromEntries(Object.entries(live).filter(([id]) => (arrivedAt[id] ?? 0) >= started));
}
