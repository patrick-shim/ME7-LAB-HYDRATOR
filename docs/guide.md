# Run a lab

How to build a lab with Microsoft ME7 Lab Hydrator, use it, and take it down again. Installing the app is in the [install guide](install-for-colleagues.md); what each step builds is in the [lab reference](lab-reference.md).

The left menu holds the app's pages:

| Menu | What it holds |
| --- | --- |
| Lab picker, at the top | The lab you work on. Choose another one to switch; the last entry, **Add or manage labs…**, opens the **Labs** page |
| **Overview** | How the lab is doing, and where to go next |
| **Build the lab** | **Lab options**, **Hydrate**, **Dehydrate** |
| **Try the lab** | **VM and users**, **Agent chat**, **Threat signals**, **Defender hunting**, **Web app attack and defense**, **Active Directory**, **Perception playbooks** |
| **Settings** | **Connect**, **Readiness**, **App settings** |
| **Technical help**, at the bottom | What the lab's products and Perception's agents and playbooks do, what they read and what they change, with examples, use cases, a search and links to Microsoft Learn. A tab of its own explains Defender EASM's seeds. It opens without a lab and changes nothing |

A first lab goes **Labs → Connect → Lab options → Hydrate**, then **Overview** and **Try the lab**, and **Dehydrate** when you are done. A page opens once what it needs is there: Lab options after you sign in and choose a subscription, the pages that work on the lab after you save its options. A dot beside a page's name means something there needs you.

