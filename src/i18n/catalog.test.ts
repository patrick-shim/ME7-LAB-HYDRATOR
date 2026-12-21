import { describe, expect, it } from "vitest";
import english from "./en.json";
import ko from "./ko.json";
import ja from "./ja.json";
import { setCatalogForTests, txIn, type Catalog } from ".";

const en = english as { window: string[]; engine: string[] };

const placeholders = (text: string) => [...text.matchAll(/\{(\w+)\}/g)].map(m => m[1]).sort().join(",");

describe("translations", () => {
  it("list every English text the window can show (run node scripts/i18n-extract.mjs after changing text)", async () => {
    // Node's own module, loaded without its types (the window's code has none).
    const { execFileSync } = await import("node:child_process" as string);
    expect(() => execFileSync("node", ["scripts/i18n-extract.mjs", "--check"], { stdio: "pipe" })).not.toThrow();
  });

  for (const [name, catalog] of [["Korean", ko], ["Japanese", ja]] as [string, Catalog][]) {
    it(`${name} has every text, with the same placeholders, and nothing that is no longer used`, () => {
      const missing = [
        ...en.window.filter(text => !(text in catalog.window)).map(text => `window: ${text}`),
        ...en.engine.filter(text => !(text in catalog.engine)).map(text => `engine: ${text}`),
      ];
      expect(missing.slice(0, 20), `${missing.length} missing`).toEqual([]);
      const changed = [
        ...Object.entries(catalog.window).filter(([k, v]) => placeholders(k) !== placeholders(v)),
        ...Object.entries(catalog.engine).filter(([k, v]) => placeholders(k) !== placeholders(v)),
      ].map(([k]) => k);
      expect(changed).toEqual([]);
      const stale = [
        ...Object.keys(catalog.window).filter(k => !en.window.includes(k)),
        ...Object.keys(catalog.engine).filter(k => !en.engine.includes(k)),
      ];
      expect(stale).toEqual([]);
    });
  }

  it("translate the text after a step's portal marker, which the window shows when a step waits for you", () => {
    setCatalogForTests("ko", ko as Catalog);
    setCatalogForTests("ja", ja as Catalog);
    // The engine keeps "NEEDS_PORTAL:" off what it shows; the guide itself is a template.
    const guide = "Microsoft Graph refuses Defender for Identity's sensor API in this tenant, although the lab app has the permission, so the app cannot activate the sensor itself. Activate it in the Defender portal: Settings > Identities > Sensors, the item \"Domain controller ready for activation\" (or the Activation tab), select e7dc-ccb502 and choose Activate (only e7dc-ccb502: a domain controller of an earlier lab can still be listed there after its Dehydrate, and is gone). Then choose Check now or Continue hydrating: the app sees that the sensor runs from the activity Defender for Identity records on e7dc-ccb502 (usually within an hour of activating).";
    expect(txIn("ko", guide)).toMatch(/^랩 앱에 권한이 있는데도 .*e7dc-ccb502을\(를\) 선택한 다음 .*1시간 이내\)\.$/);
    expect(txIn("ja", guide)).toMatch(/^ラボ アプリにアクセス許可があるにもかかわらず.*e7dc-ccb502 を選択し.*1 時間以内\)。$/);
  });
});
