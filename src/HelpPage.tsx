/** Technical help: what the lab's products and Perception's agents are, in short. It runs nothing and needs no lab. */

import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { BrandIcon } from "./brand/icons";
import { AGENT_GLYPHS, TEAMS } from "./components/AgentChip";
import { KeyText } from "./components/KeyText";
import { BrandChip, Heading } from "./components/PageParts";
import { AGENTS, CASES, GROUPS, LANES, LEARN, PERCEPTION_LINKS, PLAYS, PRODUCTS, SCOPES, type Link, type Team } from "./help/content";
import { entries, find, searchWords, snippet, type Tab } from "./help/search";
import { mark, t, useLang } from "./i18n";
import type { Page } from "./lab-view";
import { menuItem } from "./menu";
import { scrollBehavior } from "./scroll";
import { Icon, openLink } from "./ui";

/** Where the page stands; `n` counts the jumps, so a second jump to the same item shows it again. */
interface At { tab: Tab; id?: string; n: number }
type Jump = (tab: Tab, id?: string) => void;
interface Leave { reachable: Set<Page>; onGo: (page: Page) => void; onPlaybook: (name: string) => void }

const TABS: { id: Tab; name: string; count?: number }[] = [
  { id: "overview", name: mark("Overview of the technologies") },
  { id: "products", name: mark("Products"), count: PRODUCTS.length },
  { id: "agents", name: mark("Perception agents"), count: AGENTS.length },
  { id: "playbooks", name: mark("Playbooks"), count: PLAYS.length },
  { id: "cases", name: mark("Use cases"), count: CASES.length },
];
const TEAM_DOES: Record<Team, string> = {
  red: mark("Looks for weak spots the way an attacker would, before an attacker finds them."),
  blue: mark("Detects, sorts and investigates threats."),
  green: mark("Fixes weak spots and makes the environment harder to attack."),
};
const SETUP_STEPS = [
  mark("Turn on pay-as-you-go billing for Perception."),
  mark("Turn on Defender unified RBAC, which decides who may see what in Defender."),
  mark("Choose the agents and set them up in the Defender portal."),
  mark("Give the agents that need it more access, such as the Recon Agent."),
];
const EXAMPLES = mark("Try a product name or one short word, such as MDI, alert or WAF.");

const agentOf = (name: string) => AGENTS.find(agent => agent.name === name)!;
/** Less motion was asked for in the system's settings. */
const calm = () => typeof window !== "undefined" && !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
const order = (values: Record<string, number>) => values as CSSProperties;

function Tile({ name, size = "" }: { name: string; size?: "" | "mid" | "big" }) {
  const Glyph = AGENT_GLYPHS[name];
  return <span className={`agent-tile team-${agentOf(name).team} ${size}`} aria-hidden="true"><Glyph className="glyph" /></span>;
}

const Preview = () => <span className="help-preview">{t("Preview")}</span>;

function References({ links, onError }: { links: Link[]; onError: (value: unknown) => void }) {
  return <div className="help-refs"><span>{t("References")}</span>{links.map(([name, path]) =>
    <button key={path} type="button" className="link-button" lang="en" title={LEARN + path} onClick={() => openLink(LEARN + path).catch(onError)}>{name}<Icon name="external" size={12} /></button>)}</div>;
}

function Facts({ rows }: { rows: [string, ReactNode][] }) {
  return <dl className="help-facts">{rows.map(([name, value]) => <div key={name}><dt>{name}</dt>{typeof value === "string" ? <KeyText as="dd">{value}</KeyText> : <dd>{value}</dd>}</div>)}</dl>;
}

const Example = ({ title, text }: { title: string; text: string }) => <div className="help-example"><strong>{title}</strong><KeyText>{text}</KeyText></div>;

/** Opens a page of the app, or says what it waits for. */
function OpenPage({ page, leave, onOpen }: { page: Page; leave: Leave; onOpen?: () => void }) {
  const open = leave.reachable.has(page);
  return <button type="button" className="button small" disabled={!open} title={open ? undefined : t("Opens once a lab's options are saved.")} onClick={onOpen ?? (() => leave.onGo(page))}>
    {t("Open {page}", { page: t(menuItem(page)!.name) })}<Icon name="arrow" size={13} /></button>;
}

const PlayPause = ({ paused, onChange }: { paused: boolean; onChange: (paused: boolean) => void }) =>
  <button type="button" className="button small" onClick={() => onChange(!paused)}>{paused && <Icon name="play" size={13} />}{paused ? t("Play") : t("Pause")}</button>;

