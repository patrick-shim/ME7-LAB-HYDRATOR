/** The help's tab on Defender EASM's seeds, for someone who never used EASM. It reads and changes nothing. */

import { useEffect, useState, type CSSProperties } from "react";
import { KeyText } from "../components/KeyText";
import { t } from "../i18n";
import { Icon, type IconName } from "../ui";
import { calm, Example, PlayPause, References } from "./parts";
import { ADDRESS, BLOCK_NOTES, block, ENTER, FORGOTTEN, HOME_DNS, KINDS, LIMITS, PARTS, SEED_LINKS, SIZES, STAGES, WAYS, type Kind } from "./seeds";

const delay = (seconds: number) => ({ "--d": `${seconds}s` }) as CSSProperties;

/** Shows one of `count` after the other until it is paused or one is chosen. */
function useTurns(count: number, ms: number, still = 0) {
  const [paused, setPaused] = useState(calm);
  const [at, setAt] = useState(() => calm() ? still : 0);
  useEffect(() => {
    if (paused) return;
    const timer = setInterval(() => setAt(now => (now + 1) % count), ms);
    return () => clearInterval(timer);
  }, [paused, count, ms]);
  return { at, paused, setPaused, choose: (index: number) => { setPaused(true); setAt(index); } };
}

function What() {
  const { at, paused, setPaused, choose } = useTurns(STAGES.length, 2800, STAGES.length - 1);
  return <section id="help-what" className="panel help-box">
    <div className="help-bar"><h2>{t(PARTS.what.title)}</h2><PlayPause paused={paused} onChange={setPaused} /></div>
    <p>{t(PARTS.what.text)}</p>
    <ol className="seed-flow">{STAGES.map((stage, index) => <li key={stage.title} className={`${index <= at ? "in" : ""} ${index === at ? "now" : ""}`}>
      <button type="button" onClick={() => choose(index)}><b>{index + 1}</b>{t(stage.title)}</button><p>{t(stage.text)}</p>
      <div className="seed-nodes">{stage.found.map((item, n) => <span key={item.name ?? item.title} className={`seed-node ${item.look ?? ""}`} style={delay(n * 0.18)}><Icon name={item.icon} size={15} />
        <span>{item.title ? t(item.title) : item.name}{item.title && <small>{item.more ? t(item.more) : item.name}</small>}</span></span>)}</div>
    </li>)}</ol>
    <Example title={t("Example")} text={t(FORGOTTEN)} />
  </section>;
}

const GIVEN: Record<Kind["lab"], { look: string; icon: IconName }> = { app: { look: "ok", icon: "check" }, you: { look: "turn", icon: "user" }, none: { look: "", icon: "cross" } };
const givenText = (lab: Kind["lab"]) => lab === "app" ? t("The app gives it") : lab === "you" ? t("You may enter it") : t("Not given");

function Kinds({ start }: { start?: string }) {
  const [id, setId] = useState(start ?? "ip");
  const kind = KINDS.find(item => item.id === id)!;
  return <section id="help-kinds" className="panel help-box">
    <h2>{t(PARTS.kinds.title)}</h2>
    <p>{t(PARTS.kinds.text)}</p>
    <div className="seed-kinds">{KINDS.map(item => <button key={item.id} type="button" aria-pressed={item.id === id} onClick={() => setId(item.id)}>
      <strong>{t(item.name)}</strong><code>{item.form}</code><span className={`chip ${GIVEN[item.lab].look}`}><Icon name={GIVEN[item.lab].icon} size={11} />{givenText(item.lab)}</span></button>)}</div>
    <div key={id} className="seed-kind"><h3>{t(kind.name)}</h3><p>{t(kind.what)}</p>
      <dl className="help-facts">
        <div><dt>{t("Looks like")}</dt><dd><code>{kind.form}</code></dd></div>
        <div><dt>{t("You can give")}</dt><dd>{t(kind.range)}</dd></div>
        <div><dt>{t("Do not give")}</dt><dd>{t(kind.not)}</dd></div>
        <div><dt>{t("In this lab")}</dt><dd>{t(kind.here)}</dd></div>
      </dl></div>
  </section>;
}

const BITS = ADDRESS.map(part => part.toString(2).padStart(8, "0"));
const NET = ADDRESS.slice(0, 3).join(".");

