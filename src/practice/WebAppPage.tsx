import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { tokenProblem } from "../components/DnsRecords";
import { invoke } from "@tauri-apps/api/core";
import { dateLocale, t, tx } from "../i18n";
import { useOneRead } from "../one-read";
import { Icon, useCopy, engineError, openLink } from "../ui";
import { KeyText } from "../components/KeyText";
import { EasmSeeds, Path, SourceLegend, Sources, seedCount } from "./EasmSeeds";
import { OpeningProblems, OpensChip } from "./Opening";
import { OwnerSteps } from "./OwnerSteps";
import { NeedSignIn, ReadProblem } from "../components/PageParts";
import { Confirm, NotBuilt, OptionOff, Part, PracticeHeading, Row, StateChip, type PracticeProps } from "../components/Practice";
import { juiceHostName, juiceWafHostName, targetsZone, toolAddressProblem } from "../lab-options";
import { type RunOperation } from "../lab-view";
import { useLabStatus, useScenario } from "../lab-reads";
import { sessionPage } from "../threat-articles";
import { DEFENDER_URL, groupUrl } from "../lab-links";
import { practiceState, type PracticeState } from "./states";
import type { ExposureHost, ExposureView, LabOptions, LabProfile, PerceptionRun, WafView } from "../types";

/** What Perception can be started with here; "both" tests the app with and without the WAF. */
export type Test = "pen-test" | "both" | "protect";

/** Which way a Perception run went, for its row. */
export function runTone(run?: PerceptionRun | null): "run" | "ok" | "bad" | "none" {
  if (!run) return "none";
  if (run.noWork) return "bad";
  const status = run.status.toLowerCase();
  if (status === "running" || status === "notstarted") return "run";
  if (run.noReport) return "bad";
  if (status === "succeeded" || status === "completed") return "ok";
  return "bad";
}

function when(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleString(dateLocale(), { dateStyle: "medium", timeStyle: "short" });
}

function runText(run?: PerceptionRun | null): string {
  const tone = runTone(run);
  if (!run || tone === "none") return t("Not tested yet");
  const name = run.name || t("Perception session");
  if (tone === "run") return run.statusDetail === "waitingForInput" ? t("{name} waits for you in the Defender portal", { name }) : t("{name} running", { name });
  if (run.noWork) return t("{name}: its agent never began", { name });
  if (run.noReport) return t("{name} finished with no report", { name });
  if (tone === "ok") return t("{name} done {time}", { name, time: when(run.modified || run.created) });
  return t("{name} stopped {time}", { name, time: when(run.modified || run.created) });
}

function originText(origin: ExposureHost["origin"]): string {
  if (origin === "juice-waf") return t("Azure Front Door with WAF");
  if (origin === "juice") return t("Juice Shop, no WAF");
  if (origin === "dvwa" || origin === "webgoat") return t("{app}, no WAF, isolated network", { app: origin === "dvwa" ? "DVWA" : "WebGoat" });
  return t("Found by EASM only");
}

function discoveryText(view: ExposureView): { value: string; note: string } {
  const d = view.discovery;
  if (!view.workspace) return { value: t("Not set up"), note: t("Continue hydrating makes it") };
  if (!d || !d.state) return { value: t("Not run yet"), note: t("Runs weekly once started") };
  if (d.state === "completed") {
    // EASM takes one run in 12 hours.
    const missing = view.hosts.some(h => !h.seen && h.origin !== "found" && !h.stopped);
    const next = new Date(new Date(d.submitted).getTime() + 12 * 3600_000);
    const early = missing && next.getTime() > Date.now();
    return {
      value: when(d.completed) || t("Done"),
      note: early ? t("Not every host is found yet. EASM takes the next run from {time}: choose Run discovery again then, or leave it to the weekly run.", { time: when(next.toISOString()) })
        : missing ? t("Not every host is found yet: choose Run discovery again") : t("Runs again every week"),
    };
  }
  if (d.state === "failed") return { value: t("Did not finish"), note: t("Choose Run discovery again") };
  return { value: t("Running"), note: t("Can take a few hours") };
}

/** Whether something the page shows still goes on: a Perception run or a discovery. */
export function working(view: ExposureView | null): boolean {
  const discovery = view?.discovery?.state ?? "";
  return !!view && (view.hosts.some(h => h.lastRun?.holds) || (!!discovery && !["completed", "failed"].includes(discovery)));
}

/** Whether a host has its token, but public DNS does not show the record yet. */
export function waitsForDns(view: ExposureView | null): boolean {
  return !!view?.hosts.some(h => h.owner === "missing" && !!h.record?.value);
}

/** Whether the host is there to test and no run holds it. */
export function free(host: ExposureHost): boolean {
  return !host.stopped && !host.lastRun?.holds;
}

/** Whether you still have to show Perception that the host is yours: nothing tested it yet, and you have not said that Perception shows it as Verified. */
export function unproven(host: ExposureHost, verified: string[], perceptionRead: boolean): boolean {
  return !verified.includes(host.host) && (host.owner === "missing" || (perceptionRead && (!host.lastRun || !!host.lastRun.noWork)));
}

/** How often the page reads by itself while something goes on. */
const EVERY_MS = 60_000;

