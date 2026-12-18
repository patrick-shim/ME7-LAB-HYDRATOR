# E7 Lab Hydrator: initial plan

Planning date: December 12, 2026. Status: the plan the app was started from, not a specification of the current app. Public Microsoft documentation was checked when it was written; no tenant, subscription, license or regional availability was inspected. Section 11 lists where the app as built (version 1.0.15) differs from this plan; sections 1 to 10 are otherwise unchanged and describe intent.

The intended outcome is simple: open the app, sign in, choose what to learn, review the proposed changes, and receive a working lab with guided exercises and a dependable cleanup path. Success means observed end-to-end behavior, not merely successful provisioning.

User preferences: include all three experiences in the initial product scope. Interpret the third budget option as a persistent lab targeting approximately US$300/month in Azure/consumption spending, excluding already-provided Microsoft licenses. Keep the lab configuration persistent while deallocating idle compute. This is a spending target, not a price quote or guaranteed ceiling.

## 1. Product boundary

Build a Windows-first desktop app with a resumable execution engine and versioned scenario recipes. Start with one tenant, one selected subscription, one managed Windows endpoint, and one small set of synthetic users, documents, and agents.

The shared lab supports:

| Experience | What the learner does | What proves it works |
| --- | --- | --- |
| Managed endpoint | Sign into an Entra-joined Windows machine, apply Intune configuration, run a benign Defender test, investigate the resulting signal | Separate join, MDM check-in, applied-policy, MDE-health, and security-telemetry evidence |
| Local AI governance | Run a supported local AI agent, observe its endpoint and network activity, exercise a scoped access/data policy, inspect Agent 365 | MDE agent inventory, acquired GSA traffic, applicable Purview activity and enforcement, and supported Agent 365 inventory/telemetry |
| Security investigation | Bring selected identity/endpoint/cloud signals into the chosen SOC experience, investigate with Perception, inspect the evidence and any approval boundary | Queryable source events, correlated incident or supported scenario input, a completed Perception session and report |

All three are in scope. They will be delivered in dependency order and reuse the same foundation. The first release proves representative cross-product scenarios; it does not claim exhaustive coverage of every E7 feature. Add deeper Entra Suite, Defender workloads, Purview workloads, physical-device, hybrid AD, and additional Foundry scenarios through further recipes.

## 2. Proposed guided journey

1. **Sign in.** Open Microsoft's native broker or system-browser sign-in. Show tenant display name, tenant ID, account, and selected subscription persistently. Keep credentials out of the app's own forms. Check that the subscription and tenant align.
2. **Inspect readiness.** Read licenses and assignments, effective roles, Azure access, relevant product activation, existing connectors and policies, model quota, allowed regions, and preview availability. Report Ready, Missing, Permission needed, Unavailable, or Not yet verifiable. Explain the smallest next action for each gap.
3. **Choose learning goals.** Offer the three experiences together, with optional advanced exercises. Select region, lab users, VM lifetime/idle schedule, and spending target. Reuse existing resources only after identifying their ownership and scope.
4. **Review a concrete plan.** Show objects to create, existing configuration to alter, permissions to grant, billable features to enable, guided portal steps, and changes that cannot be fully undone. Include a dependency map and cleanup preview. Approval applies to this recorded plan; additional actions are requested only if scope or consequences change.
5. **Prepare the lab in small steps.** Each step shows what it enables, why it is needed, current state, expected evidence, and recovery action. The normal path is one-click continuation. An optional learning mode pauses at meaningful milestones. Portal-only operations open the exact destination and are followed by a state check.
6. **Verify readiness.** Distinguish a submitted configuration from a propagated configuration and an observed successful test. Do not turn a tile green just because an API returned success. Keep waiting states resumable with a last-check timestamp and a next action if a timeout is reached.
7. **Learn.** Each exercise provides an objective, synthetic input, action, expected result, direct portal/query links, observed evidence, troubleshooting, and a reset action. An unavailable preview blocks only dependent exercises.
8. **Pause, reset, or dehydrate.** Show what remains, what will be deleted/restored, which costs continue, and what history cannot be erased. Save a recipe and non-secret run manifest for rehydration.

