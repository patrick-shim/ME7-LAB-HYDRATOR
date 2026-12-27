import { describe, expect, it } from "vitest";
import { rendered } from "../test-render";
import { WebAddressCard, builtAlready, recordsMessage } from "./WebAddresses";
import type { DnsRecord, LabOptions, RecordGroup, WebAddresses, WebHost } from "../types";

const record = (kind: DnsRecord["kind"], name: string, value: string, over: Partial<DnsRecord> = {}): DnsRecord => ({ kind, name, fqdn: `${name}.contoso.com`, value, required: true, status: "missing", seen: [], note: "Not found yet.", ...over });
const host = (name: string, kind: WebHost["kind"], opensAfter: string, over: Partial<WebHost> = {}): WebHost => ({ host: `${name}.contoso.com`, kind, opensAfter, code: "", record: "missing", skipped: false, verified: false, ...over });
const group = (step: string, name: string, records: DnsRecord[], over: Partial<RecordGroup> = {}): RecordGroup => ({ step, host: `${name}.contoso.com`, ready: true, done: false, records, ...over });

const task = (over: Partial<WebAddresses> = {}): WebAddresses => ({
  domain: "contoso.com", provider: { name: "ns1.example.net", cloudflare: false }, phase: "dns", waiting: 0, steps: 62,
  hosts: [host("juice", "juice", "juice-domain", { code: "code-1" }), host("juice-waf", "waf", "juice-waf-domain", { code: "code-2" })],
  groups: [
    group("juice-dns", "juice", [record("CNAME", "juice", "app.azurecontainerapps.io"), record("TXT", "asuid.juice", "ABC")]),
    group("juice-waf-dns", "juice-waf", [record("CNAME", "juice-waf", "waf.azurefd.net"), record("TXT", "_dnsauth.juice-waf", "tok")]),
  ],
  ...over,
});

const options = { juiceShop: true, juiceWaf: true, dvwa: true, webgoat: true, easm: true } as LabOptions;

function shown(found: WebAddresses | null, set: Partial<Parameters<typeof WebAddressCard>[0]> = {}) {
  return rendered(<WebAddressCard found={found} options={options} problem={null} count={1} reading={false} hydrating canContinue={false} opens={() => false}
    actions={{ onDomain: async () => true, onCode: async () => true, onAnswer: async () => undefined, onSaveFile: async () => null, onCheck: () => undefined, onError: () => undefined }} {...set} />);
}