/** Hosts EASM found by itself that Perception has not tested yet. */
export function newHosts(hosts: ExposureHost[]): ExposureHost[] {
  return hosts.filter(h => h.origin === "found" && !h.lastRun);
}

type Action = Test | "own" | "tool" | "discover" | "set-aside" | "stop" | "start";

/** How the last action ended; said beside the button that started it. */
interface Outcome { action: Action; text: string; failed: boolean }

function Said({ outcome, by }: { outcome: Outcome | null; by: Action[] }) {
  if (!outcome || !by.includes(outcome.action)) return null;
  return <div className={`notice ${outcome.failed ? "turn" : "success"}`} role="status"><Icon name={outcome.failed ? "warning" : "check"} size={17} /><KeyText as="div">{outcome.text}</KeyText></div>;
}

/**
 * What Defender EASM and Perception know of the lab's hosts, and the actions
 * on them. Read when the page opens, when an operation ends (it may have made
 * the workspace or a host), after each action, and every minute while a run
 * or a discovery goes on, or a record is on its way.
 */
function useExposure(lab: LabProfile, on: boolean, locked: boolean, onLab: (lab: LabProfile) => void, onError: (value: unknown) => void, onStarted: () => void) {
  const [view, setView] = useState<ExposureView | null>(null);
  const [busy, setBusy] = useState<Action | null>(null);
  const [reading, setReading] = useState(false);
  // Why the page could not be read, apart from what a button's action said.
  const [unread, setUnread] = useState<string | null>(null);
  const [outcome, setOutcome] = useState<Outcome | null>(null);
  // An action can take a minute: once you left the page, App says that it failed.
  const gone = useRef(false);
  useEffect(() => { gone.current = false; return () => { gone.current = true; }; }, []);

  const read = useOneRead(useCallback(async () => {
    setReading(true);
    try { setView(await invoke<ExposureView>("exposure_view", { labId: lab.labId })); setUnread(null); } catch (value) { setUnread(engineError(value)); } finally { setReading(false); }
  }, [lab.labId]));
  useEffect(() => { if (on) void read(); }, [on, read]);
  const wasLocked = useRef(locked);
  useEffect(() => {
    if (on && wasLocked.current && !locked) void read();
    wasLocked.current = locked;
  }, [on, locked, read]);
  const follow = on && (working(view) || waitsForDns(view));
  useEffect(() => {
    if (!follow) return;
    const timer = window.setInterval(() => void read(true), EVERY_MS);
    return () => window.clearInterval(timer);
  }, [follow, read]);

  const call = (action: "discover" | "set-aside" | "pen-test" | "protect" | "stop" | "start", host?: string) =>
    invoke("exposure_action", { labId: lab.labId, action, host: host ?? null, session: null }).then(() => { if (action === "pen-test" || action === "protect") onStarted(); });

  /** Runs one action and says how it went, then reads the page again. */
  async function act(action: Action, work: () => Promise<string | Pick<Outcome, "text" | "failed">>, explain = (reason: string) => reason) {
    setBusy(action); setOutcome(null);
    try {
      const said = await work();
      setOutcome({ action, ...(typeof said === "string" ? { text: said, failed: false } : said) });
    } catch (value) {
      const text = explain(tx(engineError(value)));
      if (gone.current) onError(text); else setOutcome({ action, text, failed: true });
    }
    setBusy(null);
    if (!gone.current) await read();
  }

  const discover = () => act("discover", async () => {
    await call("discover");
    return t("Defender EASM started its discovery again. It can take a few hours; this page shows the result once it is done.");
  });
  const setAside = () => act("set-aside", async () => {
    await call("set-aside");
    return t("Set aside what EASM confirmed that is not the lab's, so EASM stops billing it.");
  });
  const penTest = (host: string) => act("pen-test", async () => {
    await call("pen-test", host);
    return t("Perception started a pen test on {host}. In a few minutes it shows its test plan in the Defender portal, under Perception > Sessions: approve it there and the tests begin. Follow the run here.", { host });
  });
  const protect = (host: string) => act("protect", async () => {
    await call("protect", host);
    return t("Perception started {playbook} on {host}. Follow it here and in the Defender portal.", { playbook: t("Protect web app"), host });
  });
  /** Keeps the token Perception shows for a host, and puts its TXT record in place where the app can. */
  const own = (host: string, token: string) => act("own", async () => {
    const proof = await invoke<{ lab: LabProfile; ready: boolean; message: string }>("prove_owner", { labId: lab.labId, host, token });
    onLab(proof.lab);
    return { text: tx(proof.message), failed: !proof.ready };
  });
  /** Lets DVWA and WebGoat connect to the one address of another pen test tool, or (empty) to none. */
  const letToolIn = (address: string) => act("tool", async () => {
    const done = await invoke<{ lab: LabProfile; message: string }>("let_tool_in", { labId: lab.labId, address });
    onLab(done.lab);
    return tx(done.message);
  });
  /** Stops DVWA or WebGoat, or starts it again. */
  const run = (action: "stop" | "start", host: string) => act(action, async () => {
    await call(action, host);
    return action === "start" ? t("{host} is starting: it answers in a minute or two.", { host }) : t("{host} is stopping. It then answers nobody, and the app itself costs nothing until you start it.", { host });
  });
  /** Pen tests the host behind the WAF and the same app without it, to compare. */
  const testBoth = (protectedHost: string, openHost: string) => {
    const started: string[] = [];
    return act("both", async () => {
      for (const host of [protectedHost, openHost]) {
        await call("pen-test", host);
        started.push(host);
      }
      return t("Perception started a pen test on both hosts. In a few minutes each shows its test plan in the Defender portal, under Perception > Sessions: approve both and the tests begin. When both are done, compare their reports: what only {open} shows is what the WAF stops.", { open: openHost });
    }, reason => started.length > 0 ? t("The pen test on {host} started; the one on {other} did not: {reason}", { host: started[0], other: openHost, reason }) : reason);
  };
  return { view, busy, reading, unread, outcome, read, discover, setAside, own, penTest, protect, testBoth, run, letToolIn };
}

