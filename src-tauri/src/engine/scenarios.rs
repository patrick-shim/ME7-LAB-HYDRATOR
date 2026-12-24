//! Perception scenarios (1.0.26): real signals and a few Azure resources set
//! up wrong on purpose, so Perception's playbooks have something to work on
//! in a lab, and a list of the playbooks with what to give each one.
//!
//! Three steps, all behind the Lab options choice "Perception scenarios":
//! - `scenario-cloud`: its own resource group with a small Linux web server
//!   (SSH open to the internet, nobody holds a key, a library with a known
//!   critical vulnerability on disk), an over-privileged managed identity, a
//!   storage account holding a made-up customer export (Defender for Storage
//!   on that account only) and a key vault with a made-up secret, both
//!   reached through private endpoints. Built within the subscription's
//!   Azure Policy: see [`super::scenario_findings`]. Dehydrate deletes the
//!   group.
//! - `scenario-defender`: Defender CSPM (with agentless machine scanning) and
//!   Defender for Key Vault on the subscription, recorded with what was there
//!   before, so Save cost and Dehydrate can put that back.
//! - `scenario-signals`: Defender for Endpoint's detection test on the lab VM
//!   and Defender for Cloud's sample alerts. Sent once by Hydrate; Send the
//!   signals again sends a new set.

use super::journal::{Change, Journal, StepState};
use super::errors::summarize_error;
use super::scenario_findings::{self as findings, Finding, FindingState, FindingView, Names};
use super::scenario_phish;
use super::steps::VmSize;
use super::{Inspection, LabOptions, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{ApiError, Method, ARM};
use async_trait::async_trait;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

pub const TEMPLATE: &str = include_str!("../../templates/perception-scenario.json");
pub const CLOUD_STEP: &str = "scenario-cloud";
pub const PLANS_STEP: &str = "scenario-defender";
pub const SIGNALS_STEP: &str = "scenario-signals";
/// When the signals were last sent.
pub const SIGNALS_AT: &str = "scenarioSignalsAt";
/// Set by Send the signals again: the step sends a new set. The last set
/// stays on record until the new one goes out, so a run stopped halfway (the
/// window closed, say) leaves the record and its alerts as they were, and
/// Continue hydrating sends the new set.
pub const SEND_AGAIN: &str = "scenarioSendAgain";
/// The set under way ([`SignalSet`]): a run cut short goes on with the
/// signals left to send.
pub const SENT_SO_FAR: &str = "scenarioSentSoFar";
/// What was sent then, in whole sentences.
pub const SIGNALS_SENT: &str = "scenarioSignals";
/// What did not go then and why, in whole sentences; gone when all went.
pub const SIGNALS_PROBLEMS: &str = "scenarioSignalProblems";
/// Which kinds went then: endpoint, cloud and phish, comma-separated.
pub const SIGNAL_KINDS: &str = "scenarioSignalKinds";
/// The Defender for Cloud location that last took the request for sample
/// alerts: asked first next time. A fact about the subscription, so it stays
/// when a set of signals is forgotten.
pub const ALERT_LOCATION: &str = "scenarioAlertLocation";
/// What a set sent before 1.0.29 (which named no kinds) gave Perception.
pub const KINDS_BEFORE_1029: &str = "endpoint,cloud";
/// Set by Reset the scenario: the next run deploys the resources again.
pub const RESET: &str = "scenarioReset";
const STORAGE_KEY: &str = "scenarioStorage";
const VAULT_KEY: &str = "scenarioVault";
const IP_KEY: &str = "scenarioPublicIp";
const DEPLOY_API: &str = "api-version=2021-04-01";
const PRICING_API: &str = "api-version=2024-01-01";
const DEPLOYMENT: &str = "e7lab-scenario";
/// The web server's sizes, cheapest first, with what the server costs a
/// month as that size (Linux, pay-as-you-go, eastus2, 730 hours, Azure
/// retail 2026-12-18) and whether it takes NVMe disks only. Internal and new
/// subscriptions often have no small size open in a region, or no room for
/// it right now, so the app tries each in turn until Azure builds one.
/// x64 only: the Ubuntu image is x64.
pub const SIZES: &[(&str, f64, bool)] = &[
    ("Standard_B2ats_v2", 6.86, false),
    ("Standard_B2ts_v2", 7.59, false),
    ("Standard_B1s", 7.59, false),
    ("Standard_B1ms", 15.18, false),
    ("Standard_B2als_v2", 27.45, false),
    ("Standard_B2ls_v2", 30.37, false),
    ("Standard_B2s", 30.37, false),
    ("Standard_B2as_v2", 54.90, false),
    ("Standard_D2als_v6", 58.69, true),
    ("Standard_D2als_v7", 58.69, true),
    ("Standard_D2ls_v5", 62.05, false),
    ("Standard_D2as_v5", 62.78, false),
    ("Standard_D2ls_v6", 65.19, true),
    ("Standard_D2as_v6", 66.28, true),
    ("Standard_D2as_v7", 66.28, true),
    ("Standard_D2alds_v6", 69.50, true),
    ("Standard_D2s_v5", 70.08, false),
    ("Standard_D2s_v3", 70.08, false),
    ("Standard_D2s_v6", 73.73, true),
    ("Standard_D2ads_v6", 83.22, true),
    ("Standard_D2ls_v7", 85.41, true),
    ("Standard_D2s_v7", 96.36, true),
];
/// The web server's part of MONTHLY_USD: the first size's price.
pub const SERVER_USD: f64 = 6.86;
/// The web server (US$6.86), its public address (US$3.65) and disk (US$2.66),
/// Defender for Storage on its one account (US$9.78), two private endpoints
/// (US$7.30 each) and their two private DNS zones (US$0.50 each): Azure
/// retail, eastus2, 2026-12-18.
pub const MONTHLY_USD: u32 = 39;
/// The size the web server was built as.
pub const SIZE_KEY: &str = "scenarioServerSize";
/// The web server's public SSH key: Azure refuses a new one for a server it
/// has, so every later build sends the same.
const SSH_KEY: &str = "scenarioSshKey";
/// Set when Azure Policy refused a public container: later builds ask for a
/// private one.
const PRIVATE_CONTAINER_KEY: &str = "scenarioPrivateContainer";
/// Azure's answer when a policy keeps storage containers private.
const PUBLIC_ACCESS_REFUSED: &str = "PublicAccessNotPermitted";
/// Azure's answers that mean no room for this size: another may still fit.
const NO_ROOM: &[&str] = &["SkuNotAvailable", "AllocationFailed", "ZonalAllocationFailed", "OverconstrainedAllocationRequest", "OverconstrainedZonalAllocationRequest", "QuotaExceeded", "OperationNotAllowed"];
/// Defender CSPM, a month, for each server, storage account and database of the subscription.
pub const CSPM_USD: f64 = 5.11;
const ATTACK_PATHS_LEARN: &str = "https://learn.microsoft.com/en-us/azure/defender-for-cloud/concept-attack-path";
const DETECTION_TEST: &str = "https://learn.microsoft.com/en-us/defender-endpoint/edr-detection";

fn chosen(ctx: &StepCtx<'_>) -> bool {
    ctx.lab.options.perception_scenarios
}

pub fn rg_name(lab_id: &str) -> String {
    format!("rg-e7lab-{lab_id}-scenario")
}

fn rg_url(ctx: &StepCtx<'_>) -> String {
    group_url(&ctx.lab.subscription_id, &ctx.lab.lab_id)
}

/// The scenario's resource group's address, as its journal entry records it.
pub fn group_url(subscription_id: &str, lab_id: &str) -> String {
    format!("{ARM}/subscriptions/{subscription_id}/resourceGroups/{}?{DEPLOY_API}", rg_name(lab_id))
}

/// The scenario's resource group's name on the lab's record.
pub fn group_label(lab_id: &str) -> String {
    format!("Perception scenario resource group {}", rg_name(lab_id))
}

/// A path under the scenario's resource group, without the api-version.
pub(super) fn in_rg(ctx: &StepCtx<'_>, path: &str) -> String {
    format!("{ARM}/subscriptions/{}/resourceGroups/{}/providers/{path}", ctx.lab.subscription_id, rg_name(&ctx.lab.lab_id))
}

fn deployment_url(ctx: &StepCtx<'_>) -> String {
    in_rg(ctx, &format!("Microsoft.Resources/deployments/{DEPLOYMENT}?{DEPLOY_API}"))
}

pub fn vm_name(lab_id: &str) -> String {
    format!("vm-e7lab-{lab_id}-web")
}

pub fn identity_name(lab_id: &str) -> String {
    format!("id-e7lab-{lab_id}-web")
}

/// Storage account and key vault names are global: new random ones for
/// each build, so a deleted vault Azure still keeps for 7 days never blocks
/// the next one. Both may have 24 characters at most, and a storage account
/// name only lowercase letters and digits: a dated id gives
/// `ste7202612211930` and `kv-e7-20261221-1930` before the random end.
pub fn new_names(lab_id: &str) -> (String, String) {
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let storage = format!("ste7{}{}", lab_id.replace('-', "").to_ascii_lowercase(), &tag[..8]);
    let vault = if super::dated(lab_id) { format!("kv-e7-{lab_id}-{}", &tag[8..12]) } else { format!("kv-e7lab-{lab_id}-{}", &tag[8..12]) };
    (storage, vault)
}

/// A public SSH key nobody holds the private key of: the public half of a
/// fresh Ed25519 key pair whose private half is dropped (and wiped) at once.
/// Azure needs a valid key to make a Linux VM, and checks that it is a real
/// point on the curve; this one opens nothing.
pub fn unusable_ssh_key() -> String {
    let seed: Vec<u8> = uuid::Uuid::new_v4().as_bytes().iter().chain(uuid::Uuid::new_v4().as_bytes()).copied().collect();
    let mut secret = [0u8; 32];
    secret.copy_from_slice(&seed);
    let public = ed25519_dalek::SigningKey::from_bytes(&secret).verifying_key().to_bytes();
    secret.fill(0);
    let mut blob = Vec::with_capacity(51);
    for part in [b"ssh-ed25519".as_slice(), public.as_slice()] {
        blob.extend_from_slice(&(part.len() as u32).to_be_bytes());
        blob.extend_from_slice(part);
    }
    format!("ssh-ed25519 {} e7lab-no-private-key", base64::engine::general_purpose::STANDARD.encode(blob))
}

fn text(value: &Value, pointer: &str) -> String {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// Azure is deleting the resource group.
fn deleting(group: &Value) -> bool {
    text(group, "/properties/provisioningState").eq_ignore_ascii_case("Deleting")
}

// ---------------------------------------------------------------- cloud resources

/// What the scenario costs a month with the web server as this size.
pub fn monthly_usd(size: &str) -> u32 {
    let server = SIZES.iter().find(|(name, ..)| name.eq_ignore_ascii_case(size)).map_or(SERVER_USD, |s| s.1);
    (f64::from(MONTHLY_USD) - SERVER_USD + server).round() as u32
}

/// What the scenario costs a month at most: with the last size of the list.
pub fn most_usd() -> u32 {
    SIZES.last().map_or(MONTHLY_USD, |(name, ..)| monthly_usd(name))
}

/// Azure refused the size for want of room or quota.
pub fn no_room(answer: &str) -> bool {
    NO_ROOM.iter().any(|code| answer.contains(code))
}

/// The sizes to try, in order. The web server's own size first when it is
/// built already: a new size would make Azure resize it. Then the list,
/// without the sizes the region does not offer, those closed to this
/// subscription and those whose cores the free quota does not hold. When the
/// region's sizes could not be read (None), every size: Azure then says
/// which fit.
pub fn sizes_to_try(existing: Option<VmSize>, skus: Option<&[Value]>, usages: &[Value]) -> Vec<VmSize> {
    let mut sizes: Vec<VmSize> = existing.into_iter().collect();
    for (name, _, nvme_only) in SIZES {
        if sizes.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
            continue;
        }
        sizes.extend(match skus {
            Some(skus) => super::steps::usable_size(name, skus, usages),
            None => Some(VmSize { name: (*name).to_owned(), disk_controller: if *nvme_only { "NVMe" } else { "SCSI" } }),
        });
    }
    sizes
}

/// What one build of the scenario is made of.
pub struct Build<'a> {
    pub size: &'a VmSize,
    pub storage: &'a str,
    pub vault: &'a str,
    pub ssh_key: &'a str,
    /// Ask for a public container; false where Azure Policy refuses one.
    pub public_container: bool,
}

