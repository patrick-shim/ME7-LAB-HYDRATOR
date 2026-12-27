// The window's language: English (the default), Korean or Japanese.
//
// - t(text, values) for the window's own text, written in English with
//   {name} placeholders. The English text is the key; a missing translation
//   shows the English.
// - The T element, with the same kind of text, when a placeholder is an
//   element (a link or bold text inside a sentence).
// - tx(text) for text the engine sends (step titles, results, errors). The
//   engine, the command line and the logs stay in English: tx matches the text
//   against the engine's templates (src/i18n/en.json) at display time, so a
//   step finished yesterday shows in today's language too.
import { Fragment, createElement, useSyncExternalStore, type ReactNode } from "react";
import ko from "./ko.json";
import ja from "./ja.json";
import retired from "./retired.json";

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

/**
 * {name} in text, filled from values; a missing value leaves the placeholder.
 * A Korean particle written both ways after it ("{name}을(를)") follows the
 * value's last syllable; after a value that ends in no Korean syllable it stays.
 */
function fill(text: string, values?: Record<string, string | number>): string {
  if (!values) return text;
  return text.replace(/\{(\w+)\}(을\(를\)|이\(가\)|은\(는\)|과\(와\)|\(으\)로)?/g, (whole, name: string, particle = "") => (name in values ? withParticle(String(values[name]), particle) : whole));
}

function withParticle(value: string, particle: string): string {
  const last = value.charCodeAt(value.length - 1) - 0xac00;
  if (!particle || !(last >= 0 && last < 11172)) return value + particle;
  // The syllable's closing consonant: 0 is none, 8 is ㄹ, after which it is 로.
  const closing = last % 28;
  if (particle === "(으)로") return value + (closing === 0 || closing === 8 ? "로" : "으로");
  return value + (closing === 0 ? particle[2] : particle[0]);
}

/** Text kept in a constant: listed for translation here, translated with t(constant) where shown. */
export const mark = (english: string): string => english;

/** The window's own text in the current language. */
export function t(english: string, values?: Record<string, string | number>): string {
  return fill(catalog()?.window[english] ?? english, values);
}

/** Like t, with elements as placeholder values: a link or bold text inside a sentence. */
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
  translation: string;
  /** The longest piece of text between placeholders: a quick test before the pattern. */
  anchor: string;
  literal: number;
  /** The text opens with a value ("{0} is running on {1} since {2}."). */
  led: boolean;
  /** The text after each value, in the order of the values. */
  after: string[];
  /** The text around the values, in order: what the patterns are made of. */
  pieces: string[];
  /**
   * The values written straight after a sentence's end ("…then run it
   * again.{2}"): nothing, or more sentences after a space.
   */
  glued: boolean[];
  /**
   * The values that stand where a sentence stands, a space after a sentence's
   * end ("Version {0} is available. {1}"): whole sentences of their own.
   */
  spaced: boolean[];
  /**
   * The values that quote what Microsoft said, after a colon or inside a
   * bracket ("It said last: {2}", "… needs ({0})"): often several sentences.
   */
  said: boolean[];
  /** The patterns a text is tried against, best first; made when first needed. */
  ways?: Way[];
}

/** One way to read a text as a template: `sentences` when the values after a sentence's end are read as sentences. */
interface Way {
  pattern: RegExp;
  sentences: boolean;
}

/** One character of a value: any; or one that keeps the value's brackets closed, three deep. */
const ANY = "[\\s\\S]";
const CLOSED = [1, 2, 3].reduce(unit => `(?:[^()]|\\((?:${unit})*\\))`, "[^()]");

/**
 * The patterns of a template. A value whose brackets close comes first: "Not
 * tried: {0}. {1} once that is fixed." must not end {0} at the first full stop
 * inside "(… at https://graph.microsoft.com. Check the network …)". Any text
 * comes after it, for a value Microsoft cut inside a bracket. Before both, for
 * a text with a value straight after a sentence's end, that value as what the
 * engine writes there (nothing, or more sentences); as the rest of a name
 * ("_dnsauth.{1}") only when that does not match.
 */
