import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { TenantDialog, tenantWideChanges } from "./components/TenantDialog";
import { runStatus, tenantQuestion } from "./lab-view";
import type { PlannedStep } from "./types";

// As engine::preflight writes them.
const ASK = "Hydrate asks you before it goes on in this tenant; this check changed nothing. This may be a production tenant. Its default domain is an organization's own (contoso.com). Its users are synced from an on-premises directory. It has 4200 people with a license. It has 3100 devices in Intune. Hydrate adds lab users, and it changes settings that reach everyone in the tenant. To go on in contoso.com, choose Hydrate lab and confirm (command line: options --lab-tenant contoso.com, then hydrate again). To use another tenant, choose Sign in again on Connect. Also: Payment is overdue.";
const STOP = "Hydrate does not go on until this is fixed; this check changed nothing. You are not a Global Administrator.";

function step(id: string, over: Partial<PlannedStep> = {}): PlannedStep {
  return {
    info: { id, stage: "Preflight", title: `Title of ${id}`, why: "", mode: "auto", reversibility: "reversible", learnUrl: "", portalUrl: null, dependsOn: [], estMonthlyUsd: 0 },
    inspection: { status: "needed", changes: ["x"] }, state: "pending", selfAttested: false, guide: [], message: "", ...over,
  };
}
const asked = step("preflight", { inspection: { status: "blocked", reason: ASK }, effect: "blocked" });

describe("a tenant that looks like a production one", () => {
  it("is a question with its signs, one by one", () => {
    expect(tenantQuestion([asked])).toEqual({
      domain: "contoso.com",
      signs: ["Its default domain is an organization's own (contoso.com).", "Its users are synced from an on-premises directory.", "It has 4200 people with a license.", "It has 3100 devices in Intune."],
    });
    expect(tenantQuestion([step("preflight", { inspection: { status: "blocked", reason: STOP } })])).toBeNull();
    expect(tenantQuestion([step("licenses", { inspection: { status: "blocked", reason: ASK } })])).toBeNull();
    expect(tenantQuestion(null)).toBeNull();
  });

  it("leaves the Hydrate button on; a real stop does not", () => {
    expect(runStatus([asked, step("lab-group")], {}, null).kind).toBe("ready");
    expect(runStatus([step("preflight", { inspection: { status: "blocked", reason: STOP } }), step("lab-group")], {}, null)).toMatchObject({ kind: "blocked", canContinue: false });
  });

  it("lists only the settings this run changes for everyone", () => {
    const plan = [asked, step("a", { tenantWide: true, effect: "tenant_wide" }), step("b", { tenantWide: true, effect: "reused", inspection: { status: "done", evidence: "" } }), step("c", { effect: "create" })];
    expect(tenantWideChanges(plan)).toEqual(["Title of a"]);
    const html = renderToStaticMarkup(<TenantDialog question={tenantQuestion(plan)!} plan={plan} states={{}} locked={false} onCancel={() => undefined} onConfirm={async () => undefined} onError={() => undefined} />);
    for (const text of ["Go on in contoso.com?", "4200 people with a license", "Title of a"]) expect(html).toContain(text);
    expect(html).not.toContain("Title of b");
    expect(html).not.toContain("Title of c");
  });
});
