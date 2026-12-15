import { useMemo, useState, type CSSProperties } from "react";
import { BrandIcon, type BrandName } from "../brand/icons";
import { changeFollowUp, changeHeadline, optionFacts, summarizeChanges, type ChangeLine, type PlaceSummary } from "../change-summary";
import { minutesText, monthlyUsdText } from "../lab-view";
import { Icon } from "../ui";
import type { LabProfile, PlannedStep, StepEffect, StepState } from "../types";
import { StepIcon } from "./StepIcon";

/** The mark in front of each line, as in a change plan. */
const MARK: Record<StepEffect, string> = { create: "+", tenant_wide: "~", you: "◆", blocked: "!", waits: "…", built: "=", reused: "=", skipped: "–" };
const LABEL: Record<StepEffect, string> = {
  create: "New for the lab", tenant_wide: "Tenant setting", you: "Your task", blocked: "Cannot start yet", waits: "Waits for a blocked step",
  built: "Done by an earlier run", reused: "Already there, used as is", skipped: "Off in Lab options",
};
/** Lines shown before "Show all". */
const FIRST_LINES = 6;

/**
 * Before Hydrate starts: what the run does to the Microsoft 365 tenant and
 * the Azure subscription, read from the tenant and the Lab options.
 */
export function ChangeSummary({ plan, states, lab, cost, minutes, readAt, now, onJump }: {
  plan: PlannedStep[]; states: Record<string, StepState>; lab: LabProfile;
  cost: { steps: { title: string; usd: number }[]; total: number }; minutes: [number, number]; readAt: number; now: number;
  onJump: (stepId: string) => void;
}) {
  const costIds = useMemo(() => {
    const titles = new Set(cost.steps.map(item => item.title));
    return plan.filter(step => titles.has(step.info.title)).map(step => step.info.id);
  }, [plan, cost.steps]);
  const summary = useMemo(() => summarizeChanges(plan, states, costIds), [plan, states, costIds]);
  // Open the first time; a lab built before shows the counts and opens on request.
  const firstRun = summary.tenant.counts.built + summary.azure.counts.built === 0;
  const [open, setOpen] = useState(firstRun);
  if (!summary.changing) return null;
  const tenant = lab.defaultDomain || lab.tenantName || lab.tenant;
  const subscription = lab.subscriptionName || lab.subscriptionId;
  const ago = readAt ? Math.max(0, Math.round((now - readAt) / 60000)) : 0;
  const followUp = changeFollowUp(summary);
  const facts = optionFacts(lab.options);
  return <section className="change-set" aria-labelledby="change-set-title">
    <header className="cs-head">
      <div>
        <h2 id="change-set-title">{firstRun ? "What hydrating changes" : "What continuing changes"}</h2>
        <p>Read from {tenant} {ago < 1 ? "just now" : `${ago} min ago`}, with your Lab options. Nothing has changed yet.</p>
      </div>
      <button className="button small ghost" aria-expanded={open} aria-controls="change-set-places" onClick={() => setOpen(value => !value)}>
        <Icon name="chevron" size={13} />{open ? "Hide the list" : "Show the list"}</button>
    </header>

    <p className="cs-tally" aria-label={changeHeadline(summary)}>
      <span className="tally create"><b><i>+</i>{summary.adds}</b> to add for the lab</span>
      {summary.tenantWide > 0 && <span className="tally tenant_wide"><b><i>~</i>{summary.tenantWide}</b> tenant {summary.tenantWide === 1 ? "setting" : "settings"} to change</span>}
      {summary.yours > 0 && <span className="tally you"><b><i>◆</i>{summary.yours}</b> portal {summary.yours === 1 ? "task" : "tasks"} for you</span>}
      <span className="tally keep"><b>0</b> existing items deleted</span>
    </p>
    <p className="cs-follow">
      {cost.total > 0 ? `Azure charges start at ${monthlyUsdText(cost.total)} and run until you choose Dehydrate or Save cost.` : "This run adds no Azure charges."} Usually {minutesText(minutes)} in all.
    </p>
    {followUp && <p className="cs-follow">{followUp}</p>}

    <div className="cs-places" id="change-set-places">
      <Place title="Microsoft 365 tenant" brand="entra-product-family" who={tenant} data={summary.tenant} open={open} onJump={onJump}
        after={summary.tenantWide > 0 ? "Each tenant setting the run changes is listed under Dehydrate, which asks whether to undo it or keep it." : "The run changes no setting of the whole tenant."} />
      <Place title="Azure subscription" brand="resource-groups" who={subscription} data={summary.azure} open={open} onJump={onJump}
        after={`The lab's Azure resources go in the resource group rg-e7lab-${lab.labId}. Dehydrate deletes that group with all that is in it.`} />
    </div>

    {facts.length > 0 && <div className="cs-options" aria-label="From your Lab options">
      <span className="cs-options-title">From your Lab options</span>
      {facts.map(fact => <span key={fact.text} className="cs-fact"><Icon name={fact.icon} size={13} />{fact.text}</span>)}
    </div>}

    <ul className="cs-promises">
      <li><Icon name="shield" size={15} /><span>Nothing that was there before the lab is deleted. What is already set up is used as it is.</span></li>
      <li><Icon name="undo" size={15} /><span>Every change is recorded. Dehydrate removes what the lab made and asks before it undoes a tenant setting.</span></li>
      <li><Icon name="history" size={15} /><span>Stop at any time. Continue hydrating checks each step first, so nothing is made twice.</span></li>
    </ul>
  </section>;
}

