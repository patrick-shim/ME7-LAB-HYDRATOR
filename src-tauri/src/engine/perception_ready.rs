//! The final check that Perception is ready.
//!
//! The readiness check (`readiness`) only reads and reports. Beyond billing,
//! the playbooks, the agents and their grants (`perception`) it reads two things the
//! grant table cannot show: whether Perception's setup gave each agent user
//! its Defender role (and, as a note, whether the lab's Sentinel workspace is
//! active in Defender's unified RBAC), and what the agents' accounts did, from
//! the Entra sign-in logs in the lab's workspace: a sign-in that failed in
//! the last day with no success since, and an account that signs in to Azure
//! with no role on the lab subscription. Such an account fails the check
//! only where the grant table gives the agent's Azure role to its other
//! account; any other is a note, as is an older failed sign-in. What
//! Microsoft answered is read and worded in `perception_evidence`; the
//! requests are made here.

use super::errors::{closed, readable_message};
use super::ledger::unread;
use super::perception::*;
use super::perception_evidence as evidence;
use super::{Inspection, Reversibility, Step, StepCtx, StepInfo, StepMode, NEEDS_PORTAL};
use crate::api::{ApiError, Method, ARM, GRAPH};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

/// What a Conditional Access policy does to Perception's agents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Blocks {
    No,
    /// Only while Microsoft rates the agent risky.
    WhenRisky,
    Always,
}

/// Whether a Conditional Access policy blocks one of the agents.
/// `identities` are their agent identities and `users` their agent users.
pub fn blocks_agents(policy: &Value, identities: &[String], users: &[String]) -> Blocks {
    let block = policy.pointer("/grantControls/builtInControls").and_then(Value::as_array).is_some_and(|c| c.iter().any(|x| x.as_str() == Some("block")));
    if !block || policy.get("state").and_then(Value::as_str) != Some("enabled") {
        return Blocks::No;
    }
    let Some(conditions) = policy.get("conditions") else { return Blocks::No };
    // Agent targeting lives under keys that name agents (for example
    // includeAgentIdServicePrincipals): there "All" means every agent. An id
    // counts anywhere, as an agent user can be named among the plain users.
    // `out`: what the policy excludes instead of what it includes.
    fn named(value: &Value, agent_key: bool, out: bool, excluded: bool, ids: &[String], found: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for (k, v) in map {
                    let k = k.to_ascii_lowercase();
                    named(v, agent_key || k.contains("agent"), out, excluded || k.starts_with("exclude"), ids, found);
                }
            }
            Value::Array(items) => items.iter().for_each(|v| named(v, agent_key, out, excluded, ids, found)),
            Value::String(s) if out == excluded => {
                let all = agent_key && s.eq_ignore_ascii_case("All");
                found.extend(ids.iter().filter(|id| all || id.eq_ignore_ascii_case(s)).cloned());
            }
            _ => {}
        }
    }
    let hit = |part: &Value, ids: &[String]| {
        let (mut on, mut off) = (vec![], vec![]);
        named(part, false, false, false, ids, &mut on);
        named(part, false, true, false, ids, &mut off);
        on.iter().any(|id| !off.contains(id))
    };
    let (mut apps, mut people) = (conditions.clone(), json!({}));
    if let Some(users) = apps.as_object_mut().and_then(|c| c.remove("users")) {
        people = users;
    }
    if !hit(&apps, identities) && !hit(&people, users) {
        return Blocks::No;
    }
    // A risk condition (one string or a list) narrows the policy to risky agents.
    let risk = conditions.as_object().is_some_and(|c| {
        c.iter().any(|(k, v)| k.to_ascii_lowercase().ends_with("risklevels") && (v.as_str().is_some_and(|s| !s.is_empty()) || v.as_array().is_some_and(|a| !a.is_empty())))
    });
    if risk { Blocks::WhenRisky } else { Blocks::Always }
}

/// One line of the readiness check.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub ok: bool,
    pub line: String,
}

