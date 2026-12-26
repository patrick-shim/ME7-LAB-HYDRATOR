//! What the Perception cloud scenario sets up wrong on purpose, and what
//! Azure actually made of it.
//!
//! A subscription's Azure Policy may change a setting as Azure makes the
//! resource (an internal tenant keeps storage and key vaults off the internet
//! and storage containers private, for example). The scenario is built
//! within such policies: what Azure turned off right away is recorded as
//! blocked, never reported later as something a person fixed. The rest is
//! read back from Azure each time, so a fix made by Perception, or by hand,
//! shows as fixed.

use super::answers::text;
use super::scenarios::{identity_name, in_rg, rg_name, vm_name};
use super::vm_agents::VmAgents;
use super::StepCtx;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

/// What Azure turned off as it made the scenario, by finding id, with why.
pub const BLOCKED_KEY: &str = "scenarioBlocked";
/// The findings as the last run saw them, for the scenarios page.
pub const FINDINGS_KEY: &str = "scenarioFindings";
/// What the web server's set-up run did, and on which server (its vmId).
pub const SERVER_KEY: &str = "scenarioServer";
/// The managed identity's object id, from the deployment.
pub const PRINCIPAL_KEY: &str = "scenarioIdentityPrincipalId";
/// The managed identity's client id, from the deployment.
pub const CLIENT_KEY: &str = "scenarioIdentityClientId";

use super::steps::azure_role::CONTRIBUTOR;
const SECRET: &str = "payments-db-password";

/// The scenario's resources, as `ScenarioResource::kind` names them.
pub const WEB_SERVER: &str = "web-server";
pub const IDENTITY: &str = "identity";
pub const VAULT: &str = "vault";
pub const STORAGE: &str = "storage";

/// One thing the scenario sets up wrong on purpose, as Defender for Cloud
/// and Perception find it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Finding {
    SshOpen,
    VulnerableLibrary,
    OverPrivilegedIdentity,
    SensitiveData,
    VaultAccessPolicies,
    SecretNeverExpires,
    VaultNoPurgeProtection,
    StorageHttp,
    PublicContainer,
    StorageOpen,
    SharedKey,
    VaultOpen,
}

/// The scenario's resource names a finding is told with.
pub struct Names<'a> {
    pub lab_id: &'a str,
    pub storage: &'a str,
    pub vault: &'a str,
}

impl Finding {
    pub const ALL: [Finding; 12] = [
        Finding::SshOpen,
        Finding::VulnerableLibrary,
        Finding::OverPrivilegedIdentity,
        Finding::SensitiveData,
        Finding::VaultAccessPolicies,
        Finding::SecretNeverExpires,
        Finding::VaultNoPurgeProtection,
        Finding::StorageHttp,
        Finding::PublicContainer,
        Finding::StorageOpen,
        Finding::SharedKey,
        Finding::VaultOpen,
    ];

