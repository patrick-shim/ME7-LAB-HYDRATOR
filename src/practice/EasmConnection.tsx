import { Row, StateChip } from "../components/Practice";
import { t } from "../i18n";
import type { EasmConnection } from "../types";
import type { PracticeState } from "./states";

/** What the last check in Defender said: it holds something from EASM, nothing yet, or nobody asked. */
export type EasmData = "there" | "none" | "unknown";

function connectionState(easm: EasmConnection | null, data: EasmData): PracticeState {
  if (!easm) return { tone: "off", text: t("Off in Lab options") };
  if (!easm.built) return { tone: "turn", text: t("Not built yet") };
  if (data === "there") return { tone: "ok", text: t("Connected") };
  if (!easm.connected) return { tone: "turn", text: t("Not connected yet") };
  return data === "none" ? { tone: "turn", text: t("No data yet") } : { tone: "ok", text: t("Connected") };
}

/** Whether Defender EASM's finds reach Defender hunting: a step of Hydrate connects the two. */
export function EasmConnectionRow({ easm, data, cases, onOptions, onHydrate }: {
  easm: EasmConnection | null; data: EasmData; cases: string; onOptions: () => void; onHydrate: () => void;
}) {
  const text = easm ? t("Case {cases} needs what Defender EASM found. A step of Hydrate connects it to Exposure Management; the first data can take up to 32 hours.", { cases })
    : t("With Defender EASM on, there is one more case: the lab as the internet sees it.");
  return <Row title={t("Defender EASM in Exposure Management")} text={text}>
    <StateChip state={connectionState(easm, data)} />
    {!easm ? <button className="button small" onClick={onOptions}>{t("Open Lab options")}</button>
      : data !== "there" && !(easm.built && easm.connected) && <button className="button small" onClick={onHydrate}>{t("Open Hydrate")}</button>}
  </Row>;
}
