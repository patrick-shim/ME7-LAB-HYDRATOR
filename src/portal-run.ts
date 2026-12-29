import { mark } from "./i18n";

/** How far Do it for me is (Stage in portal.rs). */
export type PortalStage = "sign-in" | "tenant" | "change" | "verify";
export interface PortalProgress { labId: string; stepId: string; stage: PortalStage; /** The window shows: it needs you. */ waiting: boolean;
  /** Microsoft makes the step wait until then (ms): said when it ends. */
  opensAt?: number }

/** One Do it for me, from the button to what came of it. */
export interface PortalRun {
  stepId: string; stage: PortalStage; waiting: boolean;
  /** When this stage began. */
  since: number;
  /** What came of it: the engine's own English, translated where it is shown. */
  end?: { ok: boolean; text: string };
  /** Nothing failed: Microsoft allows the change from then on (ms). */
  opensAt?: number;
}

const STAGES: PortalStage[] = ["sign-in", "tenant", "change", "verify"];

export type StageMark = "done" | "now" | "stopped" | "todo";

/** Every stage with its mark. The change is named after the step itself. */
export function portalStages(run: PortalRun, stepTitle: string): { id: PortalStage; text: string; mark: StageMark }[] {
  const at = STAGES.indexOf(run.stage);
  const text = (id: PortalStage) => id === "sign-in" ? mark("Sign in") : id === "tenant" ? mark("Check that it is this lab's tenant") : id === "change" ? stepTitle : mark("Check it in Defender");
  return STAGES.map((id, index) => ({ id, text: text(id), mark: index < at || run.end?.ok ? "done" : index > at ? "todo" : run.end ? "stopped" : "now" }));
}

/** What the window hears from the engine, on top of what it knew. */
export function portalHeard(run: PortalRun | null, news: PortalProgress, now: number): PortalRun {
  // Said beside the result, before or after it: it takes nothing back.
  if (news.opensAt && run?.stepId === news.stepId) return { ...run, opensAt: news.opensAt };
  const same = run && !run.end && run.stepId === news.stepId;
  return { stepId: news.stepId, stage: news.stage, waiting: news.waiting, since: same && run.stage === news.stage ? run.since : now };
}
