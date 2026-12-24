import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { OptionsPage } from "./OptionsPage";
import { monthlyEstimate, optionProblems, withVm } from "./lab-view";
import type { LabOptions, LabProfile } from "./types";

const options = {
  region: "eastus2", vmSize: "Standard_D4s_v5", licenseSkuId: "", personas: ["lab-user1"], shutdownTime: "1900", timeZone: "UTC", budgetUsd: 500,
  includeVm: true, singleSession: true, mcpGateway: true, vmAgents: true, juiceShop: true, juiceDomain: "contoso.com", juiceHost: "juice", juiceWaf: true, easm: true, perceptionScenarios: true, identity: true,
} as LabOptions;
const page = (over: Partial<LabOptions>) => renderToStaticMarkup(<OptionsPage lab={{ labId: "abc123", options: { ...options, ...over } } as LabProfile} onSaved={() => {}} onError={() => {}} />);

describe("Lab options", () => {
  it("says when the budget alert would fire in a normal month", () => {
    const cost = monthlyEstimate(options);
    expect(page({ budgetUsd: cost - 1 })).toContain(`Set it above US$${cost}.`);
    expect(page({ budgetUsd: cost })).not.toContain("The budget is below");
    // The budget a new lab starts with (initial_options in commands/options.rs) covers every option.
    expect(page({ budgetUsd: 500 })).not.toContain("The budget is below");
  });

  it("never blocks Save on a shutdown time that cannot be changed while the VM is off", () => {
    expect(optionProblems({ ...options, shutdownTime: "" })).toEqual(["Choose a time for the daily shutdown."]);
    expect(optionProblems(withVm({ ...options, shutdownTime: "" }, false))).toEqual([]);
    // A time that was chosen is kept, off and on again.
    expect(withVm(withVm({ ...options, shutdownTime: "2130" }, false), true).shutdownTime).toBe("2130");
  });
});
