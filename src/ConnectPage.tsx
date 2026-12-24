import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ActivityLog } from "./HydratePage";
import { appMissing as appMissingIn, labLabel } from "./lab-view";
import { useEvent } from "./events";
import { Icon, desktop, errorText, type IconName } from "./ui";
import type { BrandName } from "./brand/icons";
import { T, sentences, t, tx } from "./i18n";
import type { EdgeProfile, LogLine, ActiveSession, LabProfile, SignedIn, Subscription, SubscriptionList, TenantLabNotice } from "./types";
import { Heading, BrandChip } from "./components/PageParts";

/** Where this lab's sign-ins and portal pages open: the default browser, an
 *  Edge InPrivate window, or one Edge profile (Windows and Mac, when Edge is installed). */
function BrowserProfilePicker({ lab, onLab, onError }: { lab: LabProfile; onLab: (lab: LabProfile) => void; onError: (value: unknown) => void }) {
  const [profiles, setProfiles] = useState<EdgeProfile[]>([]);
  const [using, setUsing] = useState<string | null>(null);
  const [edge, setEdge] = useState(false);
  useEffect(() => {
    if (!desktop) return;
    invoke<[EdgeProfile[], string | null, boolean]>("browser_profiles", { labId: lab.labId })
      .then(([list, current, installed]) => { setProfiles(list); setUsing(current); setEdge(Boolean(installed) || list.length > 0); })
      .catch(() => { setProfiles([]); setEdge(false); });
  }, [lab.labId, lab.browserProfile, lab.defaultDomain]);
  if (!edge) return null;
  async function choose(directory: string) {
    try { onLab(await invoke<LabProfile>("set_browser_profile", { labId: lab.labId, directory })); } catch (value) { onError(value); }
  }
  const label = (p: EdgeProfile) => p.userName ? `${p.name} (${p.userName})` : p.name;
  const value = using ?? "default";
  return <label className="field browser-field">{t("Open sign-ins and portals in")}
    <select value={value} onChange={event => choose(event.target.value)}>
      <option value="default">{t("Default browser")}</option>
      <option value="inprivate">{t("Edge InPrivate window (sign in fresh, nothing saved)")}</option>
      {profiles.map(p => <option key={p.directory} value={p.directory}>Edge: {label(p)}</option>)}
    </select>
    <span className="field-hint">{value === "inprivate"
      ? t("Each sign-in opens a new InPrivate window, so no other account or saved sign-in gets in the way. Use it on a shared or work computer.")
      : t("Pick the Edge profile signed in to this lab tenant, or an InPrivate window, so pages never open in your work profile.")}</span>
  </label>;
}

function StepPanel({ n, done, locked, brand, icon, title, children, text }: { n: number; done: boolean; locked?: boolean; brand: BrandName; icon: IconName; title: string; text: ReactNode; children?: ReactNode }) {
  return <section className={`panel step-panel ${done ? "complete" : ""} ${locked ? "locked" : ""}`}>
    <div className="step-panel-head">
      <span className={`step-number ${done ? "done" : ""}`}>{done ? <Icon name="check" size={16} /> : n}</span>
      <BrandChip brand={brand} icon={icon} />
      <div><h2>{title}</h2><p>{text}</p></div>
    </div>
    {children}
  </section>;
}

