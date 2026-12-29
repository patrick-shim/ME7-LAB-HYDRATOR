export type ScenarioId = "managed_endpoint" | "local_ai" | "security_operations";
export type CheckCategory = "licenses" | "roles" | "connectors" | "payg";
export type CheckStatus =
  | "ready"
  | "missing"
  | "permission_required"
  | "manual_check"
  | "unknown"
  | "not_applicable";

export interface SessionInfo {
  tenantId: string;
  tenantName: string;
  userId: string;
  displayName: string;
  userPrincipalName: string;
  defaultDomain?: string;
}

export interface Subscription {
  id: string;
  displayName: string;
  state: string;
  tenantId: string;
}

export interface SubscriptionList {
  subscriptions: Subscription[];
  warning: string | null;
}

export interface ReadinessCheck {
  id: string;
  title: string;
  category: CheckCategory;
  scenarios: ScenarioId[];
  status: CheckStatus;
  summary: string;
  evidence: string[];
  remediation: string;
  portalUrl: string;
  sourceUrl: string;
  requiredPermissions: string[];
}

export interface ScanReport {
  scannedAt: string;
  tenantId: string;
  subscriptionId: string | null;
  checks: ReadinessCheck[];
  warnings: string[];
}

// ---------------------------------------------------------------- labs

export interface LabOptions {
  region: string;
  vmSize: string;
  licenseSkuId: string;
  personas: string[];
  shutdownTime: string;
  timeZone: string;
  budgetUsd: number;
  includeVm: boolean;
  /** Windows 11 Enterprise single-session (one person at a time; runs the Global Secure Access client). */
  singleSession?: boolean;
  /** Lab option: the weather MCP server behind Azure AI Gateway. */
  mcpGateway?: boolean;
  /** Lab option: Claude Desktop and OpenClaw on the VM, for Defender's AI agent discovery. */
  vmAgents?: boolean;
  /** Lab option: OWASP Juice Shop for Perception's Web App Pen Test Agent. */
  juiceShop?: boolean;
  /** Your own domain for Juice Shop, such as contoso.com. */
  juiceDomain?: string;
  /** The host name label under that domain, such as juice. */
  juiceHost?: string;
  /** You said that the lab goes on without a domain (1.0.78). */
  noDomain?: boolean;
  /** The token Perception shows for the host name under Approved targets. */
  juiceToken?: string;
  /** Lab option: a second Juice Shop behind Azure Front Door's WAF, for Protect web app (1.0.33). */
  juiceWaf?: boolean;
  /** Its host name label; empty: Juice Shop's own with -waf, such as juice-waf. */
  juiceWafHost?: string;
  /** Front Door's tier: "standard" (empty) or "premium". */
  juiceWafTier?: string;
  /** The token Perception shows for the WAF host name under Approved targets. */
  juiceWafToken?: string;
  /** Lab option: DVWA, a vulnerable web app in an isolated network (1.0.64). */
  dvwa?: boolean;
  /** Lab option: WebGoat, beside or instead of DVWA (1.0.64). */
  webgoat?: boolean;
  /** The name under the domain their host names are under; empty: lab. */
  targetsLabel?: string;
  /** The one public IPv4 address the two may connect to; empty: none. */
  targetsCallback?: string;
  /** A domain only the lab uses, which Defender EASM gets whole (1.0.80); empty: none. */
  labDomain?: string;
  /** The contact email address and the organization its registration (WHOIS) shows; empty: not given. */
  labDomainEmail?: string;
  labDomainOrg?: string;
  /** The tokens Perception shows for their host names under Approved targets. */
  dvwaToken?: string;
  webgoatToken?: string;
  /** Lab option: Defender EASM looks at the lab from the internet, from the Juice Shop host names (1.0.50). */
  easm?: boolean;
  /** Lab option: the open app starts Perception's Protect against a threat by itself on a new threat article (1.0.60). */
  threatArticles?: boolean;
  /** The default domain of a tenant that looks like a production one, in which you chose to go on (1.0.52). */
  labTenant?: string;
  /** Users you agreed may lend their license to the lab when too few are free; Dehydrate gives them back. */
  licenseLenders?: string[];
  /** Lab option: publish the sample agent to everyone in the organization (after your approval), not only for you. */
  agentOrgShare?: boolean;
  /** Lab option: signals and Azure resources set up wrong on purpose, for Perception's playbooks (1.0.26). */
  perceptionScenarios?: boolean;
  /** Lab option: an Active Directory domain watched by Defender for Identity (1.0.40). */
  identity?: boolean;
}

