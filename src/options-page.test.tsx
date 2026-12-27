import { describe, expect, it } from "vitest";
import { rendered } from "./test-render";
import { OptionsPage } from "./OptionsPage";
import { monthlyEstimate, optionProblems, withVm } from "./lab-options";
import type { LabOptions, LabProfile } from "./types";

const options = {
  region: "eastus2", vmSize: "Standard_D4s_v5", licenseSkuId: "", personas: ["lab-user1"], shutdownTime: "1900", timeZone: "UTC", budgetUsd: 500,
  includeVm: true, singleSession: true, mcpGateway: true, vmAgents: true, juiceShop: true, juiceDomain: "contoso.com", juiceHost: "juice", juiceWaf: true, easm: true, perceptionScenarios: true, identity: true,
} as LabOptions;
const page = (over: Partial<LabOptions>) => rendered(<OptionsPage lab={{ labId: "abc123", options: { ...options, ...over } } as LabProfile} onSaved={() => {}} onError={() => {}} />);

describe("Lab options", () => {
  it("says when the budget alert would fire in a normal month", () => {
    const cost = monthlyEstimate(options);
    expect(page({ budgetUsd: cost - 1 })).toContain(`Set it above US$${cost}.`);
    expect(page({ budgetUsd: cost })).not.toContain("The budget is below");
    // The budget a new lab starts with (initial_options in commands/options.rs) covers every option.
    expect(page({ budgetUsd: 500 })).not.toContain("The budget is below");
  });

  it("asks for no domain, name, code or address, and says when each is asked", () => {
    const html = page({ juiceDomain: "", juiceHost: "", dvwa: false });
    expect(html.match(/Asked during Hydrate:/g)).toHaveLength(4);
    expect(html).toContain("You do not need it ready now.");
    for (const gone of ["placeholder=\"contoso.com\"", "Perception token", "Pen test tool&#x27;s address", "Name for their host names"]) expect(html).not.toContain(gone);
    expect(html).toMatch(/<button class="button primary" type="submit">/);
    // DVWA can be chosen before there is a domain.
    expect(html).toMatch(/<input type="checkbox"\/>Run DVWA/);
    expect(page({}).replace(/<[^>]+>/g, "")).toContain("The lab uses contoso.com;");
  });

  it("never blocks Save on a shutdown time that cannot be changed while the VM is off", () => {
    expect(optionProblems({ ...options, shutdownTime: "" })).toEqual(["Choose a time for the daily shutdown."]);
    expect(optionProblems(withVm({ ...options, shutdownTime: "" }, false))).toEqual([]);
    // A time that was chosen is kept, off and on again.
    expect(withVm(withVm({ ...options, shutdownTime: "2130" }, false), true).shutdownTime).toBe("2130");
  });

  it("has new threat articles off until chosen, and says that each run is billed", () => {
    const box = /<input type="checkbox"( checked="")?\/>Start Perception&#x27;s Protect against a threat by itself/;
    expect(page({}).match(box)?.[1]).toBeUndefined();
    expect(page({ threatArticles: true }).match(box)?.[1]).toBe(' checked=""');
    expect(page({ threatArticles: true })).toContain("Perception bills each run it starts, up to one a day.");
  });

  it("takes no save while this window runs something, and says why", () => {
    const html = rendered(<OptionsPage lab={{ labId: "abc123", options } as LabProfile} running={{ kind: "hydrate", label: "Hydrating lab abc123" }} onSaved={() => {}} onError={() => {}} />);
    expect(html).toContain("Hydrating lab abc123 is running. You can save when it ends; what you changed here stays on this page.");
    expect(html).toMatch(/<button class="button primary" type="submit" disabled="">/);
    expect(page({})).toMatch(/<button class="button primary" type="submit">/);
    // An update restarts the app: nothing changed here would stay.
    const updating = rendered(<OptionsPage lab={{ labId: "abc123", options } as LabProfile} running={{ kind: "update", label: "Updating the app to 1.0.61" }} onSaved={() => {}} onError={() => {}} />);
    expect(updating).toContain("Updating the app to 1.0.61 is running, and the app restarts when it ends. Change the options after that.");
  });
});
