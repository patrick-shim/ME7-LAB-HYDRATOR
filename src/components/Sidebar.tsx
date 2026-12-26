import type { KeyboardEvent } from "react";
import { labLabel, type Page } from "../lab-view";
import { Icon } from "../ui";
import { mark, sentences, t } from "../i18n";
import { LABS_PAGE, MENU } from "../menu";
import { AUTHOR, PRODUCT_NAME, PRODUCT_TAGLINE, TEAM } from "../copy/taglines";
import { Logo } from "./Logo";
import type { LabProfile } from "../types";

/** What a lab needs before its closed pages open, one thing at a time; nothing once all are open. */
export function nextNeed(reachable: Set<Page>, labs = 1): string | null {
  if (!reachable.has("connect")) return labs ? mark("Pick a lab first.") : mark("Add your lab tenant first.");
  if (!reachable.has("options")) return mark("Sign in and choose a subscription first.");
  return reachable.has("overview") ? null : mark("Save lab options first.");
}

/** The left menu: the lab picker on top, then the pages in their groups. The credit stays in view below them, in English in every language. */
export function Sidebar({ labs, lab, page, reachable, building, attention, version, onLab, onGo }: {
  labs: LabProfile[]; lab: LabProfile | null; page: Page; reachable: Set<Page>;
  /** Hydrate runs now. */
  building: boolean;
  /** Pages with something for you to look at: marked with a dot. */
  attention: Partial<Record<Page, boolean>>;
  version: string; onLab: (labId: string) => void; onGo: (page: Page) => void;
}) {
  const need = nextNeed(reachable, labs.length);
  return <aside className="sidebar">
    <div className="brand"><Logo size={38} /><div className="brand-name">{PRODUCT_NAME}<span>{t(PRODUCT_TAGLINE)}</span></div></div>
    <nav className="nav" aria-label={t("Pages")}>
      <LabPicker labs={labs} lab={lab} selected={page === "labs"} onLab={onLab} onManage={() => onGo("labs")} />
      {need && <p className="nav-need">{t(need)}</p>}
      {MENU.map((group, index) => <div key={index} className="nav-section" role="group" aria-label={group.name ? t(group.name) : undefined}>
        {group.name && <div className="nav-caption" aria-hidden="true">{t(group.name)}</div>}
        {group.items.map(item => {
          const open = reachable.has(item.id);
          const notice = !!attention[item.id];
          return <button key={item.id} className={`nav-item ${page === item.id ? "selected" : ""} ${building && item.id === "hydrate" ? "live" : ""}`}
            aria-current={page === item.id ? "page" : undefined} disabled={!open} aria-label={sentences(t(item.name), notice && t("Needs attention"))}
            title={sentences(`${t(item.name)}:`, t(open ? item.caption : need ?? ""))} onClick={() => onGo(item.id)}>
            <Icon name={item.icon} size={18} /><strong className="nav-text">{t(item.name)}</strong>{notice && <i className="nav-dot" aria-hidden="true" />}
          </button>;
        })}
      </div>)}
    </nav>
    <div className="credit">Designed and built by <strong>{AUTHOR}</strong><span>{TEAM}</span><span>Version {version}</span></div>
  </aside>;
}

const MANAGE = "\u0000manage";

/**
 * Keys that change a closed select at once (on Windows), and so would switch
 * labs on the way to another entry: they open its list instead. While the
 * list is open, they go to the list.
 */
function openList(event: KeyboardEvent<HTMLSelectElement>) {
  const moves = ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Home", "End", "PageUp", "PageDown"].includes(event.key) || (event.key.length === 1 && event.key !== " ");
  // A Mac's window has no showPicker: there the arrow keys open the list by themselves.
  if (!moves || event.ctrlKey || event.metaKey || event.altKey || !event.currentTarget.showPicker) return;
  event.preventDefault();
  event.currentTarget.showPicker();
}

/** The lab the window works on. Its last entry opens the page that adds and forgets labs. */
function LabPicker({ labs, lab, selected, onLab, onManage }: { labs: LabProfile[]; lab: LabProfile | null; selected: boolean; onLab: (labId: string) => void; onManage: () => void }) {
  return <label className={`lab-picker ${selected ? "selected" : ""}`} title={lab ? `${labLabel(lab)}, ${lab.labId}` : t("No lab selected")}>
    <Icon name="layers" size={18} />
    <select value={lab?.labId ?? ""} aria-label={t(LABS_PAGE)} onKeyDown={openList} onChange={event => event.target.value === MANAGE ? onManage() : onLab(event.target.value)}>
      {!lab && <option value="" disabled>{t("No lab selected")}</option>}
      {labs.map(item => <option key={item.labId} value={item.labId}>{labs.filter(other => labLabel(other) === labLabel(item)).length > 1 ? `${labLabel(item)} (${item.labId})` : labLabel(item)}</option>)}
      <option value={MANAGE}>{labs.length > 0 ? t("Add or manage labs…") : t("Add your lab…")}</option>
    </select>
    <Icon name="chevron" size={13} />
  </label>;
}
