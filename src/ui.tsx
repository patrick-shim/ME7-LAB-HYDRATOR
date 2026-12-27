import { useCallback, useEffect, useState, type ComponentType, type CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import { dateLocale, t, tx } from "./i18n";
import {
  Add20Regular, ArrowRight20Regular, ArrowSync20Regular, ArrowUndo20Regular, Bot20Regular, BotSparkle20Regular, Broom20Regular,
  Certificate20Regular, CheckmarkCircle20Regular, ChevronRight20Regular, Clock20Regular, Cloud20Regular, Copy20Regular, Delete20Regular,
  Desktop20Regular, DismissCircle20Regular, DocumentLock20Regular, FolderZip20Regular, Globe20Regular, Grid20Regular, HandRight20Regular,
  History20Regular, Hourglass20Regular, Info20Regular, Key20Regular, Layer20Regular, LockClosed20Regular, Money20Regular, Open20Regular,
  People20Regular, PlugConnected20Regular, Play20Regular, Power20Regular, Pulse20Regular, QuestionCircle20Regular, Rocket20Regular,
  Search20Regular, Settings20Regular, ShieldCheckmark20Regular, ShieldTask20Regular, SignOut20Regular, Sparkle20Regular, TargetArrow20Regular, Warning20Regular,
  WeatherMoon20Regular, WeatherSunny20Regular, WindowConsole20Regular, Person20Regular,
} from "@fluentui/react-icons";

/** Fluent UI System Icons (MIT), Microsoft's own interface icon family. */
const GLYPHS = {
  shield: ShieldCheckmark20Regular, grid: Grid20Regular, device: Desktop20Regular, agent: Bot20Regular, search: Search20Regular,
  lock: LockClosed20Regular, arrow: ArrowRight20Regular, check: CheckmarkCircle20Regular, cross: DismissCircle20Regular, info: Info20Regular,
  key: Key20Regular, cloud: Cloud20Regular, clock: Clock20Regular, refresh: ArrowSync20Regular, external: Open20Regular, logout: SignOut20Regular,
  chevron: ChevronRight20Regular, license: Certificate20Regular, connector: PlugConnected20Regular, billing: Money20Regular,
  help: QuestionCircle20Regular, layers: Layer20Regular, play: Play20Regular, power: Power20Regular, trash: Delete20Regular, user: Person20Regular,
  hand: HandRight20Regular, plus: Add20Regular, sparkle: Sparkle20Regular, agents: BotSparkle20Regular, globe: Globe20Regular,
  pulse: Pulse20Regular, data: DocumentLock20Regular, defender: ShieldTask20Regular, people: People20Regular, broom: Broom20Regular,
  history: History20Regular, copy: Copy20Regular, moon: WeatherMoon20Regular, sun: WeatherSunny20Regular, warning: Warning20Regular,
  hourglass: Hourglass20Regular, terminal: WindowConsole20Regular, rocket: Rocket20Regular, undo: ArrowUndo20Regular, zip: FolderZip20Regular,
  settings: Settings20Regular, hunt: TargetArrow20Regular,
} satisfies Record<string, ComponentType<{ className?: string; style?: CSSProperties }>>;

export type IconName = keyof typeof GLYPHS;

export const desktop = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function openLink(url: string): Promise<void> {
  if (desktop) await invoke("open_external", { url });
  else if (url.startsWith("https://")) window.open(url, "_blank", "noopener,noreferrer");
}

export function Icon({ name, size = 18, spin = false }: { name: IconName; size?: number; spin?: boolean }) {
  const Glyph = GLYPHS[name];
  return <Glyph aria-hidden="true" className={spin ? "glyph spinner" : "glyph"} style={{ width: size, height: size }} />;
}

/** Copies text; false when this computer refused (no clipboard, or a locked-down webview). */
export async function copyText(text: string): Promise<boolean> {
  if (!navigator.clipboard) return false;
  try { await navigator.clipboard.writeText(text); return true; } catch { return false; }
}

/**
 * Copy buttons: which one just copied (its label says so for a moment), and
 * which one this computer refused (said until the next copy). `write` copies
 * and answers whether it could.
 */
export function useCopy(write: (text: string) => Promise<boolean> = copyText): { copied: string | null; refused: string | null; copy: (key: string, text: string) => Promise<void> } {
  const [last, setLast] = useState<{ key: string; ok: boolean } | null>(null);
  useEffect(() => {
    if (!last?.ok) return;
    const timer = window.setTimeout(() => setLast(null), 1500);
    return () => window.clearTimeout(timer);
  }, [last]);
  const copy = useCallback(async (key: string, text: string) => { setLast({ key, ok: await write(text) }); }, [write]);
  return { copied: last?.ok ? last.key : null, refused: last && !last.ok ? last.key : null, copy };
}

/**
 * An error to show at once: the engine's message in the window's language.
 * One that is kept (a state drawn later) is kept with [`engineError`] and
 * translated with tx() where it is drawn, so it follows a change of language.
 */
export function errorText(value: unknown): string {
  return value instanceof Error ? tx(value.message) : typeof value === "string" ? tx(value) : t("This did not work, and the app got no reason for it. Try again. If it happens again, choose Save diagnostics on Hydrate and send the file to whoever helps you.");
}

/**
 * An error as the engine wrote it, in English. What a run ended with is kept
 * this way: the window reads it for what happened (your own Stop, another
 * computer, a lost sign-in) and translates it where it is shown. An error
 * that carries no text gets the window's own sentence.
 */
export function engineError(value: unknown): string {
  return value instanceof Error ? value.message : typeof value === "string" ? value : t("This did not work, and the app got no reason for it. Try again. If it happens again, choose Save diagnostics on Hydrate and send the file to whoever helps you.");
}

export function readableDate(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString(dateLocale(), { dateStyle: "medium", timeStyle: "short" });
}
