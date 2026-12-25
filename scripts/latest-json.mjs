// Writes latest.json, the file the app's updater reads from
// releases/latest/download/latest.json. Run by the Release workflow after the
// installers and their .sig files are collected in one folder:
//   node scripts/latest-json.mjs <folder> <version>
// Every platform the app supports must be there, or this fails the release.
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { updateKey, checkSignature } from "./verify-sigs.mjs";

const [dir, version] = process.argv.slice(2);
if (!dir || !version) {
  console.error("usage: node scripts/latest-json.mjs <folder> <version>");
  process.exit(2);
}

// The repository, from the endpoint the app itself reads.
const conf = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
const endpoint = conf.plugins.updater.endpoints[0];
const repo = endpoint.replace(/\/releases\/latest\/download\/latest\.json$/, "");
if (repo === endpoint) throw new Error(`Unexpected updater endpoint: ${endpoint}`);

// Updater platform key -> the versioned file the release publishes.
const files = {
  "windows-x86_64": `ME7-Lab-Hydrator-${version}-windows-x64-setup.exe`,
  "windows-aarch64": `ME7-Lab-Hydrator-${version}-windows-arm64-setup.exe`,
  "darwin-aarch64": `ME7-Lab-Hydrator-${version}-macos-apple-silicon.app.tar.gz`,
};

// Each signature must verify with the key installed apps trust: otherwise
// every one of them would refuse the update.
const trusted = updateKey(conf.plugins.updater.pubkey);
const platforms = {};
for (const [key, file] of Object.entries(files)) {
  const sig = join(dir, `${file}.sig`);
  if (!existsSync(join(dir, file)) || !existsSync(sig)) throw new Error(`Missing ${file} or its signature: no update for ${key}.`);
  const signature = readFileSync(sig, "utf8").trim();
  const comment = checkSignature(join(dir, file), signature, trusted);
  console.log(`${key}: signature OK (${comment})`);
  platforms[key] = { signature, url: `${repo}/releases/download/v${version}/${file}` };
}

const notesFile = new URL(`../docs/releases/${version}.md`, import.meta.url);
const notes = existsSync(notesFile) ? readFileSync(notesFile, "utf8").trim() : `Microsoft ME7 Lab Hydrator ${version}`;

const latest = { version, notes, pub_date: new Date().toISOString(), platforms };
writeFileSync(join(dir, "latest.json"), JSON.stringify(latest, null, 2) + "\n");
console.log(`latest.json: ${version}, ${Object.keys(platforms).join(", ")}`);
