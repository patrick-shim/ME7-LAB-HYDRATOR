# Getting help with a lab run

When a step fails or something looks wrong:

1. Open the step: it says what failed and why in one sentence, and usually what to do.
2. Follow the live log on the Hydrate page, or in a terminal with `cli log --lab <lab> --follow`.
3. Fix the cause and choose **Continue hydrating**. It checks everything that is built at once, then carries on with what is left.
4. Still stuck? Send whoever helps you the lab's diagnostics instead of screenshots. They show every step, every note the app wrote and every Microsoft call that failed, with times.

## Send diagnostics

1. Open **Hydrate**.
2. At the bottom, under **Something went wrong?**, choose **Save diagnostics**.
3. The app writes `ME7-Lab-diagnostics-<lab>-<date>-<time>.zip` to your Desktop on Windows (on a Mac, to the `diagnostics` folder in `~/Library/Application Support/ME7LabHydrator`) and the window then says where it saved it ("Saved to <path>"). Send that file.

No lab yet, or the problem is the install or this computer? Open **Readiness**, choose **Check this computer** and then **Save diagnostics** there: the zip then holds this computer's logs only.

From a terminal the same zip is: `me7-lab-hydrator.exe cli diagnostics --lab <lab>`. In PowerShell use `me7lab.cmd diagnostics --lab <lab>` from the same folder: it waits for the command, so its output and exit code reach PowerShell.

The zip holds:

| File | What it is |
|---|---|
| `status.json` | App version, operating system, what is running now, each step's state and last message, what the lab recorded, and the lab's settings (tenant, app registration ID, options). Recorded values whose names contain secret, password, token, tap, key or credential are left out |
| `<lab>.jsonl` | The activity log: one line per note, step change, removal and failed Microsoft call |
| `<lab>.1.jsonl` | The previous activity log, when the log has passed 20 MB once |
| `computer.json` and this computer's logs | The app version, operating system and processor, the last check of this computer, and the logs of that check (`computer.jsonl`), updates (`updates.jsonl`), the Windows installer (`install.log`, `prerequisites.log`, `powershell7-msi.log`) and any crash or failed start, when they exist |

It never holds passwords, access passes, tokens or cookies. For a failed Microsoft call the log keeps the method, host and path, the status, Microsoft's request ID and the names of the claims the token carried (for example `aud`, `tid`, `scp`), never their values or the token itself. When Intune refuses the Global Secure Access client script, the line also names the app ID, the signed-in account and the tenant ID, and says whether the token carries `DeviceManagementScripts.ReadWrite.All`. Anything that looks like a token in a message is replaced with `[redacted]` before it is written.

## Follow a run as it happens

The activity log is kept at `%LOCALAPPDATA%\ME7LabHydrator\logs\<lab>.jsonl` on Windows (`~/Library/Application Support/ME7LabHydrator/logs/` on macOS), written by the app window and the command line alike. Past 20 MB it moves to `<lab>.1.jsonl` and a new file starts.

- `cli log --lab <lab>`: the whole log, one line each.
- `cli log --lab <lab> --since 30m`: the last 30 minutes.
- `cli log --lab <lab> --follow`: keeps printing new lines while a run goes on, in the app or elsewhere. Stop with Ctrl+C.
- `cli status --lab <lab>`: the app version, what is running on the lab now, and each step's state.

Only one Hydrate, Dehydrate or Save cost runs on a lab at a time, across every app window and the command line; `cli status` names it. The window shows a run held by another window or the command line as running there.

## Stop a run

**Stop** on the Hydrate page or `cli stop --lab <lab>` from any terminal ends a Hydrate run after the change under way. Closing the window during a Hydrate run asks whether to stop it first and then closes; on a Mac, **Quit** asks the same. The step goes back to not built, and **Continue hydrating** picks up from there. Dehydrate and Save cost cannot be stopped part-way: they finish what they started, `cli stop` says so, and closing the window during one waits until it ends.

## If sign-in says the application was not found (AADSTS700016)

