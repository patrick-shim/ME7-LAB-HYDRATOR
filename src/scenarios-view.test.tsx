import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { groupUrl } from "./lab-links";
import { PlaybookList } from "./practice/PlaybooksPage";
import type { Starting } from "./practice/PlaybookStart";
import { Results } from "./practice/WebAppPage";
import { playbookId, sortedFindings, sortedPlaybooks } from "./components/scenario-states";
import { ByPlaybook, ScenarioTree } from "./components/ScenarioTree";
import { IdentityCard, SignalItems } from "./components/SignalItems";
import { IdentityPractice } from "./practice/IdentityPage";
import { AGENT_GLYPHS, AgentChips } from "./components/AgentChip";
import type { IdentityView, LabProfile, Playbook, ScenarioFinding, ScenarioView } from "./types";

/** The teams the engine gives each agent (engine/perception.rs agent_team). */
const TEAM_OF: Record<string, Playbook["teams"][number]> = {
  "Recon Agent": "red", "Web App Pen Test Agent": "red",
  "Triage Agent": "blue", "Attack Investigation Agent": "blue", "Threat Intelligence Agent": "blue", "Detection Authoring Agent": "blue", "Threat Hunting Agent": "blue",
  "Posture Prioritization Agent": "green", "Identity Risk Reduction Agent": "green", "Risk Reduction Agent": "green", "Web App Risk Reduction Agent": "green", "Incident Remediation Agent": "green",
};

const playbook = (name: string, state: Playbook["state"], agents: string[], source: Playbook["source"], value = ""): Playbook =>
  ({ name, agents, teams: agents.map(agent => TEAM_OF[agent] ?? ""), source, input: "An alert", state, value, how: `How to run ${name}.`, startable: true });

const finding = (id: string, resource: string, short: string, state: ScenarioFinding["state"], playbooks: string[], note = ""): ScenarioFinding =>
  ({ id, resource, short, text: `The whole sentence for ${id}.`, state, note, playbooks });

const view: ScenarioView = {
  chosen: true,
  resourceGroup: "rg-e7lab-abc123-scenario",
  resources: [
    { kind: "web-server", name: "vm-e7lab-abc123-web", address: "20.1.2.3" },
    { kind: "identity", name: "id-e7lab-abc123-web", address: "" },
    { kind: "vault", name: "kv-e7lab-abc123-bbbb", address: "" },
    { kind: "storage", name: "ste7abc123aaaa", address: "" },
  ],
  defenderPlans: true,
  signalKinds: ["endpoint", "phish"],
  signalsAt: "2026-12-18 18:00",
  signals: "Ran Defender for Endpoint's detection test on e7lab-abc123-0.",
  signalItems: [
    { id: "endpoint", product: "Microsoft Defender for Endpoint", short: "MDE", sends: "Runs a test.", raises: "An alert.", last: "Ran Defender for Endpoint's detection test on e7lab-abc123-0." },
    { id: "cloud", product: "Microsoft Defender for Cloud", short: "MDC", sends: "Asks for sample alerts.", raises: "", last: null },
  ],
  signalProblems: null,
  playbooks: [
    playbook("Close identity attack paths used in your environment", "unavailable", ["Identity Risk Reduction Agent"], "none"),
    playbook("Identify attack paths", "waiting", ["Recon Agent"], "scenario", "sub-1"),
    playbook("Assess identity risks", "ready", ["Recon Agent"], "scenario", "sub-1 / id-e7lab-abc123-web"),
    playbook("Plan for posture remediation", "ready", ["Posture Prioritization Agent"], "scenario"),
    playbook("Reduce exposures risk", "ready", ["Risk Reduction Agent"], "scenario"),
    playbook("Triage alert", "ready", ["Triage Agent"], "signals"),
    playbook("Reduce credential phishing risk", "ready", ["Identity Risk Reduction Agent"], "personas"),
    playbook("Protect web app", "partly", ["Web App Pen Test Agent", "Web App Risk Reduction Agent"], "juice", "juice.contoso.com"),
    playbook("Protect against a threat", "ready", ["Threat Intelligence Agent", "Recon Agent"], "threat-intelligence"),
  ],
  findings: [
    finding("vault-open", "vault", "It is reachable from the whole internet.", "blocked", ["Reduce exposures risk"], "Azure turned this off as it made the resource: an Azure Policy of this subscription does not allow it."),
    finding("storage-http", "storage", "It accepts plain HTTP, not only HTTPS.", "fixed", ["Reduce exposures risk"]),
    finding("ssh-open", "web-server", "SSH (port 22) is open to the internet.", "present", ["Identify attack paths", "Reduce exposures risk"]),
    finding("identity-over", "identity", "Contributor on the scenario's resource group.", "present", ["Assess identity risks", "Identify attack paths"]),
  ],
  queries: [],
};

