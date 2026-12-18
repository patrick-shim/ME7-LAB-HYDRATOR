import { cleanupVerdict, residualKind, UNCHECKED } from "./cleanup";
import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import pkg from "../package.json";
import { useEvent } from "./events";
import { ActivityLog, HydratePage, type CachedPlan } from "./HydratePage";
import { ReadinessPanel } from "./ReadinessPanel";
import { ComputerCheckDialog, ComputerStatusButton, useComputerCheck } from "./ComputerCheck";
import { blockedReason, juiceHostName, labLabel, notificationTitle, operationOutcome, shownMessage, optionProblems, reachablePages, type CommandResult, type EndTone, type Page } from "./lab-view";
import { Icon, desktop, errorText, openLink, readableDate, type IconName } from "./ui";
import { BorrowLicenses } from "./components/BorrowLicenses";
import { PerceptionCostPanel, TryAgentPanel } from "./components/TryAgent";
import { ScenariosPage } from "./components/Scenarios";
import { BrandIcon, STEP_BRAND, type BrandName } from "./brand/icons";
import { Logo } from "./components/Logo";
import { JourneyRail } from "./components/JourneyRail";
import { areaProgress } from "./journey";
import { AUTHOR, CLOSING_LINE, DEHYDRATE_TAGLINE, HOW_IT_WORKS, PRODUCT_NAME, PRODUCT_SUBLINE, PRODUCT_TAGLINE } from "./copy/taglines";
import { LANGUAGES, T, english, isLang, mark, sentences, setLang, t, tx, useLang } from "./i18n";
import type { EdgeProfile,
  DesktopAccess, BillablePreview, TenantWideItem, Leftover, SweepResult,
  OtherLabs,
  LogLine, Operation, ActiveSession, DehydrateReport, JournalEntry, LabOptions, LabProfile, LabStatus,
  LicenseSku, PersonaInfo, SignedIn, StepState, StepUpdate, Subscription, SubscriptionList, TenantLabNotice, UpdateStatus,
} from "./types";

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

const stateLabels: Record<StepState, string> = {
  pending: mark("To do"), running: mark("Working"), done: mark("Done"), waiting_for_user: mark("Your turn"), failed: mark("Failed"), skipped: mark("Skipped"), undone: mark("Removed"),
};

const LAST_LAB_KEY = "e7lab.lastLab";
const THEME_KEY = "e7lab.theme";

/** Copies a pass. The app clears it from the clipboard after a minute if it
 *  still holds it, even while this window is in the background, and asks
 *  clipboard history not to keep it. */
