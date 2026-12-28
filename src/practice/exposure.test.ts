import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ExposureHost, ExposureView, LabProfile, PerceptionRun, PlaybookRun } from "../types";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const { DAY_MS, EVERY_MS, behind, exposureChanged, forgetExposure, keepExposureOf, lastStepAt, optionsMark, readExposure, readingOf, runsMark, untilRead } = await import("./exposure");

const NOW = 2_000_000_000_000;
const view = (extra: object = {}, last?: Partial<PerceptionRun>) => ({ workspace: true, portalUrl: "", hosts: [{ host: "juice.contoso.com", origin: "juice", owner: "present", lastRun: last }], discovery: { state: "completed" }, ...extra }) as unknown as ExposureView;
const state = (ago: number, seen = view(), extra = {}) => ({ kept: { view: seen, at: NOW - ago, options: "a" }, reading: false, problem: null, tried: NOW - ago, changed: 0, ...extra });
const wait = (from: ReturnType<typeof state> | { kept: null; reading: boolean; problem: string | null; tried: number; changed: number }, now = {}) => untilRead(from, { options: "a", stepAt: 0, opening: true, at: NOW, ...now });

describe("When Web app attack and defense reads again", () => {
  it("reads at first, and tries a first read that failed once more when you come back", () => {
    const none = { kept: null, reading: false, problem: null, tried: 0, changed: 0 };
    expect(wait(none)).toBe(0);
    expect(wait(none, { opening: false })).toBe(0);
    expect(wait({ ...none, problem: "no", tried: NOW - 5 })).toBe(0);
    expect(wait({ ...none, problem: "no", tried: NOW - 5 }, { opening: false })).toBeNull();
  });

  it("does not read when you only come back, until a day has passed", () => {
    expect(wait(state(5_000))).toBe(DAY_MS - 5_000);
    expect(wait(state(DAY_MS - 1))).toBe(1);
    expect(wait(state(DAY_MS))).toBe(0);
    // The clock was set back.
    expect(wait(state(-60_000))).toBe(0);
  });

  it("follows a run, an approval, a discovery and a record on its way every minute", () => {
    const token = { hosts: [{ host: "a", origin: "dvwa", owner: "missing", record: { value: "t" } }] };
    for (const seen of [view({}, { status: "running", holds: true }), view({}, { status: "running", holds: true, statusDetail: "waitingForInput" }), view({ discovery: { state: "running" } }), view(token)]) {
      expect(wait(state(10_000, seen), { opening: false })).toBe(EVERY_MS - 10_000);
      expect(wait(state(EVERY_MS, seen))).toBe(0);
      // One that fails waits its minute too.
      expect(wait(state(EVERY_MS * 5, seen, { problem: "no", tried: NOW - 1_000 }), { opening: false })).toBe(EVERY_MS - 1_000);
    }
  });

  it("reads after a change: a run of the app, a step of the command line, other options", () => {
    expect(wait(state(5_000, view(), { changed: NOW - 1_000 }), { opening: false })).toBe(0);
    expect(wait(state(5_000), { stepAt: NOW - 1_000 })).toBe(0);
    expect(wait(state(5_000), { options: "b" })).toBe(0);
    // From before the read, or ahead of the clock: it says nothing new.
    expect(wait(state(5_000, view(), { changed: NOW - 9_000 }), { stepAt: NOW - 9_000 })).toBe(DAY_MS - 5_000);
    expect(wait(state(5_000), { stepAt: NOW + 9_000 })).toBe(DAY_MS - 5_000);
  });

  it("never tries a failing read over and over", () => {
    const failed = (extra = {}) => state(5_000, view(), { problem: "no", tried: NOW - 10, ...extra });
    expect(wait(failed({ changed: NOW - 1_000 }), { opening: false })).toBeNull();
    expect(wait(failed(), { options: "b", opening: false })).toBeNull();
    expect(wait(failed(), { opening: false })).toBeNull();
    // A change after the failed read is a new reason.
    expect(wait(failed({ changed: NOW - 5 }), { opening: false })).toBe(0);
  });

  it("asks again for what Microsoft did not answer when you come back a minute later", () => {
    for (const seen of [view({ perceptionProblem: "x" }), view({ easmProblem: "x" })]) {
      expect(wait(state(EVERY_MS, seen))).toBe(0);
      expect(wait(state(EVERY_MS - 1, seen))).toBeNull();
      expect(wait(state(EVERY_MS, seen), { opening: false })).toBe(DAY_MS - EVERY_MS);
    }
  });

  it("hears from Perception's runs, which the app follows on every page", () => {
    const run = (id: string, status: string, statusDetail = "", playbook = "Run web pen test") => ({ id, status, statusDetail, playbook }) as PlaybookRun;
    const shown = view({}, { id: "1", status: "running", statusDetail: "" });
    expect(behind(shown, [run("1", "running")])).toBe(false);
    expect(behind(shown, [run("1", "running", "waitingForInput")])).toBe(true);
    expect(behind(shown, [run("1", "succeeded")])).toBe(true);
    // One you started in the Defender portal; an old one of another host is no news.
    expect(behind(shown, [run("2", "running")])).toBe(true);
    expect(behind(shown, [run("2", "succeeded")])).toBe(false);
    expect(behind(shown, [run("2", "running", "", "Identify attack paths")])).toBe(false);
    expect(runsMark([run("1", "running"), run("2", "failed")])).toBe(runsMark([run("2", "failed"), run("1", "running")]));
    expect(lastStepAt({ steps: [{ updatedAt: "2026-12-28T11:00:00.123456789+00:00" }, { updatedAt: "" }] } as never)).toBe(Date.parse("2026-12-28T11:00:00.123Z"));
    expect(lastStepAt(null)).toBe(0);
  });
});

