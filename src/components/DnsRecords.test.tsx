import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { RECORD_STATUS, RecordRows, tokenProblem } from "./DnsRecords";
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

  it("lists each record with its status and a Copy button for its name and value", () => {
    const html = renderToStaticMarkup(<RecordRows unknown="Known once Juice Shop runs" records={[
      record({ status: "found", note: "Found." }),
      record({ kind: "TXT", name: "asuid.juice", fqdn: "asuid.juice.contoso.com", value: "ABC", status: "wrong", seen: ["OLD"], note: "Has OLD now." }),
      record({ name: "other", fqdn: "other.contoso.com", value: "", status: "waiting", note: "" }),
    ]} />);
    expect(html).toContain(RECORD_STATUS.found);
    expect(html).toContain(RECORD_STATUS.wrong);
    expect(html).toContain("Has OLD now.");
    expect(html).toContain("Known once Juice Shop runs");
    expect(html.match(/>Copy</g)?.length).toBe(5);
  });

  it("refuses a code with spaces or quotes", () => {
    expect(tokenProblem("abc-123_XYZ")).toBe("");
    for (const bad of ["has space", "\"q\"", "x".repeat(256)]) expect(tokenProblem(bad), bad).not.toBe("");
  });
});

describe("Juice Shop behind Azure WAF", () => {
  const juice = { ...options, juiceShop: true, juiceDomain: "contoso.com", juiceHost: "juice" };
  it("checks its fields by the engine's rules", () => {
    expect(juiceWafProblems({ ...options })).toEqual([]);
    expect(juiceWafProblems({ ...juice, juiceWaf: true })).toEqual([]);
    expect(juiceWafProblems({ ...juice, juiceWaf: true, juiceWafHost: "shop-waf", juiceWafTier: "premium", juiceWafToken: "abc-123" })).toEqual([]);
    expect(juiceWafProblems({ ...options, juiceWaf: true }).length, "needs Juice Shop").toBeGreaterThan(0);
    expect(juiceWafProblems({ ...juice, juiceDomain: "", juiceHost: "", juiceWaf: true }), "the domain can come later").toEqual([]);
    expect(juiceWafProblems({ ...juice, juiceWaf: true, juiceWafHost: "juice" }).length, "not Juice Shop's own host name").toBeGreaterThan(0);
    expect(juiceWafProblems({ ...juice, juiceWaf: true, juiceWafHost: "a.b" }).length).toBeGreaterThan(0);
    expect(juiceWafProblems({ ...juice, juiceWaf: true, juiceWafTier: "classic" }).length).toBeGreaterThan(0);
    expect(juiceWafHostName({ ...juice, juiceWaf: true })).toBe("juice-waf.contoso.com");
    expect(juiceWafHostName({ ...juice, juiceWaf: true, juiceWafHost: "Shop-WAF" })).toBe("shop-waf.contoso.com");
  });
});
