import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { blockedReason, shownMessage } from "../lab-view";
import { useLabStatus } from "../lab-reads";
import { Icon, engineError, readableDate } from "../ui";
import { KeyText } from "./KeyText";
import { BrandIcon, STEP_BRAND } from "../brand/icons";
import { T, mark, t, tx } from "../i18n";
import { ReadProblem } from "./PageParts";
import type { LabProfile, Operation, StepState } from "../types";

const stateLabels: Record<StepState, string> = {
  pending: mark("To do"), running: mark("Working"), done: mark("Done"), waiting_for_user: mark("Your turn"), failed: mark("Failed"), skipped: mark("Skipped"),
};

/** Under Hydrate: what each step last did on this lab, and the file for whoever helps you. Needs no sign-in. */
export function BuildRecord({ lab, titles, operation }: { lab: LabProfile; titles: Record<string, string>; operation: Operation | null }) {
  const { status, problem, read } = useLabStatus(lab, operation);
  return <>
    {problem && <ReadProblem text={tx(problem)} onAgain={() => void read()} />}
    {status && status.steps.length > 0 && <details className="check-group step-history" onToggle={event => { if (event.currentTarget.open) void read(); }}><summary className="check-group-title"><Icon name="history" size={15} /><h3>{t("Step history")}</h3><span>{t("{count} steps", { count: status.steps.length })}</span><Icon name="chevron" size={13} /></summary>
      {status.steps.map(step => <div key={step.stepId} className="history-row">
        <span className="history-icon">{STEP_BRAND[step.stepId] ? <BrandIcon name={STEP_BRAND[step.stepId]!} size={16} /> : <Icon name="sparkle" size={15} />}</span>
        {blockedReason(step) !== null
          ? <span className="badge state-waiting_for_user">{t("Blocked")}</span>
          : <span className={`badge state-${step.state}`}>{t(stateLabels[step.state])}</span>}<strong>{tx(titles[step.stepId] ?? step.stepId)}</strong><span>{tx(shownMessage(step.message))}</span><span className="timestamp">{readableDate(step.updatedAt)}</span></div>)}
    </details>}
    <Diagnostics labId={lab.labId} />
  </>;
}

function Diagnostics({ labId }: { labId: string }) {
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  async function save() {
    setBusy(true); setSaved(null); setProblem(null);
    try { setSaved(await invoke<string>("save_diagnostics", { labId })); } catch (value) { setProblem(engineError(value)); } finally { setBusy(false); }
  }
  return <section className="panel form-panel">
    <div className="panel-title"><Icon name="zip" size={19} /><h2>{t("Something went wrong?")}</h2></div>
    <KeyText className="panel-copy">{t("Save diagnostics writes one zip with this lab's step states, its activity log and its settings to your Desktop (on a Mac, to a folder the app opens in Finder). It holds no passwords or tokens. Send it to whoever helps you.")}</KeyText>
    <div className="form-actions">
      <button className="button" onClick={save} disabled={busy}><Icon name={busy ? "refresh" : "zip"} size={14} spin={busy} />{t("Save diagnostics")}</button>
    </div>
    {saved && <div className="field-hint" role="status"><T text="Saved to {file}" file={<code>{saved}</code>} /></div>}
    {problem && <div className="notice turn" role="alert"><Icon name="warning" size={17} /><KeyText as="div">{tx(problem)}</KeyText></div>}
  </section>;
}
