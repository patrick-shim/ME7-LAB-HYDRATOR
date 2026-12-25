//! Click-by-click portal instructions for the parts Microsoft exposes only in
//! a portal. Text may hold {lab}, {title} (what its display names start with),
//! {slug} (what its Azure names hold), {group}, {workspace} and {domain}; the
//! app fills them in. Each item names the page, the exact control and the value.

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuideItem {
    /// One short instruction, imperative.
    pub action: &'static str,
    /// The exact label of the control to use, as the portal shows it.
    pub control: Option<&'static str>,
    /// A value to type or pick; the app offers a copy button.
    pub value: Option<&'static str>,
    /// Opens the exact page for this item.
    pub url: Option<&'static str>,
    /// What the user sees when the item is done.
    pub expect: Option<&'static str>,
}

const fn item(action: &'static str) -> GuideItem {
    GuideItem { action, control: None, value: None, url: None, expect: None }
}

pub fn for_step(step_id: &str) -> Vec<GuideItem> {
    match step_id {
        "defender-intune" => vec![
            GuideItem {
                url: Some("https://security.microsoft.com/securitysettings/endpoints/integration"),
                expect: Some("The Advanced features list opens."),
                ..item("Open Defender endpoint advanced features")
            },
            GuideItem {
                control: Some("Microsoft Intune connection"),
                expect: Some("The switch shows On."),
                ..item("Scroll to the switch below and turn it On")
            },
            GuideItem { control: Some("Save preferences"), expect: Some("A confirmation banner appears."), ..item("Click the button at the bottom of the page") },
            item("Come back here and choose Continue hydrating: the app then turns on the Intune side (Windows devices), the step shows done, and the run builds the rest."),
        ],
        "mde-onboarding" => vec![
            GuideItem {
                url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_Workflows/SecurityManagementMenu/~/edr"),
                control: Some("Create policy"),
                ..item("Open Intune endpoint detection and response, then click")
            },
            GuideItem { control: Some("Platform: Windows · Profile: Endpoint detection and response"), ..item("Pick these, then click Create") },
            GuideItem { control: Some("Name"), value: Some("{title} {lab} EDR onboarding"), ..item("Type the name, then Next") },
            GuideItem {
                control: Some("Microsoft Defender for Endpoint client configuration package type"),
                value: Some("Auto from connector"),
                ..item("Pick this value, then Next twice")
            },
            GuideItem { control: Some("Add groups"), value: Some("{group}"), ..item("Search for the lab group, select it, then Next") },
            GuideItem { control: Some("Create"), expect: Some("\"Create policy\" succeeded appears top right."), ..item("Click") },
        ],
        "defender-portal" => vec![
            GuideItem {
                url: Some("https://security.microsoft.com/sentinelsettings/siem-workspaces"),
                expect: Some("A Workspaces list opens."),
                ..item("Open Defender portal > System > Settings > Microsoft Sentinel > SIEM workspaces")
            },
            GuideItem { value: Some("{workspace}"), ..item("Find the lab workspace in the list") },
            GuideItem {
                control: Some("⋮ > Connect"),
                ..item("Click the three dots next to its name, then Connect. If no workspace says Primary, choose \"Connect and set as primary\" instead")
            },
            GuideItem { expect: Some("The status changes to Connected (about 30 seconds)."), ..item("Wait") },
            item("Come back here. The app checks it by itself."),
        ],
        "defender-urbac" => vec![
            GuideItem {
                url: Some("https://security.microsoft.com/mtp_roles"),
                control: Some("Workload settings"),
                ..item("Open the Roles page, scroll to its top and click")
            },
            GuideItem { control: Some("Microsoft Defender for Endpoint"), expect: Some("The workload shows Active."), ..item("Turn it on and confirm Activate. Already on? Change nothing") },
            GuideItem { control: Some("Office 365, Identity, Cloud Apps, each Sentinel workspace"), expect: Some("Each shows Active."), ..item("Do the same for every other workload listed, so Perception's agents can read all of them") },
            item("Come back here and choose \"I've done it\"."),
        ],
        "perception" => vec![
            GuideItem { url: Some("https://security.microsoft.com/"), control: Some("Perception > Set up Perception"), ..item("Open the Defender portal home, then click") },
            GuideItem {
                control: Some("Estimate costs, then Enable pay as you go"),
                ..item("Review the cost first. It bills per agent outcome; budgets only notify. For a lab, pick few agents")
            },
            GuideItem { expect: Some("Defender RBAC shows Active."), ..item("Check the RBAC page of the wizard") },
            GuideItem { control: Some("Set up agents > Start Perception"), ..item("Pick the agents and give lab-analyst run and view access, then click") },
            GuideItem { control: Some("Perception > Agents"), ..item("After the wizard, open") },
            GuideItem { control: Some("Set up"), expect: Some("The agent shows Enabled."), ..item("For each agent listed as ready for setup (the Recon Agent too, and the Incident Remediation Agent and the Threat Hunting Agent when your tenant offers them), click") },
            item("Come back here and choose \"I've done it\"."),
        ],
        "perception-agents" => vec![
            GuideItem { url: Some("https://security.microsoft.com/"), control: Some("Perception > Agents"), ..item("Open the Defender portal and go to") },
            GuideItem { control: Some("Set up"), expect: Some("The agent shows Enabled."), ..item("For each agent listed as ready for setup (the Recon Agent too, and the Incident Remediation Agent and the Threat Hunting Agent when your tenant offers them), click") },
            item("Come back here and choose Continue hydrating: the app gives the agents the access setup leaves out."),
        ],
        "agent365" => vec![
            GuideItem { url: Some("https://admin.cloud.microsoft/"), control: Some("Agents"), ..item("Sign in as a Global Administrator and open") },
            GuideItem { control: Some("Activate"), ..item("Follow the Agent 365 activation prompt, accept the terms, then click") },
            GuideItem { control: Some("Agents > All agents"), expect: Some("Once the lab's Foundry agent is built, {slug}-{lab}-helpdesk is listed."), ..item("Open") },
            GuideItem {
                control: Some("Copilot > Settings > Frontier"),
                expect: Some("Agents shows a Shadow AI page, where agents found on devices such as OpenClaw appear."),
                ..item("For the Shadow AI page, opt the tenant in to the Frontier preview: open")
            },
            item("Come back here and choose \"I've done it\"."),
        ],
        "mcp-agent365" => vec![
            GuideItem { url: Some("https://admin.cloud.microsoft/"), control: Some("Agents > Settings > Gateways"), ..item("Sign in to the Microsoft 365 admin center as a Global Administrator (an AI Administrator can't do this) and open") },
            GuideItem { control: Some("Microsoft Azure"), expect: Some("A consent page lists the permissions Agent 365 asks for."), ..item("Turn on the toggle next to") },
            item("Review the permissions and accept them. This is a one-time consent for the tenant"),
            GuideItem {
                control: Some("Agents > Tools"),
                expect: Some("After a few minutes the lab's weather server ({title} {lab} weather) is listed under MCP servers, with source AI Gateway and the lab's gateway as publisher. Refresh the page if it is not there yet."),
                ..item("Open")
            },
            item("Come back here and choose \"I've done it\"."),
        ],
        "agent-approval" => vec![
            GuideItem { url: Some("https://admin.cloud.microsoft/?#/agents/all/requested"), control: Some("Agents > Requests"), ..item("Sign in to the Microsoft 365 admin center as a Global Administrator or AI Administrator and open") },
            GuideItem { control: Some("Publish to store"), ..item("Select {title} helpdesk {lab} and choose") },
            GuideItem { control: Some("Publish"), expect: Some("The page says You published {title} helpdesk {lab}, and the agent shows under Agents > All agents."), ..item("Choose All users, no pre-install and the default security template, accept the permissions, then choose") },
            GuideItem {
                url: Some("https://m365.cloud.microsoft/chat"),
                control: Some("Agents > Built by your org"),
                expect: Some("{title} helpdesk {lab} is listed; it can take up to an hour to appear."),
                ..item("Open Microsoft 365 Copilot and look under")
            },
            item("Come back here and choose \"I've done it\"."),
        ],
        "juice-dns" => vec![
            GuideItem { url: Some("https://security.microsoft.com/"), control: Some("Perception > Agents > Web App Pen Test Agent > Set up"), expect: Some("The agent's setup opens."), ..item("Sign in to the Defender portal as a Security Administrator and open") },
            GuideItem { control: Some("Approved targets"), expect: Some("Perception shows a verification token for the host name."), ..item("Under the heading below, add your host name as a target, without https:// and without a path") },
            item("Copy the token and paste it in the Perception token box below, so the app can check its TXT record"),
            item("Sign in where your domain's DNS is kept (Cloudflare, GoDaddy, Azure DNS, or ask your company's DNS team) and add the three records below, with names and values exactly as shown. Most providers add the domain to the name themselves"),
            GuideItem { control: Some("DNS only"), expect: Some("The cloud icon is grey, not orange."), ..item("In Cloudflare, set the CNAME record to") },
            item("Wait here: the app reads public DNS by itself and marks this step done once the required records are there. The next step then connects your host name; after that, use the Verify button on the target in Perception"),
        ],
        "juice-waf-dns" => vec![
            GuideItem { url: Some("https://security.microsoft.com/"), control: Some("Perception > Agents > Web App Pen Test Agent > Set up"), expect: Some("The agent's setup opens."), ..item("Sign in to the Defender portal as a Security Administrator and open") },
            GuideItem { control: Some("Approved targets"), expect: Some("Perception shows a verification token for the host name."), ..item("Under the heading below, add the WAF host name as a target of its own, without https:// and without a path") },
            item("Copy the token and paste it in the Perception token box below, so the app can check its TXT record"),
            item("Where your domain's DNS is kept, add the records below, or replace the values of records you added earlier, with names and values exactly as shown. Most providers add the domain to the name themselves"),
            GuideItem { control: Some("DNS only"), expect: Some("The cloud icon is grey, not orange."), ..item("In Cloudflare, set the CNAME record to") },
            item("Wait here: the app reads public DNS by itself and marks this step done once the required records are there. Front Door then checks the _dnsauth record and issues its certificate, from a few minutes up to an hour; after that, use the Verify button on the target in Perception"),
        ],
        "targets-dns" => vec![
            GuideItem { url: Some("https://learn.microsoft.com/en-us/azure/dns/delegate-subdomain"), ..item("If you have not done this before, read how one name of a domain is handed to Azure DNS at") },
            item("Open the DNS records of your domain where they are kept. Most providers add the domain to the name themselves"),
            item("Add one NS record for each row below, with names and values exactly as shown. All have the same name, and only the value differs"),
            item("Wait here: the app reads public DNS by itself and marks this step done once all of them are there. You do not do this again, and the app writes every other record of DVWA and WebGoat"),
        ],
        "purview-dspm" => vec![
            GuideItem { url: Some(super::governance::DSPM_TASKS_URL), control: Some("DSPM > Tasks and actions > Setup tasks"), ..item("Open the Purview portal at") },
            GuideItem { control: Some("Activate Microsoft Purview Audit"), expect: Some("The task shows a green check (Completed)."), ..item("If this task has no green check, open it and turn auditing on. Audit data takes up to a day to appear") },
            GuideItem { control: Some("Extend your insights for data discovery"), ..item("Open the task") },
            GuideItem { control: Some("Create policies"), expect: Some("The panel says Your policies have been created. One of them is \"DSPM for AI: Detect sensitive info added to AI sites\", in audit mode only."), ..item("Click") },
            item("Leave \"Set up pay-as-you-go billing\" and the other setup tasks as they are. Capturing prompts from Copilot in Fabric, Security Copilot and other AI apps needs pay-as-you-go billing, a separate cost decision"),
            item("Come back here and choose \"I've done it\"."),
        ],
        "operator-roles" => vec![
            GuideItem {
                url: Some("https://portal.azure.com/#view/Microsoft_Azure_Billing/SubscriptionsBladeV2"),
                expect: Some("Your subscriptions are listed."),
                ..item("Ask a subscription Owner to open Azure subscriptions, then pick the lab subscription")
            },
            GuideItem { control: Some("Access control (IAM) > Add > Add role assignment"), ..item("Click") },
            GuideItem { control: Some("Privileged administrator roles > Owner"), ..item("Pick the role, then Next") },
            GuideItem { control: Some("Select members"), value: Some("{you}"), ..item("Add your admin account, then Review + assign") },
            item("Come back here. The app checks it by itself."),
        ],
        "gsa-tenant" => vec![
            GuideItem {
                url: Some("https://entra.microsoft.com/#view/Microsoft_Azure_Network_Access/Welcome.ReactView"),
                expect: Some("The Global Secure Access Get started page opens."),
                ..item("Open Entra admin center > Global Secure Access > Get started")
            },
            GuideItem { control: Some("Activate"), expect: Some("The page says Global Secure Access is activated."), ..item("Click (needs Global Secure Access Administrator or Security Administrator)") },
            item("Come back here. The app checks it by itself."),
        ],
        "local-agents" => vec![
            GuideItem {
                url: Some("https://security.microsoft.com/v2/advanced-hunting"),
                expect: Some("Advanced hunting opens. Paste a query from \"Watch it in Defender advanced hunting\" below and choose Run query."),
                ..item("Optional: open Defender advanced hunting to watch for it yourself")
            },
            item("Connect to the lab VM with the Windows App (VM and users > Open Windows App)"),
            GuideItem { control: Some("OpenClaw"), expect: Some("The agent is running. With Lab options > Install Claude Desktop and OpenClaw on the VM, Claude Desktop opens and OpenClaw starts by themselves when you sign in."), ..item("Start an AI agent on the VM and leave it running (with the lab option on, signing in is enough)") },
            item("Come back later. Defender can take a few hours to discover it; choose Check now."),
        ],
        _ => vec![],
    }
}

