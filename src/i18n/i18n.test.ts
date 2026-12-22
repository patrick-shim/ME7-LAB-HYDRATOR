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

  it("reads a value written straight after a sentence's end as nothing or as more sentences", () => {
    setCatalogForTests("ko", {
      window: {},
      engine: {
        "Microsoft could not be reached ({0}) at {1}. Check the network, then run it again.{2}": "Microsoft({1})에 연결할 수 없습니다({0}). 네트워크를 확인한 후 다시 실행하세요.{2}",
        "This computer gets its proxy from a script. Ask IT for its address.": "이 컴퓨터는 스크립트에서 프록시를 가져옵니다. IT 부서에 주소를 문의하세요.",
        "Azure sees the records for {0}.{1}": "Azure에서 {0}의 레코드를 확인했습니다.{1}",
        "The TXT _dnsauth.{0} and the CNAME {1} at your DNS provider.": "DNS 공급자의 TXT _dnsauth.{0} 및 CNAME {1}.",
        "timed out": "시간 초과",
      },
    });
    // Nothing after the stop: the text still matches, and the value before it is translated.
    expect(txIn("ko", "Microsoft could not be reached (timed out) at https://graph.microsoft.com. Check the network, then run it again.")).toBe(
      "Microsoft(https://graph.microsoft.com)에 연결할 수 없습니다(시간 초과). 네트워크를 확인한 후 다시 실행하세요.",
    );
    // Sentences after it are a message of their own, translated whole.
    expect(txIn("ko", "Microsoft could not be reached (timed out) at https://graph.microsoft.com. Check the network, then run it again. This computer gets its proxy from a script. Ask IT for its address.")).toBe(
      "Microsoft(https://graph.microsoft.com)에 연결할 수 없습니다(시간 초과). 네트워크를 확인한 후 다시 실행하세요. 이 컴퓨터는 스크립트에서 프록시를 가져옵니다. IT 부서에 주소를 문의하세요.",
    );
    // A host name before the stop stays whole, and one after a name's dot is still a value.
    expect(txIn("ko", "Azure sees the records for juice.contoso.com.")).toBe("Azure에서 juice.contoso.com의 레코드를 확인했습니다.");
    expect(txIn("ko", "The TXT _dnsauth.juice.contoso.com and the CNAME juice.contoso.com at your DNS provider.")).toBe("DNS 공급자의 TXT _dnsauth.juice.contoso.com 및 CNAME juice.contoso.com.");
  });

  it("keeps a value's brackets closed, and reads its last sentence with the stop its template took", () => {
    setCatalogForTests("ko", {
      window: {},
      engine: {
        "Not tried: {0}. {1} once that is fixed.": "시도하지 않음: {0}. 문제가 해결되면 {1}.",
        "the network was lost ({0})": "네트워크 연결이 끊김({0})",
        "Microsoft could not be reached at {0}. Check the network, then run it again.": "Microsoft({0})에 연결할 수 없습니다. 네트워크를 확인한 후 다시 실행하세요.",
        "Run it again": "다시 실행",
        "Microsoft did not delete it ({0}); {1}.": "Microsoft가 삭제하지 않았습니다({0}). {1}.",
        "Microsoft answered {0}: {1}.": "Microsoft가 {0} 코드로 응답했습니다: {1}.",
        "delete it in the admin center: Agents > Blueprints": "관리 센터의 Agents > Blueprints에서 직접 삭제하세요",
        "Microsoft asks you to sign in again for {0} (extra verification, or the sign-in ended).": "Microsoft에서 {0}에 대해 다시 로그인하도록 요청합니다(추가 인증이 필요하거나 로그인 세션이 종료되었습니다).",
        "Permission required: {0}": "필요한 권한: {0}",
      },
    });
    // The first value does not end at the full stop inside its bracket.
    expect(txIn("ko", "Not tried: the network was lost (Microsoft could not be reached at https://graph.microsoft.com. Check the network, then run it again). Run it again once that is fixed.")).toBe(
      "시도하지 않음: 네트워크 연결이 끊김(Microsoft(https://graph.microsoft.com)에 연결할 수 없습니다. 네트워크를 확인한 후 다시 실행하세요). 문제가 해결되면 다시 실행.",
    );
    // A value with a text of its own as written keeps it; one whose sentence needs its stop gets it.
    expect(txIn("ko", "Microsoft did not delete it (Microsoft answered 500: The service is busy); delete it in the admin center: Agents > Blueprints.")).toBe(
      "Microsoft가 삭제하지 않았습니다(Microsoft가 500 코드로 응답했습니다: The service is busy). 관리 센터의 Agents > Blueprints에서 직접 삭제하세요.",
    );
    // A bracket that opens after one that closed does not start a sentence.
    expect(txIn("ko", "Permission required: Microsoft asks you to sign in again for Microsoft Graph (write) (extra verification, or the sign-in ended).")).toBe(
      "필요한 권한: Microsoft에서 Microsoft Graph (write)에 대해 다시 로그인하도록 요청합니다(추가 인증이 필요하거나 로그인 세션이 종료되었습니다).",
    );
    // Microsoft's words cut inside a bracket still match, as any text.
    expect(txIn("ko", "Permission required: Microsoft asks you to sign in again for Azure (extra verification, or the sign-in ended).")).toContain("필요한 권한: Microsoft에서 Azure에 대해");
    expect(txIn("ko", "Microsoft did not delete it (The Installer met an error (code); delete it in the admin center: Agents > Blueprints.")).toBe(
      "Microsoft가 삭제하지 않았습니다(The Installer met an error (code). 관리 센터의 Agents > Blueprints에서 직접 삭제하세요.",
    );
  });

  it("does not take the first half of a bracket that runs over two sentences for a whole message", () => {
    setCatalogForTests("ko", {
      window: {},
      engine: {
        "Dehydrate stopped: {0}.": "정리가 중단되었습니다: {0}.",
        "the network was lost ({0})": "네트워크 연결이 끊김({0})",
        "Microsoft could not be reached at {0}. Check the network, then run it again.": "Microsoft({0})에 연결할 수 없습니다. 네트워크를 확인한 후 다시 실행하세요.",
        "Choose Dehydrate lab again.": "[랩 정리]를 다시 선택하세요.",
        "Could not delete {0}.": "{0}을(를) 삭제하지 못했습니다.",
      },
    });
    const stopped = "Dehydrate stopped: the network was lost (Microsoft could not be reached at https://graph.microsoft.com. Check the network, then run it again).";
    const shown = "정리가 중단되었습니다: 네트워크 연결이 끊김(Microsoft(https://graph.microsoft.com)에 연결할 수 없습니다. 네트워크를 확인한 후 다시 실행하세요).";
    // "Dehydrate stopped: {0}." fits the line up to the full stop inside the bracket: the reason is read whole, not cut there.
    expect(txIn("ko", stopped)).toBe(shown);
    // The same after a sentence of its own.
    expect(txIn("ko", `Choose Dehydrate lab again. ${stopped}`)).toBe(`[랩 정리]를 다시 선택하세요. ${shown}`);
    // A bracket that Microsoft's words left open, and nothing after it closes, is still read sentence by sentence.
    expect(txIn("ko", "Dehydrate stopped: Microsoft said (code 5. Choose Dehydrate lab again.")).toBe("정리가 중단되었습니다: Microsoft said (code 5. [랩 정리]를 다시 선택하세요.");
    expect(txIn("ko", "Could not delete vm-1 (the lab VM. Choose Dehydrate lab again.")).toBe("vm-1 (the lab VM을(를) 삭제하지 못했습니다. [랩 정리]를 다시 선택하세요.");
  });

  it("translates whole sentences that stand after a sentence of the same text", () => {
    setCatalogForTests("ko", {
      window: {},
      engine: {
        "Version {0} is available. {1}": "버전 {0}을(를) 사용할 수 있습니다. {1}",
        "The app runs from the disk image: it cannot update itself there. Move it to Applications, then open it again.": "앱이 디스크 이미지에서 실행 중이라 스스로 업데이트할 수 없습니다. 응용 프로그램 폴더로 옮긴 다음 다시 여세요.",
      },
    });
    expect(txIn("ko", "Version 1.0.44 is available. The app runs from the disk image: it cannot update itself there. Move it to Applications, then open it again.")).toBe(
      "버전 1.0.44을(를) 사용할 수 있습니다. 앱이 디스크 이미지에서 실행 중이라 스스로 업데이트할 수 없습니다. 응용 프로그램 폴더로 옮긴 다음 다시 여세요.",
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
  it("names the removal's own button in the sentences Dehydrate words with its own", () => {
    const later = "Choose Dehydrate lab again in 15 minutes to confirm it is gone.";
    const look = "Look at it in the Azure portal (its activity log says why the delete failed), then choose Dehydrate lab again.";
    const still = "Azure is still deleting it; this can take half an hour, and costs stop as it goes.";
    setCatalogForTests("ko", {
      window: { "Continue hydrating": "구축 계속", "Remove leftovers": "남은 항목 제거", "Save cost": "비용 절약", "Dehydrate lab": "랩 정리", "Remove lab {lab}'s objects": "랩 {lab}의 개체 제거" },
      engine: {
        [later]: "15분 후 [랩 정리]를 다시 선택하여 삭제되었는지 확인하세요.",
        [look]: "Azure Portal에서 확인하세요(활동 로그에 삭제가 실패한 이유가 있습니다). 그런 다음 [랩 정리]를 다시 선택하세요.",
        [still]: "Azure에서 아직 삭제하는 중입니다.",
        "Still being deleted:": "아직 삭제 중:",
      },
    });
    setCatalogForTests("ja", {
      window: { "Continue hydrating": "構築を続ける", "Remove leftovers": "残っている項目を削除", "Dehydrate lab": "ラボを撤去" },
      engine: { [later]: "15 分後にもう一度 [ラボを撤去] を選択して、削除されたことを確認してください。" },
    });
    const named = (sentence: string, again: string) => sentence.replace("Dehydrate lab again", again);
    expect(txIn("ko", named(later, "Remove leftovers again"))).toBe("15분 후 [남은 항목 제거]를 다시 선택하여 삭제되었는지 확인하세요.");
    expect(txIn("ko", named(later, "Save cost again"))).toBe("15분 후 [비용 절약]을 다시 선택하여 삭제되었는지 확인하세요.");
    // A lab's id holds a hyphen.
    expect(txIn("ko", named(look, "Remove lab 20261221-2100's objects again"))).toBe(
      "Azure Portal에서 확인하세요(활동 로그에 삭제가 실패한 이유가 있습니다). 그런 다음 [랩 20261221-2100의 개체 제거]를 다시 선택하세요.",
    );
    expect(txIn("ko", `Still being deleted: ${still} ${named(later, "Remove leftovers again")}`)).toBe(
      "아직 삭제 중: Azure에서 아직 삭제하는 중입니다. 15분 후 [남은 항목 제거]를 다시 선택하여 삭제되었는지 확인하세요.",
    );
    expect(txIn("ja", named(later, "Remove leftovers again"))).toBe("15 分後にもう一度 [残っている項目を削除] を選択して、削除されたことを確認してください。");
    // Dehydrate's own sentence stays as translated.
    expect(txIn("ko", later)).toBe("15분 후 [랩 정리]를 다시 선택하여 삭제되었는지 확인하세요.");
    // A sentence nobody translated keeps the button it names.
    expect(txIn("ko", "Press Remove leftovers again at noon.")).toBe("Press Remove leftovers again at noon.");
  });
});
