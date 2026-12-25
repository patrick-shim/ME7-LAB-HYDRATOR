import { useState, type FormEvent } from "react";
import { mark, t, tx } from "../i18n";
import { Icon, useCopy } from "../ui";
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
          {record.status !== "found" && record.note && <p className="dns-note" role="cell">{tx(record.note)}</p>}
        </div>;
      })}
    </div>
    {refused && <p className="dns-note" role="status">{t("This computer did not allow copying. Select the text and copy it with Ctrl+C (Cmd+C on a Mac).")}</p>}
  </>;
}

/** What is wrong with a pasted token; empty when nothing is (the engine's rule). */
export function tokenProblem(token: string): string {
  return token.trim().length > 255 || !/^[!#-~]*$/.test(token.trim()) ? t("Paste the token as Perception shows it: no spaces or quotes.") : "";
}

/** The NS records that point one name of your domain at the lab's own DNS zone (engine/targets.rs). */
export function DelegationRecords({ records, domain, waiting = false }: { records: DnsRecord[]; domain: string; waiting?: boolean }) {
  const zone = records[0]?.fqdn ?? "";
  return <section className="dns" aria-label={t("DNS records for {host}", { host: zone })}>
    <div className="dns-head">
      <strong>{t("Records for {host}", { host: zone })}</strong>
      <span>{t("Add all of them where the DNS of {domain} is kept, once. They hand the name {zone} to the lab's DNS zone in Azure; nothing else of {domain} changes. Records you already have under {zone} would no longer be found: if there are any, choose another name in Lab options first.", { domain, zone })}</span>
    </div>
    <ol className="dns-howto" aria-label={t("How to add them")}>
      <li>{t("Open the DNS records of {domain} at your DNS provider. In Cloudflare: {domain} > DNS > Records > Add record.", { domain })}</li>
      <li>{t("For each row below, choose Type NS, then copy its Name and its Value. The name is the same in every row. Cloudflare calls the value Nameserver. Leave TTL at Auto.")}</li>
      <li>{waiting ? t("Save. Public DNS usually has the records within a minute or two, and the app then marks this step done by itself. To see each row's status sooner, choose Check now while no run is going.")
        : t("Save. Public DNS usually has the records within a minute or two.")}</li>
    </ol>
    <RecordRows records={records} unknown="" />
  </section>;
}

/**
 * Juice Shop's DNS records, to add at the person's own DNS provider, each
 * with Copy buttons and what public DNS shows now (engine/juice.rs). With
 * frontDoor, the records of the Juice Shop behind Azure Front Door's WAF
 * (engine/juice_waf.rs). With waiting, the step is Your turn: Check now is
 * on it and the app checks it by itself, so the panel says so. A step that
 * is to do, blocked or failed shows the panel too, with neither.
 */
export function DnsRecords({ records, host, domain, token, locked, frontDoor = false, waiting = false, onSaveToken, onError }: {
  records: DnsRecord[]; host: string; domain: string; token: string; locked: boolean; frontDoor?: boolean; waiting?: boolean;
  onSaveToken: (token: string) => Promise<void>; onError: (value: unknown) => void;
}) {
  const [draft, setDraft] = useState(token);
  const [saving, setSaving] = useState(false);
  const problem = tokenProblem(draft);
  async function save(event: FormEvent) {
    event.preventDefault();
    setSaving(true);
    try { await onSaveToken(draft.trim()); } catch (value) { onError(value); } finally { setSaving(false); }
  }
  const ready = records.filter(record => record.required).every(record => record.status === "found");
  const caa = records.some(record => record.kind === "CAA");
  return <section className="dns" aria-label={t("DNS records for {host}", { host })}>
    <div className="dns-head">
      <strong>{t("Records for {host}", { host })}</strong>
      <span>{t("Add them where the DNS of {domain} is kept. The names are relative to {domain}, because most DNS providers add the domain themselves; the full name is under each one.", { domain })}</span>
    </div>
    <ol className="dns-howto" aria-label={t("How to add them")}>
      <li>{t("Open the DNS records of {domain} at your DNS provider. In Cloudflare: {domain} > DNS > Records > Add record.", { domain })}</li>
      <li>{caa ? t("For each row below, choose its Type, then copy its Name and its Value. Cloudflare calls the value Target for a CNAME and Content for a TXT; for the CAA row, see its note. Leave TTL at Auto.")
        : t("For each row below, choose its Type, then copy its Name and its Value. Cloudflare calls the value Target for a CNAME and Content for a TXT. Leave TTL at Auto.")}</li>
      <li>{frontDoor ? t("For the CNAME, set Proxy status to DNS only (grey cloud): Front Door can't check your host name through Cloudflare's proxy, and Perception's tests must reach Front Door's WAF, not Cloudflare's.")
        : t("For the CNAME, set Proxy status to DNS only (grey cloud): Azure can't give a certificate through Cloudflare's proxy.")}</li>
      {/* The rows below are those of the last plan read, not live: the plan is read again when a run ends, after Save token and after Check now with no run going. */}
      {/* Only a step that is Your turn has Check now and is marked done by the app itself. On any other the panel names neither: a run has to come to the step first, and the paragraph below says what a run does. */}
      <li>{waiting ? t("Save. Public DNS usually has the records within a minute or two, and the app then marks this step done by itself. To see each row's status sooner, choose Check now while no run is going.")
        : t("Save. Public DNS usually has the records within a minute or two.")}</li>
    </ol>
    <p className="dns-next"><Icon name="info" size={14} /><span>{frontDoor
      ? t("A run that is still going goes on by itself once the records are found; after it has ended, choose Continue hydrating. Front Door checks the _dnsauth record and gives {host} its free certificate, from a few minutes up to an hour. Until that step is done, https://{host} does not open in a browser: a connection or certificate error is expected.", { host })
      : t("A run that is still going goes on by itself once the records are found; after it has ended, choose Continue hydrating. The next step connects {host} and gets Azure's free certificate, usually 5 to 15 minutes. Until that step is done, https://{host} does not open in a browser: a connection error such as ERR_CONNECTION_RESET is expected.", { host })}</span></p>
    <RecordRows records={records} unknown={frontDoor ? t("Known once Front Door is ready") : t("Known once Juice Shop runs")} />
    <form className="dns-token" onSubmit={save}>
      <label className="field">{t("Perception token")}
        <input value={draft} onChange={event => setDraft(event.target.value)} placeholder={t("Paste the token for this host name")} spellCheck={false} autoComplete="off" disabled={locked || saving} />
        <span className="field-hint">{problem || t("In Perception > Approved targets, add {host} (no https://) and copy its token. Saved with the lab's options; the app then checks the _msft-verify record's value.", { host })}</span>
      </label>
      <button className="button small" type="submit" disabled={locked || saving || !!problem || draft.trim() === token}><Icon name={saving ? "refresh" : "check"} size={13} spin={saving} />{t("Save token")}</button>
    </form>
    {ready && <p className="dns-ready"><Icon name="check" size={14} />{frontDoor
      ? t("The required records are there. A run that is still going goes on with the next step by itself; once it has ended, choose Continue hydrating. The next step waits for Front Door to check {host} and give it its free certificate.", { host })
      : t("The required records are there. A run that is still going goes on with the next step by itself; once it has ended, choose Continue hydrating. The next step connects {host} with Azure's free certificate.", { host })}</p>}
  </section>;
}
