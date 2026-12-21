import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ConnectPage } from "./ConnectPage";
import type { LabProfile } from "./types";
import { txIn } from "./i18n";

const lab = { labId: "abc123", tenant: "contoso.onmicrosoft.com", clientId: "11111111-2222-3333-4444-555555555555", subscriptionId: "" } as LabProfile;
const page = (resuming: boolean, running: { label: string; here: boolean } | null = null) => renderToStaticMarkup(<ConnectPage lab={lab} session={null} log={[]} notice={null} gaps={[]} updating={false} running={running} resuming={resuming}
  onLab={() => {}} onSession={() => {}} onNotice={async () => {}} onNext={() => {}} onReadiness={() => {}} onError={() => {}} />);

describe("Connect", () => {
  it("waits for the sign-in kept on this computer instead of offering a browser sign-in that would replace it", () => {
    const resuming = page(true);
    expect(resuming).toContain("Signing in with the sign-in kept on this computer…");
    expect(resuming).not.toContain("Sign in with Microsoft");
    expect(page(false)).toContain("Sign in with Microsoft");
  });

  // A click on a button the run holds back used to answer only at the top of
  // the page, out of sight: the page now says it next to the button.
  it("holds Sign in and Set up back while this window runs an operation on the lab, and says why there", () => {
    const here = page(false, { label: "Hydrating lab abc123", here: true });
    expect(here).toContain("is running on this lab with this window&#x27;s sign-in. Sign in can start when it ends.");
    expect(here).toMatch(/<button class="button primary"[^>]*disabled=""[^>]*>.*Sign in with Microsoft/);
    expect(here).toContain("Set up this tenant can start when it ends.");
    // A run elsewhere (the command line) holds back only the setup.
    const elsewhere = page(false, { label: "Hydrating lab abc123", here: false });
    expect(elsewhere).not.toContain("Sign in can start when it ends.");
    expect(elsewhere).toContain("Set up this tenant can start when it ends.");
    expect(page(false)).not.toContain("can start when it ends");
  });

  it("translates the refusal of a busy window whole, not half", () => {
    const message = "Hydrating lab ccb502 is still running. Wait for it to finish, then try again.";
    expect(txIn("ko", message)).toBe("아직 실행 중입니다: 랩 ccb502 구축 중. 끝난 뒤 다시 시도하세요.");
    expect(txIn("ja", message)).toBe("まだ実行中です: ラボ ccb502 を構築しています。終わってからもう一度お試しください。");
  });
});
