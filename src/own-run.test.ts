import { describe, expect, it } from "vitest";
import { ownRuns } from "./own-run";
import type { Operation } from "./types";

const operation = (kind: Operation["kind"], labId = "a"): Operation => ({ kind, labId, label: "Hydrate", startedAt: "2026-12-25T00:00:00Z" }) as Operation;
const done = { ok: true, value: null } as const;
const refused = { ok: false, error: "Another computer runs this lab." } as const;

describe("the run this window started", () => {
  it("is told at its end, with the command's result", () => {
    const runs = ownRuns();
    const run = runs.ask("a", "hydrate");
    runs.began(operation("hydrate"));
    expect(runs.answered(run, done)).toBe(true);
    expect(runs.toReport()).toBeNull();
    runs.ended(operation("hydrate"));
    const end = runs.toReport();
    expect(end?.own?.result).toEqual(done);
    expect(runs.reported(end!)).toBe(true);
    expect(runs.reported(end!)).toBe(false);
    expect(runs.toReport()).toBeNull();
  });

  it("waits for the answer when the run ends first", () => {
    const runs = ownRuns();
    const run = runs.ask("a", "hydrate");
    runs.began(operation("hydrate"));
    runs.ended(operation("hydrate"));
    expect(runs.toReport()?.own?.result).toBeNull();
    expect(runs.answered(run, refused)).toBe(true);
    expect(runs.toReport()?.own?.result).toEqual(refused);
  });

  it("says a refusal at once when no run began", () => {
    const runs = ownRuns();
    expect(runs.answered(runs.ask("a", "hydrate"), refused)).toBe(false);
    expect(runs.toReport()).toBeNull();
  });

  it("is not a run started elsewhere, of another kind or lab", () => {
    const runs = ownRuns();
    const run = runs.ask("a", "hydrate");
    runs.began(operation("dehydrate"));
    runs.ended(operation("dehydrate"));
    expect(runs.toReport()?.own).toBeNull();
    expect(runs.reported(runs.toReport()!)).toBe(true);
    // Its own command is still open, and starts after that.
    runs.began(operation("hydrate"));
    expect(runs.answered(run, done)).toBe(true);
    runs.ended(operation("hydrate"));
    expect(runs.toReport()?.own).toBe(run);
  });

  it("stays its own when the lab goes on under a new id", () => {
    const runs = ownRuns();
    const run = runs.ask("a", "hydrate");
    runs.began(operation("hydrate"));
    runs.renamed("a", "b");
    runs.answered(run, done);
    runs.ended(operation("hydrate", "b"));
    expect(runs.toReport()?.own).toBe(run);
  });

  it("leaves an older command's answer to the one who sent it", () => {
    const runs = ownRuns();
    const first = runs.ask("a", "sweep");
    runs.began(operation("sweep"));
    runs.ask("a", "hydrate");
    expect(runs.answered(first, refused)).toBe(false);
  });
});
