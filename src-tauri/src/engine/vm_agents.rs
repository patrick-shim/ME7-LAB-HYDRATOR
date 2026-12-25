//! Lab option: Claude Desktop and OpenClaw on the lab VM, so Defender has AI
//! agents to discover. Intune installs them with a platform script (the way
//! a real rollout would); when Intune has not run it within a few minutes,
//! the app runs the same script on the VM with Azure Run Command. Either
//! way the app then checks the VM itself, including a test start of the
//! OpenClaw gateway, before the step counts as done.

use super::answers::field;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{ApiError, Method, GRAPH};
use async_trait::async_trait;
use base64::Engine as _;
use serde_json::{json, Value};
use std::time::Duration;

/// Installs both agents for every user of the VM and starts them when
/// someone signs in. Safe to run again: it only adds what is missing.
/// Runs as SYSTEM (Intune or Run Command).
/// The OpenClaw release the lab installs and checks for. Only this package
/// is pinned: its own dependencies resolve within their version ranges on
/// the day of the install, as with any `npm install`. With npm 11.16 or
/// later only OpenClaw's own install script may run; an older npm runs its
/// dependencies' scripts too (on the lab VM only). Raise it after testing a
/// newer one.
pub const OPENCLAW_VERSION: &str = "2026.12.12";

