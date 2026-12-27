import { useEffect, useRef, useState } from "react";
import { effectOf } from "../change-summary";
import { t, tx } from "../i18n";
import type { TenantQuestion } from "../lab-view";
import type { PlannedStep, StepState } from "../types";
import { Icon } from "../ui";
import { KeyText } from "./KeyText";

/** The steps of this run that change a setting for everyone in the tenant. */
export function tenantWideChanges(plan: PlannedStep[], states: Record<string, StepState> = {}): string[] {
  return plan.filter(step => step.tenantWide && effectOf(step, states) === "tenant_wide").map(step => step.info.title);
}

/**
 * Asked before a lab's first Hydrate in a tenant that looks like a production
 * one: what the app saw, what the run would change for everyone in it, and
 * the choice. Cancel has the focus, so Enter alone never starts a run here.
 */
export function TenantDialog({ question, plan, states, locked, onCancel, onConfirm, onError }: {
  question: TenantQuestion; plan: PlannedStep[]; states: Record<string, StepState>; locked: boolean;
  onCancel: () => void;
  /** Keeps the answer with the lab, then goes on with the run. */
  onConfirm: (domain: string) => Promise<void>;
  onError: (value: unknown) => void;
}) {
  const dialog = useRef<HTMLDialogElement | null>(null);
  const cancel = useRef<HTMLButtonElement | null>(null);
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    const element = dialog.current;
    const opener = document.activeElement as HTMLElement | null;
    if (element && !element.open) element.showModal?.();
    cancel.current?.focus();
    return () => { opener?.focus?.(); };
  }, []);
  const changes = tenantWideChanges(plan, states);

  async function confirm() {
    setSaving(true);
    try { await onConfirm(question.domain); } catch (value) { onError(value); } finally { setSaving(false); }
  }

  return <dialog ref={dialog} className="cost-dialog tenant-dialog" aria-labelledby="tenant-title" onCancel={event => { event.preventDefault(); if (!saving) onCancel(); }}>
    <div className="cost-head"><span className="cost-icon"><Icon name="warning" size={22} /></span>
      <h2 id="tenant-title">{t("Go on in {domain}?", { domain: question.domain })}</h2></div>
    <p>{t("This may be a production tenant. The app saw:")}</p>
    <ul className="tenant-lines">{question.signs.map(sign => <li key={sign}>{tx(sign)}</li>)}</ul>
    <p>{t("Hydrate adds lab users, groups and policies.")}{" "}{changes.length > 0 && t("It also changes these settings for everyone in the tenant:")}</p>
    {changes.length > 0 && <ul className="tenant-lines scroll">{changes.map(title => <li key={title}>{tx(title)}</li>)}</ul>}
    <KeyText className="field-hint">{t("Dehydrate removes the lab and asks which of these settings to undo. To use another tenant, choose Cancel, then Sign in again on Connect.")}</KeyText>
    <div className="dialog-actions">
      <button ref={cancel} className="button" onClick={onCancel} disabled={saving}>{t("Cancel")}</button>
      <button className="button primary" onClick={() => void confirm()} disabled={locked || saving}><Icon name={saving ? "refresh" : "play"} size={15} spin={saving} />{t("Go on in this tenant")}</button>
    </div>
  </dialog>;
}
