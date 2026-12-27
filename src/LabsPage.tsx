import { useMemo, useRef, useState, type FormEvent } from "react";
import { useConfirmFocus } from "./confirm-focus";
import { invoke } from "@tauri-apps/api/core";
import { labLabel } from "./lab-view";
import { Icon, desktop, engineError } from "./ui";
import { KeyText } from "./components/KeyText";
import { JourneyRail } from "./components/JourneyRail";
import { areaProgress } from "./journey";
import { HOW_IT_WORKS, PRODUCT_SUBLINE, PRODUCT_TAGLINE } from "./copy/taglines";
import { t, tx } from "./i18n";
import type { BillablePreview, JournalEntry, LabProfile } from "./types";
import { BrandChip } from "./components/PageParts";

export function LabsPage({ labs, selected, busyLab, onChoose, onCreated, onForget, onError }: {
  labs: LabProfile[]; selected: string | null; busyLab: string | null; onChoose: (id: string) => void; onCreated: (lab: LabProfile) => void; onForget: (id: string) => Promise<string>; onError: (value: unknown) => void;
}) {
  const [tenant, setTenant] = useState("");
  const [busy, setBusy] = useState(false);
  // The lab being asked about, with what it still has in the tenant.
  const [forgetting, setForgetting] = useState<{ labId: string; left: number; usd: number; unread: boolean } | null>(null);
  // The lab whose record is being read for the question.
  const [reading, setReading] = useState<string | null>(null);
  // The Forget button is replaced by the question: after Keep, focus goes back to the new one.
  const forgetButtons = useRef<Record<string, HTMLButtonElement | null>>({});
  const askedLab = useRef<string | null>(null);
  const forgetReturn = useMemo(() => ({ get current() { return forgetButtons.current[askedLab.current ?? ""] ?? null; } }), []);
  // By the lab asked about: Forget on another card moves the question there, and focus with it.
  const forgetQuestion = useConfirmFocus<HTMLSpanElement>(forgetting?.labId ?? null, forgetReturn);
  const [forgetResult, setForgetResult] = useState<{ labId: string; text: string; failed: boolean } | null>(null);

  async function askForget(id: string) {
    askedLab.current = id;
    setForgetResult(null); setForgetting(null); setReading(id);
    const [entries, billable] = await Promise.allSettled([invoke<JournalEntry[]>("dehydrate_preview", { labId: id }), invoke<BillablePreview>("billable_preview", { labId: id })]);
    // Forget was chosen on another lab meanwhile: the question is that one's.
    if (askedLab.current !== id) return;
    setReading(null);
    setForgetting({
      labId: id,
      left: entries.status === "fulfilled" ? entries.value.length : 0,
      usd: billable.status === "fulfilled" ? billable.value.monthlyUsd : 0,
      unread: entries.status === "rejected" || billable.status === "rejected",
    });
  }

  async function forget(id: string) {
    setForgetting(null);
    try { setForgetResult({ labId: id, text: await onForget(id), failed: false }); }
    catch (value) { setForgetResult({ labId: id, text: engineError(value), failed: true }); }
  }

  async function create(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    try { onCreated(await invoke<LabProfile>("start_lab", { tenant: tenant.trim() })); setTenant(""); } catch (value) { onError(value); } finally { setBusy(false); }
  }

  return <>
    <section className="hero">
      <div className="hero-copy">
        <h1>{t(PRODUCT_TAGLINE)}</h1>
        <p>{t(PRODUCT_SUBLINE)}</p>
        <p>{t(HOW_IT_WORKS)}</p>
      </div>
      <JourneyRail areas={areaProgress(null, {}, null)} mode="showcase" />
    </section>

    {forgetResult && !forgetResult.failed && !labs.some(item => item.labId === forgetResult.labId) && <div className="notice success" role="status"><Icon name="check" size={17} /><KeyText as="div">{tx(forgetResult.text)}</KeyText>
      <button className="dismiss" onClick={() => setForgetResult(null)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button></div>}
    {labs.length > 0 && <>
      <h2 className="section-title">{t("Your labs")}</h2>
      <div className="lab-grid">{labs.map(item => <article key={item.labId} className={`panel lab-card ${item.labId === selected ? "active" : ""}`}>
        <div className="lab-card-top"><BrandChip brand="entra-id" icon="layers" /><span className="count-tag">{t("Lab {lab}", { lab: item.labId })}</span>{busyLab === item.labId && <span className="live-tag"><i />{t("Running")}</span>}</div>
        <h3>{labLabel(item)}</h3>
        <dl className="mini-facts">
          <dt>{t("Tenant")}</dt><dd>{item.tenantId || item.tenant}</dd>
          <dt>{t("Sign-in app")}</dt><dd>{item.clientId ? t("Ready") : t("Not set up yet")}</dd>
          <dt>{t("Subscription")}</dt><dd>{item.subscriptionName || item.subscriptionId || t("Not chosen yet")}</dd>
          {item.continuedFrom && <><dt>{t("Continued from")}</dt><dd>{item.continuedFrom}</dd></>}
        </dl>
        <div className="form-actions"><button className="button primary small" onClick={() => onChoose(item.labId)}>{t("Open lab")}<Icon name="arrow" size={13} /></button>
          {forgetting?.labId === item.labId
            ? <span ref={forgetQuestion} tabIndex={-1} className="inline-confirm" role="alertdialog" aria-label={t("Forget")}><KeyText as="span" className="field-hint">{forgetting.unread
                ? t("Forget it on this computer? Nothing in the tenant changes. The app could not read what the lab made there, so something may stay and cost money: Dehydrate first to remove it, or add the tenant again later to continue the lab.")
                : forgetting.left === 0
                ? t("Forget it on this computer? Nothing in the tenant changes.")
                : forgetting.usd > 0
                  ? t("Forget it on this computer? Nothing in the tenant changes: what the lab made ({count} changes on record) stays there, about US${amount} a month. Dehydrate first to remove it, or add the tenant again later to continue the lab.", { count: forgetting.left, amount: forgetting.usd })
                  : t("Forget it on this computer? Nothing in the tenant changes: what the lab made ({count} changes on record) stays there. Dehydrate first to remove it, or add the tenant again later to continue the lab.", { count: forgetting.left })}</KeyText>
              <button className="button small danger" onClick={() => forget(item.labId)}>{forgetting.left === 0 && !forgetting.unread ? t("Forget") : t("Forget anyway")}</button><button className="button ghost small" onClick={() => setForgetting(null)}>{t("Keep")}</button></span>
            : <button ref={element => { forgetButtons.current[item.labId] = element; }} className="button ghost small" onClick={() => askForget(item.labId)} disabled={busyLab === item.labId || reading === item.labId} title={busyLab === item.labId ? t("The lab is running. Stop it or wait for it to finish first.") : t("Removes this lab from the list on this computer only. Nothing in the tenant changes.")}>{t("Forget")}</button>}
        </div>
        {forgetResult?.labId === item.labId && <div className={`notice ${forgetResult.failed ? "error" : ""}`} role="status"><Icon name={forgetResult.failed ? "warning" : "info"} size={17} /><KeyText as="div">{tx(forgetResult.text)}</KeyText></div>}
      </article>)}</div>
    </>}
    <form className="panel form-panel add-lab" onSubmit={create}>
      <div className="panel-title"><Icon name="plus" size={19} /><h2>{labs.length ? t("Add another lab tenant") : t("Add your lab tenant")}</h2></div>
      <label className="field">{t("Tenant ID or verified domain")}<input value={tenant} onChange={event => setTenant(event.target.value)} placeholder="contoso-lab.onmicrosoft.com" autoComplete="off" autoCapitalize="none" spellCheck={false} required disabled={busy} />
        <KeyText as="span" className="field-hint">{t("The Microsoft 365 test tenant you were given for demos (a CDX or diamond tenant), for example contoso-lab.onmicrosoft.com. Not the tenant of your everyday work account. You must be a Global Administrator (the top admin role) there.")}</KeyText></label>
      <div className="form-actions"><button className="button primary" type="submit" disabled={!desktop || busy || !tenant.trim()}><Icon name={busy ? "refresh" : "arrow"} size={15} spin={busy} />{t("Add lab")}</button></div>
    </form>
  </>;
}
