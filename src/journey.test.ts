import { describe, expect, it } from "vitest";
import { CLOSING_LINE, DEHYDRATE_TAGLINE, JOURNEY, PRODUCT_TAGLINE } from "./copy/taglines";
import { JOURNEY_STEPS, areaOf, areaProgress, groupByJourney } from "./journey";
import type { PlannedStep } from "./types";
import { AREA_BRAND, STEP_BRAND, brandUrl } from "./brand/icons";

import readme from "../README.md?raw";

const engine = import.meta.glob("../src-tauri/src/engine/**/*.rs", { eager: true, query: "?raw", import: "default" }) as Record<string, string>;
// engine/tests/ holds sample steps for the engine tests, not real ones.
// An id is a literal ("juice-shop") or a constant of the same file (CLOUD_STEP).
const stepIds = Object.entries(engine).filter(([path]) => !path.includes("/engine/tests/")).map(([, source]) => source).flatMap(source => {
  const constants = Object.fromEntries([...source.matchAll(/const ([A-Z_]+): &str = "([^"]+)";/g)].map(match => [match[1], match[2]]));
  return [...source.matchAll(/StepInfo\s*\{[^}]*?id:\s*(?:"([^"]+)"|([A-Z_]+))/gs)].map(match => match[1] ?? constants[match[2]])
    // DVWA and WebGoat share one step, told apart by their target (engine/targets.rs).
    .concat([...source.matchAll(/: Target = Target \{\s*id: "([^"]+)"/g)].map(match => match[1]));
});

describe("journey", () => {
  it("finds the engine's steps", () => {
    expect(stepIds.length).toBeGreaterThanOrEqual(32);
  });

  it("puts every engine step in exactly one area", () => {
    for (const id of stepIds) {
      const areas = Object.entries(JOURNEY_STEPS).filter(([, ids]) => ids.includes(id)).map(([area]) => area);
      expect(areas, id).toHaveLength(1);
      expect(areaOf(id)).toBe(areas[0]);
    }
    const listed = Object.values(JOURNEY_STEPS).flat();
    expect(new Set(listed).size).toBe(listed.length);
    for (const id of listed) expect(stepIds, id).toContain(id);
  });

  it("keeps the steps of one subject together, whatever order the run builds them in", () => {
    const built = ["juice-waf", "identity-servers", "scenario-cloud", "a-newer-step", "scenario-signals", "juice-waf-domain", "identity-sensor", "vm-agents"];
    const plan = built.map(id => ({ info: { id } })) as unknown as PlannedStep[];
    expect(groupByJourney(plan).map(group => [group.area.id, group.steps.map(step => step.info.id)])).toEqual([
      ["ai", ["vm-agents", "a-newer-step"]],
      ["perception", ["juice-waf", "juice-waf-domain", "scenario-cloud", "scenario-signals", "identity-servers", "identity-sensor"]],
    ]);
  });

  it("keeps the window's taglines out of the README, which stays plain and instructive", () => {
    for (const line of [PRODUCT_TAGLINE, DEHYDRATE_TAGLINE, CLOSING_LINE]) expect(readme).not.toContain(line);
    for (const area of JOURNEY) expect(readme, area.name).not.toContain(area.phrase);
  });

  it("ends in iSOC, which lights only when signals, Defender and Perception are in place", () => {
    expect(JOURNEY[0].id).toBe("identity");
    expect(JOURNEY[JOURNEY.length - 1].id).toBe("isoc");
    const idle = areaProgress(null, {}, null);
    expect(idle.map(item => item.area.id)).toEqual(JOURNEY.map(area => area.id));
  });

  it("labels steps only with official icons that exist", () => {
    for (const brand of [...Object.values(STEP_BRAND), ...Object.values(AREA_BRAND)]) {
      if (brand) expect(brandUrl(brand), brand).toBeTruthy();
    }
  });
});
