// Renders src-tauri/dmg/background.html to background.png (660 x 540) and
// background@2x.png (1320 x 1080). dmgbuild joins the two into one image, so
// the window is sharp on Retina screens. Needs `npm ci` (fonts) and Playwright.
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";

// Playwright is not a dependency of the app; use the copy on this machine.
const { chromium } = createRequire(import.meta.url)("playwright");
const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "dmg");
const page = pathToFileURL(path.join(dir, "background.html")).href;
const browser = await chromium.launch();
for (const [scale, name] of [[1, "background.png"], [2, "background@2x.png"]]) {
  const context = await browser.newContext({ viewport: { width: 660, height: 540 }, deviceScaleFactor: scale });
  const tab = await context.newPage();
  await tab.goto(page);
  await tab.evaluate(() => document.fonts.ready);
  await tab.screenshot({ path: path.join(dir, name), omitBackground: false });
  await context.close();
  console.log(`wrote ${name}`);
}
await browser.close();