## 3. Shared foundation and product dependencies

The foundation is a dependency graph. Identity and Azure access feed the endpoint and telemetry branches; the branches feed AI governance and investigation scenarios. There is no universal switch that connects every product.

| Module | Configuration and dependencies | Verification |
| --- | --- | --- |
| Tenant and access | Tenant-scoped authentication; service-plan discovery; lab users/groups; scenario-specific role assignments; consent; Azure scope and quota discovery | Required operation succeeds under the intended operator/runtime identity |
| Azure lab | Dedicated resource group, ownership manifest, network, persistent Windows disk, identity, supported remote access, cost controls | Correct tenant/subscription/region and reachable endpoint |
| Entra and Intune | Entra join, scoped MDM enrollment, Intune policy/app assignments, optional lab-scoped Conditional Access | Correlated Entra device and Intune managed-device IDs; current check-in and applied policy |
| Defender for Endpoint | Intune–MDE integration, onboarding policy, healthy sensor, supported local agent | Device and agent inventory plus benign test evidence |
| GSA | Internet Access entitlement, client, forwarding, trusted TLS inspection chain, lab-scoped security profile and applicable policy | Known test traffic is acquired, inspected where supported, attributed, and allowed/blocked as expected |
| Purview | Relevant roles, source-specific collection, required billing association, labels/test data, separate protection policy where enforcement is wanted | Synthetic interaction collected; expected audit/block evidence from the applicable protection mechanism |
| SOC telemetry | Explicit choice of traditional Sentinel + Log Analytics or available ISOC path; selected connectors, diagnostics, content and rules | Identity and endpoint/cloud test events arrive without unintended duplicate ingestion |
| Foundry | Resource/project, model deployment, quota, identity/data-plane roles, small instrumented agent/app | Model invocation and expected trace under scoped identity |
| Agent 365 | Entitlement, supported discovery and/or registration path, agent identity/blueprint and SDK integration when needed | Inventory and actual telemetry for the selected agent type |
| Perception | Eligibility, PAYG, URBAC, agent identity/data scopes and user run/view permissions | A supported investigation completes using the intended lab data |

Global Administrator is not equivalent to Azure resource access. Maintain separate checks for Entra roles, Graph consent, Azure RBAC, Purview role groups, Defender unified RBAC, and billing-association requirements. Assign Security Administrator, AI Administrator, Intune Administrator, Global Secure Access roles, billing roles, and Azure roles only where the selected operation requires them. Runtime agents should not inherit the bootstrap operator's broad permissions. [Microsoft role-system comparison](https://learn.microsoft.com/en-us/azure/role-based-access-control/rbac-and-directory-admin-roles)

## 4. Endpoint design

The guest is a Windows 11 Enterprise desktop in an Azure Virtual Desktop host pool: Entra joined, Intune enrolled. The **Desktop type** lab option chooses between two kinds. **Single-session** (the default for new labs) allows one person at a time and runs the Global Secure Access client. **Multi-session** is a shared pool that allows up to four sessions, so the operator's own admin account and the lab users can sign in together, but the Global Secure Access client cannot run on it. The operator is a lab identity: Billing, Security, AI and Agent ID Administrator (time-bound, through PIM), Owner on the subscription, and on the lab resource group VM Administrator Login, Desktop Virtualization User and Microsoft Sentinel Contributor. Hydrate assigns these and Dehydrate removes what it added.

