import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { checksForScenario, countsForChecks, filterChecks, isUnverified, type StatusFilter } from "./readiness-view";
import type { CheckCategory, CheckStatus, ReadinessCheck, ScanReport, ScenarioId } from "./types";
import { Icon, errorText, openLink, readableDate, type IconName } from "./ui";

const scenarios: { id: ScenarioId; name: string; products: string; icon: IconName }[] = [
  { id: "managed_endpoint", name: "Managed Windows", products: "Entra, Intune and Defender for Endpoint", icon: "device" },
  { id: "local_ai", name: "Local AI governance", products: "Global Secure Access, Purview, Foundry and Agent 365", icon: "agent" },
  { id: "security_operations", name: "Security investigation", products: "Sentinel, Log Analytics and Perception", icon: "search" },
];

const categories: { id: CheckCategory; name: string; icon: IconName }[] = [
  { id: "licenses", name: "Licenses & service plans", icon: "license" },
  { id: "roles", name: "Roles & permissions", icon: "key" },
  { id: "connectors", name: "Connectors & service configuration", icon: "connector" },
  { id: "payg", name: "Pay-as-you-go settings", icon: "billing" },
];

const statuses: Record<CheckStatus, { label: string; icon: IconName }> = {
  ready: { label: "Detected", icon: "check" },
  missing: { label: "Missing", icon: "cross" },
  permission_required: { label: "Permission needed", icon: "key" },
  manual_check: { label: "Verify in portal", icon: "external" },
  unknown: { label: "Not verified", icon: "help" },
  not_applicable: { label: "Not applicable", icon: "info" },
};

function CheckRow({ check, openLink }: { check: ReadinessCheck; openLink: (url: string) => void }) {
  const status = statuses[check.status] ?? statuses.unknown;
  return <details className="check-row">
    <summary>
      <span className={`status-icon ${check.status}`}><Icon name={status.icon} size={18} /></span>
      <div><div className="check-title">{check.title}</div><div className="check-description">{check.summary}</div></div>
      <span className={`status-label ${check.status}`}>{status.label}</span>
      <span className="chevron"><Icon name="chevron" size={13} /></span>
    </summary>
    <div className="check-expanded">
      <dl>
        <dt>Evidence</dt><dd>{check.evidence.length ? check.evidence.map((line, index) => <div key={index}>{line}</div>) : "No conclusive evidence was returned for this check."}</dd>
        {check.remediation && <><dt>Next step</dt><dd>{check.remediation}</dd></>}
        {check.requiredPermissions.length > 0 && <><dt>Read permissions</dt><dd>{check.requiredPermissions.join(", ")}</dd></>}
        <dt>Used by</dt><dd>{check.scenarios.map(id => scenarios.find(scenario => scenario.id === id)?.name ?? id).join(", ")}</dd>
      </dl>
      <div className="check-links">
        {check.portalUrl && <button className="button inline-link" onClick={() => openLink(check.portalUrl)}>Open Microsoft portal <Icon name="external" size={12} /></button>}
        {check.sourceUrl && <button className="button inline-link" onClick={() => openLink(check.sourceUrl)}>Read documentation <Icon name="external" size={12} /></button>}
      </div>
    </div>
  </details>;
}