const starting: Starting = { labId: "abc123", runs: { runs: [], problem: null, read: async () => {}, started: () => {} }, locked: false };

describe("Perception playbooks page", () => {
  it("lists what can run now first", () => {
    expect(sortedPlaybooks(view.playbooks).map(item => item.state)).toEqual(["ready", "ready", "ready", "ready", "ready", "ready", "partly", "waiting", "unavailable"]);
    expect(sortedFindings(view.findings).map(item => item.state)).toEqual(["present", "present", "fixed", "blocked"]);
  });

  it("shows each playbook with what it asks for, its agents, how to run it, and a Copy button only for a value", () => {
    const html = renderToStaticMarkup(<PlaybookList view={view} starting={starting} onError={() => undefined} />);
    expect(html).toContain("Perception &gt; Playbooks");
    expect(html).toContain("<strong lang=\"en\">Assess identity risks</strong>");
    expect(html).toContain(`id="${playbookId("Assess identity risks")}"`);
    expect(html).toContain("Web App Risk Reduction Agent");
    expect(html).toContain("sub-1 / id-e7lab-abc123-web");
    expect(html).toContain("How to run Identify attack paths.");
    expect(html.match(/>Copy</g)?.length).toBe(3);
    expect(html.indexOf("Assess identity risks")).toBeLessThan(html.indexOf("Close identity attack paths"));
  });

  it("draws each agent on its Perception team's tile with its own glyph, as the Defender portal does", () => {
    const html = renderToStaticMarkup(<AgentChips item={{ agents: ["Recon Agent", "Triage Agent", "Web App Risk Reduction Agent", "Someone Else Agent"], teams: ["red", "blue", "green", ""] }} />);
    expect(html).toContain('class="tree-agent team-red" title="Recon Agent: Red team"');
    expect(html).toContain('class="tree-agent team-blue" title="Triage Agent: Blue team"');
    expect(html).toContain('class="tree-agent team-green" title="Web App Risk Reduction Agent: Green team"');
    expect(html).toContain('<span class="sr-only">, Red team</span>');
    expect(html).toContain('class="tree-agent" title="Someone Else Agent"');
    // Every agent the engine names has its own glyph.
    expect(Object.keys(TEAM_OF).filter(agent => !AGENT_GLYPHS[agent])).toEqual([]);
    // The two preview agents, which no playbook here names yet. The Threat Hunting Agent's glyph is
    // drawn in the app (Fluent has none): it takes the tile's size like the others.
    const preview = renderToStaticMarkup(<AgentChips item={{ agents: ["Threat Hunting Agent", "Incident Remediation Agent", "Someone Else Agent"], teams: ["blue", "green", ""] }} />);
    expect(preview).toContain('class="tree-agent team-blue" title="Threat Hunting Agent: Blue team"');
    expect(preview).toContain('class="tree-agent team-green" title="Incident Remediation Agent: Green team"');
    const [hunting, remediation, unknown] = preview.match(/<svg.*?<\/svg>/g) ?? [];
    expect(hunting).toMatch(/^<svg class="glyph"[^>]* viewBox="0 0 20 20"/);
    expect(hunting).toContain('d="M11.6 11.6l2.1 2.1"');
    expect(remediation).toMatch(/^<svg[^>]* class="[^"]*\bglyph\b/);
    // Neither is the glyph of an agent the app does not know.
    expect(unknown).toBeDefined();
    expect([hunting, remediation]).not.toContain(unknown);
    // The two views and the playbook list name the teams' colours.
    const list = renderToStaticMarkup(<PlaybookList view={view} starting={starting} onError={() => undefined} />);
    expect(list).toContain("Agents, by Perception team:");
    expect(list).toContain("Red team: attacks the way an attacker would");
    expect(list).toContain('class="tree-agent team-green" title="Posture Prioritization Agent: Green team"');
    const tree = renderToStaticMarkup(<ByPlaybook view={view} />);
    expect(tree).toContain('class="tree-agent team-red" title="Web App Pen Test Agent: Red team"');
  });

  it("gives each playbook row an id a tree chip can bring into view", () => {
    expect(playbookId("Close identity attack paths used in your environment")).toBe("playbook-close-identity-attack-paths-used-in-your-environment");
  });

  it("shows Juice Shop behind WAF with the policy the agent changes and Reset WAF", () => {
    const lab = { labId: "abc123", tenantId: "t-1", tenant: "contoso.onmicrosoft.com", subscriptionId: "sub-1" } as LabProfile;
    const html = renderToStaticMarkup(<Results lab={lab} exposure={null} waf={{ host: "juice-waf.contoso.com", policy: "e7labjuicewaf", resourceGroup: "rg-e7lab-juice-waf", tier: "Standard" }} locked={false} runOperation={async () => ({ ok: true, value: null })} onDone={() => {}} onError={() => {}} />);
    expect(html).toContain("https://juice-waf.contoso.com reaches the second Juice Shop through Azure Front Door Standard and its WAF policy e7labjuicewaf");
    expect(html).toContain("Reset WAF");
    expect(html).toContain("Open Front Door and the WAF policy");
  });

  it("opens the scenario's own resource group in the Azure portal", () => {
    const lab = { tenantId: "t-1", tenant: "contoso.onmicrosoft.com", subscriptionId: "sub-1" } as LabProfile;
    expect(groupUrl(lab, view.resourceGroup)).toBe("https://portal.azure.com/#@t-1/resource/subscriptions/sub-1/resourceGroups/rg-e7lab-abc123-scenario/overview");
  });
});

