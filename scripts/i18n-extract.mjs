// Lists the English text the app window can show, for translation.
//
//   node scripts/i18n-extract.mjs          write src/i18n/en.json
//   node scripts/i18n-extract.mjs --check  exit 1 when en.json is out of date
//
// Two sources:
// - The engine (Rust): every string literal outside tests and the command
//   line that reads as prose. Placeholders ({}, {name}, {:.2}) become {0},
//   {1}, ... in order. The window matches these templates at display time, so
//   the engine, the command line and the logs stay in English.
// - The window (TypeScript): the first argument of every t("...") call and
//   the text="..." of every <T> element, and mark("...") for text kept in
//   a constant and translated with t(constant) where it is shown.
// - The computer check (src-tauri/installer/prereqs.ps1): its row details and
//   hints, which the window shows (translated like the engine's text) and the
//   Windows installer shows from src-tauri/installer/prereqs-text.json, which
//   this script writes from the Korean and Japanese catalogs.
import { readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(fileURLToPath(import.meta.url), "..", "..");
const OUT = join(root, "src", "i18n", "en.json");
const PS1 = join(root, "src-tauri", "installer", "prereqs.ps1");
const PS1_TEXT = join(root, "src-tauri", "installer", "prereqs-text.json");

/** Rust files whose text never reaches the window, by name or by folder. */
const SKIP_RUST = new Set(["cli.rs", "main.rs", "tests.rs"]);
const SKIP_RUST_DIRS = new Set(["cli", "tests"]);
/** Short words the engine puts into its sentences, too short to look like text. */
const VALUES = new Set(["{0} (started {1})", "for you", "another computer", "the computer {0}", "includes", "lacks", "already in place", "installed by Intune", "persona {0}", "deleted persona {0} (recycle bin)", "lab group LAB-ME7-{0}", "lab group LAB-ME7-{0}, last run on {1}",
  // The names of what a lab changed, as Dehydrate lists them and its log says "Removing ...".
  // "User {0}", "Group {0}", "{0} for {1}" and "{0} in {1}" match only around a user, a lab group or a VM (src/i18n/index.ts, GUARDED).
  "you", "you (operator)", "your organization", "{0} for you (operator)", "{0} for {1} (the admin who ran the lab)", "AI Gateway Tools User for {0}", "AI Gateway Tools User for agent {0}",
  "Removing {0}…", "{0} (deleted with the resource group)", "{0} for Perception's {1}", "User {0}", "Group {0}", "{0} for {1}", "{0} in {1}",
  // A run that holds the window back, as the window's buttons are refused.
  "{0} is still running. Wait for it to finish, then try again.", "{0} is still running ({1} min so far). It continues on its own; this page shows its progress.",
  // What a running step says while the run changes it, and after its result while the run checks it.
  "Applying…", "Verifying…",
  // What a sentence names where it holds a value: the task a script policy stops ("…, so {1} cannot
  // run here."), and a subscription the account cannot read by name ("… > Subscriptions > {1} > …").
  "the Purview check", "the lab subscription",
  // One role in the list of roles the operator holds.
  "{0}: already held", "{0} (already held)",
  // What an Entra PIM role setting asks for on an active assignment.
  "a ticket number", "multifactor authentication", "an approval", "a justification",
  // How a request to Microsoft got no answer ("Microsoft could not be reached ({0}) at {1}. …").
  "timed out", "could not connect", "network error",
  // The longest active assignment a tenant's PIM policy allows ("… of at most {1}, so some roles end after {2}: …").
  "15 days", "7 days", "1 day",
  // A readiness row's title and the lines of a step's plan that open with capitals and end
  // without a mark: nothing in their form tells them from a name the app gives in the tenant.
  "GSA TLS inspection and agent traffic", "AI Gateway Tools User on it for {0} and you", "AI Gateway Tools User on '{0}' → {1}",
  "AI Gateway Tools User on '{0}' → the agent's Entra agent identity", "AI Gateway Tools User on '{0}' → the agent's Entra agent identity, once Foundry has made it",
  // More names of what a lab changed. "{0} on subscription {1}" matches only around a Defender plan (GUARDED).
  "AI Gateway tool server '{0}'", "{0} on subscription {1}"]);
/**
 * Text earlier versions wrote that a lab still shows: a change's undo hint and
 * a step's result are kept as they were written, so their old wording stays
 * translated after the engine's text changes.
 */
const RETIRED = JSON.parse(readFileSync(join(root, "src", "i18n", "retired.json"), "utf8"));

function walk(dir, ext) {
  return readdirSync(dir).flatMap(name => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return name === "testdata" || name === "i18n" ? [] : walk(path, ext);
    return path.endsWith(ext) ? [path] : [];
  });
}

