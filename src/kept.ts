/** What a page last read or checked, kept while the app is open, so it is there when you come back to the page. */

import { useCallback, useState } from "react";

export interface KeptValue<T> { value: T; /** When it was read. */ at: number }

const kept = new Map<string, KeptValue<unknown>>();

export function recallRead<T>(key: string, maxAgeMs = Infinity, now = Date.now()): KeptValue<T> | null {
  const found = kept.get(key) as KeptValue<T> | undefined;
  return found && now - found.at < maxAgeMs ? found : null;
}

export function keepRead<T>(key: string, value: T | null, now = Date.now()): void {
  if (value === null) kept.delete(key); else kept.set(key, { value, at: now });
}

/** Another sign-in may read something else: nothing of the last one stays. */
export function dropReads(): void { kept.clear(); }

/** A state under `key` that outlives the page; an answer that comes after you left is kept too. */
export function useKept<T>(key: string): [KeptValue<T> | null, (value: T | null) => void] {
  const [, draw] = useState(0);
  const set = useCallback((value: T | null) => { keepRead(key, value); draw(count => count + 1); }, [key]);
  return [recallRead<T>(key), set];
}
