import { describe, expect, it } from "vitest";
import { blockers, extras, headline, mergeItem, progress, settledLine, sidebarStatus, warnings } from "./computer-view";
import type { ComputerItem } from "./types";

const row = (id: string, state: ComputerItem["state"], needed = true, detail = ""): ComputerItem => ({ id, label: id, state, detail, attempt: 1, of: 3, needed });

describe("computer check view", () => {
  it("updates a row in place and adds rows it did not know", () => {
    const items = [row("powershell", "checking"), row("net:graph", "checking")];
    const next = mergeItem(items, row("powershell", "ready", true, "Version 7.4.6"));
    expect(next.map(item => item.state)).toEqual(["ready", "checking"]);
    expect(mergeItem(next, row("webview2", "ready")).map(item => item.id)).toEqual(["powershell", "net:graph", "webview2"]);
  });

  it("offers to add optional PowerShell without calling the computer not ready", () => {
    const items = [row("powershell", "missing", false), row("module:ExchangeOnlineManagement", "skipped", false), row("net:graph", "ready"), row("location", "failed", false), row("net:gallery", "failed", false)];
    expect(blockers(items)).toEqual([]);
    expect(extras(items).map(item => item.id)).toEqual(["powershell"]);
    expect(sidebarStatus(items, false).text).toBe("Ready");
  });

  it("counts settled rows and ignores skipped ones", () => {
    const items = [row("a", "ready"), row("b", "installing"), row("c", "skipped"), row("d", "failed")];
    expect(progress(items)).toEqual({ settled: 2, total: 3, percent: 67 });
  });

  it("only needed rows block, optional failures are warnings", () => {
    const items = [row("powershell", "ready"), row("net:github", "failed", false, "Could not connect.")];
    expect(blockers(items)).toEqual([]);
    expect(warnings(items).map(item => item.id)).toEqual(["net:github"]);
    expect(headline(items, null)).toBe("This computer is ready. One thing works less well; see below.");
    expect(sidebarStatus(items, false)).toEqual({ tone: "ok", text: "Ready" });
  });

  it("says what is missing and what failed, and what is running now", () => {
    const missing = [row("PowerShell 7", "missing"), row("ExchangeOnlineManagement", "missing")];
    expect(headline(missing, null)).toBe("2 things to add. Fix everything adds them.");
    expect(sidebarStatus(missing, false)).toEqual({ tone: "turn", text: "2 to add" });
    const failed = [row("ExchangeOnlineManagement", "failed")];
    expect(headline(failed, null)).toBe("Not ready: ExchangeOnlineManagement needs attention.");
    expect(sidebarStatus(failed, false).tone).toBe("bad");
    expect(headline([row("PowerShell 7", "installing")], "repair")).toBe("Fixing: PowerShell 7…");
    expect(sidebarStatus([], true)).toEqual({ tone: "work", text: "Checking…" });
  });

  it("writes a log line when a row settles", () => {
    expect(settledLine(row("PowerShell 7", "ready", true, "Version 7.4.6"))).toEqual({ level: "done", text: "PowerShell 7: Version 7.4.6" });
    expect(settledLine(row("GitHub", "failed", false, "Blocked."))?.level).toBe("turn");
    expect(settledLine(row("Graph", "failed", true, "Blocked."))?.level).toBe("error");
    expect(settledLine(row("x", "checking"))).toBeNull();
  });
});
