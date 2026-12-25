import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { RebuildAdvice } from "./OverviewPage";
import type { LabProfile, LabStatus } from "./types";

const page = (labId: string, state: string) => renderToStaticMarkup(
  <RebuildAdvice lab={{ labId } as LabProfile} status={{ steps: [{ state }] } as LabStatus} onGo={() => {}} />);

describe("the advice to build a lab again", () => {
  it("shows for a built lab with the earlier names only, as advice", () => {
    for (const earlier of ["20261225-1611", "ccb502"]) {
      expect(page(earlier, "done"), earlier).toContain("It keeps working, so you do not have to do anything.");
    }
    expect(page("261226-0930", "done"), "a lab of today").toBe("");
    expect(page("20261225-1611", "pending"), "nothing built").toBe("");
  });
});
