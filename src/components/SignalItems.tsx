import type { ReactNode } from "react";
import { t, tx } from "../i18n";
import { SIGNAL_NAMES } from "./scenario-states";
import { Icon, type IconName } from "../ui";
import { KeyText } from "./KeyText";
import type { IdentityView, SignalItem } from "../types";

/** The product that answers a signal, by the short name people use for it. */
export function ProductChip({ short, product }: { short: string; product: string }) {
  return <span className="chip product-chip" lang="en" title={product}>{short}</span>;
}

interface CardState { text: string; tone: "ok" | "turn" | ""; icon: IconName }

/** One signal: the product it is for, what is sent, what to look for, and what the last set did. */
function SignalCard({ short, product, name, state, sends, raises, last, children }: {
  short: string; product: string; name: string; state: CardState | null;
  sends: string; raises: string; last: string | null; children?: ReactNode;
}) {
  return <li>
    <div className="signal-head">
      <ProductChip short={short} product={product} />
      <div><strong>{name}</strong><span lang="en">{product}</span></div>
      {state && <span className={`chip ${state.tone}`}><Icon name={state.icon} size={12} />{state.text}</span>}
    </div>
    <dl>
      <dt>{t("What is sent")}</dt><KeyText as="dd">{sends}</KeyText>
      {raises && <><dt>{t("Alert to look for")}</dt><KeyText as="dd">{raises}</KeyText></>}
      {last && <><dt>{t("Last set")}</dt><KeyText as="dd">{last}</KeyText></>}
    </dl>
    {children}
  </li>;
}

/** What a set of signals sends, one by one. `children` are cards of signals another page sends. */
export function SignalItems({ items, sentAt, children }: { items: SignalItem[]; sentAt: string | null; children?: ReactNode }) {
  return <ul className="signal-items">{items.map(item => <SignalCard key={item.id} short={item.short} product={item.product}
    name={SIGNAL_NAMES[item.id] ? t(SIGNAL_NAMES[item.id]) : item.id}
    state={!sentAt ? null : item.last ? { text: t("Sent"), tone: "ok", icon: "check" } : { text: t("Not in the last set"), tone: "turn", icon: "warning" }}
    sends={tx(item.sends)} raises={tx(item.raises)} last={item.last && tx(item.last)} />)}{children}</ul>;
}

/** Defender for Identity's signals on Threat signals: a card like the others, with the way to the page that sends them. */
export function IdentityCard({ identity, onIdentity, onOptions }: { identity: IdentityView | null; onIdentity: () => void; onOptions: () => void }) {
  const total = identity?.signalItems.length ?? 0;
  const ran = identity?.signalItems.filter(item => item.last).length ?? 0;
  const time = identity?.signalsAt;
  const state: CardState = !identity ? { text: t("Off in Lab options"), tone: "", icon: "power" }
    : !time ? { text: t("Not sent yet"), tone: "", icon: "hourglass" }
      : ran < total ? { text: t("Partly sent"), tone: "turn", icon: "warning" }
        : { text: t("Sent"), tone: "ok", icon: "check" };
  const [why, way, go] = !identity
    ? [t("These need the lab's Active Directory, which is off."), t("Turn it on in Lab options"), onOptions]
    : identity.watched
      ? [t("The button below does not send these."), t("Send them on Active Directory"), onIdentity]
      : [t("These wait until Defender for Identity watches the lab's domain."), t("See what is left on Active Directory"), onIdentity];
  return <SignalCard short="MDI" product="Microsoft Defender for Identity" name={t("Identity attack activities")} state={state}
    sends={t("Runs seven activities on the lab's member server, as a lab user whose account an attacker took over: it looks up accounts, groups, sessions and DNS, tries one wrong password for each of ten lab users, and tries to sign in as a decoy account.")}
    raises={t("\"Suspected Brute Force attack (Kerberos, NTLM)\", \"Honeytoken authentication activity\" and three reconnaissance alerts. Most wait for a learning period of 1 to 4 weeks, or come within minutes in Recommended test mode.")}
    last={!time ? null : ran < total ? t("{ran} of {total} activities ran on {time}.", { ran, total, time }) : t("All {total} activities ran on {time}.", { total, time })}>
    <p className="signal-elsewhere"><Icon name={identity?.watched ? "hand" : "warning"} size={14} /><span>{why}{" "}
      <button className="link-button" onClick={go}>{way}<Icon name="chevron" size={12} /></button></span></p>
  </SignalCard>;
}
