import { afterEach, describe, expect, it } from "vitest";
import { HelpPage } from "./HelpPage";
import { AGENTS, CASES, GROUPS, LANES, LEARN, PERCEPTION_LINKS, PLAYS, PRODUCTS, SCOPES } from "./help/content";
import { BLOCK_NOTES, block, KINDS, LAB_DOMAIN, DOMAIN, PARTS, SEED_LINKS, SIZES, STAGES, WAYS } from "./help/seeds";
import { entries, find, snippet, type Tab } from "./help/search";
import { setLang, type Lang } from "./i18n";
import { reachablePages } from "./lab-view";
import { rendered } from "./test-render";

const { readFileSync } = await import("node:fs" as string);
const engine: string = readFileSync("src-tauri/src/engine/scenario_view.rs", "utf8");
const commands: string = readFileSync("src-tauri/src/commands/preferences.rs", "utf8");

const show = (start: Tab) => rendered(<HelpPage reachable={reachablePages(null, false)} onGo={() => undefined} onPlaybook={() => undefined} onError={() => undefined} start={start} />);
afterEach(() => setLang("en"));

describe("the help's content", () => {
  it("names only agents, products, scopes and groups it describes", () => {
    const agents = AGENTS.map(agent => agent.name);
    const known = [...agents, ...PLAYS.map(play => play.name), ...PRODUCTS.map(product => product.id)];
    expect(PLAYS.flatMap(play => play.agents).filter(name => !agents.includes(name))).toEqual([]);
    expect(CASES.flatMap(item => item.uses).filter(id => !known.includes(id))).toEqual([]);
    expect(AGENTS.flatMap(agent => agent.scope).filter(id => !SCOPES.some(scope => scope.id === id))).toEqual([]);
    expect(PRODUCTS.filter(product => !GROUPS.some(group => group.id === product.group))).toEqual([]);
    // Each agent stands in one lane, and works in at least one playbook.
    expect(LANES.flatMap(lane => lane.agents).sort()).toEqual([...agents].sort());
    expect(agents.filter(name => !PLAYS.some(play => play.agents.includes(name)))).toEqual([]);
  });

  it("gives each playbook of the app the agents the engine gives it", () => {
    const names = Object.fromEntries([...engine.matchAll(/pub const (\w+): &str = "([^"]+)";/g)].map(([, id, name]) => [id, name]));
    const table = [...engine.matchAll(/^ {4}\((\w+), &\[([^\]]+)\], source::/gm)].map(([, id, agents]) => [names[id], [...agents.matchAll(/"([^"]+)"/g)].map(m => m[1])]);
    expect(table.length).toBe(13);
    expect(PLAYS.filter(play => !play.missing).map(play => [play.name, play.agents]).sort()).toEqual(table.sort());
  });

  it("links to Microsoft Learn, which the app may open", () => {
    expect(commands).toContain(`"${new URL(LEARN).host}"`);
    for (const [name, path] of [...PRODUCTS, ...AGENTS].flatMap(item => item.links).concat(PERCEPTION_LINKS)) {
      expect(name).toBeTruthy();
      expect(path).toMatch(/^[a-z][\w/-]+$/);
    }
    expect([...PRODUCTS, ...AGENTS].filter(item => !item.links.length)).toEqual([]);
  });
});

describe("the help page", () => {
  it("opens without a lab and shows every item", () => {
    const overview = show("overview");
    for (const product of PRODUCTS) expect(overview).toContain(product.name);
    for (const agent of AGENTS) expect(overview).toContain(agent.name);
    expect(show("products")).toContain("References");
    for (const play of PLAYS) expect(show("playbooks")).toContain(play.name);
    // Without a lab the way to its pages is closed.
    expect(show("cases")).toMatch(/disabled="" title="Opens once a lab&#x27;s options are saved\."/);
  });

  it("follows the language of the app, in the page and in its search", () => {
    const title: Record<Lang, string> = { en: "What do Perception&#x27;s agents read?", ko: "Perception 에이전트는 무엇을 읽나요?", ja: "Perception エージェントは何を読み取るか" };
    const words: Record<Lang, string> = { en: "false alarm", ko: "오탐", ja: "誤検知" };
    for (const lang of ["en", "ko", "ja"] as Lang[]) {
      setLang(lang);
      expect(show("overview")).toContain(title[lang]);
      expect(find(entries(), words[lang]).map(entry => entry.id)).toContain("Triage Agent");
    }
  });
});

describe("the help on EASM's seeds", () => {
  it("counts a block's addresses from its start", () => {
    expect(SIZES.map(size => [size, block(size)])).toEqual([[32, { count: 1, from: 10 }], [30, { count: 4, from: 8 }], [28, { count: 16, from: 0 }], [24, { count: 256, from: 0 }]]);
  });

  it("says what the engine does", () => {
    const seeds: string = readFileSync("src-tauri/src/engine/easm_seeds.rs", "utf8");
    // The app gives one address as /32, and the whole of a domain only when you entered it.
    expect(seeds).toContain('format!("{address}/32")');
    expect(KINDS.filter(kind => kind.lab === "app").map(kind => kind.id)).toEqual(["host", "ip"]);
    expect(KINDS.filter(kind => kind.lab === "you").map(kind => kind.id)).toEqual(["domain", "contact", "organization"]);
  });

  it("shows examples only, never a real domain or address", () => {
    const shown = JSON.stringify([STAGES, KINDS, WAYS, BLOCK_NOTES, PARTS]);
    const domains = shown.match(/\b[a-z][\w-]*\.(?:com|net|org|kr|co\.kr)\b/g) ?? [];
    expect(domains.filter(name => name !== DOMAIN && name !== LAB_DOMAIN)).toEqual([]);
    expect((shown.match(/\b\d+\.\d+\.\d+\.\d+\b/g) ?? []).filter(address => !address.startsWith("203.0.113."))).toEqual([]);
    for (const [, path] of SEED_LINKS) expect(path).toMatch(/^[a-z][\w/-]+$/);
  });

  it("is in the page and in the search, in each language", () => {
    const words: Record<Lang, [string, string]> = { en: ["Why is the IP address given as /32?", "router"], ko: ["IP는 왜 /32로 넣나요?", "공유기"], ja: ["IP アドレスはなぜ /32 で渡すのか", "ルーター"] };
    for (const lang of ["en", "ko", "ja"] as Lang[]) {
      setLang(lang);
      const page = show("seeds");
      expect(page).toContain(words[lang][0]);
      for (const kind of KINDS) expect(page).toContain(kind.form);
      expect(find(entries(), words[lang][1]).map(entry => entry.id)).toContain("ip");
      expect(find(entries(), "/32").map(entry => entry.id)).toContain("ip");
    }
  });
});

describe("the help's search", () => {
  it("puts items with the word in their name first, and finds products by their short name", () => {
    expect(find(entries(), "recon")[0].id).toBe("Recon Agent");
    for (const product of PRODUCTS) expect(find(entries(), product.short)[0].id, product.short).toBe(product.id);
  });

  it("needs every word, takes signs as they are and finds nothing for an empty search", () => {
    expect(find(entries(), "weather zebra")).toEqual([]);
    expect(find(entries(), "a.*b(")).toEqual([]);
    expect(find(entries(), "   ")).toEqual([]);
  });

  it("shows the sentence that holds the word when the first lines do not", () => {
    const triage = find(entries(), "payroll").find(entry => entry.id === "phish")!;
    expect(snippet(triage, "Outlook")).toContain("Outlook");
    expect(snippet(triage, "payroll")).toBeNull();
  });
});
