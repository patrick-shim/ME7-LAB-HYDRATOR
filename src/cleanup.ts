import { and, t } from "./i18n";
import type { CleanupKind, DehydrateReport, Operation } from "./types";

/** The operations whose report the Dehydrate page shows. */
export function isCleanup(kind: Operation["kind"]): kind is CleanupKind {
  return kind === "dehydrate" || kind === "remove-billable" || kind === "identity-remove";
}

/** Before the label of an item Dehydrate could not check (grants made on another computer). */
export const UNCHECKED = "Could not check: ";

/** How one item Dehydrate left is shown, and whether it makes the result "not clean". */
/** Before the reason of an item Azure is still deleting. */
export const STILL_DELETING = "Still being deleted:";

/** The same kinds as the engine's ResidualKind: both are checked against src-tauri/src/testdata/residual-kinds.json. */
export type ResidualKind = "bad" | "unknown" | "kept" | "kept-billing" | "note" | "left-on" | "portal" | "pending" | "failed";

/** Before the reason of a setting you turned on yourself for the lab, which only you can turn off and which costs money while it is on. */
export const LEFT_ON = "Left on:";

export function residualKind(residual: { label: string; reason: string; portalUrl?: string | null }): ResidualKind {
  const { label, reason } = residual;
  if (reason.startsWith("Still costs money")) return "bad";
  if (reason.startsWith(STILL_DELETING)) return "pending";
  if (label.startsWith("Billing check: could not check") || label.startsWith(UNCHECKED)) return "unknown";
  // Perception may still bill where you cannot read: not known to be fine.
  if (reason.startsWith("Could not find where Perception pay-as-you-go bills")) return "unknown";
  // Turned on by you for the lab (Defender for Servers for the subscription): not a failure, but it costs money while it is on.
  if (reason.startsWith(LEFT_ON)) return "left-on";
  // Kept on purpose, and still billing (persona licenses, a Defender plan left as is).
  if (reason.startsWith("Kept:")) return reason.includes("still cost money") || reason.includes("still costs money") ? "kept-billing" : "kept";
  if (reason.startsWith("Left as is")) return "note";
  // A reminder for a change only a Microsoft portal can undo.
  if (residual.portalUrl && !reason.startsWith("Costs nothing, but kept on the list")) return "portal";
  return "failed";
}

/**
 * Said over the leftovers Azure is still deleting after Remove leftovers.
 * "Nothing failed" only when nothing did: under a list of removals that
 * failed, it is said of these items alone.
 */
export function stillDeletingNote(deleting: number, failed: number): string {
  return failed > 0
    ? t("Azure is still deleting {count} item(s). These did not fail: choose Look again in 15 minutes to confirm they are gone.", { count: deleting })
    : t("Azure is still deleting {count} item(s). Nothing failed: choose Look again in 15 minutes to confirm they are gone.", { count: deleting });
}

/**
 * A leftover as the window shows it: its kind, a text of the engine's shown
 * in the window's language, and its name as it is. A name that opens with
 * its kind (Front Door's own label) says both: it has no kind beside it and
 * is itself a text of the engine's.
 */
export function leftoverParts(item: { kind: string; name: string }): { kind: string | null; name: string } {
  return item.name.startsWith(item.kind) ? { kind: null, name: item.name } : { kind: item.kind, name: item.name };
}

/**
 * The leftover a removal's result names. The engine names what it could not
 * remove, and what Azure is still deleting, by one joined label (the name
 * alone when it opens with its kind, otherwise the kind, a space and the
 * name); the answer carries the list those labels were made from. Null when
 * no item of the list has that label: the label is then shown as it is.
 */
export function leftoverByLabel(label: string, leftovers: { kind: string; name: string }[]): { kind: string | null; name: string } | null {
  const found = leftovers.find(item => (item.name.startsWith(item.kind) ? item.name : `${item.kind} ${item.name}`) === label);
  return found ? leftoverParts(found) : null;
}

/** A line the app kept because another lab still uses the thing: nobody chose it. Dehydrate's wording and Save cost's two (a billable item, the persona licenses). */
export function keptForAnotherLab(reason: string): boolean {
  return /^Kept: (still used by lab |lab \S+ still uses it|another lab in this tenant still uses )/.test(reason);
}

