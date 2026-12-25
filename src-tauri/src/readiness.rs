//! Read-only Microsoft Graph / ARM readiness probes.
//!
//! An incomplete or denied read is never interpreted as an absent configuration.
//! Product capabilities without a verified read surface remain manual checks.
use crate::models::{CheckCategory, CheckStatus, ReadinessCheck, ScanReport, Scenario, SessionInfo, Subscription};
use reqwest::{Client, Url};
use serde_json::Value;
use std::collections::{HashSet, BTreeSet};

const GRAPH: &str = "https://graph.microsoft.com";
const ARM: &str = "https://management.azure.com";
const LICENSE_DOC: &str = "https://learn.microsoft.com/en-us/entra/identity/users/licensing-service-plan-reference";
const ROLE_DOC: &str = "https://learn.microsoft.com/en-us/graph/api/rbacapplication-list-roleassignments";
const MAX_PAGES: usize = 100;

#[derive(Clone, Debug)]
struct ProbeError {
    permission: bool,
    message: String,
    /// Azure answered that the workspace has no Microsoft Sentinel (400).
    not_sentinel: bool,
}

impl ProbeError {
    fn unknown(message: impl Into<String>) -> Self { Self { permission: false, message: message.into(), not_sentinel: false } }
    fn status(&self) -> CheckStatus {
        if self.permission { CheckStatus::PermissionRequired } else { CheckStatus::Unknown }
    }
}

fn http_error(status: u16) -> ProbeError {
    let message = match status {
        401 => "Authentication expired or the API requires another token audience. Sign in again.",
        403 => "Microsoft refused this read, so the app cannot tell whether it is there. Check that your account has the role for it, or choose Set up this tenant again on Connect, then run the scan again.",
        404 => "The read endpoint or resource is unavailable. This does not prove that the tenant feature is disabled.",
        429 => "Microsoft throttled this read, also after the app tried again. Try again in a few minutes; no absence was inferred.",
        _ => "The Microsoft API did not complete this read, also after the app tried again. Try again; no absence was inferred.",
    };
    ProbeError { permission: matches!(status, 401 | 403), message: format!("HTTP {status}: {message}"), not_sentinel: false }
}

/// Validate every page URL before attaching its audience-specific bearer token.
fn checked_url(raw: &str, audience: &str) -> Result<Url, ProbeError> {
    let url = Url::parse(raw).map_err(|_| ProbeError::unknown("The API returned an invalid continuation URL."))?;
    let expected = Url::parse(audience).expect("static audience URL");
    if url.scheme() != "https" || url.host_str() != expected.host_str()
        || !url.username().is_empty() || url.password().is_some()
        || url.port().is_some() || url.fragment().is_some() {
        return Err(ProbeError::unknown("Rejected an unexpected API continuation URL."));
    }
    Ok(url)
}

/// Waits before each new try of a read that failed for a passing reason
/// (throttled, busy, or the network), unless Microsoft names its own wait.
const READ_WAITS: [u64; 3] = [2, 4, 8];

async fn get(client: &Client, token: &str, raw: &str, audience: &str) -> Result<Value, ProbeError> {
    let url = checked_url(raw, audience)?;
    let mut attempt = 0;
    loop {
        let sent = client.get(url.clone()).bearer_auth(token).header("Accept", "application/json")
            .timeout(std::time::Duration::from_secs(25)).send().await;
        let (wait, error) = match sent {
            Err(_) => (READ_WAITS.get(attempt).copied(), ProbeError::unknown("Network request failed or timed out. Check the network connection (Wi-Fi, VPN or proxy), then try again.")),
            Ok(response) if response.status().is_success() => {
                return response.json().await.map_err(|_| ProbeError::unknown("The API returned an unexpected response format."));
            }
            Ok(response) => {
                let status = response.status().as_u16();
                let passing = matches!(status, 429 | 500 | 502 | 503 | 504);
                let named = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok()).map(|s| s.min(30));
                let mut error = http_error(status);
                // A workspace without Microsoft Sentinel answers its connector list with 400.
                if status == 400 {
                    error.not_sentinel = response.text().await.unwrap_or_default().contains("not onboarded to Microsoft Sentinel");
                }
                (READ_WAITS.get(attempt).copied().filter(|_| passing).map(|w| named.unwrap_or(w)), error)
            }
        };
        match wait {
            Some(wait) => {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            }
            None => return Err(error),
        }
    }
}

