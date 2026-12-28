import { dateLocale, t } from "../i18n";
import { Icon } from "../ui";
import { KeyText } from "../components/KeyText";
import { Row } from "../components/Practice";
import type { EasmDiscovery, ExposureHost, LabOptions } from "../types";

/** Where something on the page comes from: made by Hydrate, or confirmed by Defender EASM. */
export function SourceChip({ of }: { of: "hydrate" | "easm" | "waiting" }) {
  if (of === "easm") return <span className="chip src-easm"><Icon name="globe" size={12} />EASM</span>;
  if (of === "hydrate") return <span className="chip src-hydrate"><Icon name="layers" size={12} />Hydrate</span>;
  return <span className="chip src-wait"><Icon name="hourglass" size={12} />{t("Not in EASM yet")}</span>;
}

/** What each mark of the list means. */
export function SourceLegend() {
  return <div className="src-legend"><strong>{t("Where each one comes from")}</strong>
    <div><SourceChip of="hydrate" /><span>{t("Hydrate made it and the app put it on the list. It is not a result of EASM.")}</span></div>
    <div><SourceChip of="easm" /><span>{t("EASM confirmed it on the internet and has it in its inventory. With this mark alone, EASM found it and the app did not know it.")}</span></div>
    <div><SourceChip of="waiting" /><span>{t("It is in the lab, but not in EASM's inventory yet.")}</span></div>
  </div>;
}

/** The marks of one host. */
export function Sources({ row }: { row: ExposureHost }) {
  return <span className="src-chips">{row.origin !== "found" && <SourceChip of="hydrate" />}<SourceChip of={row.seen ? "easm" : "waiting"} /></span>;
}

const APPS: Record<Exclude<ExposureHost["origin"], "found">, string> = { juice: "Juice Shop", "juice-waf": "Juice Shop", dvwa: "DVWA", webgoat: "WebGoat" };

/** How a host came onto the list, step by step. */
export function Path({ row }: { row: ExposureHost }) {
  const own = row.seed === row.host;
  const seen = row.firstSeen ? new Date(row.firstSeen) : null;
  const on = seen && !Number.isNaN(seen.getTime()) ? seen.toLocaleDateString(dateLocale(), { dateStyle: "medium" }) : "";
  return <details className="src-path"><summary><Icon name="chevron" size={12} />{t("How did it get here?")}</summary><ol>
    {row.origin !== "found" && <li><SourceChip of="hydrate" /><KeyText as="span">{t("Hydrate made it as the address of {app}, and the app put it on this list.", { app: APPS[row.origin] })}</KeyText></li>}
    <li><span className="chip">seed</span><KeyText as="span">{!row.seed ? t("EASM has not been given a name that leads to it yet.")
      : own ? t("The app gave EASM this very name as a seed.")
      : t("The app gave EASM only {seed} as a seed, not this name.", { seed: row.seed })}</KeyText></li>
    <li><SourceChip of={row.seen ? "easm" : "waiting"} /><KeyText as="span">{!row.seen ? t("EASM has not confirmed it yet. A first discovery can take a few hours, and longer for a new host.")
      : own || !row.seed ? on ? t("EASM confirmed it on the internet and has had it in its inventory since {date}.", { date: on }) : t("EASM confirmed it on the internet and has it in its inventory.")
      : on ? t("EASM found this name under it by itself and has had it in its inventory since {date}.", { date: on }) : t("EASM found this name under it by itself and has it in its inventory.")}</KeyText></li>
  </ol></details>;
}

const ORGANIZATION = "WhoisOrganization:";

/** The seeds EASM has, by the kinds the page shows. */
export function seedsByKind(discovery?: EasmDiscovery | null) {
  const of = (...kinds: string[]) => (discovery?.seeds ?? []).filter(seed => kinds.includes(seed.kind)).map(seed => seed.name);
  return { names: of("domain", "host"), blocks: of("ipBlock"), contacts: of("contact"), organizations: of("attribute").filter(name => name.startsWith(ORGANIZATION)).map(name => name.slice(ORGANIZATION.length)) };
}

/** How many seeds EASM has, and of which kinds. */
export function seedCount(discovery?: EasmDiscovery | null): { value: number; note: string } {
  const { names, blocks, contacts, organizations } = seedsByKind(discovery);
  const parts = [
    names.length > 0 && t("names {count}", { count: names.length }),
    blocks.length > 0 && t("IP block {count}", { count: blocks.length }),
    contacts.length > 0 && t("email {count}", { count: contacts.length }),
    organizations.length > 0 && t("organization {count}", { count: organizations.length }),
  ].filter(Boolean);
  return { value: discovery?.seeds?.length ?? 0, note: parts.join(", ") || t("Hydrate gives them to EASM") };
}

