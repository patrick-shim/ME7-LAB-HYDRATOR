import { describe, expect, it } from "vitest";
import { followSavedOptions, monthlyEstimate, optionProblems, optionsForm, type OptionsForm, withDefaultOptions, withRecommendedLicense, withSavedOptions, withAddresses, withDomain } from "./lab-options";
import { checkNote, landingPage, reachablePages, fillGuide, fillValue, runLooksBack, runStatus, minutesText, remainingCost, runHeadline, settleInterrupted, operationOutcome, notificationTitle, monthlyUsdText, keepNewer, blockedReason, shownMessage, isLeftBehind, leftBehind, operationTarget, keepUnchanged, gapsUnread, stepsUnderWay, INTERRUPTED_MESSAGE, type RunningStep } from "./lab-view";
import type { Inspection, LabOptions, LabProfile, Operation, PlannedStep, StepState } from "./types";
import { setLang, t, tx } from "./i18n";
import { MENU } from "./menu";
import { engineError, errorText } from "./ui";
import guides from "../src-tauri/src/engine/guides.rs?raw";

function step(id: string, stage: string, status: "done" | "needed" | "blocked", cost = 0): PlannedStep {
  const inspection: Inspection = status === "done" ? { status, evidence: "ok" } : status === "blocked" ? { status, reason: "no" } : { status, changes: ["x"] };
  return { info: { id, stage, title: id, why: "", mode: "auto", reversibility: "reversible", learnUrl: "", portalUrl: null, dependsOn: [], estMonthlyUsd: cost }, inspection, state: "pending", selfAttested: false, guide: [], message: "" };
}

const options: LabOptions = { region: "eastus2", vmSize: "Standard_D4s_v5", licenseSkuId: "", personas: ["lab-user1"], shutdownTime: "1900", timeZone: "Korea Standard Time", budgetUsd: 300, includeVm: true, singleSession: false };
const lab: LabProfile = { labId: "a1b2c3", tenant: "x.onmicrosoft.com", tenantId: "", tenantName: "", defaultDomain: "", clientId: "", subscriptionId: "", subscriptionName: "", options: null, createdAt: "" };

