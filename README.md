# E7 Lab Hydrator

A desktop app for Windows and macOS that builds a complete **Microsoft 365 E7 learning lab** in your own lab tenant and Azure subscription, and removes it again when you're done.

E7 brings together identity, endpoint, security operations and AI governance. To learn it hands-on you need a tenant where all of those are switched on, connected to each other, and populated with users, a managed device and live security data. Done by hand, that is a day of work spread over half a dozen admin portals. The app does it in about 30–40 minutes, in a fixed and repeatable way, and shows you where it stands at every moment.

| | |
| --- | --- |
| **Who it's for** | Anyone with a lab ("diamond") tenant and Global Administrator who wants a ready-made E7 environment to learn, demo or test in. |
| **What you get** | 8 role-based personas, a shared Entra-joined and Intune-managed Windows 11 desktop onboarded to Defender that you and the lab users sign in to, a Sentinel workspace connected to the Defender portal, and the admin roles and switches the E7 scenarios need. |
| **What it costs** | About **US$83 a month** in Azure while the lab is up. **Save cost** removes the billable parts in one click; licenses are never bought by the app. |
| **Where it runs** | Your PC. The app talks only to Microsoft's own sign-in and APIs. Nothing is sent anywhere else. |

## Download

Get the installer for your computer from the repository's **Releases** page:

| Your computer | File |
| --- | --- |
| Windows, Intel or AMD | `E7-Lab-Hydrator-<version>-windows-x64-setup.exe` |
| Windows on ARM | `E7-Lab-Hydrator-<version>-windows-arm64-setup.exe` |
| Mac with Apple silicon | `E7-Lab-Hydrator-<version>-macos-apple-silicon.dmg` |

The installers are not code-signed. On Windows choose **More info → Run anyway** if SmartScreen warns you. On a Mac, right-click the app and choose **Open** the first time. Tenant setup needs PowerShell 7 on either platform. To build it yourself instead, see [docs/build.md](docs/build.md).

This overview is also available as [Word](docs/E7-Lab-Overview.docx) and [PDF](docs/E7-Lab-Overview.pdf).

---

## The lab environment

![What the lab builds in your tenant](docs/img/lab-architecture.png)

Everything the lab creates carries the lab id (for example `bdc805`) in its name, so it's easy to recognise and the app can find and remove it later.

### Identity: Microsoft Entra ID

| Item | What it is | Why it's there |
| --- | --- | --- |
| **You, the operator** (the admin account you sign in with) | A full lab identity: Security, Billing, AI and Agent ID Administrator (time-bound through PIM), Owner of the Azure subscription, and on the lab: VM administrator sign-in, desktop access and Sentinel Contributor | The rights the later steps and the pay-as-you-go setup need, and so you can use the lab VM and Sentinel yourself, as colleagues usually do with their own admin account |
| **Lab group** `LAB-E7-<id>` | Security group holding the personas and the VM | One scope for policies, Intune enrollment and EDR onboarding |
| **8 personas** `lab-*` | Cloud-only users, each licensed for E7 | Each E7 scenario is done as the right role, not as Global Admin |
| **PIM roles** | Time-bound directory role assignments | Least privilege, and they expire on their own |
| **Temporary Access Pass** | Policy enabled for the lab group | Personas sign in with a Temporary Access Pass (valid 8 hours); no passwords to manage |
| **Intune auto-enrollment** | MDM user scope set to the lab group | Devices joined by lab users enroll in Intune automatically |

| Persona | Role | Used for |
| --- | --- | --- |
| `lab-secadmin` | Security Administrator | Defender, Perception setup, unified SecOps |
| `lab-analyst` | Security Reader | Investigations, hunting, Perception runs |
| `lab-aiadmin` | AI Administrator, Agent ID Administrator | Agent 365, agent identities, Foundry |
| `lab-compliance` | Compliance Administrator | Purview, DSPM for AI, DLP |
| `lab-endpoint` | Intune Administrator, Global Secure Access Administrator | Device management, network access |
| `lab-billing` | Billing Administrator | Pay-as-you-go billing for Purview and Perception |
| `lab-user1`, `lab-user2` | none (end users) | Sign in to the VM, run apps and local agents, sharing and DLP tests |

