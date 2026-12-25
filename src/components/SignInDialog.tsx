import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isPermissionGranted, sendNotification } from "@tauri-apps/plugin-notification";
import { useEvent } from "../events";
import { t, tx } from "../i18n";
import type { SignInNow, WaitingSignIn } from "../types";
import { Icon, desktop, engineError } from "../ui";
import { PRODUCT_NAME } from "../copy/taglines";

/** Still not signed in by then: Windows or the Mac says so too, for a person in another app. */
const REMIND_AFTER_MS = 30_000;

/** The newest of what the window knows and what it is told: events can arrive late. */
export function newer(known: SignInNow, told: SignInNow | null): SignInNow {
  return told && told.change > known.change ? told : known;
}

/** The browser sign-in the app waits for now, whichever page or command started it. */
export function useSignInWait(): WaitingSignIn | null {
  const [now, setNow] = useState<SignInNow>({ change: -1, waiting: null });
  const take = useCallback((told: SignInNow | null) => setNow(known => newer(known, told)), []);
  useEvent<SignInNow>("sign-in-waiting", take);
  // Events can be missed (a window reload): read at start, and every 5 s while one is shown.
  const shown = !!now.waiting;
  useEffect(() => {
    if (!desktop) return;
    const read = () => { invoke<SignInNow | null>("waiting_sign_in").then(take).catch(() => {}); };
    read();
    if (!shown) return;
    const timer = window.setInterval(read, 5000);
    return () => window.clearInterval(timer);
  }, [shown, take]);
  return now.waiting;
}

/** The time left as m:ss. */
export function timeLeft(endsAt: number, now: number): string {
  const seconds = Math.max(0, Math.ceil((endsAt - now) / 1000));
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

/** Where to look for the sign-in window. */
export function whereItOpened(profile: string | null): string {
  if (profile === "inprivate") return t("It opened in a Microsoft Edge InPrivate window.");
  return profile ? t("It opened in Microsoft Edge, in the profile {profile}.", { profile }) : t("It opened in your default browser.");
}

/** Which account to sign in with, and why Microsoft asks. */
function whichAccount(purpose: WaitingSignIn["purpose"]): string {
  switch (purpose.kind) {
    case "setup": return t("Use a Global Administrator account of the lab tenant.");
    case "connect": return t("Use the account that set up this tenant.");
    case "access": return t("Microsoft asks for it (extra verification, or the sign-in ended). Use the same account.");
  }
}

/** Over every page while a browser sign-in waits. A sign-in has one window: the
 *  button brings it to the front, and opens it again only once it was closed. */
export function SignInDialog({ waiting }: { waiting: WaitingSignIn }) {
  const { id, purpose, window: seen } = waiting;
  const closed = seen === "closed";
  const [cancelling, setCancelling] = useState(false);
  // Said here: the page behind this message cannot be seen.
  const [problem, setProblem] = useState<string | null>(null);
  const show = () => { setProblem(null); invoke("show_sign_in", { id }).catch(why => setProblem(engineError(why))); };
  const cancel = () => { setProblem(null); setCancelling(true); invoke("cancel_waiting_sign_in", { id }).catch(why => { setCancelling(false); setProblem(engineError(why)); }); };
  const dialog = useRef<HTMLDialogElement | null>(null);
  // Enter shows the sign-in; it never cancels it.
  const again = useRef<HTMLButtonElement | null>(null);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const element = dialog.current;
    const opener = document.activeElement as HTMLElement | null;
    if (element && !element.open) element.showModal?.();
    again.current?.focus();
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => { window.clearInterval(timer); opener?.focus?.(); };
  }, []);
  useEffect(() => {
    const timer = window.setTimeout(() => {
      isPermissionGranted().then(granted => {
        if (granted) sendNotification({ title: PRODUCT_NAME, body: t("Your Microsoft sign-in is waiting. Sign in in the browser window to go on.") });
      }).catch(() => {});
    }, REMIND_AFTER_MS);
    return () => window.clearTimeout(timer);
  }, [waiting.endsAt]);

  return <dialog ref={dialog} className="cost-dialog tenant-dialog" aria-labelledby="sign-in-title" aria-describedby="sign-in-where" onCancel={event => { event.preventDefault(); if (!cancelling) cancel(); }}>
    <div className="cost-head"><span className="cost-icon"><Icon name="key" size={22} /></span>
      <h2 id="sign-in-title">{purpose.kind === "access" ? t("Sign in for {name} in the browser", { name: tx(purpose.name) }) : t("Sign in to Microsoft in the browser")}</h2></div>
    <p id="sign-in-where">{closed
      ? <><strong>{t("The sign-in window was closed.")}</strong> {t("Open it again to go on.")}</>
      : <><strong>{whereItOpened(waiting.profile)}</strong> {seen === "unknown" ? t("If you do not see it, look behind this window or choose Open sign-in again.") : t("Go on in that window.")}</>}</p>
    <p>{whichAccount(purpose)}</p>
    {problem && <p role="alert" className="notice error"><Icon name="warning" size={17} /><span>{tx(problem)}</span></p>}
    <p className="field-hint">{t("The app goes on by itself once you have signed in. Time left: {time}", { time: timeLeft(waiting.endsAt, now) })}</p>
    <div className="dialog-actions">
      <button className="button" onClick={cancel} disabled={cancelling}>{t("Cancel sign-in")}</button>
      <button ref={again} className={`button${closed ? " primary" : ""}`} onClick={show}><Icon name="external" size={15} />{closed || seen === "unknown" ? t("Open sign-in again") : t("Show the sign-in window")}</button>
    </div>
  </dialog>;
}