    /// The id kept in the record.
    pub fn id(self) -> &'static str {
        match self {
            Finding::SshOpen => "ssh-open",
            Finding::VulnerableLibrary => "vulnerable-library",
            Finding::OverPrivilegedIdentity => "over-privileged-identity",
            Finding::SensitiveData => "sensitive-data",
            Finding::VaultAccessPolicies => "vault-access-policies",
            Finding::SecretNeverExpires => "secret-never-expires",
            Finding::VaultNoPurgeProtection => "vault-no-purge-protection",
            Finding::StorageHttp => "storage-http",
            Finding::PublicContainer => "public-container",
            Finding::StorageOpen => "storage-open",
            Finding::SharedKey => "shared-key",
            Finding::VaultOpen => "vault-open",
        }
    }

    pub fn from_id(id: &str) -> Option<Finding> {
        Finding::ALL.into_iter().find(|f| f.id() == id)
    }

    /// The scenario resource it is on (`ScenarioResource::kind`).
    pub fn resource(self) -> &'static str {
        match self {
            Finding::SshOpen | Finding::VulnerableLibrary => WEB_SERVER,
            Finding::OverPrivilegedIdentity => IDENTITY,
            Finding::VaultAccessPolicies | Finding::SecretNeverExpires | Finding::VaultNoPurgeProtection | Finding::VaultOpen => VAULT,
            Finding::SensitiveData | Finding::StorageHttp | Finding::PublicContainer | Finding::StorageOpen | Finding::SharedKey => STORAGE,
        }
    }

    /// What it is, told under its resource (which names the resource).
    pub fn short(self) -> &'static str {
        match self {
            Finding::SshOpen => "SSH (port 22) is open to the internet.",
            Finding::VulnerableLibrary => "It holds a library with a critical vulnerability (Log4Shell). It is a file only: nothing runs it.",
            Finding::OverPrivilegedIdentity => "Contributor on the scenario's resource group, and it can read the key vault's secret: more than a web server needs.",
            Finding::SensitiveData => "It holds a made-up customer export with card numbers, which the web server can write.",
            Finding::VaultAccessPolicies => "It uses access policies instead of Azure role-based access control.",
            Finding::SecretNeverExpires => "Its secret payments-db-password never expires.",
            Finding::VaultNoPurgeProtection => "It has no purge protection.",
            Finding::StorageHttp => "It accepts plain HTTP, not only HTTPS.",
            Finding::PublicContainer => "It allows public containers, and its customer-exports container is public.",
            Finding::StorageOpen | Finding::VaultOpen => "It is reachable from the whole internet.",
            Finding::SharedKey => "It accepts shared keys, not only Microsoft Entra sign-in.",
        }
    }

    /// The playbooks that work on it, by their names in the Defender portal.
    /// Every finding is also a recommendation for Plan for posture remediation.
    pub fn playbooks(self) -> &'static [&'static str] {
        use super::scenario_view::{ASSESS_IDENTITY, ATTACK_PATHS, EXPOSURES};
        match self {
            // The attack path: from the web server open to the internet, through
            // its identity, to the vault's secret and the customer data.
            Finding::SshOpen | Finding::VulnerableLibrary => &[ATTACK_PATHS, EXPOSURES],
            Finding::OverPrivilegedIdentity => &[ASSESS_IDENTITY, ATTACK_PATHS],
            Finding::SensitiveData => &[ATTACK_PATHS],
            _ => &[EXPOSURES],
        }
    }

    /// Set up on the web server by the set-up run, not by the template.
    fn on_server(self) -> bool {
        matches!(self, Finding::VulnerableLibrary | Finding::SensitiveData)
    }

    /// What the finding is, in a whole sentence.
    pub fn text(self, names: &Names<'_>) -> String {
        let (vm, identity, rg) = (vm_name(names.lab_id), identity_name(names.lab_id), rg_name(names.lab_id));
        let (storage, vault) = (names.storage, names.vault);
        match self {
            Finding::SshOpen => format!("Web server {vm} has SSH (port 22) open to the internet."),
            Finding::VulnerableLibrary => format!("Web server {vm} holds a library with a critical vulnerability (Log4Shell, CVE-2021-44228). It is a file only: nothing runs it."),
            Finding::OverPrivilegedIdentity => format!("Managed identity {identity} of the web server is Contributor on {rg} and can read the key vault's secret: more than a web server needs."),
            Finding::SensitiveData => format!("Storage account {storage} holds a made-up customer export with card numbers, which the web server can write."),
            Finding::VaultAccessPolicies => format!("Key vault {vault} uses access policies instead of Azure role-based access control."),
            Finding::SecretNeverExpires => format!("Secret {SECRET} in key vault {vault} never expires."),
            Finding::VaultNoPurgeProtection => format!("Key vault {vault} has no purge protection."),
            Finding::StorageHttp => format!("Storage account {storage} accepts plain HTTP, not only HTTPS."),
            Finding::PublicContainer => format!("Storage account {storage} allows public containers, and its customer-exports container is public."),
            Finding::StorageOpen => format!("Storage account {storage} is reachable from the whole internet."),
            Finding::SharedKey => format!("Storage account {storage} accepts shared keys, not only Microsoft Entra sign-in."),
            Finding::VaultOpen => format!("Key vault {vault} is reachable from the whole internet."),
        }
    }
}

