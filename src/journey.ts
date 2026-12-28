import { JOURNEY, type JourneyArea, type JourneyId } from "./copy/taglines";
import { isDependencyBlock, stepStatus, type RunStatus } from "./lab-view";
import type { PlannedStep, StepState } from "./types";

/** Which journey area each engine step belongs to, by subject inside an area. iSOC has no steps of its own. */
export const JOURNEY_STEPS: Record<Exclude<JourneyId, "isoc">, readonly string[]> = {
  identity: ["preflight", "operator-roles", "lab-group", "personas", "licenses", "tap-policy", "directory-roles"],
  devices: ["mdm-scope", "resource-group", "budget", "azure-roles", "session-host", "intune-enrollment", "defender-intune", "mde-onboarding"],
  network: ["gsa-tenant", "gsa-profiles", "gsa-client"],
  data: ["purview-dspm"],
  signals: ["log-analytics", "entra-diagnostics", "sentinel"],
  defender: ["defender-portal", "defender-urbac"],
  ai: ["defender-ai-protection", "foundry-account", "foundry-project", "foundry-model", "foundry-access", "foundry-agent", "mcp-server", "mcp-gateway", "mcp-agent-tool", "agent-publish", "agent-approval", "agent365", "mcp-agent365", "vm-agents", "local-agents"],
  perception: ["perception-readiness", "perception", "perception-agents", "perception-ready", "juice-shop", "juice-dns", "juice-domain", "juice-waf", "juice-waf-dns", "juice-waf-domain", "targets-dns", "targets-network", "dvwa", "webgoat", "easm-workspace", "easm-exposure", "easm-discovery", "easm-ip-block", "easm-lab-domain", "scenario-cloud", "scenario-defender", "scenario-signals", "identity-servers", "identity-domain", "identity-sensor", "identity-signals"],
};

/** iSOC lights up once these areas are complete. */
export const ISOC_NEEDS: readonly JourneyId[] = ["signals", "defender", "perception"];

const AREA_OF: Record<string, JourneyId> = Object.fromEntries(
  Object.entries(JOURNEY_STEPS).flatMap(([area, ids]) => ids.map(id => [id, area as JourneyId])),
);

/** The area a step belongs to. A step the window does not know yet goes with the AI agents, the newest area. */
export function areaOf(stepId: string): JourneyId {
  return AREA_OF[stepId] ?? "ai";
}

export function journeyArea(id: JourneyId): JourneyArea {
  return JOURNEY.find(area => area.id === id)!;
}

const PLACE_OF: Record<string, number> = Object.fromEntries(Object.values(JOURNEY_STEPS).flat().map((id, place) => [id, place]));

/**
 * Plan steps grouped by journey area, in journey order. Inside an area the
 * steps of one subject stay together, as listed above; the plan has them in
 * the order a run builds them, where the steps that wait come last. A step
 * the window does not know yet ends its area.
 */
export function groupByJourney(plan: PlannedStep[]): { area: JourneyArea; steps: PlannedStep[] }[] {
  const place = (step: PlannedStep) => PLACE_OF[step.info.id] ?? Number.MAX_SAFE_INTEGER;
  return JOURNEY.filter(area => area.id !== "isoc")
    .map(area => ({ area, steps: plan.filter(step => areaOf(step.info.id) === area.id).sort((a, b) => place(a) - place(b)) }))
    .filter(group => group.steps.length > 0);
}

/** Plan steps in journey order: the order of the timeline and the progress bar. */
export function journeyOrder(plan: PlannedStep[]): PlannedStep[] {
  return groupByJourney(plan).flatMap(group => group.steps);
}

/** How one area stands, for the journey rail. */
export type AreaState = "done" | "active" | "microsoft" | "turn" | "failed" | "partial" | "todo" | "idle";

export interface AreaProgress {
  area: JourneyArea;
  state: AreaState;
  done: number;
  total: number;
  /** First step of the area that needs looking at (running, failed, your turn), else the first not done. */
  focus: string | null;
}

export function areaProgress(plan: PlannedStep[] | null, states: Record<string, StepState>, run: RunStatus | null): AreaProgress[] {
  const groups = new Map(groupByJourney(plan ?? []).map(group => [group.area.id, group.steps]));
  const activeId = run && (run.kind === "running" || run.kind === "microsoft" || run.kind === "portal") ? run.step?.info.id ?? null : null;
  const areas: AreaProgress[] = JOURNEY.filter(area => area.id !== "isoc").map(area => {
    const steps = groups.get(area.id) ?? [];
    const statuses = steps.map(step => ({ step, status: stepStatus(step, states) }));
    const done = statuses.filter(item => item.status === "done").length;
    const first = (wanted: string) => statuses.find(item => item.status === wanted)?.step.info.id ?? null;
    let state: AreaState;
    let focus: string | null = null;
    const active = activeId ? steps.find(step => step.info.id === activeId) : undefined;
    if (!plan) state = "idle";
    else if (active) { state = run!.kind === "microsoft" ? "microsoft" : "active"; focus = active.info.id; }
    else if (first("failed")) { state = "failed"; focus = first("failed"); }
    else if (first("waiting") || statuses.some(item => item.status === "blocked" && !isDependencyBlock(item.step))) {
      state = "turn";
      focus = first("waiting") ?? statuses.find(item => item.status === "blocked")!.step.info.id;
    }
    else if (steps.length > 0 && done === steps.length) state = "done";
    else if (done > 0) state = "partial";
    else state = "todo";
    focus ??= statuses.find(item => item.status !== "done")?.step.info.id ?? steps[0]?.info.id ?? null;
    return { area, state, done, total: steps.length, focus };
  });
  const lit = ISOC_NEEDS.every(id => areas.find(item => item.area.id === id)?.state === "done");
  areas.push({ area: journeyArea("isoc"), state: !plan ? "idle" : lit ? "done" : "todo", done: lit ? 1 : 0, total: 1, focus: null });
  return areas;
}
