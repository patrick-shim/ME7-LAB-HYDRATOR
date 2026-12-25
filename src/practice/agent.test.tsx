import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { CostView } from "../components/PerceptionCost";
import { AgentPractice, TurnView, agentState, suggestions, type AgentChat } from "./AgentPage";
import type { LabProfile, PerceptionCost, StepRecord } from "../types";

const lab = (options: Partial<NonNullable<LabProfile["options"]>> = {}): LabProfile => ({
  labId: "abc123", tenant: "contoso.onmicrosoft.com",
  options: { region: "eastus2", vmSize: "Standard_D4s_v5", licenseSkuId: "", personas: [], shutdownTime: "1900", timeZone: "UTC", budgetUsd: 300, includeVm: true, ...options },
} as LabProfile);
const step = (stepId: string, state: StepRecord["state"] = "done"): StepRecord => ({ stepId, state, message: "", updatedAt: "" });

const chat: AgentChat = { turns: [], conversation: null, busy: false, send: async () => {}, restart: () => {} };

describe("Agent chat", () => {
  it("offers the weather question only once the agent has the weather tool", () => {
    expect(suggestions(true)[0]).toContain("weather");
    expect(suggestions(false).join(" ")).not.toContain("weather");
    expect(agentState(lab({ mcpGateway: true }), [step("foundry-agent"), step("mcp-agent-tool")]).weather).toBe(true);
    expect(agentState(lab({ mcpGateway: false }), [step("foundry-agent"), step("mcp-agent-tool")]).weather).toBe(false);
  });

  it("says the agent is not built yet, and where it is published once it is", () => {
    const before = renderToStaticMarkup(<AgentPractice chat={chat} onOptions={() => {}} onError={() => {}} lab={lab()} signedIn steps={[]} />);
    expect(before).toContain("not built yet");
    const mine = renderToStaticMarkup(<AgentPractice chat={chat} onOptions={() => {}} onError={() => {}} lab={lab()} signedIn steps={[step("foundry-agent"), step("agent-publish")]} />);
    expect(mine).toContain("only for you");
    expect(mine).toContain("E7 Lab helpdesk abc123");
    expect(mine).toContain("Open Microsoft 365 Copilot");
    const shared = renderToStaticMarkup(<AgentPractice chat={chat} onOptions={() => {}} onError={() => {}} lab={lab({ agentOrgShare: true })} signedIn steps={[step("foundry-agent"), step("agent-publish")]} />);
    expect(shared).toContain("Agents &gt; Requests");
  });

  it("names the agent the lab uses, also after Hydrate moved it to a new name", () => {
    expect(renderToStaticMarkup(<AgentPractice chat={chat} onOptions={() => {}} onError={() => {}} lab={lab()} signedIn steps={[step("foundry-agent")]} />)).toContain("e7lab-abc123-helpdesk");
    const moved = renderToStaticMarkup(<AgentPractice chat={chat} onOptions={() => {}} onError={() => {}} lab={lab()} signedIn steps={[step("foundry-agent")]} agent="e7lab-abc123-helpdesk-2612182340" />);
    expect(moved).toContain("e7lab-abc123-helpdesk-2612182340");
  });

  it("shows a chat you come back to, also while the agent still thinks", () => {
    const html = renderToStaticMarkup(<AgentPractice chat={{ ...chat, turns: [{ who: "you", text: "How do I reset my password?" }], busy: true }} onOptions={() => {}} onError={() => {}} lab={lab()} signedIn steps={[step("foundry-agent")]} />);
    expect(html).toContain("How do I reset my password?");
    expect(html).toContain("Thinking…");
  });

  it("shows the tool the agent called, and a failed call with its reason", () => {
    const reply = { agent: "e7lab-abc123-helpdesk", conversation: "c1", text: "It is 7 °C in Seoul.", problems: [], tools: [
      { server: "weather", tool: "weather_get_current_weather", arguments: "{\"city\":\"Seoul\"}", output: "{\"temperature\":7}", error: "" },
    ] };
    const html = renderToStaticMarkup(<TurnView turn={{ who: "agent", text: reply.text, reply }} />);
    expect(html).toContain("Used weather_get_current_weather");
    expect(html).toContain("through Azure AI Gateway");
    expect(html).toContain("It is 7 °C in Seoul.");
    const failed = renderToStaticMarkup(<TurnView turn={{ who: "agent", text: "", reply: { ...reply, tools: [{ ...reply.tools[0], error: "403 Forbidden" }] } }} />);
    expect(failed).toContain("weather_get_current_weather failed");
    expect(failed).toContain("403 Forbidden");
  });
});

describe("Perception cost this month", () => {
  const cost: PerceptionCost = {
    state: "on", subscription: "s1", resourceGroup: "a365-databricks", currency: "USD", perception: 12.5, other: 40, found: true,
    lines: [{ resource: "/subscriptions/s1/resourcegroups/a365-databricks/providers/microsoft.security/serviceentitlements/perceptionpayasyougo", service: "Microsoft Defender", amount: 12.5, perception: true }],
    summary: "Perception has cost 12.50 USD so far this month.", portalUrl: "https://portal.azure.com/#@t/resource/subscriptions/s1/resourceGroups/a365-databricks/costanalysis",
  };

  it("shows Perception's figure apart from the rest of its resource group, and that the data lags", () => {
    const html = renderToStaticMarkup(<CostView cost={cost} />);
    expect(html).toContain("12.50 USD");
    expect(html).toContain("40.00 USD");
    expect(html).toContain("perceptionpayasyougo");
    expect(html).toContain("8 to 24 hours behind");
  });

  it("says plainly when Perception is off or billed out of view", () => {
    const html = renderToStaticMarkup(<CostView cost={{ ...cost, state: "off", summary: "Perception pay-as-you-go is not on." }} />);
    expect(html).toContain("not on");
    expect(html).not.toContain("USD");
  });
});
