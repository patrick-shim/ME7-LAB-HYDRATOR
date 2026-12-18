import type { CSSProperties } from "react";
import { AREA_BRAND, BrandIcon } from "../brand/icons";
import type { AreaProgress, AreaState } from "../journey";
import { t } from "../i18n";
import { Icon } from "../ui";

const stateText = (state: AreaState): string => ({
  done: t("in place"), active: t("being built now"), microsoft: t("waiting on Microsoft"), turn: t("needs you"), failed: t("stopped"),
  partial: t("partly in place"), todo: t("not started"), idle: "",
})[state];

/**
 * The lab as one journey, Identity to iSOC. Live: each node fills with its
 * area's progress, flows while it is being built, breathes while Microsoft
 * works, beckons when it needs you. Showcase: every node lit, for the Labs page.
 */
export function JourneyRail({ areas, mode = "live", onSelect }: {
  areas: AreaProgress[];
  mode?: "live" | "showcase";
  onSelect?: (area: AreaProgress) => void;
}) {
  return <nav className={`journey journey-${mode}`} aria-label={t("The lab, from identity to iSOC")}>
    <ol>
      {areas.map((item, index) => {
        const { area, state, done, total } = item;
        const next = areas[index + 1];
        const fraction = mode === "showcase" ? 1 : total ? done / total : 0;
        const brand = AREA_BRAND[area.id];
        const linkState = mode === "showcase" || state === "done" ? "lit" : next && ["active", "microsoft"].includes(next.state) ? "flow" : "";
        const style = { "--c": `var(--j-${area.id})`, "--c2": next ? `var(--j-${next.area.id})` : `var(--j-${area.id})`, "--i": index } as CSSProperties;
        const spoken = mode === "showcase" ? `${t(area.name)}: ${t(area.phrase)}`
          : area.id === "isoc" ? `iSOC: ${state === "done" ? t("lit") : t("lights up when Signals, Defender and Perception are in place")}`
          : t("{area}: {done} of {total} steps, {state}", { area: t(area.name), done, total, state: stateText(state) });
        const content = <>
          <span className="jn-node">
            <svg className="jn-ring" viewBox="0 0 48 48" aria-hidden="true">
              <circle className="jn-track" cx="24" cy="24" r="21" />
              <circle className="jn-fill" cx="24" cy="24" r="21" pathLength={100} strokeDasharray={`${Math.round(fraction * 100)} 100`} />
            </svg>
            <span className="jn-icon">{brand ? <BrandIcon name={brand} size={22} /> : <Icon name="sparkle" size={22} />}</span>
            {state === "failed" && <span className="jn-badge" aria-hidden="true">!</span>}
          </span>
          <span className="jn-name">{t(area.name)}</span>
          <span className="jn-phrase">{t(area.phrase)}</span>
          {mode === "live" && <span className="jn-count">{area.id === "isoc" ? (state === "done" ? t("Lit") : t("Lights up last")) : t("{done} of {total}", { done, total })}</span>}
        </>;
        return <li key={area.id} className={`jn s-${state}`} style={style}>
          {onSelect
            ? <button type="button" className="jn-hit" onClick={() => onSelect(item)} aria-label={spoken} title={t(area.covers)}>{content}</button>
            : <div className="jn-hit" role="img" aria-label={spoken}>{content}</div>}
          {next && <span className={`jn-link ${linkState}`} aria-hidden="true" />}
        </li>;
      })}
    </ol>
  </nav>;
}