/** The string literals of Rust source, unescaped, outside comments, char literals and raw strings. */
export function rustStrings(source) {
  const out = [];
  let i = 0;
  const n = source.length;
  while (i < n) {
    const c = source[i];
    if (c === "/" && source[i + 1] === "/") {
      while (i < n && source[i] !== "\n") i++;
    } else if (c === "/" && source[i + 1] === "*") {
      i = source.indexOf("*/", i + 2);
      i = i < 0 ? n : i + 2;
    } else if (c === "r" && /[#"]/.test(source[i + 1] ?? "") && !/[A-Za-z0-9_]/.test(source[i - 1] ?? "")) {
      // Raw string r"..." or r#"..."#: scripts and queries, never shown as prose.
      let j = i + 1;
      let hashes = 0;
      while (source[j] === "#") { hashes++; j++; }
      if (source[j] !== "\"") { i++; continue; }
      const end = source.indexOf("\"" + "#".repeat(hashes), j + 1);
      i = end < 0 ? n : end + 1 + hashes;
    } else if (c === "b" && source[i + 1] === "\"" && !/[A-Za-z0-9_]/.test(source[i - 1] ?? "")) {
      i = skipString(source, i + 1).end;
    } else if (c === "'") {
      // A char literal ('x', '\n', '\'', '"') or a lifetime ('a).
      const m = /^'(\\(u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'])'/.exec(source.slice(i, i + 12));
      i += m ? m[0].length : 1;
    } else if (c === "\"") {
      const { text, end } = skipString(source, i);
      out.push({ text, at: i });
      i = end;
    } else {
      i++;
    }
  }
  return out;
}

function skipString(source, start) {
  let text = "";
  let i = start + 1;
  while (i < source.length && source[i] !== "\"") {
    if (source[i] === "\\") {
      const next = source[i + 1];
      if (next === "\n" || next === "\r") {
        // Line continuation: the newline and the next line's indentation go.
        i += 1;
        while (/\s/.test(source[i] ?? "")) i++;
        continue;
      }
      const simple = { n: "\n", t: "\t", r: "\r", "0": "\0", "\\": "\\", "\"": "\"", "'": "'" }[next];
      if (simple !== undefined) { text += simple; i += 2; continue; }
      if (next === "u") {
        const m = /^\\u\{([0-9a-fA-F]+)\}/.exec(source.slice(i, i + 12));
        if (m) { text += String.fromCodePoint(parseInt(m[1], 16)); i += m[0].length; continue; }
      }
      if (next === "x") { text += String.fromCharCode(parseInt(source.slice(i + 2, i + 4), 16)); i += 4; continue; }
      text += next; i += 2; continue;
    }
    text += source[i++];
  }
  return { text, end: i + 1 };
}

/** {}, {name}, {0}, {:?}, {x:.2} become {0}, {1}, ... in order; {{ and }} stay literal braces. */
export function template(text) {
  let index = 0;
  let out = "";
  for (let i = 0; i < text.length; i++) {
    if (text[i] === "{" && text[i + 1] === "{") { out += "{{"; i++; continue; }
    if (text[i] === "}" && text[i + 1] === "}") { out += "}}"; i++; continue; }
    if (text[i] === "{") {
      const end = text.indexOf("}", i);
      if (end < 0) return null;
      const inner = text.slice(i + 1, end);
      if (!/^[A-Za-z0-9_.]*(:[^}]*)?$/.test(inner)) return null;
      out += `{${index++}}`;
      i = end;
      continue;
    }
    out += text[i];
  }
  return out;
}

