import { describe, expect, it } from "vitest";

// Download links in the docs must always give the newest release: never a
// link to one version's file, which goes stale with the next release.
const docs = {
  ...(import.meta.glob("../README.md", { eager: true, query: "?raw", import: "default" }) as Record<string, string>),
  ...(import.meta.glob("../docs/*.md", { eager: true, query: "?raw", import: "default" }) as Record<string, string>),
  ...(import.meta.glob("../installer/*.md", { eager: true, query: "?raw", import: "default" }) as Record<string, string>),
};

describe("download links", () => {
  it("reads the docs", () => {
    expect(Object.keys(docs).length).toBeGreaterThan(3);
  });

  it("never point at one version's release", () => {
    for (const [path, text] of Object.entries(docs)) {
      expect(text, path).not.toMatch(/releases\/download\/v?\d+\.\d+/);
      expect(text, path).not.toMatch(/releases\/tag\/v?\d+\.\d+/);
      expect(text, path).not.toMatch(/releases\/latest\/download\/ME7-Lab-Hydrator-\d/);
    }
  });

  it("README offers every platform's newest installer", () => {
    const readme = docs["../README.md"];
    for (const file of ["ME7-Lab-Hydrator-windows-x64-setup.exe", "ME7-Lab-Hydrator-windows-arm64-setup.exe", "ME7-Lab-Hydrator-macos-apple-silicon.dmg"]) {
      expect(readme).toContain(`https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/${file}`);
    }
  });
});
