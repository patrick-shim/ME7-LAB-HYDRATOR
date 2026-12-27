import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { mark, sentences, t, tx } from "../i18n";
import { Icon, desktop, type IconName } from "../ui";
import type { Playbook, ScenarioFinding, ScenarioResource, ScenarioView } from "../types";
import { ALERT_KINDS, FINDING_STATES, STATES, sortedFindings, sortedPlaybooks } from "./scenario-states";
import { AgentChips, TeamLegend } from "./AgentChip";

/** The scenario's resources, in English: translated with t() where they are shown. */
const RESOURCES: Record<ScenarioResource["kind"], { label: string; icon: IconName }> = {
  "web-server": { label: mark("Web server"), icon: "device" },
  identity: { label: mark("Managed identity"), icon: "key" },
  vault: { label: mark("Key vault"), icon: "lock" },
  storage: { label: mark("Storage account"), icon: "data" },
};

/** The playbook that Defender CSPM's daily scan gives its input (engine/scenarios.rs ATTACK_PATHS). */
export const ATTACK_PATHS = "Identify attack paths";

/** The playbooks that also take the alerts and recommendations of the lab's Active Directory (docs/perception.md). */
const DOMAIN_PLAYBOOKS = ["Triage alert", "Investigate attack", "Plan for posture remediation", "Reduce exposures risk"];

/** Opens a playbook's row on the Perception playbooks page. */
type Show = (name: string) => void;

/** Perception scenario: what the lab built, what each part sets up wrong on
 *  purpose, and which playbooks (and their agents) work on it. Shown by
 *  resource or by playbook. */
export function ScenarioTree({ view, heading = "h3", onPlaybook }: { view: ScenarioView; heading?: "h2" | "h3"; onPlaybook?: Show }) {
  const Title = heading;
  const [by, setBy] = useState<"resource" | "playbook">("resource");
  const present = view.findings.filter(item => item.state === "present").length;
  const blocked = view.findings.filter(item => item.state === "blocked").length;
  const ready = view.playbooks.filter(item => item.state === "ready").length;
  return <section className="scenario-tree" aria-label={t("What this lab gives Perception")}>
    <div className="tree-bar">
      <div>
        <Title className="tree-title">{t("What this lab gives Perception")}</Title>
        <span className="tree-sum">{sentences(
          view.findings.length > 0 && (blocked > 0
            ? t("Findings to find: {present}. Not set up here: {blocked}.", { present, blocked })
            : t("Findings to find: {present}.", { present })),
          t("{ready} of {total} playbooks are ready.", { ready, total: view.playbooks.length }))}</span>
      </div>
      <div className="tree-switch" role="group" aria-label={t("Show the tree")}>
        <button className={by === "resource" ? "on" : ""} aria-pressed={by === "resource"} onClick={() => setBy("resource")}>{t("By resource")}</button>
        <button className={by === "playbook" ? "on" : ""} aria-pressed={by === "playbook"} onClick={() => setBy("playbook")}>{t("By playbook")}</button>
      </div>
    </div>
    {by === "resource" ? <ByResource view={view} onPlaybook={onPlaybook} /> : <ByPlaybook view={view} onPlaybook={onPlaybook} />}
    <p className="tree-legend">
      <span className="chip ok">{t("Ready")}</span> {t("You can run it now.")}{" "}
      <span className="chip turn">{t("Partly")}</span> {t("Only part of it has input.")}{" "}
      <span className="chip">{t("Waiting")}</span> {t("It needs time or a step first.")}
      {onPlaybook && <>{" "}{t("Choose a playbook to see how to run it.")}</>}
    </p>
    {by === "playbook" && <p className="tree-legend">{t("Agents, by Perception team:")} <TeamLegend /></p>}
  </section>;
}

/** The Hydrate page's tree: reads the lab's record (no sign-in needed), again whenever `stamp` changes. */
export function ScenarioTreeLoader({ labId, stamp, onPlaybook }: { labId: string; stamp: string; onPlaybook?: Show }) {
  const [view, setView] = useState<ScenarioView | null>(null);
  useEffect(() => {
    if (!desktop) return;
    let current = true;
    invoke<ScenarioView>("scenario_view", { labId }).then(next => { if (current) setView(next); }).catch(() => { if (current) setView(null); });
    return () => { current = false; };
  }, [labId, stamp]);
  return view && view.resources.length > 0 ? <ScenarioTree view={view} onPlaybook={onPlaybook} /> : null;
}

