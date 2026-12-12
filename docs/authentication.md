# Tenant sign-in setup

> Historical (v0.1). Since v0.2 the app creates its own registration per tenant; see [setup.md](setup.md).

The first version uses a tenant-owned public-client application and your system browser. It supports commercial Microsoft Entra tenants. It does not include a shared application ID, create an app registration, change product settings, or store credentials on disk.

## Register the desktop application once

1. In the intended lab tenant, open **Microsoft Entra admin center → App registrations → New registration**.
2. Name it **E7 Lab Hydrator**. For a single lab tenant, select **Accounts in this organizational directory only**.
3. After registration, copy the **Application (client) ID** and **Directory (tenant) ID**. These are identifiers, not secrets.
4. Under **Authentication**, add the **Mobile and desktop applications** platform and the redirect URI **`http://localhost`**. Do not select Web or Single-page application for this application. The app uses an ephemeral localhost port; Microsoft ignores that port when matching a localhost redirect URI.
5. Do not create a client secret or certificate for this public desktop client. The app uses authorization code flow with PKCE. It does not use password, device-code, implicit, or client-credentials flows.
6. Under **API permissions**, add the Microsoft Graph **Delegated permissions** listed below. Have an authorized administrator grant consent in this lab tenant.
7. To include Azure resource checks, also add **Azure Service Management → Delegated permissions → `user_impersonation`**, and grant consent. Do this before sign-in so the app can acquire the separate Azure token without a second interactive flow.
8. Launch the desktop app, enter the tenant ID or verified tenant domain and Application (client) ID, then select **Sign in**. Complete Microsoft sign-in and any required MFA in your browser.

Registration and consent are explicit one-time administrator actions. The scanner does not perform them. Sign-in and consent can create Microsoft audit records and a persistent consent grant. Signing out of the app clears local in-memory tokens; it does not revoke the tenant consent grant or clear the browser's Microsoft session. [Microsoft app registration guidance](https://learn.microsoft.com/en-us/graph/auth-register-app-v2), [desktop redirect URI requirements](https://learn.microsoft.com/en-us/entra/identity-platform/reply-url)

## Delegated Microsoft Graph permissions

The fixed list is defined by `GRAPH_SCOPES` in `src-tauri/src/auth.rs`; callers cannot inject custom scopes.

| Permission | Why the readiness scan needs it |
| --- | --- |
| `User.Read` | Read the signed-in user profile |
| `Organization.Read.All` | Read tenant identity and verify that it matches the requested tenant |
| `LicenseAssignment.Read.All` | Read purchased/assigned license evidence |
| `RoleManagement.Read.Directory` | Inspect directory role assignments and definitions |
| `Directory.Read.All` | Resolve group membership and directory evidence used for role readiness |
| `DeviceManagementServiceConfig.Read.All` | Read Intune service configuration and partner-connector state |
| `DeviceManagementManagedDevices.Read.All` | Read managed-device evidence |
| `Policy.Read.All` | Read relevant tenant policy configuration |
| `NetworkAccess.Read.All` | Read available Global Secure Access configuration |

These are read scopes, but several expose organization-wide administrative information and require administrator consent. They do not grant the signed-in user a directory or product role. An API can still deny a check when the user lacks its required role, the service is not licensed, or the feature is unavailable. A denied check must not be reported as a missing license or connector. [Microsoft Graph permissions reference](https://learn.microsoft.com/en-us/graph/permissions-reference)

The app also requests `offline_access` so its Rust backend can renew access during the current process session. Refresh tokens remain in memory and are discarded at sign-out or application exit. Graph access and Azure access use separate token audiences.

## Azure consent and access

The Azure scope is **`https://management.azure.com/user_impersonation`**. This delegated scope is not itself limited to reading: it represents the signed-in user's permitted Azure operations. This application's readiness providers issue only GET requests, and Azure RBAC still governs which subscriptions and resources they can read. The application does not elevate Global Administrator access, register resource providers, grant Azure roles, or deploy resources. [Microsoft's documented ARM scope](https://learn.microsoft.com/en-us/entra/agent-id/sidecar-call-azure-api-as-user)

If Azure token acquisition fails, tenant checks can continue while Azure checks show that access could not be verified. In the **same** app registration, confirm the Azure Service Management delegated permission and granted consent, then sign out and sign in again. Merely adding a permission to the registration without granting consent is insufficient for silent resource access. Conditional Access can also require a fresh interactive sign-in. [Permissions and consent](https://learn.microsoft.com/en-us/entra/identity-platform/scopes-oidc)

## Implemented authentication boundaries

- Tenant input must be a GUID or DNS-shaped domain. Shared authorities such as `common`, `organizations`, and `consumers` are rejected. Authentication endpoints are fixed to `login.microsoftonline.com`.
- The OAuth library generates a cryptographically random state and SHA-256 PKCE challenge. The public client has no embedded secret.
- The callback listener binds only to IPv4 loopback on an available ephemeral port. It accepts the expected GET path and Host with one matching state; unsolicited, duplicate, or mismatched callbacks do not consume the sign-in attempt.
- The full flow is cancellable and expires after five minutes. Slow or oversized callback requests are bounded separately.
- Token requests do not follow redirects. Tokens and raw authentication responses are never sent to the webview, serialized, logged, or persisted.
- The app verifies identity through Microsoft Graph rather than trusting unverified JWT claims. The requested tenant must match the returned organization before the session is exposed to the UI.
- Sign-out invalidates the backend session. No remote token revocation is claimed.

The Rust `oauth2` crate implements the OAuth request/PKCE machinery. Microsoft generally recommends its supported authentication libraries; a future Windows broker/MSAL adapter can improve SSO and Conditional Access handling. This first implementation does not claim WAM broker integration, sovereign-cloud support, or enterprise Conditional Access coverage beyond the system-browser flow. [OAuth crate documentation](https://docs.rs/oauth2/5.0.0/oauth2/), [Microsoft authorization-code guidance](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-auth-code-flow)

## Troubleshooting

| Symptom | Next action |
| --- | --- |
| Redirect URI mismatch | Register `http://localhost` under **Mobile and desktop applications** for the entered client ID |
| Administrator approval requested | Review and grant the listed delegated permissions in the intended lab tenant |
| Browser sign-in completes but the app waits | Check localhost callback/firewall policy; cancel and retry, keeping the original browser tab |
| Azure is unavailable while tenant scan works | Grant the Azure Service Management delegated permission, then sign out and sign in again |
| Individual check says permission required | Check the operation's delegated scope and the signed-in user's applicable role; do not infer missing product setup |
| Tenant identity does not match | Use the correct tenant-specific app registration and sign-in account |

Unit tests exercise tenant validation, callback state/Host/path rejection, cancellation before browser launch, and a real local socket sequence where an invalid callback is ignored before a valid callback completes. A live tenant sign-in still needs the configured app registration and interactive administrator authentication; offline tests do not establish that a particular tenant's policies permit the flow.
