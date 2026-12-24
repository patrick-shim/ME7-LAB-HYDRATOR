import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import pkg from "../package.json";
import { useEvent } from "./events";
import { HydratePage, type CachedPlan } from "./HydratePage";
import { ReadinessPanel } from "./ReadinessPanel";
import { ComputerCheckDialog, ComputerStatusButton, useComputerCheck } from "./ComputerCheck";
import { appMissing, blockedReason, FRONT_DOOR_MONTHLY_USD, gapsUnread, juiceHostName, juiceWafHostName, keepUnchanged, labLabel, notificationTitle, operationOutcome, operationTarget, optionProblems, optionsForm, reachablePages, stepsUnderWay, withDefaultOptions, withRecommendedLicense, withSavedOptions, type CommandResult, type EndTone, type LabGaps, type Page, type RunningStep, IDENTITY_MONTHLY_USD, JUICE_MONTHLY_USD, SCENARIO_MONTHLY_USD, monthlyEstimate, needsDomain, withoutDomainOptions } from "./lab-view";
import { Icon, desktop, engineError, errorText, openLink, type IconName } from "./ui";
import { BorrowLicenses } from "./components/BorrowLicenses";
import { ScenariosPage } from "./components/Scenarios";
import { Logo } from "./components/Logo";
import { AUTHOR, CLOSING_LINE, PRODUCT_NAME, PRODUCT_TAGLINE } from "./copy/taglines";
import { LANGUAGES, T, english, isLang, mark, sentences, setLang, t, tx, useLang } from "./i18n";
import type { CleanupKind, LogLine, Operation, ActiveSession, DehydrateReport, LabOptions, LabProfile, LicenseSku, PersonaInfo, SignedIn, StepUpdate, TenantLabNotice, UpdateStatus } from "./types";
import { Heading, NeedSignIn, BrandChip } from "./components/PageParts";
import { Markdown } from "./components/Markdown";
import { LabsPage } from "./LabsPage";
import { ConnectPage } from "./ConnectPage";
import { OverviewPage } from "./OverviewPage";
import { DehydratePage } from "./DehydratePage";
import { isCleanup } from "./cleanup";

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
    setError(errorText(value));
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
  const savePlan = useCallback((id: string, plan: CachedPlan) => setPlans(previous => ({ ...previous, [id]: plan })), []);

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
  const [ended, setEnded] = useState<{ tone: EndTone; text: string; items: string[]; labId: string; kind: Operation["kind"]; outside?: boolean } | null>(null);
  // A failure or the end of a run is said at the top of the page: bring it into
  // view, so a button pressed far down the page never seems to do nothing.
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
      // Whatever ran changed the tenant: the next visit to Hydrate re-reads it.
      setPlans(previous => { const next = { ...previous }; delete next[was.labId]; return next; });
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
      const next = operationOutcome(was.label, Object.values(outcomes.current), mine?.result ?? null, id => titles[id] ?? id, !!mine);
      setEnded({ ...next, labId: was.labId, kind: was.kind, outside: !mine });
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
  }, []);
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
    setLabId(notice.tenantLab);
    const active = await invoke<ActiveSession | null>("get_session");
    if (active) setSession(active);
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
        setSession({ labId: resumed.labId, info: resumed.info });
        setLabId(resumed.labId);
        const open = fresh.find(item => item.labId === resumed.labId);
        setPage(current => current === "connect" ? (!open?.subscriptionId ? "connect" : !open.options ? "options" : "hydrate") : current);
      }).catch(value => {
        // The kept sign-in was made with a sign-in app that is gone: Connect says so in step 1.
        if (!noteAppGone(pick.labId, value)) fail(value);
      }).finally(() => { window.clearTimeout(limit); setResuming(false); });
    }).catch(fail);
  }, [refreshLabs, fail, setLabId]);

  function go(next: Page) {
    setError(null);
    setPage(next);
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
    try { await invoke("sign_out"); setSession(null); go("connect"); } catch (value) { fail(value); }
  }

  const current = pages.find(item => item.id === page)!;
  // An app update belongs to no lab: the banner says the app restarts.
  const otherLabRunning = !!operation && !!lab && operation.kind !== "update" && operation.labId !== lab.labId;

  return <div className="app">
    <aside className="sidebar" aria-label={t("Lab steps")}>
      <div className="brand"><Logo size={38} /><div className="brand-name">{PRODUCT_NAME}<span>{PRODUCT_TAGLINE}</span></div></div>
      <nav className="nav-section" aria-label={t("Pages")}>
        <div className="nav-caption">{lab ? labLabel(lab) : t("No lab selected")}</div>
        {pages.map((item, index) => {
          const open = reachable.has(item.id);
          return <button key={item.id} className={`nav-item ${page === item.id ? "selected" : ""} ${operation && item.id === "hydrate" && operation.kind === "hydrate" ? "live" : ""}`}
            aria-current={page === item.id ? "page" : undefined} disabled={!open} title={open ? t(item.caption) : t(item.needs)} onClick={() => go(item.id)}>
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
          {signedIn && <button className="button small ghost" onClick={signOut} disabled={!!operation} title={operation ? t("{operation} is running", { operation: tx(operation.label) }) : undefined}><Icon name="logout" size={13} />{t("Sign out")}</button>}</div>
      </header>
      <main>
        {!desktop && <div className="notice"><Icon name="info" size={17} /><div><strong>{t("Desktop runtime required.")}</strong> <T text="This browser preview cannot reach a tenant. Start the app with {command}." command={<code>npm run desktop</code>} /></div></div>}
        {updates?.justUpdated && !updateSeen && <div className="notice success" role="status"><Icon name="check" size={17} /><div>
          <strong>{t("Updated to {version}", { version: updates.justUpdated.to })}</strong> {sentences(t("(from {version}).", { version: updates.justUpdated.from }), t("Your labs, sign-ins and logs are as they were."))}
          {updates.justUpdated.notes && <details className="update-notes"><summary>{t("What changed")}</summary><Markdown text={updates.justUpdated.notes} /></details>}
        </div><button className="dismiss" onClick={() => setUpdateSeen(true)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button></div>}
        {operation && (page !== "hydrate" || operation.kind === "update") && <OperationBanner operation={operation} step={currentStep} titles={titles} waits={!!currentStep && waitSteps.has(currentStep.id)} needYou={operation.kind === "hydrate" && page !== "hydrate" ? needYou : []} onOpen={openOperation} />}
        {!operation && ended && <div ref={endedRef} tabIndex={-1} className={`notice ${ended.tone === "error" ? "error" : ended.tone === "done" ? "success" : "turn"}`} role="status">
          <Icon name={ended.tone === "done" ? "check" : ended.tone === "turn" ? "hand" : ended.tone === "error" ? "warning" : "info"} size={17} />
          <div>{ended.text}
            {ended.items.length > 0 && <ul>{ended.items.map((item, index) => <li key={index}>{item}</li>)}</ul>}
            {(ended.tone !== "done" || ended.outside) && (() => {
              const target: Page = isCleanup(ended.kind) ? "dehydrate" : "hydrate";
              return page !== target && <> <button className="button small ghost" onClick={() => { setLabId(ended.labId); go(target); }}>{target === "dehydrate" ? t("Open Dehydrate") : t("Open Hydrate")}</button></>;
            })()}</div>
          <button className="dismiss" onClick={() => setEnded(null)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button>
        </div>}
        {closing && <div className="notice turn" role="status"><Icon name="hourglass" size={17} /><div><T text="The window closes by itself when {operation} ends." operation={<strong>{tx(closing)}</strong>} /></div></div>}
        {resuming && !session && <div className="notice" role="status"><Icon name="refresh" size={17} spin /><div>{t("Signing in with the sign-in kept on this computer…")}</div></div>}
        {accessSignIn && <div className="notice turn" role="status"><Icon name="hand" size={17} /><div><strong>{t("Your turn: sign in for {name} in the browser window that opened.", { name: tx(accessSignIn) })}</strong> {t("Microsoft asks for it (extra verification, or the sign-in ended). Use the same account; the app waits up to 5 minutes.")}
          {" "}<button className="button small ghost" onClick={() => invoke("cancel_access_sign_in").catch(fail)}>{t("Cancel sign-in")}</button></div></div>}
        {error && <div ref={errorRef} tabIndex={-1} className="notice error" role="alert"><Icon name="warning" size={17} /><div>{error}</div><button className="dismiss" onClick={() => setError(null)} aria-label={t("Dismiss error")}><Icon name="cross" size={15} /></button></div>}

        {(page === "hydrate" || page === "overview") && signedIn && gaps.map((gap, index) => <div key={index} className="notice turn" role="status"><Icon name="key" size={17} /><div>{tx(gap)} <button className="button small ghost" onClick={() => go("connect")}>{t("Open Connect")}</button></div></div>)}

        {page === "labs" && <LabsPage labs={labs} selected={labId} busyLab={operation?.labId ?? null} onChoose={chooseLab} onCreated={profile => { acceptLab(profile); chooseLab(profile.labId); }} onForget={async id => {
          const message = await invoke<string>("forget_lab", { labId: id });
          if (id === labId) { setLabId(null); setSession(null); }
          await refreshLabs();
          return message;
        }} onError={fail} />}
        {page === "connect" && lab && <ConnectPage lab={lab} session={signedIn ? session : null} log={log} notice={labNotice} gaps={gaps} updating={operation?.kind === "update"} running={operation && operation.kind !== "update" && operation.labId === lab.labId ? { label: operation.label, here: operation.where !== "elsewhere" } : null} resuming={resuming && !session} appMissing={appGone && appGone.labId === lab.labId && appGone.clientId === lab.clientId.toLowerCase() ? appGone.message : null} onAppMissing={message => { const gone = message ? appMissing(message) : null; setAppGone(gone ? { labId: lab.labId, ...gone } : null); }} onLab={acceptLab} onSession={setSession} onNotice={continueLab} onNext={() => go(lab.options ? "hydrate" : "options")} onReadiness={() => go("readiness")} onError={fail} />}
        {page === "readiness" && lab && signedIn && <>
          <Heading kicker={t("Optional")} title={t("See what is already in place.")} text={t("A read-only look at licenses, roles, connectors and pay-as-you-go settings. Nothing is changed.")} />
          <ReadinessPanel tenantId={session!.info.tenantId} subscriptionId={lab.subscriptionId} onError={fail} />
          <div className="form-actions end"><button className="button primary" disabled={!lab.subscriptionId} onClick={() => go("options")}>{t("Continue to lab options")}<Icon name="arrow" size={15} /></button></div>
        </>}
        {page === "options" && lab && <OptionsPage key={lab.labId} lab={lab} onSaved={profile => { acceptLab(profile); setPlans(previous => { const next = { ...previous }; delete next[profile.labId]; return next; }); go("hydrate"); }} onError={fail} />}
        {page === "hydrate" && lab && (signedIn
          ? <HydratePage key={lab.labId} lab={lab} operation={operation} log={log} stepStarted={stepStarted} cached={plans[lab.labId] ?? null} onPlan={savePlan} onDone={() => go("overview")} onDehydrate={() => go("dehydrate")} onError={fail} runOperation={runOperation} onLabSaved={acceptLab} onPlaybook={name => { setPlaybookFocus(name); go("scenarios"); }} />
          : <><Heading kicker={t("Hydrate")} title={t("Build the lab.")} text={t("Sign in to see the plan.")} /><NeedSignIn onGo={() => go("connect")} /></>)}
        {page === "overview" && lab && <OverviewPage key={lab.labId} lab={lab} signedIn={signedIn} operator={signedIn ? session!.info.userPrincipalName : null} titles={titles} operation={operation} onError={fail} />}
        {page === "scenarios" && lab && <ScenariosPage key={lab.labId} lab={lab} signedIn={signedIn} operation={operation} runOperation={runOperation} focus={playbookFocus} onFocused={clearPlaybookFocus} onOptions={() => go("options")} onSignIn={() => go("connect")} onError={fail} />}
        {page === "dehydrate" && lab && <DehydratePage key={lab.labId} lab={lab} signedIn={signedIn} operation={operation} otherLabRunning={otherLabRunning} log={log} runOperation={runOperation} report={cleanupReport?.labId === lab.labId ? cleanupReport.report : null} reportKind={cleanupReport?.labId === lab.labId ? cleanupReport.kind : null} onRemoved={async kept => { const removed = lab.labId; setSession(null); setLabId(null); await refreshLabs(); go("labs"); setEnded({ tone: "done", text: sentences(t("Removed the tenant setup and forgot lab {lab}.", { lab: removed }), kept && tx(kept)), items: [], labId: removed, kind: "dehydrate" }); }} onError={fail} onGo={() => go("connect")} />}

        <footer className="scope-footer"><span>{t(CLOSING_LINE)}</span><span>{t("Created by {author}", { author: AUTHOR })}</span></footer>
      </main>
    </div>
  </div>;
}

/** Scrolls a notice at the top of the page into view and moves focus to it. */
function showNotice(element: HTMLElement | null) {
  if (!element) return;
  // Someone typing in a field keeps their place: only a pressed button is followed.
  const active = document.activeElement;
  if (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement || active instanceof HTMLSelectElement || (active instanceof HTMLElement && active.isContentEditable)) return;
  const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  element.scrollIntoView?.({ block: "nearest", behavior: reduce ? "auto" : "smooth" });
  element.focus({ preventScroll: true });
}

/** One glance at the top of every page: working, waiting on Microsoft, or idle. */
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

// ------------------------------------------------------------------ options

/** A Windows time zone ID (what the Azure shutdown schedule takes) and its label, from the app (timezone.rs). */
type TimeZoneChoice = { id: string; label: string };
/** Friendly names of the licenses a lab usually uses, by part number. */
const LICENSE_NAMES: Record<string, string> = {
  SPE_E7: "Microsoft 365 E7", Microsoft_365_E7: "Microsoft 365 E7", SPE_E5: "Microsoft 365 E5", SPE_E3: "Microsoft 365 E3",
  ENTERPRISEPREMIUM: "Office 365 E5", ENTERPRISEPACK: "Office 365 E3", EMSPREMIUM: "Enterprise Mobility + Security E5",
  IDENTITY_THREAT_PROTECTION: "Microsoft 365 E5 Security", INFORMATION_PROTECTION_COMPLIANCE: "Microsoft 365 E5 Compliance",
  Microsoft_365_Copilot: "Microsoft 365 Copilot", DEVELOPERPACK_E5: "Microsoft 365 E5 Developer",
};
const licenseName = (part: string) => LICENSE_NAMES[part] ? `${LICENSE_NAMES[part]} (${part})` : part;
const REGIONS = ["eastus", "eastus2", "westus2", "westus3", "centralus", "northeurope", "westeurope", "uksouth", "swedencentral", "koreacentral", "japaneast", "southeastasia", "australiaeast"];
const VM_SIZES = ["Standard_D4s_v5", "Standard_D4s_v3", "Standard_D2s_v5", "Standard_D8s_v5"];
/** Calls the gateway lets through to the weather server every 5 minutes (engine/mcp.rs CALL_LIMIT). */
const MCP_CALL_LIMIT = 60;
/** Juice Shop's cost if it is busy all month (engine/juice.rs BUSY_MONTHLY_USD). */
const JUICE_BUSY_MONTHLY_USD = 40;
/** The Perception scenario's resources with the largest server size the app falls back to (engine/scenarios.rs most_usd). */
const SCENARIO_MOST_USD = 129;
/** Defender CSPM's price per resource (engine/scenarios.rs CSPM_USD). */
const CSPM_USD = "5.11";
/** The lab's Active Directory at most (engine/identity.rs MOST_USD). */
const IDENTITY_MOST_USD = 337;

/** The IANA zone this computer reports, which the app maps to a Windows ID for a new lab. */
function browserZone(): string | null {
  try { return Intl.DateTimeFormat().resolvedOptions().timeZone ?? null; } catch { return null; }
}

function OptionsPage({ lab, onSaved, onError }: { lab: LabProfile; onSaved: (lab: LabProfile) => void; onError: (value: unknown) => void }) {
  // What the form shows, kept with what the page chose by itself: the saved
  // options it last took, or a new lab's defaults and recommended license.
  // A save made elsewhere while the page is open (the command line, seen
  // when the window comes back to the front) is followed while the two read
  // the same, so Save here does not put the older ones back; what you
  // changed on the page meanwhile stays.
  const [form, setForm] = useState(() => optionsForm(lab.options));
  const options = form.shown;
  const setOptions = (shown: LabOptions) => setForm(previous => ({ ...previous, shown }));
  useEffect(() => { setForm(previous => withSavedOptions(previous, lab.options)); }, [lab.options]);
  const [skus, setSkus] = useState<LicenseSku[] | null>(null);
  const [skuError, setSkuError] = useState<string | null>(null);
  const [personas, setPersonas] = useState<PersonaInfo[]>([]);
  const [zones, setZones] = useState<TimeZoneChoice[]>([]);
  const [busy, setBusy] = useState(false);

  // A lab with no saved options yet. The tenant is read for the lab and for
  // this, not for the options object: the saved labs are read again whenever
  // the window comes back to the front, and that must not read it all again.
  const isNew = !lab.options;
  useEffect(() => {
    invoke<PersonaInfo[]>("persona_catalog").then(setPersonas).catch(onError);
    invoke<TimeZoneChoice[]>("time_zones").then(setZones).catch(onError);
    // A new lab starts in this computer's time zone; an empty zone (not in
    // the list) makes the user choose one before saving. Options saved
    // meanwhile (the command line) were taken already: the defaults do not
    // replace them.
    if (isNew) invoke<LabOptions>("default_options", { browserZone: browserZone() }).then(defaults => setForm(previous => withDefaultOptions(previous, defaults))).catch(onError);
    invoke<LicenseSku[]>("list_license_skus", { labId: lab.labId }).then(list => {
      setSkus(list);
      // An earlier read that failed no longer counts: its notice goes, and Borrow licenses is back.
      setSkuError(null);
      // Only a new lab gets the recommended license: saved options keep
      // their choice, Don't assign licenses included, also when they were
      // saved after this read started.
      const pick = list.find(item => item.recommended);
      if (pick) setForm(previous => withRecommendedLicense(previous, pick.skuId));
    }).catch(value => { setSkus([]); setSkuError(String(value)); });
  }, [lab.labId, isNew, onError]);

  if (!options) return <div className="empty-state"><Icon name="refresh" size={24} spin /><span>{t("Reading the tenant's licenses…")}</span></div>;
  const set = <K extends keyof LabOptions>(key: K, value: LabOptions[K]) => setOptions({ ...options, [key]: value });
  const problems = optionProblems(options);
  const shutdown = /^\d{4}$/.test(options.shutdownTime) ? `${options.shutdownTime.slice(0, 2)}:${options.shutdownTime.slice(2)}` : "";
  const knownZone = zones.some(zone => zone.id === options.timeZone);

  async function save(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    try { onSaved(await invoke<LabProfile>("save_options", { labId: lab.labId, options })); } catch (value) { onError(value); } finally { setBusy(false); }
  }

  return <form onSubmit={save}>
    <Heading kicker={t("Your lab, your settings")} title={t("Shape the lab.")} text={t("Defaults suit most labs. Change the region, VM, personas and spending guard rails before anything is created.")} />
    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="entra-roles-and-administrators" icon="people" /><h2>{t("Personas")}</h2></div>
      <p className="panel-copy"><T text="Test accounts named {pattern}, each in the lab group with the roles below. Role assignments are time-bound (30 days) and removed by Dehydrate." pattern={<code>lab-…@{lab.defaultDomain || t("your-domain")}</code>} /></p>
      <div className="persona-grid">{personas.map(persona => <label key={persona.alias} className={`persona-option ${options.personas.includes(persona.alias) ? "on" : ""}`}>
        <input type="checkbox" checked={options.personas.includes(persona.alias)} onChange={event => set("personas", event.target.checked ? [...options.personas, persona.alias] : options.personas.filter(alias => alias !== persona.alias))} />
        <div><strong>{tx(persona.displayName)}</strong><span>{tx(persona.purpose)}</span>{persona.directoryRoles.length > 0 && <span className="role-tags">{persona.directoryRoles.map(role => <em key={role}>{role}</em>)}</span>}</div>
      </label>)}</div>
      <label className="field">{t("License for personas")}<select value={options.licenseSkuId} onChange={event => set("licenseSkuId", event.target.value)}>
        <option value="">{t("Don't assign licenses")}</option>
        {(skus ?? []).map(sku => <option key={sku.skuId} value={sku.skuId}>{sku.recommended ? t("{license}, {count} free, recommended", { license: licenseName(sku.skuPartNumber), count: sku.available }) : t("{license}, {count} free", { license: licenseName(sku.skuPartNumber), count: sku.available })}</option>)}
      </select><span className="field-hint">{skus === null ? t("Loading the tenant's licenses…") : t("E7 (or E5 plus add-ons) unlocks Defender, Purview, Intune and Agent 365 features for the personas.")}</span></label>
      {(() => {
        if (skus === null) return null;
        if (skuError) return <div className="notice turn"><Icon name="warning" size={17} /><div>{t("Could not read the tenant's licenses ({error}). Choose Save and review the plan to go on without licenses, or sign in again on Connect and reopen Lab options.", { error: tx(skuError) })}</div></div>;
        if (!options.licenseSkuId) return <div className="notice turn"><Icon name="warning" size={17} /><div>{t("Personas get no license, so Defender, Purview, Intune and Agent 365 features stay off for them. Choose a license if the tenant has one.")}</div></div>;
        return <BorrowLicenses labId={lab.labId} options={options} mode="options" locked={busy} onLenders={ids => set("licenseLenders", ids)} onError={onError} />;
      })()}
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="azure-virtual-desktop" icon="device" /><h2>{t("Test VM")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={options.includeVm} onChange={event => set("includeVm", event.target.checked)} />{t("Create an Entra-joined Windows 11 VM, enrolled in Intune and reachable through Azure Virtual Desktop")}</label>
      <div className="field-row">
        <label className="field">{t("Azure region")}<input value={options.region} onChange={event => set("region", event.target.value.trim())} list="regions" spellCheck={false} /><datalist id="regions">{REGIONS.map(region => <option key={region} value={region} />)}</datalist>
          <span className="field-hint">{t("Where the lab's Azure resources live. Pick one from the list, near you; eastus2 suits most labs.")}</span></label>
        <label className="field">{t("VM size")}<input value={options.vmSize} onChange={event => set("vmSize", event.target.value.trim())} list="vm-sizes" spellCheck={false} disabled={!options.includeVm} /><datalist id="vm-sizes">{VM_SIZES.map(size => <option key={size} value={size} />)}</datalist>
          <span className="field-hint">{t("Keep the default unless told otherwise: about US$60 a month with the daily shutdown below. Changing it on a built lab does not resize the VM.")}</span></label>
      </div>
      <fieldset className="choice-cards" disabled={!options.includeVm}>
        <legend>{t("Desktop type")}</legend>
        <label className={`choice-card ${options.singleSession ? "on" : ""}`}><input type="radio" name="desktop" checked={!!options.singleSession} onChange={() => set("singleSession", true)} />
          <span><strong>{t("Single-session (recommended)")}</strong>{t("One person at a time, with the Global Secure Access client installed, so every lab feature works. Same VM size and cost.")}</span></label>
        <label className={`choice-card ${!options.singleSession ? "on" : ""}`}><input type="radio" name="desktop" checked={!options.singleSession} onChange={() => set("singleSession", false)} />
          <span><strong>{t("Multi-session")}</strong>{t("You and up to three lab users at once, but the Global Secure Access client can't run on it, so that step is skipped.")}</span></label>
        <small>{t("Changing this on a built lab rebuilds the VM on the next Hydrate (about 15 minutes); anything installed on the VM is lost.")}</small>
      </fieldset>
      <div className="field-row">
        <label className="field">{t("Daily shutdown")}<input type="time" value={shutdown} onChange={event => set("shutdownTime", event.target.value.replace(":", ""))} disabled={!options.includeVm} required />
          <span className="field-hint">{t("The VM switches itself off at this time every day to save money. Start it again from Lab overview > Start the VM.")}</span></label>
        <label className="field">{t("Time zone")}<select value={options.timeZone} onChange={event => set("timeZone", event.target.value)} disabled={!options.includeVm}>
          {!knownZone && <option value={options.timeZone}>{options.timeZone || t("Choose a time zone")}</option>}
          {zones.map(zone => <option key={zone.id} value={zone.id}>{zone.label}</option>)}
        </select></label>
      </div>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="device-security-windows" icon="agent" /><h2>{t("AI agents on the VM")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.vmAgents && options.includeVm} disabled={!options.includeVm} onChange={event => set("vmAgents", event.target.checked)} />{t("Install Claude Desktop and OpenClaw on the VM, so Defender has AI agents to discover")}</label>
      <StaysNote was={lab.options?.vmAgents && lab.options.includeVm} now={options.vmAgents && options.includeVm} text={t("Turning this off uninstalls nothing. If Hydrate already installed them, both stay on the VM, and Intune installs them again on a VM that is built again, until Dehydrate lab removes the lab's Intune script.")} />
      <p className="panel-copy">{t("Intune installs both for every user of the VM, the way you would roll them out to real devices, and both start when someone signs in. If Intune has not done it within 10 minutes, the app installs them on the VM itself with Azure Run Command, then checks that they are there and that OpenClaw starts. Defender lists them under Assets > AI agents after someone has signed in to the VM; that can take a few hours.")}</p>
      <span className="field-hint"><T text="Cost: nothing extra. Claude Desktop asks each person to sign in with their own Claude account. OpenClaw runs without an AI model until someone connects one ({command} on the VM). Dehydrate removes the Intune script, and both apps go with the VM." command={<code>openclaw onboard</code>} /></span>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="foundry-agent-service" icon="agent" /><h2>{t("MCP server behind Azure AI Gateway")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.mcpGateway} onChange={event => set("mcpGateway", event.target.checked)} />{t("Run a weather MCP server, publish it through Azure AI Gateway, and give the lab agent its tool")}</label>
      <StaysNote was={lab.options?.mcpGateway} now={options.mcpGateway} text={t("Turning this off removes nothing. If Hydrate already built the weather MCP server and its gateway, they stay in the lab and keep costing about US$6 a month until Save cost or Dehydrate lab removes them.")} />
      <p className="panel-copy">{t("Optional. MCP (Model Context Protocol) is a standard way to give an AI agent a tool it can call, here a weather lookup. Azure AI Gateway is the checkpoint that decides which agent may call which tool. Turn it off if you will not show agent tool governance.")}</p>
      <p className="panel-copy"><strong>{t("Cost: about US$6 a month for the weather server, which always runs so the agent answers at once. From 1 January 2027, a gateway that passes 10,000 requests in a month also costs US$500 for that month. Remove both with Dehydrate or Save cost when you stop.")}</strong></p>
      <p className="panel-copy">{t("The server has one tool, current weather from Open-Meteo, and runs in an Azure Container App with one copy always on (about US$6 a month), so the agent answers at once in Copilot and Teams. Azure AI Gateway allows only that tool and at most {limit} calls every 5 minutes, about ten questions. The lab's Foundry agent calls it with its own Entra agent identity. Agent 365 lists it once a Global Administrator connects Microsoft Azure under Agents > Settings > Gateways; the app shows you where.", { limit: MCP_CALL_LIMIT })}</p>
      <span className="field-hint">{t("In detail: the weather server is one copy of 0.25 vCPU and 0.5 GiB, always on, at Azure's idle rate. Azure AI Gateway gives 10,000 free requests a month per subscription, counted across all its gateways, and from 1 January 2027 a gateway that passes 10,000 requests in a month costs US$500 for that month. The limit slows a runaway caller but does not cap the month, so remove the gateway with Dehydrate or Save cost when you are not using it; the plan names any other gateway the subscription has. Dehydrate removes the server and the gateway; the Agent 365 connection is tenant-wide and Dehydrate asks about it.")}</span>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="foundry-agent-service" icon="agents" /><h2>{t("Sample agent in Teams and Microsoft 365 Copilot")}</h2></div>
      <p className="panel-copy">{t("Hydrate publishes the lab's Foundry agent to Teams and Microsoft 365 Copilot, so you can chat with it there as well as on Lab overview. You see it at once, under Agents in Copilot and Apps in Teams. With the option below, the rest of your organization sees it too, once you approve it in the Microsoft 365 admin center; without it, only you do.")}</p>
      <label className="check-line"><input type="checkbox" checked={!!options.agentOrgShare} onChange={event => set("agentOrgShare", event.target.checked)} />{t("Share the sample agent with your organization: everyone in the tenant, once you approve it in the Microsoft 365 admin center")}</label>
      <span className="field-hint">{t("Cost: nothing extra; each answer uses a fraction of a cent of model tokens. Dehydrate deletes the agent with its Entra agent blueprint and its copies in your organization's Teams apps, and lists anything left to remove by hand.")}</span>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="security" icon="shield" /><h2>{t("Pen test web app (OWASP Juice Shop)")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.juiceShop} onChange={event => setOptions(event.target.checked ? { ...options, juiceShop: true } : { ...options, juiceShop: false, juiceWaf: false, easm: false })} />{t("Run OWASP Juice Shop, a web app that is vulnerable on purpose, as the target of Perception's Web App Pen Test Agent")}</label>
      <StaysNote was={lab.options?.juiceShop} now={options.juiceShop} text={t("Turning this off removes nothing. If Hydrate already built Juice Shop, it stays open to the internet and keeps costing about US${amount} a month until Save cost or Dehydrate lab removes it.", { amount: JUICE_MONTHLY_USD })} />
      <p className="panel-copy">{t("Optional. Perception's Web App Pen Test Agent tests only web apps on the internet whose host name you control. Juice Shop runs in its own Azure Container Apps environment, the Juice Shop home (resource group rg-e7lab-shared, outside the lab), always on, with no Azure identity and no secrets, so a break-in reaches nothing else of the lab. Dehydrate removes Juice Shop but keeps the home, free while empty, so the next Hydrate brings it back at the same address and your DNS records keep working. Turn it off if you will not run Perception's pen test.")}</p>
      <p className="panel-copy"><strong>{t("Cost: about US${quiet} a month while quiet, up to about US${busy} if it is busy all month. Remove it with Dehydrate or Save cost when you stop; the empty home costs nothing.", { quiet: JUICE_MONTHLY_USD, busy: JUICE_BUSY_MONTHLY_USD })}</strong></p>
      {options.juiceShop && <div className="notice turn"><Icon name="warning" size={17} /><div>{t("Juice Shop is open to the internet and vulnerable on purpose. Test only this lab's copy, and only with tools you are allowed to use; proving that you own the domain does not replace that permission.")}</div></div>}
      <div className="field-row">
        <label className="field">{t("Your domain")}<input value={options.juiceDomain ?? ""} onChange={event => set("juiceDomain", event.target.value.trim().toLowerCase())} placeholder="contoso.com" spellCheck={false} disabled={!options.juiceShop} />
          <span className="field-hint">{t("A domain whose DNS you control (Cloudflare, GoDaddy, Azure DNS or your company's DNS team). Leave both fields empty to use only Juice Shop's Azure address: enough to open it, not for Perception.")}</span></label>
        <label className="field">{t("Host name")}<input value={options.juiceHost ?? ""} onChange={event => set("juiceHost", event.target.value.trim().toLowerCase())} placeholder="juice" spellCheck={false} disabled={!options.juiceShop} />
          <span className="field-hint">{juiceHostName(options) ? t("Perception tests {address}.", { address: `https://${juiceHostName(options)}` }) : t("One word, such as juice. A bare domain can't point at Juice Shop, so a host name is needed.")}</span></label>
      </div>
      <label className="field">{t("Perception token (optional)")}<input value={options.juiceToken ?? ""} onChange={event => set("juiceToken", event.target.value.trim())} placeholder={t("Paste it now or later on the Hydrate page")} spellCheck={false} autoComplete="off" disabled={!options.juiceShop} />
        <span className="field-hint">{t("Perception shows it when you add the host name under Approved targets. The app then checks that your _msft-verify TXT record holds it.")}</span></label>
      <span className="field-hint">{t("In detail: with a host name, Hydrate shows three DNS records (a CNAME and two TXT) to add at your DNS provider; the app never asks for a DNS login. It reads them back through public DNS (Cloudflare's resolver, or Google's), which sees the host name, then connects it with Azure's free certificate. You add the records once: Dehydrate removes Juice Shop and keeps its home and certificate, so they keep working next time. If you choose Remove for the home in Dehydrate, it lists the records for you to remove.")}</span>

      <h3 className="subhead">{t("Juice Shop behind Azure WAF")}</h3>
      <label className="check-line"><input type="checkbox" checked={!!options.juiceWaf} onChange={event => set("juiceWaf", event.target.checked)} disabled={!options.juiceShop && !options.juiceWaf} />{t("Also run a second Juice Shop behind Azure Front Door's web application firewall, for the WAF part of Perception's Protect web app")}</label>
      <StaysNote was={lab.options?.juiceWaf} now={options.juiceWaf} text={t("Turning this off removes nothing. If Hydrate already built the second Juice Shop and its Azure Front Door, they stay and keep costing about US${amount} a month until Save cost or Dehydrate lab removes them.", { amount: (lab.options?.juiceWafTier === "premium" ? FRONT_DOOR_MONTHLY_USD.premium : FRONT_DOOR_MONTHLY_USD.standard) + JUICE_MONTHLY_USD })} />
      <p className="panel-copy">{t("Optional, to compare. Perception's Web App Risk Reduction Agent changes only Azure Front Door WAF policies. The second Juice Shop answers at its own host name through Front Door, whose WAF policy starts in Detection mode with no custom rules; the agent may change that policy alone, after you approve. Reset WAF on Perception scenarios puts it back as it started. The first Juice Shop stays without a WAF, so you can compare the two. Front Door and its policy live in resource group rg-e7lab-juice-waf, outside the lab.")}</p>
      <p className="panel-copy"><strong>{t("Cost: about US${total} a month: Front Door {tier} US${frontDoor} and the second Juice Shop US${juice}. Dehydrate removes Front Door unless you choose to keep it; Save cost removes it too.", {
        total: (options.juiceWafTier === "premium" ? FRONT_DOOR_MONTHLY_USD.premium : FRONT_DOOR_MONTHLY_USD.standard) + JUICE_MONTHLY_USD,
        tier: options.juiceWafTier === "premium" ? "Premium" : "Standard",
        frontDoor: options.juiceWafTier === "premium" ? FRONT_DOOR_MONTHLY_USD.premium : FRONT_DOOR_MONTHLY_USD.standard,
        juice: JUICE_MONTHLY_USD,
      })}</strong></p>
      <div className="field-row">
        <label className="field">{t("WAF host name")}<input value={options.juiceWafHost ?? ""} onChange={event => set("juiceWafHost", event.target.value.trim().toLowerCase())} placeholder={(options.juiceHost ?? "").trim() ? `${(options.juiceHost ?? "").trim().toLowerCase()}-waf` : "juice-waf"} spellCheck={false} disabled={!options.juiceWaf} />
          <span className="field-hint">{juiceWafHostName(options) ? t("Perception tests {address}.", { address: `https://${juiceWafHostName(options)}` }) : t("Under the same domain as Juice Shop. Leave it empty for Juice Shop's host name with -waf.")}</span></label>
        <label className="field">{t("Front Door tier")}<select value={options.juiceWafTier === "premium" ? "premium" : "standard"} onChange={event => set("juiceWafTier", event.target.value)} disabled={!options.juiceWaf}>
          <option value="standard">{t("Standard: custom WAF rules (about US${amount} a month)", { amount: FRONT_DOOR_MONTHLY_USD.standard })}</option>
          <option value="premium">{t("Premium: also Microsoft's managed rule sets and bot protection (about US${amount} a month)", { amount: FRONT_DOOR_MONTHLY_USD.premium })}</option>
        </select><span className="field-hint">{t("With Standard, the agent can add custom rules and switch the policy to Prevention, but not turn on Microsoft's managed rule sets.")}</span></label>
      </div>
      <label className="field">{t("Perception token for the WAF host name (optional)")}<input value={options.juiceWafToken ?? ""} onChange={event => set("juiceWafToken", event.target.value.trim())} placeholder={t("Paste it now or later on the Hydrate page")} spellCheck={false} autoComplete="off" disabled={!options.juiceWaf} />
        <span className="field-hint">{t("Perception gives each host name its own token: add the WAF host name under Approved targets separately.")}</span></label>

      <h3 className="subhead">{t("External attack surface (Defender EASM)")}</h3>
      <label className="check-line"><input type="checkbox" checked={!!options.easm} onChange={event => set("easm", event.target.checked)} disabled={!options.easm && !(options.juiceShop && juiceHostName(options))} />{t("Let Microsoft Defender EASM look at the lab from the internet, and hand what it finds to Perception's pen test")}</label>
      <StaysNote was={lab.options?.easm} now={options.easm} text={t("Turning this off removes nothing. If Hydrate already made the EASM workspace, it stays and EASM keeps billing what it confirms until Save cost or Dehydrate lab removes it.")} />
      <p className="panel-copy">{t("Optional. Defender External Attack Surface Management (EASM) finds what the lab shows to the internet: its host names, their addresses and certificates. It starts only from the lab's own host names, never from the whole domain. The Perception scenarios page then lists what it found. From there you start Perception's pen test on any of them, or Protect web app on the one behind the WAF.")}</p>
      <p className="panel-copy"><strong>{t("Cost: free for the first 30 days, then about US$2 a month (US$0.011 a day for each host, domain or address EASM confirms). Dehydrate and Save cost remove the EASM workspace.")}</strong></p>
      <span className="field-hint">{(options.juiceShop && juiceHostName(options))
        ? t("In detail: Hydrate makes one EASM workspace in the lab's resource group, in a region EASM offers (East US for East US 2), and runs a weekly discovery. Discovery can take a few hours; it does not hold up the rest of Hydrate. Anything EASM confirms that is not the lab's is set aside, so it is not billed.")
        : t("Needs Juice Shop with your own domain and host name: EASM starts from those host names.")}</span>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="security" icon="pulse" /><h2>{t("Perception scenarios")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.perceptionScenarios} onChange={event => set("perceptionScenarios", event.target.checked)} />{t("Give Perception's playbooks something to find: test alerts, and a few Azure resources set up wrong on purpose")}</label>
      <StaysNote was={lab.options?.perceptionScenarios} now={options.perceptionScenarios} text={t("Turning this off removes nothing. If Hydrate already built the scenario, its resources and the Defender plans it turned on for the subscription stay and keep costing money until Save cost or Dehydrate lab removes them.")} />
      <p className="panel-copy">{t("Optional, for studying and demonstrating Perception. Hydrate builds a small Linux web server, a storage account and a key vault in their own resource group, {group}, set up wrong the way real ones often are: SSH open to the internet, a library with a known critical vulnerability on the server (a file only: nothing runs it), and a managed identity with more rights than it needs that reaches the key vault's secret and a made-up customer export. Only what the subscription's Azure Policy allows is set up; the Perception scenarios page says what was not. It turns on Defender CSPM and Defender for Key Vault on the subscription, then sends test alerts: Defender for Endpoint's detection test on the lab VM and Defender for Cloud's sample alerts. The Perception scenarios page lists Perception's playbooks with what to give each one.", { group: `rg-e7lab-${lab.labId}-scenario` })}</p>
      <p className="panel-copy"><strong>{t("Cost: about US${scenario} a month for the scenario's resources. Defender CSPM adds about US${cspm} a month for each server, storage account and database in the whole subscription, and Defender for Key Vault about US$0.25 a month for each key vault; the plan shows the total for your subscription. Dehydrate and Save cost remove the resources and put both plans back the way they were.", { scenario: SCENARIO_MONTHLY_USD, cspm: CSPM_USD })}</strong></p>
      <span className="field-hint">{t("If Azure has no small server size open to your subscription in the lab's region, the app builds the next size that fits, which can raise the scenario's resources to about US${most} a month. The plan shows the price before anything is built.", { most: SCENARIO_MOST_USD })}</span>
      <span className="field-hint">{t("The web server allows no password and has a key nobody holds, so nobody can sign in to it. The storage container is empty and the key vault holds one made-up secret. Attack paths appear after Defender's first agentless scan, which runs once a day.")}</span>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="entra-id" icon="people" /><h2>{t("Active Directory and Defender for Identity")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.identity} onChange={event => set("identity", event.target.checked)} />{t("Build a small Active Directory domain watched by Defender for Identity, for Perception's identity playbooks")}</label>
      <StaysNote was={lab.options?.identity} now={options.identity} text={t("Turning this off removes nothing. If Hydrate already built the domain, its two servers stay and keep costing about US${amount} a month until you choose Remove Active Directory, Save cost or Dehydrate lab on the Dehydrate page.", { amount: IDENTITY_MONTHLY_USD })} />
      <p className="panel-copy">{t("Optional. Defender for Identity watches Active Directory domain controllers, which a cloud-only tenant does not have. Hydrate builds a domain of the lab's own, {domain}, in resource group {group}: a domain controller and a member server, both Windows Server 2025, on a private network that nothing on the internet reaches. Defender for Endpoint covers both through Defender for Servers, and Defender for Identity's sensor runs on the domain controller. The domain has a few weak spots set up on purpose (an admin whose password never expires, an unused admin, an admin service account open to Kerberoasting, a server trusted for unconstrained delegation), and Hydrate sends Active Directory signals from the member server: reconnaissance, a small password spray and a honeytoken sign-in. The Perception scenarios page shows it all.", { domain: `e7lab-${lab.labId}.internal`, group: `rg-e7lab-${lab.labId}-identity` })}</p>
      <p className="panel-copy"><strong>{t("Cost: about US${amount} a month for the two servers, their disks and Defender for Servers Plan 1 on each; both run around the clock. Dehydrate and Save cost remove them.", { amount: IDENTITY_MONTHLY_USD })}</strong></p>
      <span className="field-hint">{t("If Azure has none of the smaller server sizes open to your subscription in the lab's region, or the subscription already has Defender for Servers Plan 2, it can come to about US${most} a month. The plan shows the price before anything is built.", { most: IDENTITY_MOST_USD })}</span>
      <span className="field-hint">{t("The first build takes about an hour and a half: the domain controller restarts while it becomes one, and Defender for Identity can take up to an hour to switch its sensor on. Nobody signs in to the servers: the app works on them through Azure Run Command, and their passwords are random and kept nowhere.")}</span>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="cost-budgets" icon="billing" /><h2>{t("Budget")}</h2></div>
      <label className="field">{t("Monthly budget alert (US$)")}<input type="number" min={10} max={5000} value={options.budgetUsd} onChange={event => set("budgetUsd", Number(event.target.value))} />
        <span className="field-hint">{t("With the options above, the lab costs about US${amount} a month in Azure. Licenses, Perception's runs and Defender plans billed for the whole subscription are not in it; the plan shows each cost before anything is built.", { amount: monthlyEstimate(options) })}</span>
        <span className="field-hint">{t("An Azure budget on the lab resource group emails you at 50%, 80% and 100%. Budgets notify; they do not stop spending.")}</span></label>
    </section>

    {problems.length > 0 && <div className="notice"><Icon name="info" size={17} /><div>{problems.map(problem => <div key={problem}>{problem}</div>)}
      {needsDomain(options) && <div className="form-actions">
        <button className="button small" type="button" onClick={() => setOptions(withoutDomainOptions(options))}>{t("I have no domain: turn both off")}</button>
        <span className="faint">{t("Juice Shop then runs at its Azure address. You can turn Juice Shop behind Azure WAF and Defender EASM on later.")}</span>
      </div>}</div></div>}
    <div className="form-actions end"><button className="button primary" type="submit" disabled={busy || problems.length > 0}><Icon name={busy ? "refresh" : "arrow"} size={15} spin={busy} />{t("Save and review the plan")}</button></div>
  </form>;
}

/**
 * Under an option that was on when the lab was last saved and is unticked
 * now: turning it off removes nothing an earlier Hydrate built.
 */
function StaysNote({ was, now, text }: { was: boolean | undefined; now: boolean | undefined; text: string }) {
  return was && !now ? <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{text}</div></div> : null;
}

// ------------------------------------------------------------------ operation

/** Shown on every page but Hydrate while a long lab operation runs, with its elapsed time. */
/** The newest published installers, for a download by hand when an update fails. */
const LATEST_RELEASE_PAGE = "https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest";

/** Sidebar: install updates by themselves (on by default) and Check for updates. */
function UpdatesPanel({ status, onStatus, busy }: { status: UpdateStatus | null; onStatus: (next: UpdateStatus) => void; busy: boolean }) {
  const [checking, setChecking] = useState(false);
  const [percent, setPercent] = useState<number | null>(null);
  useEvent<{ percent: number }>("update-progress", useCallback(next => setPercent(next.percent), []));
  // A download that failed part way must not keep showing its percentage.
  const failed = status?.last === "failed";
  useEffect(() => { if (failed) setPercent(null); }, [failed, status?.message]);
  if (!desktop || !status) return null;
  async function check() {
    setChecking(true);
    try { onStatus(await invoke<UpdateStatus>("check_for_updates")); }
    catch (value) { setPercent(null); onStatus({ ...status!, last: "failed", message: errorText(value) }); }
    finally { setChecking(false); }
  }
  async function toggle(on: boolean) {
    try { onStatus(await invoke<UpdateStatus>("set_auto_update", { on })); } catch (value) { onStatus({ ...status!, last: "failed", message: errorText(value) }); }
  }
  const installing = percent !== null && percent < 100;
  const message = tx(status.message);
  return <div className="updates" aria-label={t("Updates")}>
    <label className="updates-auto" title={t("On (the default): when the app starts and no lab run is going on, it installs the newest published version and restarts. While it stays open it looks every 6 hours and says here when a newer version is ready.")}>
      <input type="checkbox" checked={status.auto} onChange={event => toggle(event.target.checked)} aria-label={t("Install updates automatically")} /><span>{t("Install updates automatically")}</span></label>
    <button className={`theme-toggle${failed ? " bad" : ""}`} onClick={check} disabled={checking || busy} title={busy ? t("Wait for the running operation to end.") : failed && message ? message : t("Check for updates")} aria-label={failed && message ? t("Check for updates. Last try failed: {error}", { error: message }) : t("Check for updates")}>
      <Icon name="refresh" size={14} spin={checking} /><span>{installing ? t("Downloading update, {percent}%", { percent: percent ?? 0 }) : checking ? t("Checking…") : t("Check for updates")}</span></button>
    {message && <p className={`updates-note ${status.last === "failed" ? "bad" : ""}`} role="status">{message}</p>}
    {failed && <button className="link-button" onClick={() => openLink(LATEST_RELEASE_PAGE).catch(error => onStatus({ ...status, message: errorText(error) }))}>{t("Download the newest version")}<Icon name="external" size={13} /></button>}
  </div>;
}

/** The steps behind the run's long wait: the VM build and its Intune enrollment. */
const VM_WAIT_STEPS = ["session-host", "intune-enrollment"];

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
