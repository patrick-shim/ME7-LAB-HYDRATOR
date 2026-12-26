//! What a set of signals is made of, item by item: what the app sends, the
//! Microsoft product that answers it, and what to look for. Threat signals,
//! Active Directory and the command line all show this one list, next to
//! what the last set did.

use super::identity;
use super::scenario_phish;
use serde::Serialize;

pub const ENDPOINT: &str = "endpoint";
pub const CLOUD: &str = "cloud";
pub const PHISH: &str = "phish";

/// A product that raises the alerts: its name and the short name people use.
type Product = (&'static str, &'static str);
const MDE: Product = ("Microsoft Defender for Endpoint", "MDE");
const MDC: Product = ("Microsoft Defender for Cloud", "MDC");
const MDO: Product = ("Microsoft Defender for Office 365", "MDO");
const MDI: Product = ("Microsoft Defender for Identity", "MDI");

/// One thing a set sends. The texts are whole sentences, so the window can
/// translate each one.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignalItem {
    /// The kind (endpoint, cloud, phish) or the identity activity.
    pub id: &'static str,
    pub product: &'static str,
    pub short: &'static str,
    /// What the app sends, and from where to where.
    pub sends: String,
    /// The alert to look for, and what it waits for; empty when Microsoft
    /// names no alert for it.
    pub raises: String,
    /// What the last set did for it; None when it sent nothing.
    pub last: Option<String>,
}

fn item(id: &'static str, (product, short): Product, sends: String, raises: String, last: Option<String>) -> SignalItem {
    SignalItem { id, product, short, sends, raises, last }
}

/// How the sentence about each kind starts in what the last set said
/// (`scenarios::SIGNALS_SENT`).
const SAID: [(&str, &str); 3] = [
    (ENDPOINT, r"Ran Defender for Endpoint's detection test"),
    (CLOUD, r"Asked Defender for Cloud for sample alerts"),
    (PHISH, r"Mailed a harmless test phish"),
];

/// The last set's words about one kind.
fn said_of(sent: Option<&str>, kind: &str) -> Option<String> {
    let sent = sent?;
    let starts: Vec<(&str, usize)> = SAID.iter().filter_map(|(k, start)| sent.find(start).map(|at| (*k, at))).collect();
    let from = starts.iter().find(|(k, _)| *k == kind)?.1;
    let to = starts.iter().map(|(_, at)| *at).filter(|at| *at > from).min().unwrap_or(sent.len());
    Some(sent[from..to].trim().to_owned())
}

/// Threat signals' items. `vm` is the lab VM, None in a lab without one;
/// `sent` is what the last set said.
pub fn of_the_scenario(vm: Option<&str>, sent: Option<&str>) -> Vec<SignalItem> {
    let mut items = Vec::new();
    if let Some(vm) = vm {
        items.push(item(
            ENDPOINT,
            MDE,
            format!("Runs Microsoft's own detection test on the lab VM {vm}: a hidden PowerShell tries to download a program named invoice.exe from the VM's own address (http://127.0.0.1/1.exe) and to start it. There is no such program, so nothing harmful runs."),
            "An alert and an incident for the VM, in about 10 minutes. Repeated on the same VM, the test often adds to the alert it raised before.".into(),
            said_of(sent, ENDPOINT),
        ));
    }
    items.push(item(
        CLOUD,
        MDC,
        "Asks Defender for Cloud to raise its sample alerts for Storage and for every other plan that is on in the subscription. They are about made-up resources: nothing in the lab is attacked.".into(),
        "The plans' sample alerts, usually within a few minutes, in the Defender portal and on Defender for Cloud's Security alerts page in the Azure portal.".into(),
        said_of(sent, CLOUD),
    ));
    items.push(item(
        PHISH,
        MDO,
        "Mails one message from your account to your own mailbox: \"Action needed: confirm your payroll details before Friday\", with a link to example.com and a footer that says it is a lab test.".into(),
        format!("Nothing until you report it: in Outlook, open it and choose Report > Report phishing. The alert \"{}\" comes 10 to 30 minutes later.", scenario_phish::ALERT),
        said_of(sent, PHISH),
    ));
    items
}