/// Where a finding stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FindingState {
    /// There for Defender for Cloud and Perception to find.
    Present,
    /// Set up at first, gone since: Perception's remediation, or a person.
    Fixed,
    /// Never there: Azure Policy turned it off as Azure made it, or the web
    /// server could not be set up for it.
    Blocked,
}

/// What Azure has of the scenario right now.
#[derive(Debug, Default)]
pub struct Observed {
    pub present: Vec<Finding>,
    /// Resources that are gone, as lines of a plan.
    pub missing: Vec<String>,
    /// The web server's Azure id (vmId): a server built again is set up again.
    pub vm_id: Option<String>,
    /// The web server is there but switched off.
    pub server_off: bool,
    /// The key vault has purge protection, which Azure never turns off again.
    pub purge_protected: bool,
}

fn flag(value: &Value, pointer: &str) -> Option<bool> {
    value.pointer(pointer).and_then(Value::as_bool)
}

/// Reachable from the internet: public network access not turned off, and
/// no firewall that denies by default.
fn open_to_internet(resource: &Value) -> bool {
    !text(resource, "/properties/publicNetworkAccess").eq_ignore_ascii_case("Disabled") && !text(resource, "/properties/networkAcls/defaultAction").eq_ignore_ascii_case("Deny")
}

/// Whether a network rule takes any address on the internet as its source.
fn from_anywhere(rule: &Value) -> bool {
    let one = text(rule, "/properties/sourceAddressPrefix");
    let more = rule.pointer("/properties/sourceAddressPrefixes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    std::iter::once(one.as_str()).chain(more).any(|source| ["*", "0.0.0.0/0", "::/0"].contains(&source) || source.eq_ignore_ascii_case("Internet"))
}

/// Reads the scenario's resources and says which findings are there.
pub async fn observe(ctx: &StepCtx<'_>, names: &Names<'_>) -> Result<Observed, String> {
    let id = names.lab_id;
    let mut seen = Observed::default();
    let mut present = Vec::new();
    let mut found = |finding: Finding, there: bool| {
        if there {
            present.push(finding);
        }
    };
    let storage = ctx.api.get_opt(&in_rg(ctx, &format!("Microsoft.Storage/storageAccounts/{}?api-version=2023-05-01", names.storage))).await?;
    let vault = ctx.api.get_opt(&in_rg(ctx, &format!("Microsoft.KeyVault/vaults/{}?api-version=2026-02-01", names.vault))).await?;
    let nsg = ctx.api.get_opt(&in_rg(ctx, &super::naming::named(id, format!("Microsoft.Network/networkSecurityGroups/nsg-me7lab-{id}-web?api-version=2023-09-01")))).await?;
    let vm = ctx.api.get_opt(&in_rg(ctx, &format!("Microsoft.Compute/virtualMachines/{}?$expand=instanceView&api-version=2024-03-01", vm_name(id)))).await?;
    if let Some(account) = &storage {
        found(Finding::StorageHttp, flag(account, "/properties/supportsHttpsTrafficOnly") == Some(false));
        let public = flag(account, "/properties/allowBlobPublicAccess") == Some(true) && {
            let container = in_rg(ctx, &format!("Microsoft.Storage/storageAccounts/{}/blobServices/default/containers/customer-exports?api-version=2023-05-01", names.storage));
            ctx.api.get_opt(&container).await?.is_some_and(|c| ["Blob", "Container"].contains(&text(&c, "/properties/publicAccess").as_str()))
        };
        found(Finding::PublicContainer, public);
        found(Finding::StorageOpen, open_to_internet(account));
        found(Finding::SharedKey, flag(account, "/properties/allowSharedKeyAccess") != Some(false));
    }
    let mut secret = None;
    if let Some(kv) = &vault {
        found(Finding::VaultAccessPolicies, flag(kv, "/properties/enableRbacAuthorization") != Some(true));
        seen.purge_protected = flag(kv, "/properties/enablePurgeProtection") == Some(true);
        found(Finding::VaultNoPurgeProtection, !seen.purge_protected);
        found(Finding::VaultOpen, open_to_internet(kv));
        secret = ctx.api.get_opt(&in_rg(ctx, &format!("Microsoft.KeyVault/vaults/{}/secrets/{SECRET}?api-version=2026-02-01", names.vault))).await?;
        if let Some(secret) = &secret {
            found(Finding::SecretNeverExpires, secret.pointer("/properties/attributes/exp").is_none_or(Value::is_null));
        }
    }
    if let Some(nsg) = &nsg {
        let open = nsg.pointer("/properties/securityRules").and_then(Value::as_array).is_some_and(|rules| {
            rules.iter().any(|r| text(r, "/name") == "allow-ssh-from-internet" && text(r, "/properties/access").eq_ignore_ascii_case("Allow") && from_anywhere(r))
        });
        found(Finding::SshOpen, open);
    }
    if let Some(principal) = principal_id(ctx, id).await? {
        let url = format!(
            "{}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20'{principal}'",
            in_rg(ctx, "").trim_end_matches("/providers/")
        );
        // A failed read is not an absent role: never stored as refused by Azure Policy.
        let assignments = ctx.api.list(&url).await?;
        found(Finding::OverPrivilegedIdentity, assignments.iter().any(|a| text(a, "/properties/roleDefinitionId").ends_with(CONTRIBUTOR)));
    }
    seen.server_off = vm.as_ref().and_then(|v| v.pointer("/properties/instanceView")).and_then(super::steps::power_of).is_some_and(|p| ["deallocated", "deallocating", "stopped", "stopping"].contains(&p.as_str()));
    seen.vm_id = vm.as_ref().map(|v| text(v, "/properties/vmId")).filter(|v| !v.is_empty());
    if let Some(server) = server_run(ctx)?.filter(|run| run.vm_id.is_some() && run.vm_id == seen.vm_id) {
        found(Finding::VulnerableLibrary, server.library == "ok");
        found(Finding::SensitiveData, server.data == "ok");
    }
    present.sort();
    seen.present = present;
    let rg = rg_name(id);
    let mut missing = |what: String, gone: bool| {
        if gone {
            seen.missing.push(format!("Build {what} in {rg} again: it is missing"));
        }
    };
    missing(format!("storage account {}", names.storage), storage.is_none());
    missing(format!("key vault {}", names.vault), vault.is_none());
    missing(format!("the made-up secret {SECRET} in key vault {}", names.vault), vault.is_some() && secret.is_none());
    missing(super::naming::named(id, format!("network security group nsg-me7lab-{id}-web")), nsg.is_none());
    missing(format!("web server {}", vm_name(id)), vm.is_none());
    Ok(seen)
}

/// The managed identity's object id: as the deployment gave it, else as Azure has it.
async fn principal_id(ctx: &StepCtx<'_>, lab_id: &str) -> Result<Option<String>, String> {
    if let Some(id) = ctx.output(PRINCIPAL_KEY)?.filter(|v| !v.is_empty()) {
        return Ok(Some(id));
    }
    let url = in_rg(ctx, &format!("Microsoft.ManagedIdentity/userAssignedIdentities/{}?api-version=2023-01-31", identity_name(lab_id)));
    Ok(ctx.api.get_opt(&url).await?.map(|i| text(&i, "/properties/principalId")).filter(|v| !v.is_empty()))
}

// ---------------------------------------------------------------- the web server

/// What the set-up run on the web server did.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerRun {
    pub vm_id: Option<String>,
    /// "ok", or why the library is not there.
    pub library: String,
    /// "ok", or why the customer export is not there.
    pub data: String,
    /// "ok", or why the server's identity could not read the vault's secret.
    pub vault: String,
}

