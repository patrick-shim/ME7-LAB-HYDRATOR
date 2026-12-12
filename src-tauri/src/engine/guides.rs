//! Click-by-click portal instructions for the parts Microsoft exposes only in
//! a portal. Text may hold {lab}, {group}, {workspace} and {domain}; the app
//! fills them in. Each item names the page, the exact control and the value.

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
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
            item("Come back here. The app finishes the Intune side and checks it by itself."),
        ],
        "mde-onboarding" => vec![
            GuideItem {
                url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_Workflows/SecurityManagementMenu/~/edr"),
                control: Some("Create policy"),
                ..item("Open Intune endpoint detection and response, then click")
            },
            GuideItem { control: Some("Platform: Windows · Profile: Endpoint detection and response"), ..item("Pick these, then click Create") },
            GuideItem { control: Some("Name"), value: Some("E7 Lab {lab} EDR onboarding"), ..item("Type the name, then Next") },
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
                ..item("Open Defender > Settings > Microsoft Sentinel > SIEM workspaces")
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
                ..item("Open Defender > Permissions > Microsoft Defender XDR, then click")
            },
            GuideItem { control: Some("Endpoints"), expect: Some("The workload shows Active."), ..item("Turn on at least this workload and confirm Activate") },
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
        _ => vec![],
    }
}
