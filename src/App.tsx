import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { useEvent } from "./events";
import { HydratePage } from "./HydratePage";
import { ReadinessPanel } from "./ReadinessPanel";
import { labLabel, notificationTitle, operationOutcome, optionProblems, reachablePages, type CommandResult, type EndTone, type Page } from "./lab-view";
import { Icon, desktop, errorText, openLink, readableDate, type IconName } from "./ui";
import type { EdgeProfile,
  DesktopAccess, BillablePreview, TenantWideItem, Leftover,
  LogLine,
  Operation,
  ActiveSession,
  DehydrateReport,
  JournalEntry,
  LabOptions,
  LabProfile,
  LabStatus,
  LicenseSku,
  PersonaInfo,
  StepState,
  StepUpdate,
  Subscription,
  SubscriptionList,
} from "./types";

const pages: { id: Page; name: string; icon: IconName; caption: string }[] = [
  { id: "labs", name: "Labs", icon: "layers", caption: "Pick or add a tenant" },
  { id: "connect", name: "Connect", icon: "cloud", caption: "Tenant setup, sign-in, subscription" },
  { id: "readiness", name: "Readiness", icon: "grid", caption: "Optional read-only scan" },
  { id: "options", name: "Lab options", icon: "license", caption: "Region, VM, personas, budget" },
  { id: "hydrate", name: "Hydrate", icon: "play", caption: "Review the plan and build" },
  { id: "overview", name: "Lab overview", icon: "device", caption: "Personas, VM, access passes" },
  { id: "dehydrate", name: "Dehydrate", icon: "trash", caption: "Undo everything the lab made" },
];

/** Steps the app can finish in its own Defender window (see portal.rs). */
const stateLabels: Record<StepState, string> = {
  pending: "Pending", running: "Running", done: "Done", waiting_for_user: "Your turn", failed: "Failed", skipped: "Skipped", undone: "Undone",
};

/** Copies a pass and clears the clipboard after a minute if it still holds it,
 *  so it does not linger (Windows clipboard history may still keep a copy). */
function copySecret(value: string) {
  navigator.clipboard?.writeText(value).then(() => window.setTimeout(async () => {
    try { if ((await navigator.clipboard.readText()) === value) await navigator.clipboard.writeText(""); } catch { /* clipboard not readable: leave it */ }
  }, 60_000)).catch(() => undefined);
}

