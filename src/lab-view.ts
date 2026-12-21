import { isCleanup, residualKind } from "./cleanup";
import { mark, t, tx } from "./i18n";
import type { DehydrateReport, LabOptions, LabProfile, Operation, PlannedStep, StepState, StepUpdate } from "./types";

export type Page = "labs" | "connect" | "readiness" | "options" | "hydrate" | "overview" | "scenarios" | "dehydrate";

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
  const pages = new Set<Page>(["labs"]);
  if (!lab) return pages;
  pages.add("connect");
  if (!signedIn) return pages;
  pages.add("readiness");
  if (!lab.subscriptionId) return pages;
  pages.add("options");
  if (!lab.options) return pages;
  pages.add("hydrate");
  pages.add("overview");
  pages.add("scenarios");
  pages.add("dehydrate");
  return pages;
}

/** Client-side mirror of the backend checks, so the form can explain problems before saving. */
export function optionProblems(options: LabOptions): string[] {
  const problems: string[] = [];
  if (!/^[a-z0-9]+$/.test(options.region)) problems.push(t("Region must be an Azure region name such as eastus2."));
  if (!/^Standard_[A-Za-z0-9_]+$/.test(options.vmSize)) problems.push(t("VM size must look like Standard_D4s_v5."));
  if (!/^([01]\d|2[0-3])[0-5]\d$/.test(options.shutdownTime)) problems.push(t("Shutdown time must be HHMM, for example 1900."));
  if (options.includeVm && !options.timeZone.trim()) problems.push(t("Choose a time zone for the shutdown schedule."));
  if (!(options.budgetUsd >= 10 && options.budgetUsd <= 5000)) problems.push(t("Budget must be between US$10 and US$5,000 a month."));
  if (!options.personas.length) problems.push(t("Pick at least one persona."));
  problems.push(...juiceProblems(options));
  problems.push(...juiceWafProblems(options));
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
    .replaceAll("{group}", `LAB-E7-${lab.labId}`)
    .replaceAll("{workspace}", `law-e7lab-${lab.labId}`)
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
  if (step.inspection.status === "blocked") return "blocked";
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
export const PREFLIGHT_STEP = "preflight";

/** How the pre-flight's own stop begins (engine::preflight::STOP); a read that timed out is not one. */
export const PREFLIGHT_STOP = "Hydrate does not go on until this is fixed";

/** The pre-flight found what only you can fix: nothing else may be built until it is. */
export function isPreflightStop(step: PlannedStep): boolean {
  return step.info.id === PREFLIGHT_STEP && step.inspection.status === "blocked" && step.inspection.reason.startsWith(PREFLIGHT_STOP);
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
  return step.inspection.status === "needed" && step.inspection.changes.some(change => change.startsWith("Cost:"));
}

export function remainingCost(plan: PlannedStep[], live: Record<string, StepState> = {}): { steps: { title: string; usd: number }[]; total: number } {
  const steps = plan
    // A step blocked for its own reason (say, a read error) may still be built; one that
    // waits for another step is not started until that one is.
    // A step built before and only changed since (a new shutdown time, say) already bills: it adds nothing.
    // Unless its plan states a price: the change builds something billable (Front Door made again as Premium, say).
    .filter(step => step.info.estMonthlyUsd > 0 && stepStatus(step, live) !== "done" && !isDependencyBlock(step) && (!(step.message ?? "").startsWith(CHANGED_PREFIX) || statesCost(step)))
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

/** What a command returned: its value, or the error it was rejected with. */
export type CommandResult = { ok: true; value: unknown } | { ok: false; error: string };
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
    const open = residuals.filter(residual => !["kept", "kept-billing", "note", "portal"].includes(residualKind(residual)));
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