pub async fn readiness(ctx: &StepCtx<'_>) -> Result<Vec<Check>, String> {
    let mut checks = Vec::new();

    let billing = super::secops::perception_billing(ctx.api).await;
    let playbooks = ctx.api.get(&format!("{GRAPH}/beta/security/agenticSecurity/playbookDefinitions")).await;
    let answers = matches!(&playbooks, Ok(v) if super::secops::playbooks_listed(v));
    // Resource Graph lists only subscriptions you can read, so billing set up
    // in another team's subscription looks like no billing at all.
    checks.push(match billing {
        Ok(Some(where_)) => Check { ok: true, line: format!("Pay-as-you-go is on ({where_}).") },
        Ok(None) if answers => Check {
            ok: true,
            line: "Pay-as-you-go is not in a subscription you can read (it may bill to another team's subscription); Perception answers with its playbooks, so it is on.".into(),
        },
        Ok(None) => Check { ok: false, line: "Pay-as-you-go is off, or bills to a subscription you cannot read: Perception is blocked everywhere until it is on (Perception > Set up Perception, step 1).".into() },
        Err(e) if answers => Check { ok: true, line: format!("Could not check pay-as-you-go ({e}); Perception answers with its playbooks, so it is on.") },
        Err(e) => Check { ok: false, line: format!("Could not check pay-as-you-go: {e}") },
    });

    checks.push(match playbooks {
        Ok(v) => {
            let n = v.get("value").and_then(Value::as_array).map_or(0, Vec::len);
            if n > 0 {
                Check { ok: true, line: format!("Perception answers: Microsoft Graph lists {n} of its playbooks. The Perception portal can offer more.") }
            } else {
                Check { ok: false, line: "Perception answers but offers no playbooks yet: set up its agents (Perception > Agents).".into() }
            }
        }
        Err(ApiError::Permission(_)) => Check { ok: false, line: format!("The app may not read Perception yet (Perception.Read.All). {NEEDS_CONSENT}") },
        Err(e) => Check { ok: false, line: format!("Perception did not answer: {e}") },
    });

    let agents = agents(ctx.api).await?;
    if agents.is_empty() {
        checks.push(Check { ok: false, line: "No Perception agents yet: finish Set up Perception (Set up agents > Start Perception).".into() });
    } else {
        // An agent with two identities is the duplicates line's: one of them
        // may be a switched-off leftover, which is not to be turned back on.
        let unclear = ambiguous(&agents);
        let disabled: Vec<&str> = agents
            .iter()
            .filter(|a| !unclear.contains(&a.agent) && (!a.identity.enabled || a.user.as_ref().is_some_and(|u| !u.enabled)))
            .map(|a| a.agent)
            .collect();
        checks.push(if disabled.is_empty() {
            // The line opens with a word: the window cuts a result into its
            // sentences at a full stop before a capital, not before a number.
            Check { ok: true, line: format!("Agents set up and enabled ({}): {}.", agents.len(), agents.iter().map(|a| a.agent).collect::<Vec<_>>().join(", ")) }
        } else {
            Check { ok: false, line: format!("Disabled in Entra, so they cannot work: {}. Turn them back on in Entra ID > Agent identities.", disabled.join(", ")) }
        });
        // Each agent bills per outcome, so a lab may run only a few.
        for name in not_set_up(&agents) {
            checks.push(Check { ok: true, line: format!("Not set up (optional): {name}. To use it, set it up in Perception > Agents > {name}, then choose Continue hydrating and the app gives it its access.") });
        }
        // In preview: a tenant that is not offered them is still ready.
        for name in preview_not_set_up(&agents) {
            checks.push(Check { ok: true, line: preview_line(name) });
        }
        if let Some(reason) = duplicates(&agents) {
            checks.push(Check { ok: false, line: reason });
        }
        let missing = missing_grants(ctx, &clear(&agents), &mut None).await?;
        checks.push(if missing.is_empty() {
            Check { ok: true, line: "Every agent with a clear identity has the access setup leaves out.".into() }
        } else {
            Check { ok: false, line: format!("Still missing: {}. Choose Continue hydrating: the step 'Give Perception's agents the access setup leaves out' gives it.", missing.iter().map(Missing::line).collect::<Vec<_>>().join("; ")) }
        });
        // What the grant table cannot show: the Defender role Perception's
        // own setup gives each agent user.
        checks.extend(defender_role_checks(ctx, &clear(&agents)).await?);
        let identities: Vec<String> = agents.iter().map(|a| a.identity.id.clone()).collect();
        let users: Vec<String> = agents.iter().filter_map(|a| a.user.as_ref().map(|u| u.id.clone())).collect();
        checks.push(match ctx.api.list(&format!("{GRAPH}/beta/identity/conditionalAccess/policies")).await {
            Ok(policies) => {
                let that = |what: Blocks| -> Vec<String> {
                    policies.iter().filter(|p| blocks_agents(p, &identities, &users) == what).map(|p| p.get("displayName").and_then(Value::as_str).unwrap_or("unnamed").to_owned()).collect()
                };
                let (blocking, risky) = (that(Blocks::Always), that(Blocks::WhenRisky));
                if blocking.is_empty() && risky.is_empty() {
                    Check { ok: true, line: "No Conditional Access policy blocks the agents.".into() }
                } else if blocking.is_empty() {
                    Check { ok: true, line: format!("No Conditional Access policy blocks the agents, unless Microsoft rates one risky: {}.", risky.join(", ")) }
                } else {
                    Check { ok: false, line: format!("Conditional Access blocks the agents: {}. Exclude Perception's agents from it (Entra admin center > Conditional Access).", blocking.join(", ")) }
                }
            }
            // Microsoft's answer as a sentence, without the request's path:
            // with the path in it, the window would take the lines after
            // this one for part of the answer and leave them out.
            Err(e) => Check { ok: false, line: format!("Could not read Conditional Access policies: {}", closed(&readable_message(&e.to_string()))) },
        });
        // Last, what the agents' accounts did: the sign-in records show an
        // account that cannot sign in, or reads Azure with no role there.
        checks.extend(sign_in_checks(ctx, &agents, Utc::now()).await?);
    }
    Ok(checks)
}

