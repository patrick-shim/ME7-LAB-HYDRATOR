import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { asked, ended, waitsForYou, withRun } from "../playbook-runs";
import type { Playbook, PlaybookOffer, PlaybookRun } from "../types";
import { LastRun, minutes, OfferText, PlaybookStart, type Starting } from "./PlaybookStart";

const run = (id: string, status: string, more: Partial<PlaybookRun> = {}): PlaybookRun =>
  ({ id, playbook: "Triage alert", name: "", status, statusDetail: "", created: "2026-12-25T10:00:00Z", modified: "2026-12-25T10:12:00Z", agents: [], ...more });
const item = (more: Partial<Playbook> = {}): Playbook =>
  ({ name: "Triage alert", agents: [], teams: [], source: "signals", input: "An alert", state: "ready", value: "", how: "", startable: true, ...more });
const starting = (runs: PlaybookRun[] | null, locked = false): Starting =>
  ({ labId: "l", runs: { runs, problem: null, read: async () => {}, started: () => {} }, locked, why: locked ? "Sign in on Connect first." : undefined });
const row = (playbook: Playbook, state: Starting) => renderToStaticMarkup(<PlaybookStart item={playbook} starting={state} onError={() => {}} />);

describe("the runs of the playbooks", () => {
  it("says of a run that it ended once, when it does", () => {
    const before = [run("a", "running"), run("b", "succeeded"), run("c", "notStarted")];
    expect(ended(before, [run("a", "succeeded"), run("b", "succeeded"), run("c", "running")]).map(one => one.id)).toEqual(["a"]);
    expect(ended([run("a", "succeeded")], [run("a", "succeeded")])).toEqual([]);
    expect(withRun([run("a", "failed")], run("b", "notStarted")).map(one => one.id)).toEqual(["b"]);
  });

  it("says once of each run that it waits for you", () => {
    const waits = (id: string) => run(id, "running", { statusDetail: "waitingForInput", holds: true });
    expect(asked([], [waits("a"), run("b", "running", { holds: true })]).map(one => one.id)).toEqual(["a"]);
    expect(asked([waits("a")], [waits("a"), waits("b")]).map(one => one.id)).toEqual(["b"]);
    // Stopped, or left behind for a day: there is nothing to approve any more.
    expect([{ ...waits("a"), status: "failed" }, { ...waits("a"), holds: false }].some(waitsForYou)).toBe(false);
  });

  it("counts the minutes until now while it goes on, and until its end after", () => {
    expect(minutes(run("a", "running"), Date.parse("2026-12-25T10:30:00Z"))).toBe(30);
    expect(minutes(run("a", "succeeded"), Date.parse("2026-12-25T18:00:00Z"))).toBe(12);
  });

  it("shows how it stands and its agents, and sends you to Perception for the rest", () => {
    const show = (one: PlaybookRun) => renderToStaticMarkup(<LastRun run={one} onError={() => {}} />);
    const on = show(run("a", "running", { agents: [{ name: "Triage Agent", status: "succeeded" }, { name: "Recon Agent", status: "running" }] }));
    expect(on).toContain("Running");
    expect(on).toContain("Triage Agent</span><span class=\"faint\">Done");
    expect(on).toContain("Follow it in Perception");
    expect(show(run("a", "running", { statusDetail: "waitingForInput" }))).toContain("Answer it in Perception");
    expect(show(run("a", "succeeded"))).toContain("See the result in Perception");
    expect(show(run("a", "failed"))).toContain("Stopped");
    const untested = show(run("a", "succeeded", { noReport: true }));
    expect(untested).toContain("No test report");
    expect(untested).toContain("so it did not test");
    expect(untested).not.toContain("Done");
  });
});

describe("starting a playbook", () => {
  it("offers a start only where the lab has what it needs and Perception lets the app", () => {
    expect(row(item(), starting([]))).toContain("Start</button>");
    expect(row(item({ state: "partly" }), starting([]))).toContain("Start</button>");
    expect(row(item({ state: "waiting" }), starting([]))).toBe("");
    expect(row(item({ startable: false }), starting([]))).toContain("starts in the Defender portal only");
  });

  it("waits while it runs, and when nobody is signed in", () => {
    expect(row(item(), starting([run("a", "running", { holds: true })]))).not.toContain("Start</button>");
    expect(row(item(), starting(null, true))).toContain('disabled="" title="Sign in on Connect first."');
  });

  it("names the rough cost and what it works on first", () => {
    const offer: PlaybookOffer = { playbook: "Triage alert", targets: [], usdFrom: 1, usdTo: 5, minutes: 10 };
    const ask = (targets: PlaybookOffer["targets"]) => renderToStaticMarkup(<OfferText offer={{ ...offer, targets }} target="b" onTarget={() => {}} />);
    expect(ask([])).toContain("It looks at your whole tenant.");
    expect(ask([])).toContain("A run costs roughly US$1 to US$5 and takes about 10 minutes.");
    expect(ask([{ value: "a", label: "id-me7lab-web", at: "" }])).toContain("It works on id-me7lab-web.");
    const two = ask([{ value: "a", label: "First", at: "" }, { value: "b", label: "Second", at: "2026-12-25T10:00:00Z" }]);
    expect(two).toContain("What it works on");
    expect(two).toMatch(/<option value="b" selected="">Second \(/);
    expect(two).not.toContain("test plan");
    expect(renderToStaticMarkup(<OfferText offer={{ ...offer, playbook: "Run web pen test" }} target="" onTarget={() => {}} />)).toContain("only when you approve it there");
  });
});