/// Active Directory's items: the activities of its signals script, in its
/// order. The alert names and learning periods are Microsoft Learn's
/// (Defender for Identity's alerts, December 2026).
pub fn of_the_domain(member_server: &str, domain_controller: &str, honeytoken: &str, sent: Option<&str>) -> Vec<SignalItem> {
    let done = |id: &'static str, sends: String, raises: String| {
        let last = identity::activity_sentence(id).filter(|said| sent.is_some_and(|s| s.contains(said))).map(str::to_owned);
        item(id, MDI, sends, raises, last)
    };
    vec![
        done("account-enumeration", format!("From {member_server}, tries to sign in with 20 account names the domain does not have, to learn which names exist."), String::new()),
        done(
            "samr",
            format!("Asks {domain_controller} over SAMR for the domain's users and its Domain Admins, with Windows' own net user and net group."),
            "\"User and Group membership reconnaissance (SAMR)\", after a learning period of 4 weeks.".into(),
        ),
        done(
            "ldap",
            format!("Searches {domain_controller} over LDAP for every user, the accounts with a service principal name, the admins and the delegation settings."),
            "\"Security principal reconnaissance (LDAP)\", after a learning period of 15 days.".into(),
        ),
        done("smb-session-enumeration", format!("Asks {domain_controller} who is connected to it over SMB (NetSessionEnum)."), String::new()),
        done(
            "dns-zone-transfer",
            format!("Asks {domain_controller} for a copy of the domain's whole DNS zone (a zone transfer)."),
            "\"Network-mapping reconnaissance (DNS)\", after a learning period of 8 days.".into(),
        ),
        done(
            "password-spray",
            "Tries one wrong password for each of the ten lab users, too few to lock anybody out.".into(),
            "\"Suspected Brute Force attack (Kerberos, NTLM)\", after a learning period of 1 week.".into(),
        ),
        done(
            "honeytoken-sign-in",
            format!("Tries to sign in as the decoy account {honeytoken}, which nobody has a reason to use."),
            format!("\"Honeytoken authentication activity\", once you tagged {honeytoken} as a honeytoken. It has no learning period."),
        ),
    ]
}

/// The items' lines for the command line. `asked` says whether a set was sent.
pub fn lines(items: &[SignalItem], sent_at: Option<&str>) -> Vec<String> {
    let mut lines = Vec::new();
    for i in items {
        let state = if i.last.is_some() { "SENT" } else if sent_at.is_some() { "NOT SENT" } else { "NOT YET" };
        lines.push(format!("SIGNAL   {} {:<8} {} | {}", i.short, state, i.id, i.last.as_deref().unwrap_or(&i.sends)));
        if !i.raises.is_empty() {
            lines.push(format!("  ALERT  {}", i.raises));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOUD_SAID: &str = "Asked Defender for Cloud for sample alerts (KeyVaults, StorageAccounts).";
    const PHISH_SAID: &str = "Mailed a harmless test phish to admin@contoso.com: \"Action needed: confirm your payroll details before Friday (ref 1226-0326)\".";
    const ENDPOINT_SAID: &str = "Ran Defender for Endpoint's detection test on me7-1225-2024.";

    #[test]
    fn each_item_gets_its_own_sentence_of_the_last_set() {
        let sent = [CLOUD_SAID, PHISH_SAID, ENDPOINT_SAID].join(" ");
        let items = of_the_scenario(Some("me7-1225-2024"), Some(&sent));
        let last = |id: &str| items.iter().find(|i| i.id == id).unwrap().last.clone();
        assert_eq!(last(ENDPOINT).as_deref(), Some(ENDPOINT_SAID));
        assert_eq!(last(CLOUD).as_deref(), Some(CLOUD_SAID));
        assert_eq!(last(PHISH).as_deref(), Some(PHISH_SAID));
        let products: Vec<&str> = items.iter().map(|i| i.short).collect();
        assert_eq!(products, ["MDE", "MDC", "MDO"]);
    }

    #[test]
    fn what_did_not_go_out_has_no_sentence_and_a_lab_without_a_vm_no_endpoint_test() {
        let items = of_the_scenario(None, Some(PHISH_SAID));
        assert_eq!(items.iter().map(|i| (i.id, i.last.is_some())).collect::<Vec<_>>(), [(CLOUD, false), (PHISH, true)]);
        let lines = lines(&items, Some("2026-12-26 03:26"));
        assert!(lines[0].starts_with("SIGNAL   MDC NOT SENT cloud | Asks Defender for Cloud"), "{lines:?}");
        assert!(super::lines(&of_the_scenario(None, None), None)[0].contains("NOT YET"));
    }

    #[test]
    fn the_domain_lists_every_activity_its_script_does() {
        let said = ["samr", "honeytoken-sign-in"].map(|a| identity::activity_sentence(a).unwrap()).join(" ");
        let items = of_the_domain("e7ws-1225", "e7dc-1225", "me7lab-honeytoken", Some(&said));
        let went: Vec<&str> = items.iter().filter(|i| i.last.is_some()).map(|i| i.id).collect();
        assert_eq!(went, ["samr", "honeytoken-sign-in"]);
        assert_eq!(items.len(), 7, "the window's card on Threat signals says seven activities");
        for i in &items {
            assert!(identity::activity_sentence(i.id).is_some(), "{} is no activity", i.id);
            assert!(identity::scripts::SIGNALS.contains(&format!("DONE={}", i.id)), "the script does not do {}", i.id);
            assert_eq!(i.short, "MDI");
        }
        let done = identity::scripts::SIGNALS.lines().filter_map(|l| l.split("DONE=").nth(1)).map(|l| l.split([' ', '"']).next().unwrap_or_default()).filter(|id| !id.is_empty()).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(done, items.iter().map(|i| i.id).collect(), "every activity of the script is listed");
    }
}