function ways(template: Template): Way[] {
  if (!template.ways) {
    const last = template.pieces.length - 1;
    const build = (unit: string, sentences: boolean): Way => ({
      pattern: new RegExp(`^${template.pieces.map((piece, index) => escape(piece) + (index === last ? "" : sentences && template.glued[index] ? `((?:\\s${unit}+?)?)` : `(${unit}+?)`)).join("")}$`),
      sentences,
    });
    const glue = template.glued.some(Boolean);
    template.ways = [...(glue ? [build(CLOSED, true), build(ANY, true)] : []), build(CLOSED, false), build(ANY, false)];
  }
  return template.ways;
}

/**
 * Names of what a lab changed that are a few words around a value ("User
 * lab-user1@contoso.com", "Billing Administrator for lab-billing@contoso.com").
 * As templates they would match any English text with "for" or "in" in it, so
 * they match only around a user, a lab group, a VM or a Defender plan, after
 * every template.
 */
const GUARDED: { key: string; pattern: RegExp }[] = [
  { key: "User {0}", pattern: /^User (\S+@\S+)$/ },
  { key: "Group {0}", pattern: /^Group (LAB-M?E7-\S+)$/ },
  { key: "{0} for {1}", pattern: /^(.+?) for (\S+@\S+|LAB-M?E7-\S+)$/ },
  { key: "{0} in {1}", pattern: /^(\S+) in (LAB-M?E7-\S+)$/ },
  { key: "{0} on subscription {1}", pattern: /^(Defender [A-Za-z ]+) on subscription ([0-9a-f-]{36})$/ },
];
const GUARDED_KEYS = new Set(GUARDED.map(rule => rule.key));

/**
 * Names of what a lab changed that end with a name of few words, read with a
 * pattern of their own in their usual place among the templates. A grant to
 * one of Perception's agents ("Azure Reader on the lab subscription for
 * Perception's Recon Agent") ends with the agent's name: any text after "for
 * Perception's" would let it take the sentence around the name ("Removing …
 * for Perception's Recon Agent…") for part of the name, before that
 * sentence's own text is tried.
 */
const NAMED: Record<string, RegExp> = {
  "{0} for Perception's {1}": /^([\s\S]+?) for Perception's ([A-Za-z][A-Za-z ]*)$/,
};

/**
 * A leftover's label is its kind, then its name ("Entra user (license from a
 * group) lab-user1@contoso.com"). A kind that ends in a note has a text of
 * its own, which "Entra user {0}" would take for the start of the name and
 * leave in English: the kind is read first, and the name stays as it is.
 */
const NOTED_USER = /^(Entra user \([a-z ]+\)) (\S+@\S+)$/;

/**
 * The same for a resource group ("Azure resource group (and everything in
 * it) rg-me7lab-261226-0930"): "Azure resource group {0}" would take the note for
 * the start of the name.
 */
const NOTED_GROUP = /^(Azure resource group \([^()]+\)) (\S+)$/;

/**
 * Such a label at the head of a list the engine joined with "; " or ", "
 * (what still costs money, in the refusal to remove the tenant setup).
 */
const NOTED_FIRST = /^(?:Entra user \([a-z ]+\) \S+@\S+?|Azure resource group \([^()]+\) \S+?)[;,] /;

const compiled = new Map<Lang, Template[]>();
const engineCache = new Map<string, string>();

const escape = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