/** Playbook chips, coloured by whether they can run now; their agents in the tooltip. */
function Chips({ names, view, onPlaybook }: { names: string[]; view: ScenarioView; onPlaybook?: Show }) {
  const list = names.map(name => view.playbooks.find(item => item.name === name)).filter((item): item is Playbook => !!item);
  if (list.length === 0) return null;
  return <span className="tree-chips">{list.map(item => {
    const label = `${item.name}: ${t(STATES[item.state].label)}. ${item.agents.join(", ")}`;
    // The Defender portal names its playbooks and agents in English.
    return <button key={item.name} type="button" lang="en" className={`chip tree-chip ${STATES[item.state].tone}`} title={label} aria-label={label}
      onClick={() => onPlaybook?.(item.name)} disabled={!onPlaybook}>{item.name}</button>;
  })}</span>;
}

/** The lab's Active Directory, as the tree names it. */
function identityLine(view: ScenarioView): string {
  return view.identity
    ? t("Active Directory domain {domain}, watched by Defender for Identity.", { domain: view.identity.domain })
    : t("An Active Directory domain watched by Defender for Identity, once you turn it on in Lab options.");
}

function named(view: ScenarioView, source: Playbook["source"]): string[] {
  return view.playbooks.filter(item => item.source === source).map(item => item.name);
}

/** One line of the tree: an icon, a kind, a name, details, then the playbooks. */
function Line({ icon, kind, name, children, chips }: { icon?: IconName; kind?: string; name?: string; children?: ReactNode; chips?: ReactNode }) {
  return <div className="tree-line">
    {icon && <Icon name={icon} size={15} />}
    {kind && <span className="tree-kind">{kind}</span>}
    {name && <code>{name}</code>}
    {children}
    {chips}
  </div>;
}

function FindingRow({ item, view, onPlaybook }: { item: ScenarioFinding; view: ScenarioView; onPlaybook?: Show }) {
  return <li className={`tree-finding ${item.state}`}>
    <Line chips={item.state === "present" && <Chips names={item.playbooks} view={view} onPlaybook={onPlaybook} />}>
      <span className={`tree-state ${item.state}`}>{t(FINDING_STATES[item.state].label)}</span>
      <span>{tx(item.short || item.text)}</span>
    </Line>
    {item.note && <p className="tree-note">{tx(item.note)}</p>}
  </li>;
}

/** Playbooks a scenario finding names none of take them all (Plan for posture remediation). */
function everyFinding(view: ScenarioView): string[] {
  const used = new Set(view.findings.flatMap(item => item.playbooks));
  return named(view, "scenario").filter(name => name !== ATTACK_PATHS && !used.has(name));
}

function ByResource({ view, onPlaybook }: { view: ScenarioView; onPlaybook?: Show }) {
  const juice = view.playbooks.find(item => item.source === "juice" && item.value);
  const off = view.playbooks.filter(item => item.source === "none");
  const chips = (names: string[]) => <Chips names={names} view={view} onPlaybook={onPlaybook} />;
  return <ul className="tree">
    <li>
      <Line icon="layers" kind={t("Resource group")} name={view.resourceGroup} chips={chips(everyFinding(view))} />
      <ul>{view.resources.map(resource => {
        const kind = RESOURCES[resource.kind];
        const findings = sortedFindings(view.findings.filter(item => item.resource === resource.kind));
        return <li key={resource.kind}>
          <Line icon={kind.icon} kind={t(kind.label)} name={resource.name}>{resource.address && <span className="tree-dim">{resource.address}</span>}</Line>
          {findings.length > 0 && <ul>{findings.map(item => <FindingRow key={item.id} item={item} view={view} onPlaybook={onPlaybook} />)}</ul>}
        </li>;
      })}</ul>
    </li>
    <li><Line icon="defender" kind={t("Defender for Cloud plans")} chips={chips([ATTACK_PATHS])}>
      <span className="tree-dim">{view.defenderPlans
        ? t("Defender CSPM with agentless scanning, and Defender for Key Vault: their daily scan finds the attack paths.")
        : t("Not on yet: Hydrate turns them on.")}</span>
    </Line></li>
    <li>
      <Line icon="pulse" kind={t("Signals")} chips={chips(named(view, "signals"))}>
        <span className="tree-dim">{view.signalsAt ? t("Last sent {time}.", { time: view.signalsAt }) : t("Not sent yet. Hydrate sends them once the scenario is built.")}</span>
      </Line>
      {view.signalKinds.length > 0 && <ul>{view.signalKinds.map(kind => <li key={kind}><Line><span>{t(ALERT_KINDS[kind].name)}</span></Line></li>)}</ul>}
    </li>
    <li>
      <Line icon="sparkle" kind={t("From other lab steps")} />
      <ul>
        <li><Line icon="people" chips={chips(named(view, "personas"))}><span>{t("The lab's admin personas, who have no phishing-resistant sign-in.")}</span></Line></li>
        <li><Line icon="globe" chips={chips(named(view, "juice"))}><span>{juice ? t("Juice Shop at {host}.", { host: juice.value }) : t("Juice Shop, once its host name is set up.")}</span></Line></li>
        <li><Line icon="search" chips={chips(named(view, "threat-intelligence"))}><span>{t("Microsoft's threat intelligence articles: nothing to build.")}</span></Line></li>
        <li><Line icon="people" chips={view.identity && chips(DOMAIN_PLAYBOOKS)}><span>{identityLine(view)}</span></Line></li>
      </ul>
    </li>
    {off.length > 0 && <li className="tree-off">
      <Line icon="cross" kind={t("Not in this lab")} chips={chips(off.map(item => item.name))} />
      {off.map(item => <p key={item.name} className="tree-note">{tx(item.how)}</p>)}
    </li>}
  </ul>;
}