pub fn server_run(ctx: &StepCtx<'_>) -> Result<Option<ServerRun>, String> {
    Ok(ctx.output(SERVER_KEY)?.and_then(|v| serde_json::from_str(&v).ok()))
}

/// Run on the web server as root with Azure Run Command. Puts a library
/// with a known critical vulnerability on it (a file only: nothing runs
/// it), writes a made-up customer export to the storage account as the
/// server's managed identity, and reads the key vault's secret the same way
/// to show the path works (the value is never printed). Both go through the
/// private endpoints, so they work where Azure Policy keeps the storage
/// account and the vault off the internet. Prints one line of JSON. Safe to
/// run again: what is there already is kept.
const SERVER_SCRIPT: &str = r#"#!/bin/sh
python3 - <<'PY'
import hashlib, json, os, time, urllib.error, urllib.parse, urllib.request

STORAGE = "@STORAGE@"
VAULT = "@VAULT@"
CLIENT = "@CLIENT@"
LIB_DIR = "/opt/payments-api/lib"
LIB = LIB_DIR + "/log4j-core-2.14.1.jar"
LIB_URL = "https://repo1.maven.org/maven2/org/apache/logging/log4j/log4j-core/2.14.1/log4j-core-2.14.1.jar"
LIB_SHA256 = "ade7402a70667a727635d5c4c29495f4ff96f061f12539763f6f123973b465b0"
# Made up: names, example.com addresses, 555-01xx numbers and the card
# networks' published test card numbers.
EXPORT = "\n".join([
    "customer_id,full_name,email,card_number,card_expiry,phone",
    "C-1001,Ava Thompson,ava.thompson@example.com,4111111111111111,08/29,+1-202-555-0101",
    "C-1002,Liam Carter,liam.carter@example.com,5555555555554444,11/28,+1-202-555-0102",
    "C-1003,Mia Robinson,mia.robinson@example.com,378282246310005,03/30,+1-202-555-0103",
    "C-1004,Noah Bennett,noah.bennett@example.com,6011111111111117,06/29,+1-202-555-0104",
    "C-1005,Emma Hughes,emma.hughes@example.com,4012888888881881,01/31,+1-202-555-0105",
    "C-1006,Lucas Price,lucas.price@example.com,5105105105105100,09/28,+1-202-555-0106",
    "C-1007,Sofia Ward,sofia.ward@example.com,371449635398431,12/29,+1-202-555-0107",
    "C-1008,Ethan Brooks,ethan.brooks@example.com,3530111333300000,04/30,+1-202-555-0108",
]) + "\n"

