import { describe, expect, it } from "vitest";
import { groupByStage, optionProblems, reachablePages, summarizePlan, fillGuide, runStatus, minutesText, remainingCost, runHeadline, settleInterrupted, operationOutcome, notificationTitle, monthlyUsdText, keepNewer, blockedReason, shownMessage, isLeftBehind, leftBehind, INTERRUPTED_MESSAGE } from "./lab-view";
import type { Inspection, LabOptions, LabProfile, PlannedStep } from "./types";

function step(id: string, stage: string, status: "done" | "needed" | "blocked", cost = 0): PlannedStep {
  const inspection: Inspection = status === "done" ? { status, evidence: "ok" } : status === "blocked" ? { status, reason: "no" } : { status, changes: ["x"] };
  return { info: { id, stage, title: id, why: "", mode: "auto", reversibility: "reversible", learnUrl: "", portalUrl: null, dependsOn: [], estMonthlyUsd: cost }, inspection, state: "pending", selfAttested: false, guide: [], message: "" };
}

const options: LabOptions = { region: "eastus2", vmSize: "Standard_D4s_v5", licenseSkuId: "", personas: ["lab-user1"], shutdownTime: "1900", timeZone: "Korea Standard Time", budgetUsd: 300, includeVm: true, singleSession: false };
const lab: LabProfile = { labId: "a1b2c3", tenant: "x.onmicrosoft.com", tenantId: "", tenantName: "", defaultDomain: "", clientId: "", subscriptionId: "", subscriptionName: "", options: null, createdAt: "" };

describe("lab view", () => {
  it("groups steps by stage in order", () => {
    const groups = groupByStage([step("a", "Identity", "done"), step("b", "Identity", "needed"), step("c", "Azure", "needed")]);
    expect(groups.map(group => [group.stage, group.steps.length])).toEqual([["Identity", 2], ["Azure", 1]]);
  });

  it("summarizes plan with live states and skips blocked cost", () => {
    const summary = summarizePlan([step("a", "s", "done", 5), step("b", "s", "needed", 100), step("c", "s", "blocked", 50)], { b: "waiting_for_user" });
    expect(summary).toMatchObject({ done: 1, waiting: 1, blocked: 1, needed: 0, monthlyUsd: 105 });
  });

  it("unlocks pages as the lab progresses", () => {
    expect([...reachablePages(null, false)]).toEqual(["labs"]);
    expect(reachablePages(lab, false).has("readiness")).toBe(false);
    expect(reachablePages({ ...lab, subscriptionId: "s" }, true).has("options")).toBe(true);
    expect(reachablePages({ ...lab, subscriptionId: "s" }, true).has("hydrate")).toBe(false);
    expect(reachablePages({ ...lab, subscriptionId: "s", options }, true).has("dehydrate")).toBe(true);
  });

  it("finds steps an option left in the lab when it was turned off", () => {
    const stays = "Not chosen in Lab options. The lab's Active Directory from an earlier run is still in the lab and costs money: Remove Active Directory on the Dehydrate page removes it, or choose the option again to use it.";
    const off: PlannedStep = { ...step("identity-domain", "Perception", "done"), inspection: { status: "done", evidence: "Not chosen in Lab options." } };
    const left: PlannedStep = { ...step("identity-servers", "Perception", "done"), inspection: { status: "done", evidence: stays } };
    // Plans from before 1.0.43 carry no flag: the engine's wording decides.
    expect([off, left, step("a", "s", "done"), step("b", "s", "needed")].map(isLeftBehind)).toEqual([false, true, false, false]);
    // The engine's flag wins when the plan has it.
    expect(isLeftBehind({ ...left, leftBehind: false })).toBe(false);
    expect(isLeftBehind({ ...off, leftBehind: true })).toBe(true);
    // A run working on the step right now is not "left behind".
    expect(leftBehind([off, left]).map(item => item.info.id)).toEqual(["identity-servers"]);
    expect(leftBehind([off, left], { "identity-servers": "running" })).toEqual([]);
    // The lab still counts as done: a run has nothing to do there.
    expect(runStatus([left], {}, null).kind).toBe("done");
  });

  it("explains invalid options", () => {
    expect(optionProblems(options)).toEqual([]);
    expect(optionProblems({ ...options, region: "East US", shutdownTime: "2560", budgetUsd: 5, personas: [] })).toHaveLength(4);
    // The zone schedules the VM's shutdown: needed only with a VM.
    expect(optionProblems({ ...options, timeZone: "" })).toEqual(["Choose a time zone for the shutdown schedule."]);
    expect(optionProblems({ ...options, timeZone: "", includeVm: false })).toEqual([]);
  });
});