Entra join, Intune enrollment, MDE onboarding, and GSA connection are separate acceptance gates. Entra join is not AD DS domain join; domain controllers and hybrid identity belong in an optional later recipe. VM access also requires the appropriate VM login role. The GSA client supports single-session devices only. On a single-session desktop Intune installs it with a platform script; on a multi-session desktop the app marks the client step done with a note that it was skipped, and a single-session device is needed for the client (follow-up guide). [Entra VM sign-in](https://learn.microsoft.com/en-us/entra/identity/devices/howto-vm-sign-in-azure-ad-windows), [Intune and AVD](https://learn.microsoft.com/en-us/mem/intune/fundamentals/windows-virtual-desktop), [GSA client requirements](https://learn.microsoft.com/en-us/entra/global-secure-access/how-to-install-windows-client)

Intune installs and configures endpoint software. MDE discovers supported local AI agents; GSA observes acquired network traffic; Agent 365 supplies supported inventory and governance experiences. A local executable is not automatically a registered, fully instrumented Agent 365 agent. Include both a supported discovered local agent and a small registered/instrumented agent when the scenario needs both. [MDE local discovery](https://learn.microsoft.com/en-us/defender-endpoint/discover-local-ai-agents), [Agent 365 developer quickstart](https://learn.microsoft.com/en-us/microsoft-agent-365/developer/get-started)

For local AI traffic, GSA agent discovery is currently preview and has explicit client/Defender-version prerequisites. It requires Internet forwarding and TLS inspection. Validate trusted roots, the application's trust store, routing, and supported protocols; certificate pinning and bypassed/offline traffic limit visibility. Scope inspection and policy to lab users/devices. Do not promise inspection of every process or protocol. [GSA AI agent discovery](https://learn.microsoft.com/en-us/entra/global-secure-access/concept-ai-agent-discovery), [TLS inspection](https://learn.microsoft.com/en-us/entra/global-secure-access/how-to-transport-layer-security)

Hardware-dependent Intune/Entra exercises need a later physical-device option. Do not clone already-enrolled VM images. [Intune VM limitations](https://learn.microsoft.com/en-us/intune/solutions/windows-virtual-machines)

## 5. Current product details that change the plan

**Purview:** billing depends on collection source and feature. The documented GSA–Purview Network Data Security integration is per-seat and does not itself require PAYG; other AI sources/features can require it. Collection is also distinct from enforcement. Detect the requested source's requirements, existing tenant association, and effective entitlement instead of enabling billing indiscriminately. Microsoft documentation currently differs on some collection-policy licensing language, so unknown entitlement must remain visible until verified. [Collection policy reference](https://learn.microsoft.com/en-us/purview/collection-policies-policy-reference), [Purview service description](https://learn.microsoft.com/en-us/office365/servicedescriptions/microsoft-365-service-descriptions/microsoft-365-tenantlevel-services-licensing-guidance/microsoft-purview-service-description)

**Perception:** the current setup guide requires E5/E7 eligibility, Security Administrator, PAYG setup, and URBAC on at least one workload; enabling all relevant workloads supports a fuller experience. Its PAYG setup explicitly does not require billing permissions. Verify separate setup, agent data, and user run/view access. Treat onboarding as guided until an appropriate supported provisioning API is verified. MCP can support post-onboarding exercise execution and reporting. [Setup](https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-get-started), [Permissions](https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-permissions), [MCP](https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-mcp)

**ISOC:** choose the tenant's available path before provisioning a SOC workspace. Some capabilities work at tenant scope, while others need a workspace. Existing Sentinel-to-ISOC transition is documented as tenant-wide and permanent. Exclude migration from ordinary hydration; consider it a separate explicit project or use a separate suitable tenant. Do not create both workspace paths by default or promise they can always coexist. Included retention and preview eligibility must be discovered/rechecked. [ISOC overview](https://learn.microsoft.com/en-us/defender-xdr/isoc-overview), [Workspace setup](https://learn.microsoft.com/en-us/defender-xdr/onboard-isoc-workspace), [Transition restrictions](https://learn.microsoft.com/en-us/azure/sentinel/transition-existing-sentinel-deployment)

**Agent 365:** registration and observability are distinct. The current quickstart requires an assigned E7/Agent 365 license for telemetry; successful HTTP submission alone is insufficient evidence that telemetry is retained. Verify the observed record. [Developer quickstart](https://learn.microsoft.com/en-us/microsoft-agent-365/developer/get-started)

**Foundry:** discover available models, region, quota, and control/data-plane access dynamically. Prefer a small consumption deployment for the lab and avoid provisioned capacity by default. [Foundry RBAC](https://learn.microsoft.com/en-us/azure/foundry/concepts/rbac-foundry), [Quotas](https://learn.microsoft.com/en-us/azure/foundry/foundry-models/quotas-limits)

## 6. Implementation recommendation

The plan was to use Tauri with Rust for the desktop host and orchestration engine, and a TypeScript UI, with Microsoft Graph/ARM adapters, versioned PowerShell adapters, and guided portal tasks behind the same provider contract. Package dependencies so users need no Rust/Node development toolchain. Validate installation on a clean Windows machine. Tauri supports this desktop/webview architecture and Windows installers. [Tauri architecture](https://v2.tauri.app/concept/architecture/), [Windows packaging](https://v2.tauri.app/distribute/windows-installer/)

The plan considered a small .NET authentication helper using MSAL/WAM with a system-browser fallback (the built app does not use it; see section 11). Keep tokens in OS-protected storage and outside frontend state/logs. Use correct tenant authorities and separate token audiences/scopes for each service. [MSAL broker support](https://learn.microsoft.com/en-us/entra/msal/dotnet/acquiring-tokens/desktop-mobile/wam)

The first implementation must resolve app registration and admin consent explicitly: a controlled application registration for the intended users, with a tenant-owned registration path if policy requires it. Do not embed a client secret in a desktop app or assume another application's client ID may be reused. Default to delegated setup; use narrowly scoped managed identities for lab workloads and supported unattended actions.

Core components:

- **Recipe catalog:** dependencies, license/capability predicates, required permissions, versions, learning content, desired configuration and verification steps.
- **Planner:** inspect existing state, classify owned versus borrowed resources, compute a concrete diff, assess cost consequences and reversibility.
- **Runner:** durable step journal, dependency ordering, retries with backoff, throttling handling, propagation waits, pause/resume, and independent-branch continuation.
- **Providers:** Microsoft Graph, Azure ARM/Bicep, product APIs/SDKs, signed or integrity-checked PowerShell, and guided portal tasks.
- **Evidence collector:** record object IDs, correlation IDs, timestamps and query results, with secret and personal-data redaction.
- **Cleanup planner:** reverse dependency order, ownership checks, original state, shared dependency/reference tracking, and residual-cost reporting.

Every provider step implements inspect, plan, apply, verify, and undo where supported. Its manifest declares automated/guided/experimental status and reversible/partially reversible/irreversible behavior. Store the execution journal locally in SQLite and export a non-secret recovery manifest (the journal is built; no manifest export was found in the code). A second run must reconcile state rather than create duplicates.

Use deterministic code for changes. The plan allowed an optional AI explanation layer for failures; it is not built.

## 7. Automation coverage and implementation spikes

| Surface | Initial approach | Boundary to prove |
| --- | --- | --- |
| Azure resources and supported Sentinel objects | Versioned Bicep/ARM plus what-if and read-back (the built app calls the ARM REST API directly and deploys one ARM template for the VM; see section 11) | Actual API versions and regional availability |
| Entra/Intune | Microsoft Graph with minimum operation-specific scopes | Delegated versus application support, enrollment flow |
| GSA | Supported Graph operations where available | Current tutorial uses beta endpoints; keep experimental versioning and guided fallback |
| Purview collection | Security & Compliance PowerShell FeatureConfiguration cmdlets when available | Public-preview availability; build our own read/diff because documented WhatIf does not work |
| Tenant billing and service onboarding | Guided portal checkpoints followed by verification | Do not infer automation from portal capability |
| Agent 365 | Official CLI/SDK behind an adapter | Supported agent registration and end-to-end telemetry |
| Perception | Guided initial setup; documented MCP/API for supported later operations | Do not confuse exercise/session APIs with provisioning APIs |

[GSA Graph tutorial](https://learn.microsoft.com/en-us/graph/tutorial-entra-internet-access), [Purview collection cmdlet](https://learn.microsoft.com/en-us/powershell/module/exchangepowershell/new-featureconfiguration?view=exchange-ps), [Sentinel onboarding API](https://learn.microsoft.com/en-us/rest/api/securityinsights/sentinel-onboarding-states/create?view=rest-securityinsights-2025-09-01)

Connector edges are explicit resources with their own permissions and health checks: Intune ↔ MDE; Entra diagnostics → selected workspace; Defender XDR → SOC integration; GSA → acquired traffic and applicable Purview integration; supported agent → Foundry/Agent 365 telemetry. Select raw hunting tables deliberately. Defender portal onboarding can automatically activate the XDR connector, so discover before creating redundant integrations. [XDR connector](https://learn.microsoft.com/en-us/azure/sentinel/connect-microsoft-365-defender), [Entra connector](https://learn.microsoft.com/en-us/azure/sentinel/connect-azure-active-directory)

## 8. Dehydration is part of every recipe

| Action | Intended behavior | What remains |
| --- | --- | --- |
| Pause | Stop lab generators and agent runs, deallocate idle compute, suspend supported lab schedules | Configuration, disks, retained data and some charges |
| Reset exercise | Restore only the exercise's owned policies and synthetic artifacts | Shared lab foundation and product history |
| Remove scenario | Remove its owned objects and grants, preserving shared prerequisites used by other scenarios | Remaining scenarios and shared foundation |
| Dehydrate lab | Stop producers, export selected evidence, reverse owned configuration, offboard endpoints, remove owned tenant objects and Azure assets | Disclosed retained history, soft-deleted resources, irreversible activations and unresolved remnants |

Track immutable resource/object IDs, tenant/subscription IDs, pre-change state, applied state, plan version, ownership, and cleanup ordering. Names or Azure tags alone are insufficient. Borrowed resources are preserved. Restore a shared setting only if its current value still matches the value the hydrator applied; otherwise present a drift conflict rather than overwriting another person's change.

Remove onboarding/policy assignments before offboarding the endpoint. Keep it reachable while GSA, MDE, and Intune cleanup completes; then remove device objects and compute. Avoid Intune Wipe for an RDP-only VM. Finish removal of lab identities/role grants after their dependent cleanup. [MDE offboarding](https://learn.microsoft.com/en-us/defender-endpoint/offboard-machines), [Intune VM cautions](https://learn.microsoft.com/en-us/intune/solutions/windows-virtual-machines)

Removing Sentinel does not by itself eliminate Log Analytics costs or every associated resource. Log Analytics deletion has a recovery period and naming implications. Retained MDE/audit history and some service activations cannot be represented as a pristine tenant reset. Report residuals by exact ID with the available next action. [Sentinel offboarding](https://learn.microsoft.com/en-us/azure/sentinel/offboard-implications), [Workspace deletion](https://learn.microsoft.com/en-us/azure/azure-monitor/logs/delete-workspace)

## 9. Spending design for the approximately US$300/month target

Price the concrete plan after subscription, region, VM size, uptime, model, ingestion and selected services are known. Do not present a fabricated estimate before discovery. Distinguish provided licensing from new consumption and explicitly flag employee-subscription purchasing or service restrictions.

Start with one endpoint, scheduled deallocation, small model usage, bounded synthetic events, selected log tables, minimal permitted retention, and on-demand Perception exercises. Show projected fixed costs, variable assumptions, actual cost lag, and residual costs after pause/removal. Avoid permanent expensive network appliances or provisioned model capacity unless the chosen exercise requires them.

Use Azure budget alerts plus workload-level controls: VM idle/expiry schedules that work while the desktop app is closed, traffic/run limits, ingestion selection, and supported stop controls. Closing the app must not be the only cost-protection mechanism. Azure log daily caps can overshoot, and Perception budget notifications do not stop execution. No universal immediate hard spending ceiling is promised. [Log caps](https://learn.microsoft.com/en-us/azure/azure-monitor/logs/daily-cap), [Perception cost controls](https://learn.microsoft.com/en-us/security/agentic-security/agentic-security-manage-costs)

## 10. Delivery order and exit criteria

1. **Feasibility and read-only foundation.** Prove sign-in/consent, capability discovery, role detection, clean-Windows packaging, the Windows enrollment path, and a source-backed automation matrix. Exit: an accurate readiness report and concrete plan without cloud writes.
2. **Lifecycle engine and managed endpoint.** Implement durable state, ownership, plan/apply/verify/undo and the first endpoint/security recipe. Exit: successful end-to-end test, interrupted-run recovery, duplicate-free second run, pause/resume and owned-resource removal.
3. **Local AI governance.** Add GSA, source-specific Purview, supported local-agent discovery, Foundry and Agent 365 registration/telemetry. Exit: inspectable synthetic traffic and a verified policy outcome, including an explicit visibility-limit report.
4. **Perception and SOC integration.** Add the discovered Sentinel/ISOC path, selected source ingestion and supported Perception exercises. Exit: a complete investigation with cited lab evidence and scoped access; unsupported preview capabilities remain clearly blocked.
5. **Integrated release.** Run all three together, verify shared-resource cleanup, validate the budget model with measured lab usage, and package the installer and learning cards. Exit: a new user can reach the three supported learning outcomes with only the documented interactive checkpoints.

Meaningful engineering tests cover dependency ordering, idempotence, crash recovery, access boundaries, throttling, propagation timeouts, ownership conflicts, and teardown after partial failure. Integration tests use a designated lab tenant and synthetic data; no production tenant is assumed.

Before writing provisioning code, resolve the remaining implementation decisions through the feasibility work: exact available licenses/previews; allowed subscription/region; supported VM enrollment/remote access path; controlled app-registration model; traditional Sentinel versus ISOC availability; and measured cost assumptions. The architecture is designed to report these constraints and continue with independent scenarios rather than silently weaken the lab's promises.

## 11. Where the built app differs from this plan (version 1.0.15)

| Topic | Plan | App as built |
| --- | --- | --- |
| Platforms | Windows-first | Windows (Intel/AMD and ARM) and Mac with Apple silicon (`src-tauri/tauri.conf.json`, `.github/workflows/release.yml`). |
| Sign-in | MSAL/WAM helper | The app's own browser sign-in with PKCE and a loopback listener, using fixed delegated Graph and ARM scopes (`src-tauri/src/auth.rs`). **Set up tenant** signs in once as a Global Administrator to create the tenant's sign-in app registration (`auth.rs`, `GRAPH_POWERSHELL_CLIENT`). |
| Providers | Graph, Bicep/ARM with what-if, PowerShell adapters | Graph and ARM REST calls from Rust. The VM is one ARM template deployment (`engine/steps/session_host.rs`, `session-host`). No Bicep and no what-if. PowerShell is used for tenant setup and for read-only Purview and audit checks through Exchange Online and Security & Compliance PowerShell (`src-tauri/src/purview.rs`); the two modules are optional. |
| Units of work | Versioned recipes and learning exercises | A fixed step catalog in code (`engine/steps/` and the other `engine/*.rs`), each step with inspect, apply and verify, grouped into nine stops in the window (`src/journey.ts`). Each step's mode is Auto, Guided (you do it in a portal and the app checks) or Wait (the app waits for Microsoft). Exercises are written up in `docs/follow-up-guide.md`; there is no exercise runner. |
| Lifecycle | Pause, reset exercise, remove scenario, dehydrate | **Hydrate** (all steps, or continue where it stopped), **Dehydrate** (reverses what the journal recorded and checks nothing billable is left), and VM start and deallocate (`cli/run.rs`, `vm --action start\|deallocate`). No scenario-level pause, reset or removal. |
| Desktop | Shared multi-session | Single-session by default; multi-session is an option (see section 4). |
| Spend | About US$300 a month target | **Lab options** defaults to a US$300 monthly budget alert (accepted range 10 to 5000), a daily VM shutdown at 19:00 and VM size `Standard_D4s_v5` (`src-tauri/src/commands/options.rs`). The budget is an alert, not a cap. Steps that bill carry an estimate, US$ a month: the VM 60, Log Analytics workspace 10, Sentinel 10, Entra log diagnostics 2, the Foundry model 1 (about US$83 in all; `engine/steps/`, `secops.rs`, `foundry.rs`). |
| Perception | Guided setup | Setup is a guided step; the prerequisite check, the agents' access and the final readiness check are automated (`engine/secops.rs`, `engine/perception.rs`). |
| Updates | Not planned | The app installs signed updates from the repository's releases (`src-tauri/src/updater.rs`). |
