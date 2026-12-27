import { describe, expect, it } from "vitest";
import { optionProblems } from "./lab-options";
import rules from "./option-rules.json";
import type { LabOptions } from "./types";

const start: LabOptions = {
  region: "eastus2", vmSize: "Standard_D4s_v5", licenseSkuId: "", personas: ["megan"], shutdownTime: "1900", timeZone: "UTC", budgetUsd: 500,
  includeVm: true, singleSession: true, juiceShop: true,
};

interface Rule { case: string; change: object; ok: boolean; saved?: boolean }

/** The engine checks the same list (commands/tests.rs), so Lab options and the CLI accept the same choices. */
describe("Lab options are checked by the engine's rules", () => {
  it.each(rules as Rule[])("$case", ({ change, ok, saved = ok }) => {
    const options = { ...start, ...change } as LabOptions;
    const problems = optionProblems(options);
    expect(problems.length === 0, problems.join(" ")).toBe(ok);
    // Lab options has no field for a name: the app gives a free one when it saves.
    expect(optionProblems(options, false).length === 0, "in Lab options").toBe(saved);
  });
});