/// What a person does about one finding of a check: a piece of the finding's
/// line that no other line has, and the clicks for it.
struct Fix {
    says: &'static str,
    items: &'static [GuideItem],
}

const DEFENDER: Option<&str> = Some("https://security.microsoft.com/");
const ENTRA: Option<&str> = Some("https://entra.microsoft.com/");
const SUBSCRIPTIONS: Option<&str> = Some("https://portal.azure.com/#view/Microsoft_Azure_Billing/SubscriptionsBladeV2");
const DEFENDER_ROLES: Option<&str> = Some("https://security.microsoft.com/mtp_roles");

const SET_UP_AGENTS: &[GuideItem] = &[
    GuideItem { url: DEFENDER, control: Some("Perception > Agents"), ..item("Open the Defender portal and go to") },
    GuideItem { control: Some("Set up"), expect: Some("The agent shows Enabled."), ..item("Choose an agent you want to use, then click") },
];

/// The findings of the step perception-readiness, by the prerequisite's name.
const READINESS: &[Fix] = &[
    Fix {
        says: r"Security Administrator for your admin account",
        items: &[
            GuideItem { url: ENTRA, control: Some("Entra ID > Roles & admins > Security Administrator"), ..item("Sign in to the Entra admin center as a Global Administrator and open") },
            GuideItem { control: Some("Add assignments"), value: Some("{you}"), expect: Some("Your account is listed under Active assignments."), ..item("Click, choose your admin account and add it") },
        ],
    },
    Fix {
        says: r"Defender unified RBAC on all workloads",
        items: &[
            GuideItem { url: DEFENDER_ROLES, control: Some("Workload settings"), ..item("Open the Roles page, scroll to its top and click") },
            GuideItem { expect: Some("Every workload shows Active."), ..item("Turn on each workload that is not Active yet") },
            item("Come back here and choose \"I've done it\" on the step for Defender's unified RBAC."),
        ],
    },
    Fix {
        says: r"Lab workspace connected to the Defender portal",
        items: &[
            GuideItem { url: Some("https://security.microsoft.com/sentinelsettings/siem-workspaces"), value: Some("{workspace}"), ..item("Open Defender's list of Sentinel workspaces and find the lab workspace") },
            GuideItem { control: Some("⋮ > Connect"), expect: Some("The status changes to Connected (about 30 seconds)."), ..item("Click the three dots next to its name, then") },
        ],
    },
    Fix {
        says: r"Right to grant the agents Azure roles",
        items: &[
            GuideItem { url: SUBSCRIPTIONS, control: Some("Access control (IAM) > Add > Add role assignment"), ..item("Ask an Owner of the lab subscription to open it in the Azure portal and click") },
            GuideItem { control: Some("Role Based Access Control Administrator"), value: Some("{you}"), ..item("They give your admin account the role below, or Owner") },
        ],
    },
];

