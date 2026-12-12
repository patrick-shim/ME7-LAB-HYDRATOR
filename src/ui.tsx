import type { ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";

export type IconName = "shield" | "grid" | "device" | "agent" | "search" | "lock" | "arrow" | "check" | "cross" | "info" | "key" | "cloud" | "clock" | "refresh" | "external" | "logout" | "chevron" | "license" | "connector" | "billing" | "help" | "layers" | "play" | "power" | "trash" | "user" | "hand" | "plus";

export const desktop = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function openLink(url: string): Promise<void> {
  if (desktop) await invoke("open_external", { url });
  else if (url.startsWith("https://")) window.open(url, "_blank", "noopener,noreferrer");
}

export function Icon({ name, size = 18, spin = false }: { name: IconName; size?: number; spin?: boolean }) {
  const paths: Record<IconName, ReactNode> = {
    shield: <><path d="M12 3 4.5 6v6c0 4.5 7.5 9 7.5 9s7.5-4.5 7.5-9V6L12 3Z" /><path d="m8.5 12 2.3 2.4 4.7-4.8" /></>,
    grid: <><rect x="3.5" y="3.5" width="6" height="6" rx="1" /><rect x="14.5" y="3.5" width="6" height="6" rx="1" /><rect x="3.5" y="14.5" width="6" height="6" rx="1" /><rect x="14.5" y="14.5" width="6" height="6" rx="1" /></>,
    device: <><rect x="3" y="4" width="18" height="13" rx="2" /><path d="M8 21h8M12 17v4" /></>,
    agent: <><rect x="5" y="7" width="14" height="13" rx="3" /><path d="M12 3v4M9 12h.01M15 12h.01M9 16h6M2 11v5M22 11v5" /></>,
    search: <><circle cx="10.5" cy="10.5" r="6.5" /><path d="m16 16 5 5M8 10.5h5M10.5 8v5" /></>,
    lock: <><rect x="5" y="10" width="14" height="11" rx="2" /><path d="M8 10V7a4 4 0 0 1 8 0v3M12 14v3" /></>,
    arrow: <><path d="M4 12h16m-6-6 6 6-6 6" /></>,
    check: <><circle cx="12" cy="12" r="9" /><path d="m8 12 2.5 2.5L16 9" /></>,
    cross: <><circle cx="12" cy="12" r="9" /><path d="m9 9 6 6m0-6-6 6" /></>,
    info: <><circle cx="12" cy="12" r="9" /><path d="M12 11v6M12 7h.01" /></>,
    key: <><circle cx="8" cy="9" r="5" /><path d="m12 13 8 8m-5-5 3-3m0 6 3-3" /></>,
    cloud: <><path d="M6 18a4 4 0 1 1 0-8 6 6 0 0 1 11.6-1.8A5 5 0 0 1 18 18H6Z" /></>,
    clock: <><circle cx="12" cy="12" r="9" /><path d="M12 7v5l3 2" /></>,
    refresh: <><path d="M20 7v5h-5M4 17v-5h5" /><path d="M6.1 6.1A8 8 0 0 1 20 12M4 12a8 8 0 0 0 13.9 5.9" /></>,
    external: <><path d="M14 3h7v7M21 3l-11 11M10 4H5a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h13a2 2 0 0 0 2-2v-5" /></>,
    logout: <><path d="M9 4H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h4M9 12h12m-4-4 4 4-4 4" /></>,
    chevron: <path d="m9 5 7 7-7 7" />,
    license: <><rect x="4" y="3" width="16" height="18" rx="2" /><path d="M8 7h8M8 11h5m-4 5 2 2 4-4" /></>,
    connector: <><path d="M8 3v5M16 3v5M5 8h14v3a7 7 0 0 1-14 0V8ZM12 18v3" /></>,
    billing: <><rect x="3" y="5" width="18" height="14" rx="2" /><path d="M3 10h18M7 15h3" /></>,
    help: <><circle cx="12" cy="12" r="9" /><path d="M9.5 8a2.7 2.7 0 0 1 5.2 1c0 2-2.7 2-2.7 4M12 17h.01" /></>,
    layers: <><path d="m12 3 9 5-9 5-9-5 9-5Zm-9 9 9 5 9-5M3 16l9 5 9-5" /></>,
    play: <><circle cx="12" cy="12" r="9" /><path d="m10 8.5 5 3.5-5 3.5v-7Z" /></>,
    power: <><path d="M12 3v8M7.1 6.1a8 8 0 1 0 9.8 0" /></>,
    trash: <><path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6" /></>,
    user: <><circle cx="12" cy="8" r="4" /><path d="M4 21a8 8 0 0 1 16 0" /></>,
    hand: <><path d="M8 13V5.5a1.5 1.5 0 0 1 3 0V11m0-6.5a1.5 1.5 0 0 1 3 0V11m0-5a1.5 1.5 0 0 1 3 0v7c0 4-2.7 8-7 8-3 0-4.4-1.5-6-4l-2-3.4a1.6 1.6 0 0 1 2.7-1.6L8 15" /></>,
    plus: <><path d="M12 5v14M5 12h14" /></>,
  };
  return <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" className={spin ? "spinner" : undefined}>{paths[name]}</svg>;
}

export function errorText(value: unknown): string {
  return value instanceof Error ? value.message : typeof value === "string" ? value : "The request could not be completed. Please try again.";
}

export function readableDate(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}