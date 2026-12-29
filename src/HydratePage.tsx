import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type MutableRefObject, type ReactNode } from "react";
import { scrollBehavior } from "./scroll";
import { invoke } from "@tauri-apps/api/core";
import { useEvent } from "./events";
import { clock, isLeftBehind, leftBehind, minutesText, monthlyUsdText, remainingCost, runHeadline, runLooksBack, runStatus, settleInterrupted, shownMessage, stepStatus, tenantQuestion, tooSoon, typicalMinutes, keepNewer, type CommandResult, type RunStatus, type StepStatus } from "./lab-view";
import { areaOf, areaProgress, groupByJourney, journeyOrder, journeyArea } from "./journey";
import { AREA_BRAND, BrandIcon } from "./brand/icons";
import { BorrowLicenses } from "./components/BorrowLicenses";
import { TenantDialog } from "./components/TenantDialog";
import { ChangeSummary } from "./components/ChangeSummary";
import { HuntingQueries } from "./components/HuntingQueries";
import { JourneyRail } from "./components/JourneyRail";
import { ScenarioTreeLoader } from "./components/ScenarioTree";
import { StepIcon } from "./components/StepIcon";
import { RecordRows } from "./components/DnsRecords";
import { WEB_ADDRESS_STEPS, WebAddressCard } from "./components/WebAddresses";
import { PortalDone, TurnBox, YourTurn, type TurnActions } from "./components/YourTurn";
import { portalHeard, type PortalProgress, type PortalRun } from "./portal-run";
import { Icon, engineError, openLink, useCopy, type IconName } from "./ui";
import { KeyText } from "./components/KeyText";
import { BetaTag } from "./components/PageParts";
import { and, mark, sentences, t, tx } from "./i18n";
import { useConfirmFocus } from "./confirm-focus";
import type { AddressNames } from "./lab-options";
import type { LabOptions, LabProfile, LogLine, Operation, PlanProgress, PlannedStep, StepState, StepUpdate, WebAddresses } from "./types";

/** A plan read this recently is shown again without asking the tenant. */
const PLAN_FRESH_MS = 5 * 60_000;
/** What the log says while a run looks at the steps built before (BUILT_FIRST and BUILT_LAST in runner.rs). */
const LOOKING_AT_BUILT = [
  "Checking what is already built, all at once. The run then goes on with what is left.",
  "Checking once more that everything built before is still in place.",
];
/** This many automatic portal-step checks in a row that could not look: the countdown stops and says why. */
const AUTO_CHECK_FAILURES = 3;

export interface CachedPlan { plan: PlannedStep[]; at: number }

/** Said under a failure: what Save diagnostics does and when to use it. */
const DIAGNOSTICS_HINT = mark("Still failing with the same message? Choose Save diagnostics: it writes one zip to your Desktop (on a Mac, to a folder the app opens in Finder), with no passwords or tokens, to send to whoever helps you.");

