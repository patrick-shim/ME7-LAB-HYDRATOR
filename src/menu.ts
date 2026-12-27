/** The left menu: Overview, building the lab, trying it out, the settings, and the help. */

import { mark } from "./i18n";
import type { Page } from "./lab-view";
import type { IconName } from "./ui";

/** The practice pages. */
export type Practice = "desktop" | "agent" | "signals" | "hunting" | "webapp" | "identity" | "playbooks";

export interface MenuItem { id: Page; name: string; icon: IconName; caption: string }
export interface MenuGroup { name: string | null; items: MenuItem[] }

/** The practice pages, in the order the menu and Overview show them. */
export const PRACTICES: (MenuItem & { id: Practice })[] = [
  { id: "desktop", name: mark("VM and users"), icon: "people", caption: mark("Connect to the lab VM and sign in as a persona") },
  { id: "agent", name: mark("Agent chat"), icon: "agents", caption: mark("Ask the sample agent and see it use a tool") },
  { id: "signals", name: mark("Threat signals"), icon: "pulse", caption: mark("Send test alerts and find them in Defender") },
  { id: "hunting", name: mark("Defender hunting"), icon: "hunt", caption: mark("Work on cases with KQL, as a security analyst does") },
  { id: "webapp", name: mark("Web app attack and defense"), icon: "globe", caption: mark("Pen test the lab's web apps, with and without a WAF") },
  { id: "identity", name: mark("Active Directory"), icon: "shield", caption: mark("Investigate weak spots and identity attacks") },
  { id: "playbooks", name: mark("Perception playbooks"), icon: "sparkle", caption: mark("What to run, and what to give each playbook") },
];

/** The menu, in English: translated with t() where it is shown. */
export const MENU: MenuGroup[] = [
  { name: null, items: [
    { id: "overview", name: mark("Overview"), icon: "grid", caption: mark("How the lab is doing, and where to go next") },
  ] },
  { name: mark("Build the lab"), items: [
    { id: "options", name: mark("Lab options"), icon: "license", caption: mark("Region, VM, personas, budget") },
    { id: "hydrate", name: mark("Hydrate"), icon: "rocket", caption: mark("Build it, Identity to iSOC") },
    { id: "dehydrate", name: mark("Dehydrate"), icon: "broom", caption: mark("Undo it, leave nothing behind") },
  ] },
  { name: mark("Try the lab"), items: PRACTICES },
  { name: mark("Settings"), items: [
    { id: "connect", name: mark("Connect"), icon: "key", caption: mark("Setup, sign-in, subscription") },
    { id: "readiness", name: mark("Readiness"), icon: "search", caption: mark("Check this computer and the tenant") },
    { id: "settings", name: mark("App settings"), icon: "settings", caption: mark("Language, theme, updates") },
  ] },
  { name: null, items: [
    { id: "help", name: mark("Technical help"), icon: "help", caption: mark("The lab's products and Perception's agents, explained") },
  ] },
];

/** The labs' own page is opened from the lab picker, not from a menu item. */
export const LABS_PAGE = mark("Labs");

export const menuItem = (page: Page): MenuItem | undefined => MENU.flatMap(group => group.items).find(item => item.id === page);
export const menuGroup = (page: Page): string | null => MENU.find(group => group.items.some(item => item.id === page))?.name ?? null;
