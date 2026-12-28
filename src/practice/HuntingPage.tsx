import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { t, tx } from "../i18n";
import { Icon, engineError, openLink, useCopy } from "../ui";
import { ADVANCED_HUNTING } from "../components/HuntingQueries";
import { KeyText } from "../components/KeyText";
import { NeedSignIn, ReadProblem, readAt } from "../components/PageParts";
import { Part, PracticeHeading, Row, StateChip, type PracticeProps } from "../components/Practice";
import { ProductChip } from "../components/SignalItems";
import { useKept } from "../kept";
import { useScenario } from "../lab-reads";
import { recall, remember } from "../remembered";
import { EasmConnectionRow, type EasmData } from "./EasmConnection";
import type { PracticeState } from "./states";
import type { CaseRecords, HuntingCase, HuntingQuery, ScenarioView } from "../types";

/** Try the lab > Defender hunting: cases to work on as a SOC analyst, with KQL queries over the lab's own signals. */
export function HuntingPage({ lab, signedIn, operation, locked, why, onConnect, onOptions, onHydrate, onSignals, onIdentity, onPlaybook, onError }: PracticeProps & {
  onSignals: () => void; onIdentity: () => void;
  /** Opens Perception playbooks at this playbook. */
  onPlaybook: (name: string) => void;
}) {
  const { view, problem, read } = useScenario(lab, operation);
  return <>
    <PracticeHeading practice="hunting" text={t("Work with the lab's own data as a security analyst does: read what happened, run the KQL queries in Defender, answer the questions, then compare.")} />
    {!signedIn && <NeedSignIn onGo={onConnect} />}
    {problem && <ReadProblem text={tx(problem)} onAgain={() => void read()} />}
    {!view && !problem && <div className="empty-state working-now"><Icon name="refresh" size={30} spin /><span>{t("Reading the lab's record…")}</span></div>}
    {view && <HuntingPractice labId={lab.labId} view={view} locked={locked} why={why} onOptions={onOptions} onHydrate={onHydrate} onSignals={onSignals} onIdentity={onIdentity} onPlaybook={onPlaybook} onError={onError} />}
  </>;
}

/** The numbers of the cases that need a page's signals or Defender EASM, such as "1, 2, 3". */
const numbers = (cases: HuntingCase[], page: HuntingCase["signals"][number]) => cases.flatMap((item, at) => item.signals.includes(page) ? [at + 1] : []).join(", ");

export function HuntingPractice({ labId, view, locked, why, onOptions, onHydrate, onSignals, onIdentity, onPlaybook, onError, first = null }: {
  labId: string; view: ScenarioView; locked: boolean; why?: string;
  onOptions: () => void; onHydrate: () => void; onSignals: () => void; onIdentity: () => void; onPlaybook: (name: string) => void; onError: (value: unknown) => void;
  /** The case that is open at first. */
  first?: string | null;
}) {
  const cases = view.hunting ?? [];
  const [open, setOpen] = useState<string | null>(first);
  const [done, setDone] = useState<string[]>(() => (recall(`huntingDone.${labId}`) ?? "").split(",").filter(Boolean));
  // Still there when you come back to the page, until a new set of signals is sent.
  const [kept, setRecords] = useKept<CaseRecords[]>(`hunting.${labId} ${view.signalsAt} ${view.identity?.signalsAt}`);
  const records = kept?.value ?? null;
  const finish = (id: string) => {
    const next = done.includes(id) ? done.filter(item => item !== id) : [...done, id];
    setDone(next);
    remember(`huntingDone.${labId}`, next.join(",") || null);
  };
  const finished = cases.filter(item => done.includes(item.id)).length;
  return <>
    <Part name="ready">
      <SignalsRow title={t("Threat signals")} off={!view.chosen} sentAt={view.signalsAt} cases={numbers(cases, "signals")} label={t("Open Threat signals")} onOpen={onSignals} />
      <SignalsRow title={t("Active Directory signals")} off={!view.identity} sentAt={view.identity?.signalsAt ?? null} cases={numbers(cases, "identity")} label={t("Open Active Directory")} onOpen={onIdentity} />
      {view.easm !== undefined && <EasmConnectionRow easm={view.easm} data={easmData(cases, records)} cases={numbers(cases, "easm")} onOptions={onOptions} onHydrate={onHydrate} />}
      <RecordsCheck cases={cases} labId={labId} records={records} checkedAt={kept?.at} onRecords={setRecords} disabled={locked} why={why} />
    </Part>
    <Part name="try">
      <div className="hunt-how">
        <KeyText>{t("Copy a query, paste it into the advanced hunting query editor and choose Run query. The queries only read, so they change nothing in the tenant.")}</KeyText>
        <button className="button small" onClick={() => openLink(ADVANCED_HUNTING).catch(onError)}>{t("Open advanced hunting")}<Icon name="external" size={13} /></button>
      </div>
      <ol className="cases">{cases.map((item, at) => <Case key={item.id} number={at + 1} item={item} open={open === item.id} done={done.includes(item.id)}
        records={records?.find(found => found.id === item.id) ?? null}
        onOpen={() => setOpen(open === item.id ? null : item.id)} onDone={() => finish(item.id)} onPlaybook={onPlaybook} />)}</ol>
    </Part>
    <Part name="results">
      <Row title={t("Your progress")} text={t("{done} of {total} cases finished.", { done: finished, total: cases.length })} />
      <Row title={t("Practice again with new signals")} text={t("Send the signals again on Threat signals or Active Directory to get new records. Hunting changes nothing, so there is nothing to undo.")}>
        <button className="button small" onClick={onSignals}>{t("Open Threat signals")}</button>
      </Row>
    </Part>
  </>;
}