it("portal guides use this lab's names", () => {
  const lab = { labId: "bdc805", defaultDomain: "contoso.onmicrosoft.com" };
  expect(fillGuide("{group} · {workspace} · E7 Lab {lab} · lab-user1@{domain}", lab))
    .toBe("LAB-E7-bdc805 · law-e7lab-bdc805 · E7 Lab bdc805 · lab-user1@contoso.onmicrosoft.com");
});

describe("run status", () => {
  const plan = [step("a", "s", "done"), step("session-host", "s", "needed"), step("c", "s", "needed")];
  plan[1].info.mode = "wait";
  const op = { labId: "x", kind: "hydrate" as const, label: "Hydrating", startedAt: "" };

  it("is ready with the time the remaining steps usually take", () => {
    const status = runStatus(plan, {}, null);
    expect(status).toMatchObject({ kind: "ready", done: 1, total: 3 });
    expect(status.step?.info.id).toBe("session-host");
    expect(minutesText(status.remaining)).toBe("10–16 minutes");
  });

  it("says Microsoft is working while a wait step runs", () => {
    expect(runStatus(plan, { "session-host": "running" }, op)).toMatchObject({ kind: "microsoft" });
    expect(runStatus(plan, { "session-host": "done", c: "running" }, op)).toMatchObject({ kind: "running", done: 2 });
  });

  it("puts a failure or your turn first only when nothing runs", () => {
    expect(runStatus(plan, { "session-host": "failed" }, null).kind).toBe("failed");
    expect(runStatus(plan, { c: "waiting_for_user" }, null).kind).toBe("turn");
    expect(runStatus(plan, { "session-host": "failed" }, op).kind).not.toBe("failed");
  });

  it("shows the failure even when an earlier step waits for you, since the run goes on past it", () => {
    const status = runStatus(plan, { "session-host": "waiting_for_user", c: "failed" }, null);
    expect(status.kind).toBe("failed");
    expect(status.step?.info.id).toBe("c");
    expect(runStatus(plan, { "session-host": "failed", c: "waiting_for_user" }, null).step?.info.id).toBe("session-host");
    expect(runStatus(plan, { c: "waiting_for_user" }, null).kind).toBe("turn");
  });

  it("says what blocks the run instead of offering to continue", () => {
    const blocked = [step("a", "s", "done"), step("b", "s", "blocked"), step("c", "s", "needed")];
    // A step blocked for its own reason wins over continuing, and is named in the headline.
    const status = runStatus(blocked, {}, null);
    expect(status).toMatchObject({ kind: "blocked" });
    expect(status.step?.info.id).toBe("b");
    expect(runHeadline(status)).toBe("Blocked: b");
    expect(runStatus(blocked, { c: "done" }, null).step?.info.id).toBe("b");
    expect(status.canContinue).toBe(true);
    // Another computer's lab holds the tenant: building the rest would make a second lab.
    blocked[1].inspection = { status: "blocked", reason: "lab-user1@contoso.com belongs to lab abc123, which another computer made in this tenant. Choose Sign in again on Connect." };
    expect(runStatus(blocked, {}, null)).toMatchObject({ kind: "blocked", canContinue: false });
  });

  it("builds nothing while the pre-flight finds what only you can fix", () => {
    const plan = [step("preflight", "Preflight", "blocked"), step("a", "s", "needed"), step("b", "s", "done")];
    plan[0].inspection = { status: "blocked", reason: "Hydrate does not go on until this is fixed; this check changed nothing. You are not a Global Administrator." };
    // Even after a step failed in an earlier run, the pre-flight comes first and offers only Re-check.
    expect(runStatus(plan, { a: "failed" }, null)).toMatchObject({ kind: "blocked", canContinue: false });
    expect(runStatus(plan, {}, null).step?.info.id).toBe("preflight");
    // A read that timed out is not a stop: the run reads it again.
    plan[0].inspection = { status: "blocked", reason: "Reading this step did not finish within 45 seconds. Choose Re-check." };
    expect(runStatus(plan, {}, null)).toMatchObject({ kind: "blocked", canContinue: true });
  });

  it("offers to build other steps while a portal step waits for you", () => {
    const portal = [step("a", "s", "done"), step("portal", "s", "needed"), step("after", "s", "needed"), step("free", "s", "needed")];
    portal[1].info.mode = "guided";
    portal[2].info.dependsOn = ["portal"];
    portal[3].info.dependsOn = ["a"];
    expect(runStatus(portal, { portal: "waiting_for_user" }, null)).toMatchObject({ kind: "turn", canContinue: true });
    // Only steps that need the portal step are left: nothing to build meanwhile.
    expect(runStatus(portal, { portal: "waiting_for_user", free: "done" }, null)).toMatchObject({ kind: "turn", canContinue: false });
  });

  it("offers to continue past a step that only waits for another", () => {
    const waits = [step("a", "s", "done"), step("b", "s", "blocked"), step("c", "s", "needed")];
    waits[1].inspection = { status: "blocked", reason: "Waits for c." };
    expect(runStatus(waits, {}, null)).toMatchObject({ kind: "ready" });
    expect(runStatus(waits, {}, null).step?.info.id).toBe("c");
    expect(runStatus(waits, { c: "done" }, null)).toMatchObject({ kind: "blocked" });
  });

  it("treats a step left running with nothing running as interrupted", () => {
    const stale = [step("a", "s", "done"), step("b", "s", "needed"), step("c", "s", "needed")];
    stale[1].state = "running";
    const status = runStatus(stale, {}, null);
    expect(status.kind).toBe("failed");
    expect(status.step?.info.id).toBe("b");
    expect(status.step?.message).toBe(INTERRUPTED_MESSAGE);
    expect(runHeadline(status)).toBe("Stopped at: b");
    expect(runStatus(stale, { c: "running" }, null).kind).toBe("failed");
    expect(runStatus(stale, {}, op).kind).toBe("running");
    const settled = settleInterrupted(stale, { c: "running" });
    expect(settled.live.c).toBe("failed");
    expect(settled.plan[1].state).toBe("failed");
  });

  it("never gives a headline with an empty step title", () => {
    const kinds = ["blocked", "microsoft", "turn", "failed", "portal", "running"] as const;
    for (const kind of kinds) {
      const headline = runHeadline({ kind, step: null, done: 0, total: 0, remaining: [0, 0] });
      expect(headline).not.toMatch(/:\s*$/);
      expect(headline.length).toBeGreaterThan(0);
    }
  });

  it("tells what the portal step is doing once it reports", () => {
    const status = runStatus(plan, {}, { ...op, kind: "portal" });
    expect(runHeadline(status)).toBe("Sign in to the Defender window the app opened");
    expect(runHeadline(status, null, "Turning on the connector")).toBe("Working in Defender: session-host");
  });

  it("shows a cleanup, a portal sign-in or a read error rather than a hydrate step", () => {
    expect(runStatus(plan, {}, { ...op, kind: "dehydrate" }).kind).toBe("cleanup");
    expect(runStatus(plan, {}, { ...op, kind: "portal" }).kind).toBe("portal");
    expect(runStatus(null, {}, null, "Sign in again.").kind).toBe("error");
  });

  it("counts a step blocked by a read error but not one that waits for another", () => {
    const costly = [step("a", "s", "blocked", 40), step("b", "s", "blocked", 30), step("c", "s", "done", 20)];
    costly[0].inspection = { status: "blocked", reason: "Could not read the workspace: 403" };
    costly[1].inspection = { status: "blocked", reason: "Waits for a." };
    expect(remainingCost(costly)).toMatchObject({ total: 40, steps: [{ title: "a", usd: 40 }] });
  });

  it("writes the monthly cost with the dollar sign", () => {
    expect(monthlyUsdText(83)).toBe("about US$83 a month");
  });

  it("asks about the cost of a built step whose change builds something billable again", () => {
    const changed = [step("lab-vm", "s", "needed", 150), step("juice-waf", "s", "needed", 342)];
    // A new shutdown time: the VM bills already, the change adds nothing.
    changed[0].message = "Changed since it was built: Set the daily shutdown to 19:00. Continue hydrating puts it right.";
    // Front Door made again in another tier: the plan states its price.
    changed[1].message = "Changed since it was built: Make Front Door again as Premium; Cost: about US$342 a month (Front Door Premium US$330 and the second Juice Shop US$12) while it runs. Continue hydrating puts it right.";
    changed[1].inspection = { status: "needed", changes: ["Make Front Door again as Premium", "Cost: about US$342 a month (Front Door Premium US$330 and the second Juice Shop US$12) while it runs"] };
    expect(remainingCost(changed)).toMatchObject({ total: 342, steps: [{ title: "juice-waf", usd: 342 }] });
  });

  it("lists the recurring cost still to be started", () => {
    const costly = [step("a", "s", "done"), step("b", "s", "needed"), step("c", "s", "needed")];
    costly[0].info.estMonthlyUsd = 50; costly[1].info.estMonthlyUsd = 70; costly[2].info.estMonthlyUsd = 0;
    expect(remainingCost(costly)).toMatchObject({ total: 70, steps: [{ usd: 70 }] });
  });

  it("is done when every step is in place", () => {
    expect(runStatus(plan, { "session-host": "done", c: "done" }, null)).toMatchObject({ kind: "done", done: 3 });
  });
});

