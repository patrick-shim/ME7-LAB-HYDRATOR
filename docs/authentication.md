# How the app signs in

**Set up tenant** (Connect page) creates the app's own registration in your lab tenant once, and grants it the delegated permissions listed in [setup.md](setup.md). That list is kept in step with the scopes in `src-tauri/src/auth.rs` by a test. The registration is a public client: no secret or certificate. Device code sign-in is turned off on it: the app signs in through the browser only. Tenant setup needs no PowerShell: the app makes the Microsoft Graph calls itself after a Global Administrator signs in in the browser. (`templates/bootstrap.ps1` is only a manual alternative for someone who sets a tenant up by hand.)

Setup signs in through Microsoft's own **Microsoft Graph Command Line Tools** app, with the permissions `User.Read`, `Application.ReadWrite.All` and `DelegatedPermissionGrant.ReadWrite.All`. Entra keeps that consent for the admin on that Microsoft app. It is the same consent `Connect-MgGraph` leaves.

## Sign-in

- Your browser (the Edge profile signed in to the lab tenant or an Edge InPrivate window if you chose one, each as a small window of its own, or the default browser) opens Microsoft sign-in with authorization code flow and PKCE. You complete MFA there as usual.
- The callback listens only on the IPv4 loopback address, on a random port, and accepts one matching state. The flow can be cancelled and expires after five minutes.
- The tenant is a GUID or a domain; `common`, `organizations` and `consumers` are refused. The app checks the signed-in organization matches the lab tenant before it shows anything.
- Microsoft Graph, Azure Resource Manager, Microsoft Foundry, Defender EASM and Perception (the Security Copilot API) use separate tokens; the read-only Purview checks use two more, for Exchange Online and for Security & Compliance PowerShell. Tokens never reach the window and are never logged.

## Where tokens live

- Access tokens stay in memory and are never written anywhere.
- The window keeps your sign-in on this computer: its refresh token goes into the system credential store (Windows Credential Manager, macOS Keychain), split over a few entries on Windows and saved again each time Microsoft renews it. The next start, also after an update, signs in from it without a browser, and a banner says so while it does. If Microsoft no longer accepts it (a password change, a sign-in ended by Conditional Access sign-in frequency, 90 days unused), Connect asks you to sign in as usual. On a Mac, macOS asks once after each update whether the new version may read it (choose **Always Allow**), because the app is not signed with an Apple Developer ID.
- `cli sign-in --remember` keeps the same sign-in, so the window and the command line share it: with the app closed, commands run with the sign-in the window kept.
- **Sign out** forgets it. So do **Forget** (on the Labs page), **Remove tenant setup** and `cli forget-sign-in --lab <id>`; `cli forget-sign-ins` forgets it for every lab on this computer (the Windows uninstaller runs it when you choose to delete the app's data); a window that is open stays signed in until you close it, and does not save the sign-in again. On a shared computer, sign out when you are done.
- The Defender window the app opens for portal-only switches has a sign-in of its own, one for each lab. It cannot use the Edge profile you chose: the app has to work in the page, and Edge does not allow that. Its cookies stay in the app's data on this computer (on macOS 14 and later, in the system's own store), so a lab asks once and then again only when Microsoft wants a new sign-in. On an older macOS the window is private and keeps nothing. **Sign out**, **Forget**, **Remove tenant setup**, **Dehydrate lab** and `cli forget-sign-in` forget it. A window signed in to another tenant than the lab's is forgotten at once.

## What the permissions allow

The app creates and removes lab objects (users, the lab group, Intune policies, Azure resources, role assignments, Foundry resources and agents) and changes a few tenant settings it records and restores on Dehydrate. Azure access is your own: Azure RBAC decides what the app can do in the subscription.

**Remove tenant setup** deletes the lab's own registration and its consent grants. It does not remove the consent for Microsoft's **Microsoft Graph Command Line Tools** app. An admin who wants that gone removes it in the Entra admin center under **Enterprise applications > Microsoft Graph Command Line Tools > Permissions**. Signing out does not revoke consent and does not sign you out of Microsoft in your browser.
