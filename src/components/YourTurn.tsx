import { useCopy, openLink, Icon } from "../ui";
import { KeyText } from "./KeyText";
import { dateLocale, sentences, t, tx } from "../i18n";
import { checkNote, fillGuide, fillValue } from "../lab-view";
import type { LabProfile, PlannedStep } from "../types";
import { HuntingQueries } from "./HuntingQueries";
import { StepIcon } from "./StepIcon";

/** Steps the app can finish in its own Defender window (PORTAL_STEPS in commands/runs.rs). */
export const IN_APP_PORTAL_STEPS = ["defender-intune", "defender-portal", "defender-urbac", "easm-exposure"];

/** What a step that waits for you needs from the page: its state, and what its buttons do. */
export interface TurnActions {
  busy: string | null;
  /** The step Do it for me did not finish: its steps by hand stand open. */
  byHand?: string | null;
  checking: string | null; locked: boolean;
  /** A Hydrate of this lab is going: the run checks this step, not the page. */
  hydrating: boolean;
  /** Another operation holds the lab: no Hydrate looks at this step, and the page's own check waits until it ends. */
  held: boolean;
  /** What follows this step: other steps the app builds, nothing (it is the last one), or another step of yours. */
  after: "continue" | "finished" | null;
  onPortal: (stepId: string) => void; onVerify: (stepId: string) => void; onHydrate: () => void; onError: (value: unknown) => void;
}

/** What to do for a step that waits for you, and the one button that finishes it. */
export function TurnBox({ step, lab, message, checkedAt, checkLocked, actions }: {
  step: PlannedStep; lab: LabProfile; message: string; checkedAt: number;
  /** Check now and I've done it: open beside a Hydrate this window runs once that run has left this step to you, off while anything else holds the lab. */
  checkLocked: boolean; actions: TurnActions;
}) {
  const { busy, byHand, checking, locked, hydrating, held, after, onPortal, onVerify, onHydrate, onError } = actions;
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
  const waitsFor = !locked || busy === step.info.id ? null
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
  return <div className="turn-box">
    {found.length > 0 ? <div className="turn-found"><strong>{t("What the app found")}</strong><ul>{found.map(line => <KeyText as="li" key={line}>{tx(line)}</KeyText>)}</ul></div>
      : message && <p className="turn-why"><Icon name="info" size={15} /><KeyText as="span">{message}</KeyText></p>}
    {inApp && <div className="turn-primary">
      <div><strong>{t("The app can do this for you.")}</strong> {sentences(t("It opens Microsoft Defender in its own window. Sign in there and leave the window open: the app makes this change, checks it and closes the window."),
        after === "continue" ? t("Then choose Continue hydrating for the steps that are left.") : after === "finished" ? t("That finishes the lab.") : null)}</div>
      <button className="button primary small" onClick={() => onPortal(step.info.id)} disabled={locked}><Icon name={busy === step.info.id ? "refresh" : "play"} size={13} spin={busy === step.info.id} />{busy === step.info.id ? t("Working in Defender…") : t("Do it for me")}</button>
      {waitsFor && <KeyText as="span" className="turn-waits" role="status">{waitsFor}</KeyText>}
    </div>}
    {inApp && step.guide.length > 0 ? <details className="turn-manual" open={byHand === step.info.id}><summary>{t("Or do it yourself in the portal")}</summary>{clicks}</details> : clicks}
  </div>;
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