/** Read-only readiness scan for the signed-in lab tenant and its subscription. */
export function ReadinessPanel({ tenantId, subscriptionId, onError }: { tenantId: string; subscriptionId: string; onError: (message: string) => void }) {
  const [report, setReport] = useState<ScanReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [scenario, setScenario] = useState<ScenarioId | "all">("all");
  const [filter, setFilter] = useState<StatusFilter>("all");

  async function scan() {
    setBusy(true);
    try {
      const result = await invoke<ScanReport>("scan_readiness", { subscriptionId: subscriptionId || null });
      if (result.tenantId !== tenantId) throw new Error("The scan returned a different tenant. Sign out and reconnect before scanning again.");
      setReport(result);
    } catch (value) { onError(errorText(value)); }
    finally { setBusy(false); }
  }

  const scopedChecks = checksForScenario(report?.checks ?? [], scenario);
  const counts = countsForChecks(scopedChecks);
  const visibleChecks = filterChecks(scopedChecks, filter);
  const open = (url: string) => { openLink(url).catch(value => onError(errorText(value))); };

  return <>
    <div className="page-actions inline"><button className="button primary" onClick={scan} disabled={busy}><Icon name="refresh" size={16} spin={busy} />{busy ? "Scanning tenant…" : report ? "Run scan again" : "Run readiness scan"}</button></div>
    <h2 className="section-title">Three paths, one shared foundation</h2>
    <div className="scenario-grid" aria-label="Filter by learning path">{scenarios.map(item => {
      const checks = (report?.checks ?? []).filter(check => check.scenarios.includes(item.id));
      const missing = checks.filter(check => check.status === "missing").length;
      const unverified = checks.filter(isUnverified).length;
      return <button key={item.id} className={`scenario-card ${scenario === item.id ? "active" : ""}`} onClick={() => setScenario(previous => previous === item.id ? "all" : item.id)} aria-pressed={scenario === item.id}><div className="scenario-card-top"><span className="scenario-icon"><Icon name={item.icon} size={20} /></span><span className="count-tag">{report ? `${checks.length} checks` : "In scope"}</span></div><h3>{item.name}</h3><p className="scenario-products">{item.products}</p><div className="scenario-foot">{report ? <><span><strong>{missing}</strong> missing</span><span><strong>{unverified}</strong> need verification</span></> : <span className="not-scanned">Waiting for the first scan</span>}</div></button>;
    })}</div>
    <section aria-labelledby="findings-heading" aria-busy={busy}>
      <div className="scan-topline"><h2 id="findings-heading">Readiness findings</h2><div className="timestamp"><Icon name="clock" size={13} />{report ? `Last scanned ${readableDate(report.scannedAt)}` : "Not scanned yet"}</div></div>
      {report && <>
        {report.warnings.map((warning, index) => <div className="notice" key={index}><Icon name="info" size={17} /><div>{warning}</div></div>)}
        <div className="summary-strip"><div className="summary-stat"><span className="status-icon ready"><Icon name="check" size={15} /></span><strong>{counts.ready}</strong>detected</div><div className="summary-stat"><span className="status-icon missing"><Icon name="cross" size={15} /></span><strong>{counts.missing}</strong>missing</div><div className="summary-stat"><Icon name="help" size={15} /><strong>{counts.unverified}</strong>need verification</div><div className="summary-stat"><strong>{counts.all}</strong>checks in view</div></div>
        <div className="filter-row"><div className="filter-tabs" aria-label="Filter findings">{([ ["all", "All findings"], ["missing", "Missing"], ["unverified", "Need verification"], ["ready", "Detected"] ] as [StatusFilter, string][]).map(([id, label]) => <button key={id} className={`filter-tab ${filter === id ? "active" : ""}`} aria-pressed={filter === id} onClick={() => setFilter(id)}>{label}<span className="filter-count">{counts[id]}</span></button>)}</div></div>
        {categories.map(category => {
          const checks = visibleChecks.filter(check => check.category === category.id);
          return checks.length ? <section className="check-group" key={category.id} aria-label={category.name}><div className="check-group-title"><Icon name={category.icon} size={15} /><h3>{category.name}</h3><span>{checks.length} {checks.length === 1 ? "check" : "checks"}</span></div>{checks.map(check => <CheckRow key={check.id} check={check} openLink={open} />)}</section> : null;
        })}
        <p className="scan-note">“Detected” confirms a prerequisite visible to this scan. Missing items that the lab can fix appear in the hydration plan; licenses and pay-as-you-go billing are yours to provide.</p>
      </>}
      {!report && <div className="empty-state"><div className="empty-icon"><Icon name="grid" size={29} /></div><h3>Optional, read-only check</h3><p>See which licenses, roles, connectors and pay-as-you-go settings are already present before you hydrate. Nothing is changed.</p></div>}
    </section>
  </>;
}
