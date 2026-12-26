// Renders the pictures in docs/img from their HTML sources in docs/img/src:
// docs/img/src/<name>.html becomes docs/img/<name>.png, at twice the size
// for sharp screens. Needs `npm ci` (fonts) and Playwright.
//   node scripts/render-doc-images.mjs            every picture
//   node scripts/render-doc-images.mjs hero steps only these
// A source that sets window.languages is drawn once per language: English as
// <name>.png, Korean as <name>.ko.png and so on (the language is the page's
// #hash). Those need a font with Korean and Japanese letters, such as Noto
// Sans CJK.
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import { readdirSync } from "node:fs";
import path from "node:path";

// Playwright is not a dependency of the app; use the copy on this machine.
const { chromium } = createRequire(import.meta.url)("playwright");
const img = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "docs", "img");
const src = path.join(img, "src");
const wanted = process.argv.slice(2);
const names = readdirSync(src).filter(f => f.endsWith(".html")).map(f => f.slice(0, -5)).filter(n => !wanted.length || wanted.includes(n));
const browser = await chromium.launch();
const context = await browser.newContext({ viewport: { width: 1600, height: 900 }, deviceScaleFactor: 2 });
for (const name of names) {
  const tab = await context.newPage();
  const page = pathToFileURL(path.join(src, `${name}.html`)).href;
  await tab.goto(page);
  const languages = await tab.evaluate(() => window.languages ?? ["en"]);
  for (const language of languages) {
    if (language !== "en") {
      await tab.goto(`${page}#${language}`);
      await tab.reload();
    }
    await tab.evaluate(() => document.fonts.ready);
    await tab.waitForTimeout(150);
    const file = language === "en" ? `${name}.png` : `${name}.${language}.png`;
    const frame = await tab.$("#frame");
    await frame.screenshot({ path: path.join(img, file) });
    const box = await frame.boundingBox();
    console.log(`wrote docs/img/${file} (${Math.round(box.width * 2)} x ${Math.round(box.height * 2)})`);
  }
  await tab.close();
}
await browser.close();
