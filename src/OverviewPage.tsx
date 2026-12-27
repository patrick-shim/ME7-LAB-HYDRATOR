import { useState } from "react";
import { PerceptionCostPanel } from "./components/PerceptionCost";
import { StateChip } from "./components/Practice";
import { Heading, NeedSignIn, BrandChip, ReadProblem } from "./components/PageParts";
import { BrandIcon, type BrandName } from "./brand/icons";
import { mark, t, tx } from "./i18n";
import { hasEarlierNames, named } from "./naming";
import { useLabStatus, useLabVm, useScenario } from "./lab-reads";
import { DEFENDER_URL, ENTRA_URL, FOUNDRY_URL, INTUNE_URL, groupUrl } from "./lab-links";
import { monthlyEstimate } from "./lab-options";
import { blockedReason } from "./lab-view";
import { PRACTICES, type Practice } from "./menu";
import { powerFigure } from "./practice/DesktopPage";
import { practiceState, type PracticeState } from "./practice/states";
import { recall, remember } from "./remembered";
import { Icon, openLink, type IconName } from "./ui";
import { KeyText } from "./components/KeyText";
import type { LabProfile, LabStatus, Operation } from "./types";
import type { Page } from "./lab-view";

/** The portals, in English: translated with t() where they are shown. */
const PORTALS: { name: string; brand: BrandName | null; icon: IconName; url: (lab: LabProfile) => string; text: string }[] = [
  { name: mark("Entra admin center"), brand: "entra-id", icon: "people", url: () => ENTRA_URL, text: mark("Lab users, group, roles and access passes") },
  { name: mark("Intune admin center"), brand: "intune", icon: "device", url: () => INTUNE_URL, text: mark("The enrolled VM, scripts and policies") },
  { name: mark("Defender portal"), brand: "security", icon: "defender", url: () => DEFENDER_URL, text: mark("Incidents, hunting, Perception and iSOC") },
  { name: mark("Purview portal"), brand: "azure-information-protection", icon: "data", url: () => "https://purview.microsoft.com/", text: mark("DSPM for AI and captured interactions") },
  { name: mark("Global Secure Access"), brand: "entra-global-secure-access", icon: "globe", url: () => "https://entra.microsoft.com/#view/Microsoft_Azure_Network_Access/ForwardingProfile.ReactView", text: mark("Traffic forwarding profiles") },
  { name: mark("Foundry"), brand: "foundry", icon: "agents", url: () => FOUNDRY_URL, text: mark("The lab project, model and agent") },
  { name: mark("Lab resource group"), brand: "resource-groups", icon: "layers", url: lab => groupUrl(lab, named(lab.labId, `rg-me7lab-${lab.labId}`)), text: mark("VM, workspace, Foundry and budget") },
];

/** What the last run left for you: steps that wait for you, are blocked or failed. */
export function openSteps(status: LabStatus): number {
  return status.steps.filter(step => step.state === "waiting_for_user" || step.state === "failed" || blockedReason(step) !== null).length;
}

/** The lab at a glance: how far it is, what it costs, which practices are ready, and the portals. */
export function OverviewPage({ lab, signedIn, stepCount, operation, onGo, onError }: {
  lab: LabProfile; signedIn: boolean;
  /** How many steps Hydrate has; 0 until the app has read its list. */
  stepCount: number;
  operation: Operation | null; onGo: (page: Page) => void; onError: (value: unknown) => void;
}) {
  const { status, problem, read } = useLabStatus(lab, operation);
  const { view, problem: viewProblem, read: readView } = useScenario(lab, operation);
  const { vm, problem: vmProblem, read: readVm } = useLabVm(lab, signedIn);
  const failed = problem ?? viewProblem ?? (signedIn ? vmProblem : null);
  return <>
    <Heading kicker={t("Lab {lab}", { lab: lab.labId })} title={t("Overview")} text={t("How the lab is doing now. Pick a card to go and try that part of it.")} />
    {!signedIn && <NeedSignIn onGo={() => onGo("connect")} />}
    {failed && <ReadProblem text={tx(failed)} onAgain={() => { void read(); void readView(); void readVm(); }} />}

    {status && <Glance lab={lab} status={status} vmPower={vm?.power} stepCount={stepCount} running={!!operation} onGo={onGo} />}
    {status && !operation && <RebuildAdvice key={lab.labId} lab={lab} status={status} onGo={onGo} />}
    <PracticeCards state={practice => practiceState(practice, lab, status, view, vm)} onGo={onGo} />

    <h2 className="section-title">{t("Microsoft portals")}</h2>
    <section className="portal-grid" aria-label={t("Microsoft portals")}>
      {PORTALS.map(portal => <button key={portal.name} className="portal-tile" onClick={() => openLink(portal.url(lab)).catch(onError)}>
        <BrandChip brand={portal.brand} icon={portal.icon} />
        <span><strong>{t(portal.name)}</strong><small>{t(portal.text)}</small></span>
        <Icon name="external" size={14} />
      </button>)}
    </section>
    <PerceptionCostPanel lab={lab} signedIn={signedIn} onError={onError} />
  </>;
}