/// The findings of the step perception-ready.
const READY: &[Fix] = &[
    Fix {
        says: r"Pay-as-you-go is off",
        items: &[
            GuideItem { url: DEFENDER, control: Some("Perception > Set up Perception"), ..item("Open the Defender portal home, then click") },
            GuideItem { control: Some("Estimate costs, then Enable pay as you go"), ..item("Review the cost first. It bills per agent outcome; budgets only notify. For a lab, pick few agents") },
        ],
    },
    Fix { says: r"offers no playbooks yet", items: SET_UP_AGENTS },
    Fix { says: r"No Perception agents yet", items: SET_UP_AGENTS },
    Fix {
        says: r"Disabled in Entra",
        items: &[
            GuideItem { url: ENTRA, control: Some("Entra ID > Agent identities"), ..item("Sign in to the Entra admin center and open") },
            item("Open each agent named above and turn it back on"),
        ],
    },
    Fix {
        says: r"More than one agent identity",
        items: &[
            GuideItem { url: DEFENDER, control: Some("Perception > Agents"), ..item("See which identity is Perception's own: open the Defender portal and go to") },
            GuideItem { url: ENTRA, control: Some("Entra ID > Agent identities"), ..item("Rename the other one, or ask its owner to, in the Entra admin center under") },
        ],
    },
    Fix {
        says: r"No Defender role for the agent user",
        items: &[
            GuideItem { url: DEFENDER_ROLES, control: Some("Agent"), expect: Some("The agents named above are among its assignments."), ..item("Open the Roles page of the Defender portal and select the role") },
            GuideItem { url: DEFENDER, control: Some("Perception > Agents"), ..item("An agent is not there? Finish its setup, which gives it the role: go to") },
        ],
    },
    Fix {
        says: r"Conditional Access blocks the agents",
        items: &[
            GuideItem { url: Some("https://entra.microsoft.com/#view/Microsoft_AAD_ConditionalAccess/ConditionalAccessBlade/~/Policies"), expect: Some("The list of Conditional Access policies opens."), ..item("Open the Conditional Access policies in the Entra admin center") },
            item("Open the policy named above, exclude Perception's agents from it, and save it"),
        ],
    },
    Fix {
        says: r"could not sign in to",
        items: &[
            GuideItem { url: ENTRA, control: Some("Entra ID > Sign-in logs"), ..item("Sign in to the Entra admin center and open") },
            GuideItem { control: Some("User sign-ins (non-interactive)"), ..item("Find the agent named above. The sign-ins of agent users are on the tab") },
            GuideItem { control: Some("Basic info"), expect: Some("Failure reason says what to change. The Conditional Access tab names a policy only if one blocked it."), ..item("Select the failed sign-in and read") },
        ],
    },
    Fix {
        says: r"has no Azure role on the lab subscription",
        items: &[
            GuideItem { url: SUBSCRIPTIONS, control: Some("Access control (IAM) > Add > Add role assignment"), ..item("Open the lab subscription in the Azure portal and click") },
            GuideItem { control: Some("Reader"), ..item("Pick the role, then Next") },
            GuideItem { control: Some("Select members"), ..item("Add each agent named above, then Review + assign") },
        ],
    },
];

