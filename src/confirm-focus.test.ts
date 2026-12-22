import { describe, expect, it } from "vitest";
import { focusMove } from "./confirm-focus";

describe("keyboard focus of a confirmation shown in the page", () => {
  it("goes to the question when it opens and back when it closes", () => {
    expect(focusMove(false, true)).toBe("question");
    expect(focusMove(true, true)).toBeNull();
    expect(focusMove(true, false)).toBe("back");
    expect(focusMove(false, false)).toBeNull();
  });

  // Forget on a second lab while the first lab's question is open: the
  // question moves to that card, and the pressed button is gone.
  it("follows the question when it moves to another item while it is open", () => {
    expect(focusMove(null, "aaa111")).toBe("question");
    expect(focusMove("aaa111", "bbb222")).toBe("question");
    expect(focusMove("bbb222", "bbb222")).toBeNull();
    expect(focusMove("bbb222", null)).toBe("back");
  });
});