/// The template's parameters for one build.
pub fn parameters(lab_id: &str, region: &str, build: &Build<'_>) -> Value {
    let secret = format!("NotARealPassword-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    json!({
        "location": { "value": region },
        "labId": { "value": lab_id },
        "vmName": { "value": vm_name(lab_id) },
        "vmSize": { "value": build.size.name },
        "diskControllerType": { "value": build.size.disk_controller },
        "sshPublicKey": { "value": build.ssh_key },
        "identityName": { "value": identity_name(lab_id) },
        "storageName": { "value": build.storage },
        "vaultName": { "value": build.vault },
        "fakeSecret": { "value": secret },
        "containerAccess": { "value": if build.public_container { "Blob" } else { "None" } },
    })
}

pub struct ScenarioCloud;

impl ScenarioCloud {
    fn build_lines(ctx: &StepCtx<'_>, sizes: Option<&[VmSize]>) -> Vec<String> {
        let id = &ctx.lab.lab_id;
        let region = &ctx.lab.options.region;
        let cost = match sizes.map(|s| s.first()) {
            Some(None) => format!("Azure has none of the server sizes the scenario uses open to this subscription in {region}, so the build would fail: choose another region in Lab options, or turn Perception scenarios off"),
            Some(Some(first)) if monthly_usd(&first.name) > MONTHLY_USD => format!(
                "Cost: about US${} a month while the lab runs, because the smallest server size open to this subscription in {region} is {}; Save cost and Dehydrate remove it",
                monthly_usd(&first.name),
                first.name
            ),
            _ => format!("Cost: about US${MONTHLY_USD} a month while the lab runs; Save cost and Dehydrate remove it"),
        };
        vec![
            format!("Make resource group {} in {} for the scenario; Dehydrate deletes it with everything in it", rg_name(id), ctx.lab.options.region),
            format!("Run a small Linux web server {} with SSH open to the internet: nobody can sign in, because its only key has no private key", vm_name(id)),
            "Put a library with a known critical vulnerability on it (Log4Shell, a file only: nothing runs it), so Defender for Cloud finds attack paths from it".into(),
            format!("Give it managed identity {}, Contributor on the scenario's resource group, able to read the key vault's secret and write to the storage account: over-privileged on purpose", identity_name(id)),
            "Add a storage account holding a made-up customer export, with Defender for Storage on it, and a key vault with a made-up secret, both reached through private endpoints".into(),
            "Set up only what the subscription's Azure Policy allows: what it turns off is shown as not set up, and Defender works on the rest".into(),
            cost,
        ]
    }

    /// The web server as Azure has it, or None.
    async fn existing_vm(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        ctx.api.get_opt(&in_rg(ctx, &format!("Microsoft.Compute/virtualMachines/{}?api-version=2024-03-01", vm_name(&ctx.lab.lab_id)))).await.map_err(|e| e.to_string())
    }

    /// The size a built web server runs as.
    fn size_of(vm: &Value) -> Option<VmSize> {
        let name = text(vm, "/properties/hardwareProfile/vmSize");
        let nvme = text(vm, "/properties/storageProfile/diskControllerType").eq_ignore_ascii_case("NVMe");
        (!name.is_empty()).then_some(VmSize { name, disk_controller: if nvme { "NVMe" } else { "SCSI" } })
    }

    /// The public SSH key to send: the one the server has (Azure refuses a
    /// new one for a server it has), else a new one, kept for later builds.
    fn ssh_key(ctx: &StepCtx<'_>, vm: Option<&Value>) -> Result<String, String> {
        let built = vm.and_then(|v| v.pointer("/properties/osProfile/linuxConfiguration/ssh/publicKeys/0/keyData")).and_then(Value::as_str).map(str::to_owned);
        let key = match built {
            Some(key) => key,
            None => ctx.output(SSH_KEY)?.unwrap_or_else(unusable_ssh_key),
        };
        ctx.set_output(SSH_KEY, &key)?;
        Ok(key)
    }

    /// The sizes to try for this subscription and region (see sizes_to_try).
    async fn sizes(ctx: &StepCtx<'_>, vm: Option<&Value>) -> Result<Vec<VmSize>, String> {
        let existing = vm.and_then(Self::size_of);
        let (subscription, region) = (&ctx.lab.subscription_id, &ctx.lab.options.region);
        let skus = ctx.api.list(&format!("{ARM}/subscriptions/{subscription}/providers/Microsoft.Compute/skus?api-version=2021-07-01&$filter=location%20eq%20'{region}'")).await.ok().filter(|s| !s.is_empty());
        let usages = match skus {
            Some(_) => ctx.api.list(&format!("{ARM}/subscriptions/{subscription}/providers/Microsoft.Compute/locations/{region}/usages?api-version=2023-07-01")).await.unwrap_or_default(),
            None => Vec::new(),
        };
        Ok(sizes_to_try(existing, skus.as_deref(), &usages))
    }

    /// The plan's lines for a build, with what it costs here: the region's
    /// sizes are read only for this, and a failed read plans the usual size.
    async fn plan_build(ctx: &StepCtx<'_>) -> Vec<String> {
        let vm = Self::existing_vm(ctx).await.ok().flatten();
        let sizes = Self::sizes(ctx, vm.as_ref()).await.ok();
        Self::build_lines(ctx, sizes.as_deref())
    }

