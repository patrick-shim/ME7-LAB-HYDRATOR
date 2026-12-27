import { useCallback, useEffect, useState, type Dispatch, type SetStateAction } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useEvent } from "./events";
import { LANGUAGES, isLang, setLang, t, tx } from "./i18n";
import { Icon, desktop, engineError, errorText, openLink } from "./ui";
import { KeyText } from "./components/KeyText";
import { Heading } from "./components/PageParts";
import type { UpdateStatus } from "./types";

export type Theme = "dark" | "light";

/** Settings > App settings: the window's language and theme, and the app's updates. */
export function SettingsPage({ lang, theme, version, updates, busy, onTheme, onUpdates }: {
  lang: string; theme: Theme; version: string; updates: UpdateStatus | null; busy: boolean;
  onTheme: (theme: Theme) => void; onUpdates: Dispatch<SetStateAction<UpdateStatus | null>>;
}) {
  return <>
    <Heading kicker={t("Settings")} title={t("App settings")} text={t("How the app looks and how it updates itself. They are kept on this computer.")} />
    <section className="panel form-panel">
      <div className="panel-title"><span className="brand-chip"><Icon name="globe" size={20} /></span><h2>{t("Language and theme")}</h2></div>
      <label className="field setting-field">{t("Language")}
        <select value={lang} onChange={event => {
          const next = event.target.value;
          if (!isLang(next)) return;
          setLang(next);
          if (desktop) invoke("set_ui_language", { lang: next }).catch(() => undefined);
        }}>{LANGUAGES.map(item => <option key={item.id} value={item.id} lang={item.id}>{item.name}</option>)}</select>
        <KeyText as="span" className="field-hint">{t("Language of the window. The command line always answers in English.")}</KeyText>
      </label>
      <label className="field setting-field">{t("Theme")}
        <select value={theme} onChange={event => onTheme(event.target.value === "light" ? "light" : "dark")}>
          <option value="dark">{t("Dark theme")}</option><option value="light">{t("Light theme")}</option>
        </select>
      </label>
    </section>
    <section className="panel form-panel" aria-label={t("Updates")}>
      <div className="panel-title"><span className="brand-chip"><Icon name="refresh" size={20} /></span><h2>{t("Updates")}</h2></div>
      <KeyText className="panel-copy">{t("This is version {version}.", { version })}</KeyText>
      <Updates status={updates} onStatus={onUpdates} busy={busy} />
    </section>
  </>;
}

/** The newest published installers, for a download by hand when an update fails. */
const LATEST_RELEASE_PAGE = "https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest";

/** Install updates by themselves (on by default) and Check for updates. */
function Updates({ status, onStatus, busy }: { status: UpdateStatus | null; onStatus: Dispatch<SetStateAction<UpdateStatus | null>>; busy: boolean }) {
  const [checking, setChecking] = useState(false);
  const [percent, setPercent] = useState<number | null>(null);
  useEvent<{ percent: number }>("update-progress", useCallback(next => setPercent(next.percent), []));
  // A download that failed part way must not keep showing its percentage.
  const failed = status?.last === "failed";
  // Saving the setting failed: apart from what the last check found.
  const [unsaved, setUnsaved] = useState("");
  useEffect(() => { if (failed) setPercent(null); }, [failed, status?.message]);
  if (!desktop || !status) return null;
  async function check() {
    setChecking(true);
    try { onStatus(await invoke<UpdateStatus>("check_for_updates")); }
    catch (value) { setPercent(null); onStatus({ ...status!, last: "failed", message: errorText(value) }); }
    finally { setChecking(false); }
  }
  async function toggle(on: boolean) {
    try {
      const next = await invoke<UpdateStatus>("set_auto_update", { on });
      // What the last check found stays on view.
      onStatus(now => ({ ...next, last: now?.last ?? next.last, message: now?.last ? now.message : next.message }));
      setUnsaved("");
    } catch (value) { setUnsaved(engineError(value)); }
  }
  const installing = percent !== null && percent < 100;
  const message = tx(status.message);
  return <>
    <label className="check-line"><input type="checkbox" checked={status.auto} onChange={event => toggle(event.target.checked)} />{t("Install updates automatically")}</label>
    <KeyText as="span" className="field-hint">{t("On (the default): when the app starts and no lab run is going on, it installs the newest published version and restarts. While it stays open it looks every 6 hours and says here when a newer version is ready.")}</KeyText>
    {unsaved && <div className="notice turn" role="alert"><Icon name="warning" size={17} /><KeyText as="div">{tx(unsaved)}</KeyText></div>}
    {message && <div className={`notice ${failed ? "turn" : ""}`} role="status"><Icon name={failed ? "warning" : "info"} size={17} /><KeyText as="div">{message}</KeyText></div>}
    <div className="form-actions">
      <button className="button" onClick={check} disabled={checking || busy} title={busy ? t("Wait for the running operation to end.") : undefined}><Icon name="refresh" size={14} spin={checking} />{installing ? t("Downloading update, {percent}%", { percent: percent ?? 0 }) : checking ? t("Checking…") : t("Check for updates")}</button>
      {failed && <button className="button ghost" onClick={() => openLink(LATEST_RELEASE_PAGE).catch(error => onStatus({ ...status, message: errorText(error) }))}>{t("Download the newest version")}<Icon name="external" size={13} /></button>}
    </div>
  </>;
}
