/** What the window itself remembers on this computer. A private window keeps nothing, which is fine. */
type Remembered = "theme" | "lastLab" | `rebuildSeen.${string}` | `huntingDone.${string}` | `exposure.${string}`;

/** The saved value; up to 1.0.61 it was saved under the app's earlier name. */
export function recall(what: Remembered): string | null {
  try { return localStorage.getItem(`me7lab.${what}`) ?? localStorage.getItem(`e7lab.${what}`); } catch { return null; }
}

/** Forgets what is remembered under `before` for every name `gone` picks. */
export function forgetWhere(before: string, gone: (name: string) => boolean): void {
  try {
    const start = `me7lab.${before}`;
    for (const key of Object.keys(localStorage)) if (key.startsWith(start) && gone(key.slice(start.length))) localStorage.removeItem(key);
  } catch { /* private window */ }
}

export function remember(what: Remembered, value: string | null): void {
  try {
    localStorage.removeItem(`e7lab.${what}`);
    if (value) localStorage.setItem(`me7lab.${what}`, value); else localStorage.removeItem(`me7lab.${what}`);
  } catch { /* private window */ }
}
