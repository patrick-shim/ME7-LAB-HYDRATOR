import { useMemo, useState, type CSSProperties } from "react";
import { BrandIcon, type BrandName } from "../brand/icons";
import { changeFollowUp, changeHeadline, optionFacts, summarizeChanges, type ChangeLine, type PlaceSummary } from "../change-summary";
import { T, mark, t, useLang } from "../i18n";
import { minutesText, monthlyUsdText } from "../lab-view";
import { Icon } from "../ui";
import { KeyText } from "./KeyText";
import type { LabProfile, PlannedStep, StepEffect, StepState } from "../types";
import { StepIcon } from "./StepIcon";

/** The mark in front of each line, as in a change plan. */
const MARK: Record<StepEffect, string> = { create: "+", tenant_wide: "~", you: "◆", blocked: "!", waits: "…", built: "=", reused: "=", skipped: "–" };
const LABEL: Record<StepEffect, string> = {
  create: mark("New for the lab"), tenant_wide: mark("Tenant setting"), you: mark("Your task"), blocked: mark("Cannot start yet"), waits: mark("Waits for a blocked step"),
  built: mark("Done by an earlier run"), reused: mark("Already there, used as is"), skipped: mark("Off in Lab options"),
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
  const lang = useLang();
  const costIds = useMemo(() => {
    const titles = new Set(cost.steps.map(item => item.title));
    return plan.filter(step => titles.has(step.info.title)).map(step => step.info.id);
  }, [plan, cost.steps]);
  // The lines hold text in the window's language: read again when it changes.
  const summary = useMemo(() => summarizeChanges(plan, states, costIds), [plan, states, costIds, lang]);
  // Open the first time; a lab built before shows the counts and opens on request.
  const firstRun = summary.tenant.counts.built + summary.azure.counts.built === 0;
  const [open, setOpen] = useState(firstRun);
  // Nothing for a run to add: what is left is yours, and it is shown at the top of the page.
  if (!summary.changing || (!firstRun && summary.adds + summary.tenantWide === 0)) return null;
  const tenant = lab.defaultDomain || lab.tenantName || lab.tenant;
  const subscription = lab.subscriptionName || lab.subscriptionId;
  const ago = readAt ? Math.max(0, Math.round((now - readAt) / 60000)) : 0;
  const followUp = changeFollowUp(summary);
  const facts = optionFacts(lab.options);
  return <section className="change-set" aria-labelledby="change-set-title">
    <header className="cs-head">
      <div>
        <h2 id="change-set-title">{firstRun ? t("What hydrating changes") : t("What continuing changes")}</h2>
        <p>{ago < 1 ? t("Read from {tenant} just now, with your Lab options. Reading it changed nothing.", { tenant }) : t("Read from {tenant} {minutes} min ago, with your Lab options. Reading it changed nothing.", { tenant, minutes: ago })}</p>
      </div>
      <button className="button small ghost" aria-expanded={open} aria-controls="change-set-places" onClick={() => setOpen(value => !value)}>
        <Icon name="chevron" size={13} />{open ? t("Hide the list") : t("Show the list")}</button>
    </header>

    <p className="cs-tally" aria-label={changeHeadline(summary)}>
      <span className="tally create"><T text="{count} to add for the lab" count={<b><i>+</i>{summary.adds}</b>} /></span>
      {summary.tenantWide > 0 && <span className="tally tenant_wide">{summary.tenantWide === 1 ? <T text="{count} tenant setting to change" count={<b><i>~</i>1</b>} /> : <T text="{count} tenant settings to change" count={<b><i>~</i>{summary.tenantWide}</b>} />}</span>}
      {summary.yours > 0 && <span className="tally you">{summary.yours === 1 ? <T text="{count} portal task for you" count={<b><i>◆</i>1</b>} /> : <T text="{count} portal tasks for you" count={<b><i>◆</i>{summary.yours}</b>} />}</span>}
      <span className="tally keep"><T text="{count} existing items deleted" count={<b>0</b>} /></span>
    </p>
    <p className="cs-follow">
      {cost.total > 0 ? t("Azure charges start at {amount} and run until you choose Dehydrate or Save cost.", { amount: monthlyUsdText(cost.total) }) : t("This run adds no Azure charges.")} {t("Usually {time} in all.", { time: minutesText(minutes) })}
    </p>
    {followUp && <p className="cs-follow">{followUp}</p>}

    <div className="cs-places" id="change-set-places">
      <Place title={t("Microsoft 365 tenant")} brand="entra-product-family" who={tenant} data={summary.tenant} open={open} onJump={onJump}
        after={summary.tenantWide > 0 ? t("Each tenant setting the run changes is listed under Dehydrate, which asks whether to undo it or keep it.") : t("The run changes no setting of the whole tenant.")} />
      <Place title={t("Azure subscription")} brand="resource-groups" who={subscription} data={summary.azure} open={open} onJump={onJump}
        after={t("The lab's Azure resources go in resource groups of their own. Dehydrate deletes those groups with all that is in them.")} />
    </div>

    {facts.length > 0 && <div className="cs-options" aria-label={t("From your Lab options")}>
      <span className="cs-options-title">{t("From your Lab options")}</span>
      {facts.map(fact => <span key={fact.text} className="cs-fact"><Icon name={fact.icon} size={13} />{fact.text}</span>)}
    </div>}

    <ul className="cs-promises">
      <li><Icon name="shield" size={15} /><KeyText as="span">{t("Nothing that was there before the lab is deleted. What is already set up is used as it is.")}</KeyText></li>
      <li><Icon name="undo" size={15} /><KeyText as="span">{t("Every change is recorded. Dehydrate removes what the lab made and asks before it undoes a tenant setting.")}</KeyText></li>
      <li><Icon name="history" size={15} /><KeyText as="span">{t("Stop at any time. Continue hydrating checks each step first, so nothing is made twice.")}</KeyText></li>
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
  const meterLabel = t("Now {now} of {total} in place. After hydrating, {after} of {total}.", { now: data.now, after: data.after, total: data.total });
  return <article className="cs-place">
    <div className="cs-place-head">
      <BrandIcon name={brand} size={26} />
      <div><h3>{title}</h3><span title={who}>{who}</span></div>
    </div>
    <div className="cs-meter" role="img" aria-label={meterLabel}>
      {segments.filter(([, n]) => n > 0).map(([kind, n], index) => <span key={kind} className={`cs-seg ${kind}`} style={{ flexGrow: n, "--i": index } as CSSProperties} />)}
    </div>
    <div className="cs-meter-text" aria-hidden="true">
      <span><T text="Now {count} of {total}" count={<b>{data.now}</b>} total={data.total} /></span>
      <Icon name="arrow" size={13} />
      <span><T text="After {count} of {total}" count={<b>{data.after}</b>} total={data.total} /></span>
    </div>
    <KeyText className="cs-after">{after}</KeyText>
    {open && <>
      {data.changes.length > 0 && <ol className="cs-ledger">{shown.map(line => <Line key={line.id} line={line} onJump={onJump} />)}</ol>}
      {data.changes.length > FIRST_LINES && <button className="link-button cs-more" onClick={() => setAll(value => !value)}>{all ? t("Show fewer") : t("Show all {count} changes", { count: data.changes.length })}</button>}
      {data.unchanged.length > 0 && <details className="cs-unchanged">
        <summary>{unchangedText(data)}</summary>
        <ol className="cs-ledger">{data.unchanged.map(line => <Line key={line.id} line={line} onJump={onJump} />)}</ol>
      </details>}
    </>}
  </article>;
}

function unchangedText(data: PlaceSummary): string {
  const parts: string[] = [];
  if (data.now > 0) parts.push(data.now === 1 ? t("1 already in place, left as it is") : t("{count} already in place, left as they are", { count: data.now }));
  if (data.counts.skipped > 0) parts.push(t("{count} off in Lab options", { count: data.counts.skipped }));
  return parts.join(t(", "));
}

function Line({ line, onJump }: { line: ChangeLine; onJump: (stepId: string) => void }) {
  return <li className={`cs-line ${line.effect}`}>
    <span className="cs-mark" title={t(LABEL[line.effect])} aria-label={t(LABEL[line.effect])}>{MARK[line.effect]}</span>
    <StepIcon stepId={line.id} size={18} />
    <div className="cs-line-text">
      <button className="cs-line-title" onClick={() => onJump(line.id)} title={t("Show this step below")}>{line.title}</button>
      {line.tenantWide && line.effect === "you" && <span className="cs-badge">{t("Tenant setting")}</span>}
      {line.usd > 0 && <span className="cost-tag">{t("US${amount} a month", { amount: line.usd })}</span>}
      {line.detail && <small>{line.detail}</small>}
    </div>
  </li>;
}