const LANE_MS = 4500;

function OverviewTab({ jump }: { jump: Jump }) {
  const [paused, setPaused] = useState(calm);
  const [lane, setLane] = useState(0);
  useEffect(() => {
    if (paused) return;
    const timer = setInterval(() => setLane(now => (now + 1) % LANES.length), LANE_MS);
    return () => clearInterval(timer);
  }, [paused]);
  return <>
    <section className="panel help-box">
      <div className="help-bar"><h2>{t("What do Perception's agents read?")}</h2><PlayPause paused={paused} onChange={setPaused} /></div>
      <p>{t("The agents do not all start from alerts. Each row stands on its own: what is read, which agents read it, what they give you and what you decide.")}</p>
      <div className={`help-lanes ${paused ? "paused" : ""}`}>
        <div className="help-lane-names" aria-hidden="true"><span>{t("What is read")}</span><span>{t("Which agents")}</span><span>{t("What you get")}</span><span>{t("What you decide")}</span></div>
        {LANES.map((item, index) => <div key={item.id} className={`help-lane ${index === lane ? "on" : ""}`} onMouseEnter={() => { if (!paused) setLane(index); }}>
          <div className="cell"><Icon name={item.icon} size={18} /><div><strong>{t(item.title)}</strong><small>{t(item.reads)}</small></div></div>
          <div className="cell agents">{item.agents.map(name => <button key={name} type="button" lang="en" onClick={() => jump("agents", name)}><Tile name={name} />{name}</button>)}</div>
          <div className="cell">{t(item.out)}</div>
          <div className="cell you"><Icon name="user" size={16} /><span>{t(item.you)}</span></div>
        </div>)}
      </div>
    </section>
    <section className="panel help-box">
      <h2>{t("The products in this lab")}</h2>
      <p>{t("Choose a product to read what it does, what it sees and what the lab sets up.")}</p>
      <div className="help-groups">{GROUPS.map(group => <div key={group.id}><h3>{t(group.name)}</h3>
        <ul>{PRODUCTS.filter(item => item.group === group.id).map(item => <li key={item.id}><button type="button" onClick={() => jump("products", item.id)}>
          {item.brand ? <BrandIcon name={item.brand} size={18} /> : <Icon name={item.icon} size={18} />}<span><strong lang="en">{item.name}</strong><small>{t(item.what)}</small></span></button></li>)}</ul></div>)}</div>
    </section>
  </>;
}

function ProductsTab({ at, onError }: { at: At; onError: (value: unknown) => void }) {
  return <>{GROUPS.map(group => <section key={group.id} className="help-group"><h2>{t(group.name)}</h2>
    <div className="help-cards">{PRODUCTS.filter(item => item.group === group.id).map(item => <article key={at.id === item.id ? `${item.id} ${at.n}` : item.id} id={`help-${item.id}`} className={`panel help-card ${at.id === item.id ? "hit" : ""}`}>
      <header><BrandChip brand={item.brand} icon={item.icon} /><div><h3 lang="en">{item.name}{!item.name.includes(item.short) && ` (${item.short})`}</h3><p>{t(item.what)}</p></div></header>
      <KeyText>{t(item.more)}</KeyText>
      <Facts rows={[[t("What it sees"), t(item.sees)], [t("In this lab"), t(item.lab)]]} />
      <Example title={t("Example")} text={t(item.example)} />
      <References links={item.links} onError={onError} />
    </article>)}</div></section>)}</>;
}