    /// The storage account and key vault of the scenario: as recorded here,
    /// else as Azure has them (the deployment's parameters, else what the
    /// group holds), so another computer, or one whose record was cleared,
    /// keeps them instead of adding a second pair with new names.
    async fn names(ctx: &StepCtx<'_>, deployment: Option<&Value>) -> Result<Option<(String, String)>, String> {
        if let (Some(storage), Some(vault)) = (ctx.output(STORAGE_KEY)?, ctx.output(VAULT_KEY)?) {
            return Ok(Some((storage, vault)));
        }
        let parameter = |key: &str| deployment.map(|d| text(d, &format!("/properties/parameters/{key}/value"))).filter(|v| !v.is_empty());
        if let (Some(storage), Some(vault)) = (parameter("storageName"), parameter("vaultName")) {
            return Ok(Some((storage, vault)));
        }
        let url = format!("{ARM}/subscriptions/{}/resourceGroups/{}/resources?api-version=2021-04-01", ctx.lab.subscription_id, rg_name(&ctx.lab.lab_id));
        let resources = match ctx.api.list(&url).await {
            Ok(list) => list,
            Err(ApiError::NotFound(_)) => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let named = |kind: &str| resources.iter().find(|r| text(r, "/type").eq_ignore_ascii_case(kind)).map(|r| text(r, "/name"));
        Ok(match (named("Microsoft.Storage/storageAccounts"), named("Microsoft.KeyVault/vaults")) {
            (Some(storage), Some(vault)) => Some((storage, vault)),
            _ => None,
        })
    }

    /// The scenario's resource group, the lab's and on its record from here
    /// on. False when it was not there and is new.
    async fn own_group(ctx: &StepCtx<'_>) -> Result<bool, String> {
        let rg = rg_url(ctx);
        let id = &ctx.lab.lab_id;
        let label = group_label(id);
        let existing = ctx.api.get_opt(&rg).await?;
        // Decided by what Azure has, not by the record: a group the record
        // still lists may be gone (a run cut off before Azure made it, a
        // delete in the portal, or a delete Azure finished later).
        match &existing {
            Some(group) if deleting(group) => {
                // Going away: the findings of the build before it, a reset
                // asked for it and a set-up left to do on its web server no
                // longer say that the scenario is there (`still_there`).
                // Kept, they would leave Reset the scenario open, and once
                // Azure has finished the delete that reset would build a new
                // scenario without Hydrate's cost dialog. The web server's
                // SSH key and what Azure refused at the build stay: they
                // still hold if Azure ends the delete with the group there.
                for key in [findings::SERVER_KEY, findings::FINDINGS_KEY, RESET] {
                    ctx.journal.delete_output(id, key)?;
                }
                return Err(format!("Resource group {} is still being deleted. Choose Continue hydrating in a few minutes: the scenario is then built again.", rg_name(id)));
            }
            Some(group) if !ctx.recorded(&rg)? && text(group, "/tags/e7lab") != *id => {
                return Err(format!("Resource group {} exists but was not made by lab {id}. Delete or rename it in the Azure portal, then choose Continue hydrating.", rg_name(id)));
            }
            // A group left by an earlier run of this lab is the lab's: Dehydrate removes it too.
            Some(_) => ctx.adopt(&label, &rg, None)?,
            None => {
                // A new group: nothing of an earlier one is kept, and there is
                // nothing in it to reset.
                for key in [SSH_KEY, findings::SERVER_KEY, findings::BLOCKED_KEY, findings::FINDINGS_KEY, RESET] {
                    ctx.journal.delete_output(id, key)?;
                }
                let entry = if ctx.recorded(&rg)? { None } else { Some(ctx.record_first(&Change::Created { label, delete_url: rg.clone(), purge_url: None })?) };
                if let Err(e) = ctx.api.call(Method::Put, &rg, Some(json!({ "location": ctx.lab.options.region, "tags": { "e7lab": id, "e7lab-scenario": "cloud", "managed-by": "E7 Lab Hydrator" } }))).await {
                    if let Some(entry) = entry {
                        ctx.abandon(entry, &e)?;
                    }
                    return Err(e.to_string());
                }
            }
        }
        Ok(existing.is_some())
    }

    /// The names of the storage account and the key vault to build with.
    async fn names_to_use(ctx: &StepCtx<'_>, had_group: bool) -> Result<(String, String), String> {
        let id = &ctx.lab.lab_id;
        // The names stay while the group stays; a new group gets new ones.
        let (storage, mut vault) = match (had_group, ctx.output(STORAGE_KEY)?, ctx.output(VAULT_KEY)?) {
            (false, _, _) => new_names(id),
            (true, Some(storage), Some(vault)) => (storage, vault),
            (true, _, _) => {
                let deployment = ctx.api.get_opt(&deployment_url(ctx)).await?;
                Self::names(ctx, deployment.as_ref()).await?.unwrap_or_else(|| new_names(id))
            }
        };
        // A key vault deleted by hand keeps its name for 7 days in Azure's
        // recycle bin, so a vault made again takes a new name. One that is not
        // there yet, while Azure still builds the scenario, keeps its name.
        if had_group && ctx.api.get_opt(&in_rg(ctx, &format!("Microsoft.KeyVault/vaults/{vault}?api-version=2023-07-01"))).await?.is_none() && !Self::being_built(ctx).await? {
            vault = new_names(id).1;
        }
        Ok((storage, vault))
    }

    /// What the step did, for its row.
    fn built_as(ctx: &StepCtx<'_>, storage: &str, vault: &str, list: &[findings::FindingView], blocked: usize, reset: bool, set_up_only: bool) -> Result<String, String> {
        let id = &ctx.lab.lab_id;
        let ip = ctx.output(IP_KEY)?.unwrap_or_default();
        let present = list.iter().filter(|f| f.state == findings::FindingState::Present).count();
        let mut said = vec![if reset {
            format!("The scenario in {} is set up wrong again, as at first: {present} findings.", rg_name(id))
        } else if set_up_only {
            format!("Set up web server {} of the scenario in {}: {present} findings for Defender for Cloud.", vm_name(id), rg_name(id))
        } else {
            format!(
                "Built the scenario in {}: web server {} at {ip} with SSH open, managed identity {}, storage account {storage} and key vault {vault}, with {present} findings for Defender for Cloud.",
                rg_name(id),
                vm_name(id),
                identity_name(id)
            )
        }];
        if blocked > 0 {
            said.push(format!("Another {blocked} could not be set up here, mostly because of the subscription's Azure Policy: Perception scenarios lists them with the reason."));
        }
        said.push(if reset { "Defender for Cloud shows them again after its next scan, within a few hours." } else { "Defender for Cloud lists them within a few hours." }.into());
        Ok(said.join(" "))
    }

    /// Whether Azure still works on the scenario's deployment.
    async fn being_built(ctx: &StepCtx<'_>) -> Result<bool, String> {
        Ok(ctx.api.get_opt(&deployment_url(ctx)).await?.is_some_and(|d| matches!(text(&d, "/properties/provisioningState").as_str(), "Running" | "Accepted" | "Creating")))
    }

    /// Keeps what the deployment made known: the server's address and its
    /// identity's ids.
    fn keep_outputs(ctx: &StepCtx<'_>, deployment: &Value) -> Result<(), String> {
        for (key, output) in [(IP_KEY, "publicIp"), (findings::CLIENT_KEY, "identityClientId"), (findings::PRINCIPAL_KEY, "identityPrincipalId")] {
            let value = text(deployment, &format!("/properties/outputs/{output}/value"));
            if !value.is_empty() {
                ctx.set_output(key, &value)?;
            }
        }
        Ok(())
    }

    /// How the deployment ended: Ok when built, else Azure's code and message.
    async fn finish(ctx: &StepCtx<'_>, url: &str) -> Result<Result<Value, (String, String)>, String> {
        let started = tokio::time::Instant::now();
        loop {
            super::stop::pause(&ctx.lab.lab_id, timing::POLL).await?;
            let deployment = ctx.api.get(url).await?;
            match text(&deployment, "/properties/provisioningState").as_str() {
                "Succeeded" => return Ok(Ok(deployment)),
                "Failed" | "Canceled" => return Ok(Err(Self::reasons(&deployment))),
                _ if started.elapsed() > Duration::from_secs(30 * 60) => {
                    return Err("The scenario's deployment is still running after 30 minutes. Choose Continue hydrating later to check again.".into());
                }
                _ => ctx.note(format!("Azure is building the scenario ({} min so far)…", started.elapsed().as_secs() / 60)),
            }
        }
    }

    /// Why the deployment failed: the first code, and every resource's reason.
    fn reasons(deployment: &Value) -> (String, String) {
        let errors = deployment.pointer("/properties/error").map(super::steps::deployment_errors).unwrap_or_default();
        let code = errors.first().map(|(c, _)| c.clone()).unwrap_or_default();
        let message = match errors.as_slice() {
            [] => String::new(),
            [(_, one)] => one.clone(),
            many => many.iter().map(|(c, m)| format!("{c}: {m}")).collect::<Vec<_>>().join(" Also "),
        };
        (code, message)
    }

    /// What to tell when Azure refused the deployment for a reason other than room.
    fn failure(ctx: &StepCtx<'_>, code: &str, message: &str) -> String {
        let rg = rg_name(&ctx.lab.lab_id);
        // Azure's answer as it is shown, closed as a sentence, between the
        // app's own sentences: each is a text of its own, and what to do
        // stays where the window shows the failure.
        let said = said_by_azure(message);
        if code.contains("RequestDisallowedByPolicy") || message.contains("RequestDisallowedByPolicy") {
            ["An Azure Policy on this subscription refuses a resource the scenario needs.".to_owned(), said, "Ask whoever manages the subscription's policies which one, or turn Perception scenarios off in Lab options.".to_owned()].join(" ")
        } else if code.is_empty() && message.is_empty() {
            format!("The scenario's deployment failed and Azure gave no reason. Open resource group {rg} > Deployments > {DEPLOYMENT} in the Azure portal to read it, then choose Continue hydrating.")
        } else if code.is_empty() {
            ["The scenario's deployment failed.".to_owned(), said, "Choose Continue hydrating to try again.".to_owned()].join(" ")
        } else {
            [format!("The scenario's deployment failed ({code})."), said, "Choose Continue hydrating to try again.".to_owned()].join(" ")
        }
    }

    async fn deploy(ctx: &StepCtx<'_>, storage: &str, vault: &str) -> Result<Value, String> {
        let id = &ctx.lab.lab_id;
        let region = &ctx.lab.options.region;
        let template: Value = serde_json::from_str(TEMPLATE).map_err(|e| format!("Bad embedded template: {e}"))?;
        let url = deployment_url(ctx);
        // A deployment an earlier run started: see how it ends first.
        if Self::being_built(ctx).await? {
            match Self::finish(ctx, &url).await? {
                Ok(deployment) => return Ok(deployment),
                Err((code, message)) if !no_room(&format!("{code} {message}")) && !message.contains(PUBLIC_ACCESS_REFUSED) => return Err(Self::failure(ctx, &code, &message)),
                Err(_) => {}
            }
        }
        let vm = Self::existing_vm(ctx).await?;
        let ssh_key = Self::ssh_key(ctx, vm.as_ref())?;
        let sizes = Self::sizes(ctx, vm.as_ref()).await?;
        if sizes.is_empty() {
            return Err(format!("Azure has none of the server sizes the scenario uses open to this subscription in {region}. Choose another region in Lab options, or turn Perception scenarios off."));
        }
        let mut public_container = ctx.output(PRIVATE_CONTAINER_KEY)?.is_none();
        let mut last = String::new();
        let mut n = 0;
        while let Some(size) = sizes.get(n) {
            let build = Build { size, storage, vault, ssh_key: &ssh_key, public_container };
            ctx.note(format!("Starting the Azure deployment of the Perception scenario ({}).", size.name));
            let body = json!({ "properties": { "mode": "Incremental", "template": template, "parameters": parameters(id, region, &build) } });
            let ended = match ctx.api.call(Method::Put, &url, Some(body)).await {
                // Azure checks the size before it builds anything: a 400 names it.
                Err(e) => Err((String::new(), e.to_string())),
                Ok(_) => Self::finish(ctx, &url).await?,
            };
            match ended {
                Ok(deployment) => {
                    ctx.set_output(SIZE_KEY, &size.name)?;
                    let cost = monthly_usd(&size.name);
                    if cost > MONTHLY_USD {
                        ctx.note(format!("The web server runs as {}, the smallest size Azure had for this subscription in {region}: the scenario costs about US${cost} a month instead of US${MONTHLY_USD}.", size.name));
                    }
                    return Ok(deployment);
                }
                // The subscription's policy keeps containers private: the
                // same size again, with a private container.
                Err((code, message)) if public_container && format!("{code} {message}").contains(PUBLIC_ACCESS_REFUSED) => {
                    ctx.note("This subscription's Azure Policy keeps storage containers private: building the scenario with a private container.");
                    ctx.set_output(PRIVATE_CONTAINER_KEY, "policy")?;
                    public_container = false;
                }
                Err((code, message)) if no_room(&format!("{code} {message}")) => {
                    last = message;
                    if let Some(next) = sizes.get(n + 1) {
                        ctx.note(format!("Azure has no {} for this subscription in {region} right now; trying {}.", size.name, next.name));
                    }
                    n += 1;
                }
                Err((code, message)) => return Err(Self::failure(ctx, &code, &message)),
            }
        }
        Err([
            format!("Azure had no room for any of the {} server sizes the scenario tries in {region} right now.", sizes.len()),
            "Azure said last:".to_owned(),
            said_by_azure(&last),
            "Try again later with Continue hydrating, choose another region in Lab options, or turn Perception scenarios off.".to_owned(),
        ]
        .join(" "))
    }

    /// Whether the scenario stands as built and only the web server's
    /// set-up is left: the last run recorded a set-up that did not run
    /// through and what Azure refused at the build, the deployment ended
    /// well, and nothing it built is missing. Without the build's record of
    /// what was refused (the run was cut off before it), the whole build
    /// runs again: a set-up alone would call those findings fixed.
    async fn only_set_up_left(ctx: &StepCtx<'_>, storage: &str, vault: &str) -> Result<bool, String> {
        if !set_up_left(ctx.journal, &ctx.lab.lab_id)? {
            return Ok(false);
        }
        let built = ctx.api.get_opt(&deployment_url(ctx)).await?.is_some_and(|d| text(&d, "/properties/provisioningState") == "Succeeded");
        if !built {
            return Ok(false);
        }
        let names = Names { lab_id: &ctx.lab.lab_id, storage, vault };
        Ok(findings::observe(ctx, &names).await?.missing.is_empty())
    }

    /// The scenario's findings now, kept for the scenarios page.
    async fn findings(ctx: &StepCtx<'_>, storage: &str, vault: &str) -> Result<(findings::Observed, Vec<FindingView>), String> {
        let names = Names { lab_id: &ctx.lab.lab_id, storage, vault };
        let seen = findings::observe(ctx, &names).await?;
        let list = findings::report(&seen, &findings::blocked(ctx)?, &names);
        Ok((seen, list))
    }
}

#[async_trait]
impl Step for ScenarioCloud {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: CLOUD_STEP, stage: "Perception scenarios", title: "Build the cloud scenario for Perception",
            why: "Perception's posture, attack path and identity playbooks need findings to work on. This builds a few Azure resources set up wrong on purpose, as a careless team might: a web server with SSH open to the internet and a vulnerable library on disk, a managed identity with more access than it needs, and a key vault and storage account it reaches. Defender for Cloud finds them within hours, and the playbooks then recommend and fix. It is built within the subscription's Azure Policy: what the policy turns off is shown as not set up. Nobody can sign in to the server, the library never runs, and the vault's secret and the customer data are made up.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: ATTACK_PATHS_LEARN,
            portal_url: None,
            depends_on: &["resource-group"], est_monthly_usd: MONTHLY_USD,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return super::mcp::not_chosen(ctx, &rg_url(ctx), "The Perception scenario");
        }
        let id = &ctx.lab.lab_id;
        match ctx.api.get_opt(&rg_url(ctx)).await? {
            None => return Ok(Inspection::Needed { changes: Self::plan_build(ctx).await }),
            Some(group) if deleting(&group) => {
                return Ok(Inspection::Needed { changes: vec![format!("Wait for Azure to finish deleting resource group {}, then build the scenario again", rg_name(id))] });
            }
            Some(_) => {}
        }
        let deployment = ctx.api.get_opt(&deployment_url(ctx)).await?;
        let state = deployment.as_ref().map(|d| text(d, "/properties/provisioningState")).unwrap_or_default();
        if matches!(state.as_str(), "Running" | "Accepted" | "Creating") {
            return Ok(Inspection::Needed { changes: vec!["Wait for Azure to finish building the scenario".into()] });
        }
        let Some((storage, vault)) = Self::names(ctx, deployment.as_ref()).await? else {
            return Ok(Inspection::Needed { changes: Self::plan_build(ctx).await });
        };
        if state != "Succeeded" {
            return Ok(Inspection::Needed { changes: Self::plan_build(ctx).await });
        }
        let (seen, list) = Self::findings(ctx, &storage, &vault).await?;
        if !seen.missing.is_empty() {
            return Ok(Inspection::Needed { changes: seen.missing });
        }
        let fixed = list.iter().filter(|f| f.state == findings::FindingState::Fixed).map(|f| format!("Set up again: {}", f.text));
        if ctx.output(RESET)?.is_some() {
            let mut changes = vec!["Set the scenario's resources up wrong again, as they were at first (Reset the scenario)".into()];
            changes.extend(fixed);
            return Ok(Inspection::Needed { changes });
        }
        let set_up = findings::server_run(ctx)?.is_some_and(|run| run.vm_id.is_some() && run.vm_id == seen.vm_id);
        if !set_up {
            return Ok(Inspection::Needed {
                changes: vec![format!("Put the vulnerable library (a file only) and the made-up customer export on web server {}", vm_name(id))],
            });
        }
        let ip = ctx.output(IP_KEY)?.unwrap_or_default();
        let mut evidence = vec![format!("The scenario is in {} (web server {} at {ip}).", rg_name(id), vm_name(id))];
        evidence.extend(findings::evidence(&list));
        Ok(Inspection::Done { evidence: evidence.join(" ") })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        for namespace in ["Microsoft.Compute", "Microsoft.Network", "Microsoft.Storage", "Microsoft.KeyVault", "Microsoft.ManagedIdentity", "Microsoft.Security"] {
            super::secops::register_provider(ctx, namespace).await?;
        }
        let had_group = Self::own_group(ctx).await?;
        let (storage, vault) = Self::names_to_use(ctx, had_group).await?;
        ctx.set_output(STORAGE_KEY, &storage)?;
        ctx.set_output(VAULT_KEY, &vault)?;
        let reset = ctx.output(RESET)?.is_some();
        // Everything is built and only the web server's set-up did not run
        // through last time: that alone runs now. Building again would put
        // back what has been fixed since.
        let set_up_only = had_group && !reset && Self::only_set_up_left(ctx, &storage, &vault).await?;
        if !set_up_only {
            let deployment = Self::deploy(ctx, &storage, &vault).await?;
            Self::keep_outputs(ctx, &deployment)?;
        }
        if reset {
            ctx.journal.delete_output(&id, findings::SERVER_KEY)?;
        }
        // The web server: set up once for each server Azure builds.
        let names = Names { lab_id: &id, storage: &storage, vault: &vault };
        let vm_id = Self::existing_vm(ctx).await?.map(|v| text(&v, "/properties/vmId")).filter(|v| !v.is_empty());
        let mut server = findings::server_run(ctx)?.filter(|run| run.vm_id.is_some() && run.vm_id == vm_id);
        if let (None, Some(vm_id)) = (&server, &vm_id) {
            server = Some(findings::set_up_server(ctx, &names, vm_id).await?);
        }
        // Just built: whatever is not there, Azure refused. After a set-up
        // alone, only the web server's own findings are judged again.
        let seen = findings::observe(ctx, &names).await?;
        let blocked = if set_up_only { findings::record_server_blocked(ctx, &seen, server.as_ref())? } else { findings::record_blocked(ctx, &seen, server.as_ref())? };
        let list = findings::report(&seen, &blocked, &names);
        findings::keep(ctx, &list)?;
        // The resources are as a reset leaves them from here on, whatever the set-up did.
        ctx.journal.delete_output(&id, RESET)?;
        // A set-up that did not run through fails the step with its reason:
        // the next Continue hydrating runs the set-up alone.
        if let Some(run) = server.as_ref().filter(|run| run.vm_id.is_none()) {
            return Err(findings::not_set_up(&vm_name(&id), &run.library));
        }
        Self::built_as(ctx, &storage, &vault, &list, blocked.len(), reset, set_up_only)
    }

    /// Built already, by another computer or before this record was cleared:
    /// keep its names, address and findings, for the scenarios page and
    /// later runs.
    async fn found_done(&self, ctx: &StepCtx<'_>, _evidence: &str) -> Result<(), String> {
        let deployment = ctx.api.get_opt(&deployment_url(ctx)).await?;
        if ctx.output(STORAGE_KEY)?.is_none() || ctx.output(VAULT_KEY)?.is_none() {
            if let Some((storage, vault)) = Self::names(ctx, deployment.as_ref()).await? {
                ctx.set_output(STORAGE_KEY, &storage)?;
                ctx.set_output(VAULT_KEY, &vault)?;
            }
        }
        if let Some(deployment) = &deployment {
            Self::keep_outputs(ctx, deployment)?;
            if ctx.output(SIZE_KEY)?.is_none() {
                ctx.set_output(SIZE_KEY, &text(deployment, "/properties/parameters/vmSize/value"))?;
            }
        }
        if let (Some(storage), Some(vault)) = (ctx.output(STORAGE_KEY)?, ctx.output(VAULT_KEY)?) {
            let (_, list) = Self::findings(ctx, &storage, &vault).await?;
            findings::keep(ctx, &list)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- Defender plans

/// The plans this step turns on: Azure's name, ours, and the body.
fn plans() -> [(&'static str, &'static str, Value); 2] {
    [
        ("CloudPosture", "Defender CSPM", json!({ "properties": { "pricingTier": "Standard", "extensions": [{ "name": "AgentlessVmScanning", "isEnabled": "True" }] } })),
        ("KeyVaults", "Defender for Key Vault", json!({ "properties": { "pricingTier": "Standard" } })),
    ]
}

fn pricing_url(ctx: &StepCtx<'_>, plan: &str) -> String {
    plan_url(&ctx.lab.subscription_id, plan)
}

/// Where Azure keeps a Defender plan's tier for a subscription.
pub fn plan_url(subscription: &str, plan: &str) -> String {
    format!("{ARM}/subscriptions/{subscription}/providers/Microsoft.Security/pricings/{plan}?{PRICING_API}")
}

/// The subscription and plan a pricing address names, if it is one of the
/// plans this step turns on.
pub fn plan_of(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix(&format!("{ARM}/subscriptions/"))?;
    let (subscription, rest) = rest.split_once("/providers/Microsoft.Security/pricings/")?;
    let plan = rest.split('?').next()?;
    plans().iter().any(|(name, _, _)| *name == plan).then(|| (subscription.to_owned(), plan.to_owned()))
}

/// The record of turning `plan` on for `subscription`: Save cost and
/// Dehydrate put back the tier it had before (`prior`). None for a plan this
/// step does not turn on.
pub fn plan_change(subscription: &str, plan: &str, prior: &str) -> Option<Change> {
    let (_, name, body) = plans().into_iter().find(|(id, _, _)| *id == plan)?;
    Some(Change::Patched {
        label: format!("{name} on subscription {subscription}"),
        url: plan_url(subscription, plan),
        restore_method: "PUT".into(),
        prior: json!({ "properties": { "pricingTier": prior } }),
        applied: body,
        compare_keys: vec!["/properties/pricingTier".into()],
    })
}

/// A plan's tier as Azure gives it; a plan never set is Free.
pub fn tier(pricing: &Option<Value>) -> String {
    pricing.as_ref().map(|p| text(p, "/properties/pricingTier")).filter(|t| !t.is_empty()).unwrap_or_else(|| "Free".into())
}

/// How many resources Defender CSPM bills in the subscription, as Resource Graph sees them.
async fn billable_count(ctx: &StepCtx<'_>) -> Option<u64> {
    let query = json!({
        "subscriptions": [ctx.lab.subscription_id],
        "query": "resources | where type in~ ('microsoft.compute/virtualmachines', 'microsoft.storage/storageaccounts', 'microsoft.sql/servers/databases', 'microsoft.dbforpostgresql/flexibleservers', 'microsoft.dbformysql/flexibleservers', 'microsoft.documentdb/databaseaccounts') | count"
    });
    let result = ctx.api.call(Method::Post, &format!("{ARM}/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01"), Some(query)).await.ok()?;
    result.pointer("/data/0/Count").or_else(|| result.pointer("/data/0/count")).and_then(Value::as_u64)
}

/// What Defender CSPM would cost a month for `count` resources, whole dollars.
pub fn cspm_monthly(count: u64) -> u64 {
    (count as f64 * CSPM_USD).round() as u64
}

pub struct ScenarioDefender;

#[async_trait]
impl Step for ScenarioDefender {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: PLANS_STEP, stage: "Perception scenarios", title: "Turn on Defender for Cloud plans for the scenario",
            why: "Free Defender for Cloud lists misconfigurations, but attack paths need Defender CSPM, which also scans machines without an agent for vulnerabilities, once a day. Defender for Key Vault raises alerts on the vault. Both are set for the whole subscription, so they cover and bill every server, storage account and database in it: the app records what was there before, and Save cost and Dehydrate put it back.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: ATTACK_PATHS_LEARN,
            portal_url: Some("https://portal.azure.com/#view/Microsoft_Azure_Security/SecurityMenuBlade/~/EnvironmentSettings"),
            depends_on: &[], est_monthly_usd: 15,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            // A plan the lab turned on is a setting, not an object: its record is a change.
            let still_on = ctx.journal.open_entries(&ctx.lab.lab_id)?.iter().any(|e| e.step_id == PLANS_STEP && matches!(e.change, Change::Patched { .. }));
            return Ok(Inspection::Done {
                evidence: if still_on {
                    "Not chosen in Lab options. The Defender plans an earlier run turned on are still on for the subscription and bill every server, storage account and database in it: Save cost or Dehydrate turns them off, or choose the option again to use them.".into()
                } else {
                    super::mcp::NOT_CHOSEN.into()
                },
            });
        }
        let sub = &ctx.lab.subscription_id;
        let cspm = ctx.get_opt_registered(&pricing_url(ctx, "CloudPosture")).await?;
        let vaults = ctx.get_opt_registered(&pricing_url(ctx, "KeyVaults")).await?;
        let mut changes = Vec::new();
        if tier(&cspm) != "Standard" {
            changes.push(match billable_count(ctx).await {
                // The scenario adds a server and a storage account.
                Some(n) => format!("Turn on Defender CSPM for subscription {sub}, with agentless scanning for machines: about US$5 a month for each server, storage account and database in it ({} with the scenario, so about US${} a month). Save cost and Dehydrate turn it off again", n + 2, cspm_monthly(n + 2)),
                None => format!("Turn on Defender CSPM for subscription {sub}, with agentless scanning for machines: about US$5 a month for each server, storage account and database in it. Save cost and Dehydrate turn it off again"),
            });
        }
        if tier(&vaults) != "Standard" {
            changes.push(format!("Turn on Defender for Key Vault for subscription {sub}: about US$0.25 a month for each key vault in it. Save cost and Dehydrate turn it off again"));
        }
        if !changes.is_empty() {
            return Ok(Inspection::Needed { changes });
        }
        let agentless = cspm.as_ref().and_then(|p| p.pointer("/properties/extensions")).and_then(Value::as_array).is_some_and(|list| {
            list.iter().any(|e| text(e, "/name") == "AgentlessVmScanning" && text(e, "/isEnabled").eq_ignore_ascii_case("True"))
        });
        Ok(Inspection::Done {
            evidence: if agentless {
                "Defender CSPM, with agentless scanning for machines, and Defender for Key Vault are on for the subscription.".into()
            } else {
                "Defender CSPM and Defender for Key Vault are on for the subscription. Agentless scanning for machines is off, so attack paths that start at a vulnerable server do not show: turn it on in Defender for Cloud > Environment settings > the subscription > Defender CSPM > Settings.".into()
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        super::secops::register_provider(ctx, "Microsoft.Security").await?;
        let sub = ctx.lab.subscription_id.clone();
        let mut turned = Vec::new();
        for (plan, name, body) in plans() {
            let url = pricing_url(ctx, plan);
            let current = ctx.api.get_opt(&url).await?;
            let was = tier(&current);
            if was == "Standard" {
                continue;
            }
            // Also put on the lab's list in the tenant (ledger), so Save cost
            // and Dehydrate on any computer put the tier back.
            let Some(change) = plan_change(&sub, plan, &was) else { continue };
            let entry = ctx.record_first(&change)?;
            if let Err(e) = ctx.api.call(Method::Put, &url, Some(body)).await {
                ctx.abandon(entry, &e)?;
                return Err(match e {
                    ApiError::Permission(_) => format!("Could not turn on {name}: you need Owner, Contributor or Security Admin on subscription {sub}. Choose Continue hydrating once you have it."),
                    other => format!("Could not turn on {name} ({other}). Choose Continue hydrating to try again."),
                });
            }
            turned.push(name);
        }
        Ok(match turned.as_slice() {
            [] => "Defender CSPM and Defender for Key Vault were already on for the subscription.".into(),
            [one] => format!("Turned on {one} for subscription {sub}. Attack paths show after the first agentless scan, within 24 hours."),
            _ => format!("Turned on Defender CSPM and Defender for Key Vault for subscription {sub}. Attack paths show after the first agentless scan, within 24 hours."),
        })
    }
}

// ---------------------------------------------------------------- signals

/// Defender for Endpoint's EDR detection test for Windows, as Microsoft Learn
/// gives it ("EDR detection test for verifying device's onboarding and
/// reporting services"), started detached (it keeps a hidden PowerShell
/// open) and stopped after 30 seconds. It runs through the VM's Run Command
/// action: run three times through a managed run command on a Windows 11 lab
/// VM, the test was recorded but raised no alert, while through the action
/// both forms (this one and Learn's server form) raised one at once
/// (2026-12-19).
const DETECTION_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$sense = (Get-Service -Name Sense -ErrorAction SilentlyContinue).Status
New-Item -ItemType Directory -Force -Path 'C:\test-WDATP-test' | Out-Null
$test = "-NoExit -ExecutionPolicy Bypass -WindowStyle Hidden `$ErrorActionPreference='silentlycontinue';(New-Object System.Net.WebClient).DownloadFile('http://127.0.0.1/1.exe', 'C:\\test-WDATP-test\\invoice.exe');Start-Process 'C:\\test-WDATP-test\\invoice.exe'"
$p = Start-Process -FilePath "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -ArgumentList $test -WindowStyle Hidden -PassThru
Start-Sleep -Seconds 30
if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
"SENSE=$sense"
"#;

/// Defender for Cloud's sample alert bundle for each plan that is on.
fn bundle(plan: &str) -> Option<&'static str> {
    Some(match plan.to_ascii_lowercase().as_str() {
        "virtualmachines" => "VirtualMachines",
        "keyvaults" => "KeyVaults",
        "storageaccounts" => "StorageAccounts",
        "arm" => "ResourceManager",
        "dns" => "DNS",
        "sqlservers" => "SqlServers",
        "appservices" => "AppServices",
        "containers" => "KubernetesService",
        "cosmosdbs" => "CosmosDbs",
        _ => return None,
    })
}

/// The locations Azure names when it refuses a request in one it does not
/// offer ("The supported locations are 'centralus, westeurope'."), the ones
/// in `region`'s part of the world first.
pub fn alert_locations(error: &str, region: &str) -> Vec<String> {
    if !error.contains("NoRegisteredProviderFound") && !error.contains("LocationNotAvailableForResourceType") {
        return Vec::new();
    }
    // Raw: a pattern in Azure's English answer, not words the window shows.
    const SUPPORTED: &str = r"supported locations are '";
    let Some(at) = error.find(SUPPORTED) else { return Vec::new() };
    let rest = &error[at + SUPPORTED.len()..];
    let list = rest.split('\'').next().unwrap_or_default();
    let mut found: Vec<String> = list.split(',').map(|l| l.trim().to_ascii_lowercase().replace(' ', "")).filter(|l| !l.is_empty()).collect();
    let home = area(region);
    found.sort_by_key(|l| area(l) != home);
    found
}

/// Where the Microsoft.Security provider takes sample alert requests
/// (resource type locations/alerts), as region names, the ones in
/// `region`'s part of the world first.
pub fn alert_types_locations(provider: &Value, region: &str) -> Vec<String> {
    let types = provider.get("resourceTypes").and_then(Value::as_array).cloned().unwrap_or_default();
    let Some(alerts) = types.iter().find(|t| text(t, "/resourceType").eq_ignore_ascii_case("locations/alerts")) else { return Vec::new() };
    let mut found: Vec<String> = alerts
        .get("locations")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(Value::as_str).map(|l| l.to_ascii_lowercase().replace(' ', "")).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default();
    found.dedup();
    let home = area(region);
    found.sort_by_key(|l| area(l) != home);
    found
}

/// The part of the world an Azure region is in, by its name.
fn area(region: &str) -> &'static str {
    let r = region.to_ascii_lowercase();
    if r.contains("europe") || ["uk", "france", "germany", "switzerland", "norway", "sweden", "poland", "italy", "spain"].iter().any(|p| r.starts_with(p)) {
        "europe"
    } else if r.ends_with("us") || r.contains("us2") || r.contains("us3") || ["canada", "brazil", "mexico"].iter().any(|p| r.starts_with(p)) {
        "americas"
    } else {
        "other"
    }
}

/// What Azure answered, as the window shows it and closed as a sentence, to
/// stand between the app's own sentences. An answer to a refused request is
/// the API client's wording ("PUT /… returned 400 (…): …"): left as that
/// before the advice, the advice would be cut off with it where it is shown.
pub(crate) fn said_by_azure(message: &str) -> String {
    super::closed(&super::readable_message(message))
}

/// The mark a reset leaves until it has finished, by the step it runs again.
fn reset_flag(step: &str) -> Option<&'static str> {
    match step {
        CLOUD_STEP => Some(RESET),
        super::juice_waf::STEP => Some(super::juice_waf::RESET_KEY),
        super::identity::DOMAIN_STEP => Some(super::identity::RESET),
        _ => None,
    }
}

