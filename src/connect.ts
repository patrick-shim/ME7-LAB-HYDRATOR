import { useCallback, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useEvent } from "./events";
import { appMissing } from "./lab-view";
import { engineError } from "./ui";
import type { ActiveSession, LabProfile, SignedIn, TenantLabNotice } from "./types";

/**
 * What the window is connecting now, and for which lab. One at a time: the
 * engine keeps one sign-in and one tenant setup for the whole window. The
 * window holds it, not the Connect page, so leaving the page and coming back
 * still shows the wait and its Cancel.
 */
export interface Connecting { labId: string; work: "setup" | "sign-in" }

/** What a connection tells the window, and the engine it calls. */
export interface ConnectHost {
  call: <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
  /** The sign-in this window has now. */
  session: () => ActiveSession | null;
  onStart: (now: Connecting) => void;
  /** Cancel was chosen: a second one has nothing left to stop. */
  onCancel: (now: Connecting) => void;
  /** Ends what onStart was told, and nothing that started after it. */
  onEnd: (now: Connecting) => void;
  onLab: (lab: LabProfile) => void;
  onSession: (session: ActiveSession | null) => void;
  onNotice: (notice: TenantLabNotice) => Promise<void>;
  /** The lab's sign-in app is gone from the tenant (the engine's message), or found again (null). */
  onAppMissing: (labId: string, message: string | null) => void;
  onError: (value: unknown) => void;
}

export interface ConnectFlow {
  setup: (labId: string) => Promise<void>;
  /** The one way on when the lab's sign-in app is gone: tenant setup finds the
   *  tenant's current one (or makes one), and the sign-in follows by itself. */
  findApp: (labId: string) => Promise<void>;
  signIn: (labId: string) => Promise<void>;
  cancel: (now: Connecting) => Promise<void>;
}

export function connectFlow(host: ConnectHost): ConnectFlow {
  // What the person chose Cancel for: its end is their own choice, not an error.
  let cancelled: Connecting | null = null;

  /** Whether the setup ended well, so a sign-in can follow. */
  async function setup(labId: string): Promise<boolean> {
    const now: Connecting = { labId, work: "setup" };
    host.onStart(now);
    cancelled = null;
    try {
      host.onLab(await host.call<LabProfile>("setup_tenant", { labId }));
      return true;
    } catch (value) {
      // Cancel ends only the wait for the browser: any other end is said.
      if (!ownCancel(value)) host.onError(value);
      return false;
    } finally { host.onEnd(now); }
  }

  async function signIn(labId: string): Promise<void> {
    const now: Connecting = { labId, work: "sign-in" };
    const before = host.session();
    host.onStart(now);
    cancelled = null;
    try {
      const result = await host.call<SignedIn>("sign_in", { labId });
      // Cancel ended the engine's sign-in just as it was made.
      if (isFor(cancelled, now)) { host.onSession(await goBack(before)); return; }
      if (result.notice) await host.onNotice(result.notice);
      host.onSession({ labId: result.labId, info: result.info, roleWarning: result.roleWarning });
      const saved = (await host.call<LabProfile[]>("list_labs")).find(item => item.labId === result.labId);
      if (saved) host.onLab(saved);
    } catch (value) {
      const missing = appMissing(value);
      if (missing) host.onAppMissing(labId, missing.message);
      else if (!isFor(cancelled, now) && !ownCancel(value)) host.onError(value);
      host.onSession(await goBack(before));
    } finally { host.onEnd(now); }
  }

  // The engine ends the old sign-in when a new one starts. When the new one
  // came to nothing, the old one, kept on this computer, is taken up again.
  // What the engine then has is what the window shows: a sign-in it refused
  // before it began has ended nothing.
  async function goBack(before: ActiveSession | null): Promise<ActiveSession | null> {
    const resumed = before && await host.call<SignedIn | null>("resume_sign_in", { labId: before.labId }).catch(() => null);
    const now = await host.call<ActiveSession | null>("get_session").catch(() => null);
    return now && { ...now, roleWarning: resumed ? resumed.roleWarning : before?.labId === now.labId ? before.roleWarning : null };
  }

  return {
    setup: async labId => { await setup(labId); },
    findApp: async labId => {
      if (!await setup(labId)) return;
      host.onAppMissing(labId, null);
      await signIn(labId);
    },
    signIn,
    cancel: async now => {
      cancelled = now;
      host.onCancel(now);
      try { await host.call(now.work === "setup" ? "cancel_setup" : "cancel_sign_in"); } catch (value) { host.onError(value); }
    },
  };
}

/** The person chose Cancel, on Connect or on the sign-in message over the page: nothing to report. */
function ownCancel(value: unknown): boolean {
  return /was cancelled/.test(engineError(value));
}

function isFor(cancelled: Connecting | null, now: Connecting): boolean {
  return cancelled?.labId === now.labId && cancelled.work === now.work;
}

/** The window's connection work: what runs, since when a setup writes its log, and the ways to start and stop it. */
export function useConnect(host: Omit<ConnectHost, "call" | "onStart" | "onCancel" | "onEnd">): {
  connecting: Connecting | null; cancelling: boolean; setupFrom: { labId: string; at: number } | null; connect: ConnectFlow;
} {
  const [connecting, setConnecting] = useState<Connecting | null>(null);
  const [cancelled, setCancelled] = useState<Connecting | null>(null);
  const [setupFrom, setSetupFrom] = useState<{ labId: string; at: number } | null>(null);
  const onStart = useCallback((now: Connecting) => {
    setConnecting(now);
    if (now.work === "setup") setSetupFrom({ labId: now.labId, at: Date.now() });
  }, []);
  // Always the window's newest functions, while the flow itself stays one:
  // a sign-in can take minutes, and Cancel must reach the one that runs.
  const newest = useRef(host);
  newest.current = host;
  const connect = useMemo(() => connectFlow({
    call: invoke,
    session: () => newest.current.session(),
    onStart,
    onCancel: setCancelled,
    onEnd: now => setConnecting(current => current === now ? null : current),
    onLab: lab => newest.current.onLab(lab),
    onSession: session => newest.current.onSession(session),
    onNotice: notice => newest.current.onNotice(notice),
    onAppMissing: (labId, message) => newest.current.onAppMissing(labId, message),
    onError: value => newest.current.onError(value),
  }), [onStart]);
  // Set up this tenant again started from the command line: shown as if its
  // button was clicked, with the sign-in wait and Cancel. A sign-in this
  // window waits for keeps its own.
  useEvent<{ labId: string; running: boolean }>("setup-running", useCallback(event => {
    if (event.running) {
      setConnecting(current => current ?? { labId: event.labId, work: "setup" });
      setSetupFrom({ labId: event.labId, at: Date.now() });
    } else setConnecting(current => current?.labId === event.labId && current.work === "setup" ? null : current);
  }, []));
  return { connecting, cancelling: !!connecting && cancelled === connecting, setupFrom, connect };
}
