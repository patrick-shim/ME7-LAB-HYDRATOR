# E7 Lab Hydrator

![E7 Lab Hydrator](docs/img/hero.png)

[![Release](https://img.shields.io/github/v/release/patrick-shim/ME7-LAB-HYDRATOR?label=release)](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest) ![Windows x64](https://img.shields.io/badge/Windows-x64-0f6cbd) ![Windows ARM64](https://img.shields.io/badge/Windows-ARM64-0f6cbd) ![macOS](https://img.shields.io/badge/macOS-Apple%20silicon-555555) [![License: MIT](https://img.shields.io/badge/license-MIT-236c64)](LICENSE)

E7 Lab Hydrator is a desktop app for Windows and macOS that builds a Microsoft 365 E7 lab in a test tenant you administer, and takes it down again. It creates the lab's users and roles, a managed Windows 11 desktop, a Log Analytics workspace with Microsoft Sentinel, the Defender connections, Global Secure Access, a Microsoft Foundry agent with its own Entra Agent ID, published to Teams and Microsoft 365 Copilot, and what Microsoft Perception needs. It runs 38 steps in dependency order (4 more with the MCP server lab option, 3 more with the Juice Shop lab option, 3 more with the Perception scenarios lab option, 1 more when you share the sample agent with your organization) and records every change on your computer, so that **Dehydrate** can undo it.

Designed and built by **Patrick Shim** ([patrickshim@microsoft.com](mailto:patrickshim@microsoft.com)).

**한국어 / 日本語:** the app's window is in English, Korean and Japanese. Quick start in [한국어](docs/quick-start.ko.md) and [日本語](docs/quick-start.ja.md); this page and the other guides are in English.

> [!IMPORTANT]
> **ATTENTION: you need all three of these before you start.**
> - **A Microsoft Diamond tenant or a CDX tenant**, where you are Global Administrator. Never use a production tenant: the app changes tenant-wide settings.
> - **An Azure subscription in that same tenant**, where you are Owner. The lab's desktop, logs and AI resources run there, at about US$83 a month while the lab is up.
> - **Free Microsoft 365 E7 licenses in that tenant.** The app assigns them to the lab's users. It never buys licenses. A demo tenant often gives most of them to its sample users: the app can then borrow them from the sample users you confirm, and Dehydrate gives them back (see [Not enough free licenses](#not-enough-free-licenses)).

| Area | What the app sets up |
| --- | --- |
| <img src="docs/img/brand/entra-id.svg" width="20" alt=""> **Identity** | The roles your own admin account needs, the lab group, 8 personas, E7 licenses, Temporary Access Pass and time-bound admin roles |
| <img src="docs/img/brand/intune.svg" width="20" alt=""> **Devices** | A resource group with a budget alert, a Windows 11 desktop on Azure Virtual Desktop, Intune enrollment, the Defender for Endpoint connection in Intune and EDR onboarding |
| <img src="docs/img/brand/entra-global-secure-access.svg" width="20" alt=""> **Network** | Global Secure Access, the Microsoft and Internet traffic profiles, and the client on the desktop |
| <img src="docs/img/brand/azure-information-protection.svg" width="20" alt=""> **Data** | Purview DSPM for AI policies (guided) |
| <img src="docs/img/brand/log-analytics-workspaces.svg" width="20" alt=""> **Signals** | A Log Analytics workspace, Entra sign-in and audit logs sent to it, and Microsoft Sentinel on it |
| <img src="docs/img/brand/security.svg" width="20" alt=""> **Defender** | The workspace connected to the Defender portal, and Defender unified RBAC for every workload |
| <img src="docs/img/brand/foundry-agent-service.svg" width="20" alt=""> **AI agents** | A Foundry resource, project, model and access; a sample agent with its own Entra Agent ID, published to Teams and Microsoft 365 Copilot, that you can chat with on Lab overview; Agent 365 (guided); optionally a weather MCP server behind Azure AI Gateway; Defender protection for AI agents; Claude Desktop and OpenClaw on the desktop (on for new labs); a check that Defender sees the AI agents on the desktop |
| ✦ **Perception** | A check of Perception's prerequisites, its setup wizard (guided: you turn on its pay-as-you-go billing there), the access its agents need beyond that setup, a final readiness check, and optionally OWASP Juice Shop as the target of its Web App Pen Test Agent, and Perception scenarios: test alerts and Azure resources set up wrong on purpose, so its playbooks have something to work on ([details](#microsoft-perception)) |
| <img src="docs/img/brand/microsoft-sentinel.svg" width="20" alt=""> **iSOC** | No steps of its own. Once Signals, Defender and Perception are done, incidents, hunting, Sentinel and Perception work together in the Defender portal |

| | |
| --- | --- |
| **Steps** | 38, in eight stages, 4 more with the MCP server lab option (3 by API, 1 guided), 3 more with the Juice Shop lab option (2 by API, 1 where you add DNS records), 3 more by API with the Perception scenarios lab option and 1 more (guided) when you share the sample agent with your organization. Of the 38, 30 run by API, 2 wait on Azure and Intune, 2 run in the app's own Defender portal window (**Do it for me**), and 4 are guided: you make the change in a Microsoft portal and the app checks it where Microsoft allows a read |
| **Time** | About 35 minutes of unattended build in a live run, most of it Azure building the VM and Intune enrolling it, then a few minutes for the guided steps |
| **Azure cost** | About **US$83 a month** while the lab exists (the app's estimate, shown before you start). E7 licenses and Perception's pay-as-you-go usage are not included. The app never buys licenses |
| **Removal** | **Save cost** deletes only the billable Azure resources. **Dehydrate** undoes everything the app recorded, asks about each tenant-wide change, and then reads the tenant back to check that nothing the lab created still bills |
| **Platforms** | Windows x64, Windows on ARM and macOS on Apple silicon. The app talks only to the hosts listed under **No telemetry** below: Microsoft sign-in and APIs, GitHub, the PowerShell Gallery or your PC's own module feed, and public DNS resolvers |
| **Languages** | The window in English, Korean or Japanese. The Windows installer asks on its first screen; the language list at the bottom of the sidebar changes it at any time. Until you choose, the window follows the computer's language. The command line, the logs and Microsoft's own messages stay in English |

![What the app covers across Microsoft 365 E7](docs/img/coverage.png)

*Each area of the lab, the steps that build it, and how each one runs.*

---

## Download and install

Get the installer for your computer from the **[latest release](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest)** (this link always opens the newest one). What changed is in its [release notes](docs/releases/1.0.31.md).

| Your computer | Download (always the newest version) |
| --- | --- |
| Windows (Intel, AMD or ARM) | [E7-Lab-Hydrator-windows-setup.exe](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-windows-setup.exe): installs the version for your PC's chip by itself |
| Mac with Apple silicon | [E7-Lab-Hydrator-macos-apple-silicon.dmg](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-macos-apple-silicon.dmg) |

Each release also carries the same files with the version in their names, installers for one Windows chip only ([Intel or AMD](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-windows-x64-setup.exe), [ARM](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-windows-arm64-setup.exe)), and `SHA256SUMS` to check a download.

**On Windows** the installer is not code-signed yet (the project has applied to [SignPath Foundation](https://signpath.org) for signing; see Code signing policy below). One installer covers Intel, AMD and ARM PCs: it checks the PC's processor and installs the matching version, for your user only. Its first screen asks for a language (English, 한국어 or 日本語, starting on the one Windows uses): the installer's pages and the app's window then use it. Updates and quiet installs skip that screen and keep your choice. Nothing that is missing on the PC stops the install part-way. After copying the app it shows **Getting your PC ready**, one row each, with a live tick, cross or amber note: WebView2, which draws the app's window and is the only one the app needs (Windows 11 has it; Microsoft's WebView2 installer comes inside the setup and adds it where it is missing), then the optional PowerShell 7 and two PowerShell modules. Whatever is missing is installed, checked afterwards (PowerShell 7 must start, each module must load) and tried up to three times; **Retry** and **Open the log** are on the page. The modules come from the package feed your PC is set up with, your organisation's own feed first and the public PowerShell Gallery only when there is no other; the app works without them. Windows asks for administrator approval for PowerShell 7 only, which is installed only when it is missing or older than 7.2, and a declined prompt is not asked again. After a minute **Next** works while the check carries on in the background, and after 25 minutes the page stops waiting (an administrator prompt may be waiting behind another window): the app checks again when it starts. If WebView2 could not be added, the last page says how to get it and does not start the app. The installer writes what it found and did to `install.log` in `%LOCALAPPDATA%\E7LabHydrator\logs`.

**First run on Windows.** Until the installer is code-signed, Edge and Windows each warn about it once. To get past both:

![Four steps to open the Windows installer: in Edge's downloads choose Keep, then Keep anyway; in Windows protected your PC choose More info, then Run anyway](docs/img/install/windows-first-run.png)

1. In Edge's downloads, point at the file and choose **…** (More actions), then **Keep**.
2. In **Make sure you trust E7-Lab-Hydrator-windows-setup.exe before you open it**, open the arrow next to **Delete** and choose **Keep anyway**. Older versions of Edge show **Show more → Keep anyway** instead.
3. Open the installer. When **Windows protected your PC** appears, choose **More info**.
4. Check that the app is **E7-Lab-Hydrator-windows-setup.exe**, then choose **Run anyway**.

No **Keep anyway** in Edge, or no **Run anyway** in Windows (only **Don't run**)? Then a policy on this PC blocks unsigned downloads (SmartScreen set so that its warnings cannot be bypassed, or Smart App Control), and there is no way past it on that PC: ask IT to allow the installer, or use another computer. A PC in Windows S mode runs only apps from the Microsoft Store, so it cannot run this installer at all; switching out of S mode is free but cannot be undone (Settings, under Activation).

**On a Mac.** The app is not yet signed with an Apple Developer ID or notarized by Apple. Your browser marks every file it downloads as "downloaded from the internet", and macOS blocks a marked app that Apple has not notarized. So step 2 below is required on every Mac, once per download:

![Two steps on a Mac: drag E7 Lab Hydrator onto Applications in the disk image window, then in Terminal run xattr -cr "/Applications/E7 Lab Hydrator.app"](docs/img/install/mac-first-run.png)

1. Open the `.dmg`. Its window shows the app and the Applications folder side by side: drag **E7 Lab Hydrator** onto **Applications**.
2. Open **Terminal** (Applications > Utilities) and run this line once:

   ```
   xattr -cr "/Applications/E7 Lab Hydrator.app"
   ```

   (If you put the app in Applications in your home folder, use `~/Applications/"E7 Lab Hydrator.app"` as the path.) It removes the download mark from the app. Nothing is printed when it works: the next prompt simply appears. Then open the app. Without Terminal: open the app once, then choose **System Settings > Privacy & Security > Open Anyway**.
3. On first start the app checks this Mac: the way through to Microsoft, and the optional PowerShell 7 and two PowerShell modules, which the app uses only to read the Purview settings itself (without PowerShell 7 you confirm that step in the portal; tenant setup and the lab do not need it). It opens **Get this computer ready** by itself only when something required is missing. To add PowerShell 7, open **This computer** at the bottom of the sidebar and choose **Fix everything**: macOS asks for your password to install Microsoft's PowerShell 7 package (the app checks that Microsoft signed it and Apple notarized it first). Installing it needs an administrator account on the Mac: on a standard account the app says so, and your IT team installs PowerShell 7 instead (for example from Self Service or Company Portal).

**Or install with one Terminal line** instead of the `.dmg`, with no `xattr` step: it downloads the newest release, checks it against the release's `SHA256SUMS` and its signature, and puts the app in Applications (in the Applications folder in your home folder when your account may not write to /Applications, so updates need no password). Run it again later to reinstall the newest version.

```
curl -fsSL https://raw.githubusercontent.com/patrick-shim/ME7-LAB-HYDRATOR/main/scripts/install-mac.sh | bash
```

If macOS says the app "is damaged", choose **Cancel** (not Move to Trash) and run the Terminal line in step 2. Step by step: [install guide](docs/install-for-colleagues.md#on-a-mac). To build it yourself instead, see [docs/build.md](docs/build.md).

**This computer**, at the bottom of the sidebar, shows whether this computer reaches Microsoft's sign-in, Microsoft Graph and Azure Resource Manager (required), the PowerShell Gallery (optional, for module installs) and GitHub (optional, for updates), and whether the optional extras are there: PowerShell 7 and the modules Microsoft.Graph.Authentication and ExchangeOnlineManagement. A network row counts only the service's own answer: when a proxy or firewall answers in its place (a block page, or a request for a proxy sign-in), the row says so and names the address to ask IT to allow. **Get this computer ready** shows each as a row, and **Fix everything** adds what is missing. On Windows it leaves PowerShell 7 out: it is optional there (the app reads Purview with Windows PowerShell, built into Windows) and its install asks for administrator approval, so the row's own **Install** button adds it. The check opens by itself at start only when something required is missing, and **Hide** lets it carry on in the background. If your organisation's PowerShell policy blocks the app's scripts (AllSigned, or Constrained Language mode from WDAC or AppLocker), a **PowerShell scripts allowed** row says so: only the optional Purview check is affected, and you confirm that step in the portal instead. When this computer gets its proxy from an auto-configuration (PAC) script, which the app cannot use, the network rows say so: set the `HTTPS_PROXY` environment variable to the proxy's address and start the app again.

**Updates install themselves.** From 0.3.33 on, the app checks this repository's latest published release each time it starts. When a newer version is out and no lab run is going on, it downloads it, checks that it is signed with the project's update key, installs it and restarts, then shows what changed. Your labs, sign-ins and logs stay as they are. A download that fails or is cut off installs nothing, and the app keeps working. From 1.0.13 on, the app tries again 30 seconds, 2 minutes and 5 minutes later while it stays open (a try that finds the update says so and waits for **Check for updates** or the next start, so the app never restarts in the middle of your work), gives a slow link up to 30 minutes for the download as long as data keeps arriving, and offers **Download the newest version** when it cannot update by itself. It needs github.com and its download host reachable, and uses the computer's proxy settings (not proxy auto-configuration scripts). Automatic updates are on by default. 1.0.19 turns them on once on every computer where they were off, and says so under **Install updates automatically**; turn them off there again (or with `cli update --auto off`) and they stay off. From 1.0.19 on, an app left open also looks for a newer version every 6 hours and says when one is ready; it installs at the next start, or at once with **Check for updates**. **Check for updates** checks at once. Versions before 0.3.33 update once by hand.

This overview is also available as [Word](docs/E7-Lab-Overview.docx) and [PDF](docs/E7-Lab-Overview.pdf).

---

## Run a lab, step by step

The app is one path of seven pages: **Labs → Connect → Readiness → Lab options → Hydrate → Lab overview → Dehydrate**. Readiness is optional.

![The app's pages, and the Hydrate page during a run](docs/img/ux.png)

*The seven pages, and the Hydrate page as you see it during a run.*

### 1. Add the lab tenant

1. On **Labs**, enter the lab tenant's ID or one of its verified domains (for example `contoso-lab.onmicrosoft.com`). Use the lab tenant, not your employee home tenant.
2. Choose **Add lab**. The app saves the lab on this computer under a six-character lab id, for example `l4bfe4`. Every object the lab creates carries this id in its name, its tag or its marker. If the tenant already has a lab from another of your computers, this computer continues that lab after you sign in: see [One lab from several computers](#one-lab-from-several-computers).

### 2. Connect

1. **Set up this tenant (once per tenant).** Choose **Set up tenant**. A Microsoft sign-in opens: sign in as a Global Administrator of the lab tenant (**Cancel** stops it; nothing changes before the sign-in finishes). Setup creates an app registration tagged `e7-lab-hydrator` and grants its permissions for your account only (delegated consent for you, not for every user). An existing registration with that tag is reused only if you are its only owner, or nobody owns it and no other account has consented to it (setup before 1.0.30 left its registrations without an owner; reusing one makes you its owner), and it has no secrets, certificates, federated credentials or redirect addresses other than `http://localhost`. When the lab's own registration has been changed that way (a co-owner or a secret was added), **Set up this tenant again** stops and says what to undo, instead of making a second registration. To use a registration you already have, choose **Advanced: use an app registration an admin already made**, enter its client ID and choose **Use this app**; tenant setup never changes or grants consent to a registration it did not create, so give that one its permissions and consent yourself (see [setup](docs/setup.md)).
2. **Sign in.** Choose where sign-ins and portal pages open (**Open sign-ins and portals in**): the Edge profile signed in to the lab tenant, an **Edge InPrivate window** (nothing saved; use it on a shared or work computer), or the default browser. Then choose **Sign in with Microsoft** and complete the sign-in with MFA as usual. If the tenant asks for extra verification for Azure, Foundry or Exchange Online, the browser opens for it when you list subscriptions or start a run, never in the middle of a run; **Stop** ends a run's sign-in that you do not finish. The app keeps the sign-in on this computer (Windows Credential Manager or the macOS Keychain), so it signs in by itself when you restart or update it; **Sign out** forgets it. **Sign in again** next to your account picks up a role you just activated in PIM, or another account of the tenant. While a run waits for a sign-in in the browser, a banner says so; **Cancel sign-in** stops waiting. If the tenant already has a lab made on another of your computers, the app continues that lab here and says so on this page.
3. **Choose the Azure subscription** that pays for the VM, the logs and Foundry. You need Owner on it. If you are not Owner, the first Hydrate step tries to assign it to you, and stops with the steps for a subscription Owner if Azure refuses.

After an update that needs new permissions (1.0.4 and 1.0.29 did), Connect, Hydrate and Lab overview say which permission is missing and what it is for, and **Set up this tenant again** on Connect becomes the main button. Choose it once: it adds the permissions and keeps everything the lab built. The window's sign-in then uses the new permissions; if setup had to make a new registration, the window signs you out and asks you to sign in again on Connect.

### 3. Readiness (optional)

**Run readiness scan** reads the tenant and the subscription and changes nothing: the licenses the scenarios need (Entra ID P1 or P2, Intune, Defender for Endpoint, Entra Internet Access, Agent 365 and others), your roles, the Intune, Defender and Global Secure Access connections, the subscription and its role assignments, and Sentinel.

### 4. Lab options

| Option | Default | What it changes |
| --- | --- | --- |
| Personas | All 8 | Which test accounts the app creates (see [Identity](#identity)) |
| License for personas | The tenant's E7 license; without one, an E5 suite; without either, an Agent 365 add-on | The license each persona gets. **Don't assign licenses** skips licensing. Lab Billing Admin gets none: its role works without one. When too few are free, the box below the list names the sample users the app can borrow from, with one checkbox to confirm (see [Not enough free licenses](#not-enough-free-licenses)) |
| Test VM | On | Off skips the desktop, the wait for Intune enrollment, the Global Secure Access client and the check for AI agents on the desktop |
| Azure region | `eastus2` | Where the resource group and its resources are created. Before the first build, the plan checks that the region offers a 4-vCPU size to your subscription and has 4 free cores, and says so if it does not |
| VM size | `Standard_D4s_v5` (4 vCPU, 16 GB) | If the region does not offer that size to your subscription, or the subscription has too few free cores for it, the app picks an equivalent 4-vCPU size that fits |
| Desktop type | Single-session | Single-session: one person at a time, and the Global Secure Access client runs. Multi-session: up to four people at once, and the client step is skipped because the client does not support multi-session. Changing it on a built lab rebuilds the VM on the next Hydrate |
| Daily shutdown | 19:00, in your computer's time zone (when the app does not recognise it, you choose one) | An Azure schedule that shuts the VM down every day at that time. Changing it on a built lab updates only the schedule on the next Hydrate. A VM switched off by it counts as built: Hydrate does not rebuild it, and starts it only when a step needs it running (Intune enrollment, the AI agents check) |
| Monthly budget alert | US$300 | An Azure budget on the lab resource group that emails you at 50, 80 and 100 percent. It notifies; it does not stop spending |
| Install Claude Desktop and OpenClaw on the VM | On for new labs (off for labs saved before 1.0.18) | Intune installs both on the VM for every user and starts them at sign-in, so Defender has AI agents to discover; the app installs them itself with Azure Run Command if Intune is slow. See the step **Install Claude Desktop and OpenClaw on the lab VM** under [AI agents](#ai-agents). From the command line: `options --agents on` or `off` |
| MCP server behind Azure AI Gateway | Off | On adds four steps: a weather MCP server, its publication through Azure AI Gateway, the weather tool for the lab agent, and the Agent 365 connection to the gateway (guided). See [MCP server behind Azure AI Gateway](#mcp-server-behind-azure-ai-gateway-lab-option). From the command line: `options --mcp on` |
| Share the sample agent with your organization | Off | Off: Hydrate publishes the lab's Foundry agent to Teams and Microsoft 365 Copilot only for you, with no approval. On: it publishes it for everyone in the tenant and adds a guided step where you approve it in the Microsoft 365 admin center (**Agents > Requests**). From the command line: `options --agent-share org` or `me` |
| OWASP Juice Shop for Perception's pen test | Off | On adds three steps under Security operations: Juice Shop (about US$12 a month) in its home, a Container Apps environment outside the lab that is kept for next time so its address stays the same, the DNS records you add for your own host name, and Azure's free certificate for it. **Your domain** and **Host name** (both optional, such as `contoso.com` and `juice`) name the host Perception tests; empty, Juice Shop answers only at its Azure address. **Perception token** (optional) lets the app check Perception's TXT record. See [OWASP Juice Shop for Perception's pen test](#owasp-juice-shop-for-perceptions-pen-test-lab-option). From the command line: `options --juice on --juice-domain contoso.com --juice-host juice` |
| Perception scenarios | Off | On adds three steps: a small scenario in its own resource group `rg-e7lab-<id>-scenario` (about US$39 a month, up to about US$129 where no small server size is open to the subscription) with Azure resources set up wrong on purpose, within what the subscription's Azure Policy allows, Defender CSPM and Defender for Key Vault on the subscription (they bill for every server, storage account, database and key vault in it), and test alerts for Perception to work on. The **Perception scenarios** page then lists Perception's playbooks with what to give each one. See [Perception scenarios](#perception-scenarios-lab-option). From the command line: `options --scenarios on` |

Choose **Save and review the plan**.

#### Not enough free licenses

A CDX or Diamond demo tenant gives most of its E5 or E7 licenses to its sample users (Adele Vance, Megan Bowen and the others), so a new lab often finds too few free. The app then offers to borrow them:

1. Lab options (under **License for personas**), and the **Assign E7 licenses to personas** step on Hydrate while it is Blocked, show how many licenses are free, how many lab users need one, and the sample users the app would borrow from. Accounts whose sign-in is blocked come first, since nobody uses them. **Choose other users** picks different ones.
2. The app never borrows from you, from anyone who holds an admin role (active or eligible, also through a group), from a guest, an agent, any lab's user, or a license a group gives (removing that would free nothing).
3. Nothing is borrowed until you confirm: tick **Yes, borrow these licenses for the lab** in Lab options, or use the box that appears under the **Licenses** step when it is blocked. The box is headed "Borrow N license(s) from sample users" and has a button, **Borrow this license** or **Borrow these N licenses**. Hydrate then takes a license from a confirmed user only when Microsoft answers that no seat is free, and records each one.
4. While the lab has a sample user's license, that user's mailbox and OneDrive stop working. Microsoft deletes a mailbox about 30 days after its license is removed, so dehydrate within 30 days if their demo mail matters to you.
5. Dehydrate gives each license back once the lab's users are deleted, with the same service plans turned off as before. The result lists **Gave back: …** for each. If no seat is free by then (someone took it meanwhile), it is listed as **Left as is** with what to do. A license borrowed on another computer is on the lab's list in the tenant, so Dehydrate on any computer gives it back.

From the command line: `licenses --lenders` shows the same, and `options --borrow auto` confirms the users it suggests (`--borrow <id,id>` names them, `--borrow none` takes the confirmation back).

### 5. Hydrate

1. The app reads the tenant and lists each step as **Done** (already in place), a change it will make, or **Blocked** with the reason. The list shows the monthly cost of what it will build.
2. Read **What hydrating changes**, under the status bar. Before anything is created it shows, from that tenant read and your Lab options:
   - a count of what the run adds for the lab (**+**), the tenant settings it changes (**~**), the portal tasks it leaves to you (**◆**), and that it deletes nothing that was there before;
   - the **Microsoft 365 tenant** and the **Azure subscription** side by side, each with a bar of what is in place now and after the run, and the list of changes (a step that cannot start yet is marked **!** with its reason; what is already there and what Lab options turned off are folded under one line);
   - the monthly Azure charges the run starts, how long it usually takes, and the Lab options it follows.
   Choose a line to jump to its step. Continuing a lab built before shows only what is left, with the list folded. On the command line, `plan` prints the same counts as `CHANGES` lines after the plan.
3. Choose **Hydrate lab**. A dialog lists the monthly Azure cost of each step it will build; choose **Start** to agree, or **Cancel**. On the command line, `hydrate --yes` is that agreement.
4. Watch the status bar. It says what is happening now: **Working**, **Waiting on Microsoft** (with what Azure or Intune is doing and when it checks next), **Your turn**, **Stopped at** a step, or **Your lab is ready**. The progress bar has one segment per step, and the live log shows every action, wait and Microsoft error.
5. When it says **Your turn**, open the step. It shows the portal page and the exact clicks. Make the change, then choose **Check now** (the app reads it back) or, where Microsoft offers no way to read it, **I've done it**. On the two Defender portal steps, choose **Do it for me**: the app opens the Defender portal in its own window, checks that it is your lab tenant, makes the change and verifies it. You sign in to that window once.
6. If a step fails, it says why. Fix the cause, then choose **Continue hydrating**: it checks the step again and carries on with the rest. A step **Blocked** by something only you can fix (a missing role or license) is not a failure: the run builds every step that does not need it, the status bar then shows **Blocked** and the step with its reason, and the notification says **Your turn**. Fix it, choose **Re-check**, then **Continue hydrating** to build it and the steps that wait for it. **Stop** ends the run after the change under way, never in the middle of one, and **Continue hydrating** picks up from there.

The app sends a desktop notification when it needs you, stops or finishes, so you can leave it in the background.

Running Hydrate again is safe: every step reads the tenant first and makes only the change that is missing.

### 6. Use the lab

On **Lab overview**:

- **Desktop.** See whether the VM is running and available, **Start the VM** or **Stop the VM (stops compute charges)** (a stopped, deallocated VM is not billed for compute; shutting down from inside Windows does not stop the charges, and the card then says the VM is still allocated and keeps **Stop the VM** available; while Save cost or Dehydrate deletes the VM, the card says it is being deleted), and open the Windows App (web). Sign in to the Windows App as a persona and choose the **E7 lab `<id>`** desktop. On a single-session desktop, sign out (not just disconnect) so that the next person can connect.
- **Access passes.** Choose **Access pass** next to a persona to issue a Temporary Access Pass, valid for 8 hours and usable more than once, unless the tenant's pass policy allows only shorter or one-time passes, which the app then follows. It is shown once and never stored. A copied pass is cleared from the clipboard after a minute if the clipboard still holds it, also while the app is in the background, and at once when the app closes. Windows clipboard history and cloud clipboard, and Mac clipboard managers that honour the request, are asked not to keep a copy; a Mac clipboard manager that ignores it may keep one. The command line `access-pass --alias <persona> --copy` does the same (see [Command line](docs/cli.md)).
- **Try the sample agent.** A chat box for the lab's Foundry agent `e7lab-<id>-helpdesk`, an IT helpdesk on gpt-5.4-mini. With the MCP server option, ask it about the weather: under its answer the app shows the weather tool it called through Azure AI Gateway, with what the tool was asked and answered (or why the call failed). **New conversation** starts over. Each message uses a fraction of a cent of model tokens. The same agent is in Microsoft 365 Copilot (**Agents**) and Teams (**Apps**) once Hydrate has published it; the card has buttons for both. From the command line: `agent-chat --message "<text>"`.
- **Perception cost this month.** **Check Perception cost** reads Cost Management in the resource group where Perception pay-as-you-go bills, and shows Perception's charges this month apart from anything else billed to that resource group, with a button to the resource group's Cost analysis. The Defender portal's Cost & usage page reads the billing account, which Microsoft's internal billing accounts refuse ("Requests made at the billing account scope are not supported for MS Internal accounts"); the resource group can be read with Reader or Cost Management Reader on it. Cost Management is 8 to 24 hours behind. It only reads. From the command line: `perception-cost`.
- **Perception scenarios** (its own page, with the Perception scenarios option). **What this lab gives Perception**: a tree of what the scenario built (each resource by name, with what it sets up wrong under it: there to find, fixed, or not set up here and why), the Defender for Cloud plans, the signals sent and what other lab steps give, with the playbooks that work on each part; or the same by playbook, each with the Perception agents it runs. Choosing a playbook opens its row below. Then Perception's 13 playbooks, ready ones first, each with what it asks for, its agents and what to give it from this lab, with **Copy**; **Send the signals again** before a demo, **Check the alerts**, which asks Defender which alerts the last set raised so far (endpoint test, sample alerts, reported phish), **Reset the scenario** after someone fixed it, and advanced hunting queries that show the alerts arriving. See [Perception scenarios](#perception-scenarios-lab-option).
- **Save diagnostics** writes one zip: to your Desktop on Windows, and on a Mac to the `diagnostics` folder in the app's data folder (`~/Library/Application Support/E7LabHydrator/diagnostics`). The window then says where it saved it ("Saved to <path>"). It holds every step's state, the lab's activity log and its settings, with passwords and tokens removed.

### 7. Save cost or Dehydrate

- **Save cost** deletes the billable Azure resources the app recorded: the VM and desktop, Sentinel, the Entra log export, the workspace, the budget, the Foundry resources, the weather MCP server and its AI Gateway, the Perception scenario's resource group and its Defender plans, Juice Shop (when those options are on; its home and certificate stay, at no cost, so it comes back at the same address) and the resource group. With the box ticked (the default) it also takes the licenses back from the personas. Identities, policies and portal settings stay, so the next Hydrate rebuilds only what was removed.
- **Dehydrate** undoes everything the app recorded. See [Dehydrate: what it removes and what it asks](#dehydrate-what-it-removes-and-what-it-asks).

![Lab lifecycle](docs/img/lifecycle.png)

*From connecting a tenant to taking the lab down again.*

### One lab from several computers

A tenant holds one lab. You can run it from any of your computers, for example a PC and a Mac, and each one continues the same lab.

- **A second computer continues the lab.** Add the same tenant on the other computer, set it up and sign in. After sign-in the app looks for the tenant's lab: the lab the personas belong to (their `employeeType` marker), else the oldest lab group `LAB-E7-<id>` with the app's description. When that lab is not the one saved on this computer, this computer takes over its lab id, its lab options and its subscription, and the Connect page says so. The Labs page then shows **Continued from** with the other computer's name.
- **What the lab built is reused, not blocked.** Hydrate records the lab group, the personas, the resource group, the Entra log setting, the lab's Intune policies and script, your subscription Owner and the Perception agents' Azure roles that carry this lab's marker as this lab's own, and builds on them. An object with the same name but without the marker still stops the step. A persona that belongs to another lab stops the step and names that lab.
- **One computer at a time.** While a computer hydrates, dehydrates or saves cost, it marks the lab group with an open extension (`com.e7labhydrator.lab`) that holds the computer's name and what runs. Another computer that starts a run meanwhile is told what runs where, and waits. A mark not refreshed for 15 minutes (the computer closed or lost its network) no longer holds the lab. If another computer took the lab over while this one slept, this one stops its run at the next step and says so, and never clears the other computer's mark. Hydrate also refuses to build a second lab when the tenant already has another lab, and says what to do: **Sign in again** on Connect continues that lab here (after you dehydrate this computer's lab, if it already has Azure resources), or **Other labs in this tenant** removes a lab no longer used. The same extension keeps the lab options and the subscription of the last run.
- **Dehydrate from any computer.** Dehydrate removes what this computer recorded, then everything else that carries the lab's marker: the resource group, the lab group, the personas, the lab's Intune scripts and policies, the VM's device records (also of a VM rebuilt under another name) and the Entra log setting. Before it asks what to undo, Dehydrate here also records the grants this lab gave from another computer, so it offers **Undo** or **Leave as is** for them as for its own, each with what Undo removes: your subscription Owner and the Perception agents' Azure roles (found by their lab-made names), and your directory roles and the Perception agents' Graph permissions and Entra roles. Microsoft cannot be searched for those last ones, so each computer keeps a short list of the ones it gave on the lab group, in a second open extension (`com.e7labhydrator.grants`), at the start of every run and at the end of every Hydrate. The list only says where to look: a directory role is recorded only if it is one the lab gives and its PIM request carries the lab's note (`E7 lab <id> operator`), and an agent's grant only if a Perception agent holds it and it is one the lab gives that agent. A grant that cannot be checked makes the result **Not confirmed clean**. One whose check failed is checked again by the next Dehydrate on this computer, also after the lab group is gone; if the list itself could not be read before the group was removed, every later Dehydrate on this computer says so until you build the lab again, or until you have looked in Entra yourself and choose **I've checked these** on that line (command line: `grants-checked`). A computer that gave them with an earlier version adds them the next time it runs Hydrate, Dehydrate, Remove leftovers or Save cost with 1.0.10 or later. Other tenant-wide settings changed from another computer (the policy and enrollment settings) are on that computer's record: undo them there, or leave them.
- **A computer that started its own lab.** Before 1.0.6 each computer could start its own lab in the same tenant. If this computer's own lab has nothing that costs money, sign-in moves what it recorded onto the tenant's lab, so Dehydrate removes that too. If it still has Azure resources, this computer stays on its own lab and the app asks you to dehydrate it first, so two labs never bill at once.
- **Forget** on the Labs page removes the lab from this computer only: its saved settings and the sign-in kept on this computer. Nothing in the tenant changes. If the lab still has something in the tenant, the question says how many changes stay there and what they cost a month, and the button reads **Forget anyway**. This computer keeps its record of the lab, so adding the tenant again and signing in continues it. Forget is refused only while the lab runs.

---

## What each step does

![The Hydrate steps, in eight stages](docs/img/steps.png)

*The steps in eight stages, and how each one runs. The picture is an overview: it does not promise to list every step. Lab options add more: the MCP server option adds steps under AI agents, the Juice Shop option adds steps under Security operations, the Perception scenarios option adds steps under Perception scenarios, and sharing the sample agent with your organization adds one more under AI agents.*

Every step runs the same loop:

![How Hydrate runs each step](docs/img/hydrate-flow.png)

*Inspect, apply only what is missing, record, verify.*

1. **Inspect.** The step reads the tenant. Anything already in place, from an earlier run or set up by hand, is reused. An object with the lab's name that this lab did not create stops the step with the reason, instead of being taken over.
2. **Apply.** It makes only the change that is missing.
3. **Record.** It writes the change to the journal on your computer, with exactly how to undo it. A create is recorded before the call, so a crash between the two cannot leave an object that nothing undoes.
4. **Verify.** It reads the change back before moving on.

How a step runs:

| | What happens | Steps |
| --- | --- | --- |
| **Automatic** | The app does it end to end through Microsoft's APIs | 30, 3 more with the MCP server option, 2 more with the Juice Shop option and 3 more with the Perception scenarios option |
| **Waits on Microsoft** | The app starts the work, then checks on Azure or Intune and says what it is waiting for and when it checks next | The VM build (checked every 30 seconds, for up to 50 minutes) and Intune enrollment (checked every 60 seconds, for up to 30 minutes) |
| **Do it for me** | Microsoft offers the switch only in its portal. The app opens the Defender portal in its own window, checks that it is your lab tenant, makes the change and verifies it. You can also make the change yourself, following the clicks the step shows | Workspace in the Defender portal, unified RBAC |
| **Guided** | You make the change in a Microsoft portal, following the clicks the step shows. The app reads the result where Microsoft allows it; otherwise you confirm with **I've done it** | Perception setup, Agent 365, the Agent 365 connection to Azure AI Gateway (MCP option), approving the sample agent for your organization (when you share it), Purview DSPM for AI, AI agents on the desktop, and Juice Shop's DNS records (Juice Shop option; you add them at your DNS provider, the app reads them back) |

An automatic step can also stop with **Your turn** when Microsoft refuses the change to the app, for example when a Defender portal switch is off or your account lacks a role. The step then names the page and the click.

### Preflight

| Step | How | What it does |
| --- | --- | --- |
| Check your admin role and Azure subscription | Automatic, reads only | Runs first and changes nothing. Hydrate does not go on while it finds one of these: your account is not an active Global Administrator (when Privileged Identity Management lists the role for you, it says how to activate it); the lab subscription is switched off (Disabled, for example when a Visual Studio subscription's monthly credit is used up), gone, or out of your reach; or you may not give roles on it (it says how to activate an eligible Owner role, or how a Global Administrator can allow it under **Access management for Azure resources**). Notes that do not stop Hydrate: a Global Administrator activation that ends within two hours, a subscription with an overdue payment, and Conditional Access policies for all users that block sign-in or need a managed device or a particular sign-in method, which keep the lab users off this computer (it names the lab group to exclude; the app does not change your policies). A read that fails is a note too. Choose **Re-check** after fixing it |
| Give your admin account the roles the lab needs | Automatic | Assigns Billing Administrator, Security Administrator, AI Administrator and Agent ID Administrator to your account as active PIM assignments (the longest the tenant's PIM policy allows, up to 365 days), and Owner on the lab subscription. Roles you already hold are left alone. Perception, Purview and agent identity setup check for these roles by name, even for a Global Administrator |

### Identity

| Step | How | What it does |
| --- | --- | --- |
| Create the lab security group | Automatic | Creates the security group `LAB-E7-<id>`, with a description that marks it as this lab's |
| Create lab personas | Automatic | Creates the selected personas as `lab-<role>@<your default domain>` with a random password nobody sees, marks each one as this lab's (`employeeType` = `E7 Lab <id>`) and adds it to the lab group. A persona whose sign-in is turned off is named with where to turn it on; the app leaves it as it is |
| Assign E7 licenses to personas | Automatic | Assigns the license you chose to each persona that needs one (Lab Billing Admin does not), Lab User 1 and 2 first. When too few are free, it borrows them only from the sample users you confirmed and records each one, so Dehydrate gives it back. Until you confirm, the step is Blocked and shows who could lend one. Skipped when you chose not to assign licenses |
| Allow Temporary Access Pass for the lab group | Automatic | Turns on the Temporary Access Pass sign-in method for the lab group, keeping any other groups it already covers |
| Grant time-bound admin roles (PIM) | Automatic | Gives each persona its Entra roles as 30-day active PIM assignments (shorter if the tenant's PIM policy requires it; the step reports the shortest it used) |
| Let lab devices enroll in Intune automatically | Automatic | Adds the lab group to Intune automatic enrollment, so the VM enrolls when it joins Entra. If the tenant already enrolls all users, it is left as it is |

| Persona | Entra role | Azure role on the lab resource group | Used for |
| --- | --- | --- | --- |
| `lab-secadmin` | Security Administrator | Microsoft Sentinel Contributor | Perception setup, Defender, security operations |
| `lab-analyst` | Security Reader | Microsoft Sentinel Responder | Investigations, Perception run and view |
| `lab-aiadmin` | AI Administrator, Agent ID Administrator | none | Agent 365, agent identities, Foundry |
| `lab-compliance` | Compliance Administrator | none | Purview, DSPM for AI, DLP |
| `lab-endpoint` | Intune Administrator, Global Secure Access Administrator | Virtual Machine Administrator Login, Desktop Virtualization User | Intune, Global Secure Access, VM administration |
| `lab-billing` | Billing Administrator | Contributor | Purview and Perception pay-as-you-go |
| `lab-user1`, `lab-user2` | none (end users) | Virtual Machine User Login, Desktop Virtualization User | Signing in to the desktop, running local AI agents, sharing and DLP tests |

### Azure

| Step | How | What it does |
| --- | --- | --- |
| Create the lab resource group | Automatic | Creates `rg-e7lab-<id>` in the region you chose, tagged `e7lab=<id>` |
| Create the Log Analytics workspace | Automatic | Creates `law-e7lab-<id>` with 30-day retention |
| Send Entra ID logs to the workspace | Automatic | Sends Entra audit logs and interactive, non-interactive and service principal sign-in logs to the workspace |
| Set a monthly budget alert | Automatic | Creates a budget on the resource group that emails you at 50, 80 and 100 percent of the amount you set |
| Grant Azure roles on the lab resource group | Automatic | Gives each persona the Azure roles in the table above, and your account Virtual Machine Administrator Login, Desktop Virtualization User and Microsoft Sentinel Contributor, all scoped to the lab resource group |

### Endpoint

| Step | How | What it does |
| --- | --- | --- |
| Build the Entra-joined Windows 11 VM | Waits on Microsoft | Deploys an Azure Virtual Desktop host pool, desktop application group and workspace, a virtual network and a Windows 11 Enterprise VM (Trusted Launch) with no public IP address. The VM joins Entra with Intune enrollment, gets the Azure Virtual Desktop agent and a daily shutdown schedule. Its local administrator password is random and never shown. If Azure refuses the deployment, the step shows Azure's innermost reason and what to do: no capacity for the size in the region, too few free cores, a policy that forbids it, or an extension that failed. With **Test VM** off in Lab options, a VM from an earlier run that is still in the lab stays on **Lab overview** with a note that it costs money and its **Stop the VM** button; **Save cost** or **Dehydrate** removes it |
| Wait for the VM to appear in Intune | Waits on Microsoft | Waits until the VM checks in with Intune, then adds the VM's Entra device to the lab group so device policies reach it |
| Connect Defender for Endpoint to Intune | Automatic | Turns on the Intune side of the Defender for Endpoint connection for Windows. If the Defender side is off, the step stops with the switch to turn on (Defender portal > System > Settings > Endpoints > General > Advanced features > Intune connection), because Microsoft offers no API for it |
| Onboard the VM to Defender with an Intune EDR policy | Automatic | Creates the Intune endpoint detection and response policy `E7 Lab <id> EDR onboarding`, which onboards the VM's Defender sensor from the connector, and assigns it to the lab group. An existing Windows EDR policy counts only if it onboards from the connector; one that offboards is never reused. The step offers an advanced hunting query that shows whether the VM reports to Defender and its sensor health |

### Security operations

| Step | How | What it does |
| --- | --- | --- |
| Turn on Microsoft Sentinel for the lab workspace | Automatic | Registers the Sentinel resource provider if needed and turns on Sentinel for the lab workspace |
| Connect the workspace to the Defender portal (unified SecOps) | Do it for me | Connects the lab workspace to the Defender portal. If the tenant already has a primary workspace, the lab workspace connects as a secondary and the primary is left alone |
| Activate Defender unified RBAC | Do it for me | For each of Defender for Endpoint, Office 365, Identity and Cloud Apps that is not active yet, imports that workload's existing roles, then activates it. A workload the tenant cannot activate is reported, and the rest continue |
| Check Perception's prerequisites | Automatic, read only | Reads what Perception's setup needs and lists each item as done, missing or your choice, with its cost. Changes nothing |
| Set up Microsoft Perception | Guided | You run Perception's setup wizard in the Defender portal. The step is done when the app finds Perception's pay-as-you-go billing |
| Give Perception's agents the access setup leaves out | Automatic | Grants the Recon, Attack Investigation and Web App Risk Reduction agents (and the Risk Reduction agent, an earlier name) the access they still lack |
| Check that Perception is ready to use | Automatic, read only | The final Perception check. Changes nothing |

The four Perception steps are explained in [Microsoft Perception](#microsoft-perception).

### Global Secure Access

| Step | How | What it does |
| --- | --- | --- |
| Turn on Global Secure Access | Automatic | Activates Global Secure Access for the tenant. If Microsoft refuses the app, the step names the activation page. Activation cannot be undone |
| Enable the Microsoft and Internet traffic profiles | Automatic | Turns on the Microsoft traffic and Internet access forwarding profiles. When Global Secure Access does not list a profile yet (it can take a few minutes after activation), the step says so: choose **Continue hydrating** a few minutes later |
| Install the Global Secure Access client on the VM | Automatic | Creates the Intune platform script `E7 Lab <id> Global Secure Access client`, which installs the client, and assigns it to the lab group. Skipped on a multi-session desktop |

### Microsoft Foundry

| Step | How | What it does |
| --- | --- | --- |
| Create the Foundry resource | Automatic | Registers the Cognitive Services resource provider if needed and creates the Foundry resource `aif-e7lab-<id>` with key sign-in turned off: only Entra sign-in works, and the app uses no keys. A resource an interrupted run left building is waited for, not created again |
| Create the lab's Foundry project | Automatic | Creates the project `lab-<id>` |
| Deploy a small model for agents | Automatic | Deploys gpt-5.4-mini as a Global Standard deployment, billed per token |
| Give the lab access to the Foundry project | Automatic | Gives the lab group and you Foundry User on the project, you Foundry User on the lab's Foundry resource too (so the app can create the sample agent), and the lab group Reader on the Foundry resource. Foundry User also lets the app publish the sample agent through Foundry's API; the **Publish** button in the Foundry portal asks for Foundry Project Manager, which the lab does not grant |
| Create a sample agent with its own Entra Agent ID | Automatic | Creates the agent `e7lab-<id>-helpdesk` on the model and waits for its Entra agent identity. An agent of that name left from an earlier Foundry project (Foundry can keep one after Dehydrate deletes the Foundry resource) is deleted and made again. When Foundry cannot delete it, the lab moves to a new name, `e7lab-<id>-helpdesk-<yymmddHHMM>` (when the project was made, UTC); Lab overview shows the name in use |

### AI agents

| Step | How | What it does |
| --- | --- | --- |
| Turn on Defender protection for AI agents | Automatic | Creates the Intune policy `E7 Lab <id> AI agent protection` in audit mode (AI agent protection, AI agent network inspection, prompt evidence collection) and assigns it to the lab group |
| Publish the sample agent to Teams and Microsoft 365 Copilot | Automatic | Publishes `e7lab-<id>-helpdesk` through Foundry's publish API as **E7 Lab helpdesk `<id>`**, with a Teams bot registration and a new app version each time. Without the option below it is for you only (Microsoft's scope "Shared"): no approval, and it shows in Microsoft 365 Copilot under **Agents** and in Teams under **Apps**, which can take up to an hour. It answers with the same agent, model and tools as in Foundry; a new agent version (the weather tool) serves there without publishing again. Published agents give no streaming answers or citations, and file uploads do not work in Microsoft 365 Copilot. Microsoft offers no API to take a published agent back: Dehydrate deletes the agent, so it stops answering, and lists where to remove its entry (**You undo in portal**), its copies in Teams and any Entra agent blueprint still listed. Each new agent is a new Teams app with the same name: when Teams still lists the copies of earlier agents, which never answer, the step names their versions and where to delete them. If Microsoft refuses, the step says how to publish it by hand in the Foundry portal |
| Approve the sample agent for your organization | Guided (lab option) | Only with **Share the sample agent with your organization** in Lab options, which publishes it for the whole tenant (scope "Tenant"). As a Global Administrator or AI Administrator, in the Microsoft 365 admin center: **Agents > Requests**, select **E7 Lab helpdesk `<id>`** with the version the step names and choose **Publish to store**. Each new app version (the agent published again) waits for its own approval, and the step waits for you again. Everyone then finds it in Microsoft 365 Copilot under **Agents > Built by your org**. Microsoft offers no API for the approval, so you confirm with **I've done it** |
| Activate Agent 365 for the tenant | Guided | You activate Agent 365 in the Microsoft 365 admin center (Agents) and accept its terms as a Global Administrator. The step is done when Agent 365 lists the lab agent; if the app cannot read that list, you confirm with **I've done it** |
| Turn on Purview DSPM for AI policies | Guided | In Purview > **DSPM** > **Tasks and actions** > **Setup tasks**, you make sure auditing is on and choose **Create policies** on **Extend your insights for data discovery**, which adds **DSPM for AI: Detect sensitive info added to AI sites** and two other audit-mode policies. Leave Purview pay-as-you-go off; the app never turns it on. The app reads the policies back through Purview PowerShell when it can (in the background; from 1.0.19 on, without opening a terminal window on Windows); otherwise you confirm with **I've done it** |
| Install Claude Desktop and OpenClaw on the lab VM | Automatic (lab option, on for new labs) | Creates the Intune platform script `E7 Lab <id> AI agents (Claude Desktop and OpenClaw)`, assigned to the lab group. Run as SYSTEM, it stages Anthropic's Claude Desktop MSIX for every user of the VM, installs Node.js 24 LTS from nodejs.org (checked against nodejs.org's SHA-256 list) and OpenClaw 2026.12.12 from npm (a tested release; another installed version is replaced), and registers a sign-in task that starts Claude Desktop and the OpenClaw gateway for whoever signs in. If Intune has not run the script within 10 minutes, the app runs the same script on the VM with Azure Run Command, starting the VM first if it is stopped. The script only adds what is missing, and only one copy runs at a time. The step is done when the app has checked the VM: Claude Desktop staged, Node.js and OpenClaw installed, the sign-in task present, and the OpenClaw gateway started in a 40-second test. OpenClaw has no AI model until someone runs `openclaw onboard` on the VM; Claude Desktop asks each person to sign in. Dehydrate removes the script; the apps go with the VM. Turn it off in Lab options or with `options --agents off` |
| Check that Defender sees the AI agents on the lab VM | Guided | With the option above on, you sign in to the desktop once and stay signed in for a few minutes; Claude Desktop and OpenClaw start by themselves. Otherwise you run an AI agent on the desktop, for example OpenClaw, and leave it running. The step is done when Defender's advanced hunting shows an AI agent on the lab VM, which can take a few hours. Advanced hunting keeps 30 days of records, so a replaced VM's records still carry the lab's VM name; when the app has recorded when it started building the current VM or when a Dehydrate finished (1.0.15 or later), only records from after that time count. It also checks that the VM's Defender platform version is recent enough for discovery (4.18.26090.9 or later); when it is older, the app asks Windows Update on the VM for the platform update (KB4052623) itself, with Azure Run Command, at most once every 12 hours. When Windows Update does not offer it yet, the app installs Microsoft's platform package on the VM instead, only if the download carries a valid Microsoft signature, and asks you only when that does not work either. When the installed update waits for a restart, the app restarts the VM if nobody is signed in to it, and otherwise asks you to. The step shows three queries with a **Copy query** button to paste into Defender advanced hunting: the agents found on the lab VM (the same check the app makes), every local AI agent in the tenant, and whether the VM reports to Defender ([the queries](docs/follow-up-guide.md#ai-agents-on-the-lab-vm-defender-discovery)) |

### MCP server behind Azure AI Gateway (lab option)

Off by default; turn it on under **Lab options**. It gives the lab one real MCP tool to govern: Azure AI Gateway publishes it, the lab's Foundry agent calls it with its own identity, and Agent 365 lists it, where an admin can block it.

| Step | How | What it does |
| --- | --- | --- |
| Run the lab's weather MCP server | Automatic | Creates the Container Apps environment `cae-e7lab-<id>` and the Container App `e7lab-<id>-weather` in the lab resource group. It runs a small MCP server (one tool, `get_current_weather`, which reads Open-Meteo; no key needed) on Microsoft's Python image `mcr.microsoft.com/azurelinux/base/python:3.12`, using only Python's standard library. That image trusts only Microsoft's and DigiCert's root certificates, so the server also trusts ISRG Root X1 (Let's Encrypt, which issues Open-Meteo's certificates) and the public root list that ships in the image with pip. One copy always runs (0.25 vCPU, 0.5 GiB), because a server that first has to start answers too late for Microsoft 365 Copilot and Teams. A lab built with an earlier version gets this version's server on its next **Continue hydrating**, with the same address and key. It answers only requests that carry a random key that the app gives it and the gateway. The step asks the server for its tools to check that it runs |
| Publish the weather server through Azure AI Gateway | Automatic | Creates the gateway `aigw-e7lab-<id>` in the lab region, or the nearest region that has Azure AI Gateway (for example `japaneast` for `koreacentral`). Registers the server as the tool server `weather`, which allows only `weather_get_current_weather` and at most 60 calls every 5 minutes (one question to the agent takes about six, so about ten questions), and sends the server's key in a header. A tool server registered by an earlier version with a lower limit is raised on **Continue hydrating**. Gives the lab group and you **AI Gateway Tools User** on it |
| Give the lab agent the weather tool through the gateway | Automatic | Creates the Foundry connection `e7lab-<id>-weather-mcp` to the gateway, signed in with the agent's own Entra agent identity (no key), gives that identity **AI Gateway Tools User** on the tool server, and adds a new version of `e7lab-<id>-helpdesk` with the weather tool. Then it asks the agent about the weather in Seattle once, through the agent's own endpoint, and checks that the agent called the weather tool through the gateway and got an answer. A new role on the gateway takes a few minutes to work, so a refused call is asked again every minute for about six minutes; if it is still refused, the step fails with the reason and **Continue hydrating** checks again. If the agent cannot be asked at all, the step says so and points to **Try the sample agent** on Lab overview |
| Let Agent 365 discover the gateway's MCP servers | Guided | As a Global Administrator, in the Microsoft 365 admin center: **Agents > Settings > Gateways**, turn on **Microsoft Azure** and accept the permissions (an AI Administrator can't). After a few minutes, **Agents > Tools** lists the weather server with publisher **AI Gateway**. Microsoft offers no API for this, so you confirm with **I've done it**. Microsoft marks this connection as preview |

Cost: about US$6 a month for the weather server, one copy of 0.25 vCPU and 0.5 GiB always on at Azure's idle rate (US list prices). Microsoft's pricing gives Azure AI Gateway 10,000 free requests a month per subscription, counted across all its AI gateways, and from 1 January 2027 a gateway that passes 10,000 requests in a month costs US$500 for that month. The gateway counts calls over at most 5 minutes, so the limit of 60 calls every 5 minutes slows a runaway caller but does not cap the month: remove the gateway with Dehydrate or Save cost when you are not using it. The plan names any other AI gateway the subscription already has, since its requests count too. Dehydrate removes the server, the gateway, the connection and the role assignments with the lab resource group; the Agent 365 connection is tenant-wide and stays; Dehydrate lists it as **You undo in portal**. Turning the option off later removes nothing by itself: the steps say what an earlier run left, and Dehydrate removes it.

### OWASP Juice Shop for Perception's pen test (lab option)

Perception's Web App Pen Test Agent tests only web apps on the internet whose host name you prove you control, with a TXT record `_msft-verify.<host name>` that holds the token Perception gives for that target ([Microsoft's setup page](https://learn.microsoft.com/en-us/security/agentic-security/web-app-pen-test-agent-setup)). The lab has no web app of its own, so this option runs [OWASP Juice Shop](https://owasp.org/www-project-juice-shop/) 20.5.0, a shop app that is vulnerable on purpose, as the target. You bring your own domain and keep its DNS where it is (Cloudflare, GoDaddy, Azure DNS or your company's DNS team): the app never asks for a DNS login. Each person who hydrates a lab uses their own domain.

| Step | How | What the app does |
| --- | --- | --- |
| Run OWASP Juice Shop for Perception's pen test | Automatic | Creates Juice Shop's home, the Container Apps environment `cae-e7lab-juice-home` in the resource group `rg-e7lab-shared` (outside the lab, apart from the weather server's), or uses the one an earlier lab left, and runs the Container App `e7lab-juice-shop` there: image `bkimminich/juice-shop` pinned to the digest of tag v20.5.0, 0.5 vCPU and 1 GiB, always exactly one copy running, public HTTPS only on port 3000, no Azure identity, no secrets. It checks that `/rest/admin/application-version` answers 20.5.0. A resource group `rg-e7lab-shared` that the app did not make is left alone, and the step says so. Azure downloads the image from Docker Hub, which limits anonymous downloads; if that fails, wait an hour and choose **Continue hydrating** |
| Add Juice Shop's DNS records at your DNS provider | You (the app checks) | Only with a host name. The step lists three records, each with **Copy** buttons: a CNAME `<host>` to Juice Shop's Azure address, a TXT `asuid.<host>` with Azure's verification id, and a TXT `_msft-verify.<host>` with Perception's token (required only once you paste the token). Names are relative to your domain, as most DNS providers want them. The step says how to add them (in Cloudflare: your domain > **DNS** > **Records** > **Add record**; TTL **Auto**) and to set the CNAME to **DNS only**. If your domain has CAA records that leave out DigiCert, which issues Azure's free certificate, the step adds a fourth row: a CAA record `0 issue "digicert.com"` to add next to them. The app reads the records through public DNS every 20 seconds and marks each **Found**, **Not found yet**, **Wrong value**, **Not a CNAME** (a proxy or an A record answers instead) or **Couldn't check**; once the required ones are there it marks the step done, and **Continue hydrating** connects the host name. Until that next step is done, the host name does not open in a browser (a connection error such as ERR_CONNECTION_RESET is expected). Where public DNS can't be reached, Azure's own check of the host name decides. While Juice Shop's home is kept, a later Hydrate reads the records from the home's fixed address, so the step is done before Juice Shop is back |
| Connect your host name to Juice Shop with a free certificate | Automatic | Waits until Azure sees the DNS records (Azure's DNS can keep an old answer for a few minutes after a change; the step checks every 30 seconds, for up to 10 minutes), adds the host name to Juice Shop, gets Azure's free managed certificate for it (checked through the CNAME; usually 5 to 15 minutes, at most about 20), serves the host name with it, and checks that `https://<host>` answers as Juice Shop 20.5.0. The step says what it is doing as it goes, with the minutes so far while the certificate is issued. The certificate stays in Juice Shop's home, so the next Hydrate connects the host name again in about a minute; it asks for a new certificate if the kept one has run out. A host name changed in Lab options is disconnected and its certificate removed on the next Hydrate |

Then, in the Defender portal: **Perception > Agents > Web App Pen Test Agent > Set up > Approved targets**, use **Verify** on the host name, and start the test there. Test only this lab's copy: proving you control the domain does not replace permission to test.

Cost: about US$12 a month while quiet, up to about US$40 if it is busy all month (US list prices, 0.5 vCPU and 1 GiB always on). Perception's pen test is billed by Perception. **Save cost** and **Dehydrate** delete Juice Shop. Its home stays: an empty Container Apps environment costs nothing, and the next Hydrate brings Juice Shop back at the same Azure address, so your DNS records and the certificate keep working. Dehydrate offers **Remove** or **Keep for next time** for the home and keeps it unless you choose **Remove** (from the command line, `dehydrate --undo-tenant-wide juice-home`); once the home is removed, Dehydrate lists your DNS records under what only you can remove, also when an earlier lab added them. Azure deletes an environment that stays empty for 90 days: the next Hydrate then makes a new home and says the address changed, and the DNS step shows the new CNAME value. A lab built with 1.0.20 to 1.0.22 ran Juice Shop in the lab resource group; its next Hydrate moves it to the home once, which changes the address one last time. On the command line: `juice-dns [--wait]` prints the records and their state.

### Perception scenarios (lab option)

Perception's playbooks need something to work on: an alert to triage, misconfigurations to prioritize, an attack path to close. A new lab has none. This option gives them a small, fixed scenario, so your team spends its time running and explaining the playbooks, not building a target. The playbooks themselves are Microsoft's and cannot be changed; the scenario was matched to the 13 playbooks a tenant lists under **Perception > Playbooks** in December 2026.

| Step | How it runs | What it does |
| --- | --- | --- |
| Build the cloud scenario for Perception | Automatic | Creates the resource group `rg-e7lab-<id>-scenario` and deploys, set up wrong on purpose: a Linux web server `vm-e7lab-<id>-web` (Ubuntu 24.04, `Standard_B2ats_v2`; where the region has no room for it or it is closed to the subscription, the next of 22 small sizes that Azure builds, cheapest first, with the price in the plan) with SSH open to the internet; on it, a library with a known critical vulnerability (log4j-core 2.14.1, Log4Shell, checked against its published SHA-256: a file only, nothing runs it); a managed identity `id-e7lab-<id>-web` that is Contributor on the group, can read the key vault's secret and can write to the storage account; a storage account that allows HTTP and shared keys, with Defender for Storage, holding a made-up customer export (published test card numbers, `example.com` addresses) that the server writes there; and a key vault with access policies, no purge protection and one made-up secret that never expires. The server reaches the account and the vault through private endpoints, so the scenario works where policy keeps them off the internet. The server allows no password and has a key nobody holds, so nobody can sign in to it. The step then reads back from Azure which of its 12 findings are there: what the subscription's Azure Policy turned off (a public container, storage or a vault open to the internet, shared keys, on many internal subscriptions) shows as **Not set up here** with the reason, and nothing asks for an exemption. If someone fixes a resource, the step still counts as done and lists it as fixed; **Reset the scenario** sets it wrong again |
| Turn on Defender for Cloud plans for the scenario | Automatic | Turns on Defender CSPM (with agentless scanning) and Defender for Key Vault on the subscription, recording each plan's tier before, so Save cost and Dehydrate put it back. The plan names the cost for your subscription first: these plans cover every server, storage account, database and key vault in it, not only the lab's |
| Send signals for Perception to work on | Automatic | Runs Microsoft's [Defender for Endpoint EDR detection test](https://learn.microsoft.com/en-us/defender-endpoint/edr-detection) on the lab VM (starting it if it is stopped), which raises a real alert and incident in about 10 minutes. A new VM's test waits until Defender has heard from it for 10 minutes, up to 30 minutes, because a test run earlier is not recorded; it runs after the other two signals. A test repeated on the same VM is added to the alert the first one raised (its last activity moves) rather than raising a new one; asks Defender for Cloud for its sample alerts of the plans that are on (where the subscription's home location does not take that request, Azure names the locations that do, and the app asks there); and mails one harmless test phish from your account to your own mailbox ("Action needed: confirm your payroll details before Friday", its link opens `example.com`, and a footer says it is a lab test message). Nothing harmful runs. When one of the three does not go, the step says **Partly sent**, the **Perception scenarios** page shows what did not go and why, and **Send the signals again** tries all three again. Hydrate sends them once, and **Continue hydrating** does not send them again; **Send the signals again** sends a new set |

Once the scenario is built, its step on **Hydrate** opens on **What this lab gives Perception**, the same tree the **Perception scenarios** page shows: the resource group, each resource the scenario made with what it sets up wrong under it, the Defender for Cloud plans, the signals sent, and what other lab steps give (the admin personas, Juice Shop, Microsoft's threat intelligence), each with the playbooks that work on it, coloured by whether they can run now. **By playbook** turns it around: each playbook with the Perception agents it runs and what in this lab it works on. Choosing a playbook opens it on the **Perception scenarios** page, which says how to run it.

| Playbook | Perception agents | What the lab gives it |
| --- | --- | --- |
| Triage alert, Investigate attack | Triage Agent; Attack Investigation Agent | The test phish: in Outlook, open it and choose **Report** > **Report phishing**, and 10 to 30 minutes later Defender for Office raises the alert "Email reported by user as malware or phish", the email alert Microsoft's phishing triage works on (where the Triage Agent picks up only email alerts, as in the tenant this was built with, it takes this one by itself). Expect the verdict **False Positive**: the message says it is a lab message and its link is harmless, and the agent's reasoning shows what it checked to decide that. Also the detection test's alert and incident on the lab VM, and the sample alerts: run the playbook on those yourself |
| Protect against a threat, Detect emerging threats, Extract threat intelligence | Threat Intelligence Agent, with Recon, Posture Prioritization and Detection Authoring Agents (Protect against a threat) and Detection Authoring Agent (Detect emerging threats) | Nothing needed: choose a recent article under Threat analytics |
| Identify attack paths | Recon Agent | The subscription: the internet-exposed web server with a critically vulnerable library, whose identity reaches the key vault and the customer data. Allow up to 24 hours for the first agentless scan |
| Plan for posture remediation, Reduce exposures risk | Posture Prioritization Agent; Risk Reduction Agent | The scenario's findings that are there to find (the page lists them), which Defender for Cloud shows as recommendations within a few hours |
| Reduce credential phishing risk | Identity Risk Reduction Agent | The lab's admin personas, which sign in with an access pass rather than phishing-resistant sign-in |
| Assess identity risks | Recon Agent | The subscription and the managed identity `id-e7lab-<id>-web` |
| Run web pen test, Protect web app | Web App Pen Test Agent; Web App Pen Test and Web App Risk Reduction Agents | Juice Shop, with the [Juice Shop option](#owasp-juice-shop-for-perceptions-pen-test-lab-option). Protect web app's WAF part needs Juice Shop behind Azure WAF, which a later version adds |
| Close identity attack paths used in your environment | Identity Risk Reduction Agent | Not in this lab: it needs an on-premises Active Directory watched by Defender for Identity |

To run one: in the Defender portal choose **Perception > Playbooks**, the playbook, **New session**, give it what the page shows (**Copy** copies it) and choose **Start session**. Perception bills each run through its pay-as-you-go.

The test phish needs three things. The lab app's permission to send mail as you (`Mail.Send`, added in 1.0.29): a tenant set up with an older version shows a notice on the **Perception scenarios** page; choose **Set up this tenant again** on **Connect** once, as a Global Administrator. An Exchange Online mailbox on your account. And user reporting in Outlook, which is on in a new tenant (Defender portal > **Settings** > **Email & collaboration** > **User reported settings**: **Monitor reported messages in Outlook** on, with the built-in **Report** button). Defender's built-in alert tuning may close the alert the moment it is raised (seen on 18 December 2026: **Resolved**, assigned to **Suppression rule**), and the page says so next to the phish. To triage it, open it, choose **Manage alert** and set its status back to **New**. For the Triage Agent to take it by itself, turn the tuning rule "Auto-Resolve – Email reported by user as malware or phish" off under **Alert tuning**: that is a tenant-wide setting, so the app leaves it to you.

Cost: about US$39 a month for the scenario's own resources (the always-on VM, its public IP and disk, Defender for Storage on its account, and the two private endpoints with their private DNS zones). Internal and new subscriptions often have no B-series size open in a region: the app then skips the sizes Azure lists as closed to the subscription or out of free cores, tries the rest cheapest first until Azure builds one, and the plan shows the price before anything is built (up to about US$129 a month, with a 2-core D-series server). On top of that comes Defender CSPM at about US$5.11 a month for each server, storage account and database in the subscription and Defender for Key Vault at about US$0.25 a month for each key vault (US list prices, December 2026). **Save cost** deletes the scenario's resource group and puts both plans back; **Dehydrate** does the same, and lists the plans with **Undo** chosen. On the command line: `scenarios` prints the playbook list, `scenario-signals` sends the signals again and `scenario-reset` sets the scenario wrong again; `scenarios` also prints each finding as `FINDING  PRESENT`, `FIXED` or `NOT SET UP`.

---

## Microsoft Perception

**What it is.** Microsoft Perception is the set of AI security agents in the Microsoft Defender portal. The agents triage alerts, investigate incidents, turn threat reports into detections, look for attack paths, and plan fixes that a person approves. Each agent signs in with its own Microsoft Entra agent identity. Use is billed per agent outcome through pay-as-you-go on an Azure subscription.

**What the app sets up.** It checks Perception's prerequisites, activates Defender unified RBAC for every workload, guides you through Perception's setup wizard after showing you the cost, grants the agents the access that setup leaves out, and ends with a read-only check that Perception is ready.

**Why the lab needs it.** Perception is the part of E7 security operations that works on the lab's own signals: the personas, the managed desktop, Sentinel and Defender XDR. Its setup wizard alone is not enough. It needs unified RBAC and pay-as-you-go in place first, and some agents, such as the Recon Agent, show "Configuration needed" until an administrator grants them more access. The app does that work, so Perception is usable at the end of a run.

![Microsoft Perception: how the app gets it ready, the agents and the access the app adds, cost and the final check](docs/img/perception.png)

### How the app gets Perception ready

| Step | Who does it | What happens |
| --- | --- | --- |
| 1. Check Perception's prerequisites | The app, read only | Security Administrator for your admin account, unified RBAC, the lab workspace in the Defender portal, whether the lab workspace is the Primary Sentinel workspace (which you check in the portal), the right to grant the agents Azure roles, whether Perception's API can be read, the Defender for Cloud plans and pay-as-you-go. Each is listed as **Done**, **Missing**, **Your choice** (the items that cost money: pay-as-you-go, Defender CSPM, Defender for Servers Plan 2) or **Check yourself**, with its cost. Nothing is changed |
| 2. Activate Defender unified RBAC | The app, **Do it for me** in its Defender window | Activates Defender for Endpoint, Office 365, Identity and Cloud Apps, each after importing that workload's existing roles so nobody loses access. A workload the tenant cannot activate is reported and the rest go on |
| 3. Set up Microsoft Perception | You, guided | Perception's own wizard in the Defender portal: review **Estimate costs**, choose **Enable pay as you go** (bill it to the lab subscription and `rg-e7lab-<id>`), pick the agents, then **Start Perception**. Microsoft offers no API for this wizard, so the step shows the page and the clicks. It is done when the app finds Perception's pay-as-you-go billing |
| 4. Give Perception's agents the access setup leaves out | The app, automatic | Finds each agent's Entra agent identity by name and grants only what is missing (see the table below). When two identities (enabled or not) carry the name of an agent the app grants to, it holds back that agent's grants, gives the other agents theirs, and names both identities, so you can find Perception's own under Perception > Agents and rename the other one (or ask its owner to). This replaces the script Microsoft asks administrators to run for the Recon Agent |
| 5. Check that Perception is ready to use | The app, read only | The final check below. Until every line passes, the step lists each missing item and where to fix it, and **Continue hydrating** checks again |

### The agents

Microsoft groups the agents into blue team (defend), red team (attack, to find weaknesses first) and green team (harden).

| Agent | Team | What it does | Access the app adds beyond Microsoft's setup |
| --- | --- | --- | --- |
| Triage Agent | Blue | Classifies alerts as true or false positives and resolves them, on every new alert of the types you pick or on demand. Replaces the older Phishing Triage Agent | None: setup gives it what it needs |
| Attack Investigation Agent | Blue | Reconstructs the full attack story from one alert or incident, up to 30 days back | Entra Security Reader, and Microsoft Sentinel Reader on the lab's Sentinel workspace (which unified RBAC does not cover), on its agent user |
| Threat Intelligence Agent | Blue | Extracts attack patterns and indicators from threat reports, and starts the "Protect against a threat" playbook | None |
| Detection Authoring Agent | Blue | Finds gaps in detection coverage and drafts rules, tested against up to 14 days of your own data. It never turns a rule on by itself | None |
| Recon Agent | Red | Scouts the tenant as an attacker would: attack paths, choke points, valuable assets, configuration issues and excess permissions. Read only | Eight Microsoft Graph read permissions (users, organization, group members, applications, permission grants, policies, directory roles, audit and sign-in logs) and Azure Reader, Key Vault Reader, Log Analytics Reader and Security Reader on the lab subscription. Without them Perception shows it as "Configuration needed" |
| Posture Prioritization Agent | Green | Ranks posture issues by real-world risk, exposure and asset criticality. Recommends; changes nothing | None |
| Identity Risk Reduction Agent (preview) | Green | Recommends Conditional Access changes for an administrator to review and approve | None |
| Risk Reduction Agent (earlier name) | Green | Planned remediation and protection. Microsoft's current list of agents no longer names it; a tenant that still has it is recognised | Entra Security Reader on its agent identity |
| Web App Pen Test Agent (preview) | Red | Tests an internet-reachable web app whose domain you have verified you own | None. Targets are approved in Perception; the [Juice Shop lab option](#owasp-juice-shop-for-perceptions-pen-test-lab-option) gives the lab one to test |
| Web App Risk Reduction Agent | Green | Plans protections, such as Azure Front Door WAF, after a web app pen test | Azure Reader on the lab subscription (where Juice Shop runs), on its agent identity |

Every grant is read-only. The app grants only what is missing, leaves grants that already exist alone, and records each one so that **Dehydrate** can take it back. Microsoft Sentinel Reader is on the lab's own workspace, so it goes with the workspace. The other grants are tenant-wide, so Dehydrate asks first (**Undo** or **Leave as is**). Granting needs Privileged Role Administrator (Global Administrator has it) and Owner on the lab subscription, which the app gives your admin account earlier in the run.

### The "Perception is ready" check

The last Perception step reads the tenant and passes only when every line is true:

- Pay-as-you-go billing for Perception is on. When it bills to a subscription you cannot read (another team's, for example), Perception answering with its playbooks counts as on.
- Perception answers: its API lists its playbooks.
- At least one agent is set up in Entra, and every agent that is set up is enabled. An agent that is not set up is listed as optional, because each agent bills per outcome and a lab may run only a few.
- No two agent identities carry the name of a Perception agent the app grants access to (Recon, Attack Investigation, Web App Risk Reduction, Risk Reduction).
- Every agent that is set up has the access in the table above.
- No enabled Conditional Access policy blocks the agents.

The check changes nothing. Anything missing is listed with where to fix it, and **Continue hydrating** checks again.

### What it costs, and how to stop it

- **Billing.** Perception bills per agent outcome through pay-as-you-go on the Azure subscription you pick in its wizard. Microsoft publishes no rate card; the wizard has a cost estimator. Budgets only notify, they do not stop charges. For a lab, set up few agents: the Triage Agent runs on every new alert of the types you pick.
- **You turn it on, not the app.** The app never enables pay-as-you-go. You enable it in Perception's wizard, after its cost estimator. The prerequisites check lists it as **Your choice**.
- **What it has cost.** **Perception cost this month** on Lab overview (or `perception-cost`) reads Cost Management in the resource group where Perception bills, which works where the Defender portal's Cost & usage page refuses Microsoft's internal billing accounts. See [Use the lab](#6-use-the-lab).
- **Stopping it.** In the Defender portal, open **Perception** > **Agents** and pause or remove each agent, then turn off pay-as-you-go in Perception's settings. Dehydrate lists Perception's pay-as-you-go with these steps and keeps reminding you while it is still on. Its final billing check says whether Perception still bills.

---

## What the lab costs

![What the lab builds in your tenant](docs/img/lab-architecture.png)

*What the lab creates in Entra, Azure, Intune, Defender, Global Secure Access, Agent 365 and Purview.*

Everything is created in the tenant and the Azure subscription you chose on **Connect**. Where the tenant already has its own Sentinel primary workspace or Perception billing, the app leaves them as they are and connects the lab next to them.

| Azure resource (in `rg-e7lab-<id>`) | Details | Est. monthly cost |
| --- | --- | --- |
| **Azure Virtual Desktop** | Host pool, workspace and the Windows 11 Enterprise VM (`Standard_D4s_v5` by default: 4 vCPU, 16 GB), shut down daily | ~US$60 |
| **Log Analytics workspace** `law-e7lab-<id>` | 30-day retention | ~US$10 |
| **Microsoft Sentinel** | On the lab workspace. Microsoft gives a new workspace a 31-day free trial | ~US$10 |
| **Entra diagnostic logs** | Sign-in and audit logs into the workspace | ~US$2 |
| **Model deployment** gpt-5.4-mini | Global Standard, billed per token used | ~US$1 |
| **Microsoft Foundry** `aif-e7lab-<id>` | The resource and project `lab-<id>` with the sample agent | no standing charge |
| **Azure roles and budget alert** | Role assignments scoped to the lab resource group, and the budget alert | free |
| **Weather MCP server and Azure AI Gateway** (lab option, off by default) | Container App `e7lab-<id>-weather`, one copy of 0.25 vCPU and 0.5 GiB always on, and gateway `aigw-e7lab-<id>` limited to 60 calls every 5 minutes | ~US$6; not in the total |
| **OWASP Juice Shop** (lab option, off by default) | Container App `e7lab-juice-shop`, always one copy of 0.5 vCPU and 1 GiB, and its free certificate, in its home `cae-e7lab-juice-home` (resource group `rg-e7lab-shared`, kept between labs and free while empty) | ~US$12 (up to ~US$40 if busy all month); not in the total |
| **Perception scenarios** (lab option, off by default) | In `rg-e7lab-<id>-scenario`: a Linux VM (`Standard_B2ats_v2`, or the next small size open to the subscription; always on), its public IP and disk, a storage account with Defender for Storage, a key vault, and private endpoints to both with their private DNS zones. On the subscription: Defender CSPM (about US$5.11 for each server, storage account and database in it) and Defender for Key Vault (about US$0.25 for each key vault) | ~US$39 (up to ~US$129 with a larger fallback size) plus the two plans, which the plan shows for your subscription; not in the total |
| **Total** | | **~US$83** |

These are the app's estimates, shown in the cost dialog before Hydrate starts. Actual charges depend on how long the VM runs and how much data the workspace takes in. Not included: E7 licenses (the app assigns licenses the tenant already has and never buys any) and Perception's pay-as-you-go usage, which Microsoft bills per agent outcome ([details](#what-it-costs-and-how-to-stop-it)). To stop the Azure charges, use **Save cost** or **Dehydrate**.

---

## Dehydrate: what it removes and what it asks

![Dehydrate](docs/img/rollback.png)

*How Dehydrate takes the lab down, and the live result of 13 December 2026.*

Dehydrate works from the journal: it undoes what this lab recorded on this computer, newest first, then removes what else carries the lab's marker.

1. **Preview.** The Dehydrate page lists everything it will remove, and each tenant-wide change separately with what it affects.
2. **Your choice on tenant-wide changes.** For each of your admin roles and subscription Owner, the Temporary Access Pass policy, the Intune enrollment scope, the Defender connection in Intune, unified RBAC, Perception, the Perception agents' access, Global Secure Access and its traffic profiles, Agent 365, the Agent 365 connection to Azure AI Gateway, Purview DSPM and the Defender for Cloud plans of the Perception scenarios option, choose **Undo** or **Leave as is** (for Perception the second choice reads **Remind me to turn it off**). Perception's pay-as-you-go and the Defender for Cloud plans are set to **Undo** by default, because they bill; the rest default to **Leave as is**. Undo puts each Defender plan back to the tier it had before the lab. Juice Shop's home (Juice Shop option) is listed here too, with **Remove** or **Keep for next time**, and is kept unless you choose **Remove**.
3. **Removal.** Objects are deleted, and the lab's deleted Entra users and groups and its Foundry resource are purged from their recycle bins, so the names are free again. An Azure delete counts as done only when Azure no longer finds the object. Resource groups, Container Apps environments and API Management services can take Azure 15 minutes or more to delete: Dehydrate starts their delete, goes on with the rest, and checks them all together at the end, for up to 25 minutes. One Azure is still deleting then is listed as **Still being deleted**, not as a failure.
4. **Objects not on this computer's record.** Next, Dehydrate removes what still carries this lab's marker but is not on this computer's record, made while another computer ran the lab or left by an interrupted run. These are the same objects **Find leftovers** removes (see below). Something that has the lab's name but not its marker is not deleted; the result lists it as **Check in the portal**.
5. **Borrowed licenses go back, then your admin roles and subscription Owner go last.** Licenses borrowed from sample users are given back once the lab's users are gone (their seats are then free). Your roles and Owner go only when everything else is removed: a retried delete may still need them. While anything else is left, they stay and the result says so; the next Dehydrate that removes the rest removes them too.
6. **Settings the app changed are restored only if they still hold the value the lab set.** A setting you changed by hand afterwards is kept and listed, and so is one that no longer exists in the tenant (there is nothing to put back).
7. **Changes you undo in a portal.** Some changes exist only in a Microsoft portal: the Defender portal connection, unified RBAC, Perception, Agent 365, the Agent 365 connection to Azure AI Gateway (MCP option), the sample agent's entry in Microsoft 365 Copilot and Teams (the agent itself is deleted, so it no longer answers), Purview DSPM, and, once you remove Juice Shop's home, the DNS records of the Juice Shop option, which stay in your domain until you remove them (while the home is kept they keep working, and Dehydrate leaves them as they are). The list of recorded changes marks each one **You undo in portal**, and the result lists each with what to do and an **Open portal** button. Global Secure Access activation cannot be undone; turn off the traffic profiles if you no longer want traffic routed.
8. **Billing check.** Dehydrate ends by reading the tenant and the subscription back and says whether anything the lab created still costs money, including whether Perception's pay-as-you-go is still on. Perception counts as the lab's when it bills to the lab resource group or the lab recorded turning it on; billed anywhere else, it is listed as **Left as is** with where it bills, since it may serve more than the lab. A source it could not read is reported as "could not check", never as clean.
9. **The result.** One line says **Clean** (everything the lab made is removed and nothing billable is left), **Clean, apart from** the changes only you can undo in a portal and those kept on purpose (you chose **Leave as is**, or another lab still uses them), **Almost clean** while Azure is still deleting something (Dehydrate again in 15 minutes to confirm), **Not confirmed clean** when the bill could not be checked, or **Not clean** with each item that is left and why. Each line that is not removed says what to do next. The command line prints the same as `CLEAN`, `CLEAN apart from …`, `ALMOST CLEAN`, `NOT CONFIRMED CLEAN` or `NOT CLEAN`, with a `KEPT`, `STILL BEING DELETED` or `LEFT AS IS` line for each such item.

**Deleting the lab desktop's Entra device** needs the lab app's `Directory.AccessAsUser.All` permission and a device admin role (Global Administrator, Intune Administrator, Cloud Device Administrator or Windows 365 Administrator). Microsoft Graph allows a signed-in admin to delete a device only with that permission. Tenant setup asks for it from 1.0.8 on; a tenant set up earlier needs **Set up this tenant again** once, and the Dehydrate page says so before you start. Until then the device record (which costs nothing) is listed as not removed and stays on the record, so the next Dehydrate retries it.

**Find leftovers** on the Dehydrate page searches for objects carrying this lab's id that the journal does not hold, for example from an interrupted run, and removes them only when you ask. It removes only objects named or marked for this lab: the resource group `rg-e7lab-<id>` that also carries the tag `e7lab=<id>`, the lab group with the description the app gives it, users with the lab's `employeeType`, Intune scripts and policies named `E7 Lab <id> …`, the Entra log setting `e7lab-<id>`, and the device records of the lab's VM. Anything that only shares a name is listed for you to check, and nothing found by name alone is purged from a recycle bin.

**Other labs in this tenant**, also on the Dehydrate page, looks for labs of this app other than the current one: an earlier lab, or one another computer started. It finds them by their lab group, their personas (also in the recycle bin) and their tagged Azure resource groups in every subscription you can read, and lists what it saw of each. **Remove lab <id>'s objects** (you type the id to confirm) removes what carries that lab's marker, the same objects Find leftovers removes for this lab. It refuses a lab another computer is running, and a lab saved on this computer, which you remove with its own Dehydrate. Tenant settings that lab changed are not undone there.

**Remove the tenant setup**, after Dehydrate ends clean, deletes the app registration that tenant setup created (only when you alone own it or nobody does; one another admin set up or co-owns is left in place and named, and your own consent to it is removed; one another lab saved on this computer signs in with stays), and also the earlier registrations that setup before 1.0.30 made on each run, when nobody else owns them or has consented to them and no other lab on this computer uses them, then removes the lab from this computer. It is offered once nothing of the lab is left on this computer's record apart from tenant-wide changes you chose to keep; those stay in the tenant. It waits while the last Dehydrate, in the window or the command line, could not remove everything, and while Perception pay-as-you-go is still on for this lab (turn it off in the Defender portal, then Dehydrate again). `remove-setup --check-only` says whether it can run yet.

---

## How the app works

![How the app works](docs/img/app-architecture.png)

*The app on your computer and the Microsoft services it talks to.*

| Part | What it does |
| --- | --- |
| **Window** (React) | The seven pages, the status bar, the progress bar and the live log |
| **Engine** (Rust) | Runs the steps in dependency order, polls Microsoft during long waits, retries throttled (429) and busy (409) answers for about two minutes and other transient errors (honouring Retry-After), and allows one operation per lab at a time, across windows and the command line |
| **Journal** (SQLite, on your computer) | Every change the app made and how to undo it. Dehydrate and Save cost work only from it |
| **Activity log** | One line per action, wait and Microsoft error, with Microsoft's request ids. Passwords, tokens and cookies are removed before anything is written |
| **Command line** | A command for every window action. With the app open, commands run through its window, so you see them there |
| **Sign-in** | The app's own registration in your tenant, created by tenant setup. You sign in in the browser with MFA as usual. Access tokens stay in the app's memory. The refresh token is kept in Windows Credential Manager or the macOS Keychain, so the app signs in by itself after a restart or an update, until you sign out (or run `cli forget-sign-in`) |

---

## When something goes wrong

1. Read the failed step: it says what failed and why in one sentence, and usually what to do.
2. Follow the live log on the Hydrate page, or in a terminal with `cli log --lab <lab> --follow`.
3. Fix the cause, then choose **Continue hydrating**. It checks every step again and carries on.
4. If you need help, choose **Save diagnostics** on **Lab overview** and send the zip instead of screenshots (the window says where it saved it: your Desktop on Windows, the app's `diagnostics` folder on a Mac). It holds each step's state, the activity log and the lab's settings, with no passwords or tokens.

More: [docs/support.md](docs/support.md).

## Command line

Every window action has a command, so you can run and check a whole lab from a terminal. While the app is open, commands run through its window, so you see them there, and **Do it for me** uses its Defender window. When the app is closed, commands run on their own with the sign-in the window keeps on this computer (or one saved by `cli sign-in --remember`).

| Window | Command (`e7-lab-hydrator.exe cli … --lab <lab>`) |
| --- | --- |
| Hydrate lab / Continue hydrating | `hydrate --yes` |
| Hydrate until ready, retrying failed steps | `hydrate --yes --until-ready` |
| Stop (after the change under way) | `stop` |
| Read the tenant again (plan) | `plan` |
| Check now / I've done it | `check --step <step>` / `confirm --step <step>` |
| Do it for me | `portal --step <step>` |
| Lab overview / what runs now | `status` / `operation` |
| Access pass | `access-pass --alias <persona>` |
| Start the VM / Stop the VM | `vm --action start` / `vm --action deallocate` |
| Save cost / Dehydrate | `save-cost --yes` / `dehydrate --yes` (lists the tenant-wide changes and stops; run it again with `--undo-tenant-wide <step,step>`, `--keep-all` or `--undo-all`) |
| Tenant-wide changes / leftovers | `tenant-wide` / `sweep` |
| Save diagnostics / activity log | `diagnostics` / `log --follow` |
| Copy query (advanced hunting) | `queries --step <step>` |
| Try the sample agent / Perception cost this month | `agent-chat --message "<text>" [--conversation <id>]` / `perception-cost` |
| Perception scenarios: the playbook list / Send the signals again / Check the alerts / Reset the scenario | `scenarios` / `scenario-signals` / `scenario-alerts` / `scenario-reset` |
| Language of the window (no `--lab`) | `language` / `language --set en\|ko\|ja` (the command line itself stays in English) |

Exit codes: `0` done, `1` failed or stopped, `2` wrong command or option, `3` waiting for you. Every command, the Mac path and the PowerShell wrapper are in [docs/cli.md](docs/cli.md).

---

## Safety and privacy

- **Lab objects only.** The app deletes only what it recorded, or what carries this lab's id and marker. Tenant-wide settings it changes are recorded, and Dehydrate asks about each one.
- **Names it does not own stop the run.** If an object with a lab name exists and this lab did not create it, the step stops with the reason instead of taking the object over.
- **No purchases.** The app never buys licenses and never turns on pay-as-you-go. Perception's pay-as-you-go is turned on by you, in Perception's wizard.
- **No shared passwords.** Personas get random passwords nobody sees and sign in with Temporary Access Passes, valid for 8 hours (or as the tenant's pass policy allows), shown once and never stored.
- **Stop is safe.** **Stop**, `cli stop` and closing the window during a run all end the run after the change under way, never in the middle of one. Closing the window asks first.
- **Right tenant only.** **Do it for me** refuses to act when the Defender window is signed in to any tenant other than the lab's.
- **Signed updates only.** The app checks this repository's latest published release when it starts (and every 6 hours while it stays open, only to say a newer version is ready). When a newer version is out and no lab run is going on, it downloads it, checks that it is signed with the project's update key built into the app, installs it and restarts. Draft releases never reach anyone. Turn this off with **Install updates automatically** in the sidebar, or `cli update --auto off`.
- **No telemetry.** The app talks only to these hosts: Microsoft sign-in and Microsoft APIs (Graph, Azure Resource Manager, Defender and the other Microsoft 365 services the lab sets up) for the tenant and subscription you signed in to; GitHub (app updates, and PowerShell 7 release information in the **This computer** check); the PowerShell Gallery, or your PC's own registered module feed (optional PowerShell module installs in the **This computer** check); and public DNS resolvers (Cloudflare's or Google's, to check the Juice Shop custom domain, which sees the host name). With the Juice Shop option it also asks Juice Shop for its version. Logs stay on your computer, with tokens and secrets removed; nothing is sent anywhere unless you send a diagnostics file yourself.

---

## Verified so far

<details open>
<summary>Live results and what is proven</summary>

Every live lab run so far was made from a Windows on ARM (ARM64) PC, against one internal Microsoft demo tenant with strict Azure Policy. That tenant already had Microsoft Sentinel (a primary workspace in another subscription), Defender unified RBAC, Perception pay-as-you-go and Global Secure Access before the first run.

**What has been run live:**
- On 18 December 2026 (version 1.0.25): first hydrate, **Continue hydrating**, **Save cost**, a full Dehydrate (including the Juice Shop home) and a rehydrate, end to end.
- The Perception scenario was built live on 1.0.28: 8 of 12 findings were set up, 4 were not allowed by the subscription's Azure Policy, and 11 of 13 Perception playbooks were ready.
- **Not yet run live:** a full lab run from a Mac or from Windows x64.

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
| Perception's agents and the "Perception is ready" check (1.0.4) | Proven live on 18 December 2026: Hydrate gave each Perception agent the access it needs, and the check found Perception ready, with pay-as-you-go on, 10 playbooks available and 10 agents set up and enabled |
| Microsoft Foundry resource, project, model, access and agent with Entra Agent ID | Proven live: created by the app; Agent 365 listed the agent |
| MCP server behind Azure AI Gateway (lab option, 1.0.7) | Partly proven: run live with 1.0.24 on 18 December. The server, the gateway and the agent were created, and the published agent called the weather tool through the gateway from Microsoft 365 Copilot. The server then could not check Open-Meteo's certificate; with 1.0.25, rebuilt from scratch the same day, Hydrate's weather check passed with Open-Meteo's answer through the gateway. The AI Gateway requests follow the Azure CLI's AI Gateway extension, as Microsoft has no REST reference for it yet |
| OWASP Juice Shop lab option (1.0.20) | Proven live on 18 December: Juice Shop answered at a custom host name with Azure's free managed certificate, and again after Dehydrate removed its home and Hydrate built everything anew with 1.0.25. Keeping the home was proven live with 1.0.30 on 18 December: a full Dehydrate kept the home and its certificate (and called the lab clean), Remove tenant setup and a new tenant setup followed, and the next Hydrate found the home and served Juice Shop at the same host name over HTTPS, with no DNS change |
| Perception scenarios lab option (1.0.26) | Proven live on 18 December with 1.0.28 on an internal subscription in eastus2: no B-series size was open, so the app built the web server as `Standard_D2als_v6` (about US$91 a month); the subscription's Azure Policy refused a public container, so the app built a private one; 8 of the 12 findings were there to find and the other 4 showed as not set up, with the policy as the reason; 11 of the 13 playbooks were ready. The detection test ran; Defender for Cloud's sample alerts failed because the subscription's home location does not take them, which 1.0.29 fixes. The test phish (1.0.29) has not run live yet. The prices are Azure's list prices of 18 December; the playbook list matches the 13 playbooks one tenant listed that day |
| Signals for Perception, with the test phish (1.0.29) | Proven live on 18 December 2026 with 1.0.29: the detection test ran on the lab VM; Defender for Cloud took the request for sample alerts in another location when the subscription's home location did not, and Defender grouped the sample alerts into multi-stage incidents; the test phish arrived, was reported in Outlook, Defender classified the report as a threat and raised the alert "Email reported by user as malware or phish" two minutes later, with its own case (its built-in alert tuning resolved the alert at once); set back to New, the **Triage alert** playbook's Triage Agent returned its verdict in about five minutes: **False Positive**, because the message says it is a lab training message, its link opens only example.com and the sending IP has no bad reputation |
| Defender for AI agents policy, and AI agents discovered on the VM | Proven live: created and checked; Defender discovered OpenClaw |
| Purview DSPM for AI | Proven live: read through Purview and Exchange PowerShell; confirmed in the app |
| Hydrate, Continue hydrating, Save cost, Dehydrate (with the Juice Shop home), the nothing-billable check, the leftover search and rehydrate | Proven live on 18 December 2026 with 1.0.25, from Windows on ARM |
| Windows on ARM | The PC every live lab run so far was made from (see above) |
| Mac (Apple silicon) and Windows x64: a full lab run | Not run live yet: no lab has been built from a Mac or from Windows x64 |
| Self-update on Windows x64, Windows ARM64 and an Apple-silicon Mac | Proven by the update test (GitHub workflow `update-test.yml`): it installs an older release and checks that the app updates itself and restarts. It last passed on 18 December 2026 |

Anything Microsoft only allows in a portal is listed, with the exact clicks and how to check it, in the [follow-up guide](docs/follow-up-guide.md).

</details>


## For developers

The app is Tauri v2 (Rust and React with TypeScript), built for Windows x64, Windows on ARM and macOS on Apple silicon. One script prepares a machine to build it: `scripts\bootstrap-dev.ps1` on Windows, `scripts/bootstrap-dev.sh` on macOS. Building installers and releases is described in [docs/build.md](docs/build.md).

```powershell
npm run desktop          # run from source
npm test                 # UI tests
npm run test:rust        # engine tests (against scripted fake Microsoft APIs)
```

More: [setup and permissions](docs/setup.md) · [follow-up guide for portal steps](docs/follow-up-guide.md) · [authentication](docs/authentication.md) · [installing for colleagues](docs/install-for-colleagues.md) · [release notes](docs/releases/1.0.31.md).

---

## Code signing policy

Windows releases: free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

Status: the application to SignPath Foundation is pending, so current Windows installers are not code-signed yet (see the first-run steps above).

- Committers and reviewers: [Patrick Shim](https://github.com/patrick-shim)
- Approvers: [Patrick Shim](https://github.com/patrick-shim)

Only installers built by this repository's GitHub Actions release workflow, from the tagged source, are signed, and each signing request is approved by hand. Updates are also signed with the project's own update key, which the app checks before installing anything.

## Author

E7 Lab Hydrator is designed, written and maintained solely by **Patrick Shim** ([patrickshim@microsoft.com](mailto:patrickshim@microsoft.com)).

Copyright © 2026 Patrick Shim. Released under the [MIT License](LICENSE).
