import { t, tx } from "./i18n";
import type { ComputerItem } from "./types";

const WORKING: ComputerItem["state"][] = ["checking", "installing", "verifying"];

export function isWorking(item: ComputerItem): boolean {
  return WORKING.includes(item.state);
}

/** Replaces the row with the same id, or adds it at the end. */
export function mergeItem(items: ComputerItem[], item: ComputerItem): ComputerItem[] {
  return items.some(row => row.id === item.id) ? items.map(row => (row.id === item.id ? item : row)) : [...items, item];
}

export function isNetwork(item: ComputerItem): boolean {
  return item.id.startsWith("net:");
}

/** Settled rows out of all rows that count (skipped rows do not). */
export function progress(items: ComputerItem[]): { settled: number; total: number; percent: number } {
  const counted = items.filter(item => item.state !== "skipped");
  const settled = counted.filter(item => !isWorking(item)).length;
  return { settled, total: counted.length, percent: counted.length ? Math.round((settled / counted.length) * 100) : 0 };
}

/** What needs the user: needed rows that are missing or failed. */
export function blockers(items: ComputerItem[]): ComputerItem[] {
  return items.filter(item => item.needed && (item.state === "missing" || item.state === "failed"));
}

/** Optional software Fix everything can still add (PowerShell 7, its modules). */
export function extras(items: ComputerItem[]): ComputerItem[] {
  return items.filter(item => !item.needed && !isNetwork(item) && item.id !== "location" && (item.state === "missing" || item.state === "failed"));
}

/**
 * What Fix everything adds: needed rows that are missing or failed, and the
 * optional extras, except PowerShell 7 on Windows: optional there, and its
 * install asks for administrator approval, so only its own row's Install
 * button adds it.
 */
export function fixAll(items: ComputerItem[], mac: boolean): ComputerItem[] {
  return [...blockers(items).filter(item => !isNetwork(item)), ...extras(items).filter(item => mac || item.id !== "powershell")];
}

/** The button a row offers: Install for optional software not there yet, Try again after a failure. */
export function rowAction(item: ComputerItem, mac: boolean): string | null {
  if (item.state === "failed") return t("Try again");
  if (item.state !== "missing" || item.needed || isNetwork(item) || item.id === "location") return null;
  return item.id === "powershell" && !mac ? t("Install (asks for approval)") : t("Install");
}

/** Rows the app works without but which are not right (for example updates). */
export function warnings(items: ComputerItem[]): ComputerItem[] {
  return items.filter(item => !item.needed && item.state === "failed");
}

/** One sentence for the top of the check. */
export function headline(items: ComputerItem[], running: "check" | "repair" | null): string {
  if (running) {
    const now = items.find(item => item.state === "installing" || item.state === "verifying") ?? items.find(isWorking);
    if (running === "repair") return now ? t("Fixing: {item}…", { item: tx(now.label) }) : t("Fixing what is missing…");
    return now ? t("Checking: {item}…", { item: tx(now.label) }) : t("Checking this computer…");
  }
  if (!items.length) return t("Not checked yet.");
  const needs = blockers(items);
  if (needs.length === 0) return warnings(items).length ? t("This computer is ready. One thing works less well; see below.") : t("This computer is ready.");
  if (needs.some(item => item.state === "failed")) return needs.length === 1 ? t("Not ready: {item} needs attention.", { item: tx(needs[0].label) }) : t("Not ready: {count} things need attention.", { count: needs.length });
  return needs.length === 1 ? t("One thing to add: {item}.", { item: tx(needs[0].label) }) : t("{count} things to add. Fix everything adds them.", { count: needs.length });
}

/** Whether something this computer needs is missing or failed: the menu marks Readiness. */
export function computerNeedsYou(items: ComputerItem[], running: boolean): boolean {
  return !running && blockers(items).length > 0;
}

/** The check in a word or two, for Readiness. */
export function computerStatus(items: ComputerItem[], running: boolean): { tone: "ok" | "work" | "turn" | "bad" | "idle"; text: string } {
  if (running) return { tone: "work", text: t("Checking…") };
  if (!items.length) return { tone: "idle", text: t("Not checked") };
  const needs = blockers(items);
  if (!needs.length) return { tone: "ok", text: t("Ready") };
  return needs.some(item => item.state === "failed") ? { tone: "bad", text: t("Needs attention") } : { tone: "turn", text: t("{count} to add", { count: needs.length }) };
}

/** The log line a settled row adds to the terminal. */
export function settledLine(item: ComputerItem): { level: "done" | "turn" | "error" | "info"; text: string } | null {
  if (item.state === "ready") return { level: "done", text: `${tx(item.label)}: ${item.detail ? tx(item.detail) : t("ready")}` };
  if (item.state === "missing") return { level: "turn", text: `${tx(item.label)}: ${item.detail ? tx(item.detail) : t("missing")}` };
  if (item.state === "failed") return { level: item.needed ? "error" : "turn", text: `${tx(item.label)}: ${item.detail ? tx(item.detail) : t("failed")}` };
  return null;
}
