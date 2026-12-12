import { describe, expect, it } from "vitest";
import { checksForScenario, countsForChecks, filterChecks } from "./readiness-view";
import type { CheckStatus, ReadinessCheck } from "./types";

function check(id: string, status: CheckStatus): ReadinessCheck {
  return { id, status, title: id, category: "licenses", scenarios: ["managed_endpoint", "local_ai"], summary: "", evidence: [], remediation: "", portalUrl: "", sourceUrl: "", requiredPermissions: [] };
}

describe("readiness presentation", () => {
  it("never counts denied, unavailable, or portal-only checks as missing", () => {
    const checks = [check("ready", "ready"), check("absent", "missing"), check("denied", "permission_required"), check("portal", "manual_check"), check("timeout", "unknown"), check("not-needed", "not_applicable")];
    expect(countsForChecks(checks)).toEqual({ all: 6, missing: 1, unverified: 3, ready: 1 });
    expect(filterChecks(checks, "missing").map(value => value.id)).toEqual(["absent"]);
    expect(filterChecks(checks, "unverified").map(value => value.id)).toEqual(["denied", "portal", "timeout"]);
  });

  it("counts a shared prerequisite once in the all-scenarios view", () => {
    const shared = check("shared", "ready");
    const soc = { ...check("soc-only", "missing"), scenarios: ["security_operations" as const] };
    expect(checksForScenario([shared, soc], "all")).toHaveLength(2);
    expect(checksForScenario([shared, soc], "local_ai")).toEqual([shared]);
    expect(checksForScenario([shared, soc], "security_operations")).toEqual([soc]);
  });

  it("keeps not-applicable visible in all findings without claiming it was detected", () => {
    const checks = [check("optional", "not_applicable")];
    expect(filterChecks(checks, "all")).toHaveLength(1);
    expect(filterChecks(checks, "ready")).toHaveLength(0);
    expect(filterChecks(checks, "missing")).toHaveLength(0);
  });
});
