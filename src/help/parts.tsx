/** Parts the help's tabs share. */

import { KeyText } from "../components/KeyText";
import { t } from "../i18n";
import { Icon, openLink } from "../ui";
import { LEARN, type Link } from "./content";

/** Less motion was asked for in the system's settings. */
export const calm = () => typeof window !== "undefined" && !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

export const PlayPause = ({ paused, onChange }: { paused: boolean; onChange: (paused: boolean) => void }) =>
  <button type="button" className="button small" onClick={() => onChange(!paused)}>{paused && <Icon name="play" size={13} />}{paused ? t("Play") : t("Pause")}</button>;

export const Example = ({ title, text }: { title: string; text: string }) => <div className="help-example"><strong>{title}</strong><KeyText>{text}</KeyText></div>;

export function References({ links, onError }: { links: Link[]; onError: (value: unknown) => void }) {
  return <div className="help-refs"><span>{t("References")}</span>{links.map(([name, path]) =>
    <button key={path} type="button" className="link-button" lang="en" title={LEARN + path} onClick={() => openLink(LEARN + path).catch(onError)}>{name}<Icon name="external" size={12} /></button>)}</div>;
}