/** One of Perception's playbooks, with what this lab gives it (engine/scenarios.rs Playbook). */
export interface Playbook {
  /** The playbook's name in the Defender portal. */
  name: string;
  /** The Perception agents it runs, by their names in the Defender portal. */
  agents: string[];
  /** Each agent's Perception team, in the same order ("" if it has none). */
  teams: ("red" | "blue" | "green" | "")[];
  /** Which part of the lab gives it its input. */
  source: "scenario" | "signals" | "personas" | "juice" | "threat-intelligence" | "none";
  /** What the playbook asks for when you run it. */
  input: string;
  state: "ready" | "waiting" | "partly" | "unavailable";
  /** What to choose or paste, when the lab has it. */
  value: string;
  /** What to pick, or what is still missing. */
  how: string;
  /** Whether the app can start it; Perception offers the others in its portal only. */
  startable: boolean;
}

/** Something the cloud scenario sets up wrong on purpose (engine/scenario_findings.rs FindingView). */
export interface ScenarioFinding {
  id: string;
  /** What it is, in a whole sentence. */
  text: string;
  /** present: there to find; fixed: gone since the build; blocked: never set up here (Azure Policy, or the server could not be set up). */
  state: "present" | "fixed" | "blocked";
  /** Why it is blocked; empty otherwise. */
  note: string;
  /** The resource it is on (ScenarioResource.kind). */
  resource: string;
  /** What it is, told under its resource, in a whole sentence. */
  short: string;
  /** The playbooks that work on it, by name. */
  playbooks: string[];
}

/** A resource the cloud scenario made (engine/scenarios.rs ScenarioResource). */
export interface ScenarioResource {
  kind: "web-server" | "identity" | "vault" | "storage";
  name: string;
  /** The web server's public address; empty for the others. */
  address: string;
}

/** What the last set of signals raised so far, from Defender advanced hunting. */
export interface SignalAlerts {
  signalsAt: string;
  kinds: { kind: "endpoint" | "cloud" | "phish"; count: number; last: string | null; earlier: number }[];
}

/** One thing a set of signals sends (engine/signal_items.rs). */
export interface SignalItem {
  /** endpoint, cloud, phish, or an Active Directory activity. */
  id: string;
  product: string;
  /** The product's short name, such as MDE. */
  short: string;
  sends: string;
  /** The alert to look for; empty when Microsoft names none. */
  raises: string;
  /** What the last set did for it; null when it sent nothing. */
  last: string | null;
}

/** What the practice pages show of the scenario (engine/scenarios.rs ScenarioView). */
export interface ScenarioView {
  chosen: boolean;
  /** The last Reset the scenario did not finish: the scenario is there, the reset is still to do. Missing before 1.0.44. */
  resetUnfinished?: boolean;
  /** The scenario is built, but the web server's set-up did not run through: Continue hydrating runs it alone. Missing before 1.0.44. */
  setUpUnfinished?: boolean;
  resourceGroup: string;
  /** What the cloud scenario made, once it is built. */
  resources: ScenarioResource[];
  /** Whether Defender for Cloud's plans for the scenario are on. */
  defenderPlans: boolean;
  /** What the last set sent. */
  signalKinds: ("endpoint" | "cloud" | "phish")[];
  /** When Hydrate or Send the signals again last sent them. */
  signalsAt: string | null;
  /** What was sent, in whole sentences. */
  signals: string | null;
  /** What a set sends, item by item. */
  signalItems: SignalItem[];
  /** What did not go in the last set and why, in whole sentences. */
  signalProblems: string | null;
  playbooks: Playbook[];
  /** What the cloud scenario set up, as the last run saw it. */
  findings: ScenarioFinding[];
  queries: HuntingQuery[];
  /** Juice Shop behind Azure WAF, once its host name serves it. Missing before 1.0.33. */
  waf?: WafView | null;
  /** The lab's Active Directory and Defender for Identity; null when that Lab option is off. Missing before 1.0.40. */
  identity?: IdentityView | null;
  /** Defender hunting's practice cases. Missing before 1.0.75. */
  hunting?: HuntingCase[];
  /** Whether Defender EASM is connected to Exposure Management; null when the option is off. Missing before 1.0.80. */
  easm?: EasmConnection | null;
}

