import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { HydratePage, Timeline } from "./HydratePage";
import { areaProgress } from "./journey";
import { runStatus } from "./lab-view";
import { TurnBox, type TurnActions } from "./components/YourTurn";
import { portalHeard, type PortalRun } from "./portal-run";
import type { DnsRecord, LabProfile, Operation, PlannedStep } from "./types";

const lab = { labId: "abc123", tenant: "contoso.onmicrosoft.com", defaultDomain: "contoso.onmicrosoft.com", options: null } as LabProfile;

/** What the boxes of the steps that wait for you do: nothing, here. */
const actions = (set: Partial<TurnActions> = {}): TurnActions => ({ busy: null, checking: null, locked: false, hydrating: false, held: false, after: null, onPortal: () => undefined, onVerify: () => undefined, onHydrate: () => undefined, onError: () => undefined, ...set });

/** A step Lab options turned off whose earlier build is still in the lab. */
const left: PlannedStep = {
  info: { id: "identity-servers", stage: "Perception", title: "Build the lab's Active Directory servers", why: "", mode: "auto", reversibility: "reversible", learnUrl: "", portalUrl: null, dependsOn: [], estMonthlyUsd: 0 },
  inspection: { status: "done", evidence: "Not chosen in Lab options. The lab's Active Directory from an earlier run is still in the lab and costs money." },
  state: "done", selfAttested: false, guide: [], message: "", leftBehind: true,
};

function timeline(locked: boolean, operation: Operation | null) {
  const plan = [left];
  const run = runStatus(plan, {}, operation);
  return renderToStaticMarkup(<Timeline plan={plan} states={{}} live={{}} lab={lab} run={run} rows={{ current: {} }} areas={{ current: {} }} stepStarted={{}} now={0} checks={{}}
    busy={null} locked={locked} checkLocked={locked} actions={actions({ locked })} reading={false} journey={areaProgress(plan, {}, run)}
    onHydrate={() => undefined} onRecheck={() => undefined} onError={() => undefined} onDiagnostics={() => undefined}
    onDehydrate={() => undefined} onSaveLenders={async () => undefined} />);
}

describe("a step that is off in Lab options but still in the lab", () => {
  const openDehydrate = /<button class="button small"([^>]*)>(?:<[^>]*>)*Open Dehydrate<\/button>/;

  it("says so, with the way to the Dehydrate page", () => {
    const html = timeline(false, null);
    expect(html).toContain("Off in Lab options, but still in the lab");
    expect(html).toMatch(openDehydrate);
  });

  // The button only opens a page, as the sidebar does. Held back by a run or
  // a plan read it was a dead control under a warning about money.
  it("keeps Open Dehydrate open while a run or a plan read holds the other buttons back", () => {
    const other: Operation = { labId: "zzz999", kind: "hydrate", label: "Hydrating lab zzz999", startedAt: "" };
    for (const html of [timeline(true, null), timeline(true, other)]) {
      const button = html.match(openDehydrate);
      expect(button).not.toBeNull();
      expect(button![1]).not.toContain("disabled");
    }
  });
});