describe("What was read of the web apps", () => {
  const lab = { labId: "abc", options: { dvwa: true } } as unknown as LabProfile;
  const store = new Map<string, string>();
  beforeEach(() => {
    store.clear(); invoke.mockReset(); keepExposureOf([]);
    vi.stubGlobal("localStorage", new Proxy({}, { ownKeys: () => [...store.keys()], getOwnPropertyDescriptor: () => ({ enumerable: true, configurable: true }),
      get: (_, name) => ({ getItem: (key: string) => store.get(key) ?? null, setItem: (key: string, value: string) => store.set(key, value), removeItem: (key: string) => store.delete(key) })[name as "getItem"] }));
  });

  it("stays on screen while it is read again, and when that fails", async () => {
    invoke.mockResolvedValueOnce(view());
    await readExposure(lab);
    const { kept } = readingOf("abc");
    expect(kept?.options).toBe(optionsMark(lab.options));
    let fail = (_: unknown) => {};
    invoke.mockReturnValueOnce(new Promise((_, no) => { fail = no; }));
    const again = readExposure(lab);
    expect(readingOf("abc")).toMatchObject({ reading: true, kept });
    fail("no answer");
    await again;
    expect(readingOf("abc")).toMatchObject({ reading: false, problem: "no answer", kept });
  });

  it("is there after the app starts again, for this lab only while the lab is", async () => {
    invoke.mockResolvedValueOnce(view());
    await readExposure(lab);
    const saved = store.get("me7lab.exposure.abc")!;
    keepExposureOf([]);
    expect([store.size, readingOf("abc").kept]).toEqual([0, null]);
    keepExposureOf([]);
    store.set("me7lab.exposure.abc", saved);
    keepExposureOf(["abc"]);
    expect(readingOf("abc").kept?.view).toEqual(view());
    // Saved by another version, or damaged: read anew.
    for (const other of [saved.replace(/"version":"[^"]+"/, '"version":"0"'), "{", "null"]) {
      keepExposureOf([]);
      store.set("me7lab.exposure.abc", other);
      expect(readingOf("abc").kept).toBeNull();
    }
  });

  it("goes with a Dehydrate, and a read from before it does not count", async () => {
    let answer = (_: unknown) => {};
    invoke.mockReturnValueOnce(new Promise(yes => { answer = yes; }));
    const read = readExposure(lab);
    await new Promise(done => setTimeout(done, 3));
    forgetExposure("abc");
    answer(view({ hosts: [] as ExposureHost[] }));
    await read;
    expect(untilRead(readingOf("abc"), { options: optionsMark(lab.options), stepAt: 0, opening: false, at: Date.now() })).toBe(0);
    exposureChanged("abc");
    expect(readingOf("abc").changed).toBeGreaterThan(readingOf("abc").kept!.at);
  });
});