type Exposure = ReturnType<typeof useExposure>;

/**
 * Try the lab > Web app attack and defense: Juice Shop's hosts as Defender
 * EASM and Perception see them, the tests Perception can run on them, and
 * what puts the WAF back.
 */
export function WebAppPage({ lab, signedIn, operation, locked, why, runOperation, onLab, onConnect, onOptions, onHydrate, onError, onStarted = () => {} }: PracticeProps & { runOperation: RunOperation; onLab: (lab: LabProfile) => void; /** Perception began a test. */ onStarted?: () => void }) {
  const { view: scenario, problem: scenarioProblem, read: readScenario } = useScenario(lab, operation);
  const { status } = useLabStatus(lab, operation);
  const easm = !!lab.options?.easm;
  // Without EASM it is read for DVWA and WebGoat: which of them run.
  const exposure = useExposure(lab, signedIn && (easm || !!targetsZone(lab.options)), locked, onLab, onError, onStarted);
  // The host the pen test is for: chosen there, or with a host's own button above it.
  const [picked, setPicked] = useState("");
  const prepare = (host: string) => {
    setPicked(host);
    window.setTimeout(() => { const steps = document.getElementById("owner-steps"); steps?.scrollIntoView({ block: "center" }); steps?.focus({ preventScroll: true }); });
  };
  const heading = <PracticeHeading practice="webapp" text={t("The lab's web apps have weak spots on purpose. Let Perception attack them, and see what a web application firewall (WAF) stops.")} />;

  if (!lab.options?.juiceShop) return <>{heading}
    <OptionOff text={t("Juice Shop is off for this lab. Turn it on in Lab options, then choose Continue hydrating on Hydrate.")} onOptions={onOptions} /></>;
  const waf = scenario?.waf ?? null;
  return <>
    {heading}
    {!signedIn && <NeedSignIn onGo={onConnect} />}
    {scenarioProblem && <ReadProblem text={tx(scenarioProblem)} onAgain={() => void readScenario()} />}
    <Part name="ready">
      {easm ? signedIn ? <Hosts options={lab.options} exposure={exposure} locked={locked} why={why} onPrepare={prepare} onHydrate={onHydrate} onOptions={onOptions} onError={onError} /> : <KeyText className="panel-copy">{t("Sign in on Connect to see what Defender EASM found.")}</KeyText>
        : <PlainHosts lab={lab} state={practiceState("webapp", lab, status, scenario)} waf={scenario ? !!waf : undefined} exposure={exposure} locked={locked} why={why} onError={onError} />}
      {(lab.options.dvwa || lab.options.webgoat) && <OtherTool address={lab.options.targetsCallback ?? ""} exposure={exposure} locked={locked} why={why} />}
    </Part>
    <Part name="try" beta={["Perception playbooks"]}>
      {easm ? <Tests exposure={exposure} locked={locked} why={why} picked={picked} onPick={setPicked} onPrepare={prepare} onOptions={onOptions} onError={onError} hasWaf={!!lab.options.juiceWaf} />
        : !juiceHostName(lab.options)
        ? <NeedDomain onHydrate={onHydrate} />
        : <>
          <KeyText className="panel-copy">{t("Start Run web pen test or Protect web app on Perception playbooks. Perception tests a host name only after you verify it: in Perception > Approved targets, add it, put the token it shows in a _msft-verify TXT record at your DNS provider, then choose Verify.")}{targetsZone(lab.options) && <> {t("For DVWA and WebGoat, choose Enter the code above and paste the token: the app writes that record itself.")}</>}</KeyText>
          <OptionOff text={t("With the Defender EASM option on, this page starts them for you and follows each run.")} onOptions={onOptions} />
        </>}
    </Part>
    <Results lab={lab} waf={waf} exposure={easm ? exposure : null} locked={locked} why={why} runOperation={runOperation} onDone={() => void readScenario()} onError={onError} />
  </>;
}

/** Perception tests nothing at Azure's own address: the way to the Hydrate page, which asks for your domain. */
function NeedDomain({ onHydrate }: { onHydrate: () => void }) {
  return <div className="notice turn"><Icon name="hand" size={17} /><KeyText as="div">{t("Perception tests a web app only at a host name you own. Enter your domain on the Hydrate page.")}{" "}
    <button className="button small" onClick={onHydrate}>{t("Open Hydrate")}</button></KeyText></div>;
}

