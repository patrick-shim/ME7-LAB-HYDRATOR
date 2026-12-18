import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { BorrowView, chosenLenders, seatsText } from "./BorrowLicenses";
import type { LicensePlan } from "../types";

const plan = (over: Partial<LicensePlan>): LicensePlan => ({
  skuId: "e7", skuPartNumber: "SPE_E7", name: "Microsoft 365 E7 (SPE_E7)", problem: "", free: 1, need: ["lab-user1@c.com", "lab-user2@c.com", "lab-secadmin@c.com"], short: 2,
  lenders: [
    { id: "old", displayName: "Zed Former", upn: "zed@c.com", enabled: false },
    { id: "adele", displayName: "Adele Vance", upn: "AdeleV@c.com", enabled: true },
    { id: "megan", displayName: "Megan Bowen", upn: "MeganB@c.com", enabled: true },
  ],
  chosen: ["old", "adele"], confirmed: false, lendersError: "", message: "Only 1 … Choose Borrow licenses …", note: "While the lab has their license, their mailbox and OneDrive stop working.", ...over,
});
const render = (value: LicensePlan, mode: "options" | "step", saved: string[] = []) =>
  renderToStaticMarkup(<BorrowView plan={value} saved={saved} mode={mode} onLenders={() => {}} onError={() => {}} />);

describe("Borrow licenses", () => {
  it("names who lends before anything is borrowed, with one confirmation", () => {
    const html = render(plan({}), "step");
    expect(html).toContain("Borrow 2 license(s) from sample users");
    expect(html).toContain(seatsText(plan({})));
    expect(html).toContain("Zed Former");
    expect(html).toContain("sign-in blocked");
    expect(html).toContain("Adele Vance");
    expect(html).not.toContain("<strong>Megan Bowen</strong>");
    expect(html).toContain("mailbox and OneDrive");
    expect(html).toContain("Borrow these 2 licenses");
    expect(html).toContain("Choose other users (3 could lend one)");
  });

  it("is a checkbox in Lab options, ticked once the chosen users are saved", () => {
    expect(render(plan({}), "options")).toMatch(/<input type="checkbox"\/>Yes, borrow these licenses/);
    expect(render(plan({}), "options", ["old", "adele"])).toMatch(/<input type="checkbox" checked=""\/>Yes, borrow these licenses/);
  });

  it("says what to do when nobody can lend enough, and shows nothing when seats are free", () => {
    const html = render(plan({ lenders: [], chosen: [], message: "Only 1 free. No other user holds one the app may borrow." }), "step");
    expect(html).toContain("No other user holds one");
    expect(html).not.toContain("Borrow these");
    expect(render(plan({ short: 0 }), "step")).toBe("");
    expect(render(plan({ problem: "The licenses are suspended." }), "options")).toContain("suspended");
  });

  it("shows the chosen users in the plan's order", () => {
    expect(chosenLenders(plan({}), ["adele", "old"]).map(l => l.id)).toEqual(["old", "adele"]);
  });
});