function AgentsTab({ at, jump, onError }: { at: At; jump: Jump; onError: (value: unknown) => void }) {
  const [scope, setScope] = useState<string | null>(null);
  const [name, setName] = useState(at.id ?? AGENTS[0].name);
  const [paused, setPaused] = useState(calm);
  const detail = useRef<HTMLElement>(null);
  const agent = agentOf(name);
  const choose = (next: string) => {
    setName(next);
    setTimeout(() => detail.current?.scrollIntoView({ block: "nearest", behavior: scrollBehavior() }));
  };
  return <>
    <section className="panel help-box">
      <h2>{t("What is Microsoft Perception?")}</h2>
      <p>{t("Perception is a set of AI agents for security work, used in the Defender portal. Each agent has one job, its own identity in Microsoft Entra and its own permissions, so it can read only what it was given access to. A playbook is a fixed order of work made by Microsoft: you choose the input, the agents do the work and you decide on the result.")}</p>
      <div className="help-teams">{(Object.keys(TEAMS) as Team[]).map(team => <div key={team}><b><span className={`agent-tile team-${team}`} aria-hidden="true" />{t(TEAMS[team].label)}<small>{AGENTS.filter(item => item.team === team).length}</small></b><span>{t(TEAM_DOES[team])}</span></div>)}</div>
      <p className="field-hint">{t("Microsoft Learn puts seven of the agents in a team. For the other five, the team is the tile colour in the Defender portal.")}</p>
      <h3>{t("How to set it up")}</h3>
      <ol className="help-steps">{SETUP_STEPS.map(step => <li key={step}>{t(step)}</li>)}</ol>
      <KeyText className="field-hint">{t("Hydrate guides you through these steps and gives the extra access itself.")}</KeyText>
      <References links={PERCEPTION_LINKS} onError={onError} />
    </section>
    <section className="panel help-box">
      <h2>{t("Which agent reads what?")}</h2>
      <p>{t("A dot marks the main thing an agent works on. Choose a column to keep only the agents that read it, or an agent to read more below.")}</p>
      <div className="help-scroll"><table className="help-matrix">
        <thead><tr><th scope="col">{t("Agent")}</th>{SCOPES.map(item => <th key={item.id} scope="col"><button type="button" title={t(item.about)} aria-pressed={scope === item.id} onClick={() => setScope(scope === item.id ? null : item.id)}>{t(item.name)}</button></th>)}</tr></thead>
        <tbody>{AGENTS.filter(item => !scope || item.scope.includes(scope)).map(item => <tr key={item.name} className={item.name === name ? "selected" : ""}>
          <th scope="row"><button type="button" onClick={() => choose(item.name)}><Tile name={item.name} size="mid" /><span lang="en">{item.name}</span>{item.preview && <Preview />}</button></th>
          {SCOPES.map(column => { const yes = item.scope.includes(column.id); return <td key={column.id}><i className={yes ? "yes" : ""} role="img" aria-label={yes ? t("{scope}: yes", { scope: t(column.name) }) : t("{scope}: no", { scope: t(column.name) })} /></td>; })}</tr>)}</tbody>
      </table></div>
    </section>
    <section ref={detail} key={`${name} ${at.n}`} id="help-agent" className={`panel help-detail ${at.id === name ? "hit" : ""}`}>
      <header><Tile name={name} size="big" /><div><h2><span lang="en">{name}</span><span className="help-team">{t(TEAMS[agent.team].label)}</span>{agent.preview && <Preview />}</h2><p>{t(agent.goal)}</p></div></header>
      <KeyText>{t(agent.more)}</KeyText>
      <div className="help-bar"><h3>{t("How it runs")}</h3><PlayPause paused={paused} onChange={setPaused} /></div>
      <ol className={`help-run ${paused ? "paused" : ""}`} style={order({ "--n": agent.run.length })}>{agent.run.map((step, index) => <li key={step} style={order({ "--i": index })}>{t(step)}</li>)}</ol>
      <Facts rows={[
        [t("Starts"), t(agent.start)], [t("Reads"), t(agent.signal)], [t("Limits"), t(agent.limit)], [t("Changes"), t(agent.change)], [t("Setup"), t(agent.setup)],
        [t("Playbooks"), <span className="help-chips">{PLAYS.filter(play => play.agents.includes(name)).map(play => <button key={play.name} type="button" className="chip" lang="en" onClick={() => jump("playbooks", play.name)}>{play.name}</button>)}</span>],
      ]} />
      <Example title={t("Example")} text={t(agent.example)} />
      <References links={agent.links} onError={onError} />
    </section>
  </>;
}

const PLAYBOOK_LIST: Link = PERCEPTION_LINKS[1];

