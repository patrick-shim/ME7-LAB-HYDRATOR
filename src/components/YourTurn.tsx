import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useCopy, openLink, engineError, Icon } from "../ui";
import { KeyText } from "./KeyText";
import { dateLocale, sentences, t, tx } from "../i18n";
import { checkNote, fillGuide, fillValue } from "../lab-view";
import type { LabProfile, PlannedStep } from "../types";
import { HuntingQueries } from "./HuntingQueries";
import { portalStages, type PortalRun } from "../portal-run";
import { StepIcon } from "./StepIcon";

/** Steps the app can finish in its own Defender window (PORTAL_STEPS in commands/runs.rs). */
export const IN_APP_PORTAL_STEPS = ["defender-intune", "defender-portal", "defender-urbac", "easm-exposure"];

/** What a step that waits for you needs from the page: its state, and what its buttons do. */
export interface TurnActions {
  busy: string | null;
  /** The Do it for me under way, or the last one. */
  auto?: PortalRun | null;
  /** The account the app is signed in with. */
  account?: string;
  now?: number;
  checking: string | null; locked: boolean;
  /** A Hydrate of this lab is going: the run checks this step, not the page. */
  hydrating: boolean;
  /** Another operation holds the lab: no Hydrate looks at this step, and the page's own check waits until it ends. */
  held: boolean;
  /** What follows this step: other steps the app builds, nothing (it is the last one), or another step of yours. */
  after: "continue" | "finished" | null;
  onPortal: (stepId: string) => void; onVerify: (stepId: string) => void; onHydrate: () => void; onError: (value: unknown) => void;
}

/** A day and minute, as this computer's language writes them. */
const moment = (at: number) => new Date(at).toLocaleString(dateLocale(), { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });

