import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type MutableRefObject, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useEvent } from "./events";
import { checkNote, clock, fillGuide, fillValue, isLeftBehind, leftBehind, juiceHostName, juiceWafHostName, minutesText, monthlyUsdText, remainingCost, runHeadline, runLooksBack, runStatus, settleInterrupted, shownMessage, stepStatus, tenantQuestion, typicalMinutes, keepNewer, type CommandResult, type RunStatus, type StepStatus } from "./lab-view";
import { areaOf, areaProgress, groupByJourney, journeyOrder, journeyArea } from "./journey";
import { AREA_BRAND, BrandIcon } from "./brand/icons";
import { BorrowLicenses } from "./components/BorrowLicenses";
import { TenantDialog } from "./components/TenantDialog";
import { ChangeSummary } from "./components/ChangeSummary";
import { DnsRecords } from "./components/DnsRecords";
import { JourneyRail } from "./components/JourneyRail";
import { ScenarioTreeLoader } from "./components/ScenarioTree";
import { StepIcon } from "./components/StepIcon";
import { Icon, copyText, errorText, openLink, type IconName } from "./ui";
import { dateLocale, mark, sentences, t, tx } from "./i18n";
import { useConfirmFocus } from "./confirm-focus";
import type { HuntingQuery, LabProfile, LogLine, Operation, PlanProgress, PlannedStep, StepState, StepUpdate } from "./types";

const IN_APP_PORTAL_STEPS = ["defender-intune", "defender-portal", "defender-urbac"];
/** Where the ready-made queries are pasted. */
const ADVANCED_HUNTING = "https://security.microsoft.com/v2/advanced-hunting";
/** A plan read this recently is shown again without asking the tenant. */
const PLAN_FRESH_MS = 5 * 60_000;
/** This many automatic portal-step checks in a row that could not look: the countdown stops and says why. */
const AUTO_CHECK_FAILURES = 3;

export interface CachedPlan { plan: PlannedStep[]; at: number }

/** Said under a failure: what Save diagnostics does and when to use it. */
const DIAGNOSTICS_HINT = mark("Still failing with the same message? Choose Save diagnostics: it writes one zip to your Desktop, with no passwords or tokens, to send to whoever helps you.");

