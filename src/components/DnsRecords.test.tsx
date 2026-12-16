import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { DnsRecords, RECORD_STATUS } from "./DnsRecords";
import { juiceHostName, juiceProblems, optionProblems } from "../lab-view";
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
    const html = renderToStaticMarkup(<DnsRecords host="juice.contoso.com" domain="contoso.com" token="" locked={false} onSaveToken={async () => {}} onError={() => {}} records={[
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
  });
});