/** What to do for a step that waits for you, and the one button that finishes it. */
export function TurnBox({ step, lab, message, checkedAt, checkLocked, actions }: {
  step: PlannedStep; lab: LabProfile; message: string; checkedAt: number;
  /** Check now and I've done it: open beside a Hydrate this window runs once that run has left this step to you, off while anything else holds the lab. */
  checkLocked: boolean; actions: TurnActions;
}) {
  const { auto, account, now = 0, checking, locked, hydrating, held, after, onPortal, onVerify, onHydrate, onError } = actions;
  // The app goes on with this step itself once your part is done. One that only checks has nothing to go on with: Check now is all it takes.
  const appBuilt = step.info.mode !== "guided" && !step.onlyChecks;
  const inApp = IN_APP_PORTAL_STEPS.includes(step.info.id);
  const { copied, refused, copy } = useCopy();
  // A step that only checks: each thing it found, a line of its own.
  const found = step.onlyChecks && step.inspection.status === "needed" ? step.inspection.changes : [];
  const buttons = <>
    <button className={`button small${appBuilt || inApp ? "" : " primary"}`} onClick={() => onVerify(step.info.id)} disabled={checkLocked}><Icon name={checking === step.info.id ? "refresh" : "check"} size={13} spin={checking === step.info.id} />{step.selfAttested ? t("I've done it") : t("Check now")}</button>
    {appBuilt && <button className={`button small${inApp ? "" : " primary"}`} onClick={onHydrate} disabled={locked} title={t("Checks this step and carries on with the rest")}><Icon name="play" size={13} />{t("Continue hydrating")}</button>}
    {checkedAt > 0 && <span className="check-result" role="status">{t("Not done yet (checked {time}). Microsoft can take a minute or two to show a change.", { time: new Date(checkedAt).toLocaleTimeString(dateLocale(), { hour: "2-digit", minute: "2-digit" }) })}</span>}
  </>;
  // Why Do it for me is off, said beside it: it works in the lab, and one operation does that at a time.
  const run = inApp && auto?.stepId === step.info.id ? auto : null;
  const opens = Math.max(run?.opensAt ?? 0, step.opensAt ?? 0);
  const early = opens > now;
  const waitsFor = run && !run.end ? null
    : early ? t("You can choose Do it for me from {time}. The button turns on by itself then.", { time: moment(opens) })
    : !locked ? opens ? t("Defender allows the change now. Choose Do it for me.") : null
    : hydrating ? t("Hydrate is still running. You can choose Do it for me once it has ended.")
    : held ? t("Another operation is still running. You can choose Do it for me once it has ended.")
    : t("The app is reading the lab. You can choose Do it for me in a moment.");
  const clicks = <div className="turn-manual">
    {step.guide.length > 0 && <>
      {!inApp && <strong>{t("Do this step by step in the Microsoft portal")}</strong>}
      <ol className="guide-steps">{step.guide.map((item, index) => <li key={index}>
        <KeyText as="div" className="guide-action">{fillGuide(item.action, lab)}{item.control && <> <span className="ui-chip">{fillGuide(item.control, lab)}</span></>}</KeyText>
        {item.value && <div className="guide-value"><code>{fillValue(item.value, lab)}</code><button className="button ghost small" onClick={() => copy(`${index}`, fillValue(item.value!, lab))}><Icon name="copy" size={13} />{copied === `${index}` ? t("Copied") : t("Copy")}</button></div>}
        {refused === `${index}` && <KeyText className="guide-note" role="status">{t("This computer did not allow copying. Select the value and copy it with Ctrl+C (Cmd+C on a Mac).")}</KeyText>}
        {item.expect && <div className="guide-expect"><Icon name="check" size={13} />{fillGuide(item.expect, lab)}</div>}
        {item.url && <button className="button small" onClick={() => openLink(item.url!).catch(onError)}>{t("Open this page")}<Icon name="external" size={13} /></button>}
      </li>)}</ol>
      <KeyText className="guide-note">{sentences(t(checkNote({ selfAttested: step.selfAttested, appBuilt, onlyChecks: step.onlyChecks, inApp }, hydrating, held)), t("Labels are shown in English; the portal follows your display language."))}</KeyText>
    </>}
    <div className="turn-actions">{buttons}</div>
  </div>;
  const [open, setOpen] = useState(false);
  if (inApp) return <div className="turn-box">
    {run && <PortalStages run={run} title={tx(step.info.title)} account={account} now={now} />}
    {run?.end ? <div className="callout turn" role="status"><Icon name={run.opensAt ? "hourglass" : "warning"} size={16} /><KeyText as="div">{tx(run.end.text)}</KeyText></div>
      : !run && message && <p className="turn-why"><Icon name="info" size={15} /><KeyText as="span">{message}</KeyText></p>}
    {run && !run.end ? <div className="turn-actions"><StopPortal labId={lab.labId} />
      <KeyText as="span" className="turn-waits">{run.waiting
        ? run.stage === "sign-in" ? t("Sign in in the window the app opened. It goes away by itself. If Microsoft asks whether to stay signed in, choose Yes: the app then does not ask again for this lab.") : t("Defender takes longer than usual, so the app shows its window. If the page asks you something, answer it.")
        : t("This usually takes less than a minute.")}</KeyText></div>
      : <>
        {!run && <p className="turn-account">{account && <><span>{t("Account")}</span><strong>{account}</strong></>}
          <span>{t("The app does this for you. Microsoft's sign-in window shows only when it needs you.")}</span></p>}
        {after === "continue" && !run && <p className="turn-waits">{t("Then choose Continue hydrating for the steps that are left.")}</p>}
        <div className="turn-actions">
          <button className="button primary" onClick={() => onPortal(step.info.id)} disabled={locked || early}><Icon name={run && !run.opensAt ? "refresh" : "play"} size={14} />{run && !run.opensAt ? t("Try again") : t("Do it for me")}</button>
          <button className="button ghost" aria-expanded={open} onClick={() => setOpen(!open)}>{t("Do it by hand")}</button>
          {waitsFor && <KeyText as="span" className="turn-waits" role="status">{waitsFor}</KeyText>}
        </div>
        {open && clicks}
      </>}
  </div>;
  return <div className="turn-box">
    {found.length > 0 ? <div className="turn-found"><strong>{t("What the app found")}</strong><ul>{found.map(line => <KeyText as="li" key={line}>{tx(line)}</KeyText>)}</ul></div>
      : message && <p className="turn-why"><Icon name="info" size={15} /><KeyText as="span">{message}</KeyText></p>}
    {clicks}
  </div>;
}

