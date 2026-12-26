import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { Glance, PracticeCards, openSteps } from "../OverviewPage";
import { Sidebar } from "../components/Sidebar";
import { BLOCKED_PREFIX, reachablePages } from "../lab-view";
import { MENU, PRACTICES } from "../menu";
import { vmFacts } from "./DesktopPage";
import { practiceState } from "./states";
import type { DesktopAccess, IdentityView, LabOptions, LabProfile, LabStatus, Playbook, ScenarioView, StepRecord } from "../types";

const lab = (options: Partial<LabOptions> = {}): LabProfile => ({ labId: "20261225-0900", tenant: "contoso.com", tenantName: "Contoso", subscriptionId: "s", options: { includeVm: true, perceptionScenarios: true, juiceShop: true, juiceDomain: "contoso.com", juiceHost: "juice", ...options } } as LabProfile);
const step = (stepId: string, state: StepRecord["state"] = "done", message = ""): StepRecord => ({ stepId, state, message, updatedAt: "" });
const status = (...steps: StepRecord[]): LabStatus => ({ steps, personas: [{ alias: "lab-user1", upn: "", displayName: "", purpose: "", created: true }], resourceGroup: "rg-e7lab-20261225-0900", vmName: "vm-1", agentName: "a", openChanges: 3 } as LabStatus);
const vm = (power: string, state = "Available") => ({ host: "vm-1", power, status: state, assignedUser: null }) as DesktopAccess;
const view = (extra: Partial<ScenarioView> = {}) => ({ resources: [], playbooks: [], identity: null, ...extra }) as unknown as ScenarioView;

describe("whether a practice can be tried now", () => {
  it("says nothing before the lab's record was read", () => {
    for (const item of PRACTICES) expect(practiceState(item.id, lab(), null, null).tone).toBe("none");
  });

  it("follows the VM's power, and does not call a VM ready before Azure was asked", () => {
    const built = status(step("session-host"));
    expect(practiceState("desktop", lab(), built, null).tone).toBe("none");
    expect(practiceState("desktop", lab(), status(), null).text).toBe("Not built yet");
    expect(practiceState("desktop", lab(), built, null, vm("running"))).toEqual({ tone: "ok", text: "Ready" });
    expect(practiceState("desktop", lab(), built, null, vm("deallocated")).text).toBe("The VM is stopped");
    expect(practiceState("desktop", lab(), built, null, vm("running", "NotRegistered")).text).toBe("The desktop is not ready yet");
    expect(practiceState("desktop", lab(), built, null, vm("starting")).text).toBe("The VM is starting");
    expect(practiceState("desktop", lab(), built, null, vm("")).tone).toBe("none");
    expect(practiceState("desktop", lab(), built, null, vm("missing")).text).toBe("Not built yet");
    // Without the VM option the personas are what the page is for.
    expect(practiceState("desktop", lab({ includeVm: false }), built, null).tone).toBe("ok");
  });

  it("does not call a step built that Lab options left out", () => {
    const skipped = (message: string) => practiceState("agent", lab(), status(step("foundry-agent", "done", message)), null).tone;
    expect(skipped("Agent e7lab-1-helpdesk is there.")).toBe("ok");
    expect(skipped("Not chosen in Lab options.")).toBe("turn");
    expect(skipped("Juice Shop is off: skipped by choice.")).toBe("turn");
    expect(skipped("Not chosen in Lab options. What an earlier run built is still in the lab.")).toBe("ok");
  });

  it("names the option that is off, and what a built one waits for", () => {
    expect(practiceState("webapp", lab({ juiceShop: false }), status(step("juice-shop")), null).tone).toBe("off");
    expect(practiceState("webapp", lab(), status(step("juice-shop")), null).text).toBe("Waiting for its host name");
    expect(practiceState("webapp", lab(), status(step("juice-shop"), step("juice-domain")), null).tone).toBe("ok");
    // Without a domain there is no host name to wait for.
    expect(practiceState("webapp", lab({ juiceDomain: "", juiceHost: "" }), status(step("juice-shop"), step("juice-domain", "done", "Not chosen in Lab options: no host name.")), null).text).toBe("Needs your domain");
    expect(practiceState("signals", lab({ perceptionScenarios: false }), null, view()).tone).toBe("off");
    expect(practiceState("signals", lab(), null, view()).text).toBe("Not built yet");
    expect(practiceState("signals", lab(), null, view({ resources: [{ kind: "vault", name: "kv", address: "" }], setUpUnfinished: true })).text).toBe("The set-up did not finish");
    const domain = (extra: Partial<IdentityView>) => view({ identity: { built: true, domainReady: true, watched: false, ...extra } as IdentityView });
    expect(practiceState("identity", lab(), null, view()).tone).toBe("off");
    expect(practiceState("identity", lab(), null, domain({ built: false, domainReady: false })).text).toBe("Not built yet");
    expect(practiceState("identity", lab(), null, domain({ domainReady: false })).text).toBe("Waiting for the domain");
    expect(practiceState("identity", lab(), null, domain({})).text).toBe("Waiting for the sensor");
    expect(practiceState("identity", lab(), null, domain({ watched: true })).tone).toBe("ok");
    const playbooks = [{ state: "ready" }, { state: "waiting" }] as Playbook[];
    expect(practiceState("playbooks", lab(), null, view({ playbooks }))).toEqual({ tone: "ok", text: "1 of 2 ready" });
  });
});

