# Follow-up guide: the parts you finish by hand

The app builds the lab end to end where Microsoft offers an API. A few settings exist only in an admin portal. For the first five sections, this guide gives the exact clicks, what you should see when it's done, and how the app checks it; in the app these steps show as **Your turn**, with the clicks and a link to the right portal page. Agent 365 and Purview DSPM are **Your turn** steps too. The app checks them itself where Microsoft allows a read (see each section) and otherwise counts your **I've done it**. The Frontier preview is part of the Agent 365 step's instructions.

Sign in to the portals as the lab tenant's admin account. The app opens them in the Edge profile signed in to the lab tenant, or in an Edge InPrivate window if you chose that on the Connect page.

## Defender for Endpoint onboarding policy (only if the app's API call is refused)

The app creates the "Auto from connector" EDR policy itself, and if that is refused it copies an existing one. You only need these steps if the step shows **Your turn** with the reason the API gave.

1. Intune admin center > **Endpoint security** > **Endpoint detection and response** > **Create policy**.
2. Platform **Windows**, profile **Endpoint detection and response** > **Create**.
3. Name it `E7 Lab <id> EDR onboarding`.
4. Set **Microsoft Defender for Endpoint client configuration package type** to **Auto from connector**.
5. Assign it to `LAB-E7-<id>` and choose **Create**.
6. In the app, choose **Check now**.

**Done when:** the policy is assigned to the lab group. Within about 30 minutes the VM shows in Defender > **Assets** > **Devices**, and the `Sense` service runs on it. To speed this up, run **Sync** on the VM: Settings > Accounts > Access work or school > Info.

## Connect the workspace to the Defender portal

**Do it for me** does this in the app's Defender window. If you prefer the portal:

1. Open https://security.microsoft.com/sentinelsettings/siem-workspaces (Defender > **System** > **Settings** > **Microsoft Sentinel** > **SIEM workspaces**).
2. Find `law-e7lab-<id>`, click **⋮** next to it, then **Connect**.
3. Choose **Connect and set as primary** instead only if no workspace in the list says Primary.

**Done when:** the workspace shows **Connected**. The Defender XDR connector appears on the workspace a few minutes later, and that is what **Check now** checks.

## Defender unified RBAC

**Do it for me** does this in the app's Defender window: it imports Defender for Endpoint's existing roles (so nobody loses access), activates the Endpoints workload and waits until Defender shows it active. If it cannot, it changes nothing it is unsure of and leaves these steps. If you prefer the portal, open https://security.microsoft.com/mtp_roles.

1. Defender portal > **System** > **Permissions** > **Microsoft Defender XDR** > **Roles**. Scroll to the top of the page and choose **Workload settings** (or **Settings** > **Microsoft Defender XDR** > **Permissions and roles**).
2. Turn on **Microsoft Defender for Endpoint** and confirm **Activate**. If it is already on, change nothing.

**Done when:** the workload shows **Active**. Graph can list the unified RBAC roles but not whether a workload is active. The app marks this step done by itself when Microsoft Perception is already set up in the tenant (Perception setup requires unified RBAC); otherwise choose **I've done it**.

## Perception readiness (before the wizard)

The step **Check Perception's prerequisites** reads each item and lists it as **Done**, **Missing**, **Your choice** (it costs money) or **Check yourself**. It changes nothing. Fix what is Missing, then choose **Continue hydrating**:

1. **Security Administrator** for your admin account: the step that gives your admin account the lab's roles grants it. Otherwise activate it in Entra admin center > **Roles and administrators**.
2. **Unified RBAC on every workload:** Defender portal > **System** > **Permissions** > **Microsoft Defender XDR** > **Roles** > **Workload settings**: every workload shows **Active**.
3. **The lab workspace in the Defender portal:** the step **Connect the workspace to the Defender portal**.
4. **The right to grant the agents Azure roles:** Owner, User Access Administrator or **Role Based Access Control Administrator** on the lab subscription. The Recon agent needs Reader, Key Vault Reader, Log Analytics Reader and Security Reader there.
5. **Check yourself:** Defender portal > **System** > **Settings** > **Microsoft Sentinel** > **Workspaces**: for the Sentinel data lake the lab workspace must show **Primary**. If another workspace is Primary, Perception still runs, but data lake agents read that workspace.
6. **Your choice:** the Defender CSPM plan (about US$5 per billable resource a month) and Defender for Servers Plan 2 (about US$15 per server a month), in Defender for Cloud > **Environment settings** > the lab subscription > **Defender plans**. Only the agents that read them need them.

## Microsoft Perception

Open https://security.microsoft.com/ (Perception is on the home page).

1. Defender portal > **Perception** > **Set up Perception**.
2. Review the cost estimate, then **Enable pay as you go**. Bill it to the lab subscription and `rg-e7lab-<id>`.
3. Pick only the agents you want; billing is per agent outcome.
4. Give `lab-analyst` run and view access.