Microsoft's sign-in page shows `AADSTS700016: Application with identifier '<client ID>' was not found in the directory '<tenant>'` when the app registration this computer saved for the lab is no longer in the tenant. Each computer saves that client ID itself, so this happens on a second computer after **Remove tenant setup** was used on another one, or after the registration named **Microsoft ME7 Lab Hydrator** (**E7 Lab Hydrator** if a version before 1.0.62 set up the tenant) was deleted in the Entra admin center. The lab and what it built are not affected.

- **What the app does.** Before the browser opens, it asks Microsoft's sign-in service whether the registration is still there (one request that signs nobody in and changes nothing). When it is not, no browser opens: **Connect** shows step 1 as not done, names the client ID and the tenant, and offers **Find the lab's sign-in app**. Choose it and sign in as a Global Administrator: the app finds the tenant's current registration, or makes one, saves its client ID and then starts the sign-in. The same happens when the app starts with a kept sign-in, or renews access during a run, and Microsoft answers with this code.
- **If the browser shows the error anyway** (the check got no clear answer, for example behind a proxy): choose **Cancel** on Connect, then **Set up this tenant again**.
- **The Setup log** says `The app registration this computer had saved (<client ID>) is no longer in the tenant.` and ends with either `Found the lab's sign-in app in the tenant.` or `Made a new sign-in app for the lab.` After a new one was made, choose **Set up this tenant again** once on each of your other computers; each then finds that one.
- **Right after a setup made a new registration**, Microsoft's sign-in service may not know it for a minute or two. The app does not report it missing during that time. If the browser shows the error then, wait a minute, choose **Cancel** and sign in again.
- **On the command line** the same message names the commands: `cli setup --lab <lab>`, then `cli sign-in --lab <lab> --remember`.
- **If the message says the sign-in app is disabled** (`AADSTS7000112`), enable it again in the Entra admin center; do not set the tenant up again for that.
- **To see who deleted it**: Entra admin center > **Audit logs**, activity **Delete application**.

## If Dehydrate says Not clean

Each item that is left says why and what to do. The common ones:

- **"Microsoft refused to delete the device record"**: the lab app lacks `Directory.AccessAsUser.All`. On **Connect**, choose **Set up this tenant again** as a Global Administrator, sign in again, then **Dehydrate** again. `cli permissions --lab <lab>` lists what the lab app lacks. The device record costs nothing meanwhile.
- **"Still costs money"**: run **Dehydrate** again, or **Find leftovers**; anything only a portal can remove names the portal.
- **"Could not check"**: a source could not be read (a permission, or Microsoft did not answer). The result is never shown as clean while a source is unread. Fix the access and run it again.
  - A place Dehydrate could not search (an item named **Could not check:** and the place) is counted apart from the items that failed. While one is open, the lab's admin roles stay and **Remove tenant setup** stays locked, because removing the setup takes away the access the search needs.
  - The billing check that could not be read, or grants made on another computer that could not be checked, do not keep the admin roles (they are already removed) and do not stop `remove-setup` on the command line. In the window, **Remove tenant setup** stays locked while the result shows either of them: run **Dehydrate** again (for the grants, follow the item's link, check them in Entra and choose **I've checked these** first). **Remove tenant setup** reads the bill once more and stops if it still cannot.
- **"Still being deleted"** (the result says **Almost clean**): Azure is still deleting something, which can take half an hour. Nothing failed, and its cost stops as it goes. Run **Dehydrate** again in 15 minutes to confirm it is gone. If Azure stopped a delete, the item says so: its activity log in the Azure portal says why.

Objects from an earlier lab, or from a lab another computer started, are found under **Other labs in this tenant** on the Dehydrate page (`cli other-labs --lab <lab>`).

## If a step stops at a limit of the subscription or the tenant

The step says what Microsoft refused and what to do. The usual three:

