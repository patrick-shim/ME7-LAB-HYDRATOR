import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { HuntingPractice } from "./HuntingPage";
import { practiceState } from "./states";
import { rendered } from "../test-render";
import type { EasmConnection, HuntingCase, LabProfile, ScenarioView } from "../types";

const item = (id: string, extra: Partial<HuntingCase> = {}): HuntingCase => ({
  id, name: `Case ${id}`, brief: "", products: [{ short: "MDE", name: "Microsoft Defender for Endpoint" }], signals: ["signals"], ready: true, story: "What went on.",
  queries: [{ title: "First look", purpose: "Read the rows.", text: "AlertInfo\n| take 5" }], questions: [{ ask: "What is it?", answer: "A test." }], next: "Close it.", playbook: "Triage alert", ...extra });
const view = (hunting: HuntingCase[], extra: Partial<ScenarioView> = {}) => ({ chosen: true, signalsAt: "2026-12-27 11:40", identity: null, hunting, ...extra }) as unknown as ScenarioView;
const page = (value: ScenarioView, first: string | null = null) => rendered(<HuntingPractice labId="1" view={value} locked={false} first={first} onOptions={() => {}} onHydrate={() => {}} onSignals={() => {}} onIdentity={() => {}} onPlaybook={() => {}} onError={() => {}} />);

describe("Defender hunting", () => {
  it("shows a case's queries and questions when it is open, and keeps the answers back until asked", () => {
    const closed = page(view([item("a"), item("b")]));
    expect(closed).toContain("Case a");
    expect(closed).not.toContain("AlertInfo");
    const open = page(view([item("a"), item("b")]), "a");
    expect(open.match(/AlertInfo/g)).toHaveLength(1);
    expect(open).toContain("What is it?");
    expect(open).toContain("Show the answers");
    expect(open).not.toContain("A test.");
    expect(open).toContain("Compare with Perception: Triage alert");
  });

  it("says which cases each page's signals are for, and leads to the page when they were not sent", () => {
    const html = page(view([item("a"), item("b", { signals: ["identity"], ready: false }), item("c", { signals: ["signals", "identity"], ready: false })]));
    expect(html).toContain("Sent 2026-12-27 11:40, for cases 1, 3.");
    expect(html).toContain("Cases 2, 3 need them.");
    expect(html).toContain("Off in Lab options");
    expect(html).toContain("Open Active Directory");
    expect(html.match(/Signals not sent yet/g)).toHaveLength(2);
  });

  it("says whether Defender EASM is connected, and nothing about it to an older engine", () => {
    const easm: EasmConnection = { built: true, connected: false };
    const internet = item("external", { signals: ["easm"], ready: false });
    const built = page(view([item("a"), { ...internet, ready: true }], { easm }));
    expect(built).toContain("Case 2 needs what Defender EASM found.");
    expect(built).toContain("Not connected yet");
    expect(built).toContain("Open Hydrate");
    const connected = page(view([internet], { easm: { ...easm, connected: true } }));
    expect(connected).toContain("Connected");
    expect(connected).not.toContain("Open Hydrate");
    const early = page(view([internet], { easm: { ...easm, built: false } }));
    expect(early.match(/Not built yet/g)).toHaveLength(2);
    expect(early).toContain("Open Hydrate");
    expect(page(view([item("a")], { easm: null }))).toContain("With Defender EASM on, there is one more case");
    expect(page(view([item("a")]))).not.toContain("Defender EASM");
  });

  it("counts the cases that can be worked on", () => {
    const lab = {} as LabProfile;
    expect(practiceState("hunting", lab, null, view([item("a"), item("b", { ready: false })]))).toEqual({ tone: "ok", text: "1 of 2 ready" });
    expect(practiceState("hunting", lab, null, view([item("a", { ready: false })]))).toEqual({ tone: "turn", text: "Signals not sent yet" });
    // A window that reads an older engine's view.
    expect(renderToStaticMarkup(<HuntingPractice labId="1" view={{ ...view([]), hunting: undefined }} locked={false} onOptions={() => {}} onHydrate={() => {}} onSignals={() => {}} onIdentity={() => {}} onPlaybook={() => {}} onError={() => {}} />)).toContain("0 of 0 cases finished.");
  });
});
