import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useEvent } from "./events";
import { ActivityLog } from "./HydratePage";
import { dateLocale, t, tx } from "./i18n";
import { Icon, desktop, errorText, type IconName } from "./ui";
import { KeyText } from "./components/KeyText";
import { blockers, fixAll, headline, isNetwork, isWorking, mergeItem, progress, rowAction, settledLine, computerStatus } from "./computer-view";
import type { ComputerItem, ComputerReport, LogLine } from "./types";

type Running = "check" | "repair" | null;

/** The computer check's state, shared by the menu, Readiness and the dialog. */
export function useComputerCheck(onError: (value: unknown) => void) {
  const [items, setItems] = useState<ComputerItem[]>([]);
  const [running, setRunning] = useState<Running>(null);
  const [log, setLog] = useState<LogLine[]>([]);
  const [open, setOpen] = useState(false);
  const [checkedAt, setCheckedAt] = useState<string | null>(null);

  const add = useCallback((line: LogLine) => setLog(previous => [...previous.slice(-400), line]), []);
  useEvent<ComputerItem>("computer-item", useCallback(item => {
    setItems(previous => mergeItem(previous, item));
    const line = settledLine(item);
    if (line) add({ at: Date.now(), ...line });
  }, [add]));
  useEvent<string>("computer-log", useCallback(text => add({ at: Date.now(), level: "info", text }), [add]));

  const run = useCallback(async (repair: boolean, only?: string): Promise<ComputerReport | null> => {
    setRunning(repair ? "repair" : "check");
    if (!only) setItems([]);
    try {
      const report = await invoke<ComputerReport>("computer_check", { repair, only: only ?? null });
      setItems(report.items);
      setCheckedAt(report.checkedAt);
      return report;
    } catch (value) {
      add({ at: Date.now(), level: "error", text: errorText(value) });
      onError(value);
      return null;
    } finally {
      setRunning(null);
    }
  }, [add, onError]);

  // On start: a quiet check, and the dialog only when something is missing.
  const started = useRef(false);
  useEffect(() => {
    if (!desktop || started.current) return;
    started.current = true;
    const timer = window.setTimeout(() => {
      run(false).then(report => { if (report && !report.ready) setOpen(true); });
    }, 1200);
    return () => window.clearTimeout(timer);
  }, [run]);

  return { items, running, log, open, setOpen, run, checkedAt };
}

const TONE_ICON: Record<ComputerItem["state"], IconName> = {
  checking: "refresh", installing: "rocket", verifying: "shield", ready: "check", missing: "plus", failed: "warning", skipped: "clock",
};

/** Readiness > This computer: what state it is in, one click from the check. */
export function ComputerPanel({ items, running, onOpen }: { items: ComputerItem[]; running: boolean; onOpen: () => void }) {
  if (!desktop) return null;
  const status = computerStatus(items, running);
  return <section className="panel form-panel">
    <div className="panel-title"><span className="brand-chip"><Icon name="device" size={20} /></span><h2>{t("This computer")}</h2>
      <span className={`chip computer-status ${status.tone === "ok" ? "ok" : status.tone === "bad" ? "bad" : status.tone === "turn" ? "turn" : ""}`}><i className={`computer-dot ${status.tone}`} aria-hidden="true" />{status.text}</span></div>
    <KeyText className="panel-copy">{t("The network this app needs, and PowerShell extras that are optional.")}</KeyText>
    <div className="form-actions"><button className="button" onClick={onOpen}><Icon name="search" size={15} />{t("Check this computer")}</button></div>
  </section>;
}

function Row({ item, busy, running, mac, onRetry }: { item: ComputerItem; busy: boolean; running: boolean; mac: boolean; onRetry: (id: string) => void }) {
  const working = isWorking(item);
  const action = rowAction(item, mac);
  const tone = item.state === "failed" && !item.needed ? "warn" : item.state;
  return <li className={`computer-row ${tone}`} aria-busy={working}>
    <span className="computer-glyph" aria-hidden="true"><Icon name={TONE_ICON[item.state]} size={17} spin={item.state === "checking"} /></span>
    <span className="computer-text">
      <strong>{tx(item.label)}{!item.needed && <em> {t("optional")}</em>}</strong>
      <small>{item.detail ? tx(item.detail) : working ? t("Working…") : ""}</small>
    </span>
    <span className="computer-side">
      {working && item.attempt > 1 && <span className="chip">{t("Try {attempt} of {of}", { attempt: item.attempt, of: item.of })}</span>}
      {action && !running && <button className="button small ghost" onClick={() => onRetry(item.id)} disabled={busy}><Icon name={item.state === "failed" ? "refresh" : "plus"} size={13} />{action}</button>}
    </span>
  </li>;
}

