import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { dateLocale, t, tx } from "../i18n";
import { useConfirmFocus } from "../confirm-focus";
import { useOneRead } from "../one-read";
import { Icon, useCopy, engineError, openLink } from "../ui";
import { BrandChip, ReadProblem } from "./PageParts";
import type { ExposureHost, ExposureView, LabProfile, PerceptionRun } from "../types";

/** The Defender portal, where Perception's sessions show. */
const DEFENDER_URL = "https://security.microsoft.com/";

type Playbook = "pen-test" | "protect";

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
  return t("Found by EASM only");
}

function discoveryText(view: ExposureView): { value: string; note: string } {
  const d = view.discovery;
  if (!view.workspace) return { value: t("Not set up"), note: t("Continue hydrating makes it") };
  if (!d || !d.state) return { value: t("Not run yet"), note: t("Runs weekly once started") };
  if (d.state === "completed") return { value: when(d.completed) || t("Done"), note: t("Runs again every week") };
  if (d.state === "failed") return { value: t("Did not finish"), note: t("Choose Run discovery again") };
  return { value: t("Running"), note: t("Can take a few hours") };
}

/** The Juice Shop without the WAF, when it can be tested next to the one behind it. */
export function withoutWaf(hosts: ExposureHost[]): ExposureHost | undefined {
  return hosts.find(h => h.origin === "juice" && h.owner !== "missing" && runTone(h.lastRun) !== "run");
}

/** Whether something the panel shows still goes on: a Perception run or a discovery. */
export function working(view: ExposureView | null): boolean {
  const discovery = view?.discovery?.state ?? "";
  return !!view && (view.hosts.some(h => h.lastRun?.holds) || (!!discovery && !["completed", "failed"].includes(discovery)));
}

/** How often the panel reads by itself while something goes on. */
const EVERY_MS = 60_000;

/** Hosts EASM found by itself that Perception has not tested yet. */
export function newHosts(hosts: ExposureHost[]): ExposureHost[] {
  return hosts.filter(h => h.origin === "found" && !h.lastRun);
}

/**
 * Perception scenarios > External attack surface: what Defender EASM found
 * of the lab, whether Perception may test each host, its last Perception
 * run and the WAF in front of it, and the buttons that start Perception.
 */
