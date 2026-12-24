import { describe, expect, it } from "vitest";
import { oneRead } from "./one-read";

/** Reads that end when told. */
function slow() {
  const ends: (() => void)[] = [];
  return { ends, read: () => new Promise<void>(end => { ends.push(end); }) };
}
const settle = () => new Promise(done => setTimeout(done, 0));

describe("one read at a time", () => {
  it("reads once more after a read that may be from before", async () => {
    const { ends, read } = slow();
    const one = oneRead(read);
    const first = one();
    void one(); void one();
    expect(ends.length).toBe(1);
    ends[0](); await settle();
    expect(ends.length).toBe(2);
    ends[1](); await first;
    expect(ends.length).toBe(2);
  });

  it("starts nothing for a timer while a read runs, or once the page is gone", async () => {
    const { ends, read } = slow();
    let gone = false;
    const one = oneRead(read, () => gone);
    const first = one(true);
    void one(true);
    ends[0](); await first;
    expect(ends.length).toBe(1);
    const second = one();
    void one(); gone = true;
    ends[1](); await second;
    expect(ends.length).toBe(2);
  });

  it("reads again after a read that failed", async () => {
    let tries = 0;
    const one = oneRead(async () => { tries += 1; if (tries === 1) throw new Error("no"); });
    await expect(one()).rejects.toThrow("no");
    await one();
    expect(tries).toBe(2);
  });
});
