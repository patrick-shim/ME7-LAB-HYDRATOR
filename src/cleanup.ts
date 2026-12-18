import type { DehydrateReport } from "./types";

/** Before the label of an item Dehydrate could not check (grants made on another computer). */
export const UNCHECKED = "Could not check: ";

/** How one item Dehydrate left is shown, and whether it makes the result "not clean". */
/** Before the reason of an item Azure is still deleting. */
export const STILL_DELETING = "Still being deleted:";

export function residualKind(residual: { label: string; reason: string; portalUrl?: string | null }): "bad" | "unknown" | "kept" | "note" | "portal" | "pending" | "failed" {
  const { label, reason } = residual;
  if (reason.startsWith("Still costs money")) return "bad";
  if (reason.startsWith(STILL_DELETING)) return "pending";
  if (label.startsWith("Billing check: could not check") || label.startsWith(UNCHECKED)) return "unknown";
  // Perception may still bill where you cannot read: not known to be fine.
  if (reason.startsWith("Could not find where Perception pay-as-you-go bills")) return "unknown";
  if (reason.startsWith("Kept:")) return "kept";
  if (reason.startsWith("Left as is")) return "note";
  // A reminder for a change only a Microsoft portal can undo.
  if (residual.portalUrl && !reason.startsWith("Costs nothing, but kept on the list")) return "portal";
  return "failed";
}

/** The one-line result of a cleanup: clean, clean apart from what was kept or only a portal can undo, or not clean. */
export function cleanupVerdict(report: DehydrateReport, kind: "dehydrate" | "remove-billable" | null): { tone: "ok" | "bad" | "unknown"; headline: string; detail: string } {
  const kinds = report.residuals.map(residualKind);
  const count = (k: ReturnType<typeof residualKind>) => kinds.filter(x => x === k).length;
  const [kept, failed, unknown, portal] = [count("kept"), count("failed"), count("unknown"), count("portal")];
  const detail = `${report.removed.length} item(s) removed.${kept ? ` ${kept} kept: you chose to leave them, or another lab still uses them.` : ""}`;
  // What could not be checked: the bill, the grants made on another computer, or both.
  const what = [
    report.residuals.some(r => r.label.startsWith("Billing check: could not check") || r.reason.startsWith("Could not find where Perception pay-as-you-go bills")) ? "whether anything still costs money" : "",
    report.residuals.some(r => r.label.startsWith(`${UNCHECKED}grants`)) ? "every grant this lab made on another computer" : "",
    report.residuals.some(r => r.label.startsWith(UNCHECKED) && !r.label.startsWith(`${UNCHECKED}grants`)) ? "a place that may hold the lab's objects" : "",
  ].filter(Boolean).join(" and ");
  if (count("bad")) return { tone: "bad", headline: "Not clean, and still billing: something the lab made still costs money.", detail };
  if (failed) {
    const unchecked = what ? ` ${what[0].toUpperCase()}${what.slice(1)} could not be checked either.` : "";
    return { tone: "unknown", headline: `Not clean: ${failed} item(s) could not be removed yet.${unchecked} Each line says why; fix it and run this again.`, detail };
  }
  if (count("pending")) {
    return { tone: "unknown", headline: `Almost clean: Azure is still deleting ${count("pending")} item(s). Run this again in 15 minutes to confirm they are gone.`, detail };
  }
  if (unknown) {
    return { tone: "unknown", headline: `Not confirmed clean: ${what} could not be checked. Check the items below and run this again.`, detail };
  }
  if (kind === "remove-billable") {
    // Kept by choice (the persona licenses): they still cost money, and the headline says so.
    if (kept) return { tone: "ok", headline: "Billable resources removed, apart from what you chose to keep (listed below, with what it costs). The tenant setup stays for the next Hydrate.", detail };
    return { tone: "ok", headline: "Nothing billable left. The tenant setup stays for the next Hydrate.", detail };
  }
  const apart = [portal ? `${portal} change(s) only you can undo in a Microsoft portal` : "", kept ? `${kept} change(s) kept on purpose` : ""].filter(Boolean);
  if (apart.length) return { tone: "ok", headline: `Clean, apart from ${apart.join(" and ")} (listed below). Nothing billable is left.`, detail };
  return { tone: "ok", headline: "Clean: everything the lab made is removed, and nothing billable is left.", detail };
}
