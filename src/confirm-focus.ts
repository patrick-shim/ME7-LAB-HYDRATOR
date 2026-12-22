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
 * Whether a confirmation is open: true or false, or what it asks about (a
 * lab's id) where one confirmation can move from one item to another while
 * it is open.
 */
export type ConfirmOpen = boolean | string | null;

/**
 * Where the focus goes when a confirmation's state changes: to the question
 * when it opens, and also when it moves to another item (the control pressed
 * there was replaced by the question, as the first one was); back to what
 * opened it when it closes.
 */
export function focusMove(was: ConfirmOpen, now: ConfirmOpen): "question" | "back" | null {
  if (now) return now === was ? null : "question";
  return was ? "back" : null;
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
 * Where the question can move to another item while it is open (Forget on
 * another lab's card), pass that item's id as `open`: focus follows it.
 */
export function useConfirmFocus<T extends HTMLElement>(open: ConfirmOpen, returnTo?: RefObject<HTMLElement | null>): RefObject<T | null> {
  const box = useRef<T | null>(null);
  const opener = useRef<HTMLElement | null>(null);
  const was = useRef<ConfirmOpen>(false);
  useEffect(() => {
    const move = focusMove(was.current, open);
    if (move === "question") {
      opener.current = lastPressed;
      box.current?.focus();
    } else if (move === "back") {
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