/** Whether Defender EASM's finds can reach Exposure Management (engine/exposure_graph.rs Connection). */
export interface EasmConnection {
  /** Hydrate made the workspace: there is something to connect. */
  built: boolean;
  /** Hydrate's step is done: the workspace is connected. */
  connected: boolean;
}

/** The lab's Active Directory, watched by Defender for Identity (engine/identity.rs IdentityView). */
export interface IdentityView {
  domain: string;
  netbios: string;
  resourceGroup: string;
  domainController: string;
  memberServer: string;
  /** The servers are built. */
  built: boolean;
  /** The domain is made, with its weak spots. */
  domainReady: boolean;
  /** The domain is there: made, or made and being set up again by a run that has not finished. Missing before 1.0.44. */
  domainThere?: boolean;
  /** The last set-up of the weak spots did not finish: the domain is there, the set-up is still to do. Missing before 1.0.44. */
  resetUnfinished?: boolean;
  /** Defender for Identity's sensor runs on the domain controller. */
  watched: boolean;
  /** The sensor step's last word. */
  sensor: string;
  /** The weak spots set up on purpose (engine/identity.rs WEAKNESSES). */
  weaknesses: string[];
  signalsAt: string | null;
  signals: string | null;
  /** What a set sends, item by item. */
  signalItems: SignalItem[];
  signalProblems: string | null;
  monthlyUsd: number;
  thresholdsUrl: string;
  tagsUrl: string;
  /** The account to tag as a honeytoken. */
  honeytoken: string;
  queries: HuntingQuery[];
}

/** Juice Shop behind Azure Front Door's WAF (engine/scenarios.rs WafView). */
export interface WafView {
  /** The last Reset WAF did not finish. Missing before 1.0.44. */
  resetUnfinished?: boolean;
  host: string;
  /** The WAF policy Perception's agent changes. */
  policy: string;
  resourceGroup: string;
  tier: "Standard" | "Premium";
}

/** One tool call the lab's agent made while answering. */
export interface ToolUse {
  server: string;
  tool: string;
  arguments: string;
  output: string;
  /** Why the call failed; empty when it worked. */
  error: string;
}

/** The lab agent's answer to one message (Agent chat). */
export interface AgentReply {
  agent: string;
  /** Pass back with the next message to keep the conversation. */
  conversation: string;
  text: string;
  tools: ToolUse[];
  problems: string[];
}

export interface CostLine {
  resource: string;
  service: string;
  amount: number;
  perception: boolean;
}

/** Perception's cost this month, from Cost Management where it bills. */
export interface PerceptionCost {
  state: "on" | "off" | "out-of-view";
  subscription: string;
  resourceGroup: string;
  currency: string;
  perception: number;
  other: number;
  found: boolean;
  lines: CostLine[];
  summary: string;
  portalUrl: string;
}

export interface EdgeProfile {
  directory: string;
  name: string;
  userName: string;
}

export interface LabProfile {
  browserProfile?: string;
  labId: string;
  tenant: string;
  tenantId: string;
  tenantName: string;
  defaultDomain: string;
  clientId: string;
  subscriptionId: string;
  subscriptionName: string;
  options: LabOptions | null;
  createdAt: string;
  /** Set when this computer continues a lab another computer made: that computer's name. */
  continuedFrom?: string;
}

export interface ActiveSession {
  labId: string;
  info: SessionInfo;
  /** Set by a sign-in whose account is not an active Global Administrator of the tenant. */
  roleWarning?: string | null;
}

