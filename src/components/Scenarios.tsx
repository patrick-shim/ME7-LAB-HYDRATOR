import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { dateLocale, mark, sentences, t, tx } from "../i18n";
import { HuntingQueries } from "../HydratePage";
import { Icon, desktop, errorText, openLink, type IconName } from "../ui";
import type { CommandResult } from "../lab-view";
import type { LabProfile, Operation, Playbook, ScenarioFinding, ScenarioView, SignalAlerts } from "../types";

/** Defender portal > Investigation & response > Alerts. */
export const ALERTS_URL = "https://security.microsoft.com/alerts";
/** The Defender portal: its Perception > Playbooks page has no address of its own. */
export const DEFENDER_URL = "https://security.microsoft.com/";

/** The playbook states, in English: translated with t() where they are shown. */
const STATES: Record<Playbook["state"], { label: string; tone: string; icon: IconName }> = {
  ready: { label: mark("Ready"), tone: "ok", icon: "check" },
  partly: { label: mark("Partly"), tone: "turn", icon: "hand" },
  waiting: { label: mark("Waiting"), tone: "", icon: "hourglass" },
  unavailable: { label: mark("Not in this lab"), tone: "", icon: "cross" },
};

/** The finding states, in English: translated with t() where they are shown. */
const FINDING_STATES: Record<ScenarioFinding["state"], { label: string; tone: string; icon: IconName }> = {
  present: { label: mark("There to find"), tone: "ok", icon: "check" },
  fixed: { label: mark("Fixed"), tone: "turn", icon: "undo" },
  blocked: { label: mark("Not set up here"), tone: "", icon: "cross" },
};

/** The order the findings are listed in: what Defender can find first. */
const FINDING_ORDER: ScenarioFinding["state"][] = ["present", "fixed", "blocked"];

export function sortedFindings(list: ScenarioFinding[]): ScenarioFinding[] {
  return [...list].sort((a, b) => FINDING_ORDER.indexOf(a.state) - FINDING_ORDER.indexOf(b.state));
}

/** The order the playbooks are listed in: what you can run now comes first. */
const ORDER: Playbook["state"][] = ["ready", "partly", "waiting", "unavailable"];

export function sortedPlaybooks(list: Playbook[]): Playbook[] {
  return [...list].sort((a, b) => ORDER.indexOf(a.state) - ORDER.indexOf(b.state));
}

/** The scenario's resource group in the Azure portal. */
export function groupUrl(lab: LabProfile, group: string): string {
  return lab.subscriptionId ? `https://portal.azure.com/#@${lab.tenantId || lab.tenant}/resource/subscriptions/${lab.subscriptionId}/resourceGroups/${group}/overview` : "https://portal.azure.com/";
}

