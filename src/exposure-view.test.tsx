import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ExposurePanel, runTone } from "./components/ExposurePanel";
import { optionProblems } from "./lab-view";
import type { LabProfile, PerceptionRun } from "./types";

const run = (status: string): PerceptionRun => ({ id: "s", name: "Run web pen test", status, statusDetail: "", created: "", modified: "" });

describe("External attack surface", () => {
  it("reads Perception's session states the way the Defender portal shows them", () => {
    expect(runTone(null)).toBe("none");
    expect(runTone(run("running"))).toBe("run");
    expect(runTone(run("notStarted"))).toBe("run");
    expect(runTone(run("succeeded"))).toBe("ok");
    expect(runTone(run("completed"))).toBe("ok");
    expect(runTone(run("failed"))).toBe("bad");
    expect(runTone({ ...run("succeeded"), endedAtOnce: true })).toBe("bad");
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
