import { t, tx } from "../i18n";
import type { HuntingQuery } from "../types";
import { Icon, openLink, useCopy } from "../ui";
import { KeyText } from "./KeyText";

/** Where the ready-made queries are pasted. */
export const ADVANCED_HUNTING = "https://security.microsoft.com/v2/advanced-hunting";

/** Ready-made queries for Defender advanced hunting, each with a Copy button. */
export function HuntingQueries({ queries, open, onError }: { queries: HuntingQuery[]; open: boolean; onError: (value: unknown) => void }) {
  const { copied, refused, copy } = useCopy();
  return <details className="hunt" open={open}>
    <summary>{queries.length === 1 ? t("Watch it in Defender advanced hunting (1 query)") : t("Watch it in Defender advanced hunting ({count} queries)", { count: queries.length })}</summary>
    <div className="hunt-how">
      <p>{t("Copy a query, paste it into the advanced hunting query editor and choose Run query. Each query sets its own time range, at most the last 30 days.")}</p>
      <button className="button small" onClick={() => openLink(ADVANCED_HUNTING).catch(onError)}>{t("Open advanced hunting")}<Icon name="external" size={13} /></button>
    </div>
    {queries.map(query => <div className="hunt-query" key={query.title}>
      <div className="hunt-title">
        <strong>{tx(query.title)}</strong>
        <button className="button ghost small" onClick={() => copy(query.title, query.text)}><Icon name="copy" size={13} />{copied === query.title ? t("Copied") : t("Copy query")}</button>
      </div>
      <KeyText className="hunt-purpose">{tx(query.purpose)}</KeyText>
      {refused === query.title && <KeyText className="hunt-purpose" role="status">{t("This computer did not allow copying. Select the query below and copy it with Ctrl+C (Cmd+C on a Mac).")}</KeyText>}
      <pre className="hunt-text" tabIndex={0} aria-label={t("Query: {title}", { title: tx(query.title) })}><code>{query.text}</code></pre>
    </div>)}
  </details>;
}
