# Command line

Everything the app window does has a command. Run them as:

```
"%LOCALAPPDATA%\E7 Lab Hydrator\e7-lab-hydrator.exe" cli <command> --lab <lab> [options]
```

In PowerShell, use `e7lab.cmd` next to it instead: it waits for the command to finish, so pipes (`| Out-String`), redirects (`> out.txt`), `$o = …` and `$LASTEXITCODE` work. PowerShell does not wait for the app itself, because it is a window program.

```
& "$env:LOCALAPPDATA\E7 Lab Hydrator\e7lab.cmd" <command> --lab <lab> [options]
```

Command Prompt reads `&` as the end of a command, also inside a value PowerShell passes on without quotes (a URL with a query, for example). For such a value, put `--%` after `e7lab.cmd` and the value in double quotes; PowerShell then passes the rest of the line as you typed it:

```
& "$env:LOCALAPPDATA\E7 Lab Hydrator\e7lab.cmd" --% get --url "https://graph.microsoft.com/v1.0/users?$select=id&$top=5" --lab <lab>
```

Output that goes to a pipe, a file or a PowerShell variable writes JSON with every non-English character as a `\u` escape (`\uc2dc` for 시), so it parses the same whatever the console's code page; `ConvertFrom-Json` turns the escapes back into the characters. In the console itself the characters show as they are.

On a Mac (in Terminal; output appears directly), add this function to `~/.zshrc` once, then open a new Terminal window. It finds the app in Applications in your home folder or in /Applications:

```
e7lab() { local app="$HOME/Applications/E7 Lab Hydrator.app"; [ -d "$app" ] || app="/Applications/E7 Lab Hydrator.app"; "$app/Contents/MacOS/e7-lab-hydrator" cli "$@"; }
```

Then type `e7lab <command> --lab <lab> [options]`.

In PowerShell the app returns at once (it is a window program); use the installed `e7lab.cmd` shown above to wait for it and see its output. In Command Prompt scripts, or when its output is piped or redirected, the app waits by itself.

## With the app open, or without it

- **App open:** the commands for the app's buttons (Set up this tenant again, Hydrate, Continue hydrating, Check now, I've done it, Do it for me, Access pass, Start the VM, Save cost, Dehydrate, Remove tenant setup, Leftovers, Save diagnostics) run **through the open window**, also `hydrate --only` and `retry --step`, which run just those steps there. You see them there as if clicked, and the terminal prints the lab's activity log while they work. "Do it for me" steps use the app's Defender window, where you sign in once per app session.
- **App closed:** the same commands run on their own in the terminal, with the sign-in the window keeps on this computer (or one saved by `cli sign-in --remember`). Only Do it for me (it needs the Defender window) and the session and readiness checks need the window, and say so. `check` and `confirm` run here too.
- **During a Hydrate:** a step the run has left to you (Your turn) takes Check now and I've done it at once, in the window and with `check` and `confirm` through it; the steps after it in the same run can then be built. Other commands wait until the run ends.
- `--local` runs a command in the terminal even while the app is open.
- Exit codes: 0 done or ready, 1 failed or stopped, 2 wrong command, option or step id (found before anything signs in), 3 waiting for you (also from a plain `hydrate` that leaves steps waiting, and from `check` or `portal` when the step is not confirmed yet: `Not confirmed yet: …`). Any other error of `portal`, such as a window that is not signed in or a step with no in-app action, exits 1.
- `help` (or `--help`, `-h`, `/?`) lists every command, on standard output (after a mistyped command, the list goes to standard error). `steps` lists the step ids that `--step` and `--only` take.

The app listens for these on this PC only (127.0.0.1), with a random key in a file only your Windows account can read. Cookies, tokens and the Defender session never leave the app.

## Every window action and its command