def why(error):
    if isinstance(error, urllib.error.HTTPError):
        return "HTTP %d %s" % (error.code, error.reason)
    if isinstance(error, urllib.error.URLError):
        return str(error.reason)
    return str(error)

def library():
    try:
        with open(LIB, "rb") as f:
            if hashlib.sha256(f.read()).hexdigest() == LIB_SHA256:
                return "ok"
    except OSError:
        pass
    last = ""
    for _ in range(3):
        try:
            data = urllib.request.urlopen(LIB_URL, timeout=60).read()
            if hashlib.sha256(data).hexdigest() != LIB_SHA256:
                return "the download from Maven Central did not match its published checksum"
            os.makedirs(LIB_DIR, exist_ok=True)
            with open(LIB + ".part", "wb") as f:
                f.write(data)
            os.chmod(LIB + ".part", 0o444)
            os.replace(LIB + ".part", LIB)
            return "ok"
        except Exception as e:
            last = why(e)
            time.sleep(10)
    return "the server could not download it from Maven Central (" + last + ")"

def token(resource):
    url = ("http://169.254.169.254/metadata/identity/oauth2/token?api-version=2018-02-01&resource="
           + urllib.parse.quote(resource, safe="") + "&client_id=" + CLIENT)
    request = urllib.request.Request(url, headers={"Metadata": "true"})
    return json.load(urllib.request.urlopen(request, timeout=30))["access_token"]

