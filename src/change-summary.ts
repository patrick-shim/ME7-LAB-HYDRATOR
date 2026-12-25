import { t, tx } from "./i18n";
import { targetsZone } from "./lab-options";
import { isDependencyBlock, isLeftBehind, stepStatus } from "./lab-view";
import type { LabOptions, PlannedStep, StepEffect, StepState } from "./types";

/** One line of the change set: a step, what the run does there, and the detail that says how (in the window's language). */
export interface ChangeLine {
  id: string;
  title: string;
  effect: StepEffect;
  detail: string;
  /** Monthly Azure charges this line starts (0 when none or already billing). */
  usd: number;
  tenantWide: boolean;
}

export interface PlaceSummary {
  /** Steps that touch this place, skipped ones left out. */
  total: number;
  /** In place now: there before the lab, or done by an earlier run. */
  now: number;
  /** In place after this run, when nothing new goes wrong. */
  after: number;
  counts: Record<StepEffect, number>;
  /** What the run adds, changes, asks of you, or cannot do yet. */
  changes: ChangeLine[];
  /** What stays as it is: already in place, or off in Lab options. */
  unchanged: ChangeLine[];
  usd: number;
}

export interface ChangeSummary {
  tenant: PlaceSummary;
  azure: PlaceSummary;
  adds: number;
  tenantWide: number;
  yours: number;
  blocked: number;
  waits: number;
  /** False when the run has nothing left to do. */
  changing: boolean;
}

/** Order of the change set: what is made, what changes for everyone, what needs you, what cannot go yet. */
const ORDER: StepEffect[] = ["create", "tenant_wide", "you", "blocked", "waits", "built", "reused", "skipped"];
const CHANGING: StepEffect[] = ["create", "tenant_wide", "you", "blocked", "waits"];

/** Before 1.0.19 the engine did not send scope: the same rule as engine/plan.rs AZURE_STEPS. */
export function scopeOf(step: PlannedStep): "tenant" | "azure" {
  if (step.scope) return step.scope;
  return step.info.stage === "Azure" || step.info.stage === "Microsoft Foundry" || step.info.estMonthlyUsd > 0 || step.info.id.startsWith("mcp-") && step.info.id !== "mcp-agent365" || step.info.id.startsWith("juice-") ? "azure" : "tenant";
}

/** The engine's effect, moved on by what a run reported since the plan was read. */
export function effectOf(step: PlannedStep, live: Record<string, StepState> = {}): StepEffect {
  const effect = step.effect ?? fallbackEffect(step);
  if (effect === "skipped") return effect;
  const status = stepStatus(step, live);
  if (status === "done") return effect === "reused" ? "reused" : "built";
  if (status === "waiting" && effect !== "blocked" && effect !== "waits") return "you";
  return effect;
}

function fallbackEffect(step: PlannedStep): StepEffect {
  const inspection = step.inspection;
  if (inspection.status === "done") return step.state === "done" ? "built" : "reused";
  if (inspection.status === "blocked") return isDependencyBlock(step) ? "waits" : "blocked";
  if (step.info.mode === "guided" || step.state === "waiting_for_user") return "you";
  return step.tenantWide ? "tenant_wide" : "create";
}

const youDetail = () => t("You do this in a Microsoft portal; the app shows each click and checks it.");

function detailOf(step: PlannedStep, effect: StepEffect): string {
  const inspection = step.inspection;
  switch (effect) {
    // Off, but an earlier run's build is still in the lab: the engine says what stays and how to remove it.
    case "skipped": return inspection.status === "done" && isLeftBehind(step) ? tx(inspection.evidence) : t("Off in Lab options.");
    case "reused": case "built": return inspection.status === "done" ? tx(inspection.evidence) : "";
    case "blocked": case "waits": return tx(inspection.status === "blocked" ? inspection.reason : step.message);
    default: {
      const first = inspection.status === "needed" ? inspection.changes.find(change => !change.startsWith("Runs after") && change !== step.info.title) : undefined;
      return first !== undefined ? tx(first) : effect === "you" ? youDetail() : "";
    }
  }
}

