import { useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { desktop } from "./ui";

/** Subscribes to a backend event for the life of the component. */
export function useEvent<T>(name: string, handler: (payload: T) => void) {
  useEffect(() => {
    if (!desktop) return;
    let stop: (() => void) | undefined;
    let cancelled = false;
    listen<T>(name, event => handler(event.payload)).then(unlisten => {
      if (cancelled) unlisten(); else stop = unlisten;
    });
    return () => { cancelled = true; stop?.(); };
  }, [name, handler]);
}