pub const INSTALL_SCRIPT: &str = r#"# Microsoft ME7 Lab Hydrator: installs Claude Desktop and OpenClaw on this lab VM for every
# user and starts both when someone signs in. Running it again adds only what is missing.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$root = Join-Path $env:ProgramData 'ME7Lab'
# Any user may make folders and files in ProgramData. A folder that somebody
# other than Windows or an administrator made is set aside, and from here on
# only SYSTEM and administrators can change what runs from this one.
if ((Test-Path $root) -and (Get-Acl $root).GetOwner([System.Security.Principal.SecurityIdentifier]).Value -notin 'S-1-5-18', 'S-1-5-32-544') {
    Rename-Item -Path $root -NewName "ME7Lab-set-aside-$(Get-Date -Format yyyyMMddHHmmss)"
}
New-Item -ItemType Directory -Force -Path $root | Out-Null
icacls.exe $root /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-32-545:(OI)(CI)RX' | Out-Null
if ($LASTEXITCODE -ne 0) { throw "The folder $root could not be limited to administrators (icacls ended with code $LASTEXITCODE)." }
$log = Join-Path $root 'agents-install.log'
function Say([string]$m) { Add-Content -Path $log -Value "$(Get-Date -Format s) $m"; Write-Output $m }
# Windows PowerShell stops on a program's warnings when they are redirected; run programs with Continue.
function Invoke-Program([scriptblock]$block) { $keep = $ErrorActionPreference; $ErrorActionPreference = 'Continue'; try { & $block } finally { $ErrorActionPreference = $keep } }
# Intune and the app may both run this script: one at a time.
$mutex = New-Object System.Threading.Mutex($false, 'Global\ME7LabAgentsInstall')
if (-not $mutex.WaitOne([TimeSpan]::FromMinutes(30))) { throw 'Another install of the lab agents is still running after 30 minutes.' }
try {
    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }

    # 1. Claude Desktop: Anthropic's MSIX, staged for every user of this computer.
    if (Get-AppxProvisionedPackage -Online | Where-Object { $_.DisplayName -like '*Claude*' }) {
        Say 'Claude Desktop: already installed for every user.'
    } else {
        $msix = Join-Path $root 'Claude.msix'
        Remove-Item $msix -Force -ErrorAction SilentlyContinue
        Invoke-WebRequest -UseBasicParsing -Uri "https://claude.ai/api/desktop/win32/$arch/msix/latest/redirect" -OutFile $msix
        Add-AppxProvisionedPackage -Online -PackagePath $msix -SkipLicense -Regions 'all' | Out-Null
        Remove-Item $msix -Force -ErrorAction SilentlyContinue
        if (-not (Get-AppxProvisionedPackage -Online | Where-Object { $_.DisplayName -like '*Claude*' })) { throw 'Claude Desktop is not listed for every user after installing it.' }
        Say 'Claude Desktop: installed for every user.'
    }

    # 2. Node.js 24 LTS, which OpenClaw runs on (24.16 or later, or 26.1 or later).
    $nodeDir = Join-Path $env:ProgramFiles 'nodejs'
    $node = Join-Path $nodeDir 'node.exe'
    function Test-Node {
        if (-not (Test-Path $node)) { return $false }
        $v = [version]((& $node --version).Trim().TrimStart('v'))
        return (($v.Major -eq 24 -and $v -ge [version]'24.16.0') -or $v -ge [version]'26.1.0')
    }
    if (Test-Node) {
        Say "Node.js $(& $node --version): already installed."
    } else {
        $index = Invoke-RestMethod -UseBasicParsing -Uri 'https://nodejs.org/dist/index.json'
        $pick = $index | Where-Object { $_.lts -and $_.version -like 'v24.*' -and $_.files -contains "win-$arch-msi" } | Select-Object -First 1
        if (-not $pick) { throw 'nodejs.org lists no Node.js 24 LTS installer for this computer.' }
        $file = "node-$($pick.version)-$arch.msi"
        $msi = Join-Path $root $file
        Remove-Item $msi -Force -ErrorAction SilentlyContinue
        Invoke-WebRequest -UseBasicParsing -Uri "https://nodejs.org/dist/$($pick.version)/$file" -OutFile $msi
        $sums = (Invoke-WebRequest -UseBasicParsing -Uri "https://nodejs.org/dist/$($pick.version)/SHASUMS256.txt").Content
        $want = ($sums -split "`n" | Where-Object { $_.Trim().EndsWith(" $file") } | Select-Object -First 1)
        if (-not $want -or (Get-FileHash -Algorithm SHA256 $msi).Hash -ne ($want.Trim() -split '\s+')[0].ToUpper()) {
            Remove-Item $msi -Force -ErrorAction SilentlyContinue
            throw "The Node.js installer does not match the checksum nodejs.org lists for $file."
        }
        for ($try = 1; $try -le 10; $try++) {
            $p = Start-Process msiexec.exe -ArgumentList '/i', "`"$msi`"", '/qn', '/norestart' -Wait -PassThru
            if ($p.ExitCode -ne 1618) { break }
            Say 'Windows Installer is busy with another install; trying again in 30 seconds.'
            Start-Sleep -Seconds 30
        }
        Remove-Item $msi -Force -ErrorAction SilentlyContinue
        if ($p.ExitCode -notin 0, 3010) { throw "The Node.js installer ended with code $($p.ExitCode)." }
        if (-not (Test-Node)) { throw 'Node.js is not usable after installing it.' }
        Say "Node.js $(& $node --version): installed."
    }

    # 3. OpenClaw, from npm, next to Node.js so it is on every user's PATH.
    $env:Path = "$nodeDir;$env:Path"
    $npm = Join-Path $nodeDir 'npm.cmd'
    $claw = Join-Path $nodeDir 'openclaw.cmd'
    # The release the lab is tested with: another version is replaced by it.
    $want = '2026.12.12'
    $have = if (Test-Path $claw) { "$(Invoke-Program { & $claw --version 2>$null } | Select-Object -Last 1)".Trim() } else { '' }
    if ($have -like "*$want*") {
        Say "$($have): already installed."
    } else {
        if ($have) { Say "Replacing $have with the tested release $want." }
        $npmArgs = @('install', '--global', '--prefix', $nodeDir, "openclaw@$want", '--no-fund', '--no-audit')
        # npm 11.16 and later runs a package's install scripts only when allowed.
        if ([version]("$(Invoke-Program { & $npm --version 2>$null } | Select-Object -Last 1)".Trim()) -ge [version]'11.16.0') { $npmArgs += '--allow-scripts=openclaw' }
        Invoke-Program { & $npm @npmArgs 2>&1 | ForEach-Object { Add-Content -Path $log -Value "$_" } }
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path $claw)) { throw "npm could not install OpenClaw (exit code $LASTEXITCODE); the details are in $log." }
        Say "OpenClaw $(Invoke-Program { & $claw --version 2>$null } | Select-Object -Last 1): installed."
    }

    # 4. Start both for whoever signs in: Claude Desktop, and the OpenClaw
    #    gateway (the agent's always-on process) on its standard local port.
    $start = Join-Path $root 'start-agents.ps1'
    Remove-Item $start -Force -ErrorAction SilentlyContinue
    Set-Content -Path $start -Encoding UTF8 -Value @'
# Microsoft ME7 Lab Hydrator: starts the lab's AI agents for the person who signed in.
$log = Join-Path $env:LOCALAPPDATA 'ME7Lab\start-agents.log'
New-Item -ItemType Directory -Force -Path (Split-Path $log) | Out-Null
function Say([string]$m) { Add-Content -Path $log -Value "$(Get-Date -Format s) $m" }
# Windows adds the staged Claude Desktop to each person at their first sign-in; that can take a minute.
$pkg = $null
for ($i = 0; $i -lt 24 -and -not $pkg; $i++) {
    $pkg = Get-AppxPackage | Where-Object { $_.Name -like '*Claude*' } | Select-Object -First 1
    if (-not $pkg) { Start-Sleep -Seconds 5 }
}
if ($pkg) {
    if (Get-Process -Name 'claude' -ErrorAction SilentlyContinue) { Say 'Claude Desktop is already running.' } else {
        $app = (Get-AppxPackageManifest $pkg).Package.Applications.Application | Select-Object -First 1
        Start-Process "shell:AppsFolder\$($pkg.PackageFamilyName)!$($app.Id)"
        Say 'Started Claude Desktop.'
    }
} else { Say 'Claude Desktop is not installed for this user yet.' }
$claw = Join-Path $env:ProgramFiles 'nodejs\openclaw.cmd'
if (-not (Test-Path $claw)) { Say 'OpenClaw is not installed.'; exit 0 }
if (Get-NetTCPConnection -State Listen -LocalPort 18789 -ErrorAction SilentlyContinue) { Say 'The OpenClaw gateway is already running.'; exit 0 }
$out = Join-Path $env:LOCALAPPDATA 'ME7Lab\openclaw-gateway.log'
# cmd /c drops the outer quotes of a command that starts with one, so the whole line is quoted once more.
Start-Process -WindowStyle Hidden -FilePath "$env:ComSpec" -ArgumentList '/c', "`"`"$claw`" gateway run --allow-unconfigured > `"$out`" 2>&1`""
Say 'Started the OpenClaw gateway.'
'@
    $users = (New-Object System.Security.Principal.SecurityIdentifier 'S-1-5-32-545').Translate([System.Security.Principal.NTAccount]).Value
    $action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument "-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$start`""
    $trigger = New-ScheduledTaskTrigger -AtLogOn
    $principal = New-ScheduledTaskPrincipal -GroupId $users -RunLevel Limited
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew
    Register-ScheduledTask -TaskPath '\ME7Lab\' -TaskName 'Start AI agents' -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null
    Say 'Claude Desktop and OpenClaw start when someone signs in.'
} catch {
    Say "Not finished: $($_.Exception.Message)"
    throw
} finally {
    $mutex.ReleaseMutex()
}
"#;

/// Reads what is on the VM and test-starts the OpenClaw gateway for 40
/// seconds in a throwaway profile on a spare port. Prints one JSON line.
pub const CHECK_SCRIPT: &str = r#"$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
$r = [ordered]@{ claude = ''; node = ''; openclaw = ''; task = $false; gateway = '' }
$pkg = Get-AppxProvisionedPackage -Online | Where-Object { $_.DisplayName -like '*Claude*' } | Select-Object -First 1
if ($pkg) { $r.claude = "$($pkg.Version)" }
$nodeDir = Join-Path $env:ProgramFiles 'nodejs'
if (Test-Path "$nodeDir\node.exe") { $r.node = "$((& "$nodeDir\node.exe" --version))".Trim() }
$claw = Join-Path $nodeDir 'openclaw.cmd'
if (Test-Path $claw) { $r.openclaw = "$((& $claw --version 2>$null) | Select-Object -Last 1)".Trim() }
$r.task = [bool](Get-ScheduledTask -TaskPath '\ME7Lab\' -TaskName 'Start AI agents' -ErrorAction SilentlyContinue)
if ($r.openclaw) {
    $port = 18998
    $dir = Join-Path $env:TEMP "me7lab-gateway-test-$(Get-Random)"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $out = Join-Path $dir 'gateway.log'
    $cmd = "set `"USERPROFILE=$dir`"&& set `"HOME=$dir`"&& set `"PATH=$nodeDir;%PATH%`"&& `"$claw`" gateway run --allow-unconfigured --port $port > `"$out`" 2>&1"
    Start-Process -WindowStyle Hidden -FilePath "$env:ComSpec" -ArgumentList '/c', $cmd | Out-Null
    for ($i = 0; $i -lt 20 -and -not $r.gateway; $i++) {
        Start-Sleep -Seconds 2
        if (Get-NetTCPConnection -State Listen -LocalPort $port -ErrorAction SilentlyContinue) { $r.gateway = 'ok' }
    }
    if (-not $r.gateway) {
        $tail = if (Test-Path $out) { (Get-Content $out -Tail 6) -join ' | ' } else { 'no output' }
        $r.gateway = "did not start within 40 seconds: $tail"
    }
    Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like "*--port $port*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 2
    Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
}
$r | ConvertTo-Json -Compress
"#;

pub fn script_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("ME7 Lab {lab_id} AI agents (Claude Desktop and OpenClaw)"))
}

