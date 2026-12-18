# E7 Lab Hydrator: install and first run

> [!IMPORTANT]
> **ATTENTION: you need all three of these before you start.**
> - **A Microsoft Diamond tenant or a CDX tenant**, where you are Global Administrator. Never use a production tenant: the app changes tenant-wide settings.
> - **An Azure subscription in that same tenant**, where you are Owner. The lab's desktop, logs and AI resources run there, at about US$83 a month while the lab is up.
> - **Free Microsoft 365 E7 licenses in that tenant.** The app assigns them to the lab's users. It never buys licenses. When too few are free, it can borrow them from the tenant's sample users you confirm and give them back on Dehydrate (see the README, *Not enough free licenses*).

You don't need any developer tools. You also need a Windows 10 or 11 PC (Intel, AMD or ARM; one installer covers them all), or a Mac with Apple silicon.

## Install

1. Download the installer for your PC. These links always give the newest version:
   - Windows (Intel, AMD or ARM; it picks the right version for your PC): https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-windows-setup.exe
   - Mac with Apple silicon: https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-macos-apple-silicon.dmg

   Release notes and checksums: https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest. Run the file you downloaded.
2. Edge and Windows each warn about the download once, because the installer is not code-signed yet (signing through SignPath Foundation is on its way). Follow [First run on Windows](#first-run-on-windows) below: **Keep → Keep anyway** in Edge, then **More info → Run anyway** in Windows. **On a Mac, follow [On a Mac](#on-a-mac) below instead.**
3. Click through the installer. It installs the app for your user only. It also gets everything tenant setup needs, so you don't install anything else:
   - **PowerShell 7**, the latest long-term release, if it is missing or older than 7.2. Windows asks for administrator approval for this one step; if you decline, the app uses the Windows PowerShell that comes with Windows.
   - The **Microsoft Graph** and **Exchange Online** PowerShell modules, for your user only, if they are missing. They come from the package feed your PC is set up with: your organisation's own feed first when it has one, the public PowerShell Gallery otherwise. Both are optional, and the app works without them.
   - The Microsoft Edge WebView2 runtime, if your PC lacks it (rare on Windows 11).

   After copying the app, the installer shows **Getting your PC ready** with one row for each of these: a spinner while it works, then a tick or a cross with the reason. Each install is checked afterwards (PowerShell 7 must start, each module must load) and tried up to three times. **Retry** tries again, **Open the log** shows the details, and you can always finish: the app's **This computer** check picks up anything left. After 25 minutes the page stops waiting and says setup is still working in the background (an administrator prompt may be waiting behind another window); finish, and the app checks again when it starts.

   The installer's details list what it found and did, and so does `prerequisites.log` in `%LOCALAPPDATA%\E7LabHydrator\logs`. To skip these checks, run the installer with `/NOPREREQS`. Silent installs (`/S`) never show the administrator prompt: they add the modules only. To check again later without reinstalling, run `& "$env:LOCALAPPDATA\E7 Lab Hydrator\e7lab.cmd" prereqs` in PowerShell (add `--check-only` to only look); it ends with `READY` or what is still missing. The modules are optional, so a blocked PowerShell Gallery still ends with `READY`.
4. Start **E7 Lab Hydrator** from the Start menu.

**You install once.** From then on the app updates itself: when it starts and no lab run is going on, it installs the newest published version (signed by the project) and restarts. A small progress window may show for a few seconds on Windows. To stay on a version, untick **Install updates automatically** in the sidebar.

**Installing while a lab runs.** If a Hydrate, Dehydrate or cleanup is still working, in the window or the command line, the installer and the uninstaller say so and ask first: choose **No**, let the run finish, then run the setup again. A silent (`/S`) or passive (`/P`) install or uninstall stops instead and changes nothing. The installer then exits with code 5; the uninstaller does too only when started as `uninstall.exe /S _?=<install folder>`, because otherwise it hands over to a copy of itself and returns at once. Automatic updates never install during a run. A note left by a run that crashed is cleared without asking.

**Uninstalling.** Uninstall from **Settings > Apps**. Uninstalling never changes the tenant, so dehydrate a lab you no longer want first. If you choose to delete the app's data, the uninstaller first forgets the sign-ins remembered for the command line, then asks before it deletes your labs: their record of changes is what Dehydrate uses, so keep them while a lab is still built, and a new install continues them. A silent or passive uninstall with `/DELETEAPPDATA` keeps the labs unless you also pass `/DELETELABS`.

## First run on Windows

Until the installer is code-signed, Edge and Windows each warn about it once. To get past both:

![Four steps to open the Windows installer: in Edge's downloads choose Keep, then Keep anyway; in Windows protected your PC choose More info, then Run anyway](img/install/windows-first-run.png)

1. In Edge's downloads, point at the file and choose **…** (More actions), then **Keep**.
2. In **Make sure you trust E7-Lab-Hydrator-windows-setup.exe before you open it**, open the arrow next to **Delete** and choose **Keep anyway**. Older versions of Edge show **Show more → Keep anyway** instead.
3. Open the installer. When **Windows protected your PC** appears, choose **More info**.
4. Check that the app is **E7-Lab-Hydrator-windows-setup.exe**, then choose **Run anyway**.

## On a Mac

The Mac app is signed, but not by an Apple Developer ID, and it is not notarized by Apple. Your browser marks every file it downloads as "downloaded from the internet", and macOS blocks a marked app that Apple has not notarized. So the Terminal line in step 2 is required on every Mac, once per download. After that the app opens normally.

![Two steps on a Mac: drag E7 Lab Hydrator onto Applications in the disk image window, then in Terminal run xattr -cr "/Applications/E7 Lab Hydrator.app"](img/install/mac-first-run.png)

1. Open the `.dmg` you downloaded. Its window shows the app on the left and the Applications folder on the right: drag the app onto **Applications**.
2. Open **Terminal** (Applications > Utilities) and run this one line:

   ```
   xattr -cr "/Applications/E7 Lab Hydrator.app"
   ```

   This removes the "downloaded from the internet" mark that makes macOS block the app. Nothing is printed when it works: the next prompt simply appears. If you see "No such file", the app is not in Applications yet: do step 1 first.
3. Open **E7 Lab Hydrator** from Applications.

Without Terminal: open the app once, choose **Done** (or **Cancel**), then go to **System Settings > Privacy & Security**, scroll down to **"E7 Lab Hydrator" was blocked**, choose **Open Anyway** and confirm with your Mac password. (On macOS 14 and earlier, right-clicking the app and choosing **Open** also works.)

If macOS says the app **"is damaged and can't be opened"**, choose **Cancel**, not **Move to Trash**, and run the Terminal line in step 2. Versions before 0.3.30 showed this message; the app is not damaged.

**PowerShell 7.** Optional: the app uses it only to read the Purview settings itself, and without it you confirm that step in the portal. Tenant setup and the lab do not need it. To add it, open **This computer** at the bottom of the sidebar and choose **Fix everything**. The app downloads PowerShell 7 from Microsoft, checks that Microsoft signed it and Apple notarized it, and macOS asks for your password to install it (your Mac account must be an administrator; if it is not, the app says so and your IT team installs PowerShell 7, for example from Self Service or Company Portal); then the app adds the two optional PowerShell modules for your user. Each step is tried up to three times, and a row that still fails has **Try again**. You can open the check any time from **This computer** at the bottom of the sidebar.

To do it yourself instead: `brew install --cask powershell`, or the Apple silicon `.pkg` from https://aka.ms/powershell-release?tag=lts. The app finds PowerShell 7 in `/opt/homebrew/bin`, `/usr/local/bin` or `/usr/local/microsoft/powershell/7`, even when you start the app from the Dock. From Terminal: `"/Applications/E7 Lab Hydrator.app/Contents/MacOS/e7-lab-hydrator" cli prereqs` runs the same check and fix, and ends with `READY` or says what is missing.

A Mac app that opens with no warning at all needs an Apple Developer ID certificate and Apple's notarization, which this pilot does not have yet. Until then, the Terminal line in step 2 is a must on every Mac, once per download (a new version downloaded from the internet needs it again). Updates the app installs itself (0.3.33 and later) are not downloaded by a browser, so macOS does not mark them and they should open without it.

The command line on a Mac: `"/Applications/E7 Lab Hydrator.app/Contents/MacOS/e7-lab-hydrator" cli <command>`. Logs and settings are in `~/Library/Application Support/E7LabHydrator`.


## First run (about 10 minutes, plus waiting time for the VM)

1. **Labs**: type your lab tenant's domain, for example `contoso-lab.onmicrosoft.com`, and choose **Add lab**.
2. **Connect**: on a shared or work computer, first choose **Edge InPrivate window** under **Open sign-ins and portals in**, so every sign-in starts clean with the lab account. Then **Set up tenant**: a Microsoft sign-in opens in the browser you chose, and the progress shows in the app (no PowerShell window opens). Sign in as the lab tenant's Global Administrator and accept. Setup needs no PowerShell module, so it works even where your organisation blocks the PowerShell Gallery. This happens once per tenant.
3. **Sign in with Microsoft**, then pick your Azure subscription.
4. **Lab options**: the defaults are fine. Check the time zone and the monthly budget. To try Perception's Web App Pen Test Agent, turn on **OWASP Juice Shop** and enter a domain whose DNS you control and a host name: it is your own domain, and you add three DNS records there when Hydrate asks (no domain is provided for you).
5. **Hydrate**: read the plan, then choose **Hydrate lab**. Steps marked **Your turn** pause and tell you exactly what to click in the Microsoft portal. Where Microsoft allows a read, the app checks every 20 seconds and marks the step done when it sees the change; then choose **Continue hydrating** to build the steps that wait for it. You can also choose **Check now**, or **I've done it** where Microsoft offers no way to check.
6. **Lab overview**: connect to the VM with the Windows App as **your own admin account** (Hydrate gives it VM admin sign-in, desktop access, Security Administrator and Sentinel Contributor), or get a Temporary Access Pass (valid 8 hours, or shorter if the tenant's pass policy says so) to sign in as a lab persona. Start or stop the VM there too.

When you're finished with the lab, use **Dehydrate**. It removes everything the app created and tells you about the few portal settings you undo yourself.

## If something goes wrong

- **Your PC blocks the installer** (company device policy): ask the person who shared it for a signed build.
- **A module shows a cross, or Windows Security says the PowerShell Gallery is blocked**: your organisation blocks the public Gallery. Since 1.0.2 the app installs the modules from your organisation's own package feed when your PC has one (in PowerShell, `Get-PSRepository` lists it), so open **This computer** and choose **Fix everything** again. If no feed is listed, ask IT for the approved source: the app never adds the PowerShell Gallery back to a PC where it was removed. The app works without the modules: tenant setup needs none, and the Purview step reads its settings directly.
- **The app says your organisation's PowerShell policy blocks its scripts**: only the optional Purview check is affected. Confirm the Purview step in the portal instead (the step lists what to turn on). Tenant setup and the lab do not use PowerShell.
- **A network row says a proxy or firewall answered instead of Microsoft**: something on this network put its own page in place of Microsoft's answer. Ask IT to allow the address the row names, then choose **Check again**.
- **A step shows Failed or Blocked**: open it to read why and fix it. For a Failed step, choose **Continue hydrating**. For a Blocked step, choose **Re-check** so the app sees the fix, then **Continue hydrating** if it is offered. Steps that are already done are skipped.
