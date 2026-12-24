import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ExposurePanel, newHosts, runTone, withoutWaf } from "./components/ExposurePanel";
import { optionProblems } from "./lab-view";
import type { ExposureHost, LabProfile, PerceptionRun } from "./types";

const run = (status: string): PerceptionRun => ({ id: "s", name: "Run web pen test", status, statusDetail: "", created: "", modified: "" });

describe("External attack surface", () => {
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
    const old = host("old.juice.contoso.com", "found");
    expect(newHosts([open, waf, old, { ...old, host: "b", lastRun: run("succeeded") }]).map(h => h.host)).toEqual(["old.juice.contoso.com"]);
  });

  it("asks for a sign-in before reading EASM", () => {
    const lab = { labId: "abc", options: { easm: true } } as unknown as LabProfile;
    const html = renderToStaticMarkup(<ExposurePanel lab={lab} signedIn={false} locked={false} onSignIn={() => {}} onError={() => {}} />);
    expect(html).toContain("External attack surface");
    expect(html).toContain("Open Connect");
  });

  it("needs Juice Shop with a domain, like the engine", () => {
    const base = { personas: ["a"], budgetUsd: 100, shutdownTime: "1900", timeZone: "UTC", includeVm: false } as never;
    const problems = (extra: object) => optionProblems({ ...(base as object), ...extra } as never);
    expect(problems({ easm: true }).some(p => p.includes("Defender EASM"))).toBe(true);
    expect(problems({ easm: true, juiceShop: true, juiceDomain: "contoso.com", juiceHost: "juice" }).some(p => p.includes("Defender EASM"))).toBe(false);
  });
});
