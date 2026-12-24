import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { dateLocale, sentences, t, tx } from "../i18n";
import { useConfirmFocus } from "../confirm-focus";
import { HuntingQueries } from "../HydratePage";
import { Icon, desktop, errorText, openLink } from "../ui";
import { AgentChips, TeamLegend } from "./AgentChip";
import { gapsUnread, type CommandResult, type LabGaps } from "../lab-view";
import type { LabProfile, Operation, Playbook, ScenarioView, SignalAlerts, WafView } from "../types";
import { ScenarioTree } from "./ScenarioTree";
import { IdentityPanel } from "./IdentityPanel";
import { ExposurePanel } from "./ExposurePanel";
import { ReadProblem } from "./PageParts";
import { ALERT_KINDS, STATES, playbookId, sortedPlaybooks } from "./scenario-states";

export { ALERT_KINDS, FINDING_STATES, STATES, playbookId, sortedFindings, sortedPlaybooks } from "./scenario-states";

/** Defender portal > Investigation & response > Alerts. */
export const ALERTS_URL = "https://security.microsoft.com/alerts";
/** The Defender portal: its Perception > Playbooks page has no address of its own. */
export const DEFENDER_URL = "https://security.microsoft.com/";

/** The scenario's resource group in the Azure portal. */
export function groupUrl(lab: LabProfile, group: string): string {
  return lab.subscriptionId ? `https://portal.azure.com/#@${lab.tenantId || lab.tenant}/resource/subscriptions/${lab.subscriptionId}/resourceGroups/${group}/overview` : "https://portal.azure.com/";
}