/** The lab's web apps by their host names, for a lab without Defender EASM. */
export function PlainHosts({ lab, state, waf, exposure, locked, why, onError = () => {} }: { lab: LabProfile; state: PracticeState; /** Front Door with the WAF is built; undefined until the lab's record was read. */ waf?: boolean; exposure?: Pick<Exposure, "view" | "busy" | "reading" | "outcome" | "run" | "own">; locked?: boolean; why?: string; onError?: (value: unknown) => void }) {
  const options = lab.options!;
  const view = exposure?.view;
  // Also one turned off in Lab options that still runs.
  const apps = (["dvwa", "webgoat"] as const).map(app => ({ app, row: view?.hosts.find(host => host.origin === app) })).filter(({ app, row }) => options[app] || row);
  return <>
    <OpeningProblems hosts={view?.hosts ?? []} />
    <Row title={juiceHostName(options) || t("Juice Shop")} text={t("Juice Shop, no WAF")}><StateChip state={state} /></Row>
    {options.juiceWaf && <Row title={juiceWafHostName(options)} text={t("Azure Front Door with WAF")}>{waf !== undefined && <StateChip state={waf ? { tone: "ok", text: t("Ready") } : { tone: "turn", text: t("Not built yet") }} />}</Row>}
    {apps.map(({ app, row }) => <PlainTarget key={app} app={app} name={row?.host ?? (targetsZone(options) ? `${app}.${targetsZone(options)}` : app === "dvwa" ? "DVWA" : "WebGoat")} row={row} code={options[`${app}Token`] ?? ""} exposure={exposure} locked={locked} why={why} onError={onError} />)}
    <Said outcome={exposure?.outcome ?? null} by={["stop", "start", "own"]} />
  </>;
}

/** DVWA or WebGoat for a lab without Defender EASM: whether it runs, and Perception's code for it. */
function PlainTarget({ app, name, row, code, exposure, locked, why, onError }: { app: "dvwa" | "webgoat"; name: string; row?: ExposureHost; code: string; exposure?: Pick<Exposure, "busy" | "reading" | "run" | "own">; locked?: boolean; why?: string; onError: (value: unknown) => void }) {
  const [asking, setAsking] = useState(false);
  const held = locked || !!exposure?.busy || !!exposure?.reading;
  return <>
    <Row title={name} text={originText(app)}>
      {row && <StateChip state={row.stopped ? { tone: "off", text: t("Stopped") } : { tone: "ok", text: t("Ready") }} />}
      {row && <OpensChip row={row} onError={onError} />}
      {row && !code && <span className="chip turn"><Icon name="key" size={12} />{t("No Perception code")}</span>}
      {row && !code && !asking && <button className="button small" onClick={() => setAsking(true)} disabled={held} title={why}>{t("Enter the code")}</button>}
      {row && exposure && <StopOrStart row={row} exposure={exposure} locked={locked} why={why} />}
    </Row>
    {row && !code && asking && <OneField label={t("Perception's code for {host}", { host: name })} button={t("Save and write the record")} held={held} saving={exposure?.busy === "own"} problem={tokenProblem}
      hint={t("In the Defender portal, open Perception > Agents > Web App Pen Test Agent > Approved targets. Choose Add, enter {host}, choose No subdomains, then Save. Copy its code under Verification token and paste it here: the app writes the DNS record itself.", { host: name })}
      onSave={value => exposure!.own(name, value)} onCancel={() => setAsking(false)} />}
  </>;
}

/** Whether DVWA and WebGoat may connect back to a pen test tool that is not Perception. */
export function OtherTool({ address, exposure, locked, why }: { address: string; exposure: Pick<Exposure, "busy" | "reading" | "outcome" | "letToolIn">; locked?: boolean; why?: string }) {
  const [asking, setAsking] = useState(false);
  const held = locked || !!exposure.busy || exposure.reading;
  const save = async (value: string) => { await exposure.letToolIn(value); setAsking(false); };
  return <>
    <Row title={t("Let another pen test tool be called back")} text={t("Needed only when an app has to connect back to the tool, as with a reverse shell. Only the tool's one public IPv4 address is let through.")}>
      <span className={address ? "chip ok" : "chip"}>{address ? t("{address} allowed", { address }) : t("Not allowed")}</span>
      {!asking && <button className="button small" onClick={() => setAsking(true)} disabled={held} title={why}>{address ? t("Change the address") : t("Enter the address")}</button>}
      {address && !asking && <button className="button small ghost" onClick={() => void save("")} disabled={held} title={why}>{t("Allow nobody")}</button>}
    </Row>
    {asking && <OneField label={t("The tool's public IPv4 address")} button={t("Allow this address")} held={held} saving={exposure.busy === "tool"} problem={toolAddressProblem} onSave={save} onCancel={() => setAsking(false)} />}
    <Said outcome={exposure.outcome} by={["tool"]} />
  </>;
}

