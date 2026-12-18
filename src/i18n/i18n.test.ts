import { afterEach, describe, expect, it } from "vitest";
import { pickLang, setCatalogForTests, setLang, t, txIn } from ".";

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

  it("leaves no space after a Japanese full stop where the engine's value began with one", () => {
    setCatalogForTests("ja", { window: {}, engine: { "Could not delete {0}.{1}": "{0} を削除できませんでした。{1}" } });
    expect(txIn("ja", "Could not delete vm-1. Microsoft said: busy")).toBe("vm-1 を削除できませんでした。Microsoft said: busy");
  });
});
