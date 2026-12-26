//! Devices: the lab VM enrolled in Intune, the Defender for Endpoint
//! connection in Intune, and the EDR policy that onboards the VM.

use crate::engine::OrNoted;
use super::session_host::SessionHost;
use super::{enc, field};
use crate::api::{Api, ApiError, Method, GRAPH};
use crate::engine::journal::Change;
use crate::engine::{find_one, Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode, NEEDS_PORTAL};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

/// The well-known Intune MDM application ID used for automatic enrollment.
pub const INTUNE_MDM_APP_ID: &str = "0000000a-0000-0000-c000-000000000000";

pub struct MdmScope;

#[async_trait]
impl Step for MdmScope {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mdm-scope", stage: "Identity", title: "Let lab devices enroll in Intune automatically",
            why: "When the lab VM joins Entra ID, automatic enrollment hands it to Intune so policies, Defender onboarding and app installs follow without touching the machine.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/intune/intune-service/enrollment/windows-enroll",
            portal_url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_DeviceSettings/DevicesEnrollmentMenu/~/windowsEnrollment"),
            depends_on: &["lab-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let group_id = ctx.require_output("groupId")?;
        let base = format!("{GRAPH}/beta/policies/mobileDeviceManagementPolicies/{INTUNE_MDM_APP_ID}");
        // GET .../includedGroups answers 404; $expand is the readable form.
        let Some(policy) = ctx.api.get_opt(&format!("{base}?$expand=includedGroups($select=id)")).await? else {
            return Ok(Inspection::Blocked { reason: "Intune MDM is not available in this tenant. Check the Intune license.".into() });
        };
        match field(&policy, "appliesTo").as_str() {
            "all" => Ok(Inspection::Done { evidence: "Intune automatic enrollment already applies to all users.".into() }),
            "selected" => {
                let groups = policy.get("includedGroups").and_then(Value::as_array).cloned().unwrap_or_default();
                Ok(if groups.iter().any(|g| field(g, "id") == group_id) {
                    Inspection::Done { evidence: "Lab group is in the Intune enrollment scope.".into() }
                } else {
                    Inspection::Needed { changes: vec!["Add the lab group to Intune automatic enrollment (existing groups kept)".into()] }
                })
            }
            "" | "none" => Ok(Inspection::Needed { changes: vec!["Set Intune automatic enrollment scope to Some, containing only the lab group".into()] }),
            other => Ok(Inspection::Blocked { reason: crate::engine::unknown_state("Intune automatic enrollment", other) }),
        }
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let group_id = ctx.require_output("groupId")?;
        let base = format!("{GRAPH}/beta/policies/mobileDeviceManagementPolicies/{INTUNE_MDM_APP_ID}");
        let policy = ctx.api.get(&base).await?;
        let applies_to = field(&policy, "appliesTo");
        if applies_to == "all" {
            return Ok("Already enrolling all users.".into());
        }
        if !matches!(applies_to.as_str(), "" | "none" | "selected") {
            return Err(crate::engine::unknown_state("Intune automatic enrollment", &applies_to));
        }
        // Graph refuses PATCH appliesTo=selected ("Possible values are 'all'
        // or 'none'"): the scope becomes "selected" when a group is included.
        // The scope turns "selected" as a side effect of the group add: record
        // both before the call. Undo treats "still at the old value" as done.
        let scope = if applies_to != "selected" {
            Some(ctx.record_first(&Change::Patched {
                label: "Intune automatic enrollment scope".into(),
                url: base.clone(),
                restore_method: "PATCH".into(),
                prior: json!({ "appliesTo": applies_to }),
                // labGroupId tells dehydrate which included group is the lab's.
                applied: json!({ "appliesTo": "selected", "labGroupId": group_id }),
                compare_keys: vec!["appliesTo".into()],
            })?)
        } else {
            None
        };
        let member = ctx.record_first(&Change::Created {
            label: "Lab group in Intune enrollment scope".into(),
            delete_url: format!("{base}/includedGroups/{group_id}/$ref"),
            purge_url: None,
        })?;
        if let Err(e) = ctx
            .api
            .call(Method::Post, &format!("{base}/includedGroups/$ref"), Some(json!({
                "@odata.id": format!("{GRAPH}/beta/groups/{group_id}")
            })))
            .await
        {
            ctx.abandon(member, &e)?;
            if let Some(scope) = scope {
                ctx.abandon(scope, &e)?;
            }
            return Err(e.to_string());
        }
        if scope.is_some() {
            let after = field(&ctx.api.get(&base).await?, "appliesTo");
            if after != "selected" {
                return Err(format!(
                    "The lab group was added, but Intune automatic enrollment is still '{after}'. In Intune > Devices > Enrollment > Windows > Automatic Enrollment, set MDM user scope to Some (the lab group is already listed), then choose Continue hydrating."
                ));
            }
        }
        Ok("Lab group added to Intune automatic enrollment.".into())
    }
}

