import { cleanupVerdict, leftoverByLabel, leftoverParts, stillDeletingNote, UNCHECKED } from "./cleanup";
import { useCallback, useEffect, useRef, useState } from "react";
import { scrollBehavior } from "./scroll";
import { invoke } from "@tauri-apps/api/core";
import { ActivityLog } from "./HydratePage";
import type { CommandResult } from "./lab-view";
import { MissingPermissions } from "./components/MissingPermissions";
import { Icon, desktop, engineError, openLink, readableDate } from "./ui";
import { KeyText } from "./components/KeyText";
import { DEHYDRATE_TAGLINE } from "./copy/taglines";
import { T, mark, sentences, t, tx } from "./i18n";
import { useConfirmFocus } from "./confirm-focus";
import { useEvent } from "./events";
import type { BillablePreview, CleanupKind, IdentityRemoval, TenantWideItem, Leftover, SweepResult, OtherLabs, LogLine, Operation, DehydrateReport, JournalEntry, LabProfile } from "./types";
import { Heading, More, NeedSignIn, BrandChip, ReadProblem } from "./components/PageParts";

/** Shared homes kept for the next lab: Remove or Keep, not Undo or Leave. */
const HOMES = new Set(["juice-home", "juice-waf-home"]);

/** How a cleanup report line reads: a billing verdict, something kept on purpose, or a note. */
export function DehydratePage({ lab, signedIn, operation, otherLabRunning, log, runOperation, report, reportKind, onRemoved, onError, onGo }: {
  lab: LabProfile; signedIn: boolean; operation: Operation | null; otherLabRunning: boolean; log: LogLine[]; report: DehydrateReport | null; reportKind: CleanupKind | null;
  runOperation: (labId: string, kind: Operation["kind"], call: () => Promise<unknown>) => Promise<CommandResult>;
  onRemoved: (kept: string) => void; onError: (value: unknown) => void; onGo: () => void;
}) {
  const [entries, setEntries] = useState<JournalEntry[] | null>(null);
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState<"dehydrate" | "remove" | "billable" | "identity" | null>(null);
  const [removalStep, setRemovalStep] = useState("");
  useEvent<string>("setup-progress", setRemovalStep);
  const [identity, setIdentity] = useState<IdentityRemoval | null>(null);
  const [confirmIdentity, setConfirmIdentity] = useState(false);
  const [billable, setBillable] = useState<BillablePreview | null>(null);
  const [removeLicenses, setRemoveLicenses] = useState(true);
  const [confirmBillable, setConfirmBillable] = useState(false);
  const [logFrom, setLogFrom] = useState<number | null>(null);
  const [tenantWide, setTenantWide] = useState<TenantWideItem[]>([]);
  const [sweep, setSweep] = useState<SweepResult | null>(null);
  // A removal's result, with the list it removed from: the result names each item by the engine's joined label.
  const [removed, setRemoved] = useState<(NonNullable<SweepResult["report"]> & { from: Leftover[] }) | null>(null);
  const [sweeping, setSweeping] = useState<"find" | "remove" | null>(null);
  const [confirmSweep, setConfirmSweep] = useState(false);
  // The Remove leftovers button is replaced by the question: after Cancel, focus goes back to the new one.
  const sweepButton = useRef<HTMLButtonElement | null>(null);
  const sweepQuestion = useConfirmFocus<HTMLSpanElement>(confirmSweep, sweepButton);
  const [confirmSetup, setConfirmSetup] = useState("");
  const [grantsChecked, setGrantsChecked] = useState(false);
  useEffect(() => setGrantsChecked(false), [report]);
  // Why the tenant setup cannot be removed yet (null: it can; undefined: not read yet).
  const [removalBlocker, setRemovalBlocker] = useState<string | null | undefined>(undefined);

  async function findLeftovers() {
    setSweeping("find"); setRemoved(null); setSweep(null);
    try { setSweep(await invoke<SweepResult>("sweep_lab", { labId: lab.labId, remove: false, confirmed: false })); } catch (value) { onError(value); }
    setSweeping(null);
  }
  async function removeLeftovers() {
    setSweeping("remove"); setConfirmSweep(false); setLogFrom(Date.now());
    const result = await runOperation(lab.labId, "sweep", () => invoke<SweepResult>("sweep_lab", { labId: lab.labId, remove: true, confirmed: true }));
    if (result.ok) {
      const answer = result.value as SweepResult;
      setRemoved(answer.report ? { ...answer.report, from: answer.leftovers ?? [] } : null);
    }
    try { setSweep(await invoke<SweepResult>("sweep_lab", { labId: lab.labId, remove: false, confirmed: false })); } catch (value) { onError(value); }
    setSweeping(null);
  }
  const [undo, setUndo] = useState<Record<string, boolean>>({});
  const [others, setOthers] = useState<OtherLabs | null>(null);
  const [lookingForOthers, setLookingForOthers] = useState(false);
  const [confirmOther, setConfirmOther] = useState<Record<string, string>>({});
  const [otherResult, setOtherResult] = useState<{ labId: string; report: DehydrateReport } | null>(null);
  async function findOtherLabs() {
    setLookingForOthers(true); setOthers(null);
    try { setOthers(await invoke<OtherLabs>("find_other_labs", { labId: lab.labId })); } catch (value) { onError(value); }
    setLookingForOthers(false);
  }
  async function removeOtherLab(otherLabId: string) {
    setLogFrom(Date.now()); setOtherResult(null);
    const result = await runOperation(lab.labId, "sweep", () => invoke<DehydrateReport>("remove_other_lab", { labId: lab.labId, otherLabId, confirmed: true }));
    if (result.ok) setOtherResult({ labId: otherLabId, report: result.value as DehydrateReport });
    setConfirmOther(previous => ({ ...previous, [otherLabId]: "" }));
    await findOtherLabs();
  }

  // What Save cost and Remove Active Directory would remove is read from
  // the lab's record. The newest read wins: an earlier one that answers
  // late does not put an older list back.
  const recordRead = useRef(0);
  const [loading, setLoading] = useState(false);
  const [loadProblem, setLoadProblem] = useState<string | null>(null);
  const load = useCallback(() => {
    setLoading(true); setLoadProblem(null);
    const fromRecord = () => {
      const mine = ++recordRead.current;
      const latest = <V,>(set: (value: V) => void) => (value: V) => { if (mine === recordRead.current) set(value); };
      return Promise.all([
        invoke<BillablePreview>("billable_preview", { labId: lab.labId }).then(latest(setBillable)),
        invoke<IdentityRemoval | null>("identity_removal", { labId: lab.labId }).then(latest(setIdentity)),
      ]);
    };
    return Promise.all([
      // Shown at once from what this computer has on record.
      fromRecord(),
      // The tenant-wide list first records what this lab made on another
      // computer (its grants, its Active Directory and scenario groups,
      // Front Door), so everything that reads the record is read after it.
      invoke<TenantWideItem[]>("tenant_wide_preview", { labId: lab.labId }).then(items => {
        setTenantWide(items);
        setUndo(previous => Object.fromEntries(items.map(item => [item.stepId, previous[item.stepId] ?? item.defaultUndo])));
      }, onError).then(() => Promise.all([
        // What is recorded and whether the tenant setup can be removed are
        // read from the same record and shown together. Read earlier, an
        // empty record answers that only kept changes are left, and the page
        // said so of a lab whose objects were recorded a moment later.
        Promise.all([invoke<JournalEntry[]>("dehydrate_preview", { labId: lab.labId }), invoke<string | null>("setup_removal_blocker", { labId: lab.labId })])
          .then(([found, blocker]) => { setEntries(found); setRemovalBlocker(blocker); }),
        fromRecord(),
      ])),
    ]).catch(value => setLoadProblem(engineError(value))).finally(() => setLoading(false));
  }, [lab.labId, onError]);
  useEffect(() => { load(); }, [load]);
  // When an operation ends (a run started elsewhere, or by the command line),
  // show the lab's record as it is now: what Dehydrate would remove, the
  // tenant-wide changes to choose about, and what still bills.
  const operationKind = operation?.kind ?? null;
  const previousOperation = useRef<string | null>(operationKind);
  useEffect(() => {
    // This page's own actions reload when they end.
    if (previousOperation.current && !operationKind && !busy) load();
    previousOperation.current = operationKind;
  }, [operationKind, busy, load]);

  // What an earlier look found is out of date once a cleanup starts.
  function startCleanup(kind: "dehydrate" | "billable" | "identity") {
    setBusy(kind); setLogFrom(Date.now());
    setSweep(null); setRemoved(null); setOthers(null); setOtherResult(null);
  }

  async function dehydrate() {
    startCleanup("dehydrate");
    // With what the page listed, so a change recorded since is asked about, not kept unasked.
    await runOperation(lab.labId, "dehydrate", () => invoke<DehydrateReport>("dehydrate_lab", { labId: lab.labId, undo: tenantWide.filter(item => undo[item.stepId]).map(item => item.stepId), shown: tenantWide.map(item => item.stepId) }));
    setBusy(null); setConfirm("");
    await load();
  }

  async function removeBillable() {
    startCleanup("billable");
    await runOperation(lab.labId, "remove-billable", () => invoke<DehydrateReport>("remove_billable", { labId: lab.labId, removeLicenses }));
    setBusy(null); setConfirmBillable(false);
    await load();
  }

  async function removeIdentity() {
    startCleanup("identity");
    await runOperation(lab.labId, "identity-remove", () => invoke<DehydrateReport>("remove_identity", { labId: lab.labId }));
    setBusy(null); setConfirmIdentity(false);
    await load();
  }

  async function removeSetup() {
    setBusy("remove"); setLogFrom(Date.now()); setRemovalStep("");
    // A registration left in place (another admin's, or co-owned) is named once the lab is gone.
    try { onRemoved(await invoke<string>("remove_tenant_setup", { labId: lab.labId })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  const locked = !signedIn || !!busy || !!operation;
  const lockReason = !signedIn ? t("Sign in first.") : operation ? t("{operation} is running.", { operation: tx(operation.label) }) : undefined;
  const verdict = report ? cleanupVerdict(report, reportKind) : null;
  const stillBilling = !!report && report.residuals.some(item => item.kind === "bad");
  const unchecked = !!report && report.residuals.some(item => item.kind === "unknown");
  // Removing the setup takes away the access a retry needs.
  const notClean = !!report && report.residuals.some(item => item.kind === "failed" || item.kind === "pending");
  const otherVerdict = otherResult ? cleanupVerdict(otherResult.report, null) : null;
  // Only tenant-wide changes you chose to keep are left on the record.
  const keptOnly = !!entries && entries.length > 0 && removalBlocker === null;
  const perceptionOnly = !!removalBlocker && removalBlocker.startsWith("Perception");
  const kinds = { created: mark("Delete"), pending: mark("Delete"), patched: mark("Restore setting"), role_assigned: mark("Remove role"), manual: mark("You undo in portal"), unknown: mark("Needs a newer version") } as const;
  // The three ways out stand further down the page: their names take you there.
  const jump = (id: string, name: string) => <button type="button" className="link-button" onClick={() => document.getElementById(id)?.scrollIntoView({ behavior: scrollBehavior(), block: "center" })}>{name}</button>;
  const lines = logFrom === null ? [] : log.filter(line => line.at >= logFrom);
  return <>
    <Heading kicker={t("Dehydrate lab {lab}", { lab: lab.labId })} title={t(DEHYDRATE_TAGLINE)} text={t("Every change the lab recorded is undone, newest first. Settings you changed by hand since are left alone and listed, so nothing of yours is overwritten.")} />
    <KeyText className="panel-copy chooser"><T text="Pausing the lab to stop the monthly charges: {save}. Done with the lab: {dehydrate}. Something left from an interrupted run: {leftovers}." dehydrate={jump("dehydrate-lab", t("Dehydrate lab"))} save={jump("save-cost", t("Save cost"))} leftovers={jump("leftovers", t("Leftovers"))} />
      {identity && <> <T text="Removing only its domain servers: {identity}." identity={jump("remove-identity", t("Remove Active Directory"))} /></>}</KeyText>
    {!signedIn && <NeedSignIn onGo={onGo} />}
    <MissingPermissions page="dehydrate" labId={lab.labId} signedIn={signedIn} onConnect={onGo} />
    {otherLabRunning && operation && <div className="notice turn"><Icon name="warning" size={17} /><div><T text="Another lab is busy: {operation}. Cleanup here waits until it ends." operation={<strong>{tx(operation.label)}</strong>} /></div></div>}

    {verdict && <section className={`verdict ${verdict.tone}`} role="status">
      <Icon name={verdict.tone === "bad" ? "warning" : verdict.tone === "unknown" ? "help" : "check"} size={22} />
      <div><strong>{verdict.headline}</strong>
        <span>{verdict.detail}</span></div>
    </section>}
    {report && report.residuals.length > 0 && <ul className="residuals">{report.residuals.map((residual, index) => <li key={index} className={`residual ${residual.kind}`}>
      <strong>{tx(residual.label)}</strong> <span>{tx(residual.reason)}</span>
      {residual.portalUrl && <button className="button small ghost" onClick={() => openLink(residual.portalUrl!).catch(onError)}>{t("Open portal")} <Icon name="external" size={12} /></button>}
      {/* Only the grants row: a place that was not searched needs another Dehydrate, not your word. */}
      {residual.label.startsWith(`${UNCHECKED}grants`) && (grantsChecked
        ? <KeyText as="span" className="field-hint">{t("Noted: the next Dehydrate no longer asks about these.")}</KeyText>
        : <button className="button small" disabled={!!busy || !!operation} onClick={() => invoke("grants_checked", { labId: lab.labId }).then(() => setGrantsChecked(true), onError)}><Icon name="check" size={12} />{t("I've checked these")}</button>)}
    </li>)}</ul>}

    {lines.length > 0 && <ActivityLog lines={lines} live={!!busy || !!sweeping} title={t("Cleanup log")} />}

    {billable && (billable.items.length > 0 || billable.licensedPersonas > 0) && <section className="panel form-panel">
      <div id="save-cost" className="panel-title"><BrandChip brand="cost-management" icon="billing" /><h2>{t("Save cost: remove billable resources only")}</h2></div>
      <KeyText className="panel-copy">{t("Deletes what costs money every month and keeps the rest, so the next Hydrate only builds those parts again. If Perception bills to the lab resource group, set its billing up again after that.")}</KeyText>
      <More>{t("Deletes what costs money every month and keeps the tenant set up: users, the lab group, roles, policies, the Defender and Intune connections and unified RBAC stay. If you billed Perception pay-as-you-go to the lab resource group, as the guide suggests, that billing ends with the group, and Perception cannot run agents until you set billing up again after the next Hydrate. Hydrate again later to rebuild the deleted parts.")}</More>
      <div className="mini-head"><T text="Will be deleted, saving about {amount}" amount={<strong>{t("US${amount} a month", { amount: billable.monthlyUsd })}</strong>} /></div>
      <ul className="change-list">{billable.items.map((item, index) => <li key={index}>{tx(item.label)}{item.monthlyUsd > 0 && <span className="cost-tag">{t("about US${amount} a month", { amount: item.monthlyUsd })}</span>}</li>)}</ul>
      {billable.licensedPersonas > 0 && <label className="check-field"><input type="checkbox" checked={removeLicenses} onChange={event => setRemoveLicenses(event.target.checked)} />{t("Also take the licenses back from the lab users ({count}); the users stay", { count: billable.licensedPersonas })}</label>}
      <label className="check-field"><input type="checkbox" checked={confirmBillable} onChange={event => setConfirmBillable(event.target.checked)} />{t("I understand the VM, its disks and the Log Analytics data are deleted")}</label>
      <div className="form-actions"><button className="button primary" onClick={removeBillable} disabled={locked || !confirmBillable} title={lockReason}><Icon name={busy === "billable" ? "refresh" : "broom"} size={15} spin={busy === "billable"} />{busy === "billable" ? t("Removing…") : t("Save cost")}</button></div>
    </section>}

    {identity && <section className="panel form-panel">
      <div id="remove-identity" className="panel-title"><Icon name="people" size={19} /><h2>{t("Remove Active Directory")}</h2></div>
      <KeyText className="panel-copy">{t("Deletes only the lab's Active Directory and its two servers. The rest of the lab stays as it is.")}</KeyText>
      <More>{t("Deletes only the lab's Active Directory: the domain controller and member server of domain {domain}, with their disks and network, and Defender for Identity's record of the sensor. The rest of the lab stays as it is. Active Directory and Defender for Identity is turned off in Lab options; turn it on again and choose Continue hydrating to build a new domain.", { domain: identity.domain })}</More>
      <div className="mini-head"><T text="Will be deleted, saving about {amount}" amount={<strong>{t("US${amount} a month", { amount: identity.monthlyUsd })}</strong>} /></div>
      <ul className="change-list">
        <li>{t("Resource group {group}, with domain controller {dc} and member server {member}", { group: identity.resourceGroup, dc: identity.domainController, member: identity.memberServer })}</li>
        <li>{t("Defender for Identity's record of the sensor on {dc}", { dc: identity.domainController })}</li>
      </ul>
      <label className="check-field"><input type="checkbox" checked={confirmIdentity} onChange={event => setConfirmIdentity(event.target.checked)} />{t("I understand the domain, its servers and their disks are deleted")}</label>
      <div className="form-actions"><button className="button primary" onClick={removeIdentity} disabled={locked || !confirmIdentity} title={lockReason}><Icon name={busy === "identity" ? "refresh" : "trash"} size={15} spin={busy === "identity"} />{busy === "identity" ? t("Removing…") : t("Remove Active Directory")}</button></div>
    </section>}

    {!entries && loading && <section className="panel form-panel"><div className="empty-state working-now"><Icon name="refresh" size={30} spin /><span>{t("Reading what this lab changed, also on another computer…")}</span><small>{t("Usually a few seconds. If Microsoft does not answer within about a minute, the page goes on with what this computer has on record.")}</small></div></section>}
    {loadProblem && <ReadProblem text={t("What this lab changed could not be read: {error}", { error: tx(loadProblem) })} reading={loading} onAgain={() => void load()} />}
    {entries && (entries.length > 0 || signedIn) && <section className="panel form-panel danger">
      <div id="dehydrate-lab" className="panel-title"><Icon name="undo" size={19} /><h2>{keptOnly ? t("Tenant-wide changes you kept") : entries.length > 0 ? t("Dehydrate this lab") : t("Dehydrate again")}</h2></div>
      {keptOnly
        ? <KeyText className="panel-copy">{t("The lab's own objects are gone. What is left are tenant-wide changes you chose to keep, and they stay as they are. To turn any of them back, choose Undo for it below and Dehydrate lab again. Otherwise you can remove the tenant setup further down.")}</KeyText>
        : entries.length > 0
        ? <><KeyText className="panel-copy">{t("Removes everything the lab made, and puts back the tenant settings it changed.")}</KeyText><More>{t("Deletes the lab users, group, resource group (VM, network, Log Analytics, Foundry) and role assignments, and restores the tenant settings the lab changed. Licenses the lab borrowed from sample users go back to them. Deleted users and groups are purged so names can be reused. Objects of this lab made on another computer are found by their marker and removed too.")}</More></>
        : <KeyText className="panel-copy">{t("This computer has nothing of this lab left on its record: the lab was built on another computer, or what was recorded here is already undone. Dehydrate still finds what carries this lab's marker in the tenant and in Azure (users, group, resource group, policies, scripts), removes it, and checks that nothing billable is left. Other tenant settings changed on another computer are undone from that computer's Dehydrate.")}</KeyText>}
      {entries.length > 0 && <details className="undo-list"><summary>{t("See all {count} recorded changes", { count: entries.length })}</summary>
        {entries.map(entry => <div key={entry.id} className="history-row"><span className={`badge kind-${entry.change.kind}`}>{t(kinds[entry.change.kind])}</span>
          <div className="history-main"><strong>{tx(entry.change.label)}</strong>{entry.change.kind === "manual" && <KeyText as="span" className="history-hint">{tx(entry.change.undo_hint)}</KeyText>}</div>
          <span className="timestamp">{readableDate(entry.createdAt)}</span></div>)}
      </details>}
      {tenantWide.length > 0 && <div className="tenant-wide">
        <div className="mini-head">{t("These changes reach beyond the lab, or are kept for next time. Choose for each.")}</div>
        {tenantWide.map(item => <fieldset key={item.stepId} className="tenant-wide-row">
          <legend><strong>{tx(item.title)}</strong>{item.billing && <span className="badge state-failed">{t("Costs money")}</span>}</legend>
          <p>{tx(item.affects)}</p>
          {item.changes.length > 0 && <details className="undo-list"><summary>{HOMES.has(item.stepId) ? t("What Remove removes ({count})", { count: item.changes.length }) : t("What Undo removes ({count})", { count: item.changes.length })}</summary><ul className="change-list">{item.changes.map((change, index) => <li key={index}>{tx(change)}</li>)}</ul></details>}
          <div className="segmented">
            <label className={undo[item.stepId] ? "on" : ""}><input type="radio" name={`undo-${item.stepId}`} checked={undo[item.stepId] === true} onChange={() => setUndo(previous => ({ ...previous, [item.stepId]: true }))} />{HOMES.has(item.stepId) ? t("Remove") : t("Undo")}</label>
            <label className={undo[item.stepId] === false ? "on" : ""}><input type="radio" name={`undo-${item.stepId}`} checked={undo[item.stepId] === false} onChange={() => setUndo(previous => ({ ...previous, [item.stepId]: false }))} />{item.stepId === "perception" ? t("Remind me to turn it off") : HOMES.has(item.stepId) ? t("Keep for next time") : t("Leave as is")}</label>
          </div>
        </fieldset>)}
      </div>}
      <label className="field"><span><T text="Type the lab ID {id} to confirm" id={<code>{lab.labId}</code>} /></span><input value={confirm} onChange={event => setConfirm(event.target.value)} spellCheck={false} autoComplete="off" /></label>
      <div className="form-actions"><button className="button primary danger" onClick={dehydrate} disabled={locked || confirm.trim() !== lab.labId} title={lockReason}><Icon name={busy === "dehydrate" ? "refresh" : "undo"} size={15} spin={busy === "dehydrate"} />{busy === "dehydrate" ? t("Dehydrating…") : t("Dehydrate lab")}</button></div>
    </section>}

    <section className="panel form-panel">
      <div id="leftovers" className="panel-title"><Icon name="search" size={19} /><h2>{t("Leftovers")}</h2></div>
      <KeyText className="panel-copy">{t("Finds things of this lab that an interrupted run left behind. Nothing is deleted until you confirm.")}</KeyText>
      <More>{t("Finds what carries this lab's name or tag but is not in its record, for example from a run that was interrupted: resource groups, Foundry accounts in the recycle bin, the lab group and users, Intune scripts, policies and devices. Nothing is deleted until you confirm.")}</More>
      {sweep && sweep.leftovers.length === 0 && sweep.unchecked.length === 0 && <div className="verdict ok slim"><Icon name="check" size={18} /><div><strong>{t("Nothing left over.")}</strong></div></div>}
      {sweep && sweep.leftovers.length > 0 && <ul className="change-list">{sweep.leftovers.map((item: Leftover, index) => <li key={index}><LeftoverName parts={leftoverParts(item)} />{item.billable && <span className="cost-tag">{t("costs money")}</span>}{!item.deleteUrl && !item.held && <KeyText as="span" className="field-hint">{item.kind.includes("being deleted") ? t("Azure is deleting it: nothing to do") : t("remove it in the portal")}</KeyText>}</li>)}</ul>}
      {sweep && sweep.unchecked.length > 0 && <div className="notice"><Icon name="help" size={17} /><div><strong>{t("Not checked, so this list may be incomplete:")}</strong><ul>{sweep.unchecked.map((item, index) => <li key={index}>{tx(item)}</li>)}</ul></div></div>}
      {removed && removed.left.length > 0 && <div className="notice error"><Icon name="warning" size={17} /><div><strong>{t("{removed} removed, {left} could not be removed:", { removed: removed.removed.length, left: removed.left.length })}</strong><ul>{removed.left.map(([name, reason], index) => <li key={index}><LeftoverName parts={leftoverByLabel(name, removed.from)} label={name} />: {tx(reason)}</li>)}</ul></div></div>}
      {removed && (removed.deleting?.length ?? 0) > 0 && <div className="notice"><Icon name="hourglass" size={17} /><div><strong>{stillDeletingNote(removed.left.length)}</strong><ul>{removed.deleting!.map(([name], index) => <li key={index}><LeftoverName parts={leftoverByLabel(name, removed.from)} label={name} /></li>)}</ul></div></div>}
      {removed && removed.left.length === 0 && removed.removed.length > 0 && <div className="notice success"><Icon name="check" size={17} /><KeyText as="div">{t("Leftovers removed: {count}.", { count: removed.removed.length })}</KeyText></div>}
      <div className="form-actions">
        <button className="button" onClick={findLeftovers} disabled={!signedIn || !!sweeping || !!busy || !!operation} title={lockReason}><Icon name={sweeping === "find" ? "refresh" : "search"} size={15} spin={sweeping === "find"} />{sweeping === "find" ? t("Looking…") : sweep ? t("Look again") : t("Find leftovers")}</button>
        {sweep && sweep.leftovers.some(item => item.deleteUrl) && (confirmSweep
          ? <span ref={sweepQuestion} tabIndex={-1} className="inline-confirm" role="alertdialog" aria-label={t("Remove leftovers")}><KeyText as="span" className="field-hint">{t("Delete what is listed above ({count})? This cannot be undone.", { count: sweep.leftovers.filter(item => item.deleteUrl).length })}</KeyText>
            <button className="button primary danger" onClick={removeLeftovers} disabled={!signedIn || !!sweeping || !!busy || !!operation}><Icon name="trash" size={15} />{t("Delete them")}</button>
            <button className="button ghost" onClick={() => setConfirmSweep(false)}>{t("Cancel")}</button></span>
          : <button ref={sweepButton} className="button danger" onClick={() => setConfirmSweep(true)} disabled={!signedIn || !!sweeping || !!busy || !!operation}><Icon name={sweeping === "remove" ? "refresh" : "trash"} size={15} spin={sweeping === "remove"} />{t("Remove leftovers")}</button>)}
      </div>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><Icon name="search" size={19} /><h2>{t("Other labs in this tenant")}</h2></div>
      <KeyText className="panel-copy">{t("Finds labs made earlier or on another computer, so you can remove the ones nobody needs.")}</KeyText>
      <More>{t("Labs this app made earlier, or that another computer started, found by their lab group, their personas and their tagged Azure resource groups. Removing one deletes what carries its marker, the way Leftovers does for this lab. Tenant settings that lab changed are not undone here, apart from those that cost money (Defender plans on the subscription, Front Door for Juice Shop): those are undone, as Dehydrate does. A lab saved on this computer is removed with its own Dehydrate instead.")}</More>
      {others && others.labs.length === 0 && others.unchecked.length === 0 && <div className="verdict ok slim"><Icon name="check" size={18} /><div><strong>{t("No other labs: this is the only one in the tenant.")}</strong></div></div>}
      {others && others.labs.map(other => <KeyText as="div" key={other.labId} className="panel-copy other-lab">
        <div className="mini-head"><T text="Lab {lab}" lab={<strong>{other.labId}</strong>} /></div>
        <ul className="change-list">{other.seen.map((seen, index) => <li key={index}>{tx(seen)}</li>)}</ul>
        {other.running
          ? <div className="notice turn"><Icon name="warning" size={17} /><KeyText as="div">{sentences(t("In use, so it cannot be removed now."), tx(other.running))}</KeyText></div>
          : <>
            <label className="field"><span><T text="Type {id} to remove this lab's objects" id={<code>{other.labId}</code>} /></span><input value={confirmOther[other.labId] ?? ""} onChange={event => setConfirmOther(previous => ({ ...previous, [other.labId]: event.target.value }))} spellCheck={false} autoComplete="off" /></label>
            <div className="form-actions"><button className="button danger" onClick={() => removeOtherLab(other.labId)} disabled={locked || (confirmOther[other.labId] ?? "").trim() !== other.labId} title={lockReason}><Icon name="trash" size={15} />{t("Remove lab {lab}'s objects", { lab: other.labId })}</button></div>
          </>}
      </KeyText>)}
      {otherResult && otherVerdict && <section className={`verdict ${otherVerdict.tone} slim`} role="status">
        <Icon name={otherVerdict.tone === "bad" ? "warning" : otherVerdict.tone === "unknown" ? "help" : "check"} size={18} />
        <div><strong>{t("Lab {lab}: {verdict}", { lab: otherResult.labId, verdict: otherVerdict.tone === "ok" ? t("Clean: its objects are removed.") : otherVerdict.headline })}</strong><span>{t("Items removed: {count}.", { count: otherResult.report.removed.length })}</span></div>
      </section>}
      {otherResult && otherResult.report.residuals.length > 0 && <ul className="residuals">{otherResult.report.residuals.map((residual, index) => <li key={index} className={`residual ${residual.kind}`}>
        <strong>{tx(residual.label)}</strong> <span>{tx(residual.reason)}</span>
      </li>)}</ul>}
      {others && others.unchecked.length > 0 && <div className="notice"><Icon name="help" size={17} /><div><strong>{t("Not checked, so this list may be incomplete:")}</strong><ul>{others.unchecked.map((item, index) => <li key={index}>{tx(item)}</li>)}</ul></div></div>}
      <div className="form-actions"><button className="button" onClick={findOtherLabs} disabled={locked || lookingForOthers} title={lockReason}><Icon name={lookingForOthers ? "refresh" : "search"} size={15} spin={lookingForOthers} />{lookingForOthers ? t("Looking…") : others ? t("Look again") : t("Look for other labs")}</button></div>
    </section>

    {entries && (entries.length === 0 || keptOnly || perceptionOnly) && <section className="panel form-panel">
      <div className="panel-title"><Icon name="trash" size={19} /><h2>{t("Remove the tenant setup")}</h2></div>
      <KeyText className="panel-copy">{sentences(keptOnly
        ? t("Nothing of this lab is left apart from the tenant-wide changes you kept. Those stay in the tenant, and stay on this computer's record: they come back to this list if you set the tenant up again for this lab.")
        : t("This computer has no recorded changes of this lab left."), t("The last step of a full teardown, once Dehydrate ends Clean: it removes this app's own sign-in from the tenant."))}</KeyText>
      <More>{t("Removes the small sign-in app (the app registration) this tool created in the tenant. It also signs you out of this lab on every computer, and any other lab using the same tenant setup stops working until you set it up again. Your browser opens a Microsoft sign-in: sign in as a Global Administrator of the lab tenant.")}</More>
      {perceptionOnly && <div className="notice turn"><Icon name="warning" size={17} /><KeyText as="div">{tx(removalBlocker)}</KeyText></div>}
      {(stillBilling || unchecked || notClean) && <div className="notice turn"><Icon name="warning" size={17} /><KeyText as="div">{t("Removing the setup also removes the app's access to check the bill and to Dehydrate again. Clear the items above first.")}</KeyText></div>}
      <label className="field"><span><T text="Type {word} to confirm" word={<code>remove</code>} /></span><input value={confirmSetup} onChange={event => setConfirmSetup(event.target.value)} spellCheck={false} autoComplete="off" /></label>
      <div className="form-actions"><button className="button danger" onClick={removeSetup} disabled={!desktop || !!busy || !!operation || perceptionOnly || stillBilling || unchecked || notClean || confirmSetup.trim().toLowerCase() !== "remove"}><Icon name={busy === "remove" ? "refresh" : "trash"} size={15} spin={busy === "remove"} />{t("Remove tenant setup and forget this lab")}</button>
        {busy === "remove" && <button className="button ghost" onClick={() => invoke("cancel_setup").catch(onError)}>{t("Cancel sign-in")}</button>}</div>
      {busy === "remove" && removalStep && <div className="notice" role="status"><Icon name="refresh" size={17} spin /><KeyText as="div">{tx(removalStep)}</KeyText></div>}
    </section>}
  </>;
}

/**
 * A leftover's kind in the window's language and its name as it is. A name
 * that says its kind itself (Front Door's label) is a text of the engine's.
 * Without parts (a label no listed item has), the label as the engine wrote it.
 */
export function LeftoverName({ parts, label = "" }: { parts: { kind: string | null; name: string } | null; label?: string }) {
  if (!parts) return <strong>{label}</strong>;
  return <>{parts.kind && <span className="kind-tag">{tx(parts.kind)}</span>}<strong>{parts.kind ? parts.name : tx(parts.name)}</strong></>;
}