async fn collection(client: &Client, token: &str, raw: &str, audience: &str) -> Result<Vec<Value>, ProbeError> {
    let mut next = raw.to_owned();
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for _ in 0..MAX_PAGES {
        if !seen.insert(next.clone()) { return Err(ProbeError::unknown("The API repeated a continuation page; this inventory is incomplete.")); }
        let body = get(client, token, &next, audience).await?;
        let values = body.get("value").and_then(Value::as_array)
            .ok_or_else(|| ProbeError::unknown("Microsoft's answer was not a list, so this could not be checked. Run the scan again."))?;
        result.extend(values.iter().cloned());
        match body.get("@odata.nextLink").or_else(|| body.get("nextLink")) {
            None | Some(Value::Null) => return Ok(result),
            Some(Value::String(link)) if link.is_empty() => return Ok(result),
            Some(Value::String(link)) => { checked_url(link, audience)?; next = link.clone(); }
            _ => return Err(ProbeError::unknown("The API returned an invalid continuation marker.")),
        }
    }
    Err(ProbeError::unknown("There is too much to read all of it, so the app cannot tell whether something is missing."))
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str { value.get(key).and_then(Value::as_str).unwrap_or("") }
fn strings(values: &[&str]) -> Vec<String> { values.iter().map(|v| (*v).to_owned()).collect() }
fn all() -> Vec<Scenario> { vec![Scenario::ManagedEndpoint, Scenario::LocalAi, Scenario::SecurityOperations] }

fn check(id: &str, title: &str, category: CheckCategory, scenarios: Vec<Scenario>, portal: &str, source: &str, permissions: &[&str]) -> ReadinessCheck {
    ReadinessCheck {
        id: id.into(), title: title.into(), category, scenarios,
        status: CheckStatus::Unknown, summary: String::new(), evidence: Vec::new(), remediation: String::new(),
        portal_url: portal.into(), source_url: source.into(), required_permissions: strings(permissions),
    }
}

fn failed(mut item: ReadinessCheck, error: &ProbeError) -> ReadinessCheck {
    item.status = error.status();
    item.summary = error.message.clone();
    item.remediation = "Resolve the read limitation, then rescan. Do not enable or purchase a feature based only on this result.".into();
    item
}

#[allow(clippy::too_many_arguments)]
fn manual(id: &str, title: &str, category: CheckCategory, scenarios: Vec<Scenario>, summary: &str, action: &str, portal: &str, source: &str) -> ReadinessCheck {
    let mut item = check(id, title, category, scenarios, portal, source, &[]);
    item.status = CheckStatus::ManualCheck;
    item.summary = summary.into();
    item.remediation = action.into();
    item
}

pub async fn get_profile(client: &Client, graph_token: &str, requested_tenant: &str) -> Result<SessionInfo, String> {
    let me_url = format!("{GRAPH}/v1.0/me?$select=id,displayName,userPrincipalName");
    let org_url = format!("{GRAPH}/v1.0/organization?$select=id,displayName,verifiedDomains");
    let (me, organizations) = tokio::join!(
        get(client, graph_token, &me_url, GRAPH),
        collection(client, graph_token, &org_url, GRAPH)
    );
    // Read right after the browser sign-in: say what to do in sign-in terms.
    let unread = |e: ProbeError| format!("You signed in, but Microsoft Graph did not answer the read of your profile and tenant ({}). Sign in again in a minute: the browser usually signs you in without asking.", e.message);
    let me = me.map_err(unread)?;
    let organizations = organizations.map_err(unread)?;
    let organization = organizations.iter().find(|org| tenant_matches(org, requested_tenant))
        .ok_or("The signed-in organization does not match the requested tenant. Sign out and choose the correct directory.")?;
    let tenant_id = field(organization, "id");
    let user_id = field(&me, "id");
    if uuid::Uuid::parse_str(tenant_id).is_err() || uuid::Uuid::parse_str(user_id).is_err() {
        return Err("Microsoft returned an invalid tenant or user identifier.".into());
    }
    Ok(SessionInfo {
        tenant_id: tenant_id.into(), tenant_name: field(organization, "displayName").into(),
        user_id: user_id.into(), display_name: field(&me, "displayName").into(),
        user_principal_name: field(&me, "userPrincipalName").into(),
        default_domain: organization.get("verifiedDomains").and_then(Value::as_array)
            .and_then(|d| d.iter().find(|x| x.get("isDefault").and_then(Value::as_bool) == Some(true)))
            .map(|d| field(d, "name").to_owned()).unwrap_or_default(),
    })
}

/// A warning when the signed-in account holds no active tenant-wide Global
/// Administrator (or Privileged Role Administrator) role, directly or through
/// a group. None when it does, or when the roles could not be read.
pub async fn admin_role_warning(client: &Client, graph_token: &str, session: &SessionInfo) -> Option<String> {
    let principals = memberships(client, graph_token, &session.user_id).await;
    let roles = directory_roles(client, graph_token, &principals).await.ok()?;
    let admin = roles.iter().filter(|role| field(role, "directoryScopeId") == "/").any(|role| {
        let definition = &role["roleDefinition"];
        definition.get("isBuiltIn").and_then(Value::as_bool) == Some(true)
            && ["Global Administrator", "Privileged Role Administrator"].iter().any(|name| field(definition, "displayName").eq_ignore_ascii_case(name))
    });
    (!admin).then(|| format!(
        "You are signed in as {}, which is not an active Global Administrator of {} right now. Hydrate changes tenant-wide settings and needs that role. If the role is eligible for you in Privileged Identity Management, activate it (Entra admin center > Identity governance > Privileged Identity Management > My roles), then choose Sign in again on Connect. Otherwise choose Sign in again and use the lab tenant's admin account.",
        session.user_principal_name, session.tenant_name
    ))
}

fn tenant_matches(org: &Value, requested: &str) -> bool {
    let requested = requested.trim();
    field(org, "id").eq_ignore_ascii_case(requested)
        || org.get("verifiedDomains").and_then(Value::as_array).is_some_and(|domains|
            domains.iter().any(|domain| field(domain, "name").eq_ignore_ascii_case(requested)))
}

pub async fn list_subscriptions(client: &Client, arm_token: &str) -> Result<Vec<Subscription>, String> {
    let values = collection(client, arm_token, &format!("{ARM}/subscriptions?api-version=2022-12-01"), ARM).await.map_err(|e| e.message)?;
    Ok(values.iter().filter_map(|value| {
        let id = field(value, "subscriptionId");
        if uuid::Uuid::parse_str(id).is_err() { return None; }
        Some(Subscription { id: id.into(), display_name: field(value, "displayName").into(), state: field(value, "state").into(), tenant_id: field(value, "tenantId").into() })
    }).collect())
}

struct LicenseSpec {
    id: &'static str, name: &'static str, plan_ids: &'static [&'static str], plan_names: &'static [&'static str], scenarios: Vec<Scenario>,
}

fn license_specs() -> Vec<LicenseSpec> {
    vec![
        LicenseSpec { id: "entra-premium", name: "Entra ID P1 or P2", plan_ids: &["41781fb2-bc02-4b7c-bd55-b576c07bb09d", "eec0eb4f-6444-4f95-aba0-50c24d67f998"], plan_names: &["AAD_PREMIUM", "AAD_PREMIUM_P2"], scenarios: all() },
        LicenseSpec { id: "intune", name: "Intune Plan 1", plan_ids: &["c1ec4a95-1f05-45b3-a911-aa3fa01094f5"], plan_names: &["INTUNE_A"], scenarios: vec![Scenario::ManagedEndpoint, Scenario::LocalAi] },
        LicenseSpec { id: "mde", name: "Defender for Endpoint Plan 2 service", plan_ids: &["871d91ec-ec1a-452b-a83f-bd76c7d770ef"], plan_names: &["WINDEFATP"], scenarios: all() },
        LicenseSpec { id: "internet-access", name: "Entra Internet Access", plan_ids: &["8d23cb83-ab07-418f-8517-d7aca77307dc"], plan_names: &["Entra_Premium_Internet_Access"], scenarios: vec![Scenario::LocalAi] },
        LicenseSpec { id: "agent-365", name: "Agent 365", plan_ids: &["d0ce5ebb-9db0-491f-b780-8973a1d815fe"], plan_names: &["AGENT_365"], scenarios: vec![Scenario::LocalAi] },
    ]
}