pub struct IntuneEnrollment;

impl IntuneEnrollment {
    async fn entra_object_id(ctx: &StepCtx<'_>, device: &Value) -> Result<Option<String>, String> {
        let device_id = field(device, "azureADDeviceId");
        if device_id.is_empty() {
            return Ok(None);
        }
        Ok(find_one(ctx.api, &format!("{GRAPH}/v1.0/devices?$filter=deviceId%20eq%20'{device_id}'&$select=id")).await?.map(|d| field(&d, "id")))
    }

    async fn in_lab_group(ctx: &StepCtx<'_>, device: &Value) -> Result<bool, String> {
        let Some(object_id) = Self::entra_object_id(ctx, device).await? else { return Ok(false) };
        let group_id = ctx.require_output("groupId")?;
        let members = ctx.api.list(&format!("{GRAPH}/v1.0/groups/{group_id}/members/microsoft.graph.device?$select=id")).await?;
        Ok(members.iter().any(|m| field(m, "id") == object_id))
    }

    /// The Intune record of the VM. A rebuilt VM can leave a stale record
    /// with the same name: prefer one whose Entra device still exists, then
    /// the most recent check-in.
    async fn find_device(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        let url = format!(
            "{GRAPH}/v1.0/deviceManagement/managedDevices?$filter=deviceName%20eq%20'{}'&$select=id,deviceName,azureADDeviceId,complianceState,lastSyncDateTime",
            enc(&ctx.vm_name()?)
        );
        let mut devices = ctx.api.list(&url).await?;
        if devices.len() <= 1 {
            return Ok(devices.pop());
        }
        devices.sort_by_key(|d| std::cmp::Reverse(field(d, "lastSyncDateTime")));
        for device in &devices {
            if Self::entra_object_id(ctx, device).await?.is_some() {
                return Ok(Some(device.clone()));
            }
        }
        Ok(devices.into_iter().next())
    }

    /// Journal the VM's Entra device as soon as Entra lists it, so a teardown
    /// before Intune enrollment still removes it.
    async fn journal_entra_device(ctx: &StepCtx<'_>, object_id: &str) -> Result<(), String> {
        let delete_url = format!("{GRAPH}/v1.0/devices/{object_id}");
        let journaled = ctx.journal.open_entries(&ctx.lab.lab_id)?.iter().any(|e| matches!(&e.change, Change::Created { delete_url: u, .. } if *u == delete_url));
        if !journaled {
            ctx.record(Change::Created { label: format!("Entra device {}", ctx.vm_name()?), delete_url, purge_url: None })?;
        }
        Ok(())
    }

    async fn entra_device_by_name(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
        let url = format!("{GRAPH}/v1.0/devices?$filter=displayName%20eq%20'{}'&$select=id,displayName", enc(&ctx.vm_name()?));
        Ok(find_one(ctx.api, &url).await?.map(|d| field(&d, "id")))
    }
}