/// Whether the last run built the cloud scenario and only the web server's
/// set-up did not run through: that run recorded a set-up without the
/// server's id, and what Azure refused at the build.
fn set_up_left(journal: &Journal, lab_id: &str) -> Result<bool, String> {
    let pending = journal.output(lab_id, findings::SERVER_KEY)?.and_then(|v| serde_json::from_str::<findings::ServerRun>(&v).ok()).is_some_and(|run| run.vm_id.is_none());
    Ok(pending && journal.output(lab_id, findings::BLOCKED_KEY)?.is_some())
}

/// Whether what `step` builds is there although the step is not Done: a
/// reset, or the web server's set-up, ran the step again and it failed, was
/// stopped, was cut off or is still running, while what it works on is
/// still on record. That is built, not "not built yet": the same reset
/// again, or Continue hydrating, finishes it. Nothing left from before Save
/// cost or Dehydrate removed the thing counts ([`forget_resets`]), so a
/// reset never builds anything behind the cost dialog's back.
pub fn still_there(journal: &Journal, lab_id: &str, step: &str) -> Result<bool, String> {
    let Some(flag) = reset_flag(step) else { return Ok(false) };
    if journal.step_state(lab_id, step)? == StepState::Done {
        return Ok(false);
    }
    let done = |other: &str| -> Result<bool, String> { Ok(journal.step_state(lab_id, other)? == StepState::Done) };
    let reset = journal.output(lab_id, flag)?.is_some();
    // The domain is made on servers another step builds; the others record what they build.
    if step == super::identity::DOMAIN_STEP {
        return Ok(reset && done(super::identity::SERVERS_STEP)?);
    }
    let open = journal.open_entries(lab_id)?;
    if !open.iter().any(|entry| entry.step_id == step) {
        return Ok(false);
    }
    Ok(match step {
        // The findings are listed at the end of a build that ran through,
        // and forgotten with the resource group (a run that finds it gone
        // or being deleted forgets them, with the reset and the set-up):
        // with them on record, a failure came after the build (the check
        // after a reset, a later read), and the scenario is there.
        CLOUD_STEP => reset || set_up_left(journal, lab_id)? || journal.output(lab_id, findings::FINDINGS_KEY)?.is_some(),
        // Front Door's host name is connected only once everything behind
        // it was built, and that holds only for the Front Door on record: a
        // host-name step left Done from one that is gone says nothing.
        _ => reset || (open.iter().any(|entry| entry.step_id == super::juice_waf::HOME_STEP) && done(super::juice_waf::DOMAIN_STEP)?),
    })
}

