import { describe, expect, it } from "vitest";
import { connectFlow, type Connecting } from "./connect";
import type { ActiveSession, SessionInfo } from "./types";

const GONE = "The sign-in app this computer uses for the lab (client ID 11111111-2222-3333-4444-555555555555) is no longer in tenant contoso.onmicrosoft.com. It was probably removed with Remove tenant setup on another computer, or in the Entra admin center. Your lab and what it built are not affected.";
const info = (name: string) => ({ userPrincipalName: `${name}@contoso.onmicrosoft.com` }) as SessionInfo;

type Answer = unknown | ((args?: Record<string, unknown>) => unknown);

/** A window that writes down what it is told, and an engine that gives the answers it was given. */
function window(answers: Record<string, Answer>, session: ActiveSession | null = null) {
  const told: string[] = [];
  const state = { session, now: null as Connecting | null, errors: [] as string[], missing: undefined as string | null | undefined };
  const flow = connectFlow({
    call: async <T,>(command: string, args?: Record<string, unknown>) => {
      told.push(command);
      const answer = answers[command];
      const value = typeof answer === "function" ? await answer(args) : answer;
      if (value instanceof Error) throw value.message;
      return value as T;
    },
    session: () => state.session,
    onStart: now => { state.now = now; },
    onCancel: () => { told.push("cancel"); },
    onEnd: now => { if (state.now === now) state.now = null; },
    onLab: () => { told.push("lab"); },
    onSession: next => { state.session = next; },
    onNotice: async () => { told.push("notice"); },
    onAppMissing: (_, message) => { state.missing = message; },
    onError: value => { state.errors.push(String(value)); },
  });
  return { flow, state, told };
}

/** An engine call that waits until it is cancelled. */
function waits(message: string) {
  let stop = () => {};
  const ended = new Promise<Error>(resolve => { stop = () => resolve(new Error(message)); });
  return { call: () => ended, stop: () => { stop(); return null; } };
}

describe("signing in", () => {
  it("takes the session with its warning, and the lab as it was saved", async () => {
    const { flow, state, told } = window({
      sign_in: { labId: "new", info: info("admin"), notice: { fromLab: "old", tenantLab: "new", continued: true, message: "" }, roleWarning: "Not a Global Administrator." },
      list_labs: [{ labId: "new" }],
    });
    await flow.signIn("old");
    expect(state.session).toEqual({ labId: "new", info: info("admin"), roleWarning: "Not a Global Administrator." });
    expect(told).toEqual(["sign_in", "notice", "list_labs", "lab"]);
    expect(state.now).toBeNull();
    expect(state.errors).toEqual([]);
  });

  it("goes back to the sign-in there was when a new one is cancelled, without an error", async () => {
    const browser = waits("Sign-in was cancelled.");
    const { flow, state } = window({
      sign_in: browser.call, cancel_sign_in: browser.stop,
      resume_sign_in: (args?: Record<string, unknown>) => ({ labId: args?.labId, info: info("admin"), notice: null, roleWarning: "No role." }),
      get_session: { labId: "abc", info: info("admin") },
    }, { labId: "abc", info: info("admin") });
    const signing = flow.signIn("abc");
    expect(state.now).toEqual({ labId: "abc", work: "sign-in" });
    await flow.cancel(state.now!);
    await signing;
    expect(state.session).toEqual({ labId: "abc", info: info("admin"), roleWarning: "No role." });
    expect(state.errors).toEqual([]);
    expect(state.now).toBeNull();
  });

  it("is signed out after a cancelled first sign-in, or when the old one is not kept any more", async () => {
    for (const session of [null, { labId: "abc", info: info("admin") }]) {
      const browser = waits("Sign-in was cancelled.");
      const { flow, state, told } = window({ sign_in: browser.call, cancel_sign_in: browser.stop, resume_sign_in: null, get_session: null }, session);
      const signing = flow.signIn("abc");
      await flow.cancel(state.now!);
      await signing;
      expect(state.session).toBeNull();
      expect(state.errors).toEqual([]);
      expect(told.includes("resume_sign_in")).toBe(!!session);
    }
  });

  it("keeps the session of a run on another lab, when the engine refuses a sign-in beside it", async () => {
    const session = { labId: "running", info: info("admin"), roleWarning: "No role." };
    const { flow, state } = window({ sign_in: new Error("Hydrating lab running is still running."), resume_sign_in: null, get_session: { labId: "running", info: info("admin") } }, session);
    await flow.signIn("other");
    expect(state.session).toEqual(session);
    expect(state.errors).toEqual(["Hydrating lab running is still running."]);
  });

  it("shows the session the engine has when only what follows the sign-in failed", async () => {
    const { flow, state } = window({ sign_in: { labId: "abc", info: info("admin"), notice: null }, list_labs: new Error("The file is damaged."), get_session: { labId: "abc", info: info("admin") } });
    await flow.signIn("abc");
    expect(state.session?.labId).toBe("abc");
    expect(state.errors).toEqual(["The file is damaged."]);
  });

  it("does not show a session the engine ended when Cancel came just too late", async () => {
    const ref: { cancel: () => Promise<void> } = { cancel: async () => {} };
    const { flow, state } = window({ sign_in: async () => { await ref.cancel(); return { labId: "abc", info: info("other"), notice: null }; }, cancel_sign_in: null, get_session: null });
    ref.cancel = () => flow.cancel(state.now!);
    await flow.signIn("abc");
    expect(state.session).toBeNull();
  });

  it("says why a sign-in failed, and hands a missing app to step 1 instead", async () => {
    const failed = window({ sign_in: new Error("Microsoft refused the sign-in.") });
    await failed.flow.signIn("abc");
    expect(failed.state.errors).toEqual(["Microsoft refused the sign-in."]);
    const gone = window({ sign_in: new Error(GONE) });
    await gone.flow.signIn("abc");
    expect(gone.state.errors).toEqual([]);
    expect(gone.state.missing).toBe(GONE);
  });
});

describe("setting up the tenant", () => {
  it("does not report the person's own Cancel, but any other end", async () => {
    const browser = waits("Tenant setup was cancelled before anything changed.");
    const cancelled = window({ setup_tenant: browser.call, cancel_setup: browser.stop });
    const setting = cancelled.flow.setup("abc");
    await cancelled.flow.cancel(cancelled.state.now!);
    await setting;
    expect(cancelled.state.errors).toEqual([]);
    // Past the sign-in Cancel does nothing: a real failure is still said.
    const late = waits("Microsoft Graph answered 500.");
    const failed = window({ setup_tenant: late.call, cancel_setup: late.stop });
    const going = failed.flow.setup("abc");
    await failed.flow.cancel(failed.state.now!);
    await going;
    expect(failed.state.errors).toEqual(["Microsoft Graph answered 500."]);
  });

  it("finds the lab's sign-in app and signs in, or stops at a setup that failed", async () => {
    const found = window({ setup_tenant: { labId: "abc" }, sign_in: { labId: "abc", info: info("admin"), notice: null }, list_labs: [] });
    await found.flow.findApp("abc");
    expect(found.told).toEqual(["setup_tenant", "lab", "sign_in", "list_labs"]);
    expect(found.state.missing).toBeNull();
    const refused = window({ setup_tenant: new Error("Permission required.") });
    await refused.flow.findApp("abc");
    expect(refused.told).toEqual(["setup_tenant"]);
    expect(refused.state.errors).toEqual(["Permission required."]);
    expect(refused.state.now).toBeNull();
  });
});
