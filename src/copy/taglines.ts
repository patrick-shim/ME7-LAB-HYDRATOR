/**
 * The product's lines, shown in the window only. The README and the Word and
 * PDF overview stay plain and instructive and do not use them.
 */
export const PRODUCT_NAME = "E7 Lab Hydrator";
export const PRODUCT_TAGLINE = "From identity to iSOC. One tenant, one run.";
export const PRODUCT_SUBLINE =
  "A complete Microsoft 365 E7 lab in your own tenant: identity, devices, network, data, signals, Defender, AI agents, Agent 365, Perception and iSOC (the unified security operations view, where incidents, hunting, Sentinel and Perception meet in the Defender portal). Built by the app, taken down by the app, with nothing left on the bill.";
/** What the two big buttons do, said once on the Labs page. */
export const HOW_IT_WORKS =
  "Hydrate builds the lab in your test tenant, after showing what it adds and changes; Dehydrate removes everything it built. Opening either page changes nothing until you press its button.";
export const DEHYDRATE_TAGLINE = "Leave nothing behind. Not even the bill.";
export const CLOSING_LINE = "Hydrate in an afternoon. Dehydrate in minutes. Nothing left on the bill.";
export const AUTHOR = "Patrick Shim";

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
  { id: "identity", name: "Identity", phrase: "Who, before what.", covers: "Your admin roles, the lab group, role-based personas with E7 licenses, Temporary Access Pass and time-bound admin roles." },
  { id: "devices", name: "Devices", phrase: "Enrolled, protected, watched.", covers: "A Windows 11 desktop in its own resource group and budget, enrolled in Intune and onboarded to Defender." },
  { id: "network", name: "Network", phrase: "Private access, no VPN.", covers: "Global Secure Access with the Microsoft and Internet traffic profiles, and its client on a single-session desktop." },
  { id: "data", name: "Data", phrase: "Know what your AI knows.", covers: "Purview DSPM for AI policies that capture AI interactions and flag sensitive data sent to AI apps." },
  { id: "signals", name: "Signals", phrase: "Every log, one workspace.", covers: "A Log Analytics workspace with Entra sign-in and audit logs, and Microsoft Sentinel on top." },
  { id: "defender", name: "Defender", phrase: "One portal, one set of roles.", covers: "The workspace connected to the Defender portal, and unified role-based access." },
  { id: "ai", name: "AI agents", phrase: "Agents with an identity, not a secret.", covers: "Foundry with a model and a sample agent holding its own Entra Agent ID, Agent 365, and Defender watching the agents." },
  { id: "perception", name: "Perception", phrase: "Security that reasons.", covers: "Microsoft Perception, with its prerequisites in place and its cost shown before anything bills." },
  { id: "isoc", name: "iSOC", phrase: "The whole SOC in one pane.", covers: "Incidents, hunting, Sentinel and Perception together in the Defender portal." },
];
