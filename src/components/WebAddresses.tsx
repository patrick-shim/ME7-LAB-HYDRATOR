import { useState, type ReactNode } from "react";
import { T, mark, t, tx } from "../i18n";
import { DEFENDER_URL } from "../lab-links";
import type { DnsRecord, RecordGroup, WebAddresses, WebHost } from "../types";
import { Icon, openLink, useCopy, type IconName } from "../ui";
import { KeyText } from "./KeyText";
import { tokenProblem } from "./DnsRecords";

/** The steps this card stands for: their records are one task here. */
export const WEB_ADDRESS_STEPS = ["juice-dns", "juice-waf-dns", "targets-dns"];

/** Cloudflare's own address for the DNS records of an account's domain: it asks which one. */
export const CLOUDFLARE_DNS_URL = "https://dash.cloudflare.com/?to=/:account/:zone/dns/records";

const APP_NAMES: Record<WebHost["kind"], string> = {
  juice: mark("Juice Shop"),
  waf: mark("Juice Shop behind the firewall (WAF)"),
  dvwa: "DVWA",
  webgoat: "WebGoat",
};
const GROUP_NAMES: Record<string, string> = { "juice-dns": APP_NAMES.juice, "juice-waf-dns": APP_NAMES.waf, "targets-dns": mark("DVWA and WebGoat") };

const found = (records: DnsRecord[]) => records.filter(record => record.status === "found").length;
/** The records the lab needs. Perception's are among them once their code is pasted. */
const needed = (group: RecordGroup) => group.records.filter(record => record.required);
/** A record that is there but not as it should be, or one with a rule of its own: its note says what to do. */
const needsWord = (record: DnsRecord) => record.status === "wrong" || record.status === "addresses" || record.status === "unchecked" || (record.kind === "CAA" && record.status !== "found");

/** The records as a message for whoever looks after the DNS. */
export function recordsMessage(domain: string, groups: RecordGroup[]): string {
  const rows = groups.filter(group => !group.done).flatMap(needed).filter(record => record.value && record.status !== "found");
  return [
    t("Please set these DNS records at {domain} ({count}). Add the ones that are missing, and change the ones that have another value.", { domain, count: rows.length }),
    ...rows.map((record, index) => `${index + 1}. ${record.kind}\n${t("Name")}: ${record.name} (${record.fqdn})\n${t("Value")}: ${record.value}`),
    t("Turn no proxy or CDN on for a CNAME record: it must answer with the value itself."),
  ].join("\n\n");
}

export interface WebAddressActions {
  /** Keeps the code of one host; false when it was not kept (the page says why). */
  onCode: (host: string, code: string) => Promise<boolean>;
  onAnswer: (answer: "skip" | "verified") => Promise<void>;
  /** Saves the records still to add as one file; its path, or null when that failed. */
  onSaveFile: () => Promise<string | null>;
  onCheck: () => void;
  onError: (value: unknown) => void;
}

/**
 * The lab's web apps at your domain, as one task in the order it can be
 * done: Azure's addresses (the app), Perception's codes, your DNS, and
 * Verify in Perception. The codes are DNS records too, so they come before
 * the one visit to your DNS.
 */
