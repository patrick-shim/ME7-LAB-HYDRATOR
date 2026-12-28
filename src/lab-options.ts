/** The Lab options as the window uses them: the form, its checks (the same
 *  rules as the engine's), the host names they give and what they cost. */
import costs from "./costs.json";
import { t } from "./i18n";
import type { LabOptions } from "./types";

/**
 * What Lab options shows after the lab's saved options changed while the
 * page was open (a save from the command line or another window, seen when
 * the window comes back to the front): the saved ones, unless something was
 * changed on the page since it last took them. Edits under way stay, and
 * Save then writes them as before.
 */
export function followSavedOptions(shown: LabOptions | null, taken: LabOptions | null, saved: LabOptions | null): LabOptions | null {
  if (!saved) return shown;
  return shown === null || JSON.stringify(shown) === JSON.stringify(taken) ? saved : shown;
}

/**
 * Lab options as the page holds them: what the form shows, and what it
 * would show had nothing been changed on it. That is the saved options the
 * page last took or, for a lab that has none, the defaults and the
 * recommended license, which the page fills in by itself. The two read the
 * same until you change something: options saved elsewhere are followed
 * for as long, and an edit of yours stays, in whichever order the
 * defaults, the tenant's licenses and a save made elsewhere arrive.
 */
export interface OptionsForm {
  /** Null until the defaults or the saved options are read. */
  shown: LabOptions | null;
  /** What the page took or chose by itself: what it shows while nothing was changed on it. */
  taken: LabOptions | null;
  /** The lab's saved options were taken: the defaults and the recommended license are for a lab that has none. */
  saved: boolean;
  /** The license the tenant's list recommends, once it is read. */
  recommended?: string;
}

/** Lab options as the page opens: the lab's saved options, or nothing yet for a lab that has none. */
export function optionsForm(saved: LabOptions | null): OptionsForm {
  return { shown: saved, taken: saved, saved: !!saved };
}

/**
 * The defaults of a lab with no saved options were read. They fill a page
 * that shows nothing yet, with the recommended license when the tenant's
 * list was read before them. They never replace options saved meanwhile,
 * nor what the page shows already.
 */
export function withDefaultOptions(form: OptionsForm, defaults: LabOptions): OptionsForm {
  if (form.saved || form.shown) return form;
  const filled = form.recommended && !defaults.licenseSkuId ? { ...defaults, licenseSkuId: form.recommended } : defaults;
  return { ...form, shown: filled, taken: filled };
}

/**
 * The tenant's list of licenses recommends one. Only a lab with no saved
 * options gets it, and only once: saved options keep their choice, Don't
 * assign licenses included, and so does a choice you made after it. It is
 * the page's choice, not an edit of yours, so it goes into both.
 */
export function withRecommendedLicense(form: OptionsForm, skuId: string): OptionsForm {
  if (form.saved || form.recommended) return form;
  const fill = (options: LabOptions | null) => options && !options.licenseSkuId ? { ...options, licenseSkuId: skuId } : options;
  return { ...form, recommended: skuId, shown: fill(form.shown), taken: fill(form.taken) };
}

/** The lab's saved options as the window just read them: followed unless something was changed on the page (followSavedOptions). */
export function withSavedOptions(form: OptionsForm, saved: LabOptions | null): OptionsForm {
  // Nothing saved yet, or the very ones the page took already.
  if (!saved || saved === form.taken) return form;
  return { ...form, shown: followSavedOptions(form.shown, form.taken, saved), taken: saved, saved: true };
}

/** A time as the engine keeps it, such as 1900. */
const SHUTDOWN_TIME = /^([01]\d|2[0-3])[0-5]\d$/;

/** The options with the VM on or off. The shutdown time cannot be changed while
 *  it is off, so one left empty goes back to the default instead of blocking Save. */
export function withVm(options: LabOptions, includeVm: boolean): LabOptions {
  return { ...options, includeVm, shutdownTime: SHUTDOWN_TIME.test(options.shutdownTime) ? options.shutdownTime : "1900" };
}

/**
 * Client-side mirror of the backend checks, so the form can explain problems
 * before saving. Lab options has no field for a host name, so it leaves the
 * names out (`names` false): the app gives an option you turn on a free name
 * when it saves (engine/web_addresses.rs free_names).
 */
