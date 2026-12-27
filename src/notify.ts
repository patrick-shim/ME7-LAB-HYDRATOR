import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";
import { PRODUCT_NAME } from "./copy/taglines";
import { desktop } from "./ui";

/** Asks once whether the app may notify: when a long run starts, not when it ends and nobody is looking. */
export async function askToNotify(): Promise<void> {
  if (!desktop) return;
  try { if (!await isPermissionGranted()) await requestPermission(); } catch { /* A run never waits on this. */ }
}

/** A notification of the system, when you allowed them; the window always says the same. */
export function notify(body: string, about?: string) {
  if (!desktop) return;
  isPermissionGranted().then(granted => {
    if (granted) sendNotification({ title: about ? `${PRODUCT_NAME}: ${about}` : PRODUCT_NAME, body });
  }).catch(() => {});
}

/** The same while the app's window is not in front, and its taskbar button (on a Mac, its Dock icon) asks for you too. In front, the window says it. */
export async function notifyAway(body: string, about?: string): Promise<void> {
  if (!desktop) return;
  const app = getCurrentWindow();
  if (await app.isFocused().catch(() => false)) return;
  notify(body, about);
  app.requestUserAttention(UserAttentionType.Informational).catch(() => {});
}
