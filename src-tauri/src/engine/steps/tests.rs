use super::*;

#[test]
fn role_assignment_names_are_stable_guids() {
    let a = role_assignment_name("abc123", "p1", azure_role::CONTRIBUTOR);
    assert_eq!(a, role_assignment_name("abc123", "p1", azure_role::CONTRIBUTOR));
    assert_ne!(a, role_assignment_name("abc123", "p2", azure_role::CONTRIBUTOR));
    assert!(uuid::Uuid::parse_str(&a).is_ok());
}

#[test]
fn random_passwords_meet_entra_complexity() {
    let p = random_password();
    assert!(p.len() >= 16);
    assert!(p.chars().any(|c| c.is_ascii_lowercase()) || p.chars().any(|c| c.is_ascii_digit()));
    assert!(p.chars().any(|c| c.is_ascii_uppercase()));
    assert!(p.contains('!'));
    assert_ne!(p, random_password());
}

#[test]
fn catalog_dependencies_point_backwards() {
    let catalog = catalog();
    let ids: Vec<_> = catalog.iter().map(|s| s.info().id).collect();
    for (i, step) in catalog.iter().enumerate() {
        for dep in step.info().depends_on {
            let at = ids.iter().position(|id| id == dep).unwrap_or_else(|| panic!("{dep} missing"));
            assert!(at < i, "{} depends on later step {dep}", ids[i]);
        }
    }
}

/// What Microsoft finishes by itself starts early, and what waits for it comes
/// last: a full build waited about an hour with nothing else going on.
#[test]
fn the_steps_that_wait_come_last_and_what_they_wait_for_starts_early() {
    let ids: Vec<_> = catalog().iter().map(|s| s.info().id).collect();
    let at = |id: &str| ids.iter().position(|i| *i == id).unwrap();
    assert_eq!(&ids[ids.len() - 8..], &["local-agents", "scenario-signals", "juice-waf-domain", "easm-discovery", "easm-ip-block", "easm-lab-domain", "identity-sensor", "identity-signals"]);
    // The DNS records are asked for before the long steps, and the servers
    // are built before them too: both then have the time those steps take.
    for asked in ["juice-dns", "juice-waf-dns", "targets-dns"] {
        assert!(at(asked) < at("identity-servers"), "{asked}");
    }
    for long in ["dvwa", "webgoat", "scenario-cloud", "foundry-account", "mcp-gateway", "vm-agents"] {
        assert!(at("identity-domain") < at(long), "{long}");
    }
    // It runs the detection test on the lab VM only when that is built,
    // without naming it as needed: a lab can have no VM.
    assert!(at("session-host") < at("scenario-signals"));
}

#[test]
fn a_failed_deployment_names_azures_innermost_cause() {
    let wrapped = json!({"code": "DeploymentFailed", "message": "At least one resource deployment operation failed.", "details": [
        {"code": "ResourceDeploymentFailure", "message": "The resource write operation failed to complete successfully, because it reached terminal provisioning state 'Failed'.", "details": [
            {"code": "AllocationFailed", "message": "Allocation failed. We do not have sufficient capacity for the requested VM size in this region."}
        ]}
    ]});
    let (code, message) = crate::engine::deployment::cause(&wrapped).unwrap();
    assert_eq!(code, "AllocationFailed");
    assert!(message.starts_with("Allocation failed."));
    let json_inside = json!({"code": "DeploymentFailed", "message": "failed", "details": [
        {"code": "Conflict", "message": "{\"status\":\"Failed\",\"error\":{\"code\":\"VMExtensionProvisioningError\",\"message\":\"VM has reported a failure when processing extension 'AADLoginForWindows'.\"}}"}
    ]});
    assert_eq!(crate::engine::deployment::cause(&json_inside).unwrap().0, "VMExtensionProvisioningError");
    assert_eq!(crate::engine::deployment::cause(&json!({"code": "X", "message": ""})), None);
}

