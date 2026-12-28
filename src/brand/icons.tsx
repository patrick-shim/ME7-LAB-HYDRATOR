import type { JourneyId } from "../copy/taglines";

/**
 * Microsoft's official product icons (src/assets/brand, see LICENSE.md there).
 * They only label the Microsoft service a step or link configures; they never
 * stand for this app. Services with no official icon get a neutral glyph instead.
 */
const files = import.meta.glob("../assets/brand/*.svg", { eager: true, query: "?url", import: "default" }) as Record<string, string>;

export type BrandName =
  | "azure-information-protection" | "azure-virtual-desktop" | "conditional-access" | "cost-budgets" | "cost-management"
  | "device-security-windows" | "entra-global-secure-access" | "entra-id-governance" | "entra-id" | "entra-identity-licenses"
  | "entra-internet-access" | "entra-private-access" | "entra-privileged-identity-management" | "entra-product-family"
  | "entra-roles-and-administrators" | "entra-workload-id" | "foundry-agent-service" | "foundry-models" | "foundry-project"
  | "foundry" | "intune-device-configuration" | "intune-device-enrollment" | "intune-devices" | "intune"
  | "log-analytics-workspaces" | "microsoft-sentinel" | "multifactor-authentication" | "powershell" | "resource-groups"
  | "security" | "subscriptions" | "virtual-machine";

export function brandUrl(name: BrandName): string | undefined {
  return files[`../assets/brand/${name}.svg`];
}

/** The service a step configures; null where the service has no official icon. Steps missing here use their area's icon. */
export const STEP_BRAND: Record<string, BrandName | null> = {
  preflight: "entra-privileged-identity-management",
  "operator-roles": "entra-roles-and-administrators",
  "lab-group": "entra-id",
  personas: "entra-id",
  licenses: "entra-identity-licenses",
  "tap-policy": "multifactor-authentication",
  "directory-roles": "entra-privileged-identity-management",
  "mdm-scope": "intune-device-enrollment",
  "resource-group": "resource-groups",
  budget: "cost-budgets",
  "azure-roles": "subscriptions",
  "session-host": "azure-virtual-desktop",
  "intune-enrollment": "intune-devices",
  "defender-intune": "intune",
  "mde-onboarding": "device-security-windows",
  "log-analytics": "log-analytics-workspaces",
  "entra-diagnostics": "entra-id",
  sentinel: "microsoft-sentinel",
  "defender-portal": "security",
  "defender-urbac": "security",
  "gsa-tenant": "entra-global-secure-access",
  "gsa-profiles": "entra-internet-access",
  "gsa-client": "entra-global-secure-access",
  "defender-ai-protection": "security",
  "foundry-account": "foundry",
  "foundry-project": "foundry-project",
  "foundry-model": "foundry-models",
  "foundry-access": "foundry",
  "foundry-agent": "entra-workload-id",
  "perception-agents": "entra-workload-id",
  "mcp-server": null,
  "mcp-gateway": null,
  "mcp-agent-tool": "foundry-agent-service",
  "agent-publish": "foundry-agent-service",
  "agent-approval": null,
  agent365: null,
  "mcp-agent365": null,
  "purview-dspm": "azure-information-protection",
  "vm-agents": "intune",
  "juice-shop": null,
  "juice-dns": null,
  "juice-domain": null,
  "juice-waf": null,
  "juice-waf-dns": null,
  "juice-waf-domain": null,
  "targets-dns": null,
  "targets-network": null,
  dvwa: null,
  webgoat: null,
  "easm-exposure": "security",
  "local-agents": "device-security-windows",
};

/** The service each journey area is about; Perception has no official icon. */
export const AREA_BRAND: Record<JourneyId, BrandName | null> = {
  identity: "entra-id",
  devices: "intune",
  network: "entra-global-secure-access",
  data: "azure-information-protection",
  signals: "log-analytics-workspaces",
  defender: "security",
  ai: "foundry-agent-service",
  perception: null,
  isoc: "microsoft-sentinel",
};

/** An official icon as an image; decorative unless given a label. */
export function BrandIcon({ name, size = 20, label }: { name: BrandName; size?: number; label?: string }) {
  const src = brandUrl(name);
  if (!src) return null;
  return <img className="brand-icon" src={src} width={size} height={size} alt={label ?? ""} aria-hidden={label ? undefined : true} draggable={false} />;
}
