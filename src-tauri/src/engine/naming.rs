//! What the things a lab makes are called.
//!
//! Every name in the code is written the way a lab of today gets it: `me7lab`
//! in Azure names and tags, `ME7 Lab` in display names. Labs made before
//! 1.0.62 were built with `e7lab` and `E7 Lab`, and their ids have an earlier
//! form (see [`super::is_me7`]), so the id alone says which names a lab has:
//! [`named`] turns a name into the one that lab was built with. Everything
//! that names, finds or deletes something of a lab goes through it, so a lab
//! built before is still continued, checked and removed.

use serde_json::Value;

/// The tag on every Azure resource of a lab; its value is the lab's id.
pub const TAG: &str = "me7lab";
/// The same tag on the labs made before 1.0.62.
pub const EARLIER_TAG: &str = "e7lab";

/// Today's words and the ones of the labs made before 1.0.62.
const WORDS: [(&str, &str); 8] = [
    // Active Directory account names have 20 characters at most.
    ("me7lab-adm-noexpire", "e7lab-admin-noexpire"),
    ("Microsoft ME7 Lab Hydrator", "E7 Lab Hydrator"),
    ("me7lab", "e7lab"),
    ("ME7Lab", "E7Lab"),
    ("ME7LAB", "E7LAB"),
    ("ME7 Lab", "E7 Lab"),
    ("ME7 lab", "E7 lab"),
    ("LAB-ME7", "LAB-E7"),
];

/// Whose names something has: the ones of today, or of the labs made before
/// 1.0.62.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Names {
    Today,
    Earlier,
}

impl Names {
    /// The names lab `lab_id` was built with.
    pub fn of(lab_id: &str) -> Names {
        if super::is_me7(lab_id) { Names::Today } else { Names::Earlier }
    }

    /// `text`, a name or anything that holds names, with these names.
    pub fn name(self, text: impl Into<String>) -> String {
        let text = text.into();
        match self {
            Names::Today => text,
            Names::Earlier => WORDS.iter().fold(text, |text, (today, earlier)| text.replace(today, earlier)),
        }
    }
}

/// `text`, a name or anything that holds names (a script, a template), as
/// lab `lab_id` has it.
pub fn named(lab_id: &str, text: impl Into<String>) -> String {
    Names::of(lab_id).name(text)
}

/// The key of the tag that says a resource is lab `lab_id`'s.
pub fn tag(lab_id: &str) -> &'static str {
    if super::is_me7(lab_id) { TAG } else { EARLIER_TAG }
}

/// The lab a resource's tags name, of either time; empty when they name none.
pub fn lab_of(resource: &Value) -> &str {
    [TAG, EARLIER_TAG].iter().find_map(|key| resource.get("tags")?.get(key)?.as_str()).unwrap_or_default()
}

/// The lab id a display name holds after today's or the earlier `prefix`
/// ("LAB-ME7-", "ME7 Lab "), when the id is one that names that way.
pub fn id_after<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    let earlier = Names::Earlier.name(prefix);
    let (rest, me7) = match name.strip_prefix(prefix) {
        Some(rest) => (rest, true),
        None => (name.strip_prefix(earlier.as_str())?, false),
    };
    let id = rest.split(' ').next().unwrap_or_default();
    (super::is_lab_id(id) && super::is_me7(id) == me7).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_lab_keeps_the_names_of_its_time() {
        for (today, earlier) in [
            ("rg-me7lab-X-identity", "rg-e7lab-X-identity"),
            ("LAB-ME7-X", "LAB-E7-X"),
            ("ME7 Lab X weather, managed by Microsoft ME7 Lab Hydrator", "E7 Lab X weather, managed by E7 Lab Hydrator"),
            (r"C:\ProgramData\ME7Lab", r"C:\ProgramData\E7Lab"),
        ] {
            assert_eq!(named("261226-0930", today), today);
            assert_eq!(named("20261225-1611", today), earlier);
            assert_eq!(named("ccb502", today), earlier);
        }
    }

    #[test]
    fn a_resource_says_which_lab_it_is_of_with_either_tag() {
        assert_eq!(lab_of(&json!({ "tags": { "me7lab": "261226-0930" } })), "261226-0930");
        assert_eq!(lab_of(&json!({ "tags": { "e7lab": "20261225-1611" } })), "20261225-1611");
        assert_eq!(lab_of(&json!({ "tags": { "owner": "x" } })), "");
        assert_eq!(lab_of(&json!({})), "");
        assert_eq!(tag("261226-0930"), "me7lab");
        assert_eq!(tag("20261225-1611"), "e7lab");
    }

    #[test]
    fn a_display_name_gives_its_lab_back() {
        assert_eq!(id_after("LAB-ME7-261226-0930", "LAB-ME7-"), Some("261226-0930"));
        assert_eq!(id_after("LAB-E7-20261225-1611", "LAB-ME7-"), Some("20261225-1611"));
        assert_eq!(id_after("ME7 Lab 261226-0930 EDR onboarding", "ME7 Lab "), Some("261226-0930"));
        assert_eq!(id_after("E7 Lab ccb502", "ME7 Lab "), Some("ccb502"));
        assert_eq!(id_after("LAB-ME7-", "LAB-ME7-"), None);
        assert_eq!(id_after("Sales", "LAB-ME7-"), None);
    }
}
