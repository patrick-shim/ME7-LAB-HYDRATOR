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
  if (item.state === "failed") return "Try again";
  if (item.state !== "missing" || item.needed || isNetwork(item) || item.id === "location") return null;
  return item.id === "powershell" && !mac ? "Install (asks for approval)" : "Install";
}

/** Rows the app works without but which are not right (for example updates). */
export function warnings(items: ComputerItem[]): ComputerItem[] {
  return items.filter(item => !item.needed && item.state === "failed");
}

/** One sentence for the top of the check. */
export function headline(items: ComputerItem[], running: "check" | "repair" | null): string {
  if (running) {
    const now = items.find(item => item.state === "installing" || item.state === "verifying") ?? items.find(isWorking);
    if (running === "repair") return now ? `Fixing: ${now.label}…` : "Fixing what is missing…";
    return now ? `Checking: ${now.label}…` : "Checking this computer…";
  }
  if (!items.length) return "Not checked yet.";
  const needs = blockers(items);
  if (needs.length === 0) return warnings(items).length ? "This computer is ready. One thing works less well; see below." : "This computer is ready.";
  if (needs.some(item => item.state === "failed")) return needs.length === 1 ? `Not ready: ${needs[0].label} needs attention.` : `Not ready: ${needs.length} things need attention.`;
  return needs.length === 1 ? `One thing to add: ${needs[0].label}.` : `${needs.length} things to add. Fix everything adds them.`;
}

/** The sidebar's one-word status. */
export function sidebarStatus(items: ComputerItem[], running: boolean): { tone: "ok" | "work" | "turn" | "bad" | "idle"; text: string } {
  if (running) return { tone: "work", text: "Checking…" };
  if (!items.length) return { tone: "idle", text: "Not checked" };
  const needs = blockers(items);
  if (!needs.length) return { tone: "ok", text: "Ready" };
  return needs.some(item => item.state === "failed") ? { tone: "bad", text: "Needs attention" } : { tone: "turn", text: `${needs.length} to add` };
}

/** The log line a settled row adds to the terminal. */
export function settledLine(item: ComputerItem): { level: "done" | "turn" | "error" | "info"; text: string } | null {
  if (item.state === "ready") return { level: "done", text: `${item.label}: ${item.detail || "ready"}` };
  if (item.state === "missing") return { level: "turn", text: `${item.label}: ${item.detail || "missing"}` };
  if (item.state === "failed") return { level: item.needed ? "error" : "turn", text: `${item.label}: ${item.detail || "failed"}` };
  return null;
}
