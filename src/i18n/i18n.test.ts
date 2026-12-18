import { afterEach, describe, expect, it } from "vitest";
import { pickLang, relabel, setCatalogForTests, setLang, t, txIn } from ".";

describe("pickLang", () => {
  it("prefers the saved choice, then the computer's Korean or Japanese, else English", () => {
    expect(pickLang("ja", ["ko-KR"])).toBe("ja");
    expect(pickLang(null, ["ko-KR", "en-US"])).toBe("ko");
    expect(pickLang(undefined, ["ja"])).toBe("ja");
    expect(pickLang(null, ["en-GB", "ko-KR"])).toBe("en");
    expect(pickLang("fr", ["de-DE"])).toBe("en");
  });
});

describe("translation", () => {
  afterEach(() => setLang("en"));

  it("shows the window's text in the chosen language, with English for what has no translation", () => {
    setCatalogForTests("ko", { window: { "Check {count} items": "항목 {count}개 확인" }, engine: {} });
    setLang("ko");
    expect(t("Check {count} items", { count: 3 })).toBe("항목 3개 확인");
    expect(t("Not translated {x}", { x: "y" })).toBe("Not translated y");
    setLang("en");
    expect(t("Check {count} items", { count: 3 })).toBe("Check 3 items");
  });

  it("matches the engine's messages to its templates, also when one message holds another", () => {
    setCatalogForTests("ko", {
      window: {},
      engine: {
        "Published '{0}' for you (app version {1}).": "'{0}'을(를) 게시했습니다(앱 버전 {1}).",
        "The weather check could not ask the agent: {0} Try the agent on Lab overview.": "날씨 확인에서 에이전트에게 묻지 못했습니다: {0} 랩 개요에서 에이전트를 사용해 보세요.",
        "Type a message for the agent first.": "먼저 에이전트에게 보낼 메시지를 입력하세요.",
        "Choose Continue hydrating.": "구축 계속을 선택하세요.",
      },
    });
    expect(txIn("ko", "Published 'E7 Lab helpdesk abc' for you (app version 1.2.3).")).toBe("'E7 Lab helpdesk abc'을(를) 게시했습니다(앱 버전 1.2.3).");
    expect(txIn("ko", "The weather check could not ask the agent: Type a message for the agent first. Try the agent on Lab overview.")).toBe(
      "날씨 확인에서 에이전트에게 묻지 못했습니다: 먼저 에이전트에게 보낼 메시지를 입력하세요. 랩 개요에서 에이전트를 사용해 보세요.",
    );
    // Two messages joined with a space, each translated; unknown text stays as it is.
    expect(txIn("ko", "Type a message for the agent first. Choose Continue hydrating.")).toBe("먼저 에이전트에게 보낼 메시지를 입력하세요. 구축 계속을 선택하세요.");
    expect(txIn("ko", "Microsoft said: Forbidden. Choose Continue hydrating.")).toBe("Microsoft said: Forbidden. 구축 계속을 선택하세요.");
    expect(txIn("ko", "abc123")).toBe("abc123");
    expect(txIn("en", "Type a message for the agent first.")).toBe("Type a message for the agent first.");
  });

  it("keeps a placeholder inside its sentence when the next sentences have templates of their own", () => {
    setCatalogForTests("ko", {
      window: {},
      engine: {
        "Ran Defender for Endpoint's detection test on {0}.": "{0}에서 Defender for Endpoint 검색 테스트를 실행했습니다.",
        "Partly sent.": "일부만 전송했습니다.",
        "Alerts appear in the Defender portal in about 10 minutes.": "경고는 약 10분 후 Defender 포털에 표시됩니다.",
      },
    });
    expect(txIn("ko", "Ran Defender for Endpoint's detection test on e7lab-ab12. Alerts appear in the Defender portal in about 10 minutes.")).toBe(
      "e7lab-ab12에서 Defender for Endpoint 검색 테스트를 실행했습니다. 경고는 약 10분 후 Defender 포털에 표시됩니다.",
    );
    expect(txIn("ko", "Partly sent. Ran Defender for Endpoint's detection test on e7lab-ab12. Something new. Alerts appear in the Defender portal in about 10 minutes.")).toBe(
      "일부만 전송했습니다. e7lab-ab12에서 Defender for Endpoint 검색 테스트를 실행했습니다. Something new. 경고는 약 10분 후 Defender 포털에 표시됩니다.",
    );
  });

  it("leaves no space after a Japanese full stop where the engine's value began with one", () => {
    setCatalogForTests("ja", { window: {}, engine: { "Could not delete {0}.{1}": "{0} を削除できませんでした。{1}" } });
    expect(txIn("ja", "Could not delete vm-1. Microsoft said: busy")).toBe("vm-1 を削除できませんでした。Microsoft said: busy");
  });
  it("names the removal's own button where the engine's advice named Continue hydrating", () => {
    const busy = "Microsoft answered 409 because it was still busy: wait a few minutes, then choose Continue hydrating.";
    setCatalogForTests("ko", {
      window: { "Continue hydrating": "구축 계속", "Remove leftovers": "남은 항목 제거", "Save cost": "비용 절약", "Dehydrate lab": "랩 정리", "Remove lab {lab}'s objects": "랩 {lab}의 개체 제거", "Re-check": "다시 점검" },
      engine: { [busy]: "Microsoft가 바빠 409로 응답했습니다. 몇 분 기다린 후 [구축 계속]을 선택하세요." },
    });
    setCatalogForTests("ja", {
      window: { "Continue hydrating": "構築を続ける", "Remove leftovers": "残っている項目を削除" },
      engine: { [busy]: "Microsoft がビジーのため 409 が返されました。数分待ってから [構築を続ける] を選択してください。" },
    });
    const swapped = (again: string) => busy.replace("Continue hydrating", again);
    expect(txIn("ko", swapped("Remove leftovers again"))).toBe("Microsoft가 바빠 409로 응답했습니다. 몇 분 기다린 후 [남은 항목 제거]를 선택하세요.");
    expect(txIn("ko", swapped("Save cost again"))).toBe("Microsoft가 바빠 409로 응답했습니다. 몇 분 기다린 후 [비용 절약]을 선택하세요.");
    expect(txIn("ko", swapped("Dehydrate lab again"))).toBe("Microsoft가 바빠 409로 응답했습니다. 몇 분 기다린 후 [랩 정리]를 선택하세요.");
    expect(txIn("ko", swapped("Remove lab abc123's objects again"))).toBe("Microsoft가 바빠 409로 응답했습니다. 몇 분 기다린 후 [랩 abc123의 개체 제거]를 선택하세요.");
    expect(txIn("ko", busy.replace("choose Continue hydrating", "choose Re-check"))).toBe("Microsoft가 바빠 409로 응답했습니다. 몇 분 기다린 후 [다시 점검]을 선택하세요.");
    expect(txIn("ja", swapped("Remove leftovers again"))).toBe("Microsoft がビジーのため 409 が返されました。数分待ってから [残っている項目を削除] を選択してください。");
    // Untouched where nothing was swapped.
    expect(txIn("ko", busy)).toBe("Microsoft가 바빠 409로 응답했습니다. 몇 분 기다린 후 [구축 계속]을 선택하세요.");
    expect(relabel("[구축 계속]으로 다시", "구축 계속", "랩 정리", "ko")).toBe("[랩 정리]로 다시");
    expect(relabel("[구축 계속]은", "구축 계속", "다시 점검", "ko")).toBe("[다시 점검]은");
  });
});