describe("Perception scenario tree", () => {
  const html = renderToStaticMarkup(<ScenarioTree view={view} onPlaybook={() => undefined} />);

  it("sums up what the lab gives Perception", () => {
    expect(html).toContain("What this lab gives Perception");
    expect(html).toContain("Findings to find: 2. Not set up here: 1.");
    expect(html).toContain("6 of 9 playbooks are ready.");
  });

  it("names each resource the scenario built, with what it sets up wrong under it", () => {
    for (const name of ["rg-e7lab-abc123-scenario", "vm-e7lab-abc123-web", "20.1.2.3", "id-e7lab-abc123-web", "kv-e7lab-abc123-bbbb", "ste7abc123aaaa"]) {
      expect(html).toContain(name);
    }
    expect(html.indexOf("vm-e7lab-abc123-web")).toBeLessThan(html.indexOf("SSH (port 22) is open"));
    expect(html.indexOf("SSH (port 22) is open")).toBeLessThan(html.indexOf("id-e7lab-abc123-web"));
    expect(html).toContain("an Azure Policy of this subscription does not allow it.");
    expect(html).toContain("Not set up here");
  });

  it("puts the playbooks that work on a finding beside it, only while it is there to find", () => {
    const ssh = html.slice(html.indexOf("SSH (port 22) is open"), html.indexOf("id-e7lab-abc123-web"));
    expect(ssh).toContain(">Identify attack paths</button>");
    expect(ssh).toContain(">Reduce exposures risk</button>");
    const fixed = html.slice(html.indexOf("plain HTTP"), html.indexOf("Defender for Cloud plans"));
    expect(fixed).not.toContain("</button>");
  });

  it("puts a playbook that takes every finding on the resource group", () => {
    const group = html.slice(html.indexOf("rg-e7lab-abc123-scenario"), html.indexOf("vm-e7lab-abc123-web"));
    expect(group).toContain(">Plan for posture remediation</button>");
  });

  it("shows the signals sent, the other lab steps, and what this lab does not have", () => {
    expect(html).toContain("Endpoint detection test");
    expect(html).toContain("Reported test phish");
    expect(html).not.toContain("Defender for Cloud sample alerts");
    expect(html).toContain("Juice Shop at juice.contoso.com.");
    expect(html).toContain(">Reduce credential phishing risk</button>");
    expect(html).toContain(">Protect against a threat</button>");
    expect(html).toContain("How to run Close identity attack paths used in your environment.");
  });

  it("names a chip's agents for a screen reader and keeps playbook names in English", () => {
    expect(html).toContain('aria-label="Protect web app: Partly. Web App Pen Test Agent, Web App Risk Reduction Agent"');
    expect(html).toMatch(/<button type="button" lang="en" class="chip tree-chip ok"/);
  });

  it("lists by playbook: each with its agents and what in the lab it works on", () => {
    const byPlaybook = renderToStaticMarkup(<ByPlaybook view={view} onPlaybook={() => undefined} />);
    const assess = byPlaybook.slice(byPlaybook.indexOf(">Assess identity risks<"), byPlaybook.indexOf(">Plan for posture remediation<"));
    expect(assess).toContain("Recon Agent");
    expect(assess).toContain("Contributor on the scenario&#x27;s resource group.");
    expect(assess).not.toContain("SSH (port 22)");
    const posture = byPlaybook.slice(byPlaybook.indexOf(">Plan for posture remediation<"), byPlaybook.indexOf(">Reduce exposures risk<"));
    expect(posture).toContain("SSH (port 22)");
    expect(posture).toContain("Contributor on the scenario");
    expect(posture).not.toContain("plain HTTP");
    const triage = byPlaybook.slice(byPlaybook.indexOf(">Triage alert<"));
    expect(triage).toContain("Endpoint detection test");
    expect(byPlaybook.indexOf(">Assess identity risks<")).toBeLessThan(byPlaybook.indexOf(">Close identity attack paths"));
  });

  it("shows plain names, not buttons, where no page can open a playbook", () => {
    const still = renderToStaticMarkup(<ScenarioTree view={view} />);
    expect(still).toContain("disabled");
    expect(still).not.toContain("Choose a playbook to see how to run it.");
  });
});

