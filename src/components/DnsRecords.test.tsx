import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { DnsRecords, RECORD_STATUS } from "./DnsRecords";
import { juiceHostName, juiceProblems, juiceWafHostName, juiceWafProblems, optionProblems } from "../lab-options";
import type { DnsRecord, LabOptions } from "../types";

const record = (over: Partial<DnsRecord>): DnsRecord => ({ kind: "CNAME", name: "juice", fqdn: "juice.contoso.com", value: "app.azurecontainerapps.io", required: true, status: "missing", seen: [], note: "Not found yet.", ...over });
const options: LabOptions = { region: "eastus2", vmSize: "Standard_D4s_v5", licenseSkuId: "", personas: ["lab-user1"], shutdownTime: "1900", timeZone: "Korea Standard Time", budgetUsd: 300, includeVm: true };

describe("Juice Shop", () => {
  it("checks its fields by the engine's rules", () => {
    expect(juiceProblems({ ...options })).toEqual([]);
    expect(juiceProblems({ ...options, juiceDomain: "contoso.com", juiceHost: "juice", juiceToken: "abc-123_XYZ" })).toEqual([]);
    for (const [juiceDomain, juiceHost, juiceToken] of [["https://contoso.com", "juice", ""], ["contoso", "juice", ""], ["contoso.com", "juice.lab", ""], ["contoso.com", "", ""], ["", "juice", ""], ["contoso.com", "juice", "has space"], ["contoso.com", "juice", "\"q\""]]) {
      expect(juiceProblems({ ...options, juiceDomain, juiceHost, juiceToken }).length, `${juiceDomain} ${juiceHost} ${juiceToken}`).toBeGreaterThan(0);
    }
    expect(optionProblems({ ...options, juiceDomain: "contoso", juiceHost: "juice" })).toHaveLength(1);
    expect(juiceHostName({ ...options, juiceDomain: "contoso.com.", juiceHost: "juice" })).toBe("juice.contoso.com");
    expect(juiceHostName(options)).toBe("");
  });

  it("lists each record with its status, Copy buttons and the token box", () => {
    const html = renderToStaticMarkup(<DnsRecords waiting host="juice.contoso.com" domain="contoso.com" token="" locked={false} onSaveToken={async () => {}} onError={() => {}} records={[
      record({ status: "found", note: "Found." }),
      record({ kind: "TXT", name: "asuid.juice", fqdn: "asuid.juice.contoso.com", value: "ABC", status: "wrong", seen: ["OLD"], note: "Wrong value: DNS has OLD now." }),
      record({ kind: "TXT", name: "_msft-verify.juice", fqdn: "_msft-verify.juice.contoso.com", value: "", required: false, status: "waiting", note: "Optional here." }),
    ]} />);
    expect(html).toContain("Records for juice.contoso.com");
    expect(html).toContain(RECORD_STATUS.found);
    expect(html).toContain(RECORD_STATUS.wrong);
    expect(html).toContain("optional");
    expect(html).toContain("Perception&#x27;s token");
    expect(html.match(/Copy/g)?.length).toBeGreaterThanOrEqual(5);
    expect(html).toContain("Save token");
    expect(html).not.toContain("The required records are there");
    // How to add them, and what to expect after: the host name opens only once the next step is done.
    expect(html).toContain("DNS &gt; Records &gt; Add record");
    expect(html).toContain("DNS only (grey cloud)");
    expect(html).toContain("after it has ended, choose Continue hydrating");
    expect(html).toContain("ERR_CONNECTION_RESET is expected");
    expect(html).not.toContain("for the CAA row");
    // The rows are those of the last plan read: they do not turn Found by themselves, so the panel does not say they do.
    expect(html).toContain("Save. Public DNS usually has the records within a minute or two, and the app then marks this step done by itself. To see each row&#x27;s status sooner, choose Check now while no run is going.");
    expect(html).not.toContain("Each row turns Found");
  });

  // The panel is shown on a step that is to do, blocked or failed too. Check now
  // is not on such a step and nothing marks it done until a run comes to it:
  // the panel names neither there.
  it("names neither Check now nor a check by the app on a step that is not Your turn", () => {
    for (const frontDoor of [false, true]) {
      const html = renderToStaticMarkup(<DnsRecords frontDoor={frontDoor} host="juice.contoso.com" domain="contoso.com" token="" locked={false} onSaveToken={async () => {}} onError={() => {}} records={[
        record({ value: "", status: "waiting", note: "Shown once Juice Shop runs." }),
      ]} />);
      expect(html).toContain("<li>Save. Public DNS usually has the records within a minute or two.</li>");
      expect(html).not.toContain("Check now");
      expect(html).not.toContain("marks this step done by itself");
      // What a run does next is still said under the list.
      expect(html).toContain("A run that is still going goes on by itself once the records are found; after it has ended, choose Continue hydrating.");
    }
  });

  it("shows a CAA row to add when the domain leaves out DigiCert", () => {
    const html = renderToStaticMarkup(<DnsRecords host="juice.contoso.com" domain="contoso.com" token="" locked={false} onSaveToken={async () => {}} onError={() => {}} records={[
      record({ status: "found", note: "Found." }),
      record({ kind: "CAA", name: "@", fqdn: "contoso.com", value: "0 issue \"digicert.com\"", seen: ["letsencrypt.org"], note: "Your domain's CAA records let only letsencrypt.org issue certificates." }),
    ]} />);
    expect(html).toContain("CAA");
    expect(html).toContain("0 issue &quot;digicert.com&quot;");
    expect(html).toContain("for the CAA row, see its note");
    expect(html).toContain("let only letsencrypt.org");
    expect(html).not.toContain("The required records are there");
  });
});

