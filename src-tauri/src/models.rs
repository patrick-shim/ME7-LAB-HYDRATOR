use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub tenant_id: String,
    pub tenant_name: String,
    pub user_id: String,
    pub display_name: String,
    pub user_principal_name: String,
    #[serde(default)]
    pub default_domain: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub id: String,
    pub display_name: String,
    pub state: String,
    pub tenant_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionList {
    pub subscriptions: Vec<Subscription>,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub scanned_at: String,
    pub tenant_id: String,
    pub subscription_id: Option<String>,
    pub checks: Vec<ReadinessCheck>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadinessCheck {
    pub id: String,
    pub title: String,
    pub category: CheckCategory,
    pub scenarios: Vec<Scenario>,
    pub status: CheckStatus,
    pub summary: String,
    pub evidence: Vec<String>,
    pub remediation: String,
    pub portal_url: String,
    pub source_url: String,
    pub required_permissions: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckCategory {
    Licenses,
    Roles,
    Connectors,
    Payg,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scenario {
    ManagedEndpoint,
    LocalAi,
    SecurityOperations,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Ready,
    Missing,
    PermissionRequired,
    ManualCheck,
    Unknown,
    NotApplicable,
}
