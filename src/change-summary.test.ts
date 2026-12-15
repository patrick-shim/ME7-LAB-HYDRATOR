import { describe, expect, it } from "vitest";
import { changeFollowUp, changeHeadline, effectOf, optionFacts, scopeOf, summarizeChanges } from "./change-summary";
import type { Inspection, LabOptions, PlannedStep, StepEffect } from "./types";

function step(id: string, stage: string, inspection: Inspection, extra: Partial<PlannedStep> = {}, usd = 0): PlannedStep {
  return { info: { id, stage, title: `Title of ${id}`, why: "", mode: "auto", reversibility: "reversible", learnUrl: "", portalUrl: null, dependsOn: [], estMonthlyUsd: usd },
    inspection, state: "pending", selfAttested: false, guide: [], message: "", ...extra };
}
const needed = (...changes: string[]): Inspection => ({ status: "needed", changes });
const done = (evidence: string): Inspection => ({ status: "done", evidence });
const at = (scope: "tenant" | "azure", effect: StepEffect, tenantWide = false) => ({ scope, effect, tenantWide });

const plan: PlannedStep[] = [
  step("lab-group", "Identity", needed("Create group LAB-E7-abc123"), at("tenant", "create")),
  step("tap-policy", "Identity", needed("Runs after 'Create the lab security group'"), at("tenant", "tenant_wide", true)),
  step("mdm-scope", "Identity", done("Automatic enrollment already covers all users."), at("tenant", "reused", true)),
  step("perception", "Security operations", needed(), { ...at("tenant", "you", true), info: { ...step("x", "", needed()).info, id: "perception", mode: "guided", title: "Set up Microsoft Perception" } }),
  step("licenses", "Identity", done("Licensing skipped by choice."), at("tenant", "skipped")),
  step("resource-group", "Azure", done("rg-e7lab-abc123 exists."), { ...at("azure", "built"), state: "done" }),
  step("session-host", "Endpoint", needed("Build vm-e7lab-abc123"), at("azure", "create"), 60),
  step("foundry-account", "Microsoft Foundry", { status: "blocked", reason: "The region has no Foundry quota." }, at("azure", "blocked")),
  step("foundry-project", "Microsoft Foundry", { status: "blocked", reason: "Waits for 'Create the Foundry resource'." }, at("azure", "waits")),
];

describe("change summary", () => {
  const summary = summarizeChanges(plan, {}, ["session-host"]);

  it("splits the tenant from the subscription and counts what happens in each", () => {
    expect(summary.tenant.counts).toMatchObject({ create: 1, tenant_wide: 1, you: 1, reused: 1, skipped: 1 });
    expect(summary.azure.counts).toMatchObject({ create: 1, built: 1, blocked: 1, waits: 1 });
    expect([summary.adds, summary.tenantWide, summary.yours, summary.blocked, summary.waits]).toEqual([2, 1, 1, 1, 1]);
    expect(summary.changing).toBe(true);
  });

  it("says how many are in place before and after, leaving out what Lab options turned off", () => {
    expect([summary.tenant.total, summary.tenant.now, summary.tenant.after]).toEqual([4, 1, 4]);
    expect([summary.azure.total, summary.azure.now, summary.azure.after]).toEqual([4, 1, 2]);
  });

  it("lists changes first, in the order an admin checks them, with the detail that says how", () => {
    expect(summary.tenant.changes.map(line => line.effect)).toEqual(["create", "tenant_wide", "you"]);
    expect(summary.tenant.changes[0].detail).toBe("Create group LAB-E7-abc123");
    expect(summary.tenant.changes[1].detail).toBe("");
    expect(summary.tenant.changes[2].detail).toContain("Microsoft portal");
    expect(summary.tenant.unchanged.map(line => [line.effect, line.detail])).toEqual([["reused", "Automatic enrollment already covers all users."], ["skipped", "Off in Lab options."]]);
    expect(summary.azure.changes.map(line => line.effect)).toEqual(["create", "blocked", "waits"]);
    expect(summary.azure.changes[1].detail).toBe("The region has no Foundry quota.");
  });

  it("carries the monthly charges a run starts", () => {
    expect(summary.azure.usd).toBe(60);
    expect(summary.azure.changes[0].usd).toBe(60);
    expect(summary.tenant.usd).toBe(0);
  });

  it("follows what a run reported since the plan was read", () => {
    expect(effectOf(plan[0], { "lab-group": "done" })).toBe("built");
    expect(effectOf(plan[0], { "lab-group": "waiting_for_user" })).toBe("you");
    expect(effectOf(plan[4], { licenses: "done" })).toBe("skipped");
    const finished = summarizeChanges(plan.filter(item => item.effect !== "blocked" && item.effect !== "waits"), { "lab-group": "done", "tap-policy": "done", perception: "done", "session-host": "done" });
    expect(finished.changing).toBe(false);
  });

  it("works on plans from before 1.0.19, which carry no scope or effect", () => {
    const old = step("log-analytics", "Azure", needed("Create law-e7lab-abc123"), {}, 10);
    expect(scopeOf(old)).toBe("azure");
    expect(scopeOf(step("mcp-agent365", "AI agents", needed()))).toBe("tenant");
    expect(scopeOf(step("mcp-gateway", "AI agents", needed()))).toBe("azure");
    expect(effectOf(old)).toBe("create");
    expect(effectOf(step("lab-group", "Identity", done("x"), { state: "done" }))).toBe("built");
    expect(effectOf(step("perception", "Security", needed(), { info: { ...old.info, mode: "guided" } }))).toBe("you");
  });

  it("reads as a plain change plan", () => {
    expect(changeHeadline(summary)).toBe("2 to add for the lab, 1 tenant setting to change, no existing items deleted.");
    expect(changeFollowUp(summary)).toBe("1 step needs you in a Microsoft portal; the app shows each click. 1 step cannot start yet, and 1 more waits for it: the reason is in the list.");
    expect(changeHeadline({ ...summary, adds: 0, tenantWide: 0 })).toBe("0 to add for the lab, no existing items deleted.");
  });
});

describe("lab option facts", () => {
  const options: LabOptions = { region: "eastus2", vmSize: "Standard_D4s_v5", licenseSkuId: "sku", personas: ["lab-user1", "lab-user2"], shutdownTime: "1900", timeZone: "Korea Standard Time", budgetUsd: 150, includeVm: true, singleSession: true, vmAgents: true, mcpGateway: false };

  it("states each choice in a few words", () => {
    expect(optionFacts(options).map(fact => fact.text)).toEqual([
      "2 personas", "A license for each persona", "Single-session Windows 11 VM, D4s_v5 in eastus2", "Shuts down daily at 19:00",
      "Claude Desktop and OpenClaw on the VM", "Budget alert at US$150 a month",
    ]);
    expect(optionFacts({ ...options, includeVm: false, licenseSkuId: "", mcpGateway: true }).map(fact => fact.text)).toEqual([
      "2 personas", "No licenses assigned", "No VM", "Weather MCP server behind Azure AI Gateway", "Budget alert at US$150 a month",
    ]);
    expect(optionFacts(null)).toEqual([]);
  });
});
