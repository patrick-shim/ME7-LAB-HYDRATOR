import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { FindingList, PlaybookList, groupUrl, sortedFindings, sortedPlaybooks } from "./components/Scenarios";
import type { LabProfile, Playbook, ScenarioFinding, ScenarioView } from "./types";

const playbook = (name: string, state: Playbook["state"], value = ""): Playbook => ({ name, input: "An alert", state, value, how: `How to run ${name}.` });

const view: ScenarioView = {
  chosen: true,
  resourceGroup: "rg-e7lab-abc123-scenario",
  signalsAt: "2026-12-18 18:00",
  signals: "Ran Defender for Endpoint's detection test on e7lab-abc123-0.",
  signalProblems: null,
  playbooks: [
    playbook("Close identity attack paths used in your environment", "unavailable"),
    playbook("Identify attack paths", "waiting"),
    playbook("Assess identity risks", "ready", "sub-1 / id-e7lab-abc123-web"),
    playbook("Protect web app", "partly", "juice.contoso.com"),
  ],
  findings: [
    { id: "vault-open", text: "Key vault kv-e7lab-abc123-bbbb is reachable from the whole internet.", state: "blocked", note: "Azure turned this off as it made the resource: an Azure Policy of this subscription does not allow it." },
    { id: "storage-http", text: "Storage account ste7abc123aaaa accepts plain HTTP, not only HTTPS.", state: "fixed", note: "" },
    { id: "ssh-open", text: "Web server vm-e7lab-abc123-web has SSH (port 22) open to the internet.", state: "present", note: "" },
  ] satisfies ScenarioFinding[],
  queries: [],
};

describe("Perception scenarios page", () => {
  it("lists what can run now first", () => {
    expect(sortedPlaybooks(view.playbooks).map(item => item.state)).toEqual(["ready", "partly", "waiting", "unavailable"]);
  });

  it("shows each playbook with what it asks for, how to run it, and a Copy button only for a value", () => {
    const html = renderToStaticMarkup(<PlaybookList view={view} onError={() => undefined} />);
    expect(html).toContain("1 of 4 playbooks have what they need in this lab.");
    expect(html).toContain("Perception &gt; Playbooks");
    expect(html).toContain("<strong lang=\"en\">Assess identity risks</strong>");
    expect(html).toContain("sub-1 / id-e7lab-abc123-web");
    expect(html).toContain("How to run Identify attack paths.");
    expect(html.match(/>Copy</g)?.length).toBe(2);
    expect(html.indexOf("Assess identity risks")).toBeLessThan(html.indexOf("Close identity attack paths"));
  });

  it("lists the findings there to find first and says why one is not set up", () => {
    expect(sortedFindings(view.findings).map(item => item.state)).toEqual(["present", "fixed", "blocked"]);
    const html = renderToStaticMarkup(<FindingList findings={view.findings} />);
    expect(html).toContain("1 of 3 findings are there to find.");
    expect(html).toContain("Not set up here");
    expect(html).toContain("an Azure Policy of this subscription does not allow it.");
    expect(html.indexOf("SSH (port 22)")).toBeLessThan(html.indexOf("reachable from the whole internet"));
  });

  it("opens the scenario's own resource group in the Azure portal", () => {
    const lab = { tenantId: "t-1", tenant: "contoso.onmicrosoft.com", subscriptionId: "sub-1" } as LabProfile;
    expect(groupUrl(lab, view.resourceGroup)).toBe("https://portal.azure.com/#@t-1/resource/subscriptions/sub-1/resourceGroups/rg-e7lab-abc123-scenario/overview");
  });
});
