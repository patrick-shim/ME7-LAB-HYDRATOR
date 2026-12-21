import type { ComponentType, CSSProperties } from "react";
import {
  AlertUrgent20Regular, Bot20Regular, BrainCircuit20Regular, EyeTracking20Regular, Radar20Regular, Search20Regular, Shield20Filled,
  Shield20Regular, ShieldPerson20Filled, ShieldTask20Filled,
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

/** Each agent's own glyph on its team tile, as the Defender portal's Agents page draws it
 *  (read 21 Dec 2026): the nearest Fluent UI System Icon, the family the portal draws with. */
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