fn matches_plan(plan: &Value, spec: &LicenseSpec) -> bool {
    spec.plan_ids.iter().any(|id| field(plan, "servicePlanId").eq_ignore_ascii_case(id))
        || spec.plan_names.iter().any(|name| field(plan, "servicePlanName").eq_ignore_ascii_case(name))
}

fn license_checks(skus: &Result<Vec<Value>, ProbeError>, assigned: &Result<Value, ProbeError>) -> Vec<ReadinessCheck> {
    let mut results = Vec::new();
    for spec in license_specs() {
        let mut tenant = check(&format!("license-{}-tenant", spec.id), &format!("{} — tenant", spec.name), CheckCategory::Licenses, spec.scenarios.clone(), "https://admin.microsoft.com/#/licenses", LICENSE_DOC, &["LicenseAssignment.Read.All"]);
        let mut user = check(&format!("license-{}-user", spec.id), &format!("{} — signed-in user", spec.name), CheckCategory::Licenses, spec.scenarios.clone(), "https://admin.microsoft.com/#/users", LICENSE_DOC, &["User.Read"]);
        match skus {
            Err(error) => tenant = failed(tenant, error),
            Ok(skus) => {
                let mut matches = Vec::new();
                let mut enabled = false;
                for sku in skus {
                    if let Some(plans) = sku.get("servicePlans").and_then(Value::as_array) {
                        for plan in plans.iter().filter(|plan| matches_plan(plan, &spec)) {
                            let capability = field(sku, "capabilityStatus");
                            let status = field(plan, "provisioningStatus");
                            enabled |= capability == "Enabled" && status == "Success";
                            matches.push(format!("{}: {} / {}", field(sku, "skuPartNumber"), capability, status));
                        }
                    }
                }
                if enabled {
                    tenant.status = CheckStatus::Ready;
                    tenant.summary = "A recognized service plan is enabled and provisioned in the tenant. User assignment is checked separately.".into();
                } else if matches.is_empty() {
                    tenant.status = CheckStatus::Missing;
                    tenant.summary = "No recognized service plan was found in the complete subscribed SKU inventory.".into();
                } else {
                    tenant.status = CheckStatus::Unknown;
                    tenant.summary = "A matching service plan exists but is not reported as fully enabled and provisioned.".into();
                }
                tenant.evidence = matches;
                tenant.remediation = "Review the tenant's service plans and entitlement. Mapping is for commercial-cloud plans; new or special offers need manual verification before purchasing.".into();
            }
        }
        match assigned {
            Err(error) => user = failed(user, error),
            Ok(body) => match body.get("assignedPlans").and_then(Value::as_array) {
                None => user = failed(user, &ProbeError::unknown("Microsoft did not send your account's licenses, so they could not be checked. Run the scan again.")),
                Some(plans) => {
                    let matching: Vec<_> = plans.iter().filter(|plan| matches_plan(plan, &spec)).collect();
                    let enabled = matching.iter().any(|plan| field(plan, "capabilityStatus") == "Enabled");
                    user.status = if enabled { CheckStatus::Ready } else { CheckStatus::Missing };
                    user.summary = if enabled { "The recognized service plan is enabled for the signed-in account." } else { "No enabled matching service plan is assigned to the signed-in account. A separately licensed lab user may satisfy the exercise." }.into();
                    user.evidence = matching.iter().map(|plan| format!("{}: {}", field(plan, "servicePlanId"), field(plan, "capabilityStatus"))).collect();
                    user.remediation = "Use a licensed lab account or review its license assignment. Administrative access by itself does not prove workload licensing.".into();
                }
            }
        }
        results.extend([tenant, user]);
    }
    results
}

async fn memberships(client: &Client, token: &str, user_id: &str) -> Result<Vec<String>, ProbeError> {
    let groups = collection(client, token, &format!("{GRAPH}/v1.0/me/transitiveMemberOf/microsoft.graph.group?$select=id"), GRAPH).await?;
    let mut principals = vec![user_id.to_owned()];
    for group in groups {
        let id = field(&group, "id");
        if uuid::Uuid::parse_str(id).is_err() { return Err(ProbeError::unknown("A group membership identifier was unavailable; role coverage is incomplete.")); }
        principals.push(id.to_owned());
    }
    Ok(principals)
}

async fn directory_roles(client: &Client, token: &str, principals: &Result<Vec<String>, ProbeError>) -> Result<Vec<Value>, ProbeError> {
    let principals = principals.as_ref().map_err(Clone::clone)?;
    // Ask only for these principals (one request each; Graph refuses "in"
    // here), so a large tenant does not exhaust the page cap. Many groups, or
    // a refused filter, fall back to the full list.
    let mut filtered = Vec::new();
    let mut refused = principals.len() > 40;
    for principal in if refused { &principals[..0] } else { &principals[..] } {
        match collection(client, token, &format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments?$filter=principalId%20eq%20'{principal}'&$expand=roleDefinition"), GRAPH).await {
            Ok(mut roles) => filtered.append(&mut roles),
            Err(_) => {
                refused = true;
                break;
            }
        }
    }
    let roles = if refused {
        collection(client, token, &format!("{GRAPH}/v1.0/roleManagement/directory/roleAssignments?$expand=roleDefinition"), GRAPH).await?
    } else {
        filtered
    };
    Ok(roles.into_iter().filter(|role| principals.iter().any(|p| p.eq_ignore_ascii_case(field(role, "principalId")))).collect())
}