def patiently(attempt, what):
    # A new role assignment and new private DNS records can take minutes.
    last = ""
    for _ in range(12):
        try:
            attempt()
            return "ok"
        except Exception as e:
            last = why(e)
            time.sleep(15)
    return "the server could not " + what + " (" + last + ")"

def export():
    url = "https://%s.blob.core.windows.net/customer-exports/customers-2026.csv" % STORAGE
    request = urllib.request.Request(url, data=EXPORT.encode(), method="PUT", headers={
        "Authorization": "Bearer " + token("https://storage.azure.com/"),
        "x-ms-version": "2023-11-03", "x-ms-blob-type": "BlockBlob", "Content-Type": "text/csv"})
    urllib.request.urlopen(request, timeout=20).read()

def secret():
    url = "https://%s.vault.azure.net/secrets/payments-db-password?api-version=7.4" % VAULT
    request = urllib.request.Request(url, headers={"Authorization": "Bearer " + token("https://vault.azure.net")})
    json.load(urllib.request.urlopen(request, timeout=20))

print(json.dumps({"library": library(), "data": patiently(export, "write the customer export"), "vault": patiently(secret, "read the key vault's secret")}))
PY
"#;

/// The set-up script for these names. Each value is checked to be a plain
/// Azure name or id, so nothing can break out of its quotes.
pub fn server_script(storage: &str, vault: &str, client_id: &str) -> Result<String, String> {
    let plain = |v: &str| !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !(plain(storage) && plain(vault) && plain(client_id)) {
        return Err("The scenario's resource names are not plain Azure names, so the web server was not set up. Choose Reset the scenario on Threat signals.".into());
    }
    Ok(SERVER_SCRIPT.replace("@STORAGE@", storage).replace("@VAULT@", vault).replace("@CLIENT@", client_id))
}

/// Sets the web server up (see [`SERVER_SCRIPT`]) and records what it did.
/// A run that reported back counts as this server's set-up, with whatever
/// it could not do said on the finding. One that did not run through (Run
/// Command failed, or said nothing readable) is recorded without the
/// server's id: the step then fails with its reason ([`not_set_up`]) and
/// the next Continue hydrating runs the set-up alone.
/// A stop is not a result at all: it ends the step, with nothing recorded.
pub async fn set_up_server(ctx: &StepCtx<'_>, names: &Names<'_>, vm_id: &str) -> Result<ServerRun, String> {
    let vm = vm_name(names.lab_id);
    let vm_url = in_rg(ctx, &format!("Microsoft.Compute/virtualMachines/{vm}"));
    let client = ctx.output(CLIENT_KEY)?.unwrap_or_default();
    let script = server_script(names.storage, names.vault, &client)?;
    ctx.note(format!("Putting the vulnerable library and the made-up customer export on web server {vm} (a few minutes)…"));
    let said = async {
        VmAgents::ensure_running_at(ctx, &vm_url, &vm, format!("Starting web server {vm}…")).await?;
        let again = "Choose Continue hydrating to try again.";
        VmAgents::run_at(ctx, &vm_url, &vm, "preparing the scenario's web server", &script, Duration::from_secs(25 * 60), again).await
    }
    .await;
    let mut run = match said {
        Ok(output) => match output.lines().rev().find_map(|line| serde_json::from_str::<ServerRun>(line.trim()).ok()) {
            Some(reported) => ServerRun { vm_id: Some(vm_id.to_owned()), ..reported },
            None => ServerRun { library: nothing_readable(&output), ..Default::default() },
        },
        Err(e) if super::stop::is_stopped(&e) => return Err(e),
        Err(e) => {
            // The log keeps Azure's whole answer; the record keeps it as it is shown.
            crate::activitylog::write(names.lab_id, "error", ctx.step_id, &format!("Setting up web server {vm}: {e}"));
            let shown = crate::engine::readable_message(&e);
            ServerRun { library: shown.clone(), data: shown.clone(), vault: shown, ..Default::default() }
        }
    };
    for part in [&mut run.data, &mut run.vault] {
        if part.is_empty() {
            *part = run.library.clone();
        }
    }
    ctx.set_output(SERVER_KEY, &serde_json::to_string(&run).map_err(|e| e.to_string())?)?;
    Ok(run)
}

