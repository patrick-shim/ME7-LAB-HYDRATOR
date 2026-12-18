# Setting up a lab tenant

> [!IMPORTANT]
> **ATTENTION: you need all three of these before you start.**
> - **A Microsoft Diamond tenant or a CDX tenant**, where you are Global Administrator. Never use a production tenant: the app changes tenant-wide settings.
> - **An Azure subscription in that same tenant**, where you are Owner. The lab's desktop, logs and AI resources run there, at about US$83 a month while the lab is up.
> - **Free Microsoft 365 E7 licenses in that tenant.** The app assigns them to the lab's users. It never buys licenses. When too few are free, it can borrow them from the tenant's sample users you confirm and give them back on Dehydrate (see the README, *Not enough free licenses*).

E7 Lab Hydrator works against **your** lab tenant and **your** Azure subscription in that same tenant. You need Global Administrator in the tenant and Owner on the subscription (or Contributor plus User Access Administrator).

## 1. Add the lab

Open **Labs**, enter the tenant ID or a verified domain (for example `contoso-lab.onmicrosoft.com`), and choose **Add lab**. The app gives the lab a short random ID (for example `l4bfe4`) used in every name it creates.

## 2. Tenant setup (one time per tenant)

**Connect → Set up tenant** runs `templates/bootstrap.ps1` with PowerShell 7 (`pwsh`), falling back to Windows PowerShell. It:

