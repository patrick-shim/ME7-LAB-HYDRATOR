import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { dateLocale, sentences, t, tx } from "../i18n";
import { Icon, engineError, openLink } from "../ui";
import { KeyText } from "../components/KeyText";
import { Confirm } from "../components/Practice";
import { goesOn, type PlaybookRuns } from "../playbook-runs";
import { sessionPage } from "../threat-articles";
import type { Playbook, PlaybookOffer, PlaybookRun } from "../types";

/** What a playbook's row needs to start it and to show its run. */
export interface Starting {
  labId: string; runs: PlaybookRuns;
  /** Nothing starts now; `why` says why. */
  locked: boolean; why?: string;
}

/** The one playbook that shows a plan first and waits for your approval. */
const PEN_TEST = "Run web pen test";

const when = (value: string) => {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString(dateLocale(), { dateStyle: "medium", timeStyle: "short" });
};

/** How a run stands, in a word and a colour. */
export function runState(status: string, detail = ""): { text: string; tone: "run" | "turn" | "ok" | "bad"; icon: "refresh" | "hand" | "check" | "warning" | "hourglass" } {
  if (detail === "waitingForInput") return { text: t("Waits for your answer"), tone: "turn", icon: "hand" };
  if (status === "notStarted") return { text: t("Starting"), tone: "run", icon: "hourglass" };
  if (status === "running") return { text: t("Running"), tone: "run", icon: "refresh" };
  if (status === "succeeded") return { text: t("Done"), tone: "ok", icon: "check" };
  return { text: t("Stopped"), tone: "bad", icon: "warning" };
}

/** Minutes a run has taken: until now, or until it ended. */
export function minutes(run: PlaybookRun, now = Date.now()): number {
  const from = Date.parse(run.created);
  const to = goesOn(run) ? now : Date.parse(run.modified);
  return Number.isFinite(from) && Number.isFinite(to) ? Math.max(0, Math.round((to - from) / 60_000)) : 0;
}

/** The playbook's last run: how it stands and which agents work in it. What it found is read in Perception. */
export function LastRun({ run, onError }: { run: PlaybookRun; onError: (value: unknown) => void }) {
  const state = run.noWork ? { text: t("Never began"), tone: "bad" as const, icon: "warning" as const } : run.noReport ? { text: t("No test report"), tone: "bad" as const, icon: "warning" as const } : runState(run.status, run.statusDetail);
  const on = goesOn(run);
  return <div className={`playbook-run ${state.tone}`}>
    <span role="status" className={`chip ${state.tone === "bad" ? "turn" : state.tone}`}><Icon name={state.icon} size={state.tone === "run" ? 14 : 12} spin={state.icon === "refresh"} />{state.text}</span>
    <KeyText as="span">{on ? t("Started {time}, {minutes} min so far", { time: when(run.created), minutes: minutes(run) }) : t("Last run {time}, {minutes} min", { time: when(run.created), minutes: minutes(run) })}</KeyText>
    <button className="link-button" onClick={() => openLink(sessionPage(run.id)).catch(onError)}>{run.statusDetail === "waitingForInput" ? t("Answer it in Perception") : on ? t("Follow it in Perception") : run.noReport ? t("See why in Perception") : t("See the result in Perception")}<Icon name="external" size={13} /></button>
    {run.agents.length > 0 && <ul>{run.agents.map((agent, index) => {
      const its = runState(agent.status);
      return <li key={index} className={its.tone}><Icon name={its.icon} size={12} spin={its.icon === "refresh"} /><span lang="en">{agent.name}</span><span className="faint">{its.text}</span></li>;
    })}</ul>}
    {run.noWork && <p>{t("Perception made this run, but no agent has done anything in it. Open it to stop it. For a web app, check under Approved targets that the host shows as Verified, then start again.")}</p>}
    {run.noReport && <p>{t("Perception finished this run without a report, so it did not test. Open it in the Defender portal to see why, then start it again.")}</p>}
  </div>;
}

/** What is asked before a playbook starts: what it works on, and about what it costs. */
export function OfferText({ offer, target, onTarget }: { offer: PlaybookOffer; target: string; onTarget: (value: string) => void }) {
  const { targets } = offer;
  const label = (item: PlaybookOffer["targets"][number]) => item.at ? `${item.label} (${when(item.at)})` : item.label;
  return <>
    <strong>{t("Start {playbook}?", { playbook: offer.playbook })}</strong>{" "}
    {targets.length === 0 ? t("It looks at your whole tenant.") : targets.length === 1 && t("It works on {target}.", { target: label(targets[0]) })}
    {targets.length > 1 && <label className="playbook-target">{t("What it works on")}
      <select className="host-pick" value={target} onChange={event => onTarget(event.target.value)}>{targets.map(item => <option key={item.value} value={item.value}>{label(item)}</option>)}</select>
    </label>}
    <p>{sentences(
      t("A run costs roughly US${from} to US${to} and takes about {minutes} minutes.", { from: offer.usdFrom, to: offer.usdTo, minutes: offer.minutes }),
      t("This is an estimate from earlier runs in a lab: Perception bills what the run really uses."),
      offer.playbook === PEN_TEST && t("After a few minutes Perception shows its test plan and waits: the tests begin only when you approve it there."))}</p>
  </>;
}

/** The playbook's last run, and the button that starts it after you saw the cost. */
export function PlaybookStart({ item, starting, onError }: { item: Playbook; starting: Starting; onError: (value: unknown) => void }) {
  const { labId, runs, locked, why } = starting;
  const [offer, setOffer] = useState<PlaybookOffer | null>(null);
  const [target, setTarget] = useState("");
  const [busy, setBusy] = useState<"asking" | "starting" | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  // A start can take a minute: once you left the page, App says that it failed.
  const gone = useRef(false);
  useEffect(() => { gone.current = false; return () => { gone.current = true; }; }, []);
  const run = runs.runs?.find(one => one.playbook === item.name);
  const ready = item.state === "ready" || item.state === "partly";

  async function attempt(what: "asking" | "starting", work: () => Promise<void>) {
    setBusy(what); setProblem(null);
    try { await work(); } catch (value) {
      const text = tx(engineError(value));
      if (gone.current) { if (what === "starting") onError(text); } else setProblem(text);
      // Perception may have started it all the same, or it ran already.
      if (what === "starting") void runs.read();
    }
    setBusy(null);
  }
  const ask = () => attempt("asking", async () => {
    const next = await invoke<PlaybookOffer>("playbook_offer", { labId, playbook: item.name });
    setTarget(next.targets[0]?.value ?? "");
    setOffer(next);
  });
  const start = () => {
    setOffer(null);
    return attempt("starting", async () => runs.started(await invoke<PlaybookRun>("playbook_start", { labId, playbook: item.name, target })));
  };

  return <>
    {run && <LastRun run={run} onError={onError} />}
    {problem && <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{problem}</KeyText></div>}
    {ready && !item.startable && <p>{t("This one starts in the Defender portal only.")}</p>}
    {ready && item.startable && !run?.holds && <div className="form-actions">
      <button className="button small" onClick={() => void ask()} disabled={locked || !!busy || !!offer} title={why}>
        <Icon name={busy ? "refresh" : "play"} size={13} spin={!!busy} />{busy === "starting" ? t("Starting…") : t("Start")}</button>
    </div>}
    <Confirm open={!!offer} label={t("Start the playbook")} disabled={locked || !!busy} onStart={() => void start()} onCancel={() => setOffer(null)}>
      {offer && <OfferText offer={offer} target={target} onTarget={setTarget} />}
    </Confirm>
  </>;
}