describe("lab view", () => {
  it("unlocks pages as the lab progresses", () => {
    // This computer's check, the app's own settings and the help need no lab.
    expect([...reachablePages(null, false)]).toEqual(["labs", "readiness", "settings", "help"]);
    expect(reachablePages(lab, false).has("connect")).toBe(true);
    expect(reachablePages(lab, true).has("options")).toBe(false);
    expect(reachablePages({ ...lab, subscriptionId: "s" }, true).has("options")).toBe(true);
    expect(reachablePages({ ...lab, subscriptionId: "s" }, true).has("hydrate")).toBe(false);
    const built = reachablePages({ ...lab, subscriptionId: "s", options }, true);
    expect(built.has("dehydrate")).toBe(true);
    // Every item of the menu can be reached once the options are saved.
    expect(MENU.flatMap(group => group.items).filter(item => !built.has(item.id))).toEqual([]);
  });

  it("opens a lab on what is still to set up, else on its overview", () => {
    expect(landingPage(undefined, true)).toBe("connect");
    expect(landingPage({ ...lab, subscriptionId: "s", options }, false)).toBe("connect");
    expect(landingPage({ ...lab, subscriptionId: "s" }, true)).toBe("options");
    expect(landingPage({ ...lab, subscriptionId: "s", options }, true)).toBe("overview");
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
  const lab = { labId: "bdc805", defaultDomain: "contoso.onmicrosoft.com", subscriptionId: "sub-1" };
  const text = "{group} · {workspace} · {title} {lab} · {slug}-{lab}-helpdesk · lab-user1@{domain}";
  expect(fillGuide(text, lab)).toBe("LAB-E7-bdc805 · law-e7lab-bdc805 · E7 Lab bdc805 · e7lab-bdc805-helpdesk · lab-user1@contoso.onmicrosoft.com");
  expect(fillGuide(text, { ...lab, labId: "261226-0930" }))
    .toBe("LAB-ME7-261226-0930 · law-me7lab-261226-0930 · ME7 Lab 261226-0930 · me7lab-261226-0930-helpdesk · lab-user1@contoso.onmicrosoft.com");
  expect(fillValue("{easm} {subscription} {resourcegroup}", { ...lab, labId: "261226-0930" })).toBe("easmme7lab2612260930 sub-1 rg-me7lab-261226-0930");
  // Every placeholder the engine's guides use has a value here.
  const used = new Set((guides as string).match(/\{[a-z]+\}/g));
  expect([...used].filter(name => fillValue(name, lab) === name)).toEqual([]);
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
    expect(runHeadline(status)).toBe("Sign in to the Defender window the app opened, then leave it open");
    expect(runHeadline(status, null, "Turning on the connector")).toBe("Working in Defender: session-host");
  });

  it("shows a cleanup, a portal sign-in or a read error rather than a hydrate step", () => {
    expect(runStatus(plan, {}, { ...op, kind: "dehydrate" }).kind).toBe("cleanup");
    expect(runStatus(plan, {}, { ...op, kind: "portal" }).kind).toBe("portal");
    expect(runStatus(null, {}, null, "Sign in again.").kind).toBe("error");
  });

  it("counts a blocked step and one that waits for it: the run builds both once the way is clear", () => {
    const costly = [step("a", "s", "blocked", 40), step("b", "s", "blocked", 30), step("c", "s", "done", 20)];
    costly[0].inspection = { status: "blocked", reason: "Could not read the workspace: 403" };
    costly[1].inspection = { status: "blocked", reason: "Waits for a." };
    expect(remainingCost(costly)).toMatchObject({ total: 70, steps: [{ title: "a", usd: 40 }, { title: "b", usd: 30 }] });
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
    // Only the line that states a price counts, not one that says there is none.
    changed[1].inspection = { status: "needed", changes: ["Cost: none of its own"] };
    expect(remainingCost(changed).total).toBe(0);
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
    expect(dehydrate.text).toBe("Dehydrate of lab x stopped, as you asked. Nothing in the tenant was changed.");
  });

  it("reads what happened from the engine's English in every language of the window", () => {
    // What a run ended with is kept as the engine wrote it (engineError), so
    // your own Stop is your turn in Korean and Japanese too, not a failure.
    const stopped = new Error("Stopped at your request before 'Create the VM'. Nothing was left half done; Continue hydrating picks up from here.");
    for (const lang of ["ko", "ja"] as const) {
      setLang(lang);
      try {
        const kept = engineError(stopped);
        expect(kept).toBe(stopped.message);
        expect(errorText(stopped)).not.toBe(stopped.message);
        const stop = operationOutcome("Hydrating", [], { ok: false, error: kept });
        expect(stop.tone).toBe("turn");
        expect(stop.text).toBe(t("{operation} stopped, as you asked.", { operation: tx("Hydrating") }) + " " + t("Continue hydrating picks up from there."));
        expect(stop.text).not.toMatch(/Stopped|stopped/);
        // The translated text, as the window stored it before, read as a failure.
        expect(operationOutcome("Hydrating", [], { ok: false, error: errorText(stopped) }).tone).toBe("error");
        const taken = operationOutcome("Hydrating", [], { ok: false, error: engineError("Stopped because another computer ran this lab before 'Create the VM': Lab abc123 was run on DESKTOP-B while this computer was asleep or offline. Choose Continue hydrating here once DESKTOP-B is done.") });
        expect(taken.tone).toBe("turn");
        expect(taken.text).not.toContain("Stopped because");
        const waits = operationOutcome("Working in the Microsoft Defender portal", [], { ok: false, error: engineError("Not confirmed yet: Turn on the switch in Defender.") });
        expect(waits.tone).toBe("turn");
        const offline = "The network or your sign-in was lost at 'Create the VM', so nothing after it was tried. Choose Continue hydrating once it is back (choose Sign in again on Connect if the app asks). Quota";
        const lost = operationOutcome("Hydrating", [{ stepId: "vm", state: "failed", message: "Quota" }], { ok: false, error: engineError(offline) });
        expect(lost.text).toBe(t("{operation} stopped: {error}", { operation: tx("Hydrating"), error: tx(offline) }));
      } finally { setLang("en"); }
    }
    expect(engineError(42)).toMatch(/^This did not work, and the app got no reason for it\./);
  });

  it("words the note under a portal step for who checks it", () => {
    // The run looks between two of its steps. It promises no look inside a step: most steps have none, however long they take.
    const run = "The run looks at this step between its steps, so a long step can delay that; it marks it done once it sees the change and then builds the steps that wait for it.";
    expect(checkNote({ selfAttested: false, appBuilt: false }, true)).toBe(run);
    expect(checkNote({ selfAttested: false, appBuilt: true }, true)).toBe(run);
    expect(run).not.toMatch(/once a minute|20 seconds|Continue hydrating/);
    expect(checkNote({ selfAttested: false, appBuilt: false }, false)).toBe("The app checks every 20 seconds and marks this step done once it sees the change; Continue hydrating then builds the steps that wait for it.");
    expect(checkNote({ selfAttested: false, appBuilt: true }, false)).toBe("The app checks every 20 seconds and marks this step done once it sees the change; Continue hydrating then builds the rest.");
    // Nobody but you can say a step Microsoft offers no read for is done, run or no run.
    for (const hydrating of [true, false]) expect(checkNote({ selfAttested: true, appBuilt: false }, hydrating)).toContain("I've done it");
  });

  // A scenario action, a cleanup, Do it for me or another lab's operation holds the
  // lab: no run looks at the step and the page's own check waits until it has ended.
  // The 20 seconds are promised only if the step still waits then: a Dehydrate
  // that ends clean puts it back to To do, and the page checks only steps that wait.
  it("says under a portal step that the app does not check it every 20 seconds while another operation holds the lab", () => {
    const held = "While another operation is running, the app does not check this step every 20 seconds. Once that has ended, if this step still waits for you, the app checks every 20 seconds and marks it done once it sees the change; ";
    expect(checkNote({ selfAttested: false, appBuilt: false }, false, true)).toBe(held + "Continue hydrating then builds the steps that wait for it.");
    expect(checkNote({ selfAttested: false, appBuilt: true }, false, true)).toBe(held + "Continue hydrating then builds the rest.");
    // A step only you can call done says so whatever runs.
    expect(checkNote({ selfAttested: true, appBuilt: false }, false, true)).toContain("I've done it");
    // Left out, nothing holds the lab.
    expect(checkNote({ selfAttested: false, appBuilt: false }, false)).not.toContain("another operation");
  });

  // A scenario action takes the busy slot as a Hydrate does, runs its one step and
  // ends: the note under a step that waits for you promised a check no run makes.
  it("takes only a Hydrate for a run that looks back at the steps left to you", () => {
    const operation = (label: string, kind: Operation["kind"] = "hydrate"): Operation => ({ labId: "abc123", kind, label, startedAt: "" });
    expect(runLooksBack(operation("Hydrating lab abc123"))).toBe(true);
    // Started from another window or the command line.
    expect(runLooksBack(operation("Hydrating lab abc123 (started 10:24) in another app window or on the command line"))).toBe(true);
    // The labels of the engine's scenario actions (commands/scenarios.rs).
    for (const label of [
      "Sending Perception signals for lab abc123",
      "Resetting the Perception scenario of lab abc123",
      "Putting the WAF policy of lab abc123 back as it started",
      "Sending Active Directory signals for lab abc123",
      "Setting up the weak spots of the Active Directory of lab abc123 again",
    ]) expect(runLooksBack(operation(label)), label).toBe(false);
    expect(runLooksBack(operation("Dehydrating lab abc123", "dehydrate"))).toBe(false);
    expect(runLooksBack(operation("Working in the Microsoft Defender portal", "portal"))).toBe(false);
    expect(runLooksBack(null)).toBe(false);
  });

  it("follows lab options saved elsewhere while Lab options is open, but keeps what you changed", () => {
    const saved = { ...options, budgetUsd: 500 };
    // Nothing changed on the page: the page takes the saved ones (a copy that reads the same counts as unchanged).
    expect(followSavedOptions(options, options, saved)).toBe(saved);
    expect(followSavedOptions({ ...options }, options, saved)).toBe(saved);
    expect(followSavedOptions(null, null, saved)).toBe(saved);
    // An edit under way stays.
    const edited = { ...options, region: "westus3" };
    expect(followSavedOptions(edited, options, saved)).toBe(edited);
    // A lab whose options are not saved yet has nothing to follow.
    expect(followSavedOptions(edited, options, null)).toBe(edited);
  });

  describe("Lab options for a lab with no saved options", () => {
    const defaults: LabOptions = { ...options, licenseSkuId: "" };
    const saved: LabOptions = { ...defaults, region: "koreacentral", budgetUsd: 500 };
    // What happens to the page, in the order it happens.
    type Moment = ["defaults"] | ["license", string] | ["saved", LabOptions] | ["edit", Partial<LabOptions>];
    const after = (events: Moment[], start: LabOptions | null = null): OptionsForm => events.reduce<OptionsForm>((form, event) => {
      if (event[0] === "defaults") return withDefaultOptions(form, defaults);
      if (event[0] === "license") return withRecommendedLicense(form, event[1]);
      if (event[0] === "saved") return withSavedOptions(form, event[1]);
      return { ...form, shown: { ...form.shown!, ...event[1] } };
    }, optionsForm(start));

    it("shows the defaults with the recommended license, whichever is read first", () => {
      expect(after([]).shown).toBeNull();
      expect(after([["defaults"]]).shown).toEqual(defaults);
      const picked = { ...defaults, licenseSkuId: "e7" };
      expect(after([["defaults"], ["license", "e7"]]).shown).toEqual(picked);
      expect(after([["license", "e7"], ["defaults"]]).shown).toEqual(picked);
      // Read a second time, neither changes what the page shows.
      expect(after([["defaults"], ["license", "e7"], ["edit", { licenseSkuId: "" }], ["license", "e7"], ["defaults"]]).shown).toEqual(defaults);
    });

    // The page showed the defaults as if you had changed them: options saved from
    // the command line were not taken, and Save put the defaults over them.
    it("follows options saved elsewhere while it shows only what it chose itself", () => {
      for (const events of [
        [["defaults"], ["saved", saved]],
        [["defaults"], ["license", "e7"], ["saved", saved]],
        [["license", "e7"], ["defaults"], ["saved", saved]],
        // Saved before the defaults or the tenant's licenses were read: those come too late to replace them.
        [["saved", saved]],
        [["saved", saved], ["defaults"]],
        [["saved", saved], ["defaults"], ["license", "e7"]],
        [["saved", saved], ["license", "e7"], ["defaults"]],
        [["license", "e7"], ["saved", saved], ["defaults"]],
        [["defaults"], ["saved", saved], ["license", "e7"]],
        // A change you put back is no change.
        [["defaults"], ["license", "e7"], ["edit", { budgetUsd: 900 }], ["edit", { budgetUsd: defaults.budgetUsd }], ["saved", saved]],
      ] as Moment[][]) {
        expect(after(events).shown, JSON.stringify(events.map(event => event[0]))).toBe(saved);
      }
      // Saved a second time: followed again.
      const again = { ...saved, budgetUsd: 700 };
      expect(after([["defaults"], ["license", "e7"], ["saved", saved], ["saved", again]]).shown).toBe(again);
    });

    it("keeps Don't assign licenses when the saved options chose it", () => {
      const none = { ...saved, licenseSkuId: "" };
      for (const events of [
        [["saved", none], ["license", "e7"]],
        [["defaults"], ["saved", none], ["license", "e7"]],
        [["license", "e7"], ["defaults"], ["saved", none]],
      ] as Moment[][]) {
        expect(after(events).shown).toBe(none);
      }
      // A lab that had saved options when the page opened.
      expect(after([["license", "e7"], ["defaults"]], none).shown).toBe(none);
    });

    it("never changes what you changed on the page", () => {
      const edit: Partial<LabOptions> = { region: "westus3" };
      const picked = { ...defaults, licenseSkuId: "e7", region: "westus3" };
      for (const [events, shown] of [
        [[["defaults"], ["edit", edit], ["saved", saved]], { ...defaults, ...edit }],
        [[["defaults"], ["license", "e7"], ["edit", edit], ["saved", saved]], picked],
        // The recommended license is the page's choice: it is not taken for your edit, and yours is not lost to it.
        [[["defaults"], ["edit", edit], ["license", "e7"], ["saved", saved]], picked],
        [[["license", "e7"], ["defaults"], ["edit", edit], ["saved", saved]], picked],
        // Options saved first, changed on the page, then what was read for a lab with none arrives late.
        [[["saved", saved], ["edit", edit], ["defaults"], ["license", "e7"]], { ...saved, ...edit }],
        [[["defaults"], ["saved", saved], ["edit", edit], ["license", "e7"], ["saved", { ...saved, budgetUsd: 700 }]], { ...saved, ...edit }],
        // The license you chose yourself, also when it is Don't assign licenses.
        [[["defaults"], ["license", "e7"], ["edit", { licenseSkuId: "" }], ["saved", saved]], defaults],
        [[["defaults"], ["license", "e7"], ["edit", { licenseSkuId: "e5" }], ["license", "e7"], ["saved", saved]], { ...defaults, licenseSkuId: "e5" }],
      ] as [Moment[], LabOptions][]) {
        expect(after(events).shown, JSON.stringify(events.map(event => event[0]))).toEqual(shown);
      }
    });

    it("takes a lab's saved options as they are when the page opens", () => {
      const form = optionsForm(saved);
      expect(form.shown).toBe(saved);
      // The same options read again start nothing over.
      expect(withSavedOptions(form, saved)).toBe(form);
      expect(withSavedOptions(optionsForm(null), null)).toEqual(optionsForm(null));
    });
  });

  it("shows a portal action the step did not confirm as your turn", () => {
    const notice = operationOutcome("Working in the Microsoft Defender portal", [], { ok: false, error: "Not confirmed yet: Turn on the switch in Defender." });
    expect(notice.tone).toBe("turn");
    expect(notice.text).toBe("Work in the Microsoft Defender portal: not confirmed yet. Turn on the switch in Defender.");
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
    const report = { removed: ["rg"], residuals: [{ label: "Group", reason: "in use", portalUrl: null, kind: "failed" }, { label: "Role", reason: "", portalUrl: null, kind: "failed" }] };
    const notice = operationOutcome("Dehydrating", [], { ok: true, value: report });
    expect(notice).toMatchObject({ tone: "warning", items: ["Group: in use", "Role"] });
    expect(notice.text).toContain("2 items were left");
    expect(notificationTitle(notice.tone)).not.toBe("Finished");
    // Licenses kept on purpose are what the user asked for, not a leftover.
    const kept = { removed: ["rg"], residuals: [{ label: "License of lab-user1", reason: "Kept: you chose to keep the persona licenses.", portalUrl: null, kind: "kept" }] };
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

describe("opening the running operation", () => {
  const running: LabProfile = { ...lab, labId: "aaa111", subscriptionId: "s", options };
  const other: LabProfile = { ...lab, labId: "bbb222", subscriptionId: "s", options };
  const hydrate: Operation = { labId: "aaa111", kind: "hydrate", label: "Hydrating lab aaa111", startedAt: "" };

  // Open lab stays open during a run: with another lab in the window, Open
  // Hydrate used to show that lab's page, which has nothing of the run.
  it("opens the page of the lab the operation runs for, whichever lab the window is on", () => {
    const onOther = reachablePages(other, false);
    expect(operationTarget(hydrate, [running, other], onOther)).toEqual({ labId: "aaa111", page: "hydrate" });
    // With no lab in the window either.
    expect(operationTarget(hydrate, [running, other], reachablePages(null, false))).toEqual({ labId: "aaa111", page: "hydrate" });
  });

  it("opens Dehydrate for a cleanup and for the leftover search", () => {
    for (const kind of ["dehydrate", "remove-billable", "identity-remove", "sweep"] as const) {
      expect(operationTarget({ ...hydrate, kind }, [running], reachablePages(null, false))).toEqual({ labId: "aaa111", page: "dehydrate" });
    }
    expect(operationTarget({ ...hydrate, kind: "portal" }, [running], reachablePages(null, false))?.page).toBe("hydrate");
  });

  it("leaves the window on its lab for an app update, which belongs to no lab", () => {
    const update: Operation = { labId: "", kind: "update", label: "Updating", startedAt: "" };
    expect(operationTarget(update, [running, other], reachablePages(other, true))).toEqual({ labId: null, page: "hydrate" });
    // Nothing to open while that lab's Hydrate page is not open yet.
    expect(operationTarget(update, [running, other], reachablePages(other, false))).toBeNull();
  });
});

describe("the step the pill and the banner name", () => {
  const after = (updates: [string, StepState][]) => updates.reduce<RunningStep[]>((running, [stepId, state], index) => stepsUnderWay(running, { stepId, state }, 1000 * (index + 1)), []);
  const current = (running: RunningStep[]) => running[running.length - 1] ?? null;

  it("is the step under way, from its first update", () => {
    const running = after([["budget", "running"], ["budget", "running"]]);
    expect(current(running)).toEqual({ id: "budget", since: 1000 });
    expect(current(after([["budget", "running"], ["budget", "done"]]))).toBeNull();
    expect(current(after([["budget", "running"], ["budget", "waiting_for_user"]]))).toBeNull();
  });

  // The VM build goes on for half an hour; meanwhile the run builds the steps
  // a portal step held back. When one of them ends, the wait is still the wait.
  it("goes back to the step that waits on Microsoft when a step built meanwhile ends", () => {
    const meanwhile = after([["session-host", "running"], ["defender-intune", "running"]]);
    expect(current(meanwhile)?.id).toBe("defender-intune");
    const back = after([["session-host", "running"], ["defender-intune", "running"], ["defender-intune", "running"], ["defender-intune", "done"]]);
    // With the time the wait has taken, not a clock that starts over.
    expect(current(back)).toEqual({ id: "session-host", since: 1000 });
    expect(current(after([["session-host", "running"], ["defender-intune", "running"], ["defender-intune", "failed"], ["mde-onboarding", "running"], ["mde-onboarding", "done"], ["session-host", "running"]]))).toEqual({ id: "session-host", since: 1000 });
    expect(after([["session-host", "running"], ["defender-intune", "running"], ["defender-intune", "done"], ["session-host", "done"]])).toEqual([]);
  });

  it("changes nothing for an update of a step that is not under way", () => {
    const running = after([["session-host", "running"]]);
    expect(stepsUnderWay(running, { stepId: "personas", state: "done" }, 9000)).toBe(running);
    expect(stepsUnderWay(running, { stepId: "session-host", state: "running" }, 9000)).toBe(running);
  });
});

describe("reading the saved labs again", () => {
  const first: LabProfile = { ...lab, labId: "aaa111", subscriptionId: "s", options };
  const second: LabProfile = { ...lab, labId: "bbb222" };
  const read = (labs: LabProfile[]): LabProfile[] => JSON.parse(JSON.stringify(labs));

  // The window reads them again every time it comes back to the front. A lab
  // object that changed made Lab options read the tenant's licenses again.
  it("keeps every lab that reads the same as the object it was", () => {
    const before = [first, second];
    expect(keepUnchanged(before, read(before))).toBe(before);
  });

  it("takes the lab that changed, and leaves the others as they were", () => {
    const before = [first, second];
    const changed = { ...first, options: { ...options, identity: false } };
    const next = keepUnchanged(before, read([changed, second]));
    expect(next).not.toBe(before);
    expect(next[0]).toEqual(changed);
    expect(next[0]).not.toBe(first);
    expect(next[1]).toBe(second);
  });

  it("follows labs that were added, forgotten or listed in another order", () => {
    const before = [first, second];
    expect(keepUnchanged(before, read([first]))).toEqual([first]);
    const third: LabProfile = { ...lab, labId: "ccc333" };
    const more = keepUnchanged(before, read([second, first, third]));
    expect(more.map(item => item.labId)).toEqual(["bbb222", "aaa111", "ccc333"]);
    expect(more[0]).toBe(second);
    expect(more[1]).toBe(first);
    expect(keepUnchanged([], read(before))).toEqual(before);
  });
});

describe("permission notices after a read that failed", () => {
  it("keeps what was showing for the lab, and shows nothing of another lab's", () => {
    const shown = { labId: "aaa111", gaps: ["The lab app in this tenant lacks SecurityIdentitiesSensors.ReadWrite.All."] };
    expect(gapsUnread(shown, "aaa111")).toBe(shown);
    expect(gapsUnread(shown, "bbb222")).toEqual({ labId: "bbb222", gaps: [] });
  });
});

describe("a new lab with every option on", () => {
  const all: LabOptions = { ...options, vmAgents: true, mcpGateway: true, agentOrgShare: true, juiceShop: true, juiceWaf: true, easm: true, perceptionScenarios: true, identity: true };
  it("is saved without a domain: Hydrate asks for it", () => {
    expect(optionProblems(all)).toEqual([]);
    expect(optionProblems({ ...all, juiceShop: false }).length).toBeGreaterThan(0);
  });
  it("shows the names a domain gives, and keeps addresses saved elsewhere while Lab options was open", () => {
    expect(withDomain(all, " Contoso.com. ")).toMatchObject({ juiceDomain: "contoso.com", juiceHost: "juice", noDomain: false });
    expect(optionProblems(withDomain(all, "contoso.com", { waf: "juice" })).length).toBe(1);
    const saved = { ...withDomain(all, "contoso.com"), targetsCallback: "20.1.2.3", region: "westeurope" };
    expect(withAddresses({ ...all, region: "koreacentral" }, saved)).toMatchObject({ juiceDomain: "contoso.com", targetsCallback: "20.1.2.3", region: "koreacentral" });
    expect(withAddresses(all, null)).toBe(all);
  });
  it("adds up what the options cost", () => {
    expect(monthlyEstimate(options)).toBe(83);
    expect(monthlyEstimate(all)).toBe(477);
    expect(monthlyEstimate({ ...all, juiceWafTier: "premium" })).toBe(772);
  });
});
