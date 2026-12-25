/** The Microsoft pages the practice pages open. */

import type { LabProfile } from "./types";

/** Defender portal > Investigation & response > Alerts. */
export const ALERTS_URL = "https://security.microsoft.com/alerts";
/** The Defender portal: its Perception > Playbooks and Sessions pages have no address of their own. */
export const DEFENDER_URL = "https://security.microsoft.com/";
export const ENTRA_URL = "https://entra.microsoft.com/";
export const INTUNE_URL = "https://intune.microsoft.com/";
export const FOUNDRY_URL = "https://ai.azure.com/";

/** A resource group of the lab in the Azure portal. */
export function groupUrl(lab: LabProfile, group: string): string {
  return lab.subscriptionId ? `https://portal.azure.com/#@${lab.tenantId || lab.tenant}/resource/subscriptions/${lab.subscriptionId}/resourceGroups/${group}/overview` : "https://portal.azure.com/";
}
