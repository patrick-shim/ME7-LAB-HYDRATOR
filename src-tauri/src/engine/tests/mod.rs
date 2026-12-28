//! The engine against a fake Microsoft API, one file per area. Shared here:
//! the sample lab and catalog, the Run Command answer, the lab subscription,
//! and an API whose network is gone.

use super::journal::{Change, Journal, StepState};
use super::steps::{DefenderIntuneConnection, LabGroup, MdeOnboardingPolicy, MdmScope, OperatorRoles, TapPolicy};
use super::*;
use super::tenant_wide::{affects, TENANT_WIDE_STEPS};
use super::undo::undo;
use crate::api::{FakeApi, Method};
use serde_json::json;

mod computers;
mod costs;
mod active_directory;
mod defender;
mod dehydrate;
mod easm;
mod exposure;
mod foundry_steps;
mod governance_steps;
mod identity;
mod intune;
mod juice_shop;
mod juice_waf;
mod lab_names;
mod name_rules;
mod lab_vm;
mod leftovers;
mod licensing;
mod messages;
mod perception_scenarios;
mod preflight_checks;
mod run;
mod save_cost;
mod secure_access;
mod sources;
mod playbooks;
mod targets;
mod threat_articles;
mod undoing;
mod vm_apps;
mod weather_mcp;

fn lab() -> LabContext {
    LabContext {
        lab_id: "abc123".into(),
        tenant_id: "11111111-1111-1111-1111-111111111111".into(),
        default_domain: "contoso.onmicrosoft.com".into(),
        operator_id: "op".into(),
        operator_upn: "admin@contoso.onmicrosoft.com".into(),
        subscription_id: "22222222-2222-2222-2222-222222222222".into(),
        options: LabOptions {
            region: "eastus2".into(),
            vm_size: "Standard_D4s_v5".into(),
            license_sku_id: String::new(),
            personas: vec!["lab-user1".into()],
            shutdown_time: "1900".into(),
            time_zone: "Korea Standard Time".into(),
            budget_usd: 300,
            include_vm: false,
            single_session: false,
            mcp_gateway: false,
            vm_agents: false,
            juice_shop: false,
            juice_domain: String::new(),
            juice_host: String::new(),
            no_domain: false,
            juice_token: String::new(),
            juice_waf: false,
            juice_waf_host: String::new(),
            juice_waf_tier: String::new(),
            juice_waf_token: String::new(),
            lab_tenant: String::new(),
            license_lenders: vec![],
            agent_org_share: false,
            perception_scenarios: false,
            identity: false,
            easm: false,
            dvwa: false,
            webgoat: false,
            targets_label: String::new(),
            targets_callback: String::new(),
            dvwa_token: String::new(),
            webgoat_token: String::new(),
            threat_articles: false,
            lab_domain: String::new(),
            lab_domain_email: String::new(),
            lab_domain_org: String::new(),
        },
        other_labs: vec![],
    }
}

fn catalog() -> Vec<Box<dyn Step>> {
    vec![Box::new(LabGroup), Box::new(TapPolicy)]
}

fn run_result(output: &str) -> serde_json::Value {
    json!({"properties": {"instanceView": {"executionState": "Succeeded", "exitCode": 0, "output": output}}})
}

fn expect_run(api: &FakeApi, what: &str, output: &str) {
    let fragment = format!("runCommands/e7lab-{what}");
    api.expect(Method::Put, &fragment, 201, json!({}))
        .expect(Method::Get, &fragment, 200, run_result(output))
        .expect(Method::Delete, &fragment, 200, json!({}));
}

/// Every request fails as when the Wi-Fi or VPN is gone.
struct Offline {
    calls: std::sync::Mutex<Vec<(Method, String)>>,
}

#[async_trait::async_trait]
impl crate::api::Api for Offline {
    async fn send(&self, method: Method, url: &str, _body: Option<serde_json::Value>) -> Result<crate::api::ApiResponse, crate::api::ApiError> {
        self.calls.lock().unwrap().push((method, url.to_owned()));
        Err(crate::api::ApiError::Failed("Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again.".into()))
    }
}

const SUB: &str = "22222222-2222-2222-2222-222222222222";
