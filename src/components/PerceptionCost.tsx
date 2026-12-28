import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t, tx } from "../i18n";
import { Icon, engineError, openLink } from "../ui";
import { KeyText } from "./KeyText";
import { useKept } from "../kept";
import { More, UpdatedAt } from "./PageParts";
import type { LabProfile, PerceptionCost } from "../types";

const money = (amount: number, currency: string) => `${amount.toFixed(2)} ${currency}`;

export function CostView({ cost }: { cost: PerceptionCost }) {
  if (cost.state !== "on") return <KeyText className="panel-copy" role="status">{tx(cost.summary)}</KeyText>;
  return <div role="status">
    <div className="cost-figure"><strong>{money(cost.perception, cost.currency)}</strong><span>{cost.found ? t("Perception, this month so far") : t("Perception, no charge in the data yet")}</span></div>
    <KeyText className="panel-copy">{tx(cost.summary)} {t("Other charges in the same resource group: {amount}.", { amount: money(cost.other, cost.currency) })}</KeyText>
    {cost.lines.length > 0 && <ul className="usage-lines">
      {cost.lines.map((line, index) => <li key={index} className={line.perception ? "perception" : ""}>
        <span>{money(line.amount, cost.currency)}</span><span>{line.service || t("Other")}{line.perception ? " (Perception)" : ""}</span><code>{line.resource.split("/").pop()}</code>
      </li>)}
    </ul>}
    <KeyText className="field-hint">{t("Cost Management data is usually 8 to 24 hours behind, and this month's figures can change until the invoice closes.")}</KeyText>
  </div>;
}

/** Overview > Perception cost this month: read from Cost Management, never changed. */
export function PerceptionCostPanel({ lab, signedIn, onError }: { lab: LabProfile; signedIn: boolean; onError: (value: unknown) => void }) {
  // Still there when you come back to the page.
  const [kept, setCost] = useKept<PerceptionCost>(`cost.${lab.labId}`);
  const cost = kept?.value ?? null;
  const [failed, setFailed] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function check() {
    setBusy(true); setFailed(null);
    try { setCost(await invoke<PerceptionCost>("perception_cost", { labId: lab.labId })); } catch (value) { setCost(null); setFailed(engineError(value)); } finally { setBusy(false); }
  }

  return <section className="panel form-panel">
    <div className="panel-title"><span className="brand-chip"><Icon name="billing" size={20} /></span><h2>{t("Perception cost this month")}</h2></div>
    <KeyText className="panel-copy">{t("What Perception has cost this month so far, read from Azure. Nothing is changed.")}</KeyText>
    <More>{t("Read from Cost Management in the resource group where Perception pay-as-you-go bills. The Defender portal's Cost & usage page reads the billing account, which Microsoft's internal billing accounts refuse; the resource group's costs can be read wherever your account may read that group. This only reads: it changes nothing of Perception's billing.")}</More>
    {kept && <><UpdatedAt at={kept.at} reading={busy} /><CostView cost={kept.value} /></>}
    {failed && <KeyText className="guide-note" role="alert">{tx(failed)}</KeyText>}
    <div className="form-actions">
      <button className="button" type="button" onClick={() => void check()} disabled={!signedIn || busy}><Icon name={busy ? "refresh" : "billing"} size={14} spin={busy} />{cost ? t("Check again") : t("Check Perception cost")}</button>
      {cost?.portalUrl && <button className="button ghost" type="button" onClick={() => openLink(cost.portalUrl).catch(onError)}><Icon name="external" size={14} />{t("Open Cost analysis")}</button>}
    </div>
  </section>;
}