/** One value to enter under a row. */
function OneField({ label, hint, button, held, saving, problem, onSave, onCancel }: { label: string; hint?: string; button: string; held: boolean; saving: boolean; problem: (value: string) => string | null; onSave: (value: string) => Promise<void>; onCancel: () => void }) {
  const [value, setValue] = useState("");
  const wrong = problem(value);
  const submit = (event: FormEvent) => { event.preventDefault(); if (value.trim() && !wrong && !held) void onSave(value.trim()); };
  return <form className="dns-token" onSubmit={submit}>
    <label className="field">{label}<input value={value} onChange={event => setValue(event.target.value)} spellCheck={false} autoComplete="off" autoFocus disabled={saving} aria-invalid={!!wrong} />
      {(wrong || hint) && <KeyText as="span" className="field-hint">{wrong || hint}</KeyText>}</label>
    <button className="button small primary" type="submit" disabled={held || !value.trim() || !!wrong}><Icon name={saving ? "refresh" : "check"} size={13} spin={saving} />{button}</button>
    <button className="button small ghost" type="button" onClick={onCancel} disabled={saving}>{t("Cancel")}</button>
  </form>;
}

/** Stops DVWA or WebGoat, or starts it again. */
function StopOrStart({ row, exposure, locked, why }: { row: ExposureHost; exposure: Pick<Exposure, "busy" | "reading" | "run">; locked?: boolean; why?: string }) {
  return <button className="button small ghost" onClick={() => void exposure.run(row.stopped ? "start" : "stop", row.host)} disabled={locked || !!exposure.busy || exposure.reading} title={why}>{row.stopped ? t("Start") : t("Stop")}</button>;
}

/** What the app knows of whether Perception takes the host as yours. */
function OwnerChip({ row }: { row: ExposureHost }) {
  if (row.lastRun && !row.lastRun.noReport && !row.lastRun.noWork) return <span className="chip ok" title={t("Perception has worked on this host, so it knows that it is yours.")}><Icon name="check" size={12} />{t("Known to Perception")}</span>;
  if (row.owner === "missing") return <span className="chip turn"><Icon name="key" size={12} />{t("Not proven yet")}</span>;
  if (row.owner === "unchecked") return <span className="chip" title={t("The app could not tell. Perception checks it when a run starts.")}><Icon name="clock" size={12} />{t("Perception checks")}</span>;
  return <span className="chip ok" title={t("The _msft-verify TXT record is there. Perception reads it when you choose Verify under Approved targets.")}><Icon name="check" size={12} />{t("TXT record found")}</span>;
}

/** The runs that go on, with what they need from you. */
function Going({ view, onError }: { view: ExposureView; onError: (value: unknown) => void }) {
  return <>{view.hosts.filter(host => host.lastRun?.holds && !host.lastRun.noWork).map(({ host, lastRun }) => {
    const waits = lastRun!.statusDetail === "waitingForInput";
    return <div key={host} className={`notice${waits ? " turn" : ""}`} role="status"><Icon name={waits ? "hand" : "refresh"} size={17} spin={!waits} /><KeyText as="div">
      <strong>{waits ? t("Perception waits for you on {host}.", { host }) : t("Perception works on {host}.", { host })}</strong>{" "}
      {waits ? t("Open the run, read what it asks (such as its test plan), and approve it. It goes on then.") : t("This page looks every minute, and says when Perception needs you and when it is done.")}{" "}
      <button className="button small" onClick={() => openLink(sessionPage(lastRun!.id)).catch(onError)}>{t("Open the run")}<Icon name="external" size={12} /></button>
    </KeyText></div>;
  })}</>;
}

