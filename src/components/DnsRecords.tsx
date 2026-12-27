import { mark, t, tx } from "../i18n";
import { Icon, useCopy } from "../ui";
import { KeyText } from "./KeyText";
import type { DnsRecord } from "../types";

/** What each status says, in the same words as the command line's juice-dns (translated where shown). */
export const RECORD_STATUS: Record<DnsRecord["status"], string> = {
  found: mark("Found"),
  missing: mark("Not found yet"),
  wrong: mark("Wrong value"),
  addresses: mark("Not a CNAME"),
  unchecked: mark("Couldn't check"),
  waiting: mark("Waiting"),
};

/** The records as rows, each with Copy buttons. `unknown`: said in place of a value the lab does not have yet. */
export function RecordRows({ records, unknown }: { records: DnsRecord[]; unknown: string }) {
  const { copied, refused, copy } = useCopy();
  return <>
    <div className="dns-rows" role="table" aria-label={t("DNS records")}>
      <div className="dns-row head" role="row"><span role="columnheader">{t("Status")}</span><span role="columnheader">{t("Type")}</span><span role="columnheader">{t("Name")}</span><span role="columnheader">{t("Value")}</span></div>
      {records.map(record => {
        // NS records share one name.
        const key = record.kind === "NS" ? `${record.fqdn} ${record.value}` : record.fqdn;
        return <div className={`dns-row ${record.status}`} role="row" key={key}>
          <span role="cell" className={`dns-status ${record.status}`}>
            <Icon name={record.status === "found" ? "check" : record.status === "wrong" || record.status === "addresses" ? "warning" : record.status === "unchecked" ? "info" : "clock"} size={13} />
            {t(RECORD_STATUS[record.status])}{!record.required && <em>{t("optional")}</em>}
          </span>
          <span role="cell" className="dns-kind">{record.kind}</span>
          <span role="cell" className="dns-name">
            <code>{record.name}</code>
            <button type="button" className="button ghost small" onClick={() => copy(`${key}-name`, record.name)} aria-label={t("Copy the name {name}", { name: record.name })}><Icon name="copy" size={12} />{copied === `${key}-name` ? t("Copied") : t("Copy")}</button>
            <small>{record.fqdn}</small>
          </span>
          <span role="cell" className="dns-value">
            {record.value ? <><code>{record.value}</code>
              <button type="button" className="button ghost small" onClick={() => copy(`${key}-value`, record.value)} aria-label={t("Copy the value for {name}", { name: record.name })}><Icon name="copy" size={12} />{copied === `${key}-value` ? t("Copied") : t("Copy")}</button></>
              : <em>{record.name.startsWith("_msft-verify.") ? t("Perception's token") : unknown}</em>}
          </span>
          {record.status !== "found" && record.note && <KeyText className="dns-note" role="cell">{tx(record.note)}</KeyText>}
        </div>;
      })}
    </div>
    {refused && <KeyText className="dns-note" role="status">{t("This computer did not allow copying. Select the text and copy it with Ctrl+C (Cmd+C on a Mac).")}</KeyText>}
  </>;
}

/** What is wrong with a pasted token; empty when nothing is (the engine's rule). */
export function tokenProblem(token: string): string {
  return token.trim().length > 255 || !/^[!#-~]*$/.test(token.trim()) ? t("Paste the token as Perception shows it: no spaces or quotes.") : "";
}
