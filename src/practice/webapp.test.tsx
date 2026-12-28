import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { OtherTool, PlainHosts, WebAppPage, free, newHosts, runTone, unproven } from "./WebAppPage";
import { waitsForDns, working } from "./exposure";
import { EasmSeeds, Path, Sources, seedCount } from "./EasmSeeds";
import { OpeningProblems, OpensChip, notHere } from "./Opening";
import { OwnerSteps, stepsDone } from "./OwnerSteps";
import { labDomainProblems, optionProblems, toolAddressProblem } from "../lab-options";
import type { ExposureHost, ExposureView, LabOptions, LabProfile, PerceptionRun } from "../types";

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

  const host = (extra: object = {}) => ({ host: "juice.contoso.com", origin: "juice", seen: true, owner: "verified", ...extra }) as unknown as ExposureHost;

  it("points out untested finds", () => {
    const old = host({ host: "old.juice.contoso.com", origin: "found" });
    expect(newHosts([host(), old, { ...old, host: "b", lastRun: run("succeeded") }]).map(h => h.host)).toEqual(["old.juice.contoso.com"]);
  });

  it("reads by itself only while a run or a discovery goes on", () => {
    const view = (state: string, last?: PerceptionRun) => ({ workspace: true, portalUrl: "", hosts: [{ host: "juice.contoso.com", origin: "juice", lastRun: last }], discovery: { state } }) as unknown as ExposureView;
    expect(working(null)).toBe(false);
    for (const state of ["", "completed", "failed"]) expect(working(view(state, run("succeeded")))).toBe(false);
    expect(working(view("running"))).toBe(true);
    expect(working(view("completed", run("running")))).toBe(true);
  });

  it("tests only a host that no run holds and that is not stopped", () => {
    expect(free(host())).toBe(true);
    expect(free(host({ stopped: true }))).toBe(false);
    expect(free(host({ lastRun: run("running") }))).toBe(false);
    // A run left behind for a day still says running, but holds nothing.
    expect(free(host({ lastRun: { ...run("running"), holds: false } }))).toBe(true);
  });

  it("shows the way to Verified until Perception has tested the host or you say it is", () => {
    expect(unproven(host(), [], true)).toBe(true);
    expect(unproven(host({ owner: "missing" }), [], true)).toBe(true);
    expect(unproven(host({ owner: "missing" }), ["juice.contoso.com"], true)).toBe(false);
    expect(unproven(host({ lastRun: run("succeeded") }), [], true)).toBe(false);
    // Perception's runs could not be read: only a record that is not there says so.
    expect(unproven(host(), [], false)).toBe(false);
    expect(unproven(host({ owner: "missing" }), [], false)).toBe(true);
  });

  it("does not take a run whose agent never began for one that goes on, or as proof", () => {
    const dead = { ...run("running"), noWork: true };
    expect(runTone(dead)).toBe("bad");
    expect(unproven(host({ lastRun: dead }), [], true)).toBe(true);
    // Perception still holds the host with it.
    expect(free(host({ lastRun: dead }))).toBe(false);
  });

  it("ticks each step once it is done, and looks for a record on its way", () => {
    expect(stepsDone(host({ owner: "missing" }), "", false)).toBe(0);
    expect(stepsDone(host({ owner: "missing" }), "t", false)).toBe(1);
    expect(stepsDone(host({ owner: "present" }), "", false)).toBe(2);
    // Public DNS could not be asked: nothing is ticked without a token.
    expect(stepsDone(host({ owner: "unchecked" }), "", false)).toBe(0);
    expect(stepsDone(host({ owner: "missing" }), "", true)).toBe(3);
    const view = (value: string, owner = "missing") => ({ hosts: [host({ owner, record: { value } })] }) as unknown as ExposureView;
    expect([waitsForDns(view("t")), waitsForDns(view("")), waitsForDns(view("t", "verified")), waitsForDns(null)]).toEqual([true, false, false, false]);
  });

  const text = (node: Parameters<typeof renderToStaticMarkup>[0]) => renderToStaticMarkup(node).replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");

  it("says why a host does not open here, once for each name to forward", () => {
    const opens = (state: string, forward = "") => ({ state, forward, why: "" });
    const rows = [host({ opens: opens("here") }), host({ host: "dvwa.lab.contoso.com", origin: "dvwa", opens: opens("notHere", "lab.contoso.com") }), host({ host: "webgoat.lab.contoso.com", origin: "webgoat", opens: opens("notHere", "lab.contoso.com") })];
    expect(notHere(rows)).toEqual([{ forward: "lab.contoso.com", hosts: ["dvwa.lab.contoso.com", "webgoat.lab.contoso.com"] }]);
    const said = text(<OpeningProblems hosts={rows} />);
    expect(said).toContain("server=/lab.contoso.com/1.1.1.1");
    expect(said.match(/not on this computer/g)).toHaveLength(1);
    expect(text(<OpeningProblems hosts={[rows[0], host()]} />).trim()).toBe("");
    expect(text(<OpeningProblems hosts={[host({ opens: opens("wrong") })]} />)).toContain("does not show its page");
    const chip = (row: ExposureHost) => text(<OpensChip row={row} onError={() => {}} />);
    expect([chip(rows[0]), chip(rows[1]), chip(host())].map(s => s.trim())).toEqual(["Open the site", "Not on this computer", ""]);
  });

  it("marks where each host comes from, and how it got there", () => {
    expect(text(<Sources row={host()} />).trim()).toBe("Hydrate EASM");
    expect(text(<Sources row={host({ seen: false })} />).trim()).toBe("Hydrate Not in EASM yet");
    // EASM alone found it: the app did not make it.
    expect(text(<Sources row={host({ origin: "found" })} />).trim()).toBe("EASM");
    expect(text(<Path row={host({ seed: "juice.contoso.com" })} />)).toContain("this very name as a seed");
    const dvwa = text(<Path row={host({ host: "dvwa.lab.contoso.com", origin: "dvwa", seed: "lab.contoso.com" })} />);
    expect(dvwa).toContain("Hydrate made it as the address of DVWA");
    expect(dvwa).toMatch(/gave EASM only\s+lab\.contoso\.com\s+as a seed/);
    expect(dvwa).toContain("found this name under it by itself");
    expect(text(<Path row={host({ seen: false, seed: "" })} />)).toContain("not been given a name");
  });

  it("shows the seeds EASM has, those the next Hydrate gives, and what no lab can have", () => {
    const discovery = { state: "completed", submitted: "", completed: "", hosts: [], outside: [], networks: ["8075"], organizations: ["Microsoft Corporation"],
      seeds: [{ kind: "host", name: "juice.contoso.com" }, { kind: "ipBlock", name: "20.1.2.3/32" }, { kind: "attribute", name: "WhoisOrganization:Contoso Lab" }] };
    expect(seedCount(discovery)).toEqual({ value: 3, note: "names 1, IP block 1, organization 1" });
    const shown = text(<EasmSeeds options={{ juiceDomain: "contoso.com", perceptionScenarios: true, labDomain: "contoso-lab.net", labDomainEmail: "a@contoso-lab.net", labDomainOrg: "Contoso Lab" } as LabOptions} discovery={discovery} onOptions={() => {}} />);
    for (const part of ["20.1.2.3/32", "contoso-lab.net is given whole", "The next Hydrate gives it", "A lab cannot have one", "AS8075", "Microsoft Corporation"]) expect(shown).toContain(part);
    expect(shown).not.toContain("WhoisOrganization");
    expect(text(<EasmSeeds options={{ juiceDomain: "contoso.com" } as LabOptions} discovery={{ ...discovery, seeds: [] }} onOptions={() => {}} />)).toContain("contoso.com is not given whole");
  });

  it("checks the lab's own domain by the engine's rules", () => {
    const problems = (labDomain: string, labDomainEmail = "", labDomainOrg = "") => labDomainProblems({ labDomain, labDomainEmail, labDomainOrg } as LabOptions).length;
    expect([problems(""), problems("contoso-lab.net"), problems("contoso-lab.net", "admin@contoso-lab.net", "Contoso Lab Ltd.")]).toEqual([0, 0, 0]);
    expect([problems("contoso"), problems("https://contoso-lab.net"), problems("10.0.0.1"), problems("", "a@contoso-lab.net"), problems("contoso-lab.net", "admin"), problems("contoso-lab.net", "", "REDACTED FOR PRIVACY")]).toEqual([1, 1, 1, 1, 1, 1]);
  });

  const page = (options: object, signedIn = false) => renderToStaticMarkup(<WebAppPage lab={{ labId: "abc", options } as unknown as LabProfile} signedIn={signedIn} operation={null} locked={!signedIn}
    runOperation={async () => ({ ok: true, value: null })} onLab={() => {}} onConnect={() => {}} onOptions={() => {}} onHydrate={() => {}} onError={() => {}} />);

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
    expect(html).toContain("Enter your domain on the Hydrate page.");
    expect(html).not.toContain("a host name from above");
  });

  it("says the WAF's host is ready only once Front Door is built", () => {
    const apps = (options: object, rows: object[], outcome = null) => renderToStaticMarkup(<PlainHosts lab={{ labId: "abc", options: { juiceShop: true, juiceDomain: "contoso.com", juiceHost: "juice", ...options } } as unknown as LabProfile} state={{ tone: "ok", text: "Ready" }}
      exposure={{ view: { hosts: rows } as unknown as ExposureView, busy: null, reading: false, outcome, run: async () => {}, own: async () => {} }} />);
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

  it("takes Perception's code and another tool's address without Lab options", () => {
    const app = (code: string) => renderToStaticMarkup(<PlainHosts lab={{ labId: "abc", options: { juiceShop: true, dvwa: true, dvwaToken: code, juiceDomain: "contoso.com", juiceHost: "juice" } } as unknown as LabProfile} state={{ tone: "ok", text: "Ready" }}
      exposure={{ view: { hosts: [{ host: "dvwa.lab.contoso.com", origin: "dvwa" }] } as unknown as ExposureView, busy: null, reading: false, outcome: null, run: async () => {}, own: async () => {} }} />);
    expect(app("")).toContain("Enter the code");
    expect(app("code-1")).not.toContain("No Perception code");
    const tool = (address: string) => renderToStaticMarkup(<OtherTool address={address} exposure={{ busy: null, reading: false, outcome: null, letToolIn: async () => {} }} />);
    expect(tool("")).toContain("Not allowed");
    expect(tool("20.1.2.3")).toContain("20.1.2.3 allowed");
    expect(tool("20.1.2.3")).toContain("Allow nobody");
    expect([toolAddressProblem(""), toolAddressProblem("20.1.2.3")]).toEqual([null, null]);
    expect(toolAddressProblem("10.0.0.4")).toContain("public IPv4");
  });

  it("asks for the token of the lab's own hosts, and shows a record to add only where the app cannot write it", () => {
    const steps = (origin: string) => renderToStaticMarkup(<OwnerSteps row={{ host: "a.contoso.com", origin, owner: "missing", record: { kind: "TXT", name: "_msft-verify.a", fqdn: "_msft-verify.a.contoso.com", value: "", required: true, status: "waiting", seen: [], note: "" } } as unknown as ExposureHost}
      held={false} saving={false} reading={false} verified={false} onSave={() => {}} onRead={() => {}} onVerified={() => {}} onStart={() => {}} onError={() => {}} />);
    expect(steps("dvwa")).toContain("Save and write the record");
    expect(steps("dvwa")).not.toContain("_msft-verify.a");
    expect(steps("juice")).toContain("Save token");
    expect(steps("juice")).toContain("_msft-verify.a.contoso.com");
    expect(steps("found")).not.toContain("<input");
    expect(steps("found")).toContain("_msft-verify.a.contoso.com");
  });

  it("needs Juice Shop, like the engine; its domain can come later", () => {
    const base = { personas: ["a"], budgetUsd: 100, shutdownTime: "1900", timeZone: "UTC", includeVm: false } as never;
    const problems = (extra: object) => optionProblems({ ...(base as object), ...extra } as never);
    expect(problems({ easm: true }).some(p => p.includes("Defender EASM"))).toBe(true);
    expect(problems({ easm: true, juiceShop: true }).some(p => p.includes("Defender EASM"))).toBe(false);
  });
});
