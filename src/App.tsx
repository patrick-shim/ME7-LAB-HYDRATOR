import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { scrollBehavior } from "./scroll";
import { invoke } from "@tauri-apps/api/core";
import pkg from "../package.json";
import { useEvent } from "./events";
import { SignInDialog, useSignInWait } from "./components/SignInDialog";
import { HydratePage, type CachedPlan } from "./HydratePage";
import { ReadinessPanel } from "./ReadinessPanel";
import { ComputerCheckDialog, ComputerPanel, useComputerCheck } from "./ComputerCheck";
import { appMissing, gapsUnread, keepUnchanged, landingPage, labLabel, operationTarget, reachablePages, type LabGaps, type Page } from "./lab-view";
import { Icon, desktop, engineError, openLink } from "./ui";
import { KeyText } from "./components/KeyText";
import { LABS_PAGE, menuGroup, menuItem } from "./menu";
import { Sidebar } from "./components/Sidebar";
import { OperationBanner, StatusPill } from "./components/RunStatus";
import { useLabRun } from "./lab-run";
import { askToNotify, notify } from "./notify";
import { operationWords } from "./operation-words";
import { CLOSING_LINE, PRODUCT_NAME } from "./copy/taglines";
import { recall, remember } from "./remembered";
import { T, sentences, t, tx, useLang } from "./i18n";
import type { ActiveSession, LabProfile, Notice, PlaybookRun, SignedIn, TenantLabNotice, ThreatArticleLook, UpdateStatus } from "./types";
import { MaintainerNotice, Heading, NeedSignIn } from "./components/PageParts";
import { Markdown } from "./components/Markdown";
import { LabsPage } from "./LabsPage";
import { ConnectPage } from "./ConnectPage";
import { useConnect } from "./connect";
import { OptionsPage } from "./OptionsPage";
import { OverviewPage } from "./OverviewPage";
import { SettingsPage, type Theme } from "./SettingsPage";
import { HelpPage } from "./HelpPage";
import { BuildRecord } from "./components/BuildRecord";
import { DesktopPage } from "./practice/DesktopPage";
import { AgentPage, useAgentChats } from "./practice/AgentPage";
import { SignalsPage } from "./practice/SignalsPage";
import { HuntingPage } from "./practice/HuntingPage";
import { WebAppPage } from "./practice/WebAppPage";
import { IdentityPage } from "./practice/IdentityPage";
import { PlaybooksPage } from "./practice/PlaybooksPage";
import { Boundary } from "./components/Boundary";
import { DehydratePage } from "./DehydratePage";
import { computerNeedsYou } from "./computer-view";
import { isCleanup } from "./cleanup";
import { usePlaybookRuns, waitsForYou } from "./playbook-runs";
import { behind, exposureChanged, forgetExposure, keepExposureOf, readingOf, runsMark } from "./practice/exposure";
import { dropReads } from "./kept";
import { sessionPage, useThreatArticles } from "./threat-articles";

const VERSION: string = pkg.version;

