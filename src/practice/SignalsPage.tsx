import { useCallback, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { dateLocale, sentences, t, tx } from "../i18n";
import { HuntingQueries } from "../components/HuntingQueries";
import { Icon, engineError, openLink } from "../ui";
import { KeyText } from "../components/KeyText";
import type { RunOperation } from "../lab-view";
import { useKept } from "../kept";
import { useScenario } from "../lab-reads";
import { ALERTS_URL, groupUrl } from "../lab-links";
import { MissingPermissions } from "../components/MissingPermissions";
import { NeedSignIn, ReadProblem, UpdatedAt } from "../components/PageParts";
import { Confirm, NotBuilt, OptionOff, Part, PracticeHeading, Row, StateChip, type PracticeProps } from "../components/Practice";
import { IdentityCard, ProductChip, SignalItems } from "../components/SignalItems";
import { ALERT_KINDS } from "../components/scenario-states";
import { practiceState } from "./states";
import type { SignalAlerts, SignalItem } from "../types";

/** Try the lab > Threat signals: send test alerts, find them in Defender, and set the scenario up again. */
export function SignalsPage({ lab, signedIn, operation, locked, why, runOperation, onConnect, onOptions, onHydrate, onIdentity, onError }: PracticeProps & { runOperation: RunOperation; onIdentity: () => void }) {
  const { view, problem, read } = useScenario(lab, operation);
  const [asking, setAsking] = useState<"signals" | "reset" | null>(null);
  // Reset puts back what is there: what is not built (or Save cost removed) is Hydrate's to build, with its cost shown first.
  const built = !!view?.resources.length;

  const send = view?.signalsAt ? t("Send the signals again") : t("Send the signals");

  const run = useCallback(async (action: "signals" | "reset") => {
    setAsking(null);
    await runOperation(lab.labId, "hydrate", () => invoke("scenario_run", { labId: lab.labId, action }));
    void read();
  }, [lab.labId, runOperation, read]);

  const heading = <><PracticeHeading practice="signals" text={t("Send harmless test alerts from the lab, then find and investigate them in the Defender portal.")} />
    {problem && <ReadProblem text={tx(problem)} onAgain={() => void read()} />}</>;
  if (!lab.options?.perceptionScenarios) return <>{heading}
    <OptionOff text={t("Perception scenarios are off for this lab. Turn them on in Lab options, then choose Continue hydrating on Hydrate.")} onOptions={onOptions} /></>;

  return <>
    {heading}
    {!signedIn && <NeedSignIn onGo={onConnect} />}
    {!view && !problem && <div className="empty-state working-now"><Icon name="refresh" size={30} spin /><span>{t("Reading the lab's record…")}</span></div>}
    {view && <>
      <Part name="ready">
        <Row title={t("Scenario resources")} text={view.resourceGroup}><StateChip state={practiceState("signals", lab, null, view)} /></Row>
        <Row title={t("Last set of signals")} text={view.signalsAt
          ? t("Last sent {time}.", { time: view.signalsAt })
          : t("Not sent yet. Hydrate sends them once the scenario is built.")} />
        {view.signalProblems && <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{sentences(t("Not everything in the last set went out."), tx(view.signalProblems))}</KeyText></div>}
        {view.resetUnfinished && <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{t("The last reset of the scenario did not finish, so some findings may not be set up again yet. Choose Reset the scenario again, or Continue hydrating on Hydrate, to finish it.")}</KeyText></div>}
        {view.setUpUnfinished && <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{t("The scenario is built, but the set-up of its web server did not run through, so the findings on the server are not there yet. Choose Continue hydrating on Hydrate to run the set-up again.")}</KeyText></div>}
        <MissingPermissions page="signals" labId={lab.labId} signedIn={signedIn} onConnect={onConnect} />
      </Part>

      <Part name="try" beta={["Defender for Cloud sample alerts"]}>
        {!built && <NotBuilt text={t("The scenario is not built yet, so there is nothing to send from. Hydrate builds it, and shows the cost first.")} onHydrate={onHydrate} />}
        <KeyText className="panel-copy">{t("Each signal below is for a different Defender product, and all their alerts come together in the Defender portal. Send a new set before each demo.")}</KeyText>
        <SignalItems items={view.signalItems} sentAt={view.signalsAt}>
          <IdentityCard identity={view.identity ?? null} onIdentity={onIdentity} onOptions={onOptions} />
        </SignalItems>
        <div className="form-actions">
          <button className="button primary" onClick={() => setAsking("signals")} disabled={locked || !!asking || !built} title={why}><Icon name="play" size={15} />{send}</button>
        </div>
        <Confirm open={asking === "signals"} label={send} disabled={locked} onStart={() => void run("signals")} onCancel={() => setAsking(null)}>
          {t("This runs the detection test on the lab VM (starting it if it is stopped), asks Defender for Cloud for new sample alerts and mails you a new test phish. It takes 2 to 5 minutes.")}
        </Confirm>
      </Part>

      <Part name="results">
        {view.signalsAt ? <AlertsCheck key={view.signalsAt} set={view.signalsAt} items={view.signalItems} labId={lab.labId} disabled={locked} why={why} /> : <KeyText className="panel-copy">{t("Once a set was sent, check here which of its alerts Defender shows.")}</KeyText>}
        {view.queries.length > 0 && <HuntingQueries queries={view.queries} open={false} onError={onError} />}
        <div className="form-actions">
          <button className="button ghost" onClick={() => openLink(ALERTS_URL).catch(onError)}>{t("Open Defender alerts")}<Icon name="external" size={13} /></button>
          <button className="button ghost" onClick={() => openLink(groupUrl(lab, view.resourceGroup)).catch(onError)}>{t("Open the scenario's resources")}<Icon name="external" size={13} /></button>
          <button className="button" onClick={() => setAsking("reset")} disabled={locked || !!asking || !built} title={why ?? (built ? t("Sets the scenario's resources wrong again after someone fixed them") : t("The scenario is not built: choose Continue hydrating on Hydrate, which shows its monthly cost first."))}><Icon name="undo" size={15} />{t("Reset the scenario")}</button>
        </div>
        <Confirm open={asking === "reset"} label={t("Reset the scenario")} icon="undo" disabled={locked} onStart={() => void run("reset")} onCancel={() => setAsking(null)}>
          {t("Reset sets the scenario's findings up again, undoing any fix you or Perception made. What this subscription's Azure Policy does not allow stays not set up. It takes 5 to 15 minutes and costs nothing extra: the scenario's resources stay the ones you already pay for.")}
        </Confirm>
      </Part>
    </>}
  </>;
}

/** Threat signals > Check the alerts: which of the last set's alerts Defender shows yet. */
export function AlertsCheck({ items, labId, set = "", disabled, why }: { items: SignalItem[]; labId: string; /** Which set of signals it is about. */ set?: string; disabled: boolean; why?: string }) {
  const [kept, setAlerts] = useKept<SignalAlerts>(`alerts.${labId} ${set}`);
  const alerts = kept?.value;
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  async function check() {
    setBusy(true); setProblem(null);
    try { setAlerts(await invoke<SignalAlerts>("scenario_alerts", { labId })); } catch (value) { setProblem(engineError(value)); } finally { setBusy(false); }
  }
  const product = (kind: string) => items.find(item => item.id === kind);
  const time = (value: string) => new Date(value).toLocaleString(dateLocale(), { dateStyle: "medium", timeStyle: "short" });
  return <div className="alerts-check">
    <div className="form-actions">
      <button className="button small" onClick={check} disabled={disabled || busy} title={why ?? t("Asks Defender which alerts the last set raised so far. Changes nothing.")}><Icon name={busy ? "refresh" : "search"} size={13} spin={busy} />{busy ? t("Checking…") : t("Check the alerts")}</button>
    </div>
    {problem && <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{tx(problem)}</KeyText></div>}
    {kept && <UpdatedAt at={kept.at} reading={busy} />}
    {alerts && <ul className="alerts-list" role="status">{alerts.kinds.map(item => <li key={item.kind}>
      <Icon name={item.count > 0 || item.earlier > 0 ? "check" : "hourglass"} size={13} /> {product(item.kind) && <ProductChip {...product(item.kind)!} />} <strong>{t(ALERT_KINDS[item.kind].name)}</strong>{": "}
      {item.count > 0
        ? (item.count === 1 ? t("1 alert") : t("{count} alerts", { count: item.count })) + (item.last ? " " + t("(newest {time})", { time: time(item.last) }) : "")
        : item.earlier > 0 && item.last
          ? t("Nothing new since this set. Defender often raises no second alert for the same test on the same VM: use the one an earlier test raised on the lab VM ({time}).", { time: time(item.last) })
          : t(ALERT_KINDS[item.kind].wait)}
    </li>)}</ul>}
  </div>;
}