export default function App() {
  const [labs, setLabs] = useState<LabProfile[]>([]);
  const [labId, setLabId] = useState<string | null>(null);
  const [session, setSession] = useState<ActiveSession | null>(null);
  const [page, setPage] = useState<Page>("labs");
  const [error, setError] = useState<string | null>(null);

  const lab = labs.find(item => item.labId === labId) ?? null;
  const signedIn = !!session && !!lab && session.labId === lab.labId;
  const reachable = reachablePages(lab, signedIn);
  const fail = useCallback((value: unknown) => setError(errorText(value)), []);
  const [operation, setOperation] = useState<Operation | null>(null);
  useEvent<Operation | null>("operation", useCallback(next => setOperation(next), []));
  useEffect(() => { if (desktop) invoke<Operation | null>("current_operation").then(setOperation).catch(() => {}); }, []);

  // The live log and when each step started, kept here so they survive page changes.
  const [log, setLog] = useState<LogLine[]>([]);
  const [stepStarted, setStepStarted] = useState<Record<string, number>>({});
  const [titles, setTitles] = useState<Record<string, string>>({});
  useEffect(() => { if (desktop) invoke<{ id: string; title: string }[]>("step_catalog").then(list => setTitles(Object.fromEntries(list.map(item => [item.id, item.title])))).catch(() => {}); }, []);
  const addLog = useCallback((level: LogLine["level"], text: string) => setLog(previous => [...previous.slice(-499), { at: Date.now(), level, text }]), []);
  // What each step ended as during the current operation, so its outcome can be told on any page.
  const outcomes = useRef<Record<string, StepUpdate>>({});
  const [currentStep, setCurrentStep] = useState<{ id: string; since: number } | null>(null);
  const [ended, setEnded] = useState<{ tone: EndTone; text: string; items: string[]; labId: string; kind: Operation["kind"] } | null>(null);
  // The command behind the current operation, when this window started it, and what it returned.
  const command = useRef<{ labId: string; kind: Operation["kind"]; started: boolean; result: CommandResult | null } | null>(null);
  // The operation that just ended, until its outcome is known.
  const pendingEnd = useRef<Operation | null>(null);
  const [settled, setSettled] = useState(0);
  // The last Dehydrate or Save cost report, kept here so it survives page changes.
  const [cleanupReport, setCleanupReport] = useState<{ labId: string; report: DehydrateReport } | null>(null);

  const runOperation = useCallback(async (labId: string, kind: Operation["kind"], call: () => Promise<unknown>): Promise<CommandResult> => {
    const tracked = { labId, kind, started: false, result: null as CommandResult | null };
    command.current = tracked;
    if (kind === "dehydrate" || kind === "remove-billable") setCleanupReport(null);
    let result: CommandResult;
    try { result = { ok: true, value: await call() }; } catch (value) { result = { ok: false, error: errorText(value) }; }
    if (result.ok && (kind === "dehydrate" || kind === "remove-billable")) setCleanupReport({ labId, report: result.value as DehydrateReport });
    if (command.current === tracked) {
      tracked.result = result;
      if (tracked.started) setSettled(count => count + 1);
      else {
        // The operation never started (refused up front): say why right away.
        command.current = null;
        if (!result.ok) fail(result.error);
      }
    } else if (!result.ok) fail(result.error);
    return result;
  }, [fail]);
  useEvent<StepUpdate>("lab-progress", useCallback(update => {
    const title = titles[update.stepId] ?? update.stepId;
    outcomes.current[update.stepId] = update;
    if (update.state === "running") setCurrentStep(previous => previous?.id === update.stepId ? previous : { id: update.stepId, since: Date.now() });
    if (update.state === "running") setStepStarted(previous => previous[update.stepId] && Date.now() - previous[update.stepId] < 3600_000 ? previous : { ...previous, [update.stepId]: Date.now() });
    const level: LogLine["level"] = update.state === "done" ? "done" : update.state === "failed" ? "error" : update.state === "waiting_for_user" ? "turn" : "info";
    addLog(level, `${title}: ${update.message}`);
  }, [titles, addLog]));
  useEvent<{ stepId: string; message: string }>("lab-activity", useCallback(note => addLog("wait", note.message), [addLog]));
  const lastOperation = useRef<Operation | null>(null);
  useEffect(() => {
    if (operation && !lastOperation.current) {
      addLog("info", `${operation.label} started.`); setStepStarted({}); outcomes.current = {}; setCurrentStep(null); setEnded(null);
      const tracked = command.current;
      if (tracked && tracked.labId === operation.labId && tracked.kind === operation.kind) tracked.started = true;
    }
    if (!operation && lastOperation.current) {
      addLog("info", `${lastOperation.current.label} ended.`);
      pendingEnd.current = lastOperation.current;
      setCurrentStep(null);
      setSettled(count => count + 1);
    }
    lastOperation.current = operation;
  }, [operation, addLog]);

  // Tell how the operation ended once both the end event and (for a command started here) its result are in.
  useEffect(() => {
    const was = pendingEnd.current;
    if (!was || operation) return;
    const tracked = command.current;
    const mine = tracked && tracked.started && tracked.labId === was.labId && tracked.kind === was.kind ? tracked : null;
    const finish = () => {
      if (pendingEnd.current !== was) return;
      pendingEnd.current = null;
      if (command.current === mine) command.current = null;
      const next = operationOutcome(was.label, Object.values(outcomes.current), mine?.result ?? null, id => titles[id] ?? id);
      setEnded({ ...next, labId: was.labId, kind: was.kind });
      if (desktop) (async () => {
        let granted = await isPermissionGranted();
        if (!granted) granted = (await requestPermission()) === "granted";
        const body = next.items.length ? `${next.text} ${next.items.join("; ")}` : next.text;
        if (granted) sendNotification({ title: `E7 Lab Hydrator · ${notificationTitle(next.tone)}`, body });
      })().catch(() => {});
    };
    if (!mine || mine.result) { finish(); return; }
    // Wait for the command's result, but never leave the end untold.
    const timer = window.setTimeout(finish, 10000);
    return () => window.clearTimeout(timer);
  }, [settled, operation, titles]);

  const refreshLabs = useCallback(async () => {
    const list = await invoke<LabProfile[]>("list_labs");
    setLabs(list);
    return list;
  }, []);

  const acceptLab = useCallback((profile: LabProfile) => {
    setLabs(previous => previous.some(item => item.labId === profile.labId) ? previous.map(item => item.labId === profile.labId ? profile : item) : [...previous, profile]);
  }, []);

  useEffect(() => {
    if (!desktop) return;
    Promise.all([refreshLabs(), invoke<ActiveSession | null>("get_session")]).then(([, active]) => {
      if (active) { setSession(active); setLabId(active.labId); setPage("hydrate"); }
    }).catch(fail);
  }, [refreshLabs, fail]);

  function go(next: Page) {
    setError(null);
    setPage(next);
  }

  function chooseLab(id: string) {
    setLabId(id);
    go("connect");
  }

  async function signOut() {
    try { await invoke("sign_out"); setSession(null); go("connect"); } catch (value) { fail(value); }
  }

  const current = pages.find(item => item.id === page)!;

  return <div className="app">
    <aside className="sidebar" aria-label="Lab steps">
      <div className="brand"><div className="brand-mark"><Icon name="shield" size={25} /></div><div className="brand-name">E7 Lab Hydrator<span>Build, learn, tear down</span></div></div>
      <div className="nav-section"><div className="nav-caption">{lab ? labLabel(lab) : "No lab selected"}</div>
        {pages.map((item, index) => <button key={item.id} className={`nav-item ${page === item.id ? "selected" : ""}`} aria-current={page === item.id ? "page" : undefined} disabled={!reachable.has(item.id)} onClick={() => go(item.id)}>
          <span className="nav-step">{index + 1}</span><Icon name={item.icon} size={17} />{item.name}
        </button>)}
      </div>
      <div className="sidebar-note"><strong><Icon name="lock" size={15} />Your tenant, your choices</strong>Everything the lab creates is tagged and recorded, so Dehydrate can remove it. Tokens stay in memory and are cleared on sign-out.</div>
    </aside>

    <div className="workspace">
      <header className="topbar"><div className="breadcrumb">{lab ? labLabel(lab) : "Labs"}<Icon name="chevron" size={11} /><strong>{current.name}</strong></div>
        <div className="tenant-pill"><i className={`status-dot ${signedIn ? "connected" : ""}`} /><span>{signedIn ? session!.info.userPrincipalName : "Not signed in"}</span>
          {signedIn && <button className="button small ghost" onClick={signOut} disabled={!!operation} title={operation ? `${operation.label} is running` : undefined}><Icon name="logout" size={13} />Sign out</button>}</div>
      </header>
      <main>
        {!desktop && <div className="notice"><Icon name="info" size={17} /><div><strong>Desktop runtime required.</strong> This browser preview cannot reach a tenant. Start the app with <code>npm run desktop</code>.</div></div>}
        {operation && page !== "hydrate" && <OperationBanner operation={operation} step={currentStep} titles={titles} />}
        {!operation && ended && <div className={`notice ${ended.tone === "error" ? "error" : ended.tone === "done" ? "success" : ""}`} role="status">
          <Icon name={ended.tone === "done" ? "check" : ended.tone === "turn" ? "hand" : "info"} size={17} />
          <div>{ended.text}
            {ended.items.length > 0 && <ul>{ended.items.map((item, index) => <li key={index}>{item}</li>)}</ul>}
            {ended.tone !== "done" && (() => {
              const target: Page = ended.kind === "dehydrate" || ended.kind === "remove-billable" ? "dehydrate" : "hydrate";
              return page !== target && <> <button className="button small ghost" onClick={() => { setLabId(ended.labId); go(target); }}>{target === "dehydrate" ? "Open Dehydrate" : "Open Hydrate"}</button></>;
            })()}</div>
          <button className="dismiss" onClick={() => setEnded(null)} aria-label="Dismiss"><Icon name="cross" size={15} /></button>
        </div>}
        {error && <div className="notice error" role="alert"><Icon name="info" size={17} /><div>{error}</div><button className="dismiss" onClick={() => setError(null)} aria-label="Dismiss error"><Icon name="cross" size={15} /></button></div>}

        {page === "labs" && <LabsPage labs={labs} selected={labId} onChoose={chooseLab} onCreated={profile => { acceptLab(profile); chooseLab(profile.labId); }} onForget={async id => {
          try { await invoke("forget_lab", { labId: id }); if (id === labId) setLabId(null); await refreshLabs(); } catch (value) { fail(value); }
        }} onError={fail} />}
        {page === "connect" && lab && <ConnectPage lab={lab} session={signedIn ? session : null} onLab={acceptLab} onSession={setSession} onNext={() => go(lab.options ? "hydrate" : "options")} onReadiness={() => go("readiness")} onError={fail} />}
        {page === "readiness" && lab && signedIn && <>
          <Heading eyebrow="Optional" title="See what is already in place." text="A read-only look at licenses, roles, connectors and pay-as-you-go settings. Nothing is changed." />
          <ReadinessPanel tenantId={session!.info.tenantId} subscriptionId={lab.subscriptionId} onError={fail} />
          <div className="form-actions end"><button className="button primary" disabled={!lab.subscriptionId} onClick={() => go("options")}>Continue to lab options<Icon name="arrow" size={15} /></button></div>
        </>}
        {page === "options" && lab && <OptionsPage lab={lab} onSaved={profile => { acceptLab(profile); go("hydrate"); }} onError={fail} />}
        {page === "hydrate" && lab && (signedIn ? <HydratePage lab={lab} operation={operation} log={log} stepStarted={stepStarted} onDone={() => go("overview")} onError={fail} runOperation={runOperation} /> : <><Heading eyebrow="Hydrate" title="Build the lab." text="Sign in to see the plan." /><NeedSignIn /></>)}
        {page === "overview" && lab && <OverviewPage lab={lab} signedIn={signedIn} operator={signedIn ? session!.info.userPrincipalName : null} onError={fail} />}
        {page === "dehydrate" && lab && <DehydratePage lab={lab} signedIn={signedIn} operation={operation} runOperation={runOperation} report={cleanupReport?.labId === lab.labId ? cleanupReport.report : null} onRemoved={async () => { setSession(null); setLabId(null); await refreshLabs(); go("labs"); }} onError={fail} />}

        <footer className="scope-footer"><Icon name="shield" size={13} /><span>Each step shows what it changes before it runs. Guided steps open the Microsoft portal for the parts Microsoft does not expose to automation.</span></footer>
      </main>
    </div>
  </div>;
}

