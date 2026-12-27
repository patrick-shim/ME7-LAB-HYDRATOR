//! AI agents on the lab devices: Defender runtime protection for AI agents
//! (an Intune settings catalog policy for the lab group) and a check that
//! Defender for Endpoint has discovered local agents such as OpenClaw.

use super::OrNoted;
use super::answers::field;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{ApiError, Method, GRAPH};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

pub fn protection_policy_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("ME7 Lab {lab_id} AI agent protection"))
}

fn choice(id: &str, value: u8) -> Value {
    json!({
        "@odata.type": "#microsoft.graph.deviceManagementConfigurationSetting",
        "settingInstance": {
            "@odata.type": "#microsoft.graph.deviceManagementConfigurationChoiceSettingInstance",
            "settingDefinitionId": format!("device_vendor_msft_defender_configuration_{id}"),
            "choiceSettingValue": { "value": format!("device_vendor_msft_defender_configuration_{id}_{value}"), "children": [] }
        }
    })
}

/// Settings catalog policy: prompt and network protection for AI agents in
/// audit mode (2), plus prompt evidence collection (1).
pub fn protection_policy_body(lab_id: &str) -> Value {
    json!({
        "name": protection_policy_name(lab_id),
        "description": super::naming::named(lab_id, "Defender runtime protection for AI agents on lab devices, in audit mode. Managed by Microsoft ME7 Lab Hydrator."),
        "platforms": "windows10",
        "technologies": "mdm,microsoftSense",
        "roleScopeTagIds": ["0"],
        "settings": [choice("aiagentprotection", 2), choice("aiagentnetworkinspection", 2), choice("promptevidencecollection", 1)]
    })
}

pub struct DefenderAiProtection;

impl DefenderAiProtection {
    async fn find(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        let name = protection_policy_name(&ctx.lab.lab_id);
        let list = ctx.api.list(&format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name&$expand=assignments")).await?;
        Ok(list.into_iter().find(|p| field(p, "name") == name))
    }

    async fn assign(ctx: &StepCtx<'_>, id: &str) -> Result<(), String> {
        let group_id = ctx.require_output("groupId")?;
        ctx.api
            .call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{id}/assign"), Some(json!({
                "assignments": [{ "target": { "@odata.type": "#microsoft.graph.groupAssignmentTarget", "groupId": group_id } }]
            })))
            .await?;
        Ok(())
    }
}

