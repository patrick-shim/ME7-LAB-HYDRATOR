import { describe, expect, it } from "vitest";

// Read with Node's own module, loaded without its types (the window's code
// has none): the test runner hands out style sheets empty.
const { readFileSync } = await import("node:fs" as string);
const css: string = readFileSync("src/theme.css", "utf8");
const light = css.indexOf(':root[data-theme="light"]');

/** A theme's tokens; the light one starts from the dark one, as in the window. */
function tokens(part: string): Record<string, string> {
  return Object.fromEntries([...part.matchAll(/^\s*(--[\w-]+):\s*([^;]+);/gm)].map(([, name, value]) => [name, value]));
}
const dark = tokens(css.slice(0, light));
const themes = { dark, light: { ...dark, ...tokens(css.slice(light)) } };

const rgb = (hex: string) => [1, 3, 5].map(at => parseInt(hex.slice(at, at + 2), 16));
const mix = (a: number[], b: number[], share: number) => a.map((value, index) => value * share + b[index] * (1 - share));
function luminance(color: number[]): number {
  const [r, g, b] = color.map(value => value / 255).map(value => value <= 0.03928 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
function contrast(a: number[], b: number[]): number {
  const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

// WCAG AA for normal text.
const READABLE = 4.5;

describe.each(Object.entries(themes))("the %s theme", (_, theme) => {
  const journey = Object.keys(theme).filter(name => name.startsWith("--j-"));

  it("keeps the journey's colours readable as text", () => {
    expect(journey).toHaveLength(9);
    for (const name of journey) {
      const colour = rgb(theme[name]);
      const text = mix(colour, rgb(theme["--text"]), parseFloat(theme["--ink"]) / 100);
      expect(contrast(text, rgb(theme["--panel"])), name).toBeGreaterThanOrEqual(READABLE);
      // A state's badge, on its own colour at 16%.
      expect(contrast(text, mix(colour, rgb(theme["--panel"]), 0.16)), `${name} badge`).toBeGreaterThanOrEqual(READABLE);
    }
  });

  it("keeps text, states and chosen buttons readable", () => {
    for (const name of ["--text", "--muted", "--faint", "--accent-text", "--ok", "--ms", "--turn", "--bad", "--info"]) {
      expect(contrast(rgb(theme[name]), rgb(theme["--panel"])), name).toBeGreaterThanOrEqual(READABLE);
    }
    expect(contrast(rgb(theme["--on-beta"]), rgb(theme["--beta"])), "--beta").toBeGreaterThanOrEqual(READABLE);
    for (const name of ["--button-a", "--button-b"]) expect(contrast(rgb(theme["--on-button"]), rgb(theme[name])), name).toBeGreaterThanOrEqual(READABLE);
  });

  it("makes the key pieces of a text and what runs stand out from the text around them", () => {
    for (const ground of ["--panel", "--panel-raised", "--input"]) {
      const at = (name: string) => contrast(rgb(theme[name]), rgb(theme[ground]));
      expect(at("--text-strong"), ground).toBeGreaterThanOrEqual(12);
      expect(at("--text-strong") / at("--muted"), ground).toBeGreaterThanOrEqual(1.8);
      expect(at("--accent-text"), ground).toBeGreaterThanOrEqual(READABLE);
      // The filled chip's edge against what it lies on.
      expect(at("--button-a"), ground).toBeGreaterThanOrEqual(3);
    }
  });
});