/// "<vm>|<time>": the VM where the app last saw both agents working.
const VERIFIED: &str = "vmAgentsVerified";

#[cfg(not(test))]
mod timing {
    use std::time::Duration;
    /// How long the app gives Intune to run the script before running it itself.
    pub const INTUNE_WAIT: Duration = Duration::from_secs(10 * 60);
    pub const INTUNE_POLL: Duration = Duration::from_secs(60);
    pub const VM_POLL: Duration = Duration::from_secs(15);
    pub const RUN_POLL: Duration = Duration::from_secs(20);
}
#[cfg(test)]
mod timing {
    use std::time::Duration;
    pub const INTUNE_WAIT: Duration = Duration::ZERO;
    pub const INTUNE_POLL: Duration = Duration::from_millis(1);
    pub const VM_POLL: Duration = Duration::from_millis(1);
    pub const RUN_POLL: Duration = Duration::from_millis(1);
}

/// What the check found on the VM.
#[derive(Debug, Default, PartialEq)]
pub struct VmCheck {
    pub claude: String,
    pub node: String,
    pub openclaw: String,
    pub task: bool,
    pub gateway: String,
}

impl VmCheck {
    /// The check's JSON line, wherever it is in the output.
    pub fn parse(output: &str) -> Option<Self> {
        let line = output.lines().rev().map(str::trim).find(|l| l.starts_with('{'))?;
        let v: Value = serde_json::from_str(line).ok()?;
        Some(Self { claude: field(&v, "claude"), node: field(&v, "node"), openclaw: field(&v, "openclaw"), task: v.get("task").and_then(Value::as_bool).unwrap_or(false), gateway: field(&v, "gateway") })
    }

    /// What is still missing, one whole sentence each; empty when all is in place.
    pub fn gaps(&self) -> Vec<String> {
        let mut gaps = Vec::new();
        if self.claude.is_empty() {
            gaps.push("Claude Desktop is not installed for every user.".to_owned());
        }
        if self.openclaw.is_empty() {
            gaps.push(if self.node.is_empty() { "Node.js and OpenClaw are not installed.".to_owned() } else { "OpenClaw is not installed.".to_owned() });
        } else if !self.openclaw.contains(OPENCLAW_VERSION) {
            gaps.push(format!("OpenClaw {} is installed, not the tested release {OPENCLAW_VERSION}.", self.openclaw.trim_start_matches("OpenClaw ").trim()));
        } else if self.gateway.is_empty() {
            gaps.push("OpenClaw is installed, but its gateway was not tested.".to_owned());
        } else if self.gateway != "ok" {
            // The check writes "did not start within 40 seconds: <the gateway's last words>".
            let said = self.gateway.split_once("seconds:").map_or(self.gateway.as_str(), |(_, said)| said).trim().trim_end_matches('.');
            gaps.push(format!("OpenClaw is installed, but its gateway did not start within 40 seconds. It said: {said}."));
        }
        if !self.task {
            gaps.push("The sign-in task that starts both agents is missing.".to_owned());
        }
        gaps
    }
}