/// Whether a reset of `step` was asked for and did not finish: it failed,
/// was stopped or was cut off. One that is still running has not ended yet.
pub fn reset_unfinished(journal: &Journal, lab_id: &str, step: &str) -> Result<bool, String> {
    let Some(flag) = reset_flag(step) else { return Ok(false) };
    Ok(journal.output(lab_id, flag)?.is_some() && journal.step_state(lab_id, step)? != StepState::Running && still_there(journal, lab_id, step)?)
}

/// Whether the cloud scenario is built and only the web server's set-up
/// did not run through: Continue hydrating runs the set-up alone.
pub fn set_up_unfinished(journal: &Journal, lab_id: &str) -> Result<bool, String> {
    Ok(journal.output(lab_id, RESET)?.is_none() && journal.step_state(lab_id, CLOUD_STEP)? != StepState::Running && set_up_left(journal, lab_id)? && still_there(journal, lab_id, CLOUD_STEP)?)
}

/// Once Save cost or Dehydrate removed what a reset works on, a reset that
/// was asked for and never finished is history too: the next Hydrate
/// builds the thing new, as it starts. (The domain's is forgotten with its
/// servers, `identity::forget`.)
pub fn forget_resets(journal: &Journal, lab_id: &str) -> Result<(), String> {
    let open = journal.open_entries(lab_id)?;
    for step in [CLOUD_STEP, super::juice_waf::STEP] {
        if let (Some(flag), false) = (reset_flag(step), open.iter().any(|entry| entry.step_id == step)) {
            journal.delete_output(lab_id, flag)?;
        }
    }
    Ok(())
}

/// Once Save cost or a Dehydrate removed the scenario or the lab VM, the
/// signals sent to them are history: the next Hydrate sends a new set to
/// what it builds again.
pub fn forget_signals(journal: &Journal, lab_id: &str) -> Result<(), String> {
    let gone = |step: &str| -> Result<bool, String> { Ok(journal.step_state(lab_id, step)? != StepState::Done) };
    if gone(CLOUD_STEP)? {
        // Also a set that was cut short, whose step is not done.
        journal.delete_output(lab_id, SENT_SO_FAR)?;
    }
    // A set sent before 1.0.29 named no kinds; it ran the detection test when there was a VM.
    let tested_vm = journal.output(lab_id, SIGNAL_KINDS)?.is_none_or(|kinds| kinds.split(',').any(|k| k == "endpoint"));
    if journal.step_state(lab_id, SIGNALS_STEP)? == StepState::Done && (gone(CLOUD_STEP)? || (tested_vm && gone("session-host")?)) {
        forget_signal_set(journal, lab_id)?;
        journal.set_step(lab_id, SIGNALS_STEP, StepState::Pending, "Sent again once the scenario is built again.")?;
    }
    Ok(())
}

/// Forgets everything the app recorded about the last set of signals, so
/// nothing describes a set that is history: once what the set was sent to
/// is gone.
pub fn forget_signal_set(journal: &Journal, lab_id: &str) -> Result<(), String> {
    for key in [SIGNALS_AT, SIGNALS_SENT, SIGNALS_PROBLEMS, SIGNAL_KINDS, SEND_AGAIN, SENT_SO_FAR, scenario_phish::PHISH_TO, scenario_phish::PHISH_SUBJECT_KEY, scenario_phish::PHISH_AT] {
        journal.delete_output(lab_id, key)?;
    }
    Ok(())
}

pub struct ScenarioSignals;

/// The signals of one set that went out.
#[derive(Default, Serialize, Deserialize)]
struct SignalSet {
    /// When the first one went, as the pages show it: alerts are looked for
    /// from then on.
    at: String,
    /// The kind (none for a test that raises no alert) and what to say about it.
    sent: Vec<(String, String)>,
}

impl SignalSet {
    /// What a run that was cut short sent already.
    fn under_way(ctx: &StepCtx<'_>) -> Result<Self, String> {
        Ok(ctx.output(SENT_SO_FAR)?.and_then(|kept| serde_json::from_str(&kept).ok()).unwrap_or_default())
    }

    fn has(&self, kind: &str) -> bool {
        self.sent.iter().any(|(k, _)| k == kind)
    }

    fn went(&mut self, ctx: &StepCtx<'_>, kind: &str, said: String) -> Result<(), String> {
        if self.sent.is_empty() {
            self.at = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        }
        self.sent.push((kind.to_owned(), said));
        ctx.set_output(SENT_SO_FAR, &json!(self).to_string())
    }
}

/// How long Defender must have heard from the lab VM before its detection test.
const HEARD_FOR_MINUTES: i64 = 10;
/// How long the step waits for that: a rebuilt VM first reported about 15
/// minutes after it started (seen 2026-12-19).
const HEARD_WAIT_MINUTES: u32 = 30;