/** What sign-in found about the tenant's lab. */
export interface TenantLabNotice {
  fromLab: string;
  tenantLab: string;
  /** True when this computer now continues the tenant's lab. */
  continued: boolean;
  message: string;
}

export interface SignedIn {
  /** The lab this computer works on now (the tenant's lab when it was continued). */
  labId: string;
  info: SessionInfo;
  notice: TenantLabNotice | null;
  /** Set when the account is not an active Global Administrator of the tenant. */
  roleWarning?: string | null;
}

/** A user of the tenant who could lend the license to the lab (engine/licenses.rs Lender). */
export interface Lender { id: string; displayName: string; upn: string; enabled: boolean }

/** Free seats, who needs one, and who could lend one (engine/licenses.rs LicensePlan). */
export interface LicensePlan {
  skuId: string; skuPartNumber: string; name: string;
  /** Why the license cannot be assigned at all; empty when it can. */
  problem: string;
  free: number | null;
  need: string[];
  short: number;
  lenders: Lender[];
  chosen: string[];
  confirmed: boolean;
  lendersError: string;
  /** What stops the lab while seats are short and nobody is confirmed. */
  message: string;
  /** What lending means for the sample users. */
  note: string;
}

export interface LicenseSku {
  skuId: string;
  skuPartNumber: string;
  available: number;
  recommended: boolean;
}

export interface PersonaInfo {
  alias: string;
  displayName: string;
  purpose: string;
  directoryRoles: string[];
}

// ---------------------------------------------------------------- engine

export type StepMode = "auto" | "guided" | "wait";
export type Reversibility = "reversible" | "partial" | "irreversible";
export type StepState = "pending" | "running" | "done" | "waiting_for_user" | "failed" | "skipped";

export interface StepInfo {
  id: string;
  stage: string;
  title: string;
  why: string;
  mode: StepMode;
  reversibility: Reversibility;
  learnUrl: string;
  portalUrl: string | null;
  dependsOn: string[];
  estMonthlyUsd: number;
}

export type Inspection =
  | { status: "done"; evidence: string }
  | { status: "needed"; changes: string[] }
  | { status: "blocked"; reason: string };

export interface PlannedStep {
  info: StepInfo;
  inspection: Inspection;
  state: StepState;
  selfAttested: boolean;
  /** The step changes nothing itself: Check now is all it takes once what it found is put right. */
  onlyChecks?: boolean;
  guide: GuideItem[];
  /** Queries to paste into Defender advanced hunting to watch this step. Missing in plans saved by older versions. */
  queries?: HuntingQuery[];
  /** What the last run said: why it failed, what it waits for. */
  message: string;
  /** Where the change lands: the Microsoft 365 tenant or the Azure subscription. Missing in plans from before 1.0.19. */
  scope?: "tenant" | "azure";
  /** A setting of the whole tenant, not only the lab: Dehydrate asks before it undoes it. */
  tenantWide?: boolean;
  /** What a run does here, for the before-and-after summary. */
  effect?: StepEffect;
  /** DNS records to add at your own DNS provider, with what public DNS shows now. Missing in plans from before 1.0.20. */
  records?: DnsRecord[];
  /** Off in Lab options while what an earlier run built for it is still in the lab. Missing in plans from before 1.0.43. */
  leftBehind?: boolean;
  /** Microsoft preview features the step uses, by name. Missing in plans from before 1.0.70. */
  previews?: string[];
  /** When Do it for me can do this step (ms), where Microsoft makes it wait. 0 or missing: no such wait. */
  opensAt?: number;
}

/** What the app's maintainer says about a change at Microsoft (notices.rs). */
export interface Notice {
  id: string;
  steps: string[];
  /** Those steps wait until the notice ends or an update fixes it. */
  pause: boolean;
  text: { en: string; ko: string; ja: string };
}

/** One DNS record for Juice Shop (engine/juice.rs DnsRecord). */
export interface DnsRecord {
  kind: "CNAME" | "TXT" | "CAA" | "NS";
  /** The name as most DNS providers want it, relative to the domain. */
  name: string;
  fqdn: string;
  /** The value to enter; empty until it is known. */
  value: string;
  required: boolean;
  status: "found" | "missing" | "wrong" | "addresses" | "unchecked" | "waiting";
  /** What public DNS has now, when it differs. */
  seen: string[];
  note: string;
}

