# E7 Lab Hydrator

![E7 Lab Hydrator: from identity to iSOC. One tenant, one run.](docs/img/hero.png)

[![Release](https://img.shields.io/github/v/release/patrick-shim/ME7-LAB-HYDRATOR?label=release)](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest) ![Windows x64](https://img.shields.io/badge/Windows-x64-0f6cbd) ![Windows ARM64](https://img.shields.io/badge/Windows-ARM64-0f6cbd) ![macOS](https://img.shields.io/badge/macOS-Apple%20silicon-555555) [![License: MIT](https://img.shields.io/badge/license-MIT-236c64)](LICENSE)

**From identity to iSOC. One tenant, one run.**

A complete Microsoft 365 E7 lab in your own tenant: identity, devices, network, data, signals, Defender, AI agents, Agent 365, Perception and iSOC. Built by the app, taken down by the app, with nothing left on the bill.

Designed and built by **Patrick Shim** ([patrickshim@microsoft.com](mailto:patrickshim@microsoft.com)).

> [!IMPORTANT]
> **ATTENTION: you need all three of these before you start.**
> - **A Microsoft Diamond tenant or a CDX tenant**, where you are Global Administrator. Never use a production tenant: the app changes tenant-wide settings.
> - **An Azure subscription in that same tenant**, where you are Owner. The lab's desktop, logs and AI resources run there, at about US$83 a month while the lab is up.
> - **Free Microsoft 365 E7 licenses in that tenant.** The app assigns them to the lab's users. It never buys licenses.

<sub>Microsoft product icons are Microsoft's, used under Microsoft's icon terms; see [docs/img/brand/LICENSE.md](docs/img/brand/LICENSE.md).</sub>

| Journey | In one line | What the app sets up |
| --- | --- | --- |
| <img src="docs/img/brand/entra-id.svg" width="20" alt=""> **Identity** | Who, before what. | Lab group, 8 personas, E7 licenses, access passes, PIM roles, your operator roles |
| <img src="docs/img/brand/intune.svg" width="20" alt=""> **Devices** | Enrolled, protected, watched. | Windows 11 desktop, Intune enrollment, Defender ↔ Intune, EDR onboarding |
| <img src="docs/img/brand/entra-global-secure-access.svg" width="20" alt=""> **Network** | Private access, no VPN. | Global Secure Access, traffic profiles, client on the desktop |
| <img src="docs/img/brand/azure-information-protection.svg" width="20" alt=""> **Data** | Know what your AI knows. | Purview DSPM for AI policies |
| <img src="docs/img/brand/log-analytics-workspaces.svg" width="20" alt=""> **Signals** | Every log, one workspace. | Log Analytics, Entra sign-in and audit logs, Microsoft Sentinel |
| <img src="docs/img/brand/security.svg" width="20" alt=""> **Defender** | One portal, one set of roles. | Workspace in the Defender portal, unified RBAC |
| <img src="docs/img/brand/foundry-agent-service.svg" width="20" alt=""> **AI agents** | Agents with an identity, not a secret. | Foundry resource, project, model and access; an agent with its own Entra Agent ID, listed in Agent 365 |
| ✦ **Perception** | Security that reasons. | Microsoft Perception ready to use: prerequisites checked, unified RBAC on every workload, setup after you agree to its cost, every agent given its access, and a final readiness check ([details](#microsoft-perception)) |
| <img src="docs/img/brand/microsoft-sentinel.svg" width="20" alt=""> **iSOC** | The whole SOC in one pane. | Sentinel, Defender XDR and Perception together in the Defender portal, with AI agents on the desktop visible to it |

E7 brings identity, devices, network access, security operations and AI governance together. Learning it hands-on needs a tenant where all of those are switched on, connected to each other, and populated with users, a managed device, live security data and real AI agents. Done by hand, that is a day or more of work across a dozen admin portals, and just as long to clean up.

E7 Lab Hydrator does it in one run: about 35 minutes of hands-off build in our live run, then a few minutes of guided clicks. It reads your tenant, shows you the plan and the monthly cost, then builds the lab step by step while showing you at every moment what it is doing. When you are finished, one click takes the lab down again and checks that nothing the lab created still costs money.

| | |
| --- | --- |
| **What you get** | A working E7 environment in your own tenant: 8 role-based personas, a managed and protected Windows 11 desktop, Microsoft Sentinel in the Defender portal, Global Secure Access, a Microsoft Foundry agent with its own Entra Agent ID listed in Agent 365, Defender protection for AI agents, and the Purview and Perception setup the AI scenarios need |
| **How much it covers** | 35 steps across 15+ Microsoft services, in dependency order. 27 run automatically, 2 more wait on Azure and Intune, the app does 2 in its own Defender portal window, and 4 are guided |
| **How long** | About 35 minutes of hands-off build in our live run, most of it Azure building the VM and Intune enrolling it, then a few minutes of guided clicks |
| **What it costs** | About **US$83 a month** in Azure while the lab is up (E7 licenses and Perception pay-as-you-go usage not included). **Save cost** removes the billable parts in one click. The app never buys licenses |
| **How it ends** | **Dehydrate** removes everything the app made, asks you about every tenant-wide change, and checks that nothing the lab created still bills |
| **Where it runs** | Your PC: Windows (x64 and ARM) or macOS (Apple silicon). It talks only to Microsoft's own sign-in and APIs |

## Download

Get the installer for your computer from the **[latest release](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest)** (this link always opens the newest one). What changed is in its [release notes](docs/releases/1.0.4.md).

| Your computer | Download (always the newest version) |
| --- | --- |
| Windows (Intel, AMD or ARM) | [E7-Lab-Hydrator-windows-setup.exe](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-windows-setup.exe): installs the version for your PC's chip by itself |
| Mac with Apple silicon | [E7-Lab-Hydrator-macos-apple-silicon.dmg](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-macos-apple-silicon.dmg) |

Each release also carries the same files with the version in their names, installers for one Windows chip only ([Intel or AMD](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-windows-x64-setup.exe), [ARM](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-windows-arm64-setup.exe)), and `SHA256SUMS` to check a download.

**On Windows** the installer is not code-signed yet (signing through [SignPath Foundation](https://signpath.org) is on its way; see Code signing policy below). One installer covers Intel, AMD and ARM PCs: it checks the PC's processor and installs the matching version. After copying the app it shows **Getting your PC ready**: WebView2, PowerShell 7 and two optional PowerShell modules, each with a live tick or cross. Whatever is missing is installed, checked afterwards (PowerShell 7 must start, each module must load) and tried up to three times; **Retry** and **Open the log** are on the page. The modules come from the package feed your PC is set up with, your organisation's own feed first and the public PowerShell Gallery only when there is no other; the app works without them. Windows asks for administrator approval for PowerShell 7 only.

**First run on Windows.** Until the installer is code-signed, Edge and Windows each warn about it once. To get past both:

![Four steps to open the Windows installer: in Edge's downloads choose Keep, then Keep anyway; in Windows protected your PC choose More info, then Run anyway](docs/img/install/windows-first-run.png)

1. In Edge's downloads, point at the file and choose **…** (More actions), then **Keep**.
2. In **Make sure you trust E7-Lab-Hydrator-windows-setup.exe before you open it**, open the arrow next to **Delete** and choose **Keep anyway**. Older versions of Edge show **Show more → Keep anyway** instead.
3. Open the installer. When **Windows protected your PC** appears, choose **More info**.
4. Check that the app is **E7-Lab-Hydrator-windows-setup.exe**, then choose **Run anyway**.

**On a Mac** (the app is not yet signed with an Apple Developer ID or notarized, so macOS blocks it the first time):
1. Open the `.dmg`. Its window shows the app and the Applications folder side by side: drag **E7 Lab Hydrator** onto **Applications**.
2. In **Terminal**, run `xattr -cr "/Applications/E7 Lab Hydrator.app"`, then open the app. Or open it once, then choose **System Settings > Privacy & Security > Open Anyway**.
3. On first start the app checks for PowerShell 7, which tenant setup needs, and two optional PowerShell modules (installed from your Mac's own package feed first, and not needed by tenant setup). If PowerShell 7 is missing it opens **Get this computer ready**: choose **Fix everything** and macOS asks for your password to install Microsoft's PowerShell 7 package (the app checks that Microsoft signed it and Apple notarized it first).

If macOS says the app "is damaged", choose **Cancel** (not Move to Trash) and run the Terminal line in step 2. Step by step: [install guide](docs/install-for-colleagues.md#on-a-mac). To build it yourself instead, see [docs/build.md](docs/build.md).

**Updates install themselves.** From 0.3.33 on, the app checks this repository's latest published release each time it starts. When a newer version is out and no lab run is going on, it downloads it, checks that it is signed with the project's update key, installs it and restarts, then shows what changed. Your labs, sign-ins and logs stay as they are. Turn it off with **Install updates automatically** in the sidebar (or `cli update --auto off`); **Check for updates** next to it checks at once. Versions before 0.3.33 update once by hand.

This overview is also available as [Word](docs/E7-Lab-Overview.docx) and [PDF](docs/E7-Lab-Overview.pdf).

## Quickstart

0. **Check the ATTENTION box** at the top: a Diamond or CDX tenant, an Azure subscription in it, and free E7 licenses.
1. **Install** the app for your computer and open it. Choose **Add lab**.
2. **Connect**: enter your lab tenant, run the one-time tenant setup (sign in as Global Administrator), sign in, and pick the Azure subscription.
3. **Lab options**: keep the defaults or choose region, VM size, personas, shutdown time and budget.
4. **Hydrate**: review the plan and the monthly cost, agree, and watch it build. When it says **Your turn**, follow the clicks it shows (or press **Do it for me**).
5. **Use the lab** from **Lab overview**: issue access passes, start the desktop, open the Windows App. When you are done, **Dehydrate**.

**Which browser signs you in.** Sign-ins and portal pages open in the Edge profile signed in to the lab tenant (detected by domain), in an **Edge InPrivate window** (nothing saved, so a colleague on a shared or work computer signs in fresh with the lab account), or in the default browser. Choose under **Open sign-ins and portals in** on the Connect page, or with `cli browser-profile --browser-profile inprivate|default|<profile>`. This works on Windows and on a Mac with Edge installed.

---

## What the app covers

![What the app covers across Microsoft 365 E7](docs/img/coverage.png)

*Every area of the E7 story, the steps that build it, and how each one runs.*

The lab follows the E7 story from end to end: who the users are, the devices they use, how they reach the network, how the SOC sees what happens, and how AI agents are built, governed and protected. Each area below lists what the app sets up and what you can do with it afterwards. Hydrate runs these as 35 steps in eight stages (see below), across 15+ services: Entra ID, PIM, Intune, Azure Virtual Desktop, Log Analytics, Sentinel, Defender XDR, Defender for Endpoint, Global Secure Access, Foundry, Entra Agent ID, Agent 365, Purview, Perception and Cost Management.

### Identity: Microsoft Entra ID

| The app sets up | So you can |
| --- | --- |
| A lab group `LAB-E7-<id>` and 8 personas, each licensed for E7 | Work through every scenario as the right role, never as Global Administrator |
| Time-bound admin roles through Privileged Identity Management | Show least privilege: roles that expire on their own |
| Temporary Access Pass for the lab group | Sign in as any persona without passwords (passes last 8 hours, shown once) |
| The roles your own admin account needs (Security, Billing, AI and Agent ID Administrator, and Owner on the subscription) | Run the lab and its portals with your own account |
| Entra sign-in and audit logs sent to the lab's Log Analytics workspace | Hunt over real identity signals in Sentinel |

| Persona | Role | Used for |
| --- | --- | --- |
| `lab-secadmin` | Security Administrator | Defender, Perception, unified security operations |
| `lab-analyst` | Security Reader | Investigation, hunting, Perception results |
| `lab-aiadmin` | AI Administrator, Agent ID Administrator | Agent 365, agent identities, Foundry |
| `lab-compliance` | Compliance Administrator | Purview, DSPM for AI, DLP |
| `lab-endpoint` | Intune Administrator, Global Secure Access Administrator | Devices and network access |
| `lab-billing` | Billing Administrator | Pay-as-you-go billing for Purview and Perception |
| `lab-user1`, `lab-user2` | none (end users) | Use the lab desktop, run apps and local AI agents, test sharing and DLP |

### Endpoint: Intune, Defender for Endpoint and Azure Virtual Desktop

| The app sets up | So you can |
| --- | --- |
| A Windows 11 Enterprise desktop on Azure Virtual Desktop, Entra-joined, with no public IP and a daily shutdown | Sign in through the Windows App as yourself or as a persona |
| Intune automatic enrollment for the lab group, and the VM enrolled | Manage the device with Intune policies from the first boot |
| The Defender for Endpoint connector in Intune, and an EDR onboarding policy for the lab group | See the VM in Defender with its sensor running, ready for alerts and hunting |

### Network: Global Secure Access

| The app sets up | So you can |
| --- | --- |
| Global Secure Access turned on, with the Microsoft and Internet traffic profiles | Show identity-aware network access without a VPN |
| The Global Secure Access client installed on the lab desktop by an Intune script | See real traffic from the lab desktop in the Global Secure Access logs |

### Security operations: Sentinel, Defender XDR and Microsoft Perception

| The app sets up | So you can |
| --- | --- |
| A Log Analytics workspace and Microsoft Sentinel on it | Use a real SIEM on the lab's own data |
| The workspace connected to the Defender portal for unified security operations | Work incidents, hunting and Sentinel in one portal: the unified SOC |
| Defender unified RBAC for every workload (Endpoint, Office 365, Identity, Cloud Apps), each workload's existing roles imported first | Manage SOC permissions in one model, and give Perception's agents all of Defender to read |
| A Perception readiness check: Security Administrator, unified RBAC, the workspace in the Defender portal, the right to grant the agents their Azure roles, the Defender for Cloud plans and pay-as-you-go, each listed as Done, Missing or your choice, with costs | Open the setup wizard knowing it will go through |
| Microsoft Perception, after the app shows its cost and you agree | Run Perception's agents on the lab's signals |
| The access Perception's setup leaves out: the Recon Agent's eight Microsoft Graph read permissions and four Azure reader roles on the lab subscription, and Entra Security Reader for the Risk Reduction and Attack Investigation agents. Grants that already exist are left alone | Run every agent, Recon included, without "Configuration needed" or empty results |
| A final "Perception is ready" check: pay-as-you-go on, Perception answering with its playbooks, every agent set up, enabled and given its access, and no Conditional Access policy blocking the agents | Know Perception works before you open it, with anything missing listed and where to fix it |

The agents, what each one needs and what Perception costs are in [Microsoft Perception](#microsoft-perception) below.

### AI platform: Microsoft Foundry, Entra Agent ID and Agent 365

| The app sets up | So you can |
| --- | --- |
| A Foundry resource and project, a small pay-per-token model (gpt-5.4-mini), and access for the lab group and you | Build and test agents in the lab straight away |
| A sample help-desk agent with its own Entra Agent ID | Show an agent that is an identity in your directory, governed like a user |
| A check that Agent 365 lists the agent | Manage the lab agent alongside every other agent in the tenant |

### AI security and governance: Defender for AI and Purview DSPM

| The app sets up | So you can |
| --- | --- |
| An Intune policy that turns on Defender's runtime protection for AI agents on the lab devices | Inspect prompts and agent network traffic (audit mode) |
| Purview DSPM for AI policies (audit, DLP and collection) | See what data your AI apps and agents touch |
| A check that Defender discovers the AI agents running on the lab desktop, such as OpenClaw | Prove that local agents are visible to the SOC |

---

## Microsoft Perception

**What it is.** Microsoft Perception is the set of AI security agents in the Microsoft Defender portal. The agents triage alerts, investigate incidents, turn threat reports into detections, look for attack paths, and plan fixes that a person approves. Each agent signs in with its own Microsoft Entra agent identity. Use is billed per agent outcome through pay-as-you-go on an Azure subscription.

**What the app sets up.** It checks Perception's prerequisites, activates Defender unified RBAC for every workload, guides you through Perception's setup wizard after showing you the cost, grants the agents the access that setup leaves out, and ends with a read-only check that Perception is ready.

**Why the lab needs it.** Perception is the part of E7 security operations that works on the lab's own signals: the personas, the managed desktop, Sentinel and Defender XDR. Its setup wizard alone is not enough. It needs unified RBAC and pay-as-you-go in place first, and some agents, such as the Recon Agent, show "Configuration needed" until an administrator grants them more access. The app does that work, so Perception is usable at the end of a run.

![Microsoft Perception: how the app gets it ready, the agents and the access the app adds, cost and the final check](docs/img/perception.png)

### How the app gets Perception ready

| Step | Who does it | What happens |
| --- | --- | --- |
| 1. Check Perception's prerequisites | The app, read only | Security Administrator for your admin account, unified RBAC, the lab workspace in the Defender portal, the right to grant the agents Azure roles, the Defender for Cloud plans and pay-as-you-go. Each is listed as **Done**, **Missing** or **Your choice** with its cost. Nothing is changed |
| 2. Activate Defender unified RBAC | The app, **Do it for me** in its Defender window | Activates Defender for Endpoint, Office 365, Identity and Cloud Apps, each after importing that workload's existing roles so nobody loses access. A workload the tenant cannot activate is reported and the rest go on |
| 3. Set up Microsoft Perception | You, guided, after the app shows the cost and you agree | Perception's own wizard in the Defender portal: **Enable pay as you go** (bill it to the lab subscription and `rg-e7lab-<id>`), pick the agents, **Start Perception**. Microsoft offers no API for this wizard, so the app opens it and shows the exact clicks |
| 4. Give Perception's agents the access setup leaves out | The app, automatic | Finds each agent's Entra agent identity by name and grants only what is missing (see the table below). This replaces the script Microsoft asks administrators to run for the Recon Agent |
| 5. Check that Perception is ready to use | The app, read only | The final check below. The run waits, with each missing item and where to fix it, until every line passes |

### The agents

Microsoft groups the agents into blue team (defend), red team (attack, to find weaknesses first) and green team (harden).

| Agent | Team | What it does | Access the app adds beyond Microsoft's setup |
| --- | --- | --- | --- |
| Triage Agent | Blue | Classifies alerts as true or false positives and resolves them, on every new alert of the types you pick or on demand. Replaces the older Phishing Triage Agent | None: setup gives it what it needs |
| Attack Investigation Agent | Blue | Reconstructs the full attack story from one alert or incident, up to 30 days back | Entra Security Reader on its agent user |
| Threat Intelligence Agent | Blue | Extracts attack patterns and indicators from threat reports, and starts the "Protect against a threat" playbook | None |
| Detection Authoring Agent | Blue | Finds gaps in detection coverage and drafts rules, tested against up to 14 days of your own data. It never turns a rule on by itself | None |
| Recon Agent | Red | Scouts the tenant as an attacker would: attack paths, choke points, valuable assets, configuration issues and excess permissions. Read only | Eight Microsoft Graph read permissions (users, organization, group members, applications, permission grants, policies, directory roles, audit and sign-in logs) and Azure Reader, Key Vault Reader, Log Analytics Reader and Security Reader on the lab subscription. Without them Perception shows it as "Configuration needed" |
| Posture Prioritization Agent | Green | Ranks posture issues by real-world risk, exposure and asset criticality. Recommends; changes nothing | None |
| Identity Risk Reduction Agent (preview) | Green | Recommends Conditional Access changes for an administrator to review and approve | None |
| Risk Reduction Agent (preview) | Green | Plans remediation and protection, with explicit approval for high-impact actions | Entra Security Reader on its agent identity |
| Web App Pen Test Agent (preview) | Red | Tests an internet-reachable web app whose domain you have verified you own | None. The lab has no web app; targets are approved in Perception |
| Web App Risk Reduction Agent | Green | Plans protections, such as Azure Front Door WAF, after a web app pen test | Not granted by the app: it reads the subscriptions that host the web app, and the lab has none |

Every grant is read-only. The app grants only what is missing, leaves grants that already exist alone, and records each one so that **Dehydrate** can take it back. Because the grants are tenant-wide, Dehydrate asks first (**Undo** or **Leave as is**). Granting needs Privileged Role Administrator (Global Administrator has it) and Owner on the lab subscription, which the app gives your admin account earlier in the run.

### The "Perception is ready" check

The last Perception step reads the tenant and passes only when every line is true:

- Pay-as-you-go billing for Perception is on.
- Perception answers: its API lists its playbooks.
- Perception's agents are set up in Entra and enabled.
- The Recon Agent and the Attack Investigation Agent are set up (they are the ones that need extra access).
- Every agent has the access in the table above.
- No enabled Conditional Access policy blocks the agents.

The check changes nothing. Anything missing is listed with where to fix it, and **Continue hydrating** checks again.

### What it costs, and how to stop it

- **Billing.** Perception bills per agent outcome through pay-as-you-go on the Azure subscription you pick in its wizard. Microsoft publishes no rate card; the wizard has a cost estimator. Budgets only notify, they do not stop charges. For a lab, set up few agents: the Triage Agent runs on every new alert of the types you pick.
- **Your consent first.** The app shows the cost and waits for your agreement before the setup step, and lists pay-as-you-go as **Your choice** in the prerequisites.
- **Stopping it.** In the Defender portal, open **Perception** > **Agents** and pause or remove each agent, then turn off pay-as-you-go in Perception's settings. Dehydrate lists Perception's pay-as-you-go with these steps and keeps reminding you while it is still on. Its final billing check says whether Perception still bills.

---

## The lab environment

![What the lab builds in your tenant](docs/img/lab-architecture.png)

*Everything the lab creates in Entra, Azure, Intune, Defender, Global Secure Access, Agent 365 and Purview.*

Everything the lab creates carries the lab id (for example `l4bfe4`) in its name, so it is easy to recognise, and the app records it so that it can remove it again. Everything is created in the tenant and Azure subscription you choose on **Connect**. Where a tenant already has its own Sentinel primary workspace or Perception billing, the app leaves those as they are and connects the lab next to them.

| Azure resource (in `rg-e7lab-<id>`) | Details | Est. monthly cost |
| --- | --- | --- |
| **Log Analytics workspace** `law-e7lab-<id>` | 30-day retention; receives Entra sign-in and audit logs | ~US$10 |
| **Microsoft Sentinel** | On the lab workspace (31-day free trial on a new workspace) | ~US$10 |
| **Azure Virtual Desktop** | Host pool, workspace and a Windows 11 Enterprise VM (4 vCPU, 16 GB). Single-session by default, so the Global Secure Access client works; multi-session lets up to four people in at once | ~US$60 |
| **Microsoft Foundry** `aif-e7lab-<id>` | Resource and project `lab-<id>` with the sample agent | no standing charge |
| **Model deployment** gpt-5.4-mini | Global Standard, billed per token used | ~US$1 |
| **Entra diagnostic logs** | Sign-in and audit logs into the workspace | ~US$2 |
| **Azure roles and budget alert** | Least-privilege roles on the lab resource group only; an e-mail when spend reaches your budget (default US$300) | free |

---

## How Hydrate builds it

![The Hydrate steps, in eight stages](docs/img/steps.png)

*The steps in eight stages, with how each runs. 1.0.4 adds the Perception agents' access and the final "Perception is ready" check after Perception's setup.*

**Hydrate** runs 35 steps in eight stages. Every step follows the same loop:

![How Hydrate runs each step](docs/img/hydrate-flow.png)

*The loop every step follows: inspect, apply only what is missing, record, verify.*

1. **Inspect.** It reads the tenant first. Anything already in place, from an earlier run or set up by hand, is reused. An object with a lab name that the app did not create stops the step instead of being taken over.
2. **Apply.** It makes only the change that is missing.
3. **Record.** It writes the change to a local journal with exactly how to undo it.
4. **Verify.** It checks that the change really took effect before moving on.

This is why the app works the same in a brand-new tenant and in one that is already busy, and why running Hydrate again is always safe: it only builds what is missing.

| How a step runs | What it means | Steps |
| --- | --- | --- |
| **Automatic** | The app does it end to end by API | 27 steps |
| **Waits on Microsoft** | The app checks every 30–60 seconds and tells you what Azure or Intune is doing | VM build (10–15 min), Intune enrollment (5–20 min) |
| **Do it for me** | Microsoft offers the switch only in its portal. The app opens the Defender portal in its own window, checks it is your lab's tenant, makes the change and verifies it. You sign in there once | Workspace in the Defender portal, unified RBAC |
| **Guided, you confirm** | The app opens the exact page, shows the clicks, and checks the result itself where Microsoft allows a read | Perception (after you agree to its cost), Agent 365, Purview DSPM for AI, AI agents on the VM |

Nothing billable is created until the app has shown you the monthly cost and you have agreed.

---

## The user experience

![The user experience](docs/img/ux.png)

*Seven pages in one straight line, and the Hydrate page as you see it during a run.*

The app is one straight path of seven pages: **Labs → Connect → Readiness → Lab options → Hydrate → Lab overview → Dehydrate**. The Hydrate page answers four questions at a glance: is it running, is it waiting for me, did it fail, is it done?

- **One status bar** at the top: *Ready · Working · Waiting on Microsoft · Your turn · Failed · Done*, with the one button that fits.
- **A progress bar** with one segment per step, how long this step has taken and how long it usually takes.
- **A live activity log**, for example *"Azure is joining the VM to Entra (4 min so far). Next check in 30 s."*
- **A failed step** says why in one sentence; **Try again** on the step, or **Continue hydrating** in the status bar, re-checks it and carries on.
- **A desktop notification** when it needs you, stops or finishes, so you can leave it in the background.
- **This computer**, at the bottom of the sidebar, says whether PowerShell 7, the two optional Microsoft PowerShell modules and the way through to Microsoft and GitHub are in place. Modules come from the PC's own package feed first; tenant setup needs none, and the Purview step reads its settings directly when the Exchange Online module is missing. **Get this computer ready** shows each as a live row, **Fix everything** installs what is missing (three tries each), and a row that still fails says why and has **Try again**. It opens by itself on start when something is missing.

---

## How the app works

![How the app works](docs/img/app-architecture.png)

*The app on your PC and the Microsoft services it talks to. Nothing else.*

| Part | What it does |
| --- | --- |
| **Window** (React) | The seven pages, the status bar, progress and live log |
| **Engine** (Rust) | Runs the steps in dependency order, polls Microsoft during long waits, retries transient errors, and allows one operation per lab at a time |
| **Journal** (SQLite) | Every change the app made and exactly how to undo it. Dehydrate and Save cost work only from it |
| **Activity log and diagnostics** | One line per action, wait and Microsoft error, with request ids. Passwords, tokens and cookies are removed before anything is written |
| **Command line** | Every window action has a command. With the app open, commands drive the window, so you watch them there |
| **Sign-in** | Tenant setup creates the app's own registration in your tenant once. You sign in in the browser with MFA as usual. Tokens live only in the engine's memory: never shown, gone at sign-out or exit, and never written to disk unless you choose `cli sign-in --remember`, which keeps the refresh token in Windows Credential Manager or the macOS Keychain for command-line runs until you sign out in the window or run `cli forget-sign-in` |

---

## Clean rollback

**Leave nothing behind. Not even the bill.**

![Clean rollback: Dehydrate](docs/img/rollback.png)

*How Dehydrate takes the lab down, and the live result of 13 December 2026.*

The app knows everything it created, so taking the lab down is as reliable as building it.

- **Newest first.** Dehydrate undoes the journal in reverse order: objects are deleted, then purged from Azure's recycle bins.
- **Your choice for every tenant-wide change.** Changes that affect the whole tenant, such as your admin roles, the Intune enrollment scope, Global Secure Access, unified RBAC, Purview DSPM and Perception pay-as-you-go, are listed one by one with **Undo** or **Leave as is**. Anything that bills is set to Undo by default.
- **Drift check.** A setting is restored only if it still holds the value the lab applied; anything you changed by hand afterwards is kept and listed.
- **Billing check.** Dehydrate finishes by reading the tenant back and says plainly whether anything the lab created still costs money. Perception pay-as-you-go is listed as a tenant-wide change for you to undo. Anything it cannot read is reported as "could not check", never as clean.
- **Leftovers.** **Find leftovers** searches for lab-named objects that the journal does not know about, for example from an interrupted run, and removes them only when you ask. It removes only what is marked as the lab's: a resource group named `rg-e7lab-<id>` that also carries the tag `e7lab=<id>`, the lab group with the description the app gives it, and users carrying the lab's marker. Anything that only shares a name is listed for you to check, and nothing found by name alone is purged from a recycle bin.

![Lab lifecycle](docs/img/lifecycle.png)

*From connecting a tenant to taking the lab down again.*

| Stage | What happens |
| --- | --- |
| **Connect** | Add the lab tenant, run the one-time tenant setup, sign in and pick the Azure subscription |
| **Lab options** | Region, VM size and desktop type, personas, license, daily shutdown time, monthly budget |
| **Hydrate** | The app reads the tenant, shows the plan and the monthly cost, then builds the lab |
| **Use the lab** | *Lab overview* shows whether the desktop is ready, issues Temporary Access Passes, starts and stops the VM, and opens the Windows App |
| **Save cost** (**Remove billable resources**) | Deletes the billable Azure resources and returns the licenses. Identities, policies and portal settings stay, so the next Hydrate only rebuilds what was removed |
| **Dehydrate** | Undoes everything the journal recorded, with your choice for each tenant-wide change, then checks that nothing the lab created still bills |

---

## Why it is different

- **Safe to re-run.** Every step inspects before it acts, so a second Hydrate reuses what exists and builds only what is missing.
- **Only lab objects are created or deleted.** Tenant-wide switches the lab turns on are listed one by one, and you choose to undo or keep each (Global Secure Access stays on).
- **No surprises on the bill.** The cost is shown before anything billable is created; pay-as-you-go is turned on only after you agree in the app; Dehydrate checks that none of the lab's own resources still bill, and lists any pay-as-you-go switch for you to decide.
- **Few waits, no guesswork.** Portal-only switches are done by the app in its own Defender window where possible. Every remaining manual step comes with the exact clicks and the right page.
- **Traceable.** Every action, wait and Microsoft error is in the activity log with times and request ids. **Save diagnostics** puts it all in one zip, with secrets removed.
- **Scriptable.** Everything the window does has a command, so a whole run can be driven and checked from a terminal.

---

## Verified so far

<details open>
<summary>Live results and what is proven</summary>

The app has run end to end in one tenant so far. That tenant already had Microsoft Sentinel (a primary workspace in another subscription), Defender unified RBAC, Perception pay-as-you-go and Global Secure Access before the first run.

**Latest live run, 13 December 2026 (versions 0.3.24 and 0.3.25):**
- **Hydrate:** a full run from the command line built 28 of 32 steps with none failed. Foundry returned one Microsoft error (HTTP 500), and the step succeeded when retried.
- **Guided steps:** the remaining steps were completed in the app: the Defender portal connection with **Do it for me**, Purview DSPM for AI, and the AI agents on the VM. Defender discovered OpenClaw on the lab desktop.
- **Dehydrate:** 51 lab objects were removed in 7 minutes with none failing, and the final check found nothing of the lab left that costs money. (The check covers the lab's Azure resources and lab-named objects; it did not yet look at Perception pay-as-you-go, which in this tenant was already on before the lab. From 0.3.26 it does.)
- **Leftover search:** a search across all earlier runs found two objects from the first lab. They were removed, and a final read-back found nothing the app had made.

| Area | Status |
| --- | --- |
| Lab group, personas, licenses, Temporary Access Pass, PIM roles, Intune auto-enrollment | Proven live: created by the app |
| Resource group, Log Analytics, Entra diagnostic logs, budget alert, Azure roles | Proven live: created by the app |
| Microsoft Sentinel on the lab workspace | Proven live: created by the app |
| Windows 11 desktop, Intune enrollment, Defender ↔ Intune, EDR onboarding | Proven live: created by the app; the VM onboarded with its sensor running |
| Global Secure Access client on the VM | Proven live: installed by the app through Intune |
| Defender portal connection | Partly proven: live as a **secondary** workspace with **Do it for me**; connecting as **primary** in a tenant without Sentinel has not run live yet |
| Defender unified RBAC | Partly proven: counted as done when Perception is already set up (Perception requires it); **Do it for me** activation of every workload (1.0.4) not yet run live |
| Microsoft Perception | Partly proven: checked live by the app; it was already on, so the guided setup has not yet been walked through in a new tenant |
| Perception's agents and the "Perception is ready" check (1.0.4) | Read live on 13 December: the agents were found by name, and the Recon Agent had none of its permissions or roles, which is what the new step grants. Granting has not run live yet |
| Microsoft Foundry resource, project, model, access and agent with Entra Agent ID | Proven live: created by the app; Agent 365 listed the agent |
| Defender for AI agents policy, and AI agents discovered on the VM | Proven live: created and checked; Defender discovered OpenClaw |
| Purview DSPM for AI | Proven live: read through Purview and Exchange PowerShell; confirmed in the app |
| Dehydrate, the nothing-billable check and the leftover search | Proven live with 0.3.25 (billing check extended to Perception in 0.3.26) |
| Windows on ARM and macOS installers | Not yet run live: built by the release workflow; not yet installed and run on those machines |

**Next:**
- **Perception, proven live.** Run the 1.0.4 agent grants and the "Perception is ready" check on the test tenant, and walk Perception's setup wizard in a new tenant.
- **Leftover search across labs.** The search will also cover labs that are no longer on this PC.

Anything Microsoft only allows in a portal is listed, with the exact clicks and how to check it, in the [follow-up guide](docs/follow-up-guide.md).

</details>

## When something goes wrong

**Lab overview > Save diagnostics** writes one zip to your Desktop. It holds every step's state, the lab's activity log and its settings, with no passwords or tokens. Send that instead of screenshots. The same log can be followed live with `cli log --lab <lab> --follow`. See [docs/support.md](docs/support.md).

## Command line

Everything the window does has a command, so a whole run can be driven and checked from a terminal. While the app is open, commands go through its window, so you watch them there and **Do it for me** uses its Defender window. When the app is closed, they run on their own.

| Window | Command (`e7-lab-hydrator.exe cli … --lab <lab>`) |
| --- | --- |
| Hydrate / Continue / Try again | `hydrate --yes` |
| Stop (after the change under way) | `stop` |
| Run until ready, retrying failures | `hydrate --yes --until-ready` |
| Re-check | `plan` |
| Check now / I've done it | `check --step <step>` / `confirm --step <step>` |
| Do it for me | `portal --step <step>` |
| Lab overview / what runs now | `status` / `operation` |
| Access pass | `access-pass --alias <persona>` |
| Start VM / Stop and deallocate | `vm --action start` / `vm --action deallocate` |
| Save cost / Dehydrate | `save-cost --yes` / `dehydrate --yes --undo-all` |
| Tenant-wide changes / leftovers | `tenant-wide` / `sweep` |
| Save diagnostics / activity log | `diagnostics` / `log --follow` |

Exit codes: `0` done, `1` failed or stopped, `2` wrong command or option, `3` waiting for you. The full list is in [docs/cli.md](docs/cli.md).

## Safety and privacy

- **Only lab objects are created or deleted.** Tenant-wide switches the lab turns on are listed one by one, and you choose to undo or keep each (Global Secure Access stays on).
- **Drift check.** A setting is restored only if it still holds the value the lab applied.
- **No purchases.** The app never buys licenses. Pay-as-you-go is turned on only after it shows the cost and you agree in the app.
- **No passwords.** Personas use Temporary Access Passes, valid 8 hours, shown once and never stored. A copied pass is cleared from the clipboard after a minute; Windows clipboard history may still keep it.
- **Stop is safe.** **Stop**, `cli stop` and closing the window during a run all end the run after the change under way, never in the middle of one. Closing the window asks first.
- **Your own app registration.** Tenant setup reuses only the app registration this lab made. Another app carrying the same tag is reused only if you own it and it has no secrets, certificates or extra redirect addresses.
- **Right tenant only.** **Do it for me** refuses to act when the Defender portal is signed in to any tenant other than the lab's.
- **Signed updates only.** The app installs an update only when its signature matches the project's update key built into the app, and only from this repository's release for exactly the version announced. Draft releases never reach anyone.
- **Nothing leaves your PC** except calls to Microsoft's own sign-in and APIs, and the update check (`latest.json` and the installer, from GitHub).

---

## For developers

Tauri v2 (Rust + React/TypeScript), for Windows x64, Windows on ARM and macOS on Apple silicon. One script prepares a machine to build it: `scripts\bootstrap-dev.ps1` on Windows, `scripts/bootstrap-dev.sh` on macOS. Full steps, including installers and releases, are in [docs/build.md](docs/build.md).

```powershell
npm run desktop          # run from source
npm test                 # UI tests
npm run test:rust        # engine tests (scripted fake Microsoft APIs)
```

More detail: [setup](docs/setup.md) · [authentication](docs/authentication.md) · [lab plan and roadmap](docs/e7-lab-plan.md) · [installing for colleagues](docs/install-for-colleagues.md) · [release notes](docs/releases/0.3.34.md).

---

**Hydrate in an afternoon. Dehydrate in minutes. Nothing left on the bill.**

<sub>The billing check covers everything the lab created; pay-as-you-go switches such as Perception are listed for you to turn off.</sub>

## Privacy

E7 Lab Hydrator collects no telemetry. It talks only to:
- **Microsoft's sign-in and APIs** (Microsoft Entra ID, Microsoft Graph, Azure Resource Manager, Defender, Purview, Intune and the other services in [What the app covers](#what-the-app-covers)), for the tenant and subscription you sign in to, when you run setup, Hydrate, Dehydrate or a check.
- **GitHub**, to look for a newer published version of this app when it starts, and to download it. Untick **Install updates automatically** in the sidebar (or run `cli update --auto off`) to stop this.

Your sign-in stays in the system credential store (Windows Credential Manager, macOS Keychain). Logs stay on your computer, with tokens and secrets removed; nothing is sent anywhere unless you send a diagnostics file yourself.

## Code signing policy

Windows releases: free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- Committers and reviewers: [Patrick Shim](https://github.com/patrick-shim)
- Approvers: [Patrick Shim](https://github.com/patrick-shim)

Only installers built by this repository's GitHub Actions release workflow, from the tagged source, are signed, and each signing request is approved by hand. Updates are also signed with the project's own update key, which the app checks before installing anything.

## Author

E7 Lab Hydrator is designed, written and maintained solely by **Patrick Shim** ([patrickshim@microsoft.com](mailto:patrickshim@microsoft.com)).

Copyright © 2026 Patrick Shim. Released under the [MIT License](LICENSE).
