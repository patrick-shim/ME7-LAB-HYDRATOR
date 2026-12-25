import { useCallback, useEffect, useLayoutEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import pkg from "../package.json";
import { useEvent } from "./events";
import { HydratePage, type CachedPlan } from "./HydratePage";
import { ReadinessPanel } from "./ReadinessPanel";
import { ComputerCheckDialog, ComputerStatusButton, useComputerCheck } from "./ComputerCheck";
import { appMissing, blockedReason, gapsUnread, keepUnchanged, labLabel, notificationTitle, operationOutcome, operationTarget, reachablePages, stepsUnderWay, type CommandResult, type EndNotice, type LabGaps, type Page, type RunningStep } from "./lab-view";
import { Icon, desktop, engineError, errorText, openLink, type IconName } from "./ui";
import { ScenariosPage } from "./components/Scenarios";
import { Logo } from "./components/Logo";
import { AUTHOR, CLOSING_LINE, PRODUCT_NAME, PRODUCT_TAGLINE } from "./copy/taglines";
import { LANGUAGES, T, english, isLang, mark, sentences, setLang, t, tx, useLang } from "./i18n";
import type { CleanupKind, LogLine, Operation, ActiveSession, DehydrateReport, LabProfile, SignedIn, StepUpdate, TenantLabNotice, ThreatArticleLook, UpdateStatus } from "./types";
import { Heading, NeedSignIn, BrandChip } from "./components/PageParts";
import { Markdown } from "./components/Markdown";
import { LabsPage } from "./LabsPage";
import { ConnectPage } from "./ConnectPage";
import { useConnect } from "./connect";
import { OptionsPage } from "./OptionsPage";
import { OverviewPage } from "./OverviewPage";
import { Boundary } from "./components/Boundary";
import { DehydratePage } from "./DehydratePage";
import { isCleanup } from "./cleanup";
import { sessionPage, useThreatArticles } from "./threat-articles";

const VERSION: string = pkg.version;

/** The pages, in English: translated with t() where they are shown. */
const pages: { id: Page; name: string; icon: IconName; caption: string; needs: string }[] = [
  { id: "labs", name: mark("Labs"), icon: "layers", caption: mark("Pick or add a tenant"), needs: "" },
  { id: "connect", name: mark("Connect"), icon: "key", caption: mark("Setup, sign-in, subscription"), needs: mark("Pick a lab first.") },
  { id: "readiness", name: mark("Readiness"), icon: "search", caption: mark("Optional read-only scan"), needs: mark("Sign in on Connect first.") },
  { id: "options", name: mark("Lab options"), icon: "license", caption: mark("Region, VM, personas, budget"), needs: mark("Sign in and choose a subscription first.") },
  { id: "hydrate", name: mark("Hydrate"), icon: "rocket", caption: mark("Build it, Identity to iSOC"), needs: mark("Save lab options first.") },
  { id: "overview", name: mark("Lab overview"), icon: "device", caption: mark("Personas, desktop, portals"), needs: mark("Save lab options first.") },
  { id: "scenarios", name: mark("Perception scenarios"), icon: "pulse", caption: mark("Signals and playbooks to demo"), needs: mark("Save lab options first.") },
  { id: "dehydrate", name: mark("Dehydrate"), icon: "broom", caption: mark("Undo it, leave nothing behind"), needs: mark("Save lab options first.") },
];

const LAST_LAB_KEY = "e7lab.lastLab";
const THEME_KEY = "e7lab.theme";

async function notifyAllowed(): Promise<boolean> {
  if (!desktop) return false;
  let granted = await isPermissionGranted();
  if (!granted) granted = (await requestPermission()) === "granted";
  return granted;
}

export default function App() {
  // The window's language: every page re-renders when it changes.
  const lang = useLang();
  const [labs, setLabs] = useState<LabProfile[]>([]);
  const [labId, setLabIdState] = useState<string | null>(null);
  const [session, setSession] = useState<ActiveSession | null>(null);
  const [page, setPage] = useState<Page>("labs");
  // A playbook chosen in Hydrate's scenario tree, shown when Perception scenarios opens.
  const [playbookFocus, setPlaybookFocus] = useState<string | null>(null);
  const clearPlaybookFocus = useCallback(() => setPlaybookFocus(null), []);
  const [error, setError] = useState<string | null>(null);
  const [theme, setTheme] = useState<"dark" | "light">(() => document.documentElement.dataset.theme === "light" ? "light" : "dark");
  useEffect(() => { document.documentElement.dataset.theme = theme; try { localStorage.setItem(THEME_KEY, theme); } catch { /* private mode */ } }, [theme]);

  const setLabId = useCallback((id: string | null) => {
    setLabIdState(id);
    try { if (id) localStorage.setItem(LAST_LAB_KEY, id); else localStorage.removeItem(LAST_LAB_KEY); } catch { /* private mode */ }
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
  // without: said on Connect, Hydrate and Lab overview until setup adds them.
  // Kept with the lab they were read for: a late answer for a lab you left never shows on another.
  const [gapsFor, setGapsFor] = useState<LabGaps>({ labId: "", gaps: [] });
  const computer = useComputerCheck(fail);
  const [operation, setOperation] = useState<Operation | null>(null);
  const [updates, setUpdates] = useState<UpdateStatus | null>(null);
  const [updateSeen, setUpdateSeen] = useState(false);
  useEffect(() => { if (desktop) invoke<UpdateStatus>("update_status").then(setUpdates).catch(() => {}); }, []);
  // The check at start reports here when it could not install (a run going on, no network).
  useEvent<UpdateStatus>("update-status", useCallback(next => setUpdates(next), []));
  useEvent<Operation | null>("operation", useCallback(next => setOperation(next), []));
  // Lab option New threat articles: the last run it started by itself.
  const [articleRun, setArticleRun] = useState<{ labId: string; look: ThreatArticleLook } | null>(null);
  useThreatArticles(signedIn && lab.options?.threatArticles ? lab.labId : null, useCallback((forLab: string, look: ThreatArticleLook) => {
    setArticleRun({ labId: forLab, look });
    isPermissionGranted().then(granted => {
      if (granted && look.sessionId) sendNotification({ title: PRODUCT_NAME, body: t("Perception started Protect against a threat on a new article: {title}", { title: look.article.title }) });
    }).catch(() => {});
  }, []));
  const [closing, setClosing] = useState<string | null>(null);
  useEvent<string>("closing-after-run", useCallback(label => setClosing(label), []));
  // A browser sign-in an operation waits for: named here, with a way to stop waiting.
  const [accessSignIn, setAccessSignIn] = useState<string | null>(null);
  const [resuming, setResuming] = useState(false);
  useEvent<{ labId: string; name: string | null }>("access-sign-in", useCallback(next => setAccessSignIn(next.name), []));
  // Events can be missed (a window reload, a run started from the command line): re-read every 5 s.
  useEffect(() => {
    if (!desktop) return;
    const read = () => invoke<Operation | null>("current_operation").then(next => setOperation(previous =>
      previous?.labId === next?.labId && previous?.kind === next?.kind && previous?.startedAt === next?.startedAt ? previous : next)).catch(() => {});
    read();
    const timer = window.setInterval(read, 5000);
    return () => window.clearInterval(timer);
  }, []);

  // The plan each lab last read, so returning to Hydrate does not re-read the tenant.
  const [plans, setPlans] = useState<Record<string, CachedPlan>>({});
  // A plan is what one sign-in could read with the lab's settings of that
  // moment. With another sign-in, other settings or after a run it is read
  // again, and a read that started before that is not kept. Dropped before
  // the pages' own effects, so what they read next counts as new.
  const plansFrom = useRef(0);
  const dropPlans = useCallback(() => { plansFrom.current = Date.now(); setPlans({}); }, []);
  useLayoutEffect(dropPlans, [session, dropPlans]);
  const runsOn = operation?.labId;
  useLayoutEffect(() => runsOn === undefined ? undefined : dropPlans, [runsOn, dropPlans]);
  const savePlan = useCallback((id: string, plan: CachedPlan, readFrom: number) => {
    if (readFrom >= plansFrom.current) setPlans(previous => ({ ...previous, [id]: plan }));
  }, []);

  // The live log and when each step started, kept here so they survive page changes.
  const [log, setLog] = useState<LogLine[]>([]);
  const [stepStarted, setStepStarted] = useState<Record<string, number>>({});
  const [titles, setTitles] = useState<Record<string, string>>({});
  // Which steps only wait for Microsoft: the pill and the banner say so instead of "Now".
  const [waitSteps, setWaitSteps] = useState<Set<string>>(new Set());
  useEffect(() => {
    if (!desktop) return;
    invoke<{ id: string; title: string; mode: string }[]>("step_catalog").then(list => {
      setTitles(Object.fromEntries(list.map(item => [item.id, item.title])));
      setWaitSteps(new Set(list.filter(item => item.mode === "wait").map(item => item.id)));
    }).catch(() => {});
  }, []);
  // Steps of the run under way that wait for you: shown on every page, since the run goes on meanwhile.
  const [needYou, setNeedYou] = useState<string[]>([]);
  const addLog = useCallback((level: LogLine["level"], text: string, step?: string) => setLog(previous => [...previous.slice(-499), { at: Date.now(), level, text, ...(step ? { step } : {}) }]), []);
  const outcomes = useRef<Record<string, StepUpdate>>({});
  // The steps the run works on now, oldest first: two while a step waits on
  // Microsoft and the run builds what became ready meanwhile. The pill and the
  // banner name the newest, and go back to the waiting one when it ends.
  const [underWay, setUnderWay] = useState<RunningStep[]>([]);
  const currentStep = underWay[underWay.length - 1] ?? null;
  const [ended, setEnded] = useState<{ say: () => EndNotice; labId: string; kind: Operation["kind"]; outside?: boolean } | null>(null);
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
  const command = useRef<{ labId: string; kind: Operation["kind"]; started: boolean; result: CommandResult | null } | null>(null);
  const pendingEnd = useRef<Operation | null>(null);
  const [settled, setSettled] = useState(0);
  const [cleanupReport, setCleanupReport] = useState<{ labId: string; kind: CleanupKind; report: DehydrateReport } | null>(null);

  const runOperation = useCallback(async (labId: string, kind: Operation["kind"], call: () => Promise<unknown>): Promise<CommandResult> => {
    const tracked = { labId, kind, started: false, result: null as CommandResult | null };
    command.current = tracked;
    // Ask for notifications when a long run starts, not when it ends and nobody is looking.
    if (kind === "hydrate" || isCleanup(kind)) notifyAllowed().catch(() => {});
    if (isCleanup(kind)) setCleanupReport(null);
    let result: CommandResult;
    // The engine's own English: operationOutcome reads it for what happened, and it is translated where it is shown.
    try { result = { ok: true, value: await call() }; } catch (value) { result = { ok: false, error: engineError(value) }; noteAppGone(labId, value); }
    if (result.ok && isCleanup(kind)) setCleanupReport({ labId, kind, report: result.value as DehydrateReport });
    if (command.current === tracked) {
      tracked.result = result;
      if (tracked.started) setSettled(count => count + 1);
      else {
        command.current = null;
        if (!result.ok) fail(result.error);
      }
    } else if (!result.ok) fail(result.error);
    return result;
  }, [fail]);
  useEvent<StepUpdate>("lab-progress", useCallback(update => {
    const title = titles[update.stepId] ?? update.stepId;
    outcomes.current[update.stepId] = update;
    // Under way, or no longer: "Now: X" must not stay on a step that ended or went to Your turn.
    const now = Date.now();
    setUnderWay(previous => stepsUnderWay(previous, update, now));
    setNeedYou(previous => {
      const waits = update.state === "waiting_for_user";
      return waits === previous.includes(update.stepId) ? previous : waits ? [...previous, update.stepId] : previous.filter(id => id !== update.stepId);
    });
    if (update.state === "running") setStepStarted(previous => previous[update.stepId] && Date.now() - previous[update.stepId] < 3600_000 ? previous : { ...previous, [update.stepId]: Date.now() });
    const blocked = blockedReason(update);
    const level: LogLine["level"] = update.state === "done" ? "done" : update.state === "failed" ? "error" : update.state === "waiting_for_user" || blocked !== null ? "turn" : "info";
    if (blocked !== null) addLog(level, english("{0} needs you first: {1}", title, blocked));
    else addLog(level, update.message, title);
  }, [titles, addLog]));
  useEvent<{ stepId: string; message: string }>("lab-activity", useCallback(note => addLog("wait", note.message), [addLog]));
  // Dehydrate and tenant setup report progress as plain lines: keep them in the same log.
  useEvent<string>("dehydrate-progress", useCallback(message => addLog("info", message), [addLog]));
  useEvent<string>("setup-progress", useCallback(message => addLog("info", message), [addLog]));
  // Setup gave the lab a new app registration: the sign-in made with the old one ends.
  useEvent<{ labId: string; reason: string }>("session-ended", useCallback(ended => {
    setSession(current => current?.labId === ended.labId ? null : current);
    addLog("turn", ended.reason);
  }, [addLog]));
  const lastOperation = useRef<Operation | null>(null);
  useEffect(() => {
    if (operation && !lastOperation.current && operation.kind === "update") addLog("info", english("{0}. The app restarts by itself.", operation.label));
    else if (operation && !lastOperation.current) {
      addLog("info", english("{0} started.", operation.label)); setStepStarted({}); outcomes.current = {}; setUnderWay([]); setNeedYou([]); setEnded(null);
      const tracked = command.current;
      if (tracked && tracked.labId === operation.labId && tracked.kind === operation.kind) tracked.started = true;
    }
    if (!operation && lastOperation.current) {
      const was = lastOperation.current;
      addLog("info", english("{0} ended.", was.label));
      pendingEnd.current = was;
      setUnderWay([]);
      setNeedYou([]);
      setSettled(count => count + 1);
    }
    lastOperation.current = operation;
  }, [operation, addLog]);

  useEffect(() => {
    const was = pendingEnd.current;
    if (!was || operation) return;
    const tracked = command.current;
    const mine = tracked && tracked.started && tracked.labId === was.labId && tracked.kind === was.kind ? tracked : null;
    const finish = () => {
      if (pendingEnd.current !== was) return;
      pendingEnd.current = null;
      if (command.current === mine) command.current = null;
      // A leftover search reports on its own page; no end notice or notification for it,
      // but a refusal (another computer runs the lab, for example) is shown.
      // An update restarts the app; if it fails, the Updates line says why.
      if (was.kind === "sweep") { if (mine?.result && !mine.result.ok) fail(mine.result.error); return; }
      if (was.kind === "update") return;
      const steps = Object.values(outcomes.current);
      const say = () => operationOutcome(was.label, steps, mine?.result ?? null, id => titles[id] ?? id, !!mine);
      const next = say();
      setEnded({ say, labId: was.labId, kind: was.kind, outside: !mine });
      // A run started elsewhere reports there; only failures and turns are worth a notification here.
      if (desktop && (mine || next.tone !== "done")) isPermissionGranted().then(granted => {
        const body = next.items.length ? `${next.text} ${next.items.join("; ")}` : next.text;
        if (granted) sendNotification({ title: `${PRODUCT_NAME}: ${notificationTitle(next.tone)}`, body });
      }).catch(() => {});
    };
    if (!mine || mine.result) { finish(); return; }
    const timer = window.setTimeout(finish, 10000);
    return () => window.clearTimeout(timer);
  }, [settled, operation, titles, fail]);

  const refreshLabs = useCallback(async () => {
    const list = await invoke<LabProfile[]>("list_labs");
    // A lab that reads the same stays the object it was: nothing that follows it starts over.
    setLabs(previous => keepUnchanged(previous, list));
    return list;
  }, []);

  // The saved labs can change behind the window: Remove Active Directory
  // turns its option off, and the command line saves options and sign-ins
  // to the same file. Read them again when an operation ends and when the
  // window comes back to the front, so a later save here never writes an
  // old copy of the options over the new one.
  const hadOperation = useRef(false);
  useEffect(() => {
    if (!desktop) return;
    if (hadOperation.current && !operation) refreshLabs().catch(() => {});
    hadOperation.current = !!operation;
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
    // A run this window started goes on under the lab's new id: still its
    // own, with its result and its notification, not one "started elsewhere".
    if (command.current?.labId === notice.fromLab) command.current.labId = notice.tenantLab;
    await refreshLabs();
    // Another lab chosen meanwhile stays open: only a window on this lab follows it.
    if (openLab.current === notice.fromLab) setLabId(notice.tenantLab);
    const active = await invoke<ActiveSession | null>("get_session");
    if (active) setSession(current => current?.labId === active.labId ? current : active);
  }, [refreshLabs, setLabId]);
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
        const open = list.find(item => item.labId === active.labId);
        setPage(!open?.subscriptionId ? "connect" : !open.options ? "options" : "hydrate");
        return;
      }
      // Reopen the lab used last time, so a returning user is one click from signing in.
      let last: string | null = null;
      try { last = localStorage.getItem(LAST_LAB_KEY); } catch { /* private mode */ }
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
        const open = fresh.find(item => item.labId === resumed.labId);
        setPage(current => current === "connect" ? (!open?.subscriptionId ? "connect" : !open.options ? "options" : "hydrate") : current);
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
    go("connect");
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

  const current = pages.find(item => item.id === page)!;
  // An app update belongs to no lab: the banner says the app restarts.
  const otherLabRunning = !!operation && !!lab && operation.kind !== "update" && operation.labId !== lab.labId;

  return <div className="app">
    <aside className="sidebar" aria-label={t("Lab steps")}>
      <div className="brand"><Logo size={38} /><div className="brand-name">{PRODUCT_NAME}<span>{t(PRODUCT_TAGLINE)}</span></div></div>
      <nav className="nav-section" aria-label={t("Pages")}>
        <div className="nav-caption">{lab ? labLabel(lab) : t("No lab selected")}</div>
        {pages.map((item, index) => {
          const open = reachable.has(item.id);
          return <button key={item.id} className={`nav-item ${page === item.id ? "selected" : ""} ${operation && item.id === "hydrate" && operation.kind === "hydrate" ? "live" : ""}`}
            aria-current={page === item.id ? "page" : undefined} disabled={!open} aria-label={t(item.name)} title={sentences(`${t(item.name)}:`, open ? t(item.caption) : t(item.needs))} onClick={() => go(item.id)}>
            <span className="nav-step" aria-hidden="true">{index + 1}</span>
            <Icon name={item.icon} size={18} />
            <span className="nav-text"><strong>{t(item.name)}</strong><small>{open ? t(item.caption) : t(item.needs)}</small></span>
          </button>;
        })}
      </nav>
      <div className="sidebar-foot">
        <div className="sidebar-note"><Icon name="lock" size={15} /><span>{t("Everything the lab creates is tagged and recorded, so Dehydrate can take it all back.")}</span></div>
        <ComputerStatusButton items={computer.items} running={!!computer.running} onOpen={() => computer.setOpen(true)} />
        <div className="sidebar-toggles">
          <button className="theme-toggle" onClick={() => setTheme(theme === "dark" ? "light" : "dark")} aria-label={theme === "dark" ? t("Switch to light theme") : t("Switch to dark theme")}>
            <Icon name={theme === "dark" ? "sun" : "moon"} size={15} /><span>{theme === "dark" ? t("Light theme") : t("Dark theme")}</span>
          </button>
          <LanguagePicker lang={lang} />
        </div>
        <UpdatesPanel status={updates} onStatus={setUpdates} busy={!!operation} />
        <div className="credit"><T text="Designed and built by {author}" author={<strong>{AUTHOR}</strong>} /><span>{t("Version {version}", { version: VERSION })}</span></div>
      </div>
    </aside>

    {computer.open && <ComputerCheckDialog items={computer.items} running={computer.running} log={computer.log} busy={operation?.label ?? null} checkedAt={computer.checkedAt}
      onRun={(repair, only) => { void computer.run(repair, only); }} onClose={() => computer.setOpen(false)} />}

    <div className="workspace">
      <header className="topbar">
        <div className="breadcrumb">{lab ? labLabel(lab) : t("Labs")}<Icon name="chevron" size={11} /><strong>{t(current.name)}</strong></div>
        <span className="version-pill" title={`E7 Lab Hydrator ${VERSION}`}>v{VERSION}</span>
        <StatusPill operation={operation} titles={titles} step={currentStep} waits={!!currentStep && waitSteps.has(currentStep.id)} needYou={needYou.length} onOpen={openOperation} />
        <div className="tenant-pill"><i className={`status-dot ${signedIn ? "connected" : ""}`} /><span>{signedIn ? session!.info.userPrincipalName : t("Not signed in")}</span>
          {signedIn && <button className="button small ghost" onClick={signOut} disabled={!!operation || !!connecting} title={operation ? t("{operation} is running", { operation: tx(operation.label) }) : undefined}><Icon name="logout" size={13} />{t("Sign out")}</button>}</div>
      </header>
      <main ref={main}>
        {!desktop && <div className="notice"><Icon name="info" size={17} /><div><strong>{t("Desktop runtime required.")}</strong> <T text="This browser preview cannot reach a tenant. Start the app with {command}." command={<code>npm run desktop</code>} /></div></div>}
        {updates?.justUpdated && !updateSeen && <div className="notice success" role="status"><Icon name="check" size={17} /><div>
          <strong>{t("Updated to {version}", { version: updates.justUpdated.to })}</strong> {sentences(t("(from {version}).", { version: updates.justUpdated.from }), t("Your labs, sign-ins and logs are as they were."))}
          {updates.justUpdated.notes && <details className="update-notes"><summary>{t("What changed")}</summary><Markdown text={updates.justUpdated.notes} /></details>}
        </div><button className="dismiss" onClick={() => setUpdateSeen(true)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button></div>}
        {operation && (page !== "hydrate" || operation.kind === "update") && <OperationBanner operation={operation} step={currentStep} titles={titles} waits={!!currentStep && waitSteps.has(currentStep.id)} needYou={operation.kind === "hydrate" && page !== "hydrate" ? needYou : []} onOpen={openOperation} />}
        {!operation && ended && endNotice && <div ref={endedRef} tabIndex={-1} className={`notice ${endNotice.tone === "error" ? "error" : endNotice.tone === "done" ? "success" : "turn"}`} role="status">
          <Icon name={endNotice.tone === "done" ? "check" : endNotice.tone === "turn" ? "hand" : endNotice.tone === "error" ? "warning" : "info"} size={17} />
          <div>{endNotice.text}
            {endNotice.items.length > 0 && <ul>{endNotice.items.map((item, index) => <li key={index}>{item}</li>)}</ul>}
            {(endNotice.tone !== "done" || ended.outside) && labs.some(item => item.labId === ended.labId) && (() => {
              const target: Page = isCleanup(ended.kind) ? "dehydrate" : "hydrate";
              return page !== target && <> <button className="button small ghost" onClick={() => { setLabId(ended.labId); go(target); }}>{target === "dehydrate" ? t("Open Dehydrate") : t("Open Hydrate")}</button></>;
            })()}</div>
          <button className="dismiss" onClick={() => setEnded(null)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button>
        </div>}
        {articleRun && articleRun.labId === lab?.labId && <div className={`notice ${articleRun.look.problem ? "turn" : "success"}`} role="status"><Icon name={articleRun.look.problem ? "warning" : "pulse"} size={17} />
          <div>{articleRun.look.problem
            ? sentences(t("The app asked Perception to start Protect against a threat on a new article: {title}", { title: articleRun.look.article.title }), tx(articleRun.look.problem))
            : <>{t("Perception started Protect against a threat on a new article: {title}", { title: articleRun.look.article.title })} <button className="button small ghost" onClick={() => openLink(sessionPage(articleRun.look.sessionId)).catch(fail)}>{t("Open the run")} <Icon name="external" size={12} /></button></>}</div>
          <button className="dismiss" onClick={() => setArticleRun(null)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button></div>}
        {closing && <div className="notice turn" role="status"><Icon name="hourglass" size={17} /><div><T text="The window closes by itself when {operation} ends." operation={<strong>{tx(closing)}</strong>} /></div></div>}
        {resuming && !session && <div className="notice" role="status"><Icon name="refresh" size={17} spin /><div>{t("Signing in with the sign-in kept on this computer…")}</div></div>}
        {accessSignIn && <div className="notice turn" role="status"><Icon name="hand" size={17} /><div><strong>{t("Your turn: sign in for {name} in the browser window that opened.", { name: tx(accessSignIn) })}</strong> {t("Microsoft asks for it (extra verification, or the sign-in ended). Use the same account; the app waits up to 5 minutes.")}
          {" "}<button className="button small ghost" onClick={() => invoke("cancel_access_sign_in").catch(fail)}>{t("Cancel sign-in")}</button></div></div>}
        {error && <div ref={errorRef} tabIndex={-1} className="notice error" role="alert"><Icon name="warning" size={17} /><div>{tx(error)}</div><button className="dismiss" onClick={() => setError(null)} aria-label={t("Dismiss error")}><Icon name="cross" size={15} /></button></div>}

        {(page === "hydrate" || page === "overview") && signedIn && gaps.map((gap, index) => <div key={index} className="notice turn" role="status"><Icon name="key" size={17} /><div>{tx(gap)} <button className="button small ghost" onClick={() => go("connect")}>{t("Open Connect")}</button></div></div>)}

        <Boundary shows={`${page} ${labId ?? ""}`}>
          {page === "labs" && <LabsPage labs={labs} selected={labId} busyLab={operation?.labId ?? null} onChoose={chooseLab} onCreated={profile => { acceptLab(profile); chooseLab(profile.labId); }} onForget={async id => {
            const message = await invoke<string>("forget_lab", { labId: id });
            if (id === labId) { setLabId(null); setSession(null); }
            await refreshLabs();
            return message;
          }} onError={fail} />}
          {page === "connect" && lab && <ConnectPage key={lab.labId} lab={lab} session={signedIn ? session : null} log={log} notice={labNotice} gaps={gaps} updating={operation?.kind === "update"} running={operation && operation.kind !== "update" && (operation.labId === lab.labId || operation.where !== "elsewhere") ? { label: operation.label, here: operation.where !== "elsewhere" } : null} resuming={resuming && !session} appMissing={appGone && appGone.labId === lab.labId && appGone.clientId === lab.clientId.toLowerCase() ? appGone.message : null} onAppMissing={message => noteAppGone(lab.labId, message)} connecting={connecting} cancelling={cancelling} setupFrom={setupFrom?.labId === lab.labId ? setupFrom.at : null} connect={connect} onLab={acceptLab} onNext={() => go(lab.options ? "hydrate" : "options")} onReadiness={() => go("readiness")} onError={fail} />}
          {page === "readiness" && lab && !signedIn && <><Heading kicker={t("Optional")} title={t("See what is already in place.")} text={t("A read-only look at licenses, roles, connectors and pay-as-you-go settings. Nothing is changed.")} /><NeedSignIn onGo={() => go("connect")} /></>}
          {page === "readiness" && lab && signedIn && <>
            <Heading kicker={t("Optional")} title={t("See what is already in place.")} text={t("A read-only look at licenses, roles, connectors and pay-as-you-go settings. Nothing is changed.")} />
            <ReadinessPanel tenantId={session!.info.tenantId} subscriptionId={lab.subscriptionId} onError={fail} />
            <div className="form-actions end">{lab.subscriptionId
              ? <button className="button primary" onClick={() => go("options")}>{t("Continue to lab options")}<Icon name="arrow" size={15} /></button>
              : <><span className="faint">{t("Choose the Azure subscription on Connect first.")}</span><button className="button primary" onClick={() => go("connect")}>{t("Open Connect")}</button></>}</div>
          </>}
          {page === "options" && lab && <OptionsPage key={lab.labId} lab={lab} running={operation && operation.where !== "elsewhere" ? operation : null} onSaved={profile => { acceptLab(profile); go("hydrate"); }} onError={fail} />}
          {page === "hydrate" && lab && (signedIn
            ? <HydratePage key={lab.labId} lab={lab} operation={operation} log={log} stepStarted={stepStarted} cached={plans[lab.labId] ?? null} onPlan={savePlan} onDone={() => go("overview")} onDehydrate={() => go("dehydrate")} onError={fail} runOperation={runOperation} onLabSaved={acceptLab} onPlaybook={name => { setPlaybookFocus(name); go("scenarios"); }} />
            : <><Heading kicker={t("Hydrate")} title={t("Build the lab.")} text={t("Sign in to see the plan.")} /><NeedSignIn onGo={() => go("connect")} /></>)}
          {page === "overview" && lab && <OverviewPage key={lab.labId} lab={lab} signedIn={signedIn} operator={signedIn ? session!.info.userPrincipalName : null} titles={titles} operation={operation} onConnect={() => go("connect")} onError={fail} />}
          {page === "scenarios" && lab && <ScenariosPage key={lab.labId} lab={lab} signedIn={signedIn} operation={operation} runOperation={runOperation} focus={playbookFocus} onFocused={clearPlaybookFocus} onOptions={() => go("options")} onSignIn={() => go("connect")} onError={fail} />}
          {page === "dehydrate" && lab && <DehydratePage key={lab.labId} lab={lab} signedIn={signedIn} operation={operation} otherLabRunning={otherLabRunning} log={log} runOperation={runOperation} report={cleanupReport?.labId === lab.labId ? cleanupReport.report : null} reportKind={cleanupReport?.labId === lab.labId ? cleanupReport.kind : null} onRemoved={async kept => { const removed = lab.labId; setSession(null); setLabId(null); await refreshLabs(); go("labs"); setEnded({ say: () => ({ tone: "done", text: sentences(t("Removed the tenant setup and forgot lab {lab}.", { lab: removed }), kept && tx(kept)), items: [] }), labId: removed, kind: "dehydrate" }); }} onError={fail} onGo={() => go("connect")} />}
        </Boundary>

        <footer className="scope-footer"><span>{t(CLOSING_LINE)}</span><span>{t("Created by {author}", { author: AUTHOR })}</span></footer>
      </main>
    </div>
  </div>;
}

/** Scrolls a notice at the top of the page into view and moves focus to it. */
function showNotice(element: HTMLElement | null) {
  if (!element) return;
  const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  element.scrollIntoView?.({ block: "nearest", behavior: reduce ? "auto" : "smooth" });
  // Someone typing in a field keeps their cursor; the notice is still brought into view.
  const active = document.activeElement;
  if (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement || active instanceof HTMLSelectElement) return;
  element.focus({ preventScroll: true });
}

/** Working, waiting on Microsoft, or idle, and whether a step of the run waits for you. */
function StatusPill({ operation, step, titles, waits, needYou, onOpen }: { operation: Operation | null; step: { id: string; since: number } | null; titles: Record<string, string>; waits: boolean; needYou: number; onOpen: () => void }) {
  if (!operation) return <div className="status-pill idle" role="status"><i />{t("Idle")}</div>;
  const now = step && titles[step.id] ? tx(titles[step.id]) : null;
  const label = tx(operation.label);
  const doing = now ? (waits ? t("Waiting on Microsoft: {step}", { step: now }) : t("Now: {step}", { step: now })) : null;
  const yours = needYou > 0 ? t("{count} step(s) need you", { count: needYou }) : null;
  return <button className="status-pill working" onClick={onOpen} title={t("Open the running operation")} aria-label={sentences([label, doing, yours].filter(Boolean).join(". ") + ".", t("Open it"))}>
    <i />{label}{doing && <span>{doing}</span>}{yours && <b className="pill-turn">{yours}</b>}
  </button>;
}

/** English, 한국어, 日本語: switches the whole window at once and is kept for the next start. */
function LanguagePicker({ lang }: { lang: string }) {
  return <label className="theme-toggle lang-picker" title={t("Language of the window. The command line always answers in English.")}>
    <Icon name="globe" size={15} />
    <select value={lang} aria-label={t("Language")} onChange={event => {
      const next = event.target.value;
      if (!isLang(next)) return;
      setLang(next);
      if (desktop) invoke("set_ui_language", { lang: next }).catch(() => undefined);
    }}>
      {LANGUAGES.map(item => <option key={item.id} value={item.id} lang={item.id}>{item.name}</option>)}
    </select>
  </label>;
}

// ------------------------------------------------------------------ operation

/** The newest published installers, for a download by hand when an update fails. */
const LATEST_RELEASE_PAGE = "https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest";

/** Sidebar: install updates by themselves (on by default) and Check for updates. */
function UpdatesPanel({ status, onStatus, busy }: { status: UpdateStatus | null; onStatus: Dispatch<SetStateAction<UpdateStatus | null>>; busy: boolean }) {
  const [checking, setChecking] = useState(false);
  const [percent, setPercent] = useState<number | null>(null);
  useEvent<{ percent: number }>("update-progress", useCallback(next => setPercent(next.percent), []));
  // A download that failed part way must not keep showing its percentage.
  const failed = status?.last === "failed";
  // Saving the setting failed: apart from what the last check found.
  const [unsaved, setUnsaved] = useState("");
  useEffect(() => { if (failed) setPercent(null); }, [failed, status?.message]);
  if (!desktop || !status) return null;
  async function check() {
    setChecking(true);
    try { onStatus(await invoke<UpdateStatus>("check_for_updates")); }
    catch (value) { setPercent(null); onStatus({ ...status!, last: "failed", message: errorText(value) }); }
    finally { setChecking(false); }
  }
  async function toggle(on: boolean) {
    try {
      const next = await invoke<UpdateStatus>("set_auto_update", { on });
      // What the last check found stays on view.
      onStatus(now => ({ ...next, last: now?.last ?? next.last, message: now?.last ? now.message : next.message }));
      setUnsaved("");
    } catch (value) { setUnsaved(engineError(value)); }
  }
  const installing = percent !== null && percent < 100;
  const message = tx(status.message);
  return <div className="updates" aria-label={t("Updates")}>
    <label className="updates-auto" title={t("On (the default): when the app starts and no lab run is going on, it installs the newest published version and restarts. While it stays open it looks every 6 hours and says here when a newer version is ready.")}>
      <input type="checkbox" checked={status.auto} onChange={event => toggle(event.target.checked)} aria-label={t("Install updates automatically")} /><span>{t("Install updates automatically")}</span></label>
    <button className={`theme-toggle${failed ? " bad" : ""}`} onClick={check} disabled={checking || busy} title={busy ? t("Wait for the running operation to end.") : failed && message ? message : t("Check for updates")} aria-label={failed && message ? t("Check for updates. Last try failed: {error}", { error: message }) : t("Check for updates")}>
      <Icon name="refresh" size={14} spin={checking} /><span>{installing ? t("Downloading update, {percent}%", { percent: percent ?? 0 }) : checking ? t("Checking…") : t("Check for updates")}</span></button>
    {unsaved && <p className="updates-note bad" role="alert">{tx(unsaved)}</p>}
    {message && <p className={`updates-note ${status.last === "failed" ? "bad" : ""}`} role="status">{message}</p>}
    {failed && <button className="link-button" onClick={() => openLink(LATEST_RELEASE_PAGE).catch(error => onStatus({ ...status, message: errorText(error) }))}>{t("Download the newest version")}<Icon name="external" size={13} /></button>}
  </div>;
}

/** The steps behind the run's long wait: the VM build and its Intune enrollment. */
const VM_WAIT_STEPS = ["session-host", "intune-enrollment"];

/** Shown on every page but Hydrate while a long lab operation runs, with its elapsed time. */
function OperationBanner({ operation, step, titles, waits, needYou, onOpen }: { operation: Operation; step: { id: string; since: number } | null; titles: Record<string, string>; waits: boolean; needYou: string[]; onOpen: () => void }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 1000); return () => window.clearInterval(timer); }, []);
  const seconds = Math.max(0, Math.floor((now - Date.parse(operation.startedAt)) / 1000));
  const clock = (value: number) => `${Math.floor(value / 60)}:${String(value % 60).padStart(2, "0")}`;
  // The long wait is named only while it is the step under way: a run that
  // only sends signals or publishes the agent is a matter of minutes.
  const hint = operation.kind === "update" ? t("The app closes and opens again by itself in a moment. Lab runs wait until it is back.")
    : operation.kind === "hydrate" && step && VM_WAIT_STEPS.includes(step.id) ? t("Building the VM and waiting for Intune can take 30 to 40 minutes. You can switch pages; it keeps running.")
    : operation.kind === "portal" ? t("Sign in to the Defender window if it asks; the app then makes this change.") : t("You can switch pages; it keeps running.");
  const stepSeconds = step ? Math.max(0, Math.floor((now - step.since) / 1000)) : 0;
  const label = tx(operation.label);
  const stepTitle = step && titles[step.id] ? tx(titles[step.id]) : null;
  // The clocks tick every second: only the operation and its step are spoken.
  return <div className="notice running"><span className="orb-mini" aria-hidden="true" /><div>
    <span className="sr-only" role="status">{stepTitle ? (waits ? t("{operation}. Waiting on Microsoft: {step}", { operation: label, step: stepTitle }) : t("{operation}. Now: {step}", { operation: label, step: stepTitle })) : label}</span>
    <span aria-hidden="true"><T text="{operation}, {time} so far." operation={<strong>{label}</strong>} time={clock(seconds)} />{stepTitle && <> {waits
      ? <T text="Waiting on Microsoft: {step} ({time})." step={<strong>{stepTitle}</strong>} time={clock(stepSeconds)} />
      : <T text="Now: {step} ({time})." step={<strong>{stepTitle}</strong>} time={clock(stepSeconds)} />}</>}</span> {hint}
    {needYou.length > 0 && <div className="banner-turn" role="status"><Icon name="hand" size={14} /><span>{t("{count} step(s) wait for you while the run goes on: {names}.", { count: needYou.length, names: needYou.map(id => titles[id] ? tx(titles[id]) : id).join(", ") })}</span> <button className="button small ghost" onClick={onOpen}>{t("Open Hydrate")}</button></div>}
  </div></div>;
}