pub struct VmAgents;

/// What a managed Run Command gets besides its script.
#[derive(Default)]
pub(super) struct RunInput<'a> {
    pub parameters: &'a [(&'a str, &'a str)],
    /// Passwords and the like: sent as protected parameters, never shown back.
    pub secrets: &'a [(&'a str, &'a str)],
    /// Run as this account (user, password) instead of SYSTEM.
    pub run_as: Option<(&'a str, &'a str)>,
}

/// Why a Run Command did not finish.
struct Ended {
    said: String,
    /// The VM ended the script and says no reason: a restart in the middle.
    cut_short: bool,
}

impl From<String> for Ended {
    fn from(said: String) -> Self {
        Self { said, cut_short: false }
    }
}

impl From<ApiError> for Ended {
    fn from(e: ApiError) -> Self {
        String::from(e).into()
    }
}

impl From<Ended> for String {
    fn from(ended: Ended) -> Self {
        ended.said
    }
}

/// What to do when a Run Command for the AI agents fails.
fn again(lab_id: &str) -> String {
    format!("The VM keeps a log in {}. Choose Continue hydrating; the script only adds what is missing.", install_log(lab_id))
}

fn install_log(lab_id: &str) -> String {
    super::naming::named(lab_id, r"C:\ProgramData\ME7Lab\agents-install.log")
}

impl VmAgents {
    fn vm_url(ctx: &StepCtx<'_>, vm: &str) -> String {
        format!("{}/providers/Microsoft.Compute/virtualMachines/{vm}", ctx.lab.rg_url())
    }

    /// Starts the VM if it is stopped, and waits until its Azure agent can
    /// take a Run Command.
    pub(super) async fn ensure_running(ctx: &StepCtx<'_>, vm: &str, starting: String) -> Result<(), String> {
        Self::ensure_running_at(ctx, &Self::vm_url(ctx, vm), vm, starting).await
    }

