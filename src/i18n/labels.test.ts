import { describe, expect, it } from "vitest";
import koCatalog from "./ko.json";
import jaCatalog from "./ja.json";
import { txIn, type Catalog } from ".";

const catalogs: Record<"ko" | "ja", Catalog> = { ko: koCatalog as Catalog, ja: jaCatalog as Catalog };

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

  // Dehydrate's log line around a label reads as that line, with the label's own translation in it.
  const removing = (lang: "ko" | "ja", label: string) => catalogs[lang].engine["Removing {0}…"].replace("{0}", txIn(lang, label));

  it("translates the removal log around a grant to the identity of one of Perception's agents", () => {
    for (const label of [
      "Azure Reader on the lab subscription for Perception's Web App Risk Reduction Agent",
      "Network Contributor on WAF policy e7labjuicewaf for Perception's Web App Risk Reduction Agent",
      "Entra Security Reader for Perception's Attack Investigation Agent",
      "Azure Microsoft Sentinel Reader on the lab's Sentinel workspace for Perception's Attack Investigation Agent",
      "Microsoft Graph User.Read.All for Perception's Recon Agent",
    ]) {
      for (const lang of ["ko", "ja"] as const) {
        expect(txIn(lang, label), label).not.toBe(label);
        expect(txIn(lang, `Removing ${label}…`), label).toBe(removing(lang, label));
      }
    }
    // The agent's name ends the label: the log line's "…" is not taken for part of the name.
    expect(txIn("ko", "Removing Azure Reader on the lab subscription for Perception's Recon Agent…")).toBe("Perception Recon Agent의 랩 구독의 Azure Reader 제거 중…");
    // The label keeps its place among the texts: the permission's own text does not take it first.
    expect(txIn("ko", "Microsoft Graph User.Read.All for Perception's Recon Agent")).toBe("Perception Recon Agent의 Microsoft Graph User.Read.All");
    expect(txIn("ja", "Reader for Perception's Red Team agent")).toBe("Reader (Perception の Red Team agent)");
  });

  it("translates the removal log around a grant to the agent user of one of Perception's agents", () => {
    for (const label of [
      "Azure Reader on the lab subscription for the agent user of Perception's Web App Risk Reduction Agent",
      "Network Contributor on WAF policy e7labjuicewaf for the agent user of Perception's Web App Risk Reduction Agent",
      "Azure Reader on the lab subscription for a Perception agent's agent user",
      "Entra Security Reader for the agent user of Perception's Risk Reduction Agent",
    ]) {
      for (const lang of ["ko", "ja"] as const) {
        expect(txIn(lang, label), label).not.toBe(label);
        expect(txIn(lang, label), label).not.toMatch(/agent user|for the|for a/);
        expect(txIn(lang, `Removing ${label}…`), label).toBe(removing(lang, label));
      }
    }
  });

  it("translates a sentence that starts with an abbreviation", () => {
    expect(txIn("ko", "GSA forwarding and MDM scope use Microsoft Graph beta; their schema and availability can change.")).toMatch(/^GSA 전달/);
  });

  it("still translates a hint an older version recorded with other words", () => {
    const old = "Tenant-wide. To revert, turn the policies off in Purview > Data Security Posture Management > Policies. Purview Audit is usually left on.";
    expect(txIn("ko", old)).not.toBe(old);
    expect(txIn("ko", old)).not.toMatch(/To revert/);
  });

  it("translates a message that opens with what it names", () => {
    // The pre-flight's stop for a Global Administrator role that is eligible, not active.
    const pim = "admin@contoso.onmicrosoft.com is not an active Global Administrator right now. Privileged Identity Management lists the role for you: activate it (Entra admin center > Identity governance > Privileged Identity Management > My roles > Global Administrator > Activate, for at least 4 hours), then choose Sign in again on Connect and Re-check here.";
    expect(txIn("ko", pim)).toMatch(/^admin@contoso\.onmicrosoft\.com은\(는\) 지금 활성 전역 관리자가 아닙니다\./);
    expect(txIn("ja", pim)).toMatch(/^admin@contoso\.onmicrosoft\.com は現在、アクティブなグローバル管理者ではありません。/);
    // The lab runs on another computer.
    const busy = "Hydrate is running on the computer PC-2 since 10:24. Wait for it to finish there; this computer can continue the lab afterwards. A computer that stopped without finishing frees the lab after 30 minutes.";
    expect(txIn("ko", busy)).toMatch(/10:24부터 .*PC-2.*30분 후에 랩을 놓아 줍니다\.$/);
    expect(txIn("ja", busy)).toMatch(/10:24 から .*PC-2.*30 分後にラボを解放します。$/);
    // A step while the run changes it, then checks it.
    expect(txIn("ko", "Applying…")).toBe("적용 중…");
    expect(txIn("ja", "Created the lab group. Verifying…")).toMatch(/ 確認しています…$/);
    // A resource with someone else's name on it.
    expect(txIn("ko", "rg-e7lab-ab12 exists but is not tagged for this lab.")).toBe("rg-e7lab-ab12이(가) 있지만 이 랩의 태그가 없습니다.");
  });

  it("translates each item of a list the engine joined into one result", () => {
    const report = "Security Administrator: already held; Billing Administrator: assigned for 30 days; AI Administrator: not offered in this tenant; Owner on the subscription: already held";
    const ko = txIn("ko", report).split("; ");
    expect(ko).toHaveLength(4);
    expect(ko[0]).toMatch(/: 이미 보유 중$/);
    expect(ko[1]).toMatch(/: 30일 동안 할당됨$/);
    expect(ko[2]).toMatch(/: 이 테넌트에서 제공되지 않음$/);
    expect(ko[3]).toBe("구독의 소유자 역할: 이미 보유 중");
    // The roles in the engine's order: the one this tenant does not offer is never the last.
    const roles = "You hold every role the lab needs: Billing Administrator (already held), Security Administrator (already held), AI Administrator (not offered in this tenant, skipped), Agent ID Administrator (already held); Owner on the subscription.";
    const held = txIn("ja", roles);
    expect(held.match(/\(すでに保持\)/g)).toHaveLength(3);
    expect(held).toMatch(/AI Administrator \(このテナントでは提供されていないためスキップ\), [^,]+ \(すでに保持\)/);
    expect(held).not.toMatch(/already held|not offered|skipped/);
    const heldKo = txIn("ko", roles);
    expect(heldKo.match(/\(이미 보유 중\)/g)).toHaveLength(3);
    expect(heldKo).not.toMatch(/already held|not offered|skipped/);
  });

  it("cuts a list at its separators, not inside an item's brackets", () => {
    // The comma inside the brackets belongs to the item's note.
    expect(txIn("ko", "AI Administrator (not offered in this tenant, skipped), Security Administrator (already held)")).not.toMatch(/not offered|skipped|already held/);
    // A bracket that never closes (Microsoft's words, cut short) does not hold the rest of the list together.
    expect(txIn("ko", "Billing Administrator: Forbidden (the request was…; Security Administrator: already held")).toBe("Billing Administrator: Forbidden (the request was…; 보안 관리자: 이미 보유 중");
  });

  it("leaves English that only looks like such a message alone", () => {
    for (const text of ["The request is running", "Forbidden: not allowed; ask an admin", "One, two and three"]) {
      expect(txIn("ko", text)).toBe(text);
    }
  });

  it("leaves ordinary English with 'for', 'in' or 'User' alone where no lab name follows", () => {
    for (const text of ["Insufficient privileges for user X", "Wait for the next step", "User cancelled"]) {
      expect(txIn("ko", text)).toBe(text);
    }
  });
});
