import { afterEach, describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { LeftoverName } from "./DehydratePage";
import { leftoverByLabel } from "./cleanup";
import { setLang, txIn } from "./i18n";

describe("what a leftover removal could not remove", () => {
  afterEach(() => setLang("en"));
  const list = [
    { kind: "Azure resource group", name: "rg-e7lab-abc123" },
    { kind: "Azure Front Door", name: "Azure Front Door e7lab-juice-fd and WAF policy e7labjuicewaf (resource group rg-e7lab-juice-waf)" },
  ];

  // The result names each item by the engine's joined label, which has no text
  // of its own: the kind was shown in English under a list that showed it translated.
  it("shows the kind in the window's language and the name as it is", () => {
    for (const lang of ["ko", "ja"] as const) {
      setLang(lang);
      const kind = txIn(lang, "Azure resource group");
      expect(kind).not.toBe("Azure resource group");
      const html = renderToStaticMarkup(<LeftoverName parts={leftoverByLabel("Azure resource group rg-e7lab-abc123", list)} label="Azure resource group rg-e7lab-abc123" />);
      expect(html).toBe(`<span class="kind-tag">${kind}</span><strong>rg-e7lab-abc123</strong>`);
      // Front Door's label says its kind itself: one text, no kind beside it.
      const frontDoor = renderToStaticMarkup(<LeftoverName parts={leftoverByLabel(list[1].name, list)} label={list[1].name} />);
      expect(frontDoor).toBe(`<strong>${txIn(lang, list[1].name)}</strong>`);
      expect(frontDoor).not.toContain("kind-tag");
      expect(frontDoor).not.toContain("and WAF policy");
    }
  });

  it("shows a label no listed item has as the engine wrote it", () => {
    expect(renderToStaticMarkup(<LeftoverName parts={leftoverByLabel("Entra group LAB-E7-zzz999", list)} label="Entra group LAB-E7-zzz999" />)).toBe("<strong>Entra group LAB-E7-zzz999</strong>");
  });
});