async function copySecret(value: string): Promise<boolean> {
  if (desktop) return invoke("copy_secret", { value }).then(() => true, () => false);
  return navigator.clipboard ? navigator.clipboard.writeText(value).then(() => true, () => false) : false;
}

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
  const fail = useCallback((value: unknown) => setError(errorText(value)), []);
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
  useEffect(() => { if (desktop) invoke<{ id: string; title: string }[]>("step_catalog").then(list => setTitles(Object.fromEntries(list.map(item => [item.id, item.title])))).catch(() => {}); }, []);
  const addLog = useCallback((level: LogLine["level"], text: string, step?: string) => setLog(previous => [...previous.slice(-499), { at: Date.now(), level, text, ...(step ? { step } : {}) }]), []);
  const outcomes = useRef<Record<string, StepUpdate>>({});
  const [currentStep, setCurrentStep] = useState<{ id: string; since: number } | null>(null);
  const [ended, setEnded] = useState<{ tone: EndTone; text: string; items: string[]; labId: string; kind: Operation["kind"]; outside?: boolean } | null>(null);
  const command = useRef<{ labId: string; kind: Operation["kind"]; started: boolean; result: CommandResult | null } | null>(null);
  const pendingEnd = useRef<Operation | null>(null);
  const [settled, setSettled] = useState(0);
  const [cleanupReport, setCleanupReport] = useState<{ labId: string; kind: "dehydrate" | "remove-billable"; report: DehydrateReport } | null>(null);

  const runOperation = useCallback(async (labId: string, kind: Operation["kind"], call: () => Promise<unknown>): Promise<CommandResult> => {
    const tracked = { labId, kind, started: false, result: null as CommandResult | null };
    command.current = tracked;
    // Ask for notifications when a long run starts, not when it ends and nobody is looking.
    if (kind === "hydrate" || kind === "dehydrate" || kind === "remove-billable") notifyAllowed().catch(() => {});
    if (kind === "dehydrate" || kind === "remove-billable") setCleanupReport(null);
    let result: CommandResult;
    try { result = { ok: true, value: await call() }; } catch (value) { result = { ok: false, error: errorText(value) }; }
    if (result.ok && (kind === "dehydrate" || kind === "remove-billable")) setCleanupReport({ labId, kind, report: result.value as DehydrateReport });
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
    if (update.state === "running") setCurrentStep(previous => previous?.id === update.stepId ? previous : { id: update.stepId, since: Date.now() });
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
  const lastOperation = useRef<Operation | null>(null);
  useEffect(() => {
    if (operation && !lastOperation.current && operation.kind === "update") addLog("info", english("{0}. The app restarts by itself.", operation.label));
    else if (operation && !lastOperation.current) {
      addLog("info", english("{0} started.", operation.label)); setStepStarted({}); outcomes.current = {}; setCurrentStep(null); setEnded(null);
      const tracked = command.current;
      if (tracked && tracked.labId === operation.labId && tracked.kind === operation.kind) tracked.started = true;
    }
    if (!operation && lastOperation.current) {
      const was = lastOperation.current;
      addLog("info", english("{0} ended.", was.label));
      pendingEnd.current = was;
      setCurrentStep(null);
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
    setLabs(list);
    return list;
  }, []);

  const acceptLab = useCallback((profile: LabProfile) => {
    setLabs(previous => previous.some(item => item.labId === profile.labId) ? previous.map(item => item.labId === profile.labId ? profile : item) : [...previous, profile]);
  }, []);

  // Sign-in (here or from the command line) found the tenant's lab, made on
  // another computer: this computer now works on that lab.
  const [labNotice, setLabNotice] = useState<TenantLabNotice | null>(null);
  const continueLab = useCallback(async (notice: TenantLabNotice) => {
    setLabNotice(notice);
    if (!notice.continued) return;
    await refreshLabs();
    setLabId(notice.tenantLab);
    const active = await invoke<ActiveSession | null>("get_session");
    if (active) setSession(active);
  }, [refreshLabs, setLabId]);
  useEvent<TenantLabNotice>("lab-continued", useCallback(notice => { continueLab(notice).catch(fail); }, [continueLab, fail]));

  useEffect(() => {
    if (!desktop) return;
    Promise.all([refreshLabs(), invoke<ActiveSession | null>("get_session")]).then(([list, active]) => {
      if (active) { setSession(active); setLabId(active.labId); setPage("hydrate"); return; }
      // Reopen the lab used last time, so a returning user is one click from signing in.
      let last: string | null = null;
      try { last = localStorage.getItem(LAST_LAB_KEY); } catch { /* private mode */ }
      const pick = list.find(item => item.labId === last) ?? (list.length === 1 ? list[0] : null);
      if (pick) { setLabIdState(pick.labId); setPage("connect"); }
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

  async function signOut() {
    try { await invoke("sign_out"); setSession(null); go("connect"); } catch (value) { fail(value); }
  }

  const current = pages.find(item => item.id === page)!;
  const otherLabRunning = !!operation && !!lab && operation.labId !== lab.labId;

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
        <StatusPill operation={operation} titles={titles} step={currentStep} onOpen={() => operation && reachable.has(operation.kind === "dehydrate" || operation.kind === "remove-billable" || operation.kind === "sweep" ? "dehydrate" : "hydrate") && go(operation.kind === "dehydrate" || operation.kind === "remove-billable" || operation.kind === "sweep" ? "dehydrate" : "hydrate")} />
        <div className="tenant-pill"><i className={`status-dot ${signedIn ? "connected" : ""}`} /><span>{signedIn ? session!.info.userPrincipalName : t("Not signed in")}</span>
          {signedIn && <button className="button small ghost" onClick={signOut} disabled={!!operation} title={operation ? t("{operation} is running", { operation: tx(operation.label) }) : undefined}><Icon name="logout" size={13} />{t("Sign out")}</button>}</div>
      </header>
      <main>
        {!desktop && <div className="notice"><Icon name="info" size={17} /><div><strong>{t("Desktop runtime required.")}</strong> <T text="This browser preview cannot reach a tenant. Start the app with {command}." command={<code>npm run desktop</code>} /></div></div>}
        {updates?.justUpdated && !updateSeen && <div className="notice success" role="status"><Icon name="check" size={17} /><div>
          <strong>{t("Updated to {version}", { version: updates.justUpdated.to })}</strong> {sentences(t("(from {version}).", { version: updates.justUpdated.from }), t("Your labs, sign-ins and logs are as they were."))}
          {updates.justUpdated.notes && <details className="update-notes"><summary>{t("What changed")}</summary><pre>{updates.justUpdated.notes}</pre></details>}
        </div><button className="dismiss" onClick={() => setUpdateSeen(true)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button></div>}
        {operation && (page !== "hydrate" || operation.kind === "update") && <OperationBanner operation={operation} step={currentStep} titles={titles} />}
        {!operation && ended && <div className={`notice ${ended.tone === "error" ? "error" : ended.tone === "done" ? "success" : "turn"}`} role="status">
          <Icon name={ended.tone === "done" ? "check" : ended.tone === "turn" ? "hand" : ended.tone === "error" ? "warning" : "info"} size={17} />
          <div>{ended.text}
            {ended.items.length > 0 && <ul>{ended.items.map((item, index) => <li key={index}>{item}</li>)}</ul>}
            {(ended.tone !== "done" || ended.outside) && (() => {
              const target: Page = ended.kind === "dehydrate" || ended.kind === "remove-billable" ? "dehydrate" : "hydrate";
              return page !== target && <> <button className="button small ghost" onClick={() => { setLabId(ended.labId); go(target); }}>{target === "dehydrate" ? t("Open Dehydrate") : t("Open Hydrate")}</button></>;
            })()}</div>
          <button className="dismiss" onClick={() => setEnded(null)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button>
        </div>}
        {closing && <div className="notice turn" role="status"><Icon name="hourglass" size={17} /><div><T text="The window closes by itself when {operation} ends." operation={<strong>{tx(closing)}</strong>} /></div></div>}
        {accessSignIn && <div className="notice turn" role="status"><Icon name="hand" size={17} /><div><strong>{t("Your turn: sign in for {name} in the browser window that opened.", { name: tx(accessSignIn) })}</strong> {t("Microsoft asks for it (extra verification, or the sign-in ended). Use the same account; the app waits up to 5 minutes.")}
          {" "}<button className="button small ghost" onClick={() => invoke("cancel_access_sign_in").catch(fail)}>{t("Cancel sign-in")}</button></div></div>}
        {error && <div className="notice error" role="alert"><Icon name="warning" size={17} /><div>{error}</div><button className="dismiss" onClick={() => setError(null)} aria-label={t("Dismiss error")}><Icon name="cross" size={15} /></button></div>}

        {page === "labs" && <LabsPage labs={labs} selected={labId} busyLab={operation?.labId ?? null} onChoose={chooseLab} onCreated={profile => { acceptLab(profile); chooseLab(profile.labId); }} onForget={async id => {
          const message = await invoke<string>("forget_lab", { labId: id });
          if (id === labId) { setLabId(null); setSession(null); }
          await refreshLabs();
          return message;
        }} onError={fail} />}
        {page === "connect" && lab && <ConnectPage lab={lab} session={signedIn ? session : null} log={log} notice={labNotice} onLab={acceptLab} onSession={setSession} onNotice={continueLab} onNext={() => go(lab.options ? "hydrate" : "options")} onReadiness={() => go("readiness")} onError={fail} />}
        {page === "readiness" && lab && signedIn && <>
          <Heading kicker={t("Optional")} title={t("See what is already in place.")} text={t("A read-only look at licenses, roles, connectors and pay-as-you-go settings. Nothing is changed.")} />
          <ReadinessPanel tenantId={session!.info.tenantId} subscriptionId={lab.subscriptionId} onError={fail} />
          <div className="form-actions end"><button className="button primary" disabled={!lab.subscriptionId} onClick={() => go("options")}>{t("Continue to lab options")}<Icon name="arrow" size={15} /></button></div>
        </>}
        {page === "options" && lab && <OptionsPage lab={lab} onSaved={profile => { acceptLab(profile); setPlans(previous => { const next = { ...previous }; delete next[profile.labId]; return next; }); go("hydrate"); }} onError={fail} />}
        {page === "hydrate" && lab && (signedIn
          ? <HydratePage lab={lab} operation={operation} log={log} stepStarted={stepStarted} cached={plans[lab.labId] ?? null} onPlan={plan => savePlan(lab.labId, plan)} onDone={() => go("overview")} onError={fail} runOperation={runOperation} onLabSaved={acceptLab} />
          : <><Heading kicker={t("Hydrate")} title={t("Build the lab.")} text={t("Sign in to see the plan.")} /><NeedSignIn onGo={() => go("connect")} /></>)}
        {page === "overview" && lab && <OverviewPage lab={lab} signedIn={signedIn} operator={signedIn ? session!.info.userPrincipalName : null} titles={titles} onError={fail} />}
        {page === "scenarios" && lab && <ScenariosPage lab={lab} signedIn={signedIn} operation={operation} runOperation={runOperation} onOptions={() => go("options")} onSignIn={() => go("connect")} onError={fail} />}
        {page === "dehydrate" && lab && <DehydratePage lab={lab} signedIn={signedIn} operation={operation} otherLabRunning={otherLabRunning} log={log} runOperation={runOperation} report={cleanupReport?.labId === lab.labId ? cleanupReport.report : null} reportKind={cleanupReport?.labId === lab.labId ? cleanupReport.kind : null} onRemoved={async kept => { const removed = lab.labId; setSession(null); setLabId(null); await refreshLabs(); go("labs"); setEnded({ tone: "done", text: sentences(t("Removed the tenant setup and forgot lab {lab}.", { lab: removed }), kept && tx(kept)), items: [], labId: removed, kind: "dehydrate" }); }} onError={fail} onGo={() => go("connect")} />}

        <footer className="scope-footer"><span>{t(CLOSING_LINE)}</span><span>{t("Created by {author}", { author: AUTHOR })}</span></footer>
      </main>
    </div>
  </div>;
}

/** One glance at the top of every page: working, waiting on Microsoft, or idle. */
function StatusPill({ operation, step, titles, onOpen }: { operation: Operation | null; step: { id: string; since: number } | null; titles: Record<string, string>; onOpen: () => void }) {
  if (!operation) return <div className="status-pill idle" role="status"><i />{t("Idle")}</div>;
  const now = step && titles[step.id] ? tx(titles[step.id]) : null;
  const label = tx(operation.label);
  return <button className="status-pill working" onClick={onOpen} title={t("Open the running operation")} aria-label={now ? t("{operation}, now {step}. Open it", { operation: label, step: now }) : t("{operation}. Open it", { operation: label })}>
    <i />{label}{now && <span>{now}</span>}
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

function Heading({ kicker, title, text, children }: { kicker: string; title: string; text: string; children?: ReactNode }) {
  return <div className="page-heading"><div><div className="kicker">{kicker}</div><h1>{title}</h1><p>{text}</p></div>{children}</div>;
}

function NeedSignIn({ onGo }: { onGo?: () => void }) {
  return <div className="notice turn"><Icon name="key" size={17} /><div><T text="Sign in on the {page} page to continue. Each app start needs a sign-in." page={<strong>{t("Connect")}</strong>} />
    {onGo && <> <button className="button small" onClick={onGo}>{t("Open Connect")}</button></>}</div></div>;
}

function BrandChip({ brand, icon }: { brand: BrandName | null | undefined; icon: IconName }) {
  return <span className="brand-chip">{brand ? <BrandIcon name={brand} size={22} /> : <Icon name={icon} size={20} />}</span>;
}

// ------------------------------------------------------------------ labs

function LabsPage({ labs, selected, busyLab, onChoose, onCreated, onForget, onError }: {
  labs: LabProfile[]; selected: string | null; busyLab: string | null; onChoose: (id: string) => void; onCreated: (lab: LabProfile) => void; onForget: (id: string) => Promise<string>; onError: (value: unknown) => void;
}) {
  const [tenant, setTenant] = useState("");
  const [busy, setBusy] = useState(false);
  // The lab being asked about, with what it still has in the tenant.
  const [forgetting, setForgetting] = useState<{ labId: string; left: number; usd: number } | null>(null);
  const [forgetResult, setForgetResult] = useState<{ labId: string; text: string; failed: boolean } | null>(null);

  async function askForget(id: string) {
    setForgetResult(null);
    let left = 0;
    let usd = 0;
    try {
      const [entries, billable] = await Promise.all([invoke<JournalEntry[]>("dehydrate_preview", { labId: id }), invoke<BillablePreview>("billable_preview", { labId: id })]);
      left = entries.length;
      usd = billable.monthlyUsd;
    } catch { /* the question works without the numbers */ }
    setForgetting({ labId: id, left, usd });
  }

  async function forget(id: string) {
    setForgetting(null);
    try { setForgetResult({ labId: id, text: await onForget(id), failed: false }); }
    catch (value) { setForgetResult({ labId: id, text: errorText(value), failed: true }); }
  }

  async function create(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    try { onCreated(await invoke<LabProfile>("start_lab", { tenant: tenant.trim() })); setTenant(""); } catch (value) { onError(value); } finally { setBusy(false); }
  }

  return <>
    <section className="hero">
      <div className="hero-copy">
        <h1>{t(PRODUCT_TAGLINE)}</h1>
        <p>{t(PRODUCT_SUBLINE)}</p>
        <p>{t(HOW_IT_WORKS)}</p>
      </div>
      <JourneyRail areas={areaProgress(null, {}, null)} mode="showcase" />
    </section>

    {forgetResult && !forgetResult.failed && !labs.some(item => item.labId === forgetResult.labId) && <div className="notice success" role="status"><Icon name="check" size={17} /><div>{tx(forgetResult.text)}</div>
      <button className="dismiss" onClick={() => setForgetResult(null)} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button></div>}
    {labs.length > 0 && <>
      <h2 className="section-title">{t("Your labs")}</h2>
      <div className="lab-grid">{labs.map(item => <article key={item.labId} className={`panel lab-card ${item.labId === selected ? "active" : ""}`}>
        <div className="lab-card-top"><BrandChip brand="entra-id" icon="layers" /><span className="count-tag">{t("Lab {lab}", { lab: item.labId })}</span>{busyLab === item.labId && <span className="live-tag"><i />{t("Running")}</span>}</div>
        <h3>{labLabel(item)}</h3>
        <dl className="mini-facts">
          <dt>{t("Tenant")}</dt><dd>{item.tenantId || item.tenant}</dd>
          <dt>{t("Sign-in app")}</dt><dd>{item.clientId ? t("Ready") : t("Not set up yet")}</dd>
          <dt>{t("Subscription")}</dt><dd>{item.subscriptionName || item.subscriptionId || t("Not chosen yet")}</dd>
          {item.continuedFrom && <><dt>{t("Continued from")}</dt><dd>{item.continuedFrom}</dd></>}
        </dl>
        <div className="form-actions"><button className="button primary small" onClick={() => onChoose(item.labId)}>{t("Open lab")}<Icon name="arrow" size={13} /></button>
          {forgetting?.labId === item.labId
            ? <><span className="field-hint">{forgetting.left === 0
                ? t("Forget it on this computer? Nothing in the tenant changes.")
                : forgetting.usd > 0
                  ? t("Forget it on this computer? Nothing in the tenant changes: the {count} change(s) the lab made stay there, about US${amount} a month. Dehydrate first to remove them, or add the tenant again later to continue the lab.", { count: forgetting.left, amount: forgetting.usd })
                  : t("Forget it on this computer? Nothing in the tenant changes: the {count} change(s) the lab made stay there. Dehydrate first to remove them, or add the tenant again later to continue the lab.", { count: forgetting.left })}</span>
              <button className="button small danger" onClick={() => forget(item.labId)}>{forgetting.left === 0 ? t("Forget") : t("Forget anyway")}</button><button className="button ghost small" onClick={() => setForgetting(null)}>{t("Keep")}</button></>
            : <button className="button ghost small" onClick={() => askForget(item.labId)} disabled={busyLab === item.labId} title={busyLab === item.labId ? t("The lab is running. Stop it or wait for it to finish first.") : t("Removes this lab from the list on this computer only. Nothing in the tenant changes.")}>{t("Forget")}</button>}
        </div>
        {forgetResult?.labId === item.labId && <div className={`notice ${forgetResult.failed ? "error" : ""}`} role="status"><Icon name={forgetResult.failed ? "warning" : "info"} size={17} /><div>{tx(forgetResult.text)}</div></div>}
      </article>)}</div>
    </>}
    <form className="panel form-panel add-lab" onSubmit={create}>
      <div className="panel-title"><Icon name="plus" size={19} /><h2>{labs.length ? t("Add another lab tenant") : t("Add your lab tenant")}</h2></div>
      <label className="field">{t("Tenant ID or verified domain")}<input value={tenant} onChange={event => setTenant(event.target.value)} placeholder="contoso-lab.onmicrosoft.com" autoComplete="off" autoCapitalize="none" spellCheck={false} required disabled={busy} />
        <span className="field-hint">{t("The Microsoft 365 test tenant you were given for demos (a CDX or diamond tenant), for example contoso-lab.onmicrosoft.com. Not the tenant of your everyday work account. You must be a Global Administrator (the top admin role) there.")}</span></label>
      <div className="form-actions"><button className="button primary" type="submit" disabled={!desktop || busy || !tenant.trim()}><Icon name={busy ? "refresh" : "arrow"} size={15} spin={busy} />{t("Add lab")}</button></div>
    </form>
  </>;
}

// ------------------------------------------------------------------ connect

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

function ConnectPage({ lab, session, log, notice, onLab, onSession, onNotice, onNext, onReadiness, onError }: {
  lab: LabProfile; session: ActiveSession | null; log: LogLine[]; notice: TenantLabNotice | null; onLab: (lab: LabProfile) => void; onSession: (session: ActiveSession | null) => void;
  onNotice: (notice: TenantLabNotice) => Promise<void>; onNext: () => void; onReadiness: () => void; onError: (value: unknown) => void;
}) {
  const [busy, setBusy] = useState<"setup" | "sign-in" | "subs" | "select" | null>(null);
  const [setupFrom, setSetupFrom] = useState<number | null>(null);
  const [manual, setManual] = useState(false);
  const [again, setAgain] = useState(false);
  const [clientId, setClientId] = useState("");
  const [subs, setSubs] = useState<Subscription[]>([]);
  const [subsWarning, setSubsWarning] = useState<string | null>(null);
  const [roleWarning, setRoleWarning] = useState<string | null>(null);

  async function setup() {
    setBusy("setup"); setSetupFrom(Date.now()); setAgain(false);
    try { onLab(await invoke<LabProfile>("setup_tenant", { labId: lab.labId })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  async function saveClientId(event: FormEvent) {
    event.preventDefault();
    try { onLab(await invoke<LabProfile>("set_client_id", { labId: lab.labId, clientId: clientId.trim() })); setManual(false); } catch (value) { onError(value); }
  }

  // Opening Connect never opens a browser by itself: only Refresh may, when
  // Azure asks for a sign-in the first one did not cover.
  const loadSubs = useCallback(async (interactive: boolean) => {
    setBusy("subs"); setSubsWarning(null);
    try {
      const result = await invoke<SubscriptionList>("list_subscriptions", { interactive });
      setSubs(result.subscriptions); setSubsWarning(result.warning);
    } catch (value) { setSubsWarning(errorText(value)); } finally { setBusy(null); }
  }, []);

  useEffect(() => { if (session) loadSubs(false); }, [session, loadSubs]);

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
      onError(value);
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

  const ready = !!lab.clientId;
  const setupLines = setupFrom === null ? [] : log.filter(line => line.at >= setupFrom);
  return <>
    <Heading kicker={t("Lab {lab}", { lab: lab.labId })} title={t("Connect your tenant.")} text={t("Three short steps: a one-time sign-in app for this tenant, your Microsoft sign-in, and the Azure subscription that pays for the VM and logs.")} />

    <StepPanel n={1} done={ready} brand="entra-id" icon="key" title={t("Set up this tenant (one time)")}
      text={<T text={"Creates a small sign-in app (an \"app registration\", named E7 Lab Hydrator and tagged {tag}) in {tenant} that lets this program sign in to the tenant, and approves its permissions for your account only. Your browser opens a Microsoft sign-in: sign in as a Global Administrator of the lab tenant and accept."} tag={<code>e7-lab-hydrator</code>} tenant={<strong>{labLabel(lab)}</strong>} />}>
      {ready && !again ? <div className="done-row"><span className="field-hint"><T text="App registration ready, client ID {id}" id={<code>{lab.clientId}</code>} /></span>
        <button className="button ghost small" onClick={() => setAgain(true)} disabled={!!busy} title={t("Run setup again when a new version needs more permissions or the app registration was removed.")}>{t("Set up this tenant again")}</button></div> : <>
        {again && <p className="field-hint">{t("Setting up again adds any permission a newer version needs and keeps everything the lab built.")}</p>}
        <div className="form-actions"><button className="button primary" onClick={setup} disabled={!desktop || !!busy}><Icon name={busy === "setup" ? "refresh" : "key"} size={15} spin={busy === "setup"} />{busy === "setup" ? t("Setting up…") : again ? t("Run setup again") : t("Set up tenant")}</button>
          {busy === "setup" ? <button className="button ghost" onClick={() => invoke("cancel_setup").catch(onError)} title={t("Stops waiting for the browser sign-in. Once you have signed in, the setup changes the tenant and can no longer be cancelled.")}>{t("Cancel")}</button>
          : again ? <button className="button ghost" onClick={() => setAgain(false)}>{t("Cancel")}</button> : <button className="button ghost" onClick={() => setManual(value => !value)} title={t("Most people skip this")}>{t("Advanced: use an app registration an admin already made")}</button>}</div>
        {manual && !again && <form className="inline-form" onSubmit={saveClientId}><label className="field">{t("Application (client) ID")}<input value={clientId} onChange={event => setClientId(event.target.value)} placeholder="00000000-0000-0000-0000-000000000000" spellCheck={false} required /></label><button className="button" type="submit">{t("Use this app")}</button></form>}
        <PowerShellNote />
      </>}
      {setupLines.length > 0 && <ActivityLog lines={setupLines} live={busy === "setup"} title={t("Setup log")} />}
    </StepPanel>

    <StepPanel n={2} done={!!session} locked={!ready} brand="entra-id" icon="user" title={t("Sign in")}
      text={t("Your browser opens the Microsoft sign-in for this tenant. The app keeps the sign-in in memory only, so you sign in again after you restart it. If another of your computers already made a lab in this tenant, this computer continues that lab.")}>
      <BrowserProfilePicker lab={lab} onLab={onLab} onError={onError} />
      {notice && (notice.tenantLab === lab.labId || notice.fromLab === lab.labId) && <div className="notice"><Icon name="info" size={17} /><div>{tx(notice.message)}</div></div>}
      {session ? <div className="identity-row"><div className="identity-avatar" aria-hidden="true">{(session.info.displayName || session.info.userPrincipalName).slice(0, 1).toUpperCase()}</div><div className="identity-info"><strong>{session.info.displayName || session.info.userPrincipalName}</strong><span>{session.info.userPrincipalName}</span><div className="tenant-id">{t("{tenant}, tenant {id}", { tenant: session.info.tenantName, id: session.info.tenantId })}</div></div>
          <button className="button small" onClick={signIn} disabled={!desktop || !ready || !!busy} title={t("Sign in again, for example after activating a role in PIM or with another account of this tenant.")}><Icon name="refresh" size={14} spin={busy === "sign-in"} />{busy === "sign-in" ? t("Waiting for Microsoft sign-in…") : t("Sign in again")}</button>
          {busy === "sign-in" && <button className="button small ghost" onClick={cancel}>{t("Cancel")}</button>}</div>
        : <div className="form-actions"><button className="button primary" onClick={signIn} disabled={!desktop || !ready || !!busy}><Icon name={busy === "sign-in" ? "refresh" : "arrow"} size={15} spin={busy === "sign-in"} />{busy === "sign-in" ? t("Waiting for Microsoft sign-in…") : t("Sign in with Microsoft")}</button>
          {busy === "sign-in" && <button className="button ghost" onClick={cancel}>{t("Cancel")}</button>}</div>}
      {session && roleWarning && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{tx(roleWarning)}</div></div>}
      {busy === "sign-in" && <p className="field-hint">{t("Finish the sign-in in your browser. If the Microsoft page shows an error (a blocked account, or the wrong tenant), it is not sent back to this app: read it there, then choose Cancel and sign in with the lab tenant's admin account.")}</p>}
    </StepPanel>

    <StepPanel n={3} done={!!lab.subscriptionId} locked={!session} brand="subscriptions" icon="billing" title={t("Choose the Azure subscription")}
      text={t("The test VM, its logs (a Log Analytics workspace), Foundry and a budget alert go into a new resource group (a folder for the lab's Azure resources) in this subscription. You need the Owner role on it: Global Administrator does not include Azure access.")}>
      {session && <div className="subscription-row"><label className="field">{t("Azure subscription")}<select value={lab.subscriptionId} onChange={event => selectSub(event.target.value)} disabled={!!busy}>
        <option value="">{t("Choose a subscription…")}</option>
        {subs.map(item => <option key={item.id} value={item.id} disabled={item.state.toLowerCase() !== "enabled"}>{item.displayName} {item.state.toLowerCase() !== "enabled" ? `(${item.state})` : ""}</option>)}
        {lab.subscriptionId && !subs.some(item => item.id === lab.subscriptionId) && <option value={lab.subscriptionId}>{lab.subscriptionName || lab.subscriptionId}</option>}
      </select>{lab.subscriptionId && <span className="field-hint">{lab.subscriptionId}</span>}</label>
        <button className="button small" onClick={() => loadSubs(true)} disabled={!!busy}><Icon name="refresh" size={14} spin={busy === "subs"} />{t("Refresh")}</button></div>}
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
/** Juice Shop's cost (engine/juice.rs MONTHLY_USD, BUSY_MONTHLY_USD). */
const JUICE_MONTHLY_USD = 12;
const JUICE_BUSY_MONTHLY_USD = 40;
/** The Perception scenario's own resources and the CSPM price per resource (engine/scenarios.rs MONTHLY_USD, CSPM_USD). */
const SCENARIO_MONTHLY_USD = 39;
/** The same with the largest server size the app falls back to (engine/scenarios.rs most_usd). */
const SCENARIO_MOST_USD = 129;
const CSPM_USD = "5.11";

/** The IANA zone this computer reports, which the app maps to a Windows ID for a new lab. */
function browserZone(): string | null {
  try { return Intl.DateTimeFormat().resolvedOptions().timeZone ?? null; } catch { return null; }
}

function OptionsPage({ lab, onSaved, onError }: { lab: LabProfile; onSaved: (lab: LabProfile) => void; onError: (value: unknown) => void }) {
  const [options, setOptions] = useState<LabOptions | null>(lab.options);
  const [skus, setSkus] = useState<LicenseSku[] | null>(null);
  const [skuError, setSkuError] = useState<string | null>(null);
  const [personas, setPersonas] = useState<PersonaInfo[]>([]);
  const [zones, setZones] = useState<TimeZoneChoice[]>([]);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    invoke<PersonaInfo[]>("persona_catalog").then(setPersonas).catch(onError);
    invoke<TimeZoneChoice[]>("time_zones").then(setZones).catch(onError);
    // A new lab starts in this computer's time zone; an empty zone (not in
    // the list) makes the user choose one before saving.
    if (!lab.options) invoke<LabOptions>("default_options", { browserZone: browserZone() }).then(setOptions).catch(onError);
    invoke<LicenseSku[]>("list_license_skus", { labId: lab.labId }).then(list => {
      setSkus(list);
      // Only a new lab gets the recommended license: saved options keep
      // their choice, Don't assign licenses included.
      const pick = list.find(item => item.recommended);
      if (pick && !lab.options) setOptions(previous => previous && !previous.licenseSkuId ? { ...previous, licenseSkuId: pick.skuId } : previous);
    }).catch(value => { setSkus([]); setSkuError(String(value)); });
  }, [lab.labId, lab.options, onError]);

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
      <p className="panel-copy">{t("Intune installs both for every user of the VM, the way you would roll them out to real devices, and both start when someone signs in. If Intune has not done it within 10 minutes, the app installs them on the VM itself with Azure Run Command, then checks that they are there and that OpenClaw starts. Defender lists them under Assets > AI agents after someone has signed in to the VM; that can take a few hours.")}</p>
      <span className="field-hint"><T text="Cost: nothing extra. Claude Desktop asks each person to sign in with their own Claude account. OpenClaw runs without an AI model until someone connects one ({command} on the VM). Dehydrate removes the Intune script, and both apps go with the VM." command={<code>openclaw onboard</code>} /></span>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="foundry-agent-service" icon="agent" /><h2>{t("MCP server behind Azure AI Gateway")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.mcpGateway} onChange={event => set("mcpGateway", event.target.checked)} />{t("Run a weather MCP server, publish it through Azure AI Gateway, and give the lab agent its tool")}</label>
      <p className="panel-copy">{t("Optional. MCP (Model Context Protocol) is a standard way to give an AI agent a tool it can call, here a weather lookup. Azure AI Gateway is the checkpoint that decides which agent may call which tool. Leave this off unless you will show agent tool governance.")}</p>
      <p className="panel-copy"><strong>{t("Cost: about US$6 a month for the weather server, which always runs so the agent answers at once. From 1 January 2027, a gateway that passes 10,000 requests in a month also costs US$500 for that month. Remove both with Dehydrate or Save cost when you stop.")}</strong></p>
      <p className="panel-copy">{t("The server has one tool, current weather from Open-Meteo, and runs in an Azure Container App with one copy always on (about US$6 a month), so the agent answers at once in Copilot and Teams. Azure AI Gateway allows only that tool and at most {limit} calls every 5 minutes, about ten questions. The lab's Foundry agent calls it with its own Entra agent identity. Agent 365 lists it once a Global Administrator connects Microsoft Azure under Agents > Settings > Gateways; the app shows you where.", { limit: MCP_CALL_LIMIT })}</p>
      <span className="field-hint">{t("In detail: the weather server is one copy of 0.25 vCPU and 0.5 GiB, always on, at Azure's idle rate. Azure AI Gateway gives 10,000 free requests a month per subscription, counted across all its gateways, and from 1 January 2027 a gateway that passes 10,000 requests in a month costs US$500 for that month. The limit slows a runaway caller but does not cap the month, so remove the gateway with Dehydrate or Save cost when you are not using it; the plan names any other gateway the subscription has. Dehydrate removes the server and the gateway; the Agent 365 connection is tenant-wide and Dehydrate asks about it.")}</span>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="foundry-agent-service" icon="agents" /><h2>{t("Sample agent in Teams and Microsoft 365 Copilot")}</h2></div>
      <p className="panel-copy">{t("Hydrate publishes the lab's Foundry agent to Teams and Microsoft 365 Copilot, so you can chat with it there as well as on Lab overview. By default only you see it, under Agents in Copilot and Apps in Teams, with no approval.")}</p>
      <label className="check-line"><input type="checkbox" checked={!!options.agentOrgShare} onChange={event => set("agentOrgShare", event.target.checked)} />{t("Share the sample agent with your organization: everyone in the tenant, once you approve it in the Microsoft 365 admin center")}</label>
      <span className="field-hint">{t("Cost: nothing extra; each answer uses a fraction of a cent of model tokens. Microsoft offers no way for an app to take a published agent back: Dehydrate deletes the agent so it stops answering, and lists where to remove its entry by hand.")}</span>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="security" icon="shield" /><h2>{t("Pen test web app (OWASP Juice Shop)")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.juiceShop} onChange={event => set("juiceShop", event.target.checked)} />{t("Run OWASP Juice Shop, a web app that is vulnerable on purpose, as the target of Perception's Web App Pen Test Agent")}</label>
      <p className="panel-copy">{t("Optional. Perception's Web App Pen Test Agent tests only web apps on the internet whose host name you control. Juice Shop runs in its own Azure Container Apps environment, the Juice Shop home (resource group rg-e7lab-shared, outside the lab), always on, with no Azure identity and no secrets, so a break-in reaches nothing else of the lab. Dehydrate removes Juice Shop but keeps the home, free while empty, so the next Hydrate brings it back at the same address and your DNS records keep working. Leave this off unless you will run Perception's pen test.")}</p>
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
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="security" icon="pulse" /><h2>{t("Perception scenarios")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.perceptionScenarios} onChange={event => set("perceptionScenarios", event.target.checked)} />{t("Give Perception's playbooks something to find: test alerts, and a few Azure resources set up wrong on purpose")}</label>
      <p className="panel-copy">{t("Optional, for studying and demonstrating Perception. Hydrate builds a small Linux web server, a storage account and a key vault in their own resource group, {group}, set up wrong the way real ones often are: SSH open to the internet, a library with a known critical vulnerability on the server (a file only: nothing runs it), and a managed identity with more rights than it needs that reaches the key vault's secret and a made-up customer export. Only what the subscription's Azure Policy allows is set up; the Perception scenarios page says what was not. It turns on Defender CSPM and Defender for Key Vault on the subscription, then sends test alerts: Defender for Endpoint's detection test on the lab VM and Defender for Cloud's sample alerts. The Perception scenarios page lists Perception's playbooks with what to give each one.", { group: `rg-e7lab-${lab.labId}-scenario` })}</p>
      <p className="panel-copy"><strong>{t("Cost: about US${scenario} a month for the scenario's resources. Defender CSPM adds about US${cspm} a month for each server, storage account and database in the whole subscription, and Defender for Key Vault about US$0.25 a month for each key vault; the plan shows the total for your subscription. Dehydrate and Save cost remove the resources and put both plans back the way they were.", { scenario: SCENARIO_MONTHLY_USD, cspm: CSPM_USD })}</strong></p>
      <span className="field-hint">{t("If Azure has no small server size open to your subscription in the lab's region, the app builds the next size that fits, which can raise the scenario's resources to about US${most} a month. The plan shows the price before anything is built.", { most: SCENARIO_MOST_USD })}</span>
      <span className="field-hint">{t("The web server allows no password and has a key nobody holds, so nobody can sign in to it. The storage container is empty and the key vault holds one made-up secret. Attack paths appear after Defender's first agentless scan, which runs once a day.")}</span>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="cost-budgets" icon="billing" /><h2>{t("Budget")}</h2></div>
      <label className="field">{t("Monthly budget alert (US$)")}<input type="number" min={10} max={5000} value={options.budgetUsd} onChange={event => set("budgetUsd", Number(event.target.value))} />
        <span className="field-hint">{t("An Azure budget on the lab resource group emails you at 50%, 80% and 100%. Budgets notify; they do not stop spending.")}</span></label>
    </section>

    {problems.length > 0 && <div className="notice"><Icon name="info" size={17} /><div>{problems.map(problem => <div key={problem}>{problem}</div>)}</div></div>}
    <div className="form-actions end"><button className="button primary" type="submit" disabled={busy || problems.length > 0}><Icon name={busy ? "refresh" : "arrow"} size={15} spin={busy} />{t("Save and review the plan")}</button></div>
  </form>;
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

function OperationBanner({ operation, step, titles }: { operation: Operation; step: { id: string; since: number } | null; titles: Record<string, string> }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 1000); return () => window.clearInterval(timer); }, []);
  const seconds = Math.max(0, Math.floor((now - Date.parse(operation.startedAt)) / 1000));
  const clock = (value: number) => `${Math.floor(value / 60)}:${String(value % 60).padStart(2, "0")}`;
  const hint = operation.kind === "update" ? t("The app closes and opens again by itself in a moment. Lab runs wait until it is back.")
    : operation.kind === "hydrate" ? t("Building the VM and waiting for Intune can take 30 to 40 minutes. You can switch pages; it keeps running.")
    : operation.kind === "portal" ? t("Sign in to the Defender window if it asks; the app then makes this change.") : t("You can switch pages; it keeps running.");
  const stepSeconds = step ? Math.max(0, Math.floor((now - step.since) / 1000)) : 0;
  const label = tx(operation.label);
  const stepTitle = step && titles[step.id] ? tx(titles[step.id]) : null;
  // The clocks tick every second: only the operation and its step are spoken.
  return <div className="notice running"><span className="orb-mini" aria-hidden="true" /><div>
    <span className="sr-only" role="status">{stepTitle ? t("{operation}. Now: {step}", { operation: label, step: stepTitle }) : label}</span>
    <span aria-hidden="true"><T text="{operation}, {time} so far." operation={<strong>{label}</strong>} time={clock(seconds)} />{stepTitle && <> <T text="Now: {step} ({time})." step={<strong>{stepTitle}</strong>} time={clock(stepSeconds)} /></>}</span> {hint}
  </div></div>;
}

// ------------------------------------------------------------------ overview

/** The portals, in English: translated with t() where they are shown. */
const PORTALS: { name: string; brand: BrandName | null; icon: IconName; url: (lab: LabProfile) => string; text: string }[] = [
  { name: mark("Entra admin center"), brand: "entra-id", icon: "people", url: () => "https://entra.microsoft.com/", text: mark("Lab users, group, roles and access passes") },
  { name: mark("Intune admin center"), brand: "intune", icon: "device", url: () => "https://intune.microsoft.com/", text: mark("The enrolled VM, scripts and policies") },
  { name: mark("Defender portal"), brand: "security", icon: "defender", url: () => "https://security.microsoft.com/", text: mark("Incidents, hunting, Perception and iSOC") },
  { name: mark("Purview portal"), brand: "azure-information-protection", icon: "data", url: () => "https://purview.microsoft.com/", text: mark("DSPM for AI and captured interactions") },
  { name: mark("Global Secure Access"), brand: "entra-global-secure-access", icon: "globe", url: () => "https://entra.microsoft.com/#view/Microsoft_Azure_Network_Access/ForwardingProfile.ReactView", text: mark("Traffic forwarding profiles") },
  { name: mark("Foundry"), brand: "foundry", icon: "agents", url: () => "https://ai.azure.com/", text: mark("The lab project, model and agent") },
  { name: mark("Lab resource group"), brand: "resource-groups", icon: "layers", url: lab => lab.subscriptionId ? `https://portal.azure.com/#@${lab.tenantId || lab.tenant}/resource/subscriptions/${lab.subscriptionId}/resourceGroups/rg-e7lab-${lab.labId}/overview` : "https://portal.azure.com/", text: mark("VM, workspace, Foundry and budget") },
];

/** A VM's power state as Azure reports it, in words of the window's language. */
const POWER_WORDS: Record<string, string> = {
  running: mark("running"), starting: mark("starting"), stopped: mark("stopped"), stopping: mark("stopping"),
  deallocated: mark("deallocated"), deallocating: mark("deallocating"),
};
const powerWord = (power: string) => POWER_WORDS[power] ? t(POWER_WORDS[power]) : power;

function OverviewPage({ lab, signedIn, operator, titles, onError }: { lab: LabProfile; signedIn: boolean; operator: string | null; titles: Record<string, string>; onError: (value: unknown) => void }) {
  const [desktopState, setDesktop] = useState<DesktopAccess | undefined>(undefined);
  const [desktopError, setDesktopError] = useState<string | null>(null);
  const refreshDesktop = useCallback(() => {
    // Read even with the VM option off: a VM from an earlier run still costs money.
    if (!signedIn) return;
    invoke<DesktopAccess>("vm_access", { labId: lab.labId })
      .then(value => { setDesktop(value); setDesktopError(null); })
      .catch(value => setDesktopError(String(value)));
  }, [signedIn, lab.labId]);
  useEffect(() => { refreshDesktop(); const timer = setInterval(refreshDesktop, 30_000); return () => clearInterval(timer); }, [refreshDesktop]);
  const [status, setStatus] = useState<LabStatus | null>(null);
  const [pass, setPass] = useState<{ alias: string; value: string } | null>(null);
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => { invoke<LabStatus>("lab_status", { labId: lab.labId }).then(setStatus).catch(onError); }, [lab.labId, onError]);

  async function issue(alias: string) {
    setBusy(alias); setPass(null); setCopied(false);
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

  // Billing follows the VM's power state; the desktop's own status lags behind it.
  const missing = desktopState?.power === "missing";
  const deleting = desktopState?.power === "deleting";
  // Deallocated: no compute charges. Stopped (shut down from inside Windows):
  // still allocated, so compute still costs money and only Stop the VM ends it.
  const powerState = desktopState?.power ?? "";
  const deallocated = powerState === "deallocated";
  const deallocating = powerState === "deallocating";
  const halted = powerState === "stopped" || powerState === "stopping";
  const stopped = deallocated || deallocating;
  const available = !stopped && !halted && !missing && desktopState?.status === "Available";
  const vmOff = lab.options?.includeVm === false;
  const leftOver = vmOff && desktopState !== undefined && !missing && !deleting;
  const lab1 = status?.personas.find(p => p.alias === "lab-user1");
  return <>
    <Heading kicker={t("Lab {lab}", { lab: lab.labId })} title={t("Your lab at a glance.")} text={t("Sign in as a persona with a Temporary Access Pass, connect to the desktop, and jump straight into each Microsoft portal the lab configured.")} />
    {!signedIn && <NeedSignIn />}

    <section className="portal-grid" aria-label={t("Microsoft portals")}>
      {PORTALS.map(portal => <button key={portal.name} className="portal-tile" onClick={() => openLink(portal.url(lab)).catch(onError)}>
        <BrandChip brand={portal.brand} icon={portal.icon} />
        <span><strong>{t(portal.name)}</strong><small>{t(portal.text)}</small></span>
        <Icon name="external" size={14} />
      </button>)}
    </section>

    {status && <>
      <div className="summary-strip">
        <div className="summary-stat"><BrandIcon name="resource-groups" size={18} /><span><strong>{status.resourceGroup}</strong>{t("Resource group")}</span></div>
        <div className="summary-stat"><BrandIcon name="virtual-machine" size={18} /><span><strong>{status.vmName}</strong>{t("Lab VM")}</span></div>
        <div className="summary-stat"><Icon name="history" size={18} /><span><strong>{status.openChanges}</strong>{t("Recorded changes")}</span></div>
      </div>

      {(!vmOff || leftOver || deleting) && <section className={`panel form-panel desktop-card ${available ? "ok" : stopped ? "stopped" : halted ? "halted" : "wait"}`}>
        <div className="panel-title"><BrandChip brand="azure-virtual-desktop" icon="device" /><h2>{t("Connect to the lab VM")}</h2></div>
        {leftOver && <p className="guide-note" role="note">{deallocated
          ? t("The VM option is off in Lab options, but the VM from an earlier run is still in the lab. Its disk costs money, and so does its compute until it is deallocated: it is deallocated now; remove it with Save cost or Dehydrate.")
          : t("The VM option is off in Lab options, but the VM from an earlier run is still in the lab. Its disk costs money, and so does its compute until it is deallocated: choose Stop the VM below, or remove it with Save cost or Dehydrate.")}</p>}
        <div className="desktop-status" role="status">
          <i className="status-dot" />
          {desktopError && desktopState === undefined ? t("Could not check the desktop: {error}", { error: tx(desktopError) })
            : desktopState === undefined ? t("Checking the desktop…")
            : deleting ? <T text="{host} is being deleted (Save cost or Dehydrate); it disappears within about 15 minutes." host={<strong>{desktopState.host}</strong>} />
            : missing ? t("The lab VM is not built: Save cost or Dehydrate removed it, or Hydrate has not built it yet. Open Hydrate and choose Continue hydrating.")
            : available ? <T text="{host} is ready to connect." host={<strong>{desktopState.host}</strong>} />
            : deallocating ? <T text="{host} is being deallocated: compute charges stop in a minute or two." host={<strong>{desktopState.host}</strong>} />
            : deallocated ? (vmOff ? <T text="{host} is stopped (deallocated), so its compute costs nothing." host={<strong>{desktopState.host}</strong>} />
              : <T text="{host} is stopped (deallocated), so its compute costs nothing. To use it, choose Start the VM, then wait 2 to 3 minutes." host={<strong>{desktopState.host}</strong>} />)
            : halted ? (vmOff ? <T text="{host} was shut down from inside Windows but is still allocated, so its compute still costs money. Choose Stop the VM to stop the charges." host={<strong>{desktopState.host}</strong>} />
              : <T text="{host} was shut down from inside Windows but is still allocated, so its compute still costs money. Choose Stop the VM to stop the charges, or Start the VM to use it again." host={<strong>{desktopState.host}</strong>} />)
            : desktopState.status === "NotRegistered" ? <T text="{host} is {power} but not registered with Azure Virtual Desktop yet. It appears a few minutes after the VM is built." host={<strong>{desktopState.host}</strong>} power={powerWord(desktopState.power)} />
            : <T text="{host} is {power}; Azure Virtual Desktop reports it as {status}. That clears a few minutes after a start or an update; if it stays, stop and start the VM." host={<strong>{desktopState.host}</strong>} power={powerWord(desktopState.power)} status={desktopState.status} />}
        </div>
        <ol className="connect-steps">
          <li>{t("Choose the account.")} <T text="{admin} signs in as a VM administrator." admin={<strong>{t("Your admin account")}{operator ? <> (<code>{operator}</code>)</> : null}</strong>} /> {lab1 && <T text="Lab users sign in as {user1}, {user2} or {endpoint}; get them an access pass below." user1={<code>{lab1.upn}</code>} user2={<code>lab-user2</code>} endpoint={<code>lab-endpoint</code>} />}</li>
          <li>{t("Open the Windows App and sign in with that account. To use a second account, open it in a private browser window.")}</li>
          <li><T text="Choose the {desktop} desktop." desktop={<strong>E7 lab {lab.labId}</strong>} /> {lab.options?.singleSession ? t("One person can be signed in at a time: sign out (not just disconnect) when you're done so the next person can connect.") : t("Up to four people can be signed in at once.")}</li>
        </ol>
        <div className="form-actions">
          <button className="button primary" onClick={() => openLink("https://windows.cloud.microsoft/").catch(onError)}><Icon name="external" size={14} />{t("Open Windows App (web)")}</button>
          <button className="button" onClick={() => power("start").then(refreshDesktop)} disabled={!signedIn || !!busy || missing || deleting || (desktopState !== undefined && !deallocated && powerState !== "stopped")}><Icon name={busy === "start" ? "refresh" : "power"} size={14} spin={busy === "start"} />{t("Start the VM")}</button>
          <button className="button" onClick={() => power("deallocate").then(refreshDesktop)} disabled={!signedIn || !!busy || missing || deleting || stopped}><Icon name={busy === "deallocate" ? "refresh" : "power"} size={14} spin={busy === "deallocate"} />{t("Stop the VM (stops compute charges)")}</button>
        </div>
        <p className="field-hint">{t("Shutting down from inside Windows does not stop the charges; use Stop the VM. The VM also switches itself off every day at {time} ({zone}).", { time: (lab.options?.shutdownTime ?? "1900").replace(/^(\d\d)(\d\d)$/, "$1:$2"), zone: lab.options?.timeZone ?? "" })}</p>
        {note && <div className="field-hint" role="status">{tx(note)}</div>}
      </section>}

      <section className="panel form-panel">
        <div className="panel-title"><BrandChip brand="entra-roles-and-administrators" icon="people" /><h2>{t("Personas")}</h2></div>
        <p className="panel-copy">{t("A Temporary Access Pass lets you sign in as a persona without a password, for up to 8 hours, or less (and for one sign-in) when the tenant's Temporary Access Pass policy says so. It is shown once here and never stored; a copied pass is cleared from the clipboard after a minute.")}</p>
        {pass && <div className="tap-box" role="status"><div><span>{t("Access pass for {user}", { user: pass.alias })}</span><code>{pass.value}</code></div>
          <button className="button small" onClick={() => { void copySecret(pass.value).then(setCopied); }}><Icon name={copied ? "check" : "copy"} size={13} />{copied ? t("Copied") : t("Copy")}</button><button className="button ghost small" onClick={() => setPass(null)}>{t("Hide")}</button></div>}
        <div className="persona-cards">
          {operator && <div className="persona-card you"><div className="persona-avatar">{operator.slice(0, 1).toUpperCase()}</div><div><strong>{t("You (lab operator)")}</strong><code>{operator}</code><span>{t("Global Admin plus Security, Billing, AI and Agent ID Administrator; VM admin and Sentinel Contributor on the lab.")}</span></div></div>}
          {status.personas.map(persona => <div key={persona.alias} className="persona-card"><div className="persona-avatar">{persona.displayName.slice(0, 1).toUpperCase()}</div>
            <div><strong>{tx(persona.displayName)}</strong><code>{persona.upn}</code><span>{tx(persona.purpose)}</span></div>
            {persona.created ? <button className="button small" onClick={() => issue(persona.alias)} disabled={!signedIn || !!busy}><Icon name={busy === persona.alias ? "refresh" : "key"} size={13} spin={busy === persona.alias} />{t("Access pass")}</button> : <span className="field-hint">{t("Not created yet")}</span>}
          </div>)}
        </div>
      </section>

      <TryAgentPanel lab={lab} signedIn={signedIn} steps={status.steps} />

      <PerceptionCostPanel lab={lab} signedIn={signedIn} />

      <section className="check-group"><div className="check-group-title"><Icon name="history" size={15} /><h3>{t("Step history")}</h3><span>{t("{count} steps", { count: status.steps.length })}</span></div>
        {status.steps.map(step => <div key={step.stepId} className="history-row">
          <span className="history-icon">{STEP_BRAND[step.stepId] ? <BrandIcon name={STEP_BRAND[step.stepId]!} size={16} /> : <Icon name="sparkle" size={15} />}</span>
          {blockedReason(step) !== null
            ? <span className="badge state-waiting_for_user">{t("Blocked")}</span>
            : <span className={`badge state-${step.state}`}>{t(stateLabels[step.state])}</span>}<strong>{tx(titles[step.stepId] ?? step.stepId)}</strong><span>{tx(shownMessage(step.message))}</span><span className="timestamp">{readableDate(step.updatedAt)}</span></div>)}
      </section>
    </>}

    <section className="panel form-panel">
      <div className="panel-title"><Icon name="zip" size={19} /><h2>{t("Something went wrong?")}</h2></div>
      <p className="panel-copy">{t("Save diagnostics writes one zip to your Desktop with this lab's step states, its activity log and its settings. It holds no passwords or tokens. Send it to whoever helps you.")}</p>
      <div className="form-actions">
        <button className="button" onClick={saveDiagnostics} disabled={busy === "diagnostics"}><Icon name={busy === "diagnostics" ? "refresh" : "zip"} size={14} spin={busy === "diagnostics"} />{t("Save diagnostics")}</button>
      </div>
      {saved && <div className="field-hint" role="status"><T text="Saved to {file}" file={<code>{saved}</code>} /></div>}
    </section>
  </>;
}

// ------------------------------------------------------------------ dehydrate

/** How a cleanup report line reads: a billing verdict, something kept on purpose, or a note. */
function DehydratePage({ lab, signedIn, operation, otherLabRunning, log, runOperation, report, reportKind, onRemoved, onError, onGo }: {
  lab: LabProfile; signedIn: boolean; operation: Operation | null; otherLabRunning: boolean; log: LogLine[]; report: DehydrateReport | null; reportKind: "dehydrate" | "remove-billable" | null;
  runOperation: (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
  onRemoved: (kept: string) => void; onError: (value: unknown) => void; onGo: () => void;
}) {
  const [entries, setEntries] = useState<JournalEntry[] | null>(null);
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState<"dehydrate" | "remove" | "billable" | null>(null);
  const [billable, setBillable] = useState<BillablePreview | null>(null);
  const [removeLicenses, setRemoveLicenses] = useState(true);
  const [confirmBillable, setConfirmBillable] = useState(false);
  const [logFrom, setLogFrom] = useState<number | null>(null);
  const [tenantWide, setTenantWide] = useState<TenantWideItem[]>([]);
  const [sweep, setSweep] = useState<SweepResult | null>(null);
  const [removed, setRemoved] = useState<SweepResult["report"] | null>(null);
  const [sweeping, setSweeping] = useState<"find" | "remove" | null>(null);
  const [confirmSweep, setConfirmSweep] = useState(false);
  const [confirmSetup, setConfirmSetup] = useState("");
  const [grantsChecked, setGrantsChecked] = useState(false);
  useEffect(() => setGrantsChecked(false), [report]);
  // Why the tenant setup cannot be removed yet (null: it can; undefined: not read yet).
  const [removalBlocker, setRemovalBlocker] = useState<string | null | undefined>(undefined);

  async function findLeftovers() {
    setSweeping("find"); setRemoved(null);
    try { setSweep(await invoke<SweepResult>("sweep_lab", { labId: lab.labId, remove: false, confirmed: false })); } catch (value) { onError(value); }
    setSweeping(null);
  }
  async function removeLeftovers() {
    setSweeping("remove"); setConfirmSweep(false); setLogFrom(Date.now());
    const result = await runOperation(lab.labId, "sweep", () => invoke<SweepResult>("sweep_lab", { labId: lab.labId, remove: true, confirmed: true }));
    if (result.ok) setRemoved((result.value as SweepResult).report ?? null);
    try { setSweep(await invoke<SweepResult>("sweep_lab", { labId: lab.labId, remove: false, confirmed: false })); } catch (value) { onError(value); }
    setSweeping(null);
  }
  const [undo, setUndo] = useState<Record<string, boolean>>({});
  const [others, setOthers] = useState<OtherLabs | null>(null);
  const [lookingForOthers, setLookingForOthers] = useState(false);
  const [confirmOther, setConfirmOther] = useState<Record<string, string>>({});
  const [otherResult, setOtherResult] = useState<{ labId: string; report: DehydrateReport } | null>(null);
  async function findOtherLabs() {
    setLookingForOthers(true);
    try { setOthers(await invoke<OtherLabs>("find_other_labs", { labId: lab.labId })); } catch (value) { onError(value); }
    setLookingForOthers(false);
  }
  async function removeOtherLab(otherLabId: string) {
    setLogFrom(Date.now()); setOtherResult(null);
    const result = await runOperation(lab.labId, "sweep", () => invoke<DehydrateReport>("remove_other_lab", { labId: lab.labId, otherLabId, confirmed: true }));
    if (result.ok) setOtherResult({ labId: otherLabId, report: result.value as DehydrateReport });
    setConfirmOther(previous => ({ ...previous, [otherLabId]: "" }));
    await findOtherLabs();
  }
  // Permissions added in later versions that this tenant's lab app lacks.
  const [gaps, setGaps] = useState<string[]>([]);
  useEffect(() => {
    if (!signedIn) { setGaps([]); return; }
    invoke<string[]>("lab_app_permission_gaps", { labId: lab.labId }).then(setGaps).catch(() => setGaps([]));
  }, [lab.labId, signedIn]);

  const load = useCallback(() => Promise.all([
    invoke<BillablePreview>("billable_preview", { labId: lab.labId }).then(setBillable),
    // The tenant-wide list first records the grants this lab gave on another
    // computer, so the recorded changes are read after it.
    invoke<TenantWideItem[]>("tenant_wide_preview", { labId: lab.labId }).then(items => {
      setTenantWide(items);
      setUndo(previous => Object.fromEntries(items.map(item => [item.stepId, previous[item.stepId] ?? item.defaultUndo])));
    }, onError).then(() => invoke<JournalEntry[]>("dehydrate_preview", { labId: lab.labId })).then(setEntries),
    invoke<string | null>("setup_removal_blocker", { labId: lab.labId }).then(setRemovalBlocker),
  ]).catch(onError), [lab.labId, onError]);
  useEffect(() => { load(); }, [load]);

  async function dehydrate() {
    setBusy("dehydrate"); setLogFrom(Date.now());
    await runOperation(lab.labId, "dehydrate", () => invoke<DehydrateReport>("dehydrate_lab", { labId: lab.labId, undo: tenantWide.filter(item => undo[item.stepId]).map(item => item.stepId) }));
    setBusy(null); setConfirm("");
    await load();
  }

  async function removeBillable() {
    setBusy("billable"); setLogFrom(Date.now());
    await runOperation(lab.labId, "remove-billable", () => invoke<DehydrateReport>("remove_billable", { labId: lab.labId, removeLicenses }));
    setBusy(null); setConfirmBillable(false);
    await load();
  }

  async function removeSetup() {
    setBusy("remove"); setLogFrom(Date.now());
    // A registration left in place (another admin's, or co-owned) is named once the lab is gone.
    try { onRemoved(await invoke<string>("remove_tenant_setup", { labId: lab.labId })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  const locked = !signedIn || !!busy || !!operation;
  const lockReason = !signedIn ? t("Sign in first.") : operation ? t("{operation} is running.", { operation: tx(operation.label) }) : undefined;
  const verdict = report ? cleanupVerdict(report, reportKind) : null;
  const stillBilling = !!report && report.residuals.some(item => residualKind(item) === "bad");
  const unchecked = !!report && report.residuals.some(item => residualKind(item) === "unknown");
  // Removing the setup takes away the access a retry needs.
  const notClean = !!report && report.residuals.some(item => residualKind(item) === "failed" || residualKind(item) === "pending");
  const otherVerdict = otherResult ? cleanupVerdict(otherResult.report, null) : null;
  // Only tenant-wide changes you chose to keep are left on the record.
  const keptOnly = !!entries && entries.length > 0 && removalBlocker === null;
  const perceptionOnly = !!removalBlocker && removalBlocker.startsWith("Perception");
  const kinds = { created: mark("Delete"), patched: mark("Restore setting"), role_assigned: mark("Remove role"), manual: mark("You undo in portal") } as const;
  const lines = logFrom === null ? [] : log.filter(line => line.at >= logFrom);
  return <>
    <Heading kicker={t("Dehydrate lab {lab}", { lab: lab.labId })} title={t(DEHYDRATE_TAGLINE)} text={t("Every change the lab recorded is undone, newest first. Settings you changed by hand since are left alone and listed, so nothing of yours is overwritten.")} />
    <p className="panel-copy chooser"><T text="Done with the lab: {dehydrate}. Pausing it to stop the monthly charges: {save}. Something left from an interrupted run: {leftovers}." dehydrate={<strong>{t("Dehydrate lab")}</strong>} save={<strong>{t("Save cost")}</strong>} leftovers={<strong>{t("Leftovers")}</strong>} /></p>
    {!signedIn && <NeedSignIn onGo={onGo} />}
    {gaps.map((gap, index) => <div key={index} className="notice turn"><Icon name="warning" size={17} /><div>{tx(gap)} <button className="button small ghost" onClick={onGo}>{t("Open Connect")}</button></div></div>)}
    {otherLabRunning && operation && <div className="notice turn"><Icon name="warning" size={17} /><div><T text="Another lab is busy: {operation}. Cleanup here waits until it ends." operation={<strong>{tx(operation.label)}</strong>} /></div></div>}

    {verdict && <section className={`verdict ${verdict.tone}`} role="status">
      <Icon name={verdict.tone === "bad" ? "warning" : verdict.tone === "unknown" ? "help" : "check"} size={22} />
      <div><strong>{verdict.headline}</strong>
        <span>{verdict.detail}</span></div>
    </section>}
    {report && report.residuals.length > 0 && <ul className="residuals">{report.residuals.map((residual, index) => <li key={index} className={`residual ${residualKind(residual)}`}>
      <strong>{tx(residual.label)}</strong> <span>{tx(residual.reason)}</span>
      {residual.portalUrl && <button className="button small ghost" onClick={() => openLink(residual.portalUrl!).catch(onError)}>{t("Open portal")} <Icon name="external" size={12} /></button>}
      {/* Only the grants row: a place that was not searched needs another Dehydrate, not your word. */}
      {residual.label.startsWith(`${UNCHECKED}grants`) && (grantsChecked
        ? <span className="field-hint">{t("Noted: the next Dehydrate no longer asks about these.")}</span>
        : <button className="button small" disabled={!!busy || !!operation} onClick={() => invoke("grants_checked", { labId: lab.labId }).then(() => setGrantsChecked(true), onError)}><Icon name="check" size={12} />{t("I've checked these")}</button>)}
    </li>)}</ul>}

    {lines.length > 0 && <ActivityLog lines={lines} live={!!busy || !!sweeping} title={t("Cleanup log")} />}

    {billable && (billable.items.length > 0 || billable.licensedPersonas > 0) && <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="cost-management" icon="billing" /><h2>{t("Save cost: remove billable resources only")}</h2></div>
      <p className="panel-copy">{t("Deletes what costs money every month and keeps the tenant set up: users, the lab group, roles, policies, the Defender and Intune connections and unified RBAC stay. If you billed Perception pay-as-you-go to the lab resource group, as the guide suggests, that billing ends with the group, and Perception cannot run agents until you set billing up again after the next Hydrate. Hydrate again later to rebuild the deleted parts.")}</p>
      <div className="mini-head"><T text="Will be deleted, saving about {amount}" amount={<strong>{t("US${amount} a month", { amount: billable.monthlyUsd })}</strong>} /></div>
      <ul className="change-list">{billable.items.map((item, index) => <li key={index}>{tx(item.label)}{item.monthlyUsd > 0 && <span className="cost-tag">{t("about US${amount} a month", { amount: item.monthlyUsd })}</span>}</li>)}</ul>
      {billable.licensedPersonas > 0 && <label className="check-field"><input type="checkbox" checked={removeLicenses} onChange={event => setRemoveLicenses(event.target.checked)} />{t("Also take the license back from {count} persona(s); the users stay", { count: billable.licensedPersonas })}</label>}
      <label className="check-field"><input type="checkbox" checked={confirmBillable} onChange={event => setConfirmBillable(event.target.checked)} />{t("I understand the VM, its disks and the Log Analytics data are deleted")}</label>
      <div className="form-actions"><button className="button primary" onClick={removeBillable} disabled={locked || !confirmBillable} title={lockReason}><Icon name={busy === "billable" ? "refresh" : "broom"} size={15} spin={busy === "billable"} />{busy === "billable" ? t("Removing…") : t("Remove billable resources")}</button></div>
    </section>}

    {entries && (entries.length > 0 || signedIn) && <section className="panel form-panel danger">
      <div className="panel-title"><Icon name="undo" size={19} /><h2>{keptOnly ? t("Tenant-wide changes you kept") : entries.length > 0 ? t("Dehydrate this lab") : t("Dehydrate again")}</h2></div>
      {keptOnly
        ? <p className="panel-copy">{t("The lab's own objects are gone. What is left are tenant-wide changes you chose to keep, and they stay as they are. To turn any of them back, choose Undo for it below and Dehydrate lab again. Otherwise you can remove the tenant setup further down.")}</p>
        : entries.length > 0
        ? <p className="panel-copy">{t("Deletes the lab users, group, resource group (VM, network, Log Analytics, Foundry) and role assignments, and restores the tenant settings the lab changed. Licenses the lab borrowed from sample users go back to them. Deleted users and groups are purged so names can be reused. Objects of this lab made on another computer are found by their marker and removed too.")}</p>
        : <p className="panel-copy">{t("This computer has nothing of this lab left on its record: the lab was built on another computer, or what was recorded here is already undone. Dehydrate still finds what carries this lab's marker in the tenant and in Azure (users, group, resource group, policies, scripts), removes it, and checks that nothing billable is left. Other tenant settings changed on another computer are undone from that computer's Dehydrate.")}</p>}
      {entries.length > 0 && <details className="undo-list"><summary>{t("See all {count} recorded changes", { count: entries.length })}</summary>
        {entries.map(entry => <div key={entry.id} className="history-row"><span className={`badge kind-${entry.change.kind}`}>{t(kinds[entry.change.kind])}</span><strong>{tx(entry.change.label)}</strong>
          {entry.change.kind === "manual" && <span>{tx(entry.change.undo_hint)}</span>}<span className="timestamp">{readableDate(entry.createdAt)}</span></div>)}
      </details>}
      {tenantWide.length > 0 && <div className="tenant-wide">
        <div className="mini-head">{t("These changes reach beyond the lab, or are kept for next time. Choose for each.")}</div>
        {tenantWide.map(item => <fieldset key={item.stepId} className="tenant-wide-row">
          <legend><strong>{tx(item.title)}</strong>{item.billing && <span className="badge state-failed">{t("Costs money")}</span>}</legend>
          <p>{tx(item.affects)}</p>
          {item.changes.length > 0 && <details className="undo-list"><summary>{item.stepId === "juice-home" ? t("What Remove removes ({count})", { count: item.changes.length }) : t("What Undo removes ({count})", { count: item.changes.length })}</summary><ul className="change-list">{item.changes.map((change, index) => <li key={index}>{tx(change)}</li>)}</ul></details>}
          <div className="segmented">
            <label className={undo[item.stepId] ? "on" : ""}><input type="radio" name={`undo-${item.stepId}`} checked={undo[item.stepId] === true} onChange={() => setUndo(previous => ({ ...previous, [item.stepId]: true }))} />{item.stepId === "juice-home" ? t("Remove") : t("Undo")}</label>
            <label className={undo[item.stepId] === false ? "on" : ""}><input type="radio" name={`undo-${item.stepId}`} checked={undo[item.stepId] === false} onChange={() => setUndo(previous => ({ ...previous, [item.stepId]: false }))} />{item.stepId === "perception" ? t("Remind me to turn it off") : item.stepId === "juice-home" ? t("Keep for next time") : t("Leave as is")}</label>
          </div>
        </fieldset>)}
      </div>}
      <label className="field"><T text="Type the lab ID {id} to confirm" id={<code>{lab.labId}</code>} /><input value={confirm} onChange={event => setConfirm(event.target.value)} spellCheck={false} autoComplete="off" /></label>
      <div className="form-actions"><button className="button primary danger" onClick={dehydrate} disabled={locked || confirm !== lab.labId} title={lockReason}><Icon name={busy === "dehydrate" ? "refresh" : "undo"} size={15} spin={busy === "dehydrate"} />{busy === "dehydrate" ? t("Dehydrating…") : t("Dehydrate lab")}</button></div>
    </section>}

    <section className="panel form-panel">
      <div className="panel-title"><Icon name="search" size={19} /><h2>{t("Leftovers")}</h2></div>
      <p className="panel-copy">{t("Finds what carries this lab's name or tag but is not in its record, for example from a run that was interrupted: resource groups, Foundry accounts in the recycle bin, the lab group and users, Intune scripts, policies and devices. Nothing is deleted until you confirm.")}</p>
      {sweep && sweep.leftovers.length === 0 && sweep.unchecked.length === 0 && <div className="verdict ok slim"><Icon name="check" size={18} /><div><strong>{t("Nothing left over.")}</strong></div></div>}
      {sweep && sweep.leftovers.length > 0 && <ul className="change-list">{sweep.leftovers.map((item: Leftover, index) => <li key={index}><span className="kind-tag">{tx(item.kind)}</span><strong>{item.name}</strong>{item.billable && <span className="cost-tag">{t("costs money")}</span>}{!item.deleteUrl && !item.held && <span className="field-hint">{t("remove it in the portal")}</span>}</li>)}</ul>}
      {sweep && sweep.unchecked.length > 0 && <div className="notice"><Icon name="help" size={17} /><div><strong>{t("Not checked, so this list may be incomplete:")}</strong><ul>{sweep.unchecked.map((item, index) => <li key={index}>{tx(item)}</li>)}</ul></div></div>}
      {removed && removed.left.length > 0 && <div className="notice error"><Icon name="warning" size={17} /><div><strong>{t("{removed} removed, {left} could not be removed:", { removed: removed.removed.length, left: removed.left.length })}</strong><ul>{removed.left.map(([name, reason], index) => <li key={index}><strong>{name}</strong>: {tx(reason)}</li>)}</ul></div></div>}
      {removed && removed.left.length === 0 && removed.removed.length > 0 && <div className="notice success"><Icon name="check" size={17} /><div>{t("Removed {count} leftover(s).", { count: removed.removed.length })}</div></div>}
      <div className="form-actions">
        <button className="button" onClick={findLeftovers} disabled={!signedIn || !!sweeping || !!busy || !!operation} title={lockReason}><Icon name={sweeping === "find" ? "refresh" : "search"} size={15} spin={sweeping === "find"} />{sweeping === "find" ? t("Looking…") : sweep ? t("Look again") : t("Find leftovers")}</button>
        {sweep && sweep.leftovers.some(item => item.deleteUrl) && (confirmSweep
          ? <><span className="field-hint">{t("Delete {count} item(s) listed above? This cannot be undone.", { count: sweep.leftovers.filter(item => item.deleteUrl).length })}</span>
            <button className="button primary danger" onClick={removeLeftovers} disabled={!signedIn || !!sweeping || !!busy || !!operation}><Icon name="trash" size={15} />{t("Delete them")}</button>
            <button className="button ghost" onClick={() => setConfirmSweep(false)}>{t("Cancel")}</button></>
          : <button className="button danger" onClick={() => setConfirmSweep(true)} disabled={!signedIn || !!sweeping || !!busy || !!operation}><Icon name={sweeping === "remove" ? "refresh" : "trash"} size={15} spin={sweeping === "remove"} />{t("Remove leftovers")}</button>)}
      </div>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><Icon name="search" size={19} /><h2>{t("Other labs in this tenant")}</h2></div>
      <p className="panel-copy">{t("Labs this app made earlier, or that another computer started, found by their lab group, their personas and their tagged Azure resource groups. Removing one deletes what carries its marker, the way Leftovers does for this lab. Tenant settings that lab changed are not undone here; a lab saved on this computer is removed with its own Dehydrate instead.")}</p>
      {others && others.labs.length === 0 && others.unchecked.length === 0 && <div className="verdict ok slim"><Icon name="check" size={18} /><div><strong>{t("No other labs: this is the only one in the tenant.")}</strong></div></div>}
      {others && others.labs.map(other => <div key={other.labId} className="panel-copy">
        <div className="mini-head"><T text="Lab {lab}" lab={<strong>{other.labId}</strong>} /></div>
        <ul className="change-list">{other.seen.map((seen, index) => <li key={index}>{tx(seen)}</li>)}</ul>
        {other.running
          ? <div className="notice turn"><Icon name="warning" size={17} /><div>{sentences(t("In use, so it cannot be removed now."), tx(other.running))}</div></div>
          : <>
            <label className="field"><T text="Type {id} to remove this lab's objects" id={<code>{other.labId}</code>} /><input value={confirmOther[other.labId] ?? ""} onChange={event => setConfirmOther(previous => ({ ...previous, [other.labId]: event.target.value }))} spellCheck={false} autoComplete="off" /></label>
            <div className="form-actions"><button className="button danger" onClick={() => removeOtherLab(other.labId)} disabled={locked || (confirmOther[other.labId] ?? "").trim() !== other.labId} title={lockReason}><Icon name="trash" size={15} />{t("Remove lab {lab}'s objects", { lab: other.labId })}</button></div>
          </>}
      </div>)}
      {otherResult && otherVerdict && <section className={`verdict ${otherVerdict.tone} slim`} role="status">
        <Icon name={otherVerdict.tone === "bad" ? "warning" : otherVerdict.tone === "unknown" ? "help" : "check"} size={18} />
        <div><strong>{t("Lab {lab}: {verdict}", { lab: otherResult.labId, verdict: otherVerdict.tone === "ok" ? t("Clean: its objects are removed.") : otherVerdict.headline })}</strong><span>{t("{count} item(s) removed.", { count: otherResult.report.removed.length })}</span></div>
      </section>}
      {otherResult && otherResult.report.residuals.length > 0 && <ul className="residuals">{otherResult.report.residuals.map((residual, index) => <li key={index} className={`residual ${residualKind(residual)}`}>
        <strong>{tx(residual.label)}</strong> <span>{tx(residual.reason)}</span>
      </li>)}</ul>}
      {others && others.unchecked.length > 0 && <div className="notice"><Icon name="help" size={17} /><div><strong>{t("Not checked, so this list may be incomplete:")}</strong><ul>{others.unchecked.map((item, index) => <li key={index}>{tx(item)}</li>)}</ul></div></div>}
      <div className="form-actions"><button className="button" onClick={findOtherLabs} disabled={locked || lookingForOthers} title={lockReason}><Icon name={lookingForOthers ? "refresh" : "search"} size={15} spin={lookingForOthers} />{lookingForOthers ? t("Looking…") : others ? t("Look again") : t("Look for other labs")}</button></div>
    </section>

    {entries && (entries.length === 0 || keptOnly || perceptionOnly) && <section className="panel form-panel">
      <div className="panel-title"><Icon name="trash" size={19} /><h2>{t("Remove the tenant setup")}</h2></div>
      <p className="panel-copy">{sentences(keptOnly
        ? t("Nothing of this lab is left apart from the tenant-wide changes you kept. Those stay in the tenant, and stay on this computer's record: they come back to this list if you set the tenant up again for this lab.")
        : t("This computer has no recorded changes of this lab left."), t("Once Dehydrate ends Clean, finish a full teardown by removing the small sign-in app (the app registration) this tool created in the tenant. This also signs you out of this lab on every computer, and any other lab using the same tenant setup stops working until you set it up again. Your browser opens a Microsoft sign-in: sign in as a Global Administrator of the lab tenant."))}</p>
      {perceptionOnly && <div className="notice turn"><Icon name="warning" size={17} /><div>{tx(removalBlocker)}</div></div>}
      {(stillBilling || unchecked || notClean) && <div className="notice turn"><Icon name="warning" size={17} /><div>{t("Removing the setup also removes the app's access to check the bill and to Dehydrate again. Clear the items above first.")}</div></div>}
      <label className="field"><T text="Type {word} to confirm" word={<code>remove</code>} /><input value={confirmSetup} onChange={event => setConfirmSetup(event.target.value)} spellCheck={false} autoComplete="off" /></label>
      <div className="form-actions"><button className="button danger" onClick={removeSetup} disabled={!desktop || !!busy || !!operation || perceptionOnly || stillBilling || unchecked || notClean || confirmSetup.trim().toLowerCase() !== "remove"}><Icon name={busy === "remove" ? "refresh" : "trash"} size={15} spin={busy === "remove"} />{t("Remove tenant setup and forget this lab")}</button></div>
    </section>}
  </>;
}