fn role_result(mut item: ReadinessCheck, roles: &Result<Vec<Value>, ProbeError>, accepted: &[&str]) -> ReadinessCheck {
    let roles = match roles { Ok(values) => values, Err(error) => return failed(item, error) };
    let tenant_roles: Vec<_> = roles.iter().filter(|role| field(role, "directoryScopeId") == "/").collect();
    let recognized: Vec<_> = tenant_roles.iter().filter(|role| {
        let definition = &role["roleDefinition"];
        definition.get("isBuiltIn").and_then(Value::as_bool) == Some(true)
            && accepted.iter().any(|name| field(definition, "displayName").eq_ignore_ascii_case(name))
    }).collect();
    let has_unclassified = tenant_roles.iter().any(|role| role["roleDefinition"].get("isBuiltIn").and_then(Value::as_bool) != Some(true));
    if !recognized.is_empty() {
        item.status = CheckStatus::Ready;
        item.summary = "An active tenant-wide built-in role was found, including active group membership.".into();
    } else if has_unclassified {
        item.status = CheckStatus::Unknown;
        item.summary = "A custom or unclassified role assignment exists. Its effective actions need manual review.".into();
    } else {
        item.status = CheckStatus::Missing;
        item.summary = "No matching active tenant-wide built-in role was found. Eligible PIM roles are not active grants.".into();
    }
    item.evidence = tenant_roles.iter().map(|role| format!("{} ({})", field(&role["roleDefinition"], "displayName"), field(role, "roleDefinitionId"))).collect();
    item.remediation = format!("Required setup role: {}. Activate an eligible role if appropriate, then rescan. Product-specific permissions remain separate.", accepted.join(" or "));
    item
}

fn directory_role_checks(roles: &Result<Vec<Value>, ProbeError>) -> Vec<ReadinessCheck> {
    [
        ("role-intune", "Intune setup role", vec![Scenario::ManagedEndpoint, Scenario::LocalAi], vec!["Intune Administrator", "Global Administrator"]),
        ("role-security", "Security administration role", all(), vec!["Security Administrator", "Global Administrator"]),
        ("role-ai", "Agent 365 administration role", vec![Scenario::LocalAi], vec!["AI Administrator", "Global Administrator"]),
        ("role-gsa", "Global Secure Access setup role", vec![Scenario::LocalAi], vec!["Global Secure Access Administrator", "Global Administrator"]),
    ].into_iter().map(|(id, title, scenarios, accepted)| role_result(check(id, title, CheckCategory::Roles, scenarios, "https://entra.microsoft.com/#view/Microsoft_AAD_IAM/AllRolesBlade", ROLE_DOC, &["RoleManagement.Read.Directory", "Directory.Read.All"]), roles, &accepted)).collect()
}

fn connector_checks(mtd: &Result<Vec<Value>, ProbeError>, gsa: &Result<Vec<Value>, ProbeError>, mdm: &Result<Vec<Value>, ProbeError>, devices: &Result<Vec<Value>, ProbeError>) -> Vec<ReadinessCheck> {
    let mut threat = check("connector-intune-mde", "Intune Windows threat-defense connector", CheckCategory::Connectors, vec![Scenario::ManagedEndpoint, Scenario::LocalAi], "https://intune.microsoft.com/#view/Microsoft_Intune_DeviceSettings/TenantAdminConnectorsMenu/~/windowsDefender", "https://learn.microsoft.com/en-us/graph/api/intune-onboarding-mobilethreatdefenseconnector-list?view=graph-rest-1.0", &["DeviceManagementServiceConfig.Read.All"]);
    match mtd {
        Err(error) => threat = failed(threat, error),
        Ok(connectors) => {
            let windows: Vec<_> = connectors.iter().filter(|c| c.get("windowsEnabled").and_then(Value::as_bool) == Some(true)).collect();
            if connectors.is_empty() || windows.is_empty() {
                threat.status = CheckStatus::Missing;
                threat.summary = "No connector with Windows compliance integration enabled was returned.".into();
            } else {
                // The stable collection does not expose a reliable provider display name.
                // windowsEnabled / MDE security-management attachment alone do not prove MDE onboarding.
                threat.status = CheckStatus::ManualCheck;
                threat.summary = "Windows threat-defense integration is configured. Verify this is the intended Defender connection and that endpoint onboarding is healthy.".into();
            }
            threat.evidence = connectors.iter().map(|c| format!("Connector {}: state={}, windowsEnabled={}, MDE configuration management={}", field(c,"id"), field(c,"partnerState"), c.get("windowsEnabled").unwrap_or(&Value::Null), c.get("microsoftDefenderForEndpointAttachEnabled").unwrap_or(&Value::Null))).collect();
            threat.remediation = "Review the Intune–Defender connector in both portals. This read tests the Windows compliance integration, not sensor health or enrollment.".into();
        }
    }
    let mut forwarding = check("connector-gsa", "GSA Internet traffic forwarding (preview API)", CheckCategory::Connectors, vec![Scenario::LocalAi], "https://entra.microsoft.com/#view/Microsoft_Azure_Network_Access/TrafficForwardingMenuBlade", "https://learn.microsoft.com/en-us/graph/api/networkaccess-networkaccessroot-list-forwardingprofiles?view=graph-rest-beta", &["NetworkAccess.Read.All"]);
    match gsa {
        Err(error) => forwarding = failed(forwarding, error),
        Ok(profiles) => {
            let internet: Vec<_> = profiles.iter().filter(|p| field(p,"trafficForwardingType") == "internet").collect();
            let enabled = internet.iter().any(|p| field(p,"state") == "enabled");
            forwarding.status = if enabled { CheckStatus::Ready } else { CheckStatus::Missing };
            forwarding.summary = if enabled { "The Internet forwarding profile is enabled. Device acquisition and TLS inspection still need an exercise." } else { "No enabled Internet forwarding profile was found." }.into();
            forwarding.evidence = internet.iter().map(|p| format!("{}: {}", field(p,"name"), field(p,"state"))).collect();
            forwarding.remediation = "Review forwarding assignments, client version, and TLS inspection in GSA. This beta read is not proof of acquired agent traffic.".into();
        }
    }
    let mut enrollment = check("connector-mdm", "Automatic MDM enrollment scope (preview API)", CheckCategory::Connectors, vec![Scenario::ManagedEndpoint, Scenario::LocalAi], "https://entra.microsoft.com/#view/Microsoft_AAD_IAM/ActiveDirectoryMenuBlade/~/Mobility", "https://learn.microsoft.com/en-us/graph/api/mobiledevicemanagementpolicies-list?view=graph-rest-beta", &["Policy.Read.All"]);
    match mdm {
        Err(error) => enrollment = failed(enrollment, error),
        Ok(policies) => {
            // This well-known application ID identifies Microsoft Intune's MDM policy.
            let policy = policies.iter().find(|p| field(p,"id").eq_ignore_ascii_case("0000000a-0000-0000-c000-000000000000"));
            if let Some(policy) = policy {
                let scope = field(policy,"appliesTo");
                enrollment.status = match scope { "all" => CheckStatus::Ready, "none" => CheckStatus::Missing, _ => CheckStatus::ManualCheck };
                enrollment.summary = match scope { "all" => "Intune automatic enrollment targets all users. Enrollment restrictions and device eligibility still apply.", "none" => "Intune automatic enrollment does not target users.", "selected" => "Intune enrollment targets selected groups; verify membership of the intended lab user.", _ => "The Intune enrollment policy was found, but its scope needs verification." }.into();
                enrollment.evidence.push(format!("Microsoft Intune policy: appliesTo={scope}"));
            } else {
                enrollment.status = CheckStatus::Missing;
                enrollment.summary = "The Microsoft Intune automatic enrollment policy was not returned.".into();
            }
            enrollment.remediation = "Review the Intune MDM user scope. This scanner does not change enrollment or create a device.".into();
        }
    }
    let mut inventory = check("connector-intune-devices", "Intune Windows device inventory", CheckCategory::Connectors, vec![Scenario::ManagedEndpoint, Scenario::LocalAi], "https://intune.microsoft.com/#view/Microsoft_Intune_DeviceSettings/DevicesMenu/~/windowsDevices", "https://learn.microsoft.com/en-us/graph/api/intune-devices-manageddevice-list?view=graph-rest-1.0", &["DeviceManagementManagedDevices.Read.All"]);
    match devices {
        Err(error) => inventory = failed(inventory, error),
        Ok(devices) => {
            inventory.status = if devices.is_empty() { CheckStatus::Missing } else { CheckStatus::ManualCheck };
            inventory.summary = if devices.is_empty() { "No Windows managed devices were returned within your Intune visibility." } else { "Windows devices are visible. Choose a lab device in a later hydration step; existing devices are not assumed to belong to this lab." }.into();
            inventory.evidence.push(format!("{} visible Windows managed devices", devices.len()));
            inventory.remediation = "A new lab may legitimately have no devices. Enrollment and the device's current check-in will be verified when the endpoint recipe is implemented.".into();
        }
    }
    vec![threat, forwarding, enrollment, inventory]
}

