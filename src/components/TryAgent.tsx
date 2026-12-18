import { useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Icon, openLink } from "../ui";
import type { AgentReply, LabProfile, PerceptionCost, StepRecord } from "../types";

/** Microsoft 365 Copilot, where Agents lists an agent published for you. */
export const COPILOT_URL = "https://m365.cloud.microsoft/chat";
export const TEAMS_URL = "https://teams.microsoft.com/";
/** Microsoft 365 admin center > Agents > Requests. */
export const AGENT_REQUESTS_URL = "https://admin.cloud.microsoft/?#/agents/all/requested";
/** The longest message the app sends (as the engine checks). */
export const MAX_MESSAGE = 2000;
const COST_LAG = "Cost Management data is usually 8 to 24 hours behind, and this month's figures can change until the invoice closes.";

export const agentName = (labId: string) => `e7lab-${labId}-helpdesk`;
export const publishedName = (labId: string) => `E7 Lab helpdesk ${labId}`;

/** One line of the conversation: what you asked, or the agent's answer (or why there is none). */
export interface Turn {
  who: "you" | "agent";
  text: string;
  reply?: AgentReply;
  error?: string;
}

/** Questions to start with; the weather one only when the agent has the weather tool. */
export function suggestions(weather: boolean): string[] {
  return [
    ...(weather ? ["What's the weather in Seoul right now?"] : []),
    "How do I reset my password?",
    "What can you help me with?",
  ];
}

const done = (steps: StepRecord[], id: string) => steps.some(step => step.stepId === id && step.state === "done");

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
  if (turn.who === "you") return <div className="chat-turn you"><span className="chat-who">You</span><p>{turn.text}</p></div>;
  const reply = turn.reply;
  return <div className={`chat-turn agent${turn.error ? " failed" : ""}`}>
    <span className="chat-who">{reply?.agent ?? "Agent"}</span>
    {reply?.tools.map((tool, index) => <details key={index} className={`chat-tool${tool.error ? " failed" : ""}`}>
      <summary><Icon name={tool.error ? "warning" : "connector"} size={13} />{tool.error ? `${tool.tool} failed` : `Used ${tool.tool}`}{tool.server ? ` (${tool.server} server, through Azure AI Gateway)` : ""}</summary>
      {tool.arguments && <p><strong>Asked:</strong> <code>{tool.arguments}</code></p>}
      {tool.error ? <p>{tool.error}</p> : <p><strong>Answered:</strong> <code>{tool.output}</code></p>}
    </details>)}
    {reply?.problems.map((problem, index) => <p key={index} className="chat-problem"><Icon name="warning" size={13} />{problem}</p>)}
    {turn.error ? <p className="chat-problem"><Icon name="warning" size={13} />{turn.error}</p> : <p>{turn.text}</p>}
  </div>;
}

