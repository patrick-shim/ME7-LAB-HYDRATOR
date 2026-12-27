import { describe, expect, it } from "vitest";
import english from "./en.json";
import ko from "./ko.json";
import ja from "./ja.json";
import { setCatalogForTests, txIn, type Catalog } from ".";

const en = english as { window: string[]; engine: string[] };

const placeholders = (text: string) => [...text.matchAll(/\{(\w+)\}/g)].map(m => m[1]).sort().join(",");

describe("translations", () => {
  it("list every English text the window can show (run node scripts/i18n-extract.mjs after changing text)", async () => {
    // Node's own module, loaded without its types (the window's code has none).
    const { execFileSync } = await import("node:child_process" as string);
    expect(() => execFileSync("node", ["scripts/i18n-extract.mjs", "--check"], { stdio: "pipe" })).not.toThrow();
  });

  for (const [name, catalog] of [["Korean", ko], ["Japanese", ja]] as [string, Catalog][]) {
    it(`${name} has every text, with the same placeholders, and nothing that is no longer used`, () => {
      const missing = [
        ...en.window.filter(text => !(text in catalog.window)).map(text => `window: ${text}`),
        ...en.engine.filter(text => !(text in catalog.engine)).map(text => `engine: ${text}`),
      ];
      expect(missing.slice(0, 20), `${missing.length} missing`).toEqual([]);
      const changed = [
        ...Object.entries(catalog.window).filter(([k, v]) => placeholders(k) !== placeholders(v)),
        ...Object.entries(catalog.engine).filter(([k, v]) => placeholders(k) !== placeholders(v)),
      ].map(([k]) => k);
      expect(changed).toEqual([]);
      const stale = [
        ...Object.keys(catalog.window).filter(k => !en.window.includes(k)),
        ...Object.keys(catalog.engine).filter(k => !en.engine.includes(k)),
      ];
      expect(stale).toEqual([]);
    });
  }

  it("list sentences that open with an acronym or the app's name, and no command-line row", () => {
    for (const text of [
      "EDR policy '{0}' is assigned to the lab VM.",
      "WAF policy {0} is back as it started: {1}.",
      "SSH (port 22) is open to the internet.",
      "OWASP Juice Shop {0} answers at {1}.",
      "{0} helpdesk {1} is listed; it can take up to an hour to appear.",
      "AI agents Defender found on the lab VM ({0}…)",
      "Microsoft ME7 Lab Hydrator is running from the disk image or a temporary copy, not from your Applications folder. It cannot update itself there, and it disappears when the disk image closes. Quit it (Command-Q), drag Microsoft ME7 Lab Hydrator onto Applications, run the Terminal line from the install guide, then open it from Applications.",
      "VM skipped by choice.",
      // Shown without an end mark: a readiness row's title and the lines of a step's plan.
      "GSA TLS inspection and agent traffic",
      "AI Gateway Tools User on it for {0} and you",
      "AI Gateway Tools User on '{0}' → {1}",
      "AI Gateway Tools User on '{0}' → the agent's Entra agent identity, once Foundry has made it",
      "AI Gateway tool server '{0}'",
    ]) {
      expect(en.engine, text).toContain(text);
    }
    // The command line's rows, names the app gives in the tenant, and codes stay out.
    const rows = en.engine.filter(text => /^(ALERTS|CHANGES|DOMAIN|HINT|IDENTITY|NOTE|PERCEPTION|RESET|SCENARIO|SENSOR|SERVER|SERVERS|SIGNALS|WAF {2,}|WEAK|WOULD|BROKEN) /.test(text) || / \| /.test(text) || /^[A-Z][A-Z0-9_]+ .*Managed by Microsoft ME7 Lab Hydrator\.$/.test(text));
    expect(rows).toEqual([]);
  });

  it("translate the text after a step's portal marker, which the window shows when a step waits for you", () => {
    setCatalogForTests("ko", ko as Catalog);
    setCatalogForTests("ja", ja as Catalog);
    // The engine keeps "NEEDS_PORTAL:" off what it shows; the guide itself is a template.
    const guide = "Microsoft Graph refuses Defender for Identity's sensor API in this tenant, although the lab app has the permission, so the app cannot activate the sensor itself. Activate it in the Defender portal: Settings > Identities > Sensors, the item \"Domain controller ready for activation\" (or the Activation tab), select e7dc-ccb502 and choose Activate (only e7dc-ccb502: a domain controller of an earlier lab can still be listed there after its Dehydrate, and is gone). Then choose Check now or Continue hydrating: the app sees that the sensor runs from the activity Defender for Identity records on e7dc-ccb502 (usually within an hour of activating).";
    expect(txIn("ko", guide)).toMatch(/^랩 앱에 권한이 있는데도 .*e7dc-ccb502을\(를\) 선택한 다음 .*1시간 이내\)\.$/);
    expect(txIn("ja", guide)).toMatch(/^ラボ アプリにアクセス許可があるにもかかわらず.*e7dc-ccb502 を選択し.*1 時間以内\)。$/);
  });

  // Messages the engine puts together from several sentences, as it writes
  // them. `keeps` is what stays as Microsoft or the server worded it.
  // `gone` is English that must not be left.
  const composed: { text: string; keeps?: string[]; gone?: string[] }[] = [
    // engine::preflight: a tenant that looks like a production one, then the answer.
    { text: "Hydrate asks you before it goes on in this tenant; this check changed nothing. This may be a production tenant. Its default domain is an organization's own (contoso.com). Its users are synced from an on-premises directory. It has 4200 people with a license. It has 3100 devices in Intune. Hydrate adds lab users, and it changes settings that reach everyone in the tenant. To go on in contoso.com, choose Hydrate lab and confirm (command line: options --lab-tenant contoso.com, then hydrate again). To use another tenant, choose Sign in again on Connect." },
    { text: "Ready: admin@contoso.com is an active Global Administrator; you chose to go on in contoso.com; subscription \"Lab sub\" is switched on; you can give roles on \"Lab sub\"." },
    {
      text: "The subscription has no quota left for this model in this region. Microsoft answered 400 (InsufficientQuota): This operation require 10 new capacity in quota Tokens Per Minute (thousands) - gpt-5.4-mini - GlobalStandard, which is bigger than the current available capacity 0. Ask for more quota for gpt-5.4-mini (Global Standard) for this subscription on the Foundry portal's Quota page, then choose Continue hydrating. The agent steps wait for this model; the rest of the lab does not.",
      keeps: ["This operation require 10 new capacity in quota Tokens Per Minute (thousands) - gpt-5.4-mini - GlobalStandard, which is bigger than the current available capacity 0."],
    },
    {
      text: "This region does not offer the model, or not as this kind of deployment. Microsoft answered 400 (DeploymentModelNotSupported): The model is not supported in this region. This subscription does not get gpt-5.4-mini as a Global Standard deployment in the region of the lab's Foundry resource. To use another region, Dehydrate this lab, choose the region in Lab options and hydrate again. The agent steps wait for this model; the rest of the lab does not.",
      keeps: ["The model is not supported in this region."],
    },
    {
      text: "VM deployment failed (AllocationFailed): No capacity. Azure has no capacity for Standard_D4ds_v5 in eastus2 right now. The app also tried Standard_D4s_v5. Try again later with Continue hydrating, or choose another size in Lab options (on the command line: options --vm-size <size>).",
      keeps: ["No capacity."],
      gone: ["VM deployment failed"],
    },
    { text: "VM deployment failed and Azure gave no reason. Open the lab resource group > Deployments > e7lab-session-host in the Azure portal to read it, then choose Continue hydrating.", gone: ["VM deployment failed"] },
    { text: "Azure refused the VM deployment (SkuNotAvailable). Azure has no capacity for Standard_D4s_v5 in eastus2 right now. Try again later with Continue hydrating, or choose another size in Lab options (on the command line: options --vm-size <size>)." },
    { text: "VM deployment failed (AllocationFailed): No capacity. Azure has no capacity for Standard_D4s_v5 in eastus2 right now. The lab VM already exists as that size and keeps it: try again later with Continue hydrating, or choose Save cost (it removes the VM), then Continue hydrating to build it as another size." },
    {
      text: "Azure had no room for any of the 1 server sizes the scenario tries in eastus2 right now. It said last: Allocation failed. We do not have sufficient capacity for the requested VM size in this region. Try again later with Continue hydrating, choose another region in Lab options, or turn Perception scenarios off.",
      keeps: ["Allocation failed. We do not have sufficient capacity for the requested VM size in this region."],
      gone: ["It said last"],
    },
    // The same message as a lab's record holds it from 1.0.43: in one piece, around what Azure said.
    {
      text: "Azure had no room for, or its policy refused, each of the 3 sizes e7dc-abc123 tries in eastus2. It said last: Allocation failed. We do not have sufficient capacity for the requested VM size in this region. Try again later with Continue hydrating, choose another region in Lab options, or turn Active Directory and Defender for Identity off.",
      keeps: ["Allocation failed. We do not have sufficient capacity for the requested VM size in this region."],
      gone: ["It said last", "Try again later"],
    },
    {
      text: "Azure had no room for any of the 3 server sizes the scenario tries in eastus2 right now. It said last: Allocation failed. We do not have sufficient capacity for the requested VM size in this region. Read more about improving likelihood of allocation success at http://aka.ms/allocation-guidance Try again later with Continue hydrating, choose another region in Lab options, or turn Perception scenarios off.",
      keeps: ["Allocation failed. We do not have sufficient capacity for the requested VM size in this region. Read more about improving likelihood of allocation success at http://aka.ms/allocation-guidance"],
      gone: ["It said last", "Try again later"],
    },
    { text: "Kept: you chose to leave it, and it still costs money. Perception pay-as-you-go billing on your Azure subscription: charges for use anywhere in the tenant. Remind me to turn it off: it stays on this list while pay-as-you-go is enabled." },
    { text: "Kept: you chose to leave it, and it still costs money. Front Door, its WAF policy and the agent's access stay, so the WAF host name keeps working and its certificate stays. Front Door bills its base fee while it stays (about US$35 a month for Standard, US$330 for Premium). To remove it, choose Dehydrate lab again and Remove." },
    { text: "Kept: you chose to leave it, and it still costs money. The access Perception's agents were given (the Recon Agent's read permissions and roles, Security Reader): taking it back stops those agents from working. You can undo it later from Dehydrate." },
    {
      text: "The sign-in was not finished, so nothing was removed. Microsoft said: AADSTS65004: User declined to consent to access the app. Choose Remove tenant setup and forget this lab again, and sign in with a Global Administrator of the lab tenant.",
      keeps: ["AADSTS65004: User declined to consent to access the app."],
    },
    // Remove tenant setup after a sign-in the network stopped: the network advice and the proxy hint stay.
    { text: "The sign-in could not be finished, so nothing was removed. Could not reach login.microsoftonline.com (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then choose Remove tenant setup and forget this lab again.", gone: ["could not be finished", "Could not reach", "Check the network"] },
    { text: "The sign-in could not be finished, so nothing was removed. Could not reach login.microsoftonline.com (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then choose Remove tenant setup and forget this lab again. This computer gets its proxy from an auto-configuration script (PAC), which the app cannot use: set the HTTPS_PROXY environment variable to the proxy's address (IT can tell you which), then restart the app.", gone: ["could not be finished", "Check the network", "This computer gets"] },
    { text: "The sign-in could not be finished, so nothing was removed. Microsoft's token endpoint returned an HTML page (field 'access_token'). Check the network connection (Wi-Fi, VPN or proxy), then choose Remove tenant setup and forget this lab again.", gone: ["could not be finished", "returned an HTML page", "Check the network"] },
    // The same removal after a sign-in that stopped on this computer.
    { text: "The sign-in could not be finished, so nothing was removed. The app could not open the local address the browser sign-in answers to: check the local firewall policy. Choose Remove tenant setup and forget this lab again.", gone: ["could not be finished", "could not open", "Choose Remove"] },
    { text: "The sign-in could not be finished, so nothing was removed. Microsoft answered the sign-in with a token the app cannot use. Choose Remove tenant setup and forget this lab again.", gone: ["could not be finished", "cannot use", "Choose Remove"] },
    // Save cost and the billing check on a license a group of the tenant gives a persona.
    { text: "Left as is: a group in the tenant gives this user the license. The lab did not assign it and Microsoft does not let it be taken from the user alone. It stays until the user leaves the group, or until Dehydrate deletes the user.", gone: ["Left as is", "The lab did not", "It stays until"] },
    { text: "Could not open your default browser, so nothing was removed. Check your default browser settings, then choose Remove tenant setup and forget this lab again." },
    { text: "Removing the tenant setup was cancelled before anything changed." },
    {
      text: "Web server vm-e7lab-abc123-web was not set up for the scenario. Ended on vm-e7lab-abc123-web with Failed (exit code 1): preparing the scenario's web server. It said: pip: no network. Choose Continue hydrating to try again.",
      keeps: ["pip: no network."],
    },
    { text: "lab-user1@contoso.onmicrosoft.com belongs to lab zzz999, which another computer made in this tenant. Two labs cannot share the personas, so this run built nothing more. Choose Sign in again on Connect (command line: sign-in): this computer then continues lab zzz999." },
    { text: "lab-user1@contoso.onmicrosoft.com belongs to lab zzz999, which another computer made in this tenant. Two labs cannot share the personas, so this run built nothing more. Lab abc123 on this computer already has Azure resources that cost money, so choose Dehydrate lab for it first; then choose Sign in again on Connect (command line: sign-in), and this computer continues lab zzz999." },
    ...["Azure", "Microsoft Foundry", "Microsoft Graph (write)"].map(name => ({
      text: `For ${name}, access was refused for this sign-in, and a browser sign-in cannot fix it: the lab app was removed or disabled, the account is disabled or not in this tenant, or Conditional Access blocks the sign-in. Microsoft said: AADSTS53003: Access has been blocked by Conditional Access policies. If the lab app was removed, choose Set up this tenant again on Connect; if Conditional Access blocks it, ask the tenant's admin to allow the app for your account.`,
      keeps: ["AADSTS53003: Access has been blocked by Conditional Access policies."],
    })),
    {
      text: "For Azure, access was refused for this sign-in. Choose Set up this tenant again on Connect, then Sign in again there. Microsoft said: AADSTS65001: The user or administrator has not consented to use the application.",
      keeps: ["AADSTS65001: The user or administrator has not consented to use the application."],
    },
    {
      text: "Microsoft did not finish the sign-in. Microsoft said: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication. Sign in again and finish the verification it asks for.",
      keeps: ["AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication."],
    },
    {
      text: "Microsoft refused the sign-in. Microsoft said: AADSTS700016: Application was not found in the directory. The lab app was removed or disabled, the account is disabled or not in this tenant, or Conditional Access blocks it: choose Set up this tenant again on Connect, or ask the tenant's admin to allow the app for your account.",
      keeps: ["AADSTS700016: Application was not found in the directory."],
    },
    {
      text: "Azure asks for a browser sign-in (extra verification, or the sign-in ended). Microsoft said: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication. Choose Refresh beside the subscription list and sign in when the browser opens.",
      keeps: ["AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication."],
      gone: ["Microsoft said"],
    },
    { text: "The download from GitHub failed 3 times. Could not connect. Check the network, VPN or proxy. To install it yourself: download the Apple silicon package (powershell-<version>-osx-arm64.pkg) from https://aka.ms/powershell-release?tag=lts and open it, or with Homebrew run: brew install powershell. Then choose Check again." },
    {
      text: "The macOS installer stopped: installer: Error - the package path specified was invalid. To install it yourself: download the Apple silicon package (powershell-<version>-osx-arm64.pkg) from https://aka.ms/powershell-release?tag=lts and open it, or with Homebrew run: brew install powershell. Then choose Check again.",
      keeps: ["installer: Error - the package path specified was invalid."],
      gone: ["The macOS installer stopped"],
    },
    { text: "The Perception scenario is not built: Hydrate has not built it yet, or Save cost removed it, so there is nothing to reset. Choose Continue hydrating on Hydrate (command line: hydrate): it shows the monthly cost first, then builds it." },
    // What holds the lab, as this window names it and as another window or the command line's lock does.
    { text: "Hydrating lab 20261221-2100 is running. Try this again when it ends.", gone: ["is running"] },
    { text: "Hydrating lab 20261221-2100 is running and has not left this step to you yet. When it shows Your turn, try again.", gone: ["is running"] },
    { text: "Hydrating lab 20261221-2100 (started 10:24) is already running on lab 20261221-2100 in another app window or command. Wait for it to finish, then try again.", gone: ["started", "already running"] },
    { text: "Dehydrating lab 20261221-2100 (started 10:24) is still running in another app window or on the command line. The update installs when it ends.", gone: ["started", "still running"] },
    { text: "Hydrating lab 20261221-2100 is running. Wait until it ends, then set up the tenant, or choose Stop first.", gone: ["is running", "Wait until"] },
    // A value written straight after a sentence's end is nothing here.
    { text: "Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again.", gone: ["could not be reached", "could not connect", "Check the network"] },
    { text: "Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again. This computer gets its proxy from an auto-configuration script (PAC), which the app cannot use: set the HTTPS_PROXY environment variable to the proxy's address (IT can tell you which), then restart the app.", gone: ["could not be reached", "Check the network", "gets its proxy"] },
    { text: "Not tried: the network or your sign-in was lost (Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again). They stay on the record: Dehydrate lab again once that is fixed, and it picks up from there.", gone: ["Not tried", "was lost", "could not be reached", "Check the network"] },
    { text: "Not tried: the network or your sign-in was lost (Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again). Remove leftovers again once that is fixed.", gone: ["Not tried", "was lost", "could not be reached"] },
    // A refused token whose answer had no code: the sentence around it is still the app's.
    { text: "Not tried: the network or your sign-in was lost (Microsoft refused the sign-in token for https://graph.microsoft.com, also a fresh one. If your sign-in expired or was revoked, choose Sign in again on Connect; if the lab app lacks a permission, choose Set up this tenant again there. Then run it again). They stay on the record: Dehydrate lab again once that is fixed, and it picks up from there.", gone: ["Not tried", "was lost"] },
    { text: "Not tried: the network or your sign-in was lost (Permission required: You were signed out. Sign in on Connect, then run it again). They stay on the record: Dehydrate lab again once that is fixed, and it picks up from there.", gone: ["Not tried", "was lost", "Permission required"] },
    // The log line of a cleanup that stopped for the same reason. The reason's bracket runs over two sentences: the first of them alone is not the whole line.
    ...["Dehydrate", "Save cost", "Remove Active Directory"].map(cleanup => ({
      text: `${cleanup} stopped: the network or your sign-in was lost (Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again).`,
      gone: ["stopped", "was lost", "could not be reached", "could not connect", "Check the network"],
    })),
    // The same line around a reason of three sentences: a refused token, and the proxy hint after the network advice.
    { text: "Dehydrate stopped: the network or your sign-in was lost (Microsoft refused the sign-in token for https://graph.microsoft.com, also a fresh one. If your sign-in expired or was revoked, choose Sign in again on Connect; if the lab app lacks a permission, choose Set up this tenant again there. Then run it again).", gone: ["stopped", "was lost", "refused the sign-in", "If your sign-in", "Then run"] },
    { text: "Save cost stopped: the network or your sign-in was lost (Microsoft could not be reached (timed out) at https://management.azure.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again. This computer gets its proxy from an auto-configuration script (PAC), which the app cannot use: set the HTTPS_PROXY environment variable to the proxy's address (IT can tell you which), then restart the app).", gone: ["stopped", "was lost", "could not be reached", "Check the network", "gets its proxy"] },
    // A lab resource group that could not be read: the app's sentence, then Microsoft's answer as a sentence of its own.
    ...["Microsoft answered 503: The service is unavailable.", "Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Save cost again."].map(why => ({
      text: `Active Directory resource group rg-e7lab-abc123-identity could not be read, so the app cannot tell whether this lab still has it. ${why}`,
      gone: ["could not be read", "cannot tell whether", "Microsoft answered", "is throttling"],
    })),
    // The billing check's log lines, one for each thing it says: a resource group named with its note, and Defender for Servers left on.
    { text: "Still costs money: Azure resource group (and everything in it) rg-e7lab-abc123", gone: ["Still costs", "and everything in it"] },
    {
      text: "Left on: you turned Defender for Servers on for the whole subscription when the lab's Active Directory servers needed it, and it bills every server in the subscription while it is on. If nothing else needs it, turn it off: Azure portal > Microsoft Defender for Cloud > Environment settings > the lab's subscription > Servers: Off.",
      gone: ["Left on", "you turned", "it bills every", "If nothing else"],
    },
    {
      text: "Microsoft asks you to sign in again for Azure (extra verification, or the sign-in ended). Microsoft said: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication to access 'https://management.core.windows.net/'. In the window, sign in again on Connect, then try again. On the command line, run cli sign-in --lab <id> --remember again.",
      keeps: ["AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication to access 'https://management.core.windows.net/'."],
      gone: ["asks you to sign in", "In the window", "On the command line"],
    },
    ...["Microsoft Graph", "Microsoft Graph (write)", "Microsoft Foundry", "Exchange Online"].map(name => ({
      text: `Permission required: Microsoft asks you to sign in again for ${name} (extra verification, or the sign-in ended). In the window, sign in again on Connect, then try again. On the command line, run cli sign-in --lab <id> --remember again.`,
      gone: ["Permission required", "asks you to sign in", "In the window", "On the command line"],
    })),
    {
      text: "A proxy or firewall answered instead of Microsoft's sign-in service while renewing Azure access. Microsoft's token endpoint returned an HTML page (field 'access_token'). Check the network connection (Wi-Fi, VPN or proxy), then run it again.",
      gone: ["A proxy or firewall", "token endpoint returned", "an HTML page", "Check the network"],
    },
    { text: "Microsoft sign-in could not be reached to renew access (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then run it again.", gone: ["could not be reached", "Check the network"] },
    { text: "Microsoft sign-in could not be reached to renew access (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then run it again. This computer gets its proxy from an auto-configuration script (PAC), which the app cannot use: set the HTTPS_PROXY environment variable to the proxy's address (IT can tell you which), then restart the app.", gone: ["could not be reached", "Check the network", "gets its proxy"] },
    { text: "Microsoft did not finish the sign-in. Could not reach login.microsoftonline.com (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then sign in again.", gone: ["did not finish", "Could not reach", "Check the network"] },
    { text: "Microsoft did not finish the sign-in. Could not reach login.microsoftonline.com (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then sign in again. This computer gets its proxy from an auto-configuration script (PAC), which the app cannot use: set the HTTPS_PROXY environment variable to the proxy's address (IT can tell you which), then restart the app.", gone: ["did not finish", "Check the network", "gets its proxy"] },
    { text: "Microsoft did not finish the sign-in. Choose Set up this tenant again on Connect, then sign in again.", gone: ["did not finish", "Choose Set up"] },
    // Deleting by hand: the way has a text of its own, without the sentence's stop.
    { text: "Microsoft refused to delete it: that needs a Global Administrator, Agent ID Administrator or Cloud Application Administrator role on your account. So delete it in the Entra admin center: Entra ID > Agents > Agent blueprints.", gone: ["refused to delete", "delete it in"] },
    {
      text: "Microsoft refused to delete it, though the lab app has the AppCatalog.ReadWrite.All permission: that needs a Global Administrator or Teams Administrator role on your account. So delete it in the Teams admin center: Teams apps > Manage apps > 'E7 Lab helpdesk 20261221-2100', the one whose app version is 1.0.3 (check it: the lab's apps share that name) > Actions > Delete.",
      gone: ["refused to delete", "delete it in", "the one whose"],
    },
    {
      text: "Microsoft refused to delete it: that needs the lab app's AppCatalog.ReadWrite.All permission and a Global Administrator or Teams Administrator role. On Connect, choose Set up this tenant again as a Global Administrator, then Continue hydrating; or delete it in the Teams admin center: Teams apps > Manage apps > 'E7 Lab helpdesk 20261221-2100', the one whose app version is 1.0.3 (check it: the lab's apps share that name) > Actions > Delete.",
      gone: ["refused to delete", "delete it in", "the one whose"],
    },
    {
      text: "Microsoft refused to delete it: that needs the lab app's AppCatalog.ReadWrite.All permission and a Global Administrator or Teams Administrator role. So delete it in the Teams admin center: Teams apps > Manage apps > 'E7 Lab helpdesk 20261221-2100', the one whose app version is 1.0.3 (check it: the lab's apps share that name) > Actions > Delete. With Set up this tenant again on Connect, the app deletes these itself from then on.",
      gone: ["refused to delete", "delete it in", "the one whose", "from then on"],
    },
    {
      text: "Microsoft did not delete it (Microsoft answered 500 (InternalServerError): The service is busy); delete it in the Entra admin center: Entra ID > Agents > Agent blueprints.",
      keeps: ["The service is busy"],
      gone: ["did not delete", "Microsoft answered", "delete it in"],
    },
    // Microsoft changed something, or answered in a way this version does not know.
    {
      text: "Microsoft no longer answers at the address this version of the app uses for this, so the app could not check it and changed nothing here. On App settings, choose Check for updates, then try again. Microsoft answered 404 (BadRequest): Resource not found for the segment 'networkAccess'.",
      keeps: ["Resource not found for the segment 'networkAccess'"],
      gone: ["no longer answers", "On App settings"],
    },
    { text: "Microsoft reports a state for Intune automatic enrollment that this version of the app does not know (filtered), so the app changed nothing here. On App settings, choose Check for updates, or look at it in the portal, then try again.", keeps: ["(filtered)"], gone: ["reports a state", "automatic enrollment", "On App settings"] },
    {
      text: "Microsoft asks you to sign in again for Azure (extra verification, or the sign-in ended). Microsoft asks for more verification for this, such as multifactor authentication (insufficient_claims). In the window, choose Refresh beside the subscription list on Connect and sign in, then try again. On the command line, run cli sign-in --lab <id> --remember again.",
      gone: ["asks you to sign in", "more verification", "In the window", "On the command line"],
    },
    {
      text: "Azure asks for multifactor authentication (MFA) for this change, and this sign-in did not use it. On Connect, choose Sign in again and finish the MFA check, then try again. If Microsoft does not ask for one, add an MFA method to your account first (your account page > Security info). Microsoft answered 403 (RequestDisallowedByAzure): Resource 'rg' was disallowed by Azure.",
      keeps: ["Resource 'rg' was disallowed by Azure."],
      gone: ["asks for multifactor", "On Connect", "If Microsoft does not"],
    },
    ...["Dehydrate lab again", "Remove leftovers again", "Remove lab 20261221-2100's objects again"].map(again => ({
      text: `Entra PIM took the request to remove this role, but the role is still active. Choose ${again} in a few minutes.`,
      gone: ["took the request", "in a few minutes"],
    })),
    { text: "Security Administrator for lab-secadmin@contoso.com: Entra PIM did not give this role (request status: Denied). See the request in the Entra admin center (Privileged Identity Management > Microsoft Entra roles > Pending requests), then choose Continue hydrating.", keeps: ["Denied"], gone: ["did not give", "See the request"] },
    // The lab VM, the scenario and the domain when Azure has no room or a policy refuses.
    { text: "The subscription's core quota in eastus2 is used up for Standard_D4as_v5 (the app chose it because Azure had no room for Standard_D4s_v5). Choose a smaller size in Lab options > VM size (on the command line: options --vm-size Standard_D2s_v5), free cores, or request more in the Azure portal (Quotas), then choose Continue hydrating.", gone: ["the app chose it", "core quota"] },
    {
      text: "VM deployment failed (AllocationFailed): No capacity. Azure has no capacity for Standard_D4s_v5 in eastus2 right now. The other sizes the app can try need more free cores than this subscription has in eastus2. Try again later with Continue hydrating, or free cores or request more in the Azure portal (Quotas).",
      keeps: ["No capacity."],
      gone: ["VM deployment failed", "The other sizes", "Try again later"],
    },
    {
      text: "Azure had no room for any of the 1 server sizes the scenario tries in eastus2 right now. Azure said last: Allocation failed. We do not have sufficient capacity for the requested VM size in this region. Try again later with Continue hydrating, choose another region in Lab options, or turn Perception scenarios off.",
      keeps: ["Allocation failed. We do not have sufficient capacity for the requested VM size in this region."],
      gone: ["had no room", "Azure said last", "Try again later"],
    },
    {
      text: "Azure had no room for any of the 1 server sizes the scenario tries in eastus2 right now. Azure said last: Azure has no room for this VM size in this region right now. Microsoft answered 400 (InvalidTemplateDeployment): The template deployment 'e7lab-scenario' is not valid according to the validation procedure. Details: SkuNotAvailable: The requested VM size for resource 'Following SKUs have failed for Capacity Restrictions: Standard_D2s_v3' is currently not available in location 'eastus2'. Please try another size or deploy to a different location or… Try again later with Continue hydrating, choose another region in Lab options, or turn Perception scenarios off.",
      keeps: [
        "The template deployment 'e7lab-scenario' is not valid according to the validation procedure.",
        "Details: SkuNotAvailable: The requested VM size for resource 'Following SKUs have failed for Capacity Restrictions: Standard_D2s_v3' is currently not available in location 'eastus2'. Please try another size or deploy to a different location or…",
      ],
      gone: ["had no room", "Azure said last", "has no room", "Try again later"],
    },
    {
      text: "An Azure Policy on this subscription refuses a resource of the lab's domain. An Azure Policy of this subscription does not allow it. Microsoft answered 400 (RequestDisallowedByPolicy): Resource 'nsg-e7lab-abc123-identity' was disallowed by policy 'Deny NSG rules'. Ask whoever manages the subscription's policies which one, or turn Active Directory and Defender for Identity off in Lab options.",
      keeps: ["Resource 'nsg-e7lab-abc123-identity' was disallowed by policy 'Deny NSG rules'."],
      gone: ["refuses a resource", "does not allow", "Ask whoever"],
    },
    { text: "The scenario's deployment failed. Choose Continue hydrating to try again.", gone: ["deployment failed", "Choose Continue"] },
    {
      text: "Web server vm-e7lab-abc123-web was not set up for the scenario. The set-up run said nothing the app could read (bash: line 3: jq: command not found). Choose Continue hydrating to try again.",
      keeps: ["bash: line 3: jq: command not found"],
      gone: ["was not set up", "said nothing", "Choose Continue"],
    },
    // The same failures as 1.0.43 stored them.
    {
      text: "The deployment of vm-e7lab-abc123-dc failed: The requested VM size is not available. Choose Continue hydrating to try again.",
      keeps: ["The requested VM size is not available."],
      gone: ["The deployment of", "Choose Continue"],
    },
    {
      text: "An Azure Policy on this subscription refuses a resource the scenario needs (RequestDisallowedByPolicy: Resource 'x' was disallowed by policy). Ask whoever manages the subscription's policies which one, or turn Perception scenarios off in Lab options.",
      keeps: ["RequestDisallowedByPolicy: Resource 'x' was disallowed by policy"],
      gone: ["refuses a resource", "Ask whoever"],
    },
    // A refused sign-in as 1.0.43 stored it, for each service's name, with and without Microsoft's reason.
    ...["Azure", "Microsoft Graph", "Microsoft Graph (write)", "Microsoft Foundry", "Exchange Online"].flatMap(name => [
      {
        text: `${name} access was refused for this sign-in, and a browser sign-in cannot fix it: the lab app was removed or disabled, the account is not in this tenant, or Conditional Access blocks the sign-in. Microsoft said: AADSTS53003: Access has been blocked by Conditional Access policies. If the lab app was removed, choose Set up this tenant again on Connect; if Conditional Access blocks it, ask the tenant's admin to allow the app for your account.`,
        keeps: ["AADSTS53003: Access has been blocked by Conditional Access policies."],
        gone: ["access was refused", "cannot fix it", "If the lab app"],
      },
      {
        text: `${name} access was refused for this sign-in, and a browser sign-in cannot fix it: the lab app was removed or disabled, the account is not in this tenant, or Conditional Access blocks the sign-in. If the lab app was removed, choose Set up this tenant again on Connect; if Conditional Access blocks it, ask the tenant's admin to allow the app for your account.`,
        gone: ["access was refused", "cannot fix it", "If the lab app"],
      },
      {
        text: `${name} access was refused for this sign-in. Choose Set up this tenant again on Connect, then Sign in again there. Microsoft said: AADSTS65001: The user or administrator has not consented to use the application.`,
        keeps: ["AADSTS65001: The user or administrator has not consented to use the application."],
        gone: ["access was refused", "Choose Set up"],
      },
    ]),
    // What still bills after a removal.
    { text: "Still costs money. Delete it with Remove leftovers under Leftovers below (command line: sweep --remove --yes), or Dehydrate again.", gone: ["Still costs money", "Delete it with"] },
    // Remove Active Directory names its own button in the advice after Microsoft's answer.
    { text: "Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Remove Active Directory again.", gone: ["is throttling", "Remove Active Directory again", "Continue hydrating"] },
    // The macOS installer's own words, as osascript gives them, with the way by hand after them.
    {
      text: "The macOS installer stopped: 0:146: execution error: installer: Package name is PowerShell - 7.6.2 installer: Installing at base path / installer: The install failed. (The Installer encountered an error that caused the installation to fail. Contact the software manufacturer for assistance. An unknown installation error occurred.) (1). To install it yourself: download the Apple silicon package (powershell-<version>-osx-arm64.pkg) from https://aka.ms/powershell-release?tag=lts and open it, or with Homebrew run: brew install powershell. Then choose Check again.",
      keeps: ["0:146: execution error: installer: Package name is PowerShell - 7.6.2 installer: Installing at base path / installer: The install failed. (The Installer encountered an error that caused the installation to fail. Contact the software manufacturer for assistance. An unknown installation error occurred.) (1)."],
      gone: ["The macOS installer stopped", "To install it yourself", "Then choose"],
    },
    {
      text: "The macOS installer stopped: The administrator user name or password was incorrect. To install it yourself: download the Apple silicon package (powershell-<version>-osx-arm64.pkg) from https://aka.ms/powershell-release?tag=lts and open it, or with Homebrew run: brew install powershell. Then choose Check again.",
      keeps: ["The administrator user name or password was incorrect."],
      gone: ["The macOS installer stopped", "To install it yourself", "Then choose"],
    },
    {
      text: "The macOS installer stopped: installer: The package could not be opened because it is damaged or… To install it yourself: download the Apple silicon package (powershell-<version>-osx-arm64.pkg) from https://aka.ms/powershell-release?tag=lts and open it, or with Homebrew run: brew install powershell. Then choose Check again.",
      keeps: ["installer: The package could not be opened because it is damaged or…"],
      gone: ["The macOS installer stopped", "To install it yourself", "Then choose"],
    },
    { text: "The macOS installer stopped without saying why. To install it yourself: download the Apple silicon package (powershell-<version>-osx-arm64.pkg) from https://aka.ms/powershell-release?tag=lts and open it, or with Homebrew run: brew install powershell. Then choose Check again.", gone: ["The macOS installer stopped", "To install it yourself", "Then choose"] },
    // Sentences that open with an acronym or the app's name.
    { text: "Version 1.0.44 is available. Microsoft ME7 Lab Hydrator is running from the disk image or a temporary copy, not from your Applications folder. It cannot update itself there, and it disappears when the disk image closes. Quit it (Command-Q), drag Microsoft ME7 Lab Hydrator onto Applications, run the Terminal line from the install guide, then open it from Applications.", gone: ["is available", "is running from", "It cannot update", "Quit it"] },
    { text: "EDR policy 'E7 Lab 20261221-2100 EDR onboarding' is assigned to the lab VM.", gone: ["is assigned to"] },
    { text: "WAF policy e7labjuicewaf is back as it started: Mode: Detection, custom rules: 0.", gone: ["is back as it started", "custom rules"] },
    { text: "SSH (port 22) is open to the internet.", gone: ["is open to"] },
    { text: "OWASP Juice Shop v17.1.1 answers at https://juice-20261221-2100.kindsea-1a2b3c4d.eastus2.azurecontainerapps.io. Found your Juice Shop home from earlier: Juice Shop is back at the same address, so your DNS records keep working.", gone: ["answers at", "Found your", "is back at"] },
    { text: "E7 Lab helpdesk 20261221-2100 is listed; it can take up to an hour to appear.", gone: ["is listed", "it can take"] },
    { text: "AI agents Defender found on the lab VM (vm-e7lab-2026…)", gone: ["found on the lab"] },
    // A run you stopped: before a step (its title too), before the first step, before a waiting step's next look.
    { text: "Stopped at your request before 'Create the lab security group'. Nothing was left half done; Continue hydrating picks up from here.", gone: ["Stopped at your request", "Create the lab security group", "Nothing was left"] },
    { text: "Stopped at your request before the first step. Nothing was left half done; Continue hydrating picks up from here.", gone: ["Stopped at your request", "the first step", "Nothing was left"] },
    { text: "Stopped at your request before the next check. Nothing was left half done; Continue hydrating picks up from here.", gone: ["Stopped at your request", "the next check", "Nothing was left"] },
    // Another computer took the lab over: the reason alone, as a step's row keeps it.
    {
      text: "Lab 20261221-2100 was run on the computer DESKTOP-B while this computer was asleep or offline, so this run stopped after the change under way: two computers must not work on the lab at once. Choose Continue hydrating here once the computer DESKTOP-B is done, to check what is there.",
      gone: ["was run on", "two computers", "Choose Continue", "the computer"],
    },
    {
      text: "Lab 20261221-2100 was run on another computer while this computer was asleep or offline, so this run stopped after the change under way: two computers must not work on the lab at once. Run Dehydrate here again once another computer is done; what was not removed yet stays on this computer's record.",
      gone: ["was run on", "another computer", "two computers", "Run Dehydrate"],
    },
    // Whom to ask for Owner of the subscription, as the readiness check words it.
    {
      text: "Ask a subscription Owner to add admin@contoso.com as Owner (Azure portal > Subscriptions > Visual Studio Enterprise > Access control (IAM) > Add role assignment > Owner), or choose another subscription on Connect, then choose Re-check.",
      gone: ["Ask a subscription Owner", "or choose another", "Re-check"],
    },
    // Why the sensor does not run yet, after the wait and after the step gave up.
    { text: "Waiting for Defender for Identity's sensor on ME7-DC01 to run (5 min so far, up to 75)… Defender for Identity does not offer ME7-DC01 for activation yet. It needs Windows Server's cumulative update of September 2026 or later: if the server is older, run Windows Update on it.", gone: ["Waiting for", "does not offer", "It needs Windows"] },
    { text: "Defender for Identity's sensor on ME7-DC01 is not running after 75 minutes. Check it in the Defender portal (Settings > Identities > Sensors), then choose Continue hydrating: the app picks up where it left off. Defender for Identity does not offer ME7-DC01 for activation yet. It needs Windows Server's cumulative update of September 2026 or later: if the server is older, run Windows Update on it.", gone: ["is not running", "picks up", "does not offer", "It needs Windows"] },
    // Roles held only for a while.
    { text: "All persona roles are active. Only activated for a while, each ends at the time shown: Security Administrator → user1@contoso.com (2026-12-26 18:00 UTC). Continue hydrating assigns them again after that.", gone: ["All persona", "Only activated", "after that"] },
    { text: "You hold every role the lab needs: Security Administrator (already held), Billing Administrator (already held); Owner on the subscription. Only activated for a while, each ends at the time shown: Security Administrator (2026-12-26 18:00 UTC); Billing Administrator (2026-12-26 19:00 UTC).", gone: ["You hold", "Only activated", "already held"] },
    // A result that is a list, closed before the word for checking it.
    {
      text: "Billing Administrator: already held; Security Administrator: assigned for 30 days; AI Administrator: not offered in this tenant; Owner on the subscription: assigned. Verifying…",
      gone: ["already held", "assigned for", "not offered", "Owner on the subscription", "Verifying"],
    },
    { text: "Billing Administrator: already held; Owner on the subscription: already held. Verifying…", gone: ["already held", "Owner on the subscription", "Verifying"] },
    { text: "Granted 12 role assignment(s) for 30 days. Not available in this tenant: AI Administrator. Verifying…", gone: ["Granted", "Not available", "Verifying"] },
    {
      text: "Granted 12 role assignment(s). This tenant's PIM policy allows active assignments of at most 15 days, so some roles end after 15 days: choose Continue hydrating then to renew them. Verifying…",
      gone: ["Granted", "PIM policy allows", "15 days", "Verifying"],
    },
    // Grants a cleanup could not check from another computer: what each is, Microsoft's answer, then the advice.
    {
      text: "Could not check the lab subscription's role assignments. Microsoft answered 503: The service is unavailable. Look in Entra for admin roles the lab gave (Security Administrator, AI Administrator and the other lab roles, given with a note that starts with the lab's name) and for the permissions of Perception's agents, and remove those you do not want. Then choose I've checked these, so Dehydrate stops asking. Or Dehydrate again from the computer that ran the lab.",
      keeps: ["The service is unavailable."],
      gone: ["Could not check", "Microsoft answered", "Look in Entra", "Then choose", "Or Dehydrate"],
    },
    {
      text: "Could not check the lab subscription's role assignments. Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Dehydrate lab again. Could not check a directory role of the admin who ran the lab. Microsoft could not be reached (timed out) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again. Could not check Security Administrator for Megan Bowen: Microsoft no longer keeps the request that gave it, so it cannot be told apart from one someone else gave. Remove it in Entra if you do not need it. Could not check the permissions of Perception's Recon Agent. Microsoft refused this (403): Insufficient privileges to complete the operation. Your account or the lab app lacks a permission: check that your account holds the roles the step names, or choose Set up this tenant again on Connect, then Dehydrate lab again. Could not check 3 grant(s) of Perception's agents. Microsoft answered 500. Could not check the lab's list of grants: it could not be read before Dehydrate removed the lab group. Every Dehydrate on this computer says so until you build this lab again. Look in Entra for admin roles the lab gave (Security Administrator, AI Administrator and the other lab roles, given with a note that starts with the lab's name) and for the permissions of Perception's agents, and remove those you do not want. Then choose I've checked these, so Dehydrate stops asking. Or Dehydrate again from the computer that ran the lab.",
      keeps: ["Insufficient privileges to complete the operation."],
      gone: ["Could not check", "is throttling", "could not be reached", "Check the network", "no longer keeps", "Remove it in Entra", "lacks a permission", "Microsoft answered", "Every Dehydrate", "Look in Entra"],
    },
    {
      text: "Could not check Defender for Servers on subscription 6f6ae863-0000-4000-8000-000000000000. Microsoft answered 503: The service is unavailable. Could not check a license this lab borrowed from a sample user. Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Save cost again. Could not check the Entra roles of Perception's Risk Agent. Microsoft answered 500. Could not check the Microsoft Graph permissions of Perception's agents. Microsoft answered 500. Defender CSPM and Defender for Key Vault may still be on for the subscription: look in Defender for Cloud > Environment settings > the subscription, or choose Save cost again.",
      keeps: ["The service is unavailable."],
      gone: ["Could not check", "Microsoft answered", "is throttling", "may still be on", "on subscription"],
    },
    { text: "Not every grant this lab made on another computer could be checked. Could not check the lab subscription's role assignments. Microsoft answered 500.", gone: ["Not every grant", "Could not check", "Microsoft answered"] },
    // An undo that deleted but could not purge, with each cleanup's own button.
    { text: "Deleted, but it is still in the recycle bin. Choose Save cost again to purge it.", gone: ["Deleted, but", "Choose Save cost"] },
    { text: "Deleted, but could not purge it (HTTP 400). Choose Remove leftovers again to purge it.", gone: ["Deleted, but", "Choose Remove"] },
    { text: "No seat is free to give this license back yet: the lab's users still hold them. Choose Dehydrate lab again once the items above are removed.", gone: ["No seat is free", "Choose Dehydrate"] },
    // A script policy that stops the Purview check: the task it stops is named in the user's language.
    {
      text: "Your organisation's PowerShell policy blocks the app's scripts on this PC (AllSigned, or Constrained Language mode from WDAC or AppLocker), so the Purview check cannot run here. Do the Purview step's setup tasks in the Purview portal yourself (the step lists them), then choose I've done it.",
      gone: ["PowerShell policy blocks", "the Purview check", "cannot run here", "Do the Purview"],
    },
    // The lab app's permissions that could not be read: the app cannot tell, and says why.
    {
      text: "The lab app's permissions could not be read just now, so the app cannot tell whether one is missing. Microsoft could not be reached (timed out) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again.",
      gone: ["could not be read", "cannot tell", "could not be reached", "Check the network"],
    },
    // A step that waits for you, as a lab's record holds it from 1.0.43 and 1.0.44, and the old Global Secure Access wait.
    {
      text: "Do this in the portal (the steps are below). The app checks every 20 seconds and marks it done by itself. A run that is still going then builds the steps that wait for it; once it has ended, choose Continue hydrating. Check now checks at once.",
      gone: ["Do this in the portal", "The app checks", "A run that", "Check now checks"],
    },
    {
      text: "Do this in the portal (the steps are below). The app checks every 20 seconds and marks it done by itself; then choose Continue hydrating for the steps that wait for it. Check now checks at once.",
      gone: ["Do this in the portal", "The app checks", "then choose", "Check now checks"],
    },
    {
      text: "Global Secure Access does not list the Microsoft 365 profile yet. It appears a few minutes after Global Secure Access is activated; if it never does, the tenant's licence may not include it (Microsoft Entra Suite or Internet Access). Choose Continue hydrating in a few minutes.",
      gone: ["does not list", "It appears", "may not include", "Choose Continue"],
    },
    // A step that waits for you as this version words it, both DNS steps' waiting text, and what the DNS step says once the records are there.
    {
      text: "Do this in the portal (the steps are below). The app checks it by itself and marks it done: a run that is still going looks at it between its steps, so a long step can delay that, and the Hydrate page checks every 20 seconds once the run has ended. A run that is still going then builds the steps that wait for it; once it has ended, choose Continue hydrating. Check now checks at once.",
      gone: ["Do this in the portal", "The app checks", "looks at it between", "a long step", "the Hydrate page checks", "A run that", "Check now checks"],
    },
    {
      text: "Add the records below where your domain's DNS is kept (in Cloudflare: your domain > DNS > Records > Add record). Make the CNAME DNS only (grey cloud). The app reads public DNS by itself and marks this step done once the records are there. A run that is still going then goes on with the next step; once it has ended, choose Continue hydrating. The next step connects your host name and gets its certificate, usually 5 to 15 minutes. Until that step is done, your host name does not open in a browser; a connection error there is expected. Check now checks at once.",
      gone: ["Add the records", "Make the CNAME", "The app reads", "A run that", "The next step", "Until that step", "Check now checks"],
    },
    {
      text: "Add the records below where your domain's DNS is kept (in Cloudflare: your domain > DNS > Records > Add record), or replace the values of records you added earlier. Make the CNAME DNS only (grey cloud). The app reads public DNS by itself and marks this step done once the records are there. A run that is still going then goes on with the next step; once it has ended, choose Continue hydrating. Front Door then checks the _dnsauth record and issues its free certificate, which takes from a few minutes up to an hour. Until then your host name does not open in a browser. Check now checks at once.",
      gone: ["Add the records", "or replace", "Make the CNAME", "The app reads", "A run that", "Front Door then", "Until then", "Check now checks"],
    },
    {
      text: "Public DNS has the records for juice.contoso.com. The next step connects juice.contoso.com and gets its free certificate (usually 5 to 15 minutes); https://juice.contoso.com opens only once that step is done.",
      gone: ["Public DNS has", "The next step", "opens only"],
    },
    {
      text: "Azure sees the records for juice.contoso.com. The next step connects juice.contoso.com and gets its free certificate (usually 5 to 15 minutes); https://juice.contoso.com opens only once that step is done.",
      gone: ["Azure sees", "The next step", "opens only"],
    },
    {
      text: "Not done yet. Finish the steps below; the app checks again by itself, or choose Check now in a few minutes.",
      gone: ["Not done yet", "Finish the steps", "choose Check now"],
    },
    // The weather check's result ends in the agent's quoted answer: no full stop is put after the quote before "Verifying…".
    {
      text: "Agent e7lab-abc123-helpdesk calls weather_get_current_weather through the gateway with its own Entra agent identity. Weather check passed: asked about the weather in Seattle, the agent called weather_get_current_weather through the gateway and answered \"It is 8 degrees with light rain.\" Verifying…",
      keeps: ["It is 8 degrees with light rain."],
      gone: ["Weather check passed", "answered", "Verifying"],
    },
    // A cleanup's own button inside Microsoft's answer, the lab group and its list that could not be checked, and a recorded delete that could not be read.
    {
      text: "Not read (Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Dehydrate lab again), so the app cannot tell whether this lab still has it. If it does, it still costs money. Choose Dehydrate lab again.",
      gone: ["Not read", "is throttling", "cannot tell", "If it does", "Choose Dehydrate", "Continue hydrating"],
    },
    {
      text: "Not read (Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Save cost again), so the app cannot tell whether this lab still has it. If it does, it still costs money. Choose Save cost again.",
      gone: ["Not read", "is throttling", "cannot tell", "If it does", "Choose Save", "Continue hydrating"],
    },
    {
      text: "Could not check the lab group. Microsoft answered 503: The service is unavailable.",
      keeps: ["The service is unavailable."],
      gone: ["Could not check", "the lab group", "Microsoft answered"],
    },
    {
      text: "Could not check the lab's list of grants. Microsoft is throttling requests to this tenant (429): wait a few minutes, then choose Dehydrate lab again.",
      gone: ["Could not check", "list of grants", "is throttling", "Continue hydrating"],
    },
    {
      text: "Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone. Choose Save cost again once Azure can be read: it looks again.",
      gone: ["Azure took", "was lost", "Choose Save", "it looks again"],
    },
    {
      text: "Azure took the delete, but the app could not read whether it is gone. Microsoft answered 500. Choose Remove Active Directory again once Azure can be read: it looks again.",
      gone: ["Azure took", "could not read", "Microsoft answered", "Choose Remove", "it looks again"],
    },
    {
      text: "Azure took the delete of Resource group rg-e7lab-abc123, but the app could not read whether it is gone.",
      gone: ["Azure took", "could not read"],
    },
    // What a lab's record holds from 1.0.44 and earlier: both DNS steps' waiting text, the done DNS step, and a check that saw nothing yet.
    {
      text: "Add the records below where your domain's DNS is kept (in Cloudflare: your domain > DNS > Records > Add record). Make the CNAME DNS only (grey cloud). The app reads public DNS every 20 seconds and marks this step done once the records are there. Then choose Continue hydrating: the next step connects your host name and gets its certificate, usually 5 to 15 minutes. Until that step is done, your host name does not open in a browser; a connection error there is expected. Check now checks at once.",
      gone: ["Add the records", "Make the CNAME", "The app reads", "Then choose", "Until that step", "Check now checks"],
    },
    {
      text: "Add the records below where your domain's DNS is kept (in Cloudflare: your domain > DNS > Records > Add record), or replace the values of records you added earlier. Make the CNAME DNS only (grey cloud). The app reads public DNS every 20 seconds and marks this step done once the records are there. Then choose Continue hydrating: Front Door checks the _dnsauth record and issues its free certificate, which takes from a few minutes up to an hour. Until then your host name does not open in a browser. Check now checks at once.",
      gone: ["Add the records", "or replace", "Make the CNAME", "The app reads", "Then choose", "Until then", "Check now checks"],
    },
    {
      text: "Public DNS has the records for juice.contoso.com. Next, Continue hydrating connects juice.contoso.com and gets its free certificate (usually 5 to 15 minutes); https://juice.contoso.com opens only once that step is done.",
      gone: ["Public DNS has", "Next, Continue", "opens only"],
    },
    {
      text: "Not visible yet. Finish the steps below; the app checks again every 20 seconds, or choose Check now in a few minutes.",
      gone: ["Not visible", "Finish the steps", "choose Check now"],
    },
    // Juice Shop behind Azure WAF: the step's result ends with who may change the WAF policy, in one sentence or two.
    {
      text: "Juice Shop 20.5.0 answers through Azure Front Door Standard at https://e7lab-juice-waf-abc.z01.azurefd.net, behind WAF policy e7labjuicewaf (Mode: Detection, custom rules: 0). Perception's Web App Risk Reduction Agent may now change WAF policy e7labjuicewaf (Network Contributor on that policy only, for its identity and its agent user).",
      keeps: ["Web App Risk Reduction Agent"],
      gone: ["answers through", "may now change", "for its identity"],
    },
    {
      text: "Juice Shop 20.5.0 answers through Azure Front Door Standard at https://e7lab-juice-waf-abc.z01.azurefd.net, behind WAF policy e7labjuicewaf (Mode: Detection, custom rules: 0). Perception's Web App Risk Reduction Agent has no agent user yet, so only its identity has Network Contributor on WAF policy e7labjuicewaf. Perception signs in to Azure as the agent user: once the agent has one, choose Continue hydrating to give it the same access.",
      keeps: ["Web App Risk Reduction Agent"],
      gone: ["answers through", "has no agent user yet", "Perception signs in", "choose Continue"],
    },
    {
      text: "Azure Front Door Standard is set up with WAF policy e7labjuicewaf (Mode: Detection, custom rules: 0); https://e7lab-juice-waf-abc.z01.azurefd.net does not answer yet, as a new Front Door can take up to 20 minutes to reach all its sites. The next steps check your host name. Perception's Web App Risk Reduction Agent has no agent user yet, so only its identity has Network Contributor on WAF policy e7labjuicewaf. Perception signs in to Azure as the agent user: once the agent has one, choose Continue hydrating to give it the same access.",
      keeps: ["Web App Risk Reduction Agent"],
      gone: ["is set up with", "The next steps", "has no agent user yet", "Perception signs in", "choose Continue"],
    },
    {
      text: "Juice Shop 20.5.0 answers through Azure Front Door Standard at https://e7lab-juice-waf-abc.z01.azurefd.net, behind WAF policy e7labjuicewaf (Mode: Detection, custom rules: 0). More than one agent identity carries the name Web App Risk Reduction Agent, so the app grants nothing on WAF policy e7labjuicewaf until it is clear which one is Perception's. In Entra ID > Agent identities, rename the other one or ask its owner to, then choose Continue hydrating.",
      keeps: ["Web App Risk Reduction Agent"],
      gone: ["answers through", "More than one", "grants nothing", "rename the other", "choose Continue"],
    },
    // A value that is translated too (a number of days, a profile's name) leaves no English and no stray space.
    {
      text: "Granted 12 role assignment(s). This tenant's PIM policy allows active assignments of at most 7 days, so some roles end after 7 days: choose Continue hydrating then to renew them.",
      gone: ["Granted", "PIM policy allows", "choose Continue"],
    },
    {
      text: "Global Secure Access does not list the Internet access profile yet. It appears a few minutes after Global Secure Access is activated; if it never does, the tenant's licence may not include it (Microsoft Entra Suite or Internet Access). The app asks again at the end of this run.",
      gone: ["does not list", "It appears", "may not include", "The app asks"],
    },
  ];
  // Five English words in a row: a sentence nobody translated, not a product's name.
  const englishLeft = (shown: string) => shown.match(/(?:[A-Za-z][A-Za-z'’-]*[ ,;:]+){4,}[A-Za-z][A-Za-z'’-]*/g) ?? [];

  for (const lang of ["ko", "ja"] as const) {
    it(`translate every sentence of the messages the engine puts together (${lang})`, () => {
      setCatalogForTests("ko", ko as Catalog);
      setCatalogForTests("ja", ja as Catalog);
      for (const { text, keeps = [], gone = [] } of composed) {
        let shown = txIn(lang, text);
        for (const english of gone) expect(shown).not.toContain(english);
        for (const keep of keeps) {
          expect(shown, `Microsoft's own words stay: ${shown}`).toContain(keep.replace(/\.$/, ""));
          shown = shown.replace(keep.replace(/\.$/, ""), "");
        }
        expect(englishLeft(shown), shown).toEqual([]);
      }
    });
  }

  // What an undo says about running the cleanup again is written for Dehydrate
  // ("Choose Dehydrate lab again to purge it."); each cleanup puts its own
  // button in before the window sees it. The texts as this version words them,
  // on top of the catalogs, so the test holds whatever the catalogs hold yet.
  it("name each cleanup's own button where an undo says to run it again", () => {
    const added = {
      ko: {
        "Deleted, but it is still in the recycle bin.": "삭제했지만 아직 휴지통에 있습니다.",
        "Deleted, but could not purge it (HTTP {0}).": "삭제했지만 영구 삭제하지 못했습니다(HTTP {0}).",
        "Choose Dehydrate lab again to purge it.": "[랩 정리]를 다시 선택하여 영구 삭제하세요.",
        "No seat is free to give this license back yet: the lab's users still hold them.": "이 라이선스를 반환할 수 있는 빈 좌석이 아직 없습니다. 랩 사용자가 아직 보유하고 있습니다.",
        "Choose Dehydrate lab again once the items above are removed.": "위 항목이 제거된 후 [랩 정리]를 다시 선택하세요.",
        "Its {0} admin role(s) were taken off; choose Dehydrate lab again in a few minutes.": "이 사용자의 관리자 역할 {0}개를 해제했습니다. 몇 분 후 [랩 정리]를 다시 선택하세요.",
      },
      ja: {
        "Deleted, but it is still in the recycle bin.": "削除しましたが、まだごみ箱に残っています。",
        "Deleted, but could not purge it (HTTP {0}).": "削除しましたが、完全に削除できませんでした (HTTP {0})。",
        "Choose Dehydrate lab again to purge it.": "完全に削除するには、[ラボを撤去] をもう一度選択してください。",
        "No seat is free to give this license back yet: the lab's users still hold them.": "このライセンスを返却できる空きがまだありません。ラボのユーザーがまだ保持しています。",
        "Choose Dehydrate lab again once the items above are removed.": "上の項目が削除されたら、[ラボを撤去] をもう一度選択してください。",
        "Its {0} admin role(s) were taken off; choose Dehydrate lab again in a few minutes.": "このユーザーの管理者ロール {0} 件を解除しました。数分後に [ラボを撤去] をもう一度選択してください。",
      },
    };
    setCatalogForTests("ko", { window: ko.window, engine: { ...ko.engine, ...added.ko } } as Catalog);
    setCatalogForTests("ja", { window: ja.window, engine: { ...ja.engine, ...added.ja } } as Catalog);
    const buttons = [
      { again: "Dehydrate lab again", ko: "[랩 정리]", ja: "[ラボを撤去]" },
      { again: "Save cost again", ko: "[비용 절약]", ja: "[コスト節約]" },
      { again: "Remove leftovers again", ko: "[남은 항목 제거]", ja: "[残っている項目を削除]" },
      { again: "Remove lab 20261221-2100's objects again", ko: "[랩 20261221-2100의 개체 제거]", ja: "[ラボ 20261221-2100 のオブジェクトを削除]" },
      { again: "Remove Active Directory again", ko: "[Active Directory 제거]", ja: "[Active Directory を削除]" },
    ];
    const microsoft = "Insufficient privileges to complete the operation";
    for (const button of buttons) {
      const { again } = button;
      const texts = [
        `Deleted, but it is still in the recycle bin. Choose ${again} to purge it.`,
        `Deleted, but could not purge it (HTTP 400). Choose ${again} to purge it.`,
        `No seat is free to give this license back yet: the lab's users still hold them. Choose ${again} once the items above are removed.`,
        // Written with both of the engine's spellings: the undo's own sentence, then the advice after Microsoft's answer.
        `Its 2 admin role(s) were taken off; choose ${again} in a few minutes. Microsoft refused this (403): ${microsoft}. Your account or the lab app lacks a permission: check that your account holds the roles the step names, or choose Set up this tenant again on Connect, then ${again}.`,
      ];
      for (const lang of ["ko", "ja"] as const) {
        for (const text of texts) {
          const shown = txIn(lang, text);
          expect(shown, text).toContain(button[lang]);
          expect(shown, text).not.toContain(again);
          // No other cleanup's button, nor Hydrate's, and no English but Microsoft's own words.
          for (const other of buttons) if (other !== button) expect(shown, text).not.toContain(other[lang]);
          expect(shown, text).not.toContain(lang === "ko" ? "구축 계속" : "構築を続ける");
          expect(englishLeft(shown.replace(microsoft, "")), shown).toEqual([]);
        }
      }
    }
    // Whole: the Korean particle follows the button's name, and both sentences of the mixed text name it.
    expect(txIn("ko", "Deleted, but it is still in the recycle bin. Choose Save cost again to purge it.")).toBe("삭제했지만 아직 휴지통에 있습니다. [비용 절약]을 다시 선택하여 영구 삭제하세요.");
    expect(txIn("ko", "Deleted, but could not purge it (HTTP 400). Choose Remove lab 20261221-2100's objects again to purge it.")).toBe("삭제했지만 영구 삭제하지 못했습니다(HTTP 400). [랩 20261221-2100의 개체 제거]를 다시 선택하여 영구 삭제하세요.");
    expect(txIn("ja", "Deleted, but it is still in the recycle bin. Choose Remove leftovers again to purge it.")).toBe("削除しましたが、まだごみ箱に残っています。完全に削除するには、[残っている項目を削除] をもう一度選択してください。");
    const roles = txIn("ko", `Its 2 admin role(s) were taken off; choose Save cost again in a few minutes. Microsoft refused this (403): ${microsoft}. Your account or the lab app lacks a permission: check that your account holds the roles the step names, or choose Set up this tenant again on Connect, then Save cost again.`);
    expect(roles.startsWith("이 사용자의 관리자 역할 2개를 해제했습니다. 몇 분 후 [비용 절약]을 다시 선택하세요. ")).toBe(true);
    expect(roles.split("[비용 절약]")).toHaveLength(3);
  });

  // What to do after a report or an error that opens a message ("{error}. Look in Entra …"), as the engine words it.
  const advice = {
    owner: "You are not allowed to grant yourself Owner on this subscription. Ask a subscription Owner to add you as Owner (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment > Owner), then choose Continue hydrating.",
    grants: "Look in Entra for admin roles the lab gave (Security Administrator, AI Administrator and the other lab roles, given with a note that starts with the lab's name) and for the permissions of Perception's agents, and remove those you do not want. Then choose I've checked these, so Dehydrate stops asking. Or Dehydrate again from the computer that ran the lab.",
    billing: "Defender CSPM and Defender for Key Vault may still be on for the subscription: look in Defender for Cloud > Environment settings > the subscription, or choose Save cost again.",
  };

  it("list the advice after a report or an error that opens a message, as a text of its own", async () => {
    // The script that writes en.json, loaded without its types (the window's code has none).
    const { engineTemplates, shownText, template } = await import("../../scripts/i18n-extract.mjs" as string);
    expect(template(shownText("{NEEDS_PORTAL} {}. You are not allowed to do this. Ask an Owner, then choose Continue hydrating."))).toBe("You are not allowed to do this. Ask an Owner, then choose Continue hydrating.");
    expect(template(shownText("{e}. The lab journal is {}. Check that the folder can be written to."))).toBe("The lab journal is {0}. Check that the folder can be written to.");
    // A value that is part of its sentence stays where it is.
    for (const text of ["{name}.{domain} answers on port {port}.", "{0}. the rest of the sentence", "{label}: {why}. Choose Continue hydrating."]) expect(shownText(text)).toBe(text);
    const listed: string[] = engineTemplates();
    for (const text of Object.values(advice)) expect(listed, text).toContain(text);
  });

  it("list no part of a command-line row and no words the engine only looks for", async () => {
    const { engineTemplates } = await import("../../scripts/i18n-extract.mjs" as string);
    const listed: string[] = engineTemplates();
    // The counts of a CHANGES row ("CHANGES Azure subscription: 2 new for the lab, 0 already there, used as is, …").
    for (const text of ["{0} new for the lab", "{0} portal task(s) for you", "{0} already there, used as is", "{0} off in Lab options", "{0} of them still in the lab"]) expect(listed, text).not.toContain(text);
    // What Remove tenant setup looks for in a setup's error, and the button's name it puts into the setup's own sentences.
    for (const text of ["Tenant setup failed:", "Start setup again", "Remove tenant setup and forget this lab again"]) expect(listed, text).not.toContain(text);
    // The sentences that say them whole are texts for the window.
    for (const text of ["Tenant setup failed: {0}", "Sign-in timed out after five minutes. Start setup again.", "Choose Remove tenant setup and forget this lab again."]) expect(listed, text).toContain(text);
  });

  it("list where a run stopped and whom to ask for Owner as whole texts", async () => {
    const { engineTemplates } = await import("../../scripts/i18n-extract.mjs" as string);
    const listed: string[] = engineTemplates();
    // One text for each place a run can stop at, the step's title its only changing part:
    // "the first step" or "the next check" passed in as a value would be shown in English.
    for (const text of [
      "{0} before '{1}'. Nothing was left half done; Continue hydrating picks up from here.",
      "{0} before the first step. Nothing was left half done; Continue hydrating picks up from here.",
      "{0} before the next check. Nothing was left half done; Continue hydrating picks up from here.",
      "Stopped at your request",
    ]) expect(listed, text).toContain(text);
    expect(listed.filter(text => /Nothing was left half done/.test(text)).length).toBe(3);
    // The sentence as the window shows it, capital and all (a capital put on afterwards has no text),
    // with the subscription as a value that has a text of its own.
    expect(listed).toContain("Ask a subscription Owner to add {0} as Owner (Azure portal > Subscriptions > {1} > Access control (IAM) > Add role assignment > Owner), or choose another subscription on Connect, then choose Re-check.");
    expect(listed).toContain("the lab subscription");
  });

  // The advice on top of the catalogs, so the test holds whatever the catalogs hold yet.
  it("translate what to do after a report or an error, whatever the error holds", () => {
    const added = {
      ko: {
        [advice.owner]: "이 구독에서 본인에게 소유자 역할을 직접 부여할 권한이 없습니다. 구독 소유자에게 본인 계정을 소유자로 추가해 달라고 요청한 다음(Azure Portal > Subscriptions > 랩 구독 > Access control (IAM) > Add role assignment > Owner) [구축 계속]을 선택하세요.",
        [advice.grants]: "Entra에서 랩이 부여한 관리자 역할(보안 관리자, AI Administrator 및 그 밖의 랩 역할이며 랩 이름으로 시작하는 메모와 함께 부여됨)과 Perception 에이전트의 권한을 살펴보고 원하지 않는 것은 제거하세요. 그런 다음 [확인했습니다]를 선택하면 [정리]에서 더 이상 묻지 않습니다. 또는 랩을 실행한 컴퓨터에서 [정리]를 다시 실행하세요.",
        [advice.billing]: "구독에서 Defender CSPM과 Defender for Key Vault가 아직 켜져 있을 수 있습니다. Defender for Cloud > Environment settings > 해당 구독에서 확인하거나 [비용 절약]을 다시 선택하세요.",
      },
      ja: {
        [advice.owner]: "このサブスクリプションでは、自分自身に所有者ロールを付与することは許可されていません。サブスクリプションの所有者に、お使いのアカウントを所有者として追加するよう依頼し (Azure portal > Subscriptions > ラボのサブスクリプション > Access control (IAM) > Add role assignment > Owner)、[構築を続ける] を選択してください。",
        [advice.grants]: "Entra で、ラボが付与した管理者ロール (セキュリティ管理者、AI Administrator、その他のラボのロール。ラボの名前で始まるメモ付きで付与されています) と Perception のエージェントのアクセス許可を確認し、不要なものを削除してください。その後、[これらを確認しました] を選択すると、[撤去] で確認を求められなくなります。または、ラボを実行したコンピューターでもう一度 [撤去] を実行してください。",
        [advice.billing]: "サブスクリプションで Defender CSPM と Defender for Key Vault がまだオンになっている可能性があります。Defender for Cloud > 環境設定 (Environment settings) > 対象のサブスクリプションで確認するか、[コスト節約] をもう一度選択してください。",
      },
    };
    setCatalogForTests("ko", { window: ko.window, engine: { ...ko.engine, ...added.ko } } as Catalog);
    setCatalogForTests("ja", { window: ja.window, engine: { ...ja.engine, ...added.ja } } as Catalog);
    // The roles step's report, a list with no full stop of its own, before the advice.
    const report = "Billing Administrator: already held; Security Administrator: assigned for 30 days; AI Administrator: not offered in this tenant; Agent ID Administrator: already held";
    const errors = [
      "Could not check a directory role of the admin who ran the lab: timed out",
      // Several things that could not be checked, in one sentence.
      "Could not check a directory role of the admin who ran the lab: timed out; the Microsoft Graph permissions of Perception's agents: timed out",
      // Microsoft's own words, in several sentences.
      "Could not check the lab subscription's role assignments: Microsoft answered 403 (AuthorizationFailed): The client 'x' does not have authorization to perform action 'y'. If access was recently granted, please refresh your credentials",
      // Two sentences of the app's own.
      "Could not check the lab's list of grants, which could not be read before Dehydrate removed the lab group. Every Dehydrate on this computer says so until you build this lab again",
    ];
    for (const lang of ["ko", "ja"] as const) {
      const owner = txIn(lang, `${report}. ${advice.owner}`);
      expect(owner.endsWith(added[lang][advice.owner]), owner).toBe(true);
      for (const error of errors) {
        for (const what of [advice.grants, advice.billing]) {
          const shown = txIn(lang, `${error}. ${what}`);
          expect(shown.endsWith(added[lang][what]), shown).toBe(true);
        }
      }
    }
  });

  // The readiness check's result is its lines in a row. The line that names the agents opened with
  // their number ("3 agent(s) set up and enabled: …"), and a sentence is not cut before a number: it
  // took the line before it for the number. Its texts on top of the catalogs, as above.
  it("translate every line of a Perception readiness result that passed", () => {
    const added = {
      ko: {
        "Agents set up and enabled ({0}): {1}.": "설정되어 사용하도록 설정된 에이전트({0}개): {1}.",
        "Not set up (optional, in preview): {0}.": "설정 안 됨(선택 사항, 미리 보기): {0}.",
        "When your tenant offers it, set it up in Perception > Agents > {0}; the app has nothing to grant it.": "테넌트에 제공되면 Perception > Agents > {0}에서 설정하세요. 앱이 부여할 것은 없습니다.",
      },
      ja: {
        "Agents set up and enabled ({0}): {1}.": "セットアップされ、有効になっているエージェント ({0} 個): {1}。",
        "Not set up (optional, in preview): {0}.": "未設定 (省略可能、プレビュー): {0}。",
        "When your tenant offers it, set it up in Perception > Agents > {0}; the app has nothing to grant it.": "テナントに提供されたら、Perception > Agents > {0} で設定してください。アプリが付与するものはありません。",
      },
    };
    setCatalogForTests("ko", { window: ko.window, engine: { ...ko.engine, ...added.ko } } as Catalog);
    setCatalogForTests("ja", { window: ja.window, engine: { ...ja.engine, ...added.ja } } as Catalog);
    const result = [
      "Perception is ready.",
      "Pay-as-you-go is on (subscription 00000000-0000-0000-0000-000000000000, resource group rg-e7lab-abc123).",
      "Perception answers: Microsoft Graph lists 12 of its playbooks. The Perception portal can offer more.",
      "Agents set up and enabled (2): Triage Agent, Threat Hunting Agent.",
      "Not set up (optional): Recon Agent. To use it, set it up in Perception > Agents > Recon Agent, then choose Continue hydrating and the app gives it its access.",
      "Not set up (optional, in preview): Incident Remediation Agent.",
      "When your tenant offers it, set it up in Perception > Agents > Incident Remediation Agent; the app has nothing to grant it.",
      "Every agent with a clear identity has the access setup leaves out.",
      "No Conditional Access policy blocks the agents.",
    ].join(" ");
    const fill = (text: string, ...values: string[]) => text.replace(/\{(\d+)\}/g, (_, index: string) => values[Number(index)]);
    for (const lang of ["ko", "ja"] as const) {
      const shown = txIn(lang, result);
      const texts = added[lang];
      // Each line with its own values: the number of agents is the agents line's, not the line before it.
      expect(shown, shown).toContain(fill(texts["Agents set up and enabled ({0}): {1}."], "2", "Triage Agent, Threat Hunting Agent"));
      expect(shown, shown).toContain(fill(texts["Not set up (optional, in preview): {0}."], "Incident Remediation Agent"));
      expect(shown, shown).toContain(fill(texts["When your tenant offers it, set it up in Perception > Agents > {0}; the app has nothing to grant it."], "Incident Remediation Agent"));
      expect(shown, shown).toContain(fill((lang === "ko" ? ko : ja).engine["Perception answers: Microsoft Graph lists {0} of its playbooks. The Perception portal can offer more."], "12"));
      // Nothing of the app's own stays in English: only names do.
      expect(shown, shown).not.toMatch(/Perception is ready|Pay-as-you-go|of its playbooks|Not set up|set up and enabled|When your tenant|Every agent|No Conditional Access/);
    }
    setCatalogForTests("ko", ko as Catalog);
    setCatalogForTests("ja", ja as Catalog);
  });

  // The readiness check's lines on the agents' Defender roles and their sign-in records, as the engine
  // puts them together. A text for each stands on top of the catalogs: a mark with the text's number
  // and its values, no words. So the test holds whatever the catalogs hold yet, and shows which text
  // took which part of a message: a sentence that another text swallowed leaves no mark of its own.
  it("translate each sentence of the readiness lines on Defender roles and sign-ins with its own text", async () => {
    const { engineTemplates } = await import("../../scripts/i18n-extract.mjs" as string);
    const listed: string[] = engineTemplates();
    const text = {
      noRole: "No Defender role for the agent user of {0}.",
      roleFrom: "Perception gives each agent its Defender role when the agent is set up, and without it the agent cannot read Defender's alerts and data.",
      roleWhere: "In the Defender portal, a role named Agent under System > Permissions > Microsoft Defender XDR > Roles should hold the agent's user, and Perception > Agents shows the agent's setup.",
      rolesHeld: "Every agent user that needs a Defender role has one.",
      rolesRefused: "The app may not read the agents' Defender roles yet (RoleManagement.Read.Defender).",
      rolesUnread: "Could not check the agents' Defender roles.",
      workspaceNote: "Note that no agent has its Defender role on the lab's Sentinel workspace {0}, so the workspace is not active in Defender's unified RBAC.",
      workspaceHow: "If Perception > Set up Perception shows Microsoft Sentinel as not active, activate unified RBAC for the workspace in the Defender portal (System > Permissions > Microsoft Defender XDR > Roles > Workload settings).",
      workspaceUnread: "Could not check the Defender roles on the lab's Sentinel workspace.",
      notYet: "The agents' sign-in records could not be read yet; they reach the lab's workspace a few minutes after an agent first signs in.",
      recordsUnread: "Could not read the agents' sign-in records in the lab's workspace.",
      recordsForm: "The workspace's answer was not in the form the app reads.",
      userFails: "The agent user of {0} could not sign in to {1} (error {2}).",
      identityFails: "The agent identity of {0} could not sign in to {1} (error {2}).",
      othersFail: "Other sign-ins of the agents fail too ({0} more).",
      policyBlocks: "Error {0} means that a Conditional Access policy blocked the sign-in.",
      failsWhy: "Entra ID > Sign-in logs shows each of these sign-ins with its reason.",
      failsUntil: "The line goes away once such an account signs in to that resource again, or a day after its last failed sign-in.",
      failedEarlier: "Note that a sign-in of {0} failed more than a day ago and none to the same resource has succeeded since; Entra ID > Sign-in logs shows it with its reason.",
      userNoAzure: "The agent user of {0} signs in to Azure but has no Azure role on the lab subscription, so it finds none of the lab's resources there, or only single ones.",
      identityNoAzure: "The agent identity of {0} signs in to Azure but has no Azure role on the lab subscription, so it finds none of the lab's resources there, or only single ones.",
      giveReader: "Give each account named here Reader on the lab subscription (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment), then choose Continue hydrating.",
      azureUnread: "Could not check the Azure roles of {0}.",
      userAzureNote: "Note that the agent user of {0} signs in to Azure without an Azure role on the whole lab subscription.",
      identityAzureNote: "Note that the agent identity of {0} signs in to Azure without an Azure role on the whole lab subscription.",
      azureNoteHow: "If such an agent does not find the lab's resources in Azure, give that account Reader on the lab subscription (Azure portal > Subscriptions > the lab subscription > Access control (IAM) > Add role assignment).",
      quiet: "The agents' sign-in records of the last 7 days show {0} account(s) signing in and none that still fails.",
      noRecords: "The lab's workspace has no sign-in records of the agents from the last 7 days, so there was nothing to check.",
      changed: "Changed since it was built.",
      checksAgain: "Continue hydrating checks it again.",
    };
    type Key = keyof typeof text;
    const keys = Object.keys(text) as Key[];
    // The engine's source holds every one of them, spelled as here.
    for (const key of keys) expect(listed, text[key]).toContain(text[key]);
    // A text's mark: its number, then its values in their order.
    const marked = (key: Key) => `«${keys.indexOf(key)}${[...text[key].matchAll(/\{\d+\}/g)].map(m => ` ‹${m[0]}›`).join("")}»`;
    const added = Object.fromEntries(keys.map(key => [text[key], marked(key)]));
    setCatalogForTests("ko", { window: ko.window, engine: { ...ko.engine, ...added } } as Catalog);
    setCatalogForTests("ja", { window: ja.window, engine: { ...ja.engine, ...added } } as Catalog);
    const fill = (template: string, ...values: string[]) => template.replace(/\{(\d+)\}/g, (_, index: string) => values[Number(index)]);
    // A sentence as the engine writes it, and the mark it must leave with exactly these values.
    const said = (key: Key, ...values: string[]) => fill(text[key], ...values);
    const shows = (key: Key, ...values: string[]) => fill(marked(key), ...values);
    // What a message holds, in order: [key, values…] for a sentence of these texts, a string for any other sentence.
    type Part = string | [Key, ...string[]];
    const message = (parts: Part[]) => parts.map(part => (typeof part === "string" ? part : said(...part))).join(" ");
    // No English of these lines may be left: a sentence another text took in whole would still show its words.
    const english = /Defender role|Note that|sign-in records|could not sign in|signs in to Azure|agent user of|agent identity of|If such an agent|If Perception|Give each account|goes away|blocked the sign-in|shows each of|fail too|Changed since|checks it again|Could not check the|Could not read the agents|not in the form/;
    const both = "Triage Agent, Threat Hunting Agent";
    const blocked = "Conditional Access blocks the agents: Block all agents. Exclude Perception's agents from it (Entra admin center > Conditional Access).";
    const messages: Part[][] = [
      // A result that passed, with the note on the workspace, the count of accounts and the note on Azure.
      [
        "Perception is ready.", "Perception answers: Microsoft Graph lists 12 of its playbooks. The Perception portal can offer more.", "Every agent with a clear identity has the access setup leaves out.",
        ["rolesHeld"], ["workspaceNote", "law-e7lab-abc123"], ["workspaceHow"], "No Conditional Access policy blocks the agents.",
        ["quiet", "3"], ["userAzureNote", both], ["identityAzureNote", "Triage Agent"], ["azureNoteHow"],
      ],
      // The same result while the records cannot be read, with none, and with a failure of more than a day ago.
      ["Perception is ready.", ["rolesHeld"], "No Conditional Access policy blocks the agents.", ["notYet"]],
      ["Perception is ready.", ["rolesHeld"], "No Conditional Access policy blocks the agents.", ["noRecords"]],
      ["Perception is ready.", ["rolesHeld"], "No Conditional Access policy blocks the agents.", ["failedEarlier", both], ["userAzureNote", "Triage Agent"], ["azureNoteHow"]],
      // The step's message when every new line fails. A resource's name is a value like the agent's.
      [
        "Perception is not ready yet.", ["noRole", both], ["roleFrom"], ["roleWhere"],
        ["identityFails", "Triage Agent", "AAD Token Exchange Endpoint Public", "7000215"], ["userFails", "Triage Agent", "Microsoft Graph", "53003"], ["othersFail", "3"], ["policyBlocks", "53003"], ["failsWhy"], ["failsUntil"],
        ["userNoAzure", "Recon Agent"], ["identityNoAzure", "Triage Agent"], ["giveReader"], "Then choose Continue hydrating.",
      ],
      // After a line that ends in what Microsoft said, and after one that ends in a bracket.
      ["Perception is not ready yet.", "Could not read Conditional Access policies: Microsoft answered 503: The service is unavailable.", ["userFails", "Triage Agent", "Microsoft Graph", "53003"], ["policyBlocks", "53003"], ["failsWhy"], ["failsUntil"], "Then choose Continue hydrating."],
      ["Perception is not ready yet.", blocked, ["identityFails", "Triage Agent", "Security Copilot API", "53003"], ["userFails", "Triage Agent", "Microsoft Graph", "53003"], ["policyBlocks", "53003"], ["failsWhy"], ["failsUntil"], "Then choose Continue hydrating."],
      ["Perception is not ready yet.", blocked, ["identityNoAzure", "Recon Agent"], ["giveReader"], "Then choose Continue hydrating."],
      // The Defender roles could not be read.
      ["Perception is not ready yet.", ["rolesRefused"], "On Connect, choose Set up this tenant again and sign in as a Global Administrator, then choose Continue hydrating.", "Then choose Continue hydrating."],
      ["Perception is not ready yet.", ["rolesUnread"], "Microsoft answered 503: The service is unavailable.", "Then choose Continue hydrating."],
      // The plan's message for a check that passed before.
      [["changed"], blocked, ["identityFails", "Triage Agent", "Security Copilot API", "53003"], ["userFails", "Triage Agent", "Microsoft Graph", "53003"], ["policyBlocks", "53003"], ["failsWhy"], ["failsUntil"], ["checksAgain"]],
      [["changed"], ["roleWhere"], ["userNoAzure", "Recon Agent"], ["giveReader"], ["checksAgain"]],
      // The log's notes on a read that failed.
      [["recordsUnread"], ["recordsForm"]],
      [["recordsUnread"], "Microsoft answered 400 (BadArgumentError): The request had some invalid properties."],
      [["azureUnread", "Triage Agent"], "Microsoft answered 500."],
      [["workspaceUnread"], "Microsoft answered 403 (AuthorizationFailed): The client does not have authorization."],
    ];
    for (const lang of ["ko", "ja"] as const) {
      for (const parts of messages) {
        const shown = txIn(lang, message(parts));
        // Each sentence left its own mark with its own values, in the order of the sentences.
        let from = 0;
        for (const part of parts) {
          if (typeof part === "string") continue;
          const at = shown.indexOf(shows(...part), from);
          expect(at, `${said(...part)}\n${shown}`).toBeGreaterThanOrEqual(0);
          from = at + 1;
        }
        expect(shown, shown).not.toMatch(english);
      }
      // A single plan line, as the window shows each one of a step that has to run.
      expect(txIn(lang, message([["userFails", "Triage Agent", "Microsoft Graph", "53003"], ["policyBlocks", "53003"], ["failsWhy"], ["failsUntil"]]))).toBe([shows("userFails", "Triage Agent", "Microsoft Graph", "53003"), shows("policyBlocks", "53003"), shows("failsWhy"), shows("failsUntil")].join(" "));
      expect(txIn(lang, message([["noRole", both], ["roleFrom"], ["roleWhere"]]))).toBe([shows("noRole", both), shows("roleFrom"), shows("roleWhere")].join(" "));
    }
    setCatalogForTests("ko", ko as Catalog);
    setCatalogForTests("ja", ja as Catalog);
  });

  // A cleanup result names a leftover by its kind and its name in one label.
  // "Entra user {0}" took the note of the kind for the start of the name, so
  // the note stayed in English beside a kind that was translated.
  it("translate a user's kind with its note where a label joins it to the name", () => {
    setCatalogForTests("ko", ko as Catalog);
    setCatalogForTests("ja", ja as Catalog);
    const upn = "lab-user1@contoso.onmicrosoft.com";
    for (const [lang, catalog] of [["ko", ko], ["ja", ja]] as ["ko" | "ja", Catalog][]) {
      for (const kind of ["Entra user (license from a group)", "Entra user (holds a license)"]) {
        const text = catalog.engine[kind];
        expect(text, kind).toBeTruthy();
        expect(text, kind).not.toMatch(/license|group/);
        expect(txIn(lang, `${kind} ${upn}`)).toBe(`${text} ${upn}`);
        // Inside another text, as a line of the cleanup log names it.
        expect(txIn(lang, `Still costs money: ${kind} ${upn}`)).toBe(catalog.engine["Still costs money: {0}"].replace("{0}", `${text} ${upn}`));
      }
      // A user with no note keeps the plain text.
      expect(txIn(lang, `Entra user ${upn}`)).toBe(catalog.engine["Entra user {0}"].replace("{0}", upn));
    }
    expect(txIn("ko", `Entra user (license from a group) ${upn}`)).toBe(`Entra 사용자(그룹에서 받은 라이선스) ${upn}`);
    expect(txIn("ja", `Entra user (license from a group) ${upn}`)).toBe(`Entra ユーザー (グループから付与されたライセンス) ${upn}`);
  });

  // The same for a resource group: "Azure resource group {0}" took its note
  // ("and everything in it", "being deleted") for the start of the name.
  it("translate a resource group's kind with its note where a label joins it to the name", () => {
    setCatalogForTests("ko", ko as Catalog);
    setCatalogForTests("ja", ja as Catalog);
    const name = "rg-e7lab-abc123";
    const upn = "lab-user1@contoso.onmicrosoft.com";
    const kinds = ["Azure resource group (and everything in it)", "Azure resource group (being deleted)", "Azure resource group (named or tagged for the lab, not both: check it and delete it in the portal)"];
    for (const [lang, catalog] of [["ko", ko], ["ja", ja]] as ["ko" | "ja", Catalog][]) {
      for (const kind of kinds) {
        const text = catalog.engine[kind];
        expect(text, kind).toBeTruthy();
        expect(text, kind).not.toMatch(/everything|deleted|tagged/);
        expect(txIn(lang, `${kind} ${name}`)).toBe(`${text} ${name}`);
        // Inside another text, as a line of the cleanup log names it.
        expect(txIn(lang, `Still costs money: ${kind} ${name}`)).toBe(catalog.engine["Still costs money: {0}"].replace("{0}", `${text} ${name}`));
        // In a list of what still costs money, first or after another item.
        for (const separator of ["; ", ", "]) {
          expect(txIn(lang, `${kind} ${name}${separator}Entra user (holds a license) ${upn}`)).toBe(`${text} ${name}${separator}${catalog.engine["Entra user (holds a license)"]} ${upn}`);
          expect(txIn(lang, `Entra user (holds a license) ${upn}${separator}${kind} ${name}`)).toBe(`${catalog.engine["Entra user (holds a license)"]} ${upn}${separator}${text} ${name}`);
          expect(txIn(lang, `${kind} ${name}${separator}${kinds[1]} ${name}-identity`)).toBe(`${text} ${name}${separator}${catalog.engine[kinds[1]]} ${name}-identity`);
        }
      }
      // A resource group with no note keeps the plain text.
      expect(txIn(lang, `Azure resource group ${name}`)).toBe(catalog.engine["Azure resource group {0}"].replace("{0}", name));
    }
    expect(txIn("ko", `Still costs money: ${kinds[0]} ${name}`)).toBe(`아직 비용이 발생합니다: Azure 리소스 그룹(및 그 안의 모든 항목) ${name}`);
    expect(txIn("ja", `Still costs money: ${kinds[0]} ${name}`)).toBe(`まだコストが発生しています: Azure リソース グループ (およびその中のすべて) ${name}`);
    // The refusal to remove the tenant setup, with the lab's resource group first in its list.
    const how = "Remove it with Dehydrate lab or Remove leftovers (command line: dehydrate, or sweep --remove --yes) before removing the tenant setup.";
    const refusal = `Not done: still costs money: ${kinds[0]} ${name}; Entra user (holds a license) ${upn}. ${how}`;
    expect(txIn("ko", refusal)).toContain(`Azure 리소스 그룹(및 그 안의 모든 항목) ${name}; Entra 사용자(라이선스 보유) ${upn}. `);
    expect(txIn("ja", refusal)).toContain(`Azure リソース グループ (およびその中のすべて) ${name}; Entra ユーザー (ライセンスを保持) ${upn}。`);
  });

  // The refusal to remove the tenant setup names what still costs money in one
  // list. With such a user first, "Entra user {0}" took its note and the rest
  // of the list for the name: the first note stayed in English beside the
  // translated notes of the users after it.
  it("translate a user's kind with its note at the head of a list", () => {
    setCatalogForTests("ko", ko as Catalog);
    setCatalogForTests("ja", ja as Catalog);
    const upn = "lab-user1@contoso.onmicrosoft.com";
    const second = "lab-user2@contoso.onmicrosoft.com";
    const group = "Entra user (license from a group)";
    const held = "Entra user (holds a license)";
    const how = "Remove it with Dehydrate lab or Remove leftovers (command line: dehydrate, or sweep --remove --yes) before removing the tenant setup.";
    const frontDoor = "Azure Front Door afd-e7lab-juice and WAF policy wafe7labjuice (resource group rg-e7lab-juice-waf)";
    for (const [lang, catalog] of [["ko", ko], ["ja", ja]] as ["ko" | "ja", Catalog][]) {
      expect(txIn(lang, how)).not.toBe(how);
      expect(txIn(lang, frontDoor)).not.toBe(frontDoor);
      for (const [first, next] of [[group, held], [held, group], [held, held]]) {
        for (const separator of ["; ", ", "]) {
          expect(txIn(lang, `${first} ${upn}${separator}${next} ${second}`)).toBe(`${catalog.engine[first]} ${upn}${separator}${catalog.engine[next]} ${second}`);
        }
        const users = `${catalog.engine[first]} ${upn}; ${catalog.engine[next]} ${second}`;
        // The refusal as the engine writes it, the sentence after the list included.
        expect(txIn(lang, `Not done: still costs money: ${first} ${upn}; ${next} ${second}. ${how}`)).toBe(catalog.engine["Not done: still costs money: {0}. {1}"].replace("{0}", users).replace("{1}", txIn(lang, how)));
        // What follows the users is read as it is on its own, and a user with no note after one keeps the plain text.
        expect(txIn(lang, `${first} ${upn}; ${next} ${second}; ${frontDoor}`)).toBe(`${users}; ${txIn(lang, frontDoor)}`);
        expect(txIn(lang, `${first} ${upn}; Entra user ${second}`)).toBe(`${catalog.engine[first]} ${upn}; ${catalog.engine["Entra user {0}"].replace("{0}", second)}`);
      }
    }
    const refusal = `Not done: still costs money: ${group} ${upn}; ${held} ${second}. ${how}`;
    expect(txIn("ko", refusal)).toContain(`Entra 사용자(그룹에서 받은 라이선스) ${upn}; Entra 사용자(라이선스 보유) ${second}. `);
    expect(txIn("ja", refusal)).toContain(`Entra ユーザー (グループから付与されたライセンス) ${upn}; Entra ユーザー (ライセンスを保持) ${second}。`);
  });
});
