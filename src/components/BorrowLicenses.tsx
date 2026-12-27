import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t, tx } from "../i18n";
import { Icon, errorText } from "../ui";
import { KeyText } from "./KeyText";
import type { LabOptions, Lender, LicensePlan } from "../types";

/** What the box says about the seats: how many are free, how many the lab needs. */
export function seatsText(plan: LicensePlan): string {
  return t("Free {license} licenses: {free}. Lab users that need one: {need}.", { free: plan.free ?? 0, license: plan.name, need: plan.need.length });
}

/** The lenders shown first: the chosen ones, in the plan's order. */
export function chosenLenders(plan: LicensePlan, picked: string[]): Lender[] {
  return plan.lenders.filter(lender => picked.includes(lender.id));
}

/**
 * When too few licenses are free: who could lend one, and one confirmation.
 * In Lab options it is a checkbox saved with the options; on the Licenses
 * step it is a button that saves and checks again. Nothing is borrowed
 * until Hydrate runs, and Dehydrate gives the licenses back.
 */
export function BorrowLicenses({ labId, options, mode, locked, onLenders, onError }: {
  labId: string; options: LabOptions; mode: "options" | "step"; locked?: boolean;
  /** Saves the confirmed lenders (an empty list takes the confirmation back). */
  onLenders: (ids: string[]) => void | Promise<void>;
  onError: (value: unknown) => void;
}) {
  const [plan, setPlan] = useState<LicensePlan | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  // The license the plan was read for: another license's numbers are not shown.
  const [readFor, setReadFor] = useState("");
  const personas = options.personas.join(",");

  useEffect(() => {
    if (!options.licenseSkuId) { setPlan(null); return; }
    let current = true;
    // Ticking personas one after another reads the tenant once.
    const timer = window.setTimeout(() => {
      invoke<LicensePlan>("license_plan", { labId, options }).then(read => {
        if (current) { setPlan(read); setFailed(null); setReadFor(options.licenseSkuId); }
      }).catch(value => { if (current) { setPlan(null); setFailed(String(value)); setReadFor(options.licenseSkuId); } });
    }, 500);
    return () => { current = false; window.clearTimeout(timer); };
    // Only the license and the personas change the count; the lenders are picked in the box.
  }, [labId, options.licenseSkuId, personas]);

  if (options.licenseSkuId && readFor !== options.licenseSkuId) return <p className="field-hint working-now" role="status"><Icon name="refresh" size={16} spin /> {t("Counting the free licenses…")}</p>;
  if (failed) return <div className="notice turn"><Icon name="warning" size={17} /><KeyText as="div">{t("Could not count the free licenses ({error}). Hydrate still tries, and says what to do if a license is missing.", { error: errorText(failed) })}</KeyText></div>;
  if (!plan) return null;
  return <BorrowView plan={plan} saved={options.licenseLenders ?? []} mode={mode} locked={locked} onLenders={onLenders} onError={onError} />;
}

/** The box itself, for a plan already read. */
export function BorrowView({ plan, saved, mode, locked, onLenders, onError }: {
  plan: LicensePlan; saved: string[]; mode: "options" | "step"; locked?: boolean;
  onLenders: (ids: string[]) => void | Promise<void>;
  onError: (value: unknown) => void;
}) {
  const [picked, setPicked] = useState<string[]>(plan.chosen);
  const [saving, setSaving] = useState(false);
  useEffect(() => setPicked(plan.chosen), [plan]);

  if (plan.problem) return <div className="notice turn"><Icon name="warning" size={17} /><KeyText as="div">{tx(plan.problem)}</KeyText></div>;
  if (plan.short === 0) return null;
  if (plan.lendersError || plan.lenders.length < plan.short) return <div className="notice turn"><Icon name="warning" size={17} /><KeyText as="div">{tx(plan.message)}</KeyText></div>;

  const confirmed = picked.length >= plan.short && picked.slice(0, plan.short).every(id => saved.includes(id));
  const shown = chosenLenders(plan, picked);
  const enough = picked.length >= plan.short;

  async function save(ids: string[]) {
    setSaving(true);
    try { await onLenders(ids); } catch (value) { onError(value); } finally { setSaving(false); }
  }
  function toggle(id: string, on: boolean) {
    const next = on ? [...picked, id] : picked.filter(item => item !== id);
    setPicked(next);
    // A confirmation follows the users it names.
    if (mode === "options" && confirmed) void save(next.length >= plan.short ? next : []);
  }

  return <div className="notice turn borrow-box">
    <Icon name="people" size={17} />
    <KeyText as="div">
      <strong>{plan.short === 1 ? t("Borrow 1 license from a sample user") : t("Borrow {count} licenses from sample users", { count: plan.short })}</strong>
      <KeyText>{seatsText(plan)} {t("Your demo tenant gave the others to its sample users. The app can borrow {count} from these users when Hydrate runs, and Dehydrate gives them back. It never takes yours, an admin's, a guest's or one a group gives.", { count: plan.short })}</KeyText>
      <ul className="change-list">{shown.slice(0, plan.short).map(lender => <li key={lender.id}><strong>{lender.displayName}</strong> <code>{lender.upn}</code>{!lender.enabled && <em> {t("(sign-in blocked, so nobody uses it)")}</em>}</li>)}</ul>
      <KeyText className="field-hint">{tx(plan.note)}</KeyText>
      {plan.lenders.length > plan.short && <details className="undo-list"><summary>{t("Choose other users ({count} could lend one)", { count: plan.lenders.length })}</summary>
        {plan.lenders.map(lender => <label key={lender.id} className="check-line"><input type="checkbox" checked={picked.includes(lender.id)} disabled={locked || saving} onChange={event => toggle(lender.id, event.target.checked)} />
          <span>{lender.displayName} <code>{lender.upn}</code>{!lender.enabled && " " + t("(sign-in blocked)")}</span></label>)}
        {!enough && <KeyText className="field-hint">{t("Pick {more} more: the lab needs {count}.", { more: plan.short - picked.length, count: plan.short })}</KeyText>}
      </details>}
      {mode === "options"
        ? <label className="check-line"><input type="checkbox" checked={confirmed} disabled={locked || saving || !enough} onChange={event => void save(event.target.checked ? picked : [])} />{t("Yes, borrow these licenses for the lab")}</label>
        : <div className="form-actions">
          <button className="button primary small" onClick={() => void save(picked)} disabled={locked || saving || !enough}><Icon name={saving ? "refresh" : "check"} size={13} spin={saving} />{plan.short === 1 ? t("Borrow this license") : t("Borrow these {count} licenses", { count: plan.short })}</button>
        </div>}
    </KeyText>
  </div>;
}
