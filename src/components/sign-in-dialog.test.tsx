import { afterEach, describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { SignInDialog, newer, timeLeft, whereItOpened } from "./SignInDialog";
import type { WaitingSignIn } from "../types";
import { setLang, t } from "../i18n";

const show = (purpose: WaitingSignIn["purpose"], window: WaitingSignIn["window"] = "open") => renderToStaticMarkup(<SignInDialog waiting={{ id: 1, endsAt: Date.now() + 300_000, profile: "Lab", purpose, window }} />);

describe("a browser sign-in the app waits for", () => {
  afterEach(() => setLang("en"));

  it("says where the sign-in opened, how to see it and how to stop", () => {
    const html = show({ kind: "setup" });
    expect(html).toContain("in the profile Lab");
    expect(html).toContain("Go on in that window");
    expect(html).toContain("Use a Global Administrator account");
    expect(html).toContain("Show the sign-in window");
    expect(html).toContain("Cancel sign-in");
    expect(whereItOpened("inprivate")).toContain("InPrivate");
    expect(whereItOpened(null)).toContain("default browser");
  });

  it("offers to open the sign-in again only when its window was closed or cannot be seen", () => {
    for (const there of ["opening", "open"] as const) {
      expect(show({ kind: "connect" }, there)).not.toContain("Open sign-in again");
      // Nothing to press here while the sign-in window is open.
      expect(show({ kind: "connect" }, there)).not.toContain("button primary");
    }
    const closed = show({ kind: "connect" }, "closed");
    expect(closed).toContain("The sign-in window was closed.");
    expect(closed).toContain("Open sign-in again");
    expect(closed).toContain("button primary");
    expect(show({ kind: "connect" }, "unknown")).toContain("look behind this window or choose Open sign-in again");
  });

  it("names what Microsoft asks for again, for the same account", () => {
    const html = show({ kind: "access", name: "Azure" });
    expect(html).toContain("Sign in for Azure in the browser");
    expect(html).toContain("Use the same account");
    expect(html).not.toContain("Global Administrator");
    // The app is approved for the account that set the tenant up, not for every administrator.
    expect(show({ kind: "connect" })).toContain("the account that set up this tenant");
  });

  it("never goes back to a wait that has ended", () => {
    const waiting: WaitingSignIn = { id: 1, endsAt: 1, profile: null, purpose: { kind: "setup" }, window: "unknown" };
    const ended = { change: 2, waiting: null };
    expect(newer(ended, { change: 1, waiting })).toBe(ended);
    expect(newer({ change: 1, waiting }, ended)).toBe(ended);
    expect(newer(ended, null)).toBe(ended);
  });

  it("speaks the window's language", () => {
    for (const lang of ["ko", "ja"] as const) {
      setLang(lang);
      expect(t("Open sign-in again")).not.toBe("Open sign-in again");
      expect(show({ kind: "connect" })).not.toContain("Go on in that window");
      expect(show({ kind: "connect" }, "closed")).not.toContain("was closed");
    }
  });

  it("counts down and stops at zero", () => {
    expect(timeLeft(300_000, 0)).toBe("5:00");
    expect(timeLeft(65_000, 0)).toBe("1:05");
    expect(timeLeft(0, 9_000)).toBe("0:00");
  });
});
