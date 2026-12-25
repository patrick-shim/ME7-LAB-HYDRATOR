import type { CommandResult } from "./lab-view";
import type { Operation } from "./types";

/** A command this window sent, from the request to its answer. */
export interface OwnRun { labId: string; kind: Operation["kind"]; started: boolean; result: CommandResult | null }

/** A run that ended and was not reported yet. */
export interface EndedRun { was: Operation; own: OwnRun | null }

/**
 * Matches the command this window sent with the operation the engine reports,
 * so the end of a run is told once, with the command's own result. The two
 * arrive apart and in any order, and a run can also be started from the
 * command line, which this window only sees begin and end.
 */
export function ownRuns() {
  let own: OwnRun | null = null;
  let over: Operation | null = null;
  const mine = (operation: Operation) => !!own && own.labId === operation.labId && own.kind === operation.kind;
  return {
    /** The window sends a command. */
    ask(labId: string, kind: Operation["kind"]): OwnRun {
      own = { labId, kind, started: false, result: null };
      return own;
    },
    /** The command answered. True when the end of its run tells the result; false when nothing else will. */
    answered(run: OwnRun, result: CommandResult): boolean {
      if (own !== run) return false;
      if (!run.started) { own = null; return false; }
      run.result = result;
      return true;
    },
    /** The engine began an operation. */
    began(operation: Operation) { if (own && mine(operation)) own.started = true; },
    /** The engine ended it. */
    ended(operation: Operation) { over = operation; },
    /** The lab this window works on goes on under another id: a run it started is still its own. */
    renamed(from: string, to: string) { if (own?.labId === from) own.labId = to; },
    /** The run to report, when one ended. Its own command may still have to answer. */
    toReport(): EndedRun | null { return over && { was: over, own: own?.started && mine(over) ? own : null }; },
    /** It is reported now. False when that happened before. */
    reported(run: EndedRun): boolean {
      if (over !== run.was) return false;
      over = null;
      if (run.own && own === run.own) own = null;
      return true;
    },
  };
}
