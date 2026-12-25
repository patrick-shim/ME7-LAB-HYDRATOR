import { invoke } from "@tauri-apps/api/core";
import { useEffect } from "react";
import { desktop } from "./ui";
import type { ThreatArticleLook } from "./types";

/** Soon after sign-in, but not in the middle of it. */
const FIRST_LOOK = 60_000;
const EVERY_HOUR = 60 * 60_000;

/**
 * Lab option New threat articles: while the window is open and signed in, the
 * engine looks every hour for a new article and starts Perception's playbook
 * on it when it is due. `onStart` hears of each start, also of one that
 * brought no session (the run may be under way, and is billed). A look that
 * failed is in the activity log, and the next hour looks again.
 */
export function useThreatArticles(labId: string | null, onStart: (labId: string, look: ThreatArticleLook) => void) {
  useEffect(() => {
    if (!desktop || !labId) return;
    const look = () => invoke<ThreatArticleLook>("threat_article_look", { labId }).then(seen => { if (seen.sessionId || seen.problem) onStart(labId, seen); }).catch(() => {});
    const first = window.setTimeout(look, FIRST_LOOK);
    const hourly = window.setInterval(look, EVERY_HOUR);
    return () => { window.clearTimeout(first); window.clearInterval(hourly); };
  }, [labId, onStart]);
}

/** The run's page in the Defender portal. */
export const sessionPage = (sessionId: string) => `https://security.microsoft.com/perception/session/${encodeURIComponent(sessionId)}`;
