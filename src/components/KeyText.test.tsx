import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import ja from "../i18n/ja.json";
import ko from "../i18n/ko.json";
import { KeyText, keyParts } from "./KeyText";

const keys = (text: string) => keyParts(text).filter((_, index) => index % 2 === 1);

describe("what to look for in a longer text", () => {
  it("finds names, buttons, the way to a page, addresses, machines, times and prices", () => {
    expect(keys("In Outlook as admin@contoso.onmicrosoft.com, open the test phish \"Pay now\" and choose Report > Report phishing: within minutes Defender raises the alert."))
      .toEqual(["admin@contoso.onmicrosoft.com", "\"Pay now\"", "Report > Report phishing", "within minutes"]);
    expect(keys("Choose the alert Defender raised on me7-1227-1054 about domain me7lab.internal, after up to 4 weeks. It costs US$1,250.50, a month."))
      .toEqual(["me7-1227-1054", "me7lab.internal", "up to 4 weeks", "US$1,250.50"]);
    expect(keys("From 1 January 2027 it costs more.").concat(keys("2027년 1월 1일부터 월 약 US$12, 그 다음 US$40입니다."))).toEqual(["1 January 2027", "2027년 1월 1일", "US$12", "US$40"]);
    expect(keys("Then choose Continue hydrating for the steps that are left, or choose Sign in again and choose Do it for me."))
      .toEqual(["Continue hydrating", "Sign in again", "Do it for me"]);
    expect(keys("[보고] > [피싱 보고](Report > Report phishing)를 선택하세요. 몇 분 안에 끝나고 최대 4주의 학습 기간이 있습니다. Defender 포털의 Settings > Identities > Sensors에서 확인하세요."))
      .toEqual(["[보고] > [피싱 보고](Report > Report phishing)", "몇 분 안", "최대 4주", "Settings > Identities > Sensors"]);
    expect(keys("[構築を続ける] を選択してください。最大 1 時間かかります。")).toEqual(["[構築を続ける]", "最大 1 時間"]);
  });

  it("takes the end of a name such as IPv4 for no number of weeks", () => {
    expect(keys("도구의 공용 IPv4 주소 하나만 허용합니다. 최대 4주 걸립니다.")).toEqual(["최대 4주"]);
  });

  it("leaves every text whole, and most of it quiet, in every language", () => {
    for (const texts of [Object.keys({ ...ko.window, ...ko.engine }), Object.values({ ...ko.window, ...ko.engine }), Object.values({ ...ja.window, ...ja.engine })]) {
      const long = texts.filter(text => text.length > 60);
      for (const text of long) expect(keyParts(text).join("")).toBe(text);
      expect(long.map(text => keys(text).join("").length).reduce((a, b) => a + b) / long.join("").length).toBeLessThan(0.15);
    }
  });

  it("keeps the elements in a text as they are", () => {
    expect(renderToStaticMarkup(<KeyText as="span" className="field-hint">{"Wait 5 minutes."}{" "}<button>Go</button></KeyText>))
      .toBe("<span class=\"field-hint\">Wait <b class=\"key\">5 minutes</b>. <button>Go</button></span>");
  });
});