#[async_trait]
impl Step for DefenderAiProtection {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "defender-ai-protection", stage: "AI agents", title: "Turn on Defender protection for AI agents",
            why: "Defender scans the prompts and network traffic of AI agents on the lab devices (OpenClaw, coding agents) and keeps prompt evidence for investigations. Audit mode logs detections without blocking, so you can see what it would stop. Prompt evidence holds the prompts and what the agents send to their tools as they are, with nothing blacked out: use no real secrets or personal data with the agents on lab devices.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/defender-endpoint/ai-agent-runtime-protection-overview",
            portal_url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_Workflows/SecurityManagementMenu/~/antivirus"),
            depends_on: &["lab-group", "defender-intune"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let group_id = ctx.output("groupId")?.unwrap_or_default();
        Ok(match Self::find(ctx).await? {
            Some(p) if p.get("assignments").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| x.pointer("/target/groupId").and_then(Value::as_str) == Some(group_id.as_str()))) => {
                let mut evidence = format!("'{}' is assigned to {}.", field(&p, "name"), ctx.lab.group_name());
                if let Some(gap) = LocalAgents::evidence_gap(ctx).await? {
                    evidence = format!("{evidence} {gap}");
                }
                Inspection::Done { evidence }
            }
            Some(_) => Inspection::Needed { changes: vec![format!("Assign '{}' to {}", protection_policy_name(&ctx.lab.lab_id), ctx.lab.group_name())] },
            None => Inspection::Needed { changes: vec![format!(
                "Create Intune policy '{}' (prompt and network protection in audit mode, prompt evidence on) for {}",
                protection_policy_name(&ctx.lab.lab_id), ctx.lab.group_name()
            )] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = match Self::find(ctx).await? {
            Some(p) => {
                ctx.adopt("Intune AI agent protection policy", &format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{}", field(&p, "id")), None)?;
                field(&p, "id")
            }
            None => {
                let label = "Intune AI agent protection policy";
                let name = protection_policy_name(&ctx.lab.lab_id);
                let delete_tpl = format!("{GRAPH}/beta/deviceManagement/configurationPolicies/{{id}}");
                let entry = ctx.pending(label, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies?$select=id,name"), Some(("name", &name)), &delete_tpl, None)?;
                let created = match ctx.api.call(Method::Post, &format!("{GRAPH}/beta/deviceManagement/configurationPolicies"), Some(protection_policy_body(&ctx.lab.lab_id))).await {
                    Ok(created) => created,
                    Err(e) => {
                        ctx.abandon(entry, &e)?;
                        return Err(e.to_string());
                    }
                };
                let id = field(&created, "id");
                ctx.created(entry, label, &id, &delete_tpl, None)?;
                id
            }
        };
        Self::assign(ctx, &id).await?;
        Ok(format!("'{}' is assigned to {} (audit mode).", protection_policy_name(&ctx.lab.lab_id), ctx.lab.group_name()))
    }
}

// ------------------------------------------------------------ discovery

/// Agents Defender found on the lab's VMs and still installed there. The
/// device is in RawAgentInfo.localAgentMetadata (AgentsInfo has no DeviceName
/// column). The step shows the same query for advanced hunting (hunting.rs).
pub fn local_agents_query(vms: &super::hunting::LabVms) -> String {
    super::hunting::local_agents_check(vms)
}

/// Agent discovery needs this Defender platform version or later.
pub const MIN_PLATFORM: &str = "4.18.26090.9";

/// Prompt evidence needs newer versions than discovery: of the platform, the
/// engine and the signatures.
pub const EVIDENCE_PLATFORM: &str = "4.18.26100.0";
pub const EVIDENCE_ENGINE: &str = "1.1.26100.0";
pub const EVIDENCE_SIGNATURES: &str = "1.451.224.0";

/// What the app read on the VM after it asked Windows Update for the
/// Defender platform: "<vm>|<version>|<RFC 3339 time>". Intune reports the
/// platform hours late, so a newer version read here counts.
pub const PLATFORM_KEY: &str = "defenderPlatform";

/// The app asks Windows Update again at most this often (it takes minutes).
const PLATFORM_RETRY_HOURS: i64 = 12;

/// Microsoft's Defender platform package (KB4052623) for x64, as Microsoft
/// Learn gives it ("Manage how and where Microsoft Defender Antivirus
/// receives updates"); the script picks the ARM64 one on an ARM64 VM.
pub const PLATFORM_PACKAGE_URL: &str = "https://go.microsoft.com/fwlink/?LinkID=870379&clcid=0x409&arch=x64";

/// Marks a [`PLATFORM_KEY`] record written after the script also tried
/// Microsoft's platform package; a record without it (1.0.30) is tried again
/// at once.
const PACKAGE_TRIED: &str = "package";

/// Follows [`PACKAGE_TRIED`] when the update waits for a restart someone
/// signed in to the VM has to allow: until the retry time the app only reads
/// the VM again (`PLATFORM_READ_SCRIPT`), never downloads the package again.
const RESTART_ASKED: &str = "restart";

/// Reads the VM's Defender platform, when it last started and who is signed
/// in; changes nothing.
const PLATFORM_READ_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
"BOOT $((Get-CimInstance Win32_OperatingSystem).LastBootUpTime.ToUniversalTime().ToString('o'))"
"DESKTOPS $(@(Get-Process -Name explorer -ErrorAction SilentlyContinue).Count)"
"PLATFORM $((Get-MpComputerStatus).AMProductVersion)"
"#;

/// Run on the lab VM as SYSTEM: installs the Defender platform update
/// (KB4052623) that Windows Update offers every Windows device; if the
/// platform is still older than [`EVIDENCE_PLATFORM`] (Windows Update offers the
/// monthly platform to a few devices at a time), downloads Microsoft's
/// platform package from the address Microsoft Learn gives for it, runs it
/// only if Microsoft signed it (PACKAGE), updates the signatures, then prints
/// what it saw and the platform version. Accepts no
/// licence terms: an update that asks for them is left to you (TERMS). LAST
/// is the newest platform update in Windows Update's history and RESTART
/// PENDING a restart Windows waits for: an installed platform can wait for
/// one (Endpoint DLP holds it back while it watches processes), and Windows
/// Update offers some updates only after it. DESKTOPS counts the people
/// signed in, so the app never restarts the VM under someone.
pub const PLATFORM_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$session = New-Object -ComObject Microsoft.Update.Session
$searcher = $session.CreateUpdateSearcher()
$searcher.ServerSelection = 2
$offered = @($searcher.Search("IsInstalled=0 and IsHidden=0").Updates | Where-Object { $_.Title -match 'KB4052623' })
foreach ($update in $offered) { if (-not $update.EulaAccepted) { "TERMS $($update.Title)" } }
$found = @($offered | Where-Object { $_.EulaAccepted })
if ($found.Count -gt 0) {
  $list = New-Object -ComObject Microsoft.Update.UpdateColl
  foreach ($update in $found) { [void]$list.Add($update) }
  $download = $session.CreateUpdateDownloader(); $download.Updates = $list; [void]$download.Download()
  $install = $session.CreateUpdateInstaller(); $install.Updates = $list
  "INSTALLED $($install.Install().ResultCode)"
} elseif ($offered.Count -eq 0) { 'NONE OFFERED' }
try {
  $count = $searcher.GetTotalHistoryCount()
  if ($count -gt 0) { $searcher.QueryHistory(0, [Math]::Min($count, 200)) | Where-Object { $_.Title -match 'KB4052623' } | Select-Object -First 1 | ForEach-Object { "LAST $($_.ResultCode) $($_.Title)" } }
} catch { }
try {
  if ([version](Get-MpComputerStatus).AMProductVersion -lt [version]'__MIN_PLATFORM__') {
    $ProgressPreference = 'SilentlyContinue'
    $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    $url = if ($arch -eq 'ARM64') { 'https://go.microsoft.com/fwlink/?LinkID=851034&clcid=0x409&arch=arm64' } else { '__PACKAGE_URL__' }
    $file = Join-Path $env:TEMP "me7lab-updateplatform-$PID.exe"
    try {
      [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
      Invoke-WebRequest -Uri $url -OutFile $file -UseBasicParsing
      $sig = Get-AuthenticodeSignature -FilePath $file
      if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') { "PACKAGE UNSIGNED $($sig.Status)" }
      else {
        $run = Start-Process -FilePath $file -PassThru -WindowStyle Hidden
        if ($run.WaitForExit(600000)) { "PACKAGE $($run.ExitCode)"; Start-Sleep -Seconds 30 } else { 'PACKAGE TIMEOUT' }
      }
    } catch { "PACKAGE FAILED $($_.Exception.Message)" }
    finally { Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue }
  }
} catch { "PACKAGE FAILED $($_.Exception.Message)" }
try { if ((New-Object -ComObject Microsoft.Update.SystemInfo).RebootRequired) { 'RESTART PENDING' } } catch { }
try { Update-MpSignature -UpdateSource MicrosoftUpdateServer -ErrorAction Stop } catch { "SIGNATURES $($_.Exception.Message)" }
"DESKTOPS $(@(Get-Process -Name explorer -ErrorAction SilentlyContinue).Count)"
"PLATFORM $((Get-MpComputerStatus).AMProductVersion)"
"#;

/// A [`PLATFORM_KEY`] record for the lab's VM.
struct PlatformRecord {
    version: String,
    /// When the app read it (RFC 3339).
    at: String,
    /// The script also tried Microsoft's package then.
    package: bool,
    /// The update waits for a restart someone signed in has to allow.
    restart: bool,
}

/// What [`PLATFORM_SCRIPT`] printed on the VM.
pub struct PlatformRun<'a>(pub &'a str);

impl PlatformRun<'_> {
    fn line(&self, key: &str) -> Option<&str> {
        self.0.lines().find_map(|line| line.trim().strip_prefix(key)).map(str::trim)
    }

    fn says(&self, what: &str) -> bool {
        self.0.lines().any(|line| line.trim() == what)
    }

    /// The platform version Defender reports now, or "" when not read.
    pub fn version(&self) -> &str {
        self.line("PLATFORM ").unwrap_or_default()
    }

    /// A newer platform Windows Update installed that is not working yet:
    /// the version from the title of its history entry.
    pub fn installed(&self) -> Option<&str> {
        let (code, title) = self.line("LAST ")?.split_once(' ')?;
        // 2: succeeded, 3: succeeded with errors.
        if !matches!(code, "2" | "3") {
            return None;
        }
        let at = title.find("Version ")? + "Version ".len();
        let version = title[at..].split(|c: char| !(c.is_ascii_digit() || c == '.')).next()?.trim_end_matches('.');
        (!version.is_empty() && !version_at_least(self.version(), version)).then_some(version)
    }

    /// A restart would let the platform update work, or be offered: an
    /// installed one that is not working yet, a restart Windows waits for, or
    /// Microsoft's package that ran without error.
    pub fn restart_helps(&self) -> bool {
        self.installed().is_some() || self.says("RESTART PENDING") || self.line("PACKAGE ") == Some("0")
    }

    /// What became of Microsoft's platform package, as a sentence; None when
    /// the script did not need it.
    pub fn package(&self, vm: &str) -> Option<String> {
        let said = self.line("PACKAGE ")?;
        Some(if said == "TIMEOUT" {
            format!("Microsoft's Defender platform package did not finish within 10 minutes on {vm}.")
        } else if let Some(why) = said.strip_prefix("FAILED ") {
            format!("The app could not get Microsoft's Defender platform package on {vm}: {why}")
        } else if let Some(status) = said.strip_prefix("UNSIGNED ") {
            format!("The Defender platform package downloaded on {vm} did not carry a valid Microsoft signature ({status}), so the app did not run it.")
        } else if said == "0" {
            format!("Microsoft's Defender platform package installed on {vm} without error.")
        } else {
            format!("Microsoft's Defender platform package ended with code {said} on {vm}.")
        })
    }

    /// People signed in to the VM; unknown counts as someone.
    pub fn desktops(&self) -> u32 {
        self.line("DESKTOPS ").and_then(|n| n.parse().ok()).unwrap_or(1)
    }

    pub fn terms(&self) -> bool {
        self.line("TERMS ").is_some()
    }

    pub fn none_offered(&self) -> bool {
        self.says("NONE OFFERED")
    }
}

/// True when `version` (a.b.c.d) is at least `min`.
pub fn version_at_least(version: &str, min: &str) -> bool {
    let parse = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parse(version) >= parse(min)
}

/// Agent names from a runHuntingQuery result, whatever the exact column is called.
pub fn agent_names(result: &Value) -> Vec<String> {
    let rows = result.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut names: Vec<String> = rows
        .iter()
        .map(|r| {
            let name = ["AgentName", "Name", "DisplayName", "AgentId"].iter().map(|k| field(r, k)).find(|v| !v.is_empty()).unwrap_or_default();
            let device = ["Device", "DeviceName"].iter().map(|k| field(r, k)).find(|v| !v.is_empty()).unwrap_or_default();
            if device.is_empty() { name } else { format!("{name} on {device}") }
        })
        .filter(|n| !n.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

pub struct LocalAgents;

impl LocalAgents {
    /// The VM's Defender protection state, as Intune last heard it.
    async fn protection(ctx: &StepCtx<'_>) -> Result<Option<Value>, String> {
        let Some(device) = ctx.output("managedDeviceId")? else { return Ok(None) };
        // Not readable: don't guess, let the query speak.
        Ok(ctx.api.get_opt(&format!("{GRAPH}/v1.0/deviceManagement/managedDevices/{device}/windowsProtectionState")).await.or_noted(&ctx.lab.lab_id, ctx.step_id, r"the VM's protection state in Intune; Defender's own data decides").flatten())
    }

    /// What the app last read on this VM after asking Windows Update:
    /// (version, when, whether Microsoft's package was tried too).
    fn platform_read(ctx: &StepCtx<'_>, vm: &str) -> Result<Option<PlatformRecord>, String> {
        Ok(ctx.output(PLATFORM_KEY)?.and_then(|v| {
            let mut parts = v.splitn(5, '|');
            let (machine, version, at) = (parts.next()?, parts.next()?, parts.next().unwrap_or_default());
            let package = parts.next() == Some(PACKAGE_TRIED);
            let restart = package && parts.next() == Some(RESTART_ASKED);
            machine.eq_ignore_ascii_case(vm).then(|| PlatformRecord { version: version.to_owned(), at: at.to_owned(), package, restart })
        }))
    }

    /// The VM's Defender platform when it is too old for agent discovery:
    /// Intune's report, or the newer version the app read on the VM itself.
    fn too_old(ctx: &StepCtx<'_>, vm: &str, state: &Value) -> Result<Option<String>, String> {
        let mut version = field(state, "antiMalwareVersion");
        if let Some(PlatformRecord { version: read, .. }) = Self::platform_read(ctx, vm)? {
            if version.is_empty() || version_at_least(&read, &version) {
                version = read;
            }
        }
        Ok((!version.is_empty() && !version_at_least(&version, MIN_PLATFORM)).then_some(version))
    }

    /// What the VM's Defender still lacks to keep prompt evidence: the
    /// policy alone collects nothing on an older one. None when it has all of
    /// it, or Intune has not reported the VM.
    async fn evidence_gap(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
        if !ctx.lab.options.include_vm {
            return Ok(None);
        }
        let Some(state) = Self::protection(ctx).await? else { return Ok(None) };
        let vm = ctx.vm_name()?;
        let mut platform = field(&state, "antiMalwareVersion");
        if let Some(read) = Self::platform_read(ctx, &vm)?.map(|r| r.version) {
            if platform.is_empty() || version_at_least(&read, &platform) {
                platform = read;
            }
        }
        let (engine, signatures) = (field(&state, "engineVersion"), field(&state, "signatureVersion"));
        let old = [(&platform, EVIDENCE_PLATFORM), (&engine, EVIDENCE_ENGINE), (&signatures, EVIDENCE_SIGNATURES)].iter().any(|(has, needs)| !has.is_empty() && !version_at_least(has, needs));
        let or_unknown = |v: String| if v.is_empty() { "?".to_owned() } else { v };
        Ok(old.then(|| format!(
            "Defender on {vm} keeps no prompt evidence yet: it has platform {}, engine {} and security intelligence {}, and needs at least {EVIDENCE_PLATFORM}, {EVIDENCE_ENGINE} and {EVIDENCE_SIGNATURES}. Windows Update on {vm} brings them. Intune can report new versions some hours late.",
            or_unknown(platform), or_unknown(engine), or_unknown(signatures)
        )))
    }

    async fn old_platform(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
        match Self::protection(ctx).await? {
            Some(state) => Self::too_old(ctx, &ctx.vm_name()?, &state),
            None => Ok(None),
        }
    }

    /// Why discovery cannot work on the VM yet, read from Intune.
    async fn prerequisite_gap(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
        let Some(state) = Self::protection(ctx).await? else { return Ok(None) };
        let vm = ctx.vm_name()?;
        if let Some(version) = Self::too_old(ctx, &vm, &state)? {
            return Ok(Some(format!(
                "Update the Defender platform on {vm}: it has {version} and agent discovery needs {MIN_PLATFORM} or later. On the VM run Windows Update (Microsoft Defender Antivirus platform update, KB4052623), or download and run Microsoft's platform package from {PLATFORM_PACKAGE_URL}, then choose Check now."
            )));
        }
        if state.get("realTimeProtectionEnabled").and_then(Value::as_bool) == Some(false) {
            return Ok(Some(format!("Turn on Defender real-time protection on {vm}; agent discovery needs it. Then choose Check now.")));
        }
        Ok(None)
    }

    /// Asks Windows Update on the VM for the Defender platform, at most
    /// every PLATFORM_RETRY_HOURS; what it then reads on the VM is kept.
    /// A note when it could not, for the step's message.
    async fn update_platform(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
        use super::vm_agents::VmAgents;
        let vm = ctx.vm_name()?;
        let now = chrono::Utc::now();
        // Only a try that included Microsoft's package holds the next one back.
        let record = Self::platform_read(ctx, &vm)?.filter(|r| r.package);
        if let Some(record) = record {
            if let Ok(at) = chrono::DateTime::parse_from_rfc3339(&record.at) {
                if now.signed_duration_since(at) < chrono::Duration::hours(PLATFORM_RETRY_HOURS) {
                    if record.restart {
                        return Self::after_restart(ctx, &vm, &record.at, at.with_timezone(&chrono::Utc), false).await;
                    }
                    return Ok(Some(format!("The app already asked Windows Update and Microsoft's platform package on {vm} for it today; neither brought a new enough platform yet.")));
                }
            }
        }
        VmAgents::ensure_running(ctx, &vm, format!("Starting {vm} to update its Defender platform…")).await?;
        let mut output = match Self::run_platform(ctx, &vm).await {
            Ok(output) => output,
            Err(e) => return Ok(Some(format!("The app could not update it on {vm} with Windows Update: {e}"))),
        };
        let mut restarted = false;
        let first = PlatformRun(&output);
        if !version_at_least(first.version(), MIN_PLATFORM) && first.restart_helps() {
            if first.desktops() > 0 {
                // A Windows Update install is not kept: the next run asks
                // Windows Update again after your restart. Microsoft's package
                // is: until the retry time the next runs only read the VM.
                if first.package(&vm).is_some() {
                    ctx.set_output(PLATFORM_KEY, &format!("{vm}|{}|{}|{PACKAGE_TRIED}|{RESTART_ASKED}", first.version(), now.to_rfc3339()))?;
                }
                return Ok(Some(format!(
                    "The Defender platform update is ready on {vm}; it takes effect after a restart. Someone is signed in to {vm}, so the app did not restart it: restart {vm} from its Start menu (Power > Restart)."
                )));
            }
            VmAgents::restart(ctx, &vm, format!("Restarting {vm} so the Defender platform update takes effect; nobody is signed in to it…")).await?;
            restarted = true;
            output = match Self::run_platform(ctx, &vm).await {
                Ok(output) => output,
                Err(e) => return Ok(Some(format!("The app restarted {vm} to finish the Defender platform update, then could not read it: {e}"))),
            };
        }
        let run = PlatformRun(&output);
        let version = run.version();
        if !version.is_empty() {
            ctx.set_output(PLATFORM_KEY, &format!("{vm}|{version}|{}|{PACKAGE_TRIED}", now.to_rfc3339()))?;
        }
        if version_at_least(version, MIN_PLATFORM) {
            return Ok(None);
        }
        let package = run.package(&vm);
        let why = if restarted {
            Some(format!("The app restarted {vm} after Windows Update, and Defender still reports {version}."))
        } else if run.terms() {
            Some(format!("Windows Update on {vm} offers the Defender platform update with license terms to accept, which the app does not accept for you."))
        } else if run.none_offered() {
            Some(format!("Windows Update on {vm} does not offer a newer Defender platform yet."))
        } else {
            Some(format!("The app ran Windows Update on {vm}, and Defender still reports {version}."))
        };
        Ok(match (why, package) {
            (Some(why), Some(package)) => Some(format!("{why} {package}")),
            (why, package) => why.or(package),
        })
    }

    /// After a platform update that waits for a restart someone signed in to
    /// the VM has to allow: reads the VM, and keeps what it shows.
    async fn after_restart(ctx: &StepCtx<'_>, vm: &str, asked: &str, asked_at: chrono::DateTime<chrono::Utc>, restarted: bool) -> Result<Option<String>, String> {
        use super::vm_agents::VmAgents;
        VmAgents::ensure_running(ctx, vm, format!("Starting {vm} to read its Defender platform…")).await?;
        let output = match VmAgents::run_on_vm(ctx, vm, "Reading the Defender platform", PLATFORM_READ_SCRIPT, Duration::from_secs(5 * 60), "Choose Continue hydrating to try again.").await {
            Ok(output) => output,
            Err(e) => return Ok(Some(format!("The app could not read the Defender platform on {vm}: {e}"))),
        };
        let run = PlatformRun(&output);
        let version = run.version();
        if version_at_least(version, MIN_PLATFORM) {
            ctx.set_output(PLATFORM_KEY, &format!("{vm}|{version}|{}|{PACKAGE_TRIED}", chrono::Utc::now().to_rfc3339()))?;
            return Ok(None);
        }
        let booted = run.line("BOOT ").and_then(|b| chrono::DateTime::parse_from_rfc3339(b).ok()).map(|b| b.with_timezone(&chrono::Utc));
        if booted.is_some_and(|b| b > asked_at) {
            // Restarted, and still old: the retry time of the last try holds.
            if !version.is_empty() {
                ctx.set_output(PLATFORM_KEY, &format!("{vm}|{version}|{asked}|{PACKAGE_TRIED}"))?;
            }
            return Ok(Some(format!("The lab VM {vm} restarted after Microsoft's Defender platform package, and Defender still reports {version}.")));
        }
        // Whoever was signed in has left: the app restarts it now, and reads it again.
        if run.desktops() == 0 && !restarted {
            VmAgents::restart(ctx, vm, format!("Restarting {vm} so the Defender platform update takes effect; nobody is signed in to it…")).await?;
            return Box::pin(Self::after_restart(ctx, vm, asked, asked_at, true)).await;
        }
        Ok(Some(format!(
            "The Defender platform update is ready on {vm}; it takes effect after a restart. Someone is signed in to {vm}, so the app did not restart it: restart {vm} from its Start menu (Power > Restart)."
        )))
    }

    /// Runs [`PLATFORM_SCRIPT`] on the running VM.
    async fn run_platform(ctx: &StepCtx<'_>, vm: &str) -> Result<String, String> {
        use super::vm_agents::VmAgents;
        ctx.note(format!("Asking Windows Update on {vm} for the Defender platform update (KB4052623); this takes a few minutes…"));
        let script = PLATFORM_SCRIPT.replace("__MIN_PLATFORM__", EVIDENCE_PLATFORM).replace("__PACKAGE_URL__", PLATFORM_PACKAGE_URL);
        VmAgents::run_on_vm(ctx, vm, "Updating the Defender platform", &script, Duration::from_secs(30 * 60), "Choose Continue hydrating to try again.").await
    }

    async fn query(ctx: &StepCtx<'_>) -> Result<Result<Vec<String>, String>, String> {
        // Every VM of this lab, by the start of its name, as the step's
        // advanced hunting queries show it: a rebuilt VM is me7lab-<id>-2, and
        // Defender may report the computer name with its domain. Records from
        // before the current VM was built (a replaced VM) don't count.
        let vms = super::hunting::LabVms::of(ctx.journal, &ctx.lab.lab_id)?;
        match ctx.api.call(Method::Post, &format!("{GRAPH}/v1.0/security/runHuntingQuery"), Some(json!({ "Query": local_agents_query(&vms) }))).await {
            Ok(result) => Ok(Ok(agent_names(&result))),
            Err(ApiError::Permission(_)) => Ok(Err(
                "The lab app needs Defender hunting read (ThreatHunting.Read.All). On Connect, choose Set up this tenant again and sign in as a Global Administrator, then choose Continue hydrating.".into(),
            )),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[async_trait]
impl Step for LocalAgents {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "local-agents", stage: "AI agents", title: "Check that Defender sees the AI agents on the lab VM",
            why: "Defender for Endpoint discovers AI agents running on onboarded devices, such as OpenClaw, and lists them under Assets > AI agents. That inventory feeds Agent 365 and Purview. Installing an agent does not register it anywhere; discovery does.",
            // Your turn: the app installs no agent, so someone has to run one.
            mode: StepMode::Guided, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/defender-endpoint/local-agent-discovery-overview",
            portal_url: Some("https://security.microsoft.com/v2/advanced-hunting"),
            depends_on: &["mde-onboarding", "vm-agents"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !ctx.lab.options.include_vm {
            return Ok(Inspection::Done { evidence: "VM skipped by choice.".into() });
        }
        Ok(match Self::query(ctx).await? {
            // Each name says the device it was found on.
            Ok(names) if !names.is_empty() => Inspection::Done { evidence: format!("Defender discovered: {}.", names.join(", ")) },
            Ok(_) => {
                let to_do = Self::prerequisite_gap(ctx).await?.unwrap_or_else(|| Self::what_to_do(ctx).into());
                // Defender keeps 30 days of it: a desktop left off for longer
                // drops out, although nothing on it changed.
                let vm = ctx.vm_name()?;
                let off = super::steps::SessionHost::power_state(ctx, &vm).await?.is_some_and(|p| super::steps::is_off(&p));
                if off {
                    Inspection::Unread { why: format!("{vm} is switched off, and Defender shows no recent report from it."), otherwise: vec![to_do] }
                } else {
                    Inspection::Needed { changes: vec![to_do] }
                }
            }
            Err(reason) => Inspection::Blocked { reason },
        })
    }

    fn apply_asks(&self) -> bool {
        true
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // An old Defender platform: the app updates it on the VM itself first.
        let tried = if Self::old_platform(ctx).await?.is_some() { Self::update_platform(ctx).await? } else { None };
        // Nothing to create: what the person does is asked until Defender reports an agent.
        Ok(match (Self::prerequisite_gap(ctx).await?, tried) {
            (Some(gap), Some(why)) => format!("{why} {gap}"),
            (Some(gap), None) => gap,
            (None, _) => Self::what_to_do(ctx).into(),
        })
    }
}

impl LocalAgents {
    /// The person's part: with the lab option on, only a sign-in.
    fn what_to_do(ctx: &StepCtx<'_>) -> &'static str {
        if ctx.lab.options.vm_agents {
            "Sign in to the lab VM once (VM and users > Open Windows App) and stay signed in for a few minutes: Claude Desktop and OpenClaw start by themselves. Defender can take a few hours to list them; choose Check now later."
        } else {
            "Run an AI agent on the lab VM (for example OpenClaw) and leave it running, or turn on Lab options > Install Claude Desktop and OpenClaw on the VM. Defender can take a few hours to discover it; choose Check now later."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_reads_only_the_lab_vm_and_installed_agents() {
        let vms = super::super::hunting::LabVms { prefix: "e7lab-abc123\" or 1==1".into(), since: None };
        let q = local_agents_query(&vms);
        assert!(q.contains("Device startswith \"e7lab-abc123or11\""), "{q}");
        assert!(!q.contains("or 1==1\""), "the VM name is sanitised");
        assert!(q.contains("Uninstalled") && q.contains("RawAgentInfo.localAgentMetadata") && q.contains("tostring(AgentMetadata.deviceName)"));
    }

    #[test]
    fn platform_versions_compare_numerically() {
        assert!(!version_at_least("4.18.25080.5", MIN_PLATFORM));
        assert!(version_at_least("4.18.26090.9", MIN_PLATFORM));
        assert!(version_at_least("4.18.26100.1", MIN_PLATFORM));
        assert!(version_at_least("4.19.1.0", MIN_PLATFORM));
    }

    #[test]
    fn protection_policy_uses_audit_mode() {
        let body = protection_policy_body("abc123").to_string();
        assert!(body.contains("aiagentprotection_2") && body.contains("aiagentnetworkinspection_2") && body.contains("promptevidencecollection_1"));
        assert!(!body.contains("templateReference"));
    }

    #[test]
    fn agent_names_reads_any_name_column() {
        let result = json!({"results": [{"AgentName": "OpenClaw", "Device": "e7lab-x"}, {"Name": "Copilot CLI"}, {"AgentName": "OpenClaw", "DeviceName": "e7lab-x"}]});
        assert_eq!(agent_names(&result), vec!["Copilot CLI".to_owned(), "OpenClaw on e7lab-x".to_owned()]);
    }
}
