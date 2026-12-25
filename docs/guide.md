# Run a lab

How to build a lab with E7 Lab Hydrator, use it, and take it down again. Installing the app is in the [install guide](install-for-colleagues.md); what each step builds is in the [lab reference](lab-reference.md).

The app is one path of eight pages: **Labs → Connect → Readiness → Lab options → Hydrate → Lab overview → Perception scenarios → Dehydrate**. Readiness is optional, and Perception scenarios serves the lab option of that name ([Perception](perception.md#perception-scenarios-lab-option)).

![The app's pages, and the Hydrate page during a run](img/ux.png)

![Lab lifecycle: connect, choose options, hydrate, use the lab, save cost, dehydrate](img/lifecycle.png)

## 1. Add the lab tenant

On **Labs**, enter the lab tenant's ID or one of its verified domains (for example `contoso-lab.onmicrosoft.com`) and choose **Add lab**. Use the lab tenant, not your employee home tenant.

The app gives the lab an id from the date and local time it is made, for example `20261221-1930` for a lab made on 21 December 2026 at about 19:30 (labs made before version 1.0.40 keep their six random characters, such as `l4bfe4`). Everything the lab creates carries it in its name, a tag or a marker, so you can tell which lab a resource belongs to ([names and markers](lab-reference.md#names-and-markers)). After a Dehydrate that removed the whole lab, the next Hydrate builds a new lab with a new id for the time it starts. A tenant holds one lab: if another of your computers already runs one there, this computer continues it after you sign in ([details](#one-lab-from-several-computers)).

## 2. Connect

1. **Set up tenant**, once per tenant. Sign in as a Global Administrator of the lab tenant (**Cancel** stops it; nothing changes before the sign-in finishes). Setup creates an app registration tagged `e7-lab-hydrator` and consents to its permissions for your account only. It reuses the lab's own registration when it finds one that nobody else owns or has consented to, and stops with what to undo when someone has added an owner or a secret to it. The permissions and why each is needed are in [setup](setup.md). To use a registration an admin made instead, choose **Advanced: use an app registration an admin already made**.
2. **Open sign-ins and portals in**: the Edge profile signed in to the lab tenant, an **Edge InPrivate window** (nothing saved; best on a shared or work computer), or the default browser.
3. **Sign in with Microsoft**, with MFA as usual. The app keeps the sign-in in Windows Credential Manager or the macOS Keychain, so it signs in by itself after a restart or an update; **Sign out** forgets it. **Sign in again** picks up a role you just activated in PIM, or another account of the tenant. When the tenant asks for more verification for Azure, Foundry or Exchange Online, the browser opens for it before a run, never in the middle of one.
4. **Choose the Azure subscription** that pays for the lab. You need Owner on it: if you are not, the first Hydrate step tries to assign it, and otherwise says what a subscription Owner must do.

When a new version needs a permission the tenant's setup lacks, Connect, Hydrate and Lab overview say which one and what for, and **Set up this tenant again** becomes the main button on Connect. Choose it once, as a Global Administrator: it adds the permission and keeps everything the lab built.

## 3. Readiness (optional)

**Run readiness scan** reads the tenant and the subscription and changes nothing: the licenses the lab needs, your roles, the Intune, Defender and Global Secure Access connections, the subscription with its role assignments, and Sentinel.

## 4. Lab options

| Option | Default | What it changes |
| --- | --- | --- |
| Personas | All 8 | Which test accounts the app creates ([personas](lab-reference.md#identity)) |
| License for personas | The tenant's E7 license; else an E5 suite; else an Agent 365 add-on | The license each persona gets (Lab Billing Admin needs none). **Don't assign licenses** skips licensing. When too few are free, see [below](#not-enough-free-licenses) |
| Test VM | On | Off skips the desktop and the steps that need it |
| Azure region | `eastus2` | Where the lab's resources are built. The plan checks first that the region offers a 4-vCPU size to your subscription, with 4 free cores |
| VM size | `Standard_D4s_v5` (4 vCPU, 16 GB) | When the region has no room for it or it is closed to the subscription, the app tries equivalent 4-vCPU sizes until Azure builds one. That also holds when Azure runs out of room while it builds the VM: the run goes on with the next size by itself, and the step names the size it chose |
| Desktop type | Single-session | Multi-session lets up to four people sign in at once, but skips the Global Secure Access client, which does not support it |
| Daily shutdown | 19:00, in your computer's time zone | An Azure schedule that shuts the VM down every day. Hydrate starts the VM only when a step needs it running |
| Monthly budget alert | US$500 | An Azure budget on the lab's resource group that emails you at 50, 80 and 100 percent. It notifies; it does not stop spending |
| Claude Desktop and OpenClaw on the VM | On | Intune installs both on the desktop so Defender has AI agents to discover |
| MCP server behind Azure AI Gateway | On | A weather MCP server published through Azure AI Gateway, used by the lab's agent and listed in Agent 365 (about US$6 a month; [details](lab-reference.md#mcp-server-behind-azure-ai-gateway-lab-option)) |
| Share the sample agent with your organization | On | Off: the agent is published to Teams and Microsoft 365 Copilot for you only. On: for everyone in the tenant, after you approve it in the Microsoft 365 admin center |
| OWASP Juice Shop for Perception's pen test | On | A deliberately vulnerable web app, optionally on your own host name, for Perception's Web App Pen Test Agent (about US$12 a month; [details](perception.md#owasp-juice-shop-for-perceptions-pen-test-lab-option)) |
| Juice Shop behind Azure WAF | On | A second Juice Shop behind Azure Front Door's web application firewall, at its own host name, so Perception's Protect web app can change WAF rules and you can compare it with the first (needs Juice Shop and your domain; about US$47 a month with Front Door Standard; [details](perception.md#juice-shop-behind-azure-waf-lab-option)) |
| Defender EASM | On | Microsoft Defender External Attack Surface Management looks at the lab from the internet, starting from the Juice Shop host names; the Perception scenarios page lists what it found and starts Perception's Protect web app on it (needs Juice Shop and your domain; free for 30 days, then about US$2 a month; [details](perception.md#defender-easm-lab-option)) |
| Perception scenarios | On | Azure resources set up wrong on purpose, two Defender for Cloud plans and test alerts, so Perception's playbooks have something to work on (about US$39 a month plus the plans; [details](perception.md#perception-scenarios-lab-option)) |
| New threat articles | Off | While the app is open and you are signed in, it looks every hour for a new Microsoft threat article and starts Perception's Protect against a threat on it, at most once a day (Perception bills each run; [details](perception.md#new-threat-articles-lab-option)) |
| Active Directory and Defender for Identity | On | A small Active Directory domain of the lab's own (a domain controller and a member server) watched by Defender for Identity, with weak spots set up on purpose and identity signals, so Perception's identity playbooks have work to do (about US$288 a month; [details](perception.md#active-directory-and-defender-for-identity-lab-option)) |

A new lab starts with every option on except New threat articles, about US$480 a month in Azure while it runs; the page adds up your choice as you change it. Untick what you do not need. Juice Shop behind Azure WAF and Defender EASM need a domain whose DNS you control: enter it with a host name, or choose **I have no domain: turn both off**. A lab you already saved keeps its options.

Choose **Save and review the plan**. Each option also has a command-line form ([command line](cli.md)).

Turning an option off later removes nothing that is already built. Lab options says so when you untick one, and the Hydrate page marks such a step **Off, still in the lab**, with what it still costs and how to remove it (Save cost, Remove Active Directory or Dehydrate).

### Not enough free licenses

A CDX or Diamond demo tenant gives most of its licenses to its sample users (Adele Vance, Megan Bowen and the others), so a new lab often finds too few free. The app can then borrow them:

1. **License for personas** in Lab options, and the **Assign E7 licenses to personas** step while it is blocked, show how many are free and needed, and the sample users the app would borrow from, blocked accounts first. **Choose other users** picks others.
2. It never borrows from you, an admin (active or eligible), a guest, an agent, a lab user, or a license a group gives.
3. Nothing is borrowed until you tick **Yes, borrow these licenses for the lab** (or use the box under the blocked step). Hydrate then takes a confirmed user's license only when Microsoft says no seat is free, and records it.
4. While the lab holds a sample user's license, that user's mailbox and OneDrive stop working. Microsoft deletes a mailbox about 30 days after its license goes, so dehydrate within 30 days if their demo mail matters.
5. Dehydrate gives each license back, with the same service plans as before, and lists **Gave back** for each. Any computer's Dehydrate does: the list is kept in the tenant.

Command line: `licenses --lenders` shows the same; `options --borrow auto` confirms the suggested users.

## 5. Hydrate

1. The app reads the tenant and lists each step as **Done**, a change it will make, or **Blocked** with the reason.
2. **What hydrating changes**, under the status bar, shows before anything is created: what the run adds (**+**), the tenant settings it changes (**~**), the portal tasks it leaves to you (**◆**), the tenant and the subscription before and after, the monthly cost and how long it takes. It deletes nothing that was there before.
3. Choose **Hydrate lab**. If the tenant looks like a production one, a dialog first says what the app saw and what would change, and asks whether to go on. Then a dialog lists the monthly Azure cost of each step: **Start** agrees to it.
4. Watch the status bar: **Working**, **Waiting on Microsoft** (what Azure or Intune is doing, and when the app checks next), **Your turn**, **Stopped at** a step, or **Your lab is ready**. The progress bar has a segment per step, and the live log shows every action, wait and Microsoft error. The status pill in the top bar and the banner on the other pages say the same, and count the steps that wait for you while the run goes on (**2 step(s) need you**).
5. **Your turn**: open the step. It shows the portal page and the exact clicks; the app checks the result itself where Microsoft allows a read, else choose **I've done it**. On the two Defender portal steps, **Do it for me** makes the change in the app's own Defender window after you sign in there once. A run that is still going builds the steps that waited for yours as soon as it is done, also while it waits on Microsoft; after the run has ended, choose **Continue hydrating**.
6. **Failed**: the step says why. Fix the cause and choose **Continue hydrating**. **Blocked** (a missing role or license) is not a failure: the run builds everything that does not need it; fix it, choose **Re-check**, then **Continue hydrating**.

The app sends a desktop notification when it needs you, stops or finishes. **Stop** ends a run after the change under way, never in the middle of one. Running Hydrate again is always safe: every step reads the tenant first and makes only what is missing.

## 6. Use the lab

On **Lab overview**:

- **Desktop.** Start or stop the VM (**Stop the VM** deallocates it, which stops compute charges; shutting down inside Windows does not) and open the Windows App. Sign in as yourself or as a persona, and choose the **E7 lab `<id>`** desktop. On a single-session desktop, sign out rather than disconnect.
- **Access pass.** Issues a persona a Temporary Access Pass, valid for 8 hours (or as the tenant's pass policy allows). It is shown once, never stored, and cleared from the clipboard a minute after you copy it.
- **Try the sample agent.** Chat with the lab's Foundry agent `e7lab-<id>-helpdesk`, an IT helpdesk agent. With the MCP server option, ask it about the weather: the app shows the tool call it made through Azure AI Gateway. The same agent is in Microsoft 365 Copilot (**Agents**) and Teams (**Apps**); the card opens both.
- **Perception cost this month.** Reads Perception's charges from Cost Management in the resource group where it bills (8 to 24 hours behind).
- **Perception scenarios** (its own page, with that option): what the scenario built and which playbooks work on it, each playbook with the Perception agents it runs (each on its team's red, blue or green tile, as the Defender portal shows them), what to give it and **Copy**, **Send the signals again**, **Check the alerts**, **Reset the scenario**, and hunting queries that show the alerts arriving ([details](perception.md#perception-scenarios-lab-option)).
- **Save diagnostics** writes one zip with every step's state, the activity log and the lab's settings, without passwords or tokens ([support](support.md)).

## 7. Save cost or Dehydrate

- **Save cost** deletes only the billable Azure resources (the VM and desktop, Sentinel and the workspace, Foundry, the option resources and the resource group) and, by default, takes the personas' licenses back. Identities, policies and portal settings stay, so the next Hydrate rebuilds only what was removed.
- **Remove Active Directory** (shown once the lab has the Active Directory option) deletes only the domain controller, the member server and Defender for Identity's record of the sensor, and turns the option off. The rest of the lab stays ([details](perception.md#active-directory-and-defender-for-identity-lab-option)).
- **Dehydrate** undoes everything the lab recorded and asks **Undo** or **Leave as is** for each tenant-wide change. It ends by reading the tenant back and says **Clean**, **Clean, apart from** what only you can undo in a portal, or what is left and why ([details](lab-reference.md#dehydrate-what-it-removes-and-what-it-asks)). A setting you turned on yourself for the lab that still bills, such as Defender for Servers for the whole subscription, is listed as **Left on** with where to turn it off.

## One lab from several computers

A tenant holds one lab, and you can run it from any of your computers, for example a PC and a Mac.

- **A second computer continues the lab.** Add the same tenant, set it up and sign in: the app finds the tenant's lab by its personas' marker or its lab group, takes over its lab id, options and subscription, and says so. The Labs page shows **Continued from** with the other computer's name.
- **What the lab built is reused.** Objects that carry the lab's marker count as the lab's own on every computer. An object with the same name but without the marker still stops the step.
- **One computer at a time.** A running computer marks the lab group with its name and what runs. Another computer that starts a run meanwhile is told so, and waits. A mark not refreshed for 15 minutes no longer holds the lab.
- **Dehydrate from any computer.** It removes what this computer recorded, then everything else with the lab's marker, and asks about the grants the lab gave from other computers too (they are listed on the lab group). A grant it cannot check makes the result **Not confirmed clean**; once you have checked it in Entra yourself, **I've checked these** (or `grants-checked`) clears it. Other tenant-wide settings changed from another computer are undone there.
- **A computer with a lab of its own** in the same tenant: sign-in merges it into the tenant's lab when it holds nothing billable; otherwise the app asks you to dehydrate it first, so two labs never bill at once.
- **Each computer saves the client ID of the lab's sign-in app** (the app registration) when it sets the tenant up. Setup on a second computer takes the tenant's existing registration when it passes the reuse checks; among several it takes the one you already consented to, then the newest. The Setup log ends with which happened: it found the lab's sign-in app, or it made a new one (then choose **Set up this tenant again** once on your other computers).
- **Remove tenant setup on one computer removes the sign-in app for all of them**, and so does deleting the registration in the Entra admin center. On another computer the app then notices before the browser opens: Connect shows step 1 as not done and says that the sign-in app (with its client ID) is no longer in the tenant. Choose **Find the lab's sign-in app** and sign in as a Global Administrator: the app finds the tenant's current registration, or makes one, and then signs you in. The lab and what it built are not affected. More in [Getting help](support.md#if-sign-in-says-the-application-was-not-found-aadsts700016).
- **Forget** on the Labs page removes the lab from this computer only. Nothing in the tenant changes, and adding the tenant again continues the lab.
