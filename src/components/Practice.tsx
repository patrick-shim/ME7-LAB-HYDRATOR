/** The frame every practice page shares: its heading, its three numbered parts, and a row in one of them. */

import { useId, type ReactNode } from "react";
import { useConfirmFocus } from "../confirm-focus";
import { Icon, type IconName } from "../ui";
import { KeyText } from "./KeyText";
import { t } from "../i18n";
import { menuItem, type Practice } from "../menu";
import type { PracticeState } from "../practice/states";
import { BetaTag, Heading } from "./PageParts";
import type { LabProfile, Operation } from "../types";

/** What App gives every practice page. */
export interface PracticeProps {
  lab: LabProfile; signedIn: boolean; operation: Operation | null;
  /** The page's actions wait: something runs, or nobody is signed in. `why` says which. */
  locked: boolean; why?: string;
  onConnect: () => void; onOptions: () => void; onHydrate: () => void; onError: (value: unknown) => void;
}

export function PracticeHeading({ practice, text }: { practice: Practice; text: string }) {
  return <Heading kicker={t("Try the lab")} title={t(menuItem(practice)!.name)} text={text} />;
}

/** The parts, in the order every practice page has them. */
export type PartName = "ready" | "try" | "results";

/** One numbered part of a practice page. */
export function Part({ name, className = "", beta = [], side, children }: { name: PartName; className?: string; /** Beside the title. */ side?: ReactNode; /** The preview features its actions use, by name. */ beta?: string[]; children: ReactNode }) {
  const title = name === "ready" ? t("1. What is ready") : name === "try" ? t("2. Try it") : t("3. See the results, and undo");
  return <section className={`panel form-panel ${className}`}>
    <div className="panel-title"><h2>{title}<BetaTag names={beta} /></h2>{side}</div>
    {children}
  </section>;
}

/** What there is or what to do on the left, its state or its button on the right. */
export function Row({ title, text, children }: { title: ReactNode; text?: ReactNode; children?: ReactNode }) {
  return <div className="practice-row"><div><strong>{title}</strong>{text && <KeyText as="span">{text}</KeyText>}</div>{children && <div className="practice-side">{children}</div>}</div>;
}

export function StateChip({ state }: { state: PracticeState }) {
  if (state.tone === "none") return null;
  return <span className={`chip ${state.tone === "off" ? "" : state.tone}`}><Icon name={state.tone === "ok" ? "check" : state.tone === "turn" ? "hourglass" : "power"} size={12} />{state.text}</span>;
}

/** The practice needs a lab option that is off: says so, with the way to turn it on. */
export function OptionOff({ text, onOptions }: { text: string; onOptions: () => void }) {
  return <div className="notice turn"><Icon name="hand" size={17} /><KeyText as="div">{text}{" "}
    <button className="button small" onClick={onOptions}>{t("Open Lab options")}</button></KeyText></div>;
}

/** The practice waits for something Hydrate builds: says so, with the way there. */
export function NotBuilt({ text, onHydrate }: { text: string; onHydrate: () => void }) {
  return <div className="notice turn"><Icon name="hand" size={17} /><KeyText as="div">{text}{" "}
    <button className="button small" onClick={onHydrate}>{t("Open Hydrate")}</button></KeyText></div>;
}

/** Asked for before an action starts: what it does, a button that starts it, and Cancel. Stays rendered while closed, so the focus finds its way back. */
export function Confirm({ open, label, icon = "play", disabled, onStart, onCancel, children }: {
  open: boolean; label: string; icon?: IconName; disabled: boolean; onStart: () => void; onCancel: () => void; children: ReactNode;
}) {
  const question = useConfirmFocus<HTMLDivElement>(open);
  const about = useId();
  return open && <div ref={question} tabIndex={-1} className="notice turn" role="alertdialog" aria-label={label} aria-describedby={about}><Icon name="hand" size={17} /><div>
    <KeyText as="div" id={about}>{children}</KeyText>
    <div className="form-actions">
      <button className="button primary small" onClick={onStart} disabled={disabled}><Icon name={icon} size={13} />{label}</button>
      <button className="button ghost small" onClick={onCancel}>{t("Cancel")}</button>
    </div>
  </div></div>;
}