describe("a step that waits for you", () => {
  /** A portal step the app can check, with its clicks. */
  const yours: PlannedStep = {
    info: { id: "perception-setup", stage: "Perception", title: "Set up Perception", why: "", mode: "guided", reversibility: "reversible", learnUrl: "", portalUrl: null, dependsOn: [], estMonthlyUsd: 0 },
    inspection: { status: "needed", changes: ["Perception is not set up"] },
    state: "waiting_for_user", selfAttested: false, guide: [{ action: "Open Perception's setup", control: null, value: null, expect: null, url: "https://security.microsoft.com" }], message: "Do this in the portal (the steps are below).",
  };

  function note(hydrating: boolean) {
    const operation: Operation | null = hydrating ? { labId: lab.labId, kind: "hydrate", label: "Hydrating lab abc123", startedAt: "" } : null;
    // A run goes past a step left to you and works on another.
    const working: PlannedStep = { ...left, info: { ...left.info, id: "lab-vm", title: "Create the lab VM" }, inspection: { status: "needed", changes: ["x"] }, state: hydrating ? "running" : "pending", leftBehind: false };
    const plan = [yours, working];
    const run = runStatus(plan, {}, operation);
    const html = renderToStaticMarkup(<Timeline plan={plan} states={{}} live={{}} lab={lab} run={run} rows={{ current: {} }} areas={{ current: {} }} stepStarted={{}} now={0} checks={{}}
      busy={null} locked={hydrating} checkLocked={false} actions={actions({ locked: hydrating, hydrating })} reading={false} journey={areaProgress(plan, {}, run)}
      onHydrate={() => undefined} onRecheck={() => undefined} onError={() => undefined} onDiagnostics={() => undefined}
      onDehydrate={() => undefined} onSaveLenders={async () => undefined} />);
    return html.match(/<p class="guide-note">(.*?)<\/p>/)?.[1] ?? "";
  }

  // The page's own check every 20 seconds waits for a run of this lab to end,
  // and Continue hydrating is off meanwhile: the note says what is true then.
  it("says who checks it: the run while one is going, the page every 20 seconds otherwise", () => {
    expect(note(false)).toContain("The app checks every 20 seconds and marks this step done once it sees the change; Continue hydrating then builds the steps that wait for it.");
    const during = note(true);
    // Between two of its steps: the run promises no look inside a step, however long that takes.
    expect(during).toContain("The run looks at this step between its steps, so a long step can delay that; it marks it done once it sees the change and then builds the steps that wait for it.");
    expect(during).not.toContain("once a minute");
    expect(during).not.toContain("20 seconds");
    expect(during).not.toContain("Continue hydrating");
  });

  /** The steps the operation going has come to, as the app keeps them: the step that waits for you, checked and left to you again by this run. */
  const CAME_TO = { [yours.info.id]: 1 };

  /** The Hydrate page with `operation` going (none: nothing runs) and the steps it has come to: the note under the waiting step, and whether its Check now is off. */
  function page(operation: Operation | null, cameTo: Record<string, number> = {}) {
    // The step the operation works on, after the one left to you.
    const working: PlannedStep = { ...left, info: { ...left.info, id: "perception-signals", title: "Send signals for Perception" }, inspection: { status: "needed", changes: ["x"] }, state: operation ? "running" : "pending", leftBehind: false };
    const html = renderToStaticMarkup(<HydratePage lab={lab} operation={operation} log={[]} stepStarted={cameTo} cached={{ plan: [yours, working], at: 0 }}
      onPlan={() => undefined} onDone={() => undefined} onDehydrate={() => undefined} onError={() => undefined} runOperation={async () => ({ ok: true, value: null })} onLabSaved={() => undefined} />);
    const button = html.match(/<button class="button small(?: primary)?"([^>]*)>(?:<[^>]*>)*Check now<\/button>/);
    expect(button, operation?.label ?? "nothing runs").not.toBeNull();
    return { note: html.match(/<p class="guide-note">(.*?)<\/p>/)?.[1] ?? "", checkOff: button![1].includes("disabled") };
  }
  const going = (label: string, kind: Operation["kind"] = "hydrate", labId = lab.labId, where?: Operation["where"]): Operation => ({ labId, kind, label, startedAt: "", where });
  const RUN_NOTE = "The run looks at this step between its steps";
  const PAGE_NOTE = "The app checks every 20 seconds and marks this step done once it sees the change; Continue hydrating then builds the steps that wait for it.";
  // Promised only if the step still waits when the operation has ended: a Dehydrate that ends clean puts it back to To do.
  const HELD_NOTE = "While another operation is running, the app does not check this step every 20 seconds. Once that has ended, if this step still waits for you, the app checks every 20 seconds and marks it done once it sees the change; Continue hydrating then builds the steps that wait for it.";

  it("leaves Check now on beside a Hydrate of this lab that has left the step to you, and with nothing running", () => {
    const hydrate = page(going("Hydrating lab abc123"), CAME_TO);
    expect(hydrate.note).toContain(RUN_NOTE);
    expect(hydrate.checkOff).toBe(false);
    const idle = page(null);
    expect(idle.note).toContain(PAGE_NOTE);
    expect(idle.note).not.toContain("another operation");
    expect(idle.checkOff).toBe(false);
    // What an earlier operation came to says nothing once it has ended.
    expect(page(null, CAME_TO).checkOff).toBe(false);
  });

  // A step that still waits from an earlier run shows Your turn from the
  // start of the next one, but the engine takes a check, or your word, only
  // once this run has come to the step and left it to you again: until then
  // it answers that the run has not left the step to you yet.
  it("turns Check now off beside a Hydrate of this lab until the run has come to the step", () => {
    const before = page(going("Hydrating lab abc123"));
    expect(before.note).toContain(RUN_NOTE);
    expect(before.checkOff).toBe(true);
    // The run has come to its other step only.
    expect(page(going("Hydrating lab abc123"), { "perception-signals": 1 }).checkOff).toBe(true);
    expect(page(going("Hydrating lab abc123"), { ...CAME_TO, "perception-signals": 2 }).checkOff).toBe(false);
  });

  // A scenario action (Send the signals again) takes the kind of a Hydrate,
  // builds its one step and ends. A cleanup, Do it for me and another lab's
  // operation hold the lab too. No run looks at the step that waits for you
  // then, the page's own check waits, and the engine refuses a check beside
  // them: the note says so and Check now is off.
  it("says the page does not check it every 20 seconds while another operation holds the lab, and turns Check now off", () => {
    for (const operation of [
      going("Sending Perception signals for lab abc123"),
      going("Resetting the Perception scenario of lab abc123"),
      going("Removing billable resources of lab abc123", "remove-billable"),
      going("Dehydrating lab abc123", "dehydrate"),
      going("Working in the Microsoft Defender portal", "portal"),
      going("Hydrating lab zzz999", "hydrate", "zzz999"),
      going("Dehydrating lab zzz999", "dehydrate", "zzz999"),
    ]) {
      // Whether or not the operation came to the step (Do it for me works on the one it was asked for).
      for (const cameTo of [{}, CAME_TO]) {
        const held = page(operation, cameTo);
        expect(held.note, operation.label).toContain(HELD_NOTE);
        expect(held.note, operation.label).not.toContain(RUN_NOTE);
        expect(held.checkOff, operation.label).toBe(true);
      }
    }
  });

  // A Hydrate in another app window or on the command line looks back at the
  // step as any Hydrate does, but it holds the lab's lock in its own process:
  // a check from this window would be refused.
  it("turns Check now off beside a Hydrate that runs in another app window or on the command line", () => {
    const elsewhere = page(going("Hydrating lab abc123 (started 10:24) in another app window or on the command line", "hydrate", lab.labId, "elsewhere"), CAME_TO);
    expect(elsewhere.note).toContain(RUN_NOTE);
    expect(elsewhere.checkOff).toBe(true);
    expect(page(going("Hydrating lab abc123", "hydrate", lab.labId, "here"), CAME_TO).checkOff).toBe(false);
  });
});

