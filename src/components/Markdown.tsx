/** Release notes in the window ("What changed" after an update): the markdown
 * of docs/releases/<version>.md, shown as text people read, not as source.
 * Headings, paragraphs, lists (one level of nesting), bold, italic, code and
 * links; everything is built as React elements, never as HTML. */
import type { ReactNode } from "react";
import { openLink } from "../ui";

/** Where a link relative to a release note points: the note's folder in the repository. */
const NOTES_FOLDER = "https://github.com/patrick-shim/ME7-LAB-HYDRATOR/blob/main/docs/releases/";

export type ListItem = { text: string; children: string[] };
export type Block =
  | { kind: "heading"; level: number; text: string }
  | { kind: "paragraph"; text: string }
  | { kind: "list"; ordered: boolean; items: ListItem[] };

export function parseBlocks(markdown: string): Block[] {
  const blocks: Block[] = [];
  let paragraph: string[] = [];
  let list: Extract<Block, { kind: "list" }> | null = null;
  const endParagraph = () => {
    if (paragraph.length) blocks.push({ kind: "paragraph", text: paragraph.join(" ") });
    paragraph = [];
  };
  const endList = () => {
    if (list) blocks.push(list);
    list = null;
  };
  for (const raw of markdown.replace(/\r\n?/g, "\n").split("\n")) {
    const line = raw.replace(/\s+$/, "");
    if (!line.trim()) { endParagraph(); continue; }
    const heading = /^(#{1,6})\s+(.*)$/.exec(line);
    if (heading) { endParagraph(); endList(); blocks.push({ kind: "heading", level: heading[1].length, text: heading[2].replace(/\s+#+$/, "") }); continue; }
    const item = /^(\s*)(?:([-*+])|(\d+)[.)])\s+(.*)$/.exec(line);
    if (item) {
      endParagraph();
      const nested = item[1].length >= 2;
      const current = list as Extract<Block, { kind: "list" }> | null;
      if (nested && current && current.items.length) {
        current.items[current.items.length - 1].children.push(item[4]);
        continue;
      }
      const ordered = item[3] !== undefined;
      if (!current || current.ordered !== ordered) { endList(); list = { kind: "list", ordered, items: [] }; }
      (list as Extract<Block, { kind: "list" }> | null)?.items.push({ text: item[4], children: [] });
      continue;
    }
    // A line under a list item, indented or not, continues it, as on GitHub.
    const current = list as Extract<Block, { kind: "list" }> | null;
    if (current && !paragraph.length) {
      const last = current.items[current.items.length - 1];
      if (/^\s{2,}/.test(raw) && last.children.length) last.children[last.children.length - 1] += ` ${line.trim()}`;
      else last.text += ` ${line.trim()}`;
      continue;
    }
    endList();
    paragraph.push(line.trim());
  }
  endParagraph();
  endList();
  return blocks;
}

/** A link's address: https as written, a path relative to the notes resolved in the repository, anything else none. */
export function linkTarget(href: string): string | null {
  try {
    const url = new URL(href, NOTES_FOLDER);
    return url.protocol === "https:" ? url.href : null;
  } catch {
    return null;
  }
}

const isWord = (c: string | undefined) => !!c && /[\p{L}\p{N}_]/u.test(c);

/** Bold, italic, code and links in one line of text. */
export function inline(text: string, key = "i"): ReactNode[] {
  const out: ReactNode[] = [];
  let plain = "";
  let i = 0;
  const flush = () => { if (plain) out.push(plain); plain = ""; };
  const push = (node: ReactNode) => { flush(); out.push(node); };
  while (i < text.length) {
    const c = text[i];
    const n = `${key}-${out.length}`;
    if (c === "`") {
      const end = text.indexOf("`", i + 1);
      if (end > i + 1) { push(<code key={n}>{text.slice(i + 1, end)}</code>); i = end + 1; continue; }
    }
    if (c === "*" && text[i + 1] === "*") {
      const end = text.indexOf("**", i + 2);
      if (end > i + 2) { push(<strong key={n}>{inline(text.slice(i + 2, end), n)}</strong>); i = end + 2; continue; }
    }
    if (c === "[") {
      const link = /^\[([^\]]+)\]\(([^)\s]+)\)/.exec(text.slice(i));
      if (link) {
        const target = linkTarget(link[2]);
        const label = inline(link[1], n);
        push(target
          ? <a key={n} href={target} onClick={event => { event.preventDefault(); openLink(target).catch(() => undefined); }}>{label}</a>
          : <span key={n}>{label}</span>);
        i += link[0].length;
        continue;
      }
    }
    if ((c === "*" || c === "_") && !isWord(text[i - 1]) && text[i + 1] && !/\s/.test(text[i + 1]) && text[i + 1] !== c) {
      let end = text.indexOf(c, i + 1);
      while (end > 0 && (/\s/.test(text[end - 1]) || isWord(text[end + 1]) || text[end + 1] === c)) end = text.indexOf(c, end + 1);
      if (end > i + 1) { push(<em key={n}>{inline(text.slice(i + 1, end), n)}</em>); i = end + 1; continue; }
    }
    plain += c;
    i += 1;
  }
  flush();
  return out;
}

export function Markdown({ text, className }: { text: string; className?: string }) {
  return <div className={className ? `markdown ${className}` : "markdown"}>
    {parseBlocks(text).map((block, index) => {
      const key = `b${index}`;
      if (block.kind === "heading") {
        const Tag = block.level <= 1 ? "h3" : block.level === 2 ? "h4" : "h5";
        return <Tag key={key}>{inline(block.text, key)}</Tag>;
      }
      if (block.kind === "paragraph") return <p key={key}>{inline(block.text, key)}</p>;
      const List = block.ordered ? "ol" : "ul";
      return <List key={key}>{block.items.map((item, at) => <li key={at}>{inline(item.text, `${key}-${at}`)}
        {item.children.length > 0 && <ul>{item.children.map((child, c) => <li key={c}>{inline(child, `${key}-${at}-${c}`)}</li>)}</ul>}
      </li>)}</List>;
    })}
  </div>;
}
