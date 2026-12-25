//! Global Secure Access recipe: tenant activation, the Microsoft and Internet
//! traffic forwarding profiles, and the Global Secure Access client on the lab
//! VM, installed by an Intune platform script assigned to the lab group.

use super::journal::Change;
use super::vm_agents::VmAgents;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode, NEEDS_PORTAL};
use crate::api::{ApiError, Method, GRAPH};
use async_trait::async_trait;
use base64::Engine;
use serde_json::{json, Value};

const GSA_PORTAL: &str = "https://entra.microsoft.com/#view/Microsoft_Azure_Network_Access/Welcome.ReactView";

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// The Global Secure Access client supports one interactive session per machine.
pub const MULTI_SESSION_REASON: &str = "Not chosen: the lab desktop is Windows 11 Enterprise multi-session, which the Global Secure Access client does not support. Install the client on a single-session Windows device; see the follow-up guide.";

// ------------------------------------------------------------ tenant

pub struct GsaTenant;

impl GsaTenant {
    /// Whether the tenant is activated, or Microsoft is at it.
    async fn requested(ctx: &StepCtx<'_>) -> Result<bool, String> {
        let status = ctx.api.get(&format!("{GRAPH}/beta/networkAccess/tenantStatus")).await?;
        Ok(matches!(s(&status, "onboardingStatus").as_str(), "onboarded" | "onboardingInProgress"))
    }
}

#[async_trait]
impl Step for GsaTenant {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "gsa-tenant", stage: "Global Secure Access", title: "Turn on Global Secure Access",
            why: "Global Secure Access (Entra Internet Access and Private Access) routes the lab's traffic through Microsoft's edge, so you can see and control which sites and AI services users and agents reach.",
            mode: StepMode::Auto, reversibility: Reversibility::Irreversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/global-secure-access/how-to-get-started-with-global-secure-access",
            portal_url: Some(GSA_PORTAL),
            // Activation needs Global Secure Access or Security Administrator,
            // not the subscription Owner that operator-roles may still wait for.
            depends_on: &[], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let status = ctx.api.get(&format!("{GRAPH}/beta/networkAccess/tenantStatus")).await?;
        Ok(match s(&status, "onboardingStatus").as_str() {
            "onboarded" => Inspection::Done { evidence: "Global Secure Access is active in the tenant.".into() },
            "onboardingInProgress" | "offboardingInProgress" => Inspection::Needed { changes: vec!["Wait for Global Secure Access activation to finish (a few minutes)".into()] },
            "onboardingErrorOccurred" | "offboardingErrorOccurred" => Inspection::Blocked {
                reason: format!("Global Secure Access activation failed: {}. Check Entra admin center > Global Secure Access > Get started.", s(&status, "onboardingErrorMessage")),
            },
            other => Inspection::Needed { changes: vec![format!("Activate Global Secure Access (now: {})", if other.is_empty() { "not activated" } else { other })] },
        })
    }

    /// Activation can take several minutes.
    fn verify_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(15 * 60)
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        match if Self::requested(ctx).await? { Ok(Value::Null) } else { ctx.api.call(Method::Post, &format!("{GRAPH}/beta/networkAccess/microsoft.graph.networkaccess.onboard"), None).await } {
            Ok(_) => {}
            // Activated meanwhile: a conflict can also mean that the tenant is busy.
            Err(e) if e.status() == Some(409) && Self::requested(ctx).await? => {}
            Err(ApiError::Permission(_)) => {
                return Err(format!(
                    "{NEEDS_PORTAL} Entra admin center > Global Secure Access > Get started > Activate (needs Global Secure Access Administrator or Security Administrator), then choose Check now."
                ))
            }
            Err(e) => return Err(e.to_string()),
        }
        // Activation is tenant-wide and stays; Microsoft offers no deactivation.
        ctx.record(Change::Manual {
            label: "Global Secure Access activated in the tenant".into(),
            undo_hint: "Activation cannot be undone. Turn off the traffic forwarding profiles if you no longer want traffic routed.".into(),
            portal_url: GSA_PORTAL.into(),
        })?;
        Ok("Global Secure Access activation started.".into())
    }
}

// ------------------------------------------------------------ profiles

pub struct GsaProfiles;

/// The forwarding profiles a lab needs on: Microsoft traffic and Internet traffic.
pub const LAB_PROFILES: &[&str] = &["m365", "internet"];