- **"Azure has no capacity for …"** on **Build the Entra-joined Windows 11 VM**: the run already tried the other equivalent sizes the subscription's free cores allow, and the step names them. Try again later with **Continue hydrating**, or choose another size in **Lab options**. When the step says that the other sizes need more free cores than the subscription has in the region, another size of the same kind does not help: try again later, or free cores or ask for more under **Quotas** in the Azure portal. (Another region is not an option at that point: the VM's network is already built in the lab's region.) If the VM already exists as a size Azure has no room for, it keeps that size: try again later, or choose **Save cost** (it removes the VM) and then **Continue hydrating** to build it as another size.
- **The model is refused** on **Deploy a small model for agents**: the subscription has no quota left for the model (ask for more on the Foundry portal's Quota page), the region does not offer it to the subscription (use another region: Dehydrate, choose the region in Lab options, hydrate again), or Microsoft retired the model version (**Check for updates**: a newer version of the app deploys a current model). Only the agent steps wait for the model; the rest of the lab is built.
- **"This tenant's Entra PIM settings for … ask for …"** on **Grant time-bound admin roles (PIM)**: the role's PIM settings ask for a ticket number, multifactor authentication, an authentication context, an approval or a justification on an active assignment, which the app cannot give. In the Entra admin center, open **Privileged Identity Management > Microsoft Entra roles > Settings**, choose the role and turn that requirement off under Assignment, or assign the role there yourself, then choose **Continue hydrating**. A setting that only limits how long an assignment may last needs nothing from you: the app uses the longest the tenant allows.

## If the network drops or a proxy answers

- **Wi-Fi or VPN reconnecting.** A request that could not leave the computer is sent again for about a minute. If the network is still gone, the run stops once with one message; **Continue hydrating** picks up from there, and steps already built stay built. Later requests to the same Microsoft address are tried once, without the minute of waiting, until one answers.
- **Network or sign-in lost while removing.** **Dehydrate**, **Save cost** and **Remove leftovers** stop at the first delete that fails this way instead of trying every item. What was not tried is listed as **Not tried** (Dehydrate and Save cost keep it on the lab's record), and the result is not called clean: run it again once the network or the sign-in is back. A sign-in that ended only for Foundry, Azure or Exchange fails just what needs it; the rest is still removed.
- **"You were signed out" or "Microsoft asks you to sign in again"**: on **Connect**, choose **Sign in again**, then run the action again. When a run needs another sign-in (for example for Azure), a banner says the browser is waiting for you; **Cancel sign-in** stops waiting (on the command line, Ctrl+C).
- **"Azure asks for multifactor authentication (MFA) for this change"**: Azure takes changes only from a sign-in that used MFA. On **Connect**, choose **Sign in again** and finish the MFA check. When Azure tells the app what it needs, **Continue hydrating** opens the browser for it by itself. If Microsoft never asks for MFA, add a method to your account first (your account page > **Security info**).
- **"Microsoft no longer answers at the address this version of the app uses for this"**, **"a state ... that this version of the app does not know"** or **"a list in a form this version of the app does not know"**: Microsoft changed something the app relies on, usually a preview feature. The app changed nothing and does not count it as off or removed. On **App settings**, choose **Check for updates**; if there is no newer version, report it with **Save diagnostics**. What uses a preview feature carries a small orange **beta api** mark; a step's details name the feature (**Uses a Microsoft preview feature**), and the first step of a run names Azure preview versions your subscription no longer lists.
- **"Notice from the app's maintainer"**: Microsoft changed something and a fixed version is not out yet. The notice says what to do. It may have named steps wait until an update fixes them; nothing already built is touched, and **Dehydrate** works as always. Notices are signed with the same key as updates and end by themselves.
- **"The answer came from this network, not from Microsoft"**: a proxy, firewall or TLS inspection answered with its own page. Try another network, or ask IT to allow the Microsoft address the message names.

### A proxy auto-configuration (PAC) script

The app cannot use a PAC script, and **Get this computer ready** says so. Ask IT for the proxy's address and port, then:

- **Windows:** open Start, type *environment variables* and choose **Edit environment variables for your account**. Under your user variables choose **New**, enter `HTTPS_PROXY` as the name and `http://<address>:<port>` as the value, and choose **OK**. Close the app and open it again.
- **Mac:** in Terminal run `launchctl setenv HTTPS_PROXY http://<address>:<port>`, quit the app (Command-Q) and open it again. Run that line again after each restart of the Mac.

## If your organisation's PowerShell policy blocks the app's scripts

A policy that allows only signed scripts (AllSigned), or Constrained Language mode from WDAC or AppLocker, stops the app's PowerShell scripts. The app says so on **Get this computer ready** and in the Purview step, instead of reporting a missing module. Only the optional Purview check uses them: confirm the Purview step in the portal instead (the step lists what to turn on). Tenant setup and the lab do not use PowerShell.

## If the DNS records of your web apps are not found

The card **Connect your web apps to your domain** on the Hydrate page (and `cli web-addresses --lab <lab>`) says what public DNS shows. A record that needs a change opens by itself, with what to do:

- **Missing**: the record is not there, or DNS has not caught up. New records usually show within minutes; a name that was looked up before can take as long as its old record's time to live.
- **Another value**: DNS has a value of its own, named in the note. Change the record to the value shown. Juice Shop keeps its Azure address while its home is kept. The address is new, and the CNAME needs the new value, after the home was removed (by you on Dehydrate, or by Azure after 90 days empty); the step says so.
- **Addresses instead of a CNAME**: a proxy or CDN is on for the record, or an A record is in its place. Turn the proxy off (in Cloudflare: **DNS only**), or delete the A record and add the CNAME.
- **Not checked**: this network blocks public DNS over HTTPS (Cloudflare's and Google's resolvers). Azure's own check of the host name still lets the run go on.
- A **CAA** row: your domain has CAA records that leave out DigiCert, which issues Azure's free certificate. Add the CAA record the row shows next to the ones you have.

The four NS records of DVWA and WebGoat are read the same way. All four must be there, so on a network that blocks public DNS over HTTPS, choose **Check now** from another network once.

**The host name gives a connection error in the browser** (such as ERR_CONNECTION_RESET) right after the records show **Found**: that is expected until the step **Connect your host name to Juice Shop with a free certificate** is done. A run that is still going builds that step by itself; after the run has ended, choose **Continue hydrating**. The step usually takes 5 to 15 minutes and says what it is doing. If you just changed the CNAME, Azure's DNS can keep the old answer for a few minutes: the step waits for it, up to 10 minutes.

If the certificate step says Azure could not issue the certificate, check the same CNAME (pointing straight at Juice Shop, **DNS only**) and any CAA records, then choose **Continue hydrating**.

## If the sample agent does not answer

**Agent chat** (and `cli agent-chat`) says why it got no answer. The common reasons:

- **"Foundry refused you as a user of project …"**: talking to the agent needs your Foundry User role on the lab's project. Hydrate gives that role, but a new role can take up to 30 minutes to work. Try again later.
- **"Foundry refuses changes to agent …"** (409 "The project workspace identity changed during version creation"): the agent was left from an earlier Foundry project with the same name. Choose **Continue hydrating**: the app deletes it, makes it again and publishes it again; then approve it again in the Microsoft 365 admin center if it is shared with your organization. When Foundry cannot delete the old agent either (its delete answers 404 "Subdomain does not map to a resource"), the app makes the lab's agent under a new name, `me7lab-<id>-helpdesk-<yymmddHHMM>`, and leaves the old one listed in the Foundry project, where it costs nothing. **Agent chat** names the agent in use.
- **"The lab's sample agent is not built yet"** or **"Project … has no agent …"**: the Foundry agent step has not run, or Dehydrate removed the agent. Choose **Continue hydrating**.
- **In Microsoft 365 Copilot or Teams, "tool_user_error: A user error occurred while executing a tool call"**: the call through the gateway did not finish. Choose **Continue hydrating**: it brings the weather server and the gateway to the lab's current settings (the server stays on, and the gateway allows about ten questions every 5 minutes). If it still happens, wait 5 minutes (the gateway's limit) and ask again.
- **A tool line that says "Open-Meteo could not be reached"**: the agent, the gateway and the weather server work, but the server could not read the weather from Open-Meteo. Choose **Continue hydrating**, which updates the server to the lab's current version. Otherwise the error text says why, and the server's log in the Azure portal (Container App `me7lab-<id>-weather` > **Monitoring** > **Log stream**) shows each failed call.
- **A tool line marked as failed**: the agent reached the gateway, and the gateway or the weather server refused the call. Right after Hydrate this is usually the agent's AI Gateway Tools User role, which can take up to 30 minutes to work. The error text says what the gateway answered.
- **"The earlier conversation had ended"**: Foundry keeps a conversation for 60 days, so the app started a new one.

**The weather check in Hydrate.** At the end of **Give the lab agent the weather tool through the gateway**, the app asks the agent about the weather in Seattle, up to 7 times one minute apart. The check passes only when the tool answered with the weather. If the agent still cannot call the tool, the step says what was refused; if the tool answered without the weather, for example because the server could not reach Open-Meteo, the step says that and where to look. A check that waits on a role or a model deployment is asked again by the run at its end, up to four times; after that, choose **Continue hydrating** later to check again. If the app could not ask the agent at all, for example because your Foundry User role is not working yet, the step still completes and says so; ask the agent on Agent chat later.

**Publishing to Teams and Microsoft 365 Copilot is refused.** The publish step needs your Foundry User role on the project, the same role as above, so a new role can again take up to 30 minutes. Choose **Continue hydrating** later. The step's message also gives the portal path to publish by hand ([follow-up guide](follow-up-guide.md#the-sample-agent-where-to-chat-with-it)). A published agent can take up to an hour to show in Copilot and Teams.

## If Perception cost says it cannot read the cost

**Perception cost this month** on Overview (and `cli perception-cost --lab <lab>`) reads Cost Management for the resource group where Perception's pay-as-you-go billing is set up. It changes nothing.

- **"Your account cannot read costs in resource group …"**: ask the subscription's Owner for Cost Management Reader (or Reader) on that subscription or resource group: Azure portal > **Subscriptions** > the subscription > **Access control (IAM)**.
- **"Perception is on in this tenant, but its pay-as-you-go billing is in a subscription your account cannot read"**: same fix, in the subscription that holds the billing.
- **"Perception pay-as-you-go is not on in any subscription your account can read"**: Perception's billing is not set up, so it has no Azure cost here.
- **No Perception charge yet**: Cost Management data is usually 8 to 24 hours behind, and Perception bills per agent run.

The **Cost & usage** page in the Defender portal reads costs at the billing account. On Microsoft internal subscriptions it shows "Requests made at the billing account scope are not supported for MS Internal accounts"; that message is expected there. The app reads the cost at the resource group instead, and **Open Cost analysis** opens the same view in the Azure portal.

## If the app does not start

**On a Mac, "damaged" or "cannot be opened":** this is required once after every download, because the app is not signed with an Apple Developer ID. Choose **Cancel** (not Move to Trash), make sure the app is in **Applications** (drag it there from the .dmg first), then run in Terminal:

```
xattr -cr "/Applications/Microsoft ME7 Lab Hydrator.app"
```

![Two steps on a Mac: drag Microsoft ME7 Lab Hydrator onto Applications in the disk image window, then in Terminal run xattr -cr "/Applications/Microsoft ME7 Lab Hydrator.app"](img/mac-first-run.png)

If the app is in Applications in your home folder, use `~/Applications/"Microsoft ME7 Lab Hydrator.app"` as the path. Nothing is printed when it works: the next prompt simply appears. Or open it once and choose **System Settings > Privacy & Security > Open Anyway**. "xattr: No such file" means the app is not in Applications yet.

The Windows installer writes each run to `install.log` (the processor, WebView2, what it did and how it ended) and what it found and installed for PowerShell (PowerShell 7, the Microsoft Graph and Exchange Online modules) to `prerequisites.log`, both in the log folder (`%LOCALAPPDATA%\ME7LabHydrator\logs`). If the app's window does not open after an install, `install.log` says whether WebView2 was added; install **Microsoft Edge WebView2 Runtime** from Company Portal, ask IT, or run Microsoft's installer from https://go.microsoft.com/fwlink/p/?LinkId=2124703. In the app, **Check this computer** on the **Readiness** page opens **Get this computer ready**, which checks the same items plus the network (Microsoft sign-in, Graph, Azure, the PowerShell Gallery, GitHub) and fixes what is missing; each result also goes to `logs/computer.jsonl`. `cli prereqs --check-only` reports the same without installing anything. **Save diagnostics** in that window zips these logs, with no lab needed.

**On a company-managed Mac**, a policy may block apps that Apple has not notarized, so neither the Terminal line nor **Open Anyway** helps. Ask IT whether they can allow the app (bundle ID `com.me7labs.hydrator`; each release's `SHA256SUMS` checks the download), or use a Mac without that policy.

**The command line on a Mac**: the [command line page](cli.md) shows a short `me7lab` function for it that works wherever the app is installed (Applications, or Applications in your home folder).

## Updates

With **Install updates automatically** on (the default), the app checks for a newer published version and for notices each time it starts and installs it when no lab run is going on; with it off, the app does not check at start. Every check, skip and install is a line in `updates.jsonl` in the log folder (`cli log --lab updates`). If an update fails, the line on **App settings** says why. An update whose installer started but did not finish is not installed by itself again: choose **Check for updates** to try it, and later versions install by themselves as before. `cli update --check-only` shows which version is out, and the installer from the [latest release](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest) installs over the old one by hand. To stay on a version, untick **Install updates automatically** (or `cli update --auto off`).

**A damaged lab record.** The app copies the lab journal (`journal.db`) at the start and the end of each run and keeps the newest five copies in `backups` in the data folder. When the journal is damaged, the app asks at its start whether to restore the newest good copy; `cli restore-record --yes` does the same. The damaged file stays in the folder as `journal-damaged-<time>.db`. What the lab changed after that copy is not in it: choose **Continue hydrating**, and the app checks what exists. **"written by a newer version of the app"** means this version is older than the one that last used the record: install the latest version.

**"Microsoft is limiting requests and asks the app to wait until …"**: Microsoft asked for more than the 10 minutes the app waits for one request. Run it again after the time shown.

If the lab journal or the network client cannot start, the app shows a message box with the cause and the journal's path, and writes it to `startup-error.txt` in the log folder. The command line prints `ERROR` and exits with 1. If the app crashes, `crash.log` in the log folder holds the time, the place in the code and the message, with secrets removed. Send it with the diagnostics.

## What has been tested

Every release passes the engine tests (each step against scripted Microsoft answers, including refusals, throttling and half-finished runs) and the window tests. A separate update test (the `update-test.yml` workflow) installs an older release on Windows x64, Windows ARM64 and an Apple-silicon Mac and checks that the app updates itself and restarts. The release workflow also installs and starts each new build on clean Windows x64, Windows ARM64 and Mac machines before it is published (left out only for small fixes), and a test checks every name the lab makes against the naming rule of its Microsoft service.

Full lab runs are made live from Windows on ARM against an internal Microsoft demo tenant with strict Azure Policy, which already had its own Sentinel workspace, unified RBAC, Perception and Global Secure Access. Built and checked live there: every core step, Hydrate, **Continue hydrating**, **Save cost**, Dehydrate down to **Clean** and a rebuild from scratch, the sample agent answering in Microsoft 365 Copilot with the weather tool through Azure AI Gateway, Juice Shop on a custom host name with its certificate kept across a Dehydrate, the Perception scenario within that tenant's Azure Policy, and its signals reaching Defender and Perception's Triage Agent. From 1.0.33 to 1.0.42 (December 2026): the second Juice Shop behind Azure Front Door's WAF with its certificate; Active Directory and Defender for Identity in a tenant whose Microsoft Graph refuses the sensor API (sensor activated in the portal, then seen through its activity) with all seven identity signals; **Remove Active Directory** leaving the rest of the lab as it was; a full Dehydrate that also undid the tenant-wide changes and removed both Juice Shop homes; and a new lab with a date-and-time id built from scratch with every option. From 1.0.43 to 1.0.75 (December 2026): Defender EASM, DVWA and WebGoat, and the Defender hunting queries checked against the lab's own records; the newest lab, with every option on, has all 62 steps done.

Not yet run live: a full lab from a Mac or from Windows x64, Perception's setup wizard in a tenant without Perception, and connecting the lab workspace as the primary Sentinel workspace. Report anything that does not work with diagnostics attached.

