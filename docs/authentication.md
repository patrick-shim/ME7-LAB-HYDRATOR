# How the app signs in

**Set up tenant** (Connect page) creates the app's own registration in your lab tenant once, and grants it the delegated permissions listed in [setup.md](setup.md). That list is kept in step with the scopes in `src-tauri/src/auth.rs` by a test. The registration is a public client: no secret or certificate. Tenant setup needs no PowerShell: the app makes the Microsoft Graph calls itself after a Global Administrator signs in in the browser. (`templates/bootstrap.ps1` is only a manual alternative for someone who sets a tenant up by hand.)

Setup signs in through Microsoft's own **Microsoft Graph Command Line Tools** app, with the permissions `User.Read`, `Application.ReadWrite.All` and `DelegatedPermissionGrant.ReadWrite.All`. Entra keeps that consent for the admin on that Microsoft app. It is the same consent `Connect-MgGraph` leaves.

## Sign-in

- Your browser (the Edge profile signed in to the lab tenant, an Edge InPrivate window if you chose one, or the default browser) opens Microsoft sign-in with authorization code flow and PKCE. You complete MFA there as usual.
- The callback listens only on the IPv4 loopback address, on a random port, and accepts one matching state. The flow can be cancelled and expires after five minutes.
- The tenant is a GUID or a domain; `common`, `organizations` and `consumers` are refused. The app checks the signed-in organization matches the lab tenant before it shows anything.
- Microsoft Graph, Azure Resource Manager and Microsoft Foundry use separate tokens; the read-only Purview checks use Exchange Online tokens. Tokens never reach the window and are never logged.

## Where tokens live

- In the window app, tokens stay in memory and are gone at sign-out or exit. Signing out also forgets a sign-in remembered with `cli sign-in --remember`.
- `cli sign-in --remember` keeps the refresh token in the system keychain (Windows Credential Manager, macOS Keychain) so the command line can run without a browser. **Forget** (on the Labs page) and **Remove tenant setup** delete it; so does `cli forget-sign-in --lab <id>`, and `cli forget-sign-ins` deletes it for every lab on this computer (the Windows uninstaller runs it when you choose to delete the app's data).
- The Defender window the app opens for portal-only switches is private: it keeps no cookies, and it closes on sign-out, on Remove tenant setup and when you switch to a lab in another tenant.

## What the permissions allow

The app creates and removes lab objects (users, the lab group, Intune policies, Azure resources, role assignments, Foundry resources and agents) and changes a few tenant settings it records and restores on Dehydrate. Azure access is your own: Azure RBAC decides what the app can do in the subscription.

**Remove tenant setup** deletes the lab's own registration and its consent grants. It does not remove the consent for Microsoft's **Microsoft Graph Command Line Tools** app. An admin who wants that gone removes it in the Entra admin center under **Enterprise applications > Microsoft Graph Command Line Tools > Permissions**. Signing out does not revoke consent and does not sign you out of Microsoft in your browser.
