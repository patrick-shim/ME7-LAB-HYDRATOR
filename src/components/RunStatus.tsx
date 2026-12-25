import { useEffect, useState } from "react";
import { T, sentences, t, tx } from "../i18n";
import type { RunningStep } from "../lab-view";
import type { Operation } from "../types";
import { Icon } from "../ui";

/** Working, waiting on Microsoft, or idle, and whether a step of the run waits for you. */
export function StatusPill({ operation, step, titles, waits, needYou, onOpen }: { operation: Operation | null; step: RunningStep | null; titles: Record<string, string>; waits: boolean; needYou: number; onOpen: () => void }) {
  if (!operation) return <div className="status-pill idle" role="status"><i />{t("Idle")}</div>;
  const now = step && titles[step.id] ? tx(titles[step.id]) : null;
  const label = tx(operation.label);
  const doing = now ? (waits ? t("Waiting on Microsoft: {step}", { step: now }) : t("Now: {step}", { step: now })) : null;
  const yours = needYou > 0 ? t("{count} step(s) need you", { count: needYou }) : null;
  return <button className="status-pill working" onClick={onOpen} title={t("Open the running operation")} aria-label={sentences([label, doing, yours].filter(Boolean).join(". ") + ".", t("Open it"))}>
    <i />{label}{doing && <span>{doing}</span>}{yours && <b className="pill-turn">{yours}</b>}
  </button>;
}

/** The steps behind the run's long wait: the VM build and its Intune enrollment. */
const VM_WAIT_STEPS = ["session-host", "intune-enrollment"];

/** Shown on every page but Hydrate while a long lab operation runs, with its elapsed time. */
export function OperationBanner({ operation, step, titles, waits, needYou, onOpen }: { operation: Operation; step: RunningStep | null; titles: Record<string, string>; waits: boolean; needYou: string[]; onOpen: () => void }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 1000); return () => window.clearInterval(timer); }, []);
  const seconds = Math.max(0, Math.floor((now - Date.parse(operation.startedAt)) / 1000));
  const clock = (value: number) => `${Math.floor(value / 60)}:${String(value % 60).padStart(2, "0")}`;
  // The long wait is named only while it is the step under way: a run that
  // only sends signals or publishes the agent is a matter of minutes.
  const hint = operation.kind === "update" ? t("The app closes and opens again by itself in a moment. Lab runs wait until it is back.")
    : operation.kind === "hydrate" && step && VM_WAIT_STEPS.includes(step.id) ? t("Building the VM and waiting for Intune can take 30 to 40 minutes. You can switch pages; it keeps running.")
    : operation.kind === "portal" ? t("Sign in to the Defender window if it asks; the app then makes this change.") : t("You can switch pages; it keeps running.");
  const stepSeconds = step ? Math.max(0, Math.floor((now - step.since) / 1000)) : 0;
  const label = tx(operation.label);
  const stepTitle = step && titles[step.id] ? tx(titles[step.id]) : null;
  // The clocks tick every second: only the operation and its step are spoken.
  return <div className="notice running"><span className="orb-mini" aria-hidden="true" /><div>
    <span className="sr-only" role="status">{stepTitle ? (waits ? t("{operation}. Waiting on Microsoft: {step}", { operation: label, step: stepTitle }) : t("{operation}. Now: {step}", { operation: label, step: stepTitle })) : label}</span>
    <span aria-hidden="true"><T text="{operation}, {time} so far." operation={<strong>{label}</strong>} time={clock(seconds)} />{stepTitle && <> {waits
      ? <T text="Waiting on Microsoft: {step} ({time})." step={<strong>{stepTitle}</strong>} time={clock(stepSeconds)} />
      : <T text="Now: {step} ({time})." step={<strong>{stepTitle}</strong>} time={clock(stepSeconds)} />}</>}</span> {hint}
    {needYou.length > 0 && <div className="banner-turn" role="status"><Icon name="hand" size={14} /><span>{t("{count} step(s) wait for you while the run goes on: {names}.", { count: needYou.length, names: needYou.map(id => titles[id] ? tx(titles[id]) : id).join(", ") })}</span> <button className="button small ghost" onClick={onOpen}>{t("Open Hydrate")}</button></div>}
  </div></div>;
}
