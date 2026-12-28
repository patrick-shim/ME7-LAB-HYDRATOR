# Microsoft ME7 Lab Hydrator

![Microsoft ME7 Lab Hydrator](docs/img/hero.png)

[![Release](https://img.shields.io/github/v/release/patrick-shim/ME7-LAB-HYDRATOR?label=release)](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest) ![Windows x64](https://img.shields.io/badge/Windows-x64-0f6cbd) ![Windows ARM64](https://img.shields.io/badge/Windows-ARM64-0f6cbd) ![macOS](https://img.shields.io/badge/macOS-Apple%20silicon-555555) [![License: MIT](https://img.shields.io/badge/license-MIT-236c64)](LICENSE)

**Microsoft ME7 Lab Hydrator builds a complete Microsoft 365 E7 lab in a test tenant you administer, and takes it down again.** Choose a tenant and an Azure subscription and press **Hydrate**. About 35 minutes later (allow two hours with every lab option on) the lab has role-based users, a managed Windows 11 desktop, Sentinel and Defender connected, Global Secure Access, a Foundry agent with its own Entra Agent ID in Teams and Microsoft 365 Copilot, and Microsoft Perception ready to use. **Dehydrate** removes it all and checks that nothing still bills.

It is for Microsoft colleagues who demo, learn and test E7 security and AI scenarios, so their time goes into the scenarios rather than into building the lab.

A desktop app for Windows (x64 and ARM64) and macOS (Apple silicon), its window in English, Korean or Japanese. Quick start in [한국어](docs/quick-start.ko.md) and [日本語](docs/quick-start.ja.md). Designed and built by **Patrick Shim**.

> [!IMPORTANT]
> **You need three things before you start.**
> - **A Microsoft Diamond or CDX tenant** where you are Global Administrator. Never a production tenant: the app changes tenant-wide settings. If yours looks like one, Hydrate asks you first.
> - **An Azure subscription in that tenant** where you are Owner. The lab costs about US$83 a month while it is up, or about US$480 with the lab options a new lab starts with.
> - **Free Microsoft 365 E7 licenses** in that tenant. The app never buys licenses. When too few are free, it can borrow them from the tenant's sample users and gives them back on Dehydrate.

## What you get

![What the app covers across Microsoft 365 E7](docs/img/coverage.png)

| Area | What the lab has |
| --- | --- |
| <img src="docs/img/brand/entra-id.svg" width="20" alt=""> **Identity** | 8 role-based personas with E7 licenses, Temporary Access Pass and time-bound admin roles, and the roles your own admin account needs |
| <img src="docs/img/brand/intune.svg" width="20" alt=""> **Devices** | A Windows 11 desktop on Azure Virtual Desktop, enrolled in Intune and onboarded to Defender for Endpoint |
| <img src="docs/img/brand/entra-global-secure-access.svg" width="20" alt=""> **Network** | Global Secure Access with the Microsoft and Internet traffic profiles, and its client on the desktop |
| <img src="docs/img/brand/azure-information-protection.svg" width="20" alt=""> **Data** | Purview DSPM for AI policies |
| <img src="docs/img/brand/log-analytics-workspaces.svg" width="20" alt=""> **Signals** | A Log Analytics workspace with Entra sign-in and audit logs, and Microsoft Sentinel on it |
| <img src="docs/img/brand/security.svg" width="20" alt=""> **Defender** | The workspace in the Defender portal, and unified RBAC for every workload |
| <img src="docs/img/brand/foundry-agent-service.svg" width="20" alt=""> **AI agents** | A Foundry model and a sample helpdesk agent with its own Entra Agent ID, published to Teams and Microsoft 365 Copilot; Agent 365; Defender protection for AI agents, with Claude Desktop and OpenClaw on the desktop for it to discover |
| ✦ **Perception** | Perception's prerequisites, its setup (you turn on its billing), the access its agents need beyond that setup, and a readiness check |
| <img src="docs/img/brand/microsoft-sentinel.svg" width="20" alt=""> **iSOC** | Incidents, hunting, Sentinel and Perception together in the Defender portal |

**Lab options** add more. All but DVWA, WebGoat and New threat articles are on for a new lab, and yours to turn off:

- **MCP server behind Azure AI Gateway**: a weather tool the agent calls through the gateway, governed in Agent 365 (about US$6 a month).
- **OWASP Juice Shop** on your own host name, a target for Perception's Web App Pen Test Agent (about US$12 a month), and optionally a second one behind Azure Front Door's WAF, whose policy Perception's Web App Risk Reduction Agent may change (about US$47 a month more).
- **Defender EASM**: looks at the lab's web apps from the internet, so you can start Perception's pen test on what it finds (free for 30 days, then about US$2 a month).
- **Perception scenarios**: Azure resources set up wrong on purpose, Defender for Cloud plans and test alerts, so Perception's playbooks have work to do (about US$39 a month plus the plans).
- **DVWA and WebGoat**: two more vulnerable web apps in an isolated network, for Defender EASM to find by itself and for your own pen tests (off until you choose them; about US$55 a month for both).
- **New threat articles**: while the app is open, starts Perception's Protect against a threat by itself when Microsoft publishes a threat article, at most once a day (off until you choose it; Perception bills each run).
- **Active Directory and Defender for Identity**: a small domain of the lab's own, watched by Defender for Identity, with weak spots, and identity signals that raise alerts for Perception's Triage alert and Investigate attack playbooks (about US$288 a month).
- **Share the sample agent** with everyone in the organization, not just you.

## Get started

**1. Install.** Each link always gives the newest release.

| Your computer | Download |
| --- | --- |
| Windows (Intel, AMD or ARM) | [ME7-Lab-Hydrator-windows-setup.exe](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/ME7-Lab-Hydrator-windows-setup.exe), which installs the version for your PC's chip |
| Windows, one chip only | [Intel or AMD (x64)](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/ME7-Lab-Hydrator-windows-x64-setup.exe) or [ARM64](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/ME7-Lab-Hydrator-windows-arm64-setup.exe) |
| Mac with Apple silicon | [ME7-Lab-Hydrator-macos-apple-silicon.dmg](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/ME7-Lab-Hydrator-macos-apple-silicon.dmg) |

Your computer warns you before it runs the installer, because the installers are not code-signed. That is expected. You get past it once, as shown here, and from then on the app updates itself. The same pictures are in [한국어](docs/quick-start.ko.md#windows에-설치) and [日本語](docs/quick-start.ja.md#windows-へのインストール).

**On Windows**, four clicks:

![Four steps past the Windows warnings: in Edge's downloads choose the three dots, then Keep; open the arrow next to Delete and choose Keep anyway; in Windows protected your PC choose More info; then choose Run anyway](docs/img/windows-first-run.png)

**On a Mac**, drag the app onto Applications, then run one line in Terminal and open the app:

```
xattr -cr "/Applications/Microsoft ME7 Lab Hydrator.app"
```

![On a Mac: drag Microsoft ME7 Lab Hydrator onto Applications, then in Terminal run xattr -cr "/Applications/Microsoft ME7 Lab Hydrator.app"; if macOS says the app is damaged, choose Cancel](docs/img/mac-first-run.png)

A button is missing, you use Chrome, or nothing happens? See [If your screen looks different](docs/install-for-colleagues.md#if-your-screen-looks-different).

**2. Connect.** On **Labs**, add the lab tenant. On **Connect**, choose **Set up tenant** once as a Global Administrator, sign in, and pick the subscription.

**3. Choose lab options.** A new lab starts with every option on except **DVWA**, **WebGoat** and **New threat articles**. Turn off what you do not need; the page adds up the monthly cost. You need no domain yet: Hydrate asks for one whose DNS you control, builds everything else meanwhile, and also goes on without one.

**4. Hydrate.** Read what it will add and change and what it costs, then choose **Hydrate lab**. The status bar always says whether the app is working, waiting on Microsoft or waiting on you. A step that needs you shows the exact clicks, or makes the change itself in its own Defender window.

**5. Use the lab.** **Overview** shows how the lab is doing and which parts are ready. The pages under **Try the lab** each say what is ready, what to try, and where to see the results: the VM and the personas' access passes, a chat with the sample agent, test alerts, hunting cases with KQL, attacks on a web app, Active Directory, and Perception's playbooks.

**6. Save cost or Dehydrate.** **Save cost** removes only what bills, and the next Hydrate rebuilds it. **Dehydrate** removes everything.

The full walkthrough is in the [guide](docs/guide.md).

## How it works

![How the app works](docs/img/app-architecture.png)

- **Every step inspects first.** It reads the tenant, makes only the change that is missing, records how to undo it, and reads it back. Running Hydrate again is always safe, and a stopped run carries on where it stopped.
- **Everything carries the lab id.** Each object is named, tagged or marked for its lab, so it is easy to find in each portal, and Dehydrate removes only the lab's own ([names and markers](docs/lab-reference.md#names-and-markers)).
- **You always see what happens.** A live log shows every action, wait and Microsoft error. Diagnostics are one zip, without passwords or tokens.
- **Everything also runs from a terminal.** Every window action has a command ([command line](docs/cli.md)).
- **It runs on your computer.** It works with Microsoft, and with GitHub for its updates; every host is [listed below](#safety-and-privacy) ([architecture](docs/architecture.md)).

## What it costs, and how it comes down

| | |
| --- | --- |
| **Running** | About **US$83 a month** in Azure while the lab is up (desktop, logs, Sentinel, model), or about **US$480** with the lab options a new lab starts with, shown before anything is built. Licenses and Perception's pay-as-you-go use are not included |
| **Save cost** | Deletes only the billable Azure resources. Identities and settings stay, so the next Hydrate is quick |
| **Dehydrate** | Undoes everything the lab recorded, asks **Undo** or **Leave as is** for each tenant-wide change, then reads the tenant back and says **Clean** or exactly what is left and why |

Details are in the [lab reference](docs/lab-reference.md#what-the-lab-costs).

## Documentation

| Guide | What it covers |
| --- | --- |
| [Install guide](docs/install-for-colleagues.md) | Installing on Windows and macOS, first-run warnings, updates, uninstalling |
| [Run a lab](docs/guide.md) | Every page, from adding a tenant to Dehydrate, and one lab from several computers |
| [Lab reference](docs/lab-reference.md) | Every step, names and markers, costs, what Dehydrate removes |
| [Microsoft Perception](docs/perception.md) | Perception's setup and agents by team, Juice Shop (also behind Azure WAF), the Perception scenarios, and Active Directory with Defender for Identity |
| [Portal steps](docs/follow-up-guide.md) | The changes Microsoft allows only in a portal, with the exact clicks |
| [Tenant setup and permissions](docs/setup.md) | What tenant setup creates, and each permission with its reason |
| [Command line](docs/cli.md) | Every command, its options and output |
| [Getting help](docs/support.md) | Diagnostics, common problems, what has been tested |
| [Architecture](docs/architecture.md), [window design](docs/design.md), [authentication](docs/authentication.md), [build](docs/build.md) | How the app is built, and how to build it yourself |
| [Release notes](docs/releases/1.0.80.md) | What changed in this version |

This overview is also available as [Word](docs/ME7-Lab-Overview.docx) and [PDF](docs/ME7-Lab-Overview.pdf).

## Safety and privacy

- **Lab objects only.** The app deletes only what it recorded, or what carries this lab's id and marker. Tenant-wide settings it changes are recorded, and Dehydrate asks about each one.
- **Names it does not own stop the run.** If an object with a lab name exists and this lab did not create it, the step stops with the reason instead of taking the object over.
- **No purchases.** The app never buys licenses and never turns on pay-as-you-go. Perception's pay-as-you-go is turned on by you, in Perception's wizard.
- **No shared passwords.** Personas get random passwords nobody sees and sign in with Temporary Access Passes, valid for 8 hours (or as the tenant's pass policy allows), shown once and never stored.
- **Stop is safe.** **Stop**, `cli stop` and closing the window during a Hydrate all end the run after the change under way, never in the middle of one. Dehydrate and Save cost finish what they started; the window then closes when they end. Closing the window asks first.
- **Right tenant only.** **Do it for me** refuses to act when the Defender window is signed in to any tenant other than the lab's.
- **Signed updates only.** The app checks this repository's latest published release when it starts (and every 6 hours while it stays open, only to say a newer version is ready). When a newer version is out and no lab run is going on, it downloads it, checks that it is signed with the project's update key built into the app, installs it and restarts. Draft releases never reach anyone. Turn this off with **Install updates automatically** under **App settings**, or `cli update --auto off`.
- **No telemetry.** The app talks only to these hosts: Microsoft sign-in and Microsoft APIs (Graph, Azure Resource Manager, Defender and the other Microsoft 365 services the lab sets up) for the tenant and subscription you signed in to; GitHub (app updates, and PowerShell 7 release information in the **This computer** check); the PowerShell Gallery, or your PC's own registered module feed (optional PowerShell module installs in the **This computer** check); and public DNS resolvers (Cloudflare's or Google's, to check the host names of the lab's web apps, which see those names). With the Juice Shop option it also asks Juice Shop for its version, directly and, with the WAF option, through Front Door, and it opens one page of DVWA and WebGoat to see that they answer. Logs stay on your computer, with tokens and secrets removed; nothing is sent anywhere unless you send a diagnostics file yourself.

## Code signing policy

The installers are not code-signed: Windows shows their publisher as unknown, and Apple has not notarized the Mac app. The [install guide](docs/install-for-colleagues.md#first-run-on-windows) shows how to open them, and what you can rely on instead:

- Every installer is built by this repository's GitHub Actions release workflow, from the tagged source.
- Each release lists the checksum of every file in `SHA256SUMS`, so you can [check a download](docs/install-for-colleagues.md#check-the-download).
- Updates are signed with the project's own update key, which the app checks before it installs anything.

## Author

Microsoft ME7 Lab Hydrator is designed, written and maintained solely by **Patrick Shim** ([patrickshim@microsoft.com](mailto:patrickshim@microsoft.com)).

Copyright © 2026 Patrick Shim. Released under the [MIT License](LICENSE).
