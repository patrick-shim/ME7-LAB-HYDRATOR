import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { T, mark, t, tx } from "./i18n";
import { checksForScenario, countsForChecks, filterChecks, isUnverified, type StatusFilter } from "./readiness-view";
import type { CheckCategory, CheckStatus, ReadinessCheck, ScanReport, ScenarioId } from "./types";
import { Icon, openLink, readableDate, type IconName } from "./ui";
import { KeyText } from "./components/KeyText";
import { useKept } from "./kept";
import { BetaTag } from "./components/PageParts";

const scenarios: { id: ScenarioId; name: string; products: string; icon: IconName }[] = [
  { id: "managed_endpoint", name: mark("Managed Windows"), products: mark("Entra, Intune and Defender for Endpoint"), icon: "device" },
  { id: "local_ai", name: mark("Local AI governance"), products: mark("Global Secure Access, Purview, Foundry and Agent 365"), icon: "agent" },
  { id: "security_operations", name: mark("Security investigation"), products: mark("Sentinel, Log Analytics and Perception"), icon: "search" },
];

const categories: { id: CheckCategory; name: string; icon: IconName }[] = [
  { id: "licenses", name: mark("Licenses & service plans"), icon: "license" },
  { id: "roles", name: mark("Roles & permissions"), icon: "key" },
  { id: "connectors", name: mark("Connectors & service configuration"), icon: "connector" },
  { id: "payg", name: mark("Pay-as-you-go settings"), icon: "billing" },
];

const statuses: Record<CheckStatus, { label: string; icon: IconName }> = {
  ready: { label: mark("Detected"), icon: "check" },
  missing: { label: mark("Missing"), icon: "cross" },
  permission_required: { label: mark("Permission needed"), icon: "key" },
  manual_check: { label: mark("Verify in portal"), icon: "external" },
  unknown: { label: mark("Not verified"), icon: "help" },
  not_applicable: { label: mark("Not applicable"), icon: "info" },
};

/** The checks that read a Microsoft Graph beta address, and which preview feature it is. */
const BETA_CHECKS: Record<string, string[]> = {
  "connector-gsa": ["Global Secure Access settings"],
  "connector-mdm": ["Intune automatic enrollment settings"],
};

export function CheckRow({ check, openLink }: { check: ReadinessCheck; openLink: (url: string) => void }) {
  const status = statuses[check.status] ?? statuses.unknown;
  return <details className="check-row">
    <summary>
      <span className={`status-icon ${check.status}`}><Icon name={status.icon} size={18} /></span>
      <div><div className="check-title">{tx(check.title)}<BetaTag names={BETA_CHECKS[check.id] ?? []} /></div><KeyText as="div" className="check-description">{tx(check.summary)}</KeyText></div>
      <span className={`status-label ${check.status}`}>{t(status.label)}</span>
      <span className="chevron"><Icon name="chevron" size={13} /></span>
    </summary>
    <div className="check-expanded">
      <dl>
        <dt>{t("Evidence")}</dt><dd>{check.evidence.length ? check.evidence.map((line, index) => <div key={index}>{tx(line)}</div>) : t("No conclusive evidence was returned for this check.")}</dd>
        {check.remediation && <><dt>{t("Next step")}</dt><dd>{tx(check.remediation)}</dd></>}
        {check.requiredPermissions.length > 0 && <><dt>{t("Read permissions")}</dt><dd>{check.requiredPermissions.join(", ")}</dd></>}
        <dt>{t("Used by")}</dt><dd>{check.scenarios.map(id => { const name = scenarios.find(scenario => scenario.id === id)?.name; return name ? t(name) : id; }).join(t(", "))}</dd>
      </dl>
      <div className="check-links">
        {check.portalUrl && <button className="button inline-link" onClick={() => openLink(check.portalUrl)}>{t("Open Microsoft portal")} <Icon name="external" size={12} /></button>}
        {check.sourceUrl && <button className="button inline-link" onClick={() => openLink(check.sourceUrl)}>{t("Read documentation")} <Icon name="external" size={12} /></button>}
      </div>
    </div>
  </details>;
}