describe("a DNS step's records", () => {
  const records: DnsRecord[] = [{ kind: "CNAME", name: "juice", fqdn: "juice.contoso.com", value: "", required: true, status: "waiting", seen: [], note: "Shown once Juice Shop runs." }];
  /** One of the DNS steps, with its records and its clicks. */
  const dns = (id: string, over: Partial<PlannedStep>): PlannedStep => ({
    info: { id, stage: "Security operations", title: "Add the DNS records at your DNS provider", why: "", mode: "guided", reversibility: "partial", learnUrl: "", portalUrl: null, dependsOn: [], estMonthlyUsd: 0 },
    inspection: { status: "needed", changes: ["Add a CNAME and two TXT records"] },
    state: "pending", selfAttested: false, guide: [{ action: "Open the DNS records of your domain", control: null, value: null, expect: null, url: null }], message: "", records, ...over,
  });
  function shown(step: PlannedStep, atTop: string[] = []) {
    const plan = [step];
    const run = runStatus(plan, {}, null);
    return renderToStaticMarkup(<Timeline plan={plan} states={{}} live={{}} lab={lab} run={run} rows={{ current: {} }} areas={{ current: {} }} stepStarted={{}} now={0} checks={{}}
      busy={null} locked={false} checkLocked={false} actions={actions()} atTop={atTop} reading={false} journey={areaProgress(plan, {}, run)}
      onHydrate={() => undefined} onRecheck={() => undefined} onError={() => undefined} onDiagnostics={() => undefined}
      onDehydrate={() => undefined} onSaveLenders={async () => undefined} />);
  }
  const known = [{ ...records[0], value: "app.azurecontainerapps.io", status: "missing" as const, note: "Not found yet." }];

  it("lead to the card at the top while the step is Your turn, and are not shown twice", () => {
    for (const id of ["juice-dns", "juice-waf-dns", "targets-dns"]) {
      const html = shown(dns(id, { state: "waiting_for_user", records: known }), [id]);
      expect(html, id).toMatch(/<button class="tl-row" aria-expanded="false">/);
      expect(html, id).not.toContain("app.azurecontainerapps.io");
    }
  });

  it("are listed on a blocked step once they are known, and not before", () => {
    const blocked = { inspection: { status: "blocked", reason: "Waits for 'Deploy Juice Shop'." } } as const;
    expect(shown(dns("juice-dns", { ...blocked, records: known }))).toContain("app.azurecontainerapps.io");
    const waits = shown(dns("juice-dns", blocked));
    expect(waits).not.toContain("juice.contoso.com");
    expect(waits).toContain("Re-check");
  });
});