export function compileTemplate(key: string, translation: string): Template {
  const marks = key.split(/\{\d+\}/);
  const pieces = marks.map(piece => piece.replace(/\{\{/g, "{").replace(/\}\}/g, "}"));
  // A value that stands where sentences stand: after a sentence's end, with what
  // follows it, if anything, starting a sentence. Written straight after the stop
  // ("…then run it again.{2}", "…for {0}.{1} A browser window opens: …") the engine
  // makes it "" or " More sentences."; after a space ("… is available. {1}") it is
  // one sentence or more.
  const last = pieces.length - 1;
  const opens = (index: number) => (pieces[index] === "" ? index === last : /^\s+[A-Z"'(“‘]/.test(pieces[index]));
  return {
    translation,
    anchor: pieces.reduce((a, b) => (b.length > a.length ? b : a), ""),
    literal: pieces.join("").length,
    led: marks[0] === "",
    after: pieces.slice(1),
    pieces,
    glued: pieces.slice(0, -1).map((piece, index) => /[.!?]$/.test(piece) && opens(index + 1)),
    spaced: pieces.slice(0, -1).map((piece, index) => /[.!?…] $/.test(piece) && opens(index + 1)),
    said: pieces.slice(0, -1).map(piece => /(?:: |\()$/.test(piece)),
  };
}

function templates(lang: Lang): Template[] {
  let list = compiled.get(lang);
  if (!list) {
    const engine = catalog(lang)?.engine ?? {};
    list = Object.entries(engine)
      .filter(([key]) => /\{\d+\}/.test(key) && !GUARDED_KEYS.has(key))
      .map(([key, value]) => {
        const template = compileTemplate(key, value);
        if (key in NAMED) template.ways = [{ pattern: NAMED[key], sentences: false }];
        return template;
      })
      // The most specific template wins.
      .sort((a, b) => b.literal - a.literal);
    compiled.set(lang, list);
  }
  return list;
}

/**
 * The texts an earlier version wrote in one piece over several sentences and
 * this version words differently: a lab's record can still hold one (a failed
 * step's message), and its retired text is the only one that knows all of it.
 */
const retiredCompiled = new Map<Lang, Template[]>();
function retiredTemplates(lang: Lang): Template[] {
  let list = retiredCompiled.get(lang);
  if (!list) {
    const engine = catalog(lang)?.engine ?? {};
    list = (retired as string[])
      .filter(key => /\{\d+\}/.test(key) && SENTENCE.test(key) && engine[key] !== undefined)
      .map(key => compileTemplate(key, engine[key]))
      .sort((a, b) => b.literal - a.literal);
    retiredCompiled.set(lang, list);
  }
  return list;
}

/**
 * Where a message splits into sentences that may each be a template of their
 * own. A bracket that opens right after one that closed goes on with the same
 * sentence ("… for Microsoft Graph (write) (extra verification, …)").
 */
const SENTENCE = /(?:(?<=[.!?…:"”])\s+(?=[A-Z"'(“‘])|(?<=\))\s+(?=[A-Z"'“‘]))/;

/**
 * The translation of one template that matches the whole text. With `tight`,
 * no placeholder may take in a sentence boundary: "Ran the test on {0}." must
 * not swallow the sentences after the VM's name.
 */
function matchOne(text: string, lang: Lang, depth: number, tight = false): string | null {
  // The engine's text, or the window's own text that travels as data (a step's message, say).
  const exact = catalog(lang)?.engine[text] ?? catalog(lang)?.window[text];
  if (exact !== undefined) return exact;
  // A user's or a resource group's kind with its note, before "Entra user {0}" or
  // "Azure resource group {0}" takes the note for the name.
  const noted = NOTED_USER.exec(text) ?? NOTED_GROUP.exec(text);
  const kind = noted && catalog(lang)?.engine[noted[1]];
  if (noted && kind) return `${kind} ${noted[2]}`;
  // At the head of a list, "Entra user {0}" or "Azure resource group {0}" would take
  // the note and the rest of the list for the first name: each item is read on its
  // own. Several sentences are not one list, and stay with the templates.
  if (NOTED_FIRST.test(text) && !SENTENCE.test(text)) {
    const list = translateList(text, lang, depth, false);
    if (list !== null) return list;
  }
  const known = matchTemplates(text, templates(lang), lang, depth, tight);
  if (known !== null) return known;
  return matchGuarded(text, lang, depth, tight);
}

/**
 * The translation of the first of `list` that matches the whole text. With
 * `quoting`, a tight match still lets a value that quotes Microsoft hold
 * several sentences.
 */
function matchTemplates(text: string, list: Template[], lang: Lang, depth: number, tight: boolean, quoting = false): string | null {
  for (const template of list) {
    if (!text.includes(template.anchor)) continue;
    let match: RegExpExecArray | null = null;
    let sentences = false;
    for (const way of ways(template)) {
      match = way.pattern.exec(text);
      sentences = way.sentences;
      if (match) break;
    }
    if (!match) continue;
    // Whole sentences after a sentence's end are a message of their own, translated as one.
    const whole = (value: string, index: number) => (sentences && template.glued[index]) || (template.spaced[index] && /^[A-Z0-9"'(“‘[]/.test(value));
    const quoted = (index: number) => quoting && template.said[index];
    if (tight && match.slice(1).some((value, index) => value !== undefined && !whole(value, index) && !quoted(index) && SENTENCE.test(value))) continue;
    // "A: already held; B: assigned for 30 days" is a list of results, not one result about "A: already held; B".
    if (tight && template.led && match[1]?.includes("; ")) continue;
    return template.translation
      .replace(/\{(\d+)\}/g, (whole, index: string) => {
        const value = match[Number(index) + 1];
        return value === undefined ? whole : translateValue(value, template.after[Number(index)], lang, depth + 1);
      })
      .replace(/\{\{/g, "{")
      .replace(/\}\}/g, "}");
  }
  return null;
}

/** The templates that need a pattern of their own. */
function matchGuarded(text: string, lang: Lang, depth: number, tight: boolean): string | null {
  for (const rule of GUARDED) {
    const match = rule.pattern.exec(text);
    const translation = match && catalog(lang)?.engine[rule.key];
    if (!match || !translation) continue;
    if (tight && match.slice(1).some(value => SENTENCE.test(value))) continue;
    return translation.replace(/\{(\d+)\}/g, (whole, index: string) => {
      const value = match[Number(index) + 1];
      return value === undefined ? whole : translateEngine(value, lang, depth + 1);
    });
  }
  return null;
}

/**
 * A value in its template's language: as it is written, which is how most
 * values have a text of their own ("delete it in the Entra admin center:
 * Entra ID > Agents > Agent blueprints"). A sentence, or several, in a
 * template that closes it ("Microsoft said: {0}.", "… was lost ({0})", "…
 * did not delete it ({0}); …") lost its last full stop to the template, and
 * its last sentence has a text of its own only with it: when that sentence
 * found none as written, it is tried with the stop.
 */
function translateValue(value: string, after: string | undefined, lang: Lang, depth: number): string {
  const plain = translateEngine(value, lang, depth);
  if (lang === "en" || !after || !/^[.)]/.test(after)) return plain;
  const core = value.trim();
  // Words of a sentence, not a name or a number, and no end mark of its own.
  if (!/[A-Za-z]\s+[A-Za-z]/.test(core) || /[.!?…:]$/.test(core)) return plain;
  const last = core.split(SENTENCE).pop() ?? "";
  if (!last || !plain.trimEnd().endsWith(last)) return plain;
  // With the stop it reads as before, or some of it found its text ("Microsoft answered {0} ({1}): {2}.").
  const stopped = translateEngine(`${value.trimEnd()}.`, lang, depth).replace(/[.。]$/, "");
  // With the stop nothing at all found its text: the value as written stays, with what it did find.
  if (stopped === value.trimEnd()) return plain;
  return stopped === plain.trimEnd() ? plain : stopped;
}

/**
 * A list the engine joined into one value ("A: already held; B: assigned for
 * 30 days", "A (already held), B (already held)"): each item on its own. With
 * `every`, only when each item has a template; else the items no template
 * matches stay as they are. A list that ends a sentence keeps that
 * sentence's full stop after its last item.
 */
function translateList(text: string, lang: Lang, depth: number, every: boolean): string | null {
  for (const separator of ["; ", ", "]) {
    const items = listItems(text, separator);
    if (items.length < 2) continue;
    const out = items.map((item, index) => {
      if (!/[A-Za-z]/.test(item)) return null;
      const found = matchOne(item.trim(), lang, depth + 1, true);
      if (found !== null || index < items.length - 1) return found;
      // The last item took the full stop of the sentence the list closes
      // ("…; Owner on the subscription: assigned."): its text has none.
      const closing = /^(.*[^.\s])\.$/s.exec(item.trim());
      const bare = closing && matchOne(closing[1], lang, depth + 1, true);
      return bare ? bare + (lang === "ja" ? "。" : ".") : null;
    });
    if (every ? out.every(item => item !== null) : out.some(item => item !== null)) return out.map((item, index) => item ?? items[index]).join(separator);
  }
  return null;
}

/**
 * The items of a list, cut at each separator outside brackets: "AI
 * Administrator (not offered in this tenant, skipped)" is one item. A text
 * whose brackets do not close (a value cut short) is cut at every separator.
 */
function listItems(text: string, separator: string): string[] {
  const plain = text.split(separator);
  if (plain.length < 2 || !text.includes("(")) return plain;
  const items: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === "(") depth++;
    else if (c === ")") depth = Math.max(0, depth - 1);
    else if (depth === 0 && c === separator[0] && text.startsWith(separator, i)) {
      items.push(text.slice(start, i));
      start = i + separator.length;
      i = start - 1;
    }
  }
  items.push(text.slice(start));
  return depth === 0 ? items : plain;
}

/** The brackets a text opens and does not close; below zero when it closes more than it opens. */
const unclosed = (text: string) => text.split("(").length - text.split(")").length;

function translateEngine(text: string, lang: Lang, depth: number): string {
  if (lang === "en" || !text || depth > 6) return text;
  const lead = text.match(/^\s*/)![0];
  const tail = text.match(/\s*$/)![0];
  const core = text.trim();
  if (!core || !/[A-Za-z]/.test(core)) return text;
  if (core.includes("\n")) return lead + core.split("\n").map(line => translateEngine(line, lang, depth)).join("\n") + tail;
  const whole = matchOne(core, lang, depth, true);
  if (whole !== null) return lead + whole + tail;
  // A message made of several messages: translate the longest runs of sentences that match,
  // first where each placeholder holds part of a sentence, then where one holds several
  // (a reason Microsoft gave, say).
  const units = core.split(SENTENCE);
  if (units.length < 2) {
    // A list whose items all have templates is that list, before one template takes it for a single value.
    const loose = translateList(core, lang, depth, true) ?? matchOne(core, lang, depth) ?? translateList(core, lang, depth, false);
    return loose === null ? text : lead + loose + tail;
  }
  // A message an earlier version stored in one piece around what Microsoft
  // said: its retired text takes all of it, before the sentences that still
  // have a text of their own split it and leave the rest in English.
  const stored = matchTemplates(core, retiredTemplates(lang), lang, depth, true, true);
  if (stored !== null) return lead + stored + tail;
  const out: string[] = [];
  let i = 0;
  while (i < units.length) {
    let translated: string | null = null;
    for (const tight of [true, false]) {
      for (let j = units.length; j > i && translated === null; j--) {
        if (tight && i === 0 && j === units.length) continue; // tried above
        // Sentences that end inside a bracket a later sentence closes ("… was lost (… at
        // https://graph.microsoft.com." before "Check the network …, then run it again).")
        // are half a message: a template that took them would keep the other half from its text.
        if (tight && unclosed(units.slice(i, j).join(" ")) > 0 && unclosed(units.slice(j).join(" ")) < 0) continue;
        translated = matchOne(units.slice(i, j).join(" "), lang, depth, tight);
        if (translated !== null) i = j;
      }
      if (translated !== null) break;
    }
    if (translated === null) {
      out.push(translateList(units[i], lang, depth, false) ?? units[i]);
      i++;
    } else out.push(translated);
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
  const translated = translate(text, current);
  if (engineCache.size > 5000) engineCache.clear();
  engineCache.set(text, translated);
  return translated;
}

/** For tests: translate with a given language without changing the window's. */
export function txIn(lang: Lang, text: string): string {
  return translate(text, lang);
}

/**
 * Dehydrate, Save cost, Remove leftovers, Remove Active Directory and Other
 * labs show a failed removal with the engine's usual advice, the button
 * named in it changed to their own ("…then choose Remove leftovers again.").
 * Such a sentence matches no template: put back the button the engine wrote
 * it with, translate that, then name the button that runs the removal again.
 */
const RETRY_BUTTONS: { pattern: RegExp; label: (match: RegExpMatchArray, lang: Lang) => string; standIns?: StandIn[] }[] = [
  { pattern: /Save cost again/, label: (_, lang) => windowText(lang, "Save cost") },
  { pattern: /Remove leftovers again/, label: (_, lang) => windowText(lang, "Remove leftovers") },
  { pattern: /Dehydrate lab again/, label: (_, lang) => windowText(lang, "Dehydrate lab") },
  { pattern: /Remove Active Directory again/, label: (_, lang) => windowText(lang, "Remove Active Directory") },
  { pattern: /Remove lab ([A-Za-z0-9-]+)'s objects again/, label: (match, lang) => fill(windowText(lang, "Remove lab {lab}'s objects"), { lab: match[1] }) },
  { pattern: /choose Re-check/, label: (_, lang) => windowText(lang, "Re-check"), standIns: [{ english: "choose Continue hydrating", button: "Continue hydrating" }] },
];

/** What the engine wrote where a sentence now names another button, and the button its translation names. */
type StandIn = { english: string; button: string };

/**
 * The engine's advice names Continue hydrating; the sentences an undo writes
 * itself are Dehydrate's own ("Choose Dehydrate lab again in 15 minutes to
 * confirm it is gone.", "Choose Dehydrate lab again to purge it."). A cleanup
 * changes these two spellings and no other to its own button (the engine's
 * cleanup_reason), so a sentence that reaches it must be written with one.
 */
const STAND_INS: StandIn[] = [
  { english: "Continue hydrating", button: "Continue hydrating" },
  { english: "Dehydrate lab again", button: "Dehydrate lab" },
];

function windowText(lang: Lang, english: string): string {
  return catalog(lang)?.window[english] ?? english;
}

function translate(text: string, lang: Lang): string {
  const plain = tidy(translateEngine(text, lang, 0), lang);
  if (lang === "en") return plain;
  for (const button of RETRY_BUTTONS) {
    const match = text.match(button.pattern);
    // Nothing to do when the text does not name the button, or a template already took it.
    if (!match || !plain.includes(match[0])) continue;
    for (const standIn of button.standIns ?? STAND_INS) {
      if (standIn.english === match[0]) continue;
      const written = windowText(lang, standIn.button);
      const translated = tidy(translateEngine(text.split(match[0]).join(standIn.english), lang, 0), lang);
      // Still in English, or a sentence that does not name the button after all.
      if (translated.includes(standIn.english) || !translated.includes(written)) continue;
      return relabel(translated, written, button.label(match, lang), lang);
    }
    // The button is named more than once, in sentences the engine wrote with
    // different buttons ("…; choose Dehydrate lab again in a few minutes. … then
    // Continue hydrating."): no one stand-in fits them all, so the text is taken
    // in two parts that each name it, at the first sentence's end where both
    // come out translated.
    const units = text.split(SENTENCE);
    for (let at = 1; at < units.length; at++) {
      const parts = [units.slice(0, at).join(" "), units.slice(at).join(" ")];
      if (!parts.every(part => part.includes(match[0]))) continue;
      const translated = parts.map(part => translate(part, lang));
      if (translated.every(part => !part.includes(match[0]))) return tidy(translated.join(" "), lang);
    }
  }
  return plain;
}

/** Puts one button's name in place of another's; in Korean the particle after it follows the new name. */
export function relabel(text: string, from: string, to: string, lang: Lang): string {
  if (lang !== "ko") return text.split(from).join(to);
  return text.replace(new RegExp(`${escape(from)}(\\]?)(으로|로|을|를|은|는|이|가|과|와)?`, "g"), (_, bracket: string, particle?: string) => to + bracket + (particle ? koreanParticle(to, particle) : ""));
}

/** 을/를, 이/가, 은/는, 과/와, 으로/로 after a word, by whether its last syllable ends in a consonant. */
function koreanParticle(word: string, particle: string): string {
  const code = word.charCodeAt(word.length - 1);
  if (code < 0xac00 || code > 0xd7a3) return particle;
  const last = (code - 0xac00) % 28;
  if (particle === "으로" || particle === "로") return last !== 0 && last !== 8 ? "으로" : "로";
  const pairs: Record<string, [string, string]> = { 을: ["을", "를"], 를: ["을", "를"], 이: ["이", "가"], 가: ["이", "가"], 은: ["은", "는"], 는: ["은", "는"], 과: ["과", "와"], 와: ["과", "와"] };
  return last !== 0 ? pairs[particle][0] : pairs[particle][1];
}

/** Japanese puts no space after its full stop, also where the engine's value began with one. */
function tidy(text: string, lang: Lang): string {
  return lang === "ja" ? text.replace(/([。」）]) +(?=\S)/g, "$1") : text;
}

/** For tests: put a catalog in place of a language's own. */
export function setCatalogForTests(lang: Exclude<Lang, "en">, value: Catalog) {
  CATALOGS[lang] = value;
  compiled.delete(lang);
  retiredCompiled.delete(lang);
  engineCache.clear();
}
