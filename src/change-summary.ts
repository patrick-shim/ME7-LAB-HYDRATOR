import { isDependencyBlock, stepStatus } from "./lab-view";
import type { LabOptions, PlannedStep, StepEffect, StepState } from "./types";

/** One line of the change set: a step, what the run does there, and the detail that says how. */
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

/** Before 1.0.19 the engine did not send scope: the same rule as engine/mod.rs AZURE_STEPS. */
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

const YOU_DETAIL = "You do this in a Microsoft portal; the app shows each click and checks it.";

function detailOf(step: PlannedStep, effect: StepEffect): string {
  const inspection = step.inspection;
  switch (effect) {
    case "skipped": return "Off in Lab options.";
    case "reused": case "built": return inspection.status === "done" ? inspection.evidence : "";
    case "blocked": case "waits": return inspection.status === "blocked" ? inspection.reason : step.message;
    default: {
      const first = inspection.status === "needed" ? inspection.changes.find(change => !change.startsWith("Runs after") && change !== step.info.title) : undefined;
      return first ?? (effect === "you" ? YOU_DETAIL : "");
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
    return { id: step.info.id, title: step.info.title, effect, detail: detailOf(step, effect), usd: costs.has(step.info.id) ? step.info.estMonthlyUsd : 0, tenantWide: !!step.tenantWide };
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
  const parts = [`${summary.adds} to add for the lab`];
  if (summary.tenantWide > 0) parts.push(`${summary.tenantWide} tenant ${summary.tenantWide === 1 ? "setting" : "settings"} to change`);
  return `${parts.join(", ")}, no existing items deleted.`;
}

/** Under the headline: what needs you and what cannot start, in plain words. */
export function changeFollowUp(summary: ChangeSummary): string {
  const parts: string[] = [];
  if (summary.yours > 0) parts.push(`${summary.yours} ${summary.yours === 1 ? "step needs" : "steps need"} you in a Microsoft portal; the app shows each click.`);
  if (summary.blocked > 0) parts.push(`${summary.blocked} ${summary.blocked === 1 ? "step cannot" : "steps cannot"} start yet${summary.waits > 0 ? `, and ${summary.waits} more ${summary.waits === 1 ? "waits" : "wait"} for ${summary.blocked === 1 ? "it" : "them"}` : ""}: the reason is in the list.`);
  return parts.join(" ");
}

/** Lab options as short facts, for the summary's "from your Lab options" row. */
export function optionFacts(options: LabOptions | null): { icon: "people" | "license" | "device" | "clock" | "agents" | "globe" | "billing"; text: string }[] {
  if (!options) return [];
  const facts: ReturnType<typeof optionFacts> = [];
  const personas = options.personas.length;
  facts.push({ icon: "people", text: `${personas} ${personas === 1 ? "persona" : "personas"}` });
  facts.push({ icon: "license", text: options.licenseSkuId ? "A license for each persona" : "No licenses assigned" });
  if (options.includeVm) {
    facts.push({ icon: "device", text: `${options.singleSession ? "Single-session" : "Multi-session"} Windows 11 VM, ${options.vmSize.replace("Standard_", "")} in ${options.region}` });
    if (/^\d{4}$/.test(options.shutdownTime)) facts.push({ icon: "clock", text: `Shuts down daily at ${options.shutdownTime.slice(0, 2)}:${options.shutdownTime.slice(2)}` });
    if (options.vmAgents) facts.push({ icon: "agents", text: "Claude Desktop and OpenClaw on the VM" });
  } else {
    facts.push({ icon: "device", text: "No VM" });
  }
  if (options.mcpGateway) facts.push({ icon: "globe", text: "Weather MCP server behind Azure AI Gateway" });
  if (options.juiceShop) {
    const domain = (options.juiceDomain ?? "").trim().replace(/\.$/, "");
    const host = (options.juiceHost ?? "").trim();
    facts.push({ icon: "globe", text: domain && host ? `OWASP Juice Shop at ${host}.${domain}`.replace(/[A-Z]/g, c => c.toLowerCase()) : "OWASP Juice Shop at its Azure address" });
  }
  facts.push({ icon: "billing", text: `Budget alert at US$${options.budgetUsd} a month` });
  return facts;
}