// ---------------------------------------------------------------- report

/// One finding as the scenarios page shows it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FindingView {
    pub id: String,
    pub text: String,
    pub state: FindingState,
    /// Why it is blocked, in a whole sentence; empty otherwise.
    pub note: String,
    /// The resource it is on (`Finding::resource`).
    #[serde(default)]
    pub resource: String,
    /// What it is, told under its resource.
    #[serde(default)]
    pub short: String,
    /// The playbooks that work on it.
    #[serde(default)]
    pub playbooks: Vec<String>,
}

impl FindingView {
    /// Where it sits in the scenario and which playbooks use it (a record
    /// kept before 1.0.30 has only the text).
    fn placed(mut self) -> Self {
        if let Some(f) = Finding::from_id(&self.id) {
            self.resource = f.resource().to_owned();
            self.short = f.short().to_owned();
            self.playbooks = f.playbooks().iter().map(|p| (*p).to_owned()).collect();
        }
        self
    }
}

/// What Azure turned off as it made the scenario, by finding id.
pub fn blocked(ctx: &StepCtx<'_>) -> Result<BTreeMap<String, String>, String> {
    Ok(ctx.output(BLOCKED_KEY)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
}

/// Just after a build: whatever is not there was refused (Azure Policy on
/// the subscription), or the web server could not be set up for it.
pub fn record_blocked(ctx: &StepCtx<'_>, seen: &Observed, server: Option<&ServerRun>) -> Result<BTreeMap<String, String>, String> {
    let mut blocked = BTreeMap::new();
    for finding in Finding::ALL.into_iter().filter(|f| !seen.present.contains(f)) {
        let why = match finding {
            f if f.on_server() => server_reason(f, server),
            // Turned on as Azure made the vault, or since (Reset keeps the vault):
            // either way it stays on.
            Finding::VaultNoPurgeProtection if seen.purge_protected => PURGE_PROTECTED.into(),
            _ => "Azure turned this off as it made the resource: an Azure Policy of this subscription does not allow it.".into(),
        };
        blocked.insert(finding.id().to_owned(), why);
    }
    ctx.set_output(BLOCKED_KEY, &serde_json::to_string(&blocked).map_err(|e| e.to_string())?)?;
    Ok(blocked)
}

/// Just after the web server's set-up alone (nothing else was built): only
/// the server's own findings are judged again. What the build recorded for
/// the other resources stands, so one fixed since is not taken for refused.
pub fn record_server_blocked(ctx: &StepCtx<'_>, seen: &Observed, server: Option<&ServerRun>) -> Result<BTreeMap<String, String>, String> {
    let mut blocked = blocked(ctx)?;
    for finding in Finding::ALL.into_iter().filter(|f| f.on_server()) {
        blocked.remove(finding.id());
        if !seen.present.contains(&finding) {
            blocked.insert(finding.id().to_owned(), server_reason(finding, server));
        }
    }
    ctx.set_output(BLOCKED_KEY, &serde_json::to_string(&blocked).map_err(|e| e.to_string())?)?;
    Ok(blocked)
}

/// Why a finding of the web server is not there.
fn server_reason(finding: Finding, server: Option<&ServerRun>) -> String {
    match (finding, server) {
        (Finding::VulnerableLibrary, Some(run)) if run.library != "ok" => sentence(&run.library),
        (Finding::SensitiveData, Some(run)) if run.data != "ok" => sentence(&run.data),
        _ => "The web server was not set up for it.".into(),
    }
}

/// What the step says when the set-up run did not go through: what was not
/// done, why (as it is shown, not as the API client words it), and that
/// Continue hydrating tries it again.
pub fn not_set_up(vm: &str, reason: &str) -> String {
    let why = sentence(&crate::engine::readable_message(reason));
    let mut said = vec![format!("Web server {vm} was not set up for the scenario."), why];
    if !said[1].contains("Continue hydrating") {
        said.push("Choose Continue hydrating to try again.".to_owned());
    }
    said.join(" ")
}

/// The reason when the set-up run ended without the line the app reads: a
/// whole sentence with the last thing the run printed, cut at a word.
/// [`not_set_up`] adds what to do next.
pub(crate) fn nothing_readable(output: &str) -> String {
    let last = output.lines().rev().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).find(|line| !line.is_empty()).unwrap_or_default();
    if last.is_empty() {
        "The set-up run said nothing the app could read.".to_owned()
    } else {
        format!("The set-up run said nothing the app could read ({}).", crate::api::clip(&last, 200))
    }
}