describe("operation outcome", () => {
  it("is an error when the command was rejected, even with no failed step", () => {
    const notice = operationOutcome("Hydrating", [{ stepId: "a", state: "done", message: "ok" }], { ok: false, error: "Token expired." });
    expect(notice).toMatchObject({ tone: "error", text: "Hydrating stopped: Token expired." });
    expect(notificationTitle(notice.tone)).toBe("Stopped");
  });

  it("does not claim a run started elsewhere finished well", () => {
    expect(operationOutcome("Dehydrating lab x", [], null, id => id, false).text).toContain("started outside this window");
    expect(operationOutcome("Hydrating", [{ stepId: "vm", state: "failed", message: "Quota" }], null, id => id, false).tone).toBe("error");
  });

  it("is not an error when the user stopped the run", () => {
    const notice = operationOutcome("Hydrating", [], { ok: false, error: "Stopped at your request before 'Create the VM'. Nothing was left half done; Continue hydrating picks up from here." });
    expect(notice.tone).toBe("turn");
    expect(notice.text).toContain("as you asked");
    expect(notice.text).toContain("Continue hydrating picks up");
    const dehydrate = operationOutcome("Dehydrating lab x", [], { ok: false, error: "Stopped at your request while the browser sign-in for Azure was open, so nothing was started and nothing in the tenant was changed. Choose Dehydrate lab again and sign in when the browser opens." });
    expect(dehydrate.text).toBe("Dehydrating lab x stopped, as you asked. Nothing in the tenant was changed.");
  });

  it("shows a portal action the step did not confirm as your turn", () => {
    const notice = operationOutcome("Working in the Microsoft Defender portal", [], { ok: false, error: "Not confirmed yet: Turn on the switch in Defender." });
    expect(notice.tone).toBe("turn");
    expect(notice.text).toBe("Working in the Microsoft Defender portal: not confirmed yet. Turn on the switch in Defender.");
  });

  it("says another computer ran the lab, with what to do", () => {
    const notice = operationOutcome("Hydrating", [], { ok: false, error: "Stopped because another computer ran this lab before 'Create the VM': Lab abc123 was run on DESKTOP-B while this computer was asleep or offline. Choose Continue hydrating here once DESKTOP-B is done." });
    expect(notice.tone).toBe("turn");
    expect(notice.text).toBe("Hydrating stopped. Lab abc123 was run on DESKTOP-B while this computer was asleep or offline. Choose Continue hydrating here once DESKTOP-B is done.");
  });

  it("names a failed step first", () => {
    const notice = operationOutcome("Hydrating", [{ stepId: "vm", state: "failed", message: "Quota" }], { ok: false, error: "x" }, id => id.toUpperCase());
    expect(notice.text).toBe("Hydrating finished, but VM failed: Quota");
    // The run went on: every failed step is named, not only the first.
    const two = operationOutcome("Hydrating", [{ stepId: "vm", state: "failed", message: "Quota" }, { stepId: "foundry", state: "failed", message: "403" }], { ok: false, error: "2 steps failed" }, id => id.toUpperCase());
    expect(two).toMatchObject({ tone: "error", items: ["VM: Quota", "FOUNDRY: 403"] });
    expect(two.text).toContain("2 steps failed");
    // A lost network stopped the run there: its own words say so.
    const lost = operationOutcome("Hydrating", [{ stepId: "vm", state: "failed", message: "x" }], { ok: false, error: "The network or your sign-in was lost at 'VM', so nothing after it was tried." });
    expect(lost.text).toBe("Hydrating stopped: The network or your sign-in was lost at 'VM', so nothing after it was tried.");
  });

  it("warns about what a cleanup left in place", () => {
    const report = { removed: ["rg"], residuals: [{ label: "Group", reason: "in use", portalUrl: null }, { label: "Role", reason: "", portalUrl: null }] };
    const notice = operationOutcome("Dehydrating", [], { ok: true, value: report });
    expect(notice).toMatchObject({ tone: "warning", items: ["Group: in use", "Role"] });
    expect(notice.text).toContain("2 items were left");
    expect(notificationTitle(notice.tone)).not.toBe("Finished");
    // Licenses kept on purpose are what the user asked for, not a leftover.
    const kept = { removed: ["rg"], residuals: [{ label: "License of lab-user1", reason: "Kept: you chose to keep the persona licenses.", portalUrl: null }] };
    const fine = operationOutcome("Removing billable resources", [], { ok: true, value: kept });
    expect(fine.tone).toBe("done");
    expect(fine.items).toEqual(["License of lab-user1: Kept: you chose to keep the persona licenses."]);
  });

  it("finishes cleanly or asks for the user from the steps", () => {
    expect(operationOutcome("Saving cost", [], { ok: true, value: { removed: [], residuals: [] } })).toMatchObject({ tone: "done", text: "Saving cost finished." });
    expect(operationOutcome("Hydrating", [{ stepId: "p", state: "waiting_for_user", message: "" }], null).tone).toBe("turn");
  });

  it("calls a step blocked by a missing license your turn, not a stop", () => {
    const steps = [{ stepId: "gsa", state: "pending" as const, message: "Blocked: License missing." }, { stepId: "vm", state: "done" as const, message: "ok" }];
    const notice = operationOutcome("Hydrating", steps, { ok: true, value: [] }, id => id.toUpperCase());
    expect(notice).toEqual({ tone: "turn", text: "Hydrating built what it could. GSA needs you first: License missing.", items: [] });
    expect(notificationTitle(notice.tone)).toBe("Your turn");
    // A step that only waits for an earlier one says nothing.
    expect(operationOutcome("Hydrating", [{ stepId: "x", state: "pending", message: "Waiting for 'gsa'." }], { ok: true, value: [] }).tone).toBe("done");
    expect(blockedReason({ state: "failed", message: "Blocked: x" })).toBeNull();
    expect(shownMessage("Blocked: License missing.")).toBe("License missing.");
  });
});

describe("plan reload during a run", () => {
  it("keeps the updates that arrived while the plan was read", () => {
    const live = { a: "old", b: "new" };
    expect(keepNewer(live, { a: 100, b: 300 }, 200)).toEqual({ b: "new" });
  });
});
