import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ConnectPage } from "./ConnectPage";
import type { LabProfile } from "./types";

const lab = { labId: "abc123", tenant: "contoso.onmicrosoft.com", clientId: "11111111-2222-3333-4444-555555555555", subscriptionId: "" } as LabProfile;
const page = (resuming: boolean) => renderToStaticMarkup(<ConnectPage lab={lab} session={null} log={[]} notice={null} gaps={[]} updating={false} resuming={resuming}
  onLab={() => {}} onSession={() => {}} onNotice={async () => {}} onNext={() => {}} onReadiness={() => {}} onError={() => {}} />);

describe("Connect", () => {
  it("waits for the sign-in kept on this computer instead of offering a browser sign-in that would replace it", () => {
    const resuming = page(true);
    expect(resuming).toContain("Signing in with the sign-in kept on this computer…");
    expect(resuming).not.toContain("Sign in with Microsoft");
    expect(page(false)).toContain("Sign in with Microsoft");
  });
});