function PlaybooksTab({ at, jump, leave, onError }: { at: At; jump: Jump; leave: Leave; onError: (value: unknown) => void }) {
  const [who, setWho] = useState<string | null>(null);
  const [name, setName] = useState(at.id ?? PLAYS[0].name);
  const [paused, setPaused] = useState(calm);
  const shown = PLAYS.filter(play => !who || play.agents.includes(who));
  const play = PLAYS.find(item => item.name === name)!;
  const boxes = play.agents.length + 3;
  const filter = (agent: string | null) => {
    setWho(agent);
    if (agent && !play.agents.includes(agent)) setName(PLAYS.find(item => item.agents.includes(agent))!.name);
  };
  // Learn's list of playbooks leaves some out: the pages of their agents describe those.
  const links = [PLAYBOOK_LIST, ...play.agents.map(agent => agentOf(agent).links[0])];
  return <>
    <section className="panel help-box">
      <h2>{t("Which agent works in which playbook?")}</h2>
      <p>{t("Choose an agent to keep only the playbooks it works in.")}</p>
      <div className="help-chips"><button type="button" className="chip" aria-pressed={!who} onClick={() => filter(null)}>{t("All {count}", { count: PLAYS.length })}</button>
        {AGENTS.map(agent => <button key={agent.name} type="button" className="chip" aria-pressed={who === agent.name} onClick={() => filter(agent.name)}><Tile name={agent.name} /><span lang="en">{agent.name}</span> {PLAYS.filter(item => item.agents.includes(agent.name)).length}</button>)}</div>
    </section>
    <div className="help-plays">
      <ul className="panel help-list">{shown.map(item => <li key={item.name}><button type="button" aria-current={item.name === name} onClick={() => setName(item.name)}><span lang="en">{item.name}</span><span className="tiles">{item.agents.map(agent => <Tile key={agent} name={agent} />)}</span></button></li>)}</ul>
      <section key={`${name} ${at.n}`} className="panel help-detail">
        <header><div><h2><span lang="en">{play.name}</span>{play.preview && <Preview />}</h2><p>{t(play.about)}</p></div><PlayPause paused={paused} onChange={setPaused} /></header>
        <ol className={`help-run ${boxes > 4 ? "long" : ""} ${paused ? "paused" : ""}`} style={order({ "--n": boxes })}>
          <li style={order({ "--i": 0 })}><small>{t("You give")}</small>{t(play.input)}</li>
          {play.agents.map((agent, index) => <li key={agent} style={order({ "--i": index + 1 })}><Tile name={agent} size="mid" /><button type="button" className="link-button" lang="en" onClick={() => jump("agents", agent)}>{agent}</button></li>)}
          <li style={order({ "--i": boxes - 2 })}><small>{t("You get")}</small>{t(play.out)}</li>
          <li className="you" style={order({ "--i": boxes - 1 })}><small>{t("You do")}</small>{t(play.human)}</li>
        </ol>
        <Facts rows={[[t("When to use it"), t(play.when)]]} />
        <Example title={t("Try it in the lab")} text={t(play.example)} />
        <div className="help-bar"><KeyText as="span" className="field-hint">{play.missing ? t("Start it in the Defender portal. The app's Perception playbooks page does not list it.") : play.portal ? t("Start it in the Defender portal.") : ""}</KeyText>
          {!play.missing && <OpenPage page="playbooks" leave={leave} onOpen={() => leave.onPlaybook(play.name)} />}</div>
        <References links={links} onError={onError} />
      </section>
    </div>
  </>;
}

/** What a use case uses: a product, an agent or a playbook, by its id or name. */
function Used({ id, jump }: { id: string; jump: Jump }) {
  const product = PRODUCTS.find(item => item.id === id);
  if (product) return <button type="button" className="chip" lang="en" onClick={() => jump("products", id)}>{product.name}</button>;
  const agent = AGENTS.some(item => item.name === id);
  return <button type="button" className="chip" lang="en" onClick={() => jump(agent ? "agents" : "playbooks", id)}>{agent && <Tile name={id} />}{id}</button>;
}

/** Where to read on: the references of the products and agents a use case names. */
function caseLinks(uses: string[]): Link[] {
  const all = uses.flatMap(id => (PRODUCTS.find(item => item.id === id) ?? AGENTS.find(item => item.name === id))?.links.slice(0, 1) ?? []);
  return all.filter((link, index) => all.findIndex(other => other[1] === link[1]) === index);
}

function CasesTab({ at, jump, leave, onError }: { at: At; jump: Jump; leave: Leave; onError: (value: unknown) => void }) {
  return <>
    <p className="help-lead">{t("Small stories to try with this lab. Each says why, what to do and what to expect.")}</p>
    <div className="help-cards">{CASES.map(item => <article key={at.id === item.id ? `${item.id} ${at.n}` : item.id} id={`help-${item.id}`} className={`panel help-card ${at.id === item.id ? "hit" : ""}`}>
      <header><span className="brand-chip"><Icon name={item.icon} size={20} /></span><div><h3>{t(item.title)}</h3></div></header>
      <p>{t(item.goal)}</p>
      <ol className="help-steps">{item.steps.map(step => <KeyText key={step} as="li">{t(step)}</KeyText>)}</ol>
      <Example title={t("What you see")} text={t(item.result)} />
      <div className="help-uses"><span>{t("Uses")}</span><span className="help-chips">{item.uses.map(id => <Used key={id} id={id} jump={jump} />)}</span></div>
      <div><OpenPage page={item.page} leave={leave} /></div>
      <References links={caseLinks(item.uses)} onError={onError} />
    </article>)}</div>
  </>;
}

