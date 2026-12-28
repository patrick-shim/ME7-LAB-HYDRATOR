/** The help's search: every item as one entry, in the window's language. */

import { t } from "../i18n";
import { AGENTS, CASES, PLAYS, PRODUCTS, SCOPES } from "./content";
import { BLOCK_NOTES, ENTER, FORGOTTEN, HOME_DNS, KINDS, LIMITS, PARTS, STAGES, WAYS } from "./seeds";

export type Tab = "overview" | "products" | "seeds" | "agents" | "playbooks" | "cases";
export interface Entry { tab: Tab; id: string; kind: string; title: string; line: string; text: string[] }

const scopeName = (id: string) => t(SCOPES.find(scope => scope.id === id)!.name);

/** The tab on EASM's seeds: its parts, and each kind of seed. */
function seedEntries(): Entry[] {
  const kind = t("EASM seeds");
  const both = (items: { title: string; text: string }[]) => items.flatMap(item => [t(item.title), t(item.text)]);
  const more: Record<keyof typeof PARTS, string[]> = {
    what: [...both(STAGES), t(FORGOTTEN)],
    kinds: [],
    ip: both(BLOCK_NOTES),
    domain: [...WAYS.flatMap(way => [t(way.name), t(way.text)]), ...ENTER.map(row => `${t(row.when)} ${t(row.what)}`), t(HOME_DNS)],
    limits: both(LIMITS),
  };
  return [
    ...(Object.keys(PARTS) as (keyof typeof PARTS)[]).map((id): Entry => ({ tab: "seeds", id, kind, title: t(PARTS[id].title), line: PARTS[id].text ? t(PARTS[id].text) : t(LIMITS[0].text), text: more[id] })),
    ...KINDS.map((item): Entry => ({ tab: "seeds", id: `kind-${item.id}`, kind, title: t(item.name), line: t(item.what), text: [t(item.range), t(item.not), t(item.here), item.form, ...(item.id === "ip" ? ["CIDR"] : [])] })),
  ];
}

/** All entries, in the language chosen now. */
export function entries(): Entry[] {
  return [
    ...PRODUCTS.map((p): Entry => ({ tab: "products", id: p.id, kind: t("Product"), title: p.name, line: t(p.what), text: [p.short, t(p.more), t(p.sees), t(p.lab), t(p.example), p.words] })),
    ...seedEntries(),
    ...AGENTS.map((a): Entry => ({ tab: "agents", id: a.name, kind: t("Agent"), title: a.name, line: t(a.goal), text: [t(a.more), t(a.signal), t(a.limit), t(a.change), t(a.setup), t(a.example), ...a.scope.map(scopeName)] })),
    ...PLAYS.map((p): Entry => ({ tab: "playbooks", id: p.name, kind: t("Playbook"), title: p.name, line: t(p.about), text: [t(p.when), t(p.input), t(p.out), t(p.human), t(p.example), ...p.agents] })),
    ...CASES.map((c): Entry => ({ tab: "cases", id: c.id, kind: t("Use case"), title: t(c.title), line: t(c.goal), text: [...c.steps.map(step => t(step)), t(c.result)] })),
  ];
}

export const searchWords = (query: string): string[] => query.trim().toLowerCase().split(/\s+/).filter(Boolean);

/** The entries that hold every word, those with it in their name first. */
export function find(all: Entry[], query: string): Entry[] {
  const words = searchWords(query);
  if (!words.length) return [];
  const has = (text: string) => { const low = text.toLowerCase(); return words.filter(word => low.includes(word)).length; };
  return all
    .filter(entry => has([entry.title, entry.line, ...entry.text].join("\n")) === words.length)
    .map(entry => ({ entry, score: has(entry.title) * 4 + (entry.tab === "products" ? has(entry.text[0]) * 4 : 0) + has(entry.line) }))
    .sort((a, b) => b.score - a.score)
    .map(({ entry }) => entry);
}

/** The first sentence below the entry's line that holds a word of the search, when title and line do not hold them all. */
export function snippet(entry: Entry, query: string): string | null {
  const words = searchWords(query);
  const top = `${entry.title}\n${entry.line}`.toLowerCase();
  const missing = words.filter(word => !top.includes(word));
  if (!missing.length) return null;
  for (const text of entry.text.filter(text => /[.。]$/.test(text))) {
    const sentence = text.split(/(?<=[.。])\s*(?=\S)/).find(part => missing.some(word => part.toLowerCase().includes(word)));
    if (sentence) return sentence;
  }
  return null;
}
