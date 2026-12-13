# E7 Lab Hydrator: install and first run

You don't need any developer tools. You need:

- A Windows 10 or 11 PC (Intel/AMD or ARM; each has its own installer), or a Mac with Apple silicon.
- Your lab ("diamond") tenant, where you are Global Administrator.
- An Azure subscription in that same tenant, where you are Owner.

## Install

1. Download the installer for your PC. These links always give the newest version:
   - Windows, Intel or AMD: https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-windows-x64-setup.exe
   - Windows on ARM: https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-windows-arm64-setup.exe
   - Mac with Apple silicon: https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest/download/E7-Lab-Hydrator-macos-apple-silicon.dmg

   Release notes and checksums: https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/latest. Run the file you downloaded.
2. If Windows shows "Windows protected your PC", choose **More info → Run anyway**. The pilot build is not code-signed yet.
3. Click through the installer. It installs the app for your user only. It also gets everything tenant setup needs, so you don't install anything else:
   - **PowerShell 7**, the latest long-term release, if it is missing or older. Windows asks for administrator approval for this one step; if you decline, the app uses the Windows PowerShell that comes with Windows.
   - The **Microsoft Graph** and **Exchange Online** PowerShell modules, for your user only, if they are missing.
   - The Microsoft Edge WebView2 runtime, if your PC lacks it (rare on Windows 11).

   The installer's details list what it found and did, and so does `prerequisites.log` in `%LOCALAPPDATA%\E7LabHydrator\logs`. To skip these checks, run the installer with `/NOPREREQS`. Silent installs (`/S`) never show the administrator prompt: they add the modules only. To check again later without reinstalling, run `"%LOCALAPPDATA%\E7 Lab Hydrator\e7-lab-hydrator.exe" cli prereqs` (add `--check-only` to only look); it ends with `READY` or what is still missing.
4. Start **E7 Lab Hydrator** from the Start menu.

## First run (about 10 minutes, plus waiting time for the VM)

1. **Labs**: type your lab tenant's domain, for example `contoso-lab.onmicrosoft.com`, and choose **Add lab**.
2. **Connect → Set up tenant**: a PowerShell window and a Microsoft sign-in open. Sign in as the lab tenant's Global Administrator and accept. If the installer could not get the Microsoft Graph module, setup downloads it now. This happens once per tenant.
3. **Sign in with Microsoft**, then pick your Azure subscription.
4. **Lab options**: the defaults are fine. Check the time zone and the monthly budget.
5. **Hydrate**: read the plan, then choose **Hydrate lab**. Steps marked **Your turn** pause and tell you exactly what to click in the Microsoft portal. Come back and choose **Check now** (or **I've done it** where only you can confirm).
6. **Lab overview**: connect to the VM with the Windows App as **your own admin account** (Hydrate gives it VM admin sign-in, desktop access, Security Administrator and Sentinel Contributor), or get a Temporary Access Pass (valid 8 hours) to sign in as a lab persona. Start or stop the VM there too.

When you're finished with the lab, use **Dehydrate**. It removes everything the app created and tells you about the few portal settings you undo yourself.

## If something goes wrong

- **Your PC blocks the installer** (company device policy): ask the person who shared it for a signed build.
- **Tenant setup fails installing the module**: your network may block the PowerShell Gallery. Try another network, or run `Install-Module Microsoft.Graph.Authentication -Scope CurrentUser` yourself.
- **A step shows Failed or Blocked**: open it to read why. Fix it, then choose **Continue hydrating**. Steps that are already done are skipped.
