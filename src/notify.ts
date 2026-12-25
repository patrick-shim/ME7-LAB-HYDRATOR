import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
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
