import { useEffect, useRef, type RefObject } from "react";

// The control pressed last: what opened an inline confirmation. Read when
// the confirmation opens, because the control itself is disabled or replaced
// by then and no longer holds the focus.
let lastPressed: HTMLElement | null = null;
if (typeof document !== "undefined") {
  document.addEventListener("click", event => {
    lastPressed = event.target instanceof Element ? event.target.closest<HTMLElement>("button, a[href], [role='button']") : null;
  }, true);
}

/**
 * Keyboard focus for a confirmation shown in the page (not a dialog window).
 * When it opens, focus moves to the confirmation itself, so a keyboard or
 * screen-reader user lands on the question (and hears its label) instead of
 * at the top of the page; Tab then reaches its buttons. It is the box that is
 * focused, not the confirming button: a second Enter must never confirm.
 * When it closes, focus goes back to the control that opened it, or to
 * `returnTo` when that control was replaced.
 *
 * Give the returned ref to the confirmation's element, with tabIndex={-1}.
 */
export function useConfirmFocus<T extends HTMLElement>(open: boolean, returnTo?: RefObject<HTMLElement | null>): RefObject<T | null> {
  const box = useRef<T | null>(null);
  const opener = useRef<HTMLElement | null>(null);
  const was = useRef(false);
  useEffect(() => {
    if (open && !was.current) {
      opener.current = lastPressed;
      box.current?.focus();
    } else if (!open && was.current) {
      // Disabled (the work started) or gone: nothing to go back to.
      const usable = (element: HTMLElement | null | undefined) => !!element && element.isConnected && !(element as HTMLButtonElement).disabled;
      const back = usable(opener.current) ? opener.current : usable(returnTo?.current) ? returnTo?.current : null;
      back?.focus();
      opener.current = null;
    }
    was.current = open;
  }, [open, returnTo]);
  return box;
}
