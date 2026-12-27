import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GATHER_MS, yourTurn } from "./your-turn";

describe("the steps a run leaves to you", () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it("are told together, and each once in a run", () => {
    const tell = vi.fn();
    const turn = yourTurn(tell);
    turn.step("agent-approval", true);
    turn.step("mcp-agent365", true);
    expect(tell).not.toHaveBeenCalled();
    vi.advanceTimersByTime(GATHER_MS);
    expect(tell.mock.calls).toEqual([[["agent-approval", "mcp-agent365"]]]);
    // The run looks at the step again and it still waits.
    turn.step("agent-approval", false);
    turn.step("agent-approval", true);
    turn.step("local-agents", true);
    vi.advanceTimersByTime(GATHER_MS);
    expect(tell.mock.calls[1]).toEqual([["local-agents"]]);
    // The next run says it again.
    turn.reset();
    turn.step("agent-approval", true);
    vi.advanceTimersByTime(GATHER_MS);
    expect(tell.mock.calls[2]).toEqual([["agent-approval"]]);
  });

  it("are not told when they are done by then, or the run has ended", () => {
    const tell = vi.fn();
    const turn = yourTurn(tell);
    turn.step("juice-dns", true);
    turn.step("juice-dns", false);
    vi.advanceTimersByTime(GATHER_MS);
    turn.step("juice-dns", true);
    turn.reset();
    vi.advanceTimersByTime(GATHER_MS);
    expect(tell).not.toHaveBeenCalled();
  });
});