#[test]
fn a_vm_size_whose_family_has_no_free_cores_falls_back_to_one_that_fits() {
    let sku = |name: &str, family: &str, cores: &str| json!({"resourceType": "virtualMachines", "name": name, "family": family,
        "capabilities": [{"name": "vCPUs", "value": cores}, {"name": "DiskControllerTypes", "value": "SCSI"}]});
    let skus = [sku("Standard_D4s_v5", "standardDSv5Family", "4"), sku("Standard_D4as_v5", "standardDASv5Family", "4"), sku("Standard_D8s_v5", "standardDSv5Family", "8")];
    let usage = |name: &str, used: f64, limit: f64| json!({"name": {"value": name}, "currentValue": used, "limit": limit});
    let usages = [usage("cores", 0.0, 20.0), usage("standardDSv5Family", 0.0, 0.0), usage("standardDASv5Family", 0.0, 10.0)];
    assert_eq!(pick_vm_size_within("Standard_D4s_v5", &skus, &usages).unwrap().name, "Standard_D4as_v5");
    // A size typed with 8 cores is measured against 8, not 4.
    let usages = [usage("cores", 0.0, 6.0), usage("standardDSv5Family", 0.0, 100.0), usage("standardDASv5Family", 0.0, 100.0)];
    assert_eq!(pick_vm_size_within("Standard_D8s_v5", &skus, &usages).unwrap().name, "Standard_D4s_v5");
    // Nothing fits the region's cores: none.
    assert!(pick_vm_size_within("Standard_D4s_v5", &skus, &[usage("cores", 18.0, 20.0)]).is_none());
    // Quota unknown: the first open size.
    assert_eq!(pick_vm_size_within("Standard_D4s_v5", &skus, &[]).unwrap().name, "Standard_D4s_v5");
}

#[test]
fn blocked_vm_size_falls_back_to_an_open_equivalent() {
    let skus = vec![
        json!({"resourceType": "virtualMachines", "name": "Standard_D4s_v5", "restrictions": [{"type": "Location", "reasonCode": "NotAvailableForSubscription"}]}),
        json!({"resourceType": "virtualMachines", "name": "Standard_D4s_v3", "restrictions": [{"type": "Zone"}], "capabilities": []}),
        json!({"resourceType": "virtualMachines", "name": "Standard_D4as_v6", "restrictions": [], "capabilities": [{"name": "DiskControllerTypes", "value": "NVMe"}]}),
    ];
    assert_eq!(pick_vm_size("Standard_D4s_v5", &skus).unwrap(), VmSize { name: "Standard_D4s_v3".into(), disk_controller: "SCSI" });
    assert_eq!(pick_vm_size("Standard_D4as_v6", &skus).unwrap(), VmSize { name: "Standard_D4as_v6".into(), disk_controller: "NVMe" });
    assert!(pick_vm_size("Standard_D4s_v5", &skus[..1]).is_none());
}

#[test]
fn avd_template_is_valid_json_with_required_parameters() {
    let template: Value = serde_json::from_str(AVD_TEMPLATE).unwrap();
    for p in ["location", "labId", "vmName", "vmSize", "diskControllerType", "adminPassword", "registrationExpiry", "shutdownTime", "timeZone", "agentScript"] {
        assert!(template.pointer(&format!("/parameters/{p}")).is_some(), "missing parameter {p}");
    }
}

#[test]
fn only_a_vm_azure_never_got_running_is_rebuilt() {
    use super::session_host::never_ran;
    let no_room = json!({"statuses": [{"code": "ProvisioningState/failed/AllocationFailed"}]});
    assert!(never_ran(&no_room));
    assert!(never_ran(&json!({"statuses": [{"code": "ProvisioningState/failed/InternalError"}]})), "never booted");
    // It ran and joined Entra; an extension failed: kept, the deployment finishes it.
    let ran = json!({"statuses": [{"code": "ProvisioningState/failed/VMExtensionProvisioningError"}, {"code": "PowerState/running"}], "vmAgent": {"statuses": [{"code": "ProvisioningState/succeeded"}]}, "extensions": [{"name": "DSC"}]});
    assert!(!never_ran(&ran));
    let stopped = json!({"statuses": [{"code": "ProvisioningState/failed/VMExtensionProvisioningError"}, {"code": "PowerState/deallocated"}], "extensions": [{"name": "AADLoginForWindows"}]});
    assert!(!never_ran(&stopped));
}
