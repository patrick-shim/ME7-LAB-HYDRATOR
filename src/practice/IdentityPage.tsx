import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { mark, sentences, t, tx } from "../i18n";
import { named } from "../naming";
import { HuntingQueries } from "../components/HuntingQueries";
import { Icon, openLink } from "../ui";
import { KeyText } from "../components/KeyText";
import type { RunOperation } from "../lab-view";
import { useScenario } from "../lab-reads";
import { ALERTS_URL, groupUrl } from "../lab-links";
import { MissingPermissions } from "../components/MissingPermissions";
import { NeedSignIn, ReadProblem } from "../components/PageParts";
import { SignalItems } from "../components/SignalItems";
import { Confirm, OptionOff, Part, PracticeHeading, Row, StateChip, type PracticeProps } from "../components/Practice";
import { practiceState } from "./states";
import type { IdentityView, LabProfile, ScenarioView } from "../types";

/** The weak spots the domain step sets up on purpose (templates/identity/weaknesses.ps1), in English: translated where shown. */
const WEAK_SPOTS: Record<string, { text: string; account?: string }> = {
  "admin-password-never-expires": { text: mark("An admin whose password never expires ({account})."), account: "me7lab-adm-noexpire" },
  "unused-admin": { text: mark("An admin who never signs in ({account})."), account: "me7lab-admin-unused" },
  "admin-service-account-spn": { text: mark("An admin service account with a service principal name, open to Kerberoasting ({account})."), account: "me7lab-svc-sql" },
  "unconstrained-delegation": { text: mark("The member server, trusted for unconstrained delegation.") },
};

type Asking = "identity-signals" | "identity-reset" | null;

/** Try the lab > Active Directory: the domain's weak spots, the identity signals, and the way back. */
export function IdentityPage({ lab, signedIn, operation, locked, why, runOperation, onConnect, onOptions, onError }: PracticeProps & { runOperation: RunOperation }) {
  const { view, problem, read } = useScenario(lab, operation);
  return <>
    <PracticeHeading practice="identity" text={t("A domain with weak spots, watched by Defender for Identity: raise identity alerts and see what Defender and Perception make of them.")} />
    {problem && <ReadProblem text={tx(problem)} onAgain={() => void read()} />}
    {view && !view.identity && <OptionOff text={t("Active Directory with Defender for Identity is off for this lab. Turn it on in Lab options, then choose Continue hydrating on Hydrate.")} onOptions={onOptions} />}
    {view?.identity && <>
      {!signedIn && <NeedSignIn onGo={onConnect} />}
      <MissingPermissions page="identity" labId={lab.labId} signedIn={signedIn} onConnect={onConnect} />
      <IdentityPractice lab={lab} view={view} identity={view.identity} locked={locked} why={why} runOperation={runOperation} onDone={() => void read()} onError={onError} />
    </>}
  </>;
}

