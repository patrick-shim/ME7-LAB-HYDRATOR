import { useCallback, useEffect, useMemo, useRef, useState, type MutableRefObject, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useEvent } from "./events";
import { clock, fillGuide, groupByStage, minutesText, monthlyUsdText, remainingCost, runHeadline, runStatus, settleInterrupted, stepStatus, typicalMinutes, type CommandResult, type RunStatus, type StepStatus, keepNewer } from "./lab-view";
import { Icon, openLink } from "./ui";
import type { LabProfile, LogLine, Operation, PlanProgress, PlannedStep, StepState, StepUpdate } from "./types";

const IN_APP_PORTAL_STEPS = ["defender-intune", "defender-portal", "defender-urbac"];

interface Props {
  lab: LabProfile;
  operation: Operation | null;
  log: LogLine[];
  stepStarted: Record<string, number>;
  onDone: () => void;
  onError: (value: unknown) => void;
  /** Runs a long operation so the app can tell its outcome from the command result. */
  runOperation: (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
}

/** Hydrate: one status deck that always says what is happening, a live log, and a compact timeline. */
export function HydratePage({ lab, operation, log, stepStarted, onDone, onError, runOperation }: Props) {
  const [rawPlan, setPlan] = useState<PlannedStep[] | null>(null);
  const [live, setLive] = useState<Record<string, { state: StepState; message: string }>>({});
  const [busy, setBusy] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const [progress, setProgress] = useState<PlanProgress | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [planError, setPlanError] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const running = operation && operation.labId === lab.labId ? operation : null;
  const locked = !!operation || !!busy || reading;
  const rows = useRef<Record<string, HTMLDivElement | null>>({});

  useEffect(() => { const timer = window.setInterval(() => setNow(Date.now()), 1000); return () => window.clearInterval(timer); }, []);
  // When each live update arrived, so a plan read keeps updates newer than itself.
  const liveAt = useRef<Record<string, number>>({});
  useEvent<StepUpdate>("lab-progress", useCallback(update => {
    liveAt.current[update.stepId] = Date.now();
    setLive(previous => ({ ...previous, [update.stepId]: { state: update.state, message: update.message } }));
  }, []));
  useEvent<PlanProgress>("plan-progress", useCallback(update => setProgress(update), []));

  const loadPlan = useCallback(async () => {
    setReading(true); setProgress(null); setPlanError(null);
    const started = Date.now();
    try {
      setPlan(await invoke<PlannedStep[]>("plan_lab", { labId: lab.labId }));
      // Keep what a running operation reported while the plan was being read.
      setLive(previous => keepNewer(previous, liveAt.current, started));
    }
    catch (value) { setPlanError(String(value)); onError(value); }
    finally { setReading(false); }
  }, [lab.labId, onError]);

  useEffect(() => { loadPlan(); }, [loadPlan]);

  // When an operation ends (started here or elsewhere), show the tenant as it is now.
  const runningKind = running?.kind ?? null;
  const previousKind = useRef<string | null>(runningKind);
  useEffect(() => {
    if (previousKind.current && !runningKind && !busy) loadPlan();
    previousKind.current = runningKind;
  }, [runningKind, busy, loadPlan]);

  async function hydrate() {
    setBusy("hydrate"); setNote(null);
    await runOperation(lab.labId, "hydrate", () => invoke("hydrate_lab", { labId: lab.labId }));
    setBusy(null);
    await loadPlan();
  }

  async function runInPortal(stepId: string) {
    setBusy(stepId); setNote(null);
    const result = await runOperation(lab.labId, "portal", () => invoke<string>("run_in_portal", { labId: lab.labId, stepId }));
    if (result.ok && typeof result.value === "string") setNote(result.value);
    setBusy(null);
    await loadPlan();
  }

  async function verify(stepId: string) {
    setBusy(stepId);
    try {
      // The button reads "I've done it" only on steps Microsoft offers no way to check.
      const done = plan?.find(step => step.info.id === stepId)?.selfAttested ?? false;
      const ok = await invoke<boolean>("verify_guided", { labId: lab.labId, stepId, done });
      if (!ok) onError("Not visible yet. Finish the portal step, wait a minute or two, and check again.");
    } catch (value) { onError(value); }
    setBusy(null);
    await loadPlan();
  }

  // With nothing running, a step the journal left "running" was interrupted: show it as failed.
  const active = !!running || !!busy;
  const { plan, states } = useMemo(() => {
    const liveStates: Record<string, StepState> = Object.fromEntries(Object.entries(live).map(([id, value]) => [id, value.state]));
    if (!rawPlan || active) return { plan: rawPlan, states: liveStates };
    const settled = settleInterrupted(rawPlan, liveStates);
    return { plan: settled.plan, states: settled.live };
  }, [rawPlan, live, active]);
  const run = runStatus(plan, states, running, planError);

  // Every way to start a hydrate goes through this gate: recurring Azure billing starts only after the user has seen the amount.
  const [confirmCost, setConfirmCost] = useState(false);
  const deck = useRef<HTMLElement | null>(null);
  const cost = plan ? remainingCost(plan, states) : { steps: [], total: 0 };
  const startHydrate = () => {
    // Only the confirmation's own Start button goes past the gate; a second click elsewhere just shows it again.
    if (cost.total > 0) { setConfirmCost(true); deck.current?.scrollIntoView({ behavior: "smooth", block: "nearest" }); return; }
    hydrate();
  };
  const confirmHydrate = () => { setConfirmCost(false); hydrate(); };

  // Portal steps the app can observe are checked every 20 seconds.
  const watched = (plan ?? []).filter(step => !step.selfAttested && stepStatus(step, states) === "waiting").map(step => step.info.id).join(",");
  const [nextCheck, setNextCheck] = useState(0);
  useEffect(() => {
    if (!watched || locked) return;
    setNextCheck(Date.now() + 20000);
    const timer = window.setInterval(async () => {
      setNextCheck(Date.now() + 20000);
      for (const stepId of watched.split(",")) {
        const ok = await invoke<boolean>("verify_guided", { labId: lab.labId, stepId, done: false }).catch(() => false);
        if (ok) { await loadPlan(); return; }
      }
    }, 20000);
    return () => window.clearInterval(timer);
  }, [watched, locked, lab.labId, loadPlan]);

  // Keep the step that matters in view as the run moves on.
  const focusId = run.step?.info.id ?? null;
  useEffect(() => {
    if (focusId && run.kind !== "ready") rows.current[focusId]?.scrollIntoView({ behavior: "smooth", block: "nearest" });
  }, [focusId, run.kind]);

  const jump = (id: string) => rows.current[id]?.scrollIntoView({ behavior: "smooth", block: "center" });

  return <>
    <RunDeck deckRef={deck} cost={cost} confirmCost={confirmCost} onCancelCost={() => setConfirmCost(false)} onConfirmCost={confirmHydrate} run={run} plan={plan} states={states} live={live} operation={running} progress={progress} reading={reading} log={log} planError={planError} onRecheck={loadPlan}
      stepStarted={stepStarted} now={now} busy={busy} locked={locked} nextCheck={watched && !locked ? nextCheck : 0}
      onHydrate={startHydrate} onPortal={runInPortal} onJump={jump} onDone={onDone} />
    {note && <div className="notice success" role="status"><Icon name="check" size={17} /><div>{note}</div></div>}
    <ActivityLog lines={log} />
    {plan && <Timeline plan={plan} states={states} live={live} lab={lab} run={run} rows={rows} stepStarted={stepStarted} now={now}
      busy={busy} locked={locked} reading={reading} onHydrate={startHydrate} onRecheck={loadPlan} onPortal={runInPortal} onVerify={verify} onError={onError} />}
    <div className="run-footer"><button className="button small ghost" onClick={loadPlan} disabled={reading || locked}><Icon name="refresh" size={13} spin={reading} />{reading ? "Reading…" : "Re-check the tenant"}</button></div>
  </>;
}

// ------------------------------------------------------------------ status deck

const GLYPH: Record<RunStatus["kind"], { icon: "refresh" | "play" | "hand" | "cross" | "check" | "clock"; spin?: boolean }> = {
  reading: { icon: "refresh", spin: true },
  error: { icon: "cross" },
  ready: { icon: "play" },
  blocked: { icon: "hand" },
  portal: { icon: "hand" },
  cleanup: { icon: "refresh", spin: true },
  running: { icon: "refresh", spin: true },
  microsoft: { icon: "clock" },
  turn: { icon: "hand" },
  failed: { icon: "cross" },
  done: { icon: "check" },
};

export function RunDeck(props: {
  run: RunStatus; plan: PlannedStep[] | null; states: Record<string, StepState>; live: Record<string, { state: StepState; message: string }>;
  operation: Operation | null; progress: PlanProgress | null; reading: boolean; log: LogLine[]; stepStarted: Record<string, number>; now: number;
  busy: string | null; locked: boolean; nextCheck: number; planError: string | null; onRecheck: () => void;
  deckRef: MutableRefObject<HTMLElement | null>; cost: { steps: { title: string; usd: number }[]; total: number }; confirmCost: boolean; onCancelCost: () => void; onConfirmCost: () => void;
  /** Starts a hydrate through the cost gate. */
  onHydrate: () => void; onPortal: (stepId: string) => void; onJump: (stepId: string) => void; onDone: () => void;
}) {
  const { run, plan, states, live, operation, progress, log, stepStarted, now, busy, locked, nextCheck, cost, confirmCost } = props;
  const step = run.step;
  const title = step?.info.title ?? "";
  const lastLine = [...log].reverse().find(line => line.level === "wait" || line.level === "info")?.text;
  const stepSeconds = step && stepStarted[step.info.id] ? (now - stepStarted[step.info.id]) / 1000 : 0;
  const runSeconds = operation ? (now - Date.parse(operation.startedAt)) / 1000 : 0;
  const usual = step ? typicalMinutes(step.info.id) : [0, 0] as [number, number];
  const startHydrate = props.onHydrate;
  const stepMessage = live[step?.info.id ?? ""]?.message ?? "";

  const headline = runHeadline(run, operation?.label ?? null, stepMessage);
  let detail = "";
  let action: ReactNode = null;
  switch (run.kind) {
    case "reading":
      detail = progress ? `${progress.checked} of ${progress.total} steps checked. Nothing changes while the app reads.` : "Nothing changes while the app reads.";
      break;
    case "ready":
      detail = `${run.total - run.done} of ${run.total} steps left, usually ${minutesText(run.remaining)}. First: ${title}.`;
      if (cost.total > 0) detail += ` Adds ${monthlyUsdText(cost.total)} in Azure charges.`;
      action = <button className="button primary" onClick={startHydrate} disabled={locked || confirmCost}><Icon name="play" size={15} />{run.done === 0 ? "Hydrate lab" : "Continue hydrating"}</button>;
      break;
    case "error":
      detail = props.planError ?? "";
      action = <button className="button primary" onClick={props.onRecheck}><Icon name="refresh" size={15} />Re-check</button>;
      break;
    case "blocked":
      detail = step?.inspection.status === "blocked" ? step.inspection.reason : step?.message ?? "";
      action = <button className="button primary" onClick={props.onRecheck} disabled={locked}><Icon name="refresh" size={15} />Re-check</button>;
      break;
    case "portal":
      detail = stepMessage || `The app is waiting for you to sign in there${title ? ` to finish: ${title}` : ""}. It gives up after 5 minutes.`;
      break;
    case "cleanup":
      detail = lastLine ?? "Removing what the lab created.";
      break;
    case "running":
      detail = stepMessage || lastLine || "Working…";
      break;
    case "microsoft":
      detail = lastLine ?? "Microsoft is working on it.";
      break;
    case "turn":
      detail = step && IN_APP_PORTAL_STEPS.includes(step.info.id)
        ? "The app can do this in its own Defender window. Sign in there once."
        : `One change in the Microsoft portal; the steps are below.${nextCheck ? ` The app checks again in ${Math.max(0, Math.ceil((nextCheck - now) / 1000))} s.` : ""}`;
      action = step && IN_APP_PORTAL_STEPS.includes(step.info.id)
        ? <button className="button primary" onClick={() => props.onPortal(step.info.id)} disabled={locked}><Icon name={busy === step.info.id ? "refresh" : "play"} size={15} spin={busy === step.info.id} />{busy === step.info.id ? "Working in Defender…" : "Do it for me"}</button>
        : <button className="button primary" onClick={() => step && props.onJump(step.info.id)}><Icon name="hand" size={15} />Show me what to do</button>;
      break;
    case "failed":
      detail = `${step?.message || live[step?.info.id ?? ""]?.message || "This step failed."} Continue hydrating re-checks it and carries on with the rest.`;
      action = <button className="button primary" onClick={startHydrate} disabled={locked || confirmCost} title="Runs the lab from where it stopped: re-checks every step and carries on past this one"><Icon name="play" size={15} />Continue hydrating</button>;
      break;
    case "done":
      detail = `All ${run.total} steps are in place.`;
      action = <button className="button primary" onClick={props.onDone}><Icon name="arrow" size={15} />Open lab overview</button>;
      break;
  }

  const counts = plan ? countByStatus(plan, states) : null;
  return <section ref={props.deckRef} className={`run-deck run-${run.kind}`} aria-live="polite">
    <div className="run-head">
      <span className="run-glyph"><Icon name={GLYPH[run.kind].icon} size={22} spin={GLYPH[run.kind].spin} /></span>
      <div className="run-text"><h2>{headline}</h2><p>{detail}</p></div>
      {action && <div className="run-action">{action}</div>}
    </div>
    {confirmCost && <div className="notice" role="alertdialog" aria-label="Confirm the monthly cost">
      <div>
        <strong>This run starts about US${cost.total} a month in Azure charges</strong> until you dehydrate or save cost:
        <ul>{cost.steps.map(item => <li key={item.title}>{item.title}: about US${item.usd} a month</li>)}</ul>
        <div className="row">
          <button className="button primary small" onClick={props.onConfirmCost} disabled={locked}>Start, {monthlyUsdText(cost.total)}</button>
          <button className="button small ghost" onClick={props.onCancelCost}>Cancel</button>
        </div>
      </div>
    </div>}
    {plan && <div className="run-track" role="img" aria-label={`${run.done} of ${run.total} steps in place`}>
      {plan.map(item => {
        const status = stepStatus(item, states);
        const active = (run.kind === "running" || run.kind === "microsoft") && item.info.id === step?.info.id;
        return <button key={item.info.id} className={`run-seg ${active ? "active" : status}`} title={item.info.title} onClick={() => props.onJump(item.info.id)} />;
      })}
    </div>}
    <div className="run-meta">
      {counts && <>
        <button className="chip done" onClick={() => counts.first.done && props.onJump(counts.first.done)}><Icon name="check" size={12} />{counts.done} in place</button>
        {counts.todo > 0 && <button className="chip" onClick={() => counts.first.todo && props.onJump(counts.first.todo)}>{counts.todo} to do</button>}
        {counts.waiting > 0 && <button className="chip turn" onClick={() => counts.first.waiting && props.onJump(counts.first.waiting)}>{counts.waiting} your turn</button>}
        {counts.failed > 0 && <button className="chip failed" onClick={() => counts.first.failed && props.onJump(counts.first.failed)}>{counts.failed} failed</button>}
        {counts.blocked > 0 && <button className="chip turn" onClick={() => counts.first.blocked && props.onJump(counts.first.blocked)}>{counts.blocked} blocked</button>}
      </>}
      {operation && <span className="run-clock"><Icon name="clock" size={12} />{step && stepSeconds > 0 ? `this step ${clock(stepSeconds)} · ` : ""}total {clock(runSeconds)}{step && usual[1] > 1 ? ` · usually ${minutesText(usual)}` : ""}</span>}
      {!operation && run.kind === "ready" && <span className="run-clock"><Icon name="clock" size={12} />usually {minutesText(run.remaining)} in all</span>}
    </div>
  </section>;
}

function countByStatus(plan: PlannedStep[], states: Record<string, StepState>) {
  const counts = { done: 0, todo: 0, waiting: 0, failed: 0, blocked: 0, first: {} as Partial<Record<"done" | "todo" | "waiting" | "failed" | "blocked", string>> };
  for (const step of plan) {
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

export function ActivityLog({ lines }: { lines: LogLine[] }) {
  const [open, setOpen] = useState(true);
  const box = useRef<HTMLDivElement | null>(null);
  const pinned = useRef(true);
  useEffect(() => {
    const element = box.current;
    if (element && pinned.current) element.scrollTop = element.scrollHeight;
  }, [lines, open]);
  const text = lines.map(line => `${timeOfDay(line.at)}  ${line.text}`).join("\n");
  return <section className="activity">
    <div className="activity-head">
      <button className="activity-toggle" onClick={() => setOpen(!open)} aria-expanded={open}><Icon name="chevron" size={11} />Activity<span>{lines.length ? `${lines.length} lines` : "nothing yet"}</span></button>
      {lines.length > 0 && <button className="button ghost small" onClick={() => navigator.clipboard?.writeText(text)}>Copy log</button>}
    </div>
    {open && <div className="activity-body" ref={box} onScroll={event => { const el = event.currentTarget; pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24; }}>
      {lines.length === 0 ? <div className="activity-empty">Every action and every check the app makes shows up here as it happens.</div>
        : lines.map((line, index) => <div key={index} className={`log-line ${line.level}`}><time>{timeOfDay(line.at)}</time><i /><span>{line.text}</span></div>)}
    </div>}
  </section>;
}

// ------------------------------------------------------------------ timeline

const STATUS_TEXT: Record<StepStatus, string> = { done: "Done", running: "Working", waiting: "Your turn", failed: "Failed", blocked: "Blocked", todo: "To do" };

export function Timeline(props: {
  plan: PlannedStep[]; states: Record<string, StepState>; live: Record<string, { state: StepState; message: string }>; lab: LabProfile; run: RunStatus;
  rows: MutableRefObject<Record<string, HTMLDivElement | null>>; stepStarted: Record<string, number>; now: number;
  busy: string | null; locked: boolean; reading: boolean;
  /** Starts a hydrate through the same cost gate as the deck. */
  onHydrate: () => void; onRecheck: () => void; onPortal: (stepId: string) => void; onVerify: (stepId: string) => void; onError: (value: unknown) => void;
}) {
  const { plan, states, live, lab, run, rows, stepStarted, now, busy, locked } = props;
  const [openStages, setOpenStages] = useState<Record<string, boolean>>({});
  const [openSteps, setOpenSteps] = useState<Record<string, boolean>>({});
  const activeId = run.kind === "ready" ? null : run.step?.info.id;

  return <div className="timeline">{groupByStage(plan).map(group => {
    const statuses = group.steps.map(step => stepStatus(step, states));
    const done = statuses.filter(status => status === "done").length;
    const busyStage = statuses.some(status => status !== "done" && status !== "todo") || group.steps.some(step => step.info.id === activeId);
    const open = openStages[group.stage] ?? (done < group.steps.length || busyStage);
    return <section key={group.stage} className={`stage ${done === group.steps.length ? "complete" : ""}`}>
      <button className="stage-head" onClick={() => setOpenStages({ ...openStages, [group.stage]: !open })} aria-expanded={open}>
        <span className={`stage-mark ${done === group.steps.length ? "done" : ""}`}>{done === group.steps.length ? <Icon name="check" size={12} /> : `${done}/${group.steps.length}`}</span>
        <strong>{group.stage}</strong>
        <span className="stage-count">{done === group.steps.length ? "all in place" : `${done} of ${group.steps.length} in place`}</span>
        <Icon name="chevron" size={11} />
      </button>
      {open && <div className="stage-steps">{group.steps.map(step => {
        const status = stepStatus(step, states);
        const isActive = step.info.id === activeId && (run.kind === "running" || run.kind === "microsoft");
        const shown: StepStatus = isActive ? "running" : status;
        const expanded = openSteps[step.info.id] ?? (shown === "running" || shown === "waiting" || shown === "failed" || shown === "blocked");
        const inspection = step.inspection;
        const message = live[step.info.id]?.message || step.message
          || (inspection.status === "done" ? inspection.evidence : inspection.status === "blocked" ? inspection.reason : inspection.changes[0] ?? "");
        const seconds = stepStarted[step.info.id] ? (now - stepStarted[step.info.id]) / 1000 : 0;
        return <div key={step.info.id} ref={element => { rows.current[step.info.id] = element; }} className={`tl-step ${shown}`}>
          <button className="tl-row" onClick={() => setOpenSteps({ ...openSteps, [step.info.id]: !expanded })} aria-expanded={expanded}>
            <span className={`tl-dot ${shown}`}>{shown === "running" ? <Icon name="refresh" size={12} spin /> : shown === "done" ? <Icon name="check" size={12} /> : shown === "waiting" ? <Icon name="hand" size={12} /> : shown === "failed" || shown === "blocked" ? <Icon name="cross" size={12} /> : null}</span>
            <span className="tl-title">{step.info.title}{shown !== "done" && !(expanded && shown === "failed") && message && <small>{message}</small>}</span>
            {step.info.estMonthlyUsd > 0 && <span className="tl-cost">~${step.info.estMonthlyUsd}/mo</span>}
            <span className={`tl-state ${shown}`}>{shown === "running" && seconds > 0 ? `Working · ${clock(seconds)}` : STATUS_TEXT[shown]}</span>
          </button>
          {expanded && <div className="tl-body">
            {shown === "failed" && <div className="tl-failed"><Icon name="info" size={15} /><div><strong>Why it stopped</strong><p>{message}</p>
              <button className="button primary small" onClick={props.onHydrate} disabled={locked}><Icon name="refresh" size={13} />Try again</button></div></div>}
            {shown === "blocked" && <div className="tl-failed"><Icon name="info" size={15} /><div><strong>Why it is blocked</strong><p>{message}</p>
              <button className="button primary small" onClick={props.onRecheck} disabled={locked}><Icon name="refresh" size={13} spin={props.reading} />{props.reading ? "Reading…" : "Re-check"}</button></div></div>}
            {shown === "waiting" && <TurnBox step={step} lab={lab} busy={busy} locked={locked} onPortal={props.onPortal} onVerify={props.onVerify} onError={props.onError} />}
            <p className="tl-why">{step.info.why}</p>
            {inspection.status === "needed" && inspection.changes.length > 0 && shown !== "done" && <ul className="change-list">{inspection.changes.map(change => <li key={change}>{change}</li>)}</ul>}
            {shown === "done" && inspection.status === "done" && <p className="tl-evidence"><Icon name="check" size={12} />{inspection.evidence}</p>}
            <div className="check-links">
              {step.info.portalUrl && <button className="button inline-link" onClick={() => openLink(step.info.portalUrl!).catch(props.onError)}>Open in the portal <Icon name="external" size={12} /></button>}
              <button className="button inline-link" onClick={() => openLink(step.info.learnUrl).catch(props.onError)}>Microsoft documentation <Icon name="external" size={12} /></button>
            </div>
          </div>}
        </div>;
      })}</div>}
    </section>;
  })}</div>;
}

function TurnBox({ step, lab, busy, locked, onPortal, onVerify, onError }: {
  step: PlannedStep; lab: LabProfile; busy: string | null; locked: boolean;
  onPortal: (stepId: string) => void; onVerify: (stepId: string) => void; onError: (value: unknown) => void;
}) {
  const inApp = IN_APP_PORTAL_STEPS.includes(step.info.id);
  return <div className="turn-box">
    {inApp && <div className="turn-primary">
      <div><strong>The app can do this for you.</strong> It opens Microsoft Defender in its own window; sign in there once and it makes the change, checks it and carries on.</div>
      <button className="button primary small" onClick={() => onPortal(step.info.id)} disabled={locked}><Icon name={busy === step.info.id ? "refresh" : "play"} size={13} spin={busy === step.info.id} />{busy === step.info.id ? "Working in Defender…" : "Do it for me"}</button>
    </div>}
    {step.guide.length > 0 && <details className="turn-manual" open={!inApp}>
      <summary>{inApp ? "Or do it yourself in the portal" : `${step.guide.length} clicks in the Microsoft portal`}</summary>
      <ol className="guide-steps">{step.guide.map((item, index) => <li key={index}>
        <div className="guide-action">{fillGuide(item.action, lab)}{item.control && <> <span className="ui-chip">{fillGuide(item.control, lab)}</span></>}</div>
        {item.value && <div className="guide-value"><code>{fillGuide(item.value, lab)}</code><button className="button ghost small" onClick={() => navigator.clipboard?.writeText(fillGuide(item.value!, lab))}>Copy</button></div>}
        {item.expect && <div className="guide-expect"><Icon name="check" size={12} />{item.expect}</div>}
        {item.url && <button className="button small" onClick={() => openLink(item.url!).catch(onError)}>Open this page<Icon name="external" size={12} /></button>}
      </li>)}</ol>
      <p className="guide-note">{step.selfAttested ? "Microsoft offers no way for the app to check this one, so choose \"I've done it\" when you finish." : "The app checks every 20 seconds and moves on by itself once it sees the change."}</p>
      <button className={`button small${step.selfAttested ? " primary" : ""}`} onClick={() => onVerify(step.info.id)} disabled={locked}><Icon name={busy === step.info.id ? "refresh" : "check"} size={13} spin={busy === step.info.id} />{step.selfAttested ? "I've done it" : "Check now"}</button>
    </details>}
  </div>;
}
