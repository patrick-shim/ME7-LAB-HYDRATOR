//! The foundation recipe (milestone M2): identities, roles, Azure landing zone,
//! and an Entra-joined, Intune-enrolled Windows 11 session host.
//!
//! Names and IDs are never hardcoded to a tenant: everything comes from the
//! [`LabContext`] or is looked up at run time (role definitions by display name,
//! SKUs from the tenant's own subscriptions).
//!
//! The catalog is here; the steps are in one file per area, and everything
//! public in them is also reachable as `steps::<name>`.

mod azure;
mod intune;
mod personas;
mod roles;
pub(crate) mod session_host;

pub use azure::*;
pub use intune::*;
pub use personas::*;
pub use roles::*;
pub use session_host::*;

use crate::engine::OrNoted;
use super::answers::field;
use super::Step;
use crate::api::{Api, ApiError, Method, GRAPH};
use serde_json::{json, Value};

/// Every step, in the order a run builds them. A step comes after the steps it
/// needs. What Microsoft finishes by itself is started early, and the steps
/// that wait for it come last, so that time passes while the rest is built.
/// The window groups the steps by subject (`src/journey.ts`).
pub fn catalog() -> Vec<Box<dyn Step>> {
    vec![
        Box::new(super::preflight::Preflight),
        Box::new(OperatorRoles),
        Box::new(LabGroup),
        Box::new(Personas),
        Box::new(Licenses),
        Box::new(TapPolicy),
        Box::new(DirectoryRoles),
        Box::new(MdmScope),
        Box::new(ResourceGroup),
        Box::new(LogAnalytics),
        Box::new(EntraDiagnostics),
        Box::new(Budget),
        Box::new(AzureRoles),
        Box::new(SessionHost),
        Box::new(IntuneEnrollment),
        Box::new(DefenderIntuneConnection),
        Box::new(MdeOnboardingPolicy),
        Box::new(super::secops::SentinelOnboard),
        Box::new(super::secops::DefenderPortalConnect),
        Box::new(super::secops::DefenderUrbac),
        Box::new(super::secops::PerceptionReadiness),
        Box::new(super::secops::Perception),
        Box::new(super::perception::PerceptionAgents),
        Box::new(super::perception_ready::PerceptionReady),
        Box::new(super::juice::JuiceShop),
        Box::new(super::juice::JuiceDns),
        Box::new(super::juice::JuiceDomain),
        Box::new(super::juice_waf::JuiceWaf),
        Box::new(super::juice_waf::JuiceWafDns),
        Box::new(super::targets::TargetsDns),
        // Before the long part of the run: Defender for Endpoint needs about 40
        // minutes to cover new servers, and does so while the rest is built.
        Box::new(super::identity::IdentityServers),
        Box::new(super::identity::IdentityDomain),
        Box::new(super::targets::TargetsNetwork),
        Box::new(super::targets::RunTarget(&super::targets::DVWA)),
        Box::new(super::targets::RunTarget(&super::targets::WEBGOAT)),
        Box::new(super::easm::EasmWorkspace),
        Box::new(super::exposure_graph::EasmExposure),
        Box::new(super::scenarios::ScenarioCloud),
        Box::new(super::scenarios::ScenarioDefender),
        Box::new(super::gsa::GsaTenant),
        Box::new(super::gsa::GsaProfiles),
        Box::new(super::gsa::GsaClient),
        Box::new(super::ai_agents::DefenderAiProtection),
        Box::new(super::foundry::FoundryAccount),
        Box::new(super::foundry::FoundryProject),
        Box::new(super::foundry::FoundryModel),
        Box::new(super::foundry::FoundryAccess),
        Box::new(super::foundry::FoundryAgent),
        Box::new(super::mcp::McpServer),
        Box::new(super::mcp::McpGateway),
        Box::new(super::mcp::McpAgentTool),
        Box::new(super::foundry::AgentPublish),
        Box::new(super::foundry::AgentApproval),
        Box::new(super::governance::Agent365),
        Box::new(super::mcp::McpAgent365),
        Box::new(super::governance::PurviewDspm),
        Box::new(super::vm_agents::VmAgents),
        // From here on the steps mostly wait: for you to run an agent on the
        // VM, for Defender to hear from the VM, for Front Door's certificate
        // and for the sensor. By now most of that has happened by itself.
        Box::new(super::ai_agents::LocalAgents),
        Box::new(super::scenarios::ScenarioSignals),
        Box::new(super::juice_waf::JuiceWafDomain),
        Box::new(super::easm::EasmDiscovery),
        Box::new(super::easm_seeds::EasmIpBlock),
        Box::new(super::easm_seeds::EasmLabDomain),
        Box::new(super::identity::IdentitySensor),
        Box::new(super::identity::IdentitySignals),
    ]
}

fn enc(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

/// The session host of the lab's host pool, as the Windows App sees it.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopAccess {
    pub host: String,
    /// Azure Virtual Desktop's status of the host, or "NotRegistered".
    pub status: String,
    pub assigned_user: Option<String>,
    /// The VM's power state ("running", "deallocated", ...), or "missing" when
    /// the VM is not built (Save cost or Dehydrate removed it, or not built yet).
    pub power: String,
}