5. If you set up the **Recon** agent: give its agent identity the eight Microsoft Graph application permissions the wizard lists, and Reader, Key Vault Reader, Log Analytics Reader and Security Reader on the lab subscription (Azure portal > the subscription > **Access control (IAM)** > **Add role assignment** > **Members**: select the agent's identity). Listing agent identities needs the Agent ID Administrator role.
6. If you set up **Attack Investigation**: give its agent user **Microsoft Sentinel Reader** on the lab workspace, and add it to a security group that is a member of the device group it investigates.

**Done when:** Perception lists your agents as running. The app then finds the pay-as-you-go entitlement itself.

## Global Secure Access

The app activates Global Secure Access and enables the Microsoft and Internet traffic profiles. The client supports one interactive session per machine. New labs get a single-session desktop, and Intune installs the client on it. A lab saved earlier with a multi-session desktop: choose **Lab options > Desktop type > Single-session** and hydrate again (this rebuilds the VM), or install it on another single-session Windows device from https://aka.ms/GlobalSecureAccess-windows. If your account lacks Global Secure Access Administrator, do the first part in the Entra admin center:

1. Open https://entra.microsoft.com/#view/Microsoft_Azure_Network_Access/Welcome.ReactView (**Global Secure Access** > **Get started**) and choose **Activate**.
2. **Connect** > **Traffic forwarding**: turn on **Microsoft traffic profile** and **Internet access profile**.

**Done when:** Get started shows Global Secure Access as activated and both profiles are on. In the app the two Global Secure Access rows turn Done within 20 seconds; choose **Check now** to read them again. The client step shows as skipped only if the lab uses a multi-session desktop.

## Agent 365: activate and accept the terms (Global Administrator)

In the app: the **Activate Agent 365 for the tenant** step, after the Foundry agent. The app reads the Agent 365 catalog (permission CopilotPackages.Read.All) and marks the step Done when the lab agent is listed. If that read is refused, choose **I've done it** when the end state below is true. Agent 365 is part of E7: activating it adds no charge.

Agent 365 must be activated once per tenant. Until it is, published Foundry agents don't appear in the Agent 365 registry, and Defender's Security for AI isn't turned on.

1. Microsoft 365 admin center (admin.cloud.microsoft) > **Agents**.
2. Follow the Agent 365 activation prompt and accept the terms.

**Done when:** **Agents** > **All agents** lists the tenant's agents. The lab's Foundry agent `e7lab-<id>-helpdesk` shows there.

## Frontier preview (Global Administrator)

Shown in the app as the last instruction of the Agent 365 step. The app does not verify it.

The **Shadow AI** page, which lists unmanaged agents such as OpenClaw found on devices, is part of the Frontier preview.

1. Microsoft 365 admin center > **Copilot** > **Settings** > **Frontier**.
2. Opt the tenant in.

**Done when:** **Agents** shows a **Shadow AI** page. Agents installed on a device never appear under **All agents**. Defender for Endpoint discovers them once the device is onboarded and the agent has run; they then show in Defender > **Assets** > **AI agents** > **Local agents** and on the Shadow AI page.

Blocking OpenClaw from the Shadow AI page creates the Intune policy "A365 - Block OpenClaw". That policy also blocks other Node.js-based agents.

## Purview Data Security Posture Management

In the app: the **Turn on Purview DSPM for AI policies** step. The app reads whether auditing is on and whether both policies exist and are on, through Exchange Online and Security & Compliance PowerShell (permission Exchange.Manage, Get-* cmdlets only; with the ExchangeOnlineManagement module, or the same read-only calls made directly where the module cannot be installed), and lists what is still missing. If the read is refused, choose **I've done it** when the end state below is true. Start at https://purview.microsoft.com/dspm.

DSPM's AI observability lists the Agent 365 agents automatically. DSPM watches AI use in browsers and Microsoft 365, not agents installed on a device. The one-click policies are created only in the portal:

1. If the page asks to turn on auditing, turn it on. Audit data takes up to a day to appear.
2. Purview portal > **Data Security Posture Management** > **AI observability** > **Recommendations**.
3. Turn on "DSPM for AI: Detect sensitive info added to AI sites" and "DSPM for AI - Capture interactions for Copilot experiences".
4. Leave pay-as-you-go billing for non-Microsoft AI apps off unless you have decided on that cost; the app never turns it on.

**Done when:** both policies show as **On** under **Policies**.

## Not automated yet

| Feature | Where to start in the portal |
| --- | --- |
| Global Secure Access traffic profile assignment to the lab group | Entra admin center > **Global Secure Access** > **Connect** > **Traffic forwarding** > the profile > **User and group assignments** |
