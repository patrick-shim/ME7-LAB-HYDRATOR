import { describe, expect, it } from "vitest";
import { cleanupVerdict, isCleanup, keptForAnotherLab, leftoverByLabel, leftoverParts, residualKind, stillDeletingNote } from "./cleanup";

const report = (residuals: { label: string; reason: string; portalUrl?: string | null }[], removed = 3) => ({ removed: Array(removed).fill("x"), residuals: residuals.map(r => ({ portalUrl: null, ...r })) });

describe("the cleanup result", () => {
  it("is clean only when nothing is left", () => {
    expect(cleanupVerdict(report([]), "dehydrate")).toMatchObject({ tone: "ok", headline: expect.stringMatching(/^Clean: everything/) });
  });

  it("is almost clean while Azure is still deleting, and a look-alike is only a note", () => {
    const deleting = { label: "Resource group rg-e7lab-abc123", reason: "Still being deleted: Azure is still deleting rg-e7lab-abc123." };
    const lookAlike = { label: "Check in the portal: LAB-E7-abc123", reason: "Left as is: Entra group (has the lab's name but not its marker)." };
    expect(residualKind(deleting)).toBe("pending");
    expect(residualKind(lookAlike)).toBe("note");
    const v = cleanupVerdict(report([deleting, lookAlike]), "dehydrate");
    expect(v.tone).toBe("unknown");
    expect(v.headline).toMatch(/^Almost clean: Azure is still deleting 1 item/);
  });

  it("is not clean while your roles wait for the rest", () => {
    const held = { label: "Your admin roles and subscription Owner", reason: "Kept for now: removing the 1 item(s) above may still need them." };
    expect(residualKind(held)).toBe("failed");
  });

  it("is almost clean while your roles only wait for Azure to finish deleting", () => {
    const deleting = { label: "Resource group rg-e7lab-abc123", reason: "Still being deleted: Azure is still deleting it; this can take half an hour, and costs stop as it goes." };
    const held = { label: "Your admin roles and subscription Owner", reason: "Left as is for now: Azure is still deleting the 1 item(s) above, and a retry may need these roles." };
    expect(residualKind(held)).toBe("note");
    const v = cleanupVerdict(report([deleting, held]), "dehydrate");
    expect(v.headline).toMatch(/^Almost clean: Azure is still deleting 1 item/);
  });

  it("is clean apart from portal-only reminders", () => {
    const v = cleanupVerdict(report([{ label: "Agent 365 connected to Azure AI Gateway", reason: "Tenant-wide; usually left on.", portalUrl: "https://admin.cloud.microsoft/" }]), "dehydrate");
    expect(v.tone).toBe("ok");
    expect(v.headline).toMatch(/^Clean, apart from 1 change/);
  });

  it("is not clean when something could not be removed, including a refused device delete", () => {
    const device = { label: "Entra device vm", reason: "Costs nothing, but kept on the list: Microsoft refused to delete the device record.", portalUrl: "https://entra.microsoft.com/" };
    expect(residualKind(device)).toBe("failed");
    const v = cleanupVerdict(report([device, { label: "Group LAB", reason: "Forbidden (403)" }]), "dehydrate");
    expect(v.tone).toBe("unknown");
    expect(v.headline).toMatch(/^Not clean: 2 item/);
  });

  it("says still billing before anything else", () => {
    const v = cleanupVerdict(report([{ label: "VM", reason: "Still costs money. Dehydrate again." }, { label: "Group", reason: "Forbidden" }]), "dehydrate");
    expect(v.tone).toBe("bad");
  });

  it("counts what you chose to keep, and never calls it a failure", () => {
    const v = cleanupVerdict(report([{ label: "Global Secure Access", reason: "Kept: you chose to leave it." }, { label: "TAP", reason: "Left as is: someone changed this setting after the lab did (state)." }]), "dehydrate");
    expect(v.headline).toMatch(/^Clean, apart from 1 change\(s\) kept on purpose/);
    expect(v.headline).not.toContain("everything the lab made is removed");
    expect(v.detail).toContain("1 kept: you chose to leave them");
  });

  it("is not clean when something failed, even if a billing check could not be read", () => {
    const v = cleanupVerdict(report([{ label: "Group LAB", reason: "Forbidden (403)" }, { label: "Billing check: could not check (Azure)", reason: "Could not check" }]), "dehydrate");
    expect(v.headline).toMatch(/^Not clean: 1 item/);
    expect(v.headline).toContain("Whether anything still costs money could not be checked either.");
    // A failure with grants not checked says that, not that the bill was not checked.
    const grants = cleanupVerdict(report([{ label: "Group LAB", reason: "Forbidden (403)" }, { label: "Could not check: grants this lab may have made on another computer", reason: "Could not check" }]), "dehydrate");
    expect(grants.headline).toContain("Every grant this lab made on another computer could not be checked either.");
    expect(grants.headline).not.toContain("costs money");
  });

  it("never calls an unchecked bill clean", () => {
    const v = cleanupVerdict(report([{ label: "Billing check: could not check (Azure)", reason: "Could not check" }]), "dehydrate");
    expect(v.headline).toMatch(/^Not confirmed clean/);
  });

  it("never calls it clean when grants made on another computer could not be checked", () => {
    const unchecked = { label: "Could not check: grants this lab may have made on another computer", reason: "Could not check a directory role. Look in Entra…", portalUrl: "https://entra.microsoft.com/" };
    expect(residualKind(unchecked)).toBe("unknown");
    const v = cleanupVerdict(report([unchecked]), "dehydrate");
    expect(v.headline).toBe("Not confirmed clean: every grant this lab made on another computer could not be checked. Check the items below and run this again.");
    const both = cleanupVerdict(report([unchecked, { label: "Billing check: could not check (Azure)", reason: "Could not check" }]), "dehydrate");
    expect(both.headline).toMatch(/^Not confirmed clean: whether anything still costs money and every grant/);
  });

  it("never calls it clean when a place the lab's objects could be was not searched", () => {
    const unsearched = { label: "Could not check: Entra groups", reason: "Not searched (Microsoft answered 503), so objects of this lab made on another computer or by an interrupted run may still be there. Dehydrate lab again." };
    expect(residualKind(unsearched)).toBe("unknown");
    expect(cleanupVerdict(report([unsearched]), "dehydrate").headline).toBe(
      "Not confirmed clean: a place that may hold the lab's objects could not be checked. Check the items below and run this again.",
    );
  });

  it("does not call Perception billing it could not find fine, even with its portal link", () => {
    const perception = { label: "Perception pay-as-you-go", reason: "Could not find where Perception pay-as-you-go bills (it may be a subscription you cannot read), and Perception still answers, so it may still cost money.", portalUrl: "https://security.microsoft.com" };
    expect(residualKind(perception)).toBe("unknown");
    expect(cleanupVerdict(report([perception]), "dehydrate").headline).toMatch(/^Not confirmed clean: whether anything still costs money could not be checked/);
  });

  it("after removing billable resources only, does not claim the whole lab is gone", () => {
    const v = cleanupVerdict(report([]), "remove-billable");
    expect(v.headline).toMatch(/^Nothing billable left/);
  });

  it("after removing Active Directory, speaks only of Active Directory", () => {
    expect(cleanupVerdict(report([]), "identity-remove").headline).toBe("Active Directory removed. The rest of the lab is as it was.");
    const sensor = { label: "Defender for Identity sensor record of e7dc-abc123", reason: "Delete it in the Defender portal.", portalUrl: "https://security.microsoft.com/settings/identities?tabid=sensor" };
    expect(cleanupVerdict(report([sensor]), "identity-remove").headline).toMatch(/^Active Directory removed, apart from what only you can delete in the Defender portal/);
    const failed = { label: "Active Directory resource group rg-e7lab-abc123-identity", reason: "HTTP 500" };
    expect(cleanupVerdict(report([failed]), "identity-remove").tone).toBe("unknown");
    expect(isCleanup("identity-remove") && isCleanup("remove-billable") && !isCleanup("sweep")).toBe(true);
  });

  it("does not say you chose to keep what another lab still uses", async () => {
    const other = { label: "Defender for Cloud plan Servers", reason: "Kept: lab 20261221-2100 still uses it. Save cost or Dehydrate of lab 20261221-2100 turns it off." };
    const chosen = { label: "Entra user (holds a license) lab-user1@contoso.onmicrosoft.com", reason: "Kept: you chose to keep the persona licenses, and they still cost money." };
    expect(cleanupVerdict(report([other]), "remove-billable")).toMatchObject({ tone: "ok", headline: "Billable resources removed, apart from what another lab still uses (listed below). The tenant setup stays for the next Hydrate." });
    expect(cleanupVerdict(report([other, chosen]), "remove-billable").headline).toBe("Billable resources removed, apart from what you chose to keep (listed below, with what it costs) and what another lab still uses. The tenant setup stays for the next Hydrate.");
    expect(cleanupVerdict(report([chosen]), "remove-billable").headline).toMatch(/^Billable resources removed, apart from what you chose to keep \(listed below, with what it costs\)\. /);
    // The persona licenses another lab shares: you asked for them back, and the app kept them.
    const licenses = { label: "Persona licenses", reason: "Kept: another lab in this tenant still uses these personas." };
    expect(residualKind(licenses)).toBe("kept");
    expect(cleanupVerdict(report([licenses]), "remove-billable")).toMatchObject({ tone: "ok", headline: "Billable resources removed, apart from what another lab still uses (listed below). The tenant setup stays for the next Hydrate." });
    expect(cleanupVerdict(report([other, licenses]), "remove-billable").headline).toBe("Billable resources removed, apart from what another lab still uses (listed below). The tenant setup stays for the next Hydrate.");
    // Every wording the engine writes for such a line is known. They are found here by what
    // they say, not by the pattern itself: a new one fails this list until the pattern knows it.
    const texts: string[] = (await import("./i18n/en.json")).default.engine;
    const kept = texts.filter(text => text.startsWith("Kept:"));
    const forOther = kept.filter(text => /\b(another lab|lab \{\d\})/.test(text)).sort();
    expect(forOther).toEqual([
      "Kept: another lab in this tenant still uses these personas.",
      "Kept: lab {0} still uses it. Save cost or Dehydrate of lab {1} turns it off.",
      "Kept: still used by lab {0}. It is removed when you dehydrate {1}.",
    ]);
    // Each of them is taken for one, and no other kept line is.
    expect(kept.filter(text => keptForAnotherLab(text.replace(/\{\d\}/g, "abc123"))).sort()).toEqual(forOther);
  });

  it("does not call kept persona licenses nothing billable", () => {
    const kept = { label: "Entra user (holds a license) lab-user1@contoso.onmicrosoft.com", reason: "Kept: you chose to keep the persona licenses, and they still cost money." };
    const v = cleanupVerdict(report([kept]), "remove-billable");
    expect(v.tone).toBe("ok");
    expect(v.headline).toMatch(/^Billable resources removed, apart from what you chose to keep/);
  });
});

