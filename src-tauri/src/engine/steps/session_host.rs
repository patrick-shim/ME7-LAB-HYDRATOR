//! The lab VM: an Entra-joined Windows 11 session host in the lab's Azure
//! Virtual Desktop host pool, its size and daily shutdown, and what a failed
//! deployment means.

use super::personas::random_password;
use super::{enc, s};
use crate::api::{ApiError, Method, ARM, GRAPH};
use crate::engine::naming::named;
use crate::engine::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use async_trait::async_trait;
use base64::Engine as _;
use serde_json::{json, Value};
use std::time::Duration;

/// Plain words for a resource in the VM deployment.
fn describe_resource(name: &str) -> String {
    let leaf = name.rsplit('/').next().unwrap_or(name);
    match leaf {
        "AADLoginForWindows" => "joining the VM to Entra".into(),
        "InstallAvdAgent" => "installing the Azure Virtual Desktop agent".into(),
        n if n.ends_with("-nic") => "creating the network card".into(),
        n if n.starts_with("vnet") => "creating the virtual network".into(),
        n if n.starts_with("hp-") => "creating the host pool".into(),
        n if n.starts_with("ws-") => "creating the AVD workspace".into(),
        n if n.starts_with("shutdown-") => "setting the daily shutdown".into(),
        n if ["me7-", "e7-", "e7lab-"].iter().any(|start| n.starts_with(start)) => format!("creating the VM {n}"),
        n => format!("creating {n}"),
    }
}

pub const AVD_TEMPLATE: &str = include_str!("../../../templates/avd-session-host.json");

const AVD_AGENT_SCRIPT: &str = include_str!("../../../templates/install-avd-agent.ps1");

/// The Azure Virtual Desktop host pool of a lab.
pub fn host_pool_name(lab_id: &str) -> String {
    named(lab_id, format!("hp-me7lab-{lab_id}"))
}

pub struct SessionHost;

/// How far the lab VM is built (see SessionHost::built).
enum Built {
    /// Never deployed: the size and the free cores are checked before a build.
    Absent,
    No,
    /// Built as a personal desktop while Lab options ask for a shared one, or the reverse.
    WrongKind,
    Ready(String),
}

/// "1900" as "19:00".
fn clock(time: &str) -> String {
    if time.len() == 4 && time.chars().all(|c| c.is_ascii_digit()) { format!("{}:{}", &time[..2], &time[2..]) } else { time.to_owned() }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VmSize {
    pub name: String,
    pub disk_controller: &'static str,
}

/// 4 vCPU / 16 GiB sizes, SCSI-capable first, then NVMe-only generations.
const VM_SIZE_FALLBACKS: &[&str] = &[
    "Standard_D4s_v5", "Standard_D4ds_v5", "Standard_D4as_v5", "Standard_D4s_v4", "Standard_D4ds_v4", "Standard_D4s_v3",
    "Standard_D4as_v6", "Standard_D4ads_v6", "Standard_D4s_v6", "Standard_D4ds_v6", "Standard_D4as_v7", "Standard_D4s_v7",
];

pub fn pick_vm_size(preferred: &str, skus: &[Value]) -> Option<VmSize> {
    pick_vm_size_within(preferred, skus, &[])
}

/// The first size open to the subscription whose cores also fit the free
/// quota, for the region and for the size's family. Empty usages: quota unknown.
pub fn pick_vm_size_within(preferred: &str, skus: &[Value], usages: &[Value]) -> Option<VmSize> {
    pick_vm_size_skipping(preferred, skus, usages, &[])
}

/// As `pick_vm_size_within`, leaving out the sizes in `skip`: those Azure
/// just had no room for.
pub fn pick_vm_size_skipping(preferred: &str, skus: &[Value], usages: &[Value], skip: &[String]) -> Option<VmSize> {
    std::iter::once(preferred)
        .chain(VM_SIZE_FALLBACKS.iter().copied())
        .filter(|name| !skip.iter().any(|tried| tried.eq_ignore_ascii_case(name)))
        .find_map(|name| usable_size(name, skus, usages))
}

/// Azure's codes for "no room for this size here right now".
fn no_room(code: &str) -> bool {
    matches!(code, "AllocationFailed" | "ZonalAllocationFailed" | "OverconstrainedAllocationRequest" | "OverconstrainedZonalAllocationRequest" | "SkuNotAvailable")
}

/// How often the build looks at its deployment.
#[cfg(not(test))]
const DEPLOY_POLL: Duration = Duration::from_secs(30);
#[cfg(test)]
const DEPLOY_POLL: Duration = Duration::from_millis(1);

/// The size, when the region offers it, it is open to the subscription and
/// its cores fit the free quota (empty usages: quota unknown).
pub fn usable_size(name: &str, skus: &[Value], usages: &[Value]) -> Option<VmSize> {
    let free = |name: &str| {
        usages.iter().find(|u| u.pointer("/name/value").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(name))).map(|u| {
            let number = |k: &str| u.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            number("limit") - number("currentValue")
        })
    };
    let sku = skus.iter().find(|k| s(k, "resourceType") == "virtualMachines" && s(k, "name").eq_ignore_ascii_case(name))?;
    let blocked = sku.get("restrictions").and_then(Value::as_array).is_some_and(|r| r.iter().any(|x| s(x, "type") == "Location"));
    if blocked {
        return None;
    }
    let capability = |key: &str| {
        sku.get("capabilities")
            .and_then(Value::as_array)
            .and_then(|caps| caps.iter().find(|c| s(c, "name") == key))
            .map(|c| s(c, "value"))
            .unwrap_or_default()
    };
    let cores = capability("vCPUs").parse::<f64>().unwrap_or(4.0);
    let family = s(sku, "family");
    if ["cores", family.as_str()].into_iter().filter(|n| !n.is_empty()).any(|n| free(n).is_some_and(|left| left < cores)) {
        return None;
    }
    let controllers = capability("DiskControllerTypes");
    let nvme_only = controllers.contains("NVMe") && !controllers.contains("SCSI");
    Some(VmSize { name: s(sku, "name"), disk_controller: if nvme_only { "NVMe" } else { "SCSI" } })
}