describe("the web apps at your domain", () => {
  it("names what is built already before you go on without a domain", () => {
    expect(builtAlready(options, () => false)).toEqual([]);
    expect(builtAlready(options, step => step === "targets-network")).toEqual(["the isolated network of DVWA and WebGoat"]);
    expect(builtAlready(options, () => true)).toHaveLength(2);
    expect(builtAlready({ juiceShop: true } as LabOptions, () => true)).toEqual([]);
  });

  it("asks for the domain first, says what waits for it and shows every address it gives", () => {
    const first = task({ domain: "", phase: "domain", hosts: [], groups: [], waiting: 9 });
    const html = shown(first);
    expect(html).toContain("Connect your web apps to your domain");
    expect(html).toContain("The lab does not wait: it goes on being built.");
    expect(html).toContain("9 of 62 steps wait for the domain");
    expect(html).toContain("The other 53 steps go on");
    expect(html).toContain("Go on without a domain");
    for (const name of ["juice", "juice-waf", "dvwa.lab", "webgoat.lab"]) expect(html).toContain(`<b>${name}.contoso.com</b>`);
    // Nothing to go on with before a domain is typed.
    expect(html).toMatch(/<button type="submit" class="button primary" disabled="">/);
    expect(shown(first, { options: { juiceShop: true } as LabOptions })).not.toContain("juice-waf.contoso.com");
    expect(shown(first, { hydrating: false })).toContain("Hydrate builds the other 53 steps also without the domain.");
  });

  it("changes the domain a lab has, without offering to go on without one", () => {
    const html = shown(task(), { changing: true, options: { ...options, juiceDomain: "contoso.com", juiceHost: "shop" } });
    expect(html).toContain("<b>shop.contoso.com</b>");
    expect(html).toContain("Cancel");
    expect(html).not.toContain("Go on without a domain");
    expect(html).toMatch(/<button type="submit" class="button primary">/);
  });

  it("asks for Perception's codes first, one box for each address, and lets you go on without them", () => {
    const hosts = task().hosts.map(item => ({ ...item, code: "" }));
    const html = shown(task({ phase: "codes", hosts }));
    expect(html).toContain("Connect your web apps to contoso.com");
    expect(html.match(/Paste its code here/g)).toHaveLength(2);
    expect(html).toContain("Skip, I don&#x27;t use the pen test");
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*>Next: DNS records/);
    expect(html).not.toContain("app.azurecontainerapps.io");
    // With one pasted, the button says what goes missing.
    expect(shown(task({ phase: "codes", hosts: [{ ...hosts[0], code: "code-1" }, hosts[1]] }))).toContain("Go on without the missing codes");
  });

  it("assumes no provider: the records with short and full names, and a message for whoever looks after the DNS", () => {
    const html = shown(task());
    expect(html).toContain("ns1.example.net");
    expect(html).toContain("Add these 4 records where your DNS is kept");
    expect(html).toContain("asuid.juice.contoso.com");
    expect(html).toContain("Copy as a message");
    expect(html).toContain("If your provider offers a proxy or CDN for this record, leave it off.");
    expect(html).not.toContain("Open Cloudflare DNS");
    // Nobody could be asked who keeps the DNS: the same list.
    expect(shown(task({ provider: null }))).toContain("Add these 4 records where your DNS is kept");
  });

  it("offers Cloudflare's import at Cloudflare, with the records folded away", () => {
    const html = shown(task({ provider: { name: "Cloudflare", cloudflare: true } }));
    expect(html).toContain("Add all 4 at once");
    expect(html).toContain("Import and Export");
    expect(html).not.toContain("asuid.juice.contoso.com");
  });

  it("opens the group whose record needs a change, with what to do", () => {
    const groups = task().groups;
    groups[0].records[0] = { ...groups[0].records[0], status: "wrong", seen: ["old"], note: "Points at old now." };
    const html = shown(task({ provider: { name: "Cloudflare", cloudflare: true }, groups }));
    expect(html).toContain("Needs a change");
    expect(html).toContain("Points at old now.");
    expect(html).toContain("Add the 3 that are missing at once");
  });

  it("has you wait while Azure has not given every value, so you visit your DNS once", () => {
    const groups = task().groups;
    groups[1] = { ...groups[1], ready: false, records: [record("CNAME", "juice-waf", "", { status: "waiting" })] };
    const html = shown(task({ groups }));
    expect(html).toContain("Azure is not ready with every address yet");
    expect(html).toContain("The app fills it in by itself.");
    expect(html).not.toContain("Copy as a message");
    expect(shown(task({ groups }), { hydrating: false, canContinue: true })).toContain("Choose Continue hydrating at the top of the page");
  });

  it("ends in Perception, and says of each address whether it opens", () => {
    const done = task({ phase: "verify" });
    done.hosts = done.hosts.map(item => ({ ...item, record: "found" }));
    done.groups = done.groups.map(item => ({ ...item, done: true, records: item.records.map(row => ({ ...row, status: "found" as const })) }));
    const html = shown(done, { opens: step => step === "juice-domain" });
    expect(html).toContain("Choose Verify next to each address in Perception");
    expect(html.match(/Code found/g)).toHaveLength(2);
    expect(html).toContain("Opens now");
    expect(html).toContain("Certificate on its way, up to an hour");
    expect(html).toContain("I&#x27;ve done it");
    expect(html).not.toContain("Continue hydrating");
    // No run is going: nothing goes on by itself.
    const still = shown(done, { hydrating: false, canContinue: true });
    expect(still).toContain("Continue hydrating");
    expect(still).not.toContain("goes on by itself");
  });

  it("says so when the app could not look, and keeps what it had", () => {
    expect(shown(null, { problem: "No network." })).toContain("Try again");
    const html = shown(task(), { problem: "No network." });
    expect(html).toContain("The app could not look");
    expect(html).toContain("app.azurecontainerapps.io");
  });

  it("writes only what is still missing into the message", () => {
    const groups = task().groups;
    groups[0].records[0] = { ...groups[0].records[0], status: "found" };
    groups[1] = { ...groups[1], done: true, records: groups[1].records.map(row => ({ ...row, status: "unchecked" as const })) };
    groups[0].records.push(record("TXT", "_msft-verify.juice", "", { required: false }));
    const text = recordsMessage("contoso.com", groups);
    expect(text).toContain("Please set these DNS records at contoso.com (1).");
    expect(text).toContain("1. TXT\nName: asuid.juice (asuid.juice.contoso.com)\nValue: ABC");
    expect(text).not.toContain("app.azurecontainerapps.io");
    expect(text).not.toContain("_msft-verify");
  });
});