pub const PURGE_PROTECTED: &str = "The key vault has purge protection, and Azure never lets anyone turn it off again, so this vault cannot show this finding.";

fn sentence(reason: &str) -> String {
    let mut s = reason.trim().to_owned();
    if let Some(first) = s.get(..1) {
        s = first.to_uppercase() + &s[1..];
    }
    if !s.ends_with('.') {
        s.push('.');
    }
    s
}

/// Every finding with where it stands now.
pub fn report(seen: &Observed, blocked: &BTreeMap<String, String>, names: &Names<'_>) -> Vec<FindingView> {
    Finding::ALL
        .into_iter()
        .map(|f| {
            let (state, note) = match (seen.present.contains(&f), blocked.get(f.id())) {
                (true, _) => (FindingState::Present, String::new()),
                (false, Some(why)) => (FindingState::Blocked, why.clone()),
                (false, None) => (FindingState::Fixed, String::new()),
            };
            FindingView { id: f.id().to_owned(), text: f.text(names), state, note, resource: String::new(), short: String::new(), playbooks: vec![] }.placed()
        })
        .collect()
}

/// Keeps the findings for the scenarios page, which reads no Azure.
pub fn keep(ctx: &StepCtx<'_>, findings: &[FindingView]) -> Result<(), String> {
    ctx.set_output(FINDINGS_KEY, &serde_json::to_string(findings).map_err(|e| e.to_string())?)
}

/// The findings the last run saw, for the scenarios page.
pub fn kept(journal: &super::journal::Journal, lab_id: &str) -> Result<Vec<FindingView>, String> {
    let kept: Vec<FindingView> = journal.output(lab_id, FINDINGS_KEY)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    Ok(kept.into_iter().map(FindingView::placed).collect())
}

/// The step's evidence: what is there, what policy kept out, what was fixed.
pub fn evidence(findings: &[FindingView]) -> Vec<String> {
    let of = |state: FindingState| findings.iter().filter(|f| f.state == state).map(|f| f.text.clone()).collect::<Vec<_>>();
    let mut lines = Vec::new();
    let present = of(FindingState::Present);
    lines.push(format!("Findings for Defender for Cloud and Perception: {}.", present.len()));
    lines.extend(present);
    let blocked = of(FindingState::Blocked);
    if !blocked.is_empty() {
        lines.push(format!("Not set up here ({}), so Defender has the others to work on:", blocked.len()));
        lines.extend(findings.iter().filter(|f| f.state == FindingState::Blocked).map(|f| format!("{} {}", f.text, f.note)));
    }
    let fixed = of(FindingState::Fixed);
    if !fixed.is_empty() {
        lines.push(format!("Fixed since it was built ({}):", fixed.len()));
        lines.extend(fixed);
        lines.push("To show them again from the start, choose Reset the scenario on Threat signals.".into());
    }
    lines
}