export function ExposurePanel({ lab, signedIn, locked, why, onSignIn, onError }: {
  lab: LabProfile; signedIn: boolean; locked: boolean; why?: string;
  onSignIn: () => void; onError: (value: unknown) => void;
}) {
  const [view, setView] = useState<ExposureView | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const [problem, setProblem] = useState<{ reason: string; started?: string; other?: string } | null>(null);
  // Why the page could not be read, apart from what a button's action said.
  const [unread, setUnread] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [asking, setAsking] = useState<{ host: string; playbook: Playbook } | null>(null);
  const [record, setRecord] = useState<string | null>(null);
  const { copied, refused, copy } = useCopy();
  const question = useConfirmFocus<HTMLDivElement>(!!asking);

  const read = useOneRead(useCallback(async () => {
    setReading(true);
    try { setView(await invoke<ExposureView>("exposure_view", { labId: lab.labId })); setUnread(null); } catch (value) { setUnread(engineError(value)); } finally { setReading(false); }
  }, [lab.labId]));

  useEffect(() => { if (signedIn) void read(); }, [signedIn, read]);
  // Again when an operation ends: it may have made the workspace or a host.
  const wasLocked = useRef(locked);
  useEffect(() => {
    if (wasLocked.current && !locked) void read();
    wasLocked.current = locked;
  }, [locked, read]);
  // And every minute while a run or a discovery goes on.
  const follow = signedIn && working(view);
  useEffect(() => {
    if (!follow) return;
    const timer = window.setInterval(() => void read(true), EVERY_MS);
    return () => window.clearInterval(timer);
  }, [follow, read]);

  async function act(action: "discover" | "set-aside" | Playbook, host?: string) {
    setAsking(null); setBusy(action); setProblem(null); setDone(null);
    try {
      await invoke("exposure_action", { labId: lab.labId, action, host: host ?? null, session: null });
      setDone(action === "discover" ? t("Defender EASM started its discovery again. It can take a few hours; this page shows the result once it is done.")
        : action === "set-aside" ? t("Set aside what EASM confirmed that is not the lab's, so EASM stops billing it.")
        : action === "pen-test" ? t("Perception started a pen test on {host}. In a few minutes it shows its test plan in the Defender portal, under Perception > Sessions: approve it there and the tests begin. Follow the run here.", { host: host ?? "" })
        : t("Perception started {playbook} on {host}. Follow it here and in the Defender portal.", { playbook: t("Protect web app"), host: host ?? "" }));
    } catch (value) { setProblem({ reason: engineError(value) }); }
    setBusy(null);
    await read();
  }

  /** Pen tests the host behind the WAF and the same app without it, to compare. */
  async function testBoth(protectedHost: string, openHost: string) {
    setAsking(null); setBusy("pen-test"); setProblem(null); setDone(null);
    const started: string[] = [];
    try {
      for (const host of [protectedHost, openHost]) {
        await invoke("exposure_action", { labId: lab.labId, action: "pen-test", host, session: null });
        started.push(host);
      }
      setDone(t("Perception started a pen test on both hosts. In a few minutes each shows its test plan in the Defender portal, under Perception > Sessions: approve both and the tests begin. When both are done, compare their reports: what only {open} shows is what the WAF stops.", { open: openHost }));
    } catch (value) {
      setProblem({ reason: engineError(value), started: started[0], other: openHost });
    }
    setBusy(null);
    await read();
  }

  const heading = <div className="panel-title"><BrandChip brand="security" icon="globe" /><h2>{t("External attack surface")}</h2></div>;
  const intro = <p className="panel-copy">{t("Defender EASM looks at the lab from the internet, starting from its own host names. Below is what it found. Pick a host for Perception: Pen test finds weaknesses, Protect web app also drafts WAF rules.")}</p>;

  if (!signedIn) return <section className="panel form-panel">{heading}{intro}
    <div className="notice turn"><Icon name="key" size={17} /><div>{t("Sign in on Connect to see what Defender EASM found.")} <button className="button small" onClick={onSignIn}>{t("Open Connect")}</button></div></div>
  </section>;

  const problemText = problem && (problem.started ? t("The pen test on {host} started; the one on {other} did not: {reason}", { host: problem.started, other: problem.other ?? "", reason: tx(problem.reason) }) : tx(problem.reason));
  const discovery = view ? discoveryText(view) : null;
  const outside = view?.discovery?.outside.length ?? 0;
  // Not read is not the same as never tested.
  const found = view && !view.perceptionProblem ? newHosts(view.hosts) : [];
  const open = view ? withoutWaf(view.hosts) : undefined;
  // A read shows what runs already: no run starts on a page that is out of date.
  const held = locked || !!busy || reading;
  return <section className="panel form-panel">
    {heading}
    {intro}
    {!view && reading && <div className="empty-state"><Icon name="refresh" size={24} spin /><span>{t("Reading what Defender EASM and Perception know…")}</span><small>{t("Usually a few seconds. If Microsoft does not answer within a minute, the page shows the rest and says what is missing.")}</small></div>}
    {unread && !(reading && !view) && <ReadProblem text={tx(unread)} reading={reading} onAgain={() => void read()} />}
    {problemText && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{problemText}</div></div>}
    {done && <div className="notice ok" role="status"><Icon name="check" size={17} /><div>{done}</div></div>}
    {view && !view.workspace && <div className="notice turn"><Icon name="hand" size={17} /><div>{t("Hydrate has not made the Defender EASM workspace yet. Choose Continue hydrating on Hydrate, which shows its cost first.")}</div></div>}
    {view?.easmProblem && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{tx(view.easmProblem)}</div></div>}
    {view?.perceptionProblem && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{tx(view.perceptionProblem)}</div></div>}
    {view && discovery && <div className="exposure-summary">
      <div><span>{t("Last discovery")}</span><strong>{discovery.value}</strong><small>{discovery.note}</small></div>
      <div><span>{t("Web hosts")}</span><strong>{view.hosts.length}</strong><small>{t("{count} found by EASM", { count: view.hosts.filter(h => h.seen).length })}</small></div>
      <div><span>{t("Not the lab's")}</span><strong>{outside}</strong><small>{outside > 0 ? t("Billed until set aside") : t("Nothing to set aside")}</small></div>
      <div><span>{t("Billed by EASM")}</span><strong>{view.discovery?.billable ?? "–"}</strong><small>{t("US$0.011 each a day, after the first 30 days")}</small></div>
    </div>}
    {found.length > 0 && <div className="notice turn" role="status"><Icon name="sparkle" size={17} /><div>
      {t("Defender EASM found a host nobody has tested yet: {hosts}. Prove you own it (Show TXT record), then choose Pen test on its row.", { hosts: found.map(h => h.host).join(", ") })}
    </div></div>}
    {view && view.hosts.length > 0 && <div className="exposure-rows" role="list" aria-label={t("Hosts EASM found")}>
      <div className="exposure-row head" aria-hidden="true"><span>{t("Host")}</span><span>{t("Owner check")}</span><span>{t("Last Perception run")}</span><span>{t("WAF")}</span><span /></div>
      {view.hosts.map(row => {
        const tone = runTone(row.lastRun);
        const showRecord = record === row.host && row.record;
        return <div key={row.host} className={`exposure-row${row.origin === "found" ? " new" : ""}`} role="listitem">
          <span className="exposure-host"><code>{row.host}</code><small>{originText(row.origin)}
            {row.origin === "found" && !row.lastRun && !view.perceptionProblem && <em className="chip turn"><Icon name="sparkle" size={12} />{t("New")}</em>}
            {!row.seen && row.origin !== "found" && <span className="faint">{t("not seen by EASM yet")}</span>}</small></span>
          <span>{row.owner === "verified" ? <span className="chip ok"><Icon name="check" size={12} />{t("Verified")}</span>
            : row.owner === "unchecked" ? <span className="chip" title={t("Perception checks the _msft-verify record itself when the run starts.")}><Icon name="clock" size={12} />{row.origin === "found" || !row.record?.value ? t("Perception checks") : t("DNS not checked")}</span>
            : <span className="chip turn"><Icon name="key" size={12} />{t("Add TXT record")}</span>}</span>
          <span className={`exposure-run ${tone}`}><Icon name={tone === "run" ? "refresh" : tone === "ok" ? "check" : tone === "bad" ? "warning" : "clock"} size={13} spin={tone === "run"} />{!row.lastRun && view.perceptionProblem ? t("Could not be read") : runText(row.lastRun)}</span>
          <span className="exposure-waf">{row.waf ? tx(row.waf) : <span className="faint">{t("No WAF")}</span>}</span>
          <span className="exposure-actions">
            {row.owner === "missing" ? <button className="button small" onClick={() => setRecord(record === row.host ? null : row.host)}>{record === row.host ? t("Hide TXT record") : t("Show TXT record")}</button>
              : row.lastRun?.holds ? <button className="button small ghost" onClick={() => openLink(DEFENDER_URL).catch(onError)}>{t("Open in Defender")}<Icon name="external" size={12} /></button>
              : <>
                {(row.origin === "found" || !row.record?.value) && <button className="button small ghost" onClick={() => setRecord(record === row.host ? null : row.host)}>{record === row.host ? t("Hide TXT record") : t("Show TXT record")}</button>}
                <button className="button small" onClick={() => setAsking({ host: row.host, playbook: "pen-test" })} disabled={held} title={why}>{t("Pen test")}</button>
                {row.origin === "juice-waf" && <button className="button small" onClick={() => setAsking({ host: row.host, playbook: "protect" })} disabled={held} title={why}>{t("Protect web app")}</button>}
              </>}
          </span>
          {row.lastRun?.noReport && <div className="notice turn exposure-confirm"><Icon name="warning" size={17} /><div>{t("Perception finished this run without a report, so it did not test. Open it in the Defender portal to see why, then start it again.")}</div></div>}
          {showRecord && row.record && <div className="notice turn exposure-confirm"><Icon name="key" size={17} /><div>
            {row.origin === "found"
              ? t("Perception tests {host} only after you prove you own it. In Perception > Approved targets, add {host}; Perception shows a token. Add this TXT record at your DNS provider with that token as its value.", { host: row.host })
              : t("Perception tests {host} only after you prove you own it. In Perception > Approved targets, add {host}; Perception shows a token. Add this TXT record at your DNS provider, and paste the token in Lab options so the app checks it.", { host: row.host })}
            <div className="record-line"><code>{row.record.kind} {row.record.name}</code> <code>{row.record.value || t("(the token Perception shows)")}</code></div>
            <div className="form-actions">
              <button className="button small" onClick={() => copy(row.host, row.record?.name ?? "")}>{copied === row.host ? t("Copied") : t("Copy the record name")}</button>
              {refused === row.host && <span className="faint" role="status">{t("This computer did not allow copying. Select the text and copy it yourself.")}</span>}
            </div>
          </div></div>}
          {asking?.host === row.host && <div ref={question} tabIndex={-1} className="notice turn exposure-confirm" role="alertdialog" aria-label={asking.playbook === "protect" ? t("Start Protect web app") : t("Start the pen test")}><Icon name="hand" size={17} /><div>
            <strong>{asking.playbook === "protect" ? t("Start Perception's Protect web app on {host}?", { host: row.host }) : t("Start Perception's Run web pen test on {host}?", { host: row.host })}</strong>{" "}
            {asking.playbook === "pen-test" ? t("It attacks the host to find its weaknesses and writes a report; it changes nothing in the WAF. A few minutes after it starts, Perception shows you its test plan in the Defender portal and waits: the tests begin only when you approve it there. They take about an hour. Perception bills each run to its pay-as-you-go plan; Lab overview shows what Perception has cost so far.") : t("It finds the host's weaknesses and drafts WAF rules. When Perception submits them, you approve them in the Defender portal; when it does not, its report lists them for you to add by hand. The first rules only log and do not block. It often runs for two hours or more. Perception bills each run to its pay-as-you-go plan; Lab overview shows what Perception has cost so far.")}
            {view.perceptionProblem && <p>{t("The app reads again whether a run is already going on before it starts one, and starts nothing if it cannot tell: each run is billed.")}</p>}
            <div className="form-actions">
              <button className="button primary small" onClick={() => act(asking.playbook, row.host)} disabled={held}><Icon name="play" size={13} />{asking.playbook === "protect" ? t("Start Protect web app") : t("Start the pen test")}</button>
              {asking.playbook === "pen-test" && row.origin === "juice-waf" && open && <button className="button small" onClick={() => testBoth(row.host, open.host)} disabled={held} title={t("Also tests {host}, the same Juice Shop without the WAF. Two runs are billed.", { host: open.host })}>{t("Test it with and without the WAF")}</button>}
              <button className="button ghost small" onClick={() => setAsking(null)}>{t("Cancel")}</button>
            </div>
          </div></div>}
        </div>;
      })}
    </div>}
    {view && <div className="form-actions">
      <button className="button" onClick={() => act("discover")} disabled={held || !view.workspace} title={why ?? (view.workspace ? t("Asks Defender EASM to look at the lab's host names again") : t("Continue hydrating makes the EASM workspace first"))}><Icon name="refresh" size={15} spin={busy === "discover"} />{t("Run discovery again")}</button>
      {outside > 0 && <button className="button" onClick={() => act("set-aside")} disabled={held} title={why ?? t("Marks them dismissed in EASM, so they are not billed. You can bring them back in the EASM inventory.")}><Icon name="undo" size={15} />{t("Set aside what is not the lab's")}</button>}
      <button className="button ghost" onClick={() => void read()} disabled={!!busy || reading}><Icon name="refresh" size={15} spin={reading} />{t("Read again")}</button>
      {view.workspace && <button className="button ghost" onClick={() => openLink(view.portalUrl).catch(onError)}>{t("Open EASM inventory")}<Icon name="external" size={13} /></button>}
      <button className="button ghost" onClick={() => copy("hosts", view.hosts.map(h => h.host).join("\n"))}>{copied === "hosts" ? t("Copied") : t("Copy the host list")}</button>
      {refused === "hosts" && <span className="faint" role="status">{t("This computer did not allow copying. Select the text and copy it yourself.")}</span>}
    </div>}
    <span className="field-hint">{t("A new host EASM found is tested only after you prove you own it: Show TXT record gives the _msft-verify record to add at your DNS provider, and Perception checks it when the run starts.")}</span>
  </section>;
}
