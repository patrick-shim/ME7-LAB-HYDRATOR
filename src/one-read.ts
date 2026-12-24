import { useEffect, useRef } from "react";

/** Asks for a read; a timer passes `ifIdle`, which starts none beside a running one. */
export type Read = (ifIdle?: boolean) => Promise<void>;

/**
 * Runs `read` one at a time, so a slow answer is not asked for again beside
 * itself. Asked for while one runs, it reads once more after it, because what
 * the running one brings may be from before.
 */
export function oneRead(read: () => Promise<void>, stopped: () => boolean = () => false): Read {
  let running: Promise<void> | null = null;
  let again = false;
  const all = async () => {
    do { again = false; await read(); } while (again && !stopped());
  };
  return (ifIdle = false) => {
    if (running && !ifIdle) again = true;
    running ??= all().finally(() => { running = null; });
    return running;
  };
}

/** [`oneRead`] for a page: always with its newest `read`, and no more once the page is gone. */
export function useOneRead(read: () => Promise<void>): Read {
  const latest = useRef(read);
  latest.current = read;
  const gone = useRef(false);
  useEffect(() => { gone.current = false; return () => { gone.current = true; }; }, []);
  const one = useRef<Read | null>(null);
  one.current ??= oneRead(() => latest.current(), () => gone.current);
  return one.current;
}