/// The readiness check's lines on the Defender role of each agent user,
/// which Perception's setup gives and the app cannot: one line that says
/// whether every agent user in `DEFENDER_ROLE_AGENTS` is in a Defender role
/// assignment, and a note when none of them has Defender's role on the lab's
/// Sentinel workspace. No line when no such agent has an agent user.
async fn defender_role_checks(ctx: &StepCtx<'_>, agents: &[Agent]) -> Result<Vec<Check>, String> {
    let users = evidence::defender_role_users(agents);
    if users.is_empty() {
        return Ok(Vec::new());
    }
    let assignments = match ctx.api.list(&format!("{GRAPH}/beta/roleManagement/defender/roleAssignments")).await {
        Ok(assignments) => assignments,
        Err(ApiError::Permission(_)) => return Ok(vec![Check { ok: false, line: ["The app may not read the agents' Defender roles yet (RoleManagement.Read.Defender).", NEEDS_CONSENT].join(" ") }]),
        Err(e) => return Ok(vec![Check { ok: false, line: unread("Could not check the agents' Defender roles.", &e) }]),
    };
    let roles = evidence::defender_roles(&users, &assignments);
    let mut checks = vec![if roles.missing.is_empty() {
        Check { ok: true, line: evidence::DEFENDER_ROLES_HELD.into() }
    } else {
        Check { ok: false, line: evidence::defender_roles_missing_line(&roles.missing) }
    }];
    // A Sentinel workspace that is active in Defender's unified RBAC carries
    // an Azure role assignment of Defender's for each agent user. Without
    // one the agents still work, so this is a note and never fails the check.
    if !roles.holders.is_empty() {
        if let Some(workspace) = workspace_scope(ctx)? {
            let url = format!("{ARM}{workspace}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=atScope()");
            let all: Vec<String> = users.iter().map(|(_, id)| id.clone()).collect();
            match ctx.api.list(&url).await {
                Ok(held) if !evidence::holds_on_workspace(&held, &workspace, &all) => checks.push(Check { ok: true, line: evidence::workspace_note(&workspace) }),
                Ok(_) => {}
                Err(e) => ctx.note(unread("Could not check the Defender roles on the lab's Sentinel workspace.", &e)),
            }
        }
    }
    Ok(checks)
}

