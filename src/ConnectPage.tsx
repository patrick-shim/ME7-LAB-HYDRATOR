import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ActivityLog } from "./HydratePage";
import { appMissing as appMissingIn, labLabel } from "./lab-view";
import type { ConnectFlow, Connecting } from "./connect";
import { Icon, desktop, engineError, type IconName } from "./ui";
import { KeyText } from "./components/KeyText";
import type { BrandName } from "./brand/icons";
import { T, mark, sentences, t, tx } from "./i18n";
import type { EdgeProfile, LogLine, ActiveSession, LabProfile, Subscription, SubscriptionList, TenantLabNotice } from "./types";
import { keepRead, recallRead } from "./kept";
import { Heading, BrandChip } from "./components/PageParts";

/** What Azure calls a subscription that cannot be used now, translated where it is shown. */
const SUBSCRIPTION_STATES: Record<string, string> = {
  disabled: mark("disabled"), warned: mark("warned"), pastdue: mark("past due"), deleted: mark("deleted"), expired: mark("expired"),
};
/** The list is read again after a day, or with Refresh. */
const SUBS_KEPT_MS = 24 * 3600_000;
const subscriptionState = (state: string) => SUBSCRIPTION_STATES[state.toLowerCase()] ? t(SUBSCRIPTION_STATES[state.toLowerCase()]) : state;

