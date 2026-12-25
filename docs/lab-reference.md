# Lab reference

What the lab builds, step by step, what it costs, and how Dehydrate takes it down. To run a lab, see the [guide](guide.md); Microsoft Perception and its two lab options are in [Perception](perception.md).

## Names and markers

Everything the lab creates carries its lab id (`<id>` below) in its name, a tag or a marker. Dehydrate, **Find leftovers** and **Other labs in this tenant** delete only what carries it, and an object with a lab name but without its marker is listed for you to check, never deleted.

The lab id is the date and local time the lab was made, on the computer that made it: a lab made on 21 December 2026 at about 19:30 is `261221-1930`, its resource group `rg-me7lab-261221-1930`. A lab made by an earlier version keeps its id and [the names it was built with](#labs-made-by-an-earlier-version). A Hydrate after a Dehydrate that removed the whole lab builds a new lab, with a new id for the time it starts; your tenant, sign-in, subscription and Lab options stay, and the command line finds the lab by its old id too. Where a name has a limit the full id does not fit:

- Windows allows 15 characters in a computer name: the desktop is `me7-MMDD-HHMM` (`me7-1221-1930`), the domain's servers `me7dc-MMDD-HHMM` and `me7ws-MMDD-HHMM`, the domain's NetBIOS name `ME7LABMMDDHHMM`.
- The Foundry resource and the AI gateway have names unique in all of Azure, so they end with the first four characters of your tenant's id (`aif-me7lab-261221-1930-ff8b`): labs made in the same minute in other tenants never take each other's name. The AI gateway may have 24 characters at most, so it takes the short form: `aigw-me7-1221-1930-ff8b`.
- The scenario's storage account and key vault have 24 characters at most: `stme72612211930…` and `kv-me7-261221-1930-…`, each with a random end.

| What | Name or marker |
| --- | --- |
| Lab group | `LAB-ME7-<id>`, with a description that marks it as the lab's; it holds the open extensions `com.e7labhydrator.lab` (which computer runs the lab, its options) and `com.e7labhydrator.grants` (grants to undo) |
| Personas | `lab-<role>@<default domain>`, marked `employeeType` = `ME7 Lab <id>` |
| Your admin roles | PIM requests with the note `ME7 lab <id> operator` |
| Resource group | `rg-me7lab-<id>`, tagged `me7lab=<id>` (Perception scenarios: `rg-me7lab-<id>-scenario`; Active Directory: `rg-me7lab-<id>-identity`) |
| Workspace and Entra log setting | `law-me7lab-<id>`, `me7lab-<id>` |
| Desktop | VM `me7-MMDD-HHMM` (a suffix when rebuilt), host pool `hp-me7lab-<id>`, workspace `ws-me7lab-<id>` |
| Intune policies and scripts | `ME7 Lab <id> …` |
| Foundry | resource `aif-me7lab-<id>-<tenant>`, project `lab-<id>`, agent `me7lab-<id>-helpdesk` |
| Teams and Microsoft 365 Copilot app | **ME7 Lab helpdesk \<id\>** |
| Entra agent blueprint | `<Foundry resource>-lab-<id>-me7lab-<id>-helpdesk-<5 characters>-AgentIdentityBlueprint`, named by Foundry; the 5 characters start the agent's id, as does the Teams app's id. The project has one of its own, `<Foundry resource>-lab-<id>-AgentIdentityBlueprint` |
| MCP server option | `cae-me7lab-<id>`, `me7lab-<id>-weather`, gateway `aigw-me7-<MMDD-HHMM>-<tenant>`, Foundry connection `me7lab-<id>-weather-mcp` |
| Juice Shop option | `me7lab-juice-shop` in its home `cae-me7lab-juice-home` (resource group `rg-me7lab-shared`), shared by the labs of a subscription |
| Juice Shop behind Azure WAF option | `me7lab-juice-waf` in the same home; resource group `rg-me7lab-juice-waf` (tag `me7lab-home=juice-waf`) with Front Door `afd-me7lab-juice-waf`, endpoint `me7lab-juice-waf` and WAF policy `me7labjuicewaf` |
| Defender EASM option | Workspace `easmme7lab<lab id without its hyphen>` in the lab's resource group, in a region EASM offers (East US for East US 2), with the discovery group `me7lab-<lab id>` |
| Active Directory and Defender for Identity option | Resource group `rg-me7lab-<id>-identity` with the network `vnet-me7lab-<id>-identity` and the servers `vm-me7lab-<id>-dc` and `vm-me7lab-<id>-ws` (Windows names `me7dc-MMDD-HHMM` and `me7ws-MMDD-HHMM`); the domain `me7lab-<id>.internal` (NetBIOS `ME7LABMMDDHHMM`) with its accounts `me7lab-…` in the OU `ME7 Lab`. Once the domain is made, the domain controller's VM carries the tag `me7lab-domain`, so another computer that continues the lab sees it as made |
| Tenant setup | the app registration tagged `me7-lab-hydrator` |

A lab keeps one sample agent: one agent blueprint (besides the project's) and one Teams app. When the agent is made again, Hydrate deletes the Teams copy and blueprint of the one before; Dehydrate deletes them all ([details](follow-up-guide.md#the-sample-agent-where-to-chat-with-it)).

### Labs made by an earlier version

The app still continues, checks and removes a lab made by an earlier version, under the names that lab was built with. Its next full Dehydrate and Hydrate gives it the names above.

| Made with | Lab id | Names |
| --- | --- | --- |
| 1.0.40 to 1.0.61 | `20261221-1930` | `e7lab`, `E7 Lab` and `LAB-E7` where the names above say `me7lab`, `ME7 Lab` and `LAB-ME7`; the desktop `e7-MMDD-HHMM`, the servers `e7dc-MMDD-HHMM` and `e7ws-MMDD-HHMM`, the gateway `aigw-e7-<MMDD-HHMM>-<tenant>`, the domain's NetBIOS name `E7LABMMDDHHMM`, the storage account `ste7…` and the key vault `kv-e7-…` |
| Before 1.0.40 | `ccb502` | The same, with the whole id in every name: the desktop `e7lab-<id>`, the servers `e7dc-<id>` and `e7ws-<id>`, `aif-e7lab-<id>` and `aigw-e7lab-<id>` |

Juice Shop's home and its Front Door are shared by the labs of a subscription. When they exist under the earlier names (`rg-e7lab-shared`, `rg-e7lab-juice-waf`), a new lab uses them as they are, so their web addresses and DNS records stay. Dehydrate removes Front Door unless you keep it, and Juice Shop's home only when you choose **Remove**: what it removes, the next Hydrate makes again under the names above, and then asks for the new DNS records.

## How each step runs

Every step runs the same loop:

![How Hydrate runs each step](img/hydrate-flow.png)

*Inspect, apply only what is missing, record, verify.*

1. **Inspect.** The step reads the tenant. Anything already in place, from an earlier run or set up by hand, is reused. An object with the lab's name that this lab did not create stops the step with the reason, instead of being taken over.
2. **Apply.** It makes only the change that is missing.
3. **Record.** It writes the change to the journal on your computer, with exactly how to undo it. A create is recorded before the call, so a crash between the two cannot leave an object that nothing undoes.
4. **Verify.** It reads the change back before moving on.

How a step runs:

| | What happens | Steps |
| --- | --- | --- |
| **Automatic** | The app does it end to end through Microsoft's APIs | 30, 3 more with the MCP server option, 2 more with the Juice Shop option, 2 more with the Juice Shop behind Azure WAF option, 2 more with the Defender EASM option, 3 more with the Perception scenarios option and 3 more with the Active Directory and Defender for Identity option |
| **Waits on Microsoft** | The app starts the work, then checks on Azure or Intune and says what it is waiting for and when it checks next | The VM build (checked every 30 seconds, for up to 50 minutes), Intune enrollment (checked every 60 seconds, for up to 30 minutes) and Defender for Identity's sensor (Active Directory option: checked every minute, for up to 90 minutes for Defender for Endpoint on the servers, then up to 75 minutes for the sensor) |
| **Do it for me** | Microsoft offers the switch only in its portal. The app opens the Defender portal in its own window, checks that it is your lab tenant, makes the change and verifies it. You can also make the change yourself, following the clicks the step shows | Workspace in the Defender portal, unified RBAC |
| **Guided** | You make the change in a Microsoft portal, following the clicks the step shows. The app reads the result where Microsoft allows it; otherwise you confirm with **I've done it** | Perception setup, Agent 365, the Agent 365 connection to Azure AI Gateway (MCP option), approving the sample agent for your organization (when you share it), Purview DSPM for AI, AI agents on the desktop, and Juice Shop's DNS records (Juice Shop option, and the WAF host name's with the Juice Shop behind Azure WAF option; you add them at your DNS provider, the app reads them back) |

An automatic step can also stop with **Your turn** when Microsoft refuses the change to the app, for example when a Defender portal switch is off or your account lacks a role. The step then names the page and the click.

A step that needs one of yours is passed by, and the run goes on with everything else. Once a minute the run reads your steps again, between its steps and while it waits on Microsoft: when one is done, the steps that waited for it are built in the same run, from the window or the command line. After the run has ended, the Hydrate page checks your steps every 20 seconds while it is open and marks them done, and **Continue hydrating** builds the steps that waited.

## The steps

![The Hydrate steps, in eight stages](img/steps.png)

*The 38 steps in eight stages, and how each one runs. Lab options add up to 20 more: 4 for the MCP server, 3 for Juice Shop, 3 for Juice Shop behind Azure WAF, 2 for Defender EASM, 3 for Perception scenarios, 4 for Active Directory and Defender for Identity, and 1 for sharing the sample agent with your organization.*

### Preflight

| Step | How | What it does |
| --- | --- | --- |
| Check the tenant, your admin role and Azure subscription | Automatic, reads only | Runs first and changes nothing. Before a lab's first change it looks for signs of a production tenant: a default domain that is not `*.onmicrosoft.com`, users synced from an on-premises directory, more than 300 people with the same license, or more than 50 devices in Intune. If it finds one, Hydrate asks first: it lists what it saw and the settings the run would change for everyone in the tenant, and goes on only when you choose **Go on in this tenant**. It asks too when it cannot read the tenant's domains. The answer is kept with the lab, and a lab that is already built is not asked about. Hydrate does not go on while it finds one of these: your account is not an active Global Administrator (when Privileged Identity Management lists the role for you, it says how to activate it); the lab subscription is switched off (Disabled, for example when a Visual Studio subscription's monthly credit is used up), gone, or out of your reach; or you may not give roles on it (it says how to activate an eligible Owner role, or how a Global Administrator can allow it under **Access management for Azure resources**). Notes that do not stop Hydrate: a Global Administrator activation that ends within two hours, a subscription with an overdue payment, and Conditional Access policies for all users that block sign-in or need a managed device or a particular sign-in method, which keep the lab users off this computer (it names the lab group to exclude; the app does not change your policies). A read that fails is a note too. Choose **Re-check** after fixing it |
| Give your admin account the roles the lab needs | Automatic | Assigns Billing Administrator, Security Administrator, AI Administrator and Agent ID Administrator to your account as active PIM assignments (the longest the tenant's PIM policy allows, up to 365 days), and Owner on the lab subscription. Roles you already hold are left alone. Perception, Purview and agent identity setup check for these roles by name, even for a Global Administrator |

### Identity

| Step | How | What it does |
| --- | --- | --- |
| Create the lab security group | Automatic | Creates the security group `LAB-ME7-<id>`, with a description that marks it as this lab's |
| Create lab personas | Automatic | Creates the selected personas as `lab-<role>@<your default domain>` with a random password nobody sees, marks each one as this lab's (`employeeType` = `ME7 Lab <id>`) and adds it to the lab group. A persona whose sign-in is turned off is named with where to turn it on; the app leaves it as it is |
| Assign E7 licenses to personas | Automatic | Assigns the license you chose to each persona that needs one (Lab Billing Admin does not), Lab User 1 and 2 first. When too few are free, it borrows them only from the sample users you confirmed and records each one, so Dehydrate gives it back. Until you confirm, the step is Blocked and shows who could lend one. Skipped when you chose not to assign licenses |
| Allow Temporary Access Pass for the lab group | Automatic | Turns on the Temporary Access Pass sign-in method for the lab group, keeping any other groups it already covers |
| Grant time-bound admin roles (PIM) | Automatic | Gives each persona its Entra roles as 30-day active PIM assignments (shorter if the tenant's PIM policy requires it; the step reports the shortest it used). A role whose PIM settings ask for a ticket, multifactor authentication, an approval or the like on an active assignment is refused with where to change that setting |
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
| Create the lab resource group | Automatic | Creates `rg-me7lab-<id>` in the region you chose, tagged `me7lab=<id>` |
| Create the Log Analytics workspace | Automatic | Creates `law-me7lab-<id>` with 30-day retention |
| Send Entra ID logs to the workspace | Automatic | Sends Entra audit logs and interactive, non-interactive and service principal sign-in logs to the workspace |
| Set a monthly budget alert | Automatic | Creates a budget on the resource group that emails you at 50, 80 and 100 percent of the amount you set |
| Grant Azure roles on the lab resource group | Automatic | Gives each persona the Azure roles in the table above, and your account Virtual Machine Administrator Login, Desktop Virtualization User and Microsoft Sentinel Contributor, all scoped to the lab resource group |

### Endpoint

| Step | How | What it does |
| --- | --- | --- |
| Build the Entra-joined Windows 11 VM | Waits on Microsoft | Deploys an Azure Virtual Desktop host pool, desktop application group and workspace, a virtual network and a Windows 11 Enterprise VM (Trusted Launch) with no public IP address. The VM joins Entra with Intune enrollment, gets the Azure Virtual Desktop agent and a daily shutdown schedule. Its local administrator password is random and never shown. When Azure has no capacity for the size in the region, the build goes on with the next equivalent size by itself and the step names the size it chose. If Azure refuses the deployment for another reason, or no size is left to try, the step shows Azure's innermost reason and what to do: no capacity, too few free cores, a policy that forbids it, or an extension that failed. With **Test VM** off in Lab options, a VM from an earlier run that is still in the lab stays on **VM and users** with a note that it costs money and its **Stop the VM** button; **Save cost** or **Dehydrate** removes it |
| Wait for the VM to appear in Intune | Waits on Microsoft | Waits until the VM checks in with Intune, then adds the VM's Entra device to the lab group so device policies reach it |
| Connect Defender for Endpoint to Intune | Automatic | Turns on the Intune side of the Defender for Endpoint connection for Windows. If the Defender side is off, the step stops with the switch to turn on (Defender portal > System > Settings > Endpoints > General > Advanced features > Intune connection), because Microsoft offers no API for it |
| Onboard the VM to Defender with an Intune EDR policy | Automatic | Creates the Intune endpoint detection and response policy `ME7 Lab <id> EDR onboarding`, which onboards the VM's Defender sensor from the connector, and assigns it to the lab group. An existing Windows EDR policy counts only if it onboards from the connector; one that offboards is never reused. The step offers an advanced hunting query that shows whether the VM reports to Defender and its sensor health |

### Security operations

| Step | How | What it does |
| --- | --- | --- |
| Turn on Microsoft Sentinel for the lab workspace | Automatic | Registers the Sentinel resource provider if needed and turns on Sentinel for the lab workspace |
| Connect the workspace to the Defender portal (unified SecOps) | Do it for me | Connects the lab workspace to the Defender portal. If the tenant already has a primary workspace, the lab workspace connects as a secondary and the primary is left alone |
| Activate Defender unified RBAC | Do it for me | For each of Defender for Endpoint, Office 365, Identity and Cloud Apps that is not active yet, imports that workload's existing roles, then activates it. A workload the tenant cannot activate is reported, and the rest continue |
| Check Perception's prerequisites | Automatic, read only | Reads what Perception's setup needs and lists each item as done, missing or your choice, with its cost. Changes nothing |
| Set up Microsoft Perception | Guided | You run Perception's setup wizard in the Defender portal. The step is done when the app finds Perception's pay-as-you-go billing |
| Give Perception's agents the access setup leaves out | Automatic | Grants the Recon, Attack Investigation, Risk Reduction and Web App Risk Reduction agents the access they still lack. The Web App Risk Reduction agent's Azure Reader goes to its agent identity and to its agent user, because Perception signs in to Azure as the agent user. The Risk Reduction agent's Entra Security Reader goes to both as well. The step grants the other agents nothing, the Incident Remediation and Threat Hunting agents (preview) included |
| Check that Perception is ready to use | Automatic, read only | The final Perception check: billing, playbooks, the agents and their access, the Defender role of each agent user, Conditional Access, and the agents' sign-in records in the lab's workspace. Changes nothing |

The Perception steps are explained in [Microsoft Perception](perception.md).

### Global Secure Access

| Step | How | What it does |
| --- | --- | --- |
| Turn on Global Secure Access | Automatic | Activates Global Secure Access for the tenant. If Microsoft refuses the app, the step names the activation page. Activation cannot be undone |
| Enable the Microsoft and Internet traffic profiles | Automatic | Turns on the Microsoft traffic and Internet access forwarding profiles. When Global Secure Access does not list a profile yet (it can take a few minutes after activation), the step says so and the run asks again by itself at its end, up to four times a minute apart; if the profile is still not listed then, the step names **Continue hydrating** to ask again a few minutes later |
| Install the Global Secure Access client on the VM | Automatic | Creates the Intune platform script `ME7 Lab <id> Global Secure Access client`, which installs the client, and assigns it to the lab group. Skipped on a multi-session desktop |

### Microsoft Foundry

| Step | How | What it does |
| --- | --- | --- |
| Create the Foundry resource | Automatic | Registers the Cognitive Services resource provider if needed and creates the Foundry resource (`aif-me7lab-<id>-<tenant>`, see [names](#names-and-markers)) with key sign-in turned off: only Entra sign-in works, and the app uses no keys. A resource an interrupted run left building is waited for, not created again |
| Create the lab's Foundry project | Automatic | Creates the project `lab-<id>` |
| Deploy a small model for agents | Automatic | Deploys gpt-5.4-mini as a Global Standard deployment, billed per token |
| Give the lab access to the Foundry project | Automatic | Gives the lab group and you Foundry User on the project, you Foundry User on the lab's Foundry resource too (so the app can create the sample agent), and the lab group Reader on the Foundry resource. Foundry User also lets the app publish the sample agent through Foundry's API; the **Publish** button in the Foundry portal asks for Foundry Project Manager, which the lab does not grant |
| Create a sample agent with its own Entra Agent ID | Automatic | Creates the agent `me7lab-<id>-helpdesk` on the model and waits for its Entra agent identity. An agent of that name left from an earlier Foundry project (Foundry can keep one after Dehydrate deletes the Foundry resource) is deleted and made again. When Foundry cannot delete it, the lab moves to a new name, `me7lab-<id>-helpdesk-<yymmddHHMM>` (when the project was made, UTC); **Agent chat** shows the name in use |

### AI agents

| Step | How | What it does |
| --- | --- | --- |
| Turn on Defender protection for AI agents | Automatic | Creates the Intune policy `ME7 Lab <id> AI agent protection` in audit mode (AI agent protection, AI agent network inspection, prompt evidence collection) and assigns it to the lab group |
| Publish the sample agent to Teams and Microsoft 365 Copilot | Automatic | Publishes `me7lab-<id>-helpdesk` through Foundry's publish API as **ME7 Lab helpdesk `<id>`**, with the ME7 icon (192x192 color and 32x32 outline, so it is not Microsoft's default icon), a Teams bot registration and a new app version each time. An agent published by an earlier version without the icon is published once more, as a new app version (with the option below, it waits for your approval again). Without the option below it is for you only (Microsoft's scope "Shared"): no approval, and it shows in Microsoft 365 Copilot under **Agents** and in Teams under **Apps**, which can take up to an hour. It answers with the same agent, model and tools as in Foundry; a new agent version (the weather tool) serves there without publishing again. Published agents give no streaming answers or citations, and file uploads do not work in Microsoft 365 Copilot. Each new agent is a new Teams app and a new Entra agent blueprint with the same lab name: after publishing, the step deletes those of the agents the lab had before (they never answer) and names the current blueprint. Dehydrate deletes the agent, its Teams copies and its blueprints, and lists where to remove its Microsoft 365 Copilot entry (**You undo in portal**). If Microsoft refuses, the step says how to publish it by hand in the Foundry portal |
| Approve the sample agent for your organization | Guided (lab option) | Only with **Share the sample agent with your organization** in Lab options, which publishes it for the whole tenant (scope "Tenant"). As a Global Administrator or AI Administrator, in the Microsoft 365 admin center: **Agents > Requests**, select **ME7 Lab helpdesk `<id>`** with the version the step names and choose **Publish to store**. Each new app version (the agent published again) waits for its own approval, and the step waits for you again. Everyone then finds it in Microsoft 365 Copilot under **Agents > Built by your org**. Microsoft offers no API for the approval, so you confirm with **I've done it** |
| Activate Agent 365 for the tenant | Guided | You activate Agent 365 in the Microsoft 365 admin center (Agents) and accept its terms as a Global Administrator. The step is done when Agent 365 lists the lab agent; if the app cannot read that list, you confirm with **I've done it** |
| Turn on Purview DSPM for AI policies | Guided | In Purview > **DSPM** > **Tasks and actions** > **Setup tasks**, you make sure auditing is on and choose **Create policies** on **Extend your insights for data discovery**, which adds **DSPM for AI: Detect sensitive info added to AI sites** and two other audit-mode policies. Leave Purview pay-as-you-go off; the app never turns it on. The app reads the policies back through Purview PowerShell when it can (in the background, with no terminal window); otherwise you confirm with **I've done it** |
| Install Claude Desktop and OpenClaw on the lab VM | Automatic (lab option, on for new labs) | Creates the Intune platform script `ME7 Lab <id> AI agents (Claude Desktop and OpenClaw)`, assigned to the lab group. Run as SYSTEM, it stages Anthropic's Claude Desktop MSIX for every user of the VM, installs Node.js 24 LTS from nodejs.org (checked against nodejs.org's SHA-256 list) and OpenClaw 2026.12.12 from npm (a tested release; another installed version is replaced), and registers a sign-in task that starts Claude Desktop and the OpenClaw gateway for whoever signs in. If Intune has not run the script within 10 minutes, the app runs the same script on the VM with Azure Run Command, starting the VM first if it is stopped. The script only adds what is missing, and only one copy runs at a time. The step is done when the app has checked the VM: Claude Desktop staged, Node.js and OpenClaw installed, the sign-in task present, and the OpenClaw gateway started in a 40-second test. OpenClaw has no AI model until someone runs `openclaw onboard` on the VM; Claude Desktop asks each person to sign in. Dehydrate removes the script; the apps go with the VM. Turn it off in Lab options or with `options --agents off` |
| Check that Defender sees the AI agents on the lab VM | Guided | With the option above on, you sign in to the desktop once and stay signed in for a few minutes; Claude Desktop and OpenClaw start by themselves. Otherwise you run an AI agent on the desktop, for example OpenClaw, and leave it running. The step is done when Defender's advanced hunting shows an AI agent on the lab VM, which can take a few hours. Advanced hunting keeps 30 days of records, so a replaced VM's records still carry the lab's VM name; when the app has recorded when it started building the current VM or when a Dehydrate finished, only records from after that time count. It also checks that the VM's Defender platform version is recent enough for discovery (4.18.26090.9 or later); when it is older, the app asks Windows Update on the VM for the platform update (KB4052623) itself, with Azure Run Command, at most once every 12 hours. When Windows Update does not offer it yet, the app installs Microsoft's platform package on the VM instead, only if the download carries a valid Microsoft signature, and asks you only when that does not work either. When the installed update waits for a restart, the app restarts the VM if nobody is signed in to it, and otherwise asks you to. The step shows three queries with a **Copy query** button to paste into Defender advanced hunting: the agents found on the lab VM (the same check the app makes), every local AI agent in the tenant, and whether the VM reports to Defender ([the queries](follow-up-guide.md#ai-agents-on-the-lab-vm-defender-discovery)) |

### MCP server behind Azure AI Gateway (lab option)

On for a new lab; change it under **Lab options**. It gives the lab one real MCP tool to govern: Azure AI Gateway publishes it, the lab's Foundry agent calls it with its own identity, and Agent 365 lists it, where an admin can block it.

| Step | How | What it does |
| --- | --- | --- |
| Run the lab's weather MCP server | Automatic | Creates the Container Apps environment `cae-me7lab-<id>` and the Container App `me7lab-<id>-weather` in the lab resource group. It runs a small MCP server (one tool, `get_current_weather`, which reads Open-Meteo; no key needed) on Microsoft's Python image `mcr.microsoft.com/azurelinux/base/python:3.12`, using only Python's standard library. The server names itself **ME7 Lab weather** with the ME7 icon (MCP `serverInfo` and tool `icons`), for MCP clients that show icons; Azure AI Gateway's own list has no icon setting. That image trusts only Microsoft's and DigiCert's root certificates, so the server also trusts ISRG Root X1 (Let's Encrypt, which issues Open-Meteo's certificates) and the public root list that ships in the image with pip. One copy always runs (0.25 vCPU, 0.5 GiB), because a server that first has to start answers too late for Microsoft 365 Copilot and Teams. A lab built with an earlier version gets this version's server on its next **Continue hydrating**, with the same address and key. It answers only requests that carry a random key that the app gives it and the gateway. The step asks the server for its tools to check that it runs |
| Publish the weather server through Azure AI Gateway | Automatic | Creates the gateway (`aigw-me7-<MMDD-HHMM>-<tenant>`) in the lab region, or the nearest region that has Azure AI Gateway (for example `japaneast` for `koreacentral`). Registers the server as the tool server `weather`, which allows only `weather_get_current_weather` and at most 60 calls every 5 minutes (one question to the agent takes about six, so about ten questions), and sends the server's key in a header. A tool server registered by an earlier version with a lower limit is raised on **Continue hydrating**. Gives the lab group and you **AI Gateway Tools User** on it |
| Give the lab agent the weather tool through the gateway | Automatic | Creates the Foundry connection `me7lab-<id>-weather-mcp` to the gateway, signed in with the agent's own Entra agent identity (no key), gives that identity **AI Gateway Tools User** on the tool server, and adds a new version of `me7lab-<id>-helpdesk` with the weather tool. Then it asks the agent about the weather in Seattle once, through the agent's own endpoint, and checks that the agent called the weather tool through the gateway and got an answer. A new role on the gateway takes a few minutes to work, so a refused call is asked again every minute for about six minutes; if it is still refused because the role or the model deployment is not working yet, the run asks again at its end, up to four times; after that the step fails with the reason and **Continue hydrating** checks again. If the agent cannot be asked at all, the step says so and points to **Agent chat** |
| Let Agent 365 discover the gateway's MCP servers | Guided | As a Global Administrator, in the Microsoft 365 admin center: **Agents > Settings > Gateways**, turn on **Microsoft Azure** and accept the permissions (an AI Administrator can't). After a few minutes, **Agents > Tools** lists the weather server with publisher **AI Gateway**. Microsoft offers no API for this, so you confirm with **I've done it**. Microsoft marks this connection as preview |

Cost: about US$6 a month for the weather server, one copy of 0.25 vCPU and 0.5 GiB always on at Azure's idle rate (US list prices). Microsoft's pricing gives Azure AI Gateway 10,000 free requests a month per subscription, counted across all its AI gateways, and from 1 January 2027 a gateway that passes 10,000 requests in a month costs US$500 for that month. The gateway counts calls over at most 5 minutes, so the limit of 60 calls every 5 minutes slows a runaway caller but does not cap the month: remove the gateway with Dehydrate or Save cost when you are not using it. The plan names any other AI gateway the subscription already has, since its requests count too. Dehydrate removes the server, the gateway, the connection and the role assignments with the lab resource group; the Agent 365 connection is tenant-wide and stays; Dehydrate lists it as **You undo in portal**. Turning the option off later removes nothing by itself: the steps say what an earlier run left, and Dehydrate removes it.

## What the lab costs

![What the lab builds in your tenant](img/lab-architecture.png)

*What the lab creates in Entra, Azure, Intune, Defender, Global Secure Access, Agent 365 and Purview.*

Everything is created in the tenant and the Azure subscription you chose on **Connect**. Where the tenant already has its own Sentinel primary workspace or Perception billing, the app leaves them as they are and connects the lab next to them.

| Azure resource (in `rg-me7lab-<id>`) | Details | Est. monthly cost |
| --- | --- | --- |
| **Azure Virtual Desktop** | Host pool, workspace and the Windows 11 Enterprise VM (`Standard_D4s_v5` by default: 4 vCPU, 16 GB), shut down daily | ~US$60 |
| **Log Analytics workspace** `law-me7lab-<id>` | 30-day retention | ~US$10 |
| **Microsoft Sentinel** | On the lab workspace. Microsoft gives a new workspace a 31-day free trial | ~US$10 |
| **Entra diagnostic logs** | Sign-in and audit logs into the workspace | ~US$2 |
| **Model deployment** gpt-5.4-mini | Global Standard, billed per token used | ~US$1 |
| **Microsoft Foundry** `aif-me7lab-<id>-<tenant>` | The resource and project `lab-<id>` with the sample agent | no standing charge |
| **Azure roles and budget alert** | Role assignments scoped to the lab resource group, and the budget alert | free |
| **Weather MCP server and Azure AI Gateway** (lab option, on for a new lab) | Container App `me7lab-<id>-weather`, one copy of 0.25 vCPU and 0.5 GiB always on, and gateway `aigw-me7-<MMDD-HHMM>-<tenant>` limited to 60 calls every 5 minutes | ~US$6; not in the total |
| **OWASP Juice Shop** (lab option, on for a new lab) | Container App `me7lab-juice-shop`, always one copy of 0.5 vCPU and 1 GiB, and its free certificate, in its home `cae-me7lab-juice-home` (resource group `rg-me7lab-shared`, kept between labs and free while empty) | ~US$12 (up to ~US$40 if busy all month); not in the total |
| **Juice Shop behind Azure WAF** (lab option, on for a new lab) | A second Container App `me7lab-juice-waf` like Juice Shop's, and Azure Front Door Standard (or Premium) with its WAF policy in `rg-me7lab-juice-waf` | ~US$47 with Standard (Front Door ~US$35 plus ~US$12), ~US$342 with Premium; not in the total |
| **Defender EASM** (lab option, on for a new lab) | One Defender EASM workspace in the lab's resource group | Free for 30 days, then ~US$2 (US$0.011 a day for each confirmed host, domain or address); not in the total |
| **New threat articles** (lab option, off for a new lab) | Nothing in Azure: the open app starts the playbook | Perception bills each run it starts, at most one a day; not in the total |
| **Perception scenarios** (lab option, on for a new lab) | In `rg-me7lab-<id>-scenario`: a Linux VM (`Standard_B2ats_v2`, or the next small size open to the subscription; always on), its public IP and disk, a storage account with Defender for Storage, a key vault, and private endpoints to both with their private DNS zones. On the subscription: Defender CSPM (about US$5.11 for each server, storage account and database in it) and Defender for Key Vault (about US$0.25 for each key vault) | ~US$39 (up to ~US$129 with a larger fallback size) plus the two plans, which the plan shows for your subscription; not in the total |
| **Active Directory and Defender for Identity** (lab option, on for a new lab) | In `rg-me7lab-<id>-identity`: a domain controller and a member server, both Windows Server 2025 Datacenter: Azure Edition with 2 vCPU (`Standard_D2as_v6` and `Standard_D2als_v6`, or the next size open to the subscription; always on), their 128 GiB Standard SSD disks, and Defender for Servers Plan 1 on each server (or the subscription's own Defender for Servers plan when it has one). No public address | ~US$288 (up to ~US$337 with larger fallback sizes or the subscription's Plan 2); not in the total ([details](perception.md#active-directory-and-defender-for-identity-lab-option)) |
| **Total** | | **~US$83** |

These are the app's estimates, shown in the cost dialog before Hydrate starts. Actual charges depend on how long the VM runs and how much data the workspace takes in. Not included: E7 licenses (the app assigns licenses the tenant already has and never buys any) and Perception's pay-as-you-go usage, which Microsoft bills per agent outcome ([details](perception.md#what-it-costs-and-how-to-stop-it)). To stop the Azure charges, use **Save cost** or **Dehydrate**.

## Dehydrate: what it removes and what it asks

![Dehydrate](img/rollback.png)

*How Dehydrate takes the lab down, and what its result says.*

Dehydrate works from the journal: it undoes what this lab recorded on this computer, newest first, then removes what else carries the lab's marker.

1. **Preview.** The Dehydrate page lists everything it will remove, and each tenant-wide change separately with what it affects.
2. **Your choice on tenant-wide changes.** For each of your admin roles and subscription Owner, the Temporary Access Pass policy, the Intune enrollment scope, the Defender connection in Intune, unified RBAC, Perception, the Perception agents' access, Global Secure Access and its traffic profiles, Agent 365, the Agent 365 connection to Azure AI Gateway, Purview DSPM and the Defender for Cloud plans of the Perception scenarios option, choose **Undo** or **Leave as is** (for Perception the second choice reads **Remind me to turn it off**). Perception's pay-as-you-go and the Defender for Cloud plans are set to **Undo** by default, because they bill; the rest default to **Leave as is**. Undo puts each Defender plan back to the tier it had before the lab. Juice Shop's home (Juice Shop option) is listed here too, with **Remove** or **Keep for next time**, and is kept unless you choose **Remove**; once it is removed, Dehydrate also deletes its resource group `rg-me7lab-shared` when the app made it and nothing else is in it. So is Front Door with its WAF policy (Juice Shop behind Azure WAF option), which bills every month and is therefore removed unless you choose **Keep for next time**.
3. **Removal.** Objects are deleted, and the lab's deleted Entra users and groups and its Foundry resource are purged from their recycle bins, so the names are free again. An Azure delete counts as done only when Azure no longer finds the object. Resource groups, Container Apps environments and API Management services can take Azure 15 minutes or more to delete: Dehydrate starts their delete, goes on with the rest, and checks them all together at the end, for up to 25 minutes. One Azure is still deleting then is listed as **Still being deleted**, not as a failure. One Azure stopped deleting (it reads back three times as no longer deleting) is listed as not removed, since it still exists and still costs money, with where to look for the reason. One whose delete Azure took but the app could then not read (for about a minute, or at once when the network or the sign-in is lost) is listed as not removed too: nothing says whether it is gone, so choose **Dehydrate lab** again once Azure can be read, and it looks again.
4. **Objects not on this computer's record.** Next, Dehydrate removes what still carries this lab's marker but is not on this computer's record, made while another computer ran the lab or left by an interrupted run. These are the same objects **Find leftovers** removes (see below). Something that has the lab's name but not its marker is not deleted; the result lists it as **Check in the portal**.
5. **Borrowed licenses go back, then your admin roles and subscription Owner go last.** Licenses borrowed from sample users are given back once the lab's users are gone (their seats are then free). Your roles and Owner go only when everything else is removed: a retried delete may still need them. While anything else is left, they stay and the result says so; the next Dehydrate that removes the rest removes them too. When all that is left is Azure finishing its own deletes, the roles are listed as left as is for now, not as a failure.
6. **Settings the app changed are restored only if they still hold the value the lab set.** A setting you changed by hand afterwards is kept and listed, and so is one that no longer exists in the tenant (there is nothing to put back).
7. **Changes you undo in a portal.** Some changes exist only in a Microsoft portal: the Defender portal connection, unified RBAC, Perception, Agent 365, the Agent 365 connection to Azure AI Gateway (MCP option), the sample agent's entry in Microsoft 365 Copilot and Teams (the agent itself is deleted, so it no longer answers), Purview DSPM, and, once you remove Juice Shop's home, the DNS records of the Juice Shop option, which stay in your domain until you remove them (while the home is kept they keep working, and Dehydrate leaves them as they are). The list of recorded changes marks each one **You undo in portal**, and the result lists each with what to do and an **Open portal** button. Global Secure Access activation cannot be undone; turn off the traffic profiles if you no longer want traffic routed.
8. **Billing check.** Dehydrate ends by reading the tenant and the subscription back and says whether anything the lab created still costs money, including whether Perception's pay-as-you-go is still on. Perception counts as the lab's when it bills to the lab resource group or the lab recorded turning it on; billed anywhere else, it is listed as **Left as is** with where it bills, since it may serve more than the lab. A source it could not read is reported as "could not check", never as clean. A setting you turned on yourself for the lab that is still on (Defender for Servers for the whole subscription, which the lab's Active Directory servers needed) is listed as **Left on** with where to turn it off: the app did not turn it on, so it does not turn it off, and the result never says nothing billable is left above it.
9. **The result.** One line says **Clean** (everything the lab made is removed and nothing billable is left), **Clean, apart from** the changes only you can undo in a portal and those kept on purpose (you chose **Leave as is**, or another lab still uses them), **Almost clean** while Azure is still deleting something (Dehydrate again in 15 minutes to confirm), **Not confirmed clean** when the bill could not be checked, or **Not clean** with each item that is left and why. Each line that is not removed says what to do next. The command line prints the same as `CLEAN`, `CLEAN apart from …`, `ALMOST CLEAN`, `NOT CONFIRMED CLEAN` or `NOT CLEAN`, with a `KEPT`, `STILL BEING DELETED`, `LEFT AS IS` or `LEFT ON` line for each such item.

**Deleting the lab desktop's Entra device** needs the lab app's `Directory.AccessAsUser.All` permission and a device admin role (Global Administrator, Intune Administrator, Cloud Device Administrator or Windows 365 Administrator). Microsoft Graph allows a signed-in admin to delete a device only with that permission. When the tenant's setup lacks it, the Dehydrate page says so before you start: choose **Set up this tenant again** on Connect once. Until then the device record (which costs nothing) is listed as not removed and stays on the record, so the next Dehydrate retries it.

**Find leftovers** on the Dehydrate page searches for objects carrying this lab's id that the journal does not hold, for example from an interrupted run, and removes them only when you ask. It removes only objects named or marked for this lab: the resource groups `rg-me7lab-<id>`, `rg-me7lab-<id>-scenario` and `rg-me7lab-<id>-identity` that also carry the tag `me7lab=<id>`, the lab group with the description the app gives it, users with the lab's `employeeType`, Intune scripts and policies named `ME7 Lab <id> …`, the Entra log setting `me7lab-<id>`, and the device records of the lab's VM. Anything that only shares a name is listed for you to check, and nothing found by name alone is purged from a recycle bin. An Azure delete that takes long is waited for, up to 25 minutes, with a line each minute; what Azure is still deleting after that, or was already deleting when the search found it, is listed as **still being deleted**, not as a failure: choose **Look again** in 15 minutes to confirm it is gone.

**Other labs in this tenant**, also on the Dehydrate page, looks for labs of this app other than the current one: an earlier lab, or one another computer started. It finds them by their lab group, their personas (also in the recycle bin) and their tagged Azure resource groups in every subscription you can read, and lists what it saw of each. **Remove lab <id>'s objects** (you type the id to confirm) removes what carries that lab's marker, the same objects Find leftovers removes for this lab. It refuses a lab another computer is running, and a lab saved on this computer, which you remove with its own Dehydrate. Tenant settings that lab changed are not undone there, apart from those that cost money and that this computer still holds on its record of that lab (the Defender for Cloud plans, Front Door for Juice Shop), which are put back as Dehydrate does.

**Remove the tenant setup**, after Dehydrate ends clean, deletes the app registration that tenant setup created (only when you alone own it or nobody does; one another admin set up or co-owns is left in place and named, and your own consent to it is removed; one another lab saved on this computer signs in with stays), and also older registrations of this app that an earlier setup left, when nobody else owns them or has consented to them and no other lab on this computer uses them, then removes the lab from this computer. It is offered once nothing of the lab is left on this computer's record apart from tenant-wide changes you chose to keep; those stay in the tenant. It waits while the last Dehydrate, in the window or the command line, could not remove everything, and while Perception pay-as-you-go is still on for this lab (turn it off in the Defender portal, then Dehydrate again). `remove-setup --check-only` says whether it can run yet.