/** The page's three parts, for a lab that has the option on. */
export function IdentityPractice({ lab, view, identity, locked, why, runOperation, onDone, onError }: {
  lab: LabProfile; view: ScenarioView; identity: IdentityView; locked: boolean; why?: string;
  runOperation: RunOperation; onDone: () => void; onError: (value: unknown) => void;
}) {
  const [asking, setAsking] = useState<Asking>(null);
  async function run(action: Exclude<Asking, null>) {
    setAsking(null);
    await runOperation(lab.labId, "hydrate", () => invoke("scenario_run", { labId: lab.labId, action }));
    onDone();
  }
  const send = identity.signalsAt ? t("Send the signals again") : t("Send the signals");
  const names = { domain: identity.domain, netbios: identity.netbios, dc: identity.domainController, member: identity.memberServer };
  // A set-up of the weak spots that did not finish leaves the domain's step not done; the domain is there.
  const domainThere = identity.domainThere ?? (identity.domainReady || !!identity.resetUnfinished);
  const state = identity.watched
    ? t("Defender for Identity's sensor runs on {dc}.", names)
    : !identity.built
      ? t("Not built yet. Hydrate builds the servers, the domain and the sensor; it takes about an hour and a half the first time.")
      : !domainThere
        ? t("The servers run; Hydrate makes the domain next.")
        : t("The domain is ready; waiting for Defender for Identity's sensor on {dc}.", names);
  return <>
    <Part name="ready">
      <Row title={identity.domain} text={sentences(t("Domain {domain} ({netbios}): domain controller {dc} and member server {member}, on a private network in their own resource group.", names), state)}><StateChip state={practiceState("identity", lab, null, view)} /></Row>
      {!identity.watched && identity.sensor && <KeyText className="panel-copy tree-dim">{tx(identity.sensor)}</KeyText>}
      {domainThere && identity.weaknesses.length > 0 && <>
        <h3 className="subhead">{t("Weak spots set up on purpose")}</h3>
        <ul className="alerts-list">{identity.weaknesses.map(id => <li key={id}><Icon name="warning" size={13} /> {WEAK_SPOTS[id] ? t(WEAK_SPOTS[id].text, { account: named(lab.labId, WEAK_SPOTS[id].account ?? "") }) : id}</li>)}</ul>
      </>}
      {identity.resetUnfinished && <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{t("The last set-up of the weak spots did not finish, so some may still be as someone fixed them. Choose Set up the weak spots again, or Continue hydrating on Hydrate, to finish it.")}</KeyText></div>}
    </Part>

    <Part name="try">
      <KeyText className="panel-copy">{t("Each set runs the activities below from the member server, as a domain user whose account an attacker took over. Many of Defender for Identity's alerts wait for a learning period of up to 4 weeks: turn on Recommended test mode to get them within minutes.")}</KeyText>
      <SignalItems items={identity.signalItems} sentAt={identity.signalsAt} />
      <div className="notice"><Icon name="info" size={17} /><KeyText as="div">
        {sentences(
          t("Recommended test mode: in the Defender portal, Settings > Identities > Adjust alert thresholds, turn it on (it lasts up to 60 days)."),
          t("Honeytoken alert: tag {account} as a honeytoken under Settings > Identities > Entity tags.", { account: identity.honeytoken }),
          t("The app cannot set either for you: Microsoft offers no way to."))}
        <div className="form-actions">
          <button className="button ghost small" onClick={() => openLink(identity.thresholdsUrl).catch(onError)}>{t("Open alert thresholds")}<Icon name="external" size={13} /></button>
          <button className="button ghost small" onClick={() => openLink(identity.tagsUrl).catch(onError)}>{t("Open entity tags")}<Icon name="external" size={13} /></button>
        </div>
      </KeyText></div>
      <KeyText className="panel-copy">{identity.signalsAt
        ? t("Last sent {time}.", { time: identity.signalsAt })
        : t("Not sent yet. Hydrate sends them once the sensor runs.")}</KeyText>
      {identity.signalProblems && <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{sentences(t("Not everything in the last set went out."), tx(identity.signalProblems))}</KeyText></div>}
      <div className="form-actions">
        <button className="button primary" onClick={() => setAsking("identity-signals")} disabled={locked || !!asking || !identity.watched} title={why}><Icon name="play" size={15} />{send}</button>
        {!identity.watched && <KeyText as="span" className="field-hint">{t("Available once Defender for Identity's sensor runs.")}</KeyText>}
      </div>
      <Confirm open={asking === "identity-signals"} label={send} disabled={locked} onStart={() => void run("identity-signals")} onCancel={() => setAsking(null)}>
        {t("This runs the Active Directory signals from the member server (starting the servers if they are stopped). It takes about 5 minutes.")}
      </Confirm>
    </Part>

    <Part name="results">
      <KeyText className="panel-copy">{t("Perception's Triage alert and Investigate attack playbooks work on the alerts Defender for Identity raises here. It lists the weak spots as recommendations, which Reduce exposures risk takes. Set up the weak spots again puts back any that you or Perception fixed.")}</KeyText>
      {identity.queries.length > 0 && <HuntingQueries queries={identity.queries} open={false} onError={onError} />}
      <div className="form-actions">
        <button className="button ghost" onClick={() => openLink(ALERTS_URL).catch(onError)}>{t("Open Defender alerts")}<Icon name="external" size={13} /></button>
        <button className="button ghost" onClick={() => openLink(groupUrl(lab, identity.resourceGroup)).catch(onError)}>{t("Open the domain's servers")}<Icon name="external" size={13} /></button>
        <button className="button" onClick={() => setAsking("identity-reset")} disabled={locked || !!asking || !domainThere} title={why ?? (domainThere ? t("Sets the domain's weak spots up again after someone fixed them") : t("Waits for the domain: Hydrate makes it."))}><Icon name="undo" size={15} />{t("Set up the weak spots again")}</button>
      </div>
      <Confirm open={asking === "identity-reset"} label={t("Set up the weak spots again")} icon="undo" disabled={locked} onStart={() => void run("identity-reset")} onCancel={() => setAsking(null)}>
        {t("This sets the domain's weak spots up again, undoing any fix you or Perception made, and checks the domain's users and auditing. It takes 2 to 5 minutes and costs nothing extra.")}
      </Confirm>
      <KeyText as="span" className="field-hint">{t("Costs about US${amount} a month while the servers exist. Remove Active Directory on the Dehydrate page removes just them; Save cost and Dehydrate remove them with the rest of the lab.", { amount: identity.monthlyUsd })}</KeyText>
    </Part>
  </>;
}
