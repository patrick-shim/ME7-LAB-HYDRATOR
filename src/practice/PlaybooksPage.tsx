import { useCallback, useEffect, useRef, useState } from "react";
import { scrollBehavior } from "../scroll";
import { t, T, tx } from "../i18n";
import { Icon, openLink, useCopy } from "../ui";
import { KeyText } from "../components/KeyText";
import { useScenario } from "../lab-reads";
import { DEFENDER_URL } from "../lab-links";
import { AgentChips, TeamLegend } from "../components/AgentChip";
import { NeedSignIn, ReadProblem } from "../components/PageParts";
import { OptionOff, Part, PracticeHeading, Row, StateChip, type PracticeProps } from "../components/Practice";
import { ScenarioTree } from "../components/ScenarioTree";
import { STATES, playbookId, sortedPlaybooks } from "../components/scenario-states";
import type { PlaybookRuns } from "../playbook-runs";
import { PlaybookStart, type Starting } from "./PlaybookStart";
import { practiceState } from "./states";
import type { Playbook, ScenarioView } from "../types";

/** Try the lab > Perception playbooks: which can run now, what to give each, and where its results show. */
export function PlaybooksPage({ lab, signedIn, operation, locked, why, runs, focus, onFocused, onConnect, onOptions, onError }: PracticeProps & {
  runs: PlaybookRuns;
  /** A playbook chosen in Hydrate's tree, to show once the page opens. */
  focus?: string | null;
  onFocused?: () => void;
}) {
  const { view, problem, read } = useScenario(lab, operation);
  // The playbook row to bring into view and highlight for a moment.
  const [shown, setShown] = useState<{ name: string; at: number } | null>(() => focus ? { name: focus, at: Date.now() } : null);
  useEffect(() => { if (focus) onFocused?.(); }, [focus, onFocused]);
  useEffect(() => {
    if (!shown) return;
    const timer = window.setTimeout(() => setShown(null), 2400);
    return () => window.clearTimeout(timer);
  }, [shown]);
  const show = useCallback((name: string) => setShown({ name, at: Date.now() }), []);
  const chosen = !!lab.options?.perceptionScenarios;
  const articles = !!lab.options?.threatArticles;

  return <>
    <PracticeHeading practice="playbooks" text={t("The lab keeps something real for Perception's playbooks to find. Pick a ready playbook and start it here. Its report opens in Perception, in the Defender portal.")} />
    {!signedIn && <NeedSignIn onGo={onConnect} />}
    {problem && <ReadProblem text={tx(problem)} onAgain={() => void read()} />}
    {!view && !problem && <div className="empty-state working-now"><Icon name="refresh" size={30} spin /><span>{t("Reading the lab's record…")}</span></div>}
    {view && <>
      <Part name="ready">
        <Row title={t("Playbooks")} text={t("{ready} of {total} playbooks have what they need in this lab.", { ready: view.playbooks.filter(item => item.state === "ready").length, total: view.playbooks.length })}><StateChip state={practiceState("playbooks", lab, null, view)} /></Row>
        <Row title={t("New threat articles")} text={articles ? t("While this app is open and you are signed in, it starts Protect against a threat by itself when Microsoft publishes a threat article.") : t("This app can start Protect against a threat by itself when Microsoft publishes a threat article.")}>
          <StateChip state={{ tone: articles ? "ok" : "off", text: articles ? t("On") : t("Off in Lab options") }} /></Row>
        {!chosen && <OptionOff text={t("Perception scenarios are off for this lab. Turn them on in Lab options, then choose Continue hydrating on Hydrate.")} onOptions={onOptions} />}
        {view.resources.length > 0 && <details className="ready-more"><summary>{t("See what the lab gives each playbook")}</summary><ScenarioTree view={view} onPlaybook={show} /></details>}
      </Part>
      <Part name="try" beta={["Perception playbooks"]}>
        {runs.problem && <ReadProblem text={tx(runs.problem)} onAgain={() => void runs.read()} />}
        <PlaybookList view={view} shown={shown} starting={{ labId: lab.labId, runs, locked, why }} onError={onError} />
      </Part>
      <Part name="results">
        <KeyText className="panel-copy">{t("This page shows how each run goes, and the app tells you when one ends. What it found is in the Defender portal under Perception > Sessions, with its steps and its report. Perception bills each run to its pay-as-you-go plan; Overview shows what Perception has cost so far.")}</KeyText>
        <div className="form-actions"><button className="button ghost" onClick={() => openLink(DEFENDER_URL).catch(onError)}>{t("Open the Defender portal")}<Icon name="external" size={13} /></button></div>
        <KeyText as="span" className="field-hint">{t("To undo what a playbook fixed: Reset the scenario on Threat signals, Reset WAF on Web app attack and defense, or Set up the weak spots again on Active Directory.")}</KeyText>
      </Part>
    </>}
  </>;
}

export function PlaybookList({ view, shown, starting, onError }: { view: ScenarioView; shown?: { name: string; at: number } | null; starting: Starting; onError: (value: unknown) => void }) {
  return <>
    <KeyText className="panel-copy">{t("Choose Start: the app shows what the playbook works on and about what a run costs, and starts it when you agree. You can also start it yourself in the Defender portal, under Perception > Playbooks, with the value shown here.")}
      {" "}<button className="link-button" onClick={() => openLink(DEFENDER_URL).catch(onError)}>{t("Open the Defender portal")}<Icon name="external" size={13} /></button></KeyText>
    <p className="tree-legend">{t("Agents, by Perception team:")} <TeamLegend /></p>
    <ul className="playbooks">{sortedPlaybooks(view.playbooks).map(item => <PlaybookRow key={item.name} item={item} shown={shown?.name === item.name ? shown.at : 0} starting={starting} onError={onError} />)}</ul>
  </>;
}

/** `shown`: when the row was last chosen elsewhere (0: not chosen), to bring it into view. */
function PlaybookRow({ item, shown, starting, onError }: { item: Playbook; shown: number; starting: Starting; onError: (value: unknown) => void }) {
  const { copied, refused, copy } = useCopy();
  const row = useRef<HTMLLIElement | null>(null);
  useEffect(() => {
    if (!shown || !row.current) return;
    row.current.scrollIntoView?.({ behavior: scrollBehavior(), block: "center" });
    row.current.focus({ preventScroll: true });
  }, [shown]);
  const state = STATES[item.state];
  return <li ref={row} id={playbookId(item.name)} tabIndex={-1} className={`playbook ${item.state}${shown ? " shown" : ""}`}>
    <div className="playbook-head">
      {/* The Defender portal names its playbooks and agents in English. */}
      <strong lang="en">{item.name}</strong>
      <span className={`chip ${state.tone}`}><Icon name={state.icon} size={12} />{t(state.label)}</span>
    </div>
    <span className="playbook-input"><T text="Asks for: {input}" input={<b className="key">{tx(item.input)}</b>} /></span>
    {item.agents.length > 0 && <AgentChips item={item} />}
    <KeyText>{tx(item.how)}</KeyText>
    {item.value && <div className="playbook-value">
      <code>{item.value}</code>
      <button className="button ghost small" onClick={() => copy(item.name, item.value)}><Icon name="copy" size={13} />{copied ? t("Copied") : t("Copy")}</button>
      {refused && <span role="status">{t("This computer did not allow copying. Select the value and copy it with Ctrl+C (Cmd+C on a Mac).")}</span>}
    </div>}
    <PlaybookStart item={item} starting={starting} onError={onError} />
  </li>;
}
