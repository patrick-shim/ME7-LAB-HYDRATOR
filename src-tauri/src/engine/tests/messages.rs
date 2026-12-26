//! What the engine says: Microsoft's errors as one readable sentence with the next action.

use super::*;

#[test]
fn api_errors_become_one_readable_sentence() {
    let raw = r#"GET /subscriptions/x/dataConnectors returned 400 (BadRequest): {"error":{"code":"BadRequest","message":"Workspace 'law' is not onboarded to Microsoft Sentinel. Please onboard through the portal (https://learn.microsoft.com/x)"}}"#;
    assert_eq!(crate::engine::summarize_error(raw), "Microsoft answered 400: Workspace 'law' is not onboarded to Microsoft Sentinel.");
    assert_eq!(crate::engine::summarize_error("Choose a subscription first."), "Choose a subscription first.");
}

#[test]
fn the_apps_own_words_are_never_cut_because_they_say_returned() {
    let own = "The download returned nothing. Check the network connection, then choose Continue hydrating.";
    assert_eq!(crate::engine::summarize_error(own), own);
}

#[test]
fn a_proxy_page_and_intune_json_read_as_plain_sentences() {
    use crate::api::{classify, ApiError, ApiResponse};
    // A proxy's own 403 page: the network, not a missing permission.
    let blocked = ApiResponse { status: 403, body: json!({"error": {"code": crate::api::NOT_FROM_MICROSOFT, "message": "The answer came from this network, not from Microsoft (a web page without Microsoft's request id): a proxy, firewall or TLS inspection may be blocking https://management.azure.com. Try another network, or ask IT to allow it, then run it again."}}), ..Default::default() };
    let error = classify(Method::Put, "https://management.azure.com/subscriptions/s/resourcegroups/rg", blocked).unwrap_err();
    assert!(matches!(error, ApiError::Failed(_)), "{error:?}");
    let text = crate::engine::readable_message(&error.to_string());
    assert!(text.contains("proxy, firewall or TLS inspection") && !text.contains("Set up this tenant again") && !text.contains("refused"), "{text}");

    // Intune's JSON inside the message: its words and Activity ID, no JSON, no internal URL.
    let intune = ApiResponse { status: 400, body: json!({"error": {"code": "BadRequest", "message": "{\r\n  \"_version\": 3,\r\n  \"Message\": \"An error has occurred - Operation ID (for customer support): 00000000-0000-0000-0000-000000000000 - Activity ID: 1111 - Url: https://fef.msua06.manage.microsoft.com/x - CustomApiErrorPhrase: \"\r\n}"}}), ..Default::default() };
    let error = classify(Method::Post, "https://graph.microsoft.com/beta/deviceManagement/configurationPolicies", intune).unwrap_err().to_string();
    assert!(error.contains("Activity ID: 1111") && !error.contains("fef.msua06") && !error.contains("_version"), "{error}");
}