function Block() {
  const { at, paused, setPaused, choose } = useTurns(SIZES.length, 3600);
  const size = SIZES[at];
  const { count, from } = block(size);
  const to = from + count - 1;
  return <section id="help-ip" className="panel help-box">
    <div className="help-bar"><h2>{t(PARTS.ip.title)}</h2><PlayPause paused={paused} onChange={setPaused} /></div>
    <p><strong>{t(PARTS.ip.lead)}</strong> {t(PARTS.ip.text)}</p>
    <div className="seed-sizes" role="group" aria-label={t("Size of the block")}>{SIZES.map((item, index) => <button key={item} type="button" aria-pressed={index === at} onClick={() => choose(index)}>
      <b>/{item}</b><small>{item === 32 ? t("1 address") : t("{count} addresses", { count: block(item).count })}</small></button>)}</div>
    <div className="seed-block"><div>
      <h3>{t("What does the number after the slash mean?")}</h3>
      <p>{t("An IP address is a row of 32 zeros and ones. The number says how many of them, from the left, are fixed. The more are free, the more addresses are in the block.")}</p>
      <div className="seed-bits" aria-hidden="true">{BITS.map((bits, part) => <div key={part}><span>{[...bits].map((bit, index) => { const fixed = part * 8 + index < size; return <i key={index} className={fixed ? "fixed" : ""}>{fixed ? bit : "?"}</i>; })}</span><small>{ADDRESS[part]}</small></div>)}</div>
      <p className="seed-sum"><code>{NET}.{from}/{size}</code><span>{count === 1 ? t("All 32 are fixed: 1 address") : t("{fixed} fixed, {free} free: {count} addresses, {from} to {to}", { fixed: size, free: 32 - size, count, from: `${NET}.${from}`, to: `${NET}.${to}` })}</span></p>
    </div><div>
      <h3>{t("The addresses in this block")}</h3>
      <div className="seed-grid" role="img" aria-label={count === 1 ? t("1 of 256 addresses is in the block.") : t("{count} of 256 addresses are in the block.", { count })}>{Array.from({ length: 256 }, (_, index) =>
        <i key={index} className={index === ADDRESS[3] ? "lab" : index >= from && index <= to ? "other" : ""} style={delay(Math.min(Math.abs(index - ADDRESS[3]) * 0.003, 0.5))} />)}</div>
      <div className="seed-key"><span><i className="lab" />{t("The lab's server")}</span><span className={count > 1 ? "warn" : ""}><i className="other" />{t("Other people's addresses: {count}", { count: count - 1 })}</span></div>
    </div></div>
    <div className={`notice seed-verdict ${count > 1 ? "turn" : ""}`}><Icon name={count > 1 ? "warning" : "check"} size={16} /><div>{count > 1
      ? t("With /{size} you also say that the {count} addresses beside the lab's server are yours. EASM can then list other people's servers as the lab's.", { size, count: count - 1 })
      : t("Only the address of the lab's server is in it. This is what the app gives.")}</div></div>
    <dl className="seed-notes">{BLOCK_NOTES.map(note => <div key={note.title}><dt>{t(note.title)}</dt><dd>{t(note.text)}</dd></div>)}</dl>
  </section>;
}

function Domain() {
  const [at, setAt] = useState(0);
  const way = WAYS[at];
  const whole = way.id !== "hosts";
  return <section id="help-domain" className="panel help-box">
    <h2>{t(PARTS.domain.title)}</h2>
    <p><strong>{t(PARTS.domain.lead)}</strong> {t(PARTS.domain.text)}</p>
    <div className="seed-ways">{WAYS.map((item, index) => <button key={item.id} type="button" aria-pressed={index === at} onClick={() => setAt(index)}><strong>{t(item.name)}</strong><small>{t(item.note)}</small></button>)}</div>
    <div key={way.id} className="seed-tree">
      <div className={`seed-root ${whole ? "seed" : ""}`}><Icon name="globe" size={18} /><span><strong>{way.domain}</strong><small>{whole ? t("Seed: the whole domain") : t("The domain is not given")}</small></span></div>
      <ul>{way.rows.map((row, index) => <li key={row.host} className={row.lab ? "lab" : whole ? "stray" : "out"} style={delay(0.25 + index * 0.18)}><code>{row.host}.{way.domain}</code><small>{t(row.what)}</small>
        <span className={`chip ${row.lab ? "ok" : whole ? "bad" : ""}`}>{row.lab ? whole ? t("Found by EASM") : t("seed") : whole ? t("Can come up as the lab's") : t("Not a starting point")}</span></li>)}</ul>
    </div>
    <p className="seed-way">{t(way.text)}</p>
    <h3>{t("What do I enter in Lab options?")}</h3>
    <table className="seed-table"><thead><tr><th scope="col">{t("Your situation")}</th><th scope="col">{t("Domain only the lab uses (optional)")}</th></tr></thead>
      <tbody>{ENTER.map(row => <tr key={row.when}><td>{t(row.when)}</td><td><b>{t(row.what)}</b> {t(row.more)}</td></tr>)}</tbody></table>
    <p className="field-hint">{t(HOME_DNS)}</p>
  </section>;
}

export function SeedsTab({ id, onError }: { id?: string; onError: (value: unknown) => void }) {
  return <>
    <What />
    <Kinds start={id?.startsWith("kind-") ? id.slice(5) : undefined} />
    <Block />
    <Domain />
    <section id="help-limits" className="panel help-box">
      <h2>{t(PARTS.limits.title)}</h2>
      <div className="seed-limits">{LIMITS.map(item => <div key={item.title}><Icon name={item.icon} size={17} /><div><strong>{t(item.title)}</strong><KeyText as="span">{t(item.text)}</KeyText></div></div>)}</div>
      <References links={SEED_LINKS} onError={onError} />
    </section>
  </>;
}
