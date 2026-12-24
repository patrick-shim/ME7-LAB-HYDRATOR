import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ConnectPage } from "./ConnectPage";
import type { ConnectFlow, Connecting } from "./connect";
import type { ActiveSession, LabProfile } from "./types";
import { txIn } from "./i18n";
import { appMissing } from "./lab-view";

/** The engine's message for a lab whose sign-in app is no longer in the tenant (auth::app_missing_message), with placeholder IDs. */
const GONE = "The sign-in app this computer uses for the lab (client ID 11111111-2222-3333-4444-555555555555) is no longer in tenant contoso.onmicrosoft.com. It was probably removed with Remove tenant setup on another computer, or in the Entra admin center. Your lab and what it built are not affected. On Connect, choose Find the lab's sign-in app and sign in as a Global Administrator: the app finds the current one, or makes one, and then signs you in.";
/** The page's own source, read the same way on a Windows checkout (CRLF line ends). */
const source = Object.values(import.meta.glob("./ConnectPage.tsx", { eager: true, query: "?raw", import: "default" }) as Record<string, string>)[0].replace(/\r\n/g, "\n");
const app = Object.values(import.meta.glob("./App.tsx", { eager: true, query: "?raw", import: "default" }) as Record<string, string>)[0].replace(/\r\n/g, "\n");

const lab = { labId: "abc123", tenant: "contoso.onmicrosoft.com", clientId: "11111111-2222-3333-4444-555555555555", subscriptionId: "" } as LabProfile;
const connect: ConnectFlow = { setup: async () => {}, findApp: async () => {}, signIn: async () => {}, cancel: async () => {} };
const page0 = (resuming: boolean, running: { label: string; here: boolean } | null = null) => renderToStaticMarkup(<ConnectPage lab={lab} session={null} log={[]} notice={null} gaps={[]} updating={false} running={running} resuming={resuming}
  onLab={() => {}} connect={connect} onNext={() => {}} onReadiness={() => {}} onError={() => {}} />);

const gonePage = (running: { label: string; here: boolean } | null = null) => renderToStaticMarkup(<ConnectPage lab={lab} session={null} log={[]} notice={null} gaps={["The lab app in this tenant lacks Mail.Send."]} updating={false} running={running} appMissing={GONE}
  onAppMissing={() => {}} onLab={() => {}} connect={connect} onNext={() => {}} onReadiness={() => {}} onError={() => {}} />);

