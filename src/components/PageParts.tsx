/** Parts every page uses: its heading, the sign-in notice and a product icon chip. */

import type { ReactNode } from "react";
import { Icon, type IconName } from "../ui";
import { KeyText } from "./KeyText";
import { BrandIcon, type BrandName } from "../brand/icons";
import { T, and, dateLocale, getLang, t, tx } from "../i18n";
import type { Notice } from "../types";

export function Heading({ kicker, title, text, children }: { kicker: string; title: string; text: string; children?: ReactNode }) {
  return <div className="page-heading"><div><div className="kicker">{kicker}</div><h1>{title}</h1><KeyText>{text}</KeyText></div>{children}</div>;
}

export function NeedSignIn({ onGo }: { onGo?: () => void }) {
  return <div className="notice turn"><Icon name="key" size={17} /><KeyText as="div"><T text="Sign in on the {page} page to continue. The app keeps the sign-in on this computer until you sign out." page={<strong>{t("Connect")}</strong>} />
    {onGo && <> <button className="button small" onClick={onGo}>{t("Open Connect")}</button></>}</KeyText></div>;
}

/** What only some want to know: opened on request, so the short answer stays in view. */
export function More({ children }: { children: ReactNode }) {
  return <details className="more"><summary>{t("More about this")}</summary><KeyText as="div" className="field-hint">{children}</KeyText></details>;
}

/** A part of a page that could not be read: why, and the way to read it again. */
export function ReadProblem({ text, reading = false, onAgain }: { text: string; reading?: boolean; onAgain: () => void }) {
  return <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{text}{" "}
    <button className="button small" onClick={onAgain} disabled={reading}><Icon name="refresh" size={13} spin={reading} />{t("Refresh")}</button></KeyText></div>;
}

/** When what a page shows was read, and the way to read it now. It stays on screen while the app reads again. */
export function UpdatedAt({ at, reading, disabled = false, onRefresh }: { at: number; reading: boolean; disabled?: boolean; onRefresh?: () => void }) {
  return <div className="updated-at"><span role="status">{reading ? t("Checking for changes…") : t("Updated {time}", { time: readAt(at) })}</span>
    {onRefresh && <button className="button small ghost" onClick={onRefresh} disabled={reading || disabled}><Icon name="refresh" size={13} spin={reading} />{t("Refresh")}</button>}</div>;
}

/** The time alone for today, with the date for any other day. */
export function readAt(at: number, now = new Date()): string {
  const date = new Date(at);
  return date.toLocaleString(dateLocale(), { ...(date.toDateString() === now.toDateString() ? {} : { dateStyle: "medium" }), timeStyle: "short" } as Intl.DateTimeFormatOptions);
}

/** Marks what runs on an API that Microsoft still calls beta or preview: `names` as in engine/previews.json. */
export function BetaTag({ names }: { names: string[] }) {
  return names.length > 0 && <span className="beta-tag" lang="en" title={t("Uses a Microsoft preview feature: {features}. Microsoft can change it without notice.", { features: and(names.map(tx)) })}>beta api</span>;
}

export function BrandChip({ brand, icon }: { brand: BrandName | null | undefined; icon: IconName }) {
  return <span className="brand-chip">{brand ? <BrandIcon name={brand} size={22} /> : <Icon name={icon} size={20} />}</span>;
}

/** What the app's maintainer says about a change at Microsoft, in the window's language. */
export function MaintainerNotice({ notice, titles, onDismiss }: { notice: Notice; titles: Record<string, string>; onDismiss: () => void }) {
  const steps = notice.steps.map(id => titles[id]).filter(Boolean).map(title => tx(title));
  return <div className="notice turn" role="status"><Icon name="info" size={17} /><KeyText as="div">
    <strong>{t("Notice from the app's maintainer")}</strong> {notice.text[getLang()] || notice.text.en}
    {notice.pause && steps.length > 0 && <KeyText>{t("Until then, these steps wait: {steps}. What is already built stays as it is.", { steps: and(steps) })}</KeyText>}
  </KeyText><button className="dismiss" onClick={onDismiss} aria-label={t("Dismiss")}><Icon name="cross" size={15} /></button></div>;
}