describe("Juice Shop behind Azure WAF", () => {
  const juice = { ...options, juiceShop: true, juiceDomain: "contoso.com", juiceHost: "juice" };
  it("checks its fields by the engine's rules", () => {
    expect(juiceWafProblems({ ...options })).toEqual([]);
    expect(juiceWafProblems({ ...juice, juiceWaf: true })).toEqual([]);
    expect(juiceWafProblems({ ...juice, juiceWaf: true, juiceWafHost: "shop-waf", juiceWafTier: "premium", juiceWafToken: "abc-123" })).toEqual([]);
    expect(juiceWafProblems({ ...options, juiceWaf: true }).length, "needs Juice Shop").toBeGreaterThan(0);
    expect(juiceWafProblems({ ...juice, juiceDomain: "", juiceWaf: true }).length, "needs the domain").toBeGreaterThan(0);
    expect(juiceWafProblems({ ...juice, juiceWaf: true, juiceWafHost: "juice" }).length, "not Juice Shop's own host name").toBeGreaterThan(0);
    expect(juiceWafProblems({ ...juice, juiceWaf: true, juiceWafHost: "a.b" }).length).toBeGreaterThan(0);
    expect(juiceWafProblems({ ...juice, juiceWaf: true, juiceWafTier: "classic" }).length).toBeGreaterThan(0);
    expect(juiceWafHostName({ ...juice, juiceWaf: true })).toBe("juice-waf.contoso.com");
    expect(juiceWafHostName({ ...juice, juiceWaf: true, juiceWafHost: "Shop-WAF" })).toBe("shop-waf.contoso.com");
  });

  it("says what Front Door needs: its values once ready, DNS only, and up to an hour for the certificate", () => {
    const html = renderToStaticMarkup(<DnsRecords frontDoor waiting host="juice-waf.contoso.com" domain="contoso.com" token="" locked={false} onSaveToken={async () => {}} onError={() => {}} records={[
      record({ name: "juice-waf", fqdn: "juice-waf.contoso.com", value: "", status: "waiting", note: "Shown once Front Door is ready." }),
      record({ kind: "TXT", name: "_dnsauth.juice-waf", fqdn: "_dnsauth.juice-waf.contoso.com", value: "tok-123", status: "wrong", seen: ["x"], note: "Wrong value: DNS has x now." }),
    ]} />);
    expect(html).toContain("Records for juice-waf.contoso.com");
    expect(html).toContain("Known once Front Door is ready");
    expect(html).toContain("Perception&#x27;s tests must reach Front Door&#x27;s WAF");
    expect(html).toContain("up to an hour");
    expect(html).not.toContain("ERR_CONNECTION_RESET");
    expect(html).toContain(RECORD_STATUS.wrong);
    expect(html).toContain("choose Check now while no run is going");
    expect(html).not.toContain("Each row turns Found");
  });
});
