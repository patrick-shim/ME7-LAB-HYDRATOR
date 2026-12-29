# Follow-up guide: the parts you finish by hand

The app builds the lab end to end where Microsoft offers an API. A few settings exist only in an admin portal. For the sections below, this guide gives the exact clicks, what you should see when it's done, and how the app checks it; in the app these steps show as **Your turn**, with the clicks and a link to the right portal page. Agent 365, the MCP gateway connection in Agent 365, Purview DSPM and the check that Defender sees the AI agents on the lab VM are **Your turn** steps too. The app checks them itself where Microsoft allows a read (see each section) and otherwise counts your **I've done it**. The Frontier preview is part of the Agent 365 step's instructions.

Sign in to the portals as the lab tenant's admin account. The app opens them in the Edge profile signed in to the lab tenant, or in an Edge InPrivate window if you chose that on the Connect page.

## Defender for Endpoint onboarding policy (only if the app's API call is refused)

The app creates the "Auto from connector" EDR policy itself, and if that is refused it copies an existing one. You only need these steps if the step shows **Your turn** with the reason the API gave.

1. Intune admin center > **Endpoint security** > **Endpoint detection and response** > **Create policy**.
2. Platform **Windows**, profile **Endpoint detection and response** > **Create**.
3. Name it `ME7 Lab <id> EDR onboarding`.
4. Set **Microsoft Defender for Endpoint client configuration package type** to **Auto from connector**.
5. Assign it to `LAB-ME7-<id>` and choose **Create**.
6. In the app, choose **Check now**.