function Heading({ eyebrow, title, text }: { eyebrow: string; title: string; text: string }) {
  return <div className="page-heading"><div><div className="eyebrow">{eyebrow}</div><h1>{title}</h1><p>{text}</p></div></div>;
}

function NeedSignIn() {
  return <div className="notice"><Icon name="key" size={17} /><div>Sign in on the <strong>Connect</strong> page to continue. Tokens are kept in memory only, so each app start needs a sign-in.</div></div>;
}

// ------------------------------------------------------------------ labs

function LabsPage({ labs, selected, onChoose, onCreated, onForget, onError }: {
  labs: LabProfile[]; selected: string | null; onChoose: (id: string) => void; onCreated: (lab: LabProfile) => void; onForget: (id: string) => void; onError: (value: unknown) => void;
}) {
  const [tenant, setTenant] = useState("");
  const [busy, setBusy] = useState(false);

  async function create(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    try { onCreated(await invoke<LabProfile>("start_lab", { tenant: tenant.trim() })); setTenant(""); } catch (value) { onError(value); } finally { setBusy(false); }
  }

  return <>
    <Heading eyebrow="Start here" title="Which tenant is your lab?" text="Each teammate brings their own lab tenant and Azure subscription. Enter yours once; the app remembers it on this computer." />
    {labs.length > 0 && <div className="lab-grid">{labs.map(item => <div key={item.labId} className={`panel lab-card ${item.labId === selected ? "active" : ""}`}>
      <div className="lab-card-top"><span className="scenario-icon"><Icon name="layers" size={19} /></span><span className="count-tag">lab {item.labId}</span></div>
      <h3>{labLabel(item)}</h3>
      <dl className="mini-facts">
        <dt>Tenant</dt><dd>{item.tenantId || item.tenant}</dd>
        <dt>Sign-in app</dt><dd>{item.clientId ? "Set up" : "Not set up yet"}</dd>
        <dt>Subscription</dt><dd>{item.subscriptionName || item.subscriptionId || "Not chosen yet"}</dd>
      </dl>
      <div className="form-actions"><button className="button primary small" onClick={() => onChoose(item.labId)}>Open lab<Icon name="arrow" size={13} /></button>
        <button className="button ghost small" onClick={() => onForget(item.labId)} title="Removes this lab from the list on this computer only. Nothing in the tenant changes.">Forget</button></div>
    </div>)}</div>}
    <form className="panel form-panel" onSubmit={create}>
      <div className="panel-title"><Icon name="plus" size={19} /><h2>Add a lab tenant</h2></div>
      <label className="field">Tenant ID or verified domain<input value={tenant} onChange={event => setTenant(event.target.value)} placeholder="contoso-lab.onmicrosoft.com" autoComplete="off" autoCapitalize="none" spellCheck={false} required disabled={busy} />
        <span className="field-hint">Use your lab (diamond) tenant, not your employee home tenant. You need Global Administrator there.</span></label>
      <div className="form-actions"><button className="button primary" type="submit" disabled={!desktop || busy || !tenant.trim()}><Icon name="arrow" size={15} />Add lab</button></div>
    </form>
  </>;
}

// ------------------------------------------------------------------ connect

/** Which Edge profile opens this lab's sign-ins and portal pages (Windows only). */
function BrowserProfilePicker({ lab, onLab, onError }: { lab: LabProfile; onLab: (lab: LabProfile) => void; onError: (value: unknown) => void }) {
  const [profiles, setProfiles] = useState<EdgeProfile[]>([]);
  const [using, setUsing] = useState<string | null>(null);
  useEffect(() => {
    if (!desktop) return;
    invoke<[EdgeProfile[], string | null]>("browser_profiles", { labId: lab.labId })
      .then(([list, current]) => { setProfiles(list); setUsing(current); })
      .catch(() => setProfiles([]));
  }, [lab.labId, lab.browserProfile, lab.defaultDomain]);
  if (profiles.length === 0) return null;
  async function choose(directory: string) {
    try { onLab(await invoke<LabProfile>("set_browser_profile", { labId: lab.labId, directory })); } catch (value) { onError(value); }
  }
  const label = (p: EdgeProfile) => p.userName ? `${p.name} (${p.userName})` : p.name;
  return <label className="field browser-field">Open sign-ins and portals in
    <select value={using ?? "default"} onChange={event => choose(event.target.value)}>
      <option value="default">Default browser</option>
      {profiles.map(p => <option key={p.directory} value={p.directory}>Edge: {label(p)}</option>)}
    </select>
    <span className="field-hint">Pick the Edge profile signed in to this lab tenant, so pages never open in your work profile.</span>
  </label>;
}

