//! A domain only the lab uses (1.0.80), with the contact address and the
//! organization of its registration (WHOIS), for Defender EASM to start from.
//!
//! EASM gets only the lab's own names under the domain of the web apps, which
//! may carry your real sites. This one you give the lab entirely, in Lab
//! options: what EASM finds under it is the lab's. It may be the web apps'
//! domain too, when nothing else uses that. The address and the organization
//! can lead EASM to other domains registered with them; the app sets those
//! aside.

use super::{dns, LabOptions};

/// Words of the services that hide who registered a domain. Thousands of
/// domains of other people carry the same address or organization.
const HIDDEN: [&str; 9] = ["privacy", "private", "proxy", "protect", "redacted", "whoisguard", "withheld", "masked", "not disclosed"];

fn value(field: &str) -> Option<String> {
    Some(field.trim().trim_end_matches('.').to_owned()).filter(|v| !v.is_empty())
}

/// The domain, when Defender EASM is on to use it.
pub fn name(options: &LabOptions) -> Option<String> {
    super::easm::chosen(options).then(|| value(&options.lab_domain)).flatten().map(|d| d.to_ascii_lowercase())
}

pub fn contact(options: &LabOptions) -> Option<String> {
    name(options).and_then(|_| value(&options.lab_domain_email)).map(|e| e.to_ascii_lowercase())
}

pub fn organization(options: &LabOptions) -> Option<String> {
    // A company name may end with a dot (Contoso Ltd.).
    name(options).map(|_| options.lab_domain_org.trim().to_owned()).filter(|o| !o.is_empty())
}

fn hidden(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    HIDDEN.iter().any(|word| value.contains(word))
}

fn valid_domain(domain: &str) -> bool {
    domain.len() <= 253 && domain.split('.').count() >= 2 && domain.split('.').all(dns::valid_label) && domain.rsplit('.').next().is_some_and(|end| end.chars().any(|c| c.is_ascii_alphabetic()))
}

fn valid_email(email: &str) -> bool {
    let Some((user, domain)) = email.split_once('@') else { return false };
    !user.is_empty() && user.len() <= 64 && user.chars().all(|c| c.is_ascii_alphanumeric() || "._%+-".contains(c)) && valid_domain(domain)
}

/// The rules for the three fields; the window applies the same ones.
pub fn check_options(options: &LabOptions) -> Result<(), String> {
    let (domain, email, org) = (options.lab_domain.trim().trim_end_matches('.').to_ascii_lowercase(), options.lab_domain_email.trim().to_ascii_lowercase(), options.lab_domain_org.trim());
    if domain.is_empty() {
        return if email.is_empty() && org.is_empty() { Ok(()) } else { Err("Enter the domain only the lab uses first: the contact address and the organization are those of its registration.".into()) };
    }
    if !valid_domain(&domain) {
        return Err("Enter the domain only the lab uses, such as contoso-lab.com.".into());
    }
    if !email.is_empty() && !valid_email(&email) {
        return Err("Enter the contact email address as the domain's registration shows it, or leave it empty.".into());
    }
    if org.chars().count() > 100 || org.chars().any(char::is_control) {
        return Err("Enter the organization as the domain's registration shows it, at most 100 characters, or leave it empty.".into());
    }
    for given in [email.as_str(), org] {
        if hidden(given) {
            return Err(format!("{given} looks like the service that hides who registered the domain. Thousands of other domains have the same, so EASM would find those. Turn the privacy service off at your registrar and enter your own, or leave the field empty."));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(domain: &str, email: &str, org: &str) -> LabOptions {
        LabOptions {
            juice_shop: true,
            easm: true,
            juice_domain: "contoso.com".into(),
            lab_domain: domain.into(),
            lab_domain_email: email.into(),
            lab_domain_org: org.into(),
            ..crate::commands::options::initial_options()
        }
    }

    #[test]
    fn the_domain_is_a_whole_one_and_may_be_the_web_apps_own() {
        assert!(check_options(&options("", "", "")).is_ok());
        assert!(check_options(&options("contoso-lab.net", "", "")).is_ok());
        assert!(check_options(&options("contoso.com", "", "")).is_ok());
        for wrong in ["contoso", "contoso lab.net", "https://contoso-lab.net", "10.0.0.1"] {
            assert!(check_options(&options(wrong, "", "")).is_err(), "{wrong}");
        }
    }

    #[test]
    fn contact_and_organization_are_the_registrations_own() {
        assert!(check_options(&options("contoso-lab.net", "admin@contoso-lab.net", "Contoso Lab Ltd.")).is_ok());
        assert!(check_options(&options("", "admin@contoso-lab.net", "")).is_err());
        assert!(check_options(&options("contoso-lab.net", "admin", "")).is_err());
        // Another person's domains by the thousand.
        assert!(check_options(&options("contoso-lab.net", "abc@whoisprivacy.example", "")).is_err());
        assert!(check_options(&options("contoso-lab.net", "", "REDACTED FOR PRIVACY")).is_err());
    }

    #[test]
    fn it_counts_only_while_easm_is_on() {
        let mut o = options("Contoso-Lab.net", "Admin@contoso-lab.net", "Contoso Lab Ltd.");
        assert_eq!((name(&o).unwrap(), contact(&o).unwrap(), organization(&o).unwrap()), ("contoso-lab.net".into(), "admin@contoso-lab.net".into(), "Contoso Lab Ltd.".into()));
        o.easm = false;
        assert_eq!((name(&o), contact(&o), organization(&o)), (None, None, None));
    }
}