**Done when:** the policy is assigned to the lab group. Within about 30 minutes the VM shows in Defender > **Assets** > **Devices**, and the `Sense` service runs on it. To speed this up, run **Sync** on the VM: Settings > Accounts > Access work or school > Info. The step offers the advanced hunting query **Is the lab VM (me7-MMDD-HHMM…) reporting to Defender for Endpoint?** (also under [AI agents on the lab VM](#ai-agents-on-the-lab-vm-defender-discovery)) to see it there.

## Connect the workspace to the Defender portal

**Do it for me** does this in the app's Defender window. If you prefer the portal:

1. Open https://security.microsoft.com/sentinelsettings/siem-workspaces (Defender > **System** > **Settings** > **Microsoft Sentinel** > **SIEM workspaces**).
2. Find `law-me7lab-<id>`, click **⋮** next to it, then **Connect**.
3. Choose **Connect and set as primary** instead only if no workspace in the list says Primary.

**Done when:** the workspace shows **Connected**. The Defender XDR connector appears on the workspace a few minutes later, and that is what **Check now** checks.

## Defender unified RBAC

**Do it for me** does this in the app's Defender window: for each workload (Defender for Endpoint, Office 365, Identity and Cloud Apps) that is not active yet, it imports that workload's existing roles (so nobody loses access), activates it and waits until Defender shows it active. A workload the tenant cannot activate, usually because it is not licensed, is reported and the others go on. Perception's agents read every active workload, so activate them all. If it cannot, it changes nothing it is unsure of and leaves these steps. If you prefer the portal, open https://security.microsoft.com/mtp_roles.

1. Defender portal > **System** > **Permissions** > **Microsoft Defender XDR** > **Roles**. Scroll to the top of the page and choose **Workload settings** (or **Settings** > **Microsoft Defender XDR** > **Permissions and roles**).
2. Turn on each workload that is off (**Microsoft Defender for Endpoint**, **Microsoft Defender for Office 365**, **Microsoft Defender for Identity**, **Microsoft Defender for Cloud Apps**) and confirm **Activate**. Leave a workload that is already on as it is.

**Done when:** every workload shows **Active**. Graph can list the unified RBAC roles but not whether a workload is active. The app marks this step done by itself when Microsoft Perception is already set up in the tenant (Perception setup requires unified RBAC); otherwise choose **I've done it**.

Microsoft Sentinel is activated for each workspace on the same **Workload settings** page; **Do it for me** activates the four Defender workloads only. The final Perception check notes when no agent of Perception has its Defender role on the lab's workspace, which means the workspace is not active in unified RBAC. If **Perception** > **Set up Perception** then shows Microsoft Sentinel as not active, activate the lab's workspace under **Workload settings**.

## Defender EASM in Exposure Management

With the Defender EASM option. **Do it for me** does this in the app's Defender window: it reads which workspace is connected, connects the lab's and checks that Defender shows it. The values are this lab's own, read when you choose it. The tenant has one such connection. A workspace that was deleted, such as an earlier lab's, is replaced; one that still exists is left alone, and the step says so. Defender lets the connected workspace be changed only 24 hours after it was connected. When you build a new lab sooner, the step says from when it works; the rest of the lab does not need it. When the app cannot make the change, the step stays yours, with these steps and the values to copy:

1. Defender portal > **Exposure management** > **Initiatives** > **External Attack Surface Protection** > **Open initiative page**.
2. Choose **Connect data source**, then **Connect your MDEASM workspace**. If another workspace is connected and nobody needs it, choose **Switch data source** instead.
3. Enter the four values the step shows (**Resource Name**, **Subscription ID**, **Resource Group Name**, **Region**) and choose **Connect**. *Resource Not found* means that one of them is mistyped: use the copy buttons. **Connect** stays off until 24 hours after another workspace was connected.
4. In the app, choose **I've done it**.

It needs a Global Administrator or the Defender permission **Core security settings (manage)**.

**Done when:** the page says that the workspace is connected. The first data can take up to 32 hours; [Defender hunting](guide.md#defender-hunting) says when it is there.

## Perception readiness (before the wizard)

The step **Check Perception's prerequisites** reads each item and lists it as **Done**, **Missing**, **Your choice** (it costs money) or **Check yourself**. It changes nothing. Fix what is Missing, as listed below. The app then checks the step by itself: a run that is still going goes on with the steps that waited for it; after the run has ended, choose **Continue hydrating**.

1. **Security Administrator** for your admin account: the step that gives your admin account the lab's roles grants it. Otherwise activate it in Entra admin center > **Roles and administrators**.
2. **Unified RBAC on every workload:** Defender portal > **System** > **Permissions** > **Microsoft Defender XDR** > **Roles** > **Workload settings**: every workload shows **Active**.
3. **The lab workspace in the Defender portal:** the step **Connect the workspace to the Defender portal**.
4. **The right to grant the agents Azure roles:** Owner, User Access Administrator or **Role Based Access Control Administrator** on the lab subscription. The Recon agent needs Reader, Key Vault Reader, Log Analytics Reader and Security Reader there, and the Web App Risk Reduction agent Reader (for its agent identity and for its agent user). The Attack Investigation agent needs Microsoft Sentinel Reader on the lab's Log Analytics workspace.
5. **Check yourself:** Defender portal > **System** > **Settings** > **Microsoft Sentinel** > **SIEM workspaces**: for the Sentinel data lake the lab workspace must show **Primary**. If another workspace is Primary, Perception still runs, but data lake agents read that workspace.
6. **Your choice:** the Defender CSPM plan (about US$5 per billable resource a month) and Defender for Servers Plan 2 (about US$15 per server a month), in Defender for Cloud > **Environment settings** > the lab subscription > **Defender plans**. Only the agents that read them need them.

## Microsoft Perception

Open https://security.microsoft.com/ (Perception is on the home page).

1. Defender portal > **Perception** > **Set up Perception**.
2. Review the cost estimate, then **Enable pay as you go**. Bill it to the lab subscription and `rg-me7lab-<id>`.
3. Pick only the agents you want; billing is per agent outcome.
4. Give `lab-analyst` run and view access.
5. Set up the **Recon Agent** too (Perception > **Agents** > **Recon Agent** > **Set up**, which creates its agent identity). You do not need to run Microsoft's `ReconAgent-Permissions.ps1` script: the next step does that.
6. Set up the **Incident Remediation Agent** and the **Threat Hunting Agent** the same way (Perception > **Agents** > the agent > **Set up**), when your tenant offers them. Both are in preview, so the page may not list them yet. The app grants them nothing.
7. If you set up **Attack Investigation**, choose **Allow agents to access all device groups** and **Allow agents to access Sentinel data** in the wizard.

**Done when:** Perception lists your agents as running. The app then finds the pay-as-you-go entitlement itself.

## Perception's agents: the access setup leaves out

In the app: the step **Give Perception's agents the access setup leaves out**, right after Perception's setup. It is automatic. It finds each agent's Entra agent identity by name and grants only what is missing:

| Agent | What the app grants | Why |
| --- | --- | --- |
| Recon Agent (its agent identity) | Microsoft Graph application permissions User.Read.All, Organization.Read.All, GroupMember.Read.All, Application.Read.All, DelegatedPermissionGrant.Read.All, Policy.Read.All, RoleManagement.Read.Directory and AuditLog.Read.All; Azure Reader, Key Vault Reader, Log Analytics Reader and Security Reader on the lab subscription | It maps attack paths across the directory and the subscription. Without these Perception shows it as **Configuration needed** |
| Attack Investigation Agent (its agent user) | Entra Security Reader, and Microsoft Sentinel Reader on the lab's Log Analytics workspace `law-me7lab-<id>` | Security Reader for app governance alerts in its investigations; Sentinel Reader for Sentinel data in a workspace that Defender unified RBAC does not cover, such as the lab's |
| Web App Risk Reduction Agent (its agent identity and its agent user) | Azure Reader on the lab subscription, once for each | It reads the web apps it protects (the lab's Juice Shop) in the subscriptions that host them. Perception signs in to Azure as the agent user, so the agent user needs the role as well as the identity |
| Risk Reduction Agent (its agent identity and its agent user) | Entra Security Reader, once for each | Microsoft asks for it on the agent identity itself, under the heading for the agent user's roles. Perception's agents read Microsoft Graph and Defender as their agent user, so the app gives it to both |

The app needs Privileged Role Administrator (Global Administrator has it) and Owner on the lab subscription, and the lab app's AgentIdentity.Read.All and AppRoleAssignment.ReadWrite.All permissions (a tenant set up without them: **Set up this tenant again** on **Connect**). If a grant is refused, the step says which role is missing.

To do it by hand instead: Microsoft's `ReconAgent-Permissions.ps1` script (linked from the Recon Agent's setup page) for the Graph permissions; Azure portal > the lab subscription > **Access control (IAM)** > **Add role assignment** > **Members**: select the agent's identity, for the Recon agent's four Azure roles and the Web App Risk Reduction agent's Reader, and add the same Reader for the Web App Risk Reduction agent's agent user; Azure portal > the lab's Log Analytics workspace > **Access control (IAM)** > **Add role assignment** > **Microsoft Sentinel Reader** > **Members**: select the Attack Investigation agent's user; Entra admin center > **Roles and administrators** > **Security Reader** > **Add assignments** for Security Reader (for the Risk Reduction agent, add its agent identity and its agent user).

**Done when:** the step shows Done. In Perception > **Agents** the Recon Agent no longer says **Configuration needed**.

## Perception is ready: the final check

In the app: the step **Check that Perception is ready to use**. It changes nothing and passes only when all of these are true: pay-as-you-go is on, Perception's API lists its playbooks, at least one agent is set up and every agent that is set up is enabled in Entra, every agent that is set up has the access above, each agent user that Perception gives a Defender role is in one, no enabled Conditional Access policy blocks agents, and, once the lab's workspace holds the agents' sign-in records, no sign-in of an agent failed in the last day without a success after it and no account signs in to Azure without an Azure role that lets it read the lab subscription. The Recon, Attack Investigation, Incident Remediation and Threat Hunting agents are optional: when one is not set up, the check says so and where to set it up, and still passes. Each line that fails says where to fix it. Fix it. The app then checks the step again by itself, every 20 seconds while the Hydrate page is open, or at once with **Check now**. Choose **Continue hydrating** only when a line says **Still missing**: the app then gives the agents that access.

If a Conditional Access policy blocks agents, open Entra admin center > **Conditional Access** > **Policies**, open the policy the check names and exclude Perception's agents (or turn the policy off in the lab tenant). The check reads the policy's exclusions, so it passes once every agent is excluded. A policy that blocks only what Microsoft rates risky does not stop the check: it names the policy, because it can still block an agent later.

If an agent user has no Defender role, the app cannot give it: Perception makes that role when the agent is set up. Open Defender portal > **System** > **Permissions** > **Microsoft Defender XDR** > **Roles** and look for the role named **Agent** that holds the agent's user, and open **Perception** > **Agents** for the agent's setup.

If a sign-in of an agent fails, the check names the account, the resource and Entra's error code. **Entra ID** > **Sign-in logs** shows the sign-in with its reason, and the check says so itself when the code means that a Conditional Access policy blocked it. An agent signs in only when Perception runs it, so after you have removed the cause the line stays until that account signs in to the resource again, or until a day after its last failed sign-in. After that day the check passes and names the agent in a note.

If the check says that an account signs in to Azure but has no Azure role on the lab subscription, the account that signs in holds no Azure role in the subscription at all, or the agent's Azure role is with its other account (the agent identity or the agent user). Either way it finds none of the lab's resources there, or only single ones. Open Azure portal > **Subscriptions** > the lab subscription > **Access control (IAM)** > **Add role assignment**, give the account the check names **Reader**, then choose **Check now**. For an agent whose account signs in to Azure with roles on single resources only (Defender's role on the lab's workspace, for example) the check passes and adds a note: give that account Reader only if the agent does not find the lab's resources in Azure.

The check reads the agents' sign-in records of the last 7 days in the lab's workspace; while it cannot read them yet it says so and still passes.

## Your web apps at your domain: one card, three stops

In the app: the card **Connect your web apps to your domain** on the Hydrate page. It comes up when the lab has Juice Shop, and covers Juice Shop, Juice Shop behind the WAF, DVWA and WebGoat, whichever the lab has. In the list of steps it stands for up to three: Juice Shop's DNS records, those of Juice Shop behind the WAF, and those of DVWA and WebGoat.

The card goes in the order the work can be done, so you visit Perception twice and your DNS once.

First it asks for **your domain**. Enter it at any time, also while Hydrate runs: only the steps that need the domain wait (up to 9 of 65), and the run that is going builds them once you have entered it. The card shows the address each app gets, and **Change the names** changes them. **Go on without a domain** turns off what needs one (Juice Shop behind the WAF, DVWA, WebGoat and Defender EASM); Juice Shop then opens at its Azure address.

1. **Azure addresses.** The app gets them. While a value is missing the card says so: wait for it, and you add everything in one visit. You can fetch the codes of the next stop meanwhile.
2. **Perception codes** (only for Perception's pen test). Choose **Open the Defender portal** and open **Perception** > **Agents** > **Web App Pen Test Agent** > **Approved targets**. For each address choose **Add**, enter it (**Copy** beside it), choose **No subdomains** and **Save**. Copy its code under **Verification token** and paste it in the card, which keeps it at once. Without the pen test, choose **Skip, I don't use the pen test**.
3. **DNS records.** The card looks up who keeps your domain's DNS and shows what fits. If it is wrong or could not tell, the button beside it changes that.
   - **At Cloudflare:** choose **Save file**, then **Open Cloudflare DNS**, choose your domain and **Import and Export**, and select the file under **Import DNS records**. The file keeps the CNAME records at **DNS only**. To add records by hand instead, open an address below.
   - **At any other provider:** add each record with its type, name and value. Most providers want the short name, such as `juice`; some want the full one shown under it. Leave a proxy or CDN off for the CNAME records.
   - **When someone else looks after your DNS:** **Copy as a message** gives you the list as text, and **Save file** a zone file that many providers can import.
4. **Verify.** Open **Approved targets** again, select each address and choose **Verify**. If it says **Failed verification**, wait five minutes and choose it again. Then choose **I've done it**: Perception does not tell the app.

Good to know:

- A record that is there with another value opens by itself in the card, with what to change.
- A **CAA** row appears when your domain allows only some certificate authorities and DigiCert, which issues the free certificates, is not one of them. Add one more CAA record as the row says (flags `0`, tag `issue`, which Cloudflare calls **Only allow specific hostnames**, value `digicert.com`) and keep the ones you have.
- The four **NS** records hand one name of your domain, such as `lab.contoso.com`, to the lab's DNS zone in Azure, where the app writes every record of DVWA and WebGoat. If your domain already has records under that name, choose another name under **Change the names** first: once the NS records are there, the old ones are no longer found.

**Done when:** every record is found. The app looks every 20 seconds. A run that is still going goes on by itself; after the run has ended, choose **Continue hydrating**. Juice Shop then gets its certificate in 5 to 15 minutes, Juice Shop behind the WAF in up to an hour. Until then the address does not open in a browser; a connection error such as ERR_CONNECTION_RESET is expected.

The records stay right after Dehydrate and the next Hydrate while the Juice Shop home is kept (Dehydrate's default). When a Dehydrate removes the home, it lists the records for you to remove. Remove the NS records then: records that point at a DNS zone that is gone could let someone else answer for the name.

To use another domain later, or one after all, open the step **Add Juice Shop's DNS records at your DNS provider** in the list while nothing runs, and choose **Use another domain** or **Use a domain of mine**.

From the command line: `web-addresses` (see [the command line guide](cli.md)).

## Defender for Identity: activate the lab's sensor (only if Microsoft Graph refuses it)

In the app: the step **Watch the domain with Defender for Identity**, only with the Active Directory and Defender for Identity option. The app activates the sensor on the lab's domain controller itself through Microsoft Graph. Some demo tenants refuse that API although the lab app has the permission; there the step shows **Your turn** with these clicks.

1. Defender portal (security.microsoft.com), as a Security Administrator: **Settings** > **Identities** > **Sensors**, the item **Domain controller ready for activation** (or the **Activation** tab).
2. Select the lab's domain controller, `me7dc-MMDD-HHMM` (such as `me7dc-1221-2100`; the step names it), and choose **Activate**.
3. Activate only that one. A domain controller of an earlier lab can still be listed there after its Dehydrate, because Defender keeps a removed server's record until it is inactive after 7 days. That server is gone: leave it.

**Done when:** after **Check now** or **Continue hydrating**, the step sees the sensor run from the activity Defender for Identity records on the domain controller, read through advanced hunting (in the tenant the app was tested in, about 30 to 40 minutes after **Activate**). The next step then sends the identity signals by itself. For alerts soon after, turn on **Settings** > **Identities** > **Adjust alert thresholds** > **Recommended test mode**, and tag `me7lab-honeytoken` as a honeytoken under **Settings** > **Identities** > **Entity tags**; the **Active Directory** page has a button for each.

## Global Secure Access

The app activates Global Secure Access, enables the Microsoft and Internet traffic profiles and assigns both to the lab group (a profile assigned to nobody reaches nobody). The client supports one interactive session per machine. New labs get a single-session desktop, and Intune installs the client on it. A lab saved earlier with a multi-session desktop: choose **Lab options > Desktop type > Single-session** and hydrate again (this rebuilds the VM), or install it on another single-session Windows device from https://aka.ms/GlobalSecureAccess-windows. If your account lacks Global Secure Access Administrator, do the first part in the Entra admin center:

1. Open https://entra.microsoft.com/#view/Microsoft_Azure_Network_Access/Welcome.ReactView (**Global Secure Access** > **Get started**) and choose **Activate**.
2. **Connect** > **Traffic forwarding**: turn on **Microsoft traffic profile** and **Internet access profile**.
3. In each of the two profiles, **Assignments** > **User and device assignments** > **View**: choose **Selected users and devices**, add the lab group `LAB-ME7-<id>`, then **Save**. Skip this when the profile is assigned to all users. The step names the exact group when the app could not assign it, or when Microsoft does not say who a profile is assigned to.

**Done when:** Get started shows Global Secure Access as activated and both profiles are on and assigned to the lab group or to all users. In the app the two Global Secure Access rows turn Done within about a minute; choose **Check now** to read them at once. The client step shows as done without installing anything if the lab has no VM or uses a multi-session desktop.

## Agent 365: activate and accept the terms (Global Administrator)

In the app: the **Activate Agent 365 for the tenant** step, after the Foundry agent. The app reads the Agent 365 catalog (permission CopilotPackages.Read.All) and marks the step Done when the lab agent is listed. If that read is refused, choose **I've done it** when the end state below is true. Agent 365 is part of E7: activating it adds no charge.

Agent 365 must be activated once per tenant. Until it is, published Foundry agents don't appear in the Agent 365 registry, and Defender's Security for AI isn't turned on.

1. Microsoft 365 admin center (admin.cloud.microsoft) > **Agents**.
2. Follow the Agent 365 activation prompt and accept the terms.

**Done when:** **Agents** > **All agents** lists the tenant's agents. The lab's Foundry agent `me7lab-<id>-helpdesk` shows there.

## Frontier preview (Global Administrator)

Shown in the app as the last instruction of the Agent 365 step. The app does not verify it.

The **Shadow AI** page, which lists unmanaged agents such as OpenClaw found on devices, is part of the Frontier preview.

1. Microsoft 365 admin center > **Copilot** > **Settings** > **Frontier**.
2. Opt the tenant in.

**Done when:** **Agents** shows a **Shadow AI** page. Agents installed on a device never appear under **All agents**. Defender for Endpoint discovers them once the device is onboarded and the agent has run; they then show in Defender > **Assets** > **AI agents** > **Local agents** and on the Shadow AI page.

Blocking OpenClaw from the Shadow AI page creates the Intune policy "A365 - Block OpenClaw". That policy also blocks other Node.js-based agents.

## Agent 365: discover the gateway's MCP servers (Global Administrator)

In the app: the **Let Agent 365 discover the gateway's MCP servers** step, only when the lab has the MCP server option on. Microsoft offers no API for it, so the app cannot check it: choose **I've done it** when the end state below is true. Microsoft marks this connection as preview.

1. Microsoft 365 admin center (admin.cloud.microsoft) > **Agents** > **Settings** > **Gateways**. Sign in as a Global Administrator; an AI Administrator cannot do this.
2. Turn on **Microsoft Azure** and accept the permissions. This is a one-time consent for the tenant.

**Done when:** after a few minutes, **Agents** > **Tools** > **MCP servers** lists the lab's weather server (**ME7 Lab \<lab id\> weather**) with source **AI Gateway** and the lab's gateway (aigw-me7-\<month, day, hour and minute of the lab id, as 1221-2100\>-\<first 4 characters of your tenant id\>) as publisher. Refresh the page if it is not there yet.

## The sample agent: where to chat with it

Hydrate builds the Foundry agent `me7lab-<id>-helpdesk`. With the MCP server option on, it also gives the agent the weather tool and asks it about the weather once. Then the app publishes the agent to Teams and Microsoft 365 Copilot as **ME7 Lab helpdesk \<id\>**. Every place below uses the same agent, model and tools. If Foundry kept an agent of the usual name that it cannot delete, the lab's agent is `me7lab-<id>-helpdesk-<yymmddHHMM>` instead: **Agent chat** names the one in use.

- **In the app:** **Agent chat**. Type a question, or pick a suggestion. Each answer shows the tools the agent called through the gateway, with what each sent and got back. **New conversation** starts again. On the command line: `cli agent-chat --lab <lab> --message "What is the weather in Seattle?"`; pass the `CONVERSATION` line it prints as `--conversation <id>` to go on in the same conversation.
- **In Foundry:** https://ai.azure.com > project `lab-<id>` > **Agents** > `me7lab-<id>-helpdesk` > **Playground**.
- **In Microsoft 365 Copilot:** https://m365.cloud.microsoft/chat > **Agents** > **Your agents** (or **Built by your org** once an organization-wide agent is approved) > **ME7 Lab helpdesk \<id\>**.
- **In Teams:** **Apps** > search for **ME7 Lab helpdesk \<id\>**.

A newly published agent can take up to an hour to show in Copilot. Teams can list it hours after Copilot does (seen live: more than three hours); until then, use it in Copilot. Even once Teams lists it, a Teams chat with it can stay silent while Copilot answers (seen live on the day of a publish); use Copilot then, and try Teams again later. Copilot and Teams answer without streaming or citations, and files you upload there do not reach the agent.

**How the lab names its agent, and what it cleans up.** Everything the lab makes for its sample agent carries the lab id, so you can find it by that id:

| What | Name | Where to see it |
|---|---|---|
| Foundry agent | `me7lab-<id>-helpdesk` | Foundry portal > project `lab-<id>` > **Agents** |
| Teams and Microsoft 365 Copilot app | **ME7 Lab helpdesk \<id\>** | Teams admin center > **Teams apps** > **Manage apps**; Microsoft 365 admin center > **Agents** > **All agents** |
| Entra agent blueprint | `<Foundry resource>-lab-<id>-me7lab-<id>-helpdesk-<5 characters>-AgentIdentityBlueprint` (the Foundry resource is `aif-me7lab-<id>-<tenant>`) | Entra admin center > **Entra ID** > **Agents** > **Agent blueprints** |
| Entra agent identity | listed under its blueprint | Entra admin center > **Entra ID** > **Agents** > **Agent identities** |

Foundry makes the blueprint and its agent identity and names them itself; no app can choose those names. The 5 characters are the start of the agent's id, and the Teams app's id starts with the same 5. The project has one more blueprint of its own, `<Foundry resource>-lab-<id>-AgentIdentityBlueprint`. A lab keeps one agent: one agent blueprint and one Teams app. Each new agent (after a Dehydrate and Hydrate, or when the agent is made again) gets a new blueprint and a new Teams app with the same name, and Microsoft keeps the earlier ones; a Teams chat with an earlier copy never answers. So:

- **Hydrate** deletes the Teams copies and agent blueprints of the agents the lab had before, right after it publishes the current one, and the publish step says what it deleted and names the current blueprint. It tells the current app apart by its version, by the agent that answers in it and by its id, and deletes nothing when it cannot tell for sure: then the step names the earlier copies and where to delete them by hand.
- **Dehydrate** deletes every Teams copy and blueprint with the lab's name once it has deleted the agent. Deleting a blueprint deletes its agent identity too (Entra keeps both restorable for 30 days). The Entra admin center cannot delete an agent identity on its own: delete its blueprint.
- Deleting the Teams copies needs the lab app's **AppCatalog.ReadWrite.All** permission; deleting a blueprint needs a Global Administrator, Agent ID Administrator or Cloud Application Administrator role on your account. A tenant set up without that permission: choose **Set up this tenant again** on **Connect** once, as a Global Administrator. Until then the app names what is left and where to delete it: the Teams admin center > **Teams apps** > **Manage apps** > search **ME7 Lab helpdesk \<id\>** > open the copy whose app version the app names (the agent in use has the same name, so check the version) > **Actions** > **Delete**, and **Entra ID** > **Agents** > **Agent blueprints**.
- Microsoft's Teams service can list an older copy that it cannot delete (it answers that the app's tenant does not match yours, and the Teams admin center does not open it). The app says so in the publish step and does not list it as a change again, so the plan can finish. Leave it: it never answers and costs nothing. A delete that Microsoft refused for a role is not listed again either; only a delete that failed on Microsoft's side is tried once more on a later day.

In Teams, use the current version, which the publish step names; add the current one from **Apps** (search for **ME7 Lab helpdesk \<id\>**) and chat in the new chat it opens; a chat with an older copy stays silent, and Teams may not let you remove that copy. Do not approve an older version that waits in the Teams admin center for approval.

**If the app's Publish step is refused**, publish by hand. This needs Foundry Project Manager on the Foundry resource, which the lab does not give: https://ai.azure.com > project `lab-<id>` > **Agents** > `me7lab-<id>-helpdesk` > **Publish** > **Microsoft 365 Copilot and Teams**. Then mark the step done in the app.

**Removing it.** Dehydrate takes an agent published for you out of Teams and Microsoft 365 Copilot, then deletes it in Foundry, so the published entry stops answering, and deletes its Teams copies and agent blueprints (see above). Microsoft 365 Copilot can list the agent for a while longer; to take it off the list yourself:

- Published for you: in Microsoft 365 Copilot, **Agents** > the agent > **Remove**. In Teams, **Apps** > **Manage your apps** > the agent > **Remove**.
- Shared with your organization: Microsoft 365 admin center > **Agents** > **All agents** > the agent > **Remove** (or **Block**).
- Anything Microsoft refused to delete is named in the Dehydrate result, with where to delete it.

## Approve the sample agent for your organization (Global Administrator or AI Administrator)

In the app: the **Approve the sample agent for your organization** step. It waits for you only when **Lab options** > **Share the sample agent with your organization** is on (`cli options --lab <lab> --agent-share org`). Without that option the agent is published only for you and needs no approval. Microsoft offers no API for the approval, so choose **I've done it** when the end state below is true. Each app version waits for its own approval: when Hydrate publishes the agent again (for example after it was made again), the step waits for you again and names the version to approve.

1. Microsoft 365 admin center: https://admin.cloud.microsoft/?#/agents/all/requested (**Agents** > **Requests**).
2. Select **ME7 Lab helpdesk \<id\>** with the version the step names (an older version may still be listed; leave it) and choose **Publish to store**.
3. Choose who gets it (for the lab, **All users**), no pre-install, the default security template (**Default protection for agents**), accept its permissions, and choose **Publish**.

**Done when:** the page says **You published ME7 Lab helpdesk \<id\>**, and the agent shows under **Agents** > **All agents**. Within an hour everyone in the tenant finds it in Microsoft 365 Copilot under **Agents** > **Built by your org**.

## Purview Data Security Posture Management

In the app: the **Turn on Purview DSPM for AI policies** step. The app reads whether auditing is on and whether the policy **DSPM for AI: Detect sensitive info added to AI sites** exists and is on, through Exchange Online and Security & Compliance PowerShell (permission Exchange.Manage, Get-* cmdlets only; with the ExchangeOnlineManagement module, or the same read-only calls made directly where the module cannot be installed), and lists what is still missing. If the read is refused, choose **I've done it** when the end state below is true. Start at https://purview.microsoft.com/dspm/tasks.

DSPM's **AI observability** page lists the Agent 365 agents automatically. DSPM watches AI use in browsers and Microsoft 365, not agents installed on a device. The one-click policies are created only in the portal:

1. Purview portal > **DSPM** > **Tasks and actions** > **Setup tasks**.
2. If **Activate Microsoft Purview Audit** has no green check, open it and turn auditing on. Audit data takes up to a day to appear.
3. Open **Extend your insights for data discovery** and choose **Create policies**. It adds three policies, all in audit mode with no effect on users: **DSPM for AI: Detect sensitive info added to AI sites** (data loss prevention), **DSPM for AI - Detect when users visit AI sites** (insider risk management) and **DSPM for AI - Detect sensitive info shared in AI prompts in Edge**. They need no pay-as-you-go billing.
4. Leave **Set up pay-as-you-go billing** and **Secure interactions in Microsoft Copilot experiences** as they are unless you have decided on that cost: capturing prompts from Copilot in Fabric, Security Copilot and other AI apps needs pay-as-you-go billing. The app never turns it on.

**Done when:** the panel says **Your policies have been created**, and the task shows a green check. The app does not ask for **DSPM for AI - Capture interactions for Copilot experiences**, because that policy needs pay-as-you-go billing.

## AI agents on the lab VM: Defender discovery

The app runs this check itself while the step waits (during a run between its steps, so a long step can delay that; every 20 seconds on the Hydrate page after it), and when you choose **Check now**. To watch for it yourself in Defender:

1. Connect to the lab VM (**VM and users** > **Open Windows App (web)**) and stay signed in for a few minutes. With the lab option **Install Claude Desktop and OpenClaw on the VM** (on for new labs), both start by themselves when you sign in: Claude Desktop opens its sign-in window, and the OpenClaw gateway runs in the background. Without it, start an AI agent such as OpenClaw yourself and leave it running. Defender lists an agent once it has seen the agent's process running.
2. Open advanced hunting: https://security.microsoft.com/v2/advanced-hunting (Defender > **Investigation & response** > **Hunting** > **Advanced hunting**).
3. Paste one of the queries below into the query editor and choose **Run query**.

In the app, each query is on the step with a **Copy query** button and already holds your lab ID. `cli queries --lab <lab> --step local-agents` prints them too. If you copy them from here, replace `me7-MMDD-HHMM` with the name of your lab's VM. Each query sets its own time range, at most the last 30 days.

The queries find the lab's VMs by the start of their name, `me7-MMDD-HHMM`: a VM that a rebuild had to rename ends in `-2` to `-9`, and Defender can report the computer name with its domain after it. The app's own check matches the same way.

The app builds the queries from the lab, each time it shows the step, so they follow the lab after a Dehydrate and a new hydrate. Advanced hunting keeps 30 days of records, so a deleted VM's records stay there for up to 30 days under the same name. So the app records the time when it starts building a new VM, and when a Dehydrate that finished removes the lab. The lab's queries and the app's own check then leave out everything from before that time, with one more line after the time range, for example:

```kusto
| where Timestamp > datetime(2026-12-14T04:05:09Z)
```

The tenant-wide query never has that line. The lab queries below are without it. After a rebuild, copy them from the app, or add the line with the time the VM was built.

**AI agents Defender found on the lab VM (me7-MMDD-HHMM…)**, the same check the app makes. No rows yet means Defender has not reported an agent on the VM; that can take a few hours after the agent starts.

```kusto
// AI agents that Defender for Endpoint found on the lab's VMs (names starting with me7-MMDD-HHMM)
AgentsInfo
| where Timestamp > ago(30d)
| where Platform == "LocalAgents"
| summarize arg_max(Timestamp, *) by AgentId
| where tostring(LifecycleStatus) !in~ ("Deleted", "Uninstalled")
| extend AgentMetadata = RawAgentInfo.localAgentMetadata
| extend Device = tostring(AgentMetadata.deviceName), Agent = column_ifexists("AgentName", column_ifexists("Name", ""))
| where Device startswith "me7-MMDD-HHMM"
| project LastSeen = Timestamp, Agent, Vendor = tostring(AgentMetadata.vendor), Version, Device,
          Process = tostring(AgentMetadata.relatedProcess), Account = tostring(AgentMetadata.accountName)
| sort by Agent asc
```

**Every local AI agent Defender found in this tenant**, with the device name Defender reports. Use it when the first query shows nothing, to see whether the VM reports under another name.

```kusto
// Local AI agents that Defender for Endpoint found on any device in this tenant
AgentsInfo
| where Timestamp > ago(30d)
| where Platform == "LocalAgents"
| summarize arg_max(Timestamp, *) by AgentId
| where tostring(LifecycleStatus) !in~ ("Deleted", "Uninstalled")
| extend AgentMetadata = RawAgentInfo.localAgentMetadata
| project LastSeen = Timestamp, Device = tostring(AgentMetadata.deviceName), Agent = column_ifexists("AgentName", column_ifexists("Name", "")),
          Vendor = tostring(AgentMetadata.vendor), Version, Process = tostring(AgentMetadata.relatedProcess)
| sort by Device asc, Agent asc
```

**Is the lab VM (me7-MMDD-HHMM…) reporting to Defender for Endpoint?** Onboarding status and sensor health of each VM of the lab, newest first. An older row can be a VM that a rebuild replaced. No row means the VM is not onboarded yet; onboarding through Intune can take an hour or more after the VM starts.

```kusto
// Onboarding status and sensor health of the lab's VMs (names starting with me7-MMDD-HHMM)
DeviceInfo
| where Timestamp > ago(30d)
| where DeviceName startswith "me7-MMDD-HHMM"
| where isnotempty(OSPlatform)
| summarize arg_max(Timestamp, *) by DeviceId
| project LastSeen = Timestamp, DeviceName, OnboardingStatus, SensorHealthState,
          OSPlatform, OSVersion, ClientVersion, JoinType
| sort by LastSeen desc
```

**Done when:** the first query returns a row; the app then marks the step done by itself. Defender also lists the agents under **Assets** > **AI agents** > **Local agents**. Discovery needs Defender platform 4.18.26090.9 or later with real-time protection on. When the VM's version is older, the app asks Windows Update on the VM for the platform update (KB4052623) itself. When Windows Update does not offer it yet, the app downloads Microsoft's platform package on the VM (https://go.microsoft.com/fwlink/?LinkID=870379&clcid=0x409&arch=x64, as Microsoft Learn gives it) and runs it only if it carries a valid Microsoft signature. The step tells you only when neither works. When the installed update waits for a restart, the app restarts the VM if nobody is signed in to it; otherwise the step asks you to restart it.

## Claude Desktop and OpenClaw on the lab VM

The step **Install Claude Desktop and OpenClaw on the lab VM** does this by itself. To see what it did, or to follow up on the VM:

- **Intune:** Intune admin center > **Devices** > **Scripts and remediations** > **Platform scripts** > `ME7 Lab <id> AI agents (Claude Desktop and OpenClaw)` > **Device status** shows whether Intune ran it on the VM. If Intune had not run it within 10 minutes, the app ran the same script with Azure Run Command, so Intune may later report it again; the script then finds everything in place.
- **On the VM:** `C:\ProgramData\ME7Lab\agents-install.log` lists each install step. Each person's start log is `%LOCALAPPDATA%\ME7Lab\start-agents.log`, and the OpenClaw gateway's output is `%LOCALAPPDATA%\ME7Lab\openclaw-gateway.log`. Task Scheduler > `ME7Lab` > **Start AI agents** is the sign-in task.
- **Connect OpenClaw to a model:** OpenClaw runs without one. To chat with it, sign in to the VM and run `openclaw onboard` in a terminal, then follow its prompts. It asks for an AI provider and its key; use one your organization allows.
- **Claude Desktop:** each person signs in with their own Claude account the first time it opens.