interface Props {
  lab: LabProfile;
  operation: Operation | null;
  log: LogLine[];
  stepStarted: Record<string, number>;
  cached: CachedPlan | null;
  /** Keeps the plan just read for this lab. The same function on every render: the automatic checks start over when it changes. */
  onPlan: (labId: string, plan: CachedPlan, readFrom: number) => void;
  onDone: () => void;
  /** Opens the Dehydrate page, where what an option left in the lab is removed. */
  onDehydrate: () => void;
  onError: (value: unknown) => void;
  /** Runs a long operation so the app can tell its outcome from the command result. */
  runOperation: (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
  /** The lab's options changed here (the Perception token box). */
  onLabSaved: (lab: LabProfile) => void;
  /** Opens a playbook on the Perception playbooks page (the scenario tree's chips). */
  onPlaybook?: (name: string) => void;
  /** The account the app is signed in with, offered for the Defender window. */
  account?: string;
  onHunting?: () => void;
}

/** How often the card asks public DNS while it waits for your records. */
const WEB_ADDRESSES_MS = 20_000;

/**
 * The web apps' addresses at your domain, read when the page opens, when one
 * of their steps moves on, and every 20 seconds while records are missing.
 * Reads only, so it goes on beside a run.
 */
function useWebAddresses(lab: LabProfile, plan: PlannedStep[] | null, states: Record<string, StepState>) {
  const [found, setFound] = useState<WebAddresses | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  // The answer to the latest question counts: one asked before a code was saved does not know it.
  const latest = useRef(0);
  const read = useCallback(async (quiet = false) => {
    const mine = ++latest.current;
    // Its own look every 20 seconds does not make the button turn.
    if (!quiet) setReading(true);
    try {
      const answer = await invoke<WebAddresses>("web_addresses", { labId: lab.labId });
      if (mounted.current && mine === latest.current) { setFound(answer); setProblem(null); }
      return answer;
    } catch (value) {
      if (mounted.current && mine === latest.current) setProblem(engineError(value));
      return null;
    } finally {
      if (mounted.current && mine === latest.current) setReading(false);
    }
  }, [lab.labId]);
  const on = !!lab.options?.juiceShop;
  const stand = (plan ?? []).filter(step => WEB_ADDRESS_STEPS.includes(step.info.id)).map(step => `${step.info.id}:${stepStatus(step, states)}`).join();
  useEffect(() => { if (on && stand) void read(true); }, [on, stand, read]);
  const waits = on && !!stand && (stand.includes(":waiting") || (!!found && found.phase !== "done"));
  useEffect(() => {
    if (!waits) return;
    const timer = window.setInterval(() => void read(true), WEB_ADDRESSES_MS);
    return () => window.clearInterval(timer);
  }, [waits, read]);
  return { found, problem, reading, read };
}

/** Hydrate: the journey, one mission deck that always says what is happening, a live log, and the steps by area. */
export function HydratePage({ lab, operation, log, stepStarted, cached, onPlan, onDone, onDehydrate, onError, runOperation, onLabSaved, onPlaybook, account, onHunting }: Props) {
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
  // The automatic check in flight, so that none starts beside it. What you
  // start meanwhile ends it (end_automatic_check in state.rs).
  const checking = useRef<Promise<void> | null>(null);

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

  // Do it for me, also one started from the command line.
  const [auto, setAuto] = useState<PortalRun | null>(null);
  /** The last one ended because Microsoft makes the step wait: the plan then holds until when. */
  const microsoftWaits = useRef(false);
  useEvent<PortalProgress>("portal-progress", useCallback(news => {
    if (news.labId !== lab.labId) return;
    if (news.opensAt) microsoftWaits.current = true;
    setAuto(previous => portalHeard(previous, news, Date.now()));
  }, [lab.labId]));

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
      setPlan(plan); setReadAt(Date.now()); onPlan(lab.labId, { plan, at: Date.now() }, started);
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
  /** Do it for me, started in this window: it reads the plan itself when something changed. */
  const ownPortal = useRef(false);
  useEffect(() => {
    // A check in flight reads the plan itself when it ends.
    if (previousKind.current && !runningKind && !busy && !checkingStep && !ownPortal.current) loadPlan();
    if (!runningKind && !busy) ownPortal.current = false;
    previousKind.current = runningKind;
  }, [runningKind, busy, checkingStep, loadPlan]);

  async function hydrate(costUsd: number) {
    setBusy("hydrate"); setNote(null);
    await runOperation(lab.labId, "hydrate", () => invoke("hydrate_lab", { labId: lab.labId, costAcceptedUsd: costUsd }));
    setBusy(null);
    await loadPlan();
  }

  async function runInPortal(stepId: string) {
    setBusy(stepId); setNote(null); ownPortal.current = true; microsoftWaits.current = false;
    setAuto({ stepId, stage: "sign-in", waiting: false, since: Date.now() });
    const result = await runOperation(lab.labId, "portal", () => invoke<string>("run_in_portal", { labId: lab.labId, stepId }));
    const text = result.ok ? String(result.value ?? "") : result.error.replace(/^Not confirmed yet: /, "");
    setAuto(run => run?.stepId === stepId ? { ...run, end: { ok: result.ok, text } } : run);
    setBusy(null);
    // Defender left the lab as it was: nothing to read again, so Try again is open at once.
    if (result.ok || microsoftWaits.current || !/^Not confirmed yet: /.test(result.error)) await loadPlan();
  }

  /** Saves an answer given on this page with the lab's options. */
  async function saveOption(change: Partial<LabOptions>) {
    if (!lab.options) return;
    onLabSaved(await invoke<LabProfile>("save_options", { labId: lab.labId, options: { ...lab.options, ...change } }));
  }

  /** Borrow licenses on the Licenses step: the lenders are saved, then the plan is read again. */
  async function saveLenders(ids: string[]) {
    await saveOption({ licenseLenders: ids });
    await loadPlan();
  }

  async function verify(stepId: string) {
    setCheckingStep(stepId);
    // What a step that only checks still misses, and the state of each DNS record, come with the plan.
    let changed = true;
    try {
      // The button reads "I've done it" only on steps Microsoft offers no way to check.
      const done = plan?.find(step => step.info.id === stepId)?.selfAttested ?? false;
      const ok = await invoke<boolean>("verify_guided", { labId: lab.labId, stepId, done });
      // Not there yet is an answer, not an error: say it next to the button.
      if (!ok) { const step = plan?.find(item => item.info.id === stepId); changed = !!step?.onlyChecks || !!step?.records?.length; setChecks(previous => ({ ...previous, [stepId]: Date.now() })); }
      else setChecks(previous => { const next = { ...previous }; delete next[stepId]; return next; });
    } catch (value) { onError(value); }
    setCheckingStep(null);
    // During a run the step's new state arrives with the run's progress; the tenant is read when the run ends.
    if (changed && !runningNow.current) await loadPlan();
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
    await saveOption({ labTenant: domain });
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
          // Left the page, or something started: the steps after this one can wait.
          if (!current) return;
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

  // The step that waits for you is shown in full under the deck, one at a
  // time. During a run: once the run has left it to you.
  // One that Microsoft makes wait comes after those you can do now.
  const yours = plan ? journeyOrder(plan).filter(step => stepStatus(step, states) === "waiting" && (!looksBack || !!stepStarted[step.info.id])).sort((a, b) => Number(tooSoon(a, now)) - Number(tooSoon(b, now))) : [];
  // What came of a Do it for me stays until the next operation; a failed one also until its step is done. One started elsewhere leaves only its stages: its step says the rest.
  const autoStep = auto ? (plan ?? []).find(step => step.info.id === auto.stepId) ?? null : null;
  const autoDone = !!autoStep && stepStatus(autoStep, states) === "done";
  const autoOver = !!auto && (auto.end ? !auto.end.ok && autoDone && !busy : !running && !busy);
  useEffect(() => { if (autoOver || (running && running.kind !== "portal")) setAuto(null); }, [autoOver, running]);
  const autoShown = auto && !auto.end?.ok ? autoStep : null;
  const turn = autoShown ?? ((run.kind === "turn" && yours.find(step => step.info.id === run.step?.info.id)) || yours[0]) ?? null;

  // The three steps that ask for DNS records are one task, in one card. It
  // stays after they are done until you have chosen Verify in Perception.
  const web = useWebAddresses(lab, plan, states);
  const dnsWaits = yours.some(step => WEB_ADDRESS_STEPS.includes(step.info.id));
  // Until your domain is known the card asks for it, from the plan on: nothing else of the lab waits for it.
  const asksDomain = web.found?.phase === "domain";
  // Opened from its row in the list: a lab that has a domain gets another one, one without gets one after all.
  const [changing, setChanging] = useState(false);
  const webOpen = dnsWaits || asksDomain || changing || (!!web.found && web.found.phase !== "done" && !yours.length);
  // Opened from its row in the list, while another step is at the top.
  const [webFirst, setWebFirst] = useState(false);
  const showWeb = webOpen && (!turn || webFirst || changing || WEB_ADDRESS_STEPS.includes(turn.info.id));
  const tasks = yours.filter(step => !WEB_ADDRESS_STEPS.includes(step.info.id)).length + (webOpen ? 1 : 0);

  /** Check now on the DNS records: public DNS is asked, and a step whose records are all there is done at once. */
  async function checkWebAddresses() {
    const read = await web.read();
    const complete = (read?.groups ?? []).filter(group => group.done || (group.ready && group.records.every(record => !record.required || record.status === "found" || record.status === "unchecked")));
    for (const { step } of complete) {
      if (!checkLocked && yours.some(item => item.info.id === step)) await verify(step);
    }
  }
  /** Runs one of the card's actions, then reads the task again. */
  async function webAction<R>(run: () => Promise<R>): Promise<R | null> {
    try { return await run(); } catch (value) { onError(value); return null; } finally { await web.read(); }
  }
  const saveCode = async (host: string, code: string) => {
    const saved = await webAction(() => invoke<LabProfile>("save_web_address_code", { labId: lab.labId, host, code }));
    if (saved) onLabSaved(saved);
    return !!saved;
  };

  const saveDomain = async (domain: string, names: AddressNames) => {
    const saved = await webAction(() => invoke<LabProfile>("save_web_address_domain", { labId: lab.labId, domain, ...names }));
    if (!saved) return false;
    onLabSaved(saved);
    // A run that is going takes it by itself; else the plan now names the addresses.
    if (!runningNow.current) await loadPlan();
    return true;
  };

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
    // Your turn: what to do is under the deck.
    if (run.kind === "turn") { deck.current?.scrollIntoView({ behavior: scrollBehavior(), block: "start" }); return; }
    // While a step waits for you at the top, the page stays where you work.
    if (!turn) rows.current[focusId]?.scrollIntoView({ behavior: scrollBehavior(), block: "nearest" });
  }, [focusId, run.kind]);