/** Microsoft's newest threat article, and what the app did about it (engine/threat_articles.rs Look). */
export interface ThreatArticleLook {
  article: { title: string; link: string; published: string };
  /** Why the playbook was not started on it; empty when it was due. */
  whyNot: string;
  /** Perception's session, when the playbook was started. */
  sessionId: string;
  /** Why a start that was sent brought no session. It may be under way. */
  problem: string;
}

/** What hydrating does to one step (engine/plan.rs Effect). */
export type StepEffect = "reused" | "built" | "skipped" | "create" | "tenant_wide" | "you" | "blocked" | "waits";

/** A ready-made query for Defender advanced hunting. */
export interface HuntingQuery {
  title: string;
  /** When to use it and how to read the result. */
  purpose: string;
  /** The query, ready to paste. */
  text: string;
}

/** A practice case of Defender hunting. */
export interface HuntingCase {
  id: string;
  name: string;
  brief: string;
  products: { short: string; name: string }[];
  /** What it works on: the signals of a page, or what Defender EASM found. */
  signals: ("signals" | "identity" | "easm")[];
  /** Whether that is there: the signals were sent, or the EASM workspace is built. */
  ready: boolean;
  story: string;
  queries: HuntingQuery[];
  questions: { ask: string; answer: string }[];
  /** What an analyst does next in a real incident. */
  next: string;
  /** The Perception playbook that works on the same signals. */
  playbook: string;
}

/** What Defender holds for a case, query by query. */
export interface CaseRecords { id: string; queries: { title: string; rows: number; problem?: string | null }[] }

/** One line of the live activity log. */
export interface LogLine {
  at: number;
  level: "info" | "done" | "wait" | "turn" | "error";
  /** The engine's English; the log shows it translated. */
  text: string;
  /** The step the line is about (its English title), shown before the text. */
  step?: string;
}

export interface GuideItem {
  action: string;
  control: string | null;
  value: string | null;
  url: string | null;
  expect: string | null;
}

export interface StepUpdate {
  stepId: string;
  state: StepState;
  message: string;
}

export interface StepRecord {
  stepId: string;
  state: StepState;
  message: string;
  updatedAt: string;
}

export interface PersonaStatus {
  alias: string;
  upn: string;
  displayName: string;
  purpose: string;
  created: boolean;
}

export interface LabStatus {
  steps: StepRecord[];
  personas: PersonaStatus[];
  resourceGroup: string;
  vmName: string;
  /** The lab's Foundry agent: the usual name unless Hydrate moved the lab to a new one. */
  agentName: string;
  openChanges: number;
}

export type Change =
  | { kind: "created"; label: string; delete_url: string; purge_url: string | null }
  /** The run ended before Microsoft confirmed it was made: Dehydrate looks for it by name. */
  | { kind: "pending"; label: string; delete_url: string; purge_url: string | null }
  | { kind: "patched"; label: string; url: string }
  | { kind: "role_assigned"; label: string }
  | { kind: "manual"; label: string; undo_hint: string; portal_url: string }
  /** Recorded by a newer version of the app: kept until a version that knows it runs. */
  | { kind: "unknown"; label: string };

export interface JournalEntry {
  id: number;
  stepId: string;
  change: Change;
  createdAt: string;
}

export interface Residual {
  label: string;
  reason: string;
  portalUrl: string | null;
  /** What it means for the result (the engine's ResidualKind): bad still costs money, pending Azure is still deleting,
   *  unknown could not be checked, note is not the lab's to remove, left-on is a setting only you can turn off that
   *  costs money, portal only you can undo, failed could not be removed. */
  kind: "bad" | "pending" | "unknown" | "kept" | "kept-billing" | "note" | "left-on" | "portal" | "failed";
}

export interface Leftover {
  kind: string;
  name: string;
  deleteUrl: string | null;
  billable: boolean;
  /** Part of the live lab made on another computer: kept, never removed by hand. */
  held?: boolean;
}

