import { Fragment, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Icon, desktop, openLink, useCopy } from "../ui";
import { KeyText } from "../components/KeyText";
import { T, mark, t, tx } from "../i18n";
import { named } from "../naming";
import { useLabStatus, useLabVm } from "../lab-reads";
import { ENTRA_URL, INTUNE_URL } from "../lab-links";
import { NeedSignIn, ReadProblem } from "../components/PageParts";
import { NotBuilt, OptionOff, Part, PracticeHeading, type PracticeProps } from "../components/Practice";
import type { DesktopAccess, LabProfile, PersonaStatus } from "../types";

/** A VM's power state as Azure reports it, in words of the window's language. */
const POWER_WORDS: Record<string, string> = {
  running: mark("running"), starting: mark("starting"), stopped: mark("stopped"), stopping: mark("stopping"),
  deallocated: mark("deallocated"), deallocating: mark("deallocating"),
};
export const powerWord = (power: string) => POWER_WORDS[power] ? t(POWER_WORDS[power]) : power;

/** The same as a figure of its own (Overview), with what it means for the bill. */
export const powerFigure = (power: string) => power === "running" ? t("Running")
  : power === "deallocated" ? t("Stopped, no compute charges")
  : power === "stopped" ? t("Shut down, still charged") : powerWord(power);

/** Copies a pass. The app clears it from the clipboard after a minute if it
 *  still holds it, even while this window is in the background, and asks
 *  clipboard history not to keep it. */
async function copySecret(value: string): Promise<boolean> {
  if (desktop) return invoke("copy_secret", { value }).then(() => true, () => false);
  return navigator.clipboard ? navigator.clipboard.writeText(value).then(() => true, () => false) : false;
}

/**
 * What the VM's power means for the page. Billing follows the VM's power
 * state; the desktop's own status lags behind it. Deallocated: no compute
 * charges. Stopped (shut down from inside Windows): still allocated, so
 * compute still costs money and only Stop the VM ends it.
 */
export function vmFacts(vm: DesktopAccess | undefined, vmOff: boolean) {
  const power = vm?.power ?? "";
  const missing = power === "missing";
  const deleting = power === "deleting";
  const deallocated = power === "deallocated";
  const deallocating = power === "deallocating";
  const halted = power === "stopped" || power === "stopping";
  const stopped = deallocated || deallocating;
  return {
    missing, deleting, deallocated, deallocating, halted, stopped,
    available: !stopped && !halted && !missing && vm?.status === "Available",
    /** A VM from an earlier run, still there with its option off. */
    leftOver: vmOff && vm !== undefined && !missing && !deleting,
    canStart: !missing && !deleting && (vm === undefined || deallocated || power === "stopped"),
    canStop: !missing && !deleting && !stopped,
  };
}

/** Where the VM stands, in one sentence. */
function VmState({ vm, vmOff, signedIn, unread }: { vm: DesktopAccess | undefined; vmOff: boolean; signedIn: boolean; unread: boolean }) {
  if (!vm) return <>{unread ? t("The state of the lab VM is not known.") : signedIn ? t("Checking the desktop…") : t("The state of the lab VM shows here once you are signed in.")}</>;
  const facts = vmFacts(vm, vmOff);
  const host = <strong>{vm.host}</strong>;
  if (facts.deleting) return <T text="{host} is being deleted (Save cost or Dehydrate); it disappears within about 15 minutes." host={host} />;
  if (facts.available) return <T text="{host} is ready to connect." host={host} />;
  if (facts.deallocating) return <T text="{host} is being deallocated: compute charges stop in a minute or two." host={host} />;
  if (facts.deallocated) return vmOff ? <T text="{host} is stopped (deallocated), so its compute costs nothing." host={host} />
    : <T text="{host} is stopped (deallocated), so its compute costs nothing. To use it, choose Start the VM, then wait 2 to 3 minutes." host={host} />;
  if (facts.halted) return vmOff ? <T text="{host} was shut down from inside Windows but is still allocated, so its compute still costs money. Choose Stop the VM to stop the charges." host={host} />
    : <T text="{host} was shut down from inside Windows but is still allocated, so its compute still costs money. Choose Stop the VM to stop the charges, or Start the VM to use it again." host={host} />;
  if (vm.status === "NotRegistered") return <T text="{host} is {power} but not registered with Azure Virtual Desktop yet. It appears a few minutes after the VM is built." host={host} power={powerWord(vm.power)} />;
  return <T text="{host} is {power}; Azure Virtual Desktop reports it as {status}. That clears a few minutes after a start or an update; if it stays, stop and start the VM." host={host} power={powerWord(vm.power)} status={vm.status} />;
}