describe("the lab VM's buttons", () => {
  it("offers Stop while its compute costs money, also after a shutdown from inside Windows", () => {
    expect(vmFacts(vm("running"), false)).toMatchObject({ available: true, canStart: false, canStop: true });
    expect(vmFacts(vm("stopped"), false)).toMatchObject({ halted: true, canStart: true, canStop: true });
    expect(vmFacts(vm("deallocated"), false)).toMatchObject({ stopped: true, canStart: true, canStop: false });
    expect(vmFacts(vm("missing"), false)).toMatchObject({ canStart: false, canStop: false });
    expect(vmFacts(vm("deleting"), true)).toMatchObject({ leftOver: false, canStart: false, canStop: false });
    expect(vmFacts(vm("running"), true).leftOver).toBe(true);
  });
});

describe("Overview", () => {
  const glance = (value: LabStatus, running = false) => renderToStaticMarkup(<Glance lab={lab()} status={value} vmPower="deallocated" stepCount={59} running={running} onGo={() => {}} />);

  it("sums the lab up and names the one thing to do next", () => {
    const fresh = glance(status());
    expect(fresh).toContain("The lab is not built yet.");
    expect(fresh).toContain("0 of 59");
    const waits = status(step("a"), step("b", "waiting_for_user"), step("c", "failed"), step("d", "pending", `${BLOCKED_PREFIX}No room in the region.`), step("e", "pending"));
    expect(openSteps(waits)).toBe(3);
    expect(glance(waits)).toContain("Steps of the last run that wait for you or did not finish: 3.");
    // A run going on says so itself, on every page.
    expect(glance(waits, true)).not.toContain("Open Hydrate");
    const done = glance(status(step("a"), step("b")));
    expect(done).toContain("2 of 59");
    expect(done).toContain("Nothing");
    expect(done).toContain("Stopped, no compute charges");
    expect(done).toContain("rg-e7lab-20261225-0900");
  });

  it("has one card for each practice page", () => {
    const html = renderToStaticMarkup(<PracticeCards state={() => ({ tone: "off", text: "Off in Lab options" })} onGo={() => {}} />);
    for (const item of PRACTICES) expect(html).toContain(`<strong>${item.name}</strong>`);
    expect(html.match(/Off in Lab options/g)).toHaveLength(PRACTICES.length);
  });
});

describe("the left menu", () => {
  const menu = (labs: LabProfile[], open: LabProfile | null, signedIn = true) => renderToStaticMarkup(<Sidebar labs={labs} lab={open} page="overview" reachable={reachablePages(open, signedIn)} building={false}
    attention={{ readiness: true }} version="1.0.61" onLab={() => {}} onGo={() => {}} />);

  it("groups every page, marks the open one and the one that needs you", () => {
    const html = menu([lab()], lab());
    for (const group of MENU) if (group.name) expect(html).toContain(`>${group.name}</div>`);
    for (const item of MENU.flatMap(group => group.items)) expect(html).toContain(`>${item.name}</strong>`);
    expect(html).toContain('aria-current="page"');
    expect(html).toContain('aria-label="Readiness Needs attention"');
    expect(html).not.toContain("disabled");
  });

  it("picks among the labs, tells two of one tenant apart, and leads to their page", () => {
    const second = { ...lab(), labId: "20261224-1313" };
    const html = menu([lab(), second], second);
    expect(html).toContain("Contoso (20261225-0900)");
    expect(html).toContain("Contoso (20261224-1313)");
    expect(html).toContain("Add or manage labs…");
    expect(menu([], null)).toContain("Add your lab…");
  });

  it("before a sign-in, opens Connect and says what the other pages need", () => {
    const html = menu([lab()], lab(), false);
    expect(html).toContain('<p class="nav-need">Sign in and choose a subscription first.</p>');
    expect(menu([], null)).toContain('<p class="nav-need">Add your lab tenant first.</p>');
    expect(menu([lab()], lab())).not.toContain("nav-need");
    expect(menu([lab()], { ...lab(), options: null } as LabProfile)).toContain("Save lab options first.</p>");
    // Every closed page names the same next thing, also where the line is hidden.
    expect(html).toContain("Lab options: Sign in and choose a subscription first.");
    expect(html).toContain("Hydrate: Sign in and choose a subscription first.");
    expect(html.match(/disabled=""/g)).toHaveLength(MENU.flatMap(group => group.items).length - 3);
  });
});
