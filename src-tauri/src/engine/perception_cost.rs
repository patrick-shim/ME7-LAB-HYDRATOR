//! Perception's cost this month, read from Cost Management in the resource
//! group where Perception pay-as-you-go bills. Read only: the app never
//! changes Perception's billing or its entitlement.
//!
//! The Defender portal's Cost & usage page reads at the billing account,
//! which Microsoft's own internal billing accounts refuse; the resource
//! group's costs can be read wherever your account may read that group.

use super::secops::{perception_entitlement_at, PerceptionEntitlement};
use crate::api::{Api, ApiError, Method, ARM, GRAPH};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const COST_API: &str = "api-version=2025-03-01";
/// Shown with every figure: Cost Management is not live.
pub const COST_LAG: &str = "Cost Management data is usually 8 to 24 hours behind, and this month's figures can change until the invoice closes.";
/// The most lines listed, biggest first.
const MAX_LINES: usize = 8;
/// Pages of the query read at most. A longer list is an error: its first
/// pages alone would show too low a cost.
const MAX_PAGES: usize = 20;

/// One resource's cost this month in the resource group.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CostLine {
    pub resource: String,
    pub service: String,
    pub amount: f64,
    /// Charged for Perception (its entitlement, or a Perception meter).
    pub perception: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PerceptionCost {
    /// on: Perception pay-as-you-go bills to a resource group you can read;
    /// out-of-view: Perception answers, but its billing is somewhere you cannot read;
    /// off: no Perception pay-as-you-go found.
    pub state: String,
    pub subscription: String,
    pub resource_group: String,
    pub currency: String,
    /// This month's charges for Perception.
    pub perception: f64,
    /// Everything else billed to the same resource group this month.
    pub other: f64,
    /// Whether any charge in the group is Perception's yet.
    pub found: bool,
    pub lines: Vec<CostLine>,
    /// One plain sentence: what was found and what it means.
    pub summary: String,
    pub portal_url: String,
}

fn cost_url(entitlement: &PerceptionEntitlement) -> String {
    format!(
        "{ARM}/subscriptions/{}/resourceGroups/{}/providers/Microsoft.CostManagement/query?{COST_API}",
        entitlement.subscription, entitlement.resource_group
    )
}

/// Cost analysis for the resource group in the Azure portal.
pub fn cost_analysis_url(tenant: &str, subscription: &str, group: &str) -> String {
    format!("https://portal.azure.com/#@{tenant}/resource/subscriptions/{subscription}/resourceGroups/{group}/costanalysis")
}

/// This month so far, one row per resource and service.
pub fn query_body(cost_column: &str) -> Value {
    json!({
        "type": "ActualCost",
        "timeframe": "MonthToDate",
        "dataset": {
            "granularity": "None",
            "aggregation": { "totalCost": { "name": cost_column, "function": "Sum" } },
            "grouping": [
                { "type": "Dimension", "name": "ResourceId" },
                { "type": "Dimension", "name": "ServiceName" }
            ]
        }
    })
}

fn is_perception(resource: &str, service: &str, entitlement: &PerceptionEntitlement) -> bool {
    let resource = resource.to_ascii_lowercase();
    (!entitlement.id.is_empty() && resource == entitlement.id.to_ascii_lowercase())
        || resource.contains("/providers/microsoft.security/serviceentitlements/")
        || service.to_ascii_lowercase().contains("perception")
}