export function WebAddressCard({ found: task, problem, count, reading, hydrating, canContinue, opens, actions }: {
  /** Null while it is read for the first time. */
  found: WebAddresses | null; problem: string | null; count: number; reading: boolean;
  /** A run is going: it goes on by itself once the records are there. */
  hydrating: boolean;
  /** Continue hydrating, at the top of the page, has steps to build. */
  canContinue: boolean;
  /** Whether the step that connects a host is done. */
  opens: (step: string) => boolean; actions: WebAddressActions;
}) {
  // The part you look at, when it is not the one that is next. The codes stay in view after the last one, until you go on.
  const [chosen, setChosen] = useState<"codes" | "dns" | null>(null);
  const trouble = problem && <div className="callout bad"><Icon name="warning" size={16} /><div><strong>{t("The app could not look")}</strong><KeyText>{tx(problem)}</KeyText>
    <button className="button small" onClick={actions.onCheck} disabled={reading}><Icon name="refresh" size={13} spin={reading} />{t("Try again")}</button></div></div>;
  if (!task) return <Card title={t("Connect your web apps to your domain")} chip={null} lead={problem ? null : t("Reading the addresses Azure gave your web apps…")}>{trouble}</Card>;

  const { domain, hosts, groups, phase } = task;
  const next = phase === "done" ? "dns" : phase;
  const view = chosen ?? next;
  const ready = groups.filter(group => group.ready).length;
  const records = groups.flatMap(needed);
  const there = found(records);
  const codes = hosts.filter(host => host.code).length;
  const allReady = ready === groups.length;
  const steps: { id: "azure" | "codes" | "dns" | "verify"; name: string; hint: string; done: boolean }[] = [
    { id: "azure", name: t("Azure addresses"), hint: allReady ? t("Ready") : t("{ready} of {total} ready", { ready, total: groups.length }), done: allReady },
    { id: "codes", name: t("Perception codes"), hint: codes === 0 && phase !== "codes" ? t("Left out") : t("{done} of {total} pasted", { done: codes, total: hosts.length }), done: phase !== "codes" },
    { id: "dns", name: t("DNS records"), hint: phase === "codes" ? t("One visit for all") : t("{done} of {total} found", { done: there, total: records.length }), done: phase === "verify" },
    { id: "verify", name: t("Verify"), hint: t("In Perception"), done: false },
  ];
  const lead = view === "codes" ? t("The apps run in Azure. Three short stops give them addresses at your domain: Perception, your DNS, and Perception once more.")
    : view === "dns" ? t("Everything for your DNS is here, in one list. Add it once; the app finds it by itself.")
    : hydrating ? t("All records are there. The lab goes on by itself, and Microsoft makes the certificates in the meantime.")
    : canContinue ? t("All records are there. Choose Continue hydrating at the top of the page to connect the addresses. The last click below does not have to wait for it.")
    : t("All records are there.");
  return <Card title={t("Connect your web apps to {domain}", { domain })} chip={view === "verify" ? t("Last click") : count > 1 ? t("1 of {count} for you", { count }) : t("Your turn")} lead={lead}>
    <ol className="wa-phases">{steps.map((step, index) => {
      const current = step.id === view;
      // Back to the codes or the records at any time; on to the records once the codes are settled.
      const open = !current && ((step.id === "codes") || (step.id === "dns" && phase !== "codes") || (step.id === "verify" && phase === "verify"));
      const inner = <><span className="dot" aria-hidden="true">{step.done && !current ? <Icon name="check" size={14} /> : step.id === "azure" ? <Icon name="refresh" size={14} spin={hydrating} /> : index + 1}</span>
        <span><strong>{step.name}</strong><small>{step.hint}</small></span></>;
      return <li key={step.id} className={current ? "now" : step.done ? "done" : ""} aria-current={current ? "step" : undefined}>
        {open ? <button type="button" onClick={() => setChosen(step.id === next ? null : step.id as "codes" | "dns")}>{inner}</button> : <div>{inner}</div>}
      </li>;
    })}</ol>
    {trouble}
    {view === "codes" && <Codes hosts={hosts} settled={phase !== "codes"} actions={actions} onEdit={() => setChosen("codes")} onNext={() => setChosen(null)} />}
    {view === "dns" && <Records task={task} there={there} total={records.length} allReady={allReady} reading={reading} hydrating={hydrating} actions={actions} />}
    {view === "verify" && <Verify hosts={hosts.filter(host => host.code)} opens={opens} hydrating={hydrating} actions={actions} />}
  </Card>;
}

function Card({ title, chip, lead, children }: { title: string; chip: string | null; lead: string | null; children: ReactNode }) {
  return <section className="your-turn web-addresses" aria-labelledby="web-addresses-title">
    <header><Icon name="globe" size={26} /><div><h2 id="web-addresses-title">{title}</h2></div>{chip && <span className="chip turn">{chip}</span>}</header>
    {lead && <p className="wa-lead">{lead}</p>}
    {children}
  </section>;
}

const Bar = ({ title, children, action }: { title: string; children?: ReactNode; action?: ReactNode }) => <div className="wa-bar"><div><strong>{title}</strong>{children && <span>{children}</span>}</div>{action}</div>;

const State = ({ tone, icon, children }: { tone: "found" | "missing" | "wrong"; icon: IconName; children: ReactNode }) => <span className={`wa-state ${tone}`}><Icon name={icon} size={14} />{children}</span>;

const Refused = () => <KeyText className="dns-note" role="status">{t("This computer did not allow copying. Select the text and copy it with Ctrl+C (Cmd+C on a Mac).")}</KeyText>;

function CopyButton({ id, text, label, copies }: { id: string; text: string; label: string; copies: ReturnType<typeof useCopy> }) {
  const done = copies.copied === id;
  return <button type="button" className={`button small wa-copy${done ? " did" : ""}`} onClick={() => copies.copy(id, text)} aria-label={label}><Icon name={done ? "check" : "copy"} size={13} />{done ? t("Copied") : t("Copy")}</button>;
}