impl SessionHost {
    fn deployment_url(ctx: &StepCtx<'_>) -> String {
        format!("{}/providers/Microsoft.Resources/deployments/{}?api-version=2021-04-01", ctx.lab.rg_url(), named(&ctx.lab.lab_id, "me7lab-session-host"))
    }

    fn host_pool_url(ctx: &StepCtx<'_>) -> String {
        format!("{}/providers/Microsoft.DesktopVirtualization/hostPools/{}", ctx.lab.rg_url(), host_pool_name(&ctx.lab.lab_id))
    }

    /// What Azure is working on in the deployment right now, in plain words.
    async fn deployment_activity(ctx: &StepCtx<'_>) -> String {
        let url = Self::deployment_url(ctx).replace("?api-version", "/operations?api-version");
        let Ok(ops) = ctx.api.list(&url).await else { return "Azure is deploying the VM".into() };
        let running: Vec<String> = ops
            .iter()
            .filter(|op| matches!(op.pointer("/properties/provisioningState").and_then(Value::as_str), Some("Running") | Some("Accepted") | Some("Creating")))
            .filter_map(|op| op.pointer("/properties/targetResource/resourceName").and_then(Value::as_str))
            .map(describe_resource)
            .collect();
        if running.is_empty() { "Azure is deploying the VM".into() } else { format!("Azure is {}", running.join(", ")) }
    }

    fn vm_url(ctx: &StepCtx<'_>, name: &str) -> String {
        format!("{}/providers/Microsoft.Compute/virtualMachines/{name}?api-version=2024-03-01", ctx.lab.rg_url())
    }

    /// Entra keeps a device record after its VM is deleted, and a new VM with
    /// the same host name then cannot join. Picks a name Entra does not hold,
    /// removing a VM whose join failed for that reason.
    pub async fn choose_vm_name(ctx: &StepCtx<'_>) -> Result<String, String> {
        let current = ctx.vm_name()?;
        let vm_exists = ctx.api.get_opt(&Self::vm_url(ctx, &current)).await?.is_some();
        if vm_exists {
            let last_error = ctx
                .api
                .get_opt(&Self::deployment_url(ctx))
                .await?
                .map(|d| d.pointer("/properties/error").map(Value::to_string).unwrap_or_default())
                .unwrap_or_default();
            if !last_error.contains("hostname is already used") {
                return Ok(current);
            }
            Self::delete_vm(ctx, &current).await?;
        }
        let base = crate::engine::vm_name_base(&ctx.lab.lab_id);
        let mut candidates = vec![current.clone(), base.clone()];
        candidates.extend((2..=9).map(|n| format!("{base}-{n}")));
        candidates.dedup();
        for name in candidates {
            let url = format!("{GRAPH}/v1.0/devices?$filter=displayName%20eq%20'{}'&$select=id", enc(&name));
            if !ctx.api.list(&url).await?.is_empty() {
                ctx.note(format!("Entra still holds a device named {name} from an earlier build; trying another name."));
                continue;
            }
            if name != current || ctx.output("vmName")?.is_none() {
                ctx.set_output("vmName", &name)?;
            }
            // A new VM: Defender records from before now belong to a VM it
            // replaces, and the lab's hunting queries leave them out.
            ctx.set_output(crate::engine::hunting::VM_BUILT_AT, &chrono::Utc::now().to_rfc3339())?;
            if name != ctx.lab.vm_name() {
                ctx.note(format!("The new VM will be named {name}."));
            }
            return Ok(name);
        }
        Err(format!("Entra already holds devices named {base} to {base}-9 from earlier builds. Delete the old ones in Entra > Devices, then choose Continue hydrating."))
    }