export function ScenariosPage({ lab, signedIn, operation, runOperation, focus, onFocused, onOptions, onSignIn, onError }: {
  lab: LabProfile;
  signedIn: boolean;
  operation: Operation | null;
  runOperation: (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
  /** A playbook chosen in Hydrate's tree, to show once the page opens. */
  focus?: string | null;
  onFocused?: () => void;
  onOptions: () => void;
  onSignIn: () => void;
  onError: (value: unknown) => void;
}) {
  const [view, setView] = useState<ScenarioView | null>(null);
  // The playbook row to bring into view and highlight for a moment.
  const [shown, setShown] = useState<{ name: string; at: number } | null>(() => focus ? { name: focus, at: Date.now() } : null);
  useEffect(() => { if (focus) onFocused?.(); }, [focus, onFocused]);
  useEffect(() => {
    if (!shown) return;
    const timer = window.setTimeout(() => setShown(null), 2400);
    return () => window.clearTimeout(timer);
  }, [shown]);
  // Why the lab's record could not be read.
  const [problem, setProblem] = useState<string | null>(null);
  const show = useCallback((name: string) => setShown({ name, at: Date.now() }), []);
  const [gapsFor, setGapsFor] = useState<LabGaps>({ labId: "", gaps: [] });
  const [asking, setAsking] = useState<"signals" | "reset" | null>(null);
  const question = useConfirmFocus<HTMLDivElement>(!!asking);
  const read = useCallback(() => {
    if (!desktop) return;
    invoke<ScenarioView>("scenario_view", { labId: lab.labId }).then(value => { setView(value); setProblem(null); }).catch(value => setProblem(errorText(value)));
  }, [lab.labId]);
  // Permissions the signals need that this tenant's lab app was set up without.
  useEffect(() => {
    if (!desktop || !signedIn) { setGapsFor({ labId: "", gaps: [] }); return; }
    const labId = lab.labId;
    let current = true;
    invoke<string[]>("lab_app_permission_gaps", { labId, page: "scenarios" })
      .then(found => { if (current) setGapsFor({ labId, gaps: found }); })
      // A read that could not tell says nothing: the notices that were showing for this lab stay.
      .catch(() => { if (current) setGapsFor(shown => gapsUnread(shown, labId)); });
    return () => { current = false; };
  }, [lab.labId, signedIn]);
  const gaps = gapsFor.labId === lab.labId ? gapsFor.gaps : [];
  // Read again when a run ends: it may have built the scenario or sent signals.
  const running = !!operation;
  useEffect(() => { if (!running) read(); }, [read, running, lab.options]);

  const chosen = !!lab.options?.perceptionScenarios;
  // Reset puts back what is there: what is not built (or Save cost removed) is Hydrate's to build, with its cost shown first.
  const built = !!view && view.resources.length > 0;
  const locked = running || !signedIn;
  const why = running ? t("Wait for the running operation to end.") : !signedIn ? t("Sign in on Connect first.") : undefined;

  async function run(action: "signals" | "reset") {
    setAsking(null);
    await runOperation(lab.labId, "hydrate", () => invoke("scenario_run", { labId: lab.labId, action }));
    read();
  }

  const heading = <><div className="page-heading"><div>
    <div className="kicker">{t("Perception scenarios")}</div>
    <h1>{t("Give Perception something to find.")}</h1>
    <p>{t("The lab sends test alerts and keeps a few Azure resources set up wrong on purpose, so Perception's playbooks have real input. Pick a ready playbook below, run it in the Defender portal, and give it the value shown.")}</p>
  </div></div>
    {problem && <ReadProblem text={problem} onAgain={read} />}
  </>;

  const waf = view?.waf && <WafPanel lab={lab} waf={view.waf} locked={locked} why={why} runOperation={runOperation} onDone={read} onError={onError} />;
  const exposure = lab.options?.easm && <ExposurePanel lab={lab} signedIn={signedIn} locked={locked} why={why} onSignIn={onSignIn} onError={onError} />;
  const identity = view?.identity && <IdentityPanel lab={lab} identity={view.identity} locked={locked} why={why} groupUrl={group => groupUrl(lab, group)} runOperation={runOperation} onDone={read} onError={onError} />;

  if (!chosen) return <>
    {heading}
    <div className="notice turn"><Icon name="hand" size={17} /><div>
      {t("Perception scenarios are off for this lab. Turn them on in Lab options, then choose Continue hydrating on Hydrate.")}
      {" "}<button className="button small" onClick={onOptions}>{t("Open Lab options")}</button>
    </div></div>
    {identity}
    {waf}
    {exposure}
    {view && <PlaybookList view={view} shown={shown} onError={onError} />}
  </>;

  return <>
    {heading}
    {!signedIn && <div className="notice turn"><Icon name="key" size={17} /><div>{t("Sign in on Connect to send signals or reset the scenario. The list below needs no sign-in.")}
      {" "}<button className="button small" onClick={onSignIn}>{t("Open Connect")}</button></div></div>}

    <section className="panel form-panel scenario-signals">
      <div className="panel-title"><span className="brand-chip"><Icon name="pulse" size={20} /></span><h2>{t("Signals for Perception")}</h2></div>
      <p className="panel-copy">{sentences(view?.signalsAt
        ? t("Last sent {time}.", { time: view.signalsAt })
        : t("Not sent yet. Hydrate sends them once the scenario is built."), view?.signals && tx(view.signals))}</p>
      {view?.signalProblems && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{sentences(t("Not everything in the last set went out."), tx(view.signalProblems))}</div></div>}
      {view?.resetUnfinished && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{t("The last reset of the scenario did not finish, so some findings may not be set up again yet. Choose Reset the scenario again, or Continue hydrating on Hydrate, to finish it.")}</div></div>}
      {view?.setUpUnfinished && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{t("The scenario is built, but the set-up of its web server did not run through, so the findings on the server are not there yet. Choose Continue hydrating on Hydrate to run the set-up again.")}</div></div>}
      {gaps.map((gap, index) => <div key={index} className="notice turn"><Icon name="key" size={17} /><div>{tx(gap)} <button className="button small ghost" onClick={onSignIn}>{t("Open Connect")}</button></div></div>)}
      <p className="panel-copy">{t("Each set raises a test alert on the lab VM, asks Defender for Cloud for sample alerts and mails you a harmless test phish to report in Outlook (Report > Report phishing). Alerts reach the Defender portal in about 10 minutes. Send a new set before each demo.")}</p>
      {asking && <div ref={question} tabIndex={-1} className="notice turn" role="alertdialog" aria-label={asking === "reset" ? t("Reset the scenario") : t("Send the signals again")}><Icon name="hand" size={17} /><div>
        {asking === "reset"
          ? t("Reset sets the scenario's findings up again, undoing any fix you or Perception made. What this subscription's Azure Policy does not allow stays not set up. It takes 5 to 15 minutes and costs nothing extra: the scenario's resources stay the ones you already pay for.")
          : t("This runs the detection test on the lab VM again (starting it if it is stopped), asks Defender for Cloud for new sample alerts and mails you a new test phish. It takes 2 to 5 minutes.")}
        <div className="form-actions">
          <button className="button primary small" onClick={() => run(asking)} disabled={locked}><Icon name={asking === "reset" ? "undo" : "play"} size={13} />{asking === "reset" ? t("Reset the scenario") : t("Send the signals again")}</button>
          <button className="button ghost small" onClick={() => setAsking(null)}>{t("Cancel")}</button>
        </div>
      </div></div>}
      <div className="form-actions">
        <button className="button primary" onClick={() => setAsking("signals")} disabled={locked || !!asking} title={why}><Icon name="play" size={15} />{t("Send the signals again")}</button>
        <button className="button" onClick={() => setAsking("reset")} disabled={locked || !!asking || !built} title={why ?? (built ? t("Sets the scenario's resources wrong again after someone fixed them") : t("The scenario is not built: choose Continue hydrating on Hydrate, which shows its monthly cost first."))}><Icon name="undo" size={15} />{t("Reset the scenario")}</button>
        <button className="button ghost" onClick={() => openLink(ALERTS_URL).catch(onError)}>{t("Open Defender alerts")}<Icon name="external" size={13} /></button>
        {view && <button className="button ghost" onClick={() => openLink(groupUrl(lab, view.resourceGroup)).catch(onError)}>{t("Open the scenario's resources")}<Icon name="external" size={13} /></button>}
      </div>
      {view?.signalsAt && <AlertsCheck key={view.signalsAt} labId={lab.labId} disabled={locked} why={why} />}
      {view && view.queries.length > 0 && <HuntingQueries queries={view.queries} open={false} onError={onError} />}
    </section>

    {identity}
    {waf}
    {exposure}
    {view && view.resources.length > 0 && <section className="panel form-panel"><ScenarioTree view={view} heading="h2" onPlaybook={show} /></section>}
    {view ? <PlaybookList view={view} shown={shown} onError={onError} /> : !problem && <div className="empty-state"><Icon name="refresh" size={24} spin /><span>{t("Reading the lab's record…")}</span></div>}
  </>;
}

/**
 * Juice Shop behind Azure Front Door's WAF: the host name Perception tests,
 * the policy its agent changes, and Reset WAF to put the policy back.
 */
export function WafPanel({ lab, waf, locked, why, runOperation, onDone, onError }: {
  lab: LabProfile; waf: WafView; locked: boolean; why?: string;
  runOperation: (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
  onDone: () => void; onError: (value: unknown) => void;
}) {
  const [asking, setAsking] = useState(false);
  const question = useConfirmFocus<HTMLDivElement>(asking);
  async function reset() {
    setAsking(false);
    await runOperation(lab.labId, "hydrate", () => invoke("scenario_run", { labId: lab.labId, action: "waf-reset" }));
    onDone();
  }
  return <section className="panel form-panel scenario-waf">
    <div className="panel-title"><span className="brand-chip"><Icon name="shield" size={20} /></span><h2>{t("Juice Shop behind Azure WAF")}</h2></div>
    <p className="panel-copy">{t("https://{host} reaches the second Juice Shop through Azure Front Door {tier} and its WAF policy {policy}. Compare it with your first Juice Shop: Perception's Protect web app playbook finds the same weaknesses here, and its Web App Risk Reduction Agent may change this policy to block them.", { host: waf.host, tier: waf.tier, policy: waf.policy })}</p>
    <p className="panel-copy">{t("Perception tests a host name only after you verify it: in Perception > Approved targets, add {host} and its _msft-verify TXT record.", { host: waf.host })}</p>
    {waf.resetUnfinished && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{t("The last Reset WAF did not finish, so the policy may not be back as it started yet. Choose Reset WAF again, or Continue hydrating on Hydrate, to finish it.")}</div></div>}
    {asking && <div ref={question} tabIndex={-1} className="notice turn" role="alertdialog" aria-label={t("Reset WAF")}><Icon name="hand" size={17} /><div>
      {t("Reset WAF puts policy {policy} back as it started: Detection mode, no custom rules. Rules that you or Perception's agent added are removed. Front Door and Juice Shop stay as they are. It takes 1 to 3 minutes and costs nothing extra.", { policy: waf.policy })}
      <div className="form-actions">
        <button className="button primary small" onClick={reset} disabled={locked}><Icon name="undo" size={13} />{t("Reset WAF")}</button>
        <button className="button ghost small" onClick={() => setAsking(false)}>{t("Cancel")}</button>
      </div>
    </div></div>}
    <div className="form-actions">
      <button className="button" onClick={() => setAsking(true)} disabled={locked || asking} title={why ?? t("Puts the WAF policy back as it started, after Perception's agent changed it")}><Icon name="undo" size={15} />{t("Reset WAF")}</button>
      <button className="button ghost" onClick={() => openLink(`https://${waf.host}`).catch(onError)}>{t("Open Juice Shop behind WAF")}<Icon name="external" size={13} /></button>
      <button className="button ghost" onClick={() => openLink(groupUrl(lab, waf.resourceGroup)).catch(onError)}>{t("Open Front Door and the WAF policy")}<Icon name="external" size={13} /></button>
    </div>
  </section>;
}

/** Perception scenarios > Check the alerts: which of the last set's alerts Defender shows yet. */
export function AlertsCheck({ labId, disabled, why }: { labId: string; disabled: boolean; why?: string }) {
  const [alerts, setAlerts] = useState<SignalAlerts | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  async function check() {
    setBusy(true); setProblem(null);
    try { setAlerts(await invoke<SignalAlerts>("scenario_alerts", { labId })); } catch (value) { setProblem(errorText(value)); } finally { setBusy(false); }
  }
  const time = (value: string) => new Date(value).toLocaleString(dateLocale(), { dateStyle: "medium", timeStyle: "short" });
  return <div className="alerts-check">
    <div className="form-actions">
      <button className="button small" onClick={check} disabled={disabled || busy} title={why ?? t("Asks Defender which alerts the last set raised so far. Changes nothing.")}><Icon name={busy ? "refresh" : "search"} size={13} spin={busy} />{busy ? t("Checking…") : t("Check the alerts")}</button>
    </div>
    {problem && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{problem}</div></div>}
    {alerts && <ul className="alerts-list" role="status">{alerts.kinds.map(item => <li key={item.kind}>
      <Icon name={item.count > 0 ? "check" : "hourglass"} size={13} /> <strong>{t(ALERT_KINDS[item.kind].name)}</strong>{": "}
      {item.count > 0
        ? (item.count === 1 ? t("1 alert") : t("{count} alerts", { count: item.count })) + (item.last ? " " + t("(newest {time})", { time: time(item.last) }) : "")
        : t(ALERT_KINDS[item.kind].wait)}
    </li>)}</ul>}
  </div>;
}

export function PlaybookList({ view, shown, onError }: { view: ScenarioView; shown?: { name: string; at: number } | null; onError: (value: unknown) => void }) {
  const ready = view.playbooks.filter(item => item.state === "ready").length;
  return <section className="panel form-panel">
    <div className="panel-title"><span className="brand-chip"><Icon name="agents" size={20} /></span><h2>{t("Perception's playbooks")}</h2></div>
    <p className="panel-copy">{sentences(t("{ready} of {total} playbooks have what they need in this lab.", { ready, total: view.playbooks.length }),
      t("In the Defender portal, choose Perception > Playbooks, then the playbook, then New session. Give it what it asks for and choose Start session; the run shows under Sessions."))}
      {" "}<button className="link-button" onClick={() => openLink(DEFENDER_URL).catch(onError)}>{t("Open the Defender portal")}<Icon name="external" size={13} /></button></p>
    <p className="tree-legend">{t("Agents, by Perception team:")} <TeamLegend /></p>
    <ul className="playbooks">{sortedPlaybooks(view.playbooks).map(item => <PlaybookRow key={item.name} item={item} shown={shown?.name === item.name ? shown.at : 0} />)}</ul>
  </section>;
}

/** `shown`: when the row was last chosen elsewhere (0: not chosen), to bring it into view. */
function PlaybookRow({ item, shown }: { item: Playbook; shown: number }) {
  const [copied, setCopied] = useState<"yes" | "no" | null>(null);
  const row = useRef<HTMLLIElement | null>(null);
  useEffect(() => {
    if (!shown || !row.current) return;
    const still = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    row.current.scrollIntoView?.({ behavior: still ? "auto" : "smooth", block: "center" });
    row.current.focus({ preventScroll: true });
  }, [shown]);
  const state = STATES[item.state];
  function copy() {
    if (!navigator.clipboard) { setCopied("no"); return; }
    navigator.clipboard.writeText(item.value).then(() => { setCopied("yes"); window.setTimeout(() => setCopied(null), 1500); }, () => setCopied("no"));
  }
  return <li ref={row} id={playbookId(item.name)} tabIndex={-1} className={`playbook ${item.state}${shown ? " shown" : ""}`}>
    <div className="playbook-head">
      {/* The Defender portal names its playbooks and agents in English. */}
      <strong lang="en">{item.name}</strong>
      <span className={`chip ${state.tone}`}><Icon name={state.icon} size={12} />{t(state.label)}</span>
    </div>
    <span className="playbook-input">{t("Asks for: {input}", { input: tx(item.input) })}</span>
    {item.agents.length > 0 && <AgentChips item={item} />}
    <p>{tx(item.how)}</p>
    {item.value && <div className="playbook-value">
      <code>{item.value}</code>
      <button className="button ghost small" onClick={copy}><Icon name="copy" size={13} />{copied === "yes" ? t("Copied") : t("Copy")}</button>
      {copied === "no" && <span role="status">{t("This computer did not allow copying. Select the value and copy it with Ctrl+C (Cmd+C on a Mac).")}</span>}
    </div>}
  </li>;
}
