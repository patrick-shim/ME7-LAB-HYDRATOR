import { describe, expect, it } from "vitest";
import english from "./en.json";
import ko from "./ko.json";
import ja from "./ja.json";
import type { Catalog } from ".";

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
});