    async fn delete_vm(ctx: &StepCtx<'_>, name: &str) -> Result<(), String> {
        ctx.note(format!("Removing {name} before building a new VM."));
        ctx.api.delete(&Self::vm_url(ctx, name).replace("?api-version", "?forceDeletion=true&api-version")).await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15 * 60);
        while ctx.api.get_opt(&Self::vm_url(ctx, name)).await?.is_some() {
            if tokio::time::Instant::now() > deadline {
                return Err(format!("{name} is still being deleted after 15 minutes. Choose Continue hydrating later."));
            }
            ctx.note(format!("Azure is still deleting {name}. Next check in 15 s."));
            crate::engine::stop::pause(&ctx.lab.lab_id, Duration::from_secs(15)).await?;
        }
        let rg = ctx.lab.rg_url();
        for url in [
            format!("{rg}/providers/Microsoft.Network/networkInterfaces/{name}-nic?api-version=2023-09-01"),
            format!("{rg}/providers/Microsoft.Compute/disks/{name}-osdisk?api-version=2023-04-02"),
            format!("{rg}/providers/Microsoft.DevTestLab/schedules/shutdown-computevm-{name}?api-version=2018-09-15"),
        ] {
            ctx.api.delete(&url).await?;
        }
        Ok(())
    }

    /// Labs built before 0.3.9 have a personal pool: one owner per VM, so
    /// the operator could not sign in next to the lab users.
    /// True when the existing desktop is not the kind Lab options ask for: a
    /// personal pool from before 0.3.9, or the other session type.
    async fn is_personal_pool(ctx: &StepCtx<'_>) -> Result<bool, String> {
        let url = format!("{}?api-version=2024-04-03", Self::host_pool_url(ctx));
        let Some(pool) = ctx.api.get_opt(&url).await? else { return Ok(false) };
        let personal = pool.pointer("/properties/hostPoolType").and_then(Value::as_str) == Some("Personal");
        let sessions = pool.pointer("/properties/maxSessionLimit").and_then(Value::as_u64);
        let other_kind = sessions.is_some_and(|n| (n == 1) != ctx.lab.options.single_session);
        Ok(personal || other_kind)
    }

    /// Remove the personal desktop (VM, its registration, app group,
    /// workspace and pool) so the shared one can be deployed in its place.
    async fn remove_personal_desktop(ctx: &StepCtx<'_>) -> Result<(), String> {
        ctx.note("Replacing the personal desktop with a shared one, so your admin account and the lab users can all sign in.");
        let vm = ctx.vm_name()?;
        if ctx.api.get_opt(&Self::vm_url(ctx, &vm)).await?.is_some() {
            Self::delete_vm(ctx, &vm).await?;
        }
        let pool = Self::host_pool_url(ctx);
        let avd = format!("{}/providers/Microsoft.DesktopVirtualization", ctx.lab.rg_url());
        for host in ctx.api.list(&format!("{pool}/sessionHosts?api-version=2024-04-03")).await.unwrap_or_default() {
            if let Some(id) = host.get("id").and_then(Value::as_str) {
                ctx.api.delete(&format!("https://management.azure.com{id}?force=true&api-version=2024-04-03")).await?;
            }
        }
        for url in [
            format!("{avd}/workspaces/{}?api-version=2024-04-03", named(&ctx.lab.lab_id, format!("ws-me7lab-{}", ctx.lab.lab_id))),
            format!("{avd}/applicationGroups/{}?api-version=2024-04-03", named(&ctx.lab.lab_id, format!("dag-me7lab-{}", ctx.lab.lab_id))),
            format!("{pool}?force=true&api-version=2024-04-03"),
        ] {
            ctx.api.delete(&url).await?;
        }
        ctx.note("The personal desktop is removed.");
        Ok(())
    }

    /// Whether the lab VM is built: deployed, of the desktop kind Lab options
    /// ask for, and either available in the host pool or switched off by its
    /// daily shutdown (a VM that is off is built, not broken). Also records the
    /// VM's real name from the deployment: a rebuild may have picked another
    /// one, and a lab continued on another computer has no record of it.
    async fn built(ctx: &StepCtx<'_>) -> Result<Built, String> {
        let deployment = ctx.api.get_opt(&Self::deployment_url(ctx)).await?;
        if deployment.is_none() {
            return Ok(Built::Absent);
        }
        let state = deployment.as_ref().and_then(|d| d.pointer("/properties/provisioningState")).and_then(Value::as_str).unwrap_or("").to_owned();
        // A deployment that failed names the VM too: without it, a lab
        // continued on another computer would build one under the default
        // name. Only one that succeeded corrects a name on record, as a
        // rebuild may have picked the next one since.
        let recorded = ctx.output("vmName")?;
        if let Some(name) = deployment.as_ref().and_then(|d| d.pointer("/properties/parameters/vmName/value")).and_then(Value::as_str).filter(|n| !n.is_empty()) {
            if recorded.is_none() || (state == "Succeeded" && recorded.as_deref() != Some(name)) {
                ctx.set_output("vmName", name)?;
            }
        }
        if state != "Succeeded" {
            return Ok(Built::No);
        }
        if Self::is_personal_pool(ctx).await? {
            return Ok(Built::WrongKind);
        }
        let vm = ctx.vm_name()?;
        let (available, registered) = Self::session_hosts(ctx, &vm).await?;
        if available {
            return Ok(Built::Ready(format!("{vm} is available in the host pool.")));
        }
        Ok(match Self::power_state(ctx, &vm).await?.as_deref() {
            Some("deallocated" | "deallocating" | "stopped" | "stopping") => Built::Ready(format!(
                "{vm} is built and switched off (it switches off every day at {} {}). Start it from VM and users > Start the VM when you want to use it.",
                clock(&ctx.lab.options.shutdown_time),
                ctx.lab.options.time_zone
            )),
            Some("starting") => Built::Ready(format!("{vm} is built and starting.")),
            // Running and registered, but not "Available" yet: the minutes after a
            // start, an agent update or a pending restart. Built, never deployed again.
            Some(_) if registered.is_some() => Built::Ready(format!(
                "{vm} is built; Azure Virtual Desktop reports it as {} for now. This clears by itself a few minutes after a start or an update; if it stays, stop and start the VM on VM and users.",
                registered.unwrap_or_default()
            )),
            _ => Built::No,
        })
    }

    fn schedule_url(ctx: &StepCtx<'_>, vm: &str) -> String {
        format!("{}/providers/Microsoft.DevTestLab/schedules/shutdown-computevm-{vm}?api-version=2018-09-15", ctx.lab.rg_url())
    }

    /// The change to the daily shutdown when Lab options now ask for another
    /// time or time zone than the VM has.
    async fn schedule_change(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
        let Some(schedule) = ctx.api.get_opt(&Self::schedule_url(ctx, &ctx.vm_name()?)).await? else { return Ok(None) };
        let time = schedule.pointer("/properties/dailyRecurrence/time").and_then(Value::as_str).unwrap_or_default();
        let zone = schedule.pointer("/properties/timeZoneId").and_then(Value::as_str).unwrap_or_default();
        let (want_time, want_zone) = (&ctx.lab.options.shutdown_time, &ctx.lab.options.time_zone);
        Ok((time != want_time || !zone.eq_ignore_ascii_case(want_zone)).then(|| {
            format!("Change the daily shutdown from {} ({zone}) to {} ({want_zone})", clock(time), clock(want_time))
        }))
    }

    /// The VM's power state ("running", "deallocated", "stopped", "starting"…),
    /// or None when there is no such VM.
    pub(crate) async fn power_state(ctx: &StepCtx<'_>, vm: &str) -> Result<Option<String>, String> {
        let view = Self::vm_url(ctx, vm).replace("?api-version", "/instanceView?api-version");
        let Some(iv) = ctx.api.get_opt(&view).await? else { return Ok(None) };
        Ok(Some(
            iv.get("statuses")
                .and_then(Value::as_array)
                .and_then(|a| a.iter().find_map(|x| x.get("code").and_then(Value::as_str).and_then(|c| c.strip_prefix("PowerState/")).map(str::to_owned)))
                .unwrap_or_default(),
        ))
    }

    /// Starts the lab VM when it is switched off (by its daily shutdown or by
    /// hand), so a step that needs it running can go on. True if it was off.
    pub(crate) async fn start_if_off(ctx: &StepCtx<'_>, vm: &str, why: &str) -> Result<bool, String> {
        let off = Self::power_state(ctx, vm).await?.is_some_and(|p| matches!(p.as_str(), "deallocated" | "deallocating" | "stopped" | "stopping"));
        if off {
            ctx.note(format!("{vm} is switched off. Starting it {why}; it switches off again at the lab's daily shutdown time ({} {}).", ctx.lab.options.shutdown_time, ctx.lab.options.time_zone));
            ctx.api.call(Method::Post, &Self::vm_url(ctx, vm).replace("?api-version", "/start?api-version"), None).await?;
        }
        Ok(off)
    }

    /// From one read of the host pool: whether any session host is available,
    /// and the status of the lab VM's own host if it is registered.
    async fn session_hosts(ctx: &StepCtx<'_>, vm: &str) -> Result<(bool, Option<String>), String> {
        let url = format!("{}/sessionHosts?api-version=2024-04-03", Self::host_pool_url(ctx));
        let hosts = match ctx.api.list(&url).await {
            Ok(h) => h,
            Err(ApiError::NotFound(_)) => return Ok((false, None)),
            Err(e) => return Err(e.to_string()),
        };
        let status = |h: &Value| h.pointer("/properties/status").and_then(Value::as_str).unwrap_or("Unknown").to_owned();
        let available = hosts.iter().any(|h| status(h) == "Available");
        // Host names read "<pool>/<computer name>[.<domain>]".
        let own = hosts.iter().find(|h| {
            h.get("name").and_then(Value::as_str).and_then(|n| n.rsplit('/').next()).and_then(|n| n.split('.').next()).is_some_and(|n| n.eq_ignore_ascii_case(vm))
        });
        Ok((available, own.map(status)))
    }

    /// The chosen size if this subscription may use it in the region, else the
    /// first 4 vCPU / 16 GiB equivalent it may (SCSI sizes first). Lab
    /// subscriptions often have older sizes blocked with SkuNotAvailable.
    fn to_build(ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        Ok(Inspection::Needed {
            changes: vec![
                format!("Deploy an AVD desktop (host pool, workspace) and a {} VM {} ({})", ctx.lab.options.desktop_kind(), ctx.vm_name()?, ctx.lab.options.vm_size),
                "Entra join with Intune auto-enrollment, no public IP".into(),
                format!("Auto-shutdown at {} ({})", clock(&ctx.lab.options.shutdown_time), ctx.lab.options.time_zone),
            ],
        })
    }

    /// Before the first build: why Azure would refuse the VM (no 4-core size
    /// open in the region, or too few free cores), or None. A read that fails
    /// says nothing: the build itself then tells.
    async fn capacity_problem(ctx: &StepCtx<'_>) -> Option<String> {
        let region = &ctx.lab.options.region;
        let skus = ctx.api.list(&format!("{ARM}/subscriptions/{}/providers/Microsoft.Compute/skus?api-version=2021-07-01&$filter=location%20eq%20'{region}'", ctx.lab.subscription_id)).await.ok()?;
        if pick_vm_size(&ctx.lab.options.vm_size, &skus).is_none() {
            return Some(Self::no_size(ctx));
        }
        let usages = Self::usages(ctx).await?;
        pick_vm_size_within(&ctx.lab.options.vm_size, &skus, &usages).is_none().then(|| format!(
            "The subscription has too few free cores in {region} for {} or any similar 4-core size the app tries, so Azure would refuse the VM. Choose a smaller size in Lab options > VM size (on the command line: options --vm-size Standard_D2s_v5), another region in Lab options, or ask Azure for more cores: Azure portal > Quotas > Compute.",
            ctx.lab.options.vm_size
        ))
    }

    /// The subscription's core quota in the lab region; None when it cannot be read.
    async fn usages(ctx: &StepCtx<'_>) -> Option<Vec<Value>> {
        let region = &ctx.lab.options.region;
        ctx.api.list(&format!("{ARM}/subscriptions/{}/providers/Microsoft.Compute/locations/{region}/usages?api-version=2023-07-01", ctx.lab.subscription_id)).await.ok()
    }

    fn no_size(ctx: &StepCtx<'_>) -> String {
        format!(
            "The VM size {} (or a similar 4-core size) is not open to this subscription in {}. Choose another region in Lab options (eastus2 or westeurope often work), or ask Azure to open it: https://aka.ms/azureskunotavailable",
            ctx.lab.options.vm_size, ctx.lab.options.region
        )
    }

    /// The size of the lab VM that is already there (a build that failed
    /// part-way, or a VM not registered yet). A new deployment keeps it:
    /// Azure refuses to change a VM's size or disk controller in place, and
    /// its cores already count against the quota a new pick would read.
    pub(crate) async fn existing_size(ctx: &StepCtx<'_>) -> Result<Option<VmSize>, String> {
        let Some(vm) = ctx.api.get_opt(&Self::vm_url(ctx, &ctx.vm_name()?)).await? else {
            return Ok(None);
        };
        let Some(name) = vm.pointer("/properties/hardwareProfile/vmSize").and_then(Value::as_str) else {
            return Ok(None);
        };
        let nvme = vm.pointer("/properties/storageProfile/diskControllerType").and_then(Value::as_str).is_some_and(|c| c.eq_ignore_ascii_case("NVMe"));
        Ok(Some(VmSize { name: name.to_owned(), disk_controller: if nvme { "NVMe" } else { "SCSI" } }))
    }

    pub async fn resolve_size(ctx: &StepCtx<'_>) -> Result<VmSize, String> {
        Self::size_skipping(ctx, &[]).await?.0.ok_or_else(|| Self::no_size(ctx))
    }

    /// The size to build, leaving out those Azure had no room for in this
    /// build. With sizes left out, only one that fits the free cores counts:
    /// a size over the quota would trade "no room" for a quota error on a
    /// size nobody chose. None: nothing (else) to try, with whether other
    /// sizes are left that only the free cores keep out.
    async fn size_skipping(ctx: &StepCtx<'_>, skip: &[String]) -> Result<(Option<VmSize>, bool), String> {
        let url = format!(
            "{ARM}/subscriptions/{}/providers/Microsoft.Compute/skus?api-version=2021-07-01&$filter=location%20eq%20'{}'",
            ctx.lab.subscription_id, ctx.lab.options.region
        );
        let skus = ctx.api.list(&url).await?;
        let usages = Self::usages(ctx).await.unwrap_or_default();
        let preferred = &ctx.lab.options.vm_size;
        let within_quota = pick_vm_size_skipping(preferred, &skus, &usages, skip);
        Ok(match within_quota {
            Some(size) => (Some(size), false),
            // Nothing fits the free cores: the open size, and Azure says why.
            None if skip.is_empty() => (pick_vm_size_within(preferred, &skus, &[]), false),
            // Sizes are left, but none the free cores allow.
            None => (None, pick_vm_size_skipping(preferred, &skus, &[], skip).is_some()),
        })
    }

    pub fn parameters(ctx: &StepCtx<'_>, vm_name: &str, size: &VmSize) -> Value {
        let expiry = (chrono::Utc::now() + chrono::Duration::hours(24)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        json!({
            "location": { "value": ctx.lab.options.region },
            "labId": { "value": ctx.lab.lab_id },
            "vmName": { "value": vm_name },
            "vmSize": { "value": size.name },
            "diskControllerType": { "value": size.disk_controller },
            "adminPassword": { "value": random_password() },
            "registrationExpiry": { "value": expiry },
            "shutdownTime": { "value": ctx.lab.options.shutdown_time },
            "timeZone": { "value": ctx.lab.options.time_zone },
            "agentScript": { "value": base64::engine::general_purpose::STANDARD.encode(named(&ctx.lab.lab_id, AVD_AGENT_SCRIPT)) },
            "imageSku": { "value": ctx.lab.options.image_sku() },
            "maxSessionLimit": { "value": ctx.lab.options.max_sessions() }
        })
    }
}

