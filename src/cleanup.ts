import type { DehydrateReport } from "./types";

/** How one item Dehydrate left is shown, and whether it makes the result "not clean". */
export function residualKind(residual: { label: string; reason: string; portalUrl?: string | null }): "bad" | "unknown" | "kept" | "note" | "portal" | "failed" {
  const { label, reason } = residual;
  if (reason.startsWith("Still costs money")) return "bad";
  if (label.startsWith("Billing check: could not check")) return "unknown";
  if (reason.startsWith("Kept:")) return "kept";
  if (reason.startsWith("Left as is")) return "note";
  // A reminder for a change only a Microsoft portal can undo.
  if (residual.portalUrl && !reason.startsWith("Costs nothing, but kept on the list")) return "portal";
  return "failed";
}

/** The one-line result of a cleanup: clean, clean apart from portal reminders, or not clean. */
export function cleanupVerdict(report: DehydrateReport, kind: "dehydrate" | "remove-billable" | null): { tone: "ok" | "bad" | "unknown"; headline: string; detail: string } {
  const kinds = report.residuals.map(residualKind);
  const count = (k: ReturnType<typeof residualKind>) => kinds.filter(x => x === k).length;
  const kept = count("kept");
  const detail = `${report.removed.length} item(s) removed.${kept ? ` ${kept} kept because you chose to leave them.` : ""}`;
  if (count("bad")) return { tone: "bad", headline: "Not clean, and still billing: something the lab made still costs money.", detail };
  if (count("unknown")) return { tone: "unknown", headline: "Could not confirm the bill is clear. Check the items below.", detail };
  if (count("failed")) return { tone: "unknown", headline: `Not clean: ${count("failed")} item(s) could not be removed yet. Each line says why; fix it and run this again.`, detail };
  if (kind === "remove-billable") return { tone: "ok", headline: "Nothing billable left. The tenant setup stays for the next Hydrate.", detail };
  if (count("portal")) return { tone: "ok", headline: `Clean, apart from ${count("portal")} change(s) only you can undo in a Microsoft portal (listed below).`, detail };
  return { tone: "ok", headline: "Clean: everything the lab made is removed, and nothing billable is left.", detail };
}
