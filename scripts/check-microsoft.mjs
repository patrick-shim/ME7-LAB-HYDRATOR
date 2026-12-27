// Compares the preview features the app uses (src-tauri/src/engine/previews.json)
// with what Microsoft publishes: Microsoft Graph's metadata and Azure's API
// specifications. Exit code 1 when something the app uses is gone, renamed or
// has an end date. Reads public files only; no tenant is involved.
//   node scripts/check-microsoft.mjs
import { execFileSync } from "node:child_process";
import { appendFileSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(fileURLToPath(import.meta.url), "..", "..");
const METADATA = "https://raw.githubusercontent.com/microsoftgraph/msgraph-metadata/master";
const BETA = `${METADATA}/clean_beta_metadata/cleanMetadataWithDescriptionsAndAnnotationsAndErrorsbeta.xml`;
const V1 = `${METADATA}/clean_v10_metadata/cleanMetadataWithDescriptionsAndAnnotationsAndErrorsv1.0.xml`;
const SPECS = "https://github.com/Azure/azure-rest-api-specs";

/** The types of a Graph metadata file with their members, the names of its links, and its end dates. */
export function graphModel(xml) {
  const types = new Map();
  const links = new Set();
  const removals = new Map();
  let namespace = "";
  let type = null;
  let target = "";
  for (const line of xml.split("\n")) {
    const tag = line.match(/<(\/?)(\w+)([^>]*?)(\/?)>/);
    if (!tag) continue;
    const [, close, name, rest, empty] = tag;
    const value = key => rest.match(new RegExp(`(?:^|\\s)${key}="([^"]*)"`))?.[1];
    if (name === "Schema" && !close) namespace = value("Namespace");
    else if (["EntityType", "ComplexType", "EnumType"].includes(name)) {
      if (close) type = null;
      else {
        const found = { base: value("BaseType")?.replace(/^graph\./, "microsoft.graph."), members: new Set() };
        types.set(`${namespace}.${value("Name")}`, found);
        type = empty ? null : found;
      }
    } else if (["Property", "NavigationProperty", "Member"].includes(name) && !close) {
      type?.members.add(value("Name"));
      if (name === "NavigationProperty") links.add(value("Name"));
    } else if (name === "Annotations") target = close ? "" : (value("Target") ?? "").replace(/^graph\./, "microsoft.graph.");
    else if (name === "PropertyValue" && value("Property") === "RemovalDate" && target) removals.set(target, value("Date"));
  }
  return { types, links, removals };
}

/** Whether a type, or one it is based on, has the member. */
function has(model, name, member) {
  for (let type = model.types.get(name); type; type = model.types.get(type.base)) if (type.members.has(member)) return true;
  return false;
}

/** What changed for one Graph preview: `gone` needs work now, `news` is worth knowing. */
export function graphChanges(preview, beta, v1) {
  const gone = [];
  const news = [];
  const link = preview.graph.split("/").pop();
  let everythingInV1 = true;
  for (const [name, members] of Object.entries(preview.types)) {
    if (!beta.types.has(name)) {
      gone.push(`${name} is gone from Microsoft Graph beta`);
      continue;
    }
    for (const member of members) {
      if (!has(beta, name, member)) gone.push(`${name} no longer has ${member}`);
      if (!has(v1, name, member)) everythingInV1 = false;
    }
    for (const at of [name, ...members.map(member => `${name}/${member}`)]) {
      if (beta.removals.has(at)) gone.push(`Microsoft removes ${at} on ${beta.removals.get(at)}`);
    }
  }
  if (everythingInV1 && v1.links.has(link)) news.push("everything it uses is in Microsoft Graph v1.0 now: move it there");
  return { gone, news };
}

/** The same for one Azure preview, from the paths of the specification repository. */
export function azureChanges(preview, paths) {
  const { version, specs, type } = preview.azure;
  const files = paths.filter(path => path.startsWith(`specification/${specs}/`) && !path.includes("/examples/"));
  const versions = files.map(path => path.match(/\/(stable|preview)\/(\d{4}-\d{2}-\d{2}(?:-preview)?)\/(.+)$/)).filter(Boolean);
  if (!versions.some(([, , of]) => of === version)) return { gone: [`Azure's specifications no longer hold ${version}`], news: [] };
  // Only a file named after the type says that a version has it.
  const own = type?.split("/").pop().toLowerCase();
  const stable = versions.filter(([, kind, , file]) => kind === "stable" && own && file.toLowerCase() === `${own}.json`).map(([, , of]) => of).sort().pop();
  return { gone: [], news: stable && stable > version ? [`there is a stable version, ${stable}: look whether it can replace ${version}`] : [] };
}

async function text(url) {
  const response = await fetch(url, { signal: AbortSignal.timeout(60_000) });
  if (!response.ok) throw new Error(`${url} answered ${response.status}`);
  return response.text();
}

function specPaths(folders) {
  const dir = mkdtempSync(join(tmpdir(), "azure-specs-"));
  try {
    execFileSync("git", ["clone", "-q", "--filter=tree:0", "--depth", "1", "--no-checkout", SPECS, dir], { stdio: "inherit" });
    return execFileSync("git", ["-C", dir, "ls-tree", "-r", "--name-only", "HEAD", ...folders], { encoding: "utf8", maxBuffer: 1 << 28 }).split("\n");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

async function main() {
  const previews = JSON.parse(readFileSync(join(root, "src-tauri", "src", "engine", "previews.json"), "utf8"));
  const folders = [...new Set(previews.filter(p => p.azure).map(p => `specification/${p.azure.specs}`))];
  const [beta, v1] = (await Promise.all([text(BETA), text(V1)])).map(graphModel);
  const paths = specPaths(folders);
  // A file that moved would look like everything gone at once.
  if (beta.types.size < 1000 || v1.types.size < 500 || paths.length < 100) throw new Error("Microsoft's files could not be read as expected");
  let failed = false;
  const report = [];
  for (const preview of previews) {
    // Another service's beta address: Microsoft publishes nothing to compare it with.
    if (preview.service) { report.push(`| ${preview.name} | not checked: Microsoft publishes no description of it |`); continue; }
    const { gone, news } = preview.graph ? graphChanges(preview, beta, v1) : azureChanges(preview, paths);
    for (const what of gone) console.log(`::error::${preview.name}: ${what}. Steps: ${preview.steps.join(", ")}.`);
    for (const what of news) console.log(`::notice::${preview.name}: ${what}.`);
    failed ||= gone.length > 0;
    report.push(`| ${preview.name} | ${gone.join("; ") || news.join("; ") || "as the app uses it"} |`);
  }
  const table = ["| Preview feature | Now |", "|---|---|", ...report].join("\n");
  console.log(table);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${table}\n`);
  if (failed) process.exitCode = 1;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) await main();
