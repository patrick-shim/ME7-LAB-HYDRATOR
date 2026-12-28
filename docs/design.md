# Window design

The window shows at a glance whether the app is working, waiting on Microsoft, or waiting on you. The sections below describe how.

## The journey

The window groups the lab into nine stops, always in this order, with the short phrases below (`src/copy/taglines.ts`). The phrases appear in the window only: the README and the overview documents do not use them, and `src/journey.test.ts` checks that:

| Stop | Phrase |
|---|---|
| Identity | Who, before what. |
| Devices | Enrolled, protected, watched. |
| Network | Private access, no VPN. |
| Data | Know what your AI knows. |
| Signals | Every log, one workspace. |
| Defender | One portal, one set of roles. |
| AI agents | Agents with an identity, not a secret. |
| Perception | Security that reasons. |
| iSOC | The whole SOC in one pane. |

Every engine step belongs to exactly one stop (`src/journey.ts`). iSOC has no steps of its own; it counts as in place when Signals, Defender and Perception are all in place. A step the window does not list yet is grouped under AI agents.

## The menu

The left menu (`src/menu.ts`, `src/components/Sidebar.tsx`) has the lab picker at the top, then the pages in groups:

| Group | Pages |
|---|---|
| (none) | Overview |
| Build the lab | Lab options, Hydrate, Dehydrate |
| Try the lab | VM and users, Agent chat, Threat signals, Defender hunting, Web app attack and defense, Active Directory, Perception playbooks |
| Settings | Connect, Readiness, App settings |

The lab picker switches labs; its last entry opens the Labs page, which has no menu item of its own. A page that cannot open yet is greyed out, and its tooltip says what it needs. A dot marks a page with something to look at: Readiness when this computer lacks something the app needs, App settings when an update is ready or failed.

## Screens

- **Journey rail** (`src/components/JourneyRail.tsx`): nine nodes, each ring filling with its stop's progress. A node ripples while it is being built, breathes while Microsoft works, beckons when it needs you and shows a badge when it stopped. On the Labs page it is a static showcase.
- **Run deck** (top of Hydrate): one headline that says what is happening, one button for the next action, a track with one segment per planned step in journey order (click a segment to jump to its step), counts you can click, and timers.
- **Overview** (`src/OverviewPage.tsx`): six figures, one card for each practice page with its state, the portal links, and Perception's cost this month.
- **Practice pages** (Try the lab, `src/practice/`): every page has the same three numbered parts in the same order (`src/components/Practice.tsx`): what is ready, try it, see the results and undo. Overview's cards and the pages take the state from one place (`src/practice/states.ts`), so they always agree.
- **Live log**: a terminal-style log of every action and check, kept across pages. Connect and Dehydrate show the same log for setup and cleanup.
- **Timeline**: steps grouped by stop, each with its official service icon, its monthly cost when it has one, why it exists, what it will change and, when it needs you, numbered clicks with exact labels and a **Do it for me** button on steps the app can do in its own Defender window. While it works, the card shows its stages; the window stays hidden until it needs you.
- **Status pill** in the top bar on every page: Idle, or what is running now.

## Tokens

Defined in `src/theme.css`. Dark is the default; **Theme** on App settings switches to light, and the choice is remembered. The left menu and the live log stay dark in both. No `light-dark()`: the macOS build runs on WebKit versions without it.

- Surfaces: `--bg` #0a1426, `--panel` #0f1d35, `--line` #22385c.
- States: ok #3ddc97, waiting on Microsoft #b39dff, your turn #ffb900, failed #ff7482.
- Journey spectrum: #3d8bff, #39a4f2, #4fb8d9, #7f8cff, #9d7bff, #b86bf0, #d86ac4, #f0865e, #f5b32e (Identity to iSOC).

## Type

- Display: Barlow Semi Condensed 500 to 700 (bundled, so it works offline).
- Text: Segoe UI Variable on Windows, the system font elsewhere.
- Log and values: Cascadia Mono (bundled).

Sentence case everywhere. No all-caps labels.

## Icons

- Microsoft's official product icons (`src/assets/brand`, terms in `LICENSE.md` there) label only the Microsoft service a step or link configures. They never stand for this app, are never altered and are not used for marketing.
- Services without an official icon in that set use a neutral Fluent glyph (for example Perception uses a sparkle).
- Perception's agents are drawn as the Defender portal's **Perception > Agents** page draws them: a rounded tile in their team's colour (red, blue or green, lighter at the top right) with a white glyph of their own from Fluent UI System Icons (`src/components/AgentChip.tsx`; the Threat Hunting Agent's is drawn there from Fluent's dashed circle, as Fluent has no dashed circle with a magnifier), and a legend that names the teams. The portal shows no team name, so the colour is the team.
- Interface glyphs are Fluent UI System Icons (`@fluentui/react-icons`).
- The app's own mark is a shield holding a drop (`src/components/Logo.tsx`).

## Motion

Motion only reports state: progress fills, the active stop ripples, Microsoft's waits breathe, your turn beckons, iSOC glows when lit. With "reduce motion" turned on in the operating system, all of it stops.
