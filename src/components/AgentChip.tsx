import type { ComponentType, CSSProperties } from "react";
import {
  AlertUrgent20Regular, Bot20Regular, BrainCircuit20Regular, EyeTracking20Regular, Radar20Regular, Search20Regular, SearchShield20Regular,
  Shield20Filled, Shield20Regular, ShieldPerson20Filled, ShieldTask20Filled,
} from "@fluentui/react-icons";
import { mark, t } from "../i18n";
import type { Playbook } from "../types";

type Glyph = ComponentType<{ className?: string; style?: CSSProperties }>;
export type Team = Playbook["teams"][number];

/** Perception's teams, as the Defender portal colours them (Perception > Agents):
 *  red attacks the way an attacker would, blue detects and investigates, green fixes. */
export const TEAMS: Record<Exclude<Team, "">, { label: string; does: string }> = {
  red: { label: mark("Red team"), does: mark("Red team: attacks the way an attacker would") },
  blue: { label: mark("Blue team"), does: mark("Blue team: detects and investigates") },
  green: { label: mark("Green team"), does: mark("Green team: fixes and hardens") },
};

/** The dashed circle of Fluent's Circle Hint, then a magnifier's lens inside it. */
const HUNT_CIRCLE = "M10 2q-.8 0-1.56.15a.5.5 0 0 0 .2.98 7 7 0 0 1 2.73 0 .5.5 0 0 0 .2-.98Q10.8 2 10 2m4.45 1.35a.5.5 0 0 0-.56.83 7 7 0 0 1 1.93 1.93.5.5 0 1 0 .83-.56 8 8 0 0 0-2.2-2.2m-8.34.83a.5.5 0 1 0-.56-.83 8 8 0 0 0-2.2 2.2.5.5 0 1 0 .83.56A7 7 0 0 1 6.1 4.18M3.13 8.63a.5.5 0 0 0-.98-.2 8 8 0 0 0 0 3.13.5.5 0 0 0 .98-.2 7 7 0 0 1 0-2.73m14.72-.2a.5.5 0 1 0-.98.2 7 7 0 0 1 0 2.74.5.5 0 1 0 .98.2 8 8 0 0 0 0-3.13M4.18 13.9a.5.5 0 1 0-.83.56 8 8 0 0 0 2.2 2.2.5.5 0 1 0 .56-.83 7 7 0 0 1-1.93-1.93m12.47.56a.5.5 0 0 0-.83-.56 7 7 0 0 1-1.93 1.93.5.5 0 1 0 .56.83 8 8 0 0 0 2.2-2.2m-8.02 2.42a.5.5 0 1 0-.2.98 8 8 0 0 0 3.13 0 .5.5 0 0 0-.2-.98 7 7 0 0 1-2.73 0M9.25 6a3.25 3.25 0 1 1 0 6.5 3.25 3.25 0 0 1 0-6.5m0 1a2.25 2.25 0 1 0 0 4.5 2.25 2.25 0 0 0 0-4.5";

/** A magnifier inside a dashed circle, the Threat Hunting Agent's glyph: Fluent UI System Icons has
 *  none, so this one is drawn on the same 20-unit grid from the family's dashed circle. */
function HuntCircle20Regular({ className, style }: { className?: string; style?: CSSProperties }) {
  return <svg className={className} style={style} width="1em" height="1em" viewBox="0 0 20 20" fill="currentColor" aria-hidden="true" xmlns="http://www.w3.org/2000/svg">
    <path d={HUNT_CIRCLE} />
    <path d="M11.6 11.6l2.1 2.1" fill="none" stroke="currentColor" strokeLinecap="round" />
  </svg>;
}

/** Each agent's own glyph on its team tile, as the Defender portal's Agents page draws it
 *  (read 21 Dec 2026; the two preview agents 22 Dec 2026): the nearest Fluent UI System Icon, the
 *  family the portal draws with. */
export const AGENT_GLYPHS: Record<string, Glyph> = {
  "Recon Agent": EyeTracking20Regular,
  "Web App Pen Test Agent": Shield20Filled,
  "Attack Investigation Agent": Search20Regular,
  "Detection Authoring Agent": Radar20Regular,
  "Threat Intelligence Agent": BrainCircuit20Regular,
  "Triage Agent": AlertUrgent20Regular,
  "Posture Prioritization Agent": Shield20Regular,
  "Identity Risk Reduction Agent": ShieldPerson20Filled,
  "Risk Reduction Agent": ShieldTask20Filled,
  "Web App Risk Reduction Agent": Shield20Filled,
  "Incident Remediation Agent": SearchShield20Regular,
  "Threat Hunting Agent": HuntCircle20Regular,
};

/** A Perception agent: its glyph on its team's tile, then its name (in English, as the portal names it). */
export function AgentChip({ name, team }: { name: string; team: Team }) {
  const Glyph = AGENT_GLYPHS[name] ?? Bot20Regular;
  const teamLabel = team ? t(TEAMS[team].label) : "";
  return <span className={`tree-agent${team ? ` team-${team}` : ""}`} title={teamLabel ? `${name}: ${teamLabel}` : name}>
    <span className="agent-tile" aria-hidden="true"><Glyph className="glyph" /></span>
    <span lang="en">{name}</span>
    {teamLabel && <span className="sr-only">{`, ${teamLabel}`}</span>}
  </span>;
}

/** A playbook's agents, each with its team. */
export function AgentChips({ item }: { item: Pick<Playbook, "agents" | "teams"> }) {
  return <span className="tree-agents">{item.agents.map((agent, i) => <AgentChip key={agent} name={agent} team={item.teams?.[i] ?? ""} />)}</span>;
}

/** What the tile colours mean: the portal shows no legend, so the window does. */
export function TeamLegend() {
  return <span className="team-legend">
    {(Object.keys(TEAMS) as (keyof typeof TEAMS)[]).map(team => <span key={team} className={`team-key team-${team}`}>
      <span className="agent-tile" aria-hidden="true" />{t(TEAMS[team].does)}
    </span>)}
  </span>;
}