const defenderPortal = (onError: (value: unknown) => void) => <button type="button" className="button primary" onClick={() => openLink(DEFENDER_URL).catch(onError)}>{t("Open the Defender portal")}<Icon name="external" size={15} /></button>;

function Codes({ hosts, settled, actions, onEdit, onNext }: { hosts: WebHost[]; settled: boolean; actions: WebAddressActions; onEdit: () => void; onNext: () => void }) {
  const copies = useCopy();
  const [answering, setAnswering] = useState(false);
  const none = !hosts.some(host => host.code);
  async function skip() {
    setAnswering(true);
    await actions.onAnswer("skip");
    setAnswering(false);
    onNext();
  }
  return <>
    <Bar title={t("Get one code for each address from Perception")} action={defenderPortal(actions.onError)}>
      <T text="Open {place}. For each address choose {add}, enter it, choose {none} and {save}. Then copy its code under {token} and paste it here."
        place={<b>Perception &gt; Agents &gt; Web App Pen Test Agent &gt; Approved targets</b>} add={<b>Add</b>} none={<b>No subdomains</b>} save={<b>Save</b>} token={<b>Verification token</b>} />
    </Bar>
    <div className="wa-box wa-codes">{hosts.map(host => <CodeRow key={host.host} host={host} copies={copies} onEdit={onEdit} onCode={actions.onCode} />)}</div>
    {copies.refused && <Refused />}
    <div className="wa-foot">
      <button type="button" className={`button${settled ? " primary" : ""}`} onClick={onNext} disabled={!settled}>{t("Next: DNS records")}</button>
      {!settled && <button type="button" className="button ghost" onClick={skip} disabled={answering}>{none ? t("Skip, I don't use the pen test") : t("Go on without the missing codes")}</button>}
      <span>{t("Why now? The codes are DNS records too, so you visit your DNS only once.")}</span>
    </div>
  </>;
}

/** One host's code: kept as soon as it is pasted, or when you leave the box. */
function CodeRow({ host, copies, onEdit, onCode }: { host: WebHost; copies: ReturnType<typeof useCopy>; onEdit: () => void; onCode: WebAddressActions["onCode"] }) {
  const [draft, setDraft] = useState(host.code);
  const [saving, setSaving] = useState(false);
  const problem = tokenProblem(draft);
  async function save(text: string) {
    const code = text.trim();
    if (!code || saving || code === host.code || tokenProblem(code)) return;
    // The card stays on the codes while you paste them, also after the last one.
    onEdit();
    setSaving(true);
    await onCode(host.host, code);
    setSaving(false);
  }
  const kept = !!host.code && draft.trim() === host.code;
  return <div>
    <div className="wa-who"><b>{host.host}</b><small>{t(APP_NAMES[host.kind])}</small></div>
    <CopyButton id={host.host} text={host.host} label={t("Copy the address {host}", { host: host.host })} copies={copies} />
    <input value={draft} placeholder={t("Paste its code here")} aria-label={t("Perception's code for {host}", { host: host.host })} spellCheck={false} autoComplete="off" readOnly={saving} aria-invalid={!!problem}
      onChange={event => setDraft(event.target.value)} onBlur={() => save(draft)} onKeyDown={event => { if (event.key === "Enter") void save(draft); }}
      onPaste={event => {
        const text = event.clipboardData.getData("text").trim();
        // Pasted over all of it: that is the code.
        const box = event.currentTarget;
        if (!text || (box.value && box.selectionEnd! - box.selectionStart! < box.value.length)) return;
        event.preventDefault();
        setDraft(text);
        void save(text);
      }} />
    <span className={`wa-state ${kept ? "found" : "missing"}`} role="img" aria-label={saving ? t("Saving") : kept ? t("Saved") : t("No code yet")}><Icon name={saving ? "refresh" : kept ? "check" : "clock"} size={15} spin={saving} /></span>
    {problem && <KeyText className="dns-note" role="status">{problem}</KeyText>}
  </div>;
}