function emptyCounts(): Record<StepEffect, number> {
  return { reused: 0, built: 0, skipped: 0, create: 0, tenant_wide: 0, you: 0, blocked: 0, waits: 0 };
}

function place(plan: PlannedStep[], live: Record<string, StepState>, costs: Set<string>): PlaceSummary {
  const counts = emptyCounts();
  const lines = plan.map(step => {
    const effect = effectOf(step, live);
    counts[effect] += 1;
    return { id: step.info.id, title: tx(step.info.title), effect, detail: detailOf(step, effect), usd: costs.has(step.info.id) ? step.info.estMonthlyUsd : 0, tenantWide: !!step.tenantWide };
  });
  const byOrder = (a: ChangeLine, b: ChangeLine) => ORDER.indexOf(a.effect) - ORDER.indexOf(b.effect);
  const changes = lines.filter(line => CHANGING.includes(line.effect)).sort(byOrder);
  const unchanged = lines.filter(line => !CHANGING.includes(line.effect)).sort(byOrder);
  const total = lines.length - counts.skipped;
  const now = counts.reused + counts.built;
  return { total, now, after: total - counts.blocked - counts.waits, counts, changes, unchanged, usd: lines.reduce((sum, line) => sum + line.usd, 0) };
}

/**
 * What a run does to the tenant and the subscription, from the plan read:
 * the before-and-after summary shown before Hydrate starts.
 */
export function summarizeChanges(plan: PlannedStep[], live: Record<string, StepState> = {}, costIds: string[] = []): ChangeSummary {
  const costs = new Set(costIds);
  const tenant = place(plan.filter(step => scopeOf(step) === "tenant"), live, costs);
  const azure = place(plan.filter(step => scopeOf(step) === "azure"), live, costs);
  const sum = (effect: StepEffect) => tenant.counts[effect] + azure.counts[effect];
  const summary = { tenant, azure, adds: sum("create"), tenantWide: sum("tenant_wide"), yours: sum("you"), blocked: sum("blocked"), waits: sum("waits") };
  return { ...summary, changing: summary.adds + summary.tenantWide + summary.yours + summary.blocked + summary.waits > 0 };
}

/** The headline: what the run adds and changes, in the order an admin reads a change plan. */
export function changeHeadline(summary: ChangeSummary): string {
  if (summary.tenantWide === 0) return t("{adds} to add for the lab, no existing items deleted.", { adds: summary.adds });
  return summary.tenantWide === 1
    ? t("{adds} to add for the lab, 1 tenant setting to change, no existing items deleted.", { adds: summary.adds })
    : t("{adds} to add for the lab, {count} tenant settings to change, no existing items deleted.", { adds: summary.adds, count: summary.tenantWide });
}

/** Under the headline: what needs you and what cannot start, in plain words. */
export function changeFollowUp(summary: ChangeSummary): string {
  const parts: string[] = [];
  if (summary.yours > 0) parts.push(summary.yours === 1 ? t("1 step needs you in a Microsoft portal; the app shows each click.") : t("{count} steps need you in a Microsoft portal; the app shows each click.", { count: summary.yours }));
  if (summary.blocked > 0) {
    const values = { blocked: summary.blocked, waits: summary.waits };
    parts.push(summary.waits === 0
      ? summary.blocked === 1 ? t("1 step cannot start yet: the reason is in the list.") : t("{blocked} steps cannot start yet: the reason is in the list.", values)
      : summary.blocked === 1
        ? summary.waits === 1 ? t("1 step cannot start yet, and 1 more waits for it: the reason is in the list.") : t("1 step cannot start yet, and {waits} more wait for it: the reason is in the list.", values)
        : summary.waits === 1 ? t("{blocked} steps cannot start yet, and 1 more waits for them: the reason is in the list.", values) : t("{blocked} steps cannot start yet, and {waits} more wait for them: the reason is in the list.", values));
  }
  return parts.join(" ");
}