fn manual_checks() -> Vec<ReadinessCheck> {
    vec![
        manual("license-purview", "Purview source-specific entitlement", CheckCategory::Licenses, vec![Scenario::LocalAi,Scenario::SecurityOperations], "Collection-policy licensing depends on the data source and protection feature. An E7 label alone is not a complete entitlement test.", "Review the intended collection source and its required service plans in Purview.", "https://purview.microsoft.com", "https://learn.microsoft.com/en-us/purview/collection-policies-policy-reference"),
        manual("license-perception", "Perception / iSOC eligibility", CheckCategory::Licenses, vec![Scenario::SecurityOperations], "Eligible E5/E7 tenants can expose Perception and iSOC, but tenant rollout and feature eligibility are not proven by directory licenses alone.", "Confirm the Perception and iSOC experiences appear for this tenant in Defender.", "https://security.microsoft.com", "https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-get-started"),
        manual("role-purview", "Purview role groups", CheckCategory::Roles, vec![Scenario::LocalAi,Scenario::SecurityOperations], "Purview workload role groups are separate from Entra administrator assignments; this build does not read Security & Compliance PowerShell.", "Verify the operator has the applicable collection/DLP role group for the chosen scenario.", "https://purview.microsoft.com", "https://learn.microsoft.com/en-us/purview/collection-policies-create-deploy-policy"),
        manual("connector-urbac", "Defender unified RBAC and Perception agent access", CheckCategory::Connectors, vec![Scenario::SecurityOperations], "No verified public read adapter is implemented for workload activation, agent data scopes, or run/view grants.", "In Defender, verify URBAC is active for at least one required workload and inspect each agent's data and run/view access.", "https://security.microsoft.com", "https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-permissions"),
        manual("connector-purview", "Purview collection and protection policies", CheckCategory::Connectors, vec![Scenario::LocalAi,Scenario::SecurityOperations], "Collection policy presence, source integration, and enforcement are distinct checks. This build does not run preview PowerShell policy reads.", "Inspect the scoped collection policy and separate protection policy. A synthetic activity test belongs to the next implementation phase.", "https://purview.microsoft.com", "https://learn.microsoft.com/en-us/purview/collection-policies-create-deploy-policy"),
        manual("connector-agent365", "Agent 365 registration and observability", CheckCategory::Connectors, vec![Scenario::LocalAi], "License presence does not prove agent registration, discovery, or retained observability data.", "Inspect the agent registry and telemetry for the intended agent; this read-only tenant scan creates no agents or test traffic.", "https://admin.microsoft.com", "https://learn.microsoft.com/en-us/microsoft-agent-365/developer/get-started"),
        manual("connector-gsa-tls", "GSA TLS inspection and agent traffic", CheckCategory::Connectors, vec![Scenario::LocalAi], "Enabled forwarding does not prove the Windows client is connected, certificates are trusted, or agent traffic is acquired.", "Review the scoped TLS policy and client health. The endpoint exercise will verify a synthetic request in a later phase.", "https://entra.microsoft.com", "https://learn.microsoft.com/en-us/entra/global-secure-access/concept-ai-agent-discovery"),
        manual("payg-purview", "Purview PAYG association", CheckCategory::Payg, vec![Scenario::LocalAi,Scenario::SecurityOperations], "The tenant billing association is not inferred from an Azure Purview resource. Some sources need PAYG; the documented GSA integration is per-seat.", "In Purview, inspect the selected source's billing requirements and linked subscription. Do not enable PAYG solely to clear this check.", "https://purview.microsoft.com", "https://learn.microsoft.com/en-us/purview/purview-payg-subscription-based-enablement"),
        manual("payg-perception", "Perception PAYG setup", CheckCategory::Payg, vec![Scenario::SecurityOperations], "No supported billing-state read adapter is implemented. Azure subscription access does not prove Perception PAYG is enabled.", "In Perception setup, verify PAYG and its billing destination. Current setup does not require Billing Administrator.", "https://security.microsoft.com", "https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-get-started"),
    ]
}