#[async_trait]
impl Step for GsaProfiles {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "gsa-profiles", stage: "Global Secure Access", title: "Enable the Microsoft and Internet traffic profiles",
            why: "Traffic forwarding profiles decide which traffic the client sends through Global Secure Access. Microsoft traffic gives tenant restrictions and sign-in logs; Internet traffic lets web content filtering and AI app discovery see the rest.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/entra/global-secure-access/concept-traffic-forwarding",
            portal_url: Some("https://entra.microsoft.com/#view/Microsoft_Azure_Network_Access/ForwardingProfile.ReactView"),
            depends_on: &["gsa-tenant"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let profiles = ctx.api.list(&format!("{GRAPH}/beta/networkAccess/forwardingProfiles?$select=id,name,state,trafficForwardingType")).await?;
        let off: Vec<String> = disabled_lab_profiles(&profiles).iter().map(|p| s(p, "name")).collect();
        let absent = absent_lab_profiles(&profiles);
        if !absent.is_empty() {
            return Ok(Inspection::Needed { changes: absent.iter().map(|kind| not_listed_yet(kind)).chain(off.into_iter().map(|n| format!("Enable {n}"))).collect() });
        }
        Ok(if off.is_empty() {
            Inspection::Done { evidence: "Microsoft and Internet traffic forwarding profiles are enabled.".into() }
        } else {
            Inspection::Needed { changes: off.into_iter().map(|n| format!("Enable {n}")).collect() }
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let profiles = ctx.api.list(&format!("{GRAPH}/beta/networkAccess/forwardingProfiles?$select=id,name,state,trafficForwardingType")).await?;
        let mut enabled = vec![];
        for profile in disabled_lab_profiles(&profiles) {
            let url = format!("{GRAPH}/beta/networkAccess/forwardingProfiles/{}", s(profile, "id"));
            let applied = json!({ "state": "enabled" });
            let entry = ctx.record_first(&Change::Patched {
                label: s(profile, "name"),
                url: url.clone(),
                restore_method: "PATCH".into(),
                prior: json!({ "state": s(profile, "state") }),
                applied: applied.clone(),
                compare_keys: vec!["state".into()],
            })?;
            if let Err(e) = ctx.api.call(Method::Patch, &url, Some(applied)).await {
                ctx.abandon(entry, &e)?;
                return Err(e.to_string());
            }
            enabled.push(s(profile, "name"));
        }
        let absent = absent_lab_profiles(&profiles);
        if !absent.is_empty() {
            let done = if enabled.is_empty() { String::new() } else { format!("Enabled {}. ", enabled.join(" and ")) };
            // Expected for a few minutes after activation: the run asks again at its end, and only then is it a failure.
            // The run says when it asks again and what to choose once it has given up, so these words say neither.
            return Err(format!("{}{done}{}", super::SETTLING, absent.iter().map(|kind| not_listed_yet(kind)).collect::<Vec<_>>().join(" ")));
        }
        Ok(if enabled.is_empty() { "Microsoft and Internet traffic forwarding profiles are enabled.".into() } else { format!("Enabled {}.", enabled.join(" and ")) })
    }
}

/// The lab's profile types Global Secure Access does not list (yet).
pub fn absent_lab_profiles(profiles: &[Value]) -> Vec<&'static str> {
    LAB_PROFILES.iter().copied().filter(|kind| !profiles.iter().any(|p| s(p, "trafficForwardingType") == *kind)).collect()
}

fn not_listed_yet(kind: &str) -> String {
    let name = if kind == "m365" { "Microsoft traffic" } else { "Internet access" };
    format!(
        "Global Secure Access does not list the {name} profile yet. It appears a few minutes after Global Secure Access is activated; if it never does, the tenant's licence may not include it (Microsoft Entra Suite or Internet Access)."
    )
}

pub fn disabled_lab_profiles(profiles: &[Value]) -> Vec<&Value> {
    profiles
        .iter()
        .filter(|p| LAB_PROFILES.contains(&s(p, "trafficForwardingType").as_str()) && !s(p, "state").eq_ignore_ascii_case("enabled"))
        .collect()
}

// ------------------------------------------------------------ client

pub struct GsaClient;

/// Installs the Global Secure Access client when it is missing. Runs as SYSTEM
/// through the Intune Management Extension.
pub const CLIENT_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
if (Get-Service -Name GlobalSecureAccessEngineService -ErrorAction SilentlyContinue) { 'Global Secure Access client already installed'; exit 0 }
$dst = Join-Path $env:TEMP 'GlobalSecureAccessClient.exe'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
Invoke-WebRequest -Uri 'https://aka.ms/GlobalSecureAccess-windows' -OutFile $dst -UseBasicParsing
$p = Start-Process -FilePath $dst -ArgumentList '/install', '/quiet', '/norestart' -Wait -PassThru
if ($p.ExitCode -notin 0, 3010) { throw "Installer exit code $($p.ExitCode)" }
'Global Secure Access client installed'
"#;

pub fn script_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("ME7 Lab {lab_id} Global Secure Access client"))
}

