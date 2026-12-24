import { Fragment, useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { blockedReason, shownMessage } from "./lab-view";
import { Icon, desktop, engineError, openLink, useCopy, readableDate, type IconName } from "./ui";
import { PerceptionCostPanel, TryAgentPanel } from "./components/TryAgent";
import { useOneRead } from "./one-read";
import { BrandIcon, STEP_BRAND, type BrandName } from "./brand/icons";
import { T, mark, t, tx } from "./i18n";
import type { DesktopAccess, LabProfile, LabStatus, Operation, StepState } from "./types";
import { Heading, NeedSignIn, BrandChip, ReadProblem } from "./components/PageParts";

const stateLabels: Record<StepState, string> = {
  pending: mark("To do"), running: mark("Working"), done: mark("Done"), waiting_for_user: mark("Your turn"), failed: mark("Failed"), skipped: mark("Skipped"),
};

/** Copies a pass. The app clears it from the clipboard after a minute if it
 *  still holds it, even while this window is in the background, and asks
 *  clipboard history not to keep it. */
async function copySecret(value: string): Promise<boolean> {
  if (desktop) return invoke("copy_secret", { value }).then(() => true, () => false);
  return navigator.clipboard ? navigator.clipboard.writeText(value).then(() => true, () => false) : false;
}

/** The portals, in English: translated with t() where they are shown. */
const PORTALS: { name: string; brand: BrandName | null; icon: IconName; url: (lab: LabProfile) => string; text: string }[] = [
  { name: mark("Entra admin center"), brand: "entra-id", icon: "people", url: () => "https://entra.microsoft.com/", text: mark("Lab users, group, roles and access passes") },
  { name: mark("Intune admin center"), brand: "intune", icon: "device", url: () => "https://intune.microsoft.com/", text: mark("The enrolled VM, scripts and policies") },
  { name: mark("Defender portal"), brand: "security", icon: "defender", url: () => "https://security.microsoft.com/", text: mark("Incidents, hunting, Perception and iSOC") },
  { name: mark("Purview portal"), brand: "azure-information-protection", icon: "data", url: () => "https://purview.microsoft.com/", text: mark("DSPM for AI and captured interactions") },
  { name: mark("Global Secure Access"), brand: "entra-global-secure-access", icon: "globe", url: () => "https://entra.microsoft.com/#view/Microsoft_Azure_Network_Access/ForwardingProfile.ReactView", text: mark("Traffic forwarding profiles") },
  { name: mark("Foundry"), brand: "foundry", icon: "agents", url: () => "https://ai.azure.com/", text: mark("The lab project, model and agent") },
  { name: mark("Lab resource group"), brand: "resource-groups", icon: "layers", url: lab => lab.subscriptionId ? `https://portal.azure.com/#@${lab.tenantId || lab.tenant}/resource/subscriptions/${lab.subscriptionId}/resourceGroups/rg-e7lab-${lab.labId}/overview` : "https://portal.azure.com/", text: mark("VM, workspace, Foundry and budget") },
];

/** A VM's power state as Azure reports it, in words of the window's language. */
const POWER_WORDS: Record<string, string> = {
  running: mark("running"), starting: mark("starting"), stopped: mark("stopped"), stopping: mark("stopping"),
  deallocated: mark("deallocated"), deallocating: mark("deallocating"),
};
const powerWord = (power: string) => POWER_WORDS[power] ? t(POWER_WORDS[power]) : power;

export function OverviewPage({ lab, signedIn, operator, titles, operation, onConnect, onError }: { lab: LabProfile; signedIn: boolean; operator: string | null; titles: Record<string, string>; operation: Operation | null; onConnect: () => void; onError: (value: unknown) => void }) {
  const [desktopState, setDesktop] = useState<DesktopAccess | undefined>(undefined);
  const [desktopError, setDesktopError] = useState<string | null>(null);
  const [readingDesktop, setReadingDesktop] = useState(false);
  const refreshDesktop = useOneRead(useCallback(async () => {
    // Read even with the VM option off: a VM from an earlier run still costs money.
    if (!signedIn) return;
    setReadingDesktop(true);
    try { setDesktop(await invoke<DesktopAccess>("vm_access", { labId: lab.labId })); setDesktopError(null); }
    catch (value) { setDesktopError(engineError(value)); }
    finally { setReadingDesktop(false); }
  }, [signedIn, lab.labId]));
  useEffect(() => { void refreshDesktop(); const timer = setInterval(() => void refreshDesktop(true), 30_000); return () => clearInterval(timer); }, [signedIn, refreshDesktop]);
  const [status, setStatus] = useState<LabStatus | null>(null);
  const [statusProblem, setStatusProblem] = useState<string | null>(null);
  const [pass, setPass] = useState<{ alias: string; value: string } | null>(null);
  const { copied, refused, copy } = useCopy(copySecret);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  // Read again while a run of this lab goes on and once more when it ends:
  // the personas, the agent and the recorded changes on this page are what it makes.
  const running = !!operation && operation.labId === lab.labId;
  const readStatus = useCallback(() => {
    invoke<LabStatus>("lab_status", { labId: lab.labId }).then(value => { setStatus(value); setStatusProblem(null); }).catch(value => setStatusProblem(engineError(value)));
  }, [lab.labId]);
  useEffect(() => {
    readStatus();
    if (!running) return;
    const timer = setInterval(readStatus, 30_000);
    return () => clearInterval(timer);
  }, [running, readStatus]);
  // The VM's power is left alone while anything runs: the app would refuse it.
  const runReason = operation ? t("{operation} is running.", { operation: tx(operation.label) }) : undefined;

  async function issue(alias: string) {
    setBusy(alias); setPass(null);
    try { setPass({ alias, value: await invoke<string>("issue_access_pass", { labId: lab.labId, alias }) }); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  const [saved, setSaved] = useState<string | null>(null);
  async function saveDiagnostics() {
    setBusy("diagnostics"); setSaved(null);
    try { setSaved(await invoke<string>("save_diagnostics", { labId: lab.labId })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  async function power(action: "start" | "deallocate") {
    setBusy(action);
    try { setNote(await invoke<string>("vm_power", { labId: lab.labId, action })); } catch (value) { onError(value); } finally { setBusy(null); }
  }

  // Billing follows the VM's power state; the desktop's own status lags behind it.
  const missing = desktopState?.power === "missing";
  const deleting = desktopState?.power === "deleting";
  // Deallocated: no compute charges. Stopped (shut down from inside Windows):
  // still allocated, so compute still costs money and only Stop the VM ends it.
  const powerState = desktopState?.power ?? "";
  const deallocated = powerState === "deallocated";
  const deallocating = powerState === "deallocating";
  const halted = powerState === "stopped" || powerState === "stopping";
  const stopped = deallocated || deallocating;
  const available = !stopped && !halted && !missing && desktopState?.status === "Available";
  const vmOff = lab.options?.includeVm === false;
  const leftOver = vmOff && desktopState !== undefined && !missing && !deleting;
  // Every persona is in the lab group, which may sign in to the desktop.
  const users = status?.personas.filter(persona => persona.created) ?? [];
  return <>
    <Heading kicker={t("Lab {lab}", { lab: lab.labId })} title={t("Your lab at a glance.")} text={t("Sign in as a persona with a Temporary Access Pass, connect to the desktop, and jump straight into each Microsoft portal the lab configured.")} />
    {!signedIn && <NeedSignIn onGo={onConnect} />}

    <section className="portal-grid" aria-label={t("Microsoft portals")}>
      {PORTALS.map(portal => <button key={portal.name} className="portal-tile" onClick={() => openLink(portal.url(lab)).catch(onError)}>
        <BrandChip brand={portal.brand} icon={portal.icon} />
        <span><strong>{t(portal.name)}</strong><small>{t(portal.text)}</small></span>
        <Icon name="external" size={14} />
      </button>)}
    </section>

    {statusProblem && <ReadProblem text={tx(statusProblem)} onAgain={readStatus} />}
    {status && <>
      <div className="summary-strip">
        <div className="summary-stat"><BrandIcon name="resource-groups" size={18} /><span><strong>{status.resourceGroup}</strong>{t("Resource group")}</span></div>
        <div className="summary-stat"><BrandIcon name="virtual-machine" size={18} /><span><strong>{status.vmName}</strong>{t("Lab VM")}</span></div>
        <div className="summary-stat"><Icon name="history" size={18} /><span><strong>{status.openChanges}</strong>{t("Recorded changes")}</span></div>
      </div>

      {(!vmOff || leftOver || deleting) && <section className={`panel form-panel desktop-card ${available ? "ok" : stopped ? "stopped" : halted ? "halted" : "wait"}`}>
        <div className="panel-title"><BrandChip brand="azure-virtual-desktop" icon="device" /><h2>{t("Connect to the lab VM")}</h2></div>
        {leftOver && <p className="guide-note" role="note">{deallocated
          ? t("The VM option is off in Lab options, but the VM from an earlier run is still in the lab. Its disk costs money, and so does its compute until it is deallocated: it is deallocated now; remove it with Save cost or Dehydrate.")
          : t("The VM option is off in Lab options, but the VM from an earlier run is still in the lab. Its disk costs money, and so does its compute until it is deallocated: choose Stop the VM below, or remove it with Save cost or Dehydrate.")}</p>}
        <div className="desktop-status" role="status">
          <i className="status-dot" />
          {desktopError && desktopState === undefined ? t("The state of the lab VM is not known.")
            : desktopState === undefined ? (signedIn ? t("Checking the desktop…") : t("The state of the lab VM shows here once you are signed in."))
            : deleting ? <T text="{host} is being deleted (Save cost or Dehydrate); it disappears within about 15 minutes." host={<strong>{desktopState.host}</strong>} />
            : missing ? t("The lab VM is not built: Save cost or Dehydrate removed it, or Hydrate has not built it yet. Open Hydrate and choose Continue hydrating.")
            : available ? <T text="{host} is ready to connect." host={<strong>{desktopState.host}</strong>} />
            : deallocating ? <T text="{host} is being deallocated: compute charges stop in a minute or two." host={<strong>{desktopState.host}</strong>} />
            : deallocated ? (vmOff ? <T text="{host} is stopped (deallocated), so its compute costs nothing." host={<strong>{desktopState.host}</strong>} />
              : <T text="{host} is stopped (deallocated), so its compute costs nothing. To use it, choose Start the VM, then wait 2 to 3 minutes." host={<strong>{desktopState.host}</strong>} />)
            : halted ? (vmOff ? <T text="{host} was shut down from inside Windows but is still allocated, so its compute still costs money. Choose Stop the VM to stop the charges." host={<strong>{desktopState.host}</strong>} />
              : <T text="{host} was shut down from inside Windows but is still allocated, so its compute still costs money. Choose Stop the VM to stop the charges, or Start the VM to use it again." host={<strong>{desktopState.host}</strong>} />)
            : desktopState.status === "NotRegistered" ? <T text="{host} is {power} but not registered with Azure Virtual Desktop yet. It appears a few minutes after the VM is built." host={<strong>{desktopState.host}</strong>} power={powerWord(desktopState.power)} />
            : <T text="{host} is {power}; Azure Virtual Desktop reports it as {status}. That clears a few minutes after a start or an update; if it stays, stop and start the VM." host={<strong>{desktopState.host}</strong>} power={powerWord(desktopState.power)} status={desktopState.status} />}
        </div>
        {desktopError && <ReadProblem text={desktopState === undefined ? t("Could not check the desktop: {error}", { error: tx(desktopError) })
          : t("Could not check the desktop just now, so it may have changed since: {error}", { error: tx(desktopError) })} reading={readingDesktop} onAgain={() => void refreshDesktop()} />}
        <ol className="connect-steps">
          <li>{t("Choose the account.")} <T text="{admin} signs in as a VM administrator." admin={<strong>{t("Your admin account")}{operator ? <> (<code>{operator}</code>)</> : null}</strong>} /> {users.length > 0 && <T text="Lab users sign in as one of these, with an access pass from below: {users}." users={users.map((user, index) => <Fragment key={user.alias}>{index > 0 && ", "}<code>{user.upn}</code></Fragment>)} />}</li>
          <li>{t("Open the Windows App and sign in with that account. To use a second account, open it in a private browser window.")}</li>
          <li><T text="Choose the {desktop} desktop." desktop={<strong>E7 lab {lab.labId}</strong>} /> {lab.options?.singleSession ? t("One person can be signed in at a time: sign out (not just disconnect) when you're done so the next person can connect.") : t("Up to four people can be signed in at once.")}</li>
        </ol>
        <div className="form-actions">
          <button className="button primary" onClick={() => openLink("https://windows.cloud.microsoft/").catch(onError)}><Icon name="external" size={14} />{t("Open Windows App (web)")}</button>
          <button className="button" onClick={() => power("start").then(() => refreshDesktop())} disabled={!signedIn || !!busy || !!operation || missing || deleting || (desktopState !== undefined && !deallocated && powerState !== "stopped")} title={runReason}><Icon name={busy === "start" ? "refresh" : "power"} size={14} spin={busy === "start"} />{t("Start the VM")}</button>
          <button className="button" onClick={() => power("deallocate").then(() => refreshDesktop())} disabled={!signedIn || !!busy || !!operation || missing || deleting || stopped} title={runReason}><Icon name={busy === "deallocate" ? "refresh" : "power"} size={14} spin={busy === "deallocate"} />{t("Stop the VM (stops compute charges)")}</button>
        </div>
        <p className="field-hint">{t("Shutting down from inside Windows does not stop the charges; use Stop the VM. The VM also switches itself off every day at {time} ({zone}).", { time: (lab.options?.shutdownTime ?? "1900").replace(/^(\d\d)(\d\d)$/, "$1:$2"), zone: lab.options?.timeZone ?? "" })}</p>
        {note && <div className="field-hint" role="status">{tx(note)}</div>}
      </section>}

      <section className="panel form-panel">
        <div className="panel-title"><BrandChip brand="entra-roles-and-administrators" icon="people" /><h2>{t("Personas")}</h2></div>
        <p className="panel-copy">{t("A Temporary Access Pass lets you sign in as a persona without a password, for up to 8 hours, or less (and for one sign-in) when the tenant's Temporary Access Pass policy says so. It is shown once here and never stored; a copied pass is cleared from the clipboard after a minute.")}</p>
        {pass && <div className="tap-box" role="status"><div><span>{t("Access pass for {user}", { user: pass.alias })}</span><code>{pass.value}</code></div>
          <button className="button small" onClick={() => copy(pass.alias, pass.value)}><Icon name={copied === pass.alias ? "check" : "copy"} size={13} />{copied === pass.alias ? t("Copied") : t("Copy")}</button><button className="button ghost small" onClick={() => setPass(null)}>{t("Hide")}</button>
          {refused === pass.alias && <p className="field-hint" role="status">{t("This computer did not allow copying. Select the value and copy it with Ctrl+C (Cmd+C on a Mac).")}</p>}</div>}
        <div className="persona-cards">
          {operator && <div className="persona-card you"><div className="persona-avatar">{operator.slice(0, 1).toUpperCase()}</div><div><strong>{t("You (lab operator)")}</strong><code>{operator}</code><span>{t("Global Admin plus Security, Billing, AI and Agent ID Administrator; VM admin and Sentinel Contributor on the lab.")}</span></div></div>}
          {status.personas.map(persona => <div key={persona.alias} className="persona-card"><div className="persona-avatar">{persona.displayName.slice(0, 1).toUpperCase()}</div>
            <div><strong>{tx(persona.displayName)}</strong><code>{persona.upn}</code><span>{tx(persona.purpose)}</span></div>
            {persona.created ? <button className="button small" onClick={() => issue(persona.alias)} disabled={!signedIn || !!busy}><Icon name={busy === persona.alias ? "refresh" : "key"} size={13} spin={busy === persona.alias} />{t("Access pass")}</button> : <span className="field-hint">{t("Not created yet")}</span>}
          </div>)}
        </div>
      </section>

      <TryAgentPanel lab={lab} signedIn={signedIn} steps={status.steps} agent={status.agentName} onError={onError} />

      <PerceptionCostPanel lab={lab} signedIn={signedIn} onError={onError} />

      <section className="check-group"><div className="check-group-title"><Icon name="history" size={15} /><h3>{t("Step history")}</h3><span>{t("{count} steps", { count: status.steps.length })}</span></div>
        {status.steps.map(step => <div key={step.stepId} className="history-row">
          <span className="history-icon">{STEP_BRAND[step.stepId] ? <BrandIcon name={STEP_BRAND[step.stepId]!} size={16} /> : <Icon name="sparkle" size={15} />}</span>
          {blockedReason(step) !== null
            ? <span className="badge state-waiting_for_user">{t("Blocked")}</span>
            : <span className={`badge state-${step.state}`}>{t(stateLabels[step.state])}</span>}<strong>{tx(titles[step.stepId] ?? step.stepId)}</strong><span>{tx(shownMessage(step.message))}</span><span className="timestamp">{readableDate(step.updatedAt)}</span></div>)}
      </section>
    </>}

    <section className="panel form-panel">
      <div className="panel-title"><Icon name="zip" size={19} /><h2>{t("Something went wrong?")}</h2></div>
      <p className="panel-copy">{t("Save diagnostics writes one zip with this lab's step states, its activity log and its settings to your Desktop (on a Mac, to a folder the app opens in Finder). It holds no passwords or tokens. Send it to whoever helps you.")}</p>
      <div className="form-actions">
        <button className="button" onClick={saveDiagnostics} disabled={busy === "diagnostics"}><Icon name={busy === "diagnostics" ? "refresh" : "zip"} size={14} spin={busy === "diagnostics"} />{t("Save diagnostics")}</button>
      </div>
      {saved && <div className="field-hint" role="status"><T text="Saved to {file}" file={<code>{saved}</code>} /></div>}
    </section>
  </>;
}