#[async_trait]
impl Step for IntuneEnrollment {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "intune-enrollment", stage: "Endpoint", title: "Wait for the VM to appear in Intune",
            why: "Entra join and Intune enrollment are separate gates. The VM must check in with Intune before Defender onboarding and app installs can reach it.",
            mode: StepMode::Wait, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/intune/intune-service/fundamentals/azure-virtual-desktop",
            portal_url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_DeviceSettings/DevicesWindowsMenu/~/windowsDevices"),
            depends_on: &["session-host"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !ctx.lab.options.include_vm {
            return Ok(Inspection::Done { evidence: "VM skipped by choice.".into() });
        }
        Ok(match (Self::find_device(ctx).await?, ctx.output("managedDeviceId")?) {
            (Some(device), Some(recorded)) if field(&device, "id") == recorded => {
                if !Self::in_lab_group(ctx, &device).await? {
                    return Ok(Inspection::Needed { changes: vec![format!("Add {} to {}", ctx.vm_name()?, ctx.lab.group_name())] });
                }
                Inspection::Done { evidence: format!("{} is managed by Intune (last sync {}) and in {}.", field(&device, "deviceName"), field(&device, "lastSyncDateTime"), ctx.lab.group_name()) }
            }
            _ => Inspection::Needed { changes: vec![format!("Wait until {} checks in with Intune (up to 30 minutes)", ctx.vm_name()?)] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // A VM that is switched off never checks in: start it first.
        SessionHost::start_if_off(ctx, &ctx.vm_name()?, "so it can check in with Intune").await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30 * 60);
        let device = loop {
            if let Some(device) = Self::find_device(ctx).await? {
                break device;
            }
            if let Some(object_id) = Self::entra_device_by_name(ctx).await? {
                Self::journal_entra_device(ctx, &object_id).await?;
            }
            if tokio::time::Instant::now() > deadline {
                return Err(format!("{} has not checked in with Intune after 30 minutes. Connect to it once (VM and users > Open Windows App), then choose Continue hydrating.", ctx.vm_name()?));
            }
            ctx.note(format!("Checked Intune: {} has not checked in yet. Next check in 60 s.", ctx.vm_name()?));
            crate::engine::stop::pause(&ctx.lab.lab_id, Duration::from_secs(60)).await?;
        };
        let managed_id = field(&device, "id");
        let entra_object_id = Self::entra_object_id(ctx, &device).await?;
        let already_recorded = ctx.output("managedDeviceId")?.as_deref() == Some(managed_id.as_str());
        // Entra device first in the journal so it is removed after the Intune record.
        // Tracked on its own: on a first pass it may not be visible yet.
        match entra_object_id.as_ref() {
            Some(id) => Self::journal_entra_device(ctx, id).await?,
            // Not linked yet: the device may still be listed by name.
            None => {
                if let Some(id) = Self::entra_device_by_name(ctx).await? {
                    Self::journal_entra_device(ctx, &id).await?;
                }
            }
        }
        if !already_recorded {
            ctx.record(Change::Created {
                label: format!("Intune device record {}", ctx.vm_name()?),
                delete_url: format!("{GRAPH}/v1.0/deviceManagement/managedDevices/{managed_id}"),
                purge_url: None,
            })?;
            ctx.set_output("managedDeviceId", &managed_id)?;
        }
        // Device-targeted policies (EDR onboarding, compliance) reach the VM through the lab group.
        let Some(object_id) = entra_object_id else {
            return Err("The VM is in Intune but its Entra device is not visible yet. Choose Continue hydrating in a few minutes.".into());
        };
        if !Self::in_lab_group(ctx, &device).await? {
            let group_id = ctx.require_output("groupId")?;
            ctx.api
                .call(Method::Post, &format!("{GRAPH}/v1.0/groups/{group_id}/members/$ref"), Some(json!({
                    "@odata.id": format!("{GRAPH}/v1.0/directoryObjects/{object_id}")
                })))
                .await?;
            ctx.record(Change::Created {
                label: format!("{} in {}", ctx.vm_name()?, ctx.lab.group_name()),
                delete_url: format!("{GRAPH}/v1.0/groups/{group_id}/members/{object_id}/$ref"),
                purge_url: None,
            })?;
        }
        Ok(format!("{} is enrolled in Intune and in {}.", ctx.vm_name()?, ctx.lab.group_name()))
    }

    fn verify_timeout(&self) -> Duration {
        Duration::from_secs(60)
    }
}

/// Defender for Endpoint's Mobile Threat Defense connector ID in Intune.
const MDE_CONNECTOR_ID: &str = "fc780465-2017-40d4-a0c5-307022471b92";

pub struct DefenderIntuneConnection;

#[async_trait]
impl Step for DefenderIntuneConnection {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "defender-intune", stage: "Endpoint", title: "Connect Defender for Endpoint to Intune",
            why: "This connection lets Intune push Defender onboarding and lets Defender risk feed Intune compliance. The app turns on the Intune side; the Defender side is a portal switch if it is not already on.",
            mode: StepMode::Auto, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/intune/intune-service/protect/advanced-threat-protection-configure",
            portal_url: Some("https://security.microsoft.com/securitysettings/endpoints/integration"),
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let connector = Self::connector(ctx).await?;
        let partner_on = connector.as_ref().is_some_and(|c| matches!(field(c, "partnerState").as_str(), "available" | "enabled"));
        let windows_on = connector.as_ref().and_then(|c| c.get("windowsEnabled")).and_then(Value::as_bool).unwrap_or(false);
        Ok(match (partner_on, windows_on) {
            (true, true) => Inspection::Done { evidence: "Defender for Endpoint connector is active in Intune for Windows.".into() },
            (true, false) => Inspection::Needed { changes: vec!["Intune: connect Windows devices to Defender for Endpoint".into()] },
            (false, _) => Inspection::Needed {
                changes: vec![
                    "In the Defender portal: System > Settings > Endpoints > General > Advanced features > Intune connection: On, then Save preferences (portal only)".into(),
                    "Intune: connect Windows devices to Defender for Endpoint".into(),
                ],
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let connector = Self::connector(ctx).await?;
        let partner_on = connector.as_ref().is_some_and(|c| matches!(field(c, "partnerState").as_str(), "available" | "enabled"));
        if !partner_on {
            ctx.record(Change::Manual {
                label: "Defender for Endpoint ↔ Intune connection".into(),
                undo_hint: "Tenant-wide setting turned on in the portal. Leave it on, or turn off Intune connection in Defender > System > Settings > Endpoints > Advanced features.".into(),
                portal_url: "https://security.microsoft.com/securitysettings/endpoints/integration".into(),
            })?;
            return Err(format!("{NEEDS_PORTAL} In the Defender portal, go to System > Settings > Endpoints > General > Advanced features, turn on Intune connection and choose Save preferences; Microsoft offers no API for it. Then choose Continue hydrating: the app finishes the Intune side."));
        }
        let url = format!("{GRAPH}/v1.0/deviceManagement/mobileThreatDefenseConnectors/{MDE_CONNECTOR_ID}");
        let applied = json!({ "windowsEnabled": true });
        let entry = ctx.record_first(&Change::Patched {
            label: "Intune: Windows devices connected to Defender for Endpoint".into(),
            url: url.clone(),
            restore_method: "PATCH".into(),
            prior: json!({ "windowsEnabled": false }),
            applied: applied.clone(),
            compare_keys: vec!["windowsEnabled".into()],
        })?;
        let result = ctx.api.call(Method::Patch, &url, Some(applied)).await;
        if let Err(e) = &result {
            ctx.abandon(entry, e)?;
        }
        match result {
            Ok(_) => {}
            Err(ApiError::Permission(_)) => {
                return Err(format!("{NEEDS_PORTAL} The lab app lacks DeviceManagementServiceConfig.ReadWrite.All (run Set up this tenant again to add it). Or turn on Intune > Endpoint security > Microsoft Defender for Endpoint > Connect Windows devices, then choose Continue hydrating."));
            }
            Err(e) => return Err(e.to_string()),
        }
        Ok("Windows devices are connected to Defender for Endpoint in Intune.".into())
    }
}

impl DefenderIntuneConnection {
    async fn connector(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        ctx.api
            .get_opt(&format!("{GRAPH}/v1.0/deviceManagement/mobileThreatDefenseConnectors/{MDE_CONNECTOR_ID}"))
            .await
            .map_err(|e| e.to_string())
    }
}

pub struct MdeOnboardingPolicy;

#[async_trait]
impl Step for MdeOnboardingPolicy {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "mde-onboarding", stage: "Endpoint", title: "Onboard the VM to Defender with an Intune EDR policy",
            why: "An Endpoint detection and response policy assigned to the lab group onboards the VM's Defender sensor. Local AI agent discovery needs this sensor running.",
            mode: StepMode::Auto, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/intune/intune-service/protect/endpoint-security-edr-policy",
            portal_url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_Workflows/SecurityManagementMenu/~/edr"),
            depends_on: &["defender-intune", "lab-group"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let policies = ctx
            .api
            .list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name,platforms,templateReference&$expand=assignments"))
            .await?;
        // A policy only onboards the lab VM if it targets the lab group or all
        // devices; an EDR policy left from another lab does not count, nor
        // one that offboards devices.
        let group_id = ctx.output("groupId")?.unwrap_or_default();
        let ours = edr_policy_name(&ctx.lab.lab_id);
        let mut edr = None;
        for p in policies.iter().filter(|p| windows_edr(p) && edr_targets_lab(p, &group_id)) {
            if field(p, "name") == ours || matches!(edr_package(ctx.api, &field(p, "id")).await.as_deref(), Some("autofromconnector" | "onboard")) {
                edr = Some(p);
                break;
            }
        }
        Ok(match edr {
            Some(policy) => Inspection::Done { evidence: format!("EDR policy '{}' is assigned to the lab VM.", field(policy, "name")) },
            None => Inspection::Needed {
                changes: vec![format!(
                    "Create an Endpoint detection and response policy (Windows), onboarding from connector, assigned to {}",
                    ctx.lab.group_name()
                )],
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let group_id = ctx.require_output("groupId")?;
        let name = edr_policy_name(&ctx.lab.lab_id);
        let assign = |id: String| async move {
            ctx.api
                .call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{id}/assign"), Some(json!({
                    "assignments": [{ "target": { "@odata.type": "#microsoft.graph.groupAssignmentTarget", "groupId": group_id } }]
                })))
                .await
        };
        // 0. A retry after a failed assignment: the lab's policy already exists.
        let existing = ctx.api.list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name")).await?;
        if let Some(p) = existing.iter().find(|p| field(p, "name") == name) {
            // Made for this lab (on another computer, or before a failed
            // assignment): on this computer's record from now on.
            ctx.adopt("Intune EDR onboarding policy", &format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{}", field(p, "id")), None)?;
            // Made in the portal after an earlier run asked for it: Dehydrate
            // now deletes it through this record, so the portal reminder goes.
            for entry in ctx.journal.open_entries(&ctx.lab.lab_id)? {
                if entry.step_id == ctx.step_id && matches!(entry.change, Change::Manual { .. }) {
                    ctx.journal.mark_undone(entry.id)?;
                }
            }
            assign(field(p, "id")).await?;
            return Ok(format!("Assigned the existing EDR policy '{name}' to {}.", ctx.lab.group_name()));
        }
        // 1. Create it. Intune swaps the placeholder secret for the connector's
        //    onboarding package once the Defender connector is connected.
        let label = "Intune EDR onboarding policy";
        let find = format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name");
        let delete_tpl = format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{{id}}");
        let entry = ctx.pending(label, &find, Some(("name", &name)), &delete_tpl, None)?;
        let first_error = match ctx.api.call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies"), Some(edr_policy_body(&name))).await {
            Ok(created) => {
                let id = field(&created, "id");
                ctx.created(entry, label, &id, &delete_tpl, None)?;
                assign(id).await?;
                return Ok(format!("Created EDR policy '{name}' (onboarding from the Defender connector) for {}.", ctx.lab.group_name()));
            }
            Err(e) => {
                ctx.abandon(entry, &e)?;
                // Only a refusal is a reason to make it another way. After a
                // lost or late answer the policy may be there: the next run finds it.
                if !e.definitely_refused() && e.status() != Some(500) {
                    return Err(e.to_string());
                }
                e.to_string()
            }
        };
        // 2. Duplicate an existing connector-based EDR policy, which carries the package over.
        //    Only a Windows policy that onboards from the connector: never
        //    an offboarding policy or one with a hand-made package.
        let policies = ctx
            .api
            .list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name,platforms,templateReference"))
            .await?;
        let mut source = None;
        for p in policies.iter().filter(|p| windows_edr(p)) {
            if edr_package(ctx.api, &field(p, "id")).await.as_deref() == Some("autofromconnector") {
                source = Some(p);
                break;
            }
        }
        if let Some(source) = source {
            let entry = ctx.pending(label, &find, Some(("name", &name)), &delete_tpl, None)?;
            let copy = ctx
                .api
                .call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{}/createCopy", field(source, "id")), Some(json!({
                    "displayName": name,
                    "description": crate::engine::naming::named(&ctx.lab.lab_id, format!("Onboards {} devices to Defender for Endpoint. Managed by Microsoft ME7 Lab Hydrator.", ctx.lab.group_name()))
                })))
                .await;
            let copy = match copy {
                Ok(copy) => copy,
                Err(e) => {
                    ctx.abandon(entry, &e)?;
                    return Err(e.to_string());
                }
            };
            let id = field(&copy, "id");
            ctx.created(entry, label, &id, &delete_tpl, None)?;
            assign(id).await?;
            return Ok(format!("Created EDR policy '{name}' (copied from '{}', onboarding from the Defender connector) for {}.", field(source, "name"), ctx.lab.group_name()));
        }
        // 3. Guide the portal step, with the reason the API refused.
        ctx.record(Change::Manual {
            label: "Intune EDR onboarding policy".into(),
            undo_hint: format!("Delete '{name}' in Intune > Endpoint security > Endpoint detection and response."),
            portal_url: "https://intune.microsoft.com/#view/Microsoft_Intune_Workflows/SecurityManagementMenu/~/edr".into(),
        })?;
        Err(format!(
            "{NEEDS_PORTAL} Intune > Endpoint security > Endpoint detection and response > Create policy: Windows, Endpoint detection and response. Name it '{name}', set Microsoft Defender for Endpoint client configuration package type to Auto from connector, assign it to {}, then choose Check now. (The API refused: {})",
            ctx.lab.group_name(),
            crate::engine::summarize_error(&first_error)
        ))
    }
}