fn arm_unavailable(message: &str) -> Vec<ReadinessCheck> {
    let error = ProbeError { permission: true, message: message.into(), not_sentinel: false };
    [
        ("azure-subscription", "Selected Azure subscription", CheckCategory::Payg, all()),
        ("azure-roles", "Azure provisioning role assignments", CheckCategory::Roles, all()),
        ("azure-workspaces", "Log Analytics / SOC workspace inventory", CheckCategory::Connectors, vec![Scenario::SecurityOperations]),
        ("azure-foundry", "Foundry resource inventory", CheckCategory::Connectors, vec![Scenario::LocalAi]),
        ("azure-sentinel", "Sentinel onboarding and data connectors", CheckCategory::Connectors, vec![Scenario::SecurityOperations]),
    ].into_iter().map(|(id,title,category,scenarios)| failed(check(id,title,category,scenarios,"https://portal.azure.com","https://learn.microsoft.com/en-us/azure/role-based-access-control/rbac-and-directory-admin-roles", &["Azure Service Management user_impersonation"]), &error)).collect()
}

async fn arm_checks(client: &Client, token: &str, session: &SessionInfo, subscription_id: &str, principals: &Result<Vec<String>,ProbeError>) -> Result<Vec<ReadinessCheck>, String> {
    if uuid::Uuid::parse_str(subscription_id).is_err() { return Err("Select a valid Azure subscription ID.".into()); }
    let base = format!("{ARM}/subscriptions/{subscription_id}");
    let subscription = match get(client,token,&format!("{base}?api-version=2022-12-01"),ARM).await {
        Ok(value) => value,
        Err(error) => return Ok(arm_unavailable(&error.message)),
    };
    if !field(&subscription,"tenantId").eq_ignore_ascii_case(&session.tenant_id) {
        return Err("The selected subscription belongs to a different tenant. Scan stopped before reading its resources.".into());
    }
    let mut result = Vec::new();
    let mut selected = check("azure-subscription","Selected Azure subscription",CheckCategory::Payg,all(),"https://portal.azure.com","https://learn.microsoft.com/en-us/rest/api/resources/subscriptions/get?view=rest-resources-2022-12-01", &["Azure Service Management user_impersonation"]);
    selected.status = if field(&subscription,"state") == "Enabled" { CheckStatus::Ready } else { CheckStatus::Missing };
    selected.summary = "The subscription tenant and state were read. This does not confirm a Purview/Perception billing link, offer restrictions, credits, or sufficient quota.".into();
    selected.evidence = vec![format!("{}: {}",field(&subscription,"displayName"),field(&subscription,"state")), format!("Tenant: {}",field(&subscription,"tenantId"))];
    selected.remediation = "Review subscription offer restrictions and available credits before planning consumption.".into();
    result.push(selected);
    let resources_url = format!("{base}/resources?api-version=2021-04-01");
    let assignments_url = format!("{base}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=atScope()");
    let (resources, assignments) = tokio::join!(
        collection(client,token,&resources_url,ARM),
        collection(client,token,&assignments_url,ARM)
    );
    let mut roles = check("azure-roles","Azure provisioning role assignments",CheckCategory::Roles,all(),"https://portal.azure.com","https://learn.microsoft.com/en-us/rest/api/authorization/role-assignments/list-for-scope?view=rest-authorization-2022-04-01", &["Microsoft.Authorization/roleAssignments/read"]);
    match (&assignments, principals) {
        (Err(error),_) | (_,Err(error)) => roles = failed(roles,error),
        (Ok(assignments),Ok(principals)) => {
            let relevant: Vec<_> = assignments.iter().filter(|a| principals.iter().any(|p| p.eq_ignore_ascii_case(field(&a["properties"],"principalId")))).collect();
            let definitions: BTreeSet<_> = relevant.iter().map(|a| field(&a["properties"],"roleDefinitionId").rsplit('/').next().unwrap_or("").to_lowercase()).collect();
            let conditional = relevant.iter().any(|a| !field(&a["properties"],"condition").is_empty());
            roles.status = if !conditional && broad_azure_roles(&definitions) { CheckStatus::Ready } else { CheckStatus::ManualCheck };
            roles.summary = if matches!(roles.status,CheckStatus::Ready) { "An unconditional broad provisioning and access-management role combination was observed. Resource policy and specific deployment requirements still apply." } else { "No unconditional broad role combination was proven. Scoped/custom roles may suffice and need action-level review; no extra role is assigned." }.into();
            roles.evidence = relevant.iter().map(|a| format!("{} at {}{}",field(&a["properties"],"roleDefinitionId"),field(&a["properties"],"scope"),if !field(&a["properties"],"condition").is_empty() { " (conditional)" } else { "" })).collect();
            roles.remediation = "Review effective Azure permissions at the intended lab resource group. Tenant Global Administrator does not automatically grant Azure access.".into();
        }
    }
    result.push(roles);
    let mut workspaces = Vec::new();
    for (id,title,types,scenarios) in [
        ("azure-workspaces","Log Analytics / SOC workspace inventory",vec!["microsoft.operationalinsights/workspaces"],vec![Scenario::SecurityOperations]),
        ("azure-foundry","Foundry resource inventory",vec!["microsoft.cognitiveservices/accounts"],vec![Scenario::LocalAi]),
    ] {
        let mut item = check(id,title,CheckCategory::Connectors,scenarios,"https://portal.azure.com","https://learn.microsoft.com/en-us/rest/api/resources/resources/list?view=rest-resources-2021-04-01", &["Microsoft.Resources/subscriptions/resources/read"]);
        match &resources {
            Err(error) => item = failed(item,error),
            Ok(resources) => {
                let found: Vec<_> = resources.iter().filter(|r| types.contains(&field(r,"type").to_lowercase().as_str())).collect();
                item.status = CheckStatus::ManualCheck;
                item.summary = if found.is_empty() { "No matching resources were visible in this subscription. Limited RBAC visibility and resources in other subscriptions are not ruled out." } else { "Matching resources are visible. Their presence does not establish lab ownership, project/model readiness, or a product billing association." }.into();
                item.evidence = found.iter().map(|r| format!("{} ({})",field(r,"id"),field(r,"kind"))).collect();
                item.remediation = "Review the visible resources and select the intended lab scope. This scan does not create or adopt existing resources.".into();
                if id == "azure-workspaces" { workspaces = found.iter().map(|r| field(r,"id").to_owned()).collect(); }
            }
        }
        result.push(item);
    }
    let mut sentinel = check("azure-sentinel","Sentinel onboarding and data connectors",CheckCategory::Connectors,vec![Scenario::SecurityOperations],"https://security.microsoft.com","https://learn.microsoft.com/en-us/rest/api/securityinsights/data-connectors/list?view=rest-securityinsights-2025-09-01", &["Microsoft.SecurityInsights/dataConnectors/read"]);
    if workspaces.is_empty() {
        sentinel.status = CheckStatus::ManualCheck;
        sentinel.summary = "No visible Log Analytics workspace was available for connector inspection. Tenant-level iSOC may exist independently.".into();
    } else if workspaces.len() > 20 {
        sentinel.status = CheckStatus::Unknown;
        sentinel.summary = "More than 20 workspaces are visible; choose a narrower lab scope before connector inspection.".into();
    } else {
        let mut any = false;
        let mut failure: Option<ProbeError> = None;
        for workspace in &workspaces {
            if !workspace.to_lowercase().starts_with(&format!("/subscriptions/{subscription_id}/").to_lowercase()) { failure = Some(ProbeError::unknown("Unexpected workspace scope returned by Azure.")); break; }
            let url = format!("{ARM}{workspace}/providers/Microsoft.SecurityInsights/dataConnectors?api-version=2025-09-01");
            match collection(client,token,&url,ARM).await {
                Ok(connectors) => {
                    // This list leaves the Defender XDR connector out: an empty one still means Sentinel is on.
                    if connectors.is_empty() { sentinel.evidence.push(format!("{workspace}: Microsoft Sentinel is on; no data connectors listed")); }
                    for connector in &connectors {
                        any = true;
                        sentinel.evidence.push(format!("{}: kind={}",workspace,field(connector,"kind")));
                    }
                }
                // Another workspace of the subscription that does not use Sentinel.
                Err(error) if error.not_sentinel => sentinel.evidence.push(format!("{workspace}: not onboarded to Microsoft Sentinel")),
                Err(error) => { failure = Some(error); }
            }
        }
        if let Some(error) = failure { sentinel = failed(sentinel,&error); }
        else {
            sentinel.status = CheckStatus::ManualCheck;
            sentinel.summary = if any { "Sentinel connector configuration is visible. Connector presence does not prove data arrival, XDR portal linkage, or iSOC readiness." } else { "No connector objects were returned from visible workspaces. Defender/iSOC integration still requires a separate check." }.into();
        }
    }
    sentinel.remediation = "Verify the chosen Sentinel/iSOC path in Defender and check source data arrival. Never migrate Sentinel to iSOC simply to clear this result.".into();
    result.push(sentinel);
    Ok(result)
}