describe("the kind of each leftover", () => {
  it("is the one the engine gives (the shared table)", async () => {
    const rows: { label: string; reason: string; portalUrl: string | null; kind: string }[] = (await import("../src-tauri/src/testdata/residual-kinds.json")).default;
    for (const row of rows) expect(`${row.label}: ${residualKind(row)}`).toBe(`${row.label}: ${row.kind}`);
  });

  it("never says nothing billable is left above a setting you turned on that still costs money", () => {
    const plan = {
      label: "Defender for Servers turned on for the subscription",
      reason: "Left on: you turned Defender for Servers on for the whole subscription when the lab's Active Directory servers needed it, and it bills every server in the subscription while it is on. If nothing else needs it, turn it off: Azure portal > Microsoft Defender for Cloud > Environment settings > the lab's subscription > Servers: Off.",
      portalUrl: "https://portal.azure.com/#view/Microsoft_Azure_Security/SecurityMenuBlade/~/EnvironmentSettings",
    };
    const on = "A setting you turned on yourself for the lab is still on and costs money while it is (listed below): turn it off in its portal if nothing else needs it.";
    expect(residualKind(plan)).toBe("left-on");
    const dehydrate = cleanupVerdict(report([plan]), "dehydrate");
    expect(dehydrate).toMatchObject({ tone: "unknown", headline: `Clean: everything the lab made is removed. ${on}` });
    const portal = { label: "Defender portal workspace", reason: "Disconnect it in the Defender portal.", portalUrl: "https://security.microsoft.com/" };
    expect(cleanupVerdict(report([portal, plan]), "dehydrate").headline).toBe(`Clean, apart from 1 change(s) only you can undo in a Microsoft portal (listed below). ${on}`);
    const saved = cleanupVerdict(report([plan]), "remove-billable");
    expect(saved).toMatchObject({ tone: "unknown", headline: `Billable resources removed. The tenant setup stays for the next Hydrate. ${on}` });
    // Active Directory is removed whole: the plan is an Azure setting, not something left in the Defender portal.
    const removed = cleanupVerdict(report([plan]), "identity-remove");
    expect(removed).toMatchObject({ tone: "unknown", headline: `Active Directory removed. The rest of the lab is as it was. ${on}` });
    for (const v of [dehydrate, saved, removed]) expect(v.headline).not.toMatch(/[Nn]othing billable|Defender portal/);
    // It never hides a worse result.
    const failed = { label: "Resource group rg-e7lab-abc123", reason: "HTTP 500" };
    expect(cleanupVerdict(report([failed, plan]), "dehydrate").headline).toMatch(/^Not clean: 1 item/);
  });

  it("never says nothing billable is left while something kept still bills", () => {
    const kept = { label: "Defender CSPM", reason: "Kept: you chose to leave it, and it still costs money. It bills every server." };
    const v = cleanupVerdict(report([kept]), "dehydrate");
    expect(v.tone).toBe("unknown");
    expect(v.headline).toMatch(/still costs money/);
    expect(v.headline).not.toMatch(/Nothing billable/);
  });
});

