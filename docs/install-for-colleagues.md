# Microsoft ME7 Lab Hydrator: install and first run

> [!IMPORTANT]
> **ATTENTION: you need all three of these before you start.**
> - **A Microsoft Diamond tenant or a CDX tenant**, where you are Global Administrator. Never use a production tenant: the app changes tenant-wide settings.
> - **An Azure subscription in that same tenant**, where you are Owner. The lab's desktop, logs and AI resources run there, at about US$83 a month while the lab is up, or about US$480 with the lab options a new lab starts with.
> - **Free Microsoft 365 E7 licenses in that tenant.** The app assigns them to the lab's users. It never buys licenses. When too few are free, it can borrow them from the tenant's sample users you confirm and give them back on Dehydrate (see [Not enough free licenses](guide.md#not-enough-free-licenses)).

You don't need any developer tools. You also need a Windows 10 or 11 PC (Intel, AMD or ARM; one installer covers them all), or a Mac with Apple silicon.

## Download

These links always give the newest version:

- **Windows** (Intel, AMD or ARM; it picks the right version for your PC): https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/ME7-Lab-Hydrator-windows-setup.exe
- **Mac with Apple silicon**: https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/ME7-Lab-Hydrator-macos-apple-silicon.dmg

Release notes and checksums: https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest.

Your computer warns you before it runs the file, because the installers are not code-signed. That is expected, and it happens once: the app updates itself after that. Go on with [Windows](#first-run-on-windows) or [Mac](#on-a-mac).

## First run on Windows

Edge asks first, when the download ends. Windows asks once more, when you open the file. Four clicks get you past both:

![Four steps past the Windows warnings: in Edge's downloads choose the three dots, then Keep; open the arrow next to Delete and choose Keep anyway; in Windows protected your PC choose More info; then choose Run anyway](img/windows-first-run.png)

1. In Edge's downloads, point at the file and choose **…** (More actions), then **Keep**. If the list is closed, press Ctrl+J.
2. In **Make sure you trust ME7-Lab-Hydrator-windows-setup.exe before you open it**, open the arrow next to **Delete** and choose **Keep anyway**.
3. Open the installer from the downloads list or your Downloads folder. When **Windows protected your PC** appears, choose **More info**.
4. Check that the app is **ME7-Lab-Hydrator-windows-setup.exe**, then choose **Run anyway**.

The warnings are in the language of Edge and Windows. The same pictures with the Korean and Japanese buttons are in the quick starts: [한국어](quick-start.ko.md#windows에-설치), [日本語](quick-start.ja.md#windows-へのインストール).

### If your screen looks different

| What you see | What to do |
| --- | --- |
| The download ends without a warning | Go on with step 3 |
| Edge shows **Show more** instead of the arrow next to **Delete** (older versions) | Choose **Show more**, then **Keep anyway** |
| You use Chrome, and it holds the download back | Press Ctrl+J. On the file, choose **Download suspicious file** or **Download unverified file**, whichever Chrome offers |
| **Windows protected your PC** has only the button **Don't run** | Choose the link **More info** in the text first; **Run anyway** appears after that |
| Nothing happens when you open the file, or you closed the warning | Right-click the file in your Downloads folder, choose **Properties**, tick **Unblock**, choose **OK**, and open it again |
| Still no **Keep anyway**, or no **Run anyway** after **More info** | A policy on this PC blocks unsigned downloads (SmartScreen set so that its warnings cannot be bypassed), and there is no way past it on that PC. Ask IT to allow the installer, or use another computer |
| Windows says Smart App Control blocked the app | Smart App Control has no exception for one app. Use another computer |
| Windows says it runs only apps from the Microsoft Store | The PC is in S mode. Use another computer, or switch out of S mode, which is free but cannot be undone (Settings, under Activation) |
| Windows asks **Do you want to allow this app to make changes to your device?** | This is for PowerShell 7 only, which is optional. **No** is fine |

### Check the download

To make sure the file is the one from the release, compare its checksum with the line for it in `SHA256SUMS` on the [release page](https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest). In PowerShell:

```
Get-FileHash "$HOME\Downloads\ME7-Lab-Hydrator-windows-setup.exe"
```

On a Mac, in Terminal: `shasum -a 256 ~/Downloads/ME7-Lab-Hydrator-macos-apple-silicon.dmg`.

### What the installer does

Click through the installer. Its first screen asks for a language: English, 한국어 (Korean) or 日本語 (Japanese). The installer's pages and the app's window use the one you pick; you can change the window's language later under **App settings** in the app's left menu. The installer installs the app for your user only, and nothing that is missing on the PC stops it part-way. Then it gets your PC ready, so you don't install anything else:
- The **Microsoft Edge WebView2** runtime, which draws the app's window, if your PC lacks it (rare on Windows 11). It is the only one the app needs. Microsoft's WebView2 installer comes inside the setup; if it cannot add the runtime, the last page says how to get it and does not start the app.
- **PowerShell 7** (optional), the latest long-term release, if it is missing or older than 7.2. Windows asks for administrator approval for this one step, once; if you decline, the app uses the Windows PowerShell that comes with Windows. The app uses PowerShell only to read the Purview settings itself.
- The **Microsoft Graph** and **Exchange Online** PowerShell modules, for your user only, if they are missing. They come from the package feed your PC is set up with: your organisation's own feed first when it has one, the public PowerShell Gallery otherwise. Both are optional, and the app works without them.

After copying the app, the installer shows **Getting your PC ready** with one row for each of these: a spinner while it works, then a tick or a cross with the reason. Each install is checked afterwards (PowerShell 7 must start, each module must load) and tried up to three times. **Try again** repeats what failed, **Open the log** shows the details, and you can always finish: after a minute **Next** works while the check carries on, and the app's **This computer** check picks up anything left. After 25 minutes the page stops waiting and says setup is still working in the background (an administrator prompt may be waiting behind another window); finish, and the app checks again when it starts.

The installer's details list what it found and did, and so do `install.log` and `prerequisites.log` in `%LOCALAPPDATA%\ME7LabHydrator\logs`. To skip these checks, run the installer with `/NOPREREQS`. Silent installs (`/S`) never show the administrator prompt: they add WebView2 when it is missing and the modules, never PowerShell 7. To check again later without reinstalling, run `& "$env:LOCALAPPDATA\Microsoft ME7 Lab Hydrator\me7lab.cmd" prereqs` in PowerShell (add `--check-only` to only look); it ends with `READY` or what is still missing. The modules are optional, so a blocked PowerShell Gallery still ends with `READY`.

Then start **Microsoft ME7 Lab Hydrator** from the Start menu.

## On a Mac

The Mac app is signed, but not by an Apple Developer ID, and it is not notarized by Apple. Your browser marks every file it downloads as "downloaded from the internet", and macOS blocks a marked app that Apple has not notarized. So the Terminal line in step 2 is required on every Mac, once per download. After that the app opens normally.

![On a Mac: drag Microsoft ME7 Lab Hydrator onto Applications, then in Terminal run xattr -cr "/Applications/Microsoft ME7 Lab Hydrator.app"; if macOS says the app is damaged, choose Cancel](img/mac-first-run.png)

1. Open the `.dmg` you downloaded. Its window shows the app on the left and the Applications folder on the right: drag the app onto **Applications**. If Applications still has **E7 Lab Hydrator**, the app's name before 1.0.62, quit it first and drag it to the Trash: your labs, settings and sign-ins move to the new app.
2. Open **Terminal** (Applications > Utilities) and run this one line:

   ```
   xattr -cr "/Applications/Microsoft ME7 Lab Hydrator.app"
   ```

   This removes the "downloaded from the internet" mark that makes macOS block the app. Nothing is printed when it works: the next prompt simply appears. If you see "No such file", the app is not in Applications yet: do step 1 first.
3. Open **Microsoft ME7 Lab Hydrator** from Applications.

**Or one Terminal line does all of it**, with no `xattr` step: it downloads the newest release, checks it against the release's `SHA256SUMS` and its signature, quits the app if it is open, and puts it in Applications, then opens it.

```
curl -fsSL https://raw.githubusercontent.com/patrick-shim/ME7-LAB-HYDRATOR/main/scripts/install-mac.sh | bash
```

On a standard (not administrator) account, both ways work best with the app in the **Applications folder in your home folder** (Finder > Go > Home; make a folder named Applications there if there is none): the one-line install puts it there by itself, and updates then install without a password. In /Applications on a standard account, each update asks for an administrator's name and password, and **This computer** says so. For the `xattr` line, use `~/Applications/"Microsoft ME7 Lab Hydrator.app"` as the path.

Without Terminal: open the app once, choose **Done** (or **Cancel**), then go to **System Settings > Privacy & Security**, scroll down to **"Microsoft ME7 Lab Hydrator" was blocked**, choose **Open Anyway** and confirm with your Mac password. (On macOS 14 and earlier, right-clicking the app and choosing **Open** also works.)

If macOS says the app **"is damaged and can't be opened"**, choose **Cancel**, not **Move to Trash**, and run the Terminal line in step 2. The app is not damaged: this is how macOS reports an app that Apple has not notarized.

**PowerShell 7.** Optional: the app uses it only to read the Purview settings itself, and without it you confirm that step in the portal. Tenant setup and the lab do not need it. To add it, open **Readiness > Check this computer** and choose **Fix everything**. The app downloads PowerShell 7 from Microsoft, checks that Microsoft signed it and Apple notarized it, and macOS asks for your password to install it (when your Mac account is not an administrator, for an administrator's name and password: your IT team can type them, or install PowerShell 7 from Self Service or Company Portal); then the app adds the two optional PowerShell modules for your user. Each step is tried up to three times, and a row that still fails has **Try again**. You can open the check any time from the **Readiness** page.

To do it yourself instead: `brew install powershell`, or the Apple silicon `.pkg` from https://aka.ms/powershell-release?tag=lts. The app finds PowerShell 7 in `/opt/homebrew/bin`, `/usr/local/bin` or `/usr/local/microsoft/powershell/7`, even when you start the app from the Dock. From Terminal: `me7lab prereqs` (the function below) runs the same check and fix, and ends with `READY` or says what is missing.

A Mac app that opens with no warning at all needs an Apple Developer ID certificate and Apple's notarization, which the project does not have yet. Until then, the Terminal line in step 2 is a must on every Mac, once per download (a new version downloaded from the internet needs it again). Updates the app installs itself are not downloaded by a browser, so macOS does not mark them and they should open without it.

The command line on a Mac: add this function to `~/.zshrc` once and open a new Terminal window. It finds the app in Applications in your home folder or in /Applications, also where an update could not change the app's name from E7 Lab Hydrator:

```
me7lab() { local app; for app in ~/Applications/"Microsoft ME7 Lab Hydrator.app" /Applications/"Microsoft ME7 Lab Hydrator.app" /Applications/"E7 Lab Hydrator.app"; do [ -d "$app" ] && break; done; "$app/Contents/MacOS/me7-lab-hydrator" cli "$@"; }
```

Then type `me7lab <command>`.

Logs and settings are in `~/Library/Application Support/ME7LabHydrator`.

**A company-managed Mac.** Your organisation may block apps that Apple has not notarized, and then neither the Terminal line nor **Open Anyway** helps, or Terminal itself may be blocked. Ask IT whether they can allow the app; they may ask for its bundle ID, `com.me7labs.hydrator`, and the release's `SHA256SUMS` to check the download. Otherwise use a Mac without that policy, or a Windows PC.

**Uninstall on a Mac.** Uninstalling never changes the tenant, so dehydrate a lab you no longer want first.

1. Quit the app.
2. In Terminal, forget the sign-ins kept on this computer: `me7lab forget-sign-ins` (the function above), or, if you have not added it: `"/Applications/Microsoft ME7 Lab Hydrator.app/Contents/MacOS/me7-lab-hydrator" cli forget-sign-ins`. When the app is in Applications in your home folder, start with `~/Applications/"Microsoft ME7 Lab Hydrator.app"/Contents/MacOS/me7-lab-hydrator` instead.
3. Drag **Microsoft ME7 Lab Hydrator** from Applications (or Applications in your home folder) to the Trash.
4. To remove its data too, delete `~/Library/Application Support/ME7LabHydrator`. It holds your labs' record of changes, which Dehydrate uses: keep it while a lab is still built, and a new install continues those labs. macOS keeps the window's web data under the app's ID in `~/Library/WebKit/com.me7labs.hydrator` and `~/Library/Caches/com.me7labs.hydrator`; delete those folders too if they are there.

## Updating and uninstalling

**You install once.** From then on the app updates itself: when it starts and no lab run is going on, it installs the newest published version and restarts, then shows what changed. It installs only an update signed with the project's update key, and a download that fails installs nothing. While the app stays open it retries a failed check a few times and looks again every 6 hours, and installs at the next start (or at once with **Check for updates**), never in the middle of your work. When it cannot update by itself, it offers **Download the newest version**. Your labs, sign-ins and logs stay as they are. To stay on a version, untick **Install updates automatically** under **App settings** (or `cli update --auto off`).

**Installing while a lab runs.** If a Hydrate, Dehydrate or cleanup is still working, in the window or the command line, the installer and the uninstaller say so and ask first: choose **No**, let the run finish, then run the setup again. A silent (`/S`) or passive (`/P`) install or uninstall stops instead and changes nothing. The installer then exits with code 5; the uninstaller does too only when started as `uninstall.exe /S _?=<install folder>`, because otherwise it hands over to a copy of itself and returns at once. Automatic updates never install during a run. A note left by a run that crashed is cleared without asking.

**Uninstalling.** Uninstall from **Settings > Apps**. Uninstalling never changes the tenant, so dehydrate a lab you no longer want first. If you choose to delete the app's data, the uninstaller first forgets the sign-ins kept on this computer, then asks before it deletes your labs: their record of changes is what Dehydrate uses, so keep them while a lab is still built, and a new install continues them. A silent or passive uninstall with `/DELETEAPPDATA` keeps the labs unless you also pass `/DELETELABS`.

## This computer

**Check this computer**, under **This computer** on the **Readiness** page, checks what the app needs on this computer: whether it reaches Microsoft's sign-in, Microsoft Graph and Azure Resource Manager (required), the PowerShell Gallery and GitHub (optional), and the optional PowerShell 7 and the Microsoft.Graph.Authentication and ExchangeOnlineManagement modules. **Fix everything** adds what is missing; on Windows, PowerShell 7 has its own **Install** button, because Windows asks for administrator approval. A network row counts only the service's own answer: when a proxy or firewall answers in its place, the row says so and names the address to ask IT to allow. When this computer gets its proxy from an auto-configuration (PAC) script, which the app cannot use, see [Support](support.md#a-proxy-auto-configuration-pac-script). The check opens by itself at start only when something required is missing.

## First run (about 10 minutes, plus waiting time for the VM)

The steps below name the app's buttons in English. In Korean or Japanese the window shows them translated; the quick start in [한국어](quick-start.ko.md) or [日本語](quick-start.ja.md) gives both.

1. **Labs**: type your lab tenant's domain, for example `contoso-lab.onmicrosoft.com`, and choose **Add lab**.
2. **Connect**: on a shared or work computer, first choose **Edge InPrivate window** under **Open sign-ins and portals in**, so every sign-in starts clean with the lab account. Then **Set up tenant**: a Microsoft sign-in opens in the browser you chose, and the progress shows in the app (no PowerShell window opens). Sign in as the lab tenant's Global Administrator and accept. Setup needs no PowerShell module, so it works even where your organisation blocks the PowerShell Gallery. This happens once per tenant.
3. **Sign in with Microsoft**, then pick your Azure subscription.
4. **Lab options**: a new lab starts with every option on except **DVWA** and **WebGoat**, two apps made to be broken into, and **New threat articles**, which starts Perception runs by itself. Turn off what you do not need, and check the time zone and the monthly budget. The page asks for no domain. For Perception's pen test of **OWASP Juice Shop**, the Hydrate page asks for a domain whose DNS you control: it is your own domain, and you add DNS records there (no domain is provided for you). The rest of the lab is built meanwhile. Without a domain, choose **Go on without a domain** there: it turns off the options that need one.
5. **Hydrate**: read the plan, then choose **Hydrate lab**. A step that needs you comes up at the top of the page and tells you exactly what to click in the Microsoft portal. Where Microsoft allows a read, the app checks the step by itself and marks it done when it sees the change: a run that is still going looks at it between its steps, so a long step can delay that, and the Hydrate page checks every 20 seconds once the run has ended. A run that is still going then builds the steps that wait for it; after the run has ended, choose **Continue hydrating**. You can also choose **Check now**, or **I've done it** where Microsoft offers no way to check.
6. **VM and users**: connect to the VM with the Windows App as **your own admin account** (Hydrate gives it VM admin sign-in, desktop access, Security Administrator and Sentinel Contributor), or get a Temporary Access Pass (valid 8 hours, or shorter if the tenant's pass policy says so) to sign in as a lab persona. Start or stop the VM there too.

When you're finished with the lab, use **Dehydrate**. It removes everything the app created and tells you about the few portal settings you undo yourself.

## If something goes wrong

- **Edge or Windows does not let you keep or run the installer**: see [If your screen looks different](#if-your-screen-looks-different).
- **The installer finished but the app does not open, or something on Getting your PC ready failed**: `install.log` and `prerequisites.log` in `%LOCALAPPDATA%\ME7LabHydrator\logs` say what happened. In the app, **Readiness** > **Check this computer** > **Save diagnostics** puts them in one zip to send, no lab needed.
- **A module shows a cross, or Windows Security says the PowerShell Gallery is blocked**: your organisation blocks the public Gallery. The app installs the modules from your organisation's own package feed when your PC has one (in PowerShell, `Get-PSRepository` lists it), so open **Readiness > Check this computer** and choose **Fix everything** again. If no feed is listed, ask IT for the approved source: the app never adds the PowerShell Gallery back to a PC where it was removed. The app works without the modules: tenant setup needs none, and the Purview step reads its settings directly.
- **The app says your organisation's PowerShell policy blocks its scripts**: only the optional Purview check is affected. Confirm the Purview step in the portal instead (the step lists what to turn on). Tenant setup and the lab do not use PowerShell.
- **A network row says a proxy or firewall answered instead of Microsoft**: something on this network put its own page in place of Microsoft's answer. Ask IT to allow the address the row names, then choose **Check again**.
- **A step shows Failed or Blocked**: open it to read why and fix it. For a Failed step, choose **Continue hydrating**. For a Blocked step, choose **Re-check** so the app sees the fix, then **Continue hydrating** if it is offered. Steps that are already done are skipped.
