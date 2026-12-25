import { t, tx } from "../i18n";
import { SIGNAL_NAMES } from "./scenario-states";
import { Icon } from "../ui";
import type { SignalItem } from "../types";

/** The product that answers a signal, by the short name people use for it. */
export function ProductChip({ short, product }: { short: string; product: string }) {
  return <span className="chip product-chip" lang="en" title={product}>{short}</span>;
}

/** What a set of signals sends, one by one: the product each is for, what is sent, what to look for, and what the last set did. */
export function SignalItems({ items, sentAt }: { items: SignalItem[]; sentAt: string | null }) {
  return <ul className="signal-items">{items.map(item => <li key={item.id}>
    <div className="signal-head">
      <ProductChip short={item.short} product={item.product} />
      <div><strong>{SIGNAL_NAMES[item.id] ? t(SIGNAL_NAMES[item.id]) : item.id}</strong><span lang="en">{item.product}</span></div>
      {sentAt && <span className={`chip ${item.last ? "ok" : "turn"}`}><Icon name={item.last ? "check" : "warning"} size={12} />{item.last ? t("Sent") : t("Not in the last set")}</span>}
    </div>
    <dl>
      <dt>{t("What is sent")}</dt><dd>{tx(item.sends)}</dd>
      {item.raises && <><dt>{t("Alert to look for")}</dt><dd>{tx(item.raises)}</dd></>}
      {item.last && <><dt>{t("Last set")}</dt><dd>{tx(item.last)}</dd></>}
    </dl>
  </li>)}</ul>;
}
