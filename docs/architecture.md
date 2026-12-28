# How the app works

Microsoft ME7 Lab Hydrator is a desktop app (Tauri v2): a React and TypeScript window over a Rust engine. It runs on your computer and works with Microsoft's sign-in and APIs for the tenant and subscription you signed in to. The few other hosts it reaches (GitHub for its own updates, the PowerShell Gallery, public DNS and the lab's own web apps) are listed in the [README](../README.md#safety-and-privacy). There is no server of its own.

![How the app works: the window, engine, journal and command line on your computer, and the Microsoft services they call](img/app-architecture.png)

| Part | What it does |
| --- | --- |
| **Window** (React) | The pages, the status bar, the progress bar and the live log, in English, Korean or Japanese ([window design](design.md)) |
| **Engine** (Rust) | Runs the steps in dependency order: each one inspects the tenant, applies only what is missing, records it and verifies it ([how each step runs](lab-reference.md#how-each-step-runs)). It polls Microsoft during long waits, retries throttled (429) and busy (409) answers and other transient errors, honouring Retry-After, and allows one operation per lab at a time across windows, computers and the command line |
| **Readiness scan** | Reads the tenant and the subscription before a lab is built, and changes nothing ([what it reads](readiness-sources.md)) |
| **Journal** (SQLite, on your computer) | Every change the app made and exactly how to undo it. Dehydrate and Save cost work from it, then from the lab's markers in the tenant. Copied at the start and end of each run; the newest five copies are kept |
| **Activity log** | One line per action, wait and Microsoft error, with Microsoft's request ids. Passwords, tokens and cookies are removed before anything is written |
| **Command line** | A command for every window action ([command line](cli.md)). With the app open, commands run through its window, so you see them there |
| **Sign-in** | The app's own registration in your tenant, made by tenant setup ([setup](setup.md)). You sign in in the browser with MFA as usual. Access tokens stay in memory; the refresh token is kept in Windows Credential Manager or the macOS Keychain until you sign out |
| **Defender window** | For the two switches Microsoft offers only in the Defender portal (**Do it for me**). It works out of sight and shows itself only when Microsoft needs you to sign in. It checks that it is signed in to the lab tenant before any change |
| **Updater** | Checks this repository's latest release, and installs it only when it is signed with the project's update key and no lab run is going on |

**Microsoft services it calls:** Microsoft Entra sign-in, Microsoft Graph (users, groups, licenses, roles, Intune, Global Secure Access, Agent ID, the Teams app catalog), Azure Resource Manager (the resource group, the desktop, Log Analytics, Sentinel, Foundry, Azure AI Gateway, Container Apps, Defender for Cloud, Defender EASM, Cost Management, and Run Command on the lab's servers), Defender EASM's own API, Perception's MCP server (to start its playbooks and follow their runs), the Foundry and Agent 365 APIs, Defender for Identity's sensors (Microsoft Graph), the Defender portal and advanced hunting, and Purview and Exchange Online PowerShell (read only, optional).

**Where data stays:** the journal, the activity log, the lab's settings and diagnostics are on your computer (`%LOCALAPPDATA%\ME7LabHydrator` on Windows, `~/Library/Application Support/ME7LabHydrator` on a Mac). A few markers are kept in the tenant itself, on the lab group, so that any of your computers can continue or remove the lab.

The source is in this repository: `src/` is the window, `src-tauri/src/engine/` the steps, `src-tauri/src/cli/` the command line. Building it is described in [build](build.md).