pub async fn scan(client: &Client, graph_token: &str, arm_token: Result<String,String>, session: &SessionInfo, subscription_id: Option<&str>) -> Result<ScanReport,String> {
    if uuid::Uuid::parse_str(&session.tenant_id).is_err() || uuid::Uuid::parse_str(&session.user_id).is_err() { return Err("The session identity is invalid. Sign in again.".into()); }
    let urls = [
        format!("{GRAPH}/v1.0/subscribedSkus"),
        format!("{GRAPH}/v1.0/me?$select=id,assignedPlans"),
        format!("{GRAPH}/v1.0/deviceManagement/mobileThreatDefenseConnectors"),
        format!("{GRAPH}/beta/networkAccess/forwardingProfiles"),
        format!("{GRAPH}/beta/policies/mobileDeviceManagementPolicies"),
        format!("{GRAPH}/v1.0/deviceManagement/managedDevices?$filter=operatingSystem%20eq%20'Windows'&$select=id,operatingSystem"),
    ];
    let (skus, assigned, principals, mtd, gsa, mdm, devices) = tokio::join!(
        collection(client,graph_token,&urls[0],GRAPH),
        get(client,graph_token,&urls[1],GRAPH),
        memberships(client,graph_token,&session.user_id),
        collection(client,graph_token,&urls[2],GRAPH),
        collection(client,graph_token,&urls[3],GRAPH),
        collection(client,graph_token,&urls[4],GRAPH),
        collection(client,graph_token,&urls[5],GRAPH)
    );
    let roles = directory_roles(client,graph_token,&principals).await;
    let mut checks = license_checks(&skus,&assigned);
    checks.extend(directory_role_checks(&roles));
    checks.extend(connector_checks(&mtd,&gsa,&mdm,&devices));
    checks.extend(manual_checks());
    let mut warnings = vec!["Readiness describes configuration evidence, not an end-to-end exercise result. Only GET requests are used for workload discovery.".into(), "GSA forwarding and MDM scope use Microsoft Graph beta; their schema and availability can change.".into(), "License checks use a pinned commercial-cloud service-plan mapping and inspect the signed-in user; they do not choose or license a lab user.".into()];
    match (arm_token,subscription_id) {
        (Ok(token),Some(subscription)) => checks.extend(arm_checks(client,&token,session,subscription,&principals).await?),
        (Ok(_),None) => checks.extend(arm_unavailable("Select an Azure subscription to inspect its resources and role assignments.")),
        (Err(why),_) => {
            checks.extend(arm_unavailable(&why));
            warnings.push("Graph checks completed independently of Azure authorization.".into());
        }
    }
    Ok(ScanReport { scanned_at: chrono::Utc::now().to_rfc3339(), tenant_id: session.tenant_id.clone(), subscription_id: subscription_id.map(str::to_owned), checks, warnings })
}