/** Lab overview > Try the agent: chat with the lab's Foundry agent, and where else to find it. */
export function TryAgentPanel({ lab, signedIn, steps }: { lab: LabProfile; signedIn: boolean; steps: StepRecord[] }) {
  const state = agentState(lab, steps);
  const [turns, setTurns] = useState<Turn[]>([]);
  const [conversation, setConversation] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);

  async function send(text: string) {
    const message = text.trim();
    if (!message || busy) return;
    setBusy(true); setDraft("");
    setTurns(previous => [...previous, { who: "you", text: message }]);
    try {
      const reply = await invoke<AgentReply>("agent_chat", { labId: lab.labId, conversation, message });
      setConversation(reply.conversation);
      setTurns(previous => [...previous, { who: "agent", text: reply.text, reply }]);
    } catch (value) {
      setTurns(previous => [...previous, { who: "agent", text: "", error: String(value) }]);
    } finally {
      setBusy(false);
    }
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    void send(draft);
  }

  return <section className="panel form-panel try-agent">
    <div className="panel-title"><span className="brand-chip"><Icon name="agents" size={20} /></span><h2>Try the sample agent</h2></div>
    <p className="panel-copy">Chat with <code>{agentName(lab.labId)}</code>, the lab's Microsoft Foundry agent: an IT helpdesk with its own Entra agent identity. {state.weather
      ? "Ask about the weather to see it call the weather tool through Azure AI Gateway; the tool call shows under its answer."
      : lab.options?.mcpGateway ? "Once Hydrate has given it the weather tool, ask it about the weather." : "Turn on the MCP server lab option to give it a weather tool."} Each message uses a fraction of a cent of model tokens, billed to the lab's subscription.</p>
    {!state.built && <p className="guide-note" role="note">The agent is not built yet: Hydrate makes it (step Create a sample agent with its own Entra Agent ID).</p>}
    {turns.length > 0 && <div className="chat-log" aria-live="polite">
      {turns.map((turn, index) => <TurnView key={index} turn={turn} />)}
      {busy && <div className="chat-turn agent waiting"><span className="chat-who">{agentName(lab.labId)}</span><p><Icon name="refresh" size={13} spin />Thinking… a tool call can take up to half a minute.</p></div>}
    </div>}
    <form className="chat-form" onSubmit={submit}>
      <input value={draft} onChange={event => setDraft(event.target.value)} maxLength={MAX_MESSAGE} placeholder={state.weather ? "Ask about the weather, or about signing in and devices" : "Ask about signing in, devices or Microsoft 365"} aria-label="Message for the agent" disabled={!signedIn || !state.built || busy} />
      <button className="button primary" type="submit" disabled={!signedIn || !state.built || busy || !draft.trim()}><Icon name={busy ? "refresh" : "arrow"} size={14} spin={busy} />Send</button>
      {conversation && <button className="button ghost" type="button" onClick={() => { setTurns([]); setConversation(null); }} disabled={busy}>New conversation</button>}
    </form>
    {turns.length === 0 && state.built && <div className="form-actions chat-suggestions">
      {suggestions(state.weather).map(text => <button key={text} className="button small" type="button" onClick={() => void send(text)} disabled={!signedIn || busy}>{text}</button>)}
    </div>}
    <div className="chat-elsewhere">
      {state.published ? <>
        <p className="field-hint">{state.organization
          ? state.approved
            ? <>Also in Microsoft 365 Copilot and Teams for everyone in your organization, as <strong>{publishedName(lab.labId)}</strong>: Copilot &gt; Agents &gt; Built by your org.</>
            : <>Sent to your organization as <strong>{publishedName(lab.labId)}</strong>. It shows for everyone once you approve it in the Microsoft 365 admin center under Agents &gt; Requests.</>
          : <>Also in Microsoft 365 Copilot and Teams, only for you, as <strong>{publishedName(lab.labId)}</strong>: Copilot &gt; Agents, or Teams &gt; Apps. A new agent can take up to an hour to show there.</>}</p>
        <div className="form-actions">
          <button className="button small" type="button" onClick={() => void openLink(COPILOT_URL)}><Icon name="external" size={13} />Open Microsoft 365 Copilot</button>
          <button className="button small" type="button" onClick={() => void openLink(TEAMS_URL)}><Icon name="external" size={13} />Open Teams</button>
          {state.organization && !state.approved && <button className="button small" type="button" onClick={() => void openLink(AGENT_REQUESTS_URL)}><Icon name="external" size={13} />Approve it (Agents &gt; Requests)</button>}
        </div>
      </> : state.built && <p className="field-hint">Hydrate also publishes it to Teams and Microsoft 365 Copilot (step Publish the sample agent to Teams and Microsoft 365 Copilot).</p>}
    </div>
  </section>;
}

const money = (amount: number, currency: string) => `${amount.toFixed(2)} ${currency}`;

export function CostView({ cost }: { cost: PerceptionCost }) {
  if (cost.state !== "on") return <p className="panel-copy" role="status">{cost.summary}</p>;
  return <div role="status">
    <div className="cost-figure"><strong>{money(cost.perception, cost.currency)}</strong><span>Perception, {cost.found ? "this month so far" : "no charge in the data yet"}</span></div>
    <p className="panel-copy">{cost.summary} Other charges in the same resource group: {money(cost.other, cost.currency)}.</p>
    {cost.lines.length > 0 && <ul className="cost-lines">
      {cost.lines.map((line, index) => <li key={index} className={line.perception ? "perception" : ""}>
        <span>{money(line.amount, cost.currency)}</span><span>{line.service || "Other"}{line.perception ? " (Perception)" : ""}</span><code>{line.resource.split("/").pop()}</code>
      </li>)}
    </ul>}
    <p className="field-hint">{COST_LAG}</p>
  </div>;
}

/** Lab overview > Perception cost this month: read from Cost Management, never changed. */
export function PerceptionCostPanel({ lab, signedIn }: { lab: LabProfile; signedIn: boolean }) {
  const [cost, setCost] = useState<PerceptionCost | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function check() {
    setBusy(true); setFailed(null);
    try { setCost(await invoke<PerceptionCost>("perception_cost", { labId: lab.labId })); } catch (value) { setCost(null); setFailed(String(value)); } finally { setBusy(false); }
  }

  return <section className="panel form-panel">
    <div className="panel-title"><span className="brand-chip"><Icon name="billing" size={20} /></span><h2>Perception cost this month</h2></div>
    <p className="panel-copy">Read from Cost Management in the resource group where Perception pay-as-you-go bills. The Defender portal's Cost &amp; usage page reads the billing account, which Microsoft's internal billing accounts refuse; the resource group's costs can be read wherever your account may read that group. This only reads: it changes nothing of Perception's billing.</p>
    {cost && <CostView cost={cost} />}
    {failed && <p className="guide-note" role="alert">{failed}</p>}
    <div className="form-actions">
      <button className="button" type="button" onClick={() => void check()} disabled={!signedIn || busy}><Icon name={busy ? "refresh" : "billing"} size={14} spin={busy} />{cost ? "Check again" : "Check Perception cost"}</button>
      {cost?.portalUrl && <button className="button ghost" type="button" onClick={() => void openLink(cost.portalUrl)}><Icon name="external" size={14} />Open Cost analysis</button>}
    </div>
  </section>;
}