describe("a step that uses a Microsoft preview feature", () => {
  const step = (state: PlannedStep["state"], portalUrl: string | null): PlannedStep => ({ ...left, leftBehind: false, state, message: "It failed.",
    info: { ...left.info, id: "gsa-tenant", title: "Turn on Global Secure Access", portalUrl }, inspection: { status: "needed", changes: ["Activate it"] }, previews: ["Global Secure Access settings"] });
  const shown = (plan: PlannedStep[]) => {
    const run = runStatus(plan, {}, null);
    return renderToStaticMarkup(<Timeline plan={plan} states={{}} live={{}} lab={lab} run={run} rows={{ current: {} }} areas={{ current: {} }} stepStarted={{}} now={0} checks={{}}
      busy={null} locked={false} checkLocked={false} actions={actions()} reading={false} journey={areaProgress(plan, {}, run)}
      onHydrate={() => undefined} onRecheck={() => undefined} onError={() => undefined} onDiagnostics={() => undefined}
      onDehydrate={() => undefined} onSaveLenders={async () => undefined} />);
  };

  it("names it, and offers the portal only where there is one", () => {
    expect(shown([step("failed", "https://entra.microsoft.com")])).toContain("Uses a Microsoft preview feature: Global Secure Access settings.");
    expect(shown([step("failed", "https://entra.microsoft.com")])).toContain("You can also do the step in the portal");
    expect(shown([step("failed", null)])).not.toContain("You can also do the step in the portal");
    expect(shown([{ ...step("failed", null), previews: undefined }])).not.toContain("preview feature");
  });

  it("marks it beta api on its row, and no other step", () => {
    expect(shown([step("failed", null)]).match(/class="beta-tag"/g)).toHaveLength(1);
    expect(shown([{ ...step("failed", null), previews: undefined }])).not.toContain("beta-tag");
  });
});