describe("What a set of signals sends", () => {
  it("names each signal's product, and says which went out in the last set", () => {
    const html = renderToStaticMarkup(<SignalItems items={view.signalItems} sentAt={view.signalsAt} />);
    expect(html).toContain('title="Microsoft Defender for Endpoint">MDE<');
    expect(html).toContain("Endpoint detection test");
    expect(html).toContain("on e7lab-abc123-0.");
    expect(html.match(/Not in the last set/g)?.length).toBe(1);
    expect(html.match(/Alert to look for/g)?.length, "no empty line for a signal without a named alert").toBe(1);
  });

  it("claims nothing about a set before the first one", () => {
    const html = renderToStaticMarkup(<SignalItems items={view.signalItems.map(item => ({ ...item, last: null }))} sentAt={null} />);
    expect(html).not.toContain("Not in the last set");
  });

  it("shows Defender for Identity as a card like the others, with the way to the page that sends its signals", () => {
    const item = (id: string, last: string | null) => ({ id, product: "Microsoft Defender for Identity", short: "MDI", sends: "Sends it.", raises: "", last });
    const card = (identity: Partial<IdentityView> | null) => renderToStaticMarkup(<IdentityCard identity={identity as IdentityView | null} onIdentity={() => {}} onOptions={() => {}} />);
    const sent = card({ watched: true, signalsAt: "2026-12-26 01:12", signalItems: [item("samr", "Did it."), item("ldap", "Did it.")] });
    for (const text of ['title="Microsoft Defender for Identity">MDI<', "What is sent", "Alert to look for", "All 2 activities ran on 2026-12-26 01:12.", "The button below does not send these.", "Send them on Active Directory"]) expect(sent).toContain(text);
    const partly = card({ watched: true, signalsAt: "2026-12-26 01:12", signalItems: [item("samr", "Did it."), item("ldap", null)] });
    expect(partly).toContain("Partly sent");
    expect(partly).toContain("1 of 2 activities ran on 2026-12-26 01:12.");
    const waiting = card({ watched: false, signalsAt: null, signalItems: [item("samr", null)] });
    expect(waiting).toContain("Not sent yet");
    expect(waiting).not.toContain("Last set");
    expect(waiting).toContain("See what is left on Active Directory");
    const off = card(null);
    expect(off).toContain("Off in Lab options");
    expect(off).toContain("Turn it on in Lab options");
  });
});

