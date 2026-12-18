// The window's language: English (the default), Korean or Japanese.
//
// - t("English text {name}", { name }) for the window's own text. The English
//   text is the key; a missing translation shows the English.
// - <T text="… {name} …" name={<strong>…</strong>} /> when a placeholder is an
//   element.
// - tx(text) for text the engine sends (step titles, results, errors). The
//   engine, the command line and the logs stay in English: tx matches the text
//   against the engine's templates (src/i18n/en.json) at display time, so a
//   step finished yesterday shows in today's language too.
import { Fragment, createElement, useSyncExternalStore, type ReactNode } from "react";
import ko from "./ko.json";
import ja from "./ja.json";

export type Lang = "en" | "ko" | "ja";

/** Each language in its own name, for the picker. */
export const LANGUAGES: { id: Lang; name: string }[] = [
  { id: "en", name: "English" },
  { id: "ko", name: "한국어" },
  { id: "ja", name: "日本語" },
];

export interface Catalog {
  window: Record<string, string>;
  engine: Record<string, string>;
}

const CATALOGS: Record<Exclude<Lang, "en">, Catalog> = { ko, ja };

let current: Lang = "en";
const listeners = new Set<() => void>();

export function isLang(value: unknown): value is Lang {
  return value === "en" || value === "ko" || value === "ja";
}

/** The saved choice, else the computer's first Korean or Japanese language, else English. */
export function pickLang(saved: string | null | undefined, preferred: readonly string[]): Lang {
  if (isLang(saved)) return saved;
  for (const tag of preferred) {
    const base = tag.toLowerCase().split(/[-_]/)[0];
    if (base === "ko" || base === "ja") return base;
    if (base === "en") return "en";
  }
  return "en";
}

export function getLang(): Lang {
  return current;
}

