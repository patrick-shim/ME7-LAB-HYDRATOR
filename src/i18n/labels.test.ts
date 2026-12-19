import { describe, expect, it } from "vitest";
import { txIn } from ".";

// With the real catalogs: the names the engine gives what it made (the
// Dehydrate page's list of changes, its log) read in the chosen language.
describe("what the lab made, by name", () => {
  it("names roles, users and groups in Korean and Japanese", () => {
    expect(txIn("ko", "Microsoft Sentinel Contributor for you (operator)")).toBe("본인(운영자)의 Microsoft Sentinel Contributor");
    expect(txIn("ko", "User lab-alex@contoso.onmicrosoft.com")).toBe("사용자 lab-alex@contoso.onmicrosoft.com");
    expect(txIn("ko", "Group LAB-E7-ab12-Analysts")).toBe("그룹 LAB-E7-ab12-Analysts");
    expect(txIn("ko", "e7lab-ab12 in LAB-E7-ab12-Devices")).toBe("LAB-E7-ab12-Devices의 구성원 e7lab-ab12");
    expect(txIn("ko", "AI Gateway Tools User for you (operator)")).toBe("본인(운영자)의 AI Gateway Tools User");
    expect(txIn("ko", "AI Gateway Tools User for agent E7 Lab helpdesk ab12")).toBe("에이전트 E7 Lab helpdesk ab12의 AI Gateway Tools User");
    expect(txIn("ja", "User lab-alex@contoso.onmicrosoft.com")).toBe("ユーザー lab-alex@contoso.onmicrosoft.com");
    expect(txIn("ja", "Reader for Perception's Red Team agent")).toBe("Reader (Perception の Red Team agent)");
  });

  it("puts a translated role first in Japanese, with no stray space after の", () => {
    const ja = txIn("ja", "Security Administrator for lab-alex@contoso.onmicrosoft.com");
    expect(ja.startsWith("lab-alex")).toBe(false);
    expect(ja).toMatch(/^\S.* \(lab-alex@contoso\.onmicrosoft\.com\)$/);
    expect(txIn("ja", "Security Administrator for admin@contoso.onmicrosoft.com (the admin who ran the lab)")).toMatch(
      /\(admin@contoso\.onmicrosoft\.com、ラボを実行した管理者\)$/,
    );
  });

  it("translates the removal log, also around a name that is itself translated", () => {
    expect(txIn("ko", "Removing User lab-alex@contoso.onmicrosoft.com…")).toBe("사용자 lab-alex@contoso.onmicrosoft.com 제거 중…");
    expect(txIn("ja", "Removing Group LAB-E7-ab12-Analysts…")).toBe("グループ LAB-E7-ab12-Analysts を削除しています…");
    expect(txIn("ko", "Log Analytics workspace law-e7-ab12 (deleted with the resource group)")).toBe(
      "Log Analytics workspace law-e7-ab12(리소스 그룹과 함께 삭제됨)",
    );
    expect(txIn("ko", "Agent 'E7 Lab helpdesk ab12' in Teams and Microsoft 365 Copilot (your organization)")).toContain("(조직 전체)");
  });

  it("translates a sentence that starts with an abbreviation", () => {
    expect(txIn("ko", "GSA forwarding and MDM scope use Microsoft Graph beta; their schema and availability can change.")).toMatch(/^GSA 전달/);
  });

  it("still translates a hint an older version recorded with other words", () => {
    const old = "Tenant-wide. To revert, turn the policies off in Purview > Data Security Posture Management > Policies. Purview Audit is usually left on.";
    expect(txIn("ko", old)).not.toBe(old);
    expect(txIn("ko", old)).not.toMatch(/To revert/);
  });

  it("leaves ordinary English with 'for', 'in' or 'User' alone where no lab name follows", () => {
    for (const text of ["Insufficient privileges for user X", "Wait for the next step", "User cancelled"]) {
      expect(txIn("ko", text)).toBe(text);
    }
  });
});