describe("Active Directory page", () => {
  const lab = { labId: "abc123", tenantId: "t-1", tenant: "contoso.onmicrosoft.com", subscriptionId: "sub-1" } as LabProfile;
  const identity: IdentityView = {
    domain: "e7lab-abc123.internal", netbios: "E7LABABC123", resourceGroup: "rg-e7lab-abc123-identity",
    domainController: "e7dc-abc123", memberServer: "e7ws-abc123",
    built: true, domainReady: true, watched: false, sensor: "Waiting for Defender for Identity's sensor on e7dc-abc123 to run (5 min so far)…",
    weaknesses: ["admin-password-never-expires", "unconstrained-delegation"],
    signalsAt: null, signals: null, signalItems: [], signalProblems: null, monthlyUsd: 288,
    thresholdsUrl: "https://security.microsoft.com/settings/identities?tabid=alertThresholds",
    tagsUrl: "https://security.microsoft.com/settings/identities?tabid=entityTags",
    honeytoken: "e7lab-honeytoken", queries: [],
  };
  const panel = (view: IdentityView) => renderToStaticMarkup(<IdentityPractice lab={lab} view={{ identity: view } as ScenarioView} identity={view} locked={false} runOperation={async () => ({ ok: true, value: null })} onDone={() => {}} onError={() => {}} />);

  it("says what it waits for and keeps the signals for once the sensor runs", () => {
    const html = panel(identity);
    expect(html).toContain("The domain is ready; waiting for Defender for Identity&#x27;s sensor on e7dc-abc123.");
    expect(html).toContain("An admin whose password never expires (e7lab-admin-noexpire).");
    expect(html).toContain("The member server, trusted for unconstrained delegation.");
    expect(html).toMatch(/<button class="button primary" disabled=""[^>]*>.*Send the signals/);
    expect(html).toContain("Costs about US$288 a month");
  });

  it("offers the signals once watched and says what did not go out", () => {
    const html = panel({ ...identity, watched: true, signalsAt: "2026-12-21 13:00", signals: "Listed the domain's users.", signalProblems: "The password spray was skipped." });
    expect(html).toContain("Defender for Identity&#x27;s sensor runs on e7dc-abc123.");
    expect(html).toContain("Last sent 2026-12-21 13:00.");
    expect(html).toContain("Not everything in the last set went out.");
    expect(html).not.toMatch(/<button class="button primary" disabled=""/);
  });

  it("before the build, shows no weak spots", () => {
    const html = panel({ ...identity, built: false, domainReady: false, weaknesses: [], sensor: "" });
    expect(html).toContain("Not built yet.");
    expect(html).not.toContain("Weak spots set up on purpose");
  });
});