impl ScenarioSignals {
    /// Asks Defender for Cloud for sample alerts of the plans that are on,
    /// and Storage (the scenario's account has it on by itself).
    async fn sample_alerts(ctx: &StepCtx<'_>) -> Result<Vec<String>, String> {
        let sub = &ctx.lab.subscription_id;
        let pricings = ctx.api.list(&format!("{ARM}/subscriptions/{sub}/providers/Microsoft.Security/pricings?{PRICING_API}")).await?;
        let mut bundles: Vec<String> = pricings
            .iter()
            .filter(|p| text(p, "/properties/pricingTier") == "Standard")
            .filter_map(|p| bundle(&text(p, "/name")))
            .map(str::to_owned)
            .collect();
        if !bundles.iter().any(|b| b == "StorageAccounts") {
            bundles.push("StorageAccounts".into());
        }
        bundles.sort();
        let homes = ctx.api.list(&format!("{ARM}/subscriptions/{sub}/providers/Microsoft.Security/locations?api-version=2015-06-01-preview")).await?;
        let mut queue: Vec<String> = homes.iter().map(|l| text(l, "/name")).filter(|n| !n.is_empty()).collect();
        if queue.is_empty() {
            return Err("Defender for Cloud gave no home location for this subscription.".into());
        }
        // Azure says where it takes sample alert requests (seen 2026-12-19:
        // only centralus and westeurope, while the home location was
        // westcentralus). Asked there first, nearest first; the home location
        // stays as the last resort, and an unreadable answer changes nothing.
        if let Ok(provider) = ctx.api.get(&format!("{ARM}/subscriptions/{sub}/providers/Microsoft.Security?api-version=2021-04-01")).await {
            let taken = alert_types_locations(&provider, &ctx.lab.options.region);
            if !taken.is_empty() {
                queue.retain(|l| !taken.contains(l));
                queue.splice(0..0, taken);
            }
        }
        // The location that took it last time goes first, so a demo's new set
        // does not ask the home location again only to be refused.
        if let Some(took) = ctx.output(ALERT_LOCATION)?.filter(|l| !l.is_empty()) {
            queue.retain(|l| *l != took);
            queue.insert(0, took);
        }
        let body = json!({ "properties": { "kind": "Bundles", "bundles": bundles } });
        let mut tried: Vec<String> = Vec::new();
        while !queue.is_empty() {
            let location = queue.remove(0);
            if tried.contains(&location) {
                continue;
            }
            tried.push(location.clone());
            let url = format!("{ARM}/subscriptions/{sub}/providers/Microsoft.Security/locations/{location}/alerts/default/simulate?api-version=2022-01-01");
            match ctx.api.call(Method::Post, &url, Some(body.clone())).await {
                Ok(_) => {
                    ctx.set_output(ALERT_LOCATION, &location)?;
                    return Ok(bundles);
                }
                Err(e) => {
                    // The home location may not take the request (seen 2026-12-18:
                    // westcentralus, when Azure takes it only in centralus and
                    // westeurope): try the ones Azure names, nearest first.
                    let others = alert_locations(&e.to_string(), &ctx.lab.options.region);
                    let fresh: Vec<String> = others.into_iter().filter(|l| !tried.contains(l)).collect();
                    if fresh.is_empty() {
                        return Err(e.to_string());
                    }
                    ctx.note(format!("Defender for Cloud does not take sample alert requests in {location}; asking in {} instead.", fresh[0]));
                    queue = fresh;
                }
            }
        }
        Err("Defender for Cloud took the request for sample alerts in none of its locations.".into())
    }