/** Whether EASM has a kind of seed: given, on its way with the next Hydrate, or not given. */
function Given({ count, wanted }: { count: number; wanted: boolean }) {
  if (count > 0) return <span className="chip ok"><Icon name="check" size={12} />{count === 1 ? t("1 seed given") : t("{count} seeds given", { count })}</span>;
  if (wanted) return <span className="chip turn"><Icon name="hourglass" size={12} />{t("The next Hydrate gives it")}</span>;
  return <span className="chip"><Icon name="cross" size={12} />{t("Not given")}</span>;
}

/** What Defender EASM starts from, kind by kind, and what it read by itself. */
export function EasmSeeds({ options, discovery, onOptions }: { options: LabOptions; discovery: EasmDiscovery; onOptions: () => void }) {
  const { names, blocks, contacts, organizations } = seedsByKind(discovery);
  const own = (options.labDomain ?? "").trim().toLowerCase();
  const web = (options.juiceDomain ?? "").trim().replace(/\.$/, "").toLowerCase();
  const read = (text: string) => <span className="src-read"><SourceChip of="easm" />{text}</span>;
  const fill = <button className="button small" onClick={onOptions}>{t("Open Lab options")}</button>;
  return <section className="easm-seeds"><h3>{t("What EASM was given (seeds)")}</h3>
    <KeyText className="panel-copy">{t("EASM starts from its seeds and finds what is connected to them. The app gives it only what is the lab's.")}</KeyText>
    <Row title={t("Domains and hosts")} text={<>{names.length > 0 && <span className="seed-names">{names.join(", ")}</span>}
      {own ? t("{domain} is given whole, because Lab options says that only the lab uses it.", { domain: own }) : web ? t("{domain} is not given whole: servers outside the lab would come up as the lab's.", { domain: web }) : t("The names come with your domain.")}</>}>
      <Given count={names.length} wanted={!!web || !!own} /></Row>
    <Row title={t("IP block")} text={<>{blocks.length > 0 && <span className="seed-names">{blocks.join(", ")}</span>}
      {options.perceptionScenarios ? t("The public address of the cloud scenario's web server, as a block of one address. Hydrate gives it anew when it builds the server again. EASM may show older finds of whoever had this address before.") : t("The block is the public address of the cloud scenario's web server. Turn Perception scenarios on in Lab options to have one.")}
      {(discovery.addresses ?? []).length > 0 && read(t("Found in the block: {addresses}", { addresses: discovery.addresses!.join(", ") }))}</>}>
      <Given count={blocks.length} wanted={!!options.perceptionScenarios} />{!options.perceptionScenarios && fill}</Row>
    <Row title={t("Email contact")} text={<>{contacts.length > 0 && <span className="seed-names">{contacts.join(", ")}</span>}
      {t("The contact address in a domain's registration (WHOIS), not a mailbox of the lab. EASM looks for what is registered with it.")}</>}>
      <Given count={contacts.length} wanted={!!options.labDomainEmail?.trim()} />{!options.labDomainEmail?.trim() && fill}</Row>
    <Row title={t("ASN")} text={<>{t("The number of a network. A registry gives it to an organization that runs its own network, so Hydrate cannot make one. The lab's addresses are in Microsoft's: given as a seed, EASM would start from Microsoft's whole network.")}
      {(discovery.networks ?? []).length > 0 && read(t("Read from the lab's addresses: {values}", { values: discovery.networks!.map(n => `AS${n.replace(/^AS/i, "")}`).join(", ") }))}</>}>
      <span className="chip"><Icon name="cross" size={12} />{t("A lab cannot have one")}</span></Row>
    <Row title={t("WHOIS organization")} text={<>{organizations.length > 0 && <span className="seed-names">{organizations.join(", ")}</span>}
      {t("The organization in a domain's registration. EASM looks for what is registered in its name.")}
      {(discovery.organizations ?? []).length > 0 && read(t("Read from registrations: {values}", { values: discovery.organizations!.join(", ") }))}</>}>
      <Given count={organizations.length} wanted={!!options.labDomainOrg?.trim()} />{!options.labDomainOrg?.trim() && fill}</Row>
  </section>;
}