/** The computer check: every prerequisite as a live row, Fix everything, and a log. */
export function ComputerCheckDialog({ items, running, log, busy, checkedAt, onRun, onClose }: {
  items: ComputerItem[]; running: Running; log: LogLine[]; busy: string | null; checkedAt: string | null;
  onRun: (repair: boolean, only?: string) => void; onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement | null>(null);
  useEffect(() => {
    const element = dialog.current;
    const opener = document.activeElement as HTMLElement | null;
    if (element && !element.open) element.showModal?.();
    return () => { opener?.focus?.(); };
  }, []);
  const { percent } = progress(items);
  const needs = blockers(items);
  const software = items.filter(item => !isNetwork(item) && (item.state !== "skipped" || item.id === "powershell"));
  const network = items.filter(isNetwork);
  const skipped = items.filter(item => item.state === "skipped" && item.id !== "powershell");
  const ready = !running && items.length > 0 && needs.length === 0;
  const mac = typeof navigator !== "undefined" && /Mac/i.test(navigator.userAgent);
  const fixable = fixAll(items, mac).length > 0;
  const pwshMissing = items.some(item => item.id === "powershell" && (item.state === "missing" || item.state === "failed"));
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  const saveDiagnostics = async () => {
    setSaving(true);
    try { setSaved(t("Saved: {file}. Attach this file when you ask for help.", { file: await invoke<string>("save_diagnostics", { labId: "" }) })); }
    catch (value) { setSaved(errorText(value)); }
    finally { setSaving(false); }
  };
  return <dialog ref={dialog} className="cost-dialog computer-dialog" aria-labelledby="computer-title" onCancel={event => { event.preventDefault(); onClose(); }}>
    <div className="cost-head">
      <span className={`cost-icon computer-head ${ready ? "ok" : running ? "work" : needs.length ? "turn" : ""}`}><Icon name={ready ? "check" : running ? "refresh" : "device"} size={20} spin={!!running} /></span>
      <div><h2 id="computer-title">{t("Get this computer ready")}</h2>
        <p className="computer-headline">{mac
          ? t("The app needs to reach Microsoft (the network rows). PowerShell 7 and its modules are optional: they let the app check the Purview settings itself. Fix everything adds only what is missing on this Mac and changes nothing in your tenant; rows marked optional can stay missing.")
          : t("The app needs to reach Microsoft (the network rows). PowerShell 7 and the two modules are optional extras: Windows PowerShell, built into Windows, does what the app needs. Fix everything adds what is missing on this PC and changes nothing in your tenant; rows marked optional can stay missing.")}</p>
        <p className="computer-headline" role="status">{headline(items, running)}</p></div>
    </div>
    <div className={`computer-bar ${running ? "live" : ""} ${ready ? "done" : ""}`} role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={running ? percent : 100} aria-label={t("Check progress")}>
      <span style={{ width: `${running ? Math.max(percent, 6) : items.length ? 100 : 0}%` }} />
    </div>
    <h3 className="computer-group">{t("Software")}</h3>
    <ul className="computer-rows">{software.map(item => <Row key={item.id} item={item} busy={!!busy} running={!!running} mac={mac} onRetry={id => onRun(true, id)} />)}
      {skipped.map(item => <Row key={item.id} item={item} busy={!!busy} running={!!running} mac={mac} onRetry={id => onRun(true, id)} />)}
      {!items.length && running && <li className="computer-row checking"><span className="computer-glyph"><Icon name="refresh" size={17} spin /></span><span className="computer-text"><strong>{t("Starting the check")}</strong><small>{t("PowerShell 7, the Microsoft modules and the network.")}</small></span></li>}
    </ul>
    {network.length > 0 && <><h3 className="computer-group">{t("Network")}</h3>
      <ul className="computer-rows network">{network.map(item => <Row key={item.id} item={item} busy={!!busy} running={!!running} mac={mac} onRetry={id => onRun(true, id)} />)}</ul></>}
    {mac && pwshMissing && !running && <p className="computer-note"><Icon name="lock" size={14} /><KeyText as="span">{t("Fix everything downloads PowerShell 7 from Microsoft, checks that Microsoft signed it and Apple notarized it, then macOS asks for an administrator's name and password to install it.")}</KeyText></p>}
    {!mac && pwshMissing && !running && <p className="computer-note"><Icon name="lock" size={14} /><KeyText as="span">{t("PowerShell 7 is optional on Windows, so Fix everything leaves it out. Its own Install button adds it; Windows then asks for administrator approval (if no prompt appears, look for a flashing shield on the taskbar).")}</KeyText></p>}
    {saved && <p className="computer-note" role="status"><KeyText as="span">{saved}</KeyText></p>}
    {busy && fixable && <p className="computer-note"><KeyText as="span">{t("{operation} is running. Fixing waits until it ends, so nothing changes under it.", { operation: tx(busy) })}</KeyText></p>}
    <ActivityLog lines={log} live={!!running} title={t("Check log")} />
    <div className="dialog-actions">
      {checkedAt && !running && <span className="computer-when">{t("Checked {time}", { time: new Date(checkedAt).toLocaleTimeString(dateLocale()) })}</span>}
      <button className="button ghost" onClick={saveDiagnostics} disabled={!!running || saving} title={t("A zip of this computer's check and install logs, with no passwords or tokens, to send when you ask for help")}><Icon name="zip" size={14} />{saving ? t("Saving…") : t("Save diagnostics")}</button>
      <button className="button ghost" onClick={() => onRun(false)} disabled={!!running}><Icon name="refresh" size={14} spin={running === "check"} />{t("Check again")}</button>
      {fixable
        ? <button className="button primary" onClick={() => onRun(true)} disabled={!!running || !!busy}><Icon name="rocket" size={14} />{running === "repair" ? t("Fixing…") : t("Fix everything")}</button>
        : <button className="button primary" onClick={onClose} disabled={!!running}>{ready ? t("Done") : t("Close")}</button>}
      {fixable && <button className="button ghost" onClick={onClose} disabled={!!running}>{t("Later")}</button>}
      {running && <button className="button ghost" onClick={onClose} title={t("The check carries on; Readiness shows how it is going")}>{t("Hide")}</button>}
    </div>
  </dialog>;
}

