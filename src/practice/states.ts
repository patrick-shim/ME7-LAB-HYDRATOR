/** How far each practice is, in a few words: Overview's cards and the practice pages say the same. */

import { mark, t } from "../i18n";
import { juiceHostName } from "../lab-options";
import type { Practice } from "../menu";
import type { DesktopAccess, LabProfile, LabStatus, ScenarioView, StepRecord } from "../types";

/** `ok`: it can be tried now. `turn`: something is missing. `off`: its lab option is off. `none`: not read yet. */
export interface PracticeState { tone: "ok" | "turn" | "off" | "none"; text: string }

const READY = mark("Ready");
const NOT_BUILT = mark("Not built yet");
const OFF = mark("Off in Lab options");

const ok = (text = t(READY)): PracticeState => ({ tone: "ok", text });
const turn = (text: string): PracticeState => ({ tone: "turn", text });
const off = (): PracticeState => ({ tone: "off", text: t(OFF) });
const unread: PracticeState = { tone: "none", text: "" };

/**
 * Whether the lab has what the step builds: the same rule as the engine's
 * `has_built`. A step Lab options left out is done too, but built nothing,
 * unless what an earlier run built for it is still there.
 */
export const stepDone = (steps: StepRecord[], id: string) => steps.some(step => step.stepId === id && step.state === "done"
  && (!(step.message.startsWith("Not chosen") || step.message.includes("skipped by choice")) || step.message.includes("earlier run")));

/** `vm` is undefined until Azure was asked (it needs a sign-in). Until then only what the lab's record says for sure is said. */
function desktopState(lab: LabProfile, status: LabStatus, vm: DesktopAccess | undefined): PracticeState {
  const users = status.personas.some(persona => persona.created);
  if (lab.options?.includeVm === false) return users ? ok() : turn(t(NOT_BUILT));
  if (!vm) return stepDone(status.steps, "session-host") && users ? unread : turn(t(NOT_BUILT));
  switch (vm.power) {
    case "missing": case "deleting": return turn(t(NOT_BUILT));
    case "running": return vm.status === "Available" ? ok() : turn(t("The desktop is not ready yet"));
    case "starting": return turn(t("The VM is starting"));
    case "stopped": case "stopping": case "deallocated": case "deallocating": return turn(t("The VM is stopped"));
    default: return unread;
  }
}

function signalsState(lab: LabProfile, view: ScenarioView): PracticeState {
  if (!lab.options?.perceptionScenarios) return off();
  if (view.setUpUnfinished || view.resetUnfinished) return turn(t("The set-up did not finish"));
  return view.resources.length > 0 ? ok() : turn(t(NOT_BUILT));
}

function webAppState(lab: LabProfile, status: LabStatus): PracticeState {
  if (!lab.options?.juiceShop) return off();
  if (!stepDone(status.steps, "juice-shop")) return turn(t(NOT_BUILT));
  if (!juiceHostName(lab.options)) return turn(t("Needs your domain"));
  return stepDone(status.steps, "juice-domain") ? ok() : turn(t("Waiting for its host name"));
}

function identityState(view: ScenarioView): PracticeState {
  const domain = view.identity;
  if (!domain) return off();
  if (domain.watched) return ok();
  return domain.built ? turn(domain.domainThere ?? domain.domainReady ? t("Waiting for the sensor") : t("Waiting for the domain")) : turn(t(NOT_BUILT));
}

function playbooksState(view: ScenarioView): PracticeState {
  const total = view.playbooks.length;
  const ready = view.playbooks.filter(item => item.state === "ready").length;
  const text = t("{ready} of {total} ready", { ready, total });
  return ready > 0 ? ok(text) : turn(text);
}

function huntingState(view: ScenarioView): PracticeState {
  const cases = view.hunting ?? [];
  const ready = cases.filter(item => item.ready).length;
  const text = t("{ready} of {total} ready", { ready, total: cases.length });
  return ready > 0 ? ok(text) : turn(t("Signals not sent yet"));
}

/** The state of one practice, from what was read so far. */
export function practiceState(practice: Practice, lab: LabProfile, status: LabStatus | null, view: ScenarioView | null, vm?: DesktopAccess): PracticeState {
  switch (practice) {
    case "desktop": return status ? desktopState(lab, status, vm) : unread;
    case "agent": return status ? stepDone(status.steps, "foundry-agent") ? ok() : turn(t(NOT_BUILT)) : unread;
    case "webapp": return status ? webAppState(lab, status) : unread;
    case "signals": return view ? signalsState(lab, view) : unread;
    case "hunting": return view ? huntingState(view) : unread;
    case "identity": return view ? identityState(view) : unread;
    case "playbooks": return view ? playbooksState(view) : unread;
  }
}
