// Checks the notice file before it is signed, and its signature after.
//   node scripts/check-notices.mjs <notices.json> [<the published one>]
//   node scripts/check-notices.mjs <notices.json> --signed
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { checkSignature, updateKey } from "./verify-sigs.mjs";

const root = join(fileURLToPath(import.meta.url), "..", "..");
const DAYS = 90;

/** What is wrong with a notice file, given the published one and today. */
export function problems(file, published, today) {
  const found = [];
  if (file.kind !== "me7-lab-hydrator-notices") found.push("kind must be me7-lab-hydrator-notices");
  if (!Number.isInteger(file.serial) || file.serial < 1) found.push("serial must be a whole number from 1");
  if (published && !(file.serial > published.serial)) found.push(`serial must be above the published one, ${published.serial}`);
  if (!Array.isArray(file.notices) || file.notices.length > 5) found.push("notices must be a list of at most 5");
  const last = new Date(today.getTime() + DAYS * 86_400_000);
  for (const notice of Array.isArray(file.notices) ? file.notices : []) {
    const say = text => found.push(`${notice.id || "a notice without an id"}: ${text}`);
    if (!notice.id) say("needs an id");
    const until = new Date(`${notice.until}T23:59:59Z`);
    if (!/^\d{4}-\d{2}-\d{2}$/.test(notice.until ?? "") || Number.isNaN(until.getTime())) say("until must be a day, such as 2027-01-31");
    else if (until < today) say("until is over already");
    else if (new Date(`${notice.until}T00:00:00Z`) > last) say(`until is more than ${DAYS} days away: the app would not show it`);
    if (notice.pause && !(notice.steps?.length > 0)) say("pause needs the steps that wait");
    for (const lang of ["en", "ko", "ja"]) {
      const text = notice.text?.[lang];
      if (typeof text !== "string" || !text.trim()) say(`needs its text in ${lang}`);
      else if (text.length > 600) say(`its text in ${lang} is longer than 600 characters`);
    }
  }
  return found;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const [path, second] = process.argv.slice(2);
  if (second === "--signed") {
    const { pubkey } = JSON.parse(readFileSync(join(root, "src-tauri", "tauri.conf.json"), "utf8")).plugins.updater;
    checkSignature(path, readFileSync(`${path}.sig`, "utf8"), updateKey(pubkey));
    console.log("Signed with the app's key.");
  } else {
    const published = second && existsSync(second) ? JSON.parse(readFileSync(second, "utf8")) : null;
    const found = problems(JSON.parse(readFileSync(path, "utf8")), published, new Date());
    for (const problem of found) console.error(`::error::${problem}`);
    if (found.length) process.exit(1);
    console.log("The notice file is ready to sign.");
  }
}