function Records({ task, there, total, allReady, reading, hydrating, actions }: { task: WebAddresses; there: number; total: number; allReady: boolean; reading: boolean; hydrating: boolean; actions: WebAddressActions }) {
  const { domain, provider, groups } = task;
  const copies = useCopy();
  // Your word on the provider, when the app could not tell or is wrong.
  const [said, setSaid] = useState<boolean | null>(null);
  const [saving, setSaving] = useState(false);
  const [file, setFile] = useState<string | null>(null);
  const [opened, setOpened] = useState<Record<string, boolean>>({});
  const cloudflare = said ?? provider?.cloudflare ?? false;
  const left = groups.filter(group => !group.done).flatMap(group => group.records).filter(record => record.value && (record.status === "missing" || record.status === "unchecked")).length;
  async function save() {
    setSaving(true);
    setFile(await actions.onSaveFile());
    setSaving(false);
  }
  const saveButton = (primary: boolean) => <button type="button" className={`button${primary ? " primary" : ""}`} onClick={save} disabled={saving || left === 0}>{saving && <Icon name="refresh" size={14} spin />}{t("Save file")}</button>;
  const saved = file && <p className="wa-saved" role="status"><Icon name="check" size={14} />{t("Saved: {file}", { file })}</p>;
  const all = left === total ? t("Add all {count} at once", { count: left }) : left === 1 ? t("Add the last one") : t("Add the {count} that are missing at once", { count: left });
  return <>
    <div className="wa-provider"><Icon name="globe" size={18} />
      <span>{said !== null ? (said ? t("The DNS of {domain} is at Cloudflare", { domain }) : t("The DNS of {domain} is at another provider", { domain }))
        : provider ? <T text="The DNS of {domain} is at {provider}" domain={<b>{domain}</b>} provider={<b>{provider.name}</b>} />
        : t("The app could not see which provider keeps the DNS of {domain}", { domain })}</span>
      <button type="button" className="button ghost small" onClick={() => setSaid(!cloudflare)}>{cloudflare ? t("Not at Cloudflare?") : t("It is at Cloudflare")}</button></div>
    {!allReady && <div className="callout turn"><Icon name="hourglass" size={16} /><div><strong>{t("Azure is not ready with every address yet")}</strong>
      <KeyText>{hydrating ? t("Wait until the list is complete, and you add everything in one visit. The app fills it in by itself.") : t("Choose Continue hydrating at the top of the page: the app then gets the addresses that are missing, and the list fills in by itself.")}</KeyText></div></div>}
    {allReady && left > 0 && cloudflare && <div className="wa-quick">
      <Bar title={all}>{t("The app never asks for your Cloudflare sign-in.")}</Bar>
      <ol>
        <li><div><b>{t("Save the file with the records.")}</b>{saved}</div>{saveButton(true)}</li>
        <li><div><T text="Open Cloudflare DNS, choose {domain}, then {button}." domain={<b>{domain}</b>} button={<span className="ui-chip">Import and Export</span>} /></div>
          <button type="button" className="button" onClick={() => openLink(CLOUDFLARE_DNS_URL).catch(actions.onError)}>{t("Open Cloudflare DNS")}<Icon name="external" size={15} /></button></li>
        <li><div><T text="Under {place} select the file you saved." place={<span className="ui-chip">Import DNS records</span>} /></div></li>
      </ol>
    </div>}
    {allReady && left > 0 && !cloudflare && <>
      <Bar title={left === 1 ? t("Add this record where your DNS is kept") : t("Add these {count} records where your DNS is kept", { count: left })}>{t("Every provider asks for a type, a name and a value. Most want the short name; some want the full one under it.")}</Bar>
      <div className="wa-hand"><Icon name="people" size={20} /><div><b>{t("Does someone else look after your DNS?")}</b><span>{t("Send them the list. The app goes on when the records are there.")}</span>{saved}</div>
        <button type="button" className="button" onClick={() => copies.copy("message", recordsMessage(domain, groups))}><Icon name={copies.copied === "message" ? "check" : "copy"} size={14} />{copies.copied === "message" ? t("Copied") : t("Copy as a message")}</button>
        {saveButton(false)}</div>
    </>}
    {allReady && left > 0 && cloudflare && <div className="wa-or">{t("Or open an address and add its records one by one")}</div>}
    {groups.map(group => {
      // Open where there is something to read; with Cloudflare the file does the rest.
      const open = opened[group.step] ?? (group.records.some(needsWord) || (!cloudflare && !group.done && group.ready));
      const rows = group.records.filter(record => record.required || record.value);
      return <div className={`wa-box wa-group${group.done ? " done" : ""}`} key={group.step}>
        <button type="button" className="wa-group-head" onClick={() => setOpened({ ...opened, [group.step]: !open })} aria-expanded={open} disabled={!group.ready}>
          <Icon name="chevron" size={16} /><b>{group.host}</b><small>{t(GROUP_NAMES[group.step])}</small>
          {!group.ready ? <State tone="missing" icon="hourglass">{t("On its way from Azure")}</State>
            : group.records.some(record => record.status === "wrong" || record.status === "addresses") ? <State tone="wrong" icon="warning">{t("Needs a change")}</State>
            : <State tone={group.done ? "found" : "missing"} icon={group.done ? "check" : "clock"}>{t("{done} of {total} found", { done: found(needed(group)), total: needed(group).length })}</State>}
        </button>
        {open && group.ready && <div className="wa-table" role="table" aria-label={t("DNS records for {host}", { host: group.host })}>
          <div className="wa-row head" role="row"><span role="columnheader">{t("Type")}</span><span role="columnheader">{t("Name")}</span><span role="columnheader">{cloudflare ? t("Target, Content or Nameserver") : t("Value")}</span></div>
          {rows.map(record => <RecordRow key={`${record.kind} ${record.fqdn} ${record.value}`} record={record} cloudflare={cloudflare} copies={copies} />)}
        </div>}
      </div>;
    })}
    {copies.refused && <Refused />}
    <div className="wa-foot"><button type="button" className="button" onClick={actions.onCheck} disabled={reading}><Icon name="refresh" size={15} spin={reading} />{t("Check now")}</button>
      <span role="status"><Icon name="pulse" size={15} />{total > 0 && there === total ? t("All {total} are there.", { total }) : t("The app looks for them by itself, every 20 seconds. {done} of {total} found.", { done: there, total })}</span></div>
  </>;
}