export function ScenariosPage({ lab, signedIn, operation, runOperation, onOptions, onSignIn, onError }: {
  lab: LabProfile;
  signedIn: boolean;
  operation: Operation | null;
  runOperation: (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
  onOptions: () => void;
  onSignIn: () => void;
  onError: (value: unknown) => void;
}) {
  const [view, setView] = useState<ScenarioView | null>(null);
  const [gaps, setGaps] = useState<string[]>([]);
  const [asking, setAsking] = useState<"signals" | "reset" | null>(null);
  const read = useCallback(() => {
    if (!desktop) return;
    invoke<ScenarioView>("scenario_view", { labId: lab.labId }).then(setView).catch(onError);
  }, [lab.labId, onError]);
  // Permissions the signals need that this tenant's lab app was set up without.
  useEffect(() => {
    if (!desktop || !signedIn) { setGaps([]); return; }
    invoke<string[]>("lab_app_permission_gaps", { labId: lab.labId, page: "scenarios" }).then(setGaps).catch(() => setGaps([]));
  }, [lab.labId, signedIn]);
  // Read again when a run ends: it may have built the scenario or sent signals.
  const running = !!operation;
  useEffect(() => { if (!running) read(); }, [read, running, lab.options]);

  const chosen = !!lab.options?.perceptionScenarios;
  const locked = running || !signedIn;
  const why = running ? t("Wait for the running operation to end.") : !signedIn ? t("Sign in on Connect first.") : undefined;

  async function run(action: "signals" | "reset") {
    setAsking(null);
    await runOperation(lab.labId, "hydrate", () => invoke("scenario_run", { labId: lab.labId, action }));
    read();
  }

  const heading = <div className="page-heading"><div>
    <div className="kicker">{t("Perception scenarios")}</div>
    <h1>{t("Give Perception something to find.")}</h1>
    <p>{t("The lab sends test alerts and keeps a few Azure resources set up wrong on purpose, so Perception's playbooks have real input. Pick a ready playbook below, run it in the Defender portal, and give it the value shown.")}</p>
  </div></div>;

  if (!chosen) return <>
    {heading}
    <div className="notice turn"><Icon name="hand" size={17} /><div>
      {t("Perception scenarios are off for this lab. Turn them on in Lab options, then choose Continue hydrating on Hydrate.")}
      {" "}<button className="button small" onClick={onOptions}>{t("Open Lab options")}</button>
    </div></div>
    {view && <PlaybookList view={view} onError={onError} />}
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
      {gaps.map((gap, index) => <div key={index} className="notice turn"><Icon name="key" size={17} /><div>{tx(gap)} <button className="button small ghost" onClick={onSignIn}>{t("Open Connect")}</button></div></div>)}
      <p className="panel-copy">{t("Each set raises a test alert on the lab VM, asks Defender for Cloud for sample alerts and mails you a harmless test phish to report in Outlook (Report > Report phishing). Alerts reach the Defender portal in about 10 minutes. Send a new set before each demo.")}</p>
      {asking && <div className="notice turn" role="alertdialog" aria-label={asking === "reset" ? t("Reset the scenario") : t("Send the signals again")}><Icon name="hand" size={17} /><div>
        {asking === "reset"
          ? t("Reset sets the scenario's findings up again, undoing any fix you or Perception made. What this subscription's Azure Policy does not allow stays not set up. It takes 5 to 15 minutes and costs nothing extra.")
          : t("This runs the detection test on the lab VM again (starting it if it is stopped), asks Defender for Cloud for new sample alerts and mails you a new test phish. It takes 2 to 5 minutes.")}
        <div className="form-actions">
          <button className="button primary small" onClick={() => run(asking)} disabled={locked}><Icon name={asking === "reset" ? "undo" : "play"} size={13} />{asking === "reset" ? t("Reset the scenario") : t("Send the signals again")}</button>
          <button className="button ghost small" onClick={() => setAsking(null)}>{t("Cancel")}</button>
        </div>
      </div></div>}
      <div className="form-actions">
        <button className="button primary" onClick={() => setAsking("signals")} disabled={locked || !!asking} title={why}><Icon name="play" size={15} />{t("Send the signals again")}</button>
        <button className="button" onClick={() => setAsking("reset")} disabled={locked || !!asking} title={why ?? t("Sets the scenario's resources wrong again after someone fixed them")}><Icon name="undo" size={15} />{t("Reset the scenario")}</button>
        <button className="button ghost" onClick={() => openLink(ALERTS_URL).catch(onError)}>{t("Open Defender alerts")}<Icon name="external" size={13} /></button>
        {view && <button className="button ghost" onClick={() => openLink(groupUrl(lab, view.resourceGroup)).catch(onError)}>{t("Open the scenario's resources")}<Icon name="external" size={13} /></button>}
      </div>
      {view?.signalsAt && <AlertsCheck key={view.signalsAt} labId={lab.labId} disabled={locked} why={why} />}
      {view && view.queries.length > 0 && <HuntingQueries queries={view.queries} open={false} onError={onError} />}
    </section>

    {view && view.findings.length > 0 && <FindingList findings={view.findings} />}
    {view ? <PlaybookList view={view} onError={onError} /> : <div className="empty-state"><Icon name="refresh" size={24} spin /><span>{t("Reading the lab's record…")}</span></div>}
  </>;
}

/** What each kind of signal is, and how long Defender takes to raise its alert: in English, translated where shown. */
const ALERT_KINDS: Record<SignalAlerts["kinds"][number]["kind"], { name: string; wait: string }> = {
  endpoint: { name: mark("Endpoint detection test"), wait: mark("None yet. Defender for Endpoint raises it about 10 minutes after the set is sent.") },
  cloud: { name: mark("Defender for Cloud sample alerts"), wait: mark("None yet. They usually arrive within a few minutes.") },
  phish: { name: mark("Reported test phish"), wait: mark("None yet. Report the test phish in Outlook (Report > Report phishing): the alert comes 10 to 30 minutes later.") },
};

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

/** What the cloud scenario set up wrong, as the last run saw it. */
export function FindingList({ findings }: { findings: ScenarioFinding[] }) {
  const present = findings.filter(item => item.state === "present").length;
  const blocked = findings.filter(item => item.state === "blocked").length;
  return <section className="panel form-panel">
    <div className="panel-title"><span className="brand-chip"><Icon name="shield" size={20} /></span><h2>{t("What Defender for Cloud can find")}</h2></div>
    <p className="panel-copy">{sentences(t("{present} of {total} findings are there to find. Defender for Cloud lists them within a few hours of the build, and attack paths after its daily scan.", { present, total: findings.length }),
      blocked > 0 && t("The ones marked Not set up here are not allowed in this subscription, mostly by its Azure Policy; Perception works on the others."))}</p>
    <ul className="playbooks">{sortedFindings(findings).map(item => {
      const state = FINDING_STATES[item.state];
      return <li key={item.id} className={`playbook finding ${item.state}`}>
        <div className="playbook-head">
          <span>{tx(item.text)}</span>
          <span className={`chip ${state.tone}`}><Icon name={state.icon} size={12} />{t(state.label)}</span>
        </div>
        {item.note && <p>{tx(item.note)}</p>}
      </li>;
    })}</ul>
  </section>;
}

export function PlaybookList({ view, onError }: { view: ScenarioView; onError: (value: unknown) => void }) {
  const ready = view.playbooks.filter(item => item.state === "ready").length;
  return <section className="panel form-panel">
    <div className="panel-title"><span className="brand-chip"><Icon name="agents" size={20} /></span><h2>{t("Perception's playbooks")}</h2></div>
    <p className="panel-copy">{sentences(t("{ready} of {total} playbooks have what they need in this lab.", { ready, total: view.playbooks.length }),
      t("In the Defender portal, choose Perception > Playbooks, then the playbook, then New session. Give it what it asks for and choose Start session; the run shows under Sessions."))}
      {" "}<button className="link-button" onClick={() => openLink(DEFENDER_URL).catch(onError)}>{t("Open the Defender portal")}<Icon name="external" size={13} /></button></p>
    <ul className="playbooks">{sortedPlaybooks(view.playbooks).map(item => <PlaybookRow key={item.name} item={item} />)}</ul>
  </section>;
}

function PlaybookRow({ item }: { item: Playbook }) {
  const [copied, setCopied] = useState<"yes" | "no" | null>(null);
  const state = STATES[item.state];
  function copy() {
    if (!navigator.clipboard) { setCopied("no"); return; }
    navigator.clipboard.writeText(item.value).then(() => { setCopied("yes"); window.setTimeout(() => setCopied(null), 1500); }, () => setCopied("no"));
  }
  return <li className={`playbook ${item.state}`}>
    <div className="playbook-head">
      {/* The Defender portal names its playbooks in English. */}
      <strong lang="en">{item.name}</strong>
      <span className={`chip ${state.tone}`}><Icon name={state.icon} size={12} />{t(state.label)}</span>
    </div>
    <span className="playbook-input">{t("Asks for: {input}", { input: tx(item.input) })}</span>
    <p>{tx(item.how)}</p>
    {item.value && <div className="playbook-value">
      <code>{item.value}</code>
      <button className="button ghost small" onClick={copy}><Icon name="copy" size={13} />{copied === "yes" ? t("Copied") : t("Copy")}</button>
      {copied === "no" && <span role="status">{t("This computer did not allow copying. Select the value and copy it with Ctrl+C (Cmd+C on a Mac).")}</span>}
    </div>}
  </li>;
}
