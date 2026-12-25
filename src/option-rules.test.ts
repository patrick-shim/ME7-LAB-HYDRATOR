import { describe, expect, it } from "vitest";
import { optionProblems } from "./lab-options";
import rules from "./option-rules.json";
import type { LabOptions } from "./types";

const start: LabOptions = {
  region: "eastus2", vmSize: "Standard_D4s_v5", licenseSkuId: "", personas: ["megan"], shutdownTime: "1900", timeZone: "UTC", budgetUsd: 500,
  includeVm: true, singleSession: true, juiceShop: true,
};

/** The engine checks the same list (commands/tests.rs), so Lab options and the CLI accept the same choices. */
describe("Lab options are checked by the engine's rules", () => {
  it.each(rules)("$case", ({ change, ok }) => {
    const problems = optionProblems({ ...start, ...change } as LabOptions);
    expect(problems.length === 0, problems.join(" ")).toBe(ok);
  });
});
