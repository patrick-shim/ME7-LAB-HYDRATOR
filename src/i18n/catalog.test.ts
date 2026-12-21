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
      "E7 Lab helpdesk {0} is listed; it can take up to an hour to appear.",
      "AI agents Defender found on the lab VM ({0}…)",
      "E7 Lab Hydrator is running from the disk image or a temporary copy, not from your Applications folder. It cannot update itself there, and it disappears when the disk image closes. Quit it (Command-Q), drag E7 Lab Hydrator onto Applications, run the Terminal line from the install guide, then open it from Applications.",
      "VM skipped by choice.",
    ]) {
      expect(en.engine, text).toContain(text);
    }
    // The command line's rows, names the app gives in the tenant, and codes stay out.
    const rows = en.engine.filter(text => /^(ALERTS|CHANGES|DOMAIN|HINT|IDENTITY|NOTE|PERCEPTION|RESET|SCENARIO|SENSOR|SERVER|SERVERS|SIGNALS|WAF {2,}|WEAK|WOULD|BROKEN) /.test(text) || / \| /.test(text) || /^[A-Z][A-Z0-9_]+ .*Managed by E7 Lab Hydrator\.$/.test(text));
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
    },
    { text: "Kept: you chose to leave it, and it still costs money. Perception pay-as-you-go billing on your Azure subscription: charges for use anywhere in the tenant. Remind me to turn it off: it stays on this list while pay-as-you-go is enabled." },
    { text: "Kept: you chose to leave it, and it still costs money. Front Door, its WAF policy and the agent's access stay, so the WAF host name keeps working and its certificate stays. Front Door bills its base fee while it stays (about US$35 a month for Standard, US$330 for Premium). To remove it, choose Dehydrate lab again and Remove." },
    { text: "Kept: you chose to leave it, and it still costs money. The access Perception's agents were given (the Recon Agent's read permissions and roles, Security Reader): taking it back stops those agents from working. You can undo it later from Dehydrate." },
    {
      text: "The sign-in was not finished, so nothing was removed. Microsoft said: AADSTS65004: User declined to consent to access the app. Choose Remove tenant setup and forget this lab again, and sign in with a Global Administrator of the lab tenant.",
      keeps: ["AADSTS65004: User declined to consent to access the app."],
    },
    { text: "The sign-in was not finished, so nothing was removed. Could not reach login.microsoftonline.com (network, proxy or timeout). Choose Remove tenant setup and forget this lab again, and sign in with a Global Administrator of the lab tenant." },
    { text: "Could not open your default browser, so nothing was removed. Check your default browser settings, then choose Remove tenant setup and forget this lab again." },
    { text: "Removing the tenant setup was cancelled before anything changed." },
    {
      text: "Web server vm-e7lab-abc123-web was not set up for the scenario. Ended on vm-e7lab-abc123-web with Failed (exit code 1): preparing the scenario's web server. It said: pip: no network. Choose Continue hydrating to try again.",
      keeps: ["pip: no network."],
    },
    { text: "lab-user1@contoso.onmicrosoft.com belongs to lab zzz999, which another computer made in this tenant. Two labs cannot share the personas, so this run built nothing more. Choose Sign in again on Connect (command line: sign-in): this computer then continues lab zzz999." },
    { text: "lab-user1@contoso.onmicrosoft.com belongs to lab zzz999, which another computer made in this tenant. Two labs cannot share the personas, so this run built nothing more. Lab abc123 on this computer already has Azure resources that cost money, so choose Dehydrate lab for it first; then choose Sign in again on Connect (command line: sign-in), and this computer continues lab zzz999." },
    ...["Azure", "Microsoft Foundry", "Microsoft Graph (write)"].map(name => ({
      text: `For ${name}, access was refused for this sign-in, and a browser sign-in cannot fix it: the lab app was removed or disabled, the account is not in this tenant, or Conditional Access blocks the sign-in. Microsoft said: AADSTS53003: Access has been blocked by Conditional Access policies. If the lab app was removed, choose Set up this tenant again on Connect; if Conditional Access blocks it, ask the tenant's admin to allow the app for your account.`,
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
      text: "Microsoft refused the sign-in. Microsoft said: AADSTS700016: Application was not found in the directory. The lab app was removed or disabled, the account is not in this tenant, or Conditional Access blocks it: choose Set up this tenant again on Connect, or ask the tenant's admin to allow the app for your account.",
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
    // A value written straight after a sentence's end is nothing here.
    { text: "Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again.", gone: ["could not be reached", "could not connect", "Check the network"] },
    { text: "Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again. This computer gets its proxy from an auto-configuration script (PAC), which the app cannot use: set the HTTPS_PROXY environment variable to the proxy's address (IT can tell you which), then restart the app.", gone: ["could not be reached", "Check the network", "gets its proxy"] },
    { text: "Not tried: the network or your sign-in was lost (Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again). They stay on the record: Dehydrate lab again once that is fixed, and it picks up from there.", gone: ["Not tried", "was lost", "could not be reached", "Check the network"] },
    { text: "Not tried: the network or your sign-in was lost (Microsoft could not be reached (could not connect) at https://graph.microsoft.com. Check the network connection (Wi-Fi, VPN or proxy), then run it again). Remove leftovers again once that is fixed.", gone: ["Not tried", "was lost", "could not be reached"] },
    {
      text: "Microsoft asks you to sign in again for Azure (extra verification, or the sign-in ended). Microsoft said: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication to access 'https://management.core.windows.net/'. In the window, start the run again (Continue hydrating, Dehydrate or Save cost): the app opens the browser for it first. On the command line, run cli sign-in --lab <id> --remember again.",
      keeps: ["AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication to access 'https://management.core.windows.net/'."],
      gone: ["asks you to sign in", "In the window", "On the command line"],
    },
    ...["Microsoft Graph", "Microsoft Graph (write)", "Microsoft Foundry", "Exchange Online"].map(name => ({
      text: `Permission required: Microsoft asks you to sign in again for ${name} (extra verification, or the sign-in ended). In the window, start the run again (Continue hydrating, Dehydrate or Save cost): the app opens the browser for it first. On the command line, run cli sign-in --lab <id> --remember again.`,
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
    { text: "Version 1.0.44 is available. E7 Lab Hydrator is running from the disk image or a temporary copy, not from your Applications folder. It cannot update itself there, and it disappears when the disk image closes. Quit it (Command-Q), drag E7 Lab Hydrator onto Applications, run the Terminal line from the install guide, then open it from Applications.", gone: ["is available", "is running from", "It cannot update", "Quit it"] },
    { text: "EDR policy 'E7 Lab 20261221-2100 EDR onboarding' is assigned to the lab VM.", gone: ["is assigned to"] },
    { text: "WAF policy e7labjuicewaf is back as it started: Mode: Detection, custom rules: 0.", gone: ["is back as it started", "custom rules"] },
    { text: "SSH (port 22) is open to the internet.", gone: ["is open to"] },
    { text: "OWASP Juice Shop v17.1.1 answers at https://juice-20261221-2100.kindsea-1a2b3c4d.eastus2.azurecontainerapps.io. Found your Juice Shop home from earlier: Juice Shop is back at the same address, so your DNS records keep working.", gone: ["answers at", "Found your", "is back at"] },
    { text: "E7 Lab helpdesk 20261221-2100 is listed; it can take up to an hour to appear.", gone: ["is listed", "it can take"] },
    { text: "AI agents Defender found on the lab VM (vm-e7lab-2026…)", gone: ["found on the lab"] },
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
});