function RecordRow({ record, cloudflare, copies }: { record: DnsRecord; cloudflare: boolean; copies: ReturnType<typeof useCopy> }) {
  const key = `${record.kind} ${record.fqdn} ${record.value}`;
  const there = record.status === "found";
  return <div className={`wa-row ${record.status}`} role="row">
    <b role="cell">{record.kind}{there && <Icon name="check" size={14} />}{there && <span className="sr-only"> {t("Found")}</span>}</b>
    <span role="cell" className="wa-cell"><span><code>{record.name}</code><small>{record.fqdn}</small></span><CopyButton id={`${key} name`} text={record.name} label={t("Copy the name {name}", { name: record.name })} copies={copies} /></span>
    <span role="cell" className="wa-cell"><code>{record.value}</code><CopyButton id={`${key} value`} text={record.value} label={t("Copy the value for {name}", { name: record.name })} copies={copies} /></span>
    {needsWord(record) ? <p role="cell" className="wa-tip bad"><Icon name="warning" size={15} /><span>{tx(record.note)}</span></p>
      : record.kind === "CNAME" && !there && <p role="cell" className="wa-tip"><Icon name="cloud" size={15} /><span>{cloudflare ? t("Set Proxy status to DNS only: click the orange cloud once, so it turns grey.") : t("If your provider offers a proxy or CDN for this record, leave it off.")}</span></p>}
  </div>;
}

function Verify({ hosts, opens, hydrating, actions }: { hosts: WebHost[]; opens: (step: string) => boolean; hydrating: boolean; actions: WebAddressActions }) {
  const [answering, setAnswering] = useState(false);
  async function verified() {
    setAnswering(true);
    await actions.onAnswer("verified");
    setAnswering(false);
  }
  const coming = (host: WebHost) => !hydrating ? t("Opens after Continue hydrating") : host.kind === "waf" ? t("Certificate on its way, up to an hour") : host.kind === "juice" ? t("Certificate on its way, 5 to 15 minutes") : t("Being built");
  return <>
    <Bar title={t("Choose Verify next to each address in Perception")} action={defenderPortal(actions.onError)}>
      <T text="Open {place}, select each address and choose {verify}. If it says Failed verification, wait five minutes and choose it again." place={<b>Perception &gt; Agents &gt; Web App Pen Test Agent &gt; Approved targets</b>} verify={<b>Verify</b>} />
    </Bar>
    <div className="wa-box wa-verify">{hosts.map(host => {
      const seen = host.record === "found";
      const open = opens(host.opensAfter);
      return <div key={host.host}><b>{host.host}</b>
        <State tone={seen ? "found" : "missing"} icon={seen ? "check" : "clock"}>{seen ? t("Code found") : t("Code not seen yet")}</State>
        <State tone={open ? "found" : "missing"} icon={open ? "check" : "clock"}>{open ? t("Opens now") : coming(host)}</State></div>;
    })}</div>
    <div className="wa-foot"><button type="button" className="button" onClick={verified} disabled={answering}><Icon name={answering ? "refresh" : "check"} size={15} spin={answering} />{t("I've done it")}</button>
      <span>{t("Perception does not tell the app whether you verified, so tell it here.")}</span></div>
  </>;
}