function ConnectPage({ lab, session, onLab, onSession, onNext, onReadiness, onError }: {
  lab: LabProfile; session: ActiveSession | null; onLab: (lab: LabProfile) => void; onSession: (session: ActiveSession | null) => void; onNext: () => void; onReadiness: () => void; onError: (value: unknown) => void;
}) {
  const [busy, setBusy] = useState<"setup" | "sign-in" | "subs" | "select" | null>(null);
  const [log, setLog] = useState<string[]>([]);
  const [manual, setManual] = useState(false);
  const [clientId, setClientId] = useState("");
  const [subs, setSubs] = useState<Subscription[]>([]);
  const [subsWarning, setSubsWarning] = useState<string | null>(null);

  useEvent<string>("setup-progress", useCallback(message => setLog(previous => [...previous, message]), []));

  async function setup() {
    setBusy("setup"); setLog([]);
    try { onLab(await invoke<LabProfile>("setup_tenant", { labId: lab.labId })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  async function saveClientId(event: FormEvent) {
    event.preventDefault();
    try { onLab(await invoke<LabProfile>("set_client_id", { labId: lab.labId, clientId: clientId.trim() })); setManual(false); } catch (value) { onError(value); }
  }

  const loadSubs = useCallback(async () => {
    setBusy("subs"); setSubsWarning(null);
    try {
      const result = await invoke<SubscriptionList>("list_subscriptions");
      setSubs(result.subscriptions); setSubsWarning(result.warning);
    } catch (value) { setSubsWarning(errorText(value)); } finally { setBusy(null); }
  }, []);

  useEffect(() => { if (session) loadSubs(); }, [session, loadSubs]);

  async function signIn() {
    setBusy("sign-in");
    try {
      const info = await invoke<ActiveSession["info"]>("sign_in", { labId: lab.labId });
      onSession({ labId: lab.labId, info });
      onLab((await invoke<LabProfile[]>("list_labs")).find(item => item.labId === lab.labId) ?? lab);
    } catch (value) { onError(value); } finally { setBusy(null); }
  }

  async function cancel() {
    try { await invoke("cancel_sign_in"); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  async function selectSub(id: string) {
    if (!id) return;
    setBusy("select");
    try { onLab(await invoke<LabProfile>("select_subscription", { labId: lab.labId, subscriptionId: id })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  const ready = !!lab.clientId;
  return <>
    <Heading eyebrow={`Lab ${lab.labId}`} title="Connect your tenant." text="Three short steps: a one-time sign-in app for this tenant, your Microsoft sign-in, and the Azure subscription that pays for the VM and logs." />

    <section className={`panel step-panel ${ready ? "complete" : ""}`}>
      <div className="step-panel-head"><span className={`step-number ${ready ? "done" : ""}`}>{ready ? <Icon name="check" size={16} /> : 1}</span><div><h2>Set up this tenant (one time)</h2>
        <p>Creates a sign-in app registration in <strong>{labLabel(lab)}</strong>, tagged <code>e7-lab-hydrator</code>, and consents its permissions for your account only. A PowerShell window and a Microsoft sign-in open; sign in as a Global Administrator of the lab tenant.</p></div></div>
      {ready ? <div className="field-hint">App registration ready · client ID <code>{lab.clientId}</code></div> : <>
        <div className="form-actions"><button className="button primary" onClick={setup} disabled={!desktop || !!busy}><Icon name={busy === "setup" ? "refresh" : "key"} size={15} spin={busy === "setup"} />{busy === "setup" ? "Setting up…" : "Set up tenant"}</button>
          <button className="button ghost" onClick={() => setManual(value => !value)}>I already have an app registration</button></div>
        {manual && <form className="inline-form" onSubmit={saveClientId}><label className="field">Application (client) ID<input value={clientId} onChange={event => setClientId(event.target.value)} placeholder="00000000-0000-0000-0000-000000000000" spellCheck={false} required /></label><button className="button" type="submit">Use this app</button></form>}
        <p className="field-hint">Uses PowerShell, which is built into Windows. The Microsoft Graph sign-in module is installed for your user automatically the first time.</p>
      </>}
      {log.length > 0 && <ol className="progress-log">{log.map((line, index) => <li key={index}>{line}</li>)}</ol>}
    </section>

    <section className={`panel step-panel ${session ? "complete" : ""} ${!ready ? "locked" : ""}`}>
      <div className="step-panel-head"><span className={`step-number ${session ? "done" : ""}`}>{session ? <Icon name="check" size={16} /> : 2}</span><div><h2>Sign in</h2>
        <p>Your browser opens the Microsoft sign-in for this tenant. Tokens stay in this app's memory and are cleared on sign-out or exit.</p></div></div>
      <BrowserProfilePicker lab={lab} onLab={onLab} onError={onError} />
      {session ? <div className="identity-row"><div className="identity-avatar" aria-hidden="true"><Icon name="user" size={18} /></div><div className="identity-info"><strong>{session.info.displayName || session.info.userPrincipalName}</strong><span>{session.info.userPrincipalName}</span><div className="tenant-id">{session.info.tenantName} · {session.info.tenantId}</div></div></div>
        : <div className="form-actions"><button className="button primary" onClick={signIn} disabled={!desktop || !ready || !!busy}><Icon name={busy === "sign-in" ? "refresh" : "arrow"} size={15} spin={busy === "sign-in"} />{busy === "sign-in" ? "Waiting for Microsoft sign-in…" : "Sign in with Microsoft"}</button>
          {busy === "sign-in" && <button className="button ghost" onClick={cancel}>Cancel</button>}</div>}
    </section>

    <section className={`panel step-panel ${lab.subscriptionId ? "complete" : ""} ${!session ? "locked" : ""}`}>
      <div className="step-panel-head"><span className={`step-number ${lab.subscriptionId ? "done" : ""}`}>{lab.subscriptionId ? <Icon name="check" size={16} /> : 3}</span><div><h2>Choose the Azure subscription</h2>
        <p>The VM, Log Analytics workspace and budget go into a new resource group in this subscription. You need Owner (or Contributor plus User Access Administrator) on it.</p></div></div>
      {session && <div className="subscription-row"><label className="field">Azure subscription<select value={lab.subscriptionId} onChange={event => selectSub(event.target.value)} disabled={!!busy}>
        <option value="">Choose a subscription…</option>
        {subs.map(item => <option key={item.id} value={item.id} disabled={item.state.toLowerCase() !== "enabled"}>{item.displayName} {item.state.toLowerCase() !== "enabled" ? `(${item.state})` : ""}</option>)}
        {lab.subscriptionId && !subs.some(item => item.id === lab.subscriptionId) && <option value={lab.subscriptionId}>{lab.subscriptionName || lab.subscriptionId}</option>}
      </select>{lab.subscriptionId && <span className="field-hint">{lab.subscriptionId}</span>}</label>
        <button className="button small" onClick={loadSubs} disabled={!!busy}><Icon name="refresh" size={14} spin={busy === "subs"} />Refresh</button></div>}
      {subsWarning && <div className="notice"><Icon name="info" size={17} /><div>{subsWarning}</div></div>}
    </section>

    <div className="form-actions end">
      <button className="button" disabled={!session} onClick={onReadiness}><Icon name="grid" size={15} />Run readiness scan (optional)</button>
      <button className="button primary" disabled={!session || !lab.subscriptionId} onClick={onNext}>Continue<Icon name="arrow" size={15} /></button>
    </div>
  </>;
}

// ------------------------------------------------------------------ options

function OptionsPage({ lab, onSaved, onError }: { lab: LabProfile; onSaved: (lab: LabProfile) => void; onError: (value: unknown) => void }) {
  const [options, setOptions] = useState<LabOptions | null>(lab.options);
  const [skus, setSkus] = useState<LicenseSku[] | null>(null);
  const [personas, setPersonas] = useState<PersonaInfo[]>([]);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    invoke<PersonaInfo[]>("persona_catalog").then(setPersonas).catch(onError);
    if (!lab.options) invoke<LabOptions>("default_options").then(setOptions).catch(onError);
    invoke<LicenseSku[]>("list_license_skus", { labId: lab.labId }).then(list => {
      setSkus(list);
      const pick = list.find(item => item.recommended);
      if (pick) setOptions(previous => previous && !previous.licenseSkuId ? { ...previous, licenseSkuId: pick.skuId } : previous);
    }).catch(value => { setSkus([]); onError(value); });
  }, [lab.labId, lab.options, onError]);

  if (!options) return <div className="empty-state"><Icon name="refresh" size={24} spin /></div>;
  const set = <K extends keyof LabOptions>(key: K, value: LabOptions[K]) => setOptions({ ...options, [key]: value });
  const problems = optionProblems(options);

  async function save(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    try { onSaved(await invoke<LabProfile>("save_options", { labId: lab.labId, options })); } catch (value) { onError(value); } finally { setBusy(false); }
  }

  return <form onSubmit={save}>
    <Heading eyebrow="Your lab, your settings" title="Shape the lab." text="Defaults suit most labs. Change the region, VM, personas and spending guard rails before anything is created." />
    <section className="panel form-panel">
      <div className="panel-title"><Icon name="user" size={19} /><h2>Personas</h2></div>
      <p className="panel-copy">Test accounts named <code>lab-…@{lab.defaultDomain || "your-domain"}</code>, each in the lab group with the roles below. Role assignments are time-bound (30 days) and removed by Dehydrate.</p>
      <div className="persona-grid">{personas.map(persona => <label key={persona.alias} className={`persona-option ${options.personas.includes(persona.alias) ? "on" : ""}`}>
        <input type="checkbox" checked={options.personas.includes(persona.alias)} onChange={event => set("personas", event.target.checked ? [...options.personas, persona.alias] : options.personas.filter(alias => alias !== persona.alias))} />
        <div><strong>{persona.displayName}</strong><span>{persona.purpose}</span>{persona.directoryRoles.length > 0 && <em>{persona.directoryRoles.join(" · ")}</em>}</div>
      </label>)}</div>
      <label className="field">License for personas<select value={options.licenseSkuId} onChange={event => set("licenseSkuId", event.target.value)}>
        <option value="">Don't assign licenses</option>
        {(skus ?? []).map(sku => <option key={sku.skuId} value={sku.skuId}>{sku.skuPartNumber} · {sku.available} available{sku.recommended ? " · recommended" : ""}</option>)}
      </select><span className="field-hint">{skus === null ? "Loading the tenant's licenses…" : "E7 (or E5 plus add-ons) unlocks Defender, Purview, Intune and Agent 365 features for the personas."}</span></label>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><Icon name="device" size={19} /><h2>Test VM</h2></div>
      <label className="check-line"><input type="checkbox" checked={options.includeVm} onChange={event => set("includeVm", event.target.checked)} />Create an Entra-joined Windows 11 VM, enrolled in Intune and reachable through Azure Virtual Desktop</label>
      <div className="field-row">
        <label className="field">Azure region<input value={options.region} onChange={event => set("region", event.target.value.trim())} spellCheck={false} /></label>
        <label className="field">VM size<input value={options.vmSize} onChange={event => set("vmSize", event.target.value.trim())} spellCheck={false} disabled={!options.includeVm} /></label>
      </div>
      <fieldset className="field" disabled={!options.includeVm}>
        <legend>Desktop type</legend>
        <label className="check-line"><input type="radio" name="desktop" checked={!!options.singleSession} onChange={() => set("singleSession", true)} />Single-session (recommended): one person at a time, and the Global Secure Access client is installed, so every lab feature works. Same VM size and cost.</label>
        <label className="check-line"><input type="radio" name="desktop" checked={!options.singleSession} onChange={() => set("singleSession", false)} />Multi-session: you and up to three lab users at once, but the Global Secure Access client can't run on it, so that step is skipped.</label>
        <small>Changing this on a built lab rebuilds the VM on the next Hydrate (about 15 minutes); anything installed on the VM is lost.</small>
      </fieldset>
      <div className="field-row">
        <label className="field">Daily shutdown (HHMM)<input value={options.shutdownTime} onChange={event => set("shutdownTime", event.target.value.trim())} maxLength={4} disabled={!options.includeVm} /></label>
        <label className="field">Time zone (Windows ID)<input value={options.timeZone} onChange={event => set("timeZone", event.target.value)} disabled={!options.includeVm} /></label>
      </div>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><Icon name="billing" size={19} /><h2>Budget</h2></div>
      <label className="field">Monthly budget alert (US$)<input type="number" min={10} max={5000} value={options.budgetUsd} onChange={event => set("budgetUsd", Number(event.target.value))} />
        <span className="field-hint">An Azure budget on the lab resource group emails you at 50%, 80% and 100%. Budgets notify; they do not stop spending.</span></label>
    </section>

    {problems.length > 0 && <div className="notice"><Icon name="info" size={17} /><div>{problems.map(problem => <div key={problem}>{problem}</div>)}</div></div>}
    <div className="form-actions end"><button className="button primary" type="submit" disabled={busy || problems.length > 0}><Icon name="arrow" size={15} />Save and review the plan</button></div>
  </form>;
}

// ------------------------------------------------------------------ operation

/** Shown on every page while a long lab operation runs, with its elapsed time. */
function OperationBanner({ operation, step, titles }: { operation: Operation; step: { id: string; since: number } | null; titles: Record<string, string> }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 1000); return () => window.clearInterval(timer); }, []);
  const seconds = Math.max(0, Math.floor((now - Date.parse(operation.startedAt)) / 1000));
  const elapsed = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
  const hint = operation.kind === "hydrate" ? " Building the VM and waiting for Intune can take 30 to 40 minutes. You can switch pages; it keeps running." : operation.kind === "portal" ? " Sign in to the Defender window if it asks; the app does the rest." : " You can switch pages; it keeps running.";
  const stepSeconds = step ? Math.max(0, Math.floor((now - step.since) / 1000)) : 0;
  const current = step && titles[step.id] ? <> Now: <strong>{titles[step.id]}</strong> ({Math.floor(stepSeconds / 60)}:{String(stepSeconds % 60).padStart(2, "0")}).</> : null;
  return <div className="notice running" role="status"><Icon name="refresh" size={17} spin /><div><strong>{operation.label}</strong> · {elapsed}.{current}{hint}</div></div>;
}

// ------------------------------------------------------------------ overview

function OverviewPage({ lab, signedIn, operator, onError }: { lab: LabProfile; signedIn: boolean; operator: string | null; onError: (value: unknown) => void }) {
  const [desktop, setDesktop] = useState<DesktopAccess | null | undefined>(undefined);
  const refreshDesktop = useCallback(() => {
    if (!signedIn || lab.options?.includeVm === false) return;
    invoke<DesktopAccess | null>("vm_access", { labId: lab.labId }).then(setDesktop).catch(() => setDesktop(null));
  }, [signedIn, lab.labId, lab.options?.includeVm]);
  useEffect(() => { refreshDesktop(); const t = setInterval(refreshDesktop, 30_000); return () => clearInterval(t); }, [refreshDesktop]);
  const [status, setStatus] = useState<LabStatus | null>(null);
  const [pass, setPass] = useState<{ alias: string; value: string } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => { invoke<LabStatus>("lab_status", { labId: lab.labId }).then(setStatus).catch(onError); }, [lab.labId, onError]);

  async function issue(alias: string) {
    setBusy(alias); setPass(null);
    try { setPass({ alias, value: await invoke<string>("issue_access_pass", { labId: lab.labId, alias }) }); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  const [saved, setSaved] = useState<string | null>(null);
  async function saveDiagnostics() {
    setBusy("diagnostics"); setSaved(null);
    try { setSaved(await invoke<string>("save_diagnostics", { labId: lab.labId })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  async function power(action: "start" | "deallocate") {
    setBusy(action);
    try { setNote(await invoke<string>("vm_power", { labId: lab.labId, action })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  return <>
    <Heading eyebrow={`Lab ${lab.labId}`} title="Your lab at a glance." text="Sign in as a persona with a Temporary Access Pass, connect to the VM through Azure Virtual Desktop, and stop the VM when you are done for the day." />
    {!signedIn && <NeedSignIn />}
    {status && <>
      <div className="summary-strip">
        <div className="summary-stat"><Icon name="layers" size={15} /><strong>{status.resourceGroup}</strong>resource group</div>
        <div className="summary-stat"><Icon name="device" size={15} /><strong>{status.vmName}</strong>VM</div>
        <div className="summary-stat"><Icon name="clock" size={15} /><strong>{status.openChanges}</strong>recorded changes</div>
      </div>

      <section className="panel form-panel">
        <div className="panel-title"><Icon name="user" size={19} /><h2>Personas</h2></div>
        <p className="panel-copy">A Temporary Access Pass lets you sign in as a persona for 8 hours without a password. It is shown once here and never stored.</p>
        {pass && <div className="tap-box" role="status"><div><span>Access pass for {pass.alias}</span><code>{pass.value}</code></div>
          <button className="button small" onClick={() => copySecret(pass.value)}>Copy</button><button className="button ghost small" onClick={() => setPass(null)}>Hide</button></div>}
        <table className="persona-table"><thead><tr><th>Persona</th><th>Sign-in name</th><th>Used for</th><th></th></tr></thead><tbody>
          {operator && <tr><td><strong>You (lab operator)</strong></td><td><code>{operator}</code></td><td>Global Admin plus Security, Billing, AI and Agent ID Administrator; VM admin sign-in and Sentinel Contributor on the lab</td><td><span className="field-hint">Your own sign-in</span></td></tr>}
          {status.personas.map(persona => <tr key={persona.alias}><td><strong>{persona.displayName}</strong></td><td><code>{persona.upn}</code></td><td>{persona.purpose}</td>
            <td>{persona.created ? <button className="button small" onClick={() => issue(persona.alias)} disabled={!signedIn || !!busy}><Icon name={busy === persona.alias ? "refresh" : "key"} size={13} spin={busy === persona.alias} />Access pass</button> : <span className="field-hint">Not created yet</span>}</td></tr>)}
        </tbody></table>
      </section>

      {lab.options?.includeVm !== false && <section className="panel form-panel">
        <div className="panel-title"><Icon name="device" size={19} /><h2>Connect to the VM</h2></div>
        <div className={`desktop-status ${desktop?.status === "Available" ? "ok" : "wait"}`} role="status">
          <i className="status-dot" />
          {desktop === undefined ? "Checking the desktop…"
            : desktop === null ? "The desktop is not registered with Azure Virtual Desktop yet. It appears a few minutes after the VM is built."
            : desktop.status === "Available" ? <><strong>{desktop.host}</strong> is ready to connect.</>
            : <><strong>{desktop.host}</strong>: {desktop.status === "Shutdown" || desktop.status === "Unavailable" ? "the VM is stopped. Choose Start VM, then wait 2–3 minutes." : `${desktop.status}. Azure Virtual Desktop can take a few minutes after a build or start.`}</>}
        </div>
        <ol className="connect-steps">
          <li>Choose the account. <strong>Your admin account{operator ? <> (<code>{operator}</code>)</> : null}</strong> signs in as a VM administrator. {status.personas.find(p => p.alias === "lab-user1") && <>Lab users sign in as <code>{status.personas.find(p => p.alias === "lab-user1")!.upn}</code>, <code>lab-user2</code> or <code>lab-endpoint</code>; get them an <em>Access pass</em> above.</>}</li>
          <li>Open the Windows App and sign in with that account. To use a second account, open it in a private browser window.</li>
          <li>Choose the <strong>E7 lab {lab.labId}</strong> desktop. {lab.options?.singleSession ? "One person can be signed in at a time: sign out (not just disconnect) when you're done so the next person can connect." : "Up to four people can be signed in at once."}</li>
        </ol>
        <div className="form-actions">
          <button className="button primary" onClick={() => openLink("https://windows.cloud.microsoft/").catch(onError)}><Icon name="external" size={14} />Open Windows App (web)</button>
          <button className="button" onClick={() => power("start").then(refreshDesktop)} disabled={!signedIn || !!busy}><Icon name={busy === "start" ? "refresh" : "power"} size={14} spin={busy === "start"} />Start VM</button>
          <button className="button" onClick={() => power("deallocate").then(refreshDesktop)} disabled={!signedIn || !!busy}><Icon name={busy === "deallocate" ? "refresh" : "power"} size={14} spin={busy === "deallocate"} />Stop and deallocate</button>
        </div>
        <p className="field-hint">The VM shuts down daily at {lab.options?.shutdownTime ?? "1900"} ({lab.options?.timeZone}). If you see "hasn't set up any resources", the lab was built before version 0.3.9: open Hydrate and run it once to rebuild the shared desktop.</p>
        {note && <div className="field-hint" role="status">{note}</div>}
      </section>}

      <section className="panel form-panel">
        <div className="panel-title"><Icon name="search" size={19} /><h2>Security operations</h2></div>
        <p className="panel-copy">Investigate as <code>lab-analyst</code> (Security Reader, Sentinel Responder) and administer as <code>lab-secadmin</code> (Security Administrator). Perception runs are billed per agent outcome, so pause agents you are not using.</p>
        <div className="form-actions">
          <button className="button" onClick={() => openLink("https://security.microsoft.com/").catch(onError)}><Icon name="external" size={14} />Defender portal</button>
          <button className="button" onClick={() => openLink("https://security.microsoft.com/securitysettings/sentinel").catch(onError)}><Icon name="external" size={14} />Sentinel workspaces</button>
          <button className="button" onClick={() => openLink("https://security.microsoft.com/mtp_roles").catch(onError)}><Icon name="external" size={14} />Defender permissions</button>
        </div>
      </section>

      <section className="check-group"><div className="check-group-title"><Icon name="clock" size={15} /><h3>Step history</h3><span>{status.steps.length} steps</span></div>
        {status.steps.map(step => <div key={step.stepId} className="history-row"><span className={`badge state-${step.state}`}>{stateLabels[step.state]}</span><strong>{step.stepId}</strong><span>{step.message}</span><span className="timestamp">{readableDate(step.updatedAt)}</span></div>)}
      </section>
    </>}

    <section className="panel form-panel">
      <div className="panel-title"><Icon name="info" size={19} /><h2>Something went wrong?</h2></div>
      <p className="panel-copy">Save diagnostics writes one zip to your Desktop with this lab's step states, its activity log and its settings. It holds no passwords or tokens. Send it to whoever helps you.</p>
      <div className="form-actions">
        <button className="button" onClick={saveDiagnostics} disabled={busy === "diagnostics"}><Icon name={busy === "diagnostics" ? "refresh" : "help"} size={14} spin={busy === "diagnostics"} />Save diagnostics</button>
      </div>
      {saved && <div className="field-hint" role="status">Saved to <code>{saved}</code></div>}
    </section>
  </>;
}

// ------------------------------------------------------------------ dehydrate

function DehydratePage({ lab, signedIn, operation, runOperation, report, onRemoved, onError }: {
  lab: LabProfile; signedIn: boolean; operation: Operation | null; report: DehydrateReport | null;
  runOperation: (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
  onRemoved: () => void; onError: (value: unknown) => void;
}) {
  const [entries, setEntries] = useState<JournalEntry[] | null>(null);
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState<"dehydrate" | "remove" | "billable" | null>(null);
  const [billable, setBillable] = useState<BillablePreview | null>(null);
  const [removeLicenses, setRemoveLicenses] = useState(true);
  const [confirmBillable, setConfirmBillable] = useState(false);
  const [log, setLog] = useState<string[]>([]);
  const [tenantWide, setTenantWide] = useState<TenantWideItem[]>([]);
  const [leftovers, setLeftovers] = useState<Leftover[] | null>(null);
  const [sweeping, setSweeping] = useState(false);

  async function sweep(remove: boolean) {
    setSweeping(true);
    try {
      const result = await invoke<{ leftovers: Leftover[] }>("sweep_lab", { labId: lab.labId, remove });
      setLeftovers(remove ? (await invoke<{ leftovers: Leftover[] }>("sweep_lab", { labId: lab.labId, remove: false })).leftovers : result.leftovers);
    } catch (value) { onError(value); }
    setSweeping(false);
  }
  // Step id -> undo (true) or leave as is (false); starts at each item's default.
  const [undo, setUndo] = useState<Record<string, boolean>>({});

  useEvent<string>("dehydrate-progress", useCallback(message => setLog(previous => [...previous, message]), []));
  useEvent<string>("setup-progress", useCallback(message => setLog(previous => [...previous, message]), []));

  const load = useCallback(() => Promise.all([
    invoke<JournalEntry[]>("dehydrate_preview", { labId: lab.labId }).then(setEntries),
    invoke<BillablePreview>("billable_preview", { labId: lab.labId }).then(setBillable),
    invoke<TenantWideItem[]>("tenant_wide_preview", { labId: lab.labId }).then(items => {
      setTenantWide(items);
      setUndo(previous => Object.fromEntries(items.map(item => [item.stepId, previous[item.stepId] ?? item.defaultUndo])));
    }),
  ]).catch(onError), [lab.labId, onError]);
  useEffect(() => { load(); }, [load]);

  async function dehydrate() {
    setBusy("dehydrate"); setLog([]);
    await runOperation(lab.labId, "dehydrate", () => invoke<DehydrateReport>("dehydrate_lab", { labId: lab.labId, undo: tenantWide.filter(item => undo[item.stepId]).map(item => item.stepId) }));
    setBusy(null); setConfirm("");
    await load();
  }

  async function removeBillable() {
    setBusy("billable"); setLog([]);
    await runOperation(lab.labId, "remove-billable", () => invoke<DehydrateReport>("remove_billable", { labId: lab.labId, removeLicenses }));
    setBusy(null); setConfirmBillable(false);
    await load();
  }

  async function removeSetup() {
    setBusy("remove"); setLog([]);
    try { await invoke("remove_tenant_setup", { labId: lab.labId }); onRemoved(); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  const kinds = { created: "Delete", patched: "Restore setting", role_assigned: "Remove role", manual: "You undo in portal" } as const;
  return <>
    <Heading eyebrow={`Dehydrate · lab ${lab.labId}`} title="Put the tenant back." text="Every change the lab recorded is undone, newest first. Settings you changed by hand since are left alone and listed, so nothing of yours is overwritten." />
    {!signedIn && <NeedSignIn />}
    {entries && entries.length > 0 && <section className="check-group"><div className="check-group-title"><Icon name="trash" size={15} /><h3>Will be undone</h3><span>{entries.length} changes</span></div>
      {entries.map(entry => <div key={entry.id} className="history-row"><span className={`badge kind-${entry.change.kind}`}>{kinds[entry.change.kind]}</span><strong>{entry.change.label}</strong>
        {entry.change.kind === "manual" && <span>{entry.change.undo_hint}</span>}<span className="timestamp">{readableDate(entry.createdAt)}</span></div>)}
    </section>}

    {billable && (billable.items.length > 0 || billable.licensedPersonas > 0) && <section className="panel form-panel">
      <div className="panel-title"><Icon name="billing" size={19} /><h2>Save cost: remove billable resources only</h2></div>
      <p className="panel-copy">Deletes what costs money every month and keeps the tenant set up: users, the lab group, roles, policies, the Defender and Intune connections, unified RBAC and Perception stay. Hydrate again later to rebuild the deleted parts.</p>
      <div className="mini-head">Will be deleted · saves about US${billable.monthlyUsd} / month</div>
      <ul className="change-list">{billable.items.map((item, index) => <li key={index}>{item.label}{item.monthlyUsd > 0 && <> · <strong>~US${item.monthlyUsd}/mo</strong></>}</li>)}</ul>
      {billable.licensedPersonas > 0 && <label className="check-field"><input type="checkbox" checked={removeLicenses} onChange={event => setRemoveLicenses(event.target.checked)} />Also take the license back from {billable.licensedPersonas} persona(s); the users stay</label>}
      <label className="check-field"><input type="checkbox" checked={confirmBillable} onChange={event => setConfirmBillable(event.target.checked)} />I understand the VM, its disks and the Log Analytics data are deleted</label>
      <div className="form-actions"><button className="button primary" onClick={removeBillable} disabled={!signedIn || !!busy || !!operation || !confirmBillable}><Icon name={busy === "billable" ? "refresh" : "trash"} size={15} spin={busy === "billable"} />{busy === "billable" ? "Removing…" : "Remove billable resources"}</button></div>
    </section>}

    {entries && entries.length > 0 && <section className="panel form-panel danger">
      <div className="panel-title"><Icon name="trash" size={19} /><h2>Dehydrate this lab</h2></div>
      <p className="panel-copy">Deletes the lab users, group, resource group (VM, network, Log Analytics) and role assignments, and restores the tenant settings the lab changed. Deleted users and groups are purged so names can be reused.</p>
      {tenantWide.length > 0 && <div className="tenant-wide">
        <div className="mini-head">Tenant-wide changes: these can affect more than the lab. Choose for each.</div>
        {tenantWide.map(item => <div key={item.stepId} className="tenant-wide-row">
          <div><strong>{item.title}</strong>{item.billing && <span className="badge">Costs money</span>}<p>{item.affects}</p></div>
          <div className="segmented" role="radiogroup" aria-label={item.title}>
            <button type="button" role="radio" aria-checked={undo[item.stepId] === true} className={undo[item.stepId] ? "on" : ""} onClick={() => setUndo(previous => ({ ...previous, [item.stepId]: true }))}>Undo</button>
            <button type="button" role="radio" aria-checked={undo[item.stepId] === false} className={undo[item.stepId] === false ? "on" : ""} onClick={() => setUndo(previous => ({ ...previous, [item.stepId]: false }))}>Leave as is</button>
          </div>
        </div>)}
      </div>}
      <label className="field">Type the lab ID <code>{lab.labId}</code> to confirm<input value={confirm} onChange={event => setConfirm(event.target.value)} spellCheck={false} autoComplete="off" /></label>
      <div className="form-actions"><button className="button primary danger" onClick={dehydrate} disabled={!signedIn || !!busy || !!operation || confirm !== lab.labId}><Icon name={busy === "dehydrate" ? "refresh" : "trash"} size={15} spin={busy === "dehydrate"} />{busy === "dehydrate" ? "Dehydrating…" : "Dehydrate lab"}</button></div>
    </section>}

    <section className="panel form-panel">
      <div className="panel-title"><Icon name="search" size={19} /><h2>Leftovers</h2></div>
      <p className="panel-copy">Finds what carries this lab's name or tag but is not in its record, for example from a run that was interrupted: resource groups, Foundry accounts in the recycle bin, the lab group and users, Intune scripts, policies and devices. Nothing is deleted until you choose Remove.</p>
      {leftovers && leftovers.length === 0 && <p className="panel-copy"><strong>Nothing left over.</strong></p>}
      {leftovers && leftovers.length > 0 && <ul className="change-list">{leftovers.map((item, index) => <li key={index}>{item.kind}: <strong>{item.name}</strong>{item.billable && " · costs money"}{!item.deleteUrl && " · remove it in the portal"}</li>)}</ul>}
      <div className="form-actions">
        <button className="button" onClick={() => sweep(false)} disabled={!signedIn || sweeping || !!busy || !!operation}><Icon name={sweeping ? "refresh" : "search"} size={15} spin={sweeping} />{sweeping ? "Looking…" : "Find leftovers"}</button>
        {leftovers && leftovers.length > 0 && <button className="button primary danger" onClick={() => sweep(true)} disabled={!signedIn || sweeping || !!busy || !!operation}><Icon name="trash" size={15} />Remove {leftovers.length} leftover(s)</button>}
      </div>
    </section>

    {log.length > 0 && <ol className="progress-log">{log.map((line, index) => <li key={index}>{line}</li>)}</ol>}
    {report && <>
      {report.removed.length > 0 && <div className="notice success"><Icon name="check" size={17} /><div><strong>Removed {report.removed.length} items.</strong></div></div>}
      {report.residuals.map((residual, index) => <div key={index} className="notice"><Icon name="info" size={17} /><div><strong>{residual.label}</strong> {residual.reason}
        {residual.portalUrl && <> <button className="button inline-link" onClick={() => openLink(residual.portalUrl!).catch(onError)}>Open portal <Icon name="external" size={12} /></button></>}</div></div>)}
    </>}

    {entries && entries.length === 0 && <section className="panel form-panel">
      <div className="panel-title"><Icon name="check" size={19} /><h2>Nothing left to undo</h2></div>
      <p className="panel-copy">The lab has no recorded changes in this tenant. To finish a full teardown, remove the sign-in app registration this tool created. You can set the tenant up again later in one step.</p>
      <div className="form-actions"><button className="button" onClick={removeSetup} disabled={!desktop || !!busy || !!operation}><Icon name={busy === "remove" ? "refresh" : "trash"} size={15} spin={busy === "remove"} />Remove tenant setup and forget this lab</button></div>
    </section>}
  </>;
}