/// The sizes Azure had no room for in this build, and what it said about
/// the last of them.
#[derive(Default)]
struct Tried {
    sizes: Vec<String>,
    said: String,
}

impl Tried {
    fn no_room(&mut self, size: String, said: String) {
        self.sizes.push(size);
        self.said = said;
    }
}

/// The build of the VM, one part each.
impl SessionHost {
    async fn change_shutdown(ctx: &StepCtx<'_>) -> Result<String, String> {
        let vm = ctx.vm_name()?;
        let url = Self::schedule_url(ctx, &vm);
        let mut schedule = ctx.api.get(&url).await?;
        schedule["properties"]["dailyRecurrence"]["time"] = json!(ctx.lab.options.shutdown_time);
        schedule["properties"]["timeZoneId"] = json!(ctx.lab.options.time_zone);
        ctx.api.call(Method::Put, &url, Some(json!({ "location": schedule["location"], "tags": schedule["tags"], "properties": schedule["properties"] }))).await?;
        Ok(format!("{vm} now switches off every day at {} ({}).", clock(&ctx.lab.options.shutdown_time), ctx.lab.options.time_zone))
    }

    /// Whether Azure still works on the VM's deployment.
    async fn being_deployed(ctx: &StepCtx<'_>) -> Result<bool, String> {
        let deployment = ctx.api.get_opt(&Self::deployment_url(ctx)).await?;
        let state = deployment.as_ref().and_then(|d| d.pointer("/properties/provisioningState")).and_then(Value::as_str);
        Ok(matches!(state, Some("Running" | "Accepted" | "Creating")))
    }