function Place({ title, brand, who, data, open, after, onJump }: {
  title: string; brand: BrandName; who: string; data: PlaceSummary; open: boolean; after: string; onJump: (stepId: string) => void;
}) {
  const [all, setAll] = useState(false);
  const shown = all ? data.changes : data.changes.slice(0, FIRST_LINES);
  const c = data.counts;
  // One bar, before and after: the solid part is in place now, the colours are what this run adds.
  const segments: [StepEffect | "now" | "gap", number][] = [["now", data.now], ["create", c.create], ["tenant_wide", c.tenant_wide], ["you", c.you], ["gap", c.blocked + c.waits]];
  const meterLabel = `Now ${data.now} of ${data.total} in place. After hydrating, ${data.after} of ${data.total}.`;
  return <article className="cs-place">
    <div className="cs-place-head">
      <BrandIcon name={brand} size={26} />
      <div><h3>{title}</h3><span title={who}>{who}</span></div>
    </div>
    <div className="cs-meter" role="img" aria-label={meterLabel}>
      {segments.filter(([, n]) => n > 0).map(([kind, n], index) => <span key={kind} className={`cs-seg ${kind}`} style={{ flexGrow: n, "--i": index } as CSSProperties} />)}
    </div>
    <div className="cs-meter-text" aria-hidden="true">
      <span>Now <b>{data.now}</b> of {data.total}</span>
      <Icon name="arrow" size={13} />
      <span>After <b>{data.after}</b> of {data.total}</span>
    </div>
    <p className="cs-after">{after}</p>
    {open && <>
      {data.changes.length > 0 && <ol className="cs-ledger">{shown.map(line => <Line key={line.id} line={line} onJump={onJump} />)}</ol>}
      {data.changes.length > FIRST_LINES && <button className="link-button cs-more" onClick={() => setAll(value => !value)}>{all ? "Show fewer" : `Show all ${data.changes.length} changes`}</button>}
      {data.unchanged.length > 0 && <details className="cs-unchanged">
        <summary>{unchangedText(data)}</summary>
        <ol className="cs-ledger">{data.unchanged.map(line => <Line key={line.id} line={line} onJump={onJump} />)}</ol>
      </details>}
    </>}
  </article>;
}

function unchangedText(data: PlaceSummary): string {
  const parts: string[] = [];
  if (data.now > 0) parts.push(`${data.now} already in place, left as ${data.now === 1 ? "it is" : "they are"}`);
  if (data.counts.skipped > 0) parts.push(`${data.counts.skipped} off in Lab options`);
  return parts.join(", ");
}

function Line({ line, onJump }: { line: ChangeLine; onJump: (stepId: string) => void }) {
  return <li className={`cs-line ${line.effect}`}>
    <span className="cs-mark" title={LABEL[line.effect]} aria-label={LABEL[line.effect]}>{MARK[line.effect]}</span>
    <StepIcon stepId={line.id} size={18} />
    <div className="cs-line-text">
      <button className="cs-line-title" onClick={() => onJump(line.id)} title="Show this step below">{line.title}</button>
      {line.tenantWide && line.effect === "you" && <span className="cs-badge">Tenant setting</span>}
      {line.usd > 0 && <span className="cost-tag">US${line.usd} a month</span>}
      {line.detail && <small>{line.detail}</small>}
    </div>
  </li>;
}