/** Try the lab > VM and users: start the VM, sign in to it as a persona, and stop it again. */
export function DesktopPage({ lab, signedIn, operator, operation, locked, why, onConnect, onOptions, onHydrate, onError }: PracticeProps & { operator: string | null }) {
  const { status, problem, read } = useLabStatus(lab, operation);
  const { vm, problem: vmProblem, reading, read: readVm } = useLabVm(lab, signedIn);
  const [busy, setBusy] = useState<"start" | "deallocate" | null>(null);
  // What Azure answered, said beside the button that asked.
  const [note, setNote] = useState<{ action: "start" | "deallocate"; text: string } | null>(null);

  async function power(action: "start" | "deallocate") {
    setBusy(action); setNote(null);
    try { setNote({ action, text: await invoke<string>("vm_power", { labId: lab.labId, action }) }); } catch (value) { onError(value); } finally { setBusy(null); }
    await readVm();
  }

  const vmOff = lab.options?.includeVm === false;
  const facts = vmFacts(vm, vmOff);
  // A VM to say something about: the one the lab has, or one an earlier run left.
  const shown = !vmOff || facts.leftOver || facts.deleting;
  // The VM's power is left alone while anything runs: the app would refuse it.
  const held = locked || !!busy;
  // Every persona is in the lab group, which may sign in to the desktop.
  const users = status?.personas.filter(persona => persona.created) ?? [];
  const said = (action: "start" | "deallocate") => note?.action === action && <KeyText as="div" className="field-hint" role="status">{tx(note.text)}</KeyText>;

  return <>
    <PracticeHeading practice="desktop" text={t("Start the lab VM, connect to it, and sign in as a persona with a Temporary Access Pass.")} />
    {!signedIn && <NeedSignIn onGo={onConnect} />}
    {problem && <ReadProblem text={tx(problem)} onAgain={() => void read()} />}

    <Part name="ready" className={shown ? `desktop-card ${facts.available ? "ok" : facts.stopped ? "stopped" : facts.halted ? "halted" : "wait"}` : ""}>
      {vmOff && !facts.leftOver && <OptionOff text={t("The lab VM is off for this lab. The personas below work without it, in any browser.")} onOptions={onOptions} />}
      {!vmOff && facts.missing && <NotBuilt text={t("The lab VM is not built. Hydrate builds it, and shows the cost first.")} onHydrate={onHydrate} />}
      {facts.leftOver && <KeyText className="guide-note" role="note">{facts.deallocated
        ? t("The VM option is off in Lab options, but the VM from an earlier run is still in the lab. Its disk costs money, and so does its compute until it is deallocated: it is deallocated now; remove it with Save cost or Dehydrate.")
        : t("The VM option is off in Lab options, but the VM from an earlier run is still in the lab. Its disk costs money, and so does its compute until it is deallocated: choose Stop the VM below, or remove it with Save cost or Dehydrate.")}</KeyText>}
      {shown && !facts.missing && <>
        <div className="desktop-status" role="status"><i className="status-dot" /><div><VmState vm={vm} vmOff={vmOff} signedIn={signedIn} unread={!!vmProblem} /></div></div>
        {vmProblem && <ReadProblem text={vm === undefined ? t("Could not check the desktop: {error}", { error: tx(vmProblem) })
          : t("Could not check the desktop just now, so it may have changed since: {error}", { error: tx(vmProblem) })} reading={reading} onAgain={() => void readVm()} />}
        {(facts.canStart || busy === "start") && <div className="form-actions">
          <button className="button primary" onClick={() => power("start")} disabled={held || !facts.canStart} title={why}><Icon name={busy === "start" ? "refresh" : "power"} size={14} spin={busy === "start"} />{t("Start the VM")}</button>
        </div>}
        {said("start")}
      </>}
    </Part>

    <Part name="try">
      {(!vmOff || facts.leftOver) && !facts.missing && <>
        <h3 className="subhead">{t("Connect to the lab VM")}</h3>
        <ol className="connect-steps">
          <li>{t("Choose the account.")} <T text="{admin} signs in as a VM administrator." admin={<strong>{t("Your admin account")}{operator ? <> (<code>{operator}</code>)</> : null}</strong>} /> {users.length > 0 && <T text="Lab users sign in as one of these, with an access pass from Lab users below: {users}." users={users.map((user, index) => <Fragment key={user.alias}>{index > 0 && ", "}<code>{user.upn}</code></Fragment>)} />}</li>
          <li>{t("Open the Windows App and sign in with that account. To use a second account, open it in a private browser window.")}</li>
          <li><T text="Choose the {desktop} desktop." desktop={<strong>{named(lab.labId, `ME7 lab ${lab.labId}`)}</strong>} /> {lab.options?.singleSession ? t("One person can be signed in at a time: sign out (not just disconnect) when you're done so the next person can connect.") : t("Up to four people can be signed in at once.")}</li>
        </ol>
        <div className="form-actions">
          <button className="button primary" onClick={() => openLink("https://windows.cloud.microsoft/").catch(onError)}><Icon name="external" size={14} />{t("Open Windows App (web)")}</button>
        </div>
      </>}
      {status && <Personas lab={lab} personas={status.personas} operator={operator} signedIn={signedIn} onError={onError} />}
    </Part>

    <Part name="results">
      <KeyText className="panel-copy">{t("The VM shows in Intune under Devices, with its scripts and policies. A persona's sign-ins show in Entra under Users > the persona > Sign-in logs, a few minutes later.")}</KeyText>
      <div className="form-actions">
        <button className="button ghost" onClick={() => openLink(INTUNE_URL).catch(onError)}>{t("Open Intune")}<Icon name="external" size={13} /></button>
        <button className="button ghost" onClick={() => openLink(ENTRA_URL).catch(onError)}>{t("Open Entra")}<Icon name="external" size={13} /></button>
        {shown && <button className="button" onClick={() => power("deallocate")} disabled={held || !facts.canStop} title={why}><Icon name={busy === "deallocate" ? "refresh" : "power"} size={14} spin={busy === "deallocate"} />{t("Stop the VM (stops compute charges)")}</button>}
      </div>
      {said("deallocate")}
      {shown && <KeyText className="field-hint">{t("Shutting down from inside Windows does not stop the charges; use Stop the VM. The VM also switches itself off every day at {time} ({zone}).", { time: (lab.options?.shutdownTime ?? "1900").replace(/^(\d\d)(\d\d)$/, "$1:$2"), zone: lab.options?.timeZone ?? "" })}</KeyText>}
    </Part>
  </>;
}