/** Lab options as short facts, for the summary's "from your Lab options" row. */
export function optionFacts(options: LabOptions | null): { icon: "people" | "license" | "device" | "clock" | "agents" | "globe" | "shield" | "billing"; text: string }[] {
  if (!options) return [];
  const facts: ReturnType<typeof optionFacts> = [];
  const personas = options.personas.length;
  facts.push({ icon: "people", text: personas === 1 ? t("1 persona") : t("{count} personas", { count: personas }) });
  facts.push({ icon: "license", text: options.licenseSkuId ? t("A license for each persona") : t("No licenses assigned") });
  if (options.includeVm) {
    const vm = { size: options.vmSize.replace("Standard_", ""), region: options.region };
    facts.push({ icon: "device", text: options.singleSession ? t("Single-session Windows 11 VM, {size} in {region}", vm) : t("Multi-session Windows 11 VM, {size} in {region}", vm) });
    if (/^\d{4}$/.test(options.shutdownTime)) facts.push({ icon: "clock", text: t("Shuts down daily at {time}", { time: `${options.shutdownTime.slice(0, 2)}:${options.shutdownTime.slice(2)}` }) });
    if (options.vmAgents) facts.push({ icon: "agents", text: t("Claude Desktop and OpenClaw on the VM") });
  } else {
    facts.push({ icon: "device", text: t("No VM") });
  }
  if (options.mcpGateway) facts.push({ icon: "globe", text: t("Weather MCP server behind Azure AI Gateway") });
  if (options.juiceShop) {
    const domain = (options.juiceDomain ?? "").trim().replace(/\.$/, "");
    const host = (options.juiceHost ?? "").trim();
    facts.push({ icon: "globe", text: domain && host ? t("OWASP Juice Shop at {address}", { address: `${host}.${domain}`.toLowerCase() }) : t("OWASP Juice Shop at its Azure address") });
    if (options.juiceWaf && domain) {
      const label = (options.juiceWafHost ?? "").trim().toLowerCase() || (host ? `${host.toLowerCase()}-waf` : "juice-waf");
      facts.push({ icon: "shield", text: t("A second Juice Shop behind Azure Front Door's WAF at {address} (Front Door {tier})", { address: `${label}.${domain}`.toLowerCase(), tier: options.juiceWafTier === "premium" ? "Premium" : "Standard" }) });
    }
  }
  if (options.juiceShop) {
    if (options.dvwa && targetsZone(options)) facts.push({ icon: "globe", text: t("{app} at {address}, in an isolated network", { app: "DVWA", address: `dvwa.${targetsZone(options)}` }) });
    if (options.webgoat && targetsZone(options)) facts.push({ icon: "globe", text: t("{app} at {address}, in an isolated network", { app: "WebGoat", address: `webgoat.${targetsZone(options)}` }) });
  }
  if (options.easm && options.juiceShop) facts.push({ icon: "globe", text: t("Defender EASM looks at the lab's host names from the internet") });
  if (options.identity) facts.push({ icon: "shield", text: t("An Active Directory domain watched by Defender for Identity") });
  if (options.perceptionScenarios) facts.push({ icon: "shield", text: t("Perception scenarios: weak cloud resources to find and fix") });
  if (options.threatArticles) facts.push({ icon: "agents", text: t("Protect against a threat starts by itself on new threat articles; Perception bills each run") });
  if (options.agentOrgShare) facts.push({ icon: "people", text: t("The sample agent is offered to everyone in the tenant") });
  facts.push({ icon: "billing", text: t("Budget alert at US${amount} a month", { amount: options.budgetUsd }) });
  return facts;
}