![The app's pages, and the Hydrate page during a run](img/ux.png)

![Lab lifecycle: connect, choose options, hydrate, use the lab, save cost, dehydrate](img/lifecycle.png)

## 1. Add the lab tenant

On **Labs** (in the lab picker, **Add your lab…**, or **Add or manage labs…** when there is a lab already), enter the lab tenant's ID or one of its verified domains (for example `contoso-lab.onmicrosoft.com`) and choose **Add lab**. Use the lab tenant, not your employee home tenant.

The app gives the lab an id from the date and local time it is made, for example `261221-1930` for a lab made on 21 December 2026 at about 19:30 (a lab made by an earlier version keeps [its id and names](lab-reference.md#labs-made-by-an-earlier-version)). Everything the lab creates carries it in its name, a tag or a marker, so you can tell which lab a resource belongs to ([names and markers](lab-reference.md#names-and-markers)). After a Dehydrate that removed the whole lab, the next Hydrate builds a new lab with a new id for the time it starts. A tenant holds one lab: if another of your computers already runs one there, this computer continues it after you sign in ([details](#one-lab-from-several-computers)).

## 2. Connect

1. **Open sign-ins and portals in**: the Edge profile signed in to the lab tenant, an **Edge InPrivate window** (nothing saved; best on a shared or work computer), or the default browser. In Edge a sign-in opens as a small window of its own. While the app waits for it, a message over the page says where it opened and how much time is left. **Show the sign-in window** brings it to the front; if you closed it, **Open sign-in again** opens it once more. The app closes that window when the sign-in is over.
2. **Set up tenant**, once per tenant. Sign in as a Global Administrator of the lab tenant (**Cancel** stops it; nothing changes before the sign-in finishes). Setup creates an app registration tagged `me7-lab-hydrator` and consents to its permissions for your account only. It reuses the lab's own registration when it finds one that nobody else owns or has consented to, and stops with what to undo when someone has added an owner or a secret to it. The permissions and why each is needed are in [setup](setup.md). To use a registration an admin made instead, choose **Advanced: use an app registration an admin already made**.
3. **Sign in with Microsoft**, with MFA as usual. The app keeps the sign-in in Windows Credential Manager or the macOS Keychain, so it signs in by itself after a restart or an update; **Sign out** forgets it. **Sign in again** picks up a role you just activated in PIM, or another account of the tenant. When the tenant asks for more verification for Azure, Foundry or Exchange Online, the browser opens for it before a run, never in the middle of one.
4. **Choose the Azure subscription** that pays for the lab. You need Owner on it: if you are not, the first Hydrate step tries to assign it, and otherwise says what a subscription Owner must do.

When a new version needs a permission the tenant's setup lacks, Connect, Hydrate and Overview say which one and what for, and **Set up this tenant again** becomes the main button on Connect. Choose it once, as a Global Administrator: it adds the permission and keeps everything the lab built.

## 3. Readiness (optional)

**Check this computer** opens the check of the network the app needs and of the optional PowerShell extras ([This computer](install-for-colleagues.md#this-computer)). It needs no lab and no sign-in.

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
| Juice Shop behind Azure WAF | On | A second Juice Shop behind Azure Front Door's web application firewall, at its own host name, so Perception's Protect web app can change WAF rules and you can compare it with the first (needs Juice Shop; Hydrate asks for your domain; about US$47 a month with Front Door Standard; [details](perception.md#juice-shop-behind-azure-waf-lab-option)) |
| Defender EASM | On | Microsoft Defender External Attack Surface Management looks at the lab from the internet, starting from the Juice Shop host names, the public address of the cloud scenario's web server and, when you enter one here, a domain only the lab uses with the contact email address and organization of its registration; the Web app attack and defense page lists what it found and starts Perception's pen test and Protect web app on it (needs Juice Shop; Hydrate asks for your domain; free for 30 days, then about US$2 a month; [details](perception.md#defender-easm-lab-option)) |
| DVWA and WebGoat | Off | Two more deliberately vulnerable web apps without a WAF, each its own option, in a resource group and network of their own that let out only what Azure needs to start them. Defender EASM is told one name of your domain and finds them by itself; you then pen test them with Perception or a tool of your own (needs Juice Shop; Hydrate asks for your domain; about US$31 a month for the network plus US$12 for each app; [details](perception.md#dvwa-and-webgoat-lab-option)) |
| Perception scenarios | On | Azure resources set up wrong on purpose, two Defender for Cloud plans and test alerts, so Perception's playbooks have something to work on (about US$39 a month plus the plans; [details](perception.md#perception-scenarios-lab-option)) |
| New threat articles | Off | While the app is open and you are signed in, it looks every hour for a new Microsoft threat article and starts Perception's Protect against a threat on it, at most once a day (Perception bills each run; [details](perception.md#new-threat-articles-lab-option)) |
| Active Directory and Defender for Identity | On | A small Active Directory domain of the lab's own (a domain controller and a member server) watched by Defender for Identity, with weak spots set up on purpose and identity signals, so Perception's Triage alert and Investigate attack playbooks have identity alerts to work on (about US$288 a month; [details](perception.md#active-directory-and-defender-for-identity-lab-option)) |

A new lab starts with every option on except DVWA, WebGoat and New threat articles, about US$480 a month in Azure while it runs; the page adds up your choice as you change it. Untick what you do not need. The page asks for no domain, token or address: the Hydrate page asks for your domain, and builds everything that does not need it in the meantime. A lab you already saved keeps its options.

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
5. **Your turn**: the step stands under the status bar with the portal page and the exact clicks, one step at a time; the app checks the result itself where Microsoft allows a read, else choose **I've done it**. On the Defender portal steps, **Do it for me** makes the change in the app's own Defender window. The card shows how far it is, with **Cancel**; the window appears only when Microsoft asks you to sign in, once for each lab, and goes away by itself. A run that is still going builds the steps that waited for yours as soon as it is done, also while it waits on Microsoft; after the run has ended, choose **Continue hydrating**.
6. **Failed**: the step says why. Fix the cause and choose **Continue hydrating**. **Blocked** (a missing role or license) is not a failure: the run builds everything that does not need it; fix it, choose **Re-check**, then **Continue hydrating**.

The app sends a desktop notification when a run stops or finishes, and also during a run when a step needs you while the window is not in front; its taskbar button (on a Mac, its Dock icon) then asks for you too. **Stop** ends a run after the change under way, never in the middle of one. Running Hydrate again is always safe: every step reads the tenant first and makes only what is missing.

Two things at the bottom of the page work without a sign-in too:

- **Step history** lists each step with its last state, message and time.
- **Save diagnostics** writes one zip with every step's state, the activity log and the lab's settings, without passwords or tokens ([support](support.md#send-diagnostics)).

## 6. Use the lab

Overview says how the lab is doing. The pages under **Try the lab** are for trying it out, and each has the same three parts: **1. What is ready**, **2. Try it** and **3. See the results, and undo**. When a page needs a lab option that is off, it says so and has a button to Lab options.

### Overview

- **Six figures:** the steps done, what waits for you, the Azure cost a month with the lab options you chose, whether the VM runs, the resource group, and how many changes the lab recorded. When a step waits for you or failed, a notice above them opens Hydrate.
- **Try the lab:** one card for each page below, with its state: **Ready**, **Not built yet**, **Off in Lab options**, or what it waits for.
- **Microsoft portals:** links to the Entra, Intune, Defender and Purview portals, Global Secure Access, Foundry and the lab's resource group.
- **Perception cost this month:** reads Perception's charges from Cost Management in the resource group where it bills (8 to 24 hours behind).

### VM and users

- **Start the VM**, then **Open Windows App (web)**. Sign in as yourself or as a persona, and choose the **ME7 lab `<id>`** desktop. On a single-session desktop, sign out rather than disconnect.
- **Access pass** gives a persona a Temporary Access Pass, valid for 8 hours (or as the tenant's pass policy allows). It is shown once, never stored, and cleared from the clipboard a minute after you copy it. The personas also work without the VM, in any browser.
- **Stop the VM** deallocates it, which stops compute charges. Shutting down inside Windows does not.

### Agent chat

Chat with the lab's Foundry agent `me7lab-<id>-helpdesk`, an IT helpdesk agent. With the MCP server option, ask it about the weather: the app shows the tool call it made through Azure AI Gateway. The same agent is in Microsoft 365 Copilot (**Agents**) and Teams (**Apps**); part 3 opens both once it is published ([where to chat with it](follow-up-guide.md#the-sample-agent-where-to-chat-with-it)).

### Threat signals

Needs the Perception scenarios option ([details](perception.md#perception-scenarios-lab-option)).

- **Each signal** stands on its own: the Defender product it is for, what exactly is sent, the alert to look for, and what the last set did.

  | Signal | Product | What is sent |
  | --- | --- | --- |
  | Endpoint detection test | Defender for Endpoint (MDE) | Microsoft's own detection test on the lab VM |
  | Sample alerts | Defender for Cloud (MDC) | A request for the sample alerts of Storage and every other plan that is on |
  | Test phish | Defender for Office 365 (MDO) | One harmless mail to your own mailbox, which raises its alert once you report it |
  | Identity attack activities | Defender for Identity (MDI) | Seven activities on the lab's member server, sent from **Active Directory** |

  The card of Defender for Identity has a link to **Active Directory**, which lists each activity and sends them.
- **Send the signals again** sends all but the last one. Send a new set before each demo.
- **Check the alerts** says which alerts of the last set Defender shows so far. Hunting queries to paste into advanced hunting show them arriving.
- **Reset the scenario** sets the scenario's resources wrong again after you or Perception fixed them.

### Defender hunting

Cases to work on as an analyst in a security operations center (SOC), over the signals the lab sent. Cases 1 to 3 use the signals of **Threat signals**, cases 4 and 5 those of **Active Directory**, and case 6 both. With the Defender EASM option there is one more, about what the internet sees of the lab; it uses no signals.

- **Defender EASM in Exposure Management**: the last case reads what Defender EASM found, once its workspace is connected to Exposure Management ([Microsoft's page](https://learn.microsoft.com/security-exposure-management/external-attack-surface-management-initiative)). A step of Hydrate does that with **Do it for me**, or you follow [its steps by hand](follow-up-guide.md#defender-easm-in-exposure-management). The first data can take up to 32 hours. The connection is a setting of the tenant: Dehydrate leaves it, and the next lab's Hydrate puts its own workspace in its place.

- **A case** tells what happened, gives the KQL queries, asks questions and says what an analyst does next. **Show the answers** when you have your own.
- **Copy query** and **Open advanced hunting**: paste the query into the editor in the Defender portal and choose **Run query**. The queries only read, and they start at the time the lab's VM was built, so signals of an earlier lab stay out. Defender keeps records for 30 days. The queries of the EASM case have no time range: they read what is there now.
- **Check the records in Defender** runs the queries for you and counts what each one finds. New signals can take up to an hour to show.
- **Compare with Perception** opens the playbook that works on the same signals, so you can compare its report with your result.

### Web app attack and defense

Needs the OWASP Juice Shop option. The page shows at once what it last read, with the time, and reads again after a day, after a change or a Perception run, and with **Refresh**.

- **With Defender EASM** ([details](perception.md#defender-easm-lab-option)), the page lists the lab's web hosts with where each comes from (made by Hydrate, found by EASM), their owner check and last Perception run, and below them what EASM was given to start from. It starts Perception's playbooks, after it asks, because Perception bills each run: **Start the pen test** on one host, **Test both hosts** to compare Juice Shop with and without the WAF, and **Start Protect web app** on the host behind the WAF.
- **Without Defender EASM**, the page gives the host names, and you start the playbooks on **Perception playbooks**.
- **Stop** and **Start** pause DVWA or WebGoat, each on its own. A stopped app answers nobody and costs nothing; the network it is in still does.
- **Reset WAF** (with the Juice Shop behind Azure WAF option) puts the WAF policy back as it started. **Run discovery again** asks EASM to look again, and **Set aside what is not the lab's** stops EASM billing assets that are not the lab's.

### Active Directory

Needs the Active Directory and Defender for Identity option ([details](perception.md#active-directory-and-defender-for-identity-lab-option)). The page shows the domain, its two servers, the sensor and the weak spots set up on purpose. **Send the signals again** sends a new set of identity signals, hunting queries show what arrives, and **Set up the weak spots again** puts back what you or Perception fixed.

### Perception playbooks

- **What this lab gives Perception:** what the scenario built, the findings in it, and which playbooks work on each.
- **New threat articles:** whether the lab starts **Protect against a threat** by itself ([details](perception.md#new-threat-articles-lab-option)).
- **The playbook list**, those you can run now first: each playbook with the Perception agents it runs (each on its team's red, blue or green tile, as the Defender portal shows them), what it asks for, and the value to give it with **Copy**. **Start** shows what the playbook works on and about what a run costs, and starts it once you agree. The page then shows whether it runs, waits for you or is done, and which agents work in it; the app tells you when it ends. You read the result in Perception, which the page links to ([details](perception.md#start-a-playbook-from-the-app)).

## 7. Save cost or Dehydrate

- **Save cost** deletes only the billable Azure resources (the VM and desktop, Sentinel and the workspace, Foundry, the option resources and the resource group) and, by default, takes the personas' licenses back. Identities, policies and portal settings stay, so the next Hydrate rebuilds only what was removed.
- **Remove Active Directory** (shown once the lab has the Active Directory option) deletes only the domain controller, the member server and Defender for Identity's record of the sensor, and turns the option off. The rest of the lab stays ([details](perception.md#active-directory-and-defender-for-identity-lab-option)).
- **Dehydrate** undoes everything the lab recorded and asks **Undo** or **Leave as is** for each tenant-wide change. It ends by reading the tenant back and says **Clean**, **Clean, apart from** what only you can undo in a portal, or what is left and why ([details](lab-reference.md#dehydrate-what-it-removes-and-what-it-asks)). A setting you turned on yourself for the lab that still bills, such as Defender for Servers for the whole subscription, is listed as **Left on** with where to turn it off.

## App settings

**App settings** holds the window's **Language** (English, Korean or Japanese) and **Theme** (dark or light), the app's version, **Install updates automatically** and **Check for updates**. They are kept on this computer and apply to every lab.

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
