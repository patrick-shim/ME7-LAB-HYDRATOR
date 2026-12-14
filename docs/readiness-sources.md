# Readiness evidence and boundaries

Adapter research date: December 12, 2026. Commercial Microsoft cloud only. The workload scanner sends GET requests exclusively; authentication token requests are separate.

| Check | Read source | What it establishes |
| --- | --- | --- |
| Tenant identity | Graph `/organization` and `/me` | Returned tenant GUID or verified domain must exactly match the requested tenant |
| Tenant plans | Graph `/subscribedSkus` | A recognized service plan is in an Enabled SKU and has Success provisioning status |
| User plans | Graph `/me?$select=id,assignedPlans` | A recognized plan is Enabled for the signed-in account; another lab user is not inspected |
| Directory roles | Graph `/me/transitiveMemberOf/microsoft.graph.group` plus `/roleManagement/directory/roleAssignments?$expand=roleDefinition` | Active built-in, tenant-wide direct/group assignments; eligibility is not activation; custom roles need review |
| Intune integration | Graph `/deviceManagement/mobileThreatDefenseConnectors` | Windows compliance integration state; MDE attach is configuration-management evidence, not onboarding proof |
| Intune devices | Graph `/deviceManagement/managedDevices` filtered to Windows | Visible inventory only; existing devices are not adopted as lab devices |
| MDM user scope | Graph beta `/policies/mobileDeviceManagementPolicies` | Intune automatic enrollment scope; selected-group coverage is manual |
| GSA | Graph beta `/networkAccess/forwardingProfiles` | Internet forwarding enabled state only; no client health or TLS traffic claim |
| Azure | ARM subscriptions, resources, scope role assignments, per-workspace Sentinel data connectors | Visible configuration only; tenant alignment verified before resource scan |

HTTP 401/403 means Permission required; 404, throttling, unexpected schemas, network errors, and incomplete pagination mean Unknown. Failed reads never become Missing. Pagination stays within the token's Microsoft API host. Cloud response bodies and bearer tokens are not included in diagnostics. A read adapter follows at most 100 pages; exceeding the bound fails that inventory instead of classifying absent features.

The commercial license map uses service-plan IDs and names, not a blanket E7 SKU assumption: Entra P1/P2, Intune Plan 1, MDE's WINDEFATP service, Entra Internet Access, and Agent 365. An absent recognized plan is reported as missing from the returned inventory, with a warning to review special/new offers before buying. Tenant plan availability and signed-in-user assignment are separate checks.

Purview source-specific licensing, Purview role groups, collection/protection policies, PAYG association, Perception eligibility/PAYG, Defender URBAC workload activation, agent permissions, Agent 365 registration/telemetry, and GSA TLS/client health remain explicit manual checks. The readiness scan has no verified read adapters for those states. (The Hydrate steps read some of them on their own: see [setup.md](setup.md).) An Azure Purview account or enabled subscription must never be treated as proof of a tenant billing link. Missing Billing Administrator is not a Perception blocker.

Azure inventory respects visibility: empty resource results do not prove tenant-wide absence. Azure provisioning roles are only marked observed when an unconditional Owner or Contributor plus access-administration combination is present at the queried scope. Scoped/custom roles, policies, and deployment-specific requirements still need review. Resource presence does not prove operational readiness.

Sources:

- [License service-plan identifiers](https://learn.microsoft.com/en-us/entra/identity/users/licensing-service-plan-reference)
- [Subscribed SKUs](https://learn.microsoft.com/en-us/graph/api/subscribedsku-list?view=graph-rest-1.0)
- [Service-plan provisioning states](https://learn.microsoft.com/en-us/graph/api/resources/serviceplaninfo)
- [Role assignments](https://learn.microsoft.com/en-us/graph/api/rbacapplication-list-roleassignments)
- [Intune threat-defense connector reads](https://learn.microsoft.com/en-us/graph/api/intune-onboarding-mobilethreatdefenseconnector-list?view=graph-rest-1.0)
- [Threat-defense connector property semantics](https://learn.microsoft.com/en-us/graph/api/resources/intune-onboarding-mobilethreatdefenseconnector?view=graph-rest-1.0)
- [MDM policy reads](https://learn.microsoft.com/en-us/graph/api/mobiledevicemanagementpolicies-list?view=graph-rest-beta)
- [GSA forwarding reads](https://learn.microsoft.com/en-us/graph/api/networkaccess-networkaccessroot-list-forwardingprofiles?view=graph-rest-beta)
- [Azure role assignment reads](https://learn.microsoft.com/en-us/rest/api/authorization/role-assignments/list-for-scope?view=rest-authorization-2022-04-01)
- [Azure resource inventory](https://learn.microsoft.com/en-us/rest/api/resources/resources/list?view=rest-resources-2021-04-01)
- [Sentinel connector reads](https://learn.microsoft.com/en-us/rest/api/securityinsights/data-connectors/list?view=rest-securityinsights-2025-09-01)
- [Purview collection prerequisites](https://learn.microsoft.com/en-us/purview/collection-policies-policy-reference)
- [Perception setup](https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-get-started)
- [Perception permissions](https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-permissions)

No live tenant was used to validate these adapters during implementation. Unit tests validate conservative classification, license assignment separation, tenant matching, and pagination origin restrictions; live acceptance remains necessary after configuring the app registration.