/// Owner, or Contributor with a role that gives roles: what the lab needs on
/// the subscription. Takes role definition ids, lowercase.
fn broad_azure_roles(definitions: &BTreeSet<String>) -> bool {
    use crate::engine::steps::azure_role::{CONTRIBUTOR, OWNER, RBAC_ADMIN, USER_ACCESS_ADMIN};
    let has = |role: &str| definitions.contains(role);
    has(OWNER) || (has(CONTRIBUTOR) && (has(USER_ACCESS_ADMIN) || has(RBAC_ADMIN)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn contributor_with_a_role_that_gives_roles_is_broad_enough() {
        use crate::engine::steps::azure_role::{CONTRIBUTOR, OWNER, RBAC_ADMIN, USER_ACCESS_ADMIN};
        let set = |roles: &[&str]| roles.iter().map(|r| r.to_string()).collect::<BTreeSet<String>>();
        assert!(broad_azure_roles(&set(&[OWNER])));
        assert!(broad_azure_roles(&set(&[CONTRIBUTOR, USER_ACCESS_ADMIN])));
        assert!(broad_azure_roles(&set(&[CONTRIBUTOR, RBAC_ADMIN])));
        assert!(!broad_azure_roles(&set(&[CONTRIBUTOR])));
        // Managed Identity Operator gives no roles.
        assert!(!broad_azure_roles(&set(&[CONTRIBUTOR, "f1a07417-d97a-45cb-824c-7a7467783830"])));
        assert!(!broad_azure_roles(&set(&[USER_ACCESS_ADMIN])));
    }

    #[test]
    fn denied_read_never_becomes_missing() {
        for status in [401,403,404,429,500] {
            let item = failed(check("test","Test",CheckCategory::Connectors,all(),"","",&[]),&http_error(status));
            assert!(!matches!(item.status,CheckStatus::Missing));
            assert_eq!(matches!(item.status,CheckStatus::PermissionRequired),matches!(status,401|403));
        }
    }
    #[test]
    fn pagination_rejects_cross_origin_and_credentials() {
        for url in ["https://example.org/v1.0/me", "http://graph.microsoft.com/v1.0/me", "https://user@graph.microsoft.com/v1.0/me", "https://graph.microsoft.com:444/v1.0/me", "https://management.azure.com/subscriptions"] {
            assert!(checked_url(url,GRAPH).is_err(),"{url}");
        }
        assert!(checked_url("https://graph.microsoft.com/v1.0/subscribedSkus?$skiptoken=123",GRAPH).is_ok());
    }
    #[test]
    fn tenant_verified_domain_is_exact_not_suffix() {
        let org = json!({"id":"f6ad1956-c481-49d1-bb8d-8e93e48fb0fc","verifiedDomains":[{"name":"lab.example.com"}]});
        assert!(tenant_matches(&org,"LAB.EXAMPLE.COM"));
        assert!(!tenant_matches(&org,"example.com"));
        assert!(!tenant_matches(&org,"common"));
    }
    #[test]
    fn enabled_tenant_license_does_not_mean_user_is_licensed() {
        let skus = Ok(vec![json!({"skuPartNumber":"bundle","capabilityStatus":"Enabled","servicePlans":[{"servicePlanId":"c1ec4a95-1f05-45b3-a911-aa3fa01094f5","provisioningStatus":"Success"}]})]);
        let checks = license_checks(&skus,&Ok(json!({"assignedPlans":[]})));
        assert!(matches!(checks.iter().find(|c|c.id=="license-intune-tenant").unwrap().status,CheckStatus::Ready));
        assert!(matches!(checks.iter().find(|c|c.id=="license-intune-user").unwrap().status,CheckStatus::Missing));
    }
    #[test]
    fn suspended_sku_and_disabled_assignment_are_not_ready() {
        let skus = Ok(vec![json!({"skuPartNumber":"bundle","capabilityStatus":"Suspended","servicePlans":[{"servicePlanName":"AGENT_365","provisioningStatus":"Success"}]})]);
        let assigned = Ok(json!({"assignedPlans":[{"servicePlanId":"d0ce5ebb-9db0-491f-b780-8973a1d815fe","capabilityStatus":"Disabled"}]}));
        let checks = license_checks(&skus,&assigned);
        assert!(matches!(checks.iter().find(|c|c.id=="license-agent-365-tenant").unwrap().status,CheckStatus::Unknown));
        assert!(matches!(checks.iter().find(|c|c.id=="license-agent-365-user").unwrap().status,CheckStatus::Missing));
    }
    #[test]
    fn missing_assigned_plans_property_is_unknown() {
        let checks = license_checks(&Ok(vec![]),&Ok(json!({"id":"user"})));
        assert!(checks.iter().filter(|c|c.id.ends_with("-user")).all(|c|matches!(c.status,CheckStatus::Unknown)));
    }
    #[test]
    fn scoped_or_custom_role_never_implies_tenant_admin() {
        let scoped = Ok(vec![json!({"directoryScopeId":"/administrativeUnits/a","roleDefinition":{"displayName":"Global Administrator","isBuiltIn":true}})]);
        let item = role_result(check("r","Role",CheckCategory::Roles,all(),"","",&[]),&scoped,&["Global Administrator"]);
        assert!(matches!(item.status,CheckStatus::Missing));
        let custom = Ok(vec![json!({"directoryScopeId":"/","roleDefinition":{"displayName":"Global Administrator","isBuiltIn":false}})]);
        let item = role_result(check("r","Role",CheckCategory::Roles,all(),"","",&[]),&custom,&["Global Administrator"]);
        assert!(matches!(item.status,CheckStatus::Unknown));
    }
    #[test]
    fn mde_attachment_is_not_onboarding_proof() {
        let connectors = Ok(vec![json!({"windowsEnabled":true,"partnerState":"enabled","microsoftDefenderForEndpointAttachEnabled":true})]);
        let items = connector_checks(&connectors,&Ok(vec![]),&Ok(vec![]),&Ok(vec![]));
        assert!(matches!(items[0].status,CheckStatus::ManualCheck));
    }
    #[test]
    fn payg_and_urbac_remain_manual_without_a_probe() {
        let items = manual_checks();
        for id in ["payg-purview","payg-perception","connector-urbac"] {
            assert!(matches!(items.iter().find(|c|c.id==id).unwrap().status,CheckStatus::ManualCheck));
        }
    }
}