/** Whether the case about EASM found something in the last check; not known when Defender did not answer it. */
function easmData(cases: HuntingCase[], records: CaseRecords[] | null): EasmData {
  const id = cases.find(item => item.signals.includes("easm"))?.id;
  const found = records?.find(item => item.id === id);
  if (!found || found.queries[0]?.problem) return "unknown";
  return foundRows(found) > 0 ? "there" : "none";
}

/** Whether one page's signals were sent, which cases need them, and the way there when they were not. */
function SignalsRow({ title, off, sentAt, cases, label, onOpen }: { title: string; off: boolean; sentAt: string | null; cases: string; label: string; onOpen: () => void }) {
  const state: PracticeState = off ? { tone: "off", text: t("Off in Lab options") } : sentAt ? { tone: "ok", text: t("Ready") } : { tone: "turn", text: t("Not sent yet") };
  return <Row title={title} text={sentAt && !off ? t("Sent {time}, for cases {cases}.", { time: sentAt, cases }) : t("Cases {cases} need them.", { cases })}>
    <StateChip state={state} />
    {(off || !sentAt) && <button className="button small" onClick={onOpen}>{label}</button>}
  </Row>;
}

/** Asks Defender whether it holds records for the cases, so nobody hunts for what has not arrived yet. */
function RecordsCheck({ cases, labId, records, checkedAt, onRecords, disabled, why }: { cases: HuntingCase[]; labId: string; records: CaseRecords[] | null; checkedAt?: number; onRecords: (value: CaseRecords[]) => void; disabled: boolean; why?: string }) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  async function check() {
    setBusy(true); setProblem(null);
    try { onRecords(await invoke<CaseRecords[]>("hunting_records", { labId, case: null })); } catch (value) { setProblem(engineError(value)); } finally { setBusy(false); }
  }
  const found = records?.filter(item => foundRows(item) > 0).length ?? 0;
  return <div className="alerts-check">
    <div className="form-actions">
      <button className="button small" onClick={check} disabled={disabled || busy} title={why ?? t("Runs the cases' queries in Defender and counts what they find. Changes nothing.")}><Icon name={busy ? "refresh" : "search"} size={13} spin={busy} />{busy ? t("Checking…") : t("Check the records in Defender")}</button>
      {records && !busy && <KeyText as="span" className="field-hint" role="status">{found === cases.length
        ? t("Defender holds records for all {total} cases.", { total: cases.length })
        : t("Defender holds records for {found} of {total} cases. New signals can take up to an hour to show, new data from EASM up to 32 hours.", { found, total: cases.length })}{checkedAt && <> {t("Updated {time}", { time: readAt(checkedAt) })}</>}</KeyText>}
    </div>
    {problem && <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{tx(problem)}</KeyText></div>}
  </div>;
}