describe("Do it for me", () => {
  const step: PlannedStep = {
    info: { id: "easm-exposure", stage: "Security operations", title: "Connect Defender EASM to Exposure Management", why: "", mode: "guided", reversibility: "partial", learnUrl: "", portalUrl: null, dependsOn: [], estMonthlyUsd: 0 },
    inspection: { status: "needed", changes: [] }, state: "waiting_for_user", selfAttested: true, message: "",
    guide: [{ action: "Enter", control: "Subscription ID", value: "{subscription}", expect: null, url: null }],
  };
  const box = (auto: PortalRun | null) => renderToStaticMarkup(<TurnBox step={step} lab={lab} message="Why it waits" checkedAt={0} checkLocked={false} actions={actions({ auto, account: "admin@contoso.onmicrosoft.com", now: 12_500 })} />);
  const at = (stage: PortalRun["stage"], set: Partial<PortalRun> = {}): PortalRun => ({ stepId: "easm-exposure", stage, waiting: false, since: 500, ...set });
  const marks = (html: string) => [...html.matchAll(/<li class="(done|now|stopped|todo)">/g)].map(found => found[1]).join(" ");

  it("names the account before it starts, with the way by hand beside it", () => {
    const html = box(null);
    expect(html).toContain("admin@contoso.onmicrosoft.com");
    expect(html).toContain("Do it for me");
    expect(html).toContain("Do it by hand");
    expect(html).toContain("Why it waits");
    expect(marks(html)).toBe("");
  });

  it("shows how far it is, and Cancel instead of the start button", () => {
    const html = box(at("change"));
    expect(marks(html)).toBe("done done now todo");
    expect(html).toContain("12 s");
    expect(html).toContain("Cancel");
    expect(html).not.toContain("Do it for me");
    expect(html).not.toContain("Why it waits");
    expect(box(at("sign-in", { waiting: true }))).toContain("Sign in in the window the app opened.");
  });

  it("says where and why it stopped, once, with Try again and the way by hand", () => {
    const html = box(at("change", { end: { ok: false, text: "Defender did not make the change." } }));
    expect(marks(html)).toBe("done done stopped todo");
    expect(html.split("Defender did not make the change.")).toHaveLength(2);
    expect(html).toContain("Try again");
    expect(html).toContain("Do it by hand");
    expect(html).not.toContain("Why it waits");
  });

  it("starts a stage's clock when the stage begins, and starts over for a new run", () => {
    const news = (stage: PortalRun["stage"]) => ({ labId: "abc123", stepId: "easm-exposure", stage, waiting: false });
    const first = portalHeard(null, news("sign-in"), 1000);
    expect(portalHeard(first, news("sign-in"), 5000).since).toBe(1000);
    expect(portalHeard(first, news("tenant"), 5000).since).toBe(5000);
    const ended = at("change", { end: { ok: false, text: "x" } });
    expect(portalHeard(ended, { ...news("change"), opensAt: 7 }, 9000)).toEqual({ ...ended, opensAt: 7 });
    expect(portalHeard({ ...first, end: { ok: false, text: "x" } }, news("sign-in"), 9000)).toEqual(at("sign-in", { since: 9000 }));
  });
});

it("says why Do it for me is off while the lab is in use", () => {
  const step: PlannedStep = { ...left, info: { ...left.info, id: "easm-exposure" }, inspection: { status: "needed", changes: [] }, state: "waiting_for_user", selfAttested: true, leftBehind: false,
    guide: [{ action: "Open the page", control: null, value: null, expect: null, url: null }] };
  const box = (set: Partial<TurnActions>) => renderToStaticMarkup(<TurnBox step={step} lab={lab} message="" checkedAt={0} checkLocked={false} actions={actions(set)} />);
  const reason = (set: Partial<TurnActions>) => (box(set).match(/<span class="turn-waits"[^>]*>(.*?)<\/span>/)?.[1] ?? "").replace(/<[^>]*>/g, "");
  expect(reason({ locked: true, hydrating: true })).toBe("Hydrate is still running. You can choose Do it for me once it has ended.");
  expect(reason({ locked: true, held: true })).toBe("Another operation is still running. You can choose Do it for me once it has ended.");
  expect(reason({ locked: true })).toBe("The app is reading the lab. You can choose Do it for me in a moment.");
  expect(reason({})).toBe("");
  // Its own work: the stages say so.
  expect(reason({ locked: true, held: true, auto: { stepId: "easm-exposure", stage: "tenant", waiting: false, since: 0 } })).not.toContain("still running");
  // Microsoft makes it wait: off until then, with the time, and never called stopped.
  const early = box({ now: 1_000, auto: { stepId: "easm-exposure", stage: "change", waiting: false, since: 0, opensAt: 61_000, end: { ok: false, text: "x" } } });
  expect(early).toContain("The button turns on by itself then.");
  expect(early).toMatch(/<button class="button primary" disabled="">.*?Do it for me<\/button>/);
  expect(early).not.toContain("Stopped");
  const open = renderToStaticMarkup(<TurnBox step={{ ...step, opensAt: 61_000 }} lab={lab} message="" checkedAt={0} checkLocked={false} actions={actions({ now: 61_000 })} />);
  expect(open).toContain("Defender allows the change now.");
  expect(open).not.toMatch(/<button class="button primary" disabled/);
  // The app does check this one, so the steps by hand do not say that nothing can.
  expect(box({})).not.toContain("Microsoft offers no way");
});