/** What EASM found of the lab, whether Perception may test each host, and its last run. */
export function Hosts({ options, exposure, locked, why, onPrepare, onHydrate, onOptions, onError }: { options: LabOptions; exposure: Exposure; locked: boolean; why?: string; onPrepare: (host: string) => void; onHydrate: () => void; onOptions: () => void; onError: (value: unknown) => void }) {
  const { view, reading, unread, read } = exposure;
  const { copied, refused, copy } = useCopy();
  if (!view) return <>
    {reading && <div className="empty-state working-now"><Icon name="refresh" size={30} spin /><span>{t("Reading what Defender EASM and Perception know…")}</span><small>{t("Usually a few seconds. If Microsoft does not answer within a minute, the page shows the rest and says what is missing.")}</small></div>}
    {unread && !reading && <ReadProblem text={tx(unread)} onAgain={() => void read()} />}
  </>;
  const discovery = discoveryText(view);
  const outside = view.discovery?.outside.length ?? 0;
  const seeds = seedCount(view.discovery);
  // Not read is not the same as never tested.
  const found = view.perceptionProblem ? [] : newHosts(view.hosts);
  const notAllowed = <span className="faint" role="status">{t("This computer did not allow copying. Select the text and copy it yourself.")}</span>;
  return <>
    {view.workspace && <KeyText className="panel-copy">{t("Defender EASM looks at the lab from the internet, starting from what is the lab's. The marks say what Hydrate made and what EASM found.")}</KeyText>}
    {unread && <ReadProblem text={tx(unread)} reading={reading} onAgain={() => void read()} />}
    {!view.workspace && <NotBuilt text={t("The Defender EASM workspace is not built yet. Hydrate builds it, and shows the cost first.")} onHydrate={onHydrate} />}
    {[view.easmProblem, view.perceptionProblem].filter(Boolean).map((text, index) => <div key={index} className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{tx(text!)}</KeyText></div>)}
    {(view.workspace || view.hosts.length > 0) && <div className="exposure-summary">
      <div><span>{t("Last discovery")}</span><strong>{discovery.value}</strong><small>{discovery.note}</small></div>
      <div><span>{t("Web hosts")}</span><strong>{view.hosts.length}</strong><small>{t("{count} found by EASM", { count: view.hosts.filter(h => h.seen).length })}</small></div>
      <div><span>{t("EASM seeds")}</span><strong>{view.discovery ? seeds.value : "–"}</strong><small>{seeds.note}</small></div>
      <div><span>{t("Not the lab's")}</span><strong>{outside}</strong><small>{outside > 0 ? t("Billed until set aside") : t("Nothing to set aside")}</small></div>
    </div>}
    {found.length > 0 && <div className="notice turn" role="status"><Icon name="sparkle" size={17} /><KeyText as="div">
      {t("Defender EASM found a host nobody has tested yet: {hosts}. Choose Get it ready to test in its row; the steps show how to prove that you own it.", { hosts: found.map(h => h.host).join(", ") })}
    </KeyText></div>}
    <OpeningProblems hosts={view.hosts} />
    {view.hosts.length > 0 && <SourceLegend />}
    {view.hosts.length > 0 && <div className="exposure-rows" role="list" aria-label={t("The lab's web hosts")}>
      <div className="exposure-row head" aria-hidden="true"><span>{t("Host")}</span><span>{t("Owner check")}</span><span>{t("Last Perception run")}</span><span>{t("WAF")}</span><span /></div>
      {view.hosts.map(row => {
        const tone = runTone(row.lastRun);
        const waits = tone === "run" && row.lastRun!.statusDetail === "waitingForInput";
        const vulnerable = row.origin === "dvwa" || row.origin === "webgoat";
        return <div key={row.host} className={`exposure-row${row.origin === "found" ? " new" : ""}`} role="listitem">
          <span className="exposure-host"><code>{row.host}</code><small>{originText(row.origin)}
            {row.origin === "found" && !row.lastRun && !view.perceptionProblem && <em className="chip turn"><Icon name="sparkle" size={12} />{t("New")}</em>}
            {row.stopped && <em className="chip"><Icon name="clock" size={12} />{t("Stopped")}</em>}<OpensChip row={row} onError={onError} /></small><Sources row={row} /></span>
          <span><OwnerChip row={row} /></span>
          <span className={waits ? "chip turn" : tone === "run" ? "chip run" : `exposure-run ${tone}`}><Icon name={waits ? "hand" : tone === "run" ? "refresh" : tone === "ok" ? "check" : tone === "bad" ? "warning" : "clock"} size={13} spin={tone === "run" && !waits} />{!row.lastRun && view.perceptionProblem ? t("Could not be read") : runText(row.lastRun)}</span>
          <span className="exposure-waf">{row.waf ? tx(row.waf) : <span className="faint">{t("No WAF")}</span>}</span>
          <span className="exposure-actions">
            {!row.lastRun && !view.perceptionProblem && free(row) && <button className="button small" onClick={() => onPrepare(row.host)}>{t("Get it ready to test")}</button>}
            {vulnerable && <StopOrStart row={row} exposure={exposure} locked={locked} why={why} />}
            {row.lastRun && <button className="button small ghost" onClick={() => openLink(sessionPage(row.lastRun!.id)).catch(onError)}>{t("Open the run")}<Icon name="external" size={12} /></button>}
          </span>
          <Path row={row} />
          {row.lastRun?.noWork && <div className="notice turn exposure-confirm"><Icon name="warning" size={17} /><KeyText as="div">{t("Perception made this run, but no agent has done anything in it.")}{" "}
            {row.lastRun.holds && <>{t("First stop it: Open the run, then stop it there.")}{" "}</>}{t("In the Defender portal, check under Perception > Agents that the Web App Pen Test Agent is Active and that its Approved targets show {host} as Verified. Then start again here.", { host: row.host })}</KeyText></div>}
          {row.lastRun?.noReport && <div className="notice turn exposure-confirm"><Icon name="warning" size={17} /><KeyText as="div">{t("Perception finished this run without a report, so it did not test. Open it in the Defender portal to see why, then start it again.")}</KeyText></div>}
          {row.wafUnchanged && <div className="notice exposure-confirm"><Icon name="info" size={17} /><KeyText as="div">{t("Protect web app ended, and the WAF policy has no rule from it. Open the run to read what the agent found, and why it changed nothing.")}</KeyText></div>}
        </div>;
      })}
    </div>}
    <Said outcome={exposure.outcome} by={["stop", "start"]} />
    <div className="form-actions">
      <button className="button ghost" onClick={() => void read()} disabled={!!exposure.busy || reading}><Icon name="refresh" size={15} spin={reading} />{t("Read again")}</button>
      {view.hosts.length > 0 && <button className="button ghost" onClick={() => copy("hosts", view.hosts.map(h => h.host).join("\n"))}>{copied === "hosts" ? t("Copied") : t("Copy the host list")}</button>}
      {refused === "hosts" && notAllowed}
    </div>
    {view.workspace && view.discovery && <EasmSeeds options={options} discovery={view.discovery} onOptions={onOptions} />}
  </>;
}

