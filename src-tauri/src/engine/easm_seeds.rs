//! What Defender EASM starts from beside the lab's host names (1.0.80):
//!
//! - the lab's IP block: the public address of the Perception scenario's web
//!   server, given as a block of that one address (/32);
//! - a domain only the lab uses, with the contact address and the
//!   organization of its registration (see [`super::lab_domain`]).
//!
//! Each is a discovery group and a step of its own, so one EASM does not
//! take leaves the others and the discovery of the host names as they are.
//!
//! The address is not taken from a public IP prefix: Azure refuses that
//! where a subscription puts IP tags on new addresses (seen 2026-12-28), and
//! a server that has an address cannot move into one.
//!
//! An autonomous system number is not given: a registry (RIR) assigns those
//! to networks with more than one provider, so a lab cannot have one.

use super::arm::{self, text};
use super::easm::{self, Group, Seed};
use super::{lab_domain, naming, scenarios, Inspection, LabContext, LabOptions, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{Api, ARM};
use async_trait::async_trait;
use serde_json::Value;

pub const BLOCK_STEP: &str = "easm-ip-block";
pub const DOMAIN_STEP: &str = "easm-lab-domain";
const LEARN_URL: &str = "https://learn.microsoft.com/en-us/azure/external-attack-surface-management/using-and-managing-discovery";

pub fn block_group_name(lab_id: &str) -> String {
    naming::named(lab_id, format!("me7lab-{lab_id}-ip"))
}

pub fn domain_group_name(lab_id: &str) -> String {
    naming::named(lab_id, format!("me7lab-{lab_id}-domain"))
}

/// The block needs both: EASM to look at it, and the scenario's server to answer in it.
pub fn block_chosen(options: &LabOptions) -> bool {
    easm::chosen(options) && options.perception_scenarios
}

/// The public address of the scenario's web server, as Azure has it now.
pub async fn server_address(api: &dyn Api, lab: &LabContext) -> Result<Option<String>, String> {
    if !block_chosen(&lab.options) {
        return Ok(None);
    }
    let url = format!(
        "{ARM}/subscriptions/{}/resourceGroups/{}/providers/Microsoft.Network/publicIPAddresses/{}?api-version=2023-09-01",
        lab.subscription_id,
        scenarios::rg_name(&lab.lab_id),
        naming::named(&lab.lab_id, format!("pip-me7lab-{}-web", lab.lab_id))
    );
    Ok(super::get_opt_registered(api, &url).await?.filter(|a| !arm::deleting(a)).map(|a| text(&a, "/properties/ipAddress")).filter(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok()))
}

pub(super) fn block_group(lab_id: &str, address: &str) -> Group {
    Group { name: block_group_name(lab_id), seeds: vec![Seed::new("ipBlock", format!("{address}/32"))] }
}

/// The group of the domain only the lab uses, when you gave one.
pub(super) fn domain_group(lab: &LabContext) -> Option<Group> {
    let mut seeds = vec![Seed::new("domain", lab_domain::name(&lab.options)?)];
    seeds.extend(lab_domain::contact(&lab.options).map(|email| Seed::new("contact", email)));
    seeds.extend(lab_domain::organization(&lab.options).map(|org| Seed::new("attribute", format!("{}{org}", easm::ORGANIZATION))));
    Some(Group { name: domain_group_name(&lab.lab_id), seeds })
}

/// The groups there should be now, for Run discovery again.
pub(super) async fn groups(api: &dyn Api, lab: &LabContext) -> Result<Vec<Group>, String> {
    let mut groups: Vec<Group> = server_address(api, lab).await?.map(|ip| block_group(&lab.lab_id, &ip)).into_iter().collect();
    groups.extend(domain_group(lab));
    Ok(groups)
}

const NO_SERVER: &str = "The Perception scenario's web server has no public address yet. Choose Continue hydrating: its step makes it first.";

/// What the plan says of a group: nothing left, or what a run would do.
async fn look(ctx: &StepCtx<'_>, group: &Group) -> Result<Inspection, String> {
    let from = group.from();
    let Some(base) = easm::base(ctx).await? else {
        return Ok(Inspection::Needed { changes: vec![format!("Start a discovery from {from}, once the workspace is ready")] });
    };
    if !group.is_set(ctx.api, &base).await? {
        return Ok(Inspection::Needed { changes: vec![format!("Start a discovery from {from}, again every week")] });
    }
    Ok(match group.state(ctx.api, &base).await?.as_deref() {
        None => Inspection::Needed { changes: vec!["Start the discovery: it has not run yet".into()] },
        Some("failed") => Inspection::Needed { changes: vec!["Start the discovery again: the last run failed".into()] },
        Some(state) => Inspection::Done { evidence: evidence(&from, state == "completed") },
    })
}

fn evidence(from: &str, finished: bool) -> String {
    if finished {
        format!("Defender EASM starts from {from} every week. Web app attack and defense shows what it found.")
    } else {
        format!("Defender EASM's discovery from {from} is running. It can take a few hours: Web app attack and defense shows what it found.")
    }
}

async fn start(ctx: &StepCtx<'_>, group: &Group) -> Result<String, String> {
    let base = easm::base(ctx).await?.ok_or(easm::NO_WORKSPACE)?;
    let set = group.is_set(ctx.api, &base).await?;
    if !set {
        group.write(ctx.api, ctx.lab, &base).await?;
    }
    let state = group.state(ctx.api, &base).await?;
    if set && !matches!(state.as_deref(), None | Some("failed")) {
        return Ok(evidence(&group.from(), state.as_deref() == Some("completed")));
    }
    Ok(easm::asked_text(&group.run(ctx.api, &base).await?, &group.from()))
}

pub struct EasmIpBlock;

#[async_trait]
impl Step for EasmIpBlock {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: BLOCK_STEP, stage: "Security operations", title: "Give Defender EASM the lab's IP block",
            why: "EASM can start a discovery from a block of public addresses, not only from names. The lab's block is the public address of the Perception scenario's web server, given as a block of that one address (/32), so EASM looks at nobody else's. The discovery runs again every week. It is apart from the one that starts from the lab's host names: neither waits for the other.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: LEARN_URL,
            portal_url: None,
            depends_on: &[easm::WORKSPACE_STEP, scenarios::CLOUD_STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !block_chosen(&ctx.lab.options) {
            return Ok(Inspection::Done { evidence: arm::NOT_CHOSEN.into() });
        }
        match server_address(ctx.api, ctx.lab).await? {
            Some(address) => look(ctx, &block_group(&ctx.lab.lab_id, &address)).await,
            None => Ok(Inspection::Needed { changes: vec!["Start a discovery from the public address of the scenario's web server, once it is built".into()] }),
        }
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let address = server_address(ctx.api, ctx.lab).await?.ok_or(NO_SERVER)?;
        start(ctx, &block_group(&ctx.lab.lab_id, &address)).await
    }
}

/// EASM still has the group of a domain you took out of Lab options: the
/// data plane's address then.
async fn left_group(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
    // Only once Hydrate made the workspace: nothing else can hold a group.
    if ctx.output(easm::ENDPOINT_KEY)?.is_none() {
        return Ok(None);
    }
    let Some(base) = easm::base(ctx).await? else { return Ok(None) };
    Ok(easm::has_group(ctx.api, &base, &domain_group_name(&ctx.lab.lab_id)).await?.then_some(base))
}

const NO_DOMAIN: &str = "Not chosen: no domain only the lab uses is entered in Lab options.";

pub struct EasmLabDomain;

#[async_trait]
impl Step for EasmLabDomain {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: DOMAIN_STEP, stage: "Security operations", title: "Give Defender EASM the domain only the lab uses",
            why: "The domain of the lab's web apps can carry your real sites, so EASM gets only the lab's names under it. A domain only the lab uses can be given whole, with the contact email address and the organization its registration shows (WHOIS): the seeds a company would give. You enter all three in Lab options and can change them there. EASM may find other domains registered with the same address or organization; the app sets those aside.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: LEARN_URL,
            portal_url: None,
            depends_on: &[easm::WORKSPACE_STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !easm::chosen(&ctx.lab.options) {
            return Ok(Inspection::Done { evidence: arm::NOT_CHOSEN.into() });
        }
        match domain_group(ctx.lab) {
            Some(group) => look(ctx, &group).await,
            None if left_group(ctx).await?.is_some() => Ok(Inspection::Needed { changes: vec!["Stop the discovery from the domain that is no longer in Lab options".into()] }),
            None => Ok(Inspection::Done { evidence: NO_DOMAIN.into() }),
        }
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        match domain_group(ctx.lab) {
            Some(group) => start(ctx, &group).await,
            None => {
                if let Some(base) = left_group(ctx).await? {
                    easm::remove_group(ctx.api, &base, &domain_group_name(&ctx.lab.lab_id)).await?;
                }
                Ok(NO_DOMAIN.into())
            }
        }
    }
}

/// The confirmed address EASM found in the lab's block.
pub(super) fn in_block(asset: &Value, address: Option<&str>) -> bool {
    address.is_some_and(|ip| text(asset, "/kind") == "ipAddress" && text(asset, "/name") == ip)
}