/** The personas, each with a button for a Temporary Access Pass. */
function Personas({ lab, personas, operator, signedIn, onError }: { lab: LabProfile; personas: PersonaStatus[]; operator: string | null; signedIn: boolean; onError: (value: unknown) => void }) {
  const [pass, setPass] = useState<{ alias: string; value: string } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const { copied, refused, copy } = useCopy(copySecret);
  async function issue(alias: string) {
    setBusy(alias); setPass(null);
    try { setPass({ alias, value: await invoke<string>("issue_access_pass", { labId: lab.labId, alias }) }); } catch (value) { onError(value); } finally { setBusy(null); }
  }
  return <>
    <h3 className="subhead">{t("Lab users (personas)")}</h3>
    <KeyText className="panel-copy">{t("A Temporary Access Pass lets you sign in as a persona without a password, for up to 8 hours, or less (and for one sign-in) when the tenant's Temporary Access Pass policy says so. It is shown once here and never stored; a copied pass is cleared from the clipboard after a minute.")}</KeyText>
    {pass && <div className="tap-box" role="status"><div><span>{t("Access pass for {user}", { user: pass.alias })}</span><code>{pass.value}</code></div>
      <button className="button small" onClick={() => copy(pass.alias, pass.value)}><Icon name={copied === pass.alias ? "check" : "copy"} size={13} />{copied === pass.alias ? t("Copied") : t("Copy")}</button><button className="button ghost small" onClick={() => setPass(null)}>{t("Hide")}</button>
      {refused === pass.alias && <KeyText className="field-hint" role="status">{t("This computer did not allow copying. Select the value and copy it with Ctrl+C (Cmd+C on a Mac).")}</KeyText>}</div>}
    <div className="persona-cards">
      {operator && <div className="persona-card you"><div className="persona-avatar">{operator.slice(0, 1).toUpperCase()}</div><div><strong>{t("You (lab operator)")}</strong><code>{operator}</code><span>{t("Global Admin plus Security, Billing, AI and Agent ID Administrator; VM admin and Sentinel Contributor on the lab.")}</span></div></div>}
      {personas.map(persona => <div key={persona.alias} className="persona-card"><div className="persona-avatar">{persona.displayName.slice(0, 1).toUpperCase()}</div>
        <div><strong>{tx(persona.displayName)}</strong><code>{persona.upn}</code><span>{tx(persona.purpose)}</span></div>
        {persona.created ? <button className="button small" onClick={() => issue(persona.alias)} disabled={!signedIn || !!busy}><Icon name={busy === persona.alias ? "refresh" : "key"} size={13} spin={busy === persona.alias} />{t("Access pass")}</button> : <KeyText as="span" className="field-hint">{t("Not created yet")}</KeyText>}
      </div>)}
    </div>
  </>;
}