    /// As [`Self::ensure_running`], for the VM at `vm_url` (its ARM address
    /// without api-version), which may be in another resource group.
    pub(super) async fn ensure_running_at(ctx: &StepCtx<'_>, vm_url: &str, vm: &str, starting: String) -> Result<(), String> {
        let view = format!("{vm_url}/instanceView?api-version=2024-03-01");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15 * 60);
        let mut started = false;
        loop {
            let iv = ctx.api.get(&view).await?;
            let codes: Vec<String> = iv.get("statuses").and_then(Value::as_array).map(|a| a.iter().map(|x| field(x, "code")).collect()).unwrap_or_default();
            let running = codes.iter().any(|c| c == "PowerState/running");
            let agent_ready = iv.pointer("/vmAgent/statuses").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| field(x, "displayStatus").eq_ignore_ascii_case("Ready")));
            if running && agent_ready {
                return Ok(());
            }
            let stopped = codes.iter().any(|c| c == "PowerState/deallocated" || c == "PowerState/stopped");
            if stopped && !started {
                ctx.note(&starting);
                ctx.api.call(Method::Post, &format!("{vm_url}/start?api-version=2024-03-01"), None).await?;
                started = true;
            }
            if tokio::time::Instant::now() > deadline {
                return Err(format!("{vm} was not running with its Azure agent ready after 15 minutes. Check it on VM and users, then choose Continue hydrating."));
            }
            ctx.note(format!("Waiting for {vm} to be running with its Azure agent ready…"));
            super::stop::pause(&ctx.lab.lab_id, timing::VM_POLL).await?;
        }
    }

    /// Restarts the running VM and waits until its Azure agent can take a
    /// Run Command again.
    pub(super) async fn restart(ctx: &StepCtx<'_>, vm: &str, why: String) -> Result<(), String> {
        Self::restart_at(ctx, &Self::vm_url(ctx, vm), vm, why).await
    }

    /// As [`Self::restart`], for the VM at `vm_url` (its ARM address
    /// without api-version), which may be in another resource group.
    pub(super) async fn restart_at(ctx: &StepCtx<'_>, url: &str, vm: &str, why: String) -> Result<(), String> {
        ctx.note(&why);
        ctx.api.call(Method::Post, &format!("{url}/restart?api-version=2024-03-01"), None).await?;
        // It reads as running for a moment after the restart is asked: let it go down first.
        super::stop::pause(&ctx.lab.lab_id, timing::VM_POLL * 6).await?;
        Self::ensure_running_at(ctx, url, vm, format!("Starting {vm} again after the restart…")).await
    }

    /// Runs `script` on the lab VM as SYSTEM with Azure Run Command and
    /// returns its output. The command is removed afterwards. Whoever uses
    /// the VM can restart it at any time: a script that a restart cut short
    /// runs once more, so `script` must be safe to run again.
    pub(super) async fn run_on_vm(ctx: &StepCtx<'_>, vm: &str, what: &str, script: &str, timeout: Duration, again: &str) -> Result<String, String> {
        let url = Self::vm_url(ctx, vm);
        match Self::run_once(ctx, &url, vm, what, script, &RunInput::default(), timeout, again).await {
            Err(ended) if ended.cut_short => {
                ctx.note(format!("{vm} stopped the script before it finished, as when someone restarts it. Waiting for {vm}, then running it once more: {what}…"));
                Self::ensure_running_at(ctx, &url, vm, format!("Starting {vm} again…")).await?;
                Ok(Self::run_once(ctx, &url, vm, what, script, &RunInput::default(), timeout, again).await?)
            }
            other => Ok(other?),
        }
    }

    /// As [`Self::run_on_vm`], for the VM at `vm_url` (its ARM address
    /// without api-version), which may be in another resource group.
    pub(super) async fn run_at(ctx: &StepCtx<'_>, vm_url: &str, vm: &str, what: &str, script: &str, timeout: Duration, again: &str) -> Result<String, String> {
        Self::run_with(ctx, vm_url, vm, what, script, &RunInput::default(), timeout, again).await
    }

    /// As [`Self::run_at`], with the script's parameters, its secret ones
    /// (Azure never shows them back, and the command is deleted afterwards)
    /// and, when given, the account it runs as instead of SYSTEM.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_with(ctx: &StepCtx<'_>, vm_url: &str, vm: &str, what: &str, script: &str, input: &RunInput<'_>, timeout: Duration, again: &str) -> Result<String, String> {
        Ok(Self::run_once(ctx, vm_url, vm, what, script, input, timeout, again).await?)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_once(ctx: &StepCtx<'_>, vm_url: &str, vm: &str, what: &str, script: &str, input: &RunInput<'_>, timeout: Duration, again: &str) -> Result<String, Ended> {
        let name = super::naming::named(&ctx.lab.lab_id, format!("me7lab-{}-{}", what.split_whitespace().next().unwrap_or("run").to_ascii_lowercase(), chrono::Utc::now().format("%Y%m%d%H%M%S")));
        let url = format!("{vm_url}/runCommands/{name}?api-version=2024-07-01");
        let pairs = |list: &[(&str, &str)]| list.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect::<Vec<_>>();
        let mut properties = json!({
            "source": { "script": super::naming::named(&ctx.lab.lab_id, script) },
            "asyncExecution": false,
            "timeoutInSeconds": timeout.as_secs(),
            "treatFailureAsDeploymentFailure": false
        });
        if !input.parameters.is_empty() {
            properties["parameters"] = json!(pairs(input.parameters));
        }
        if !input.secrets.is_empty() {
            for (_, value) in input.secrets {
                crate::activitylog::hide(value);
            }
            properties["protectedParameters"] = json!(pairs(input.secrets));
        }
        if let Some((user, password)) = input.run_as {
            crate::activitylog::hide(password);
            properties["runAsUser"] = json!(user);
            properties["runAsPassword"] = json!(password);
        }
        ctx.api.call(Method::Put, &url, Some(json!({ "location": ctx.lab.options.region, "properties": properties }))).await?;
        let view = url.replace("?api-version", "?$expand=instanceView&api-version");
        let started = tokio::time::Instant::now();
        let deadline = started + timeout + Duration::from_secs(5 * 60);
        let result = loop {
            super::stop::pause(&ctx.lab.lab_id, timing::RUN_POLL).await?;
            let rc = ctx.api.get(&view).await?;
            let state = rc.pointer("/properties/instanceView/executionState").and_then(Value::as_str).unwrap_or("").to_owned();
            if matches!(state.as_str(), "Succeeded" | "Failed" | "TimedOut" | "Canceled") {
                break rc;
            }
            if tokio::time::Instant::now() > deadline {
                return Err(format!("Not finished on {vm} after {} minutes: {what}. Choose Continue hydrating; the app picks up what is already done.", (timeout.as_secs() + 300) / 60).into());
            }
            ctx.note(format!("Still running on {vm} ({} min so far): {what}…", started.elapsed().as_secs() / 60));
        };
        let iv = result.pointer("/properties/instanceView").cloned().unwrap_or(Value::Null);
        let state = field(&iv, "executionState");
        let exit = iv.get("exitCode").and_then(Value::as_i64).unwrap_or(-1);
        let output = field(&iv, "output");
        let error = field(&iv, "error");
        // Tidy only: the VM's run commands go with the VM on Dehydrate.
        let _ = ctx.api.delete(&url).await;
        if state == "Succeeded" && exit == 0 {
            return Ok(output);
        }
        // A script that fails by itself always writes why to its error stream.
        if state == "Failed" && error.trim().is_empty() {
            return Err(Ended {
                said: format!("Ended on {vm} with {state} (exit code {exit}): {what}. It gave no reason, as when {vm} restarts in the middle. {again}"),
                cut_short: true,
            });
        }
        let detail: Vec<&str> = error.lines().chain(output.lines()).map(str::trim).filter(|l| !l.is_empty()).take(6).collect();
        Err(format!(
            "Ended on {vm} with {state} (exit code {exit}): {what}. It said: {}. {again}",
            if detail.is_empty() { "no output".to_owned() } else { detail.join(" | ") }
        )
        .into())
    }

    /// Runs `script` on the VM as SYSTEM with the VM's Run Command action
    /// (RunPowerShellScript) and returns what it printed. Defender for
    /// Endpoint raised the EDR detection test's alert when this action's
    /// handler ran the test, and none when a managed run command
    /// ([`Self::run_on_vm`]) did (2026-12-19).
    pub(super) async fn run_action_on_vm(ctx: &StepCtx<'_>, vm: &str, what: &str, script: &str, timeout: Duration, again: &str) -> Result<String, String> {
        let url = format!("{}/runCommand?api-version=2024-07-01", Self::vm_url(ctx, vm));
        let lines: Vec<&str> = script.lines().collect();
        let (_, follow) = ctx.api.start(Method::Post, &url, Some(json!({ "commandId": "RunPowerShellScript", "script": lines }))).await?;
        let follow = follow.ok_or_else(|| format!("Azure took the request on {vm} but did not say where to follow it: {what}. {again}"))?;
        let started = tokio::time::Instant::now();
        let deadline = started + timeout + Duration::from_secs(5 * 60);
        loop {
            super::stop::pause(&ctx.lab.lab_id, timing::RUN_POLL).await?;
            let answer = ctx.api.get(&follow).await?;
            if let Some(found) = action_output(&answer) {
                return found.map_err(|said| format!("Ended on {vm} with an error: {what}. It said: {said}. {again}"));
            }
            if tokio::time::Instant::now() > deadline {
                return Err(format!("Not finished on {vm} after {} minutes: {what}. {again}", (timeout.as_secs() + 300) / 60));
            }
            ctx.note(format!("Still running on {vm} ({} min so far): {what}…", started.elapsed().as_secs() / 60));
        }
    }

    /// Intune's run state of the script on the VM: success, fail, pending or none.
    pub(super) async fn intune_state(ctx: &StepCtx<'_>, script_id: &str, vm: &str) -> Result<Option<String>, String> {
        let states = ctx
            .api
            .list(&format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts/{script_id}/deviceRunStates?$expand=managedDevice($select=deviceName)"))
            .await?;
        Ok(states
            .iter()
            .find(|r| r.pointer("/managedDevice/deviceName").and_then(Value::as_str).is_some_and(|d| d.eq_ignore_ascii_case(vm)))
            .map(|r| field(r, "runState")))
    }
}

