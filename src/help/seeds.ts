/**
 * What the help says about Defender EASM's seeds. No logic. Checked against
 * Microsoft Learn on 28 December 2026 and against engine/easm.rs,
 * easm_seeds.rs and lab_domain.rs; Learn names no largest block and no depth,
 * so neither is given. Names are examples, addresses are from the range set
 * aside for documentation (203.0.113.0/24).
 */

import { mark } from "../i18n";
import type { IconName } from "../ui";
import type { Link } from "./content";

export const DOMAIN = "user-domain.com";
export const LAB_DOMAIN = "user-lab.com";

/** How EASM gets from a seed to an inventory. `name` stays as it is, `title` and `more` are translated. */
export interface Found { icon: IconName; name?: string; title?: string; more?: string; look?: "seed" | "mine" | "ask" }
export const STAGES: { title: string; text: string; found: Found[] }[] = [
  { title: mark("You give a seed"), text: mark("A name or an address you know is yours."), found: [{ icon: "globe", name: DOMAIN, look: "seed" }] },
  { title: mark("It finds names"), text: mark("It collects the hosts of that domain that the internet can see."), found: [
    { icon: "globe", name: `www.${DOMAIN}` }, { icon: "globe", name: `shop.${DOMAIN}` }, { icon: "globe", name: `old-test.${DOMAIN}` }] },
  { title: mark("It follows connections"), text: mark("From everything it found, it looks for what is connected."), found: [
    { icon: "layers", title: mark("IP address"), name: "203.0.113.10" },
    { icon: "key", title: mark("Certificate"), more: mark("Hosts that use the same certificate") },
    { icon: "user", title: mark("Registration (WHOIS)"), more: mark("Domains registered with the same email address") }] },
  { title: mark("It sorts what is yours"), text: mark("A strong connection goes into the inventory. A weak one is left for you to decide."), found: [
    { icon: "check", title: mark("Approved inventory"), more: mark("Yours. EASM keeps looking at it."), look: "mine" },
    { icon: "hourglass", title: mark("Candidate"), more: mark("You check whether it is yours."), look: "ask" }] },
];

/** `lab`: the app gives it, you may enter it in Lab options, or it is not given. */
export interface Kind { id: string; name: string; form: string; what: string; range: string; not: string; here: string; lab: "app" | "you" | "none" }
export const KINDS: Kind[] = [
  { id: "domain", name: mark("Domain"), form: DOMAIN, lab: "you",
    what: mark("A whole name. It leads to every host of that domain that the internet can see."),
    range: mark("A whole domain that you own."),
    not: mark("Someone else's domain. For a lab, also a domain that carries servers outside the lab."),
    here: mark("Given only when you enter a domain that only the lab uses in Lab options.") },
  { id: "host", name: mark("Host"), form: `juice.${DOMAIN}`, lab: "app",
    what: mark("The name of one server. If a domain is an apartment block, a host is one home in it."),
    range: mark("One name at a time, so much narrower than a domain."),
    not: mark("A name that only your internal DNS knows. What the internet cannot see, EASM cannot find."),
    here: mark("The app gives Juice Shop's names and the name that DVWA and WebGoat are under.") },
  { id: "ip", name: mark("IP block"), form: "203.0.113.10/32", lab: "app",
    what: mark("A row of public IP addresses. It finds a server by its address, even one without a name."),
    range: mark("A range of public addresses that you own. The number after the slash sets its size."),
    not: mark("Private addresses such as 10.x or 192.168.x, and an address without a slash and a number. EASM refuses both."),
    here: mark("The app gives the one public address of the cloud scenario's web server, as /32. You do not enter it.") },
  { id: "contact", name: mark("Email contact"), form: `admin@${DOMAIN}`, lab: "you",
    what: mark("The contact address in a domain's registration. It leads to other domains registered with the same address."),
    range: mark("The address that the public registration (WHOIS) shows."),
    not: mark("The address of a service that hides who registered a domain. Many other people's domains carry the same one."),
    here: mark("Optional. If the registration shows no email address, this seed leads to nothing.") },
  { id: "organization", name: mark("WHOIS organization"), form: "Contoso Ltd.", lab: "you",
    what: mark("The organization in a domain's registration. It leads to what is registered in the same name."),
    range: mark("The name exactly as the registration shows it."),
    not: mark("A value that names no real organization, such as REDACTED FOR PRIVACY."),
    here: mark("Optional. Leave it empty if you do not know it.") },
  { id: "asn", name: mark("ASN"), form: "64496", lab: "none",
    what: mark("The number of one network on the internet. Organizations that run a network of their own have one, such as an internet provider or a large company."),
    range: mark("One number stands for every address in that network."),
    not: mark("The number of a cloud provider. Your server is in that network, but the network is not yours."),
    here: mark("Not given. The lab's server is in Microsoft's network, so EASM would start from all of Microsoft's addresses.") },
];