export function optionProblems(options: LabOptions, names = true): string[] {
  const problems: string[] = [];
  if (!/^[a-z0-9]+$/.test(options.region)) problems.push(t("Region must be an Azure region name such as eastus2."));
  if (!/^Standard_[A-Za-z0-9_]+$/.test(options.vmSize)) problems.push(t("VM size must look like Standard_D4s_v5."));
  if (!SHUTDOWN_TIME.test(options.shutdownTime)) problems.push(t("Choose a time for the daily shutdown."));
  if (options.includeVm && !options.timeZone.trim()) problems.push(t("Choose a time zone for the shutdown schedule."));
  if (!(options.budgetUsd >= 10 && options.budgetUsd <= 5000)) problems.push(t("Budget must be between US$10 and US$5,000 a month."));
  if (!options.personas.length) problems.push(t("Pick at least one persona."));
  problems.push(...juiceProblems(options));
  problems.push(...juiceWafProblems(options, names));
  problems.push(...targetsProblems(options, names));
  if (options.easm && !options.juiceShop) problems.push(t("Defender EASM starts from the lab's own host names, so it needs Juice Shop: turn Juice Shop on too, or turn Defender EASM off."));
  problems.push(...labDomainProblems(options));
  return problems;
}

/** Words of the services that hide who registered a domain (engine/lab_domain.rs HIDDEN). */
const HIDDEN = ["privacy", "private", "proxy", "protect", "redacted", "whoisguard", "withheld", "masked", "not disclosed"];

/** The domain only the lab uses and its registration, by the same rules as the engine (engine/lab_domain.rs check_options). */
export function labDomainProblems(options: LabOptions): string[] {
  const whole = (domain: string) => domain.length <= 253 && domain.split(".").length > 1 && domain.split(".").every(label => DNS_LABEL.test(label)) && /[a-z]/.test(domain.split(".").at(-1)!);
  const domain = (options.labDomain ?? "").trim().replace(/\.$/, "").toLowerCase();
  const email = (options.labDomainEmail ?? "").trim().toLowerCase();
  const org = (options.labDomainOrg ?? "").trim();
  if (!domain) return email || org ? [t("Enter the domain only the lab uses first: the contact address and the organization are those of its registration.")] : [];
  const problems: string[] = [];
  if (!whole(domain)) problems.push(t("Enter the domain only the lab uses, such as contoso-lab.com."));
  const [user, host, ...more] = email.split("@");
  if (email && (more.length > 0 || !/^[a-z0-9._%+-]{1,64}$/.test(user) || !whole(host ?? ""))) problems.push(t("Enter the contact email address as the domain's registration shows it, or leave it empty."));
  if (org.length > 100) problems.push(t("Enter the organization as the domain's registration shows it, at most 100 characters, or leave it empty."));
  for (const given of [email, org]) {
    if (HIDDEN.some(word => given.toLowerCase().includes(word))) problems.push(t("{given} looks like the service that hides who registered the domain. Thousands of other domains have the same, so EASM would find those. Turn the privacy service off at your registrar and enter your own, or leave the field empty.", { given }));
  }
  return problems;
}

const DNS_LABEL = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/;

