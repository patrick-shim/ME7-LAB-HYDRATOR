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
import { readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(fileURLToPath(import.meta.url), "..", "..");
const OUT = join(root, "src", "i18n", "en.json");

/** Rust files whose text never reaches the window. */
const SKIP_RUST = new Set(["cli.rs", "main.rs", "tests.rs"]);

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

/** Whether a literal reads as text for people, not code, a query, a URL or a key. */
export function isProse(text) {
  const plain = text.replace(/\{\d+\}/g, "");
  const words = plain.match(/[A-Za-z][A-Za-z'’-]*/g) ?? [];
  if (words.length < 2) return false;
  if (/^(https?:|\/|\$|[a-z][a-z0-9]*[.:/_-][a-z0-9])/.test(text)) return false;
  if (/\b(eq|ne|and|or) '|\$filter|\$select|=>|::|;\s*$|\|\s*(where|project|summarize|extend)\b|^\s*[\[{<]/.test(text)) return false;
  if (/^[a-z0-9_.-]+( [a-z0-9_.-]+)*$/.test(plain.trim()) && !/\s[a-z]+\s[a-z]+\s/.test(plain)) return false;
  if (/^[A-Z][A-Z0-9_]+( |$)/.test(text) && !/^[A-Z][a-z]/.test(text)) return false;
  // Time zones, permission scopes, resource types, VM sizes, markers: names, not text.
  if (/^[A-Z][A-Za-z]*(\/[A-Za-z0-9_+-]+)+$|Standard Time$|^\(UTC|^[A-Za-z0-9]+(\.[A-Za-z0-9*]+)+$|^Microsoft\.[A-Za-z]|^Standard_|^"[A-Za-z]+":|^[A-Z0-9-]+:$|\.app$|\/$/.test(text)) return false;
  // Command-line answers that the window never shows.
  if (/^Missing --|Pass --|--yes\b/.test(text)) return false;
  return /[A-Za-z]/.test(plain) && (/^[A-Z{"'(]/.test(text) || /\s[a-z]+\s[a-z]+/.test(plain));
}

export function engineTemplates() {
  const found = new Set();
  for (const file of walk(join(root, "src-tauri", "src"), ".rs")) {
    const name = file.split(sep).pop();
    if (SKIP_RUST.has(name)) continue;
    let source = readFileSync(file, "utf8");
    const tests = source.search(/#\[cfg\(test\)\]\s*\n\s*(pub(\(crate\))? )?mod /);
    if (tests >= 0) source = source.slice(0, tests);
    for (const { text } of rustStrings(source)) {
      const t = template(text.trim());
      if (t && t.length > 2 && isProse(t)) found.add(t);
    }
  }
  // Lines the window writes to the log in English, from english("... {0} ...").
  for (const file of walk(join(root, "src"), ".tsx").concat(walk(join(root, "src"), ".ts"))) {
    if (/\.test\.tsx?$/.test(file)) continue;
    for (const s of englishLines(readFileSync(file, "utf8"))) found.add(s);
  }
  return [...found].sort();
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
  for (const file of walk(join(root, "src"), ".tsx").concat(walk(join(root, "src"), ".ts"))) {
    if (/\.test\.tsx?$/.test(file)) continue;
    for (const s of uiStrings(readFileSync(file, "utf8"))) found.add(s);
  }
  return [...found].sort();
}

export function extract() {
  return { engine: engineTemplates(), window: windowStrings() };
}

if (process.argv[1] && relative(process.argv[1], fileURLToPath(import.meta.url)) === "") {
  const next = JSON.stringify(extract(), null, 1) + "\n";
  if (process.argv.includes("--check")) {
    let current = "";
    try { current = readFileSync(OUT, "utf8"); } catch { /* missing */ }
    if (current !== next) {
      console.error("src/i18n/en.json is out of date: run node scripts/i18n-extract.mjs");
      process.exit(1);
    }
  } else {
    writeFileSync(OUT, next);
    const { engine, window } = extract();
    console.log(`engine ${engine.length} templates, window ${window.length} strings`);
  }
}