/** The stages of Do it for me, as far as they are. */
function PortalStages({ run, title, account, now }: { run: PortalRun; title: string; account?: string; now: number }) {
  return <ol className="portal-stages" aria-live="polite">{portalStages(run, title).map(stage => <li key={stage.id} className={stage.mark}>
    <i aria-hidden="true">{stage.mark === "done" ? <Icon name="check" size={13} /> : stage.mark === "stopped" ? run.opensAt ? <Icon name="hourglass" size={13} /> : "!" : stage.mark === "now" ? <Icon name="refresh" size={13} spin /> : null}</i>
    <span>{stage.id === "change" ? stage.text : t(stage.text)}</span>
    <small>{stage.mark === "stopped" ? run.opensAt ? t("From {time}", { time: moment(run.opensAt) }) : t("Stopped") : stage.mark === "now" && run.since > 0 && now > run.since ? t("{seconds} s", { seconds: Math.floor((now - run.since) / 1000) })
      : stage.id === "sign-in" && stage.mark === "done" ? account : null}</small>
  </li>)}</ol>;
}

function StopPortal({ labId }: { labId: string }) {
  const [state, setState] = useState<{ stopping: boolean; error: string }>({ stopping: false, error: "" });
  const stop = () => {
    setState({ stopping: true, error: "" });
    invoke("stop_operation", { labId }).catch(value => setState({ stopping: false, error: engineError(value) }));
  };
  return <><button className="button ghost" onClick={stop} disabled={state.stopping}>{state.stopping ? t("Stopping…") : t("Cancel")}</button>
    {state.error && <span className="chip bad">{tx(state.error)}</span>}</>;
}

/** What Do it for me finished, where its card was. */
export function PortalDone({ run, title, onHunting, onDismiss }: { run: PortalRun; title: string; onHunting?: () => void; onDismiss: () => void }) {
  return <section className="your-turn portal-done" role="status">
    <header><Icon name="check" size={22} /><div><h2>{t("Done: {step}", { step: title })}</h2></div>
      <button className="dismiss" onClick={onDismiss} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button></header>
    <KeyText as="p">{tx(run.end?.text ?? "")}</KeyText>
    {run.stepId === "easm-exposure" && onHunting && <div className="turn-actions"><button className="button small" onClick={onHunting}>{t("Open Defender hunting")}</button></div>}
  </section>;
}

/** The step that waits for you, in full at the top of the page: one at a time, the next one follows when it is done. */
export function YourTurn({ step, count, lab, message, checkedAt, checkLocked, actions }: {
  step: PlannedStep; count: number; lab: LabProfile; message: string; checkedAt: number; checkLocked: boolean; actions: TurnActions;
}) {
  return <section className="your-turn" aria-labelledby="your-turn-title">
    <header>
      <StepIcon stepId={step.info.id} size={24} />
      <div><h2 id="your-turn-title">{tx(step.info.title)}</h2></div>
      {count > 1 && <span className="chip turn">{t("1 of {count} for you", { count })}</span>}
    </header>
    <TurnBox key={step.info.id} step={step} lab={lab} message={message} checkedAt={checkedAt} checkLocked={checkLocked} actions={actions} />
    <KeyText className="turn-reason">{tx(step.info.why)}</KeyText>
    {(step.queries ?? []).length > 0 && <HuntingQueries queries={step.queries!} open onError={actions.onError} />}
  </section>;
}