describe("what Remove leftovers says of the items Azure is still deleting", () => {
  it("says nothing failed only when nothing did", () => {
    expect(stillDeletingNote(2, 0)).toBe("Azure is still deleting 2 item(s). Nothing failed: choose Look again in 15 minutes to confirm they are gone.");
  });

  // The note stands right under the red list of removals that failed.
  it("says it of these items alone under a list of removals that failed", () => {
    const note = stillDeletingNote(1, 3);
    expect(note).toBe("Azure is still deleting 1 item(s). These did not fail: choose Look again in 15 minutes to confirm they are gone.");
    expect(note).not.toContain("Nothing failed");
  });
});

describe("the leftovers a removal's result names", () => {
  // The engine joins kind and name into one label (Leftover::label); the same table checks both sides.
  it("are found again by the engine's label, kind and name apart (the shared table)", async () => {
    const rows: { kind: string; name: string; label: string }[] = (await import("../src-tauri/src/testdata/leftover-labels.json")).default;
    for (const row of rows) {
      const found = leftoverByLabel(row.label, rows);
      expect(found, row.label).not.toBeNull();
      expect(found!.name).toBe(row.name);
      expect(found).toEqual(leftoverParts(row));
    }
  });

  it("show the kind beside the name, and no kind where the name says it", () => {
    expect(leftoverParts({ kind: "Azure resource group", name: "rg-e7lab-abc123" })).toEqual({ kind: "Azure resource group", name: "rg-e7lab-abc123" });
    // Front Door's own label opens with its kind: it is not given it twice.
    const frontDoor = { kind: "Azure Front Door", name: "Azure Front Door e7lab-juice-fd and WAF policy e7labjuicewaf (resource group rg-e7lab-juice-waf)" };
    expect(leftoverParts(frontDoor)).toEqual({ kind: null, name: frontDoor.name });
    expect(leftoverByLabel(frontDoor.name, [frontDoor])).toEqual({ kind: null, name: frontDoor.name });
  });

  it("leave a label no listed item has as it is", () => {
    expect(leftoverByLabel("Azure resource group rg-other", [{ kind: "Azure resource group", name: "rg-e7lab-abc123" }])).toBeNull();
    expect(leftoverByLabel("Azure resource group rg-e7lab-abc123", [])).toBeNull();
  });
});
