import { afterEach, describe, expect, it } from "vitest";
import { setLang, t, tx } from "./i18n";
import { operationOutcome } from "./lab-view";
import { operationWords } from "./operation-words";

afterEach(() => setLang("en"));

const sources = import.meta.glob<string>("../src-tauri/src/**/*.rs", { query: "?raw", import: "default", eager: true });

/** Every label the engine gives an operation, read from its source. */
function engineLabels(): string[] {
  const files = Object.entries(sources).filter(([path]) => !/\/tests(\/|\.rs$)/.test(path));
  const found = files.flatMap(([, text]) => {
    const source = text.split("#[cfg(test)]")[0];
    const claims = [...source.matchAll(/(?:take_busy|LabWork::start|lablock::acquire|let label = )[^;]*;/g)].map(match => match[0]);
    return claims.flatMap(claim => [...claim.matchAll(/"([A-Z][a-z]+ing [^"]*(?:lab \{|portal|update )[^"]*)"/g)].map(match => match[1]));
  });
  return [...new Set(found.map(label => label.replace(/lab \{[^}]*\}/, "lab 261227-1054").replace("{}", "1.0.77")))].sort();
}

describe("the words for an operation", () => {
  it("knows every operation the engine names, in whole sentences of each language", () => {
    const labels = engineLabels();
    expect(labels).toContain("Dehydrating lab 261227-1054");
    expect(labels).toContain("Putting the WAF policy of lab 261227-1054 back as it started");
    expect(labels).toContain("Working in the Microsoft Defender portal");
    expect(labels).toContain("Installing update 1.0.77");
    expect(labels.length).toBeGreaterThanOrEqual(20);
    for (const label of labels) {
      setLang("en");
      const said = operationWords(label);
      expect(said.over, label).not.toContain("An operation ended");
      expect(said.over).toBe(`${said.name} ended.`);
      for (const [lang, began, over] of [["ko", /시작했습니다\.( 앱이 자동으로 다시 시작됩니다\.)?$/, /끝났습니다\.$/], ["ja", /を開始しました。(アプリは自動的に再起動します。)?$/, /が終了しました。$/]] as const) {
        setLang(lang);
        const words = operationWords(label);
        expect(words.name).not.toBe(said.name);
        // The log keeps the English and is translated where it is shown.
        expect(words.over).toBe(said.over);
        expect(tx(words.began)).toMatch(began);
        expect(tx(words.over)).toMatch(over);
        for (const text of [words.name, tx(words.began), tx(words.over)]) expect(text).not.toMatch(/을\(를\)|이\(가\)|중[:.]|\b(lab|of|started|ended)\b/);
      }
    }
  });

  it("reads as the person sees it in the log", () => {
    setLang("ko");
    expect(tx(operationWords("Dehydrating lab 261227-1054").over)).toBe("랩 261227-1054 정리가 끝났습니다.");
    expect(tx(operationWords("Looking for leftovers of lab 261227-1054").began)).toBe("랩 261227-1054의 남은 항목 찾기를 시작했습니다.");
    expect(tx(operationWords("Hydrating lab 261227-1054").began)).toBe("랩 261227-1054 구축을 시작했습니다.");
    expect(tx(operationWords("Hydrating lab 261227-1054 in another app window or on the command line").began)).toBe("랩 261227-1054 구축을 시작했습니다. 다른 앱 창이나 명령줄에서 실행 중입니다.");
    expect(tx(operationWords("Hydrating lab 261227-1054 in another app window or on the command line").over)).toBe("랩 261227-1054 구축이 끝났습니다.");
    // An operation this version does not know: its name stands on its own.
    expect(tx(operationWords("Polishing lab 261227-1054").over)).toBe("작업이 끝났습니다: Polishing lab 261227-1054.");
  });

  it("names the operation in how a run ended, with the particle that fits", () => {
    const ended = (label: string, ok = true) => operationOutcome(label, [], ok ? { ok: true, value: null } : { ok: false, error: "Quota" }).text;
    expect(ended("Dehydrating lab abc123")).toBe("Dehydrate of lab abc123 finished.");
    setLang("ko");
    expect(ended("Dehydrating lab abc123")).toBe("랩 abc123 정리를 완료했습니다.");
    expect(ended("Hydrating lab abc123")).toBe("랩 abc123 구축을 완료했습니다.");
    expect(ended("Hydrating lab abc123", false)).toBe("랩 abc123 구축이 중지되었습니다: Quota");
    expect(t("The window closes by itself when {operation} ends.", { operation: operationWords("Dehydrating lab abc123").name })).toBe("랩 abc123 정리가 끝나면 창이 저절로 닫힙니다.");
    setLang("ja");
    expect(ended("Dehydrating lab abc123")).toBe("ラボ abc123 の撤去が完了しました。");
  });
});
