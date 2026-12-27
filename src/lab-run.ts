import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isCleanup } from "./cleanup";
import { useEvent } from "./events";
import { english, t, tx } from "./i18n";
import { blockedReason, notificationTitle, operationOutcome, stepsUnderWay, type CommandResult, type EndNotice, type RunOperation, type RunningStep } from "./lab-view";
import { askToNotify, notify, notifyAway } from "./notify";
import { ownRuns } from "./own-run";
import { desktop, engineError } from "./ui";
import { yourTurn } from "./your-turn";
import type { CleanupKind, DehydrateReport, LogLine, Operation, StepUpdate } from "./types";

/** What the end of a run says, on which lab. Said when it is drawn, so it follows a change of language. */
export interface RunEnd { say: () => EndNotice; labId: string; kind: Operation["kind"]; outside?: boolean }

/** How long the end of a run waits for the answer of the command that started it. */
const ANSWER_MS = 10_000;

const sameOperation = (a: Operation | null, b: Operation | null) => a?.labId === b?.labId && a?.kind === b?.kind && a?.startedAt === b?.startedAt;

/**
 * The operation the engine runs, followed for the whole window: its steps,
 * its live log and how it ended. Kept above the pages, so it survives going
 * from one to another.
 */
export function useLabRun({ onAsk, onError, onRefused }: {
  /** The window sends a command: what an earlier one said is over. */
  onAsk: () => void;
  onError: (value: unknown) => void;
  /** A command was refused or failed; said here or at the end of its run. */
  onRefused: (labId: string, value: unknown) => void;
}) {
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

  const [log, setLog] = useState<LogLine[]>([]);
  const addLog = useCallback((level: LogLine["level"], text: string, step?: string) => setLog(previous => [...previous.slice(-499), { at: Date.now(), level, text, ...(step ? { step } : {}) }]), []);
  const [stepStarted, setStepStarted] = useState<Record<string, number>>({});
  // The steps the run works on now, oldest first: two while a step waits on
  // Microsoft and the run builds what became ready meanwhile. The pill and the
  // banner name the newest, and go back to the waiting one when it ends.
  const [underWay, setUnderWay] = useState<RunningStep[]>([]);
  // Steps of the run under way that wait for you: shown on every page, since the run goes on meanwhile.
  const [needYou, setNeedYou] = useState<string[]>([]);
  const outcomes = useRef<Record<string, StepUpdate>>({});
  const names = useRef(titles);
  names.current = titles;
  // Told while the run goes on, when you look at something else: nothing else says so then.
  const [turn] = useState(() => yourTurn(ids => {
    const steps = ids.map(id => tx(names.current[id] ?? id)).join("; ");
    void notifyAway(ids.length === 1
      ? t("{step}. The run goes on meanwhile.", { step: steps })
      : t("{count} steps need you: {steps}. The run goes on meanwhile.", { count: ids.length, steps }), t("Your turn"));
  }));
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
    if (update.state === "running") setStepStarted(previous => previous[update.stepId] && now - previous[update.stepId] < 3600_000 ? previous : { ...previous, [update.stepId]: now });
    const blocked = blockedReason(update);
    turn.step(update.stepId, update.state === "waiting_for_user" || blocked !== null);
    const level: LogLine["level"] = update.state === "done" ? "done" : update.state === "failed" ? "error" : update.state === "waiting_for_user" || blocked !== null ? "turn" : "info";
    if (blocked !== null) addLog(level, english("{0} needs you first: {1}", title, blocked));
    else addLog(level, update.message, title);
  }, [titles, addLog, turn]));
  useEvent<{ stepId: string; message: string }>("lab-activity", useCallback(note => addLog("wait", note.message), [addLog]));
  // Dehydrate and tenant setup report progress as plain lines: keep them in the same log.
  const plain = useCallback((message: string) => addLog("info", message), [addLog]);
  useEvent<string>("dehydrate-progress", plain);
  useEvent<string>("setup-progress", plain);

  const [runs] = useState(ownRuns);
  const [ended, setEnded] = useState<RunEnd | null>(null);
  // Counts what the end of a run waits for: the engine's end, and the command's answer.
  const [settled, setSettled] = useState(0);
  const [cleanupReport, setCleanupReport] = useState<{ labId: string; kind: CleanupKind; report: DehydrateReport } | null>(null);
  const runOperation = useCallback<RunOperation>(async (labId, kind, call) => {
    onAsk();
    const run = runs.ask(labId, kind);
    if (kind === "hydrate" || isCleanup(kind)) void askToNotify();
    if (isCleanup(kind)) setCleanupReport(null);
    let result: CommandResult;
    // The engine's own English: operationOutcome reads it for what happened, and it is translated where it is shown.
    try { result = { ok: true, value: await call() }; } catch (value) { result = { ok: false, error: engineError(value) }; onRefused(labId, value); }
    if (result.ok && isCleanup(kind)) setCleanupReport({ labId, kind, report: result.value as DehydrateReport });
    if (runs.answered(run, result)) setSettled(count => count + 1);
    else if (!result.ok) onError(result.error);
    return result;
  }, [runs, onAsk, onError, onRefused]);

  const [operation, setOperation] = useState<Operation | null>(null);
  const known = useRef<Operation | null>(null);
  // Said as it arrives, not when it is drawn: the first step's news can
  // follow within a moment, and belongs to the run that began.
  const follow = useCallback((next: Operation | null) => {
    const last = known.current;
    if (sameOperation(last, next)) return;
    known.current = next;
    setOperation(next);
    // A Hydrate that builds the lab anew goes on under the lab's new id.
    if (last && next && last.kind === next.kind && last.startedAt === next.startedAt) return;
    if (last) {
      addLog("info", english("{0} ended.", last.label));
      runs.ended(last);
      setSettled(count => count + 1);
    }
    setUnderWay([]); setNeedYou([]); turn.reset();
    if (next?.kind === "update") addLog("info", english("{0}. The app restarts by itself.", next.label));
    else if (next) {
      addLog("info", english("{0} started.", next.label));
      setStepStarted({}); setEnded(null);
      outcomes.current = {};
      runs.began(next);
    }
  }, [addLog, runs, turn]);
  const heard = useRef(0);
  useEvent<Operation | null>("operation", useCallback(next => { heard.current += 1; follow(next); }, [follow]));
  // Events can be missed (a window reload, a run started from the command
  // line): re-read every 5 s. An event that came meanwhile is newer than the read.
  useEffect(() => {
    if (!desktop) return;
    const read = () => {
      const before = heard.current;
      invoke<Operation | null>("current_operation").then(next => { if (heard.current === before) follow(next); }).catch(() => {});
    };
    read();
    const timer = window.setInterval(read, 5000);
    return () => window.clearInterval(timer);
  }, [follow]);

  useEffect(() => {
    const run = operation ? null : runs.toReport();
    if (!run) return;
    const { was, own } = run;
    const report = () => {
      if (!runs.reported(run)) return;
      const result = own?.result ?? null;
      // A leftover search reports on its own page; no end notice or notification for it,
      // but a refusal (another computer runs the lab, for example) is shown.
      // An update restarts the app; if it fails, the Updates line says why.
      if (was.kind === "sweep") { if (result && !result.ok) onError(result.error); return; }
      if (was.kind === "update") return;
      const steps = Object.values(outcomes.current);
      const say = () => operationOutcome(was.label, steps, result, id => titles[id] ?? id, !!own);
      const next = say();
      setEnded({ say, labId: was.labId, kind: was.kind, outside: !own });
      // A run started elsewhere reports there; only failures and turns are worth a notification here.
      if (own || next.tone !== "done") notify(next.items.length ? `${next.text} ${next.items.join("; ")}` : next.text, notificationTitle(next.tone));
    };
    if (!own || own.result) { report(); return; }
    const timer = window.setTimeout(report, ANSWER_MS);
    return () => window.clearTimeout(timer);
  }, [settled, operation, titles, runs, onError]);

  const step = underWay[underWay.length - 1] ?? null;
  const labRenamed = useCallback((from: string, to: string) => runs.renamed(from, to), [runs]);
  return { operation, titles, step, waits: !!step && waitSteps.has(step.id), needYou, stepStarted, log, addLog, ended, setEnded, cleanupReport, runOperation, labRenamed };
}