    /// The size to build the VM as now: the one it has, else the first one
    /// this build has not tried that Azure offers and has cores free for.
    async fn next_size(ctx: &StepCtx<'_>, tried: &Tried) -> Result<VmSize, String> {
        // A VM Azure never got running (no room for its size) is
        // removed and built as another size. One that ran keeps its
        // name, its size and its Entra device: the deployment below
        // only finishes what failed on it.
        let vm_name = ctx.vm_name()?;
        let failed = ctx.api.get_opt(&Self::vm_url(ctx, &vm_name)).await?.is_some_and(|vm| vm.pointer("/properties/provisioningState").and_then(Value::as_str) == Some("Failed"));
        if failed {
            let view = Self::vm_url(ctx, &vm_name).replace("?api-version", "/instanceView?api-version");
            if ctx.api.get_opt(&view).await?.is_none_or(|iv| never_ran(&iv)) {
                Self::delete_vm(ctx, &vm_name).await?;
            }
        }
        let size = match Self::existing_size(ctx).await? {
            Some(size) => {
                // A VM that ran keeps its size, so there is no other size to go on with.
                if tried.sizes.iter().any(|tried| tried.eq_ignore_ascii_case(&size.name)) {
                    let kept = format!(
                        "Azure has no capacity for {} in {} right now. The lab VM already exists as that size and keeps it: try again later with Continue hydrating, or choose Save cost (it removes the VM), then Continue hydrating to build it as another size.",
                        size.name, ctx.lab.options.region
                    );
                    return Err(format!("{} {kept}", tried.said).trim_start().to_owned());
                }
                if !size.name.eq_ignore_ascii_case(&ctx.lab.options.vm_size) {
                    ctx.note(format!("The lab VM already exists as {}, so the build keeps that size (Lab options says {}). To change it, choose Save cost (it removes the VM), then Continue hydrating.", size.name, ctx.lab.options.vm_size));
                }
                size
            }
            None => match Self::size_skipping(ctx, &tried.sizes).await? {
                (Some(size), _) => size,
                (None, _) if tried.sizes.is_empty() => return Err(Self::no_size(ctx)),
                // No size is left that Azure could have room for.
                (None, over_quota) => return Err(no_room_everywhere(ctx, &tried.sizes, &tried.said, over_quota)),
            },
        };
        // Never the same size twice in one build.
        if tried.sizes.iter().any(|tried| tried.eq_ignore_ascii_case(&size.name)) {
            return Err(no_room_everywhere(ctx, &tried.sizes, &tried.said, false));
        }
        Ok(size)
    }