/** The tree by playbook: each with its agents and what in the lab it works on. */
export function ByPlaybook({ view, onPlaybook }: { view: ScenarioView; onPlaybook?: Show }) {
  const present = view.findings.filter(item => item.state === "present");
  const where = (kind: string) => {
    const resource = RESOURCES[kind as ScenarioResource["kind"]];
    return resource ? t(resource.label) : "";
  };
  const all = new Set(everyFinding(view));
  /** What in this lab the playbook works on. */
  function input(item: Playbook): ReactNode {
    switch (item.source) {
      case "scenario": {
        const fed = all.has(item.name) ? present : present.filter(f => f.playbooks.includes(item.name));
        if (item.name === ATTACK_PATHS) return <li><Line icon="defender"><span>{t("The attack paths Defender CSPM's daily scan finds through the findings below.")}</span></Line>
          {fed.length > 0 && <ul>{fed.map(f => <li key={f.id}><Line><span className="tree-dim">{where(f.resource)}</span><span>{tx(f.short || f.text)}</span></Line></li>)}</ul>}</li>;
        return fed.map(f => <li key={f.id}><Line><span className="tree-dim">{where(f.resource)}</span><span>{tx(f.short || f.text)}</span></Line></li>);
      }
      case "signals": return view.signalKinds.length > 0
        ? view.signalKinds.map(kind => <li key={kind}><Line icon="pulse"><span>{t(ALERT_KINDS[kind].name)}</span></Line></li>)
        : <li><Line icon="pulse"><span className="tree-dim">{t("Not sent yet. Hydrate sends them once the scenario is built.")}</span></Line></li>;
      case "personas": return <li><Line icon="people"><span>{t("The lab's admin personas, who have no phishing-resistant sign-in.")}</span></Line></li>;
      case "juice": return <li><Line icon="globe"><span>{item.value ? t("Juice Shop at {host}.", { host: item.value }) : t("Juice Shop, once its host name is set up.")}</span></Line></li>;
      case "threat-intelligence": return <li><Line icon="search"><span>{t("Microsoft's threat intelligence articles: nothing to build.")}</span></Line></li>;
      default: return <li><p className="tree-note">{tx(item.how)}</p></li>;
    }
  }
  return <ul className="tree">{sortedPlaybooks(view.playbooks).map(item => {
    const state = STATES[item.state];
    return <li key={item.name} className={item.state === "unavailable" ? "tree-off" : ""}>
      <div className="tree-line">
        {onPlaybook
          ? <button type="button" lang="en" className="tree-playbook" onClick={() => onPlaybook(item.name)}>{item.name}</button>
          : <strong lang="en" className="tree-playbook">{item.name}</strong>}
        <span className={`chip ${state.tone}`}><Icon name={state.icon} size={12} />{t(state.label)}</span>
        <AgentChips item={item} />
        {onPlaybook && <button type="button" className="link-button" onClick={() => onPlaybook(item.name)}>{t("How to run it")}</button>}
      </div>
      <ul>{input(item)}</ul>
    </li>;
  })}</ul>;
}