/// What Intune holds of a platform script an earlier run made, for a step
/// whose option is off now.
pub(super) enum Earlier {
    /// Never made on this computer, deleted since, or no longer assigned to the lab group: nothing goes on.
    Nothing,
    /// Intune lists it, assigned to the lab group.
    Assigned,
    /// The lab's record holds it, and Intune could not be read to see whether it is still there.
    Unread,
}

/// The lab's record only says a run made the script. The user may have
/// deleted it since, exactly as the step's words say to, so Intune is read
/// before the step says the script is still assigned. A read that fails
/// never fails a step whose option is off.
pub(super) async fn earlier_script(ctx: &StepCtx<'_>, name: &str) -> Result<Earlier, String> {
    if !ctx.recorded_as(&format!("Intune script {name}"))? {
        return Ok(Earlier::Nothing);
    }
    let Ok(scripts) = ctx.api.list(&format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts?$select=id,displayName&$expand=assignments")).await else {
        return Ok(Earlier::Unread);
    };
    let group_id = ctx.output("groupId")?.unwrap_or_default();
    let assigned = scripts.iter().filter(|script| s(script, "displayName") == name).any(|script| {
        script
            .get("assignments")
            .and_then(Value::as_array)
            // The group's id is not on this computer: any assignment counts.
            .is_some_and(|all| all.iter().any(|one| group_id.is_empty() || one.pointer("/target/groupId").and_then(Value::as_str) == Some(group_id.as_str())))
    });
    Ok(if assigned { Earlier::Assigned } else { Earlier::Nothing })
}

/// Output: the VM build on which the app installed the client itself, with
/// Azure Run Command, after Intune's script failed there. Intune does not run
/// a failed script again, so its state stays failed on that VM.
const BY_RUN_COMMAND: &str = "gsaClientByRunCommand";

/// Which VM build this is: its name and when the lab built it. A VM built
/// again needs the client again.
fn vm_build(ctx: &StepCtx<'_>, vm: &str) -> Result<String, String> {
    Ok(format!("{vm}@{}", ctx.output(super::hunting::VM_BUILT_AT)?.unwrap_or_default()))
}

/// What to do when the Run Command install fails too.
const CLIENT_AGAIN: &str = "Choose Continue hydrating to try again; if it keeps failing, sign in to the VM and run https://aka.ms/GlobalSecureAccess-windows yourself.";