function Marked({ text, words }: { text: string; words: string[] }) {
  const parts = text.split(new RegExp(`(${words.map(word => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|")})`, "gi"));
  return <>{parts.map((part, index) => index % 2 ? <mark key={index}>{part}</mark> : part)}</>;
}

function Results({ query, jump }: { query: string; jump: Jump }) {
  const lang = useLang();
  // Listed again when the language changes: the search reads what the page shows.
  const all = useMemo(entries, [lang]);
  const found = find(all, query);
  const words = searchWords(query);
  if (!found.length) return <div className="panel help-box" role="status"><strong>{t("Nothing found for \"{query}\".", { query: query.trim() })}</strong><p>{t(EXAMPLES)}</p></div>;
  return <>
    <p className="field-hint help-count" role="status">{t("{count} found", { count: found.length })}</p>
    <ul className="panel help-results">{found.map(entry => { const more = snippet(entry, query); return <li key={`${entry.tab} ${entry.id}`}><button type="button" onClick={() => jump(entry.tab, entry.id)}>
      <span className="name"><strong><Marked text={entry.title} words={words} /></strong><small>{entry.kind}</small></span>
      <span><Marked text={entry.line} words={words} /></span>{more && <span><Marked text={more} words={words} /></span>}</button></li>; })}</ul>
  </>;
}

export function HelpPage({ onError, start = "overview", ...leave }: Leave & { onError: (value: unknown) => void; start?: Tab }) {
  const [at, setAt] = useState<At>({ tab: start, n: 0 });
  const [query, setQuery] = useState("");
  const tabs = useRef<HTMLDivElement>(null);
  const jump: Jump = (tab, id) => { setQuery(""); setAt(now => ({ tab, id, n: now.n + 1 })); };
  useEffect(() => {
    if (!at.n) return;
    const target = at.id && document.getElementById(at.tab === "agents" ? "help-agent" : `help-${at.id}`);
    if (target) target.scrollIntoView({ block: "start" }); else tabs.current?.scrollIntoView({ block: "nearest" });
  }, [at]);
  return <div className="help">
    <Heading kicker={t("Help")} title={t("What this lab's technologies are, and how Perception works")} text={t("What each product and each Perception agent in this lab does, what it reads and what it changes, with examples from the lab.")} />
    <div className="help-search"><Icon name="search" size={20} /><input type="text" value={query} onChange={event => setQuery(event.target.value)} onKeyDown={event => { if (event.key === "Escape") setQuery(""); }}
      placeholder={t("Search products, agents, playbooks and use cases")} aria-label={t("Search the help")} />
      {query && <button type="button" onClick={() => setQuery("")} aria-label={t("Clear the search")}><Icon name="cross" size={18} /></button>}</div>
    {searchWords(query).length > 0 ? <Results query={query} jump={jump} /> : <>
      <div className="help-tabs" ref={tabs} role="group" aria-label={t("Help")}>{TABS.map(tab => <button key={tab.id} type="button" aria-pressed={at.tab === tab.id} onClick={() => jump(tab.id)}>{t(tab.name)}{tab.count && <small>{tab.count}</small>}</button>)}</div>
      {at.tab === "overview" && <OverviewTab jump={jump} />}
      {at.tab === "products" && <ProductsTab at={at} onError={onError} />}
      {at.tab === "agents" && <AgentsTab key={`agents ${at.n}`} at={at} jump={jump} onError={onError} />}
      {at.tab === "playbooks" && <PlaybooksTab key={`playbooks ${at.n}`} at={at} jump={jump} leave={leave} onError={onError} />}
      {at.tab === "cases" && <CasesTab at={at} jump={jump} leave={leave} onError={onError} />}
    </>}
    <footer className="help-checked">{t("Checked against Microsoft Learn on 27 December 2026. Preview features can change.")}</footer>
  </div>;
}