    /// Sends the deployment. What Azure said when it has no room for the size.
    async fn send_deployment(ctx: &StepCtx<'_>, size: &VmSize, tried: &Tried) -> Result<Option<String>, String> {
        let template: Value = serde_json::from_str(&named(&ctx.lab.lab_id, AVD_TEMPLATE)).map_err(|e| format!("Bad embedded template: {e}"))?;
        if let Some(last) = tried.sizes.last() {
            ctx.note(format!("Azure has no room for {last} in {} right now: building the VM as {} instead.", ctx.lab.options.region, size.name));
        }
        ctx.set_output("vmSize", &size.name)?;
        let vm_name = Self::choose_vm_name(ctx).await?;
        ctx.note(format!("Starting the Azure deployment for {vm_name} ({}).", size.name));
        let sent = ctx
            .api
            .call(Method::Put, &Self::deployment_url(ctx), Some(json!({
                "properties": { "mode": "Incremental", "template": template, "parameters": Self::parameters(ctx, &vm_name, size) }
            })))
            .await;
        // Azure checks the size and the policies before it builds anything, and names the code.
        if let Err(e) = sent {
            let said = e.to_string();
            let code = ["OverconstrainedZonalAllocationRequest", "OverconstrainedAllocationRequest", "ZonalAllocationFailed", "AllocationFailed", "SkuNotAvailable", "RequestDisallowedByPolicy", "QuotaExceeded"].into_iter().find(|code| said.contains(code));
            let Some(code) = code else { return Err(said) };
            if !no_room(code) {
                // Microsoft's answer as one readable sentence first: the
                // client's own wording would be cut to that sentence
                // where it is shown, and the next step with it.
                return Err(format!("{} {}", crate::engine::readable_message(&said), deployment_next_step(code, &said, ctx, &tried.sizes)));
            }
            return Ok(Some(format!("Azure refused the VM deployment ({code}).")));
        }
        Ok(None)
    }