/** What Find or Remove leftovers returned. */
export interface SweepResult {
  leftovers: Leftover[];
  /** Places the search could not read; the list is not complete while any remain. */
  unchecked: string[];
  /** Only after a removal: what went, what stayed with why, and what Azure is still deleting (nothing failed). */
  report?: { removed: string[]; left: [string, string][]; deleting?: [string, string][] };
}

export interface TenantWideItem {
  stepId: string;
  title: string;
  affects: string;
  billing: boolean;
  defaultUndo: boolean;
  changes: string[];
}

export interface DehydrateReport {
  removed: string[];
  residuals: Residual[];
}

export interface BillablePreview {
  items: { label: string; stepId: string; monthlyUsd: number }[];
  licensedPersonas: number;
  monthlyUsd: number;
}

/** The cleanups whose report the Dehydrate page shows. */
export type CleanupKind = "dehydrate" | "remove-billable" | "identity-remove";

/** What Remove Active Directory deletes (engine/identity.rs IdentityRemoval). */
export interface IdentityRemoval {
  resourceGroup: string;
  domain: string;
  domainController: string;
  memberServer: string;
  monthlyUsd: number;
}

/** The one long lab operation running now (hydrate, cleanup, portal step). */
export interface Operation {
  labId: string;
  /** "update": the app installs a newer version and restarts (no lab).
   *  "other": a short look or change from another window or the command line. */
  kind: "hydrate" | "dehydrate" | "remove-billable" | "identity-remove" | "portal" | "sweep" | "update" | "other";
  label: string;
  startedAt: string;
  /** "here": this window runs it; "elsewhere": another app window or the command line. */
  where?: "here" | "elsewhere";
}

export interface PlanProgress {
  labId: string;
  checked: number;
  total: number;
  title: string;
}

export interface DesktopAccess {
  host: string;
  /** Azure Virtual Desktop's status of the host, or "NotRegistered". */
  status: string;
  assignedUser: string | null;
  /** The VM's power state ("running", "deallocated", ...), or "missing" when the VM is not built. */
  power: string;
}

/** Automatic updates: the version, the switch, and "Updated to ..." after an update. */
export interface UpdateStatus {
  current: string;
  auto: boolean;
  justUpdated: { from: string; to: string; notes: string } | null;
  /** The last check: up-to-date, available, installing, failed or skipped. */
  last: string | null;
  message: string | null;
}

/** One row of the computer check: PowerShell 7, a module, WebView2 or a network address. */
export interface ComputerItem {
  id: string;
  label: string;
  state: "checking" | "installing" | "verifying" | "ready" | "missing" | "failed" | "skipped";
  detail: string;
  attempt: number;
  of: number;
  /** false: the app works without it (the detail says what is lost). */
  needed: boolean;
}

export interface ComputerReport {
  ready: boolean;
  items: ComputerItem[];
  checkedAt: string;
}

/** Another lab of this app found in the tenant (from an earlier lab or another computer). */
export interface OtherLab {
  labId: string;
  /** What carries its marker, in words. */
  seen: string[];
  subscriptionId: string;
  /** Set while another computer runs it; it is then never removed. */
  running?: string | null;
}

export interface OtherLabs {
  labs: OtherLab[];
  /** Places that could not be read: the list may be incomplete. */
  unchecked: string[];
}

/** Web app attack and defense (engine/exposure.rs ExposureView). */
export interface ExposureView {
  workspace: boolean;
  discovery?: EasmDiscovery | null;
  easmProblem?: string | null;
  hosts: ExposureHost[];
  perceptionProblem?: string | null;
  portalUrl: string;
}

/** What Defender EASM knows about the lab (engine/easm.rs Discovery). */
export interface EasmDiscovery {
  /** pending, running, completed or failed; empty when it never ran. */
  state: string;
  submitted: string;
  completed: string;
  hosts: { name: string; addresses: string[]; firstSeen: string }[];
  /** Confirmed but not the lab's: billed until set aside. */
  outside: { kind: string; name: string }[];
  /** What EASM starts from now; its kinds are host, domain, ipBlock, contact and attribute (1.0.80). */
  seeds?: { kind: string; name: string }[];
  /** The address of the lab's IP block, once EASM confirmed it. */
  addresses?: string[];
  /** Network numbers (ASN) and organizations EASM read of what it found. */
  networks?: string[];
  organizations?: string[];
  billable?: number | null;
}

