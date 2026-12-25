import { describe, expect, it } from "vitest";

// The app is Microsoft ME7 Lab Hydrator, and everything a lab makes says ME7.
// Up to 1.0.61 it was E7 Lab Hydrator with "e7lab" names. Only the places
// below still know those, to take over an earlier install and to continue,
// check and remove a lab that was built with them. A new place here means a
// name was missed: write it with ME7 (engine/naming.rs turns it into the
// earlier one for an earlier lab).
const KNOWS_EARLIER = [
  ".github/workflows/update-test.yml",
  "docs/cli.md",
  "docs/install-for-colleagues.md",
  "docs/lab-reference.md",
  "docs/setup.md",
  "docs/support.md",
  "scripts/install-mac.sh",
  "scripts/install-test-mac.sh",
  "scripts/install-test.ps1",
  "src-tauri/installer/earlier-name.nsh",
  "src-tauri/dmg/Open me first.txt",
  "src-tauri/src/auth.rs",
  "src-tauri/src/cli/sign_in.rs",
  "src-tauri/src/engine/identity.rs",
  "src-tauri/src/engine/ledger.rs",
  "src-tauri/src/engine/mcp.rs",
  "src-tauri/src/engine/mod.rs",
  "src-tauri/src/engine/naming.rs",
  "src-tauri/src/engine/scenarios.rs",
  "src-tauri/src/engine/steps/session_host.rs",
  "src-tauri/src/lib.rs",
  "src-tauri/src/profiles.rs",
  "src-tauri/src/tenantlab.rs",
  "src-tauri/src/tenantsetup.rs",
  "src-tauri/templates/bootstrap.ps1",
  "src/naming.ts",
  "src/remembered.ts",
];

const files = import.meta.glob(
  [
    "../*.{md,json,html}", "../docs/*.md", "../docs/img/src/*.html", "../installer/*", "../scripts/*", "../src/**/*.{ts,tsx,css}",
    "../src-tauri/tauri.conf.json", "../src-tauri/Cargo.toml", "../src-tauri/capabilities/*", "../src-tauri/dmg/*.{html,txt,py}",
    "../src-tauri/installer/*.{nsi,nsh,ps1,json,cmd}", "../src-tauri/src/**/*.{rs,py}", "../src-tauri/templates/**/*.{ps1,json}", "../.github/workflows/*.yml",
    "!../package-lock.json", "!../src/**/*.test.*", "!../src-tauri/src/**/tests.rs", "!../src-tauri/src/**/tests/**",
  ],
  { eager: true, query: "?raw", import: "default", exhaustive: true },
) as Record<string, string>;

const EARLIER = /(?<![Mm])(e7lab|E7 Lab|E7Lab|E7LAB|LAB-E7|e7-lab|E7-Lab|e7dc-|e7ws-|aigw-e7|kv-e7|ste7|(?<!365 )E7 lab(?!el))/;

/** As the repository names the file; this one is in src. */
const inRepo = (path: string) => (path.startsWith("./") ? `src/${path.slice(2)}` : path.slice(3));

/** A Rust file without the tests at its end: they also cover earlier labs. */
const shipped = (path: string, text: string) => (path.endsWith(".rs") ? text.split(/#\[cfg\(test\)\]\s*\n(?:#\[[^\n]*\n)*(?:pub )?mod /)[0] : text);

describe("names of before 1.0.62", () => {
  const found = Object.entries(files)
    .map(([path, text]) => [inRepo(path), shipped(path, text).split("\n").filter(line => EARLIER.test(line))] as const)
    .filter(([, lines]) => lines.length);

  it("reads the whole repository", () => {
    const paths = Object.keys(files).map(inRepo);
    for (const part of ["README.md", "src-tauri/src/engine/naming.rs", "src-tauri/installer/installer.nsi", ".github/workflows/release.yml", "src/App.tsx"]) expect(paths).toContain(part);
  });

  it("are left only where an earlier app or lab is taken over", () => {
    expect(found.filter(([path]) => !KNOWS_EARLIER.includes(path)).map(([path, lines]) => `${path}: ${lines[0].trim().slice(0, 160)}`)).toEqual([]);
  });

  it("has no place on the list that no longer needs it", () => {
    const paths = found.map(([path]) => path);
    expect(KNOWS_EARLIER.filter(path => !paths.includes(path))).toEqual([]);
  });
});