/** The lab in six figures, and the one thing to do next when there is one. */
export function Glance({ lab, status, vmPower, stepCount, running, onGo }: { lab: LabProfile; status: LabStatus; vmPower?: string; stepCount: number; running: boolean; onGo: (page: Page) => void }) {
  const done = status.steps.filter(step => step.state === "done").length;
  const yours = openSteps(status);
  const vmText = lab.options?.includeVm === false && (!vmPower || vmPower === "missing") ? t("Off in Lab options")
    : !vmPower ? "–" : vmPower === "missing" ? t("Not built yet") : powerFigure(vmPower);
  const unbuilt = !running && done === 0;
  const next = running ? null : unbuilt
    ? t("The lab is not built yet. Hydrate shows what it will make and what it costs before it starts.")
    : yours > 0 ? t("Steps of the last run that wait for you or did not finish: {count}. Hydrate says what each one needs.", { count: yours }) : null;
  return <>
    {next && <div className="notice turn" role="status"><Icon name="hand" size={17} /><KeyText as="div">{next} <button className="button small" onClick={() => onGo("hydrate")}>{t("Open Hydrate")}</button></KeyText></div>}
    <div className="summary-strip">
      <div className="summary-stat"><Icon name="rocket" size={18} /><span><strong>{stepCount > 0 ? t("{done} of {total}", { done, total: Math.max(done, stepCount) }) : done}</strong>{t("Steps done")}</span></div>
      <div className="summary-stat"><Icon name={yours > 0 || unbuilt ? "hand" : "check"} size={18} /><span><strong>{unbuilt ? t("Build the lab") : yours === 1 ? t("1 step") : yours > 0 ? t("{count} steps", { count: yours }) : t("Nothing")}</strong>{t("Waits for you")}</span></div>
      <div className="summary-stat"><BrandIcon name="cost-management" size={18} /><span><strong>{lab.options ? t("About US${amount} a month", { amount: monthlyEstimate(lab.options) }) : "–"}</strong>{t("Azure cost with the lab options you chose")}</span></div>
      <div className="summary-stat"><BrandIcon name="virtual-machine" size={18} /><span><strong>{vmText}</strong>{t("Lab VM {name}", { name: status.vmName })}</span></div>
      <div className="summary-stat"><BrandIcon name="resource-groups" size={18} /><span><strong>{status.resourceGroup}</strong>{t("Resource group")}</span></div>
      <div className="summary-stat" title={t("Everything the lab creates is tagged and recorded, so Dehydrate can take it all back.")}><Icon name="history" size={18} /><span><strong>{status.openChanges}</strong>{t("Changes Dehydrate can undo")}</span></div>
    </div>
  </>;
}

/** A lab built before 1.0.62 goes on as it is; building it again is only advice, said until you hide it. */
export function RebuildAdvice({ lab, status, onGo }: { lab: LabProfile; status: LabStatus; onGo: (page: Page) => void }) {
  const seen = `rebuildSeen.${lab.labId}` as const;
  const [hidden, setHidden] = useState(() => recall(seen) !== null);
  if (hidden || !hasEarlierNames(lab.labId) || !status.steps.some(step => step.state === "done")) return null;
  return <div className="notice" role="status"><Icon name="info" size={17} /><KeyText as="div">
    {t("This lab was built with an earlier version. It keeps working, so you do not have to do anything. If you want the ME7 names and the newest setup, remove the lab with Dehydrate and then build it again with Hydrate. That takes a few hours, and Hydrate may ask you again for approvals and DNS records.")}
    <div className="form-actions">
      <button className="button small" onClick={() => onGo("dehydrate")}>{t("Open Dehydrate")}</button>
      <button className="button small" onClick={() => { remember(seen, "yes"); setHidden(true); }}>{t("Hide")}</button>
    </div>
  </KeyText></div>;
}

/** One card for each practice page, with whether it can be tried now. */
export function PracticeCards({ state, onGo }: { state: (practice: Practice) => PracticeState; onGo: (page: Page) => void }) {
  return <>
    <h2 className="section-title">{t("Try the lab")}</h2>
    <section className="portal-grid practice-grid" aria-label={t("Try the lab")}>
      {PRACTICES.map(item => <button key={item.id} className="portal-tile" onClick={() => onGo(item.id)}>
        <BrandChip brand={null} icon={item.icon} />
        <span><strong>{t(item.name)}</strong><small>{t(item.caption)}</small><StateChip state={state(item.id)} /></span>
        <Icon name="chevron" size={14} />
      </button>)}
    </section>
  </>;
}
