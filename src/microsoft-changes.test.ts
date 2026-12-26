import { describe, expect, it } from "vitest";
// @ts-expect-error a plain script, without types
import { azureChanges, graphChanges, graphModel } from "../scripts/check-microsoft.mjs";
// @ts-expect-error a plain script, without types
import { problems } from "../scripts/check-notices.mjs";

const metadata = (properties: string, more = "") => graphModel(`
    <Schema Namespace="microsoft.graph" Alias="graph">
      <EntityType Name="base">
        <Property Name="id" Type="Edm.String" />
      </EntityType>
      <EntityType Name="thing" BaseType="graph.base">
        ${properties}
      </EntityType>
      <EntityType Name="root">
        <NavigationProperty Name="things" Type="Collection(graph.thing)" />
      </EntityType>
      ${more}
    </Schema>`);
const preview = { graph: "/area/things", types: { "microsoft.graph.thing": ["id", "name"] } };
const name = `<Property Name="name" Type="Edm.String" />`;

describe("what the weekly check says of Microsoft Graph", () => {
  it("is quiet while everything is as the app uses it", () => {
    expect(graphChanges(preview, metadata(name), graphModel(""))).toEqual({ gone: [], news: [] });
  });
  it("names a renamed property and a type that is gone", () => {
    expect(graphChanges(preview, metadata(`<Property Name="title" Type="Edm.String" />`), graphModel("")).gone).toEqual(["microsoft.graph.thing no longer has name"]);
    expect(graphChanges(preview, graphModel(""), graphModel("")).gone).toEqual(["microsoft.graph.thing is gone from Microsoft Graph beta"]);
  });
  it("names the day Microsoft removes something the app uses", () => {
    const more = `<Annotations Target="microsoft.graph.thing/name">
        <PropertyValue Date="2027-06-30" Property="RemovalDate" />
      </Annotations>`;
    expect(graphChanges(preview, metadata(name, more), graphModel("")).gone).toEqual(["Microsoft removes microsoft.graph.thing/name on 2027-06-30"]);
  });
  it("says when all of it is in v1.0", () => {
    expect(graphChanges(preview, metadata(name), metadata(name)).news).toHaveLength(1);
  });
});

describe("what the weekly check says of Azure", () => {
  const azure = { azure: { type: "Microsoft.X/things", version: "2025-01-01-preview", specs: "x/Microsoft.X" } };
  const at = (folder: string) => `specification/x/Microsoft.X/${folder}/things.json`;
  it("names a preview version that is gone and a stable one that is out", () => {
    expect(azureChanges(azure, [at("preview/2025-01-01-preview")])).toEqual({ gone: [], news: [] });
    expect(azureChanges(azure, [at("preview/2026-01-01-preview")]).gone).toHaveLength(1);
    expect(azureChanges(azure, [at("preview/2025-01-01-preview"), at("stable/2025-06-01")]).news[0]).toContain("2025-06-01");
  });
});

describe("a notice before it is signed", () => {
  const today = new Date("2027-01-10T12:00:00Z");
  const notice = { id: "n1", until: "2027-02-01", steps: ["gsa-tenant"], pause: true, text: { en: "e", ko: "k", ja: "j" } };
  const file = (more: object = {}, serial = 2) => ({ kind: "me7-lab-hydrator-notices", serial, notices: [{ ...notice, ...more }] });
  it("must be newer than the published one, end soon and speak three languages", () => {
    expect(problems(file(), { serial: 1 }, today)).toEqual([]);
    expect(problems(file({}, 1), { serial: 1 }, today)).toHaveLength(1);
    expect(problems(file({ until: "2027-01-09" }), null, today)).toHaveLength(1);
    expect(problems(file({ until: "2027-12-01" }), null, today)).toHaveLength(1);
    expect(problems(file({ steps: [] }), null, today)).toHaveLength(1);
    expect(problems(file({ text: { en: "e", ko: "" } }), null, today)).toHaveLength(2);
  });
});