/** The Juice Shop fields, by the same rules as the engine (engine/juice.rs check_options). */
export function juiceProblems(options: LabOptions): string[] {
  const domain = (options.juiceDomain ?? "").trim().replace(/\.$/, "");
  const host = (options.juiceHost ?? "").trim();
  const token = (options.juiceToken ?? "").trim();
  const problems: string[] = [];
  if (domain && /:\/\/|[/:]/.test(domain)) problems.push(t("Enter the domain alone, such as contoso.com, without https:// or a path."));
  else if (domain && (domain.length > 253 || domain.split(".").length < 2 || !domain.split(".").every(label => DNS_LABEL.test(label)))) problems.push(t("Enter a domain such as contoso.com: lowercase letters, digits and hyphens, with a dot."));
  if (host && !DNS_LABEL.test(host)) problems.push(t("Enter one host name label, such as juice: lowercase letters, digits and hyphens, no dots."));
  if (!domain !== !host) problems.push(t("Enter both the domain and the host name for Juice Shop, or leave both empty."));
  if (token.length > 255 || !/^[!#-~]*$/.test(token)) problems.push(t("Paste Perception's token as it is shown: at most 255 characters, no spaces or quotes."));
  return problems;
}

/** The Juice Shop behind WAF fields, by the same rules as the engine (engine/juice_waf.rs check_options). */
export function juiceWafProblems(options: LabOptions, names = true): string[] {
  const host = (options.juiceWafHost ?? "").trim();
  const token = (options.juiceWafToken ?? "").trim();
  const tier = (options.juiceWafTier ?? "").trim().toLowerCase();
  const problems: string[] = [];
  if (names && host && !DNS_LABEL.test(host)) problems.push(t("Enter one host name label for Juice Shop behind WAF, such as juice-waf: lowercase letters, digits and hyphens, no dots."));
  if (!["", "standard", "premium"].includes(tier)) problems.push(t("Front Door's tier must be standard or premium."));
  if (token.length > 255 || !/^[!#-~]*$/.test(token)) problems.push(t("Paste Perception's token as it is shown: at most 255 characters, no spaces or quotes."));
  if (options.juiceWaf) {
    if (!options.juiceShop) problems.push(t("Juice Shop behind Azure WAF needs Juice Shop: turn Juice Shop on too, or turn Juice Shop behind Azure WAF off."));
    else if (names && juiceWafLabel(options) === (options.juiceHost ?? "").trim().toLowerCase()) problems.push(t("Choose a host name for Juice Shop behind WAF other than Juice Shop's own, such as juice-waf."));
  }
  return problems;
}

/** The lab's public IPv4 address rule (engine/targets.rs public_address). */
function publicAddress(value: string): boolean {
  const parts = value.split(".");
  if (parts.length !== 4 || !parts.every(part => /^(0|[1-9]\d{0,2})$/.test(part) && Number(part) <= 255)) return false;
  const [a, b, c] = parts.map(Number);
  const own = a === 0 || a === 10 || a === 127 || a >= 224 || (a === 100 && b >= 64 && b < 128) || (a === 169 && b === 254) || (a === 172 && b >= 16 && b < 32) || (a === 192 && b === 168);
  const examples = (a === 192 && b === 0 && c === 2) || (a === 198 && b === 51 && c === 100) || (a === 203 && b === 0 && c === 113);
  return !own && !examples && value !== "168.63.129.16";
}

/** What is wrong with the one address DVWA and WebGoat may connect to; nothing when it is empty. */
export function toolAddressProblem(value: string): string | null {
  const address = value.trim();
  return address && !publicAddress(address) ? t("Enter one public IPv4 address for the pen test tool, such as the one your tool's server has on the internet, or leave it empty.") : null;
}

/** The DVWA and WebGoat fields, by the same rules as the engine (engine/targets.rs check_options). */
export function targetsProblems(options: LabOptions, names = true): string[] {
  const problems: string[] = [];
  if ([options.dvwaToken, options.webgoatToken].some(token => (token ?? "").trim().length > 255 || !/^[!#-~]*$/.test((token ?? "").trim()))) problems.push(t("Paste Perception's token as it is shown: at most 255 characters, no spaces or quotes."));
  const callback = toolAddressProblem(options.targetsCallback ?? "");
  if (callback) problems.push(callback);
  if (!options.dvwa && !options.webgoat) return problems;
  if (!options.juiceShop) return [...problems, t("DVWA and WebGoat get their host names under Juice Shop's domain: turn Juice Shop on too, or turn both off.")];
  const domain = (options.juiceDomain ?? "").trim().replace(/\.$/, "");
  if (`webgoat.a.${domain}`.length > 64) return [...problems, t("This domain is too long for DVWA and WebGoat: their host names would be longer than the 64 characters a certificate allows. Use a shorter domain, or turn both off.")];
  if (!names) return problems;
  const label = targetsLabel(options);
  if (!DNS_LABEL.test(label)) problems.push(t("Enter one name for the vulnerable web apps, such as lab: lowercase letters, digits and hyphens, no dots."));
  else if (!domain) return problems;
  else if (label === (options.juiceHost ?? "").trim().toLowerCase() || (options.juiceWaf && label === juiceWafLabel(options))) problems.push(t("The name {label} is already a Juice Shop's host name. Choose another one for the vulnerable web apps, such as lab.", { label }));
  else if (`webgoat.${targetsZone(options)}`.length > 64) problems.push(t("The host names of the vulnerable web apps would be longer than the 64 characters a certificate allows. Choose a shorter name."));
  return problems;
}

/** The name DVWA's and WebGoat's host names are under, "lab" when none is entered (engine/targets.rs label). */
export function targetsLabel(options: LabOptions | null | undefined): string {
  return (options?.targetsLabel ?? "").trim().toLowerCase() || "lab";
}

/** Their DNS zone, such as lab.contoso.com, once the domain is set. */
export function targetsZone(options: LabOptions | null | undefined): string {
  const domain = (options?.juiceDomain ?? "").trim().replace(/\.$/, "").toLowerCase();
  return domain ? `${targetsLabel(options)}.${domain}` : "";
}

/** The WAF host name label: the one entered, or Juice Shop's own with -waf (engine/juice_waf.rs label). */
export function juiceWafLabel(options: LabOptions | null | undefined): string {
  const own = (options?.juiceWafHost ?? "").trim().toLowerCase();
  if (own) return own;
  const juice = (options?.juiceHost ?? "").trim().toLowerCase();
  return juice ? `${juice}-waf` : "juice-waf";
}

/** The full WAF host name Perception tests, such as juice-waf.contoso.com, once the domain is set. */
export function juiceWafHostName(options: LabOptions | null | undefined): string {
  const domain = (options?.juiceDomain ?? "").trim().replace(/\.$/, "");
  return domain ? `${juiceWafLabel(options)}.${domain}`.toLowerCase() : "";
}

/** Front Door's base fee a month in the tier the options choose. */
export function frontDoorUsd(options: LabOptions): number {
  return options.juiceWafTier === "premium" ? costs.frontDoorPremium : costs.frontDoorStandard;
}

/** The lab's Azure cost a month with these options, before licenses, Perception runs and subscription-wide Defender plans. */
export function monthlyEstimate(options: LabOptions): number {
  const { juiceShop } = options;
  const targets = Number(!!options.dvwa) + Number(!!options.webgoat);
  return costs.base
    + (options.includeVm ? costs.vm : 0)
    + (options.mcpGateway ? costs.weatherMcp : 0)
    + (juiceShop ? costs.juice : 0)
    + (juiceShop && options.juiceWaf ? frontDoorUsd(options) + costs.juice : 0)
    + (juiceShop && targets > 0 ? costs.targetsNetwork + targets * costs.target : 0)
    + (juiceShop && options.easm ? costs.easm : 0)
    + (options.perceptionScenarios ? costs.scenario : 0)
    + (options.identity ? costs.identity : 0);
}

/** The names under your domain, as the Hydrate page takes them; one left out keeps the lab's, or the usual one. */
export interface AddressNames { juice?: string; waf?: string; targets?: string }

/** The options with your domain, as the engine keeps them (engine/web_addresses.rs with_domain): to show the names and their problems before you go on. */
export function withDomain(options: LabOptions, domain: string, names: AddressNames = {}): LabOptions {
  const name = (own: string | undefined, had: string | undefined) => (own ?? had ?? "").trim().toLowerCase();
  return {
    ...options, noDomain: false, juiceDomain: domain.trim().replace(/\.$/, "").toLowerCase(),
    juiceHost: name(names.juice, options.juiceHost) || "juice", juiceWafHost: name(names.waf, options.juiceWafHost), targetsLabel: name(names.targets, options.targetsLabel),
  };
}

/** What is wrong with the domain or a name under it. */
export function addressProblems(options: LabOptions): string[] {
  return [...juiceProblems(options), ...juiceWafProblems(options), ...targetsProblems(options)];
}

/**
 * The options as Lab options saves them. The page asks for no address: what
 * the Hydrate page and Web app attack and defense have saved stays, also
 * when it was saved while this page was open.
 */
export function withAddresses(options: LabOptions, saved: LabOptions | null): LabOptions {
  if (!saved) return options;
  const { juiceDomain, juiceHost, juiceToken, noDomain, juiceWafHost, juiceWafToken, targetsLabel, targetsCallback, dvwaToken, webgoatToken } = saved;
  return { ...options, juiceDomain, juiceHost, juiceToken, noDomain, juiceWafHost, juiceWafToken, targetsLabel, targetsCallback, dvwaToken, webgoatToken };
}

/** The full host name Perception tests, such as juice.contoso.com, when both fields are set. */
export function juiceHostName(options: LabOptions | null | undefined): string {
  const domain = (options?.juiceDomain ?? "").trim().replace(/\.$/, "");
  const host = (options?.juiceHost ?? "").trim();
  return domain && host ? `${host}.${domain}`.toLowerCase() : "";
}