describe("Connect when the lab's sign-in app is no longer in the tenant", () => {
  it("recognises the engine's message, alone or inside a step's, and nothing else", () => {
    expect(appMissing(GONE)).toEqual({ clientId: "11111111-2222-3333-4444-555555555555", message: GONE });
    expect(appMissing(new Error(GONE))?.message).toBe(GONE);
    // Inside a longer message, the part that is the engine's own is kept.
    expect(appMissing(`Permission required: ${GONE} Nothing was changed.`)).toEqual({ clientId: "11111111-2222-3333-4444-555555555555", message: GONE });
    // The client ID is compared with the saved one whatever its case.
    expect(appMissing(GONE.replace("11111111-2222-3333-4444-555555555555", "ABCDEF12-2222-3333-4444-555555555555"))?.clientId).toBe("abcdef12-2222-3333-4444-555555555555");
    for (const other of [
      "The sign-in app this computer uses for the lab (client ID 11111111-2222-3333-4444-555555555555) is disabled in tenant contoso.onmicrosoft.com.",
      "Microsoft refused the sign-in. Microsoft said: AADSTS700016: Application was not found.",
      "Sign-in was cancelled.", "", null, undefined, 7,
    ]) expect(appMissing(other)).toBeNull();
  });

  it("shows step 1 as not done, with the message and one button, and holds Sign in back", () => {
    const page = gonePage();
    expect(page).toContain("is no longer in tenant contoso.onmicrosoft.com. It was probably removed with Remove tenant setup on another computer, or in the Entra admin center. Your lab and what it built are not affected.");
    expect(page).toMatch(/<div class="notice turn" role="alert">/);
    expect(page).toMatch(/<button class="button primary"[^>]*>(?:(?!<\/button>).)*Find the lab&#x27;s sign-in app<\/button>/);
    // Step 1 is not done: no check mark, no "ready" line, and none of its other buttons.
    expect(page).not.toContain("step-panel complete");
    expect(page).not.toContain("App registration ready");
    expect(page).not.toContain("Set up this tenant again</button>");
    expect(page).not.toContain("Set up tenant</button>");
    expect(page).not.toContain("Advanced: use an app registration an admin already made");
    // A permission notice would name another button for the same thing.
    expect(page).not.toContain("lacks Mail.Send");
    // Step 2 waits for step 1, as before a first setup.
    expect(page).toMatch(/<section class="panel step-panel\s+locked">(?:(?!<\/section>).)*Sign in with Microsoft/);
    // Without the message the page is as it always was.
    const usual = page0(false);
    expect(usual).toContain("App registration ready");
    expect(usual).not.toContain("Find the lab&#x27;s sign-in app");
    expect(usual).not.toMatch(/<section class="panel step-panel\s+locked">(?:(?!<\/section>).)*Sign in with Microsoft/);
    // Sign in is held back by the same word that marks step 1 as done.
    expect(source).toContain("const ready = !!lab.clientId && !missing;");
  });

  it("holds the button back while a run is going on the lab, like Set up this tenant", () => {
    expect(gonePage({ label: "Hydrating lab abc123", here: false })).toContain("Set up this tenant can start when it ends.");
    expect(gonePage()).not.toContain("can start when it ends");
    expect(source).toContain('<button className="button primary" onClick={() => connect.findApp(lab.labId)} disabled={!desktop || busy || updating || setupWaits}');
  });

  it("hands a subscription list that found the app missing to step 1, as a result or as an error", () => {
    const loadSubs = source.slice(source.indexOf("const loadSubs = useCallback("), source.indexOf("useEffect(() => {\n    // The list belongs"));
    // The command answers with the message as a warning of a successful result.
    expect(loadSubs).toContain("const gone = appMissingIn(result.warning);");
    expect(loadSubs).toContain("if (gone && appMissingSeen.current) { appMissingSeen.current(gone.message); setSubs([]); setSubsWarning(null); }");
    expect(loadSubs).toContain("else { setSubs(result.subscriptions); setSubsWarning(result.warning); }");
    // Or it fails with it.
    expect(loadSubs).toContain("const gone = appMissingIn(value);");
    expect(loadSubs).toContain("if (gone && appMissingSeen.current) appMissingSeen.current(gone.message); else setSubsWarning(engineError(value));");
    // The list stays one function, so opening Connect does not load it twice.
    expect(loadSubs).toMatch(/\}, \[\]\);\s*$/);
    expect(source).toContain("const appMissingSeen = useRef(onAppMissing);\n  appMissingSeen.current = onAppMissing;");
    // Any other warning is shown under the list as before.
    expect(appMissing("Azure did not answer. Choose Refresh.")).toBeNull();
    expect(appMissing(null)).toBeNull();
  });

  it("says what to do about AADSTS700016 while a browser sign-in waits", () => {
    const hint = source.slice(source.indexOf('{work === "sign-in" && <p className="field-hint">'));
    expect(hint).toContain('t("If the page says the application was not found (AADSTS700016), choose Cancel, then Set up this tenant again.")');
    expect(hint.indexOf("If the page says the application was not found")).toBeGreaterThan(hint.indexOf("Finish the sign-in in your browser."));
  });

  it("keeps the state with the lab and the client ID it was said about, from every place that can find it", () => {
    // The kept sign-in at start, a run's result and any other error of the window.
    expect(app).toContain("if (!noteAppGone(pick.labId, value)) fail(value);");
    expect(app).toContain("result = { ok: false, error: engineError(value) }; noteAppGone(labId, value); }");
    expect(app).toContain("if (openLab.current) noteAppGone(openLab.current, value);");
    // It ends by itself once the lab has another client ID (a setup here or from the command line).
    expect(app).toContain("appMissing={appGone && appGone.labId === lab.labId && appGone.clientId === lab.clientId.toLowerCase() ? appGone.message : null}");
  });
});