/** The one-line result of a cleanup: clean, clean apart from what was kept or only a portal can undo, or not clean. */
export function cleanupVerdict(report: DehydrateReport, kind: CleanupKind | null): { tone: "ok" | "bad" | "unknown"; headline: string; detail: string } {
  const kinds = report.residuals.map(residualKind);
  const count = (k: ResidualKind) => kinds.filter(x => x === k).length;
  const [keptBilling, failed, unknown, portal, leftOn] = [count("kept-billing"), count("failed"), count("unknown"), count("portal"), count("left-on")];
  // Said after a result that is otherwise fine: never "nothing billable is left" above such a line.
  const on = leftOn ? " " + t("A setting you turned on yourself for the lab is still on and costs money while it is (listed below): turn it off in its portal if nothing else needs it.") : "";
  const fine = leftOn ? "unknown" as const : "ok" as const;
  const kept = count("kept") + keptBilling;
  const detail = t("{count} item(s) removed.", { count: report.removed.length }) + (kept ? " " + t("{kept} kept: you chose to leave them, or another lab still uses them.", { kept }) : "");
  // What could not be checked: the bill, the grants made on another computer, or both.
  const what = and([
    report.residuals.some(r => r.label.startsWith("Billing check: could not check") || r.reason.startsWith("Could not find where Perception pay-as-you-go bills")) ? t("whether anything still costs money") : "",
    report.residuals.some(r => r.label.startsWith(`${UNCHECKED}grants`)) ? t("every grant this lab made on another computer") : "",
    report.residuals.some(r => r.label.startsWith(UNCHECKED) && !r.label.startsWith(`${UNCHECKED}grants`)) ? t("a place that may hold the lab's objects") : "",
  ].filter(Boolean));
  if (count("bad")) return { tone: "bad", headline: t("Not clean, and still billing: something the lab made still costs money."), detail };
  if (failed) {
    const unchecked = what ? " " + t("{what} could not be checked either.", { what: `${what[0].toUpperCase()}${what.slice(1)}` }) : "";
    return { tone: "unknown", headline: t("Not clean: {failed} item(s) could not be removed yet.", { failed }) + unchecked + " " + t("Each line says why; fix it and run this again."), detail };
  }
  if (count("pending")) {
    return { tone: "unknown", headline: t("Almost clean: Azure is still deleting {count} item(s). Run this again in 15 minutes to confirm they are gone.", { count: count("pending") }), detail };
  }
  if (unknown) {
    return { tone: "unknown", headline: t("Not confirmed clean: {what} could not be checked. Check the items below and run this again.", { what }), detail };
  }
  if (kind === "identity-remove") {
    // Only Active Directory was removed: nothing is said about the rest of the lab.
    if (portal) return { tone: fine, headline: t("Active Directory removed, apart from what only you can delete in the Defender portal (listed below). The rest of the lab is as it was.") + on, detail };
    return { tone: fine, headline: t("Active Directory removed. The rest of the lab is as it was.") + on, detail };
  }
  if (kind === "remove-billable") {
    // Kept by choice (the persona licenses): they still cost money, and the headline says so.
    // What another lab still uses was not your choice, and its cost is that lab's.
    const others = report.residuals.filter(r => keptForAnotherLab(r.reason)).length;
    if (kept && others === kept) return { tone: fine, headline: t("Billable resources removed, apart from what another lab still uses (listed below). The tenant setup stays for the next Hydrate.") + on, detail };
    if (kept && others) return { tone: fine, headline: t("Billable resources removed, apart from what you chose to keep (listed below, with what it costs) and what another lab still uses. The tenant setup stays for the next Hydrate.") + on, detail };
    if (kept) return { tone: fine, headline: t("Billable resources removed, apart from what you chose to keep (listed below, with what it costs). The tenant setup stays for the next Hydrate.") + on, detail };
    if (leftOn) return { tone: fine, headline: t("Billable resources removed. The tenant setup stays for the next Hydrate.") + on, detail };
    return { tone: "ok", headline: t("Nothing billable left. The tenant setup stays for the next Hydrate."), detail };
  }
  const apart = [portal ? t("{portal} change(s) only you can undo in a Microsoft portal", { portal }) : "", kept ? t("{kept} change(s) kept on purpose", { kept }) : ""].filter(Boolean);
  // Kept on purpose, but still billing: never "nothing billable is left".
  if (keptBilling) return { tone: "unknown", headline: t("Clean, apart from {apart} (listed below), but what you chose to keep still costs money. You can undo it later from Dehydrate.", { apart: and(apart) }) + on, detail };
  if (apart.length) return { tone: fine, headline: (leftOn ? t("Clean, apart from {apart} (listed below).", { apart: and(apart) }) : t("Clean, apart from {apart} (listed below). Nothing billable is left.", { apart: and(apart) })) + on, detail };
  return { tone: fine, headline: (leftOn ? t("Clean: everything the lab made is removed.") : t("Clean: everything the lab made is removed, and nothing billable is left.")) + on, detail };
}