/// The clicks for what a check found missing, and for nothing else: `lines`
/// are its findings. Empty when nothing found is done in a portal (the app
/// grants it, or Microsoft did not answer): the line itself says what to do.
pub fn for_findings(step_id: &str, lines: &[String]) -> Vec<GuideItem> {
    let fixes = match step_id {
        "perception-readiness" => READINESS,
        "perception-ready" => READY,
        _ => return for_step(step_id),
    };
    let mut items: Vec<GuideItem> = Vec::new();
    for fix in fixes.iter().filter(|fix| lines.iter().any(|line| line.contains(fix.says))) {
        for step in fix.items {
            if !items.contains(step) {
                items.push(step.clone());
            }
        }
    }
    if !items.is_empty() {
        items.push(item("Come back here. The app checks it by itself."));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clicks(step: &str, line: &str) -> Vec<GuideItem> {
        for_findings(step, &[line.to_owned()])
    }

    /// A check's clicks are those for what it found, never all it could find:
    /// a person with one failed sign-in is not sent to Conditional Access.
    #[test]
    fn a_check_shows_only_the_clicks_for_what_it_found() {
        let sign_in = clicks("perception-ready", "The agent user of Triage Agent could not sign in to Microsoft Graph (error 65001).");
        assert_eq!(sign_in[0].control, Some("Entra ID > Sign-in logs"));
        assert!(sign_in.iter().all(|step| !step.url.unwrap_or_default().contains("ConditionalAccess") && !step.url.unwrap_or_default().contains("portal.azure.com")));
        let policy = clicks("perception-ready", "Conditional Access blocks the agents: Block all agents. Exclude Perception's agents from it (Entra admin center > Conditional Access).");
        assert!(policy[0].url.unwrap().contains("ConditionalAccess"));
        for (step, fixes) in [("perception-readiness", READINESS), ("perception-ready", READY)] {
            for fix in fixes {
                let steps = clicks(step, fix.says);
                assert!(steps[0].url.is_some(), "{}: the first click opens the page", fix.says);
                assert_eq!(steps.last().unwrap().action, "Come back here. The app checks it by itself.");
                // One finding is one line of the table.
                assert_eq!(fixes.iter().filter(|other| fix.says.contains(other.says)).count(), 1, "{}", fix.says);
            }
        }
    }

    /// Two findings with the same clicks show them once; what the app grants
    /// itself or could not read has no clicks at all.
    #[test]
    fn clicks_are_not_repeated_and_not_invented() {
        let lines = ["Perception answers but offers no playbooks yet: set up its agents (Perception > Agents).", "No Perception agents yet: finish Set up Perception (Set up agents > Start Perception)."].map(str::to_owned);
        assert_eq!(for_findings("perception-ready", &lines).len(), SET_UP_AGENTS.len() + 1);
        for line in ["Could not check pay-as-you-go: timeout", "Still missing: Reader for Recon Agent. Choose Continue hydrating: the step 'Give Perception's agents the access setup leaves out' gives it."] {
            assert!(clicks("perception-ready", line).is_empty(), "{}", line);
        }
        assert_eq!(for_findings("gsa-tenant", &[]), for_step("gsa-tenant"));
    }

    /// Each piece in the table is still what the check writes.
    #[test]
    fn every_finding_in_the_table_is_one_the_checks_write() {
        let written = [include_str!("perception_ready.rs"), include_str!("perception_evidence.rs"), include_str!("perception.rs"), include_str!("secops.rs")].concat();
        for fix in READINESS.iter().chain(READY) {
            assert!(written.contains(fix.says), "no check writes {}", fix.says);
        }
    }
}