/** Above the steps, since tenant setup already opens a sign-in. Where this
 *  lab's sign-ins and portal pages open: the default browser, an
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
  return <section className="panel form-panel"><label className="field browser-field">{t("Open sign-ins and portals in")}
    <select value={value} onChange={event => choose(event.target.value)}>
      <option value="default">{t("Default browser")}</option>
      <option value="inprivate">{t("Edge InPrivate window (sign in fresh, nothing saved)")}</option>
      {profiles.map(p => <option key={p.directory} value={p.directory}>Edge: {label(p)}</option>)}
    </select>
    <KeyText as="span" className="field-hint">{value === "inprivate"
      ? t("Each sign-in opens a new InPrivate window, so no other account or saved sign-in gets in the way. Use it on a shared or work computer.")
      : t("Pick the Edge profile signed in to this lab tenant, or an InPrivate window, so pages never open in your work profile.")}</KeyText>
  </label></section>;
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

export function ConnectPage({ lab, session, log, notice, gaps, updating, running = null, resuming = false, appMissing = null, connecting = null, cancelling = false, setupFrom = null, connect, onAppMissing, onLab, onNext, onReadiness, onError }: {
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
  /** The setup or sign-in under way, on this lab or another: the window has one at a time. */
  connecting?: Connecting | null;
  /** Cancel was chosen for it, and it is about to end. */
  cancelling?: boolean;
  /** Since when the setup log of this lab is shown. */
  setupFrom?: number | null;
  connect: ConnectFlow;
  /** The subscription list found the sign-in app missing: the engine's message. */
  onAppMissing?: (message: string) => void;
  onLab: (lab: LabProfile) => void; onNext: () => void; onReadiness: () => void; onError: (value: unknown) => void;
}) {
  const [selecting, setSelecting] = useState(false);
  const work = connecting?.labId === lab.labId ? connecting.work : null;
  // Another lab's setup or sign-in holds the buttons here back too: it has the engine's one sign-in.
  const elsewhere = connecting && !work ? connecting : null;
  const busy = !!connecting || selecting;
  const [manual, setManual] = useState(false);
  const [again, setAgain] = useState(false);
  const [clientId, setClientId] = useState("");
  const [subs, setSubs] = useState<Subscription[]>([]);
  // Apart from busy: an Azure list that answers slowly holds back nothing else.
  const [loadingSubs, setLoadingSubs] = useState(false);
  const subsRead = useRef(0);
  const [subsWarning, setSubsWarning] = useState<string | null>(null);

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
  const account = session?.info.userPrincipalName ?? "";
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
      keepRead(`subscriptions.${lab.labId} ${account}`, result.warning || !result.subscriptions.length ? null : result.subscriptions);
    } catch (value) {
      if (!newest()) return;
      const gone = appMissingIn(value);
      if (gone && appMissingSeen.current) appMissingSeen.current(gone.message); else setSubsWarning(engineError(value));
    } finally { if (newest()) setLoadingSubs(false); }
  }, [lab.labId, account]);

  useEffect(() => {
    // The list belongs to the account that is signed in.
    const kept = session ? recallRead<Subscription[]>(`subscriptions.${lab.labId} ${account}`, SUBS_KEPT_MS) : null;
    setSubs(kept?.value ?? []); setSubsWarning(null);
    if (kept) return;
    if (session) void loadSubs(false);
    // Signed out: an answer on its way belongs to the sign-in that ended.
    else { subsRead.current += 1; setLoadingSubs(false); }
  }, [session, loadSubs, lab.labId, account]);

  async function selectSub(id: string) {
    if (!id) return;
    setSelecting(true);
    try { onLab(await invoke<LabProfile>("select_subscription", { labId: lab.labId, subscriptionId: id })); } catch (value) { onError(value); } finally { setSelecting(false); }
  }

  const missing = !!lab.clientId && !!appMissing;
  const ready = !!lab.clientId && !missing;
  // Said next to the buttons it holds back, not only at the top of the page.
  const setupWaits = !!running && work !== "setup";
  const signInWaits = !!running?.here && work !== "sign-in";
  const waitNote = (text: ReactNode) => <div className="notice turn" role="status"><Icon name="hourglass" size={17} /><KeyText as="div">{text}</KeyText></div>;
  const runningName = <strong>{tx(running?.label ?? "")}</strong>;
  const setupLines = setupFrom === null ? [] : log.filter(line => line.at >= setupFrom);
  return <>
    <Heading kicker={t("Lab {lab}", { lab: lab.labId })} title={t("Connect your tenant.")} text={t("Three short steps: a one-time sign-in app for this tenant, your Microsoft sign-in, and the Azure subscription that pays for the VM and logs.")} />

    {elsewhere && <div className="notice turn" role="status"><Icon name="hourglass" size={17} /><KeyText as="div">
      <T text="Lab {lab} is being set up or signed in now. This lab can go on when that ends." lab={<strong>{elsewhere.labId}</strong>} />{" "}
      <button className="button small ghost" onClick={() => connect.cancel(elsewhere)} disabled={cancelling}>{t("Cancel")}</button></KeyText></div>}

    <BrowserProfilePicker lab={lab} onLab={onLab} onError={onError} />

    <StepPanel n={1} done={ready} brand="entra-id" icon="key" title={t("Set up this tenant (one time)")}
      text={<T text={"Creates a small sign-in app (an \"app registration\", named Microsoft ME7 Lab Hydrator and tagged {tag}) in {tenant} that lets this program sign in to the tenant, and approves its permissions for your account only. Your browser opens a Microsoft sign-in: sign in as a Global Administrator of the lab tenant and accept."} tag={<code>me7-lab-hydrator</code>} tenant={<strong>{labLabel(lab)}</strong>} />}>
      {ready && !again && work !== "setup" && gaps.map((gap, index) => <div key={index} className="notice turn" role="status"><Icon name="key" size={17} /><KeyText as="div">{tx(gap)}</KeyText></div>)}
      {missing ? <>
        <div className="notice turn" role="alert"><Icon name="warning" size={17} /><KeyText as="div">{tx(appMissing ?? "")}</KeyText></div>
        <div className="form-actions"><button className="button primary" onClick={() => connect.findApp(lab.labId)} disabled={!desktop || busy || updating || setupWaits} title={updating ? t("Wait for the running operation to end.") : undefined}><Icon name={work === "setup" ? "refresh" : "search"} size={15} spin={work === "setup"} />{work === "setup" ? t("Setting up…") : t("Find the lab's sign-in app")}</button>
          {work === "setup" && <button className="button ghost" onClick={() => connect.cancel(connecting!)} disabled={cancelling} title={t("Stops waiting for the browser sign-in. Once you have signed in, the setup changes the tenant and can no longer be cancelled.")}>{t("Cancel")}</button>}</div>
      </> : ready && !again && work !== "setup" ? <div className="done-row"><span className="field-hint"><T text="App registration ready, client ID {id}" id={<code>{lab.clientId}</code>} /></span>
        <button className={gaps.length > 0 ? "button primary small" : "button ghost small"} onClick={() => setAgain(true)} disabled={busy || setupWaits} title={t("Run setup again when a new version needs more permissions or the app registration was removed.")}>{t("Set up this tenant again")}</button></div> : <>
        {again && <KeyText className="field-hint">{t("Setting up again adds any permission a newer version needs and keeps everything the lab built.")}</KeyText>}
        <div className="form-actions"><button className="button primary" onClick={() => { setAgain(false); void connect.setup(lab.labId); }} disabled={!desktop || busy || updating || setupWaits} title={updating ? t("Wait for the running operation to end.") : undefined}><Icon name={work === "setup" ? "refresh" : "key"} size={15} spin={work === "setup"} />{work === "setup" ? t("Setting up…") : again ? t("Run setup again") : t("Set up tenant")}</button>
          {work === "setup" ? <button className="button ghost" onClick={() => connect.cancel(connecting!)} disabled={cancelling} title={t("Stops waiting for the browser sign-in. Once you have signed in, the setup changes the tenant and can no longer be cancelled.")}>{t("Cancel")}</button>
          : again ? <button className="button ghost" onClick={() => setAgain(false)}>{t("Cancel")}</button> : <button className="button ghost" onClick={() => setManual(value => !value)} title={t("Most people skip this")}>{t("Advanced: use an app registration an admin already made")}</button>}</div>
        {manual && !again && <form className="inline-form" onSubmit={saveClientId}><label className="field">{t("Application (client) ID")}<input value={clientId} onChange={event => setClientId(event.target.value)} placeholder="00000000-0000-0000-0000-000000000000" spellCheck={false} required /></label><button className="button" type="submit" disabled={!!setupWaits}>{t("Use this app")}</button></form>}
        <PowerShellNote />
      </>}
      {setupWaits && waitNote(<T text="{operation} is running. Set up this tenant can start when it ends." operation={runningName} />)}
      {setupLines.length > 0 && <ActivityLog lines={setupLines} live={work === "setup"} title={t("Setup log")} />}
    </StepPanel>

    <StepPanel n={2} done={!!session} locked={!ready} brand="entra-id" icon="user" title={t("Sign in")}
      text={t("Your browser opens the Microsoft sign-in for this tenant. The app keeps the sign-in on this computer, so it signs in by itself when you restart or update it; Sign out forgets it. If another of your computers already made a lab in this tenant, this computer continues that lab.")}>
      {notice && (notice.tenantLab === lab.labId || notice.fromLab === lab.labId) && <div className="notice"><Icon name="info" size={17} /><KeyText as="div">{tx(notice.message)}</KeyText></div>}
      {session ? <div className="identity-row"><div className="identity-avatar" aria-hidden="true">{(session.info.displayName || session.info.userPrincipalName).slice(0, 1).toUpperCase()}</div><div className="identity-info"><strong>{session.info.displayName || session.info.userPrincipalName}</strong><span>{session.info.userPrincipalName}</span><div className="tenant-id">{t("{tenant}, tenant {id}", { tenant: session.info.tenantName, id: session.info.tenantId })}</div></div>
          <button className="button small" onClick={() => connect.signIn(lab.labId)} disabled={!desktop || !ready || busy || updating || signInWaits} title={updating ? t("Wait for the running operation to end.") : t("Sign in again, for example after activating a role in PIM or with another account of this tenant.")}><Icon name="refresh" size={14} spin={work === "sign-in"} />{work === "sign-in" ? t("Waiting for Microsoft sign-in…") : t("Sign in again")}</button>
          {work === "sign-in" && <button className="button small ghost" onClick={() => connect.cancel(connecting!)} disabled={cancelling}>{t("Cancel")}</button>}</div>
        : <div className="form-actions"><button className="button primary" onClick={() => connect.signIn(lab.labId)} disabled={!desktop || !ready || busy || updating || resuming || signInWaits} title={updating ? t("Wait for the running operation to end.") : undefined}><Icon name={work === "sign-in" || resuming ? "refresh" : "arrow"} size={15} spin={work === "sign-in" || resuming} />{work === "sign-in" ? t("Waiting for Microsoft sign-in…") : resuming ? t("Signing in with the sign-in kept on this computer…") : t("Sign in with Microsoft")}</button>
          {work === "sign-in" && <button className="button ghost" onClick={() => connect.cancel(connecting!)} disabled={cancelling}>{t("Cancel")}</button>}</div>}
      {signInWaits && waitNote(<T text="{operation} is running in this window. Sign in and the choice of subscription wait until it ends." operation={runningName} />)}
      {session?.roleWarning && <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{tx(session.roleWarning)}</KeyText></div>}
      {work === "sign-in" && <KeyText className="field-hint">{sentences(
        t("Finish the sign-in in your browser. If the Microsoft page shows an error (a blocked account, or the wrong tenant), it is not sent back to this app: read it there, then choose Cancel and sign in with the lab tenant's admin account."),
        t("If the page says the application was not found (AADSTS700016), choose Cancel, then Set up this tenant again."),
      )}</KeyText>}
    </StepPanel>

    <StepPanel n={3} done={!!lab.subscriptionId} locked={!session} brand="subscriptions" icon="billing" title={t("Choose the Azure subscription")}
      text={t("The test VM, its logs (a Log Analytics workspace), Foundry and a budget alert go into a new resource group (a folder for the lab's Azure resources) in this subscription. You need the Owner role on it: Global Administrator does not include Azure access.")}>
      {session && <div className="subscription-row"><label className="field">{t("Azure subscription")}<select value={lab.subscriptionId} onChange={event => selectSub(event.target.value)} disabled={busy || loadingSubs || signInWaits}>
        <option value="">{loadingSubs ? t("Loading your subscriptions…") : t("Choose a subscription…")}</option>
        {subs.map(item => <option key={item.id} value={item.id} disabled={item.state.toLowerCase() !== "enabled"}>{item.displayName} {item.state.toLowerCase() !== "enabled" ? `(${subscriptionState(item.state)})` : ""}</option>)}
        {lab.subscriptionId && !subs.some(item => item.id === lab.subscriptionId) && <option value={lab.subscriptionId}>{lab.subscriptionName || lab.subscriptionId}</option>}
      </select></label>
        <button className="button small" onClick={() => loadSubs(true)} disabled={busy || loadingSubs}><Icon name="refresh" size={14} spin={loadingSubs} />{t("Refresh")}</button></div>}
      {session && lab.subscriptionId && <KeyText className="field-hint">{lab.subscriptionId}</KeyText>}
      {subsWarning && <div className="notice"><Icon name="info" size={17} /><KeyText as="div">{tx(subsWarning)}</KeyText></div>}
      {subs.some(item => item.state.toLowerCase() !== "enabled") && <KeyText className="field-hint">{t("Greyed-out subscriptions are disabled, past due or expired in Azure and cannot hold the lab.")}</KeyText>}
    </StepPanel>

    <div className="form-actions end">
      <button className="button" disabled={!session} onClick={onReadiness}><Icon name="search" size={15} />{t("Run readiness scan (optional)")}</button>
      <button className="button primary" disabled={!session || !lab.subscriptionId} onClick={onNext}>{t("Continue")}<Icon name="arrow" size={15} /></button>
    </div>
  </>;
}

function PowerShellNote() {
  return <KeyText className="field-hint">{t("Runs inside the app: no PowerShell and no module is needed, on Windows or a Mac.")}</KeyText>;
}