/// The readiness check's lines on what the agents' accounts did, from the
/// Entra sign-in logs in the lab's workspace (the step entra-diagnostics
/// streams them there, a few minutes behind), as of `now`. No line before
/// the workspace exists. Records that cannot be read never fail the check.
/// An agent whose name two identities carry is left out: which of them is
/// Perception's own is not known.
///
/// Two findings fail the check: a sign-in that failed within the last day
/// with no success since, and an account that signs in to Azure with no role
/// on the whole lab subscription while the grant table gives the agent's
/// Azure role to its other account. An older failure, and any other account
/// that signs in to Azure without such a role, are notes.
async fn sign_in_checks(ctx: &StepCtx<'_>, agents: &[Agent], now: DateTime<Utc>) -> Result<Vec<Check>, String> {
    let Some(workspace) = workspace_scope(ctx)? else { return Ok(Vec::new()) };
    let accounts = evidence::accounts(agents);
    if accounts.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<String> = accounts.iter().map(|account| account.id.clone()).collect();
    let url = format!("{ARM}{workspace}/api/query?api-version=2020-08-01");
    let not_read = "Could not read the agents' sign-in records in the lab's workspace.";
    let rows = match ctx.api.call(Method::Post, &url, Some(json!({ "query": evidence::sign_in_query(&ids) }))).await {
        Ok(answer) => evidence::parse_sign_ins(&answer).ok_or_else(|| {
            // What it was, without its values, for the next look at this.
            crate::activitylog::write(&ctx.lab.lab_id, "note", ctx.step_id, &format!("The workspace's answer had: {}", evidence::outline(&answer)));
            [not_read, "The workspace's answer was not in the form the app reads."].join(" ")
        }),
        Err(e) => Err(unread(not_read, &e)),
    };
    let rows = match rows {
        Ok(rows) => rows,
        Err(why) => {
            ctx.note(why);
            return Ok(vec![Check { ok: true, line: evidence::SIGN_INS_NOT_READ_YET.into() }]);
        }
    };
    let mut checks = Vec::new();
    let failing = evidence::failing_sign_ins(&accounts, &rows, now);
    if !failing.is_empty() {
        checks.push(Check { ok: false, line: evidence::failing_line(&failing) });
    }
    // An account that signs in to Azure finds only what its Azure roles let
    // it read. Its roles are read the way `missing_grants` reads them.
    let (mut without_role, mut noted): (Vec<&evidence::Account>, Vec<&evidence::Account>) = (Vec::new(), Vec::new());
    for account in evidence::azure_sign_ins(&accounts, &rows) {
        let url = format!("{ARM}{}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20'{}'", subscription_scope(ctx), account.id);
        match ctx.api.list(&url).await {
            Ok(held) if evidence::subscription_wide(&held, &subscription_scope(ctx)) => {}
            // No Azure role in the lab subscription at all: the account that
            // signs in to Azure reads nothing of the lab there.
            Ok(held) if held.is_empty() => without_role.push(account),
            // The agent's Azure role is with its other account: this one finds nothing.
            Ok(_) if evidence::role_is_with_the_other_account(account) => without_role.push(account),
            // Roles on single resources only (Defender's role on the lab's
            // workspace, say), and the grant table asks no more for it.
            Ok(_) => noted.push(account),
            Err(e) => ctx.note(unread(&format!("Could not check the Azure roles of {}.", account.agent), &e)),
        }
    }
    if !without_role.is_empty() {
        checks.push(Check { ok: false, line: evidence::no_azure_role_line(&without_role) });
    }
    let ran_out = evidence::ran_out(&accounts, &rows);
    if !ran_out.is_empty() {
        checks.push(Check { ok: true, line: evidence::ran_out_note(&ran_out) });
    }
    // Nothing fails: either a note on what failed a day ago or longer, or
    // the count of the accounts that signed in.
    let earlier = evidence::earlier_failures(&accounts, &rows, now);
    if !earlier.is_empty() {
        checks.push(Check { ok: true, line: evidence::earlier_failures_note(&earlier) });
    } else if checks.is_empty() {
        checks.push(Check { ok: true, line: evidence::quiet_line(&rows) });
    }
    if !noted.is_empty() {
        checks.push(Check { ok: true, line: evidence::azure_note(&noted) });
    }
    Ok(checks)
}

/// What the step asks: each finding, in sentences that say where to fix it.
fn not_ready(missing: &[String]) -> String {
    format!("Perception is not ready yet. {} This step turns done by itself once that is put right.", missing.join(" "))
}

pub struct PerceptionReady;

#[async_trait]
impl Step for PerceptionReady {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "perception-ready", stage: "Security operations", title: "Check that Perception is ready to use",
            why: "The last Perception step reads everything Perception needs to run: pay-as-you-go on, Perception answering with its playbooks, at least one agent set up, every agent that is set up enabled and given its access, and no Conditional Access policy blocking the agents. It also checks that Perception gave each agent user its Defender role, and reads the agents' sign-in records in the lab's workspace for a sign-in that fails or an agent that signs in to Azure without a role on the lab subscription. Anything missing is listed with where to fix it.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-get-started",
            portal_url: Some("https://security.microsoft.com/"),
            depends_on: &["perception-agents"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let checks = readiness(ctx).await?;
        Ok(if checks.iter().all(|c| c.ok) {
            Inspection::Done { evidence: format!("Perception is ready. {}", checks.iter().map(|c| c.line.as_str()).collect::<Vec<_>>().join(" ")) }
        } else {
            Inspection::Needed { changes: checks.iter().filter(|c| !c.ok).map(|c| c.line.clone()).collect() }
        })
    }