#[test]
fn todays_api_errors_read_as_a_sentence_with_the_next_action() {
    use crate::engine::{readable_message, summarize_error};
    let refused = "Permission required: DELETE /v1.0/devices/abc returned 403 (Authorization_RequestDenied): Insufficient privileges to complete the operation.";
    let text = readable_message(refused);
    assert!(text.starts_with("Microsoft refused this (403): Insufficient privileges to complete the operation."), "{text}");
    assert!(text.contains("Set up this tenant again"), "{text}");
    assert!(!text.contains("/v1.0/") && !text.contains("DELETE"), "{text}");

    let missing = "Could not read the lab group: Not found: GET /v1.0/groups/x returned 404 (Request_ResourceNotFound): Resource 'x' does not exist. Check the id.";
    assert_eq!(summarize_error(missing), "Could not read the lab group. Microsoft answered 404: Resource 'x' does not exist.");

    let throttled = "GET /v1.0/users returned 429 (TooManyRequests): Too many requests. Microsoft is throttling requests to this tenant: wait a few minutes, then choose Continue hydrating.";
    assert_eq!(summarize_error(throttled), "Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Continue hydrating.");

    let expired = "Permission required: GET /v1.0/me returned 401 (InvalidAuthenticationToken): Access token has expired or is not yet valid.";
    assert!(summarize_error(expired).starts_with("Microsoft refused the sign-in (401): Access token has expired or is not yet valid. Choose Sign in again on Connect"));

    let arm = "PUT /subscriptions/s/resourcegroups/rg/providers/Microsoft.Resources/deployments/vm returned 400 (InvalidTemplateDeployment): The template deployment failed. Details: SkuNotAvailable: Standard_D4s_v5 is not available in eastus2";
    // A reason the app knows, from the code or from Details, comes first in its own words.
    assert_eq!(
        summarize_error(arm),
        "Azure has no room for this VM size in this region right now. Microsoft answered 400 (InvalidTemplateDeployment): The template deployment failed. Details: SkuNotAvailable: Standard_D4s_v5 is not available in eastus2."
    );
    // Long details are cut at a word and shown as cut, never in half a word;
    // what the app says next still starts a sentence of its own.
    let long = format!("{arm}. The requested VM size for resource 'Following SKUs have failed for Capacity Restrictions: Standard_D4s_v5' is currently not available in location 'eastus2'. Please try another size or deploy to a different location or different zone. See https://aka.ms/azureskunotavailable for details.");
    let shown = summarize_error(&long);
    assert!(shown.ends_with("is currently not available in location 'eastus2'. Please try another…"), "{shown}");
    assert_eq!(crate::engine::closed(&shown), shown, "already closed");
    assert_eq!(crate::engine::closed("See http://aka.ms/allocation-guidance"), "See http://aka.ms/allocation-guidance.");
    assert_eq!(crate::engine::closed(" Done. "), "Done.");

    let region = "Defender for Cloud did not take the request: POST /subscriptions/s/providers/Microsoft.Security/locations/westcentralus/alerts/default/simulate returned 400 (NoRegisteredProviderFound): No registered resource provider found for location 'westcentralus' and API version '2022-01-01' for type 'locations/alerts'. The supported locations are 'centralus, westeurope'.";
    assert_eq!(
        summarize_error(region),
        "Defender for Cloud did not take the request. Azure does not offer this in the location the app asked for. Microsoft answered 400 (NoRegisteredProviderFound): No registered resource provider found for location 'westcentralus' and API version '2022-01-01' for type 'locations/alerts'."
    );

    // Azure names the API version in both cases: only one it no longer takes is the app's to fix.
    let both = "GET /subscriptions/s/providers/Microsoft.Security/locations returned 400 (NoRegisteredProviderFound): No registered resource provider found for location 'koreacentral' and API version '2022-01-01' for type 'locations'. The supported api-versions are '2015-06-01-preview, 2022-01-01'. The supported locations are 'centralus, westeurope'.";
    assert!(summarize_error(both).starts_with("Azure does not offer this in the location the app asked for."), "{}", summarize_error(both));
    let retired = "GET /subscriptions/s/providers/Microsoft.Security/locations returned 400 (NoRegisteredProviderFound): No registered resource provider found for location 'koreacentral' and API version '2015-06-01-preview' for type 'locations'. The supported api-versions are '2020-01-01, 2022-01-01'. The supported locations are 'koreacentral'.";
    assert!(summarize_error(retired).starts_with("Azure no longer takes the API version this version of the app uses for it: on App settings, choose Check for updates, then try again. Microsoft answered 400"), "{}", summarize_error(retired));

    // Codes that always mean the version, and an address Microsoft withdrew.
    let unsupported = "GET /subscriptions/s/providers/Microsoft.Security/locations returned 400 (UnsupportedApiVersionValue): The api-version is not supported.";
    assert!(summarize_error(unsupported).starts_with("Azure no longer takes the API version"), "{}", summarize_error(unsupported));
    let moved = "GET /beta/networkAccess/tenantStatus returned 404 (BadRequest): Resource not found for the segment 'networkAccess'.";
    assert!(summarize_error(moved).starts_with("Microsoft no longer answers at the address this version of the app uses for this"), "{}", summarize_error(moved));
    let gone = "GET /v1.0/groups/x returned 404 (Request_ResourceNotFound): Resource 'x' does not exist.";
    assert!(summarize_error(gone).starts_with("Microsoft answered 404"), "{}", summarize_error(gone));
    // Azure's MFA rule uses a policy's codes.
    let mfa = "PUT /subscriptions/s/resourcegroups/rg returned 403 (RequestDisallowedByAzure): Resource 'rg' was disallowed by Azure: Users must authenticate with multi-factor authentication to create or update resources.";
    assert!(summarize_error(mfa).starts_with("Azure asks for multifactor authentication (MFA) for this change") && !summarize_error(mfa).contains("An Azure Policy"), "{}", summarize_error(mfa));

    // A 403 that is not a missing permission keeps Microsoft's reason and Details.
    let policy = "PUT /subscriptions/s/resourcegroups/rg returned 403 (RequestDisallowedByPolicy): Resource 'rg' was disallowed by policy. Details: Policy 'Allowed locations' denies eastus2";
    let text = summarize_error(policy);
    assert!(text.starts_with("An Azure Policy of this subscription does not allow it. Microsoft answered 403 (RequestDisallowedByPolicy): Resource 'rg' was disallowed by policy."), "{text}");
    assert!(text.contains("Allowed locations") && !text.contains("Set up this tenant again"), "{text}");
    let bare = "PUT /subscriptions/s/resourcegroups/rg returned 403 (RequestDisallowedByPolicy)";
    assert_eq!(summarize_error(bare), "An Azure Policy of this subscription does not allow it. Microsoft answered 403 (RequestDisallowedByPolicy).");
    let other = "PUT /subscriptions/s/resourcegroups/rg returned 403 (DisallowedOperation)";
    assert_eq!(summarize_error(other), "Microsoft refused this (403, DisallowedOperation).");
    // The app's own words, with their next step, stay whole.
    let own = "Microsoft could not be reached (timed out) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again.";
    assert_eq!(summarize_error(own), own);
    // The license message reads in order, without stray brackets.
    let license = format!("No free license left for a@contoso.com (0 persona(s) licensed so far). {} Free up licenses, then choose Continue hydrating.", summarize_error("POST /v1.0/users/u/assignLicense returned 400 (Request_BadRequest): License assignment failed because service plans are not available. Details: x"));
    assert_eq!(readable_message(&license), license);
    assert!(!license.contains("(POST") && !license.contains(".."), "{license}");

    // Plain messages are left as they are.
    assert_eq!(readable_message("Intune returned 0 devices so far."), "Intune returned 0 devices so far.");
}

#[test]
fn a_stored_vm_join_failure_reads_as_a_next_step() {
    let raw = "VM deployment failed: ... 'AAD Join failed ... The hostname is already used by another device in this tenant, please change the VM name to redeploy the extension.'";
    assert!(crate::engine::readable_message(raw).contains("Choose Continue hydrating"));
}