export function setLang(lang: Lang) {
  if (lang === current) return;
  current = lang;
  engineCache.clear();
  if (typeof document !== "undefined") document.documentElement.lang = lang;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The language, re-rendering the component when it changes. */
export function useLang(): Lang {
  return useSyncExternalStore(subscribe, getLang, getLang);
}

function catalog(lang: Lang = current): Catalog | null {
  return lang === "en" ? null : CATALOGS[lang];
}

/** {name} in text, filled from values; a missing value leaves the placeholder. */
function fill(text: string, values?: Record<string, string | number>): string {
  if (!values) return text;
  return text.replace(/\{(\w+)\}/g, (whole, name: string) => (name in values ? String(values[name]) : whole));
}

/** Text kept in a constant: listed for translation here, translated with t(constant) where shown. */
export const mark = (english: string): string => english;

/** The window's own text in the current language. */
export function t(english: string, values?: Record<string, string | number>): string {
  return fill(catalog()?.window[english] ?? english, values);
}

/** Like t, with elements as placeholder values: <T text="Open {link} now" link={<a>…</a>} />. */
export function T({ text, ...values }: { text: string } & Record<string, ReactNode>): ReactNode {
  const translated = catalog()?.window[text] ?? text;
  const parts = translated.split(/\{(\w+)\}/);
  return createElement(
    Fragment,
    null,
    ...parts.map((part, index) => (index % 2 === 0 ? part : part in values ? createElement(Fragment, { key: index }, values[part]) : `{${part}}`)),
  );
}

/**
 * A line kept in English, such as one written to the log, with {0}, {1}… filled in.
 * The extractor lists it with the engine's text, so tx() shows it translated.
 */
export function english(template: string, ...values: (string | number)[]): string {
  return template.replace(/\{(\d+)\}/g, (whole, index: string) => (values[Number(index)] === undefined ? whole : String(values[Number(index)])));
}

/** Sentences one after another: a space between them, none after a Japanese full stop. */
export function sentences(...parts: (string | null | undefined | false)[]): string {
  return parts.filter((part): part is string => !!part).reduce((all, part) => (all ? all + (/[。」）！？]$/.test(all) ? "" : " ") + part : part), "");
}

/** "a and b", "a, b and c" in the current language. */
export function and(items: string[]): string {
  if (items.length < 2) return items[0] ?? "";
  return t("{first} and {last}", { first: items.slice(0, -1).join(t(", ")), last: items[items.length - 1] });
}

/** The locale for dates and times: the computer's in English, else the window's language. */
export function dateLocale(): string | undefined {
  return current === "en" ? undefined : current;
}

// ---- Engine text ----------------------------------------------------------

interface Template {
  pattern: RegExp;
  translation: string;
  /** The longest piece of text between placeholders: a quick test before the pattern. */
  anchor: string;
  literal: number;
}

const compiled = new Map<Lang, Template[]>();
const engineCache = new Map<string, string>();

const escape = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

export function compileTemplate(key: string, translation: string): Template {
  const pieces = key.split(/\{\d+\}/);
  const literal = pieces.map(piece => piece.replace(/\{\{/g, "{").replace(/\}\}/g, "}"));
  const source = literal.map(escape).join("([\\s\\S]+?)");
  return {
    pattern: new RegExp(`^${source}$`),
    translation,
    anchor: literal.reduce((a, b) => (b.length > a.length ? b : a), ""),
    literal: literal.join("").length,
  };
}

function templates(lang: Lang): Template[] {
  let list = compiled.get(lang);
  if (!list) {
    const engine = catalog(lang)?.engine ?? {};
    list = Object.entries(engine)
      .filter(([key]) => /\{\d+\}/.test(key))
      .map(([key, value]) => compileTemplate(key, value))
      // The most specific template wins.
      .sort((a, b) => b.literal - a.literal);
    compiled.set(lang, list);
  }
  return list;
}

/** Where a message splits into sentences that may each be a template of their own. */
const SENTENCE = /(?<=[.!?…:)"”])\s+(?=[A-Z"'(“‘])/;

function matchOne(text: string, lang: Lang, depth: number): string | null {
  // The engine's text, or the window's own text that travels as data (a step's message, say).
  const exact = catalog(lang)?.engine[text] ?? catalog(lang)?.window[text];
  if (exact !== undefined) return exact;
  for (const template of templates(lang)) {
    if (!text.includes(template.anchor)) continue;
    const match = template.pattern.exec(text);
    if (!match) continue;
    return template.translation
      .replace(/\{(\d+)\}/g, (whole, index: string) => {
        const value = match[Number(index) + 1];
        return value === undefined ? whole : translateEngine(value, lang, depth + 1);
      })
      .replace(/\{\{/g, "{")
      .replace(/\}\}/g, "}");
  }
  return null;
}

function translateEngine(text: string, lang: Lang, depth: number): string {
  if (lang === "en" || !text || depth > 6) return text;
  const lead = text.match(/^\s*/)![0];
  const tail = text.match(/\s*$/)![0];
  const core = text.trim();
  if (!core || !/[A-Za-z]/.test(core)) return text;
  if (core.includes("\n")) return lead + core.split("\n").map(line => translateEngine(line, lang, depth)).join("\n") + tail;
  const whole = matchOne(core, lang, depth);
  if (whole !== null) return lead + whole + tail;
  // A message made of several messages: translate the longest runs of sentences that match.
  const units = core.split(SENTENCE);
  if (units.length < 2) return text;
  const out: string[] = [];
  let i = 0;
  while (i < units.length) {
    let matched = false;
    for (let j = units.length; j > i; j--) {
      if (i === 0 && j === units.length) continue; // the whole text did not match
      const translated = matchOne(units.slice(i, j).join(" "), lang, depth);
      if (translated !== null) {
        out.push(translated);
        i = j;
        matched = true;
        break;
      }
    }
    if (!matched) out.push(units[i++]);
  }
  // Japanese sentences need no space after their full stop.
  return lead + out.reduce((all, piece) => (all ? all + (lang === "ja" && /[。」）]$/.test(all) ? "" : " ") + piece : piece), "") + tail;
}

/** Text from the engine in the current language (English when no template matches). */
export function tx(text: string | null | undefined): string {
  if (text == null) return "";
  if (current === "en") return text;
  const cached = engineCache.get(text);
  if (cached !== undefined) return cached;
  const translated = tidy(translateEngine(text, current, 0), current);
  if (engineCache.size > 5000) engineCache.clear();
  engineCache.set(text, translated);
  return translated;
}

/** For tests: translate with a given language without changing the window's. */
export function txIn(lang: Lang, text: string): string {
  return tidy(translateEngine(text, lang, 0), lang);
}

/** Japanese puts no space after its full stop, also where the engine's value began with one. */
function tidy(text: string, lang: Lang): string {
  return lang === "ja" ? text.replace(/([。」）]) +(?=\S)/g, "$1") : text;
}

/** For tests: put a catalog in place of a language's own. */
export function setCatalogForTests(lang: Exclude<Lang, "en">, value: Catalog) {
  CATALOGS[lang] = value;
  compiled.delete(lang);
  engineCache.clear();
}