    /// Waits until the deployment ends. The size Azure had no room for and
    /// what it said, when it ended for that.
    async fn wait_until_deployed(ctx: &StepCtx<'_>, tried: &Tried) -> Result<Option<(String, String)>, String> {
        // Deployments take 15–30 minutes; poll without holding a token-bearing request open.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(50 * 60);
        let started = tokio::time::Instant::now();
        loop {
            crate::engine::stop::pause(&ctx.lab.lab_id, DEPLOY_POLL).await?;
            let doing = Self::deployment_activity(ctx).await;
            ctx.note(format!("{doing} ({} min so far). Next check in 30 s.", started.elapsed().as_secs() / 60));
            let deployment = ctx.api.get(&Self::deployment_url(ctx)).await?;
            match deployment.pointer("/properties/provisioningState").and_then(Value::as_str) {
                Some("Succeeded") => return Ok(None),
                Some("Failed") | Some("Canceled") => {
                    let all = deployment.pointer("/properties/error").map(Value::to_string).unwrap_or_default();
                    if all.contains("hostname is already used") {
                        return Err("The VM could not join Entra: Entra still holds a device with its name from an earlier build. Choose Continue hydrating: the app replaces the VM under a new name.".into());
                    }
                    let Some((code, message)) = deployment.pointer("/properties/error").and_then(deployment_error) else {
                        return Err(format!("VM deployment failed and Azure gave no reason. Open the lab resource group > Deployments > {} in the Azure portal to read it, then choose Continue hydrating.", named(&ctx.lab.lab_id, "me7lab-session-host")));
                    };
                    // Two texts joined: what Azure said, closed as a sentence, and the next step.
                    let failed = format!("VM deployment failed ({code}): {}", crate::engine::closed(&message));
                    if !no_room(&code) {
                        let next = deployment_next_step(&code, &message, ctx, &tried.sizes);
                        return Err([failed, next].join(" ").trim_end().to_owned());
                    }
                    // No room for this size: the build goes on with another.
                    // The size is the failed deployment's own: one this run
                    // only joined may have no size on this computer's record.
                    let size = deployment.pointer("/properties/parameters/vmSize/value").and_then(Value::as_str).map(str::to_owned).or(ctx.output("vmSize")?).filter(|size| !size.is_empty());
                    let Some(size) = size else {
                        // Which size it was is not known, so there is no other to go on with.
                        return Err(no_room_everywhere(ctx, &tried.sizes, &failed, false));
                    };
                    return Ok(Some((size, failed)));
                }
                _ if tokio::time::Instant::now() > deadline => {
                    return Err("VM deployment is still running after 50 minutes. Choose Continue hydrating later to check again.".into())
                }
                _ => {}
            }
        }
    }
}