/** Read-only readiness scan for the signed-in lab tenant and its subscription. */
export function ReadinessPanel({ tenantId, subscriptionId, onError }: { tenantId: string; subscriptionId: string; onError: (value: unknown) => void }) {
  // Still there when you come back to the page; it says when it was scanned.
  const [kept, setReport] = useKept<ScanReport>(`readiness.${tenantId} ${subscriptionId}`);
  const report = kept?.value ?? null;
  const [busy, setBusy] = useState(false);
  const [scenario, setScenario] = useState<ScenarioId | "all">("all");
  const [filter, setFilter] = useState<StatusFilter>("all");

  async function scan() {
    setBusy(true);
    try {
      const result = await invoke<ScanReport>("scan_readiness", { subscriptionId: subscriptionId || null });
      if (result.tenantId !== tenantId) throw new Error(t("The scan returned a different tenant. Sign out and reconnect before scanning again."));
      setReport(result);
    } catch (value) { onError(value); }
    finally { setBusy(false); }
  }

  const scopedChecks = checksForScenario(report?.checks ?? [], scenario);
  const counts = countsForChecks(scopedChecks);
  const visibleChecks = filterChecks(scopedChecks, filter);
  const open = (url: string) => { openLink(url).catch(value => onError(value)); };
  const filters: [StatusFilter, string][] = [["all", t("All findings")], ["missing", t("Missing")], ["unverified", t("Need verification")], ["ready", t("Detected")]];

  return <>
    <section className="panel form-panel">
      <div className="panel-title"><span className="brand-chip"><Icon name="layers" size={20} /></span><h2>{t("This tenant")}</h2></div>
      <KeyText className="panel-copy">{t("Reads which licenses, roles, connectors and pay-as-you-go settings the tenant already has. Nothing is changed.")}</KeyText>
      <div className="form-actions"><button className="button" onClick={scan} disabled={busy}><Icon name="refresh" size={16} spin={busy} />{busy ? t("Scanning tenant…") : report ? t("Run scan again") : t("Run readiness scan")}</button></div>
    </section>
    {report && <>
    <div className="scan-topline"><h2 id="findings-heading">{t("Readiness findings")}</h2><div className="timestamp"><Icon name="clock" size={13} />{t("Last scanned {when}", { when: readableDate(report.scannedAt) })}</div></div>
    <div className="scenario-grid" aria-label={t("Filter by learning path")}>{scenarios.map(item => {
      const checks = (report?.checks ?? []).filter(check => check.scenarios.includes(item.id));
      const missing = checks.filter(check => check.status === "missing").length;
      const unverified = checks.filter(isUnverified).length;
      return <button key={item.id} className={`scenario-card ${scenario === item.id ? "active" : ""}`} onClick={() => setScenario(previous => previous === item.id ? "all" : item.id)} aria-pressed={scenario === item.id}><div className="scenario-card-top"><span className="scenario-icon"><Icon name={item.icon} size={20} /></span><span className="count-tag">{!report ? t("In scope") : checks.length === 1 ? t("1 check") : t("{count} checks", { count: checks.length })}</span></div><h3>{t(item.name)}</h3><p className="scenario-products">{t(item.products)}</p><div className="scenario-foot">{report ? <><span><T text="{count} missing" count={<strong>{missing}</strong>} /></span><span><T text="{count} need verification" count={<strong>{unverified}</strong>} /></span></> : <span className="not-scanned">{t("Waiting for the first scan")}</span>}</div></button>;
    })}</div>
    <section aria-labelledby="findings-heading" aria-busy={busy}>
        {report.warnings.map((warning, index) => <div className="notice" key={index}><Icon name="info" size={17} /><KeyText as="div">{tx(warning)}</KeyText></div>)}
        <div className="summary-strip"><div className="summary-stat"><span className="status-icon ready"><Icon name="check" size={15} /></span><T text="{count} detected" count={<strong>{counts.ready}</strong>} /></div><div className="summary-stat"><span className="status-icon missing"><Icon name="cross" size={15} /></span><T text="{count} missing" count={<strong>{counts.missing}</strong>} /></div><div className="summary-stat"><Icon name="help" size={15} /><T text="{count} need verification" count={<strong>{counts.unverified}</strong>} /></div><div className="summary-stat"><T text="{count} checks in view" count={<strong>{counts.all}</strong>} /></div></div>
        <div className="filter-row"><div className="filter-tabs" aria-label={t("Filter findings")}>{filters.map(([id, label]) => <button key={id} className={`filter-tab ${filter === id ? "active" : ""}`} aria-pressed={filter === id} onClick={() => setFilter(id)}>{label}<span className="filter-count">{counts[id]}</span></button>)}</div></div>
        {categories.map(category => {
          const checks = visibleChecks.filter(check => check.category === category.id);
          return checks.length ? <section className="check-group" key={category.id} aria-label={t(category.name)}><div className="check-group-title"><Icon name={category.icon} size={15} /><h3>{t(category.name)}</h3><span>{checks.length === 1 ? t("1 check") : t("{count} checks", { count: checks.length })}</span></div>{checks.map(check => <CheckRow key={check.id} check={check} openLink={open} />)}</section> : null;
        })}
        <KeyText className="scan-note">{t("“Detected” confirms a prerequisite visible to this scan. Missing items that the lab can fix appear in the hydration plan; licenses and pay-as-you-go billing are yours to provide.")}</KeyText>
    </section>
    </>}
  </>;
}
