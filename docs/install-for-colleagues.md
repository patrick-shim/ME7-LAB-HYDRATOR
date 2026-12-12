# E7 Lab Hydrator: install and first run

You don't need any developer tools. You need:

- A Windows 10 or 11 PC (Intel/AMD, or ARM; ARM runs it through Windows' built-in emulation).
- Your lab ("diamond") tenant, where you are Global Administrator.
- An Azure subscription in that same tenant, where you are Owner.

## Install

1. Run **E7 Lab Hydrator_0.3.0_x64-setup.exe**.
2. If Windows shows "Windows protected your PC", choose **More info → Run anyway**. The pilot build is not code-signed yet.
3. Click through the installer. It installs for your user only, with no admin prompt. If your PC lacks the Microsoft Edge WebView2 runtime (rare on Windows 11), the installer fetches it.
4. Start **E7 Lab Hydrator** from the Start menu.

## First run (about 10 minutes, plus waiting time for the VM)

1. **Labs**: type your lab tenant's domain, for example `contoso-lab.onmicrosoft.com`, and choose **Add lab**.
2. **Connect → Set up tenant**: a PowerShell window and a Microsoft sign-in open. Sign in as the lab tenant's Global Administrator and accept. The first time, it also downloads a small Microsoft Graph module. This happens once per tenant.
3. **Sign in with Microsoft**, then pick your Azure subscription.
4. **Lab options**: the defaults are fine. Check the time zone and the monthly budget.
5. **Hydrate**: read the plan, then choose **Hydrate lab**. Steps marked **Guided** pause and tell you exactly what to click in the Microsoft portal. Come back and press the button on the step when done.
6. **Lab overview**: connect to the VM with the Windows App as **your own admin account** (Hydrate gives it VM admin sign-in, desktop access, Security Administrator and Sentinel Contributor), or get a one-time access pass to sign in as a lab persona. Start or stop the VM there too.

When you're finished with the lab, use **Dehydrate**. It removes everything the app created and tells you about the few portal settings you undo yourself.

## If something goes wrong

- **Your PC blocks the installer** (company device policy): ask the person who shared it for a signed build.
- **Tenant setup fails installing the module**: your network may block the PowerShell Gallery. Try another network, or run `Install-Module Microsoft.Graph.Authentication -Scope CurrentUser` yourself.
- **A step shows Failed or Blocked**: open it to read why. Fix it, then choose **Continue hydrating**. Steps that are already done are skipped.
