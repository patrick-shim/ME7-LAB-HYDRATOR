/**
 * The product's lines, shown in the window only. The README and the Word and
 * PDF overview stay plain and instructive and do not use them.
 *
 * Shown with t(...): mark() lists each line for translation.
 */
import { mark } from "../i18n";

export const PRODUCT_NAME = "Microsoft ME7 Lab Hydrator";
export const PRODUCT_TAGLINE = mark("From identity to iSOC. One tenant, one run.");
export const PRODUCT_SUBLINE =
  mark("A complete Microsoft 365 E7 lab in your own tenant: identity, devices, network, data, signals, Defender, AI agents, Agent 365, Perception and iSOC (the unified security operations view, where incidents, hunting, Sentinel and Perception meet in the Defender portal). Built by the app, taken down by the app, with nothing left on the bill.");
/** What the two big buttons do, said once on the Labs page. */
export const HOW_IT_WORKS =
  mark("Hydrate builds the lab in your test tenant, after showing what it adds and changes; Dehydrate removes everything it built. Opening either page changes nothing until you press its button.");
export const DEHYDRATE_TAGLINE = mark("Leave nothing behind. Not even the bill.");
export const CLOSING_LINE = mark("Hydrate in an afternoon. Dehydrate in minutes. Nothing left on the bill.");
export const AUTHOR = "Patrick Shim";
export const TEAM = "Microsoft GBB";

export type JourneyId = "identity" | "devices" | "network" | "data" | "signals" | "defender" | "ai" | "perception" | "isoc";

export interface JourneyArea {
  id: JourneyId;
  name: string;
  phrase: string;
  /** What the area holds, in one sentence, for the timeline and the Labs page. */
  covers: string;
}

/** The lab, told as one journey from identity to iSOC. */
export const JOURNEY: readonly JourneyArea[] = [
  { id: "identity", name: mark("Identity"), phrase: mark("Who, before what."), covers: mark("Your admin roles, the lab group, role-based personas with E7 licenses, Temporary Access Pass and time-bound admin roles.") },
  { id: "devices", name: mark("Devices"), phrase: mark("Enrolled, protected, watched."), covers: mark("A Windows 11 desktop in its own resource group and budget, enrolled in Intune and onboarded to Defender.") },
  { id: "network", name: mark("Network"), phrase: mark("Private access, no VPN."), covers: mark("Global Secure Access with the Microsoft and Internet traffic profiles, and its client on a single-session desktop.") },
  { id: "data", name: mark("Data"), phrase: mark("Know what your AI knows."), covers: mark("Purview DSPM for AI policies that capture AI interactions and flag sensitive data sent to AI apps.") },
  { id: "signals", name: mark("Signals"), phrase: mark("Every log, one workspace."), covers: mark("A Log Analytics workspace with Entra sign-in and audit logs, and Microsoft Sentinel on top.") },
  { id: "defender", name: mark("Defender"), phrase: mark("One portal, one set of roles."), covers: mark("The workspace connected to the Defender portal, and unified role-based access.") },
  { id: "ai", name: mark("AI agents"), phrase: mark("Agents with an identity, not a secret."), covers: mark("Foundry with a model and a sample agent holding its own Entra Agent ID, Agent 365, and Defender watching the agents.") },
  { id: "perception", name: mark("Perception"), phrase: mark("Security that reasons."), covers: mark("Microsoft Perception, with its prerequisites in place and its cost shown before anything bills.") },
  { id: "isoc", name: mark("iSOC"), phrase: mark("The whole SOC in one pane."), covers: mark("Incidents, hunting, Sentinel and Perception together in the Defender portal.") },
];