    /// When Defender first heard from the lab's current VM: Ok(None) when the
    /// lab app may not ask (the test then runs as before), Ok(Some(None))
    /// when it has not heard from it yet.
    async fn first_heard(ctx: &StepCtx<'_>) -> Result<Option<Option<chrono::DateTime<chrono::Utc>>>, String> {
        let vms = super::hunting::LabVms::of(ctx.journal, &ctx.lab.lab_id)?;
        let query = super::hunting::first_heard_query(&vms);
        match ctx.api.call(Method::Post, &format!("{}/v1.0/security/runHuntingQuery", crate::api::GRAPH), Some(json!({ "Query": query }))).await {
            Ok(result) => Ok(Some(
                result
                    .pointer("/results/0/First")
                    .and_then(Value::as_str)
                    .and_then(|first| chrono::DateTime::parse_from_rfc3339(first).ok())
                    .map(|first| first.with_timezone(&chrono::Utc)),
            )),
            Err(ApiError::Permission(_)) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Waits, up to HEARD_WAIT_MINUTES, until Defender has heard from the VM
    /// for HEARD_FOR_MINUTES: a test run before then is not recorded and
    /// raises no alert. False when it has not by then.
    async fn wait_until_heard(ctx: &StepCtx<'_>, vm: &str) -> Result<bool, String> {
        for minute in 0..=HEARD_WAIT_MINUTES {
            match Self::first_heard(ctx).await {
                Ok(None) => return Ok(true),
                Ok(Some(Some(first))) if chrono::Utc::now().signed_duration_since(first) >= chrono::Duration::minutes(HEARD_FOR_MINUTES) => return Ok(true),
                Ok(Some(_)) => {}
                Err(e) if super::stop::is_stopped(&e) => return Err(e),
                // Hunting did not answer: the test runs as before.
                Err(_) => return Ok(true),
            }
            if minute == HEARD_WAIT_MINUTES {
                break;
            }
            if minute == 0 {
                ctx.note(format!("Waiting for Defender to hear from {vm} before its detection test: a test run earlier is not recorded. A new VM reports within about 30 minutes."));
            }
            super::stop::pause(&ctx.lab.lab_id, super::POLL * 6).await?;
        }
        Ok(false)
    }

    /// Runs the detection test on the lab VM; true when its Defender sensor runs.
    async fn endpoint_test(ctx: &StepCtx<'_>, vm: &str) -> Result<bool, String> {
        super::vm_agents::VmAgents::ensure_running(ctx, vm, format!("The lab VM {vm} is stopped. Starting it for the detection test; it shuts down again at the lab's daily shutdown time.")).await?;
        let output = super::vm_agents::VmAgents::run_action_on_vm(ctx, vm, "The detection test", DETECTION_SCRIPT, Duration::from_secs(120), "Choose Send the signals again on Perception scenarios to try again.").await?;
        Ok(output.lines().any(|l| l.trim().eq_ignore_ascii_case("SENSE=Running")))
    }
}

#[async_trait]
impl Step for ScenarioSignals {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: SIGNALS_STEP, stage: "Perception scenarios", title: "Send signals for Perception to work on",
            why: "Perception's triage and investigation playbooks start from an alert. This runs Microsoft's own Defender for Endpoint detection test on the lab VM, which raises a real alert and incident in about 10 minutes, asks Defender for Cloud for its sample alerts, and mails you a harmless test phish: report it in Outlook and Defender for Office raises the alert its phishing triage works on. Nothing harmful runs: the test only starts PowerShell the way an attacker would, and the phish's link opens example.com. Hydrate sends them once; Send the signals again on Perception scenarios sends a new set for each demo.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: DETECTION_TEST,
            portal_url: Some("https://security.microsoft.com/alerts"),
            depends_on: &[CLOUD_STEP, PLANS_STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return Ok(Inspection::Done { evidence: super::mcp::NOT_CHOSEN.into() });
        }
        if let Some(at) = ctx.output(SIGNALS_AT)?.filter(|_| ctx.output(SEND_AGAIN).ok().flatten().is_none()) {
            let sent = ctx.output(SIGNALS_SENT)?.unwrap_or_default();
            // That set's problems are history: named, not repeated as if they just happened.
            let partly = ctx.output(SIGNALS_PROBLEMS)?.is_some_and(|p| !p.is_empty());
            let problems = if partly { "Part of that set did not go out: Perception scenarios says what and why." } else { "" };
            let again = "To send a new set for a demo, choose Send the signals again on Perception scenarios.";
            let evidence = [format!("Signals last sent on {at}."), sent, problems.to_owned(), again.to_owned()];
            return Ok(Inspection::Done { evidence: evidence.iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ") });
        }
        let mut changes = Vec::new();
        if ctx.lab.options.include_vm {
            changes.push(format!("Run Defender for Endpoint's detection test on the lab VM {}: an alert and an incident appear in the Defender portal in about 10 minutes (the VM is started if it is stopped)", ctx.vm_name()?));
        }
        changes.push("Ask Defender for Cloud for its sample alerts, for Storage and the other plans that are on".into());
        changes.push(format!(
            "Mail a harmless test phish to {}: report it in Outlook (Report > Report phishing) and Defender for Office raises the alert \"{}\"",
            ctx.lab.operator_upn,
            scenario_phish::ALERT
        ));
        Ok(Inspection::Needed { changes })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let mut set = SignalSet::under_way(ctx)?;
        let mut notes: Vec<String> = Vec::new();
        match if set.has("cloud") { Ok(None) } else { Self::sample_alerts(ctx).await.map(Some) } {
            Ok(None) => {}
            Ok(Some(bundles)) => set.went(ctx, "cloud", format!("Asked Defender for Cloud for sample alerts ({}).", bundles.join(", ")))?,
            Err(e) if super::stop::is_stopped(&e) => return Err(e),
            Err(e) => notes.push(["Defender for Cloud did not take the request for sample alerts.".to_owned(), summarize_error(&e)].join(" ")),
        }
        match if set.has("phish") { Ok(None) } else { scenario_phish::send(ctx).await.map(Some) } {
            Ok(None) => {}
            Ok(Some(sentence)) => set.went(ctx, "phish", sentence)?,
            Err(e) if super::stop::is_stopped(&e) => return Err(e),
            Err(e) => notes.push(["The test phish was not sent.".to_owned(), summarize_error(&e)].join(" ")),
        }
        // Last: it may wait for Defender to hear from a new VM, and the
        // other signals need not wait for it.
        let vm_built = ctx.lab.options.include_vm && ctx.journal.step_state(&ctx.lab.lab_id, "session-host")? == StepState::Done;
        if vm_built {
            let vm = ctx.vm_name()?;
            if Self::wait_until_heard(ctx, &vm).await? {
                match Self::endpoint_test(ctx, &vm).await {
                    Ok(running) => {
                        set.went(ctx, if running { "endpoint" } else { "" }, format!("Ran Defender for Endpoint's detection test on {vm}."))?;
                        if !running {
                            notes.push(format!("The Defender for Endpoint sensor is not running on {vm} yet, so this test raises no alert until the VM is onboarded (step 'Onboard the VM to Defender with an Intune EDR policy'); then send the signals again."));
                        }
                    }
                    Err(e) if super::stop::is_stopped(&e) => return Err(e),
                    Err(e) => notes.push([format!("The detection test did not run on {vm}."), summarize_error(&e)].join(" ")),
                }
            } else {
                notes.push(format!("Defender has not heard from {vm} yet, so its detection test waits: a test run before then raises no alert. Choose Send the signals again on Perception scenarios in a while."));
            }
        } else if ctx.lab.options.include_vm {
            notes.push("The lab VM is not built yet, so the detection test waits: once it is built, send the signals again.".into());
        }
        if set.sent.is_empty() {
            notes.push("Choose Continue hydrating to try again.".into());
            return Err(notes.join(" "));
        }
        // Whole sentences, so the window can translate each one.
        let went = set.sent.iter().map(|(_, said)| said.as_str()).collect::<Vec<_>>().join(" ");
        let kinds: Vec<&str> = set.sent.iter().map(|(kind, _)| kind.as_str()).filter(|kind| !kind.is_empty()).collect();
        let problems = notes.join(" ");
        ctx.set_output(SIGNALS_SENT, &went)?;
        ctx.set_output(SIGNAL_KINDS, &kinds.join(","))?;
        if problems.is_empty() {
            ctx.journal.delete_output(&ctx.lab.lab_id, SIGNALS_PROBLEMS)?;
        } else {
            ctx.set_output(SIGNALS_PROBLEMS, &problems)?;
        }
        ctx.set_output(SIGNALS_AT, &set.at)?;
        ctx.journal.delete_output(&ctx.lab.lab_id, SEND_AGAIN)?;
        ctx.journal.delete_output(&ctx.lab.lab_id, SENT_SO_FAR)?;
        Ok(if problems.is_empty() {
            [went.as_str(), "Alerts appear in the Defender portal in about 10 minutes."].join(" ")
        } else {
            ["Partly sent.", went.as_str(), problems.as_str(), "Alerts from what was sent appear in the Defender portal in about 10 minutes."].join(" ")
        })
    }
}

// ---------------------------------------------------------------- the playbook list

// The playbooks' names in the Defender portal.
pub const TRIAGE: &str = "Triage alert";
pub const INVESTIGATE: &str = "Investigate attack";
pub const PROTECT_THREAT: &str = "Protect against a threat";
pub const DETECT_EMERGING: &str = "Detect emerging threats";
pub const EXTRACT_TI: &str = "Extract threat intelligence";
pub const ATTACK_PATHS: &str = "Identify attack paths";
pub const POSTURE: &str = "Plan for posture remediation";
pub const EXPOSURES: &str = "Reduce exposures risk";
pub const PHISHING_RISK: &str = "Reduce credential phishing risk";
pub const IDENTITY_PATHS: &str = "Close identity attack paths used in your environment";
pub const ASSESS_IDENTITY: &str = "Assess identity risks";
pub const WEB_PEN_TEST: &str = "Run web pen test";
pub const PROTECT_WEB: &str = "Protect web app";

/// Which part of the lab gives a playbook its input (`Playbook::source`).
pub mod source {
    /// The cloud scenario's resources and their findings.
    pub const SCENARIO: &str = "scenario";
    /// The test alerts each set of signals raises.
    pub const SIGNALS: &str = "signals";
    /// The lab's admin personas.
    pub const PERSONAS: &str = "personas";
    /// Juice Shop at your host name.
    pub const JUICE: &str = "juice";
    /// Microsoft's threat intelligence articles: nothing to build.
    pub const THREAT_INTELLIGENCE: &str = "threat-intelligence";
    /// The lab's Active Directory, watched by Defender for Identity.
    pub const IDENTITY: &str = "identity";
    /// Needs something this lab does not build.
    pub const NONE: &str = "none";
}

/// Each playbook's agents (Microsoft Learn, December 2026) and what in the
/// lab gives it its input.
pub const PLAYBOOK_AGENTS: &[(&str, &[&str], &str)] = &[
    (TRIAGE, &["Triage Agent"], source::SIGNALS),
    (INVESTIGATE, &["Attack Investigation Agent"], source::SIGNALS),
    (PROTECT_THREAT, &["Threat Intelligence Agent", "Recon Agent", "Posture Prioritization Agent", "Detection Authoring Agent"], source::THREAT_INTELLIGENCE),
    (DETECT_EMERGING, &["Threat Intelligence Agent", "Detection Authoring Agent"], source::THREAT_INTELLIGENCE),
    (EXTRACT_TI, &["Threat Intelligence Agent"], source::THREAT_INTELLIGENCE),
    (ATTACK_PATHS, &["Recon Agent"], source::SCENARIO),
    (POSTURE, &["Posture Prioritization Agent"], source::SCENARIO),
    (EXPOSURES, &["Risk Reduction Agent"], source::SCENARIO),
    (PHISHING_RISK, &["Identity Risk Reduction Agent"], source::PERSONAS),
    (IDENTITY_PATHS, &["Identity Risk Reduction Agent"], source::IDENTITY),
    (ASSESS_IDENTITY, &["Recon Agent"], source::SCENARIO),
    (WEB_PEN_TEST, &["Web App Pen Test Agent"], source::JUICE),
    (PROTECT_WEB, &["Web App Pen Test Agent", "Web App Risk Reduction Agent"], source::JUICE),
];

/// One of Perception's playbooks, with what this lab gives it.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Playbook {
    /// The playbook's name in the Defender portal.
    pub name: &'static str,
    /// The Perception agents it runs.
    pub agents: &'static [&'static str],
    /// Each agent's Perception team (red, blue or green), in the same order.
    pub teams: Vec<&'static str>,
    /// Which part of the lab gives it its input (`source`).
    pub source: &'static str,
    /// What the playbook asks for when you run it.
    pub input: &'static str,
    /// ready, waiting, partly or unavailable.
    pub state: &'static str,
    /// What to choose or paste, when the lab has it.
    pub value: String,
    /// What to pick, or what is still missing, in whole sentences.
    pub how: String,
}

/// Juice Shop behind Azure Front Door's WAF (`juice_waf`).
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WafView {
    /// The last Reset WAF did not finish ([`reset_unfinished`]).
    pub reset_unfinished: bool,
    /// The host name Perception tests, such as juice-waf.contoso.com.
    pub host: String,
    /// The WAF policy Perception's agent changes.
    pub policy: &'static str,
    /// Its resource group, for the portal link.
    pub resource_group: &'static str,
    /// Standard or Premium.
    pub tier: String,
}

/// A resource the cloud scenario made.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioResource {
    /// web-server, identity, vault or storage (`scenario_findings::WEB_SERVER`, ...).
    pub kind: &'static str,
    pub name: String,
    /// The web server's public address; empty for the others.
    pub address: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioView {
    pub chosen: bool,
    /// The last Reset the scenario did not finish ([`reset_unfinished`]).
    pub reset_unfinished: bool,
    /// The scenario is built, but the web server's set-up did not run
    /// through ([`set_up_unfinished`]).
    pub set_up_unfinished: bool,
    pub resource_group: String,
    /// What the cloud scenario made, once it is built.
    pub resources: Vec<ScenarioResource>,
    /// Whether Defender for Cloud's plans for the scenario are on.
    pub defender_plans: bool,
    /// endpoint, cloud and phish: what the last set sent.
    pub signal_kinds: Vec<String>,
    pub signals_at: Option<String>,
    pub signals: Option<String>,
    /// What did not go in the last set and why, in whole sentences.
    pub signal_problems: Option<String>,
    pub playbooks: Vec<Playbook>,
    /// Juice Shop behind Azure WAF, once its host name serves it; None when
    /// the option is off or not built yet.
    pub waf: Option<WafView>,
    /// What the cloud scenario set up wrong, as the last run saw it.
    pub findings: Vec<FindingView>,
    /// Queries to paste into Defender advanced hunting to see the signals arrive.
    pub queries: Vec<super::hunting::HuntingQuery>,
    /// The lab's Active Directory and Defender for Identity; None when that
    /// Lab option is off.
    pub identity: Option<super::identity::IdentityView>,
}

/// The tenant's 13 playbooks, as read in the Defender portal on 2026-12-18,
/// with what this lab gives each one. Reads only what the app recorded, so
/// it needs no sign-in.
pub fn view(journal: &Journal, lab_id: &str, subscription_id: &str, options: &LabOptions) -> Result<ScenarioView, String> {
    let done = |step: &str| -> Result<bool, String> { Ok(journal.step_state(lab_id, step)? == StepState::Done) };
    let output = |key: &str| journal.output(lab_id, key);
    let chosen = options.perception_scenarios;
    let perception = done("perception-ready")?;
    // A reset or a set-up that did not finish leaves the step not Done; the scenario is still there.
    let cloud_reset = chosen && reset_unfinished(journal, lab_id, CLOUD_STEP)?;
    let cloud_set_up = chosen && set_up_unfinished(journal, lab_id)?;
    let cloud = chosen && (done(CLOUD_STEP)? || still_there(journal, lab_id, CLOUD_STEP)?);
    let plans = chosen && done(PLANS_STEP)?;
    let signals_at = if chosen { output(SIGNALS_AT)? } else { None };
    let host = super::juice::host_name(options).unwrap_or_default();
    let web = done("juice-domain")? && !host.is_empty();
    let waf_host = super::juice_waf::host_name(options).filter(|_| options.juice_waf && options.juice_shop).unwrap_or_default();
    // Front Door and the second Juice Shop are there and the host name is connected:
    // after Save cost removed them, the panel and its Reset WAF go too.
    let waf_reset = reset_unfinished(journal, lab_id, super::juice_waf::STEP)?;
    let waf_built = !waf_host.is_empty() && done(super::juice_waf::DOMAIN_STEP)? && (super::plan::has_built(journal, lab_id, super::juice_waf::STEP)? || still_there(journal, lab_id, super::juice_waf::STEP)?);
    let identity = identity_name(lab_id);
    let rg = rg_name(lab_id);
    let vm = output("vmName")?.unwrap_or_else(|| super::default_vm_name(lab_id));
    // What the last set gave Perception; a set sent before 1.0.29 named no kinds.
    let kinds = output(SIGNAL_KINDS)?.unwrap_or_else(|| KINDS_BEFORE_1029.into());
    let sent = |kind: &str| kinds.split(',').any(|k| k == kind);
    // A set where nothing that raises an alert went out gives the playbooks nothing.
    let signals = signals_at.is_some() && !kinds.is_empty();
    let phish = match (output(scenario_phish::PHISH_TO)?, output(scenario_phish::PHISH_SUBJECT_KEY)?) {
        (Some(to), Some(subject)) if sent("phish") => Some(scenario_phish::how(&to, &subject)),
        _ => None,
    };
    let choose = match (phish.is_some(), sent("endpoint"), sent("cloud")) {
        (true, true, true) => format!("Choose that alert, the one Defender raised on {vm} after the detection test, or a sample alert from Defender for Cloud."),
        (true, true, false) => format!("Choose that alert, or the one Defender raised on {vm} after the detection test."),
        (true, false, true) => "Choose that alert, or a sample alert from Defender for Cloud.".to_owned(),
        (true, false, false) => "Choose that alert.".to_owned(),
        (false, true, false) => format!("Choose the alert Defender raised on {vm} after the detection test."),
        (false, false, true) => "Choose a sample alert from Defender for Cloud.".to_owned(),
        (false, _, _) => format!("Choose the alert Defender raised on {vm} after the detection test, or a sample alert from Defender for Cloud."),
    };
    // The lab's Active Directory (its own Lab option): its signals raise
    // Defender for Identity's alerts once its sensor runs.
    let ad = if options.identity { Some(super::identity::view(journal, lab_id)?) } else { None };
    let ad_watched = ad.as_ref().is_some_and(|a| a.watched);
    let ad_signals = ad.as_ref().is_some_and(|a| a.watched && a.signals_at.is_some());
    let domain = ad.as_ref().map(|a| a.domain.clone()).unwrap_or_default();
    let member = ad.as_ref().map(|a| a.member_server.clone()).unwrap_or_default();
    let ad_timing = "With Recommended test mode on in Defender for Identity's settings, its alerts come within minutes; otherwise many wait for a learning period of up to 4 weeks.";
    let ad_waits = "Waits for Active Directory and Defender for Identity on Hydrate: once its sensor runs, Hydrate sends the Active Directory signals.";
    let ad_alert = if signals {
        format!("Or choose an alert Defender for Identity raised about domain {domain} after the Active Directory signals.")
    } else {
        format!("Choose an alert Defender for Identity raised about domain {domain} after the Active Directory signals.")
    };
    let perception_alert = if signals { vec![phish.clone().unwrap_or_default(), choose] } else { vec![] };
    let ad_lines = if ad_signals { vec![ad_alert, ad_timing.to_owned()] } else { vec![] };
    let triage = perception_alert
        .into_iter()
        .chain(ad_lines)
        .chain(["The Triage Agent may be set to pick up only some kinds of alert by itself, so run this playbook on the alert yourself.".to_owned()])
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let perception_incident = if sent("endpoint") {
        format!("Choose the incident Defender made from the test alert on {vm}.")
    } else if phish.is_some() {
        "Choose the incident Defender makes from the test phish once you report it.".to_owned()
    } else {
        "Choose an incident Defender made from one of the sample alerts.".to_owned()
    };
    let incident = match (signals, ad_signals) {
        (true, true) => format!("{perception_incident} Or choose the incident Defender made from an alert Defender for Identity raised about domain {domain}."),
        (false, true) => format!("Choose the incident Defender made from an alert Defender for Identity raised about domain {domain}. {ad_timing}"),
        _ => perception_incident,
    };

    // What the scenario still shows: a policy of the organization can close
    // a finding soon after the build (seen 2026-12-19: the subscription's
    // governance app removed the SSH rule half an hour after it was made).
    let findings = if cloud { findings::kept(journal, lab_id)? } else { Vec::new() };
    let still = |finding: Finding| findings.is_empty() || findings.iter().any(|f| f.id == finding.id() && f.state == FindingState::Present);
    let ssh_open = still(Finding::SshOpen);
    let attack_paths = if ssh_open {
        format!("Defender CSPM finds paths from the web server in {rg}, open to the internet with a critically vulnerable library, to the key vault and storage account its identity reaches. It needs the first agentless scan, which runs once a day: allow up to 24 hours after Hydrate.")
    } else {
        format!("The web server in {rg} no longer has SSH open to the internet (its finding shows as fixed or blocked: a policy of your organization can close it soon after Hydrate), so Defender CSPM may find no path from the internet to the key vault and storage account its identity reaches. Its other findings still count.")
    };
    // Whole sentences, so the window can translate each one.
    let exposures = match (ssh_open, still(Finding::StorageHttp)) {
        (true, true) => format!("Choose recommendations about the resources in {rg}, such as the open SSH port or the storage account that accepts plain HTTP."),
        (true, false) => format!("Choose recommendations about the resources in {rg}, such as the open SSH port."),
        (false, true) => format!("Choose recommendations about the resources in {rg}, such as the storage account that accepts plain HTTP."),
        (false, false) => format!("Choose recommendations about the resources in {rg} that the scenario's findings list as present."),
    };

    let need_option = "Turn on Perception scenarios in Lab options, then choose Continue hydrating.";
    let need_signals = if signals_at.is_some() {
        "Nothing in the last set raises an alert (see what did not go out above): fix that, then choose Send the signals again."
    } else {
        "Hydrate sends the signals once the scenario is built; then choose Send the signals again for each demo."
    };
    let pick = |ok: bool, ready: String, waiting: &str| -> (&'static str, String) {
        if ok { ("ready", ready) } else { ("waiting", if chosen { waiting.to_owned() } else { need_option.to_owned() }) }
    };
    // Playbooks either part feeds: the Perception scenario's text first, then
    // the Active Directory's; while neither is ready, what each waits for.
    let either = |scenario: Option<String>, identity: Option<String>, waiting: &str| -> (&'static str, String) {
        match (scenario, identity) {
            (Some(a), Some(b)) => ("ready", format!("{a} {b}")),
            (Some(a), None) | (None, Some(a)) => ("ready", a),
            (None, None) if chosen => ("waiting", waiting.to_owned()),
            (None, None) if ad.is_some() => ("waiting", ad_waits.to_owned()),
            (None, None) => ("waiting", need_option.to_owned()),
        }
    };
    let mut list = Vec::new();
    let mut add = |name: &'static str, input: &'static str, (state, how): (&'static str, String), value: String| {
        let (agents, source) = PLAYBOOK_AGENTS.iter().find(|(n, _, _)| *n == name).map(|(_, a, s)| (*a, *s)).unwrap_or((&[], source::NONE));
        let teams = agents.iter().map(|agent| super::perception::agent_team(agent).unwrap_or("")).collect();
        list.push(Playbook { name, agents, teams, source, input, state, value, how });
    };
    let any_signals = signals || ad_signals;
    add(TRIAGE, "An alert", either(any_signals.then_some(triage), None, need_signals), String::new());
    add(INVESTIGATE, "An incident or alert", either(any_signals.then_some(incident), None, need_signals), String::new());
    let article = || ("ready", "Choose any recent article under Threat intelligence > Threat analytics; the lab needs nothing more.".to_owned());
    add(PROTECT_THREAT, "A threat intelligence article", article(), String::new());
    add(DETECT_EMERGING, "A threat intelligence article", article(), String::new());
    add(EXTRACT_TI, "A threat intelligence article", article(), String::new());
    add(
        ATTACK_PATHS,
        "An Azure subscription",
        match pick(cloud && plans, attack_paths, "Waits for the cloud scenario and the Defender for Cloud plans on Hydrate.") {
            // Its main path starts at the open SSH port.
            ("ready", how) if !ssh_open => ("partly", how),
            other => other,
        },
        subscription_id.to_owned(),
    );
    add(
        POSTURE,
        "Nothing to choose",
        either(
            cloud.then(|| format!("Defender for Cloud lists the scenario's misconfigurations in {rg} as recommendations within a few hours.")),
            ad_watched.then(|| format!("Defender for Identity lists the weak spots of domain {domain}, such as an admin whose password never expires, as recommendations once it has assessed the domain (allow up to a day after its sensor runs).")),
            "Waits for the cloud scenario on Hydrate.",
        ),
        String::new(),
    );
    add(
        EXPOSURES,
        "Exposure recommendations",
        either(
            cloud.then_some(exposures),
            ad_watched.then(|| if cloud {
                format!("Or choose recommendations about domain {domain}, such as member server {member} trusted for unconstrained delegation.")
            } else {
                format!("Choose recommendations about domain {domain}, such as member server {member} trusted for unconstrained delegation.")
            }),
            "Waits for the cloud scenario on Hydrate.",
        ),
        String::new(),
    );
    add(
        PHISHING_RISK,
        "Nothing to choose",
        if done("personas")? { ("ready", "The lab's admin personas hold admin roles and sign in with an access pass, not with phishing-resistant sign-in, so the playbook has findings.".to_owned()) } else { ("waiting", "Waits for the lab personas on Hydrate.".to_owned()) },
        String::new(),
    );
    let identity_paths = match &ad {
        Some(a) if a.watched => (
            "ready",
            format!("Defender for Identity watches domain {} on domain controller {}. The domain has weak spots set up on purpose for this playbook: an admin whose password never expires, an admin who never signs in, an admin service account with a service principal name, and member server {} trusted for unconstrained delegation. Allow up to a day after the sensor runs for Defender to map the paths through them.", a.domain, a.domain_controller, a.member_server),
        ),
        Some(_) => ("waiting", "Waits for Active Directory and Defender for Identity on Hydrate (Watch the domain with Defender for Identity).".to_owned()),
        None => ("waiting", format!("Turn on Active Directory and Defender for Identity in Lab options (about US${} a month): it builds a domain watched by Defender for Identity.", super::identity::MONTHLY_USD)),
    };
    add(IDENTITY_PATHS, "Nothing to choose", identity_paths, String::new());
    add(
        ASSESS_IDENTITY,
        "A subscription and a managed identity",
        pick(cloud, format!("Choose managed identity {identity}: Contributor on {rg}, able to read the key vault's secret and write to the storage account, more than a web server needs."), "Waits for the cloud scenario on Hydrate."),
        if cloud { format!("{subscription_id} / {identity}") } else { String::new() },
    );
    let juice = if options.juice_shop { "Waits for Juice Shop's domain on Hydrate (Add Juice Shop's DNS records at your DNS provider)." } else { "Turn on Juice Shop with your own domain in Lab options." };
    add(
        WEB_PEN_TEST,
        "A target domain",
        if web { ("ready", "Juice Shop runs at this address; Perception tests it once you verify it under Approved targets.".to_owned()) } else { ("waiting", juice.to_owned()) },
        if web { host.clone() } else { String::new() },
    );
    let protect = if waf_built {
        ("ready", format!("Juice Shop behind Azure Front Door's WAF runs at this address. Perception tests it once you verify it under Approved targets; its Web App Risk Reduction Agent may change WAF policy {}, which starts in Detection mode with no custom rules. Reset WAF puts the policy back as it started.", super::juice_waf::POLICY))
    } else if !waf_host.is_empty() {
        ("waiting", format!("Waits for Juice Shop behind Azure WAF on Hydrate (Wait for Front Door's certificate for {waf_host})."))
    } else if web {
        ("partly", "The pen test part runs on Juice Shop. The part that changes WAF rules needs Juice Shop behind Azure WAF: turn it on in Lab options (Azure Front Door, about US$35 a month for Standard).".to_owned())
    } else {
        ("waiting", juice.to_owned())
    };
    add(PROTECT_WEB, "A target domain", protect, if waf_built { waf_host.clone() } else if web { host } else { String::new() });
    if !perception {
        for item in list.iter_mut().filter(|p| p.state != "unavailable") {
            item.state = "waiting";
            item.how = "Perception is not set up in this tenant yet: finish the Perception steps on Hydrate first.".into();
        }
    }
    let vms = if options.include_vm { Some(super::hunting::LabVms::of(journal, lab_id)?) } else { None };
    let queries = if chosen { super::hunting::for_step(SIGNALS_STEP, vms.as_ref()) } else { Vec::new() };
    // Only the set the app still counts as sent: a forgotten one is history.
    let (signals, signal_problems) = if signals_at.is_some() { (output(SIGNALS_SENT)?, output(SIGNALS_PROBLEMS)?) } else { (None, None) };
    let resources = if cloud {
        let named = |kind: &'static str, name: Option<String>, address: Option<String>| name.map(|name| ScenarioResource { kind, name, address: address.unwrap_or_default() });
        [
            named(findings::WEB_SERVER, Some(vm_name(lab_id)), output(IP_KEY)?),
            named(findings::IDENTITY, Some(identity.clone()), None),
            named(findings::VAULT, output(VAULT_KEY)?, None),
            named(findings::STORAGE, output(STORAGE_KEY)?, None),
        ]
        .into_iter()
        .flatten()
        .collect()
    } else {
        Vec::new()
    };
    let signal_kinds = if signals_at.is_some() { kinds.split(',').filter(|k| !k.is_empty()).map(str::to_owned).collect() } else { Vec::new() };
    let waf = waf_built.then(|| WafView {
        reset_unfinished: waf_reset,
        host: waf_host,
        policy: super::juice_waf::POLICY,
        resource_group: super::juice_waf::RG,
        tier: super::juice_waf::tier_name(journal.output(lab_id, super::juice_waf::TIER_KEY).ok().flatten().is_some_and(|t| t == "premium")).to_owned(),
    });
    Ok(ScenarioView { chosen, reset_unfinished: cloud_reset, set_up_unfinished: cloud_set_up, resource_group: rg, resources, defender_plans: plans, signal_kinds, signals_at, signals, signal_problems, playbooks: list, findings, queries, waf, identity: ad })
}

/// The scenario's lines for the command line.
pub fn view_lines(view: &ScenarioView) -> Vec<String> {
    let mut lines = vec![if view.chosen {
        format!("SCENARIO resource group {}; signals last sent {}", view.resource_group, view.signals_at.as_deref().unwrap_or("never"))
    } else {
        "SCENARIO off: turn on Perception scenarios in Lab options (options --scenarios on), then hydrate.".into()
    }];
    if let Some(problems) = &view.signal_problems {
        lines.push(format!("SIGNALS  NOT ALL SENT | {problems}"));
    }
    if view.reset_unfinished {
        lines.push("RESET    NOT FINISHED | The last scenario-reset did not finish: run scenario-reset again, or hydrate, to finish it.".into());
    }
    if view.set_up_unfinished {
        lines.push("SERVER   NOT SET UP | The scenario is built, but the web server's set-up did not run through: run hydrate to run it again.".into());
    }
    if let Some(waf) = &view.waf {
        lines.push(format!("WAF      https://{} through Azure Front Door {}, WAF policy {} in {} | reset: e7lab waf-reset", waf.host, waf.tier, waf.policy, waf.resource_group));
        if waf.reset_unfinished {
            lines.push("WAF      RESET NOT FINISHED | The last waf-reset did not finish: run waf-reset again, or hydrate, to finish it.".into());
        }
    }
    if let Some(identity) = &view.identity {
        lines.extend(super::identity::view_lines(identity));
    }
    for r in &view.resources {
        let address = if r.address.is_empty() { String::new() } else { format!(" {}", r.address) };
        lines.push(format!("RESOURCE {:<11} {}{address}", r.kind, r.name));
    }
    for f in &view.findings {
        let state = match f.state {
            findings::FindingState::Present => "PRESENT",
            findings::FindingState::Fixed => "FIXED",
            findings::FindingState::Blocked => "NOT SET UP",
        };
        let note = if f.note.is_empty() { String::new() } else { format!(" | {}", f.note) };
        lines.push(format!("FINDING  {state:<11} {}{note}", f.text));
        // The playbooks that work on it, while it is there to find.
        if f.state == findings::FindingState::Present && !f.playbooks.is_empty() {
            lines.push(format!("  USED BY {}", f.playbooks.join(", ")));
        }
    }
    for p in &view.playbooks {
        let value = if p.value.is_empty() { String::new() } else { format!(" | {}", p.value) };
        lines.push(format!("PLAYBOOK {:<11} {} ({}){value} | {}", p.state.to_uppercase(), p.name, p.input, p.how));
        if !p.agents.is_empty() {
            let agents: Vec<String> = p.agents.iter().zip(&p.teams).map(|(agent, team)| if team.is_empty() { agent.to_string() } else { format!("{agent} ({team} team)") }).collect();
            lines.push(format!("  AGENTS  {}", agents.join(", ")));
        }
    }
    lines
}

/// Waits, shorter under test.
pub mod timing {
    use std::time::Duration;
    #[cfg(not(test))]
    pub const POLL: Duration = Duration::from_secs(20);
    #[cfg(test)]
    pub const POLL: Duration = Duration::from_millis(1);
}
