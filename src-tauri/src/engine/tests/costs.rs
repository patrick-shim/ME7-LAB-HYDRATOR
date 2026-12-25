//! The window's prices (src/costs.json) are the engine's.

use super::super::billable::BILLABLE_STEPS;
use super::super::{easm, identity, juice, juice_waf, mcp, scenarios, steps, targets};
use serde_json::{json, Value};

fn cost(id: &str) -> u32 {
    steps::catalog().iter().map(|s| s.info()).find(|i| i.id == id).unwrap_or_else(|| panic!("no step {id}")).est_monthly_usd
}

/// What every lab has, whatever its options.
const BASE: [&str; 4] = ["log-analytics", "sentinel", "entra-diagnostics", "foundry-model"];

fn window() -> Value {
    serde_json::from_str(include_str!("../../../../src/costs.json")).unwrap()
}

#[test]
fn the_window_shows_the_prices_the_engine_plans() {
    let engine = json!({
        "base": BASE.iter().map(|id| cost(id)).sum::<u32>(),
        "vm": cost("session-host"),
        "weatherMcp": mcp::MONTHLY_USD,
        "juice": juice::MONTHLY_USD,
        "juiceBusy": juice::BUSY_MONTHLY_USD,
        "frontDoorStandard": juice_waf::STANDARD_USD,
        "frontDoorPremium": juice_waf::PREMIUM_USD,
        "targetsNetwork": targets::NETWORK_USD,
        "target": targets::APP_USD,
        "easm": easm::MONTHLY_USD,
        "scenario": scenarios::MONTHLY_USD,
        "scenarioMost": scenarios::most_usd(),
        "cspmEach": scenarios::CSPM_USD,
        "identity": identity::MONTHLY_USD,
        "identityMost": identity::MOST_USD,
    });
    assert_eq!(window(), engine);
}

/// A new step that costs money must join the estimate in Lab options.
#[test]
fn the_estimate_in_lab_options_covers_every_step_that_costs_money() {
    let shown = window();
    let usd = |key: &str| shown[key].as_u64().unwrap() as u32;
    let everything = usd("base") + usd("vm") + usd("weatherMcp") + usd("juice")
        + usd("frontDoorStandard") + usd("juice")
        + usd("targetsNetwork") + 2 * usd("target")
        + usd("easm") + usd("scenario") + usd("identity");
    // Defender CSPM bills the whole subscription: Lab options says so apart from the estimate.
    let apart = cost("scenario-defender");
    assert_eq!(steps::catalog().iter().map(|s| s.info().est_monthly_usd).sum::<u32>(), everything + apart);
}

/// Save cost undoes the steps on its list: one that is missing there would
/// go on billing.
#[test]
fn save_cost_knows_every_step_that_costs_money() {
    let steps: Vec<_> = steps::catalog().iter().map(|s| s.info()).collect();
    for step in steps.iter().filter(|s| s.est_monthly_usd > 0) {
        assert!(BILLABLE_STEPS.contains(&step.id), "Save cost leaves {} running", step.id);
    }
    for id in BILLABLE_STEPS {
        // Front Door is on the record apart from the step that builds it.
        assert!(*id == juice_waf::HOME_STEP || steps.iter().any(|s| s.id == *id), "Save cost lists {id}, which is no step");
    }
}