### Azure: resource group `rg-e7lab-<id>`

| Resource | Details | Est. monthly cost |
| --- | --- | --- |
| **Log Analytics workspace** `law-e7lab-<id>` | 30-day retention; receives Entra sign-in and audit logs | ~US$10 |
| **Microsoft Sentinel** | Turned on for the lab workspace (31-day free trial on a new workspace) | ~US$10 |
| **Azure Virtual Desktop** | Shared (pooled) host pool, AVD workspace and a Windows 11 Enterprise VM `e7lab-<id>` (4 vCPU, 16 GB). Entra-joined, no public IP, shuts down daily at 19:00. You and the lab users sign in with the Windows App. **Lab options > Desktop type**: single-session by default (one person at a time, and the Global Secure Access client is installed, so every feature works), or multi-session (up to four people at once, but without the Global Secure Access client); same size and cost | ~US$60 |
| **Azure roles** | VM login, AVD user and Sentinel roles for the personas and for you, on the resource group only | free |
| **Microsoft Foundry** `aif-e7lab-<id>` | Foundry resource and project `lab-<id>`, with a sample agent | free (no standing charge) |
| **Model deployment** gpt-5.4-mini | Global Standard, billed per token used | ~US$1 |
| **Budget alert** | E-mails you when the monthly spend reaches your budget (default US$300) | free |

Everything above is created in **the tenant and Azure subscription you pick on Connect**, for example your Diamond tenant and its subscription. Nothing is borrowed from another tenant or subscription: a brand-new tenant gets its own Log Analytics workspace and Sentinel, connected to the Defender portal as the primary workspace. Where a tenant already has its own Sentinel primary workspace or Perception billing, the app reuses it and connects the lab workspace next to it.

### Endpoint and security operations

| Where | What the lab configures |
| --- | --- |
| **Intune** | The VM enrolls on Entra join; the Defender for Endpoint connector is on; an EDR onboarding policy ("Auto from connector", created by the app) targets the lab group; the AI agent protection policy targets the lab group |
| **Defender for Endpoint** | The VM onboards through that policy and reports in |
| **Global Secure Access** | Activated in the tenant, with the Microsoft and Internet traffic forwarding profiles on. An Intune platform script installs the client on the lab desktop, which is single-session by default. If you choose a multi-session desktop, which the client does not support, the step shows as skipped |
| **Microsoft Foundry** | A Foundry resource and project in the lab resource group, a small pay-per-token model (gpt-5.4-mini), Foundry User for the lab group and you, and a sample agent with its own Entra agent identity. Agents appear in Agent 365 once a Global Administrator activates Agent 365 |
| **Defender for AI agents** | An Intune policy turns on Defender's runtime protection for AI agents on the lab devices (prompt and network inspection in audit mode, prompt evidence), and the app checks that Defender discovers local agents such as OpenClaw |
| **Defender portal** | The lab's Sentinel workspace is connected for unified security operations (primary in a new tenant; secondary if the tenant already has a primary), unified RBAC is activated, and Microsoft Perception is set up with pay-as-you-go billed to the lab subscription |

---

## How the app builds it

![The hydrate steps (earlier version, 20 steps)](docs/img/steps.png)

**Hydrate** runs 32 steps in eight stages: preflight, identity, Azure, endpoint, security operations, Global Secure Access, AI agents and Microsoft Foundry. Each step does the same three things:

1. **Inspect.** It reads the tenant first. Anything already in place, from an earlier run or set up by hand, is reused. Tenant-wide settings the lab needs (for example Temporary Access Pass for the lab group) are changed, recorded and restored on dehydrate; an object with a lab name that the lab did not create stops the step instead of being taken over. This is why the app works the same in a brand-new tenant and in one that already has configuration.
2. **Apply.** It makes only the change that is missing and records it in a local journal, with how to undo it.
3. **Verify.** It checks the change really took effect before moving on.

Most steps are fully automatic. A few depend on Microsoft or on you:

| Marker | Meaning | Steps |
| --- | --- | --- |
| ⏱ | **Waits on Microsoft.** The app checks every 30–60 s and tells you what Azure is doing | VM build (10–15 min), Intune enrollment (5–20 min) |
| ◐ | **"Do it for me."** Microsoft offers this switch only in the portal; the app opens the Defender portal in its own window, makes the change and checks it. You sign in there once | Defender ↔ Intune connection, Sentinel to Defender portal, Defender unified RBAC for Endpoints (imports Endpoint's existing roles first) |
| ✋ | **Your turn, guided.** The app shows click-by-click steps and opens the right page. It checks the result itself where an API shows it; for Perception you choose **I've done it** | Unified RBAC (only if Do it for me cannot), Microsoft Perception (review its cost in the Defender wizard before you turn on pay-as-you-go; the app does not price it), Agent 365 activation and Purview DSPM for AI policies (no Microsoft API reads either setting yet; the app adds no billing), AI agents on the VM (run an agent such as OpenClaw; last step, discovery can take hours) |

### What you see while it runs

- **One status bar** at the top: *Ready · Working · Waiting on Microsoft · Your turn · Failed · Done*, with the one button that fits.
- **A progress bar** with one segment per step, plus how long this step has taken and how long it usually takes.
- **A live activity log**, for example *"Azure is joining the VM to Entra (4 min so far). Next check in 30 s."*
- **A failed step** says why in one sentence and offers **Try again**.
- **A Windows notification** when it needs you, stops or finishes, so you can leave it in the background.

---

## How the app works

![How the app works](docs/img/app-architecture.png)

| Part | What it does |
| --- | --- |
| **Window** (React) | The pages: Labs → Connect → Readiness → Lab options → Hydrate → Lab overview → Dehydrate |
| **Engine** (Rust) | Runs the steps, polls Microsoft, applies the dependency order, streams live progress to the window |
| **Journal** (SQLite, `%LOCALAPPDATA%\E7LabHydrator`) | Every change the app made and how to undo it. Dehydrate and Save cost work from it |
| **Sign-in** | Setup creates the app's own registration in your tenant (once, with PowerShell). You then sign in in the browser with MFA as usual. Tokens live only in the engine's memory: never written to disk, never shown in the window, gone at sign-out or exit |

---

## Lab lifecycle

![Lab lifecycle](docs/img/lifecycle.png)

| Stage | What happens |
| --- | --- |
| **Connect** | Add the lab tenant, run the one-time tenant setup, sign in and pick the Azure subscription |
| **Lab options** | Region, VM size, which personas, which license, daily shutdown time, monthly budget |
| **Hydrate** | The app reads the tenant, shows the plan, asks you to confirm the monthly cost of anything billable, then builds it |
| **Use the lab** | *Lab overview* shows whether the desktop is ready, gives Temporary Access Passes (valid 8 hours) for the personas, starts and stops the VM, and opens the Windows App. Sign in there with your admin account or a persona |
| **Save cost** | Deletes the billable Azure resources and returns the licenses. Identities, policies and portal settings stay, so the next Hydrate only rebuilds what was removed |
| **Dehydrate** | Undoes everything the journal recorded, newest first. Settings the lab changed are restored; what you changed by hand after the lab set it is kept and listed |

## Verified so far

The app has run end to end in **one** tenant so far, which already had Microsoft Sentinel (a primary workspace in another subscription), Defender unified RBAC, Perception pay-as-you-go and Global Secure Access before the first run.

**Latest live run (13 December 2026, 0.3.24 and 0.3.25):**
- **Hydrate:** a full run from the command line built 28 of 32 steps with none failed. The Foundry resource hit one Microsoft error (HTTP 500) and succeeded when retried.
- **Your steps:** you finished the remaining guided steps yourself: the Defender portal connection, Purview DSPM for AI, and the AI agents on the VM. Defender discovered OpenClaw on the lab desktop.
- **Dehydrate (0.3.25, 7 minutes):** it removed everything the lab had recorded, and its final check found **nothing of the lab left that costs money**.
- **Leftover search:** a search across all earlier runs found two objects from the first lab (an Intune EDR policy and a device record). They were removed, the tenant-wide items were undone, and the app's own registration was removed. A final read-back found nothing the app had made.

The table below shows how each step has been proven:

| Step | Status |
| --- | --- |
| Lab group, personas, licenses, Temporary Access Pass, PIM roles, Intune auto-enrollment | Created by the app live. A new persona can take a few minutes to reach PIM: from 0.3.21 the app waits up to about four minutes and says so in the activity log, instead of stopping |
| Resource group, Log Analytics workspace, Entra diagnostic logs, budget alert, persona and operator Azure roles | Created by the app live |
| Microsoft Sentinel on the lab workspace | Created by the app live (new workspace in the lab subscription) |
| Shared Windows 11 desktop, Intune enrollment, Defender ↔ Intune | Created by the app live; the admin account signs in through Windows App |
| Defender for Endpoint onboarding (EDR policy) | Created by the app live by API; the VM onboarded (sensor running) |
| Your admin account's directory roles | Checked live; they were already held, so the assign path has not run live |
| Defender portal connection | Live as a **secondary** workspace (confirmed again in the 13 December run, with **Do it for me** and your sign-in); connecting as **primary** in a tenant without Sentinel has not run live |
| Defender unified RBAC | **Confirmed by you, or by Perception:** Microsoft has no API that shows whether a workload is active. From 0.3.24 the app counts it as done when Perception is already set up in the tenant, since Perception requires it. **Do it for me** reads and activates it through the Defender portal's own calls (community-documented, not yet checked live); otherwise you choose I've done it. Microsoft is turning it on in all tenants from late 2026, so new tenants mostly pass |
| Microsoft Perception | Checked live by the app (its pay-as-you-go entitlement); it was already on, so the guided setup has not been walked through in a new tenant |
| Agent 365 activation, Purview DSPM for AI policies | Checked by the app where the read is allowed (Agent 365 package catalog; audit, DLP and collection policies through read-only Exchange and Purview PowerShell), otherwise **confirmed by you**. Checked live in 0.3.20 with the app's own sign-in: the catalog read answers (Agent ID agents are listed), and audit, DLP and collection policies are all read |
| Global Secure Access activation and traffic profiles | Checked live; both were already on, so activation by the app has not run live |
| Global Secure Access client on the VM | Single-session is the default from 0.3.20; the first live rebuild of the lab VM as single-session is under way. On a multi-session desktop the step is skipped by design |
| Defender for AI agents (Intune policy) | Created by the app live |
| Microsoft Foundry resource, project, model and access | Created by the app live; agent creation with an Entra agent identity proven live through the same API. On 13 December the app created the agent itself, Entra agent identity included, and Agent 365 listed it |
| AI agents on the lab desktop (Defender discovery) | Live on 13 December: you installed OpenClaw on the VM, and the app's check found it in Defender's inventory |
| Dehydrate, the "nothing billable left" check and the leftover search | Live on 13 December with 0.3.25: every recorded object was removed with none failing, and nothing billable was left |
| Windows ARM64 and macOS installers | Built by the release workflow; not yet installed and run on those machines |

Everything is designed for a brand-new Diamond tenant, and the first run in one is the real test of the rows above that are not yet "created live".

**Known gaps (being fixed in 0.3.26):**
- **Kept tenant-wide changes.** A tenant-wide change you chose to leave as is in Dehydrate cannot yet be undone later from the app.
- **Leftover search.** The search covers only the lab that is open on this PC. It cannot yet clean up after a lab that has been forgotten or set up on another PC.
- **Removing the tenant setup.** `remove-setup` on the command line does not also forget the lab; run `forget-lab` after it.
- **Perception.** The app checks only that Perception billing is on. It does not yet set up the prerequisites or each Perception agent's permissions.

On 13 December these gaps were covered by hand with Microsoft Graph PowerShell.

Anything Microsoft only allows in a portal is listed, with exact clicks and how to check it, in the [follow-up guide](docs/follow-up-guide.md).

## When something goes wrong

**Lab overview > Save diagnostics** writes one zip to your Desktop: every step's state, the lab's activity log (each note, step change and failed Microsoft call, with times) and its settings, with no passwords or tokens. Send that instead of screenshots. The same log can be followed live with `cli log --lab <lab> --follow`. See [docs/support.md](docs/support.md).

## Command line

Everything the window does has a command, so a whole run can be driven and checked from a terminal. While the app is open, the commands go through its window (you watch them there, and "Do it for me" uses its Defender window); when it is closed they run on their own.

| Window | Command (`e7-lab-hydrator.exe cli …  --lab <lab>`) |
|---|---|
| Hydrate / Continue / Try again | `hydrate --yes` |
| Run until ready, retrying failures | `hydrate --yes --until-ready` |
| Re-check | `plan` |
| Check now / I've done it | `check --step <step>` |
| Do it for me | `portal --step <step>` |
| Lab overview / what runs now | `status` / `operation` |
| Access pass | `access-pass --alias <persona>` |
| Start VM / Stop and deallocate | `vm --action start` / `vm --action deallocate` |
| Save cost / Dehydrate | `save-cost --yes` / `dehydrate --yes` |
| Save diagnostics / activity log | `diagnostics` / `log --follow` |

The full list, one row per window action, is in [docs/cli.md](docs/cli.md).

## Safety

- **Only lab objects.** Everything is created under lab names and recorded; nothing else in the tenant is changed or deleted.
- **Drift check.** A setting is restored only if it still holds the value the lab applied.
- **No purchases.** The app never buys licenses. Pay-as-you-go is turned on only after it shows the cost and you agree in the app.
- **No passwords.** Personas use Temporary Access Passes, valid 8 hours, shown once and never stored by the app. The app clears a copied pass from the clipboard after a minute; Windows clipboard history may still keep it.

---

## For developers

Tauri v2 (Rust + React/TypeScript), for Windows x64, Windows on ARM and macOS on Apple silicon. One script prepares a machine to build it: `scripts\bootstrap-dev.ps1` on Windows, `scripts/bootstrap-dev.sh` on macOS. Full steps, including installers and releases, are in [docs/build.md](docs/build.md).

```powershell
npm run desktop          # run from source
npm test                 # UI tests
npm run test:rust        # engine tests (scripted fake Microsoft APIs)
```

The engine also runs without the window: `e7-lab-hydrator cli plan|hydrate|status|billable|remove-billable --lab <id>`.

On Windows, sign-ins and portal pages open in the Edge profile signed in to the lab tenant (detected by domain, or chosen on the Connect page / with `cli sign-in --browser-profile <name>`).

More detail: [setup](docs/setup.md) · [authentication](docs/authentication.md) · [lab plan and roadmap](docs/e7-lab-plan.md) · [installing for colleagues](docs/install-for-colleagues.md). Next recipes: Purview Data Security Posture Management and Agent 365 activation checks.

## Author

**Patrick Shim** ([patrickshim@microsoft.com](mailto:patrickshim@microsoft.com))

Copyright © 2026 Patrick Shim. Released under the [MIT License](LICENSE).