export function ConnectPage({ lab, session, log, notice, gaps, updating, running = null, resuming = false, appMissing = null, onAppMissing, onLab, onSession, onNotice, onNext, onReadiness, onError }: {
  lab: LabProfile; session: ActiveSession | null; log: LogLine[]; notice: TenantLabNotice | null;
  /** Permissions this version needs that the tenant's lab app lacks: Set up this tenant again adds them. */
  gaps: string[];
  /** An update is installing: the app restarts when it is done, so nothing starts meanwhile. */
  updating: boolean;
  /** A Hydrate, Dehydrate or other run on this lab: Set up this tenant waits for
   *  it (a setup can end the sign-in the run works with), and so does Sign in
   *  when this window runs it (a new sign-in replaces the run's). */
  running?: { label: string; here: boolean } | null;
  /** The window is signing in with the sign-in kept on this computer: Sign in
   * waits for it, as a browser sign-in started now would replace it. */
  resuming?: boolean;
  /** The engine's message when the sign-in app saved for this lab is no longer
   * in the tenant: step 1 is not done, and one button finds the current one. */
  appMissing?: string | null;
  /** A sign-in found the app missing (its message), or it is no longer so (null). */
  onAppMissing?: (message: string | null) => void;
  onLab: (lab: LabProfile) => void; onSession: (session: ActiveSession | null) => void;
  onNotice: (notice: TenantLabNotice) => Promise<void>; onNext: () => void; onReadiness: () => void; onError: (value: unknown) => void;
}) {
  const [busy, setBusy] = useState<"setup" | "sign-in" | "select" | null>(null);
  const [setupFrom, setSetupFrom] = useState<number | null>(null);
  const [manual, setManual] = useState(false);
  const [again, setAgain] = useState(false);
  const [clientId, setClientId] = useState("");
  const [subs, setSubs] = useState<Subscription[]>([]);
  // Apart from busy: an Azure list that answers slowly holds back nothing else.
  const [loadingSubs, setLoadingSubs] = useState(false);
  const subsRead = useRef(0);
  const [subsWarning, setSubsWarning] = useState<string | null>(null);
  const [roleWarning, setRoleWarning] = useState<string | null>(null);

  // Set up this tenant again started from the command line: the page shows it
  // as if its button was clicked, with the sign-in wait and Cancel.
  useEvent<{ labId: string; running: boolean }>("setup-running", useCallback(event => {
    if (event.labId !== lab.labId) return;
    if (event.running) { setBusy("setup"); setSetupFrom(Date.now()); setAgain(false); }
    else setBusy(current => current === "setup" ? null : current);
  }, [lab.labId]));

  async function setup() {
    setBusy("setup"); setSetupFrom(Date.now()); setAgain(false);
    try { onLab(await invoke<LabProfile>("setup_tenant", { labId: lab.labId })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  async function saveClientId(event: FormEvent) {
    event.preventDefault();
    try { onLab(await invoke<LabProfile>("set_client_id", { labId: lab.labId, clientId: clientId.trim() })); setManual(false); } catch (value) { onError(value); }
  }

  // Read through a ref: the list is loaded by an effect that must not start
  // over each time the page is drawn with a new function.
  const appMissingSeen = useRef(onAppMissing);
  appMissingSeen.current = onAppMissing;

  // Opening Connect never opens a browser by itself: only Refresh may, when
  // Azure asks for a sign-in the first one did not cover.
  const loadSubs = useCallback(async (interactive: boolean) => {
    // The newest read wins: one from before a new sign-in is not shown.
    const mine = ++subsRead.current;
    const newest = () => mine === subsRead.current;
    setLoadingSubs(true); setSubsWarning(null);
    try {
      const result = await invoke<SubscriptionList>("list_subscriptions", { interactive });
      if (!newest()) return;
      // The renewal for Azure found the sign-in app gone: that is step 1's to
      // say, with its button, not a warning under the list.
      const gone = appMissingIn(result.warning);
      if (gone && appMissingSeen.current) { appMissingSeen.current(gone.message); setSubs([]); setSubsWarning(null); }
      else { setSubs(result.subscriptions); setSubsWarning(result.warning); }
    } catch (value) {
      if (!newest()) return;
      const gone = appMissingIn(value);
      if (gone && appMissingSeen.current) appMissingSeen.current(gone.message); else setSubsWarning(errorText(value));
    } finally { if (newest()) setLoadingSubs(false); }
  }, []);

  useEffect(() => {
    if (session) void loadSubs(false);
    // Signed out: an answer on its way belongs to the sign-in that ended.
    else { subsRead.current += 1; setLoadingSubs(false); }
  }, [session, loadSubs]);

  // The one way on when the lab's sign-in app is gone: tenant setup finds the
  // tenant's current one (or makes one), and the sign-in follows by itself.
  async function findApp() {
    setBusy("setup"); setSetupFrom(Date.now()); setAgain(false);
    try { onLab(await invoke<LabProfile>("setup_tenant", { labId: lab.labId })); } catch (value) { onError(value); setBusy(null); return; }
    onAppMissing?.(null);
    await signIn();
  }

  async function signIn() {
    setBusy("sign-in");
    try {
      setSubs([]); setSubsWarning(null); setRoleWarning(null);
      const result = await invoke<SignedIn>("sign_in", { labId: lab.labId });
      setRoleWarning(result.roleWarning ?? null);
      if (result.notice) await onNotice(result.notice);
      onSession({ labId: result.labId, info: result.info });
      onLab((await invoke<LabProfile[]>("list_labs")).find(item => item.labId === result.labId) ?? lab);
    } catch (value) {
      // A new sign-in replaces the old one from its start: after a failed or
      // cancelled one, this window is signed out.
      if (session) onSession(null);
      // The sign-in app is gone: said in step 1 with its button, not as an error.
      const missing = appMissingIn(value);
      if (missing && onAppMissing) onAppMissing(missing.message); else onError(value);
    } finally { setBusy(null); }
  }

  async function cancel() {
    try { await invoke("cancel_sign_in"); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  async function selectSub(id: string) {
    if (!id) return;
    setBusy("select");
    try { onLab(await invoke<LabProfile>("select_subscription", { labId: lab.labId, subscriptionId: id })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  const missing = !!lab.clientId && !!appMissing;
  const ready = !!lab.clientId && !missing;
  // Said next to the buttons it holds back, not only at the top of the page.
  const setupWaits = !!running && busy !== "setup";
  const signInWaits = !!running?.here && busy !== "sign-in";
  const waitNote = (text: ReactNode) => <div className="notice turn" role="status"><Icon name="hourglass" size={17} /><div>{text}</div></div>;
  const runningName = <strong>{tx(running?.label ?? "")}</strong>;
  const setupLines = setupFrom === null ? [] : log.filter(line => line.at >= setupFrom);
  return <>
    <Heading kicker={t("Lab {lab}", { lab: lab.labId })} title={t("Connect your tenant.")} text={t("Three short steps: a one-time sign-in app for this tenant, your Microsoft sign-in, and the Azure subscription that pays for the VM and logs.")} />

    <StepPanel n={1} done={ready} brand="entra-id" icon="key" title={t("Set up this tenant (one time)")}
      text={<T text={"Creates a small sign-in app (an \"app registration\", named E7 Lab Hydrator and tagged {tag}) in {tenant} that lets this program sign in to the tenant, and approves its permissions for your account only. Your browser opens a Microsoft sign-in: sign in as a Global Administrator of the lab tenant and accept."} tag={<code>e7-lab-hydrator</code>} tenant={<strong>{labLabel(lab)}</strong>} />}>
      {ready && !again && busy !== "setup" && gaps.map((gap, index) => <div key={index} className="notice turn" role="status"><Icon name="key" size={17} /><div>{tx(gap)}</div></div>)}
      {missing ? <>
        <div className="notice turn" role="alert"><Icon name="warning" size={17} /><div>{tx(appMissing ?? "")}</div></div>
        <div className="form-actions"><button className="button primary" onClick={findApp} disabled={!desktop || !!busy || updating || setupWaits} title={updating ? t("Wait for the running operation to end.") : undefined}><Icon name={busy === "setup" ? "refresh" : "search"} size={15} spin={busy === "setup"} />{busy === "setup" ? t("Setting up…") : t("Find the lab's sign-in app")}</button>
          {busy === "setup" && <button className="button ghost" onClick={() => invoke("cancel_setup").catch(onError)} title={t("Stops waiting for the browser sign-in. Once you have signed in, the setup changes the tenant and can no longer be cancelled.")}>{t("Cancel")}</button>}</div>
      </> : ready && !again ? <div className="done-row"><span className="field-hint"><T text="App registration ready, client ID {id}" id={<code>{lab.clientId}</code>} /></span>
        <button className={gaps.length > 0 ? "button primary small" : "button ghost small"} onClick={() => setAgain(true)} disabled={!!busy || setupWaits} title={t("Run setup again when a new version needs more permissions or the app registration was removed.")}>{t("Set up this tenant again")}</button></div> : <>
        {again && <p className="field-hint">{t("Setting up again adds any permission a newer version needs and keeps everything the lab built.")}</p>}
        <div className="form-actions"><button className="button primary" onClick={setup} disabled={!desktop || !!busy || updating || setupWaits} title={updating ? t("Wait for the running operation to end.") : undefined}><Icon name={busy === "setup" ? "refresh" : "key"} size={15} spin={busy === "setup"} />{busy === "setup" ? t("Setting up…") : again ? t("Run setup again") : t("Set up tenant")}</button>
          {busy === "setup" ? <button className="button ghost" onClick={() => invoke("cancel_setup").catch(onError)} title={t("Stops waiting for the browser sign-in. Once you have signed in, the setup changes the tenant and can no longer be cancelled.")}>{t("Cancel")}</button>
          : again ? <button className="button ghost" onClick={() => setAgain(false)}>{t("Cancel")}</button> : <button className="button ghost" onClick={() => setManual(value => !value)} title={t("Most people skip this")}>{t("Advanced: use an app registration an admin already made")}</button>}</div>
        {manual && !again && <form className="inline-form" onSubmit={saveClientId}><label className="field">{t("Application (client) ID")}<input value={clientId} onChange={event => setClientId(event.target.value)} placeholder="00000000-0000-0000-0000-000000000000" spellCheck={false} required /></label><button className="button" type="submit">{t("Use this app")}</button></form>}
        <PowerShellNote />
      </>}
      {setupWaits && waitNote(<T text="{operation} is running on this lab. Set up this tenant can start when it ends." operation={runningName} />)}
      {setupLines.length > 0 && <ActivityLog lines={setupLines} live={busy === "setup"} title={t("Setup log")} />}
    </StepPanel>

    <StepPanel n={2} done={!!session} locked={!ready} brand="entra-id" icon="user" title={t("Sign in")}
      text={t("Your browser opens the Microsoft sign-in for this tenant. The app keeps the sign-in on this computer, so it signs in by itself when you restart or update it; Sign out forgets it. If another of your computers already made a lab in this tenant, this computer continues that lab.")}>
      <BrowserProfilePicker lab={lab} onLab={onLab} onError={onError} />
      {notice && (notice.tenantLab === lab.labId || notice.fromLab === lab.labId) && <div className="notice"><Icon name="info" size={17} /><div>{tx(notice.message)}</div></div>}
      {session ? <div className="identity-row"><div className="identity-avatar" aria-hidden="true">{(session.info.displayName || session.info.userPrincipalName).slice(0, 1).toUpperCase()}</div><div className="identity-info"><strong>{session.info.displayName || session.info.userPrincipalName}</strong><span>{session.info.userPrincipalName}</span><div className="tenant-id">{t("{tenant}, tenant {id}", { tenant: session.info.tenantName, id: session.info.tenantId })}</div></div>
          <button className="button small" onClick={signIn} disabled={!desktop || !ready || !!busy || updating || signInWaits} title={updating ? t("Wait for the running operation to end.") : t("Sign in again, for example after activating a role in PIM or with another account of this tenant.")}><Icon name="refresh" size={14} spin={busy === "sign-in"} />{busy === "sign-in" ? t("Waiting for Microsoft sign-in…") : t("Sign in again")}</button>
          {busy === "sign-in" && <button className="button small ghost" onClick={cancel}>{t("Cancel")}</button>}</div>
        : <div className="form-actions"><button className="button primary" onClick={signIn} disabled={!desktop || !ready || !!busy || updating || resuming || signInWaits} title={updating ? t("Wait for the running operation to end.") : undefined}><Icon name={busy === "sign-in" || resuming ? "refresh" : "arrow"} size={15} spin={busy === "sign-in" || resuming} />{busy === "sign-in" ? t("Waiting for Microsoft sign-in…") : resuming ? t("Signing in with the sign-in kept on this computer…") : t("Sign in with Microsoft")}</button>
          {busy === "sign-in" && <button className="button ghost" onClick={cancel}>{t("Cancel")}</button>}</div>}
      {signInWaits && waitNote(<T text="{operation} is running on this lab with this window's sign-in. Sign in can start when it ends." operation={runningName} />)}
      {session && roleWarning && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{tx(roleWarning)}</div></div>}
      {busy === "sign-in" && <p className="field-hint">{sentences(
        t("Finish the sign-in in your browser. If the Microsoft page shows an error (a blocked account, or the wrong tenant), it is not sent back to this app: read it there, then choose Cancel and sign in with the lab tenant's admin account."),
        t("If the page says the application was not found (AADSTS700016), choose Cancel, then Set up this tenant again."),
      )}</p>}
    </StepPanel>

    <StepPanel n={3} done={!!lab.subscriptionId} locked={!session} brand="subscriptions" icon="billing" title={t("Choose the Azure subscription")}
      text={t("The test VM, its logs (a Log Analytics workspace), Foundry and a budget alert go into a new resource group (a folder for the lab's Azure resources) in this subscription. You need the Owner role on it: Global Administrator does not include Azure access.")}>
      {session && <div className="subscription-row"><label className="field">{t("Azure subscription")}<select value={lab.subscriptionId} onChange={event => selectSub(event.target.value)} disabled={!!busy || loadingSubs}>
        <option value="">{loadingSubs ? t("Loading your subscriptions…") : t("Choose a subscription…")}</option>
        {subs.map(item => <option key={item.id} value={item.id} disabled={item.state.toLowerCase() !== "enabled"}>{item.displayName} {item.state.toLowerCase() !== "enabled" ? `(${item.state})` : ""}</option>)}
        {lab.subscriptionId && !subs.some(item => item.id === lab.subscriptionId) && <option value={lab.subscriptionId}>{lab.subscriptionName || lab.subscriptionId}</option>}
      </select>{lab.subscriptionId && <span className="field-hint">{lab.subscriptionId}</span>}</label>
        <button className="button small" onClick={() => loadSubs(true)} disabled={!!busy || loadingSubs}><Icon name="refresh" size={14} spin={loadingSubs} />{t("Refresh")}</button></div>}
      {subsWarning && <div className="notice"><Icon name="info" size={17} /><div>{tx(subsWarning)}</div></div>}
      {subs.some(item => item.state.toLowerCase() !== "enabled") && <p className="field-hint">{t("Greyed-out subscriptions are disabled, past due or expired in Azure and cannot hold the lab.")}</p>}
    </StepPanel>

    <div className="form-actions end">
      <button className="button" disabled={!session} onClick={onReadiness}><Icon name="search" size={15} />{t("Run readiness scan (optional)")}</button>
      <button className="button primary" disabled={!session || !lab.subscriptionId} onClick={onNext}>{t("Continue")}<Icon name="arrow" size={15} /></button>
    </div>
  </>;
}

function PowerShellNote() {
  return <p className="field-hint">{t("Runs inside the app: no PowerShell and no module is needed, on Windows or a Mac.")}</p>;
}