/** The words a command-line row opens with (its key, in capitals, before the row's text). */
const CLI_ROW = /^(ALERTS|CHANGES|DOMAIN|HINT|IDENTITY|NOTE|PERCEPTION|RESET|SCENARIO|SENSOR|SERVER|SERVERS|SIGNALS|WAF {2,}|WEAK|WOULD) /;

/**
 * A capitals-led literal that is a sentence for the window: it ends as one, holds two
 * lower-case words in a row, and is neither a command-line row ("KEY text | text"), a text
 * of several lines, nor the description the app writes on what it creates in the tenant.
 */
function acronymSentence(text, plain) {
  return /[.…)]$/.test(plain.trim())
    && /(^|\s)[a-z]+\s[a-z]+/.test(plain)
    && !CLI_ROW.test(text)
    && !text.includes(" | ")
    && !text.includes("\n")
    && !/Managed by Microsoft ME7 Lab Hydrator\.$/.test(text);
}

/** Whether a literal reads as text for people, not code, a query, a URL or a key. */
export function isProse(text) {
  const plain = text.replace(/\{\d+\}/g, "");
  const words = plain.match(/[A-Za-z][A-Za-z'’-]*/g) ?? [];
  if (words.length < 2) return false;
  if (/^(https?:\S*$|\/|\$|[a-z][a-z0-9]*[.:/_-][a-z0-9])/.test(text)) return false;
  // A sentence may open with what it names ("{0} is running on {1} since {2}. Wait for ..."):
  // the code test looks at what follows, which must read as a sentence of its own
  // (three words or more, two of them lower-case in a row), not as a value around a name.
  const named = /^(\{\d+\}[:,]? ?)+/.exec(text);
  const body = named ? text.slice(named[0].length) : text;
  if (named && !(words.length >= 3 && /^[A-Za-z(]/.test(body) && /(^|\s)[a-z]+\s[a-z]+/.test(body.replace(/\{\d+\}/g, "")))) return false;
  if (/\b(eq|ne|and|or) '|\$filter|\$select|=>|::|;\s*$|\|\s*(where|project|summarize|extend)\b/.test(text) || /^\s*[\[{<]/.test(body)) return false;
  if (/^[a-z0-9_.-]+( [a-z0-9_.-]+)*$/.test(plain.trim()) && !/\s[a-z]+\s[a-z]+\s/.test(plain)) return false;
  // Text that opens with capitals or a code ("SPE_E7", "ME7 Lab {0}", "PERCEPTION ..." for the
  // command line) is a name or a command-line row, unless it reads as a sentence that opens
  // with an acronym or the app's name ("VM skipped by choice.", "SSH (port 22) is open to the
  // internet.", "ME7 Lab helpdesk {0} is listed; it can take up to an hour to appear.").
  if (/^[A-Z][A-Z0-9_]+( |$)/.test(text) && !/^[A-Z][a-z]/.test(text) && !/^[A-Z]{2,5} [a-z]+ [a-z]+[ ,]/.test(text) && !acronymSentence(text, plain)) return false;
  // Time zones, permission scopes, resource types, VM sizes, markers: names, not text.
  if (/^[A-Z][A-Za-z]*(\/[A-Za-z0-9_+-]+)+$|Standard Time$|^\(UTC|^[A-Za-z0-9]+(\.[A-Za-z0-9*]+)+$|^Microsoft\.[A-Za-z]|^Standard_|^"[A-Za-z]+":|^[A-Z0-9-]+:$|\.app$|\/$/.test(text)) return false;
  // Command-line answers that the window never shows.
  if (/^Missing --|Pass --|--yes\b/.test(text)) return false;
  return /[A-Za-z]/.test(plain) && (/^[A-Z{"'(]/.test(text) || /\s[a-z]+\s[a-z]+/.test(plain));
}

/**
 * The part of a literal the window matches. A step's portal or settling marker never
 * reaches the window: the text after it does. A message that opens with a report or an
 * error and its full stop ("{error}. Look in Entra for …") is read sentence by sentence,
 * whatever the error holds, so the advice after the stop is a text of its own.
 */
export function shownText(text) {
  return text.trim().replace(/^\{(NEEDS_PORTAL|SETTLING)\}\s*/, "").replace(/^\{[A-Za-z0-9_.]*(:[^}]*)?\}\. (?=[A-Z])/, "");
}

export function engineTemplates() {
  const found = new Set();
  const rustRoot = join(root, "src-tauri", "src");
  for (const file of walk(rustRoot, ".rs")) {
    const [name, ...dirs] = relative(rustRoot, file).split(sep).reverse();
    if (SKIP_RUST.has(name) || dirs.some(dir => SKIP_RUST_DIRS.has(dir))) continue;
    let source = readFileSync(file, "utf8");
    // The first test module ends the text; a test-only timing module does not.
    const tests = source.search(/#\[cfg\(test\)\]\s*\n\s*(pub(\(crate\))? )?mod (?!timing\b)/);
    if (tests >= 0) source = source.slice(0, tests);
    for (const { text } of rustStrings(source)) {
      const t = template(shownText(text));
      if (t && t.length > 2 && (isProse(t) || VALUES.has(t))) found.add(t);
    }
  }
  for (const t of ps1Templates(readFileSync(PS1, "utf8"))) found.add(t);
  for (const t of RETIRED) found.add(t);
  // The names of the preview features, which the window puts into a sentence.
  for (const { name } of JSON.parse(readFileSync(join(rustRoot, "engine", "previews.json"), "utf8"))) found.add(name);
  // Lines the window writes to the log in English, from english("... {0} ...").
  for (const file of walk(join(root, "src"), ".tsx").concat(walk(join(root, "src"), ".ts"))) {
    if (/\.test\.tsx?$/.test(file)) continue;
    for (const s of englishLines(readFileSync(file, "utf8"))) found.add(s);
  }
  return [...found].sort();
}

/**
 * The text prereqs.ps1 shows for people: its string literals that read as prose,
 * outside comments and Say (the log, in English). "$name" and "$(...)" inside
 * a double-quoted string become {0}, {1}, ... in order.
 */
export function ps1Templates(source) {
  const found = new Set();
  for (const line of source.replace(/^\uFEFF/, "").split(/\r?\n/)) {
    const trimmed = line.trim();
    if (trimmed.startsWith("#")) continue;
    // Say writes the log (in English): only what comes before it on the line.
    const say = trimmed.search(/(^|[\s;{(])Say\s/);
    const code = say < 0 ? trimmed : trimmed.slice(0, say);
    let i = 0;
    while (i < code.length) {
      const c = code[i];
      if (c === "#" && /\s/.test(code[i - 1] ?? " ")) break;
      if (c === "'") {
        let text = "";
        let j = i + 1;
        while (j < code.length) {
          if (code[j] === "'" && code[j + 1] === "'") { text += "'"; j += 2; continue; }
          if (code[j] === "'") break;
          text += code[j++];
        }
        add(text.replace(/\{/g, "{{").replace(/\}/g, "}}"));
        i = j + 1;
      } else if (c === "\"") {
        let text = "";
        let j = i + 1;
        let index = 0;
        while (j < code.length && code[j] !== "\"") {
          if (code[j] === "`") { text += code[j + 1] ?? ""; j += 2; continue; }
          if (code[j] === "$" && code[j + 1] === "(") {
            let depth = 0;
            j++;
            do {
              if (code[j] === "(") depth++;
              else if (code[j] === ")") depth--;
              j++;
            } while (j < code.length && depth > 0);
            text += `{${index++}}`;
            continue;
          }
          const name = /^\$(script:|env:)?[A-Za-z_][A-Za-z0-9_]*/.exec(code.slice(j));
          if (name) { text += `{${index++}}`; j += name[0].length; continue; }
          text += code[j] === "{" ? "{{" : code[j] === "}" ? "}}" : code[j];
          j++;
        }
        add(text);
        i = j + 1;
      } else {
        i++;
      }
    }
  }
  function add(text) {
    const t = text.trim();
    // A row's progress in one word: "Checking...", "Installing...".
    if (/^[A-Z][a-z]+\.\.\.$/.test(t)) { found.add(t); return; }
    // Single words, regular expressions, wildcards, markers and settings are
    // code; a URL in a sentence (?LinkId=2124703) is not.
    const bare = t.replace(/https?:\/\/\S+/g, "URL");
    if (!t.includes(" ") || /[|^\\]|\*$|^M?E7[A-Z]|^O=|=\d|Support$/.test(bare)) return;
    // Also "{0}, try {1} of {2}...", "Downloading {0}..." and "Installed - {0}": a row's progress.
    if (isProse(t) || /^\{0\}[ ,]|^[A-Z][a-z]+ (- )?\{\d+\}/.test(t)) found.add(t);
  }
  return [...found];
}

/** english("...") in the window's source: text kept in English (the log), translated where shown. */
export function englishLines(source) {
  const call = /\benglish\(\s*("(?:[^"\\]|\\.)*")/g;
  return [...source.matchAll(call)].map(m => unquote(m[1]));
}

/** t("..."), mark("...") (text kept in a constant, translated where shown), and <T text="..."> in the window's source. */
export function uiStrings(source) {
  const found = [];
  const call = /\b(?:t|mark)\(\s*("(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|`(?:[^`\\$]|\\.)*`)/g;
  const element = /<T\s+(?:[^>]*?\s)?text=("(?:[^"\\]|\\.)*"|\{\s*"(?:[^"\\]|\\.)*"\s*\})/g;
  for (const m of source.matchAll(call)) found.push(unquote(m[1]));
  for (const m of source.matchAll(element)) found.push(unquote(m[1].replace(/^\{\s*|\s*\}$/g, "")));
  return found;
}

function unquote(literal) {
  const body = literal.slice(1, -1);
  return body.replace(/\\(u\{?[0-9a-fA-F]+\}?|.)/g, (_, e) =>
    e[0] === "u" ? String.fromCodePoint(parseInt(e.replace(/[u{}]/g, ""), 16)) : ({ n: "\n", t: "\t" })[e] ?? e);
}

export function windowStrings() {
  const found = new Set();
  // The i18n module's own text ("{first} and {last}") is window text too;
  // the rest of that folder is catalogs and tests.
  const files = walk(join(root, "src"), ".tsx").concat(walk(join(root, "src"), ".ts"), join(root, "src", "i18n", "index.ts"));
  for (const file of files) {
    if (/\.test\.tsx?$/.test(file)) continue;
    for (const s of uiStrings(readFileSync(file, "utf8"))) found.add(s);
  }
  return [...found].sort();
}

export function extract() {
  return { engine: engineTemplates(), window: windowStrings() };
}

/** The Korean and Japanese text of prereqs.ps1, for the Windows installer (it has no window catalog). */
export function ps1Text() {
  const keys = ps1Templates(readFileSync(PS1, "utf8")).sort();
  const out = {};
  for (const lang of ["ko", "ja"]) {
    let engine = {};
    try { engine = JSON.parse(readFileSync(join(root, "src", "i18n", `${lang}.json`), "utf8")).engine ?? {}; } catch { /* not yet */ }
    out[lang] = Object.fromEntries(keys.filter(k => k in engine).map(k => [k, engine[k]]));
  }
  return JSON.stringify(out, null, 1) + "\n";
}

if (process.argv[1] && relative(process.argv[1], fileURLToPath(import.meta.url)) === "") {
  const next = JSON.stringify(extract(), null, 1) + "\n";
  if (process.argv.includes("--check")) {
    // A Windows checkout may turn line endings into CRLF; the text is what counts.
    const lf = text => text.replace(/\r\n/g, "\n");
    let current = "";
    try { current = readFileSync(OUT, "utf8"); } catch { /* missing */ }
    if (lf(current) !== next) {
      console.error("src/i18n/en.json is out of date: run node scripts/i18n-extract.mjs");
      process.exit(1);
    }
    let text = "";
    try { text = readFileSync(PS1_TEXT, "utf8"); } catch { /* missing */ }
    if (lf(text) !== ps1Text()) {
      console.error("src-tauri/installer/prereqs-text.json is out of date: run node scripts/i18n-extract.mjs");
      process.exit(1);
    }
  } else {
    writeFileSync(OUT, next);
    writeFileSync(PS1_TEXT, ps1Text());
    const { engine, window } = extract();
    console.log(`engine ${engine.length} templates, window ${window.length} strings`);
  }
}
