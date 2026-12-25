import { describe, expect, it } from "vitest";
import { named } from "./naming";

describe("names of a lab's things", () => {
  it("are today's for a lab of today and the earlier ones for a lab built before 1.0.62", () => {
    const names = "rg-me7lab-X, ME7 Lab helpdesk X, ME7 lab X, LAB-ME7-X";
    expect(named("261226-0930", names)).toBe(names);
    for (const earlier of ["20261225-1611", "ccb502"]) {
      expect(named(earlier, names), earlier).toBe("rg-e7lab-X, E7 Lab helpdesk X, E7 lab X, LAB-E7-X");
    }
  });
});
