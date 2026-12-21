import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { mark, sentences, t, tx } from "../i18n";
import { useConfirmFocus } from "../confirm-focus";
import { HuntingQueries } from "../HydratePage";
import { Icon, openLink } from "../ui";
import type { CommandResult } from "../lab-view";
import type { IdentityView, LabProfile, Operation } from "../types";

/** Defender portal > Investigation & response > Alerts. */
const ALERTS_URL = "https://security.microsoft.com/alerts";

/** The weak spots the domain step sets up on purpose (templates/identity/weaknesses.ps1), in English: translated where shown. */
const WEAK_SPOTS: Record<string, string> = {
  "admin-password-never-expires": mark("An admin whose password never expires (e7lab-admin-noexpire)."),
  "unused-admin": mark("An admin who never signs in (e7lab-admin-unused)."),
  "admin-service-account-spn": mark("An admin service account with a service principal name, open to Kerberoasting (e7lab-svc-sql)."),
  "unconstrained-delegation": mark("The member server, trusted for unconstrained delegation."),
};

type Asking = "identity-signals" | "identity-reset" | null;

/**
 * The lab's Active Directory, watched by Defender for Identity: its state,
 * the weak spots set up on purpose, the signals, and the buttons to send
 * them again or set the weak spots up again.
 */
export function IdentityPanel({ lab, identity, locked, why, groupUrl, runOperation, onDone, onError }: {
  lab: LabProfile; identity: IdentityView; locked: boolean; why?: string;
  groupUrl: (group: string) => string;
  runOperation: (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
  onDone: () => void; onError: (value: unknown) => void;
}) {
  const [asking, setAsking] = useState<Asking>(null);
  const question = useConfirmFocus<HTMLDivElement>(!!asking);
  async function run(action: Exclude<Asking, null>) {
    setAsking(null);
    await runOperation(lab.labId, "hydrate", () => invoke("scenario_run", { labId: lab.labId, action }));
    onDone();
  }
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
  return <section className="panel form-panel scenario-identity">
    <div className="panel-title"><span className="brand-chip"><Icon name="people" size={20} /></span><h2>{t("Active Directory and Defender for Identity")}</h2></div>
    <p className="panel-copy">{sentences(t("Domain {domain} ({netbios}): domain controller {dc} and member server {member}, on a private network in their own resource group.", names), state)}</p>
    {!identity.watched && identity.sensor && <p className="panel-copy tree-dim">{tx(identity.sensor)}</p>}
    {domainThere && identity.weaknesses.length > 0 && <>
      <h3 className="subhead">{t("Weak spots set up on purpose")}</h3>
      <ul className="alerts-list">{identity.weaknesses.map(id => <li key={id}><Icon name="warning" size={13} /> {WEAK_SPOTS[id] ? t(WEAK_SPOTS[id]) : id}</li>)}</ul>
      <p className="panel-copy">{t("Defender for Identity finds them, and Perception's Close identity attack paths used in your environment playbook works on them. Set up the weak spots again puts back any that you or Perception fixed.")}</p>
    </>}
    <h3 className="subhead">{t("Signals")}</h3>
    <p className="panel-copy">{sentences(identity.signalsAt
      ? t("Last sent {time}.", { time: identity.signalsAt })
      : t("Not sent yet. Hydrate sends them once the sensor runs."), identity.signals && tx(identity.signals))}</p>
    {identity.signalProblems && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{sentences(t("Not everything in the last set went out."), tx(identity.signalProblems))}</div></div>}
    <p className="panel-copy">{t("Each set runs from the member server as a domain user: account enumeration, SAMR and LDAP reconnaissance, session enumeration on the domain controller, a DNS zone transfer, one wrong password for each of ten lab users, and a sign-in with the honeytoken account. Many of Defender for Identity's alerts wait for a learning period of up to 4 weeks: turn on Recommended test mode to get them within minutes.")}</p>
    <div className="notice"><Icon name="info" size={17} /><div>
      {sentences(
        t("Recommended test mode: in the Defender portal, Settings > Identities > Adjust alert thresholds, turn it on (it lasts up to 60 days)."),
        t("Honeytoken alert: tag {account} as a honeytoken under Settings > Identities > Entity tags.", { account: identity.honeytoken }),
        t("The app cannot set either for you: Microsoft offers no way to."))}
      <div className="form-actions">
        <button className="button ghost small" onClick={() => openLink(identity.thresholdsUrl).catch(onError)}>{t("Open alert thresholds")}<Icon name="external" size={13} /></button>
        <button className="button ghost small" onClick={() => openLink(identity.tagsUrl).catch(onError)}>{t("Open entity tags")}<Icon name="external" size={13} /></button>
      </div>
    </div></div>
    {identity.resetUnfinished && <div className="notice turn" role="status"><Icon name="warning" size={17} /><div>{t("The last set-up of the weak spots did not finish, so some may still be as someone fixed them. Choose Set up the weak spots again, or Continue hydrating on Hydrate, to finish it.")}</div></div>}
    {asking && <div ref={question} tabIndex={-1} className="notice turn" role="alertdialog" aria-label={asking === "identity-reset" ? t("Set up the weak spots again") : t("Send the signals again")}><Icon name="hand" size={17} /><div>
      {asking === "identity-reset"
        ? t("This sets the domain's weak spots up again, undoing any fix you or Perception made, and checks the domain's users and auditing. It takes 2 to 5 minutes and costs nothing extra.")
        : t("This runs the Active Directory signals from the member server again (starting the servers if they are stopped). It takes about 5 minutes.")}
      <div className="form-actions">
        <button className="button primary small" onClick={() => run(asking)} disabled={locked}><Icon name={asking === "identity-reset" ? "undo" : "play"} size={13} />{asking === "identity-reset" ? t("Set up the weak spots again") : t("Send the signals again")}</button>
        <button className="button ghost small" onClick={() => setAsking(null)}>{t("Cancel")}</button>
      </div>
    </div></div>}
    <div className="form-actions">
      <button className="button primary" onClick={() => setAsking("identity-signals")} disabled={locked || !!asking || !identity.watched} title={why ?? (identity.watched ? undefined : t("Waits for Defender for Identity's sensor."))}><Icon name="play" size={15} />{t("Send the signals again")}</button>
      <button className="button" onClick={() => setAsking("identity-reset")} disabled={locked || !!asking || !domainThere} title={why ?? (domainThere ? t("Sets the domain's weak spots up again after someone fixed them") : t("Waits for the domain: Hydrate makes it."))}><Icon name="undo" size={15} />{t("Set up the weak spots again")}</button>
      <button className="button ghost" onClick={() => openLink(ALERTS_URL).catch(onError)}>{t("Open Defender alerts")}<Icon name="external" size={13} /></button>
      <button className="button ghost" onClick={() => openLink(groupUrl(identity.resourceGroup)).catch(onError)}>{t("Open the domain's servers")}<Icon name="external" size={13} /></button>
    </div>
    <span className="field-hint">{t("Costs about US${amount} a month while the servers exist. Remove Active Directory on the Dehydrate page removes just them; Save cost and Dehydrate remove them with the rest of the lab.", { amount: identity.monthlyUsd })}</span>
    {identity.queries.length > 0 && <HuntingQueries queries={identity.queries} open={false} onError={onError} />}
  </section>;
}