#[async_trait]
impl Step for GsaClient {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "gsa-client", stage: "Global Secure Access", title: "Install the Global Secure Access client on the VM",
            why: "The client on the device sends its traffic through the forwarding profiles. Intune installs it with a platform script assigned to the lab group, the same way you would roll it out to real devices. If the script fails on the VM, the app installs the client there itself with Azure Run Command.",
            mode: StepMode::Auto, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/entra/global-secure-access/how-to-install-windows-client",
            portal_url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_DeviceSettings/DevicesMenu/~/powershell"),
            depends_on: &["gsa-profiles", "intune-enrollment"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !ctx.lab.options.include_vm {
            return Ok(Inspection::Done { evidence: "VM skipped by choice.".into() });
        }
        let name = script_name(&ctx.lab.lab_id);
        if !ctx.lab.options.single_session {
            // Not fatal: the run carries on to the AI agent and Foundry steps.
            // The desktop changed to multi-session: say what an earlier run left assigned.
            return Ok(Inspection::Done {
                evidence: match earlier_script(ctx, &name).await? {
                    Earlier::Assigned => format!(
                        "Not chosen: the lab desktop is Windows 11 Enterprise multi-session, which the Global Secure Access client does not support. The Intune script '{name}' from an earlier run is still assigned to {}, and its install fails on a multi-session desktop. Delete the script in the Intune admin center (Devices > Scripts and remediations > Platform scripts); Dehydrate removes it too.",
                        ctx.lab.group_name()
                    ),
                    Earlier::Unread => format!(
                        "Not chosen: the lab desktop is Windows 11 Enterprise multi-session, which the Global Secure Access client does not support. An earlier run assigned the Intune script '{name}' to {}, and Intune could not be read just now to see whether it is still there. While it is, its install fails on a multi-session desktop. Delete the script in the Intune admin center (Devices > Scripts and remediations > Platform scripts); Dehydrate removes it too.",
                        ctx.lab.group_name()
                    ),
                    Earlier::Nothing => MULTI_SESSION_REASON.into(),
                },
            });
        }
        let scripts = match ctx.api.list(&format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts?$select=id,displayName&$expand=assignments")).await {
            Ok(list) => list,
            Err(ApiError::Permission(_)) => {
                return Ok(Inspection::Blocked {
                    reason: "The lab app needs the Intune scripts permission (DeviceManagementScripts.ReadWrite.All). On Connect, choose Set up this tenant again and sign in as a Global Administrator, then choose Continue hydrating.".into(),
                })
            }
            Err(e) => return Err(e.to_string()),
        };
        let Some(script) = scripts.iter().find(|x| s(x, "displayName") == name) else {
            return Ok(Inspection::Needed { changes: vec![format!("Intune platform script '{name}' that installs the client, assigned to {}", ctx.lab.group_name())] });
        };
        let group_id = ctx.output("groupId")?.unwrap_or_default();
        let assigned = script
            .get("assignments")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x.pointer("/target/groupId").and_then(Value::as_str) == Some(group_id.as_str())));
        if !assigned {
            return Ok(Inspection::Needed { changes: vec![format!("Assign '{name}' to {}", ctx.lab.group_name())] });
        }
        let states = ctx
            .api
            .list(&format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts/{}/deviceRunStates?$expand=managedDevice($select=deviceName)", s(script, "id")))
            .await?;
        let vm = ctx.vm_name()?;
        let state = states
            .iter()
            .find(|r| r.pointer("/managedDevice/deviceName").and_then(Value::as_str).is_some_and(|d| d.eq_ignore_ascii_case(&vm)))
            .map(|r| s(r, "runState"));
        Ok(match state.as_deref() {
            Some("success") => Inspection::Done { evidence: format!("Intune installed the client on {vm} (script run succeeded).") },
            Some("fail") | Some("scriptError") if ctx.output(BY_RUN_COMMAND)? == Some(vm_build(ctx, &vm)?) => Inspection::Done {
                evidence: format!("Intune's install script failed on {vm}, so the app installed the client there itself with Azure Run Command."),
            },
            // Intune does not run a failed script again: the app installs
            // the client on the VM itself.
            Some("fail") | Some("scriptError") => Inspection::Needed {
                changes: vec![format!("Install the client on {vm} with Azure Run Command: Intune's install script failed there (Intune > Devices > Scripts > {name} > Device status)")],
            },
            // Assigned is what the lab sets up; Intune delivers it at the VM's
            // next check-in (up to an hour), so the run does not wait for it.
            other => Inspection::Done {
                evidence: format!(
                    "'{name}' is assigned to {}; Intune installs the client on {vm} at its next check-in (up to an hour). Install status: {}.",
                    ctx.lab.group_name(),
                    other.unwrap_or("not reported yet")
                ),
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let description = super::naming::named(&ctx.lab.lab_id, format!("Installs the Global Secure Access client on {} devices. Managed by Microsoft ME7 Lab Hydrator.", ctx.lab.group_name()));
        let id = ensure_platform_script(ctx, &script_name(&ctx.lab.lab_id), &description, "install-gsa-client.ps1", CLIENT_SCRIPT).await?;
        let vm = ctx.vm_name()?;
        if !matches!(VmAgents::intune_state(ctx, &id, &vm).await?.as_deref(), Some("fail") | Some("scriptError")) {
            return Ok(format!("Intune will install the Global Secure Access client on {} devices.", ctx.lab.group_name()));
        }
        ctx.note(format!("Intune's install script failed on {vm}: installing the Global Secure Access client there with Azure Run Command…"));
        VmAgents::ensure_running(ctx, &vm, format!("Starting {vm} to install the Global Secure Access client…")).await?;
        let said = VmAgents::run_on_vm(ctx, &vm, "installing the Global Secure Access client", CLIENT_SCRIPT, std::time::Duration::from_secs(15 * 60), CLIENT_AGAIN).await?;
        ctx.set_output(BY_RUN_COMMAND, &vm_build(ctx, &vm)?)?;
        Ok(format!("Installed the Global Secure Access client on {vm} with Azure Run Command, because Intune's script failed there. {}", said.trim()))
    }
}

/// Makes (or adopts) the lab's Intune platform script `name` and assigns it
/// to the lab group. Runs as SYSTEM, 64-bit, at the device's next check-in.
/// Returns the script's id.
pub(super) async fn ensure_platform_script(ctx: &StepCtx<'_>, name: &str, description: &str, file_name: &str, content: &str) -> Result<String, String> {
    let group_id = ctx.require_output("groupId")?;
    let scripts = match ctx.api.list(&format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts?$select=id,displayName")).await {
        Ok(list) => list,
        Err(ApiError::Permission(m)) => return Err(format!(
            "{m} If it lacks the permission: on Connect choose Set up this tenant again, sign in as a Global Administrator, then choose Continue hydrating. If it includes it, Intune has not caught up yet: choose Continue hydrating in a few minutes."
        )),
        Err(e) => return Err(e.to_string()),
    };
    let id = match scripts.iter().find(|x| s(x, "displayName") == name) {
        Some(existing) => {
            ctx.adopt(&format!("Intune script {name}"), &format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts/{}", s(existing, "id")), None)?;
            s(existing, "id")
        }
        None => {
            let label = format!("Intune script {name}");
            let delete_tpl = format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts/{{id}}");
            let entry = ctx.pending(&label, &format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts?$select=id,displayName"), Some(("displayName", name)), &delete_tpl, None)?;
            let created = ctx
                .api
                .call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts"), Some(json!({
                    "@odata.type": "#microsoft.graph.deviceManagementScript",
                    "displayName": name,
                    "description": description,
                    "scriptContent": base64::engine::general_purpose::STANDARD.encode(content),
                    "runAsAccount": "system",
                    "enforceSignatureCheck": false,
                    "fileName": file_name,
                    "runAs32Bit": false
                })))
                .await;
            let created = match created {
                Ok(created) => created,
                Err(e) => {
                    ctx.abandon(entry, &e)?;
                    return Err(e.to_string());
                }
            };
            let id = s(&created, "id");
            ctx.created(entry, &label, &id, &delete_tpl, None)?;
            id
        }
    };
    ctx.api
        .call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts/{id}/assign"), Some(json!({
            "deviceManagementScriptAssignments": [{
                "@odata.type": "#microsoft.graph.deviceManagementScriptAssignment",
                "target": { "@odata.type": "#microsoft.graph.groupAssignmentTarget", "groupId": group_id }
            }]
        })))
        .await?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_disabled_lab_profiles_are_switched_on() {
        let profiles = vec![
            json!({"id": "1", "name": "Microsoft 365", "state": "enabled", "trafficForwardingType": "m365"}),
            json!({"id": "2", "name": "Internet", "state": "disabled", "trafficForwardingType": "internet"}),
            json!({"id": "3", "name": "Private", "state": "disabled", "trafficForwardingType": "private"}),
        ];
        let off = disabled_lab_profiles(&profiles);
        assert_eq!(off.len(), 1);
        assert_eq!(s(off[0], "id"), "2");
        assert!(absent_lab_profiles(&profiles).is_empty());
        // Just after activation the list can still be short: never 'enabled'.
        assert_eq!(absent_lab_profiles(&profiles[..1]), ["internet"]);
        assert_eq!(absent_lab_profiles(&[]), ["m365", "internet"]);
        assert!(not_listed_yet("internet").contains("Internet access profile yet"));
    }

    #[test]
    fn the_client_script_is_idempotent_and_quiet() {
        assert!(CLIENT_SCRIPT.contains("GlobalSecureAccessEngineService"));
        assert!(CLIENT_SCRIPT.contains("/quiet"));
        assert_eq!(script_name("abc123"), "E7 Lab abc123 Global Secure Access client");
    }
}
