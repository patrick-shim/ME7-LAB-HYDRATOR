import { describe, expect, it } from "vitest";
import previews from "../src-tauri/src/engine/previews.json";

const { readFileSync } = await import("node:fs" as string);

/** The window's own marks (outside Hydrate's steps) name a feature as the engine's list does. */
describe("the beta api marks of the pages", () => {
  it.each(["src/ReadinessPanel.tsx", "src/practice/PlaybooksPage.tsx", "src/practice/WebAppPage.tsx", "src/practice/SignalsPage.tsx"])("%s names a feature of the list", file => {
    const names = [...(readFileSync(file, "utf8") as string).matchAll(/(?:beta=\{|"connector-[a-z]+": )\["([^"]+)"\]/g)].map(match => match[1]);
    expect(names.length).toBeGreaterThan(0);
    for (const name of names) expect(previews.map(preview => preview.name)).toContain(name);
  });
});