export interface ExposureHost {
  host: string;
  origin: "juice" | "juice-waf" | "dvwa" | "webgoat" | "found";
  seen: boolean;
  /** When EASM confirmed it. */
  firstSeen?: string;
  /** The name given to EASM that leads to it; empty while it has none. */
  seed?: string;
  /** What the app knows of the TXT record that proves you own it (engine/ownership.rs Proof). */
  owner: "verified" | "present" | "missing" | "unchecked";
  record?: DnsRecord | null;
  lastRun?: PerceptionRun | null;
  waf?: string | null;
  /** Protect web app ended here, and the WAF policy still is as the lab made it. */
  wafUnchanged?: boolean;
  /** DVWA or WebGoat, stopped by you: it answers nobody. */
  stopped?: boolean;
  /** Whether it opens, on the internet and on this computer (engine/reach.rs); null when nobody looked. */
  opens?: { state: "here" | "notHere" | "wrong" | "unknown"; forward: string; why: string } | null;
}

/** One Perception session (Microsoft Graph security/agenticSecurity/sessions). */
export interface PerceptionRun {
  id: string;
  name: string;
  /** notStarted, running, succeeded or failed. */
  status: string;
  statusDetail: string;
  created: string;
  modified: string;
  /** Finished with no test report: Perception ended it without testing. */
  noReport?: boolean;
  /** Perception works on the host with it, so no other run starts there. A run left behind for a day does not count. */
  holds?: boolean;
  /** No agent of it ever did anything (engine/exposure.rs), although Perception can call it running for hours. */
  noWork?: boolean;
}

/** A playbook's last run (engine/playbooks.rs PlaybookRun). */
export interface PlaybookRun extends PerceptionRun {
  /** The playbook's name in the Defender portal. */
  playbook: string;
  agents: { name: string; status: string }[];
}

/** What a playbook can work on and about what a run costs (engine/playbooks.rs Offer). */
export interface PlaybookOffer {
  playbook: string;
  /** Empty: it looks at the whole tenant. `at` is when an alert or an article came. */
  targets: { value: string; label: string; at: string }[];
  usdFrom: number;
  usdTo: number;
  minutes: number;
}

/** A browser sign-in the app waits for: when the wait ends, the Edge profile it
 *  opened in ("inprivate", or null for the default browser) and what it is for. */
export interface WaitingSignIn { id: number; endsAt: number; profile: string | null; purpose: { kind: "setup" } | { kind: "connect" } | { kind: "access"; name: string }; window: "opening" | "open" | "closed" | "unknown" }
/** The newest one, or null; `change` counts up, so one that arrives late is ignored. */
export interface SignInNow { change: number; waiting: WaitingSignIn | null }

/** The lab's web apps at your own domain, as one task (engine/web_addresses.rs). */
export interface WebAddresses {
  domain: string;
  /** Null when public DNS could not say who keeps the domain. */
  provider: { name: string; cloudflare: boolean } | null;
  hosts: WebHost[];
  groups: RecordGroup[];
  phase: "domain" | "codes" | "dns" | "verify" | "done";
  /** While your domain is not known: how many steps wait for it, of how many. */
  waiting: number;
  steps: number;
}

/** A host name Perception tests. */
export interface WebHost {
  host: string;
  kind: "juice" | "waf" | "dvwa" | "webgoat";
  /** The step after which it opens in a browser. */
  opensAfter: string;
  /** Perception's code for it, as you pasted it. */
  code: string;
  /** What public DNS shows of its code. */
  record: DnsRecord["status"];
  skipped: boolean;
  verified: boolean;
}

/** The DNS records one step asks for. */
export interface RecordGroup {
  step: string;
  host: string;
  /** Azure has given every value. */
  ready: boolean;
  done: boolean;
  records: DnsRecord[];
}
