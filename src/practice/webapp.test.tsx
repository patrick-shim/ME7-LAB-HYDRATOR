import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { PlainHosts, WebAppPage, newHosts, runTone, testable, withoutWaf, working } from "./WebAppPage";
import { optionProblems } from "../lab-view";
import type { ExposureHost, ExposureView, LabProfile, PerceptionRun } from "../types";

const run = (status: string): PerceptionRun => ({ id: "s", name: "Run web pen test", status, statusDetail: "", created: "", modified: "", holds: status === "running" });

describe("Web app attack and defense", () => {
  it("reads Perception's session states the way the Defender portal shows them", () => {
    expect(runTone(null)).toBe("none");
    expect(runTone(run("running"))).toBe("run");
    expect(runTone(run("notStarted"))).toBe("run");
    expect(runTone(run("succeeded"))).toBe("ok");
    expect(runTone(run("completed"))).toBe("ok");
    expect(runTone(run("failed"))).toBe("bad");
    expect(runTone({ ...run("succeeded"), noReport: true })).toBe("bad");
  });

  it("offers the app without the WAF next to the protected one, and points out untested finds", () => {
    const host = (name: string, origin: string, extra: object = {}) => ({ host: name, origin, seen: true, owner: "verified", ...extra }) as unknown as ExposureHost;
    const open = host("juice.contoso.com", "juice");
    const waf = host("juice-waf.contoso.com", "juice-waf");
    expect(withoutWaf([waf, open])?.host).toBe("juice.contoso.com");
    expect(withoutWaf([waf])).toBeUndefined();
    expect(withoutWaf([{ ...open, owner: "missing" }])).toBeUndefined();
    expect(withoutWaf([{ ...open, lastRun: run("running") }])).toBeUndefined();
    // A run left behind for a day still says running, but holds nothing.
    expect(withoutWaf([{ ...open, lastRun: { ...run("running"), holds: false } }])?.host).toBe("juice.contoso.com");
    const old = host("old.juice.contoso.com", "found");
    expect(newHosts([open, waf, old, { ...old, host: "b", lastRun: run("succeeded") }]).map(h => h.host)).toEqual(["old.juice.contoso.com"]);
  });

  it("reads by itself only while a run or a discovery goes on", () => {
    const view = (state: string, last?: PerceptionRun) => ({ workspace: true, portalUrl: "", hosts: [{ host: "juice.contoso.com", origin: "juice", lastRun: last }], discovery: { state } }) as unknown as ExposureView;
    expect(working(null)).toBe(false);
    for (const state of ["", "completed", "failed"]) expect(working(view(state, run("succeeded")))).toBe(false);
    expect(working(view("running"))).toBe(true);
    expect(working(view("completed", run("running")))).toBe(true);
  });

  it("tests only a host whose owner check is not missing and that no run holds", () => {
    const host = (extra: object) => ({ host: "juice.contoso.com", origin: "juice", seen: true, owner: "verified", ...extra }) as unknown as ExposureHost;
    expect(testable(host({}))).toBe(true);
    expect(testable(host({ owner: "unchecked" }))).toBe(true);
    expect(testable(host({ owner: "missing" }))).toBe(false);
    expect(testable(host({ lastRun: run("running") }))).toBe(false);
    expect(testable(host({ lastRun: run("succeeded") }))).toBe(true);
  });

  const page = (options: object, signedIn = false) => renderToStaticMarkup(<WebAppPage lab={{ labId: "abc", options } as unknown as LabProfile} signedIn={signedIn} operation={null} locked={!signedIn}
    runOperation={async () => ({ ok: true, value: null })} onConnect={() => {}} onOptions={() => {}} onError={() => {}} />);

  it("asks for a sign-in before reading EASM", () => {
    const html = page({ juiceShop: true, easm: true, juiceWaf: true });
    expect(html).toContain("Sign in on Connect to see what Defender EASM found.");
    expect(html).toContain("Open Connect");
    // Nothing can start before that.
    expect(html).toMatch(/<button class="button primary" disabled=""[^>]*>.*Start the pen test/);
  });

  it("points to Perception playbooks without EASM, and to the option that turns the page on", () => {
    const html = page({ juiceShop: true, juiceWaf: true, juiceDomain: "contoso.com", juiceHost: "juice" }, true);
    expect(html).toContain("juice.contoso.com");
    expect(html).toContain("juice-waf.contoso.com");
    expect(html).toContain("Protect web app on Perception playbooks");
    expect(html).not.toContain("Start the pen test");
    expect(page({ juiceShop: false })).toContain("Juice Shop is off for this lab.");
  });

  it("without a domain, says that Perception needs one instead of naming a host that is not there", () => {
    const html = page({ juiceShop: true }, true);
    expect(html).toContain("Enter your domain for Juice Shop in Lab options");
    expect(html).not.toContain("a host name from above");
  });

  it("says the WAF's host is ready only once Front Door is built", () => {
    const apps = (options: object, rows: object[], outcome = null) => renderToStaticMarkup(<PlainHosts lab={{ labId: "abc", options: { juiceShop: true, juiceDomain: "contoso.com", juiceHost: "juice", ...options } } as unknown as LabProfile} state={{ tone: "ok", text: "Ready" }}
      exposure={{ view: { hosts: rows } as unknown as ExposureView, busy: null, reading: false, outcome, run: async () => {} }} />);
    // Without EASM, an app can be stopped too, also one turned off in Lab options that still runs.
    expect(apps({ dvwa: true }, [])).toContain("dvwa.lab.contoso.com");
    expect(apps({ dvwa: true }, [])).not.toContain("Stop");
    expect(apps({}, [])).not.toContain("dvwa");
    expect(apps({}, [{ host: "dvwa.lab.contoso.com", origin: "dvwa" }])).toContain(">Stop<");
    expect(apps({}, [{ host: "dvwa.lab.contoso.com", origin: "dvwa", stopped: true }])).toContain(">Start<");
    const hosts = (waf?: boolean) => renderToStaticMarkup(<PlainHosts lab={{ labId: "abc", options: { juiceShop: true, juiceWaf: true, juiceDomain: "contoso.com", juiceHost: "juice" } } as unknown as LabProfile} state={{ tone: "ok", text: "Ready" }} waf={waf} />);
    expect(hosts(true).match(/Ready/g)).toHaveLength(2);
    expect(hosts(false).match(/Ready/g)).toHaveLength(1);
    expect(hosts(false)).toContain("Not built yet");
    // Not read is not the same as not built.
    expect(hosts()).not.toContain("Not built yet");
  });

  it("needs Juice Shop with a domain, like the engine", () => {
    const base = { personas: ["a"], budgetUsd: 100, shutdownTime: "1900", timeZone: "UTC", includeVm: false } as never;
    const problems = (extra: object) => optionProblems({ ...(base as object), ...extra } as never);
    expect(problems({ easm: true }).some(p => p.includes("Defender EASM"))).toBe(true);
    expect(problems({ easm: true, juiceShop: true, juiceDomain: "contoso.com", juiceHost: "juice" }).some(p => p.includes("Defender EASM"))).toBe(false);
  });
});
