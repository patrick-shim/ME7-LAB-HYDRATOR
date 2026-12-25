import { mark } from "../i18n";
import type { IconName } from "../ui";
import type { Playbook, ScenarioFinding, SignalAlerts } from "../types";

/** What the Perception playbooks page and Hydrate's scenario tree share. */

/** The playbook states, in English: translated with t() where they are shown. */
export const STATES: Record<Playbook["state"], { label: string; tone: string; icon: IconName }> = {
  ready: { label: mark("Ready"), tone: "ok", icon: "check" },
  partly: { label: mark("Partly"), tone: "turn", icon: "hand" },
  waiting: { label: mark("Waiting"), tone: "", icon: "hourglass" },
  unavailable: { label: mark("Not in this lab"), tone: "", icon: "cross" },
};

/** The finding states, in English: translated with t() where they are shown. */
export const FINDING_STATES: Record<ScenarioFinding["state"], { label: string; tone: string; icon: IconName }> = {
  present: { label: mark("There to find"), tone: "ok", icon: "check" },
  fixed: { label: mark("Fixed"), tone: "turn", icon: "undo" },
  blocked: { label: mark("Not set up here"), tone: "", icon: "cross" },
};

/** The order the findings are listed in: what Defender can find first. */
const FINDING_ORDER: ScenarioFinding["state"][] = ["present", "fixed", "blocked"];

export function sortedFindings(list: ScenarioFinding[]): ScenarioFinding[] {
  return [...list].sort((a, b) => FINDING_ORDER.indexOf(a.state) - FINDING_ORDER.indexOf(b.state));
}

/** The order the playbooks are listed in: what you can run now comes first. */
const ORDER: Playbook["state"][] = ["ready", "partly", "waiting", "unavailable"];

export function sortedPlaybooks(list: Playbook[]): Playbook[] {
  return [...list].sort((a, b) => ORDER.indexOf(a.state) - ORDER.indexOf(b.state));
}

/** A playbook row's element id on the Perception playbooks page. */
export function playbookId(name: string): string {
  return "playbook-" + name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
}

/** What each signal of a set is called (engine/signal_items.rs): in English, translated where shown. */
export const SIGNAL_NAMES: Record<string, string> = {
  endpoint: mark("Endpoint detection test"),
  cloud: mark("Sample alerts"),
  phish: mark("Test phish"),
  "account-enumeration": mark("Account enumeration"),
  samr: mark("User and group reconnaissance (SAMR)"),
  ldap: mark("Directory reconnaissance (LDAP)"),
  "smb-session-enumeration": mark("Session enumeration (SMB)"),
  "dns-zone-transfer": mark("DNS zone transfer"),
  "password-spray": mark("Password spray"),
  "honeytoken-sign-in": mark("Honeytoken sign-in"),
};

/** What each kind of signal is, and how long Defender takes to raise its alert: in English, translated where shown. */
export const ALERT_KINDS: Record<SignalAlerts["kinds"][number]["kind"], { name: string; wait: string }> = {
  endpoint: { name: mark("Endpoint detection test"), wait: mark("None yet. Defender for Endpoint raises it about 10 minutes after the set is sent.") },
  cloud: { name: mark("Defender for Cloud sample alerts"), wait: mark("None yet. They usually arrive within a few minutes.") },
  phish: { name: mark("Reported test phish"), wait: mark("None yet. Report the test phish in Outlook (Report > Report phishing): the alert comes 10 to 30 minutes later.") },
};