interface Props {
  lab: LabProfile;
  operation: Operation | null;
  log: LogLine[];
  stepStarted: Record<string, number>;
  cached: CachedPlan | null;
  /** Keeps the plan just read for this lab. The same function on every render: the automatic checks start over when it changes. */
  onPlan: (labId: string, plan: CachedPlan) => void;
  onDone: () => void;
  /** Opens the Dehydrate page, where what an option left in the lab is removed. */
  onDehydrate: () => void;
  onError: (value: unknown) => void;
  /** Runs a long operation so the app can tell its outcome from the command result. */
  runOperation: (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
  /** The lab's options changed here (the Perception token box). */
  onLabSaved: (lab: LabProfile) => void;
  /** Opens a playbook on the Perception scenarios page (the scenario tree's chips). */
  onPlaybook?: (name: string) => void;
}

/** Hydrate: the journey, one mission deck that always says what is happening, a live log, and the steps by area. */
export function HydratePage({ lab, operation, log, stepStarted, cached, onPlan, onDone, onDehydrate, onError, runOperation, onLabSaved, onPlaybook }: Props) {
  const [rawPlan, setPlan] = useState<PlannedStep[] | null>(cached?.plan ?? null);
  const [readAt, setReadAt] = useState<number>(cached?.at ?? 0);
  const [live, setLive] = useState<Record<string, { state: StepState; message: string }>>({});
  const [busy, setBusy] = useState<string | null>(null);
  // The step whose Check now or I've done it is in flight: apart from busy, which a Hydrate holds for its whole run.
  const [checkingStep, setCheckingStep] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const [progress, setProgress] = useState<PlanProgress | null>(null);
  // A message from the app's engine (English, shown translated), or where diagnostics were saved.
  const [note, setNote] = useState<{ text: string; file?: string } | null>(null);
  const [planError, setPlanError] = useState<string | null>(null);
  const [checks, setChecks] = useState<Record<string, number>>({});
  const [now, setNow] = useState(() => Date.now());
  const running = operation && operation.labId === lab.labId ? operation : null;
  const otherLab = operation && operation.labId !== lab.labId ? operation : null;
  const locked = !!operation || !!busy || !!checkingStep || reading;
  // A Hydrate of this lab leaves portal steps to you and goes on: Check now and I've done it work beside it, on the steps it has left to you.
  const hydrating = busy === "hydrate" || running?.kind === "hydrate";
  // Only a Hydrate looks back at the steps left to you. A scenario action runs under the same kind, builds its one step and ends: the note under a waiting step promises no check by the run then.
  const looksBack = busy === "hydrate" || runLooksBack(running);
  // Any other operation holds this page back: it does not check a waiting step until that ends, and the engine refuses a check beside an operation this app runs.
  const held = !!operation && !looksBack;
  // A Hydrate in another app window or on the command line looks back too, but a check from this window cannot go in beside it.
  const checkLocked = (!!busy && !hydrating) || !!checkingStep || reading || held || running?.where === "elsewhere";
  // Read when a check ends, not when it was pressed: a run may have ended meanwhile.
  const runningNow = useRef(running);
  runningNow.current = running;
  const rows = useRef<Record<string, HTMLDivElement | null>>({});
  const areas = useRef<Record<string, HTMLElement | null>>({});
  // A background check in flight; a button press waits for it instead of colliding with it.
  const checking = useRef<Promise<unknown> | null>(null);

  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 1000); return () => window.clearInterval(timer); }, []);
  // When each live update arrived, so a plan read keeps updates newer than itself.
  const liveAt = useRef<Record<string, number>>({});
  useEvent<StepUpdate>("lab-progress", useCallback(update => {
    liveAt.current[update.stepId] = Date.now();
    setLive(previous => ({ ...previous, [update.stepId]: { state: update.state, message: update.message } }));
  }, []));
  // What a running step says it is doing (waiting for Azure, a certificate, a VM)
  // replaces its "Applying…", so the deck and the step say it too, not only the log.
  useEvent<{ stepId: string; message: string }>("lab-activity", useCallback(note => {
    if (!note.stepId) return;
    setLive(previous => {
      if (previous[note.stepId]?.state !== "running") return previous;
      liveAt.current[note.stepId] = Date.now();
      return { ...previous, [note.stepId]: { state: "running", message: note.message } };
    });
  }, []));
  useEvent<PlanProgress>("plan-progress", useCallback(update => setProgress(update), []));

  // The page is made again when the lab changes (a Hydrate after a full
  // Dehydrate builds the lab under a new id): what the old page still
  // awaits must not read the plan of a lab that is no more.
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const loadPlan = useCallback(async () => {
    if (!mounted.current) return;
    setReading(true); setProgress(null); setPlanError(null);
    const started = Date.now();
    try {
      const plan = await invoke<PlannedStep[]>("plan_lab", { labId: lab.labId });
      setPlan(plan); setReadAt(Date.now()); onPlan(lab.labId, { plan, at: Date.now() });
      // Keep what a running operation reported while the plan was being read.
      setLive(previous => keepNewer(previous, liveAt.current, started));
    }
    catch (value) { setPlanError(String(value)); onError(value); }
    finally { setReading(false); }
  }, [lab.labId, onError, onPlan]);

  // Read the tenant when the page opens, unless it was read a moment ago and nothing runs.
  useEffect(() => {
    if (cached && !running && Date.now() - cached.at < PLAN_FRESH_MS) return;
    loadPlan();
    // Only on opening the page for this lab.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lab.labId]);

  // When an operation ends (started here or elsewhere), show the tenant as it is now.
  const runningKind = running?.kind ?? null;
  const previousKind = useRef<string | null>(runningKind);
  useEffect(() => {
    // A check in flight reads the plan itself when it ends.
    if (previousKind.current && !runningKind && !busy && !checkingStep) loadPlan();
    previousKind.current = runningKind;
  }, [runningKind, busy, checkingStep, loadPlan]);

  async function hydrate(costUsd: number) {
    setBusy("hydrate"); setNote(null);
    await checking.current?.catch(() => undefined);
    await runOperation(lab.labId, "hydrate", () => invoke("hydrate_lab", { labId: lab.labId, costAcceptedUsd: costUsd }));
    setBusy(null);
    await loadPlan();
  }

  async function runInPortal(stepId: string) {
    setBusy(stepId); setNote(null);
    await checking.current?.catch(() => undefined);
    const result = await runOperation(lab.labId, "portal", () => invoke<string>("run_in_portal", { labId: lab.labId, stepId }));
    if (result.ok && typeof result.value === "string") setNote({ text: result.value });
    setBusy(null);
    await loadPlan();
  }

  /** Borrow licenses on the Licenses step: the lenders are saved with the lab's options, then the plan is read again. */
  async function saveLenders(ids: string[]) {
    if (!lab.options) return;
    onLabSaved(await invoke<LabProfile>("save_options", { labId: lab.labId, options: { ...lab.options, licenseLenders: ids } }));
    await loadPlan();
  }

  /** The Perception token box: saved with the lab's options, then the records are read again. */
  /** Saves Perception's token for Juice Shop's host name, or for the one behind WAF. */
  async function saveToken(token: string, field: "juiceToken" | "juiceWafToken") {
    if (!lab.options) return;
    onLabSaved(await invoke<LabProfile>("save_options", { labId: lab.labId, options: { ...lab.options, [field]: token } }));
    await loadPlan();
  }

  async function verify(stepId: string) {
    setCheckingStep(stepId);
    await checking.current?.catch(() => undefined);
    try {
      // The button reads "I've done it" only on steps Microsoft offers no way to check.
      const done = plan?.find(step => step.info.id === stepId)?.selfAttested ?? false;
      const ok = await invoke<boolean>("verify_guided", { labId: lab.labId, stepId, done });
      // Not there yet is an answer, not an error: say it next to the button.
      if (!ok) setChecks(previous => ({ ...previous, [stepId]: Date.now() }));
      else setChecks(previous => { const next = { ...previous }; delete next[stepId]; return next; });
    } catch (value) { onError(value); }
    setCheckingStep(null);
    // During a run the step's new state arrives with the run's progress; the tenant is read when the run ends.
    if (!runningNow.current) await loadPlan();
  }

  // With nothing running, a step the journal left "running" was interrupted: show it as failed.
  const active = !!running || !!busy || !!checkingStep;
  const { plan, states } = useMemo(() => {
    const liveStates: Record<string, StepState> = Object.fromEntries(Object.entries(live).map(([id, value]) => [id, value.state]));
    if (!rawPlan || active) return { plan: rawPlan, states: liveStates };
    const settled = settleInterrupted(rawPlan, liveStates);
    return { plan: settled.plan, states: settled.live };
  }, [rawPlan, live, active]);
  const run = runStatus(plan, states, running, planError);
  const journey = useMemo(() => areaProgress(plan, states, run), [plan, states, run]);

  // Every way to start a hydrate goes through this gate: recurring Azure billing starts only after the user has seen the amount.
  const [confirmCost, setConfirmCost] = useState(false);
  const deck = useRef<HTMLElement | null>(null);
  const cost = plan ? remainingCost(plan, states) : { steps: [], total: 0 };
  // In a tenant that looks like a production one, the tenant comes first: what the app saw, what would change, and your choice.
  const [askTenant, setAskTenant] = useState(false);
  const question = tenantQuestion(plan);
  const passCost = () => {
    if (cost.total > 0) { setConfirmCost(true); return; }
    hydrate(0);
  };
  const startHydrate = () => {
    if (question && lab.options?.labTenant !== question.domain) { setAskTenant(true); return; }
    passCost();
  };
  const goOnInTenant = async (domain: string) => {
    if (!lab.options) return;
    onLabSaved(await invoke<LabProfile>("save_options", { labId: lab.labId, options: { ...lab.options, labTenant: domain } }));
    setAskTenant(false);
    passCost();
  };
  const confirmHydrate = () => { setConfirmCost(false); hydrate(cost.total); };

  // Portal steps the app can observe are checked every 20 seconds while nothing else runs.
  const watched = (plan ?? []).filter(step => !step.selfAttested && stepStatus(step, states) === "waiting").map(step => step.info.id).join(",");
  const [nextCheck, setNextCheck] = useState(0);
  // Why the last automatic check could not look (a sign-in Microsoft asks for
  // again, no network, the lab busy elsewhere): "not done yet" is not the same.
  const [checkError, setCheckError] = useState<string | null>(null);
  useEffect(() => {
    if (!watched || locked) return;
    setNextCheck(Date.now() + 20000);
    setCheckError(null);
    let failures = 0;
    // A check still in flight when this effect is replaced (the plan read
    // again, another step done) answers to nobody: the new effect has its
    // own countdown and count, and a late answer must not blank them.
    let current = true;
    const timer = window.setInterval(() => {
      if (checking.current) { setNextCheck(Date.now() + 20000); return; }
      // Failing the same way every 20 seconds helps nobody: stop counting
      // down and say so. Check now, or any change on the page, starts it again.
      if (failures >= AUTO_CHECK_FAILURES) { setNextCheck(0); window.clearInterval(timer); return; }
      setNextCheck(Date.now() + 20000);
      const tick = (async () => {
        let failed: string | null = null;
        for (const stepId of watched.split(",")) {
          try {
            if (await invoke<boolean>("verify_guided", { labId: lab.labId, stepId, done: false, automatic: true })) { if (current) setCheckError(null); await loadPlan(); return; }
          } catch (value) { failed = String(value); }
        }
        if (!current) return;
        failures = failed ? failures + 1 : 0;
        setCheckError(failed);
        // The countdown ends when the last failure is known, not 20 seconds later.
        if (failures >= AUTO_CHECK_FAILURES) { setNextCheck(0); window.clearInterval(timer); }
      })();
      checking.current = tick.finally(() => { checking.current = null; });
    }, 20000);
    return () => { current = false; window.clearInterval(timer); };
  }, [watched, locked, lab.labId, loadPlan]);

  // Keep the step that matters in view as the run moves on.
  // The page opens at the top (journey and deck); after that, follow the run as it moves on.
  const focusId = run.step?.info.id ?? null;
  const lastFocus = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    // The first step seen after the plan loads is where the page opened: don't scroll to it.
    const first = !lastFocus.current;
    const moved = focusId !== lastFocus.current;
    if (focusId) lastFocus.current = focusId;
    if (first || !moved || !focusId || run.kind === "ready") return;
    rows.current[focusId]?.scrollIntoView({ behavior: "smooth", block: "nearest" });
  }, [focusId, run.kind]);

  const jump = (id: string) => rows.current[id]?.scrollIntoView({ behavior: "smooth", block: "center" });
  const jumpArea = (id: string) => areas.current[id]?.scrollIntoView({ behavior: "smooth", block: "start" });

  async function saveDiagnostics() {
    setBusy("diagnostics");
    try { setNote({ text: "", file: await invoke<string>("save_diagnostics", { labId: lab.labId }) }); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  return <>
    <JourneyRail areas={journey} onSelect={item => item.area.id === "isoc" ? jumpArea("isoc") : item.focus ? jump(item.focus) : jumpArea(item.area.id)} />
    <RunDeck deckRef={deck} cost={cost} run={run} plan={plan} states={states} live={live} operation={running} otherLab={otherLab} progress={progress} reading={reading} log={log} planError={planError} onRecheck={loadPlan}
      stepStarted={stepStarted} now={now} busy={busy} locked={locked} nextCheck={watched && !locked ? nextCheck : 0} checkError={watched && !locked ? checkError : null} readAt={readAt}
      onHydrate={startHydrate} onPortal={runInPortal} onJump={jump} onDone={onDone} onDiagnostics={saveDiagnostics} />
    {plan && !running && !busy && !reading && <ChangeSummary plan={plan} states={states} lab={lab} cost={cost} minutes={run.remaining} readAt={readAt} now={now} onJump={jump} />}
    {askTenant && question && <TenantDialog question={question} plan={plan ?? []} states={states} locked={locked} onCancel={() => setAskTenant(false)} onConfirm={goOnInTenant} onError={value => { setAskTenant(false); onError(value); }} />}
    {confirmCost && <CostDialog cost={cost} locked={locked} onCancel={() => setConfirmCost(false)} onConfirm={confirmHydrate} />}
    {note && <div className="notice success" role="status"><Icon name="check" size={17} /><div>{note.file ? t("Diagnostics saved: {file}", { file: note.file }) : tx(note.text)}</div></div>}
    <ActivityLog lines={log} live={!!running} />
    {plan && <Timeline plan={plan} states={states} live={live} lab={lab} run={run} rows={rows} areas={areas} stepStarted={stepStarted} now={now} checks={checks}
      busy={busy} locked={locked} hydrating={looksBack} held={held} checkLocked={checkLocked} checking={checkingStep} reading={reading} journey={journey} onHydrate={startHydrate} onRecheck={loadPlan} onPortal={runInPortal} onVerify={verify} onError={onError} onDiagnostics={saveDiagnostics} onDehydrate={onDehydrate} onSaveToken={saveToken} onSaveLenders={saveLenders} onPlaybook={onPlaybook} />}
  </>;
}

// ------------------------------------------------------------------ cost confirmation

function CostDialog({ cost, locked, onCancel, onConfirm }: { cost: { steps: { title: string; usd: number }[]; total: number }; locked: boolean; onCancel: () => void; onConfirm: () => void }) {
  const dialog = useRef<HTMLDialogElement | null>(null);
  const start = useRef<HTMLButtonElement | null>(null);
  useEffect(() => {
    const element = dialog.current;
    const opener = document.activeElement as HTMLElement | null;
    if (element && !element.open) element.showModal?.();
    start.current?.focus();
    return () => { opener?.focus?.(); };
  }, []);
  return <dialog ref={dialog} className="cost-dialog" aria-labelledby="cost-title" onCancel={event => { event.preventDefault(); onCancel(); }}>
    <div className="cost-head"><span className="cost-icon"><Icon name="billing" size={22} /></span>
      <div><h2 id="cost-title">{t("This run starts about US${amount} a month in Azure charges", { amount: cost.total })}</h2>
        <p>{t("They run until you choose Dehydrate or Save cost. Licenses and Perception usage are not included.")}</p></div></div>
    <ul className="cost-lines">{cost.steps.map(item => <li key={item.title}><span>{tx(item.title)}</span><strong>{t("US${amount} a month", { amount: item.usd })}</strong></li>)}</ul>
    <div className="dialog-actions">
      <button className="button ghost" onClick={onCancel}>{t("Cancel")}</button>
      <button ref={start} className="button primary" onClick={onConfirm} disabled={locked}><Icon name="play" size={15} />{t("Start, {cost}", { cost: monthlyUsdText(cost.total) })}</button>
    </div>
  </dialog>;
}

// ------------------------------------------------------------------ mission deck

const ORB: Record<RunStatus["kind"], IconName> = {
  reading: "search", error: "warning", ready: "rocket", blocked: "hand", portal: "hand", cleanup: "broom",
  running: "pulse", microsoft: "hourglass", turn: "hand", failed: "warning", done: "check",
};

/** A step's status in a word: translate with t() where it is shown. */
const STATUS_TEXT: Record<StepStatus, string> = { done: mark("Done"), running: mark("Working"), waiting: mark("Your turn"), failed: mark("Failed"), blocked: mark("Blocked"), todo: mark("To do") };
/** A step Lab options turned off whose earlier build is still in the lab (lab-view isLeftBehind). */
const LEFT_TEXT = mark("Off, still in the lab");

export function RunDeck(props: {
  run: RunStatus; plan: PlannedStep[] | null; states: Record<string, StepState>; live: Record<string, { state: StepState; message: string }>;
  operation: Operation | null; otherLab: Operation | null; progress: PlanProgress | null; reading: boolean; log: LogLine[]; stepStarted: Record<string, number>; now: number;
  busy: string | null; locked: boolean; nextCheck: number; planError: string | null; readAt: number; onRecheck: () => void;
  /** Why the last automatic check of a portal step could not look, if it could not. */
  checkError?: string | null;
  deckRef: MutableRefObject<HTMLElement | null>; cost: { steps: { title: string; usd: number }[]; total: number };
  /** Starts a hydrate through the cost gate. */
  onHydrate: () => void; onPortal: (stepId: string) => void; onJump: (stepId: string) => void; onDone: () => void;
  /** Writes the diagnostics zip and says where. */
  onDiagnostics: () => void;
}) {
  const { run, plan, states, live, operation, otherLab, progress, log, stepStarted, now, busy, locked, nextCheck, cost } = props;
  const step = run.step;
  const title = tx(step?.info.title ?? "");
  const lastLine = [...log].reverse().find(line => line.level === "wait" || line.level === "info")?.text;
  const stepSeconds = step && stepStarted[step.info.id] ? (now - stepStarted[step.info.id]) / 1000 : 0;
  const runSeconds = operation ? (now - Date.parse(operation.startedAt)) / 1000 : 0;
  const usual = step ? typicalMinutes(step.info.id) : [0, 0] as [number, number];
  const stepMessage = live[step?.info.id ?? ""]?.message ?? "";

  let headline = runHeadline(run, operation?.label ?? null, stepMessage);
  let detail = "";
  let countdown = "";
  let checkFailed = "";
  let action: ReactNode = null;
  let kind: string = run.kind;
  switch (run.kind) {
    case "reading":
      detail = progress ? t("{checked} of {total} steps checked. Nothing changes while the app reads.", { checked: progress.checked, total: progress.total }) : t("Nothing changes while the app reads.");
      break;
    case "ready":
      detail = t("{left} of {total} steps left, usually {time}. First: {step}.", { left: run.total - run.done, total: run.total, time: minutesText(run.remaining), step: title });
      if (tenantQuestion(plan)) detail = sentences(detail, t("This may be a production tenant, so the app asks you before it changes anything."));
      if (cost.total > 0) detail = sentences(detail, t("Adds {cost} in Azure charges.", { cost: monthlyUsdText(cost.total) }));
      action = <button className="button primary hero" onClick={props.onHydrate} disabled={locked}><Icon name="play" size={16} />{run.done === 0 ? t("Hydrate lab") : t("Continue hydrating")}</button>;
      break;
    case "error":
      detail = tx(props.planError ?? "");
      action = <button className="button primary" onClick={props.onRecheck}><Icon name="refresh" size={15} />{t("Re-check")}</button>;
      break;
    case "blocked":
      detail = tx(step?.inspection.status === "blocked" ? step.inspection.reason : step?.message ?? "");
      if (run.canContinue) detail = sentences(detail, t("The other steps can be built now; this one, and the steps that need it, wait until it is fixed."));
      action = <>
        {run.canContinue && <button className="button primary" onClick={props.onHydrate} disabled={locked}><Icon name="play" size={15} />{run.done === 0 ? t("Hydrate the rest") : t("Continue hydrating")}</button>}
        <button className={run.canContinue ? "button" : "button primary"} onClick={props.onRecheck} disabled={locked}><Icon name="refresh" size={15} />{t("Re-check")}</button>
      </>;
      break;
    case "portal":
      detail = stepMessage ? tx(stepMessage)
        : title ? t("The app is waiting for you to sign in there to finish: {step}. It gives up after 5 minutes.", { step: title })
        : t("The app is waiting for you to sign in there. It gives up after 5 minutes.");
      break;
    case "cleanup":
      detail = lastLine ? tx(lastLine) : t("Removing what the lab created.");
      break;
    case "running":
      detail = sentences((stepMessage || lastLine) ? tx(stepMessage || lastLine) : t("Working…"),
        t("{done} of {total} steps done, usually {time} left. You can switch pages; keep the app open and the computer awake until it ends.", { done: run.done, total: run.total, time: minutesText(run.remaining) }));
      break;
    case "microsoft":
      detail = sentences(lastLine ? tx(lastLine) : t("Microsoft is working on it."),
        t("{done} of {total} steps done, usually {time} left. You can switch pages; keep the app open and the computer awake until it ends.", { done: run.done, total: run.total, time: minutesText(run.remaining) }));
      break;
    case "turn": {
      const inApp = !!step && IN_APP_PORTAL_STEPS.includes(step.info.id);
      const why = tx(step?.message || live[step?.info.id ?? ""]?.message || "");
      detail = inApp ? sentences(why, t("The app can do this in its own Defender window. Sign in there once."))
        : why || t("One change in the Microsoft portal; the steps are below.");
      // Ticks every second, so it stays out of the spoken status.
      if (!inApp && nextCheck && !step?.selfAttested) countdown = t("The app checks again in {seconds} s.", { seconds: Math.max(0, Math.ceil((nextCheck - now) / 1000)) });
      // A check that could not look is said: the step is not simply "not done yet".
      if (!inApp && props.checkError && !step?.selfAttested) {
        checkFailed = nextCheck ? t("The last automatic check could not look: {error}", { error: tx(props.checkError) })
          : t("The automatic checks stopped after {count} in a row could not look: {error} Choose Check now on the step below once that is fixed.", { count: AUTO_CHECK_FAILURES, error: tx(props.checkError) });
      }
      // A step the app builds that handed you a task: once it is done, Continue hydrating carries on.
      const appBuilt = !!step && step.info.mode !== "guided";
      // Other steps can be built while this one waits for you.
      const others = !appBuilt && !!run.canContinue;
      if (others) detail = sentences(detail, t("Other steps can be built meanwhile: choose Continue hydrating. This one stays your turn."));
      const continueButton = (appBuilt || others) && <button className={inApp || others ? "button" : "button primary"} onClick={props.onHydrate} disabled={locked} title={others ? t("Builds the steps that do not wait for this one") : t("Checks this step and carries on with the rest")}><Icon name="play" size={15} />{t("Continue hydrating")}</button>;
      action = inApp && step
        ? <>
          <button className="button primary" onClick={() => props.onPortal(step.info.id)} disabled={locked}><Icon name={busy === step.info.id ? "refresh" : "play"} size={15} spin={busy === step.info.id} />{busy === step.info.id ? t("Working in Defender…") : t("Do it for me")}</button>
          {continueButton}
        </>
        : <>
          <button className={appBuilt ? "button" : "button primary"} onClick={() => step && props.onJump(step.info.id)}><Icon name="hand" size={15} />{t("Show me what to do")}</button>
          {continueButton}
        </>;
      break;
    }
    case "failed":
      const failure = step?.message || live[step?.info.id ?? ""]?.message;
      detail = sentences(failure ? tx(failure) : t("This step failed."), t("Continue hydrating re-checks it and carries on with the rest."), t(DIAGNOSTICS_HINT));
      action = <>
        <button className="button primary" onClick={props.onHydrate} disabled={locked} title={t("Runs the lab from where it stopped: re-checks every step and carries on")}><Icon name="play" size={15} />{t("Continue hydrating")}</button>
        <button className="button" onClick={props.onDiagnostics} disabled={!!busy}><Icon name="zip" size={15} />{t("Save diagnostics")}</button>
      </>;
      break;
    case "done":
      detail = t("All {total} steps are in place. From identity to iSOC, your lab is live.", { total: run.total });
      action = <button className="button primary" onClick={props.onDone}><Icon name="arrow" size={15} />{t("Open lab overview")}</button>;
      break;
  }
  // Another lab on this PC is busy: this lab's buttons wait for it, and the deck says so.
  if (otherLab && run.kind !== "running") {
    kind = "other";
    if (otherLab.kind === "update") {
      // An app update belongs to no lab: there is no other Hydrate page to watch.
      headline = t("The app is updating");
      detail = t("{operation}. The app closes and opens again by itself in a moment; this lab's buttons unlock when it is back.", { operation: tx(otherLab.label) });
    } else {
      headline = t("Another lab is busy");
      detail = t("{operation}. This lab's buttons unlock when it ends; you can watch it on that lab's Hydrate page.", { operation: tx(otherLab.label) });
    }
    action = null;
  }

  const ordered = plan ? journeyOrder(plan) : [];
  const counts = plan ? countByStatus(plan, states) : null;
  // Off in Lab options, but an earlier run's build is still in the lab: done for a run, not for the user.
  const left = ordered.filter(item => isLeftBehind(item) && stepStatus(item, states) === "done");
  const area = step ? areaOf(step.info.id) : null;
  const tone = { "--c": area ? `var(--j-${area})` : "var(--accent)" } as CSSProperties;
  const ago = props.readAt ? Math.max(0, Math.round((now - props.readAt) / 60000)) : 0;
  return <section ref={props.deckRef} className={`deck deck-${kind}`} style={tone}>
    <div className="deck-head">
      <span className="deck-orb" aria-hidden="true"><span className="orb-ring" /><span className="orb-core"><Icon name={kind === "other" ? "hourglass" : ORB[run.kind]} size={24} spin={run.kind === "reading"} /></span></span>
      <div className="deck-text">
        <div aria-live="polite" aria-atomic="true">
          {area && run.kind !== "done" && run.kind !== "ready" && kind !== "other" && <span className="deck-area">{t(journeyArea(area).name)}</span>}
          <h2>{headline}</h2>
          <p>{detail}</p>
          {left.length > 0 && !operation && kind !== "other" && run.kind !== "reading" && <p className="deck-left"><Icon name="warning" size={14} /><span>{t("Off in Lab options, but still in the lab: {names}. Turning an option off removes nothing; each of these steps says how to remove it.", { names: left.map(item => tx(item.info.title)).join(", ") })}</span></p>}
        </div>
        {checkFailed && <p className="check-failed" role="status">{checkFailed}</p>}
        {plan && props.planError && !operation && !props.reading && kind !== "other" && <p className="check-failed" role="status">{t("Could not read the tenant again, so this is what the last check found: {error}", { error: tx(props.planError) })}{" "}
          <button className="link-button" onClick={props.onRecheck} disabled={locked}>{t("Re-check")}</button></p>}
        {countdown && <p aria-hidden="true">{countdown}</p>}
      </div>
      {action && <div className="deck-action">{action}</div>}
    </div>
    {plan && <ol className="deck-track" aria-label={t("{done} of {total} steps done", { done: run.done, total: run.total })}>
      {ordered.map(item => {
        const status = stepStatus(item, states);
        const isActive = (run.kind === "running" || run.kind === "microsoft") && item.info.id === step?.info.id;
        const shown = isActive ? "active" : status;
        const stays = !isActive && left.includes(item);
        return <li key={item.info.id} style={{ "--c": `var(--j-${areaOf(item.info.id)})` } as CSSProperties}>
          <button className={`seg ${shown}${stays ? " left" : ""}`} title={tx(item.info.title)} aria-label={t("{step}: {status}", { step: tx(item.info.title), status: isActive ? t("Working") : stays ? t(LEFT_TEXT) : t(STATUS_TEXT[status]) })} onClick={() => props.onJump(item.info.id)} />
        </li>;
      })}
    </ol>}
    <div className="deck-meta">
      {counts && <>
        <button className="chip ok" onClick={() => counts.first.done && props.onJump(counts.first.done)}><Icon name="check" size={13} />{t("{count} done", { count: counts.done })}</button>
        {counts.todo > 0 && <button className="chip" onClick={() => counts.first.todo && props.onJump(counts.first.todo)}>{t("{count} to do", { count: counts.todo })}</button>}
        {counts.waiting > 0 && <button className="chip turn" onClick={() => counts.first.waiting && props.onJump(counts.first.waiting)}><Icon name="hand" size={13} />{t("{count} your turn", { count: counts.waiting })}</button>}
        {counts.failed > 0 && <button className="chip bad" onClick={() => counts.first.failed && props.onJump(counts.first.failed)}><Icon name="warning" size={13} />{t("{count} failed", { count: counts.failed })}</button>}
        {counts.blocked > 0 && <button className="chip turn" onClick={() => counts.first.blocked && props.onJump(counts.first.blocked)}>{t("{count} blocked", { count: counts.blocked })}</button>}
        {left.length > 0 && <button className="chip turn" onClick={() => props.onJump(left[0].info.id)}><Icon name="warning" size={13} />{t("{count} off, still in the lab", { count: left.length })}</button>}
      </>}
      {operation && operation.kind === "hydrate" && <StopButton labId={operation.labId} />}
      <span className="deck-clock" aria-hidden="true">
        {operation && <>
          {step && stepSeconds > 0 && <span><Icon name="clock" size={13} />{t("This step {time}", { time: clock(stepSeconds) })}</span>}
          <span>{t("Total {time}", { time: clock(runSeconds) })}</span>
          {step && usual[1] > 1 && <span>{t("Usually {time}", { time: minutesText(usual) })}</span>}
        </>}
        {!operation && run.kind === "ready" && <span><Icon name="clock" size={13} />{t("Usually {time} in all", { time: minutesText(run.remaining) })}</span>}
        {!operation && props.reading && plan && <span><Icon name="refresh" size={13} spin />{progress ? t("Reading the tenant again: {checked} of {total} steps checked", { checked: progress.checked, total: progress.total }) : t("Reading the tenant again…")}</span>}
        {!operation && !props.reading && props.readAt > 0 && <button className="link-button" onClick={props.onRecheck} disabled={locked}>{ago < 1 ? t("Checked just now, re-check") : t("Checked {minutes} min ago, re-check", { minutes: ago })}</button>}
      </span>
    </div>
  </section>;
}

function countByStatus(plan: PlannedStep[], states: Record<string, StepState>) {
  const counts = { done: 0, todo: 0, waiting: 0, failed: 0, blocked: 0, first: {} as Partial<Record<"done" | "todo" | "waiting" | "failed" | "blocked", string>> };
  for (const step of journeyOrder(plan)) {
    const status = stepStatus(step, states);
    const key = status === "done" ? "done" : status === "waiting" ? "waiting" : status === "failed" ? "failed" : status === "blocked" ? "blocked" : "todo";
    counts[key] += 1;
    counts.first[key] ??= step.info.id;
  }
  return counts;
}

// ------------------------------------------------------------------ live log

/** 24-hour time, the same width in every locale. */
function timeOfDay(at: number): string {
  const d = new Date(at);
  return [d.getHours(), d.getMinutes(), d.getSeconds()].map(n => String(n).padStart(2, "0")).join(":");
}

const LOG_MARK: Record<LogLine["level"], string> = { info: "›", done: "✓", wait: "◷", turn: "◆", error: "✕" };

/** The app's log. Lines are the engine's English, shown translated; Copy log copies them as written. */
export function ActivityLog({ lines, live = false, title }: { lines: LogLine[]; live?: boolean; title?: string }) {
  const heading = title ?? t("Live log");
  const [open, setOpen] = useState(true);
  const [copied, setCopied] = useState<boolean | "refused">(false);
  const box = useRef<HTMLDivElement | null>(null);
  const pinned = useRef(true);
  useEffect(() => {
    const element = box.current;
    if (element && pinned.current) element.scrollTop = element.scrollHeight;
  }, [lines, open]);
  // Copied as written, in English, for whoever helps.
  const text = lines.map(line => `${timeOfDay(line.at)}  ${line.step ? `${line.step}: ` : ""}${line.text}`).join("\n");
  const copy = () => copyText(text).then(ok => { setCopied(ok || "refused"); if (ok) window.setTimeout(() => setCopied(false), 1500); });
  return <section className={`terminal ${live ? "live" : ""}`}>
    <div className="terminal-head">
      <button className="terminal-toggle" onClick={() => setOpen(!open)} aria-expanded={open}><Icon name="terminal" size={16} />{heading}<span>{lines.length === 1 ? t("1 line") : lines.length ? t("{count} lines", { count: lines.length }) : t("Nothing yet")}</span>{live && <i className="live-dot" aria-hidden="true" />}</button>
      {lines.length > 0 && <button className="button ghost small on-dark" onClick={copy}><Icon name="copy" size={13} />{copied === true ? t("Copied") : t("Copy log")}</button>}
    </div>
    {copied === "refused" && <p className="terminal-note" role="status">{t("This computer did not allow copying. Select the text and copy it with Ctrl+C (Cmd+C on a Mac).")}</p>}
    {open && <div className="terminal-body" ref={box} role="log" aria-label={heading} onScroll={event => { const el = event.currentTarget; pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24; }}>
      {lines.length === 0 ? <div className="terminal-empty">{t("Every action and every check the app makes shows up here as it happens.")}<span className="caret" aria-hidden="true" /></div>
        : lines.map((line, index) => <div key={index} className={`log-line ${line.level}`}><time>{timeOfDay(line.at)}</time><b aria-hidden="true">{LOG_MARK[line.level]}</b><span>{line.step ? `${tx(line.step)}: ` : ""}{tx(line.text)}{live && index === lines.length - 1 && <span className="caret" aria-hidden="true" />}</span></div>)}
    </div>}
  </section>;
}

// ------------------------------------------------------------------ timeline

/** The step that builds the Perception scenario (engine/scenarios.rs CLOUD_STEP): it shows the scenario tree. */
const SCENARIO_STEP = "scenario-cloud";

export function Timeline(props: {
  plan: PlannedStep[]; states: Record<string, StepState>; live: Record<string, { state: StepState; message: string }>; lab: LabProfile; run: RunStatus;
  rows: MutableRefObject<Record<string, HTMLDivElement | null>>; areas: MutableRefObject<Record<string, HTMLElement | null>>;
  stepStarted: Record<string, number>; now: number; checks: Record<string, number>;
  busy: string | null; locked: boolean; checkLocked: boolean; reading: boolean; journey: ReturnType<typeof areaProgress>;
  /** A Hydrate of this lab is going: it checks the steps left to you itself. */
  hydrating?: boolean;
  /** Another operation holds the lab: no Hydrate looks at the steps left to you, and the page's own check waits until it ends. */
  held?: boolean;
  /** The step whose Check now or I've done it is in flight. */
  checking: string | null;
  /** Starts a hydrate through the same cost gate as the deck. */
  onHydrate: () => void; onRecheck: () => void; onPortal: (stepId: string) => void; onVerify: (stepId: string) => void; onError: (value: unknown) => void;
  onDiagnostics: () => void;
  /** Opens the Dehydrate page. */
  onDehydrate: () => void;
  /** Saves Perception's token for Juice Shop's host name in Lab options. */
  onSaveToken: (token: string, field: "juiceToken" | "juiceWafToken") => Promise<void>;
  /** Saves the sample users you confirmed may lend a license (Licenses step). */
  onSaveLenders: (ids: string[]) => Promise<void>;
  /** Opens a playbook on the Perception scenarios page. */
  onPlaybook?: (name: string) => void;
}) {
  const { plan, states, live, lab, run, rows, stepStarted, now, busy, locked, journey } = props;
  // The scenario tree reads the lab's record again whenever a step's state changes.
  const stamp = Object.keys(states).sort().map(id => `${id}:${states[id]}`).join();
  const [openAreas, setOpenAreas] = useState<Record<string, boolean>>({});
  const [openSteps, setOpenSteps] = useState<Record<string, boolean>>({});
  const activeId = run.kind === "ready" ? null : run.step?.info.id;
  const isoc = journey.find(item => item.area.id === "isoc");

  return <div className="timeline">{groupByJourney(plan).map(group => {
    const statuses = group.steps.map(step => stepStatus(step, states));
    const done = statuses.filter(status => status === "done").length;
    const complete = done === group.steps.length;
    const busyArea = statuses.some(status => status !== "done" && status !== "todo") || group.steps.some(step => step.info.id === activeId);
    // An area that is all done still opens when an option left something in the lab.
    const stays = leftBehind(group.steps, states).length;
    const open = openAreas[group.area.id] ?? (!complete || busyArea || stays > 0);
    const brand = AREA_BRAND[group.area.id];
    return <section key={group.area.id} ref={element => { props.areas.current[group.area.id] = element; }} className={`area ${complete ? "complete" : ""}`} style={{ "--c": `var(--j-${group.area.id})` } as CSSProperties}>
      <button className="area-head" onClick={() => setOpenAreas({ ...openAreas, [group.area.id]: !open })} aria-expanded={open}>
        <span className="area-icon">{brand ? <BrandIcon name={brand} size={22} /> : <Icon name="sparkle" size={20} />}</span>
        <span className="area-title"><strong>{t(group.area.name)}</strong><em>{t(group.area.phrase)}</em></span>
        <span className="area-meter" aria-hidden="true"><i style={{ width: `${(done / group.steps.length) * 100}%` }} /></span>
        <span className={`area-count${stays > 0 ? " left" : ""}`}>{stays > 0 ? t("{count} off, still in the lab", { count: stays }) : complete ? t("All done") : t("{done} of {total} done", { done, total: group.steps.length })}</span>
        <Icon name="chevron" size={14} />
      </button>
      {open && <div className="area-steps">
        <p className="area-covers">{t(group.area.covers)}</p>
        {group.steps.map(step => {
          const status = stepStatus(step, states);
          const isActive = step.info.id === activeId && (run.kind === "running" || run.kind === "microsoft");
          const shown: StepStatus = isActive ? "running" : status;
          const tree = step.info.id === SCENARIO_STEP && shown === "done" && step.inspection.status === "done";
          // Off in Lab options, but still in the lab: a run does nothing here, the user may want to.
          const left = shown === "done" && isLeftBehind(step);
          // The built scenario opens on its tree: what Perception gets from the lab.
          const expanded = openSteps[step.info.id] ?? (shown === "running" || shown === "waiting" || shown === "failed" || shown === "blocked" || tree || left || (shown === "todo" && !!tenantQuestion([step])));
          const inspection = step.inspection;
          const message = tx(shownMessage(live[step.info.id]?.message || step.message
            || (inspection.status === "done" ? inspection.evidence : inspection.status === "blocked" ? inspection.reason : inspection.changes[0] ?? "")));
          const seconds = stepStarted[step.info.id] ? (now - stepStarted[step.info.id]) / 1000 : 0;
          // A Hydrate takes a check, or your word, only on a step it has come to in this run and left to you: one that still waits from an earlier run is refused until then.
          // The run's own updates say which steps it has come to. They are kept from the start of the operation and lost by a window reload: the button then stays off until the run ends.
          const checkLocked = props.checkLocked || (!!props.hydrating && !stepStarted[step.info.id]);
          return <div key={step.info.id} ref={element => { rows.current[step.info.id] = element; }} className={`tl-step ${shown}${left ? " left" : ""}${isActive && run.kind === "microsoft" ? " ms" : ""}`}>
            <button className="tl-row" onClick={() => setOpenSteps({ ...openSteps, [step.info.id]: !expanded })} aria-expanded={expanded}>
              <span className={`tl-dot ${left ? "left" : shown}`}>{shown === "running" ? <Icon name="refresh" size={13} spin /> : left ? <Icon name="warning" size={13} /> : shown === "done" ? <Icon name="check" size={13} /> : shown === "waiting" ? <Icon name="hand" size={13} /> : shown === "failed" || shown === "blocked" ? <Icon name="warning" size={13} /> : null}</span>
              <StepIcon stepId={step.info.id} />
              <span className="tl-title">{tx(step.info.title)}{(shown !== "done" || left) && !(expanded && (shown === "failed" || shown === "waiting" || left)) && message && <small>{message}</small>}</span>
              {step.info.estMonthlyUsd > 0 && <span className="tl-cost">{t("US${amount} a month", { amount: step.info.estMonthlyUsd })}</span>}
              <span className={`tl-state ${left ? "left" : shown}`}>{shown === "running" && seconds > 0 ? t("Working {time}", { time: clock(seconds) }) : left ? t(LEFT_TEXT) : t(STATUS_TEXT[shown])}</span>
            </button>
            {expanded && <div className="tl-body">
              {shown === "failed" && <div className="callout bad"><Icon name="warning" size={16} /><div><strong>{t("Why it stopped")}</strong><p>{message}</p>
                <p>{t(DIAGNOSTICS_HINT)}</p>
                <button className="button primary small" onClick={props.onHydrate} disabled={locked}><Icon name="play" size={13} />{t("Continue hydrating")}</button>
                <button className="button small" onClick={props.onDiagnostics} disabled={!!busy}><Icon name="zip" size={13} />{t("Save diagnostics")}</button></div></div>}
              {shown === "blocked" && <div className="callout bad"><Icon name="info" size={16} /><div><strong>{t("Why it is blocked")}</strong><p>{message}</p>
                <button className="button primary small" onClick={props.onRecheck} disabled={locked}><Icon name="refresh" size={13} spin={props.reading} />{props.reading ? t("Reading…") : t("Re-check")}</button></div></div>}
              {left && <div className="callout turn"><Icon name="warning" size={16} /><div><strong>{t("Off in Lab options, but still in the lab")}</strong><p>{message}</p>
                <p>{t("Turning an option off removes nothing that is already built, so a run leaves this as it is.")}</p>
                {/* Only opens a page, as the sidebar does: never held back by a run or a plan read. */}
                <button className="button small" onClick={props.onDehydrate}><Icon name="arrow" size={13} />{t("Open Dehydrate")}</button></div></div>}
              {tenantQuestion([step]) && <div className="callout turn"><Icon name="info" size={16} /><div><strong>{t("The app asks first")}</strong><p>{message}</p></div></div>}
              {shown === "blocked" && step.info.id === "licenses" && lab.options && <BorrowLicenses labId={lab.labId} options={lab.options} mode="step" locked={locked} onLenders={props.onSaveLenders} onError={props.onError} />}
              {shown === "waiting" && <TurnBox step={step} lab={lab} message={message} checkedAt={props.checks[step.info.id] ?? 0} busy={busy} checking={props.checking} locked={locked} hydrating={!!props.hydrating} held={!!props.held} checkLocked={checkLocked} others={!!props.run.canContinue} onPortal={props.onPortal} onVerify={props.onVerify} onHydrate={props.onHydrate} onError={props.onError} />}
              {(step.records ?? []).length > 0 && shown !== "done" && (step.info.id === "juice-waf-dns"
                ? <DnsRecords frontDoor waiting={shown === "waiting"} records={step.records!} host={juiceWafHostName(lab.options)} domain={(lab.options?.juiceDomain ?? "").replace(/\.$/, "")} token={lab.options?.juiceWafToken ?? ""} locked={locked} onSaveToken={token => props.onSaveToken(token, "juiceWafToken")} onError={props.onError} />
                : <DnsRecords waiting={shown === "waiting"} records={step.records!} host={juiceHostName(lab.options)} domain={(lab.options?.juiceDomain ?? "").replace(/\.$/, "")} token={lab.options?.juiceToken ?? ""} locked={locked} onSaveToken={token => props.onSaveToken(token, "juiceToken")} onError={props.onError} />)}
              {(step.queries ?? []).length > 0 && <HuntingQueries queries={step.queries!} open={shown === "waiting"} onError={props.onError} />}
              <p className="tl-why">{tx(step.info.why)}</p>
              {inspection.status === "needed" && inspection.changes.length > 0 && shown !== "done" && <ul className="change-list">{inspection.changes.map(change => <li key={change}>{tx(change)}</li>)}</ul>}
              {tree && <ScenarioTreeLoader labId={lab.labId} stamp={stamp} onPlaybook={props.onPlaybook} />}
              {shown === "done" && !left && inspection.status === "done" && (tree
                ? <details className="tl-evidence-more"><summary>{t("What the last check saw")}</summary><p className="tl-evidence"><Icon name="check" size={14} />{tx(inspection.evidence)}</p></details>
                : <p className="tl-evidence"><Icon name="check" size={14} />{tx(inspection.evidence)}</p>)}
              <div className="link-row">
                {step.info.portalUrl && <button className="link-button" onClick={() => openLink(step.info.portalUrl!).catch(props.onError)}>{t("Open in the portal")}<Icon name="external" size={13} /></button>}
                <button className="link-button" onClick={() => openLink(step.info.learnUrl).catch(props.onError)}>{t("Microsoft documentation")}<Icon name="external" size={13} /></button>
              </div>
            </div>}
          </div>;
        })}
      </div>}
    </section>;
  })}
    {isoc && <section ref={element => { props.areas.current.isoc = element; }} className={`isoc-card ${isoc.state === "done" ? "lit" : ""}`} style={{ "--c": "var(--j-isoc)" } as CSSProperties}>
      <span className="area-icon"><BrandIcon name="microsoft-sentinel" size={24} /></span>
      <div><strong>iSOC</strong><em>{t(isoc.area.phrase)}</em>
        <p>{isoc.state === "done" ? t("Signals, Defender and Perception are in place: incidents, hunting, Sentinel and Perception now meet in the Defender portal.") : t("Lights up when Signals, Defender and Perception are in place.")}</p></div>
      {isoc.state === "done" && <button className="button" onClick={() => openLink("https://security.microsoft.com/").catch(props.onError)}><Icon name="external" size={14} />{t("Open the Defender portal")}</button>}
    </section>}
  </div>;
}

function TurnBox({ step, lab, message, checkedAt, busy, checking, locked, hydrating, held, checkLocked, others, onPortal, onVerify, onHydrate, onError }: {
  step: PlannedStep; lab: LabProfile; message: string; checkedAt: number; busy: string | null; checking: string | null; locked: boolean;
  /** A Hydrate of this lab is going: the run checks this step, not the page. */
  hydrating: boolean;
  /** Another operation holds the lab: no Hydrate looks at this step, and the page's own check waits until it ends. */
  held: boolean;
  /** Check now and I've done it: open beside a Hydrate this window runs once that run has left this step to you, off while anything else holds the lab. */
  checkLocked: boolean;
  /** Other steps can be built while this one waits for you. */
  others: boolean;
  onPortal: (stepId: string) => void; onVerify: (stepId: string) => void; onHydrate: () => void; onError: (value: unknown) => void;
}) {
  const appBuilt = step.info.mode !== "guided";
  const inApp = IN_APP_PORTAL_STEPS.includes(step.info.id);
  const [copied, setCopied] = useState<number | null>(null);
  const [refused, setRefused] = useState<number | null>(null);
  const copy = (index: number, value: string) => copyText(value).then(ok => {
    setRefused(ok ? null : index);
    if (ok) { setCopied(index); window.setTimeout(() => setCopied(null), 1500); }
  });
  return <div className="turn-box">
    {message && <p className="turn-why"><Icon name="info" size={15} />{message}</p>}
    {inApp && <div className="turn-primary">
      <div><strong>{t("The app can do this for you.")}</strong> {t("It opens Microsoft Defender in its own window; sign in there once and it makes this change and checks it. Then choose Continue hydrating for the steps that wait for it.")}</div>
      <button className="button primary small" onClick={() => onPortal(step.info.id)} disabled={locked}><Icon name={busy === step.info.id ? "refresh" : "play"} size={13} spin={busy === step.info.id} />{busy === step.info.id ? t("Working in Defender…") : t("Do it for me")}</button>
    </div>}
    {step.guide.length > 0 && <details className="turn-manual" open={!inApp}>
      <summary>{inApp ? t("Or do it yourself in the portal") : step.guide.length === 1 ? t("1 click in the Microsoft portal") : t("{count} clicks in the Microsoft portal", { count: step.guide.length })}</summary>
      <ol className="guide-steps">{step.guide.map((item, index) => <li key={index}>
        <div className="guide-action">{fillGuide(item.action, lab)}{item.control && <> <span className="ui-chip">{fillGuide(item.control, lab)}</span></>}</div>
        {item.value && <div className="guide-value"><code>{fillValue(item.value, lab)}</code><button className="button ghost small" onClick={() => copy(index, fillValue(item.value!, lab))}><Icon name="copy" size={13} />{copied === index ? t("Copied") : t("Copy")}</button></div>}
        {refused === index && <p className="guide-note" role="status">{t("This computer did not allow copying. Select the value and copy it with Ctrl+C (Cmd+C on a Mac).")}</p>}
        {item.expect && <div className="guide-expect"><Icon name="check" size={13} />{fillGuide(item.expect, lab)}</div>}
        {item.url && <button className="button small" onClick={() => openLink(item.url!).catch(onError)}>{t("Open this page")}<Icon name="external" size={13} /></button>}
      </li>)}</ol>
      <p className="guide-note">{sentences(t(checkNote({ selfAttested: step.selfAttested, appBuilt }, hydrating, held)), t("Labels are shown in English; the portal follows your display language."))}</p>
      <div className="turn-actions">
        <button className={`button small${step.selfAttested ? " primary" : ""}`} onClick={() => onVerify(step.info.id)} disabled={checkLocked}><Icon name={checking === step.info.id ? "refresh" : "check"} size={13} spin={checking === step.info.id} />{step.selfAttested ? t("I've done it") : t("Check now")}</button>
        {(appBuilt || others) && <button className={`button small${appBuilt ? " primary" : ""}`} onClick={onHydrate} disabled={locked} title={appBuilt ? t("Checks this step and carries on with the rest") : t("Builds the steps that do not wait for this one")}><Icon name="play" size={13} />{t("Continue hydrating")}</button>}
        {checkedAt > 0 && <span className="check-result" role="status">{t("Not visible yet (checked {time}). Microsoft can take a minute or two to show the change.", { time: new Date(checkedAt).toLocaleTimeString(dateLocale(), { hour: "2-digit", minute: "2-digit" }) })}</span>}
      </div>
    </details>}
    {appBuilt && step.guide.length === 0 && <div className="turn-actions">
      <button className="button small" onClick={() => onVerify(step.info.id)} disabled={checkLocked}><Icon name={checking === step.info.id ? "refresh" : "check"} size={13} spin={checking === step.info.id} />{t("Check now")}</button>
      <button className="button primary small" onClick={onHydrate} disabled={locked} title={t("Checks this step and carries on with the rest")}><Icon name="play" size={13} />{t("Continue hydrating")}</button>
      {checkedAt > 0 && <span className="check-result" role="status">{t("Not done yet (checked {time}).", { time: new Date(checkedAt).toLocaleTimeString(dateLocale(), { hour: "2-digit", minute: "2-digit" }) })}</span>}
    </div>}
  </div>;
}

/** Ready-made queries for Defender advanced hunting, each with a Copy button. */
export function HuntingQueries({ queries, open, onError }: { queries: HuntingQuery[]; open: boolean; onError: (value: unknown) => void }) {
  const [copied, setCopied] = useState<number | null>(null);
  const [failed, setFailed] = useState<number | null>(null);
  const copy = (index: number, text: string) => {
    const done = () => { setFailed(null); setCopied(index); window.setTimeout(() => setCopied(null), 1500); };
    if (!navigator.clipboard) { setFailed(index); return; }
    navigator.clipboard.writeText(text).then(done).catch(() => setFailed(index));
  };
  return <details className="hunt" open={open}>
    <summary>{queries.length === 1 ? t("Watch it in Defender advanced hunting (1 query)") : t("Watch it in Defender advanced hunting ({count} queries)", { count: queries.length })}</summary>
    <div className="hunt-how">
      <p>{t("Copy a query, paste it into the advanced hunting query editor and choose Run query. Each query sets its own time range, at most the last 30 days.")}</p>
      <button className="button small" onClick={() => openLink(ADVANCED_HUNTING).catch(onError)}>{t("Open advanced hunting")}<Icon name="external" size={13} /></button>
    </div>
    {queries.map((query, index) => <div className="hunt-query" key={query.title}>
      <div className="hunt-title">
        <strong>{tx(query.title)}</strong>
        <button className="button ghost small" onClick={() => copy(index, query.text)}><Icon name="copy" size={13} />{copied === index ? t("Copied") : t("Copy query")}</button>
      </div>
      <p className="hunt-purpose">{tx(query.purpose)}</p>
      {failed === index && <p className="hunt-purpose" role="status">{t("This computer did not allow copying. Select the query below and copy it with Ctrl+C (Cmd+C on a Mac).")}</p>}
      <pre className="hunt-text" tabIndex={0} aria-label={t("Query: {title}", { title: tx(query.title) })}><code>{query.text}</code></pre>
    </div>)}
  </details>;
}

/** Stop: the run ends after the change under way, never in the middle of one. */
function StopButton({ labId }: { labId: string }) {
  const [state, setState] = useState<"idle" | "asking" | "stopping">("idle");
  const [error, setError] = useState("");
  // The Stop button is replaced by the question: after Keep running, focus goes back to the new one.
  const stopButton = useRef<HTMLButtonElement | null>(null);
  const question = useConfirmFocus<HTMLSpanElement>(state === "asking", stopButton);
  const stop = useCallback(() => {
    setState("stopping");
    invoke<string>("stop_operation", { labId }).catch(e => { setError(errorText(e)); setState("idle"); });
  }, [labId]);
  if (state === "stopping") return <span className="chip"><Icon name="clock" size={13} />{t("Stopping after the change under way…")}</span>;
  if (state === "asking") return <span ref={question} tabIndex={-1} className="chip turn" role="alertdialog" aria-label={t("Stop")}>
    {t("Stop after the change under way? Continue hydrating picks up later.")}
    <button className="link-button" onClick={stop}>{t("Stop")}</button>
    <button className="link-button" onClick={() => setState("idle")}>{t("Keep running")}</button>
  </span>;
  return <>
    <button ref={stopButton} className="chip" onClick={() => setState("asking")} title={t("Stops safely: the change under way is finished first")}>{t("Stop")}</button>
    {error && <span className="chip bad">{error}</span>}
  </>;
}