#[async_trait]
impl Step for VmAgents {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "vm-agents", stage: "AI agents", title: "Install Claude Desktop and OpenClaw on the lab VM",
            why: "Defender discovers AI agents that run on onboarded devices. Intune installs Claude Desktop and OpenClaw on the lab VM for every user, the way you would roll them out to real devices, and both start when someone signs in. If Intune has not run the install within 10 minutes, the app runs it on the VM itself with Azure Run Command, then checks the VM, including a test start of OpenClaw.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/defender-endpoint/discover-local-ai-agents",
            portal_url: Some("https://intune.microsoft.com/#view/Microsoft_Intune_DeviceSettings/DevicesMenu/~/powershell"),
            depends_on: &["intune-enrollment"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !ctx.lab.options.include_vm {
            return Ok(Inspection::Done { evidence: "VM skipped by choice.".into() });
        }
        let name = script_name(&ctx.lab.lab_id);
        if !ctx.lab.options.vm_agents {
            // Turning the option off removes nothing: say what an earlier run left assigned.
            return Ok(Inspection::Done {
                evidence: match super::gsa::earlier_script(ctx, &name).await? {
                    super::gsa::Earlier::Assigned => format!(
                        "Not chosen: Lab options > Install Claude Desktop and OpenClaw on the VM is off. The Intune script '{name}' from an earlier run is still assigned to {}, so Intune installs both again on a lab VM that is built again. To stop that, delete the script in the Intune admin center (Devices > Scripts and remediations > Platform scripts); Dehydrate removes it too. What is installed on the VM stays until the VM is built again.",
                        ctx.lab.group_name()
                    ),
                    super::gsa::Earlier::Unread => format!(
                        "Not chosen: Lab options > Install Claude Desktop and OpenClaw on the VM is off. An earlier run assigned the Intune script '{name}' to {}, and Intune could not be read just now to see whether it is still there. While it is, Intune installs both again on a lab VM that is built again. To stop that, delete the script in the Intune admin center (Devices > Scripts and remediations > Platform scripts); Dehydrate removes it too. What is installed on the VM stays until the VM is built again.",
                        ctx.lab.group_name()
                    ),
                    super::gsa::Earlier::Nothing => "Not chosen: Lab options > Install Claude Desktop and OpenClaw on the VM is off.".into(),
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
        let vm = ctx.vm_name()?;
        let group_id = ctx.output("groupId")?.unwrap_or_default();
        let assigned = scripts.iter().find(|x| field(x, "displayName") == name).is_some_and(|script| {
            script
                .get("assignments")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.pointer("/target/groupId").and_then(Value::as_str) == Some(group_id.as_str())))
        });
        if !assigned {
            return Ok(Inspection::Needed { changes: vec![format!("Intune script '{name}', assigned to {}, then install and check both agents on {vm}", ctx.lab.group_name())] });
        }
        // Checked on this VM, after it was built (a rebuilt VM starts empty).
        let built = ctx.output(super::hunting::VM_BUILT_AT)?.unwrap_or_default();
        let checked = ctx.output(VERIFIED)?.and_then(|v| v.split_once('|').map(|(m, t)| (m.to_owned(), t.to_owned())));
        let time = |t: &str| chrono::DateTime::parse_from_rfc3339(t).ok();
        Ok(match checked {
            Some((machine, at)) if machine.eq_ignore_ascii_case(&vm) && (built.is_empty() || time(&at) >= time(&built)) => Inspection::Done {
                evidence: format!("Claude Desktop and OpenClaw are installed on {vm} for every user (checked {at}) and start when someone signs in."),
            },
            _ => Inspection::Needed { changes: vec![format!("Install and check Claude Desktop and OpenClaw on {vm}")] },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let vm = ctx.vm_name()?;
        let name = script_name(&ctx.lab.lab_id);
        let description = super::naming::named(&ctx.lab.lab_id, format!("Installs Claude Desktop and OpenClaw on {} devices for every user and starts them at sign-in. Managed by Microsoft ME7 Lab Hydrator.", ctx.lab.group_name()));
        let script = super::naming::named(&ctx.lab.lab_id, INSTALL_SCRIPT);
        let script_id = super::gsa::ensure_platform_script(ctx, &name, &description, "install-ai-agents.ps1", &script).await?;
        // A script made by an earlier version: bring it up to date.
        let ours = base64::engine::general_purpose::STANDARD.encode(&script);
        let url = format!("{GRAPH}/beta/deviceManagement/deviceManagementScripts/{script_id}");
        if let Some(current) = ctx.api.get_opt(&url).await? {
            if field(&current, "scriptContent") != ours {
                ctx.api.call(Method::Patch, &url, Some(json!({ "@odata.type": "#microsoft.graph.deviceManagementScript", "scriptContent": ours }))).await?;
                ctx.note("Updated the Intune script to the current version.");
            }
        }

        Self::ensure_running(ctx, &vm, format!("The lab VM {vm} is stopped. Starting it to install the AI agents; it shuts down again at the lab's daily shutdown time.")).await?;
        let check = |output: String| VmCheck::parse(&output).ok_or_else(|| format!("The check on {vm} gave no result: {}", output.chars().take(300).collect::<String>()));
        let first = check(Self::run_on_vm(ctx, &vm, "Checking the AI agents", CHECK_SCRIPT, Duration::from_secs(10 * 60), &again(&ctx.lab.lab_id)).await?)?;
        let mut how = "already in place";
        let mut found = first;
        if !found.gaps().is_empty() {
            // Give Intune its chance first: that is the path a real rollout takes.
            let deadline = tokio::time::Instant::now() + timing::INTUNE_WAIT;
            let mut intune = Self::intune_state(ctx, &script_id, &vm).await?;
            while !matches!(intune.as_deref(), Some("success" | "fail" | "scriptError")) && tokio::time::Instant::now() < deadline {
                ctx.note(format!("Waiting for Intune to run the install on {vm} (up to 10 minutes; Intune says: {}).", intune.as_deref().unwrap_or("not started yet")));
                super::stop::pause(&ctx.lab.lab_id, timing::INTUNE_POLL).await?;
                intune = Self::intune_state(ctx, &script_id, &vm).await?;
            }
            if intune.as_deref() == Some("success") {
                found = check(Self::run_on_vm(ctx, &vm, "Checking the AI agents", CHECK_SCRIPT, Duration::from_secs(10 * 60), &again(&ctx.lab.lab_id)).await?)?;
                how = "installed by Intune";
            }
            if !found.gaps().is_empty() {
                ctx.note(match intune.as_deref() {
                    Some("success") => format!("Intune ran the install, but it is not complete: {} Installing directly on {vm} now.", found.gaps().join(" ")),
                    Some(state) => format!("Intune reports '{state}' for the install on {vm}; installing directly with Azure Run Command."),
                    None => format!("Intune has not run the install on {vm} yet; installing directly with Azure Run Command so the lab is ready now."),
                });
                Self::run_on_vm(ctx, &vm, "Installing the AI agents", INSTALL_SCRIPT, Duration::from_secs(40 * 60), &again(&ctx.lab.lab_id)).await?;
                found = check(Self::run_on_vm(ctx, &vm, "Checking the AI agents", CHECK_SCRIPT, Duration::from_secs(10 * 60), &again(&ctx.lab.lab_id)).await?)?;
                how = "installed by the app with Azure Run Command";
            }
        }
        let gaps = found.gaps();
        if !gaps.is_empty() {
            return Err(format!("Not complete on {vm}: {} The VM keeps a log in {}. Choose Continue hydrating; the install only adds what is missing.", gaps.join(" "), install_log(&ctx.lab.lab_id)));
        }
        ctx.set_output(VERIFIED, &format!("{vm}|{}", chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)))?;
        Ok(format!(
            "Claude Desktop {} and OpenClaw {} (on Node.js {}) are on {vm} for every user, {how}; OpenClaw's gateway started in a test. Both start when someone signs in: sign in to the VM once so Defender sees them running.",
            found.claude, found.openclaw.trim_start_matches("OpenClaw ").trim(), found.node
        ))
    }
}

/// What a Run Command action printed, once it has finished (its error
/// stream when it printed nothing else): None while Azure still runs it. Its Location answers with the output itself, its
/// Azure-AsyncOperation with a status and the output under properties.
fn action_output(answer: &Value) -> Option<Result<String, String>> {
    let status = answer.get("status").and_then(Value::as_str).unwrap_or_default();
    if matches!(status, "Failed" | "Canceled") {
        let said = answer.pointer("/error/message").and_then(Value::as_str).unwrap_or(status);
        return Some(Err(said.to_owned()));
    }
    let parts = answer.get("value").or_else(|| answer.pointer("/properties/output/value")).and_then(Value::as_array)?;
    let printed = |stream: &str| {
        parts
            .iter()
            .filter(|p| p.get("code").and_then(Value::as_str).is_some_and(|c| c.contains(stream)))
            .filter_map(|p| p.get("message").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let error = printed("/StdErr/");
    let output = printed("/StdOut/");
    // A script that printed its result ran, whatever else it wrote to its error stream.
    Some(if !output.trim().is_empty() || error.trim().is_empty() { Ok(output) } else { Err(error.lines().map(str::trim).filter(|l| !l.is_empty()).take(6).collect::<Vec<_>>().join(" | ")) })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_run_command_action_is_read_from_either_answer_azure_gives() {
        use serde_json::json;
        assert_eq!(super::action_output(&json!(null)), None);
        assert_eq!(super::action_output(&json!({"status": "InProgress"})), None);
        // Its Location answers with the output itself.
        let location = json!({"value": [{"code": "ComponentStatus/StdOut/succeeded", "message": "SENSE=Running"}, {"code": "ComponentStatus/StdErr/succeeded", "message": ""}]});
        assert_eq!(super::action_output(&location), Some(Ok("SENSE=Running".to_owned())));
        let failed = json!({"status": "Failed", "error": {"code": "VMAgentStatusCommunicationError", "message": "VM has reported a failure when processing extension 'RunCommandWindows'."}});
        assert!(matches!(super::action_output(&failed), Some(Err(said)) if said.contains("RunCommandWindows")));
        let only_errors = json!({"properties": {"output": {"value": [{"code": "ComponentStatus/StdOut/succeeded", "message": ""}, {"code": "ComponentStatus/StdErr/succeeded", "message": "New-Item : Access is denied.\n\nAt line:3"}]}}});
        assert_eq!(super::action_output(&only_errors), Some(Err("New-Item : Access is denied. | At line:3".to_owned())));
    }

    use super::*;

    #[test]
    fn the_check_line_is_read_and_gaps_are_plain() {
        let all = VmCheck::parse("noise\n{\"claude\":\"1.2.3.0\",\"node\":\"v24.17.0\",\"openclaw\":\"OpenClaw 2026.12.12 (a1b2c3d)\",\"task\":true,\"gateway\":\"ok\"}\n").unwrap();
        assert!(all.gaps().is_empty(), "{:?}", all.gaps());
        let none = VmCheck::parse("{\"claude\":\"\",\"node\":\"\",\"openclaw\":\"\",\"task\":false,\"gateway\":\"\"}").unwrap();
        assert_eq!(none.gaps(), vec!["Claude Desktop is not installed for every user.", "Node.js and OpenClaw are not installed.", "The sign-in task that starts both agents is missing."]);
        let old = VmCheck { openclaw: "OpenClaw 2026.12.14 (f00)".into(), ..VmCheck::parse("{\"claude\":\"1\",\"node\":\"v24\",\"openclaw\":\"x\",\"task\":true,\"gateway\":\"ok\"}").unwrap() };
        assert_eq!(old.gaps(), vec!["OpenClaw 2026.12.14 (f00) is installed, not the tested release 2026.12.12."]);
        let broken = VmCheck { gateway: "did not start within 40 seconds: Error x".into(), ..all };
        assert_eq!(broken.gaps(), vec!["OpenClaw is installed, but its gateway did not start within 40 seconds. It said: Error x."]);
        assert!(VmCheck::parse("no json here").is_none());
    }

    #[test]
    fn the_scripts_are_idempotent_and_use_official_sources() {
        assert!(INSTALL_SCRIPT.contains("https://claude.ai/api/desktop/win32/$arch/msix/latest/redirect"));
        assert!(INSTALL_SCRIPT.contains("Add-AppxProvisionedPackage -Online -PackagePath $msix -SkipLicense -Regions 'all'"));
        assert!(INSTALL_SCRIPT.contains("https://nodejs.org/dist/index.json") && INSTALL_SCRIPT.contains("SHASUMS256.txt"));
        assert!(INSTALL_SCRIPT.contains("\"openclaw@$want\"") && INSTALL_SCRIPT.contains(&format!("$want = '{OPENCLAW_VERSION}'")), "a pinned release, never latest");
        assert!(!INSTALL_SCRIPT.contains("@latest") && INSTALL_SCRIPT.contains("--allow-scripts=openclaw"));
        assert!(INSTALL_SCRIPT.contains("Global\\ME7LabAgentsInstall"), "Intune and Run Command never install at the same time");
        assert!(INSTALL_SCRIPT.contains("already installed"), "a second run adds only what is missing");
        // What runs at everybody's sign-in lies in a folder only administrators change.
        let locked = INSTALL_SCRIPT.find("/inheritance:r").expect("the folder is limited");
        assert!(INSTALL_SCRIPT.find("set-aside").expect("a folder of somebody else is set aside") < locked && locked < INSTALL_SCRIPT.find("Invoke-WebRequest").unwrap());
        // The gateway runs as the signed-in person, never as SYSTEM.
        assert!(INSTALL_SCRIPT.contains("-RunLevel Limited") && INSTALL_SCRIPT.contains("S-1-5-32-545"));
        assert!(CHECK_SCRIPT.contains("--port $port") && CHECK_SCRIPT.contains("ConvertTo-Json -Compress"));
        assert_eq!(script_name("abc123"), "E7 Lab abc123 AI agents (Claude Desktop and OpenClaw)");
    }
}
