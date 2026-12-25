import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { dateLocale, t, tx } from "../i18n";
import { useOneRead } from "../one-read";
import { Icon, useCopy, engineError, openLink } from "../ui";
import { MissingPermissions } from "../components/MissingPermissions";
import { NeedSignIn, ReadProblem } from "../components/PageParts";
import { Confirm, OptionOff, Part, PracticeHeading, Row, StateChip, type PracticeProps } from "../components/Practice";
import { juiceHostName, juiceWafHostName, targetsZone, type RunOperation } from "../lab-view";
import { useLabStatus, useScenario } from "../lab-reads";
import { DEFENDER_URL, groupUrl } from "../lab-links";
import { practiceState, type PracticeState } from "./states";
import type { ExposureHost, ExposureView, LabProfile, PerceptionRun, WafView } from "../types";

/** What Perception can be started with here; "both" tests the app with and without the WAF. */
export type Test = "pen-test" | "both" | "protect";

/** Which way a Perception run went, for its row. */
export function runTone(run?: PerceptionRun | null): "run" | "ok" | "bad" | "none" {
  if (!run) return "none";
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

/** The Juice Shop without the WAF, when it can be tested next to the one behind it. */
export function withoutWaf(hosts: ExposureHost[]): ExposureHost | undefined {
  return hosts.find(h => h.origin === "juice" && testable(h));
}

/** Whether something the page shows still goes on: a Perception run or a discovery. */
export function working(view: ExposureView | null): boolean {
  const discovery = view?.discovery?.state ?? "";
  return !!view && (view.hosts.some(h => h.lastRun?.holds) || (!!discovery && !["completed", "failed"].includes(discovery)));
}

/** Whether Perception can start on the host now: its owner check is not missing, it is not stopped, and no run holds it. */
export function testable(host: ExposureHost): boolean {
  return host.owner !== "missing" && !host.stopped && !host.lastRun?.holds;
}

/** How often the page reads by itself while something goes on. */
const EVERY_MS = 60_000;

/** Hosts EASM found by itself that Perception has not tested yet. */
export function newHosts(hosts: ExposureHost[]): ExposureHost[] {
  return hosts.filter(h => h.origin === "found" && !h.lastRun);
}

type Action = Test | "discover" | "set-aside" | "stop" | "start";

/** How the last action ended; said beside the button that started it. */
interface Outcome { action: Action; text: string; failed: boolean }

function Said({ outcome, by }: { outcome: Outcome | null; by: Action[] }) {
  if (!outcome || !by.includes(outcome.action)) return null;
  return <div className={`notice ${outcome.failed ? "turn" : "ok"}`} role="status"><Icon name={outcome.failed ? "warning" : "check"} size={17} /><div>{outcome.text}</div></div>;
}

/**
 * What Defender EASM and Perception know of the lab's hosts, and the actions
 * on them. Read when the page opens, when an operation ends (it may have made
 * the workspace or a host), after each action, and every minute while a run
 * or a discovery goes on.
 */
function useExposure(lab: LabProfile, on: boolean, locked: boolean, onError: (value: unknown) => void) {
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
  const follow = on && working(view);
  useEffect(() => {
    if (!follow) return;
    const timer = window.setInterval(() => void read(true), EVERY_MS);
    return () => window.clearInterval(timer);
  }, [follow, read]);

  const call = (action: "discover" | "set-aside" | "pen-test" | "protect" | "stop" | "start", host?: string) =>
    invoke("exposure_action", { labId: lab.labId, action, host: host ?? null, session: null });

  /** Runs one action and says how it went, then reads the page again. */
  async function act(action: Action, work: () => Promise<string>, explain = (reason: string) => reason) {
    setBusy(action); setOutcome(null);
    try { setOutcome({ action, text: await work(), failed: false }); } catch (value) {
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
  return { view, busy, reading, unread, outcome, read, discover, setAside, penTest, protect, testBoth, run };
}

type Exposure = ReturnType<typeof useExposure>;

/**
 * Try the lab > Web app attack and defense: Juice Shop's hosts as Defender
 * EASM and Perception see them, the tests Perception can run on them, and
 * what puts the WAF back.
 */
export function WebAppPage({ lab, signedIn, operation, locked, why, runOperation, onConnect, onOptions, onError }: PracticeProps & { runOperation: RunOperation }) {
  const { view: scenario, problem: scenarioProblem, read: readScenario } = useScenario(lab, operation);
  const { status } = useLabStatus(lab, operation);
  const easm = !!lab.options?.easm;
  // Without EASM it is read for DVWA and WebGoat: which of them run.
  const exposure = useExposure(lab, signedIn && (easm || !!targetsZone(lab.options)), locked, onError);
  const heading = <PracticeHeading practice="webapp" text={t("The lab's web apps have weak spots on purpose. Let Perception attack them, and see what a web application firewall (WAF) stops.")} />;

  if (!lab.options?.juiceShop) return <>{heading}
    <OptionOff text={t("Juice Shop is off for this lab. Turn it on in Lab options, then choose Continue hydrating on Hydrate.")} onOptions={onOptions} /></>;
  const waf = scenario?.waf ?? null;
  return <>
    {heading}
    {!signedIn && <NeedSignIn onGo={onConnect} />}
    {easm && <MissingPermissions page="webapp" labId={lab.labId} signedIn={signedIn} onConnect={onConnect} />}
    {scenarioProblem && <ReadProblem text={tx(scenarioProblem)} onAgain={() => void readScenario()} />}
    <Part name="ready">
      {easm ? signedIn ? <Hosts exposure={exposure} locked={locked} why={why} onError={onError} /> : <p className="panel-copy">{t("Sign in on Connect to see what Defender EASM found.")}</p>
        : <PlainHosts lab={lab} state={practiceState("webapp", lab, status, scenario)} waf={scenario ? !!waf : undefined} exposure={exposure} locked={locked} why={why} />}
    </Part>
    <Part name="try">
      {easm ? <Tests exposure={exposure} locked={locked} why={why} onOptions={onOptions} hasWaf={!!lab.options.juiceWaf} />
        : !juiceHostName(lab.options)
        ? <OptionOff text={t("Perception tests a web app only at a host name you own. Enter your domain for Juice Shop in Lab options, then choose Continue hydrating on Hydrate.")} onOptions={onOptions} />
        : <>
          <p className="panel-copy">{t("Start Run web pen test or Protect web app on Perception playbooks. Perception tests a host name only after you verify it: in Perception > Approved targets, add it and its _msft-verify TXT record.")}</p>
          <OptionOff text={t("With the Defender EASM option on, this page starts them for you and follows each run.")} onOptions={onOptions} />
        </>}
    </Part>
    <Results lab={lab} waf={waf} exposure={easm ? exposure : null} locked={locked} why={why} runOperation={runOperation} onDone={() => void readScenario()} onError={onError} />
  </>;
}

/** The lab's web apps by their host names, for a lab without Defender EASM. */
export function PlainHosts({ lab, state, waf, exposure, locked, why }: { lab: LabProfile; state: PracticeState; /** Front Door with the WAF is built; undefined until the lab's record was read. */ waf?: boolean; exposure?: Pick<Exposure, "view" | "busy" | "reading" | "outcome" | "run">; locked?: boolean; why?: string }) {
  const options = lab.options!;
  const view = exposure?.view;
  // Also one turned off in Lab options that still runs.
  const apps = (["dvwa", "webgoat"] as const).map(app => ({ app, row: view?.hosts.find(host => host.origin === app) })).filter(({ app, row }) => options[app] || row);
  return <>
    <Row title={juiceHostName(options) || t("Juice Shop")} text={t("Juice Shop, no WAF")}><StateChip state={state} /></Row>
    {options.juiceWaf && <Row title={juiceWafHostName(options)} text={t("Azure Front Door with WAF")}>{waf !== undefined && <StateChip state={waf ? { tone: "ok", text: t("Ready") } : { tone: "turn", text: t("Not built yet") }} />}</Row>}
    {apps.map(({ app, row }) => <Row key={app} title={`${app}.${targetsZone(options)}`} text={originText(app)}>
      {row && <><StateChip state={row.stopped ? { tone: "off", text: t("Stopped") } : { tone: "ok", text: t("Ready") }} />
        <StopOrStart row={row} exposure={exposure!} locked={locked} why={why} /></>}
    </Row>)}
    <Said outcome={exposure?.outcome ?? null} by={["stop", "start"]} />
  </>;
}

/** Stops DVWA or WebGoat, or starts it again. */
function StopOrStart({ row, exposure, locked, why }: { row: ExposureHost; exposure: Pick<Exposure, "busy" | "reading" | "run">; locked?: boolean; why?: string }) {
  return <button className="button small ghost" onClick={() => void exposure.run(row.stopped ? "start" : "stop", row.host)} disabled={locked || !!exposure.busy || exposure.reading} title={why}>{row.stopped ? t("Start") : t("Stop")}</button>;
}

/** What EASM found of the lab, whether Perception may test each host, and its last run. */
export function Hosts({ exposure, locked, why, onError }: { exposure: Exposure; locked: boolean; why?: string; onError: (value: unknown) => void }) {
  const { view, reading, unread, read } = exposure;
  const [record, setRecord] = useState<string | null>(null);
  const { copied, refused, copy } = useCopy();
  if (!view) return <>
    {reading && <div className="empty-state"><Icon name="refresh" size={24} spin /><span>{t("Reading what Defender EASM and Perception know…")}</span><small>{t("Usually a few seconds. If Microsoft does not answer within a minute, the page shows the rest and says what is missing.")}</small></div>}
    {unread && !reading && <ReadProblem text={tx(unread)} onAgain={() => void read()} />}
  </>;
  const discovery = discoveryText(view);
  const outside = view.discovery?.outside.length ?? 0;
  // Not read is not the same as never tested.
  const found = view.perceptionProblem ? [] : newHosts(view.hosts);
  const notAllowed = <span className="faint" role="status">{t("This computer did not allow copying. Select the text and copy it yourself.")}</span>;
  return <>
    <p className="panel-copy">{t("Defender EASM looks at the lab from the internet, starting from its own host names. This is what it found.")}</p>
    {unread && <ReadProblem text={tx(unread)} reading={reading} onAgain={() => void read()} />}
    {!view.workspace && <div className="notice turn"><Icon name="hand" size={17} /><div>{t("Hydrate has not made the Defender EASM workspace yet. Choose Continue hydrating on Hydrate, which shows its cost first.")}</div></div>}
    {[view.easmProblem, view.perceptionProblem].filter(Boolean).map((text, index) => <div key={index} className="notice turn" role="status"><Icon name="warning" size={17} /><div>{tx(text!)}</div></div>)}
    <div className="exposure-summary">
      <div><span>{t("Last discovery")}</span><strong>{discovery.value}</strong><small>{discovery.note}</small></div>
      <div><span>{t("Web hosts")}</span><strong>{view.hosts.length}</strong><small>{t("{count} found by EASM", { count: view.hosts.filter(h => h.seen).length })}</small></div>
      <div><span>{t("Not the lab's")}</span><strong>{outside}</strong><small>{outside > 0 ? t("Billed until set aside") : t("Nothing to set aside")}</small></div>
      <div><span>{t("Billed by EASM")}</span><strong>{view.discovery?.billable ?? "–"}</strong><small>{t("US$0.011 each a day, after the first 30 days")}</small></div>
    </div>
    {found.length > 0 && <div className="notice turn" role="status"><Icon name="sparkle" size={17} /><div>
      {t("Defender EASM found a host nobody has tested yet: {hosts}. Prove you own it (Show TXT record), then choose it for a pen test below.", { hosts: found.map(h => h.host).join(", ") })}
    </div></div>}
    {view.hosts.length > 0 && <div className="exposure-rows" role="list" aria-label={t("Hosts EASM found")}>
      <div className="exposure-row head" aria-hidden="true"><span>{t("Host")}</span><span>{t("Owner check")}</span><span>{t("Last Perception run")}</span><span>{t("WAF")}</span><span /></div>
      {view.hosts.map(row => {
        const tone = runTone(row.lastRun);
        const open = record === row.host && row.record;
        // Verified hosts of the lab need no record any more.
        const vulnerable = row.origin === "dvwa" || row.origin === "webgoat";
        const needsRecord = row.owner === "missing" || (!row.lastRun?.holds && (row.origin === "found" || !row.record?.value));
        return <div key={row.host} className={`exposure-row${row.origin === "found" ? " new" : ""}`} role="listitem">
          <span className="exposure-host"><code>{row.host}</code><small>{originText(row.origin)}
            {row.origin === "found" && !row.lastRun && !view.perceptionProblem && <em className="chip turn"><Icon name="sparkle" size={12} />{t("New")}</em>}
            {row.stopped && <em className="chip"><Icon name="clock" size={12} />{t("Stopped")}</em>}
            {!row.seen && row.origin !== "found" && <span className="faint">{t("not seen by EASM yet")}</span>}</small></span>
          <span>{row.owner === "verified" ? <span className="chip ok"><Icon name="check" size={12} />{t("Verified")}</span>
            : row.owner === "unchecked" ? <span className="chip" title={t("Perception checks the _msft-verify record itself when the run starts.")}><Icon name="clock" size={12} />{row.origin === "found" || !row.record?.value ? t("Perception checks") : t("DNS not checked")}</span>
            : <span className="chip turn"><Icon name="key" size={12} />{t("Add TXT record")}</span>}</span>
          <span className={`exposure-run ${tone}`}><Icon name={tone === "run" ? "refresh" : tone === "ok" ? "check" : tone === "bad" ? "warning" : "clock"} size={13} spin={tone === "run"} />{!row.lastRun && view.perceptionProblem ? t("Could not be read") : runText(row.lastRun)}</span>
          <span className="exposure-waf">{row.waf ? tx(row.waf) : <span className="faint">{t("No WAF")}</span>}</span>
          <span className="exposure-actions">
            {needsRecord && <button className={`button small${row.owner === "missing" ? "" : " ghost"}`} onClick={() => setRecord(record === row.host ? null : row.host)}>{record === row.host ? t("Hide TXT record") : t("Show TXT record")}</button>}
            {vulnerable && <StopOrStart row={row} exposure={exposure} locked={locked} why={why} />}
            {row.lastRun && <button className="button small ghost" onClick={() => openLink(DEFENDER_URL).catch(onError)}>{t("Open in Defender")}<Icon name="external" size={12} /></button>}
          </span>
          {row.lastRun?.noReport && <div className="notice turn exposure-confirm"><Icon name="warning" size={17} /><div>{t("Perception finished this run without a report, so it did not test. Open it in the Defender portal to see why, then start it again.")}</div></div>}
          {open && row.record && <div className="notice turn exposure-confirm"><Icon name="key" size={17} /><div>
            {row.origin === "found"
              ? t("Perception tests {host} only after you prove you own it. In Perception > Approved targets, add {host}; Perception shows a token. Add this TXT record at your DNS provider with that token as its value.", { host: row.host })
              : vulnerable ? t("Perception tests {host} only after you prove you own it. In Perception > Approved targets, add {host}; Perception shows a token. Paste it in Lab options, then choose Continue hydrating: the app writes this TXT record itself.", { host: row.host })
              : t("Perception tests {host} only after you prove you own it. In Perception > Approved targets, add {host}; Perception shows a token. Add this TXT record at your DNS provider, and paste the token in Lab options so the app checks it.", { host: row.host })}
            <div className="record-line"><code>{row.record.kind} {row.record.name}</code> <code>{row.record.value || t("(the token Perception shows)")}</code></div>
            <div className="form-actions">
              <button className="button small" onClick={() => copy(row.host, row.record?.name ?? "")}>{copied === row.host ? t("Copied") : t("Copy the record name")}</button>
              {refused === row.host && notAllowed}
            </div>
          </div></div>}
        </div>;
      })}
    </div>}
    <Said outcome={exposure.outcome} by={["stop", "start"]} />
    <div className="form-actions">
      <button className="button ghost" onClick={() => void read()} disabled={!!exposure.busy || reading}><Icon name="refresh" size={15} spin={reading} />{t("Read again")}</button>
      <button className="button ghost" onClick={() => copy("hosts", view.hosts.map(h => h.host).join("\n"))}>{copied === "hosts" ? t("Copied") : t("Copy the host list")}</button>
      {refused === "hosts" && notAllowed}
    </div>
  </>;
}

/** The three things Perception can do with the hosts, each asked for before it starts. */
export function Tests({ exposure, locked, why, hasWaf, onOptions }: { exposure: Exposure; locked: boolean; why?: string; hasWaf: boolean; onOptions: () => void }) {
  const { view, busy, reading, outcome } = exposure;
  // The question on screen, with the hosts it names: a later read does not change them.
  const [asking, setAsking] = useState<{ test: Test; hosts: string[] } | null>(null);
  const [picked, setPicked] = useState("");
  const hosts = view?.hosts.filter(testable) ?? [];
  const guarded = hosts.find(host => host.origin === "juice-waf");
  const open = view ? withoutWaf(view.hosts) : undefined;
  const target = hosts.find(host => host.host === picked) ?? guarded ?? hosts[0];
  // A read shows what runs already: no run starts on a page that is out of date.
  const held = locked || !!busy || reading;
  const none = !view ? undefined : t("No host is free to test: a run goes on, or its TXT record is missing.");

  // A read can find one of them busy: then there is nothing left to ask.
  if (asking && !asking.hosts.every(name => hosts.some(host => host.host === name))) setAsking(null);
  const [first = "", second = ""] = asking?.hosts ?? [];

  function start(test: Test) {
    setAsking(null);
    if (test === "pen-test") void exposure.penTest(first);
    if (test === "protect") void exposure.protect(first);
    if (test === "both") void exposure.testBoth(first, second);
  }

  const plan = t("A few minutes after it starts, Perception shows you its test plan in the Defender portal and waits: the tests begin only when you approve it there. They take about an hour.");
  const bills = t("Perception bills each run to its pay-as-you-go plan; Overview shows what Perception has cost so far.");
  const ask = (test: Test, title: string, text: string, button: string) => <Confirm open={asking?.test === test} label={button} disabled={held} onStart={() => start(test)} onCancel={() => setAsking(null)}>
    <strong>{title}</strong>{" "}{text} {bills}
    {view?.perceptionProblem && <p>{t("The app reads again whether a run is already going on before it starts one, and starts nothing if it cannot tell: each run is billed.")}</p>}
  </Confirm>;

  return <>
    <Said outcome={outcome} by={["pen-test", "both", "protect"]} />
    <Row title={t("Pen test")} text={t("Finds the web app's weaknesses and writes a report. It changes nothing.")}>
      {hosts.length > 1 && <select className="host-pick" value={target?.host ?? ""} onChange={event => setPicked(event.target.value)} aria-label={t("Host to test")}>{hosts.map(host => <option key={host.host} value={host.host}>{host.host}</option>)}</select>}
      <button className="button primary" onClick={() => target && setAsking({ test: "pen-test", hosts: [target.host] })} disabled={held || !!asking || !target} title={why ?? (target ? undefined : none)}><Icon name="play" size={14} />{t("Start the pen test")}</button>
    </Row>
    {ask("pen-test", t("Start Perception's Run web pen test on {host}?", { host: first }), `${t("It attacks the host to find its weaknesses and writes a report; it changes nothing in the WAF.")} ${plan}`, t("Start the pen test"))}
    {hasWaf ? <>
      <Row title={t("Compare with and without the WAF")} text={t("Tests the same app twice, so the two reports show what the WAF stops. Two runs are billed.")}>
        <button className="button" onClick={() => guarded && open && setAsking({ test: "both", hosts: [guarded.host, open.host] })} disabled={held || !!asking || !guarded || !open} title={why ?? (guarded && open ? undefined : none)}><Icon name="play" size={14} />{t("Test both hosts")}</button>
      </Row>
      {ask("both", t("Start a pen test on {host} and on {other}?", { host: first, other: second }), `${t("It attacks both hosts to find their weaknesses and writes a report for each; it changes nothing in the WAF.")} ${plan}`, t("Test both hosts"))}
      <Row title={t("Protect web app")} text={t("Finds the weaknesses and drafts WAF rules that block them.")}>
        <button className="button" onClick={() => guarded && setAsking({ test: "protect", hosts: [guarded.host] })} disabled={held || !!asking || !guarded} title={why ?? (guarded ? undefined : none)}><Icon name="play" size={14} />{t("Start Protect web app")}</button>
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
    <p className="panel-copy">{t("Perception's test plans and reports are in the Defender portal, under Perception > Sessions.")}</p>
    <div className="form-actions">
      {link(t("Open the Defender portal"), DEFENDER_URL)}
      {view?.workspace && link(t("Open EASM inventory"), view.portalUrl)}
      {waf && link(t("Open Juice Shop behind WAF"), `https://${waf.host}`)}
      {waf && link(t("Open Front Door and the WAF policy"), groupUrl(lab, waf.resourceGroup))}
    </div>
    {waf && <>
      <p className="panel-copy">{t("https://{host} reaches the second Juice Shop through Azure Front Door {tier} and its WAF policy {policy}. Perception's Web App Risk Reduction Agent may change this policy to block what it found.", { host: waf.host, tier: waf.tier, policy: waf.policy })}</p>
      {waf.resetUnfinished && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{t("The last Reset WAF did not finish, so the policy may not be back as it started yet. Choose Reset WAF again, or Continue hydrating on Hydrate, to finish it.")}</div></div>}
      <Confirm open={asking} label={t("Reset WAF")} icon="undo" disabled={locked} onStart={() => void reset()} onCancel={() => setAsking(false)}>
        {t("Reset WAF puts policy {policy} back as it started: Detection mode, no custom rules. Rules that you or Perception's agent added are removed. Front Door and Juice Shop stay as they are. It takes 1 to 3 minutes and costs nothing extra.", { policy: waf.policy })}
      </Confirm>
    </>}
    {(waf || view) && <div className="form-actions">
      {waf && <button className="button" onClick={() => setAsking(true)} disabled={locked || asking} title={why ?? t("Puts the WAF policy back as it started, after Perception's agent changed it")}><Icon name="undo" size={15} />{t("Reset WAF")}</button>}
      {exposure && view && <button className="button" onClick={() => void exposure.discover()} disabled={held || !view.workspace} title={why ?? (view.workspace ? t("Asks Defender EASM to look at the lab's host names again") : t("Continue hydrating makes the EASM workspace first"))}><Icon name="refresh" size={15} spin={exposure.busy === "discover"} />{t("Run discovery again")}</button>}
      {exposure && outside > 0 && <button className="button" onClick={() => void exposure.setAside()} disabled={held} title={why ?? t("Marks them dismissed in EASM, so they are not billed. You can bring them back in the EASM inventory.")}><Icon name="undo" size={15} />{t("Set aside what is not the lab's")}</button>}
    </div>}
    {exposure && <Said outcome={exposure.outcome} by={["discover", "set-aside"]} />}
  </Part>;
}
