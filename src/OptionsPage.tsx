import { useEffect, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import costs from "./costs.json";
import { frontDoorUsd, juiceHostName, juiceWafHostName, monthlyEstimate, needsDomain, optionProblems, optionsForm, targetsZone, withDefaultOptions, withRecommendedLicense, withSavedOptions, withVm, withoutDomainOptions } from "./lab-options";
import { Icon } from "./ui";
import { KeyText } from "./components/KeyText";
import { BorrowLicenses } from "./components/BorrowLicenses";
import { T, t, tx } from "./i18n";
import type { LabOptions, LabProfile, LicenseSku, Operation, PersonaInfo } from "./types";
import { BrandChip, Heading, More } from "./components/PageParts";

/** A Windows time zone ID (what the Azure shutdown schedule takes) and its label, from the app (timezone.rs). */
type TimeZoneChoice = { id: string; label: string };
/** Friendly names of the licenses a lab usually uses, by part number. */
const LICENSE_NAMES: Record<string, string> = {
  SPE_E7: "Microsoft 365 E7", Microsoft_365_E7: "Microsoft 365 E7", SPE_E5: "Microsoft 365 E5", SPE_E3: "Microsoft 365 E3",
  ENTERPRISEPREMIUM: "Office 365 E5", ENTERPRISEPACK: "Office 365 E3", EMSPREMIUM: "Enterprise Mobility + Security E5",
  IDENTITY_THREAT_PROTECTION: "Microsoft 365 E5 Security", INFORMATION_PROTECTION_COMPLIANCE: "Microsoft 365 E5 Compliance",
  Microsoft_365_Copilot: "Microsoft 365 Copilot", DEVELOPERPACK_E5: "Microsoft 365 E5 Developer",
};
const licenseName = (part: string) => LICENSE_NAMES[part] ? `${LICENSE_NAMES[part]} (${part})` : part;
const REGIONS = ["eastus", "eastus2", "westus2", "westus3", "centralus", "northeurope", "westeurope", "uksouth", "swedencentral", "koreacentral", "japaneast", "southeastasia", "australiaeast"];
const VM_SIZES = ["Standard_D4s_v5", "Standard_D4s_v3", "Standard_D2s_v5", "Standard_D8s_v5"];
/** Calls the gateway lets through to the weather server every 5 minutes (engine/mcp.rs CALL_LIMIT). */
const MCP_CALL_LIMIT = 60;

/** The IANA zone this computer reports, which the app maps to a Windows ID for a new lab. */
function browserZone(): string | null {
  try { return Intl.DateTimeFormat().resolvedOptions().timeZone ?? null; } catch { return null; }
}

export function OptionsPage({ lab, running = null, onSaved, onError }: { lab: LabProfile; /** What this window runs: the app takes no new options meanwhile. */ running?: Pick<Operation, "kind" | "label"> | null; onSaved: (lab: LabProfile) => void; onError: (value: unknown) => void }) {
  // What the form shows, kept with what the page chose by itself: the saved
  // options it last took, or a new lab's defaults and recommended license.
  // A save made elsewhere while the page is open (the command line, seen
  // when the window comes back to the front) is followed while the two read
  // the same, so Save here does not put the older ones back; what you
  // changed on the page meanwhile stays.
  const [form, setForm] = useState(() => optionsForm(lab.options));
  const options = form.shown;
  const setOptions = (shown: LabOptions) => setForm(previous => ({ ...previous, shown }));
  useEffect(() => { setForm(previous => withSavedOptions(previous, lab.options)); }, [lab.options]);
  const [skus, setSkus] = useState<LicenseSku[] | null>(null);
  const [skuError, setSkuError] = useState<string | null>(null);
  const [personas, setPersonas] = useState<PersonaInfo[]>([]);
  const [zones, setZones] = useState<TimeZoneChoice[]>([]);
  const [busy, setBusy] = useState(false);
  /** The options a new lab starts with could not be read; `attempt` counts the tries. */
  const [noStart, setNoStart] = useState(false);
  const [attempt, setAttempt] = useState(0);

  // A lab with no saved options yet. The tenant is read for the lab and for
  // this, not for the options object: the saved labs are read again whenever
  // the window comes back to the front, and that must not read it all again.
  const isNew = !lab.options;
  useEffect(() => {
    invoke<PersonaInfo[]>("persona_catalog").then(setPersonas).catch(onError);
    invoke<TimeZoneChoice[]>("time_zones").then(setZones).catch(onError);
    // A new lab starts in this computer's time zone; an empty zone (not in
    // the list) makes the user choose one before saving. Options saved
    // meanwhile (the command line) were taken already: the defaults do not
    // replace them.
    if (isNew) invoke<LabOptions>("default_options", { browserZone: browserZone() }).then(defaults => setForm(previous => withDefaultOptions(previous, defaults))).catch(value => { setNoStart(true); onError(value); });
    invoke<LicenseSku[]>("list_license_skus", { labId: lab.labId }).then(list => {
      setSkus(list);
      // An earlier read that failed no longer counts: its notice goes, and Borrow licenses is back.
      setSkuError(null);
      // Only a new lab gets the recommended license: saved options keep
      // their choice, Don't assign licenses included, also when they were
      // saved after this read started.
      const pick = list.find(item => item.recommended);
      if (pick) setForm(previous => withRecommendedLicense(previous, pick.skuId));
    }).catch(value => { setSkus([]); setSkuError(String(value)); });
  }, [lab.labId, isNew, onError, attempt]);

  if (!options) return noStart
    ? <div className="empty-state"><Icon name="info" size={24} /><span>{t("The options a new lab starts with could not be read.")}</span>
      <button className="button" type="button" onClick={() => { setNoStart(false); setAttempt(previous => previous + 1); }}>{t("Try again")}</button></div>
    : <div className="empty-state working-now"><Icon name="refresh" size={30} spin /><span>{t("Getting the lab options ready…")}</span></div>;
  const set = <K extends keyof LabOptions>(key: K, value: LabOptions[K]) => setOptions({ ...options, [key]: value });
  const problems = optionProblems(options);
  // A new lab's license is recommended from this list: saved before it is
  // read, the lab would have none.
  const wait = running?.kind === "update" ? t("{operation} is running, and the app restarts when it ends. Change the options after that.", { operation: tx(running.label) })
    : running ? t("{operation} is running. You can save when it ends; what you changed here stays on this page.", { operation: tx(running.label) })
    : isNew && skus === null ? t("You can save once the tenant's licenses are read.") : null;
  const shutdown = /^\d{4}$/.test(options.shutdownTime) ? `${options.shutdownTime.slice(0, 2)}:${options.shutdownTime.slice(2)}` : "";
  const knownZone = zones.some(zone => zone.id === options.timeZone);

  async function save(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    try { onSaved(await invoke<LabProfile>("save_options", { labId: lab.labId, options })); } catch (value) { onError(value); } finally { setBusy(false); }
  }

  return <form onSubmit={save}>
    <Heading kicker={t("Lab options")} title={t("Shape the lab.")} text={t("The defaults suit most labs: go to the end of this page and choose Save and review the plan. Saving builds nothing; Hydrate shows the plan first. With the options below, the lab costs about US${amount} a month in Azure.", { amount: monthlyEstimate(options) })} />
    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="entra-roles-and-administrators" icon="people" /><h2>{t("Personas")}</h2></div>
      <p className="panel-copy"><T text="Test accounts named {pattern}, each in the lab group with the roles below. Role assignments are time-bound (30 days) and removed by Dehydrate." pattern={<code>lab-…@{lab.defaultDomain || t("your-domain")}</code>} /></p>
      <div className="persona-grid">{personas.map(persona => <label key={persona.alias} className={`persona-option ${options.personas.includes(persona.alias) ? "on" : ""}`}>
        <input type="checkbox" checked={options.personas.includes(persona.alias)} onChange={event => set("personas", event.target.checked ? [...options.personas, persona.alias] : options.personas.filter(alias => alias !== persona.alias))} />
        <div><strong>{tx(persona.displayName)}</strong><span>{tx(persona.purpose)}</span>{persona.directoryRoles.length > 0 && <span className="role-tags">{persona.directoryRoles.map(role => <em key={role}>{role}</em>)}</span>}</div>
      </label>)}</div>
      <label className="field">{t("License for personas")}<select value={options.licenseSkuId} onChange={event => set("licenseSkuId", event.target.value)}>
        <option value="">{t("Don't assign licenses")}</option>
        {(skus ?? []).map(sku => <option key={sku.skuId} value={sku.skuId}>{sku.recommended ? t("{license}, {count} free, recommended", { license: licenseName(sku.skuPartNumber), count: sku.available }) : t("{license}, {count} free", { license: licenseName(sku.skuPartNumber), count: sku.available })}</option>)}
      </select><KeyText as="span" className="field-hint">{skus === null ? t("Loading the tenant's licenses…") : t("E7 (or E5 plus add-ons) unlocks Defender, Purview, Intune and Agent 365 features for the personas.")}</KeyText></label>
      {(() => {
        if (skus === null) return null;
        if (skuError) return <div className="notice turn"><Icon name="warning" size={17} /><KeyText as="div">{t("Could not read the tenant's licenses ({error}). Choose Save and review the plan to go on without licenses, or sign in again on Connect and reopen Lab options.", { error: tx(skuError) })}</KeyText></div>;
        if (!options.licenseSkuId) return <div className="notice turn"><Icon name="warning" size={17} /><KeyText as="div">{t("Personas get no license, so Defender, Purview, Intune and Agent 365 features stay off for them. Choose a license if the tenant has one.")}</KeyText></div>;
        return <BorrowLicenses labId={lab.labId} options={options} mode="options" locked={busy} onLenders={ids => set("licenseLenders", ids)} onError={onError} />;
      })()}
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="azure-virtual-desktop" icon="device" /><h2>{t("Test VM")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={options.includeVm} onChange={event => setOptions(withVm(options, event.target.checked))} />{t("Create an Entra-joined Windows 11 VM, enrolled in Intune and reachable through Azure Virtual Desktop")}</label>
      <div className="field-row">
        <label className="field">{t("Azure region")}<input value={options.region} onChange={event => set("region", event.target.value.trim())} list="regions" spellCheck={false} /><datalist id="regions">{REGIONS.map(region => <option key={region} value={region} />)}</datalist>
          <KeyText as="span" className="field-hint">{t("Where the lab's Azure resources live. Pick one from the list, near you; eastus2 suits most labs.")}</KeyText></label>
        <label className="field">{t("VM size")}<input value={options.vmSize} onChange={event => set("vmSize", event.target.value.trim())} list="vm-sizes" spellCheck={false} disabled={!options.includeVm} /><datalist id="vm-sizes">{VM_SIZES.map(size => <option key={size} value={size} />)}</datalist>
          <KeyText as="span" className="field-hint">{t("Keep the default unless told otherwise: about US$60 a month with the daily shutdown below. Changing it on a built lab does not resize the VM.")}</KeyText></label>
      </div>
      <fieldset className="choice-cards" disabled={!options.includeVm}>
        <legend>{t("Desktop type")}</legend>
        <label className={`choice-card ${options.singleSession ? "on" : ""}`}><input type="radio" name="desktop" checked={!!options.singleSession} onChange={() => set("singleSession", true)} />
          <span><strong>{t("Single-session (recommended)")}</strong>{t("One person at a time, with the Global Secure Access client installed, so every lab feature works. Same VM size and cost.")}</span></label>
        <label className={`choice-card ${!options.singleSession ? "on" : ""}`}><input type="radio" name="desktop" checked={!options.singleSession} onChange={() => set("singleSession", false)} />
          <span><strong>{t("Multi-session")}</strong>{t("You and up to three lab users at once, but the Global Secure Access client can't run on it, so that step is skipped.")}</span></label>
        <small>{t("Changing this on a built lab rebuilds the VM on the next Hydrate (about 15 minutes); anything installed on the VM is lost.")}</small>
      </fieldset>
      <div className="field-row">
        <label className="field">{t("Daily shutdown")}<input type="time" value={shutdown} onChange={event => set("shutdownTime", event.target.value.replace(":", ""))} disabled={!options.includeVm} required />
          <KeyText as="span" className="field-hint">{t("The VM switches itself off at this time every day to save money. Start it again from VM and users > Start the VM.")}</KeyText></label>
        <label className="field">{t("Time zone")}<select value={options.timeZone} onChange={event => set("timeZone", event.target.value)} disabled={!options.includeVm}>
          {!knownZone && <option value={options.timeZone}>{options.timeZone || t("Choose a time zone")}</option>}
          {zones.map(zone => <option key={zone.id} value={zone.id}>{zone.label}</option>)}
        </select></label>
      </div>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="device-security-windows" icon="agent" /><h2>{t("AI agents on the VM")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.vmAgents && options.includeVm} disabled={!options.includeVm} onChange={event => set("vmAgents", event.target.checked)} />{t("Install Claude Desktop and OpenClaw on the VM, so Defender has AI agents to discover")}</label>
      <StaysNote was={lab.options?.vmAgents && lab.options.includeVm} now={options.vmAgents && options.includeVm} text={t("Turning this off uninstalls nothing. If Hydrate already installed them, both stay on the VM, and Intune installs them again on a VM that is built again, until Dehydrate lab removes the lab's Intune script.")} />
      <span className="field-hint"><T text="Cost: nothing extra. Claude Desktop asks each person to sign in with their own Claude account. OpenClaw runs without an AI model until someone connects one ({command} on the VM). Dehydrate removes the Intune script, and both apps go with the VM." command={<code>openclaw onboard</code>} /></span>
      <More><KeyText>{t("Intune installs both for every user of the VM, the way you would roll them out to real devices, and both start when someone signs in. If Intune has not done it within 10 minutes, the app installs them on the VM itself with Azure Run Command, then checks that they are there and that OpenClaw starts. Defender lists them under Assets > AI agents after someone has signed in to the VM; that can take a few hours.")}</KeyText></More>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="foundry-agent-service" icon="agent" /><h2>{t("MCP server behind Azure AI Gateway")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.mcpGateway} onChange={event => set("mcpGateway", event.target.checked)} />{t("Run a weather MCP server, publish it through Azure AI Gateway, and give the lab agent its tool")}</label>
      <StaysNote was={lab.options?.mcpGateway} now={options.mcpGateway} text={t("Turning this off removes nothing. If Hydrate already built the weather MCP server and its gateway, they stay in the lab and keep costing about US$6 a month until Save cost or Dehydrate lab removes them.")} />
      <KeyText className="panel-copy">{t("Shows how a company decides which AI agent may use which tool. The sample agent gets a weather tool, and every call goes through the gateway.")}</KeyText>
      <KeyText className="panel-copy">{t("Cost: about US$6 a month for the weather server, which always runs so the agent answers at once. From 1 January 2027, a gateway that passes 10,000 requests in a month also costs US$500 for that month. Remove both with Dehydrate or Save cost when you stop.")}</KeyText>
      <More><KeyText>{t("Optional. MCP (Model Context Protocol) is a standard way to give an AI agent a tool it can call, here a weather lookup. Azure AI Gateway is the checkpoint that decides which agent may call which tool. Turn it off if you will not show agent tool governance.")}</KeyText><KeyText>{t("The server has one tool, current weather from Open-Meteo, and runs in an Azure Container App with one copy always on (about US$6 a month), so the agent answers at once in Copilot and Teams. Azure AI Gateway allows only that tool and at most {limit} calls every 5 minutes, about ten questions. The lab's Foundry agent calls it with its own Entra agent identity. Agent 365 lists it once a Global Administrator connects Microsoft Azure under Agents > Settings > Gateways; the app shows you where.", { limit: MCP_CALL_LIMIT })}</KeyText><KeyText>{t("The weather server is one copy of 0.25 vCPU and 0.5 GiB, always on, at Azure's idle rate. Azure AI Gateway gives 10,000 free requests a month per subscription, counted across all its gateways, and from 1 January 2027 a gateway that passes 10,000 requests in a month costs US$500 for that month. The limit slows a runaway caller but does not cap the month, so remove the gateway with Dehydrate or Save cost when you are not using it; the plan names any other gateway the subscription has. Dehydrate removes the server and the gateway; the Agent 365 connection is tenant-wide and Dehydrate asks about it.")}</KeyText></More>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="foundry-agent-service" icon="agents" /><h2>{t("Sample agent in Teams and Microsoft 365 Copilot")}</h2></div>
      <KeyText className="panel-copy">{t("Chat with the lab's agent in Teams and Copilot too, not only on Agent chat.")}</KeyText>
      <label className="check-line"><input type="checkbox" checked={!!options.agentOrgShare} onChange={event => set("agentOrgShare", event.target.checked)} />{t("Share the sample agent with your organization: everyone in the tenant, once you approve it in the Microsoft 365 admin center")}</label>
      <KeyText as="span" className="field-hint">{t("Cost: nothing extra; each answer uses a fraction of a cent of model tokens. Dehydrate deletes the agent with its Entra agent blueprint and its copies in your organization's Teams apps, and lists anything left to remove by hand.")}</KeyText>
      <More><KeyText>{t("Hydrate publishes the lab's Foundry agent to Teams and Microsoft 365 Copilot, so you can chat with it there as well as on Agent chat. You see it at once, under Agents in Copilot and Apps in Teams. With the box above ticked, the rest of your organization sees it too, once you approve it in the Microsoft 365 admin center; without it, only you do.")}</KeyText></More>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="security" icon="shield" /><h2>{t("Pen test web app (OWASP Juice Shop)")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.juiceShop} onChange={event => setOptions(event.target.checked ? { ...options, juiceShop: true } : { ...options, juiceShop: false, juiceWaf: false, dvwa: false, webgoat: false, easm: false })} />{t("Run OWASP Juice Shop, a web app that is vulnerable on purpose, as the target of Perception's Web App Pen Test Agent")}</label>
      <StaysNote was={lab.options?.juiceShop} now={options.juiceShop} text={t("Turning this off removes nothing. If Hydrate already built Juice Shop, it stays open to the internet and keeps costing about US${amount} a month until Save cost or Dehydrate lab removes it.", { amount: costs.juice })} />
      <KeyText className="panel-copy">{t("A web app that is weak on purpose, for Perception to attack and report on. It is kept apart from the rest of the lab.")}</KeyText>
      <KeyText className="panel-copy">{t("Cost: about US${quiet} a month while quiet, up to about US${busy} if it is busy all month. Remove it with Dehydrate or Save cost when you stop; the empty home costs nothing.", { quiet: costs.juice, busy: costs.juiceBusy })}</KeyText>
      {options.juiceShop && <div className="notice turn"><Icon name="warning" size={17} /><KeyText as="div">{t("Juice Shop is open to the internet and vulnerable on purpose. Test only this lab's copy, and only with tools you are allowed to use; proving that you own the domain does not replace that permission.")}</KeyText></div>}
      <div className="field-row">
        <label className="field">{t("Your domain")}<input value={options.juiceDomain ?? ""} onChange={event => set("juiceDomain", event.target.value.trim().toLowerCase())} placeholder="contoso.com" spellCheck={false} disabled={!options.juiceShop} />
          <KeyText as="span" className="field-hint">{t("A domain whose DNS you control (Cloudflare, GoDaddy, Azure DNS or your company's DNS team). Leave both fields empty to use only Juice Shop's Azure address: enough to open it, not for Perception.")}</KeyText></label>
        <label className="field">{t("Host name")}<input value={options.juiceHost ?? ""} onChange={event => set("juiceHost", event.target.value.trim().toLowerCase())} placeholder="juice" spellCheck={false} disabled={!options.juiceShop} />
          <KeyText as="span" className="field-hint">{juiceHostName(options) ? t("Perception tests {address}.", { address: `https://${juiceHostName(options)}` }) : t("One word, such as juice. A bare domain can't point at Juice Shop, so a host name is needed.")}</KeyText></label>
      </div>
      <label className="field">{t("Perception token (optional)")}<input value={options.juiceToken ?? ""} onChange={event => set("juiceToken", event.target.value.trim())} placeholder={t("Paste it now or later on the Hydrate page")} spellCheck={false} autoComplete="off" disabled={!options.juiceShop} />
        <KeyText as="span" className="field-hint">{t("Perception shows it when you add the host name under Approved targets. The app then checks that your _msft-verify TXT record holds it.")}</KeyText></label>
      <More><KeyText>{t("Optional. Perception's Web App Pen Test Agent tests only web apps on the internet whose host name you control. Juice Shop runs in its own Azure Container Apps environment, the Juice Shop home (a resource group of its own, outside the lab), always on, with no Azure identity and no secrets, so a break-in reaches nothing else of the lab. Dehydrate removes Juice Shop but keeps the home, free while empty, so the next Hydrate brings it back at the same address and your DNS records keep working. Turn it off if you will not run Perception's pen test.")}</KeyText><KeyText>{t("With a host name, Hydrate shows three DNS records (a CNAME and two TXT) to add at your DNS provider; the app never asks for a DNS login. It reads them back through public DNS (Cloudflare's resolver, or Google's), which sees the host name, then connects it with Azure's free certificate. You add the records once: Dehydrate removes Juice Shop and keeps its home and certificate, so they keep working next time. If you choose Remove for the home in Dehydrate, it lists the records for you to remove.")}</KeyText></More>

      <h3 className="subhead">{t("Juice Shop behind Azure WAF")}</h3>
      <label className="check-line"><input type="checkbox" checked={!!options.juiceWaf} onChange={event => set("juiceWaf", event.target.checked)} disabled={!options.juiceShop && !options.juiceWaf} />{t("Also run a second Juice Shop behind Azure Front Door's web application firewall, for the WAF part of Perception's Protect web app")}</label>
      <StaysNote was={lab.options?.juiceWaf} now={options.juiceWaf} text={t("Turning this off removes nothing. If Hydrate already built the second Juice Shop and its Azure Front Door, they stay and keep costing about US${amount} a month until Save cost or Dehydrate lab removes them.", { amount: (lab.options?.juiceWafTier === "premium" ? costs.frontDoorPremium : costs.frontDoorStandard) + costs.juice })} />
      <KeyText className="panel-copy">{t("The same app behind a web application firewall (WAF). Compare what the firewall stops, and let Perception write rules for it.")}</KeyText>
      <KeyText className="panel-copy">{t("Cost: about US${total} a month: Front Door {tier} US${frontDoor} and the second Juice Shop US${juice}. Dehydrate removes Front Door unless you choose to keep it; Save cost removes it too.", {
        total: frontDoorUsd(options) + costs.juice,
        tier: options.juiceWafTier === "premium" ? "Premium" : "Standard",
        frontDoor: frontDoorUsd(options),
        juice: costs.juice,
      })}</KeyText>
      <More><KeyText>{t("Optional, to compare. Perception's Web App Risk Reduction Agent changes only Azure Front Door WAF policies. The second Juice Shop answers at its own host name through Front Door, whose WAF policy starts in Detection mode with no custom rules; the agent may change that policy alone, after you approve. Reset WAF on Web app attack and defense puts it back as it started. The first Juice Shop stays without a WAF, so you can compare the two. Front Door and its policy live in a resource group of their own, outside the lab.")}</KeyText></More>
      <div className="field-row">
        <label className="field">{t("Host name behind the WAF")}<input value={options.juiceWafHost ?? ""} onChange={event => set("juiceWafHost", event.target.value.trim().toLowerCase())} placeholder={(options.juiceHost ?? "").trim() ? `${(options.juiceHost ?? "").trim().toLowerCase()}-waf` : "juice-waf"} spellCheck={false} disabled={!options.juiceWaf} />
          <KeyText as="span" className="field-hint">{juiceWafHostName(options) ? t("Perception tests {address}.", { address: `https://${juiceWafHostName(options)}` }) : t("Under the same domain as Juice Shop. Leave it empty for Juice Shop's host name with -waf.")}</KeyText></label>
        <label className="field">{t("Front Door tier")}<select value={options.juiceWafTier === "premium" ? "premium" : "standard"} onChange={event => set("juiceWafTier", event.target.value)} disabled={!options.juiceWaf}>
          <option value="standard">{t("Standard: custom WAF rules (about US${amount} a month)", { amount: costs.frontDoorStandard })}</option>
          <option value="premium">{t("Premium: also Microsoft's managed rule sets and bot protection (about US${amount} a month)", { amount: costs.frontDoorPremium })}</option>
        </select><KeyText as="span" className="field-hint">{t("With Standard, the agent can add custom rules and switch the policy to Prevention, but not turn on Microsoft's managed rule sets.")}</KeyText></label>
      </div>
      <label className="field">{t("Perception token for the host name behind the WAF (optional)")}<input value={options.juiceWafToken ?? ""} onChange={event => set("juiceWafToken", event.target.value.trim())} placeholder={t("Paste it now or later on the Hydrate page")} spellCheck={false} autoComplete="off" disabled={!options.juiceWaf} />
        <KeyText as="span" className="field-hint">{t("Perception gives each host name its own token: add this one under Approved targets separately.")}</KeyText></label>

      <h3 className="subhead">{t("More vulnerable web apps (DVWA and WebGoat)")}</h3>
      <label className="check-line"><input type="checkbox" checked={!!options.dvwa} onChange={event => set("dvwa", event.target.checked)} disabled={!options.dvwa && !(options.juiceShop && juiceHostName(options))} />{t("Run DVWA: a PHP app with the classic holes, open without a sign-in, so a pen test reaches all of it")}</label>
      <label className="check-line"><input type="checkbox" checked={!!options.webgoat} onChange={event => set("webgoat", event.target.checked)} disabled={!options.webgoat && !(options.juiceShop && juiceHostName(options))} />{t("Run WebGoat: OWASP's Java app of security lessons, behind a sign-in where anyone can register")}</label>
      <StaysNote was={lab.options?.dvwa || lab.options?.webgoat} now={(options.dvwa || !lab.options?.dvwa) && (options.webgoat || !lab.options?.webgoat)} text={t("Turning one off removes nothing. If Hydrate already built it, it stays open to the internet and keeps costing money until Save cost or Dehydrate lab removes it. To pause it, stop it on Web app attack and defense.")} />
      <KeyText className="panel-copy">{t("Two more web apps that are weak on purpose, without a firewall. Test them with Perception or a tool of your own. They are kept apart from the rest of the lab.")}</KeyText>
      <KeyText className="panel-copy">{t("Cost: about US${network} a month for the isolated network, and about US${app} a month for each app. Dehydrate and Save cost remove them.", { network: costs.targetsNetwork, app: costs.target })}</KeyText>
      <More><KeyText>{t("Optional, off until you choose them. Neither has a WAF, and the app does not tell Defender EASM about them: it finds them by itself, and you then pen test them with Perception or a tool of your own. Both run in a resource group and a private network of their own, with no Azure identity and no secrets. The network lets out only what Azure needs to start them (its own name servers and a few Microsoft services), so a break-in does not reach the rest of the lab.")}</KeyText></More>
      {(options.dvwa || options.webgoat) && <div className="notice turn"><Icon name="warning" size={17} /><KeyText as="div">{t("Anyone on the internet can open these apps and break into them; that is what they are for. Put nothing of your own in them, and test only with tools you are allowed to use.")}</KeyText></div>}
      <div className="field-row">
        <label className="field">{t("Name for their host names")}<input value={options.targetsLabel ?? ""} onChange={event => set("targetsLabel", event.target.value.trim().toLowerCase())} placeholder="lab" spellCheck={false} disabled={!options.dvwa && !options.webgoat} />
          <KeyText as="span" className="field-hint">{targetsZone(options) ? t("The apps answer at {dvwa} and {webgoat}. Hydrate shows four NS records for {zone} to add once at your DNS provider; the app keeps every other record itself.", { dvwa: `dvwa.${targetsZone(options)}`, webgoat: `webgoat.${targetsZone(options)}`, zone: targetsZone(options) }) : t("Needs Juice Shop with your own domain and host name: the apps get host names under the same domain.")}</KeyText></label>
        <label className="field">{t("Pen test tool's address (optional)")}<input value={options.targetsCallback ?? ""} onChange={event => set("targetsCallback", event.target.value.trim())} placeholder={t("None: no call back")} spellCheck={false} autoComplete="off" disabled={!options.dvwa && !options.webgoat} />
          <KeyText as="span" className="field-hint">{t("Only for a tool that needs the app to call back, such as for a reverse shell: the one public IPv4 address the apps may then connect to. Every tool can reach the apps without it.")}</KeyText></label>
      </div>
      <div className="field-row">
        <label className="field">{t("Perception token for {app} (optional)", { app: "DVWA" })}<input value={options.dvwaToken ?? ""} onChange={event => set("dvwaToken", event.target.value.trim())} spellCheck={false} autoComplete="off" disabled={!options.dvwa} />
          <KeyText as="span" className="field-hint">{t("With Defender EASM on, Web app attack and defense asks for it when you start a pen test and writes the DNS record at once. Pasted here, the next Hydrate writes it. You add nothing to your DNS.")}</KeyText></label>
        <label className="field">{t("Perception token for {app} (optional)", { app: "WebGoat" })}<input value={options.webgoatToken ?? ""} onChange={event => set("webgoatToken", event.target.value.trim())} spellCheck={false} autoComplete="off" disabled={!options.webgoat} />
          <KeyText as="span" className="field-hint">{t("Perception's pen test sees only what is in front of WebGoat's sign-in, unless you start it in the Defender portal and give it an account you registered in WebGoat.")}</KeyText></label>
      </div>

      <h3 className="subhead">{t("External attack surface (Defender EASM)")}</h3>
      <label className="check-line"><input type="checkbox" checked={!!options.easm} onChange={event => set("easm", event.target.checked)} disabled={!options.easm && !(options.juiceShop && juiceHostName(options))} />{t("Let Microsoft Defender EASM look at the lab from the internet, and hand what it finds to Perception's pen test")}</label>
      <StaysNote was={lab.options?.easm} now={options.easm} text={t("Turning this off removes nothing. If Hydrate already made the EASM workspace, it stays and EASM keeps billing what it confirms until Save cost or Dehydrate lab removes it.")} />
      <KeyText className="panel-copy">{t("Shows the lab the way an attacker on the internet sees it, and lets you start a pen test from there.")}</KeyText>
      <KeyText className="panel-copy">{t("Cost: free for the first 30 days, then about US$2 a month (US$0.011 a day for each host, domain or address EASM confirms). Dehydrate and Save cost remove the EASM workspace.")}</KeyText>
      {options.juiceShop && juiceHostName(options)
        ? <More><KeyText>{t("Optional. Defender External Attack Surface Management (EASM) finds what the lab shows to the internet: its host names, their addresses and certificates. It starts only from the lab's own host names, never from the whole domain. Web app attack and defense then lists what it found. From there you start Perception's pen test on any of them, or Protect web app on the one behind the WAF.")}</KeyText><KeyText>{t("Hydrate makes one EASM workspace in the lab's resource group, in a region EASM offers (East US for East US 2), and runs a weekly discovery. Discovery can take a few hours; it does not hold up the rest of Hydrate. Anything EASM confirms that is not the lab's is set aside, so it is not billed.")}</KeyText></More>
        : <KeyText as="span" className="field-hint">{t("Needs Juice Shop with your own domain and host name: EASM starts from those host names.")}</KeyText>}
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="security" icon="search" /><h2>{t("New threat articles")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.threatArticles} onChange={event => set("threatArticles", event.target.checked)} />{t("Start Perception's Protect against a threat by itself when Microsoft publishes a threat article")}</label>
      <KeyText className="panel-copy">{t("Runs Protect against a threat for you when Microsoft publishes a new threat article, at most once a day. The app has to be open and signed in.")}</KeyText>
      <KeyText className="panel-copy">{t("Cost: Perception bills each run it starts, up to one a day. Perception cost this month, on Overview, shows what the runs come to.")}</KeyText>
      <More><KeyText>{t("Optional, and off until you choose it. The Defender portal cannot start this playbook by itself. While this app is open and you are signed in, it looks every hour for a new threat article on the Microsoft Security Blog and starts the playbook on it, as you. It starts at most one run a day, never two on one article, and none when you ran the playbook yourself in the last 24 hours.")}</KeyText></More>
      <KeyText as="span" className="field-hint">{t("Nothing is built in Azure for it, and it takes effect as soon as you save. Save cost and Dehydrate lab turn it off. You see its runs in the Defender portal under Perception > Sessions.")}</KeyText>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="security" icon="pulse" /><h2>{t("Perception scenarios")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.perceptionScenarios} onChange={event => set("perceptionScenarios", event.target.checked)} />{t("Give Perception's playbooks something to find: test alerts, and a few Azure resources set up wrong on purpose")}</label>
      <StaysNote was={lab.options?.perceptionScenarios} now={options.perceptionScenarios} text={t("Turning this off removes nothing. If Hydrate already built the scenario, its resources and the Defender plans it turned on for the subscription stay and keep costing money until Save cost or Dehydrate lab removes them.")} />
      <KeyText className="panel-copy">{t("Sets up a few cloud resources wrong on purpose and sends test alerts, so Perception's playbooks have something real to find.")}</KeyText>
      <KeyText className="panel-copy">{t("Cost: about US${scenario} a month for the scenario's resources. Defender CSPM adds about US${cspm} a month for each server, storage account and database in the whole subscription, and Defender for Key Vault about US$0.25 a month for each key vault; the plan shows the total for your subscription. Dehydrate and Save cost remove the resources and put both plans back the way they were.", { scenario: costs.scenario, cspm: costs.cspmEach })}</KeyText>
      <KeyText as="span" className="field-hint">{t("If Azure has no small server size open to your subscription in the lab's region, the app builds the next size that fits, which can raise the scenario's resources to about US${most} a month. The plan shows the price before anything is built.", { most: costs.scenarioMost })}</KeyText>
      <More><KeyText>{t("Optional, for studying and demonstrating Perception. Hydrate builds a small Linux web server, a storage account and a key vault in a resource group of their own, set up wrong the way real ones often are: SSH open to the internet, a library with a known critical vulnerability on the server (a file only: nothing runs it), and a managed identity with more rights than it needs that reaches the key vault's secret and a made-up customer export. Only what the subscription's Azure Policy allows is set up; Perception playbooks says what was not. It turns on Defender CSPM and Defender for Key Vault on the subscription, then sends test signals: Defender for Endpoint's detection test on the lab VM, Defender for Cloud's sample alerts and one harmless test phish, mailed to your own mailbox. Perception playbooks lists Perception's playbooks with what to give each one.")}</KeyText><KeyText>{t("The web server allows no password and has a key nobody holds, so nobody can sign in to it. The storage container is empty and the key vault holds one made-up secret. Attack paths appear after Defender's first agentless scan, which runs once a day.")}</KeyText></More>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="entra-id" icon="people" /><h2>{t("Active Directory and Defender for Identity")}</h2></div>
      <label className="check-line"><input type="checkbox" checked={!!options.identity} onChange={event => set("identity", event.target.checked)} />{t("Build a small Active Directory domain watched by Defender for Identity, for Perception's identity playbooks")}</label>
      <StaysNote was={lab.options?.identity} now={options.identity} text={t("Turning this off removes nothing. If Hydrate already built the domain, its two servers stay and keep costing about US${amount} a month until you choose Remove Active Directory, Save cost or Dehydrate lab on the Dehydrate page.", { amount: costs.identity })} />
      <KeyText className="panel-copy">{t("An Active Directory of the lab's own with weak spots on purpose, watched by Defender for Identity, to practice identity attacks.")}</KeyText>
      <KeyText className="panel-copy">{t("Cost: about US${amount} a month for the two servers, their disks and Defender for Servers Plan 1 on each; both run around the clock. Dehydrate and Save cost remove them.", { amount: costs.identity })}</KeyText>
      <KeyText as="span" className="field-hint">{t("If Azure has none of the smaller server sizes open to your subscription in the lab's region, or the subscription already has Defender for Servers Plan 2, it can come to about US${most} a month. The plan shows the price before anything is built.", { most: costs.identityMost })}</KeyText>
      <More><KeyText>{t("Optional. Defender for Identity watches Active Directory domain controllers, which a cloud-only tenant does not have. Hydrate builds a domain of the lab's own, in a resource group of its own: a domain controller and a member server, both Windows Server 2025, on a private network that nothing on the internet reaches. Defender for Endpoint covers both through Defender for Servers, and Defender for Identity's sensor runs on the domain controller. The domain has a few weak spots set up on purpose (an admin whose password never expires, an unused admin, an admin service account open to Kerberoasting, a server trusted for unconstrained delegation), and Hydrate sends Active Directory signals from the member server: reconnaissance, a small password spray and a honeytoken sign-in. The Active Directory page shows it all.")}</KeyText><KeyText>{t("The first build takes about an hour and a half: the domain controller restarts while it becomes one, and Defender for Identity can take up to an hour to switch its sensor on. Nobody signs in to the servers: the app works on them through Azure Run Command, and their passwords are random and kept nowhere.")}</KeyText></More>
    </section>

    <section className="panel form-panel">
      <div className="panel-title"><BrandChip brand="cost-budgets" icon="billing" /><h2>{t("Budget")}</h2></div>
      <label className="field">{t("Monthly budget alert (US$)")}<input type="number" min={10} max={5000} value={options.budgetUsd} onChange={event => set("budgetUsd", Number(event.target.value))} />
        <KeyText as="span" className="field-hint">{t("With the options above, the lab costs about US${amount} a month in Azure. Licenses, Perception's runs and Defender plans billed for the whole subscription are not in it; the plan shows each cost before anything is built.", { amount: monthlyEstimate(options) })}</KeyText>
        <KeyText as="span" className="field-hint">{t("An Azure budget on the lab resource group emails you at 50%, 80% and 100%. Budgets notify; they do not stop spending.")}</KeyText></label>
      {monthlyEstimate(options) > options.budgetUsd && <div className="notice" role="status"><Icon name="info" size={17} /><KeyText as="div">{t("The budget is below what the lab costs in a normal month, so even its 100% alert will arrive without anything being wrong. Set it above US${amount}.", { amount: monthlyEstimate(options) })}</KeyText></div>}
    </section>

    {problems.length > 0 && <div className="notice"><Icon name="info" size={17} /><KeyText as="div">{problems.map(problem => <KeyText as="div" key={problem}>{problem}</KeyText>)}
      {needsDomain(options) && <div className="form-actions">
        <button className="button small" type="button" onClick={() => setOptions(withoutDomainOptions(options))}>{t("I have no domain: turn these off")}</button>
        <span className="faint">{t("Juice Shop then runs at its Azure address. What needs a domain is turned off: Juice Shop behind Azure WAF, DVWA, WebGoat and Defender EASM. You can turn them on later.")}</span>
      </div>}</KeyText></div>}
    {wait && <div className="notice turn" role="status"><Icon name="hourglass" size={17} /><KeyText as="div">{wait}</KeyText></div>}
    <div className="form-actions end"><button className="button primary" type="submit" disabled={busy || !!wait || problems.length > 0}><Icon name={busy ? "refresh" : "arrow"} size={15} spin={busy} />{t("Save and review the plan")}</button></div>
  </form>;
}

/**
 * Under an option that was on when the lab was last saved and is unticked
 * now: turning it off removes nothing an earlier Hydrate built.
 */
function StaysNote({ was, now, text }: { was: boolean | undefined; now: boolean | undefined; text: string }) {
  return was && !now ? <div className="notice turn" role="status"><Icon name="warning" size={17} /><KeyText as="div">{text}</KeyText></div> : null;
}