| Window | Command |
|---|---|
| Labs: the labs on this computer | `labs` |
| Language of the window (English, 한국어, 日本語) | `language` prints the saved choice (`system` until one is made: the window then follows the computer's language). `language --set en\|ko\|ja` saves it for the next time the window opens. The command line itself always answers in English |
| Connect: add a tenant | `add-lab --tenant <domain>` |
| Connect: set up this tenant / app ID | `setup` / `setup --id <app id>`. With the app open, `setup` runs in the window as Set up this tenant again: the window shows that it waits for a Global Administrator's sign-in in the browser, and its Cancel stops it. Without the window, Ctrl+C cancels it. |
| Sign in / sign out | `sign-in [--remember]` / `forget-sign-in` (signing out in the window forgets a remembered sign-in too; with the app open on that lab, `forget-sign-in` signs the window out as well). The window keeps its own sign-in the same way and resumes it at start, so a sign-in in the window also serves the command line. When the tenant's lab was made on another computer, `sign-in` continues it here and prints `CONTINUED …` and `LAB <id>`: use that `--lab` from then on (a remembered sign-in moves with it); `NOTE …` when this computer's own lab must be dehydrated first, or when the account is not an active Global Administrator or Privileged Role Administrator (activate the role in Privileged Identity Management, then sign in again). A sign-in already kept for the lab is replaced by the new one (`NOTE The sign-in kept on this computer … was replaced`); without `--remember` and with none kept, `NOTE This sign-in was not kept` says it ends with the command |
| Who is signed in | `session` |
| Browser for sign-ins: list / choose | `browser-profile` / `browser-profile --browser-profile <name>` where `<name>` is an Edge profile (name, folder or account), `inprivate` (a new Edge InPrivate window each time) or `default` (the system browser) |
| Subscription list / choose | `subscriptions` / `subscription --id <subscription>` |
| Readiness scan | `readiness`: with `--lab`, it also scans that lab's Azure subscription |
| Lab options (personas, license, VM, VM size, daily shutdown and time zone, budget, region, desktop, MCP server, AI agents on the VM, who the sample agent is published for, Perception scenarios, Juice Shop, Juice Shop behind Azure WAF, Active Directory and Defender for Identity) | `options [--personas a,b] [--license <sku>\|none] [--vm on\|off] [--vm-size <size>] [--shutdown HHMM] [--time-zone <Windows ID>] [--budget <usd>] [--region <name>] [--desktop single\|multi] [--mcp on\|off] [--agents on\|off] [--agent-share me\|org] [--scenarios on\|off] [--juice on\|off] [--juice-domain <your domain>\|none] [--juice-host <name>\|none] [--juice-token <token>\|none] [--juice-waf on\|off] [--juice-waf-host <name>\|none] [--juice-waf-tier standard\|premium] [--juice-waf-token <token>\|none] [--identity on\|off] [--borrow auto\|<id,id>\|none]`. `--identity on` builds the lab's own Active Directory domain watched by Defender for Identity (about US$288 a month). `--juice-waf on` adds a second Juice Shop behind Azure Front Door's WAF (needs `--juice on` and a domain; its host name defaults to Juice Shop's with `-waf`; tier Standard unless `--juice-waf-tier premium`). `--no-vm` is the same as `--vm off`. `--agent-share org` publishes the sample agent to everyone in the organization once you approve it in the Microsoft 365 admin center (step `agent-approval`); `me`, the default, publishes it only for you. `--borrow` confirms which sample users may lend their license when too few are free: `auto` takes the ones `licenses --lenders` marks `LEND` and prints them in a `NOTE`, `none` takes the confirmation back. `none` clears a Juice Shop field (`--juice-token none`): Windows PowerShell drops empty arguments, so an empty value cannot. A lab's first `options` starts from the window's defaults: shutdown at 19:00 in this computer's time zone (it asks for `--time-zone` when it cannot tell the zone) and, with the sign-in saved by `cli sign-in --remember`, the tenant's E7 license (else an E5 suite, else an Agent 365 add-on); `NOTE` lines say which license and shutdown it chose |
| License choices / persona list / step list | `licenses` / `personas` / `steps` |
| Not enough free licenses: who could lend one | `licenses --lenders` prints the plan as JSON, then `LICENSES <name>: <n> free, <n> lab user(s) still need one, <n> short`, a `LEND` (the users the lab would borrow from) or `COULD_LEND` line per sample user, and `CONFIRMED` or `NEXT options --borrow auto`. A `BLOCKED licenses:` line says when nobody can lend enough. `plan` and `hydrate` print `NEXT licenses --lenders …` under a blocked Licenses step |
| Time zones for the daily shutdown | `time-zones` (prints `ZONE <Windows ID> <label>`; needs no `--lab`) |
| Hydrate: Re-check, and the summary **What hydrating changes** | `plan` (after the plan, `CHANGES` lines count what the run adds and changes in the Microsoft 365 tenant and in the Azure subscription, what needs you, what cannot start yet, and that nothing there before the lab is deleted) |
| Hydrate lab / Continue hydrating | `hydrate --yes` (or `retry`). After a Dehydrate that removed the whole lab, it builds a new lab named for the date and time it starts and prints `NEW LAB <id>` first: use that `--lab` from then on (the old id still finds the lab) |
| Hydrate until it is ready (retries failures, summary at the end) | `hydrate --yes --until-ready` |
| Stop the run on this lab after the change under way (in the window or another terminal) | `stop` |
| One step only | `retry --step <step>` |
| Check now (only checks; exits non-zero while not visible) | `check --step <step>` |
| Juice Shop's DNS records (the list with Copy buttons on the Hydrate page) | `juice-dns [--waf] [--wait]`: prints one line per record: `FOUND`, `MISSING`, `WRONG`, `ADDRESSES`, `UNCHECKED` or `WAITING`, then the type, the name as most DNS providers want it, the value and what to do. Exits 0 when the required records are there, 3 when it is your turn; `--wait` checks every 20 seconds until they are there. `--waf` prints the records of Juice Shop behind Azure WAF (CNAME to Front Door, TXT `_dnsauth`, TXT `_msft-verify`) |
| Copy a query for Defender advanced hunting (shown on the steps you can watch there) | `queries [--step <step>]`: prints `QUERY <step>: <title>`, what it is for and the query, ready to paste into advanced hunting; needs no sign-in |
| I've done it (your word, on steps Microsoft offers no way to check) | `confirm --step <step>` |
| Do it for me | `portal --step <step>` |
| What runs now | `operation` |
| Lab overview | `status` |
| Permissions the lab app lacks | `permissions`: lists permissions added in later versions that this tenant's lab app was set up without (`MISSING ...`), or `LAB APP PERMISSIONS OK`. Fix with `setup`. `dehydrate` first prints the ones it needs as `WARN` lines. |
| Access pass for a persona | `access-pass --alias <persona>` (shown once, never logged). Add `--copy` to copy it instead of showing it: it is cleared from the clipboard after a minute |
| Start the VM / Stop the VM / desktop ready? | `vm --action start` / `vm --action deallocate` / `vm-access` |
| Try the agent: ask the lab's sample agent something | `agent-chat --message "<text>" [--conversation <id>]`: prints a `TOOL` line for each tool the agent called and what it answered (`TOOL_FAILED` and why when a call failed), `PROBLEM` lines, `AGENT <name>: <answer>`, and `CONVERSATION <id>`: pass `--conversation <id>` with the next message to go on in the same conversation. Ask about the weather to see the weather tool called through Azure AI Gateway (MCP server lab option). Each message uses a fraction of a cent of model tokens. With the app open, it runs in the window with its sign-in |
| Perception scenarios: each of Perception's playbooks with what the lab gives it | `scenarios`: prints `SCENARIO` (the scenario's resource group and when the signals were last sent), once it is built a `RESOURCE <kind> <name> [<address>]` line for each resource it made (`web-server`, `identity`, `vault`, `storage`) and a `FINDING <STATE> <finding> [\| <why>]` line for each of its 12 findings (`PRESENT`: there for Defender for Cloud and Perception to find, followed by `  USED BY <playbooks>`; `FIXED`: fixed since it was built; `NOT SET UP`: the subscription's Azure Policy turned it off, with the reason), and a `PLAYBOOK <STATE> <name> (<what it asks for>) \| <value to paste> \| <what to pick>` line for each of the 13 playbooks, followed by `  AGENTS <the Perception agents it runs, each with its team>` (such as `Triage Agent (blue team)`); the state is `READY`, `WAITING`, `PARTLY` or `UNAVAILABLE`. The window shows the same as the tree **What this lab gives Perception**. When part of the last set of signals did not go, a `SIGNALS  NOT ALL SENT \| <what and why>` line comes after `SCENARIO`. Reads only what the app recorded: no sign-in needed |
| Perception scenarios > Send the signals again | `scenario-signals`: runs the step `scenario-signals` again: Defender for Endpoint's detection test on the lab VM (started if it is stopped; a new VM's test waits, up to 30 minutes, until Defender has heard from it for 10 minutes), Defender for Cloud's sample alerts and a harmless test phish mailed to your own mailbox (report it in Outlook with **Report** > **Report phishing**). Alerts appear in the Defender portal in about 10 minutes. When one of the three does not go, the step's message starts with `Partly sent.` and says why |
| Perception scenarios > Check the alerts | `scenario-alerts`: prints `SIGNAL_ALERTS set of <time>` and an `ALERTS <kind> <count> \| <what>` line for each kind the last set sent (`endpoint`, `cloud`, `phish`), with the newest alert's time, read from Defender advanced hunting since the set was sent. A `NOTE` follows while a kind has none yet: the endpoint test's alert comes in about 10 minutes, the reported phish's 10 to 30 minutes after you report it. Read only. With the app open, it reads with the window's sign-in |
| Perception scenarios > Reset the scenario | `scenario-reset`: deploys the scenario's resources again as at first, putting back what a playbook or a person fixed (open SSH port, HTTP and shared keys on the storage account, the vulnerable library on the web server, and so on). What the subscription's Azure Policy does not allow stays not set up. Adds nothing that costs more |
| Perception scenarios > Reset WAF | `waf-reset`: puts the WAF policy `e7labjuicewaf` of Juice Shop behind Azure WAF back as it started (Detection mode, no custom rules), removing the rules you or Perception's Web App Risk Reduction Agent added. Front Door and Juice Shop stay as they are. Needs the Juice Shop behind Azure WAF option |
| Perception scenarios > Active Directory and Defender for Identity | `identity`: prints the domain as JSON, then `IDENTITY` (the domain, its NetBIOS name, resource group, both servers and the monthly cost), `SERVERS`, `DOMAIN` and `SENSOR` with `DONE` or `WAITING`, `WEAK` (the weak spots set up), `SIGNALS` (when they were last sent, and `NOT ALL SENT` with what did not go) and two `HINT` lines (Recommended test mode, the honeytoken tag). Exits 0 once the sensor watches the domain, 3 while it waits (`Waiting for you on: <step>`), 1 when one of its steps failed or the option is off. Reads only what the app recorded: no sign-in needed |
| Perception scenarios > Active Directory > Send the signals again | `identity-signals`: runs the step `identity-signals` again from the member server as the lab employee: account enumeration, SAMR, LDAP and SMB reconnaissance, a DNS zone transfer attempt, one wrong password for each lab user and a sign-in attempt with the decoy account. Needs the option, and runs once Defender for Identity's sensor does |
| Perception scenarios > Active Directory > Set up the weak spots again | `identity-reset`: runs the step `identity-domain` again, which sets up the four weak spots again as at first. Needs the option |
| Perception cost this month | `perception-cost`: prints `PERCEPTION_COST state=on\|off\|out-of-view` and one sentence; when on, `PERCEPTION <amount> <currency> this month` with the other charges of the same resource group, a `PERCEPTION_LINE` or `LINE` per resource (biggest first), a `NOTE` that Cost Management is 8 to 24 hours behind, and `OPEN` with the resource group's Cost analysis page. Read only: it changes nothing of Perception's billing. With the app open, it reads with the window's sign-in |
| Save cost: preview / run | `billable` (or `cost`: what the lab costs now, a month) / `save-cost --yes [--keep-licenses]` |
| Dehydrate > Remove Active Directory: preview / run | `identity-remove` lists what it would remove (exit code 1, nothing changed) / `identity-remove --yes` deletes only the lab's Active Directory: resource group `rg-e7lab-<id>-identity` with the domain controller and member server, and Defender for Identity's record of the sensor. The rest of the lab stays. It turns the option off: `options --identity on`, then `hydrate`, builds a new domain. Same verdict lines as `save-cost` |
| Dehydrate: preview / run | `dehydrate-preview` / `dehydrate --yes` plus a choice for the tenant-wide changes: `--undo-tenant-wide <step,step>` (undo those, leave the rest), `--keep-all` or `--undo-all`. Without one it lists them and stops. Juice Shop's home is listed there too, as `juice-home`: `--undo-tenant-wide juice-home` (or `--undo-all`) removes it; otherwise it is kept for next time. A change named there that an earlier Dehydrate already undid gets a `NOTE` line, so the same command can run again. When it first finds grants this lab gave from another computer that `tenant-wide` has not listed yet, it lists them and stops too, so `--undo-all` or `--undo-tenant-wide` never removes one you have not seen: run it again. It ends with a check against Azure and Entra: `NOTHING BILLABLE LEFT`, or `STILL BILLING` and what. Then one verdict line: `CLEAN`, `CLEAN apart from N change(s) only you can undo in a Microsoft portal`, `NOT CONFIRMED CLEAN` after `COULD NOT CHECK` lines, `ALMOST CLEAN` after `STILL BEING DELETED` lines (Azure is still deleting; run it again in 15 minutes), or `NOT CLEAN` after the `NOT REMOVED` lines that say why. `LEFT AS IS` lines name what was found but is not the lab's to remove (a setting that no longer exists, a look-alike with the lab's name but not its marker, Perception billed outside the lab resource group). Your admin roles and subscription Owner are removed last, only by a run that removes everything else. |
| Dehydrate: the tenant-wide changes and what each affects | `tenant-wide` (with a remembered sign-in it first records the roles and permissions this lab gave from another computer, as the window does, so the list is the one `dehydrate --undo-all` acts on) |
| Other labs in this tenant: find / remove one | `other-labs` (prints `OTHER LAB <id>: what was seen`, or `NO OTHER LABS`) / `other-labs --remove-lab <id> --yes` (prints `REMOVED`, `NOT REMOVED` and `CLEAN` or `NOT CLEAN`) |
| Dehydrate could not check the grants this lab made on another computer, and you checked them in Entra yourself | `grants-checked` (the window's I've checked these): Dehydrate stops listing them |
| Remove tenant setup: can it be removed yet? / remove | `remove-setup --check-only` (prints `READY` or `NOT YET` and why; with the sign-in saved by `cli sign-in --remember` it also checks that nothing of the lab still bills) / `remove-setup --yes` (without `--yes` it is refused: it deletes the lab's app registration and forgets the lab on this computer), which with the app open runs in the window as its button, with the window's sign-in (without the window it needs the sign-in saved by `cli sign-in --remember`) (refused while anything of the lab is not removed, Perception pay-as-you-go is still on, or the last Dehydrate was not clean; tenant-wide changes you kept do not stop it) |
| Forget a lab on this computer (the tenant is not changed; refused only while the lab runs) | `forget-lab` (prints `FORGOTTEN <id>` and a `NOTE` with what stays in the tenant) |
| Forget the remembered sign-ins of every lab on this computer (the Windows uninstaller runs it when you delete the app's data) | `forget-sign-ins` (no `--lab`) |
| Save diagnostics | `diagnostics` |
| Find leftovers of the lab (objects with its name or tag that its record does not know) | `sweep` (lists only); `sweep --remove --yes` deletes those marked as the lab's and lists the rest for you to check |
| Open a Microsoft page | `open --url <https://…>` |
| Activity log | `log [--since 30m] [--follow]` |
| Updates: check for updates (installs at once when a newer version is out and no run is going on) | `update` (with the app open it installs there and the window restarts; without it, Windows downloads, checks the signature and starts the installer; on a Mac open the app) |
| Updates: is a newer version out? (installs nothing) | `update --check-only`: prints `UPDATE AVAILABLE <version>` or `UP TO DATE <version>` |
| Which version is installed (the window shows it at the bottom of the side bar) | `version`: prints `E7 Lab Hydrator <version>`, with no sign-in and no network |
| Updates: Install updates automatically | `update --auto on` / `update --auto off` |

Tests check this table against the window: a window action without a command, or a command missing from this table, fails the build.

The window's **Get this computer ready** check: `prereqs [--check-only] [--only <item>]` checks PowerShell 7, the Microsoft.Graph.Authentication and ExchangeOnlineManagement modules, and the way through to Microsoft sign-in, Microsoft Graph, Azure, the PowerShell Gallery and GitHub, and installs what is missing: the modules for your user and, on a Mac, PowerShell 7 (the app installs Microsoft's signed and notarized .pkg and macOS asks for your password). On Windows PowerShell 7 is optional and its install asks for administrator approval, so only `--only powershell` installs it, like the row's **Install** button. A network row counts only the service's own answer: a proxy's or firewall's page in its place fails the row, with the address to ask IT to allow. Each item is tried up to three times. It prints an `ITEM` line per change and ends with `READY` or `NOT READY` and what is missing; `--check-only` installs nothing; `--only <item>` (for example `--only module:ExchangeOnlineManagement` or `--only net:graph`) redoes one row, like its **Try again** or **Install** button. `--skip-powershell` runs only the module script, as a silent Windows install does. It needs no `--lab`. PowerShell 7 is installed only when it is missing or older than 7.2. The PowerShell Gallery is never added back to a PC where it was removed. On a Mac, installing PowerShell 7 needs an administrator account, and the command says so on a standard one. When the organisation's PowerShell policy blocks the app's scripts, the command says so instead of reporting a missing module.

`update` needs no `--lab` either. Every check and install is logged to `logs/updates.jsonl` (`log --lab updates`). Automatic updates are on by default; `update --auto off` turns them off until you turn them on again.

## A full run from the terminal

```
cli hydrate --lab <lab> --yes --until-ready
```

It runs every step. A step that needs you (a portal sign-in, a cost to agree to in the portal, a missing role or license) does not stop the rest: steps that do not depend on it go on. Failed steps are retried twice, after 30 and 90 seconds; steps that need you are not retried, because trying again changes nothing until you act. It ends with:

- `READY Your lab is ready.`, or
- `YOUR TURN <step>: <what to do>` for each step that waits on you,
- `BLOCKED <step>: <why>` for each step blocked by something only you can fix (a missing role or license), and
- `FAILED <step>: <why>` for each step that still fails.

Each of these lines appears once, at the end. With `--only` or `retry --step` it sums up only those steps and ends with `DONE <steps>` instead of `READY`, because the rest of the lab is not checked. Steps that wait on you or are blocked, with nothing failed, end with exit code 3. When the first step, the pre-flight, finds something only you can fix (your account is not an active Global Administrator, the subscription is switched off, or you may not give roles on it), the run stops before any change with `Hydrate does not go on until this is fixed`, the reason and what to do, is not retried, and ends with exit code 3. A plain `hydrate` prints `WAITING_FOR_USER` with the steps that wait on you and a `BLOCKED` line for each blocked step, of that run only (`--only` and `retry --step` name just their steps), in the window or here, and ends with the same `SUMMARY` line.

Without `--yes` it lists the monthly cost it would start and stops, as the window asks before it starts billing.

## Output

Lines start with what they are:

- Progress: `APP`, `LOG`, `STEP`, `RUN`, `RETRY`, `SWEEP`, `UNDO`, `NOTE`, `WARN`, `SETUP`, `INSTALLING`, `STOPPING`.
- Hydrate and readiness: `SUMMARY`, `YOUR TURN`, `BLOCKED`, `WAITING_FOR_USER`, `FAILED`, `DONE`, `READY`, `MISSING`, `PREREQS`, `ITEM`, `COST`, `LAB APP PERMISSIONS`.
- Dehydrate and cleanup: `TENANT-WIDE` (a change you choose to undo or leave, each followed by `UNDO WOULD REMOVE` lines), `REMOVED`, `NOT REMOVED`, `STILL BEING DELETED` (Azure is still at a delete: nothing failed, but a command that removes ends with `ALMOST CLEAN` and exit code 1 until a run 15 minutes later confirms it gone; `sweep` alone, which only looks, lists it the same way and never says to remove it), `KEPT`, `STILL BILLING`, `KEPT BILLING` (the persona licenses you chose to keep still cost money), `NOTHING BILLABLE LEFT`, `COULD NOT CHECK` (also each place Dehydrate could not search), `LEFTOVER`, `LEFT`, `NONE FOUND`, `OTHER LAB`, `NO OTHER`.
- The verdict, last: `CLEAN`, `CLEAN apart from …` (portal-only changes, changes kept on purpose), `ALMOST CLEAN` (Azure is still deleting something), `NOT CONFIRMED CLEAN` (the bill, a place that may hold the lab's objects, or a grant made on another computer could not be checked) or `NOT CLEAN`.
- Other: `COPIED` and `CLEARED` (access pass), `FORGOTTEN`, `LAB`, `CONFIRMED`, `AUTO UPDATE`, `UP TO DATE`, `ERROR`.

Results are printed as JSON. The exit code is 0 only when the command did what it was asked.