/// Reads the query's rows into lines, by column name (Microsoft does not fix their order).
pub fn read_rows(page: &Value, entitlement: &PerceptionEntitlement, lines: &mut Vec<CostLine>, currency: &mut String) -> Result<(), ApiError> {
    // No content: Cost Management has nothing to list yet.
    if page.is_null() {
        return Ok(());
    }
    let columns: Vec<String> = page
        .pointer("/properties/columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| c.get("name").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase())
        .collect();
    let find = |names: &[&str]| columns.iter().position(|c| names.contains(&c.as_str()));
    let amount_at = find(&["pretaxcost", "cost", "totalcost", "costusd", "pretaxcostusd"]);
    let (resource_at, service_at, currency_at) = (find(&["resourceid"]), find(&["servicename"]), find(&["currency"]));
    // Without these the answer says nothing, which is not a cost of 0.
    let unknown = || ApiError::Failed("Its answer held no cost the app can read.".into());
    let amount_at = amount_at.ok_or_else(unknown)?;
    for row in page.pointer("/properties/rows").and_then(Value::as_array).into_iter().flatten() {
        let Some(cells) = row.as_array() else { continue };
        let cell = |at: Option<usize>| at.and_then(|i| cells.get(i)).and_then(Value::as_str).unwrap_or_default().to_owned();
        let amount = cells.get(amount_at).and_then(Value::as_f64).ok_or_else(unknown)?;
        let (resource, service) = (cell(resource_at), cell(service_at));
        if currency.is_empty() {
            *currency = cell(currency_at);
        }
        lines.push(CostLine { perception: is_perception(&resource, &service, entitlement), resource, service, amount });
    }
    Ok(())
}

/// The figures from the lines: Perception's, the rest, and the biggest lines.
pub fn summarize(entitlement: &PerceptionEntitlement, mut lines: Vec<CostLine>, currency: String, portal_url: String) -> PerceptionCost {
    let perception: f64 = lines.iter().filter(|l| l.perception).map(|l| l.amount).sum();
    let other: f64 = lines.iter().filter(|l| !l.perception).map(|l| l.amount).sum();
    let found = lines.iter().any(|l| l.perception);
    lines.sort_by(|a, b| b.amount.partial_cmp(&a.amount).unwrap_or(std::cmp::Ordering::Equal));
    lines.truncate(MAX_LINES);
    let currency = if currency.is_empty() { "USD".to_owned() } else { currency };
    let summary = if found {
        format!(
            "Perception has cost {perception:.2} {currency} so far this month, billed to resource group {} of subscription {}.",
            entitlement.resource_group, entitlement.subscription
        )
    } else {
        format!(
            "No Perception charge is in this month's cost data for resource group {} yet (subscription {}). Perception bills per agent run, so a quiet month costs nothing.",
            entitlement.resource_group, entitlement.subscription
        )
    };
    PerceptionCost {
        state: "on".into(),
        subscription: entitlement.subscription.clone(),
        resource_group: entitlement.resource_group.clone(),
        currency,
        perception,
        other,
        found,
        lines,
        summary,
        portal_url,
    }
}

fn refused(entitlement: &PerceptionEntitlement, e: &ApiError, portal_url: &str) -> String {
    match e {
        ApiError::Permission(m) if !crate::auth::renewal_refused(m) => format!(
            "Your account cannot read costs in resource group {} of subscription {}. Cost Management Reader (or Reader) there allows it: a subscription Owner can give it in the Azure portal > Subscriptions > the subscription > Access control (IAM).",
            entitlement.resource_group, entitlement.subscription
        ),
        e => format!("Cost Management did not answer: {e} Open Cost analysis for the resource group instead: {portal_url}"),
    }
}

/// Perception's cost this month. Never changes anything.
pub async fn perception_cost(api: &dyn Api, tenant: &str) -> Result<PerceptionCost, String> {
    let Some(entitlement) = perception_entitlement_at(api).await? else {
        // Perception may still be on, billed in a subscription this account cannot read.
        let answers = match api.get_opt(&format!("{GRAPH}/beta/security/agenticSecurity/playbookDefinitions")).await {
            Ok(answer) => answer.as_ref().and_then(|a| a.get("value")).and_then(Value::as_array).is_some_and(|v| !v.is_empty()),
            // Microsoft refuses a tenant without Perception.
            Err(e) if e.status() == Some(403) => false,
            Err(e) => return Err(format!("The app could not read whether Perception is on in this tenant: {e}")),
        };
        return Ok(if answers {
            PerceptionCost {
                state: "out-of-view".into(),
                summary: "Perception is on in this tenant, but its pay-as-you-go billing is in a subscription your account cannot read. Ask that subscription's Owner for Cost Management Reader, then check again.".into(),
                ..Default::default()
            }
        } else {
            PerceptionCost {
                state: "off".into(),
                summary: "Perception pay-as-you-go is not on in any subscription your account can read, so Perception has no Azure cost here.".into(),
                ..Default::default()
            }
        });
    };
    let portal_url = cost_analysis_url(tenant, &entitlement.subscription, &entitlement.resource_group);
    let mut last = None;
    // Older billing accounts name the cost column PreTaxCost; newer ones Cost.
    for column in ["PreTaxCost", "Cost"] {
        let body = query_body(column);
        let mut next = Some(cost_url(&entitlement));
        let mut lines = Vec::new();
        let mut currency = String::new();
        let mut pages = 0;
        let mut failed = None;
        while let Some(url) = next.take() {
            pages += 1;
            match api.call(Method::Post, &url, Some(body.clone())).await {
                Ok(page) => {
                    if let Err(e) = read_rows(&page, &entitlement, &mut lines, &mut currency) {
                        failed = Some(e);
                        break;
                    }
                    next = page.pointer("/properties/nextLink").and_then(Value::as_str).filter(|link| !link.is_empty()).map(str::to_owned);
                    if next.as_ref().is_some_and(|link| pages >= MAX_PAGES || !link.starts_with(&format!("{ARM}/"))) {
                        failed = Some(ApiError::Failed("The list of costs is too long to read here.".into()));
                        break;
                    }
                }
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        match failed {
            None => return Ok(summarize(&entitlement, lines, currency, portal_url)),
            Some(e @ ApiError::Failed(_)) if e.status() == Some(400) && column == "PreTaxCost" => last = Some(e),
            Some(e) => return Err(refused(&entitlement, &e, &portal_url)),
        }
    }
    Err(refused(&entitlement, &last.expect("a query was sent"), &portal_url))
}

/// The lines the command line prints.
pub fn cost_lines(cost: &PerceptionCost) -> Vec<String> {
    let mut out = vec![format!("PERCEPTION_COST state={} {}", cost.state, cost.summary)];
    if cost.state == "on" {
        out.push(format!("PERCEPTION {:.2} {} this month (other charges in the same resource group: {:.2} {})", cost.perception, cost.currency, cost.other, cost.currency));
        for line in &cost.lines {
            let tag = if line.perception { "PERCEPTION_LINE" } else { "LINE" };
            out.push(format!("{tag} {:.2} {} {} {}", line.amount, cost.currency, line.service, line.resource));
        }
        out.push(format!("NOTE {COST_LAG}"));
        out.push(format!("OPEN {}", cost.portal_url));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::FakeApi;

    fn entitlement_rows() -> Value {
        json!({ "data": [{ "id": "/subscriptions/s1/resourceGroups/a365-databricks/providers/Microsoft.Security/serviceEntitlements/perceptionpayasyougo", "subscriptionId": "s1", "resourceGroup": "a365-databricks" }] })
    }

    fn page(rows: Value) -> Value {
        json!({ "properties": {
            "columns": [{ "name": "PreTaxCost", "type": "Number" }, { "name": "ResourceId", "type": "String" }, { "name": "ServiceName", "type": "String" }, { "name": "Currency", "type": "String" }],
            "rows": rows
        }})
    }

    #[tokio::test]
    async fn perception_is_told_apart_from_the_rest_of_its_resource_group() {
        let api = FakeApi::new();
        api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, entitlement_rows());
        api.expect(Method::Post, "/subscriptions/s1/resourceGroups/a365-databricks/providers/Microsoft.CostManagement/query?api-version=2025-03-01", 200, page(json!([
            [12.5, "/subscriptions/s1/resourcegroups/a365-databricks/providers/microsoft.security/serviceentitlements/perceptionpayasyougo", "Microsoft Defender", "USD"],
            [40.0, "/subscriptions/s1/resourcegroups/a365-databricks/providers/microsoft.databricks/workspaces/w1", "Azure Databricks", "USD"]
        ])));
        let cost = perception_cost(&api, "contoso.onmicrosoft.com").await.unwrap();
        assert_eq!((cost.state.as_str(), cost.perception, cost.other, cost.found), ("on", 12.5, 40.0, true));
        assert!(cost.summary.contains("12.50 USD") && cost.summary.contains("a365-databricks"), "{}", cost.summary);
        assert_eq!(cost.lines[0].service, "Azure Databricks", "biggest first");
        assert!(cost.portal_url.ends_with("/resourceGroups/a365-databricks/costanalysis"));
        let body = api.calls_matching(Method::Post, "CostManagement/query")[0].clone().unwrap();
        assert_eq!(body["timeframe"], "MonthToDate");
        assert!(api.calls.lock().unwrap().iter().all(|(m, _, _)| *m == Method::Post), "only reads: a Resource Graph query and a cost query");
    }

    #[tokio::test]
    async fn a_newer_billing_account_is_asked_for_its_cost_column() {
        let api = FakeApi::new();
        api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, entitlement_rows());
        api.expect(Method::Post, "CostManagement/query", 400, json!({ "error": { "code": "BadRequest", "message": "Invalid aggregation column PreTaxCost" } }));
        api.expect(Method::Post, "CostManagement/query", 200, json!({ "properties": { "columns": [{ "name": "Cost" }, { "name": "ResourceId" }, { "name": "ServiceName" }, { "name": "Currency" }], "rows": [] } }));
        let cost = perception_cost(&api, "t").await.unwrap();
        assert!(!cost.found && cost.summary.contains("No Perception charge"), "{}", cost.summary);
        assert_eq!(api.calls_matching(Method::Post, "CostManagement/query")[1].as_ref().unwrap()["dataset"]["aggregation"]["totalCost"]["name"], "Cost");
    }

    #[tokio::test]
    async fn no_cost_access_says_which_role_reads_it() {
        let api = FakeApi::new();
        api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, entitlement_rows());
        api.expect(Method::Post, "CostManagement/query", 403, json!({ "error": { "code": "AuthorizationFailed" } }));
        let e = perception_cost(&api, "t").await.unwrap_err();
        assert!(e.contains("Cost Management Reader") && e.contains("a365-databricks"), "{e}");
    }

    #[tokio::test]
    async fn perception_billed_out_of_view_or_off() {
        let api = FakeApi::new();
        api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, json!({ "data": [] }));
        api.expect(Method::Get, "playbookDefinitions", 200, json!({ "value": [{ "id": "p1" }] }));
        assert_eq!(perception_cost(&api, "t").await.unwrap().state, "out-of-view");
        api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, json!({ "data": [] }));
        api.expect(Method::Get, "playbookDefinitions", 403, json!({}));
        let off = perception_cost(&api, "t").await.unwrap();
        assert_eq!(off.state, "off");
        assert_eq!(cost_lines(&off).len(), 1);
        // No answer is not "off".
        api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, json!({ "data": [] }));
        api.expect(Method::Get, "playbookDefinitions", 503, json!({}));
        assert!(perception_cost(&api, "t").await.unwrap_err().contains("could not read whether Perception is on"));
        api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, json!({}));
        assert!(perception_cost(&api, "t").await.is_err());
    }

    /// Cost Management answers with no content while there is nothing to list.
    #[tokio::test]
    async fn no_cost_data_yet_is_not_an_error() {
        let api = FakeApi::new();
        api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, entitlement_rows());
        api.expect(Method::Post, "CostManagement/query", 204, Value::Null);
        assert!(perception_cost(&api, "t").await.unwrap().summary.starts_with("No Perception charge"));
    }

    /// Part of the costs, or none the app can read, is never shown as the whole.
    #[tokio::test]
    async fn a_cost_list_read_in_part_is_an_error() {
        let mut elsewhere = page(json!([[1.0, "r", "s", "USD"]]));
        elsewhere["properties"]["nextLink"] = json!("https://example.org/next");
        let unknown = json!({ "properties": { "columns": [{ "name": "Amount" }, { "name": "ResourceId" }], "rows": [[7.0, "r"]] } });
        for answer in [elsewhere, unknown, page(json!([[null, "r", "s", "USD"]]))] {
            let api = FakeApi::new();
            api.expect(Method::Post, "Microsoft.ResourceGraph/resources", 200, entitlement_rows());
            api.expect(Method::Post, "CostManagement/query", 200, answer);
            let e = perception_cost(&api, "t").await.unwrap_err();
            assert!(e.contains("Open Cost analysis"), "{e}");
        }
    }
}
