/**
 * What Web app attack and defense last read from Defender EASM and Perception,
 * kept for each lab on this computer. Microsoft takes 15 seconds and more to
 * answer, so the page shows the last answer at once and reads again only when
 * it has a reason to (see `untilRead`), with the last answer still on screen.
 */

import { useCallback, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import pkg from "../../package.json";
import { oneRead, type Read } from "../one-read";
import { forgetWhere, recall, remember } from "../remembered";
import { engineError } from "../ui";
import type { ExposureView, LabProfile, LabStatus, PlaybookRun } from "../types";

/** An answer nothing has changed since is read again after a day. */
export const DAY_MS = 24 * 3600_000;
/** How often it is read while something goes on. */
export const EVERY_MS = 60_000;

export interface Kept {
  view: ExposureView;
  /** When the read of it began: a change after that is not in it. */
  at: number;
  /** The lab options it was read with. */
  options: string;
}

export interface Reading {
  kept: Kept | null;
  reading: boolean;
  /** Why the last read failed. */
  problem: string | null;
  /** When the last read began, also one that failed; 0 before the first. */
  tried: number;
  /** When the app last heard of a change that `kept` may not show; 0 for none. */
  changed: number;
}

const NOTHING: Reading = { kept: null, reading: false, problem: null, tried: 0, changed: 0 };

/** Whether something the page shows still goes on: a Perception run or a discovery. */
export function working(view: ExposureView | null): boolean {
  const discovery = view?.discovery?.state ?? "";
  return !!view && (view.hosts.some(h => h.lastRun?.holds) || (!!discovery && !["completed", "failed"].includes(discovery)));
}

/** Whether a host has its token, but public DNS does not show the record yet. */
export function waitsForDns(view: ExposureView | null): boolean {
  return !!view?.hosts.some(h => h.owner === "missing" && !!h.record?.value);
}

/** A short mark of the lab's options: another one means other options. */
export function optionsMark(options: LabProfile["options"]): string {
  let mark = 5381;
  for (const letter of JSON.stringify(options)) mark = (mark * 33 + letter.charCodeAt(0)) >>> 0;
  return mark.toString(36);
}

/** When a step of the lab last changed, also by the command line while this window was closed; 0 when unknown. */
export function lastStepAt(status: LabStatus | null): number {
  return Math.max(0, ...(status?.steps ?? []).map(step => Date.parse(step.updatedAt) || 0));
}

/**
 * How long until the page reads by itself: 0 is now, null is not at all.
 * `opening`: the page was just opened, which tries once more what failed.
 */
export function untilRead(state: Reading, now: { options: string; stepAt: number; opening: boolean; at: number }): number | null {
  const { kept, problem, tried } = state;
  const since = (from: number, every: number) => Math.max(0, from + every - now.at);
  if (!kept) return now.opening || !tried ? 0 : null;
  const other = kept.options !== now.options;
  // A time ahead of the clock says nothing: the clock was set back.
  const changed = Math.max(0, ...[state.changed, now.stepAt].filter(at => at <= now.at));
  // A read that failed since is not tried over and over.
  if (other || changed > kept.at) return problem && (other || tried >= changed) && !now.opening ? null : 0;
  if (working(kept.view) || waitsForDns(kept.view)) return since(Math.max(kept.at, tried), EVERY_MS);
  // What Microsoft did not answer is asked for again when you come back.
  if (now.opening && (problem || kept.view.easmProblem || kept.view.perceptionProblem)) return since(Math.max(kept.at, tried), EVERY_MS) ? null : 0;
  // A clock set back must not keep an answer for longer than a day.
  if (kept.at > now.at) return 0;
  return problem ? null : since(kept.at, DAY_MS);
}

/** Whether Perception's runs, as the app follows them on every page, are further than what the page shows. */
export function behind(view: ExposureView, runs: PlaybookRun[]): boolean {
  return runs.filter(onWebApp).some(run => {
    const shown = view.hosts.find(host => host.lastRun?.id === run.id)?.lastRun;
    return shown ? shown.status !== run.status || shown.statusDetail !== run.statusDetail : run.status === "running" || run.status === "notStarted";
  });
}
const onWebApp = (run: PlaybookRun) => run.playbook === "Run web pen test" || run.playbook === "Protect web app";

/** Changes only when one of the web apps' runs does. */
export const runsMark = (runs: PlaybookRun[]) => runs.filter(onWebApp).map(run => `${run.id} ${run.status} ${run.statusDetail}`).sort().join();

const states = new Map<string, Reading>();
const listeners = new Set<() => void>();
const reads = new Map<string, Read>();
const labs = new Map<string, LabProfile>();

function change(labId: string, next: Partial<Reading>) {
  states.set(labId, { ...readingOf(labId), ...next });
  listeners.forEach(tell => tell());
}

/** Saved by this version of the app: another one may read it differently. */
function saved(labId: string): Kept | null {
  try {
    const { version, ...kept } = JSON.parse(recall(`exposure.${labId}`) ?? "null") as Kept & { version: string };
    return version === pkg.version && Array.isArray(kept.view?.hosts) && kept.at > 0 ? kept : null;
  } catch { return null; }
}

export function readingOf(labId: string): Reading {
  let state = states.get(labId);
  if (!state) states.set(labId, state = { ...NOTHING, kept: saved(labId) });
  return state;
}

/** Reads one lab at a time, also when you leave the page meanwhile: its answer is there when you come back. */
export function readExposure(lab: LabProfile, ifIdle = false): Promise<void> {
  const { labId } = lab;
  labs.set(labId, lab);
  let read = reads.get(labId);
  if (!read) reads.set(labId, read = oneRead(async () => {
    const at = Date.now();
    const options = optionsMark(labs.get(labId)?.options ?? null);
    change(labId, { reading: true, tried: at });
    try {
      const kept = { view: await invoke<ExposureView>("exposure_view", { labId }), at, options };
      // Forgotten meanwhile: nothing of it is kept.
      if (!labs.has(labId)) return;
      remember(`exposure.${labId}`, JSON.stringify({ ...kept, version: pkg.version }));
      change(labId, { kept, problem: null });
    } catch (value) { if (labs.has(labId)) change(labId, { problem: engineError(value) }); } finally { if (labs.has(labId)) change(labId, { reading: false }); }
  }, () => !labs.has(labId)));
  return read(ifIdle);
}

/** Something changed that the last answer may not show: the page reads again, now or when you next open it. */
export function exposureChanged(labId: string): void { change(labId, { changed: Date.now() }); }

/** What was read of labs other than these goes: they were removed or forgotten. */
export function keepExposureOf(labIds: string[]): void {
  forgetWhere("exposure.", labId => !labIds.includes(labId));
  for (const labId of [...states.keys()]) if (!labIds.includes(labId)) { states.delete(labId); reads.delete(labId); labs.delete(labId); }
}

/** A lab taken down has nothing left to show. */
export function forgetExposure(labId: string): void {
  remember(`exposure.${labId}`, null);
  change(labId, { kept: null, problem: null, tried: 0, changed: Date.now() });
}

export function useReading(labId: string): Reading {
  const follow = useCallback((tell: () => void) => { listeners.add(tell); return () => { listeners.delete(tell); }; }, []);
  const now = useCallback(() => readingOf(labId), [labId]);
  return useSyncExternalStore(follow, now, now);
}