/// An Intune Endpoint detection and response policy for Windows.
fn windows_edr(policy: &Value) -> bool {
    policy
        .pointer("/templateReference/templateFamily")
        .and_then(Value::as_str)
        .is_some_and(|f| f.eq_ignore_ascii_case("endpointSecurityEndpointDetectionAndResponse"))
        && policy.get("platforms").and_then(Value::as_str).is_none_or(|p| p.eq_ignore_ascii_case("windows10"))
}

/// How an EDR policy sets up the Defender sensor (its client configuration
/// package type): autofromconnector, onboard or offboard. None when the
/// policy cannot be read.
async fn edr_package(api: &dyn Api, id: &str) -> Option<String> {
    let settings = api.list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{id}/settings")).await.or_noted("", "", r"an EDR policy's settings; it is not taken as the lab's way to onboard")?;
    edr_package_of(&settings)
}

pub fn edr_package_of(settings: &[Value]) -> Option<String> {
    const SETTING: &str = "device_vendor_msft_windowsadvancedthreatprotection_configurationtype";
    settings.iter().find_map(|setting| {
        let instance = setting.get("settingInstance")?;
        if instance.get("settingDefinitionId").and_then(Value::as_str) != Some(SETTING) {
            return None;
        }
        let value = instance.pointer("/choiceSettingValue/value").and_then(Value::as_str)?;
        Some(value.strip_prefix(SETTING).unwrap_or(value).trim_start_matches('_').to_ascii_lowercase())
    })
}

