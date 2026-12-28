//! The command line's arguments: parsing them, and the usage mistakes found
//! before anything signs in.

use super::run::COMMANDS;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Args {
    pub command: String,
    pub values: HashMap<String, String>,
    pub flags: Vec<String>,
}

impl Args {
    pub(super) fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }
    pub(super) fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }
    pub(super) fn require(&self, name: &str) -> Result<&str, String> {
        self.value(name).ok_or_else(|| format!("Missing --{name}."))
    }
}

pub(super) const VALUE_OPTIONS: &[&str] = &["url", "lab", "tenant", "id", "personas", "license", "budget", "region", "only", "step", "browser-profile", "desktop", "mcp", "agents", "juice", "juice-domain", "juice-host", "juice-token", "juice-waf", "juice-waf-host", "juice-waf-tier", "juice-waf-token", "dvwa", "webgoat", "targets-name", "targets-callback", "dvwa-token", "webgoat-token", "easm", "lab-domain", "lab-domain-email", "lab-domain-org", "threat-articles", "lab-tenant", "host", "token", "session", "name", "target", "borrow", "since", "alias", "action", "undo-tenant-wide", "remove-lab", "auto", "vm", "vm-size", "shutdown", "time-zone", "agent-share", "message", "conversation", "answer", "domain", "address", "set", "scenarios", "identity"];

pub(super) const FLAG_OPTIONS: &[&str] = &["remember", "no-vm", "yes", "keep-licenses", "write", "follow", "local", "until-ready", "remove", "done", "keep-all", "undo-all", "check-only", "skip-powershell", "copy", "wait", "lenders", "waf", "targets", "file"];

pub(crate) fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut iter = args.iter();
    let command = iter.next().ok_or("Missing command.")?.clone();
    let mut values = HashMap::new();
    let mut flags = Vec::new();
    while let Some(arg) = iter.next() {
        let name = arg.strip_prefix("--").ok_or_else(|| format!("Unexpected argument {arg}."))?;
        if VALUE_OPTIONS.contains(&name) {
            // A value dropped by the shell (PowerShell drops an empty "") must
            // not shift the next option into its place.
            let value = iter
                .next()
                .filter(|v| !v.strip_prefix("--").is_some_and(|next| VALUE_OPTIONS.contains(&next) || FLAG_OPTIONS.contains(&next)))
                .ok_or_else(|| format!("--{name} needs a value."))?;
            values.insert(name.to_owned(), value.clone());
        } else if FLAG_OPTIONS.contains(&name) {
            flags.push(name.to_owned());
        } else {
            return Err(format!("Unknown option --{name}."));
        }
    }
    Ok(Args { command, values, flags })
}

/// Usage mistakes found before anything signs in or runs: an unknown
/// command, or a step id that is not one of the app's steps.
pub(super) fn check_usage(args: &Args) -> Result<(), String> {
    if !COMMANDS.contains(&args.command.as_str()) {
        return Err(format!("Unknown command {}.", args.command));
    }
    for key in ["only", "step"] {
        // prereqs --only takes a row of the computer check, which names an unknown one itself.
        if key == "only" && args.command == "prereqs" {
            continue;
        }
        if let Some(list) = args.value(key) {
            let ids = step_list(list);
            if ids.is_empty() {
                return Err(format!("Missing --{key} value: give a step id. See `steps`."));
            }
            let catalog: Vec<&str> = crate::step_catalog().into_iter().map(|s| s.id).collect();
            if let Some(unknown) = ids.iter().find(|id| !catalog.contains(&id.as_str())) {
                return Err(format!("Unknown step {unknown}. See `steps`."));
            }
        }
    }
    Ok(())
}

/// A comma-separated step list, trimmed, without empty items.
pub(super) fn step_list(list: &str) -> Vec<String> {
    list.split(',').map(str::trim).filter(|id| !id.is_empty()).map(str::to_owned).collect()
}
