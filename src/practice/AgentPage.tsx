import { useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { T, t, tx } from "../i18n";
import { named } from "../naming";
import { Icon, engineError, openLink } from "../ui";
import { KeyText } from "../components/KeyText";
import { FOUNDRY_URL } from "../lab-links";
import { useLabStatus } from "../lab-reads";
import { NeedSignIn, ReadProblem } from "../components/PageParts";
import { OptionOff, Part, PracticeHeading, Row, StateChip, type PracticeProps } from "../components/Practice";
import { stepDone as done, type PracticeState } from "./states";
import type { AgentReply, LabProfile, StepRecord } from "../types";

/** Microsoft 365 Copilot, where Agents lists an agent published for you. */
export const COPILOT_URL = "https://m365.cloud.microsoft/chat";
export const TEAMS_URL = "https://teams.microsoft.com/";
/** Microsoft 365 admin center > Agents > Requests. */
export const AGENT_REQUESTS_URL = "https://admin.cloud.microsoft/?#/agents/all/requested";
/** The longest message the app sends (as the engine checks). */
export const MAX_MESSAGE = 2000;

export const agentName = (labId: string) => named(labId, `me7lab-${labId}-helpdesk`);
export const publishedName = (labId: string) => named(labId, `ME7 Lab helpdesk ${labId}`);

/** One line of the conversation: what you asked, or the agent's answer (or why there is none). */
export interface Turn {
  who: "you" | "agent";
  text: string;
  reply?: AgentReply;
  error?: string;
}

interface Talk { turns: Turn[]; conversation: string | null; busy: boolean }
const NO_TALK: Talk = { turns: [], conversation: null, busy: false };

/** The chat with one lab's agent. */
export type AgentChat = Talk & { send: (message: string) => Promise<void>; restart: () => void };

/** Each lab's chat, kept by App: an answer can take half a minute, and is there when you come back to the page. */
export function useAgentChats(): (labId: string) => AgentChat {
  const [talks, setTalks] = useState<Record<string, Talk>>({});
  return labId => {
    const talk = talks[labId] ?? NO_TALK;
    const change = (next: (talk: Talk) => Talk) => setTalks(all => ({ ...all, [labId]: next(all[labId] ?? NO_TALK) }));
    const said = (turn: Turn, rest: Partial<Talk>) => change(before => ({ ...before, ...rest, turns: [...before.turns, turn] }));
    return {
      ...talk,
      send: async message => {
        said({ who: "you", text: message }, { busy: true });
        try {
          const reply = await invoke<AgentReply>("agent_chat", { labId, conversation: talk.conversation, message });
          said({ who: "agent", text: reply.text, reply }, { busy: false, conversation: reply.conversation });
        } catch (value) {
          said({ who: "agent", text: "", error: engineError(value) }, { busy: false });
        }
      },
      restart: () => change(() => NO_TALK),
    };
  };
}

/** Questions to start with; the weather one only when the agent has the weather tool. */
export function suggestions(weather: boolean): string[] {
  return [
    ...(weather ? [t("What's the weather in Seoul right now?")] : []),
    t("How do I reset my password?"),
    t("What can you help me with?"),
  ];
}

/** Where the agent stands: built, has the weather tool, published, and for whom. */
export function agentState(lab: LabProfile, steps: StepRecord[]) {
  return {
    built: done(steps, "foundry-agent"),
    weather: !!lab.options?.mcpGateway && done(steps, "mcp-agent-tool"),
    published: done(steps, "agent-publish"),
    organization: !!lab.options?.agentOrgShare,
    approved: done(steps, "agent-approval"),
  };
}

export function TurnView({ turn }: { turn: Turn }) {
  if (turn.who === "you") return <div className="chat-turn you"><span className="chat-who">{t("You")}</span><p>{turn.text}</p></div>;
  const reply = turn.reply;
  return <div className={`chat-turn agent${turn.error ? " failed" : ""}`}>
    <span className="chat-who">{reply?.agent ?? t("Agent")}</span>
    {reply?.tools.map((tool, index) => <details key={index} className={`chat-tool${tool.error ? " failed" : ""}`}>
      <summary><Icon name={tool.error ? "warning" : "connector"} size={13} />{tool.error ? t("{tool} failed", { tool: tool.tool }) : t("Used {tool}", { tool: tool.tool })}{tool.server ? " " + t("({server} server, through Azure AI Gateway)", { server: tool.server }) : ""}</summary>
      {tool.arguments && <p><T text="{label} {value}" label={<strong>{t("Asked:")}</strong>} value={<code>{tool.arguments}</code>} /></p>}
      {tool.error ? <p>{tx(tool.error)}</p> : <p><T text="{label} {value}" label={<strong>{t("Answered:")}</strong>} value={<code>{tool.output}</code>} /></p>}
    </details>)}
    {reply?.problems.map((problem, index) => <p key={index} className="chat-problem"><Icon name="warning" size={13} />{tx(problem)}</p>)}
    {turn.error ? <p className="chat-problem"><Icon name="warning" size={13} />{tx(turn.error)}</p> : <p>{turn.text}</p>}
  </div>;
}

const chip = (ready: boolean, text: string): PracticeState => ({ tone: ready ? "ok" : "turn", text });

/** Try the lab > Agent chat: what the sample agent has, a chat with it, and where else to find it. */
export function AgentPage({ lab, signedIn, operation, chat, onConnect, onOptions, onError }: PracticeProps & { chat: AgentChat }) {
  const { status, problem, read } = useLabStatus(lab, operation);
  return <>
    <PracticeHeading practice="agent" text={t("Chat with the lab's Microsoft Foundry agent: an IT helpdesk with its own Entra agent identity.")} />
    {!signedIn && <NeedSignIn onGo={onConnect} />}
    {problem && <ReadProblem text={tx(problem)} onAgain={() => void read()} />}
    {status && <AgentPractice lab={lab} signedIn={signedIn} steps={status.steps} agent={status.agentName} chat={chat} onOptions={onOptions} onError={onError} />}
  </>;
}

/** The page's three parts, for the steps the lab's record holds. */
export function AgentPractice({ lab, signedIn, steps, agent = agentName(lab.labId), chat, onOptions, onError }: { lab: LabProfile; signedIn: boolean; steps: StepRecord[]; agent?: string; chat: AgentChat; onOptions: () => void; onError: (value: unknown) => void }) {
  const state = agentState(lab, steps);
  const name = <strong>{publishedName(lab.labId)}</strong>;
  return <>
    <Part name="ready">
      <Row title={t("Sample agent")} text={state.built ? <code>{agent}</code> : t("The agent is not built yet: Hydrate makes it (step Create a sample agent with its own Entra Agent ID).")}>
        <StateChip state={chip(state.built, state.built ? t("Ready") : t("Not built yet"))} /></Row>
      {lab.options?.mcpGateway
        ? <Row title={t("Weather tool")} text={t("An MCP server the agent calls through Azure AI Gateway.")}><StateChip state={chip(state.weather, state.weather ? t("Ready") : t("Not built yet"))} /></Row>
        : <OptionOff text={t("Turn on the MCP server lab option to give it a weather tool.")} onOptions={onOptions} />}
      <Row title={t("Microsoft 365 Copilot and Teams")} text={state.published ? name : t("Hydrate also publishes it to Teams and Microsoft 365 Copilot (step Publish the sample agent to Teams and Microsoft 365 Copilot).")}>
        <StateChip state={chip(state.published && (!state.organization || state.approved), !state.published ? t("Not published yet") : state.organization && !state.approved ? t("Waits for your approval") : t("Ready"))} /></Row>
    </Part>
    <Part name="try" className="try-agent"><Chat lab={lab} signedIn={signedIn} state={state} agent={agent} chat={chat} /></Part>
    <Part name="results">
      <KeyText className="panel-copy">{t("In Foundry, open the lab's project and the agent to see its instructions, its model and its tools.")}</KeyText>
      {state.published && <KeyText className="panel-copy">{state.organization
        ? state.approved
          ? <T text="Also in Microsoft 365 Copilot and Teams for everyone in your organization, as {name}: Copilot > Agents > Built by your org." name={name} />
          : <T text="Sent to your organization as {name}. It shows for everyone once you approve it in the Microsoft 365 admin center under Agents > Requests." name={name} />
        : <T text="Also in Microsoft 365 Copilot and Teams, only for you, as {name}: Copilot > Agents, or Teams > Apps. A new agent can take up to an hour to show there." name={name} />}</KeyText>}
      <div className="form-actions">
        <button className="button ghost" type="button" onClick={() => openLink(FOUNDRY_URL).catch(onError)}>{t("Open Foundry")}<Icon name="external" size={13} /></button>
        {state.published && <>
          <button className="button ghost" type="button" onClick={() => openLink(COPILOT_URL).catch(onError)}>{t("Open Microsoft 365 Copilot")}<Icon name="external" size={13} /></button>
          <button className="button ghost" type="button" onClick={() => openLink(TEAMS_URL).catch(onError)}>{t("Open Teams")}<Icon name="external" size={13} /></button>
          {state.organization && !state.approved && <button className="button" type="button" onClick={() => openLink(AGENT_REQUESTS_URL).catch(onError)}>{t("Approve it (Agents > Requests)")}<Icon name="external" size={13} /></button>}
        </>}
      </div>
      <KeyText as="span" className="field-hint">{t("There is nothing to undo: a chat changes nothing in the lab.")}</KeyText>
    </Part>
  </>;
}

function Chat({ lab, signedIn, state, agent, chat }: { lab: LabProfile; signedIn: boolean; state: ReturnType<typeof agentState>; agent: string; chat: AgentChat }) {
  const { turns, busy } = chat;
  const [draft, setDraft] = useState("");

  async function send(text: string) {
    if (!text.trim() || busy) return;
    setDraft("");
    await chat.send(text.trim());
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    void send(draft);
  }

  return <>
    <KeyText className="panel-copy">{state.weather
      ? t("Ask about the weather to see it call the weather tool through Azure AI Gateway; the tool call shows under its answer.")
      : lab.options?.mcpGateway ? t("Once Hydrate has given it the weather tool, ask it about the weather.") : t("Ask it about passwords, devices or Microsoft 365.")} {t("Each message uses a fraction of a cent of model tokens, billed to the lab's subscription.")}</KeyText>
    {turns.length > 0 && <div className="chat-log" aria-live="polite">
      {turns.map((turn, index) => <TurnView key={index} turn={turn} />)}
      {busy && <div className="chat-turn agent waiting"><span className="chat-who">{agent}</span><p className="working-now"><Icon name="refresh" size={16} spin />{t("Thinking… a tool call can take up to half a minute.")}</p></div>}
    </div>}
    <form className="chat-form" onSubmit={submit}>
      <input value={draft} onChange={event => setDraft(event.target.value)} maxLength={MAX_MESSAGE} placeholder={state.weather ? t("Ask about the weather, or about signing in and devices") : t("Ask about signing in, devices or Microsoft 365")} aria-label={t("Message for the agent")} disabled={!signedIn || !state.built} readOnly={busy} />
      <button className="button primary" type="submit" disabled={!signedIn || !state.built || busy || !draft.trim()}><Icon name={busy ? "refresh" : "arrow"} size={14} spin={busy} />{t("Send")}</button>
      {turns.length > 0 && <button className="button ghost" type="button" onClick={chat.restart} disabled={busy}>{t("New conversation")}</button>}
    </form>
    {turns.length === 0 && state.built && <div className="form-actions chat-suggestions">
      {suggestions(state.weather).map(text => <button key={text} className="button small" type="button" onClick={() => void send(text)} disabled={!signedIn || busy}>{text}</button>)}
    </div>}
  </>;
}