/// The lab's EDR policy, made by the app or by hand under this name.
pub fn edr_policy_name(lab_id: &str) -> String {
    crate::engine::naming::named(lab_id, format!("ME7 Lab {lab_id} EDR onboarding"))
}

/// Intune EDR policy (Windows) with the onboarding package "Auto from connector".
/// The connector secret is sent as a placeholder; Intune replaces it.
pub fn edr_policy_body(name: &str) -> Value {
    json!({
        "name": name,
        "description": "Onboards lab devices to Microsoft Defender for Endpoint through the Intune connector. Managed by Microsoft ME7 Lab Hydrator.",
        "platforms": "windows10",
        "technologies": "mdm,microsoftSense",
        "roleScopeTagIds": ["0"],
        "templateReference": { "templateId": "0385b795-0f2f-44ac-8602-9f65bf6adede_1" },
        "settings": [
            {
                "@odata.type": "#microsoft.graph.deviceManagementConfigurationSetting",
                "settingInstance": {
                    "@odata.type": "#microsoft.graph.deviceManagementConfigurationChoiceSettingInstance",
                    "settingDefinitionId": "device_vendor_msft_windowsadvancedthreatprotection_configurationtype",
                    "settingInstanceTemplateReference": { "settingInstanceTemplateId": "23ab0ea3-1b12-429a-8ed0-7390cf699160" },
                    "choiceSettingValue": {
                        "@odata.type": "#microsoft.graph.deviceManagementConfigurationChoiceSettingValue",
                        "value": "device_vendor_msft_windowsadvancedthreatprotection_configurationtype_autofromconnector",
                        "settingValueTemplateReference": { "settingValueTemplateId": "e5c7c98c-c854-4140-836e-bd22db59d651" },
                        "children": [{
                            "@odata.type": "#microsoft.graph.deviceManagementConfigurationSimpleSettingInstance",
                            "settingDefinitionId": "device_vendor_msft_windowsadvancedthreatprotection_onboarding_fromconnector",
                            "simpleSettingValue": {
                                "@odata.type": "#microsoft.graph.deviceManagementConfigurationSecretSettingValue",
                                "value": "Microsoft ATP connector enabled",
                                "valueState": "notEncrypted"
                            }
                        }]
                    }
                }
            },
            {
                "@odata.type": "#microsoft.graph.deviceManagementConfigurationSetting",
                "settingInstance": {
                    "@odata.type": "#microsoft.graph.deviceManagementConfigurationChoiceSettingInstance",
                    "settingDefinitionId": "device_vendor_msft_windowsadvancedthreatprotection_configuration_samplesharing",
                    "settingInstanceTemplateReference": { "settingInstanceTemplateId": "6998c81e-2814-4f5e-b492-a6159128a97b" },
                    "choiceSettingValue": {
                        "@odata.type": "#microsoft.graph.deviceManagementConfigurationChoiceSettingValue",
                        "value": "device_vendor_msft_windowsadvancedthreatprotection_configuration_samplesharing_1",
                        "settingValueTemplateReference": { "settingValueTemplateId": "f72c326c-7c5b-4224-b890-0b9b54522bd9" },
                        "children": []
                    }
                }
            }
        ]
    })
}

/// True when an EDR policy's assignments reach the lab group's devices.
pub fn edr_targets_lab(policy: &Value, group_id: &str) -> bool {
    policy.get("assignments").and_then(Value::as_array).is_some_and(|list| {
        list.iter().any(|a| {
            let kind = a.pointer("/target/@odata.type").and_then(Value::as_str).unwrap_or_default();
            kind.ends_with("allDevicesAssignmentTarget")
                || (kind.ends_with("groupAssignmentTarget") && !group_id.is_empty() && a.pointer("/target/groupId").and_then(Value::as_str) == Some(group_id))
        })
    })
}