/** A case can be worked on once its first query finds something. */
const foundRows = (item: CaseRecords) => item.queries[0]?.rows ?? 0;

function Case({ number, item, open, done, records, onOpen, onDone, onPlaybook }: {
  number: number; item: HuntingCase; open: boolean; done: boolean; records: CaseRecords | null;
  onOpen: () => void; onDone: () => void; onPlaybook: (name: string) => void;
}) {
  const [answers, setAnswers] = useState(false);
  const body = `case-${item.id}`;
  return <li className={`case${open ? " open" : ""}${done ? " done" : ""}`}>
    <button className="case-head" aria-expanded={open} aria-controls={body} onClick={onOpen}>
      <span className="case-number">{done ? <Icon name="check" size={16} /> : number}{done && <span className="sr-only">{t("Finished")}</span>}</span>
      <span className="case-name"><strong>{tx(item.name)}</strong><span>{tx(item.brief)}</span></span>
      {!item.ready && <span className="chip turn"><Icon name="hourglass" size={12} />{item.signals.includes("easm") ? t("Not built yet") : t("Signals not sent yet")}</span>}
      {item.products.map(product => <ProductChip key={product.short} short={product.short} product={product.name} />)}
      <Icon name="chevron" size={16} />
    </button>
    {open && <div className="case-body" id={body}>
      <section><h3>{t("What happened")}</h3><KeyText>{tx(item.story)}</KeyText></section>
      {item.queries.map((query, at) => <Query key={query.title} number={at + 1} query={query} records={records?.queries[at] ?? null} />)}
      <section>
        <h3>{t("Answer for yourself")}</h3>
        <ol className="case-questions">{item.questions.map(question => <li key={question.ask}>
          <span>{tx(question.ask)}</span>{answers && <KeyText className="case-answer">{tx(question.answer)}</KeyText>}</li>)}</ol>
        <div className="form-actions"><button className="button small" aria-expanded={answers} onClick={() => setAnswers(!answers)}><Icon name={answers ? "cross" : "check"} size={13} />{answers ? t("Hide the answers") : t("Show the answers")}</button></div>
      </section>
      <section>
        <h3>{t("What comes next")}</h3><KeyText>{tx(item.next)}</KeyText>
        <div className="form-actions">
          <button className="button primary small" onClick={onDone}><Icon name={done ? "undo" : "check"} size={13} />{done ? t("Mark as not finished") : t("Mark as finished")}</button>
          <button className="button ghost small" onClick={() => onPlaybook(item.playbook)}><Icon name="sparkle" size={13} />{t("Compare with Perception: {playbook}", { playbook: item.playbook })}</button>
        </div>
      </section>
    </div>}
  </li>;
}

function Query({ number, query, records }: { number: number; query: HuntingQuery; records: { rows: number; problem?: string | null } | null }) {
  const { copied, refused, copy } = useCopy();
  return <section className="case-query">
    <div className="hunt-title">
      <h3>{t("Query {number}: {title}", { number, title: tx(query.title) })}</h3>
      {records && !records.problem && <span className={`chip ${records.rows > 0 ? "ok" : ""}`}>{records.rows === 1 ? t("1 row now") : t("{count} rows now", { count: records.rows })}</span>}
      <button className="button small" onClick={() => copy(query.title, query.text)}><Icon name="copy" size={13} />{copied ? t("Copied") : t("Copy query")}</button>
    </div>
    <KeyText>{tx(query.purpose)}</KeyText>
    {records?.problem && <KeyText role="status">{tx(records.problem)}</KeyText>}
    {refused && <KeyText role="status">{t("This computer did not allow copying. Select the query below and copy it with Ctrl+C (Cmd+C on a Mac).")}</KeyText>}
    <pre className="hunt-text" tabIndex={0} aria-label={t("Query: {title}", { title: tx(query.title) })}><code>{query.text}</code></pre>
  </section>;
}
