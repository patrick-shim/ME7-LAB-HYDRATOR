import { useState, type FormEvent, type ReactNode } from "react";
import { RecordRows, tokenProblem } from "../components/DnsRecords";
import { t } from "../i18n";
import { DEFENDER_URL } from "../lab-links";
import type { ExposureHost } from "../types";
import { Icon, openLink, useCopy } from "../ui";
import { KeyText } from "../components/KeyText";

/** DVWA and WebGoat: the app keeps their DNS records in the lab's own zone. */
const appKeepsDns = (row: ExposureHost) => row.origin === "dvwa" || row.origin === "webgoat";

/** Steps done, by what the app can see (a pasted token, the record in public DNS) and what you say (Perception shows Verified). */
export function stepsDone(row: ExposureHost, token: string, verified: boolean): number {
  if (verified) return 3;
  // Public DNS could not be asked: only a token the app has shows that you got this far.
  if (row.owner !== "missing" && (row.owner !== "unchecked" || !!row.record?.value)) return 2;
  return token.trim() ? 1 : 0;
}

/**
 * From a host Perception does not know to its first pen test, in the order
 * you do it. The app ticks what it can see; whether Perception shows the host
 * as Verified it cannot read, so it asks you.
 */
export function OwnerSteps({ row, held, saving, reading, verified, onSave, onRead, onVerified, onStart, onError }: {
  row: ExposureHost; held: boolean; saving: boolean; reading: boolean; verified: boolean;
  onSave: (token: string) => void; onRead: () => void; onVerified: () => void; onStart: () => void; onError: (value: unknown) => void;
}) {
  const { copied, refused, copy } = useCopy();
  const [token, setToken] = useState(row.record?.value ?? "");
  const problem = tokenProblem(token);
  const written = appKeepsDns(row);
  const host = row.host;
  const done = stepsDone(row, token, verified);
  const portal = <button type="button" className="button small" onClick={() => openLink(DEFENDER_URL).catch(onError)}>{t("Open the Defender portal")}<Icon name="external" size={12} /></button>;
  function save(event: FormEvent) {
    event.preventDefault();
    onSave(token.trim());
  }
  const step = (number: number, title: string, body: ReactNode) => <li className={number <= done ? "done" : number === done + 1 ? "now" : ""} aria-current={number === done + 1 ? "step" : undefined}>
    <span className={`step-number${number <= done ? " done" : ""}`} aria-hidden="true">{number <= done ? <Icon name="check" size={13} /> : number}</span>
    <div><strong>{title}{number <= done && <span className="sr-only"> {t("Done")}</span>}</strong>{body}</div>
  </li>;
  return <section id="owner-steps" tabIndex={-1} className="owner-steps" aria-label={t("Get {host} ready for its first pen test", { host })}>
    <h3>{t("Get {host} ready for its first pen test", { host })}</h3>
    <KeyText>{t("Perception attacks only web apps it knows are yours. You show it once for each host; it takes a few minutes.")}{" "}
      {done < 2 && <button type="button" className="link-button" onClick={onVerified}>{t("Approved targets already says Verified")}</button>}</KeyText>
    <ol>
      {step(1, t("Add the host to Perception"), done < 2 && <>
        <KeyText>{t("In the Defender portal, open Perception > Agents > Web App Pen Test Agent > Approved targets. Choose Add, enter {host}, choose No subdomains, then Save.", { host })}</KeyText>
        <div className="form-actions">{portal}
          <button type="button" className="button small ghost" onClick={() => copy("host", host)}><Icon name="copy" size={12} />{copied === "host" ? t("Copied") : t("Copy the host name")}</button>
          {refused === "host" && <span className="faint" role="status">{t("This computer did not allow copying. Select the text and copy it yourself.")}</span>}
        </div></>)}
      {step(2, row.origin === "found" ? t("Add its TXT record") : t("Paste its token here"), done < 2 && <>
        <KeyText>{t("The host now has a row in Approved targets. Copy its token with the copy button under Verification token.")}{" "}
          {written ? t("Paste it here: the app writes the DNS record itself, and you add nothing to your DNS.")
            : row.origin === "found" ? t("Then add this record at your DNS provider, with the token as its value.")
            : t("Paste it here, then add this record at your DNS provider.")}</KeyText>
        {row.origin !== "found" && <form className="dns-token" onSubmit={save}>
          <label className="field">{t("Perception token")}
            <input value={token} onChange={event => setToken(event.target.value)} placeholder={t("Paste the token for this host name")} spellCheck={false} autoComplete="off" disabled={saving} />
            {problem && <KeyText as="span" className="field-hint">{problem}</KeyText>}</label>
          <button className={`button small${done === 1 ? " primary" : ""}`} type="submit" disabled={held || !token.trim() || !!problem}><Icon name={saving ? "refresh" : "check"} size={13} spin={saving} />{written ? t("Save and write the record") : t("Save token")}</button>
        </form>}
        {saving && written && <p role="status" className="faint">{t("Writing the record, then waiting until the internet sees it. This can take half a minute.")}</p>}
        {!written && row.record && <><RecordRows records={[row.record]} unknown="" />
          <div className="form-actions"><button type="button" className="button small ghost" onClick={onRead} disabled={held}><Icon name="refresh" size={12} spin={reading} />{t("Check the record now")}</button></div></>}
        {!saving && !!row.record?.value && <p className="faint">{t("The internet does not see the record yet. This page looks again every minute.")}</p>}
      </>)}
      {step(3, t("Verify it in Perception"), done < 3 && <>
        <KeyText>{t("In Approved targets, select {host} and choose Verify. Its status changes to Verified. If it says Failed verification, wait five minutes and choose Verify again: DNS servers can remember for that long that the record was not there.", { host })}</KeyText>
        {done === 2 && <div className="form-actions">{portal}<button type="button" className="button small primary" onClick={onVerified}><Icon name="check" size={13} />{t("It says Verified")}</button></div>}
      </>)}
      {step(4, t("Start the pen test"), <>
        <KeyText>{t("A few minutes later Perception shows its test plan and waits for your approval. This page tells you when.")}</KeyText>
        {done === 3 && <div className="form-actions"><button type="button" className="button primary" onClick={onStart} disabled={held}><Icon name="play" size={14} />{t("Start the pen test")}</button></div>}
      </>)}
    </ol>
  </section>;
}
