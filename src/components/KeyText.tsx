import { Children, type HTMLAttributes, type ReactNode } from "react";

// A name on screen: it starts with a capital letter and goes on until a word
// that belongs to the sentence around it ("choose Verify when it is ready").
const GOES_ON = "(?!(?:in|to|as|at|if|is|or|on|it|of|so|when|once|then|with|from|under|after|while|until|there|later|first|beside|does|did|has|shows?|says?|lists?|should|starts?|opens?|below|here|for(?! (?:me|updates|leftovers|[A-Z]))|and (?:choose|select|turn|check|open|use|pause|remove|approve|add|delete|Remove|stay|rename|set|sign|finish|verify|keep|copy|its?|the))\\b)[\\w+&'-]+";
const NAME = `(?:Sign in(?: again)?|Do it for me|I've done it|[A-Z][\\w+&-]*(?: ${GOES_ON})*)`;

/**
 * What to look for in a longer text: a name in quotes, a button or the way to
 * a page, an address, the lab's own machines, how long, how much and by when.
 */
const PARTS = [
  /"[^"]{1,90}"/,
  /\[[^\]]+\](?: > \[[^\]]+\])*(?:\([^)]* > [^)]*\))?/,
  /「[^」]+」(?: > 「[^」]+」)*/,
  /［[^］]+］/,
  new RegExp(`${NAME}(?: > ${NAME})+`),
  new RegExp(`[Cc]hoose ${NAME}(?: > ${NAME})*`),
  /[\w.+-]+@[\w-]+(?:\.[\w-]+)+/,
  /\b(?:[a-z][\w-]*\.)+(?:com|net|org|dev|internal|[a-z]{2,3}\.[a-z]{2,3})\b/,
  /\bme7(?:lab|dc|ws)?-\d[\w-]*\b/,
  /US\$\d+(?:,\d{3})*(?:\.\d+)?/,
  /\b\d{4}-\d{2}-\d{2}(?: \d{2}:\d{2})?/,
  /(?:\d{4}년 )?\d{1,2}월 \d{1,2}일|(?:\d{4} ?年 ?)?\d{1,2} ?月 ?\d{1,2} ?日|\b\d{1,2} (?:January|February|March|April|May|June|July|August|September|October|November|December) \d{4}\b/,
  /\bwithin minutes\b|\ba few minutes\b|몇 분(?: 안)?(?=[에이정 ])|数分(?:以内)?/,
  /(?:(?:up to|about|within|최대|약|最大|約)\s?)?(?<![A-Za-z\d])\d+(?:\s?(?:to|-|~|～|〜|から)\s?\d+)?\s?(?:minutes?|min|hours?|days?|weeks?|months?|초|분|시간|일|주|개월|秒|分|時間|日間|日|週間|か月)(?![\w])/,
];
const KEY = new RegExp(`(${PARTS.map(part => part.source).join("|")})`);
const VERB = /^(?:choose|open|check) /i;

/** A text in its plain pieces and, at every odd place, its key ones. */
export function keyParts(text: string): string[] {
  const parts = text.split(new RegExp(KEY, "g"));
  // The word before a button is not its name.
  for (let at = 1; at < parts.length; at += 2) {
    const word = VERB.exec(parts[at]);
    if (word) { parts[at - 1] += word[0]; parts[at] = parts[at].slice(word[0].length); }
  }
  return parts;
}

const shown = (children: ReactNode) => Children.map(children, child => typeof child !== "string" ? child
  : keyParts(child).map((part, index) => index % 2 ? <b key={index} className="key">{part}</b> : part));

/**
 * A longer text, whole, with what matters in it standing out in both themes.
 * A paragraph, or the element `as` names. Elements in it stay as they are.
 */
export function KeyText({ as: Tag = "p", children, ...rest }: HTMLAttributes<HTMLElement> & { as?: "p" | "span" | "div" | "dd" | "li" }): ReactNode {
  return <Tag {...rest}>{shown(children)}</Tag>;
}
