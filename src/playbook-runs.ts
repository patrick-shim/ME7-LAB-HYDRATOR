import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { useOneRead, type Read } from "./one-read";
import { desktop, engineError } from "./ui";
import type { PlaybookRun } from "./types";

/** How often the runs are read while one goes on, and while none does: one you start in the Defender portal shows too. */
const EVERY_MS = 30_000;
const IDLE_MS = 5 * 60_000;

export const goesOn = (run: PlaybookRun) => run.status === "running" || run.status === "notStarted";

/** The runs that went on in `before` and have ended in `now`. */
export function ended(before: PlaybookRun[], now: PlaybookRun[]): PlaybookRun[] {
  const went = new Set(before.filter(goesOn).map(run => run.id));
  return now.filter(run => went.has(run.id) && !goesOn(run));
}

/** Perception does nothing more on it until you approve or answer. */
export const waitsForYou = (run: PlaybookRun) => goesOn(run) && !!run.holds && run.statusDetail === "waitingForInput";

/** The runs that wait for you in `now` and did not in `before`. */
export function asked(before: PlaybookRun[], now: PlaybookRun[]): PlaybookRun[] {
  const known = new Set(before.filter(waitsForYou).map(run => run.id));
  return now.filter(run => waitsForYou(run) && !known.has(run.id));
}

/** `runs` with a run that just started in the place of its playbook's last one. */
export function withRun(runs: PlaybookRun[], started: PlaybookRun): PlaybookRun[] {
  return [...runs.filter(run => run.playbook !== started.playbook), started];
}

export interface PlaybookRuns {
  /** Each playbook's last run first, then its others that go on; null until they were read. */
  runs: PlaybookRun[] | null;
  problem: string | null;
  read: Read;
  started: (run: PlaybookRun) => void;
}

/**
 * Each Perception playbook's last run: read once you are signed in and when the
 * page opens, every half minute while one goes on and every five minutes
 * otherwise, whichever page is open. `onEnd` hears of each one that ended,
 * `onAsk` of each that began to wait for you. `labId`: the lab signed in to, or null.
 */
export function usePlaybookRuns(labId: string | null, open: boolean, onEnd: (run: PlaybookRun) => void, onAsk: (run: PlaybookRun) => void): PlaybookRuns {
  const [seen, setSeen] = useState<{ labId: string; runs: PlaybookRun[] } | null>(null);
  const [failed, setFailed] = useState<{ labId: string; text: string } | null>(null);
  const last = useRef(seen);
  const current = useRef(labId);
  current.current = labId;
  // Counts the starts: a read that began before one does not know the new run yet.
  const starts = useRef(0);
  const keep = useCallback((next: { labId: string; runs: PlaybookRun[] }) => { last.current = next; setSeen(next); }, []);
  const read = useOneRead(useCallback(async () => {
    if (!desktop || !labId) return;
    const before = starts.current;
    try {
      const runs = await invoke<PlaybookRun[]>("playbook_runs", { labId });
      if (before !== starts.current || current.current !== labId) return;
      if (last.current?.labId === labId) ended(last.current.runs, runs).forEach(onEnd);
      asked(last.current?.labId === labId ? last.current.runs : [], runs).forEach(onAsk);
      keep({ labId, runs });
      setFailed(null);
    } catch (value) { setFailed({ labId, text: engineError(value) }); }
  }, [labId, keep, onEnd, onAsk]));
  useEffect(() => { if (labId) void read(); }, [open, labId, read]);
  const runs = seen && seen.labId === labId ? seen.runs : null;
  // A run left behind for a day no longer holds its playbook: nothing to wait for.
  const follow = !!runs?.some(run => goesOn(run) && run.holds);
  useEffect(() => {
    // Perception that could not be read once (not set up, no consent) is not asked again by itself.
    if (!runs) return;
    const timer = window.setInterval(() => void read(true), follow ? EVERY_MS : IDLE_MS);
    return () => window.clearInterval(timer);
  }, [follow, !runs, read]);
  const started = useCallback((run: PlaybookRun) => {
    if (!labId || current.current !== labId) return;
    starts.current += 1;
    keep({ labId, runs: withRun(last.current?.labId === labId ? last.current.runs : [], run) });
  }, [labId, keep]);
  return { runs, problem: failed && failed.labId === labId ? failed.text : null, read, started };
}
