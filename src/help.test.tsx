import { afterEach, describe, expect, it } from "vitest";
import { HelpPage } from "./HelpPage";
import { AGENTS, CASES, GROUPS, LANES, LEARN, PERCEPTION_LINKS, PLAYS, PRODUCTS, SCOPES } from "./help/content";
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