export default function App() {
  // The window's language: every page re-renders when it changes.
  const lang = useLang();
  const [labs, setLabs] = useState<LabProfile[]>([]);
  const [labId, setLabIdState] = useState<string | null>(null);
  const [session, setSession] = useState<ActiveSession | null>(null);
  const [page, setPage] = useState<Page>("labs");
  // A playbook chosen in Hydrate's scenario tree or on Defender hunting, shown when Perception playbooks opens.
  const [playbookFocus, setPlaybookFocus] = useState<string | null>(null);
  const clearPlaybookFocus = useCallback(() => setPlaybookFocus(null), []);
  const [error, setError] = useState<string | null>(null);
  const clearError = useCallback(() => setError(null), []);
  const [theme, setTheme] = useState<Theme>(() => document.documentElement.dataset.theme === "light" ? "light" : "dark");
  useEffect(() => { document.documentElement.dataset.theme = theme; remember("theme", theme); }, [theme]);

  const setLabId = useCallback((id: string | null) => {
    setLabIdState(id);
    remember("lastLab", id);
  }, []);

  const lab = labs.find(item => item.labId === labId) ?? null;
  const signedIn = !!session && !!lab && session.labId === lab.labId;
  const reachable = reachablePages(lab, signedIn);
  // The engine found that the sign-in app saved for a lab is no longer in
  // the tenant (before a sign-in, at start with the kept sign-in, or in a
  // renewal): Connect shows step 1 as not done, with the one button that
  // finds the current one. Kept with the lab and the client ID it was said
  // about, so it ends by itself once the lab has another one.
  const [appGone, setAppGone] = useState<{ labId: string; clientId: string; message: string } | null>(null);
  const noteAppGone = useCallback((forLab: string, value: unknown): boolean => {
    const gone = appMissing(value);
    if (gone) setAppGone({ labId: forLab, ...gone });
    return !!gone;
  }, []);
  // The lab now open, read when an error comes in: fail stays the same
  // function when another lab is chosen, so nothing that waits on it starts over.
  const openLab = useRef(labId);
  openLab.current = labId;
  const fail = useCallback((value: unknown) => {
    // Also said on Connect with its button; the error stays, as it names the button.
    if (openLab.current) noteAppGone(openLab.current, value);
    setError(engineError(value));
  }, [noteAppGone]);
  // Permissions a newer version needs that this tenant's lab app was set up
  // without: said on Connect, Hydrate and Overview until setup adds them.
  // Kept with the lab they were read for: a late answer for a lab you left never shows on another.
  const [gapsFor, setGapsFor] = useState<LabGaps>({ labId: "", gaps: [] });
  const computer = useComputerCheck(fail);
  // The run under way, its log and how the last one ended, whichever page is open.
  const { operation, titles, step, waits, needYou, stepStarted, log, addLog, ended, setEnded, cleanupReport, runOperation, labRenamed } = useLabRun({ onAsk: clearError, onError: fail, onRefused: noteAppGone });
  const [updates, setUpdates] = useState<UpdateStatus | null>(null);
  const [updateSeen, setUpdateSeen] = useState(false);
  useEffect(() => { if (desktop) invoke<UpdateStatus>("update_status").then(setUpdates).catch(() => {}); }, []);
  // The check at start reports here when it could not install (a run going on, no network).
  const [notices, setNotices] = useState<Notice[]>([]);
  const [noticesSeen, setNoticesSeen] = useState<string[]>([]);
  useEffect(() => { if (desktop) invoke<Notice[]>("notices").then(setNotices).catch(() => {}); }, []);
  useEvent<Notice[]>("notices", useCallback(next => setNotices(next), []));
  useEvent<UpdateStatus>("update-status", useCallback(next => setUpdates(next), []));
  const agentChat = useAgentChats();
  // Lab option New threat articles: the last run it started by itself.
  const [articleRun, setArticleRun] = useState<{ labId: string; look: ThreatArticleLook } | null>(null);
  useThreatArticles(signedIn && lab.options?.threatArticles ? lab.labId : null, useCallback((forLab: string, look: ThreatArticleLook) => {
    setArticleRun({ labId: forLab, look });
    if (look.sessionId) notify(t("Perception started Protect against a threat on a new article: {title}", { title: look.article.title }));
  }, []));
  const playbookRuns = usePlaybookRuns(signedIn ? lab.labId : null, page === "playbooks", useCallback((run: PlaybookRun) => {
    notify(run.status === "succeeded" && !run.noReport ? t("{playbook} is done. See the result in Perception.", { playbook: run.playbook }) : t("{playbook} stopped before it was done. See why in Perception.", { playbook: run.playbook }));
  }, []), useCallback((run: PlaybookRun) => notify(t("Perception waits for your approval: {playbook}", { playbook: run.name || run.playbook })), []));
  // Web app attack and defense shows the same runs: once one of them moves on, it is read again there.
  const webRuns = playbookRuns.runs && lab ? `${lab.labId} ${runsMark(playbookRuns.runs)}` : null;
  useEffect(() => {
    const view = lab && readingOf(lab.labId).kept?.view;
    if (view && playbookRuns.runs && behind(view, playbookRuns.runs)) exposureChanged(lab.labId);
    // Only when a run changed, not each time the list is read.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [webRuns]);
  const [closing, setClosing] = useState<string | null>(null);
  useEvent<string>("closing-after-run", useCallback(label => setClosing(label), []));
  const signInWait = useSignInWait();
  const [resuming, setResuming] = useState(false);

  // The plan each lab last read, so returning to Hydrate does not re-read the tenant.
  const [plans, setPlans] = useState<Record<string, CachedPlan>>({});
  // A plan is what one sign-in could read with the lab's settings of that
  // moment. With another sign-in, other settings or after a run it is read
  // again, and a read that started before that is not kept. Dropped before
  // the pages' own effects, so what they read next counts as new.
  const plansFrom = useRef(0);
  const dropPlans = useCallback(() => { plansFrom.current = Date.now(); setPlans({}); }, []);
  useLayoutEffect(dropPlans, [session, dropPlans]);
  useLayoutEffect(dropReads, [session]);
  const runsOn = operation?.labId;
  useLayoutEffect(() => runsOn === undefined ? undefined : dropPlans, [runsOn, dropPlans]);
  const savePlan = useCallback((id: string, plan: CachedPlan, readFrom: number) => {
    if (readFrom >= plansFrom.current) setPlans(previous => ({ ...previous, [id]: plan }));
  }, []);

  // Said when it is drawn, so the notice follows a change of language.
  const endNotice = ended?.say() ?? null;
  // A failure or the end of a run is said at the top of the page: bring it into
  // view, so a button pressed far down the page never seems to do nothing.
  const [arrived, setArrived] = useState(0);
  const main = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!arrived) return;
    window.scrollTo({ top: 0 });
    // Hydrate opens with its run, not a title, and a page can still be reading.
    const title = main.current?.querySelector<HTMLElement>("h1") ?? main.current;
    if (!title) return;
    title.tabIndex = -1;
    title.focus({ preventScroll: true });
  }, [arrived]);
  const errorRef = useRef<HTMLDivElement>(null);
  const endedRef = useRef<HTMLDivElement>(null);
  useEffect(() => { if (error) showNotice(errorRef.current); }, [error]);
  useEffect(() => { if (ended) showNotice(endedRef.current); }, [ended]);
  // Setup gave the lab a new app registration: the sign-in made with the old one ends.
  useEvent<{ labId: string; reason: string }>("session-ended", useCallback(ended => {
    setSession(current => current?.labId === ended.labId ? null : current);
    addLog("turn", ended.reason);
  }, [addLog]));

  const refreshLabs = useCallback(async () => {
    const list = await invoke<LabProfile[]>("list_labs");
    // A lab that reads the same stays the object it was: nothing that follows it starts over.
    setLabs(previous => keepUnchanged(previous, list));
    keepExposureOf(list.map(item => item.labId));
    return list;
  }, []);

  // The saved labs can change behind the window: Remove Active Directory
  // turns its option off, and the command line saves options and sign-ins
  // to the same file. Read them again when an operation ends and when the
  // window comes back to the front, so a later save here never writes an
  // old copy of the options over the new one.
  const hadOperation = useRef(operation);
  useEffect(() => {
    if (!desktop) return;
    const before = hadOperation.current;
    if (before && !operation) {
      // What was read of the lab's web apps is from before the run.
      if (before.kind === "dehydrate") forgetExposure(before.labId); else if (before.kind !== "update") exposureChanged(before.labId);
      refreshLabs().catch(() => {});
    }
    hadOperation.current = operation;
  }, [operation, refreshLabs]);
  useEffect(() => {
    if (!desktop) return;
    const read = () => { refreshLabs().catch(() => {}); };
    window.addEventListener("focus", read);
    return () => window.removeEventListener("focus", read);
  }, [refreshLabs]);

  const idle = !operation;
  useEffect(() => {
    if (!desktop || !signedIn || !lab) { setGapsFor({ labId: "", gaps: [] }); return; }
    const labId = lab.labId;
    let current = true;
    invoke<string[]>("lab_app_permission_gaps", { labId, page: null })
      .then(found => { if (current) setGapsFor({ labId, gaps: found }); })
      // A read that failed says nothing: the notices that were showing for this lab stay.
      .catch(() => { if (current) setGapsFor(shown => gapsUnread(shown, labId)); });
    return () => { current = false; };
  }, [lab, signedIn, session, idle]);
  const gaps = lab && gapsFor.labId === lab.labId ? gapsFor.gaps : [];

  const acceptLab = useCallback((profile: LabProfile) => {
    setLabs(previous => previous.some(item => item.labId === profile.labId) ? previous.map(item => item.labId === profile.labId ? profile : item) : [...previous, profile]);
    dropPlans();
  }, [dropPlans]);
  // Set up this tenant saved the lab (also when the command line started it):
  // Connect shows its app registration, and the permission notices are read again.
  useEvent<LabProfile>("lab-saved", acceptLab);

  // Sign-in (here or from the command line) found the tenant's lab, made on
  // another computer: this computer now works on that lab.
  const [labNotice, setLabNotice] = useState<TenantLabNotice | null>(null);
  const continueLab = useCallback(async (notice: TenantLabNotice) => {
    setLabNotice(notice);
    if (!notice.continued) return;
    // A run this window started is still its own, with its result and its
    // notification, not one "started elsewhere".
    labRenamed(notice.fromLab, notice.tenantLab);
    await refreshLabs();
    // Another lab chosen meanwhile stays open: only a window on this lab follows it.
    if (openLab.current === notice.fromLab) setLabId(notice.tenantLab);
    const active = await invoke<ActiveSession | null>("get_session");
    if (active) setSession(current => current?.labId === active.labId ? current : active);
  }, [refreshLabs, setLabId, labRenamed]);
  // Hydrate after a Dehydrate that removed the whole lab builds a new lab,
  // named for the time it starts (here or from the command line): the window
  // follows the lab to its new id.
  useEvent<TenantLabNotice>("lab-renamed", useCallback(notice => { continueLab(notice).catch(fail); }, [continueLab, fail]));
  // The command line forgot a lab through this window (forget-lab, remove-setup):
  // the list follows, and a window on that lab goes back to Labs.
  useEvent<string>("lab-forgotten", useCallback(gone => {
    if (gone === labId) { setSession(null); setLabId(null); setPage("labs"); }
    refreshLabs().catch(fail);
  }, [labId, setLabId, refreshLabs, fail]));
  useEvent<TenantLabNotice>("lab-continued", useCallback(notice => { continueLab(notice).catch(fail); }, [continueLab, fail]));

  useEffect(() => {
    if (!desktop) return;
    Promise.all([refreshLabs(), invoke<ActiveSession | null>("get_session")]).then(([list, active]) => {
      if (active) {
        setSession(active);
        setLabId(active.labId);
        setPage(landingPage(list.find(item => item.labId === active.labId), true));
        return;
      }
      // Reopen the lab used last time, so a returning user is one click from signing in.
      const last = recall("lastLab");
      const pick = list.find(item => item.labId === last) ?? (list.length === 1 ? list[0] : null);
      if (!pick) return;
      setLabIdState(pick.labId); setPage("connect");
      if (!pick.clientId) return;
      // The sign-in kept on this computer signs the window in again, also
      // after an update; without one (or when Microsoft no longer takes it)
      // Connect asks as usual.
      setResuming(true);
      // Sign in on Connect waits for it, 30 seconds at most: a browser
      // sign-in started after that wins, and a late resume then gives way.
      const limit = window.setTimeout(() => setResuming(false), 30_000);
      invoke<SignedIn | null>("resume_sign_in", { labId: pick.labId }).then(async resumed => {
        if (!resumed) return;
        const fresh = await refreshLabs();
        setSession({ labId: resumed.labId, info: resumed.info, roleWarning: resumed.roleWarning });
        // Another lab chosen while this one signed in: the window stays there.
        if (openLab.current !== pick.labId && openLab.current !== resumed.labId) return;
        setLabId(resumed.labId);
        const next = landingPage(fresh.find(item => item.labId === resumed.labId), true);
        setPage(current => current === "connect" ? next : current);
      }).catch(value => {
        // The kept sign-in was made with a sign-in app that is gone: Connect says so in step 1.
        if (!noteAppGone(pick.labId, value)) fail(value);
      }).finally(() => { window.clearTimeout(limit); setResuming(false); });
    }).catch(fail);
  }, [refreshLabs, fail, setLabId]);

  const { connecting, cancelling, setupFrom, connect } = useConnect({
    session: () => session, onLab: acceptLab, onSession: setSession, onNotice: continueLab, onError: fail,
    onAppMissing: (forLab, message) => { if (message) noteAppGone(forLab, message); else setAppGone(gone => gone?.labId === forLab ? null : gone); },
  });

  function go(next: Page) {
    setError(null);
    setPage(next);
    // Another page starts at its top, with the keyboard and the screen reader
    // on its title, not where the last page was left.
    if (next !== page) setArrived(count => count + 1);
  }

  function chooseLab(id: string) {
    setLabId(id);
    go(landingPage(labs.find(item => item.labId === id), session?.labId === id));
  }

  // The pill and the banner's Open Hydrate: the running operation's page, on
  // the lab it runs for, whichever lab the window is on.
  function openOperation() {
    const target = operation && operationTarget(operation, labs, reachable);
    if (!target) return;
    if (target.labId) setLabId(target.labId);
    go(target.page);
  }

  async function signOut() {
    try { await invoke("sign_out", { labId: session?.labId }); setSession(null); go("connect"); } catch (value) { fail(value); }
  }

  const pageName = t(menuItem(page)?.name ?? LABS_PAGE);
  const group = menuGroup(page);
  // An app update belongs to no lab: the banner says the app restarts.
  const otherLabRunning = !!operation && !!lab && operation.kind !== "update" && operation.labId !== lab.labId;

  // What every practice page is given.
  const practice = { signedIn, operation, locked: !!operation || !signedIn,
    why: operation ? t("Wait for the running operation to end.") : !signedIn ? t("Sign in on Connect first.") : undefined, onConnect: () => go("connect"), onOptions: () => go("options"), onHydrate: () => go("hydrate"), onError: fail };

  return <div className="app">
    <Sidebar labs={labs} lab={lab} page={page} reachable={reachable} building={operation?.kind === "hydrate"} version={VERSION}
      attention={{ readiness: computerNeedsYou(computer.items, !!computer.running), settings: updates?.last === "available" || updates?.last === "failed" }}
      onLab={chooseLab} onGo={go} />

    {computer.open && <ComputerCheckDialog items={computer.items} running={computer.running} log={computer.log} busy={operation?.label ?? null} checkedAt={computer.checkedAt}
      onRun={(repair, only) => { void computer.run(repair, only); }} onClose={() => computer.setOpen(false)} />}

    <div className="workspace">
      <header className="topbar">
        <div className="breadcrumb">{lab && <>{labLabel(lab)}<Icon name="chevron" size={11} /></>}{group && <><span>{t(group)}</span><Icon name="chevron" size={11} /></>}<strong>{pageName}</strong></div>
        <span className="version-pill" title={`${PRODUCT_NAME} ${VERSION}`}>v{VERSION}</span>
        <StatusPill operation={operation} titles={titles} step={step} waits={waits} needYou={needYou.length} onOpen={openOperation} />
        <div className="tenant-pill"><i className={`status-dot ${signedIn ? "connected" : ""}`} /><span>{signedIn ? session!.info.userPrincipalName : t("Not signed in")}</span>
          {signedIn && <button className="button small ghost" onClick={signOut} disabled={!!operation || !!connecting} title={operation ? t("{operation} is running", { operation: tx(operation.label) }) : undefined}><Icon name="logout" size={13} />{t("Sign out")}</button>}</div>
      </header>
      <main ref={main}>
        {!desktop && <div className="notice"><Icon name="info" size={17} /><KeyText as="div"><strong>{t("Desktop runtime required.")}</strong> <T text="This browser preview cannot reach a tenant. Start the app with {command}." command={<code>npm run desktop</code>} /></KeyText></div>}
        {updates?.justUpdated && !updateSeen && <div className="notice success" role="status"><Icon name="check" size={17} /><KeyText as="div">
          <strong>{t("Updated to {version}", { version: updates.justUpdated.to })}</strong> {sentences(t("(from {version}).", { version: updates.justUpdated.from }), t("Your labs, sign-ins and logs are as they were."))}
          {updates.justUpdated.notes && <details className="update-notes"><summary>{t("What changed")}</summary><Markdown text={updates.justUpdated.notes} /></details>}
        </KeyText><button className="dismiss" onClick={() => setUpdateSeen(true)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button></div>}
        {notices.filter(notice => !noticesSeen.includes(notice.id)).map(notice => <MaintainerNotice key={notice.id} notice={notice} titles={titles} onDismiss={() => setNoticesSeen([...noticesSeen, notice.id])} />)}
        {operation && (page !== "hydrate" || operation.kind === "update") && <OperationBanner operation={operation} step={step} titles={titles} waits={waits} needYou={operation.kind === "hydrate" && page !== "hydrate" ? needYou : []} onOpen={openOperation} />}
        {!operation && ended && endNotice && !(ended.kind === "portal" && !ended.outside && page === "hydrate" && ended.labId === lab?.labId) && <div ref={endedRef} tabIndex={-1} className={`notice ${endNotice.tone === "error" ? "error" : endNotice.tone === "done" ? "success" : "turn"}`} role="status">
          <Icon name={endNotice.tone === "done" ? "check" : endNotice.tone === "turn" ? "hand" : endNotice.tone === "error" ? "warning" : "info"} size={17} />
          <KeyText as="div">{endNotice.text}
            {endNotice.items.length > 0 && <ul>{endNotice.items.map((item, index) => <li key={index}>{item}</li>)}</ul>}
            {(endNotice.tone !== "done" || ended.outside) && labs.some(item => item.labId === ended.labId) && (() => {
              const target: Page = isCleanup(ended.kind) ? "dehydrate" : "hydrate";
              return page !== target && <> <button className="button small ghost" onClick={() => { setLabId(ended.labId); go(target); }}>{target === "dehydrate" ? t("Open Dehydrate") : t("Open Hydrate")}</button></>;
            })()}</KeyText>
          <button className="dismiss" onClick={() => setEnded(null)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button>
        </div>}
        {articleRun && articleRun.labId === lab?.labId && <div className={`notice ${articleRun.look.problem ? "turn" : "success"}`} role="status"><Icon name={articleRun.look.problem ? "warning" : "pulse"} size={17} />
          <KeyText as="div">{articleRun.look.problem
            ? sentences(t("The app asked Perception to start Protect against a threat on a new article: {title}", { title: articleRun.look.article.title }), tx(articleRun.look.problem))
            : <>{t("Perception started Protect against a threat on a new article: {title}", { title: articleRun.look.article.title })} <button className="button small ghost" onClick={() => openLink(sessionPage(articleRun.look.sessionId)).catch(fail)}>{t("Open the run")} <Icon name="external" size={12} /></button></>}</KeyText>
          <button className="dismiss" onClick={() => setArticleRun(null)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button></div>}
        {/* Web app attack and defense says it beside the host. */}
        {!(page === "webapp" && lab?.options?.easm) && (playbookRuns.runs ?? []).filter(waitsForYou).map(run => <div key={run.id} className="notice turn" role="status"><Icon name="hand" size={17} /><KeyText as="div">
          <strong>{t("Perception waits for your approval: {playbook}", { playbook: run.name || run.playbook })}</strong> {t("Nothing is tested until you open the run and approve what it asks, such as its test plan.")}{" "}
          <button className="button small" onClick={() => openLink(sessionPage(run.id)).catch(fail)}>{t("Open the run")} <Icon name="external" size={12} /></button></KeyText></div>)}
        {closing && <div className="notice turn" role="status"><Icon name="hourglass" size={17} /><div>{t("The window closes by itself when {operation} ends.", { operation: operationWords(closing).name })}</div></div>}
        {resuming && !session && <div className="notice" role="status"><Icon name="refresh" size={17} spin /><KeyText as="div">{t("Signing in with the sign-in kept on this computer…")}</KeyText></div>}
        {signInWait && <SignInDialog key={signInWait.id} waiting={signInWait} />}
        {error && <div ref={errorRef} tabIndex={-1} className="notice error" role="alert"><Icon name="warning" size={17} /><KeyText as="div">{tx(error)}</KeyText><button className="dismiss" onClick={() => setError(null)} aria-label={t("Dismiss error")}><Icon name="cross" size={15} /></button></div>}

        {(page === "hydrate" || page === "overview") && signedIn && gaps.map((gap, index) => <div key={index} className="notice turn" role="status"><Icon name="key" size={17} /><KeyText as="div">{tx(gap)} <button className="button small ghost" onClick={() => go("connect")}>{t("Open Connect")}</button></KeyText></div>)}

        <Boundary shows={`${page} ${labId ?? ""}`}>
          {page === "labs" && <LabsPage labs={labs} selected={labId} busyLab={operation?.labId ?? null} onChoose={chooseLab} onCreated={profile => { acceptLab(profile); chooseLab(profile.labId); }} onForget={async id => {
            const message = await invoke<string>("forget_lab", { labId: id });
            if (id === labId) { setLabId(null); setSession(null); }
            await refreshLabs();
            return message;
          }} onError={fail} />}
          {page === "connect" && lab && <ConnectPage key={lab.labId} lab={lab} session={signedIn ? session : null} log={log} notice={labNotice} gaps={gaps} updating={operation?.kind === "update"} running={operation && operation.kind !== "update" && (operation.labId === lab.labId || operation.where !== "elsewhere") ? { label: operation.label, here: operation.where !== "elsewhere" } : null} resuming={resuming && !session} appMissing={appGone && appGone.labId === lab.labId && appGone.clientId === lab.clientId.toLowerCase() ? appGone.message : null} onAppMissing={message => noteAppGone(lab.labId, message)} connecting={connecting} cancelling={cancelling} setupFrom={setupFrom?.labId === lab.labId ? setupFrom.at : null} connect={connect} onLab={acceptLab} onNext={() => go(lab.options ? "hydrate" : "options")} onReadiness={() => go("readiness")} onError={fail} />}
          {page === "readiness" && <>
            <Heading kicker={t("Readiness")} title={t("See what is already in place.")} text={t("Two optional checks: what the app needs on this computer, and a read-only look at the tenant's licenses, roles, connectors and pay-as-you-go settings.")} />
            <ComputerPanel items={computer.items} running={!!computer.running} onOpen={() => computer.setOpen(true)} />
            {!lab ? <div className="notice"><Icon name="info" size={17} /><KeyText as="div">{labs.length ? t("Pick a lab first to check its tenant.") : t("Add your lab tenant first, then the app can check it.")} <button className="button small" onClick={() => go("labs")}>{t("Open Labs")}</button></KeyText></div>
              : !signedIn ? <NeedSignIn onGo={() => go("connect")} /> : <>
              <ReadinessPanel tenantId={session!.info.tenantId} subscriptionId={lab.subscriptionId} onError={fail} />
              <div className="form-actions end">{lab.subscriptionId
                ? <button className="button primary" onClick={() => go("options")}>{t("Continue to lab options")}<Icon name="arrow" size={15} /></button>
                : <><span className="faint">{t("Choose the Azure subscription on Connect first.")}</span><button className="button primary" onClick={() => go("connect")}>{t("Open Connect")}</button></>}</div>
            </>}
          </>}
          {page === "options" && lab && <OptionsPage key={lab.labId} lab={lab} running={operation && operation.where !== "elsewhere" ? operation : null} onSaved={profile => { acceptLab(profile); go("hydrate"); }} onError={fail} />}
          {page === "hydrate" && lab && (signedIn
            ? <HydratePage key={lab.labId} lab={lab} operation={operation} log={log} stepStarted={stepStarted} cached={plans[lab.labId] ?? null} onPlan={savePlan} onDone={() => go("overview")} onDehydrate={() => go("dehydrate")} onError={fail} runOperation={runOperation} onLabSaved={acceptLab} onPlaybook={name => { setPlaybookFocus(name); go("playbooks"); }} account={signedIn ? session!.info.userPrincipalName : undefined} onHunting={() => go("hunting")} />
            : <><Heading kicker={t("Hydrate")} title={t("Build the lab.")} text={t("Sign in to see the plan.")} /><NeedSignIn onGo={() => go("connect")} /></>)}
          {page === "hydrate" && lab && <BuildRecord key={`record ${lab.labId}`} lab={lab} titles={titles} operation={operation} />}
          {page === "overview" && lab && <OverviewPage key={lab.labId} lab={lab} signedIn={signedIn} stepCount={Object.keys(titles).length} operation={operation} onGo={go} onError={fail} />}
          {page === "desktop" && lab && <DesktopPage {...practice} key={lab.labId} lab={lab} operator={signedIn ? session!.info.userPrincipalName : null} />}
          {page === "agent" && lab && <AgentPage {...practice} key={lab.labId} lab={lab} chat={agentChat(lab.labId)} />}
          {page === "signals" && lab && <SignalsPage {...practice} key={lab.labId} lab={lab} runOperation={runOperation} onIdentity={() => go("identity")} />}
          {page === "hunting" && lab && <HuntingPage {...practice} key={lab.labId} lab={lab} onSignals={() => go("signals")} onIdentity={() => go("identity")} onPlaybook={name => { setPlaybookFocus(name); go("playbooks"); }} />}
          {page === "webapp" && lab && <WebAppPage {...practice} key={lab.labId} lab={lab} runOperation={runOperation} onLab={acceptLab} onStarted={() => { void askToNotify(); void playbookRuns.read(); }} />}
          {page === "identity" && lab && <IdentityPage {...practice} key={lab.labId} lab={lab} runOperation={runOperation} />}
          {page === "playbooks" && lab && <PlaybooksPage {...practice} key={lab.labId} lab={lab} runs={{ ...playbookRuns, started: run => { void askToNotify(); playbookRuns.started(run); } }} focus={playbookFocus} onFocused={clearPlaybookFocus} />}
          {page === "settings" && <SettingsPage lang={lang} theme={theme} version={VERSION} updates={updates} busy={!!operation} onTheme={setTheme} onUpdates={setUpdates} />}
          {page === "help" && <HelpPage reachable={reachable} onGo={go} onPlaybook={name => { setPlaybookFocus(name); go("playbooks"); }} onError={fail} />}
          {page === "dehydrate" && lab && <DehydratePage key={lab.labId} lab={lab} signedIn={signedIn} operation={operation} otherLabRunning={otherLabRunning} log={log} runOperation={runOperation} report={cleanupReport?.labId === lab.labId ? cleanupReport.report : null} reportKind={cleanupReport?.labId === lab.labId ? cleanupReport.kind : null} onRemoved={async kept => { const removed = lab.labId; setSession(null); setLabId(null); await refreshLabs(); go("labs"); setEnded({ say: () => ({ tone: "done", text: sentences(t("Removed the tenant setup and forgot lab {lab}.", { lab: removed }), kept && tx(kept)), items: [] }), labId: removed, kind: "dehydrate" }); }} onError={fail} onGo={() => go("connect")} />}
        </Boundary>

        <footer className="scope-footer"><span>{t(CLOSING_LINE)}</span></footer>
      </main>
    </div>
  </div>;
}

/** Scrolls a notice at the top of the page into view and moves focus to it. */
function showNotice(element: HTMLElement | null) {
  if (!element) return;
  element.scrollIntoView?.({ block: "nearest", behavior: scrollBehavior() });
  // Someone typing in a field keeps their cursor; the notice is still brought into view.
  const active = document.activeElement;
  if (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement || active instanceof HTMLSelectElement) return;
  element.focus({ preventScroll: true });
}
