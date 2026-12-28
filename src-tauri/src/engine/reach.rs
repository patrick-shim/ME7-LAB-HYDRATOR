//! Whether a web app of the lab really shows its page, on the internet and on
//! this computer. The two differ on a network whose own DNS server answers for
//! your domain (a home or company one, such as Pi-hole): Perception and EASM
//! reach the app, your browser does not.

use super::probe::Dns;
use super::{juice, targets};
use serde::{Deserialize, Serialize};

/// What the lab runs at a host name.
#[derive(Clone, Copy)]
pub enum App {
    JuiceShop,
    Target(&'static targets::Target),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    /// It opens on this computer.
    Here,
    /// It opens on the internet, and this computer's DNS does not lead there.
    NotHere,
    /// Something else answers, such as Azure's own error page: why.
    Wrong(String),
    /// Nothing answered. This network can be the reason, so it says nothing of the app.
    Unknown(String),
}

/// What the Web app page and the command line show of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    /// here, notHere, wrong or unknown.
    pub state: String,
    /// The name your DNS server has to ask public DNS for, with notHere.
    pub forward: String,
    /// Why, with wrong and unknown.
    pub why: String,
}

impl App {
    async fn answers(self, host: &str, seconds: u64, dns: Dns) -> Result<(), String> {
        match self {
            App::JuiceShop => juice::version_at(host, seconds, dns).await.map(|_| ()),
            App::Target(target) => targets::shows_its_page(target, host, seconds, dns).await,
        }
    }
}

pub async fn of(app: App, host: &str, seconds: u64) -> Reach {
    let Err(here) = app.answers(host, seconds, Dns::ThisComputer).await else { return Reach::Here };
    let there = app.answers(host, seconds, Dns::Public).await;
    let same_address = there.is_ok() && super::dns::leads_to_public_address(host).await;
    judge(&here, there, same_address)
}

/// `same_address`: this computer finds the address public DNS gives, so a
/// failed first try was not DNS.
fn judge(here: &str, there: Result<(), String>, same_address: bool) -> Reach {
    let answered = |why: &str| why.starts_with(super::probe::ANSWERED);
    match there {
        Ok(()) if same_address => Reach::Here,
        Ok(()) => Reach::NotHere,
        Err(why) if answered(&why) => Reach::Wrong(why),
        // Public DNS could not be asked: what this computer saw counts.
        Err(_) if answered(here) => Reach::Wrong(here.to_owned()),
        Err(why) => Reach::Unknown(why),
    }
}

/// `forward`: the name to have asked in public DNS, `host` or a zone above it.
pub fn shown(reach: Reach, forward: &str) -> Shown {
    let (state, forward, why) = match reach {
        Reach::Here => ("here", "", String::new()),
        Reach::NotHere => ("notHere", forward, String::new()),
        Reach::Wrong(why) => ("wrong", "", why),
        Reach::Unknown(why) => ("unknown", "", why),
    };
    Shown { state: state.into(), forward: forward.into(), why }
}

/// A step's result when the app opens on the internet only.
pub fn not_here(name: &str, host: &str, forward: &str) -> String {
    format!("{name} answers at https://{host} on the internet, but this computer's DNS does not find {host}, so it does not open here. A DNS server on your network (such as Pi-hole, or your company's) probably answers for your domain itself: have it ask public DNS for {forward} (in Pi-hole, the dnsmasq line server=/{forward}/1.1.1.1), or turn on secure DNS in your browser. Perception and Defender EASM look from the internet, so this does not stop them.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dns_server_of_your_own_is_told_from_an_app_that_is_down() {
        let unreached = "could not reach it (dns error: no such host is known)";
        assert_eq!(judge(unreached, Ok(()), false), Reach::NotHere);
        // The first try failed for another reason than DNS.
        assert_eq!(judge("could not reach it (timed out)", Ok(()), true), Reach::Here);
        let azure = "answered 404 Not Found without the page the app expects";
        assert_eq!(judge(unreached, Err(azure.into()), false), Reach::Wrong(azure.into()));
        assert_eq!(judge(azure, Err("public DNS could not be asked".into()), false), Reach::Wrong(azure.into()));
        assert!(matches!(judge(unreached, Err(unreached.into()), false), Reach::Unknown(_)));
    }

    #[test]
    fn only_a_dns_problem_names_what_to_forward() {
        assert_eq!(shown(Reach::NotHere, "lab.contoso.com").forward, "lab.contoso.com");
        assert_eq!(shown(Reach::Here, "lab.contoso.com").forward, "");
        assert!(not_here("DVWA", "dvwa.lab.contoso.com", "lab.contoso.com").contains("server=/lab.contoso.com/1.1.1.1"));
    }
}