/** The three things Perception can do with the hosts, each asked for before it starts. */
export function Tests({ exposure, locked, why, hasWaf, picked, onPick, onPrepare, onOptions, onError }: {
  exposure: Exposure; locked: boolean; why?: string; hasWaf: boolean; picked: string; onPick: (host: string) => void; onPrepare: (host: string) => void; onOptions: () => void; onError: (value: unknown) => void;
}) {
  const { view, busy, reading, outcome } = exposure;
  // The question on screen, with the hosts it names: a later read does not change them.
  const [asking, setAsking] = useState<{ test: Test; hosts: string[] } | null>(null);
  // Hosts you said Perception shows as Verified: the app cannot read that.
  const [verified, setVerified] = useState<string[]>([]);
  // The steps of a host stand where its question would: one closes the other.
  const prepare = (host: string) => { setAsking(null); onPrepare(host); };
  useEffect(() => setAsking(null), [picked]);
  const hosts = view?.hosts.filter(free) ?? [];
  const left = (host: ExposureHost) => unproven(host, verified, !view?.perceptionProblem);
  const guarded = hosts.find(host => host.origin === "juice-waf");
  const open = hosts.find(host => host.origin === "juice");
  const target = hosts.find(host => host.host === picked) ?? hosts.find(host => !left(host)) ?? hosts[0];
  // A refused start can mean that Perception does not take the host as yours after all.
  const refused = !!outcome?.failed && outcome.action === "pen-test" && !!target && outcome.text.includes(target.host) && outcome.text.includes("Approved targets");
  const guide = !!target && (unproven(target, [], !view?.perceptionProblem) || refused);
  // A read shows what runs already: no run starts on a page that is out of date.
  const held = locked || !!busy || reading;
  // Why a test cannot start now: in the row, because a greyed button alone says nothing.
  const waits = (...origins: ExposureHost["origin"][]) => {
    if (!view) return null;
    const rows = origins.length ? origins.map(origin => view.hosts.find(host => host.origin === origin)) : view.hosts.some(free) ? [] : view.hosts.length ? view.hosts : [undefined];
    const row = rows.find(host => !host || !free(host));
    if (!rows.length || (row && free(row))) return null;
    if (!rows.every(Boolean)) return t("Available once Hydrate has built the web app.");
    if (!row) return null;
    return row.stopped ? t("{host} is stopped: start it in the list above first.", { host: row.host }) : t("Waits until the run on {host} ends.", { host: row.host });
  };
  const says = (text: string, reason: string | null) => <>{text}{reason && <em className="row-why">{reason}</em>}</>;

  // A read can find one of them busy: then there is nothing left to ask.
  if (asking && !asking.hosts.every(name => hosts.some(host => host.host === name))) setAsking(null);
  const [first = "", second = ""] = asking?.hosts ?? [];

  function start(test: Test) {
    setAsking(null);
    if (test === "pen-test") {
      // Asked once more if Perception refuses; a run that starts answers it for good.
      setVerified(verified.filter(host => host !== first));
      void exposure.penTest(first);
    }
    if (test === "protect") void exposure.protect(first);
    if (test === "both") void exposure.testBoth(first, second);
  }

  const plan = t("A few minutes after it starts, Perception shows you its test plan in the Defender portal and waits: the tests begin only when you approve it there. They take about an hour.");
  const bills = t("Perception bills each run to its pay-as-you-go plan; Overview shows what Perception has cost so far.");
  const ask = (test: Test, title: string, text: string, button: string) => <Confirm open={asking?.test === test} label={button} disabled={held} onStart={() => start(test)} onCancel={() => setAsking(null)}>
    <strong>{title}</strong>{" "}{text} {bills}
    {view?.perceptionProblem && <p>{t("The app reads again whether a run is already going on before it starts one, and starts nothing if it cannot tell: each run is billed.")}</p>}
  </Confirm>;

  /** The button of a test on these hosts: it starts, or goes to the steps of the first host Perception does not know yet. */
  const button = (test: Test, needed: (ExposureHost | undefined)[], label: string) => {
    const there = needed.filter((host): host is ExposureHost => !!host);
    const missing = there.length === needed.length ? there.find(left) : undefined;
    if (missing) return <button className="button" onClick={() => prepare(missing.host)} title={t("Perception does not know yet that {host} is yours.", { host: missing.host })}>{t("Get {host} ready", { host: missing.host })}</button>;
    return <button className={`button${test === "pen-test" ? " primary" : ""}`} onClick={() => setAsking({ test, hosts: there.map(host => host.host) })} disabled={held || !!asking || there.length < needed.length} title={why}><Icon name="play" size={14} />{label}</button>;
  };

  return <>
    {view && <Going view={view} onError={onError} />}
    <Said outcome={outcome} by={["own", "pen-test", "both", "protect"]} />
    <Row title={t("Pen test")} text={says(t("Finds the web app's weaknesses and writes a report. It changes nothing."), waits())}>
      {hosts.length > 1 && <select className="host-pick" value={target?.host ?? ""} onChange={event => onPick(event.target.value)} aria-label={t("Host to test")}>{hosts.map(host => <option key={host.host} value={host.host}>{host.host}</option>)}</select>}
      {!guide && button("pen-test", [target], t("Start the pen test"))}
    </Row>
    {guide && !asking && <OwnerSteps key={target.host} row={target} held={held} saving={busy === "own"} reading={reading} verified={verified.includes(target.host)}
      onSave={token => void exposure.own(target.host, token)} onRead={() => void exposure.read()} onVerified={() => setVerified([...verified, target.host])}
      onStart={() => setAsking({ test: "pen-test", hosts: [target.host] })} onError={onError} />}
    {ask("pen-test", t("Start Perception's Run web pen test on {host}?", { host: first }), `${t("It attacks the host to find its weaknesses and writes a report; it changes nothing in the WAF.")} ${plan}`, t("Start the pen test"))}
    {hasWaf ? <>
      <Row title={t("Compare with and without the WAF")} text={says(t("Tests the same app twice, so the two reports show what the WAF stops. Two runs are billed."), waits("juice-waf", "juice"))}>
        {button("both", [guarded, open], t("Test both hosts"))}
      </Row>
      {ask("both", t("Start a pen test on {host} and on {other}?", { host: first, other: second }), `${t("It attacks both hosts to find their weaknesses and writes a report for each; it changes nothing in the WAF.")} ${plan}`, t("Test both hosts"))}
      <Row title={t("Protect web app")} text={says(t("Finds the weaknesses and drafts WAF rules that block them."), waits("juice-waf"))}>
        {button("protect", [guarded], t("Start Protect web app"))}
      </Row>
      {ask("protect", t("Start Perception's Protect web app on {host}?", { host: first }), t("It finds the host's weaknesses and drafts WAF rules. When Perception submits them, you approve them in the Defender portal; when it does not, its report lists them for you to add by hand. The first rules only log and do not block. It often runs for two hours or more."), t("Start Protect web app"))}
    </> : <OptionOff text={t("Turn on Juice Shop behind Azure WAF in Lab options to compare the two and to let Perception draft WAF rules.")} onOptions={onOptions} />}
  </>;
}

