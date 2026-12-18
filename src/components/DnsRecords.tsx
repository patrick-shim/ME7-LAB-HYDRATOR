import { useState, type FormEvent } from "react";
import { Icon } from "../ui";
import type { DnsRecord } from "../types";

/** What each status says, in the same words as the command line's juice-dns. */
export const RECORD_STATUS: Record<DnsRecord["status"], string> = {
  found: "Found",
  missing: "Not found yet",
  wrong: "Wrong value",
  addresses: "Not a CNAME",
  unchecked: "Couldn't check",
  waiting: "Waiting",
};

/**
 * Juice Shop's DNS records, to add at the person's own DNS provider, each
 * with Copy buttons and what public DNS shows now (engine/juice.rs).
 */
export function DnsRecords({ records, host, domain, token, locked, onSaveToken, onError }: {
  records: DnsRecord[]; host: string; domain: string; token: string; locked: boolean;
  onSaveToken: (token: string) => Promise<void>; onError: (value: unknown) => void;
}) {
  const [copied, setCopied] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [draft, setDraft] = useState(token);
  const [saving, setSaving] = useState(false);
  const copy = (key: string, text: string) => {
    const done = () => { setFailed(false); setCopied(key); window.setTimeout(() => setCopied(null), 1500); };
    if (!navigator.clipboard) { setFailed(true); return; }
    navigator.clipboard.writeText(text).then(done).catch(() => setFailed(true));
  };
  const tokenProblem = draft.trim().length > 255 || !/^[!#-~]*$/.test(draft.trim()) ? "Paste the token as Perception shows it: no spaces or quotes." : "";
  async function save(event: FormEvent) {
    event.preventDefault();
    setSaving(true);
    try { await onSaveToken(draft.trim()); } catch (value) { onError(value); } finally { setSaving(false); }
  }
  const ready = records.filter(record => record.required).every(record => record.status === "found");
  const caa = records.some(record => record.kind === "CAA");
  return <section className="dns" aria-label={`DNS records for ${host}`}>
    <div className="dns-head">
      <strong>Records for {host}</strong>
      <span>Add them where the DNS of {domain} is kept. The names are relative to {domain}, because most DNS providers add the domain themselves; the full name is under each one.</span>
    </div>
    <ol className="dns-howto" aria-label="How to add them">
      <li>Open the DNS records of {domain} at your DNS provider. In Cloudflare: {domain} &gt; DNS &gt; Records &gt; Add record.</li>
      <li>For each row below, choose its Type, then copy its Name and its Value. Cloudflare calls the value Target for a CNAME and Content for a TXT{caa ? "; for the CAA row, see its note" : ""}. Leave TTL at Auto.</li>
      <li>For the CNAME, set Proxy status to DNS only (grey cloud): Azure can't give a certificate through Cloudflare's proxy.</li>
      <li>Save. Each row turns Found here, usually within a minute or two.</li>
    </ol>
    <p className="dns-next"><Icon name="info" size={14} /><span>Then choose Continue hydrating. The next step connects {host} and gets Azure's free certificate, usually 5 to 15 minutes. Until that step is done, https://{host} does not open in a browser: a connection error such as ERR_CONNECTION_RESET is expected.</span></p>
    <div className="dns-rows" role="table" aria-label="DNS records">
      <div className="dns-row head" role="row"><span role="columnheader">Status</span><span role="columnheader">Type</span><span role="columnheader">Name</span><span role="columnheader">Value</span></div>
      {records.map(record => {
        const key = record.fqdn;
        return <div className={`dns-row ${record.status}`} role="row" key={key}>
          <span role="cell" className={`dns-status ${record.status}`}>
            <Icon name={record.status === "found" ? "check" : record.status === "wrong" || record.status === "addresses" ? "warning" : record.status === "unchecked" ? "info" : "clock"} size={13} />
            {RECORD_STATUS[record.status]}{!record.required && <em>optional</em>}
          </span>
          <span role="cell" className="dns-kind">{record.kind}</span>
          <span role="cell" className="dns-name">
            <code>{record.name}</code>
            <button type="button" className="button ghost small" onClick={() => copy(`${key}-name`, record.name)} aria-label={`Copy the name ${record.name}`}><Icon name="copy" size={12} />{copied === `${key}-name` ? "Copied" : "Copy"}</button>
            <small>{record.fqdn}</small>
          </span>
          <span role="cell" className="dns-value">
            {record.value ? <><code>{record.value}</code>
              <button type="button" className="button ghost small" onClick={() => copy(`${key}-value`, record.value)} aria-label={`Copy the value for ${record.name}`}><Icon name="copy" size={12} />{copied === `${key}-value` ? "Copied" : "Copy"}</button></>
              : <em>{record.name.startsWith("_msft-verify.") ? "Perception's token" : "Known once Juice Shop runs"}</em>}
          </span>
          {record.status !== "found" && <p className="dns-note" role="cell">{record.note}</p>}
        </div>;
      })}
    </div>
    {failed && <p className="dns-note" role="status">This computer did not allow copying. Select the text and copy it with Ctrl+C (Cmd+C on a Mac).</p>}
    <form className="dns-token" onSubmit={save}>
      <label className="field">Perception token
        <input value={draft} onChange={event => setDraft(event.target.value)} placeholder="Paste the token for this host name" spellCheck={false} autoComplete="off" disabled={locked || saving} />
        <span className="field-hint">{tokenProblem || `In Perception > Approved targets, add ${host} (no https://) and copy its token. Saved with the lab's options; the app then checks the _msft-verify record's value.`}</span>
      </label>
      <button className="button small" type="submit" disabled={locked || saving || !!tokenProblem || draft.trim() === token}><Icon name={saving ? "refresh" : "check"} size={13} spin={saving} />Save token</button>
    </form>
    {ready && <p className="dns-ready"><Icon name="check" size={14} />The required records are there. Choose Continue hydrating: the next step connects {host} with Azure's free certificate.</p>}
  </section>;
}