1. Opens a Microsoft sign-in (the app's own, in the browser you chose) for `Application.ReadWrite.All` and `DelegatedPermissionGrant.ReadWrite.All`. Sign in as a Global Administrator of the lab tenant. The script then calls Microsoft Graph directly with that sign-in: it needs no PowerShell module, so it also works where an organisation blocks the PowerShell Gallery.
2. Creates a single-tenant public-client app registration named **E7 Lab Hydrator**, tagged `e7-lab-hydrator`, redirect URI `http://localhost`, no secret. It reuses an existing one, and updates its permissions, only when tenant setup made it (it carries the `e7-lab-hydrator` tag), you are its only owner, and it has no secret, certificate, federated credential or other redirect address. Otherwise it leaves that registration unchanged, says why, and makes a new one. The exception is this lab's own registration (the client ID the lab already uses, which you own): when it gained a co-owner, a secret, a certificate, a federated credential or another redirect address, setup stops and names the change to undo, so no second registration is left behind with your consent.
3. Grants its delegated permissions **for your account only** (consent type Principal), so teammates in the same tenant each consent for themselves.

No console window opens on Windows; the progress shows in the app. **Cancel** stops tenant setup; cancelled before the sign-in finishes, nothing in the tenant has changed. If Microsoft refuses the sign-in, the app shows Microsoft's reason (without trace IDs) and what to do, for example when the account has not approved the lab app.

Already have a registration? Choose **Advanced: use an app registration an admin already made**, paste its client ID and choose **Use this app**. It needs the permissions below, a Mobile and desktop redirect URI of `http://localhost`, and consent. Tenant setup never changes or grants consent to a registration it did not create, so give that one its permissions and consent yourself.

### Permissions

Microsoft Graph (delegated): User.Read, Organization.Read.All, LicenseAssignment.Read.All, RoleManagement.Read.Directory, Directory.Read.All, DeviceManagementServiceConfig.Read.All, DeviceManagementManagedDevices.Read.All, Policy.Read.All, NetworkAccess.Read.All, DeviceManagementConfiguration.Read.All, User.ReadWrite.All, Group.ReadWrite.All, LicenseAssignment.ReadWrite.All, RoleManagement.ReadWrite.Directory, RoleAssignmentSchedule.ReadWrite.Directory, Policy.ReadWrite.AuthenticationMethod, Policy.ReadWrite.MobilityManagement, UserAuthenticationMethod.ReadWrite.All, User.DeleteRestore.All, Device.ReadWrite.All, Directory.AccessAsUser.All (Dehydrate deletes the lab desktop's Entra device; Microsoft Graph allows a signed-in admin to delete a device only with this permission, added in 1.0.8), DeviceManagementManagedDevices.ReadWrite.All, DeviceManagementConfiguration.ReadWrite.All, DeviceManagementServiceConfig.ReadWrite.All, RoleManagement.Read.Defender, NetworkAccess.ReadWrite.All, DeviceManagementScripts.ReadWrite.All, ThreatHunting.Read.All, CopilotPackages.Read.All (reads whether Agent 365 lists the lab agent), Perception.Read.All (reads Perception's playbooks for the readiness check; never changes Perception), AgentIdentity.Read.All (finds Perception's agent identities), AppRoleAssignment.ReadWrite.All (gives the Recon Agent its eight Microsoft Graph read permissions; nothing else). Azure Service Management: user_impersonation. Azure Machine Learning Services (Microsoft Foundry agents): user_impersonation. Office 365 Exchange Online: Exchange.Manage (used only for reads: whether the audit log is on and which Purview DSPM policies exist; the PowerShell sessions are limited to Get-AdminAuditLogConfig, Get-DlpCompliancePolicy and Get-FeatureConfiguration). Permissions a tenant does not offer yet are skipped and listed during setup.

## 3. Sign in and pick the subscription

**Sign in with Microsoft** opens your browser on this computer. Sign-ins and portal pages open in the Microsoft Edge profile already signed in to the lab tenant (picked automatically by its domain), so they never land in your work profile. Under **Open sign-ins and portals in** you can choose another profile, the default browser, or **Edge InPrivate window**: a new private window for each sign-in, with no saved sign-in or cookies from any profile, so colleagues on a shared or work computer authenticate with the lab account. This works on Windows and on a Mac with Edge installed. With InPrivate, Edge does not keep a sign-in between windows, so each portal page you open from the app may ask you to sign in again; the app's own sign-in is not affected. After sign-in, choose the subscription. The lab's Azure resources go into a new resource group `rg-e7lab-<id>` in it. You need the Owner role on that subscription: Global Administrator does not include Azure access.

Right after sign-in the app checks your admin roles. When the account holds neither Global Administrator nor Privileged Role Administrator as an active role (for example, eligible in Privileged Identity Management but not activated), it says so and points to Entra admin center > Identity governance > Privileged Identity Management > My roles. You can still go on; the steps that need the role then say so. When no subscription in the tenant gives the account access, the subscription list says that too. The command line prints the role warning as a `NOTE` line after `sign-in`.

## 4. Options

Defaults: `eastus2`, `Standard_D4s_v5` (if the subscription cannot use it in the region, or has too few free cores for it, the app picks the first 4 vCPU / 16 GiB size that fits, for example `Standard_D4s_v3`), all eight personas, the tenant's E7 (or Agent 365) license if present (the command line picks it too, with the sign-in saved by `cli sign-in --remember`; without one it assigns no license and says so), shutdown at 19:00 in your computer's time zone (when the app does not recognise the zone, Lab options asks you to choose one, and the command line asks for `--time-zone`), US$300 monthly budget alert, VM included, single-session desktop, Claude Desktop and OpenClaw on the VM on, MCP server behind Azure AI Gateway off. The time zone is a Windows time-zone ID (for example `Pacific Standard Time`).

## 5. Hydrate

The plan is read from the tenant without changing anything. Under the status bar, **What hydrating changes** sums it up before anything is created: what the run adds for the lab, which tenant settings it changes, which portal tasks it leaves to you and which steps cannot start yet, for the Microsoft 365 tenant and the Azure subscription side by side, with the monthly Azure charges and the Lab options it follows. Nothing that was there before the lab is deleted. **Hydrate lab** runs the steps in order:

| Mode | Meaning |
| --- | --- |
| Automatic | The app makes the change and verifies it. |
| Waits | The app makes the change and waits for Azure or Intune (the VM deploy usually takes 10 to 15 minutes; the app waits up to 50, then stops the step, and **Continue hydrating** checks it again). |
| Guided | Microsoft has no supported API. The app pauses, you do it in the portal (link and docs on the step), then choose **Check now**, or **I've done it** for steps only you can confirm. |

You can close the app mid-run; the journal remembers what was done, and **Continue hydrating** picks up where it stopped without creating duplicates. An existing object with a lab name that carries no marker of this lab blocks the step instead of being taken over. One that carries this lab's marker (made while another computer ran the lab) is continued and recorded here, so Dehydrate on this computer removes it too. Your directory roles and the Perception agents' Graph permissions and Entra roles cannot be searched for, so the lab keeps a short list of them on the lab group; Dehydrate on any computer reads it, checks each one (a directory role must be one the lab gives, with the lab's note on its PIM request; an agent's grant must be one the lab gives that agent) and offers **Undo** or **Leave as is** for those that still exist.

### Security operations steps

| Step | Mode | What you do |
| --- | --- | --- |
| Turn on Microsoft Sentinel | Automatic | Nothing. The app registers `Microsoft.SecurityInsights` and onboards `law-e7lab-<id>` (31-day free trial on new workspaces). |
| Connect to the Defender portal | Guided | **Do it for me**: the app opens the Defender portal in its own window and connects the lab workspace: as the primary workspace in a tenant that has none (a new Diamond tenant), or as a secondary one when a primary already exists, which is left alone. Needs Security Administrator and Owner on the subscription; the app gives your account both. |
| Activate Defender unified RBAC | Guided; counted as done when Perception is already set up in the tenant | **Do it for me** in the app's Defender window: for each of Defender for Endpoint, Office 365, Identity and Cloud Apps that is not active yet, it imports that workload's existing roles, then activates it, and checks which workloads show active. A workload the tenant cannot activate is reported and the others go on. Needs Security Administrator. By hand: Permissions > Microsoft Defender XDR > Roles > Workload settings > activate at least one workload, then **I've done it**. |
| Check Perception's prerequisites | Automatic check, nothing changed; waits for you while something required is missing | Fix each **Missing** item it lists (see [follow-up guide](follow-up-guide.md#perception-readiness-before-the-wizard)), then Continue hydrating. Paid plans and pay-as-you-go are listed with their cost as your choice. |
| Set up Microsoft Perception | Guided, you confirm | Defender portal > Perception > Set up Perception: enable pay-as-you-go and, when asked where to bill, pick the lab subscription and `rg-e7lab-<id>`; check RBAC; pick agents. Billed per agent outcome; budgets only notify. |
| Give Perception's agents the access setup leaves out | Automatic. Finds Perception's agent identities in Entra (by name: Recon Agent, Attack Investigation Agent and so on) and grants only what is missing: the Recon Agent's eight Microsoft Graph read permissions (User, Organization, GroupMember, Application, DelegatedPermissionGrant, Policy, RoleManagement directory and AuditLog, all Read.All) and Reader, Key Vault Reader, Log Analytics Reader and Security Reader on the lab subscription; Entra Security Reader for the Risk Reduction agent identity and the Attack Investigation agent user. Needs Privileged Role Administrator (Global Administrator has it) and Owner on the subscription | Waits for you only while Perception has no agents: finish Set up Perception, then Continue hydrating. |
| Check that Perception is ready to use | Automatic check, nothing changed: pay-as-you-go on, Perception's API answers with its playbooks, every agent set up and enabled in Entra, the access above in place, no Conditional Access policy that blocks the agents | Fix each line it lists (an agent not set up: Perception > Agents > the agent > Set up), then Continue hydrating. |

### Global Secure Access steps

| Step | Mode | What you do |
| --- | --- | --- |
| Turn on Global Secure Access | Automatic | Nothing. Activates Global Secure Access in the tenant (one-way; Microsoft has no deactivation). |
| Enable the traffic profiles | Automatic | Nothing. Turns on the Microsoft and Internet traffic forwarding profiles; dehydrate restores their previous state. |
| Install the client on the VM | Automatic, single-session desktops only | The client supports one interactive session per machine. **Lab options > Desktop type** is single-session by default, and an Intune platform script installs the client there. Choose multi-session only if several people must use the VM at once and you can do without the client. On a multi-session desktop the step is marked skipped and the run carries on. If Intune refuses the app ("Application is not authorized"), the app gets a fresh token and tries once more; if Intune still refuses, the step names the account and whether the token carries DeviceManagementScripts.ReadWrite.All, and says what to do next. On a single-session device an Intune platform script assigned to the lab group installs it at the next check-in, and the step is done when the script run succeeds. |

### AI agents and Microsoft Foundry steps

| Step | Mode | What you do |
| --- | --- | --- |
| Turn on Defender protection for AI agents | Automatic | Nothing. Intune policy `E7 Lab <id> AI agent protection` for the lab group: prompt and network protection in audit mode, prompt evidence on. |
| Create the Foundry resource and project | Automatic | Nothing. `aif-e7lab-<id>` and project `lab-<id>` in the lab resource group; a new resource can take 10 to 15 minutes. No standing charge. |
| Deploy a small model | Automatic | Nothing. gpt-5.4-mini, Global Standard, billed per token only. |
| Give the lab access | Automatic | Nothing. Foundry User on the project for the lab group and you, Foundry User on the lab's Foundry resource for you (so the app can create the sample agent), and Reader on the Foundry resource for the lab group so lab users can find the project. Publishing agents needs Foundry Project Manager, which the lab does not grant. |
| Create a sample agent | Automatic | Nothing. `e7lab-<id>-helpdesk`; Foundry gives it an Entra agent identity. If the Foundry User role is still taking effect, the step waits for it, also when creating the agent (up to 30 minutes). Dehydrate deletes the agent and then checks its identity is gone too. It appears in Agent 365 only after Agent 365 is activated (a later step). |
| Activate Agent 365 for the tenant | Your turn | Microsoft 365 admin center > **Agents**: accept the Agent 365 terms as a Global Administrator, then choose **I've done it**. The app checks the Agent 365 catalog for the lab agent and turns the step Done when it is listed; if that read is refused, your confirmation counts. No added charge. |
| Turn on Purview DSPM for AI policies | Your turn | Purview > **Data Security Posture Management** > **AI observability** > **Recommendations**: turn on the Copilot interactions and AI sites policies. The app reads the audit setting and the policies through read-only PowerShell (Get-* only) and lists what is still missing. It uses the ExchangeOnlineManagement module, installing it from your PC's package feed if it is missing; without the module it makes the same read-only calls itself. If the read is refused, your confirmation counts. Leave pay-as-you-go for non-Microsoft AI apps off; the app never turns it on. |
| Install Claude Desktop and OpenClaw on the lab VM | Nothing (lab option, on for new labs) | Intune installs both for every user of the VM and starts them when someone signs in. If Intune has not run within 10 minutes, the app installs them itself with Azure Run Command (and starts the VM if it is stopped), then checks the VM, including a 40-second test start of OpenClaw. If the step fails, it names what is missing; the VM's log is `C:\ProgramData\E7Lab\agents-install.log`. Choose **Continue hydrating**: the install only adds what is missing. |
| Check that Defender sees the AI agents on the lab VM | Your turn (the last step of the run) | With the option above on, sign in to the VM once (**Lab overview > Open Windows App**) and stay signed in for a few minutes; Claude Desktop and OpenClaw start by themselves. Otherwise run an agent such as OpenClaw on the VM. Then choose **Check now** later; discovery can take hours. The app first checks the VM has Defender platform 4.18.26090.9 or later with real-time protection on, and tells you to update it (KB4052623) if not. It counts only agents on the lab VM that are still installed, and, where the app recorded when it started building the lab's current VM or when a Dehydrate finished (1.0.15 or later), only Defender records from after that time, so a replaced VM's records do not count. The step shows the same query, and two more, with a **Copy query** button for Defender advanced hunting; see the [follow-up guide](follow-up-guide.md#ai-agents-on-the-lab-vm-defender-discovery). |

### MCP server behind Azure AI Gateway (lab option, off by default)

Turn it on under **Lab options** (or `cli options --mcp on`). It adds four steps after the sample agent:

| Step | Mode | What you do |
| --- | --- | --- |
| Run the lab's weather MCP server | Automatic | Nothing. Container Apps environment `cae-e7lab-<id>` and Container App `e7lab-<id>-weather` in the lab resource group: one tool, `get_current_weather` (Open-Meteo, no key), scales to zero, answers only requests that carry the random key the app gives it and the gateway. |
| Publish the weather server through Azure AI Gateway | Automatic | Nothing. Gateway `aigw-e7lab-<id>` in the lab region or the nearest region that offers it, tool server `weather` limited to `weather_get_current_weather` and 20 calls every 5 minutes, **AI Gateway Tools User** for the lab group and you. |
| Give the lab agent the weather tool through the gateway | Automatic | Nothing. Foundry connection `e7lab-<id>-weather-mcp`, signed in with the agent's own Entra agent identity, which gets **AI Gateway Tools User** on the tool server; a new version of `e7lab-<id>-helpdesk` with the tool. |
| Let Agent 365 discover the gateway's MCP servers | Your turn | As a Global Administrator, Microsoft 365 admin center > **Agents > Settings > Gateways**: turn on **Microsoft Azure** and accept the permissions, then choose **I've done it**. Microsoft offers no API for this step, and marks the connection as preview. |

About US$0 a month at lab use (see the README's cost section for the AI Gateway request allowance). Dehydrate removes the server, the gateway, the connection and the role assignments with the lab resource group; the Agent 365 gateway connection is tenant-wide and is listed for you to undo in the portal.

For anything that stays manual, see the [follow-up guide](follow-up-guide.md).

Everything is created in the tenant and Azure subscription you chose on **Connect**: the Log Analytics workspace, Microsoft Sentinel, the Defender portal connection and Perception's pay-as-you-go billing. Nothing is taken from another tenant or subscription. If the tenant already has Sentinel or Perception set up elsewhere (for example in another subscription), the app detects it and leaves it as it is.

### Verified so far

The app has run end to end in **one** tenant so far, which already had Microsoft Sentinel (a primary workspace in another subscription), Defender unified RBAC, Perception pay-as-you-go and Global Secure Access before the first run.

**Latest live run (13 December 2026, 0.3.24 and 0.3.25):**
- **Hydrate:** a full run from the command line built 28 of 32 steps with none failed. The Foundry resource hit one Microsoft error (HTTP 500) and succeeded when retried.
- **Your steps:** you finished the remaining guided steps yourself: the Defender portal connection, Purview DSPM for AI, and the AI agents on the VM. Defender discovered OpenClaw on the lab desktop.
- **Dehydrate (0.3.25, 7 minutes):** it removed everything the lab had recorded, and its final check found **nothing of the lab left that costs money**. (The check covered the lab's Azure resources and lab-named objects; it did not yet look at Perception pay-as-you-go, which in this tenant was on before the lab. From 0.3.26 it does.)
- **Leftover search:** a search across all earlier runs found two objects from the first lab (an Intune EDR policy and a device record). They were removed, the tenant-wide items were undone, and the app's own registration was removed. A final read-back found nothing the app had made.

The table below shows how each step has been proven:

| Step | Status |
| --- | --- |
| Lab group, personas, licenses, Temporary Access Pass, PIM roles, Intune auto-enrollment | Created by the app live. A new persona can take a few minutes to reach PIM: from 0.3.21 the app waits up to about four minutes and says so in the activity log, instead of stopping. From 1.0.17, when Microsoft answers 409 because it is busy with other changes in the tenant (licensing says "concurrent requests"), the app tries again for about two minutes, and the license step skips personas that already hold the license |
| Resource group, Log Analytics workspace, Entra diagnostic logs, budget alert, persona and operator Azure roles | Created by the app live |
| Microsoft Sentinel on the lab workspace | Created by the app live (new workspace in the lab subscription) |
| Shared Windows 11 desktop, Intune enrollment, Defender ↔ Intune | Created by the app live; the admin account signs in through Windows App |
| Defender for Endpoint onboarding (EDR policy) | Created by the app live by API; the VM onboarded (sensor running) |
| Your admin account's directory roles | Checked live; they were already held, so the assign path has not run live |
| Defender portal connection | Live as a **secondary** workspace (confirmed again in the 13 December run, with **Do it for me** and your sign-in); connecting as **primary** in a tenant without Sentinel has not run live |
| Defender unified RBAC | **Confirmed by you, or by Perception:** Microsoft has no API that shows whether a workload is active. From 0.3.24 the app counts it as done when Perception is already set up in the tenant, since Perception requires it. **Do it for me** reads and activates it through the Defender portal's own calls (community-documented, not yet checked live); otherwise you choose I've done it. Microsoft is turning it on in all tenants from late 2026, so new tenants mostly pass |
| Microsoft Perception | Checked live by the app (its pay-as-you-go entitlement); it was already on, so the guided setup has not been walked through in a new tenant |
| Perception's agents and the final readiness check (1.0.4) | Read live (13 December): the tenant's Perception agents were found by name, and the Recon Agent had none of its Graph permissions or Azure roles and no agent had Security Reader, which is what the new step grants. Granting has not run live yet |
| Agent 365 activation, Purview DSPM for AI policies | Checked by the app where the read is allowed (Agent 365 package catalog; audit, DLP and collection policies through read-only Exchange and Purview PowerShell), otherwise **confirmed by you**. Checked live in 0.3.20 with the app's own sign-in: the catalog read answers (Agent ID agents are listed), and audit, DLP and collection policies are all read |
| Global Secure Access activation and traffic profiles | Checked live; both were already on, so activation by the app has not run live |
| Global Secure Access client on the VM | Created by the app live (13 December, 0.3.24): the app made and assigned the Intune script, and Intune reported it ran successfully on the single-session lab VM. On a multi-session desktop the step is skipped by design |
| Defender for AI agents (Intune policy) | Created by the app live |
| Microsoft Foundry resource, project, model and access | Created by the app live; agent creation with an Entra agent identity proven live through the same API. On 13 December the app created the agent itself, Entra agent identity included, and Agent 365 listed it. A later live run was refused with `403` when creating the agent; 1.0.11 and 1.0.12 changed the wait and the roles and have not yet been confirmed live |
| MCP server behind Azure AI Gateway (lab option, 1.0.7) | Has not completed in a live tenant. A live run stopped at publishing the server through the gateway (Azure AI Gateway refused the first request limit; changed in 1.0.11). The fixes are covered by tests with scripted Azure answers, not yet by a live run |
| AI agents on the lab desktop (Defender discovery) | Live on 13 December: you installed OpenClaw on the VM, and the app's check found it in Defender's inventory |
| Dehydrate, the "nothing billable left" check and the leftover search | Live on 13 December with 0.3.25: every recorded object was removed with none failing, and nothing billable was left |
| Windows ARM64 and macOS installers | Built by the release workflow; not yet installed and run on those machines |

Everything is designed for a brand-new Diamond tenant, and the first run in one is the real test of the rows above that are not yet "created live".

## 6. Use the lab

**Lab overview** issues an 8-hour Temporary Access Pass for any persona (shorter or one-time if the tenant's pass policy requires it; shown once) and shows whether the desktop is ready. Connect to the VM through the Windows App (web client: https://windows.cloud.microsoft/) as **your own admin account** (it is a lab identity: VM administrator sign-in, desktop access and Sentinel Contributor on Azure, and the Billing, Security, AI and Agent ID Administrator roles, all assigned by Hydrate) or as `lab-user1`, `lab-user2` or `lab-endpoint`. With the default single-session desktop one person is signed in at a time: sign out (not just disconnect) so the next person can connect. A multi-session desktop lets up to four people in at once. A lab built before 0.3.9 had a personal desktop that only one lab user could use; run Hydrate once and the app rebuilds it as a shared desktop. Choose Stop the VM when you are done (shutting down from inside Windows does not stop the charges); it also switches itself off daily.

## 7. Dehydrate

Before you dehydrate, disconnect the lab workspace in Defender portal > Settings > Microsoft Sentinel > SIEM workspaces and pause or remove Perception agents and pay-as-you-go. The app lists these as portal steps: it connects the workspace for you, but does not disconnect it or change Perception billing. **Save cost** shows the disconnect reminder before it deletes the workspace.

Only one Hydrate, Dehydrate or Save cost runs on a lab at a time, across every app window and the command line: a second one is refused and names what is running. Type the lab ID to confirm.

- **Tenant-wide changes.** Each one is listed with what it affects, with **Undo** or **Leave as is**: your admin roles and subscription Owner, the Temporary Access Pass policy, the Intune enrollment scope, the Defender connection in Intune, unified RBAC, Perception (its second choice reads **Remind me to turn it off**), the Perception agents' access, Global Secure Access and its traffic profiles, Agent 365, the Agent 365 connection to Azure AI Gateway (MCP option) and Purview DSPM. Only Perception's pay-as-you-go defaults to **Undo**, because it bills. A policy you keep that also targets other groups stops targeting the deleted lab group.
- **What it removes.** The app deletes what it created, newest first (users and groups are also purged from the recycle bin, and the lab's Foundry resource is purged), removes PIM role assignments (an admin role whose lab assignment has ended and that someone else gave since is left as is), and restores settings it changed if they still hold the value the lab set. Anything you changed by hand since is left alone and listed with a portal link. A persona that still holds an admin role is released from it first, then deleted. An object that is already gone (for example an Entra device removed with its Intune record) is not listed.
- **Objects made on another computer.** Dehydrate also removes what carries this lab's marker but is not on this computer's record. The roles and permissions the lab gave from another computer (subscription Owner and admin roles, the Perception agents' access) are recorded on this computer when the page opens and listed under tenant-wide changes, each with **What Undo removes**. A grant that could not be checked makes the result **Not confirmed clean**; one whose check failed is checked again by the next Dehydrate, and a list that could not be read before the lab group was removed is reported by every later Dehydrate on this computer until you build the lab again, or until you look in Entra yourself and choose **I've checked these** on that line (command line: `grants-checked`). A grant found only once Dehydrate starts is never undone unasked: nothing is removed and you are asked again. When this computer has no record of the lab at all, and found none, the section reads **Dehydrate again**.
- **The result.** One line: **Clean** (everything the lab made is removed and nothing billable is left); **Clean, apart from** the changes only you can undo in a portal and those kept on purpose (you chose **Leave as is**, or another lab still uses them), each listed with what to do and, for a portal change, an **Open portal** button; **Not confirmed clean** when whether anything still costs money, or every grant made on another computer, could not be checked; **Almost clean** while Azure is still deleting something (Dehydrate again in 15 minutes to confirm); or **Not clean** with each item left and why, and what to do next. Your admin roles and subscription Owner are removed last, by the Dehydrate that removes everything else, because a retried delete may still need them. A setting that no longer exists in the tenant is closed as **Left as is**, and so is something that has the lab's name but not its marker (listed as **Check in the portal**) and Perception pay-as-you-go billed outside the lab resource group. A refused delete stays on the record: choose **Dehydrate lab** again (type the lab ID) to retry it. In the list of recorded changes before you start, portal-only changes are marked **You undo in portal**.
- **Permissions.** Deleting the lab desktop's Entra device needs `Directory.AccessAsUser.All` (added in 1.0.8) and a device administrator role (Global Administrator, Intune Administrator, Cloud Device Administrator or Windows 365 Administrator). A tenant set up with an older version shows a warning before Dehydrate: choose **Set up this tenant again** on **Connect** once.

When nothing is left, **Remove the tenant setup** (the last section of the Dehydrate page) deletes the app registration, but only one you alone own (one another admin set up or co-owns is left in place and named, and your own consent to it is removed), and forgets the lab. It waits while the last Dehydrate, in the window or the command line, could not remove everything, because the next Dehydrate needs that access. **Forget** on the Labs page removes the lab from this computer only and never changes the tenant.

## Troubleshooting

| Symptom | Next action |
| --- | --- |
| macOS: "E7 Lab Hydrator is damaged and can't be opened" | Choose **Cancel**, then in Terminal: `xattr -cr "/Applications/E7 Lab Hydrator.app"`. See [install guide](install-for-colleagues.md#on-a-mac) |
| The Purview check says PowerShell was not found | PowerShell 7 is optional, and tenant setup does not use it. On a Mac, open **This computer** in the sidebar and choose **Fix everything** (or run `cli prereqs`), or `brew install --cask powershell`. On Windows the app uses Windows PowerShell; PowerShell 7's own **Install** button adds it (Windows asks for administrator approval). Or confirm the Purview step in the portal |
| A network row says a proxy or firewall answered instead of Microsoft | Something on this network put its own page (or a proxy sign-in request) in place of Microsoft's answer. Ask IT to allow the address the row names, then choose **Check again** |
| The app says your organisation's PowerShell policy blocks its scripts | A policy (AllSigned, or Constrained Language mode from WDAC or AppLocker) stops the app's PowerShell scripts. Only the optional Purview check uses them: confirm that step in the portal instead. Tenant setup and the lab do not use PowerShell |
| The app names a proxy auto-configuration (PAC) script | The app cannot use a PAC script. Set the `HTTPS_PROXY` environment variable to the proxy's address (IT can tell you which), then start the app again |
| Sign-in: redirect URI mismatch | The registration needs Mobile and desktop redirect `http://localhost` only. Rerun tenant setup. |
| Step blocked: "Missing lab value" | An earlier step has not finished. Choose **Continue hydrating**. |
| Step blocked: object exists but not created by this lab | Rename or remove the existing object, or for a persona, deselect it in Lab options. Forgetting the lab does not help: adding the tenant again continues the same lab, and persona names do not include the lab ID. |
| Azure step fails with authorization error | You need Owner (or Contributor + User Access Administrator) on the subscription. |
| Guided step does not verify | Portal changes can take a few minutes to appear in Graph. Wait, then verify again. |
