import type { LabOptions, LabProfile, Operation, PlannedStep, StepState } from "./types";

export type Page = "labs" | "connect" | "readiness" | "options" | "hydrate" | "overview" | "dehydrate";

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
  pages.add("dehydrate");
  return pages;
}

/** Client-side mirror of the backend checks, so the form can explain problems before saving. */
export function optionProblems(options: LabOptions): string[] {
  const problems: string[] = [];
  if (!/^[a-z0-9]+$/.test(options.region)) problems.push("Region must be an Azure region name such as eastus2.");
  if (!/^Standard_[A-Za-z0-9_]+$/.test(options.vmSize)) problems.push("VM size must look like Standard_D4s_v5.");
  if (!/^([01]\d|2[0-3])[0-5]\d$/.test(options.shutdownTime)) problems.push("Shutdown time must be HHMM, for example 1900.");
  if (!options.timeZone.trim()) problems.push("Choose a time zone for the shutdown schedule.");
  if (!(options.budgetUsd >= 10 && options.budgetUsd <= 5000)) problems.push("Budget must be between US$10 and US$5,000 a month.");
  if (!options.personas.length) problems.push("Pick at least one persona.");
  return problems;
}

/** Human label for a tenant in lists. */
export function labLabel(lab: LabProfile): string {
  return lab.tenantName || lab.defaultDomain || lab.tenant;
}

/** Fills the placeholders a portal guide uses with this lab's names. */
export function fillGuide(text: string, lab: { labId: string; defaultDomain: string }): string {
  return text
    .replaceAll("{lab}", lab.labId)
    .replaceAll("{group}", `LAB-E7-${lab.labId}`)
    .replaceAll("{workspace}", `law-e7lab-${lab.labId}`)
    .replaceAll("{domain}", lab.defaultDomain)
    .replaceAll("{you}", "your admin account");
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

export function typicalMinutes(stepId: string): [number, number] {
  return TYPICAL_MINUTES[stepId] ?? [0, 1];
}

/** The one thing the Hydrate page tells the user, and the one button it offers. */
export type RunKind = "reading" | "error" | "ready" | "blocked" | "running" | "microsoft" | "portal" | "cleanup" | "turn" | "failed" | "done";

export interface RunStatus {
  kind: RunKind;
  /** The step this is about (running, waiting for you, failed). */
  step: PlannedStep | null;
  done: number;
  total: number;
  /** Minutes the remaining steps usually take: [low, high]. */
  remaining: [number, number];
}

export function runStatus(plan: PlannedStep[] | null, live: Record<string, StepState>, operation: Operation | null, planError: string | null = null): RunStatus {
  const empty = { step: null, done: 0, total: 0, remaining: [0, 0] as [number, number] };
  // Dehydrate and Save cost are not about a hydrate step.
  if (operation && (operation.kind === "dehydrate" || operation.kind === "remove-billable")) return { ...empty, kind: "cleanup" };
  if (!plan) return { ...empty, kind: operation ? "running" : planError ? "error" : "reading" };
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
  if (find("failed")) return { ...base, kind: "failed", step: find("failed") };
  if (find("waiting")) return { ...base, kind: "turn", step: find("waiting") };
  if (left.length === 0) return { ...base, kind: "done", step: null };
  const todo = statuses.find(item => item.status === "todo");
  // Only blocked steps left: say what blocks them instead of offering to continue.
  if (!todo) {
    return { ...base, kind: "blocked", step: find("blocked") };
  }
  return { ...base, kind: "ready", step: todo.step };
}

/** Recurring monthly cost of the steps a hydrate run would still build. */
export function remainingCost(plan: PlannedStep[], live: Record<string, StepState> = {}): { steps: { title: string; usd: number }[]; total: number } {
  const steps = plan
    .filter(step => !["done", "blocked"].includes(stepStatus(step, live)) && step.info.estMonthlyUsd > 0)
    .map(step => ({ title: step.info.title, usd: step.info.estMonthlyUsd }));
  return { steps, total: steps.reduce((sum, step) => sum + step.usd, 0) };
}

export function minutesText([low, high]: [number, number]): string {
  if (high <= 1) return "about a minute";
  if (low === high || low === 0) return `up to ${high} minutes`;
  return `${low}–${high} minutes`;
}

export function clock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}