    fn only_checks(&self) -> bool {
        true
    }

    fn asks(&self, found: &Inspection) -> Option<String> {
        let Inspection::Needed { changes } = found else { return None };
        Some(not_ready(changes))
    }

    fn guide(&self, _lab: &super::LabContext, found: &Inspection) -> Vec<super::guides::GuideItem> {
        let Inspection::Needed { changes } = found else { return Vec::new() };
        super::guides::for_findings(self.info().id, changes)
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        // Nothing to change here: what is missing is listed for you.
        let missing: Vec<String> = readiness(ctx).await?.into_iter().filter(|c| !c.ok).map(|c| c.line).collect();
        if missing.is_empty() {
            return Ok("Perception is ready.".into());
        }
        Err([NEEDS_PORTAL, &not_ready(&missing)].join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_names_match_with_or_without_spaces_but_not_the_security_copilot_agents() {
        assert_eq!(perception_agent("TriageAgent"), Some("Triage Agent"));
        assert_eq!(perception_agent("Triage Agent"), Some("Triage Agent"));
        assert_eq!(perception_agent("Recon Agent"), Some("Recon Agent"));
        assert_eq!(perception_agent("Identity Risk Reduction Agent"), Some("Identity Risk Reduction Agent"));
        assert_eq!(perception_agent("Risk Reduction Agent"), Some("Risk Reduction Agent"));
        assert_eq!(perception_agent("Triage Agent (Security Copilot)"), None);
        assert_eq!(perception_agent("helpdesk-agent"), None);
        // The two preview agents, as Entra names their identity and their agent user.
        assert_eq!(perception_agent("Incident Remediation Agent"), Some("Incident Remediation Agent"));
        assert_eq!(perception_agent("Threat Hunting Agent"), Some("Threat Hunting Agent"));
        assert_eq!(perception_agent("ThreatHuntingAgent"), Some("Threat Hunting Agent"));
        assert_eq!(perception_agent("Incident Remediation"), None);
        assert_eq!(PERCEPTION_AGENTS.len(), 12);
    }

    /// Every agent on the list has an access decision of its own in `access`,
    /// also when the decision is to grant nothing: a name added to the list
    /// without one fails here.
    #[test]
    fn every_agent_on_the_list_has_an_access_decision_of_its_own() {
        for name in PERCEPTION_AGENTS {
            assert!(access(name).is_some(), "{name} is in PERCEPTION_AGENTS but has no arm in access(): decide what it is granted (or that it is granted nothing), with the evidence");
            assert_eq!(extra_grants(name), access(name).unwrap(), "{name}");
        }
        // A name that is not one of Perception's agents has no decision, and is granted nothing.
        assert_eq!(access("helpdesk-agent"), None);
        assert_eq!(access("Triage Agent (Security Copilot)"), None);
        assert!(extra_grants("helpdesk-agent").is_empty());
        // The four agents the app grants to, and nothing for the other eight.
        let granted: Vec<&str> = PERCEPTION_AGENTS.iter().copied().filter(|name| !extra_grants(name).is_empty()).collect();
        assert_eq!(granted, ["Attack Investigation Agent", "Recon Agent", "Risk Reduction Agent", "Web App Risk Reduction Agent"]);
        // The agents whose agent user Perception's setup gives a Defender role are on the list too.
        assert_eq!(DEFENDER_ROLE_AGENTS.len(), 9);
        for name in DEFENDER_ROLE_AGENTS {
            assert!(PERCEPTION_AGENTS.contains(name), "{name}");
        }
        for name in ["Recon Agent", "Web App Pen Test Agent", "Identity Risk Reduction Agent"] {
            assert!(!DEFENDER_ROLE_AGENTS.contains(&name), "{name}");
        }
    }

    #[test]
    fn the_preview_agents_need_no_grant_and_are_optional_until_set_up() {
        for name in PREVIEW_AGENTS {
            assert!(PERCEPTION_AGENTS.contains(name), "{name}");
            assert!(extra_grants(name).is_empty(), "the app grants {name} nothing");
        }
        assert_eq!(agent_team("Incident Remediation Agent"), Some("green"));
        assert_eq!(agent_team("Threat Hunting Agent"), Some("blue"));
        // Set up: paired with their agent users, in the list's order, and no longer named as missing.
        let identities = vec![
            json!({"id": "sp-remediate", "displayName": "Incident Remediation Agent", "accountEnabled": true}),
            json!({"id": "sp-hunt", "displayName": "Threat Hunting Agent", "accountEnabled": true}),
            json!({"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}),
        ];
        let users = vec![
            json!({"id": "u-hunt", "displayName": "Threat Hunting Agent", "accountEnabled": true, "identityParentId": "sp-hunt"}),
            json!({"id": "u-remediate", "displayName": "Incident Remediation Agent", "accountEnabled": true, "identityParentId": "sp-remediate"}),
        ];
        let found = match_agents(&identities, &users);
        assert_eq!(found.iter().map(|a| a.agent).collect::<Vec<_>>(), ["Triage Agent", "Threat Hunting Agent", "Incident Remediation Agent"]);
        assert_eq!(found[1].user.as_ref().map(|u| u.id.as_str()), Some("u-hunt"));
        assert_eq!(found[2].user.as_ref().map(|u| u.id.as_str()), Some("u-remediate"));
        assert!(preview_not_set_up(&found).is_empty());
        // Not set up: named, with where to set them up; the grant step has nothing waiting for them.
        let found = match_agents(&identities[2..], &[]);
        assert_eq!(preview_not_set_up(&found), ["Incident Remediation Agent", "Threat Hunting Agent"]);
        assert!(!not_set_up(&found).iter().any(|name| PREVIEW_AGENTS.contains(name)));
        assert_eq!(
            preview_line("Threat Hunting Agent"),
            "Not set up (optional, in preview): Threat Hunting Agent. When your tenant offers it, set it up in Perception > Agents > Threat Hunting Agent; the app has nothing to grant it."
        );
    }

    #[test]
    fn agent_users_are_paired_with_their_identity() {
        let identities = vec![
            json!({"id": "sp-recon", "displayName": "Recon Agent", "accountEnabled": true}),
            json!({"id": "sp-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true}),
            json!({"id": "sp-old", "displayName": "Triage Agent (Security Copilot)", "accountEnabled": true}),
            json!({"id": "sp-triage", "displayName": "TriageAgent", "accountEnabled": false}),
        ];
        let users = vec![json!({"id": "u-ai", "displayName": "Attack Investigation Agent", "accountEnabled": true, "identityParentId": "sp-ai"})];
        let found = match_agents(&identities, &users);
        let names: Vec<&str> = found.iter().map(|a| a.agent).collect();
        assert_eq!(names, ["Triage Agent", "Attack Investigation Agent", "Recon Agent"]);
        assert!(!found[0].identity.enabled);
        assert_eq!(found[1].user.as_ref().map(|u| u.id.as_str()), Some("u-ai"));
        assert!(found[2].user.is_none());
        assert_eq!(duplicates(&found), None);
    }

    #[test]
    fn two_identities_with_one_agent_name_hold_back_only_that_agents_grants() {
        // An agent the app grants nothing to: a switched-off leftover beside
        // the live one is set aside, and nothing is held back.
        let identities = vec![
            json!({"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}),
            json!({"id": "sp-triage-old", "displayName": "Triage Agent", "accountEnabled": false}),
        ];
        let found = match_agents(&identities, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(duplicates(&found), None);
        // Two enabled ones of an agent with no grants: nothing to hold back either.
        let identities = vec![
            json!({"id": "sp-triage", "displayName": "Triage Agent", "accountEnabled": true}),
            json!({"id": "sp-team", "displayName": "triage-agent", "accountEnabled": true}),
        ];
        assert_eq!(duplicates(&match_agents(&identities, &[])), None);
        // Recon gets grants: a disabled identity may be Perception's own, so
        // it is never dropped in favour of an enabled look-alike.
        let identities = vec![
            json!({"id": "sp-recon", "displayName": "Recon Agent", "accountEnabled": false}),
            json!({"id": "sp-team", "displayName": "recon-agent", "accountEnabled": true}),
            json!({"id": "sp-risk", "displayName": "Risk Reduction Agent", "accountEnabled": true}),
        ];
        let found = match_agents(&identities, &[]);
        assert_eq!(ambiguous(&found), vec!["Recon Agent"]);
        let reason = duplicates(&found).expect("duplicates named");
        assert!(reason.contains("Recon Agent (sp-recon (disabled), sp-team)"), "{reason}");
        assert!(reason.contains("The other agents get their access as usual"));
        assert!(!reason.contains("delete"));
        assert_eq!(clear(&found).iter().map(|a| a.agent).collect::<Vec<_>>(), vec!["Risk Reduction Agent"]);
    }

    #[test]
    fn recon_needs_eight_graph_permissions_and_four_azure_roles() {
        let grants = extra_grants("Recon Agent");
        assert_eq!(grants.iter().filter(|(_, g)| matches!(g, Grant::GraphPermission(_))).count(), 8);
        assert_eq!(grants.iter().filter(|(_, g)| matches!(g, Grant::Azure { .. })).count(), 4);
        assert!(grants.iter().all(|(h, _)| *h == Holder::Identity));
        assert_eq!(
            extra_grants("Attack Investigation Agent"),
            vec![
                (Holder::User, Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" }),
                (Holder::User, Grant::Workspace { role: AZ_SENTINEL_READER, name: "Microsoft Sentinel Reader" }),
            ],
            "Microsoft Learn: Security Reader for app governance alerts, Sentinel Reader on workspaces outside unified RBAC"
        );
        // Perception signs in to Azure as the agent user; Microsoft Learn names the identity.
        assert_eq!(
            extra_grants("Web App Risk Reduction Agent"),
            vec![(Holder::Identity, Grant::Azure { role: AZ_READER, name: "Reader" }), (Holder::User, Grant::Azure { role: AZ_READER, name: "Reader" })],
            "Reader on the subscription with the web app, for the identity and the agent user"
        );
        assert_eq!(azure_role_name(AZ_SENTINEL_READER), Some("Microsoft Sentinel Reader"));
        assert_eq!(
            extra_grants("Risk Reduction Agent"),
            vec![
                (Holder::Identity, Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" }),
                (Holder::User, Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" }),
            ],
            "Security Reader for the identity and the agent user"
        );
        assert!(extra_grants("Triage Agent").is_empty());
        // Only read permissions, never a write.
        assert!(RECON_GRAPH_PERMISSIONS.iter().all(|p| p.contains(".Read.")));
    }

    /// Each grant has a name of its own on the lab's record: where the
    /// identity and the agent user of one agent get the same role, the agent
    /// user's says so. The names labs' records already hold stay as they are.
    #[test]
    fn the_identitys_grant_and_the_agent_users_grant_have_names_of_their_own() {
        let reader = Grant::Azure { role: AZ_READER, name: "Reader" };
        let identity = grant_label("Web App Risk Reduction Agent", Holder::Identity, &reader);
        let user = grant_label("Web App Risk Reduction Agent", Holder::User, &reader);
        assert_eq!(identity, "Azure Reader on the lab subscription for Perception's Web App Risk Reduction Agent");
        assert_eq!(user, "Azure Reader on the lab subscription for the agent user of Perception's Web App Risk Reduction Agent");
        // An agent whose agent user alone gets a grant keeps the name its records hold.
        let security = Grant::Directory { role: ENTRA_SECURITY_READER, name: "Security Reader" };
        assert_eq!(grant_label("Attack Investigation Agent", Holder::User, &security), "Entra Security Reader for Perception's Attack Investigation Agent");
        // The Risk Reduction Agent's identity keeps the name its records hold; its agent user's grant has its own.
        assert_eq!(grant_label("Risk Reduction Agent", Holder::Identity, &security), "Entra Security Reader for Perception's Risk Reduction Agent");
        assert_eq!(grant_label("Risk Reduction Agent", Holder::User, &security), "Entra Security Reader for the agent user of Perception's Risk Reduction Agent");
        assert_eq!(grant_label("Recon Agent", Holder::Identity, &reader), "Azure Reader on the lab subscription for Perception's Recon Agent");
        // No two grants of one agent share a name.
        for agent in PERCEPTION_AGENTS {
            let mut labels: Vec<String> = extra_grants(agent).iter().map(|(holder, grant)| grant_label(agent, *holder, grant)).collect();
            let all = labels.len();
            labels.sort();
            labels.dedup();
            assert_eq!(labels.len(), all, "{agent}: {labels:?}");
        }
        // The lines of the plan and of the readiness check tell them apart too.
        let line = |holder| Missing { agent: "Web App Risk Reduction Agent", holder_id: "x".into(), holder, grant: reader.clone() }.line();
        assert_eq!(line(Holder::Identity), "Azure Reader on the lab subscription → Web App Risk Reduction Agent");
        assert_eq!(line(Holder::User), "Azure Reader on the lab subscription → Web App Risk Reduction Agent's agent user");
    }

    #[test]
    fn an_azure_role_counts_at_its_scope_or_a_parent() {
        let at = |scope: &str| json!({"properties": {"roleDefinitionId": format!("/subscriptions/s1/providers/Microsoft.Authorization/roleDefinitions/{AZ_READER}"), "scope": scope}});
        assert!(covers(&at("/subscriptions/s1"), AZ_READER, "/subscriptions/s1"));
        assert!(covers(&at("/"), AZ_READER, "/subscriptions/s1"));
        assert!(!covers(&at("/providers/Microsoft.Management/managementGroups/mg"), AZ_READER, "/subscriptions/s1"));
        assert!(!covers(&at("/subscriptions/s1/resourceGroups/rg"), AZ_READER, "/subscriptions/s1"));
        assert!(!covers(&at("/subscriptions/s2"), AZ_READER, "/subscriptions/s1"));
        assert!(!covers(&at("/subscriptions/s1"), AZ_SECURITY_READER, "/subscriptions/s1"));
    }

    #[test]
    fn only_enabled_block_policies_aimed_at_agents_count() {
        let (ids, users) = (vec!["sp-recon".to_owned(), "sp-triage".to_owned()], vec!["user-recon".to_owned()]);
        let policy = |state: &str, control: &str, conditions: Value| json!({"state": state, "grantControls": {"builtInControls": [control]}, "conditions": conditions});
        let what = |conditions: Value| blocks_agents(&policy("enabled", "block", conditions), &ids, &users);
        let all_agents = json!({"clientApplications": {"includeAgentIdServicePrincipals": ["All"]}});
        assert_eq!(what(all_agents.clone()), Blocks::Always);
        assert_eq!(blocks_agents(&policy("enabledForReportingButNotEnforced", "block", all_agents.clone()), &ids, &users), Blocks::No);
        assert_eq!(blocks_agents(&policy("enabled", "mfa", all_agents), &ids, &users), Blocks::No);
        assert_eq!(what(json!({"clientApplications": {"includeAgentIdServicePrincipals": ["sp-recon"]}})), Blocks::Always);
        assert_eq!(what(json!({"clientApplications": {"excludeAgentIdServicePrincipals": ["All"]}})), Blocks::No);
        // A policy for every user is not a policy for agents.
        assert_eq!(what(json!({"users": {"includeUsers": ["All"]}})), Blocks::No);
    }

    #[test]
    fn excluded_agents_are_not_blocked_and_a_risk_condition_is_not_a_block() {
        let (ids, users) = (vec!["sp-recon".to_owned(), "sp-triage".to_owned()], vec!["user-recon".to_owned()]);
        let what = |conditions: Value| blocks_agents(&json!({"state": "enabled", "grantControls": {"builtInControls": ["block"]}, "conditions": conditions}), &ids, &users);
        // What the check asks for: exclude Perception's agents.
        assert_eq!(what(json!({"clientApplications": {"includeAgentIdServicePrincipals": ["All"], "excludeAgentIdServicePrincipals": ["SP-RECON", "sp-triage"]}})), Blocks::No);
        assert_eq!(what(json!({"clientApplications": {"includeAgentIdServicePrincipals": ["All"], "excludeAgentIdServicePrincipals": ["sp-recon"]}})), Blocks::Always, "one is still blocked");
        // An agent user named among the plain users.
        assert_eq!(what(json!({"users": {"includeUsers": ["user-recon"]}})), Blocks::Always);
        assert_eq!(what(json!({"users": {"includeUsers": ["user-recon"], "excludeUsers": ["user-recon"]}})), Blocks::No);
        // Microsoft's own advice: block agents at high risk.
        let risky = |levels: Value| json!({"agentIdRiskLevels": levels, "clientApplications": {"includeAgentIdServicePrincipals": ["All"]}});
        assert_eq!(what(risky(json!("high"))), Blocks::WhenRisky);
        assert_eq!(what(risky(json!(["high"]))), Blocks::WhenRisky);
        assert_eq!(what(risky(Value::Null)), Blocks::Always);
        assert_eq!(what(json!({"userRiskLevels": [], "clientApplications": {"includeAgentIdServicePrincipals": ["All"]}})), Blocks::Always);
    }
}