fn session_host_url(lab: &crate::engine::LabContext, vm_name: &str) -> String {
    format!("{}/providers/Microsoft.DesktopVirtualization/hostPools/{}/sessionHosts/{vm_name}?api-version=2024-04-03", lab.rg_url(), session_host::host_pool_name(&lab.lab_id))
}

/// The VM's instance view says Azure is deleting it.
fn vm_deleting(instance_view: &Value) -> bool {
    instance_view
        .get("statuses")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.get("code").and_then(Value::as_str).is_some_and(|c| c.eq_ignore_ascii_case("ProvisioningState/deleting"))))
}

/// The power state in a VM's instance view ("running", "deallocated", "stopped"…).
pub(crate) fn power_of(instance_view: &Value) -> Option<String> {
    let statuses = instance_view.get("statuses").and_then(Value::as_array)?;
    statuses.iter().find_map(|x| x.get("code").and_then(Value::as_str).and_then(|c| c.strip_prefix("PowerState/")).map(str::to_owned))
}

/// Whether a power state means the VM is switched off, or on its way there.
pub(crate) fn is_off(power: &str) -> bool {
    matches!(power, "deallocated" | "deallocating" | "stopped" | "stopping")
}

pub async fn desktop_access(api: &dyn Api, lab: &crate::engine::LabContext, vm_name: &str) -> Result<DesktopAccess, String> {
    let view = format!("{}/providers/Microsoft.Compute/virtualMachines/{vm_name}/instanceView?api-version=2024-03-01", lab.rg_url());
    let power = match api.get_opt(&view).await? {
        None => "missing".to_owned(),
        // Save cost or Dehydrate is deleting it: neither Start nor Stop applies.
        Some(iv) if vm_deleting(&iv) => "deleting".to_owned(),
        Some(iv) => power_of(&iv).unwrap_or_else(|| "unknown".to_owned()),
    };
    let host = if matches!(power.as_str(), "missing" | "deleting") { None } else { api.get_opt(&session_host_url(lab, vm_name)).await? };
    Ok(DesktopAccess {
        host: vm_name.to_owned(),
        status: host.as_ref().and_then(|h| h.pointer("/properties/status")).and_then(Value::as_str).unwrap_or("NotRegistered").to_owned(),
        assigned_user: host.as_ref().and_then(|h| h.pointer("/properties/assignedUser")).and_then(Value::as_str).filter(|u| !u.is_empty()).map(str::to_owned),
        power,
    })
}

/// Issues a Temporary Access Pass for a lab user, within the tenant's own
/// pass policy (a policy set by hand may allow only one-time or shorter
/// passes). The pass is returned once and never stored or logged.
pub async fn issue_access_pass(api: &dyn Api, user_id: &str) -> Result<String, String> {
    let policy = api.get_opt(&format!("{GRAPH}{TAP_URL}")).await.or_noted("", "", r"the Temporary Access Pass policy; Microsoft's usual limits are used").flatten().unwrap_or_default();
    let number = |key: &str, default: i64| policy.get(key).and_then(Value::as_i64).unwrap_or(default);
    let (min, max) = (number("minimumLifetimeInMinutes", 60), number("maximumLifetimeInMinutes", 480));
    let lifetime = 480.clamp(min.min(max), max.max(min));
    let once = policy.get("isUsableOnce").and_then(Value::as_bool).unwrap_or(false);
    let tap = api
        .call(Method::Post, &format!("{GRAPH}/v1.0/users/{user_id}/authentication/temporaryAccessPassMethods"), Some(json!({ "lifetimeInMinutes": lifetime, "isUsableOnce": once })))
        .await
        .map_err(|e| match &e {
            ApiError::Failed(m) if e.status() == Some(400) => format!(
                "The tenant's Temporary Access Pass policy refused this pass. Check Entra > Protection > Authentication methods > Temporary Access Pass (enabled for the lab group, lifetime, one-time use). Microsoft said: {}",
                crate::engine::readable_message(m)
            ),
            other => crate::engine::readable_message(&other.to_string()),
        })?;
    tap.get("temporaryAccessPass")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "Microsoft did not return an access pass. Check the Temporary Access Pass policy step.".into())
}

/// The lab VM's real name: this computer's record, else the name the VM
/// deployment was given (a rebuild may pick "-2", and a lab continued on
/// another computer has no record yet), else the default.
pub async fn lab_vm_name(api: &dyn Api, lab: &crate::engine::LabContext, journal: &crate::engine::journal::Journal) -> Result<String, String> {
    if let Some(name) = journal.output(&lab.lab_id, "vmName")? {
        return Ok(name);
    }
    let url = crate::engine::deployment::url(&lab.rg_url(), &lab.lab_id, "me7lab-session-host");
    // A name that could not be read is not the default name: the VM would
    // read as not built while it bills.
    if let Some(deployment) = api.get_opt(&url).await? {
        if let Some(name) = deployment.pointer("/properties/parameters/vmName/value").and_then(Value::as_str).filter(|n| !n.is_empty()) {
            return Ok(name.to_owned());
        }
    }
    Ok(lab.vm_name())
}

#[cfg(test)]
mod tests;