describe("Connect", () => {
  const connecting = (now: Connecting | null, over: Partial<LabProfile> = {}, session: ActiveSession | null = null) => renderToStaticMarkup(<ConnectPage lab={{ ...lab, ...over }} session={session} log={[]} notice={null} gaps={[]} updating={false}
    connecting={now} connect={connect} onLab={() => {}} onNext={() => {}} onReadiness={() => {}} onError={() => {}} />);

  // The window holds what is under way: coming back to the page finds the wait and its Cancel again.
  it("shows a setup or sign-in under way with its Cancel, also a setup run again", () => {
    for (const clientId of ["", lab.clientId]) {
      const page = connecting({ labId: lab.labId, work: "setup" }, { clientId });
      expect(page).toContain("Setting up…");
      expect(page).toContain("Stops waiting for the browser sign-in.");
    }
    const page = connecting({ labId: lab.labId, work: "sign-in" });
    expect(page).toContain("Waiting for Microsoft sign-in…");
    expect(page).toContain(">Cancel</button>");
  });

  it("says which other lab is being connected, and holds this one's buttons back", () => {
    const page = connecting({ labId: "other1", work: "sign-in" });
    expect(page).toContain("Lab <strong>other1</strong> is being set up or signed in now. This lab can go on when that ends.");
    expect(page).toMatch(/<button class="button primary"[^>]*disabled=""[^>]*>(?:(?!<\/button>).)*Sign in with Microsoft/);
    expect(connecting(null)).not.toContain("is being set up or signed in now");
  });

  it("shows the warning that came with the sign-in", () => {
    const info = { displayName: "Admin", userPrincipalName: "admin@contoso.onmicrosoft.com" } as ActiveSession["info"];
    expect(connecting(null, {}, { labId: lab.labId, info, roleWarning: "This account is not a Global Administrator." })).toContain("This account is not a Global Administrator.");
  });

  it("waits for the sign-in kept on this computer instead of offering a browser sign-in that would replace it", () => {
    const resuming = page0(true);
    expect(resuming).toContain("Signing in with the sign-in kept on this computer…");
    expect(resuming).not.toContain("Sign in with Microsoft");
    expect(page0(false)).toContain("Sign in with Microsoft");
  });

  // A click on a button the run holds back used to answer only at the top of
  // the page, out of sight: the page now says it next to the button.
  it("holds Sign in and Set up back while this window runs an operation on the lab, and says why there", () => {
    const here = page0(false, { label: "Hydrating lab abc123", here: true });
    expect(here).toContain("is running on this lab with this window&#x27;s sign-in. Sign in can start when it ends.");
    expect(here).toMatch(/<button class="button primary"[^>]*disabled=""[^>]*>.*Sign in with Microsoft/);
    expect(here).toContain("Set up this tenant can start when it ends.");
    // A run elsewhere (the command line) holds back only the setup.
    const elsewhere = page0(false, { label: "Hydrating lab abc123", here: false });
    expect(elsewhere).not.toContain("Sign in can start when it ends.");
    expect(elsewhere).toContain("Set up this tenant can start when it ends.");
    expect(page0(false)).not.toContain("can start when it ends");
  });

  it("translates the refusal of a busy window whole, not half", () => {
    const message = "Hydrating lab ccb502 is still running. Wait for it to finish, then try again.";
    expect(txIn("ko", message)).toBe("아직 실행 중입니다: 랩 ccb502 구축 중. 끝난 뒤 다시 시도하세요.");
    expect(txIn("ja", message)).toBe("まだ実行中です: ラボ ccb502 を構築しています。終わってからもう一度お試しください。");
  });
});