#[async_trait]
impl Step for SessionHost {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "session-host", stage: "Endpoint", title: "Build the Entra-joined Windows 11 VM",
            why: "A shared Azure Virtual Desktop host gives you and the lab users a Windows 11 machine that is Entra joined and Intune enrolled from first boot, reachable with your lab user's Entra account and no public IP.",
            mode: StepMode::Wait, reversibility: Reversibility::Partial,
            learn_url: "https://learn.microsoft.com/en-us/azure/virtual-desktop/azure-ad-joined-session-hosts",
            portal_url: Some("https://portal.azure.com/#view/Microsoft_Azure_WVD/WvdManagerMenuBlade/~/hostpools"),
            depends_on: &["resource-group", "mdm-scope", "azure-roles"], est_monthly_usd: 60,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !ctx.lab.options.include_vm {
            // Turned off after a build: the VM is still there and still bills.
            let vm = super::lab_vm_name(ctx.api, ctx.lab, ctx.journal).await?;
            let left = ctx.api.get_opt(&Self::vm_url(ctx, &vm)).await?.is_some();
            return Ok(Inspection::Done {
                evidence: if left {
                    format!("Not chosen in Lab options. VM {vm} from an earlier run is still in the lab and costs money for its disk, and for compute while it runs: Save cost or Dehydrate removes it, or turn the option on again to use it.")
                } else {
                    "VM skipped by choice.".into()
                },
            });
        }
        Ok(match Self::built(ctx).await? {
            Built::WrongKind => Inspection::Needed {
                changes: vec![
                    format!("Rebuild the VM as the desktop Lab options ask for (replaces {}, about 15 min)", ctx.vm_name()?),
                    format!("{}, Entra join with Intune auto-enrollment, no public IP", ctx.lab.options.desktop_kind()),
                ],
            },
            Built::Ready(evidence) => match Self::schedule_change(ctx).await? {
                // Lab options changed after the build: only the schedule is updated.
                Some(change) => Inspection::Needed { changes: vec![change] },
                None => Inspection::Done { evidence },
            },
            Built::Absent => match Self::capacity_problem(ctx).await {
                Some(reason) => Inspection::Blocked { reason },
                None => Self::to_build(ctx)?,
            },
            Built::No => Self::to_build(ctx)?,
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // Built already: only the daily shutdown changed in Lab options.
        if let Built::Ready(_) = Self::built(ctx).await? {
            return Self::change_shutdown(ctx).await;
        }
        // Azure often has no room for one size in a busy region: the build
        // then goes on with the next size by itself, as long as there is one
        // it has not tried in this run.
        let mut tried = Tried::default();
        loop {
            // One an earlier run started is waited for, not sent again.
            if !Self::being_deployed(ctx).await? {
                if Self::is_personal_pool(ctx).await? {
                    Self::remove_personal_desktop(ctx).await?;
                }
                let size = Self::next_size(ctx, &tried).await?;
                if let Some(said) = Self::send_deployment(ctx, &size, &tried).await? {
                    tried.no_room(size.name, said);
                    continue;
                }
            }
            match Self::wait_until_deployed(ctx, &tried).await? {
                None => break,
                Some((size, said)) => tried.no_room(size, said),
            }
        }
        // Everything is inside the resource group, which dehydration deletes.
        // The Entra and Intune device records are recorded by the enrollment step.
        Ok(format!("{} deployed.", ctx.vm_name()?))
    }

    async fn verify(&self, ctx: &StepCtx<'_>) -> Result<bool, String> {
        Ok(matches!(Self::built(ctx).await?, Built::Ready(_)) && Self::schedule_change(ctx).await?.is_none())
    }

    fn verify_timeout(&self) -> Duration {
        Duration::from_secs(20 * 60)
    }
}

/// The innermost code and message of an ARM deployment error: Azure wraps
/// the cause in layers of details, sometimes as JSON inside a message.
/// Every failure a deployment's error holds, deepest first: a deployment
/// that failed for two resources names both.
/// From a failed VM's instance view: Azure never got it running (no room
/// for its size, or it never booted), so nothing of it reached Entra.
pub fn never_ran(view: &Value) -> bool {
    let list = |key: &str| view.pointer(key).and_then(Value::as_array).cloned().unwrap_or_default();
    let codes: Vec<String> = list("/statuses").iter().filter_map(|s| s.get("code").and_then(Value::as_str)).map(str::to_ascii_lowercase).collect();
    let no_room = ["allocationfailed", "zonalallocationfailed", "skunotavailable", "overconstrained"].iter().any(|c| codes.iter().any(|code| code.contains(c)));
    let booted = codes.iter().any(|c| c == "powerstate/running" || c == "powerstate/stopped") || !list("/vmAgent/statuses").is_empty() || !list("/extensions").is_empty();
    no_room || !booted
}

pub fn deployment_errors(error: &Value) -> Vec<(String, String)> {
    let details = error.get("details").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut found: Vec<(String, String)> = details.iter().filter_map(deployment_error).collect();
    found.dedup();
    if found.is_empty() {
        found.extend(deployment_error(error));
    }
    found
}

pub fn deployment_error(error: &Value) -> Option<(String, String)> {
    let parsed;
    let error = match error.get("message").and_then(Value::as_str).map(str::trim) {
        Some(m) if m.starts_with('{') && error.get("details").is_none() => match serde_json::from_str::<Value>(m) {
            Ok(inner) => {
                parsed = inner;
                parsed.get("error").unwrap_or(&parsed)
            }
            Err(_) => error,
        },
        _ => error,
    };
    let details = error.get("details").and_then(Value::as_array).cloned().unwrap_or_default();
    // A detail that explains more beats this layer's summary.
    for detail in &details {
        if let Some(found) = deployment_error(detail) {
            return Some(found);
        }
    }
    let message = error.get("message").and_then(Value::as_str).unwrap_or_default().trim();
    if message.is_empty() {
        return None;
    }
    let code = error.get("code").and_then(Value::as_str).unwrap_or("Failed");
    Some((code.to_owned(), message.to_owned()))
}

/// The build's last word when Azure had no room for any size it could try:
/// what Azure said last, the sizes tried, and what is left to do.
fn no_room_everywhere(ctx: &StepCtx<'_>, tried: &[String], said: &str, over_quota: bool) -> String {
    format!("{said} {}", no_room_advice(tried, &ctx.lab.options.region, over_quota)).trim_start().to_owned()
}

/// `tried`: the sizes without room, the last one tried last. `over_quota`:
/// other sizes are left, but none the subscription's free cores allow, so
/// choosing another size of the same kind would not help.
fn no_room_advice(tried: &[String], region: &str, over_quota: bool) -> String {
    let (last, others) = tried.split_last().map(|(last, others)| (last.as_str(), others)).unwrap_or(("this size", &[]));
    // Each sentence its own text, so the window can show it in any language.
    let what = format!("Azure has no capacity for {last} in {region} right now.");
    let also = (!others.is_empty()).then(|| format!("The app also tried {}.", others.join(", ")));
    let quota = over_quota.then(|| format!("The other sizes the app can try need more free cores than this subscription has in {region}."));
    let next = if over_quota {
        "Try again later with Continue hydrating, or free cores or request more in the Azure portal (Quotas)."
    } else {
        "Try again later with Continue hydrating, or choose another size in Lab options (on the command line: options --vm-size <size>)."
    };
    [Some(what), also, quota, Some(next.to_owned())].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// What to do about a failed VM deployment, by Azure's error code.
/// `no_room_for`: the sizes Azure had no room for earlier in this build.
pub(crate) fn deployment_next_step(code: &str, message: &str, ctx: &StepCtx<'_>, no_room_for: &[String]) -> String {
    // The size the deployment used: Lab options' size, or the one the app
    // picked because Azure had no room for that one in this build, or
    // because that one had no free cores.
    let preferred = &ctx.lab.options.vm_size;
    let deployed = ctx.output("vmSize").ok().flatten().unwrap_or_else(|| preferred.clone());
    let size = if deployed.eq_ignore_ascii_case(preferred) {
        deployed.clone()
    } else if no_room_for.iter().any(|tried| tried.eq_ignore_ascii_case(preferred)) {
        format!("{deployed} (the app chose it because Azure had no room for {preferred})")
    } else {
        format!("{deployed} (the app chose it because {preferred} had no free cores)")
    };
    let region = &ctx.lab.options.region;
    match code {
        // The build goes on with the next size by itself; this is said only
        // where it could not (see `no_room_everywhere`).
        code if no_room(code) => no_room_advice(std::slice::from_ref(&deployed), region, false),
        "QuotaExceeded" | "OperationNotAllowed" if message.to_ascii_lowercase().contains("quota") => format!(
            "The subscription's core quota in {region} is used up for {size}. Choose a smaller size in Lab options > VM size (on the command line: options --vm-size Standard_D2s_v5), free cores, or request more in the Azure portal (Quotas), then choose Continue hydrating."
        ),
        "RequestDisallowedByPolicy" => "An Azure Policy on the subscription refuses it: ask the subscription owner for an exemption for the lab resource group, then choose Continue hydrating.".into(),
        "VMExtensionProvisioningError" | "VMAgentStatusCommunicationError" => {
            "A setup extension inside the VM failed (desktop agent or Entra sign-in). Choose Continue hydrating to try again; if it fails twice, choose Save cost (it removes the VM) and then Continue hydrating to build it again.".into()
        }
        _ => "Choose Continue hydrating to try again; if the same error comes back, it will not clear by itself.".into(),
    }
}