/** Where the reports are, what EASM keeps, and Reset WAF to put the policy back. */
export function Results({ lab, waf, exposure, locked, why, runOperation, onDone, onError }: {
  lab: LabProfile; waf: WafView | null; exposure: Exposure | null; locked: boolean; why?: string;
  runOperation: RunOperation; onDone: () => void; onError: (value: unknown) => void;
}) {
  const [asking, setAsking] = useState(false);
  const view = exposure?.view ?? null;
  const held = locked || !!exposure?.busy || !!exposure?.reading;
  const outside = view?.discovery?.outside.length ?? 0;
  async function reset() {
    setAsking(false);
    await runOperation(lab.labId, "hydrate", () => invoke("scenario_run", { labId: lab.labId, action: "waf-reset" }));
    onDone();
  }
  const link = (text: string, url: string) => <button className="button ghost" onClick={() => openLink(url).catch(onError)}>{text}<Icon name="external" size={13} /></button>;
  return <Part name="results">
    <KeyText className="panel-copy">{t("Perception's test plans and reports are in the Defender portal, under Perception > Sessions.")}</KeyText>
    <div className="form-actions">
      {link(t("Open the Defender portal"), DEFENDER_URL)}
      {view?.workspace && link(t("Open EASM inventory"), view.portalUrl)}
      {waf && link(t("Open Juice Shop behind WAF"), `https://${waf.host}`)}
      {waf && link(t("Open Front Door and the WAF policy"), groupUrl(lab, waf.resourceGroup))}
    </div>
    {waf && <>
      <KeyText className="panel-copy">{t("https://{host} reaches the second Juice Shop through Azure Front Door {tier} and its WAF policy {policy}. Perception's Web App Risk Reduction Agent may change this policy to block what it found.", { host: waf.host, tier: waf.tier, policy: waf.policy })}</KeyText>
      {waf.resetUnfinished && <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{t("The last Reset WAF did not finish, so the policy may not be back as it started yet. Choose Reset WAF again, or Continue hydrating on Hydrate, to finish it.")}</KeyText></div>}
    </>}
    {(waf || view) && <div className="form-actions">
      {waf && <button className="button" onClick={() => setAsking(true)} disabled={locked || asking} title={why ?? t("Puts the WAF policy back as it started, after Perception's agent changed it")}><Icon name="undo" size={15} />{t("Reset WAF")}</button>}
      {exposure && view && <button className="button" onClick={() => void exposure.discover()} disabled={held || !view.workspace} title={why ?? (view.workspace ? t("Asks Defender EASM to look at the lab's host names again") : t("Continue hydrating makes the EASM workspace first"))}><Icon name="refresh" size={15} spin={exposure.busy === "discover"} />{t("Run discovery again")}</button>}
      {exposure && outside > 0 && <button className="button" onClick={() => void exposure.setAside()} disabled={held} title={why ?? t("Marks them dismissed in EASM, so they are not billed. You can bring them back in the EASM inventory.")}><Icon name="undo" size={15} />{t("Set aside what is not the lab's")}</button>}
    </div>}
    {waf && <Confirm open={asking} label={t("Reset WAF")} icon="undo" disabled={locked} onStart={() => void reset()} onCancel={() => setAsking(false)}>
      {t("Reset WAF puts policy {policy} back as it started: Detection mode, no custom rules. Rules that you or Perception's agent added are removed. Front Door and Juice Shop stay as they are. It takes 1 to 3 minutes and costs nothing extra.", { policy: waf.policy })}
    </Confirm>}
    {exposure && <Said outcome={exposure.outcome} by={["discover", "set-aside"]} />}
  </Part>;
}