  const turnBox = useRef<HTMLDivElement | null>(null);
  const showTurn = (stepId?: string) => {
    setWebFirst(!!stepId && WEB_ADDRESS_STEPS.includes(stepId));
    turnBox.current?.scrollIntoView({ behavior: scrollBehavior(), block: "start" });
  };
  const actions: TurnActions = { busy, auto, account, now, checking: checkingStep, locked, hydrating: looksBack, held, onPortal: runInPortal, onVerify: verify, onHydrate: startHydrate, onError,
    after: run.canContinue ? "continue" : run.total - run.done === 1 ? "finished" : null };

  const jump = (id: string) => id === turn?.info.id || (webOpen && WEB_ADDRESS_STEPS.includes(id)) ? showTurn(id) : rows.current[id]?.scrollIntoView({ behavior: scrollBehavior(), block: "center" });
  const jumpArea = (id: string) => areas.current[id]?.scrollIntoView({ behavior: scrollBehavior(), block: "start" });

  async function saveDiagnostics() {
    setBusy("diagnostics");
    try { setNote({ text: "", file: await invoke<string>("save_diagnostics", { labId: lab.labId }) }); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  const webCard = lab.options && <WebAddressCard found={web.found} options={lab.options!} changing={changing && !asksDomain} onChanged={() => setChanging(false)} problem={web.problem} count={tasks} reading={web.reading || WEB_ADDRESS_STEPS.includes(checkingStep ?? "")}
      hydrating={looksBack} canContinue={!!run.canContinue || run.kind === "ready"} opens={id => (plan ?? []).some(step => step.info.id === id && stepStatus(step, states) === "done")}
      actions={{ onDomain: saveDomain, onCode: saveCode, onAnswer: async answer => { await webAction(() => invoke("answer_web_addresses", { labId: lab.labId, answer })); }, onSaveFile: () => webAction(() => invoke<string>("save_dns_file", { labId: lab.labId })),
        onCheck: checkWebAddresses, onError }} />;

  return <>
    <JourneyRail areas={journey} onSelect={item => item.area.id === "isoc" ? jumpArea("isoc") : item.focus ? jump(item.focus) : jumpArea(item.area.id)} />
    <RunDeck deckRef={deck} cost={cost} run={run} plan={plan} states={states} live={live} operation={running} otherLab={otherLab} progress={progress} reading={reading} log={log} planError={planError} onRecheck={loadPlan}
      stepStarted={stepStarted} now={now} busy={busy} locked={locked} portal={auto && !auto.end ? auto : null} nextCheck={watched && !locked ? nextCheck : 0} checkError={watched && !locked ? checkError : null} readAt={readAt}
      onHydrate={startHydrate} yours={tasks} yourSteps={yours.length} onJump={jump} onDone={onDone} onDiagnostics={saveDiagnostics} />
    {auto?.end?.ok && autoStep && <PortalDone run={auto} title={tx(autoStep.info.title)} onHunting={onHunting} onDismiss={() => setAuto(null)} />}
    {showWeb && !autoShown && run.kind !== "cleanup" && <div ref={turnBox}>{webCard}</div>}
    {turn && (!showWeb || autoShown) && run.kind !== "cleanup" && <div ref={turnBox}><YourTurn key={turn.info.id} step={turn} count={tasks} lab={lab} message={tx(shownMessage(live[turn.info.id]?.message || turn.message))}
      checkedAt={checks[turn.info.id] ?? 0} checkLocked={checkLocked} actions={actions} /></div>}
    {/* The domain is asked beside another step that waits for you: the lab goes on, and it can be entered at any time. */}
    {asksDomain && !showWeb && run.kind !== "cleanup" && webCard}
    {plan && !running && !busy && <ChangeSummary plan={plan} states={states} lab={lab} cost={cost} minutes={run.remaining} readAt={readAt} now={now} onJump={jump} />}
    {askTenant && question && <TenantDialog question={question} plan={plan ?? []} states={states} locked={locked} onCancel={() => setAskTenant(false)} onConfirm={goOnInTenant} onError={value => { setAskTenant(false); onError(value); }} />}
    {confirmCost && <CostDialog cost={cost} locked={locked} onCancel={() => setConfirmCost(false)} onConfirm={confirmHydrate} />}
    {note && <div className="notice success" role="status"><Icon name="check" size={17} /><KeyText as="div">{note.file ? t("Diagnostics saved: {file}", { file: note.file }) : tx(note.text)}</KeyText></div>}
    <ActivityLog lines={log} live={!!running} />
    {plan && <Timeline plan={plan} states={states} live={live} lab={lab} run={run} rows={rows} areas={areas} stepStarted={stepStarted} now={now} checks={checks}
      busy={busy} locked={locked} checkLocked={checkLocked} actions={actions} atTop={run.kind === "cleanup" ? [] : [...(webOpen ? WEB_ADDRESS_STEPS : []), ...(turn && (!showWeb || autoShown) ? [turn.info.id] : [])]} onShowTurn={showTurn} onDomain={asksDomain || changing ? undefined : () => { setChanging(true); window.setTimeout(() => showTurn(WEB_ADDRESS_STEPS[0])); }} reading={reading} journey={journey} onHydrate={startHydrate} onRecheck={loadPlan} onError={onError} onDiagnostics={saveDiagnostics} onDehydrate={onDehydrate} onSaveLenders={saveLenders} onPlaybook={onPlaybook} />}
  </>;
}

// ------------------------------------------------------------------ cost confirmation

/** Cancel has the focus, so a second Enter never starts charges. */
function CostDialog({ cost, locked, onCancel, onConfirm }: { cost: { steps: { title: string; usd: number }[]; total: number }; locked: boolean; onCancel: () => void; onConfirm: () => void }) {
  const dialog = useRef<HTMLDialogElement | null>(null);
  const cancel = useRef<HTMLButtonElement | null>(null);
  useEffect(() => {
    const element = dialog.current;
    const opener = document.activeElement as HTMLElement | null;
    if (element && !element.open) element.showModal?.();
    cancel.current?.focus();
    return () => { opener?.focus?.(); };
  }, []);
  return <dialog ref={dialog} className="cost-dialog" aria-labelledby="cost-title" onCancel={event => { event.preventDefault(); onCancel(); }}>
    <div className="cost-head"><span className="cost-icon"><Icon name="billing" size={22} /></span>
      <div><h2 id="cost-title">{t("This run starts about US${amount} a month in Azure charges", { amount: cost.total })}</h2>
        <p>{t("They run until you choose Dehydrate or Save cost. Licenses and Perception usage are not included.")}</p></div></div>
    <ul className="cost-lines">{cost.steps.map(item => <li key={item.title}><span>{tx(item.title)}</span><strong>{t("US${amount} a month", { amount: item.usd })}</strong></li>)}</ul>
    <div className="dialog-actions">
      <button ref={cancel} className="button" onClick={onCancel}>{t("Cancel")}</button>
      <button className="button primary" onClick={onConfirm} disabled={locked}><Icon name="play" size={15} />{t("Start, {cost}", { cost: monthlyUsdText(cost.total) })}</button>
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
  /** The Do it for me under way: its card under the deck says how far it is. */
  portal?: PortalRun | null;
  /** How many tasks wait for you: the first one is shown in full under the deck. */
  yours: number;
  /** How many steps they are: the DNS records of the web apps are one task for up to three steps. */
  yourSteps?: number;
  /** Starts a hydrate through the cost gate. */
  onHydrate: () => void; onJump: (stepId: string) => void; onDone: () => void;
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

  // A run first looks at all that is built, at once, and once more before it ends: no single step is worked on then.
  const looking = run.kind === "running" && !!lastLine && LOOKING_AT_BUILT.includes(lastLine) && !(plan ?? []).some(item => stepStatus(item, states) === "running");
  let headline = looking ? t("Checking what is already built") : runHeadline(run, operation?.label ?? null);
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
      headline = props.portal && !props.portal.waiting ? (title ? t("Working in Defender: {step}", { step: title }) : t("Working in Defender")) : t("Sign in in the window the app opened");
      if (!props.portal) headline = t("Working in Defender");
      detail = props.portal?.waiting ? t("The app goes on by itself once you are signed in. It gives up after 5 minutes.") : t("The card below shows how far it is.");
      break;
    case "cleanup":
      detail = lastLine ? tx(lastLine) : t("Removing what the lab created.");
      break;
    case "running":
      detail = sentences((looking || stepMessage || lastLine) ? tx(looking ? lastLine : stepMessage || lastLine) : t("Working…"),
        t("{done} of {total} steps done, usually {time} left. You can switch pages; keep the app open and the computer awake until it ends.", { done: run.done, total: run.total, time: minutesText(run.remaining) }));
      break;
    case "microsoft":
      detail = sentences(lastLine ? tx(lastLine) : t("Microsoft is working on it."),
        t("{done} of {total} steps done, usually {time} left. You can switch pages; keep the app open and the computer awake until it ends.", { done: run.done, total: run.total, time: minutesText(run.remaining) }));
      break;
    case "turn": {
      headline = props.yours > 1 ? t("{count} steps are yours to do", { count: props.yours }) : t("One step is yours to do");
      detail = props.yours > 1 ? t("The first one is right below; the next one follows when it is done.") : t("What to do is right below.");
      if (run.total - run.done === (props.yourSteps ?? props.yours)) detail = sentences(detail, t("Everything else is in place."));
      // Other steps can be built while this one waits for you.
      else if (run.canContinue) {
        detail = sentences(detail, t("Continue hydrating builds the steps that do not wait for you."));
        action = <button className="button" onClick={props.onHydrate} disabled={locked}><Icon name="play" size={15} />{t("Continue hydrating")}</button>;
      }
      // Ticks every second, so it stays out of the spoken status.
      if (nextCheck && !step?.selfAttested) countdown = t("The app checks again in {seconds} s.", { seconds: Math.max(0, Math.ceil((nextCheck - now) / 1000)) });
      // A check that could not look is said: the step is not simply "not done yet".
      if (props.checkError && !step?.selfAttested) {
        checkFailed = nextCheck ? t("The last automatic check could not look: {error}", { error: tx(props.checkError) })
          : t("The automatic checks stopped after {count} in a row could not look: {error} Choose Check now on the step below once that is fixed.", { count: AUTO_CHECK_FAILURES, error: tx(props.checkError) });
      }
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
      action = <button className="button primary" onClick={props.onDone}><Icon name="arrow" size={15} />{t("Open Overview")}</button>;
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
  const area = step && !looking ? areaOf(step.info.id) : null;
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
        const isActive = !looking && (run.kind === "running" || run.kind === "microsoft") && item.info.id === step?.info.id;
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
        {!operation && props.reading && plan && <span className="working-now"><Icon name="refresh" size={16} spin />{progress ? t("Reading the tenant again: {checked} of {total} steps checked", { checked: progress.checked, total: progress.total }) : t("Reading the tenant again…")}</span>}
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
  const { copied, refused, copy } = useCopy();
  const box = useRef<HTMLDivElement | null>(null);
  const pinned = useRef(true);
  useEffect(() => {
    const element = box.current;
    if (element && pinned.current) element.scrollTop = element.scrollHeight;
  }, [lines, open]);
  // Copied as written, in English, for whoever helps.
  const text = lines.map(line => `${timeOfDay(line.at)}  ${line.step ? `${line.step}: ` : ""}${line.text}`).join("\n");
  return <section className={`terminal ${live ? "live" : ""}`}>
    <div className="terminal-head">
      <button className="terminal-toggle" onClick={() => setOpen(!open)} aria-expanded={open}><Icon name="terminal" size={16} />{heading}<span>{lines.length === 1 ? t("1 line") : lines.length ? t("{count} lines", { count: lines.length }) : t("Nothing yet")}</span>{live && <i className="live-dot" aria-hidden="true" />}</button>
      {lines.length > 0 && <button className="button ghost small on-dark" onClick={() => copy("log", text)}><Icon name="copy" size={13} />{copied ? t("Copied") : t("Copy log")}</button>}
    </div>
    {refused && <p className="terminal-note" role="status">{t("This computer did not allow copying. Select the text and copy it with Ctrl+C (Cmd+C on a Mac).")}</p>}
    {open && <div className="terminal-body" ref={box} role="log" aria-label={heading} onScroll={event => { const el = event.currentTarget; pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24; }}>
      {lines.length === 0 ? <div className="terminal-empty">{live ? t("Every action and every check the app makes shows up here as it happens.") : t("Nothing has run since the app opened. Every action of the next run shows here.")}{live && <span className="caret" aria-hidden="true" />}</div>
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
  /** What the boxes of the steps that wait for you do. */
  actions: TurnActions;
  /** The steps whose instructions are shown at the top of the page, and the way there. */
  atTop?: string[]; onShowTurn?: (stepId: string) => void;
  /** Asks for your domain at the top of the page; none while it is asked there already. */
  onDomain?: () => void;
  /** Starts a hydrate through the same cost gate as the deck. */
  onHydrate: () => void; onRecheck: () => void; onError: (value: unknown) => void;
  onDiagnostics: () => void;
  /** Opens the Dehydrate page. */
  onDehydrate: () => void;
  /** Saves the sample users you confirmed may lend a license (Licenses step). */
  onSaveLenders: (ids: string[]) => Promise<void>;
  /** Opens a playbook on the Perception playbooks page. */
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
        <KeyText className="area-covers">{t(group.area.covers)}</KeyText>
        {group.steps.map(step => {
          const status = stepStatus(step, states);
          const isActive = step.info.id === activeId && (run.kind === "running" || run.kind === "microsoft");
          const shown: StepStatus = isActive ? "running" : status;
          const tree = step.info.id === SCENARIO_STEP && shown === "done" && step.inspection.status === "done";
          // Off in Lab options, but still in the lab: a run does nothing here, the user may want to.
          const left = shown === "done" && isLeftBehind(step);
          // What to do for this step is at the top of the page: the row only leads there.
          const web = WEB_ADDRESS_STEPS.includes(step.info.id);
          const atTop = shown === "waiting" && !!props.atTop?.includes(step.info.id);
          // The built scenario opens on its tree: what Perception gets from the lab.
          const expanded = openSteps[step.info.id] ?? (shown === "running" || (shown === "waiting" && !atTop) || shown === "failed" || shown === "blocked" || tree || left || (shown === "todo" && !!tenantQuestion([step])));
          const inspection = step.inspection;
          const message = tx(shownMessage(live[step.info.id]?.message || step.message
            || (inspection.status === "done" ? inspection.evidence : inspection.status === "blocked" ? inspection.reason : inspection.changes[0] ?? "")));
          const seconds = stepStarted[step.info.id] ? (now - stepStarted[step.info.id]) / 1000 : 0;
          // A Hydrate takes a check, or your word, only on a step it has come to in this run and left to you: one that still waits from an earlier run is refused until then.
          // The run's own updates say which steps it has come to. They are kept from the start of the operation and lost by a window reload: the button then stays off until the run ends.
          const checkLocked = props.checkLocked || (props.actions.hydrating && !stepStarted[step.info.id]);
          return <div key={step.info.id} ref={element => { rows.current[step.info.id] = element; }} className={`tl-step ${shown}${left ? " left" : ""}${isActive && run.kind === "microsoft" ? " ms" : ""}`}>
            <button className="tl-row" onClick={() => setOpenSteps({ ...openSteps, [step.info.id]: !expanded })} aria-expanded={expanded}>
              <span className={`tl-dot ${left ? "left" : shown}`}>{shown === "running" ? <Icon name="refresh" size={13} spin /> : left ? <Icon name="warning" size={13} /> : shown === "done" ? <Icon name="check" size={13} /> : shown === "waiting" ? <Icon name="hand" size={13} /> : shown === "failed" || shown === "blocked" ? <Icon name="warning" size={13} /> : null}</span>
              <StepIcon stepId={step.info.id} />
              <span className="tl-title">{tx(step.info.title)}<BetaTag names={step.previews ?? []} />{(shown !== "done" || left) && !atTop && !(expanded && (shown === "failed" || shown === "waiting" || left)) && message && <small>{message}</small>}</span>
              {step.info.estMonthlyUsd > 0 && <span className="tl-cost">{t("US${amount} a month", { amount: step.info.estMonthlyUsd })}</span>}
              <span className={`tl-state ${left ? "left" : shown}`}>{shown === "running" && seconds > 0 ? t("Working {time}", { time: clock(seconds) }) : left ? t(LEFT_TEXT) : t(STATUS_TEXT[shown])}</span>
            </button>
            {expanded && <div className="tl-body">
              {shown === "failed" && <div className="callout bad"><Icon name="warning" size={16} /><KeyText as="div"><strong>{t("Why it stopped")}</strong><KeyText>{message}</KeyText>
                {(step.previews ?? []).length > 0 && step.info.portalUrl && <KeyText>{t("If it keeps failing after an update, Microsoft may have changed a preview feature this step uses. You can also do the step in the portal; the link is below.")}</KeyText>}
                <KeyText>{t(DIAGNOSTICS_HINT)}</KeyText>
                <button className="button primary small" onClick={props.onHydrate} disabled={locked}><Icon name="play" size={13} />{t("Continue hydrating")}</button>
                <button className="button small" onClick={props.onDiagnostics} disabled={!!busy}><Icon name="zip" size={13} />{t("Save diagnostics")}</button></KeyText></div>}
              {shown === "blocked" && <div className="callout bad"><Icon name="info" size={16} /><div><strong>{t("Why it is blocked")}</strong><KeyText>{message}</KeyText>
                <button className="button primary small" onClick={props.onRecheck} disabled={locked}><Icon name="refresh" size={13} spin={props.reading} />{props.reading ? t("Reading…") : t("Re-check")}</button></div></div>}
              {left && <div className="callout turn"><Icon name="warning" size={16} /><div><strong>{t("Off in Lab options, but still in the lab")}</strong><KeyText>{message}</KeyText>
                <KeyText>{t("Turning an option off removes nothing that is already built, so a run leaves this as it is.")}</KeyText>
                {/* Only opens a page, as the sidebar does: never held back by a run or a plan read. */}
                <button className="button small" onClick={props.onDehydrate}><Icon name="arrow" size={13} />{t("Open Dehydrate")}</button></div></div>}
              {tenantQuestion([step]) && <div className="callout turn"><Icon name="info" size={16} /><div><strong>{t("The app asks first")}</strong><KeyText>{message}</KeyText></div></div>}
              {shown === "blocked" && step.info.id === "licenses" && lab.options && <BorrowLicenses labId={lab.labId} options={lab.options} mode="step" locked={locked} onLenders={props.onSaveLenders} onError={props.onError} />}
              {atTop && <button className="button small" onClick={() => props.onShowTurn?.(step.info.id)}><Icon name="hand" size={13} />{t("Show me what to do")}</button>}
              {shown === "waiting" && !atTop && <TurnBox step={step} lab={lab} message={message} checkedAt={props.checks[step.info.id] ?? 0} checkLocked={checkLocked} actions={props.actions} />}
              {web && shown !== "done" && !atTop && (step.records ?? []).some(record => record.value) && <RecordRows records={step.records!} unknown={t("Known once Azure has it")} />}
              {step.info.id === WEB_ADDRESS_STEPS[0] && !!lab.options?.juiceShop && !!props.onDomain && !locked && <button className="button small" onClick={props.onDomain}><Icon name="globe" size={13} />{lab.options.juiceDomain ? t("Use another domain") : t("Use a domain of mine")}</button>}
              {(step.queries ?? []).length > 0 && !atTop && <HuntingQueries queries={step.queries!} open={shown === "waiting"} onError={props.onError} />}
              <KeyText className="tl-why">{tx(step.info.why)}</KeyText>
              {(step.previews ?? []).length > 0 && <p className="tl-preview"><Icon name="info" size={14} /><KeyText as="span">{t("Uses a Microsoft preview feature: {features}. Microsoft can change it without notice.", { features: and(step.previews!.map(tx)) })}</KeyText></p>}
              {inspection.status === "needed" && inspection.changes.length > 0 && shown !== "done" && shown !== "waiting" && <ul className="change-list">{inspection.changes.map(change => <li key={change}>{tx(change)}</li>)}</ul>}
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

/** Stop: the run ends after the change under way, never in the middle of one. */
function StopButton({ labId }: { labId: string }) {
  const [state, setState] = useState<"idle" | "asking" | "stopping">("idle");
  const [error, setError] = useState("");
  // The Stop button is replaced by the question: after Keep running, focus goes back to the new one.
  const stopButton = useRef<HTMLButtonElement | null>(null);
  const question = useConfirmFocus<HTMLSpanElement>(state === "asking", stopButton);
  const stop = useCallback(() => {
    setState("stopping");
    invoke<string>("stop_operation", { labId }).catch(e => { setError(engineError(e)); setState("idle"); });
  }, [labId]);
  if (state === "stopping") return <span className="chip run"><Icon name="clock" size={13} />{t("Stopping after the change under way…")}</span>;
  if (state === "asking") return <span ref={question} tabIndex={-1} className="chip turn" role="alertdialog" aria-label={t("Stop")}>
    {t("Stop after the change under way? Continue hydrating picks up later.")}
    <button className="link-button" onClick={stop}>{t("Stop")}</button>
    <button className="link-button" onClick={() => setState("idle")}>{t("Keep running")}</button>
  </span>;
  return <>
    <button ref={stopButton} className="chip" onClick={() => setState("asking")} title={t("Stops safely: the change under way is finished first")}>{t("Stop")}</button>
    {error && <span className="chip bad">{tx(error)}</span>}
  </>;
}