/** The lab's address in the example: 203.0.113.10, the eleventh of 256. */
export const ADDRESS = [203, 0, 113, 10];
export const SIZES = [32, 30, 28, 24];
/** The block of `size` that holds the example address: how many addresses, and the last number of the first. */
export function block(size: number): { count: number; from: number } {
  const count = 2 ** (32 - size);
  return { count, from: ADDRESS[3] - (ADDRESS[3] % count) };
}
export const BLOCK_NOTES: { title: string; text: string }[] = [
  { title: mark("More than one address"), text: mark("A company with 16 addresses in a row can give one /28. Addresses that are apart are given as several /32 blocks.") },
  { title: mark("An address without a slash"), text: mark("EASM refuses it. Even a single address needs /32 after it.") },
  { title: mark("Addresses behind your router"), text: mark("10.x, 172.16 to 172.31 and 192.168.x are private. The internet cannot see them, so they cannot be seeds.") },
  { title: mark("Records you do not know"), text: mark("Cloud addresses are used again. EASM can show old records of whoever had the address before, so check the date it was last seen.") },
];

export interface HostRow { host: string; what: string; lab: boolean }
const OWN: HostRow[] = [
  { host: "juice", what: mark("The lab's Juice Shop"), lab: true }, { host: "juice-waf", what: mark("Juice Shop behind the WAF"), lab: true },
  { host: "www", what: mark("Your website"), lab: false }, { host: "vpn", what: mark("Your VPN at home"), lab: false }, { host: "nas", what: mark("Your storage at home"), lab: false },
];
export const WAYS: { id: "hosts" | "whole" | "lab"; name: string; note: string; text: string; domain: string; rows: HostRow[] }[] = [
  { id: "hosts", name: mark("Give only the hosts"), note: mark("What the app does"), domain: DOMAIN, rows: OWN,
    text: mark("Only the lab's names are starting points. If something that is not the lab's still gets into the inventory, the app sets it aside.") },
  { id: "whole", name: mark("Give the whole domain"), note: mark("Wrong if it carries other servers"), domain: DOMAIN, rows: OWN,
    text: mark("Every name the internet can see is connected to the seed. Your website and your servers at home can then come up as the lab's.") },
  { id: "lab", name: mark("Give a domain only the lab uses"), note: mark("Optional"), domain: LAB_DOMAIN,
    rows: [{ host: "app", what: mark("A name the lab uses"), lab: true }, { host: "test", what: mark("A name the lab uses"), lab: true }],
    text: mark("Everything on this domain is the lab's, so it can be given whole. You see how EASM finds names that nobody told it.") },
];
export const ENTER: { when: string; what: string; more: string }[] = [
  { when: mark("You have one domain, and it also carries a website, mail or servers at home."), what: mark("Leave it empty."), more: mark("The app gives the lab's names itself.") },
  { when: mark("You have one domain, and only the lab uses it."), what: mark("Enter that same domain."), more: mark("You do not need to buy another.") },
  { when: mark("You have a separate domain that only the lab uses."), what: mark("Enter that domain."), more: mark("You can add the email address and the organization of its registration.") },
];

export const LIMITS: { icon: IconName; title: string; text: string }[] = [
  { icon: "key", title: mark("Give only what is yours"), text: mark("A seed says \"this is mine\". If it is not, everything found from it is wrong too.") },
  { icon: "globe", title: mark("It finds only what the internet can see"), text: mark("EASM does not look inside a private network. Defender for Endpoint and Defender for Identity cover that side.") },
  { icon: "hourglass", title: mark("Results take time"), text: mark("A first discovery can take a few hours, and a new host longer. This lab's discovery runs again every week, and EASM runs the same one at most every 12 hours.") },
  { icon: "user", title: mark("You decide on candidates"), text: mark("What is only weakly connected stays a candidate. Check that it is yours before you approve it.") },
  { icon: "cross", title: mark("You can leave things out"), text: mark("A discovery group can have a list of exclusions. Later discoveries do not add those to the inventory.") },
];

/** The parts of the tab, as its headings and the search name them. */
export const PARTS = {
  what: { title: mark("What is a seed?"), text: mark("At first EASM does not know what on the internet is yours. You give it at least one starting point, called a seed. From there it follows the connections and finds the rest by itself.") },
  kinds: { title: mark("What can be a seed?"), text: mark("There are six kinds. Choose one to see what it means and what you can enter.") },
  ip: { title: mark("Why is the IP address given as /32?"), lead: mark("/32 means \"only this one address\"."), text: mark("The block is the lab's web server, which has one public address, so it is a /32. This is not a limit of EASM: a company with more addresses gives a larger block.") },
  domain: { title: mark("I already have a domain. Why does the app ask for another?"), lead: mark("You do not need one. Leave it empty if you have none."), text: mark("The domain of your web apps is already used. It may also carry your website or servers at home, so the app gives EASM only the lab's names, not the whole domain.") },
  limits: { title: mark("Limits to know"), text: "" },
};
export const FORGOTTEN = mark("A company gives only its domain. The list then shows old-test, a server that someone set up years ago and forgot. Finding such servers is what EASM is for.");
export const HOME_DNS = mark("If a name at home exists only in your own DNS, EASM cannot see it. This is about names that the internet can look up.");

const EASM = "azure/external-attack-surface-management/";
export const SEED_LINKS: Link[] = [["What is discovery?", `${EASM}what-is-discovery`], ["Use and manage discovery", `${EASM}using-and-managing-discovery`], ["Understand inventory assets", `${EASM}understanding-inventory-assets`]];
