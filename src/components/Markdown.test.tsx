import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { Markdown, linkTarget, parseBlocks } from "./Markdown";

const notes = import.meta.glob("../../docs/releases/*.md", { eager: true, query: "?raw", import: "default" }) as Record<string, string>;
const html = (text: string) => renderToStaticMarkup(<Markdown text={text} />);

describe("release notes in the window", () => {
  it("shows headings, paragraphs and lists, not their markdown", () => {
    const out = html("# E7 Lab Hydrator 1.0.31\n\nFixes and hardening.\n\n## Sign-in\n- **The app stays signed in.** It keeps `cli sign-in --remember` working.\n- Second item\n  continues here.");
    expect(out).toContain("<h3>E7 Lab Hydrator 1.0.31</h3>");
    expect(out).toContain("<p>Fixes and hardening.</p>");
    expect(out).toContain("<h4>Sign-in</h4>");
    expect(out).toContain("<li><strong>The app stays signed in.</strong> It keeps <code>cli sign-in --remember</code> working.</li>");
    expect(out).toContain("<li>Second item continues here.</li>");
    expect(out).not.toMatch(/\*\*|^#|`/m);
  });

  it("nests an indented list under its item and keeps numbered lists numbered", () => {
    const blocks = parseBlocks("- Leftovers:\n  - Resource groups\n  - Users\n- Next\n\n1. One\n2. Two");
    expect(blocks).toEqual([
      { kind: "list", ordered: false, items: [{ text: "Leftovers:", children: ["Resource groups", "Users"] }, { text: "Next", children: [] }] },
      { kind: "list", ordered: true, items: [{ text: "One", children: [] }, { text: "Two", children: [] }] },
    ]);
  });

  it("makes italics only of real emphasis", () => {
    expect(html("the note *Waiting for the role* and a_b_c, rg-e7lab-* and 2 * 3 * 4")).toBe(
      "<div class=\"markdown\"><p>the note <em>Waiting for the role</em> and a_b_c, rg-e7lab-* and 2 * 3 * 4</p></div>");
  });

  it("links to https, resolves the notes' own relative links in the repository, and drops the rest", () => {
    expect(linkTarget("../follow-up-guide.md#the-sample-agent")).toBe("https://github.com/patrick-shim/ME7-LAB-HYDRATOR/blob/main/docs/follow-up-guide.md#the-sample-agent");
    expect(linkTarget("https://learn.microsoft.com/x")).toBe("https://learn.microsoft.com/x");
    expect(linkTarget("javascript:alert(1)")).toBeNull();
    expect(linkTarget("http://example.com")).toBeNull();
    expect(html("See the [guide](../guide.md) or [this](ftp://example.com/x).")).toBe(
      "<div class=\"markdown\"><p>See the <a href=\"https://github.com/patrick-shim/ME7-LAB-HYDRATOR/blob/main/docs/guide.md\">guide</a> or <span>this</span>.</p></div>");
  });

  it("shows every published release note without markdown left over", () => {
    expect(Object.keys(notes).length).toBeGreaterThan(30);
    for (const [file, text] of Object.entries(notes)) {
      const version = file.split("/").pop();
      const visible = html(text).replace(/<code>[^<]*<\/code>/g, "").replace(/<[^>]+>/g, "");
      expect(visible, version).not.toMatch(/\*\*|^#+ |\]\(/m);
    }
  });
});
