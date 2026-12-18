//! Time zones for the VM's daily shutdown. Azure's schedule takes a Windows
//! time zone ID; the window and the command line offer this list, and a new
//! lab starts with the computer's own zone when it is found here (or, on
//! Windows, whatever zone Windows reports).

use serde::Serialize;

/// Windows ID, the label shown in the window, and the IANA names (as macOS
/// and browsers report them) that map to it, from CLDR's windowsZones table.
pub(crate) const ZONES: &[(&str, &str, &[&str])] = &[
    ("Hawaiian Standard Time", "(UTC-10:00) Hawaii", &["Pacific/Honolulu"]),
    ("Alaskan Standard Time", "(UTC-09:00) Alaska", &["America/Anchorage", "America/Juneau"]),
    ("Pacific Standard Time", "(UTC-08:00) Pacific Time (US and Canada)", &["America/Los_Angeles", "America/Vancouver", "US/Pacific", "PST8PDT"]),
    ("US Mountain Standard Time", "(UTC-07:00) Arizona", &["America/Phoenix"]),
    ("Mountain Standard Time", "(UTC-07:00) Mountain Time (US and Canada)", &["America/Denver", "America/Edmonton", "America/Boise", "US/Mountain", "MST7MDT"]),
    ("Central Standard Time", "(UTC-06:00) Central Time (US and Canada)", &["America/Chicago", "America/Winnipeg", "US/Central", "CST6CDT"]),
    ("Central Standard Time (Mexico)", "(UTC-06:00) Guadalajara, Mexico City, Monterrey", &["America/Mexico_City", "America/Monterrey"]),
    ("Eastern Standard Time", "(UTC-05:00) Eastern Time (US and Canada)", &["America/New_York", "America/Toronto", "America/Detroit", "America/Montreal", "US/Eastern", "EST5EDT"]),
    ("SA Pacific Standard Time", "(UTC-05:00) Bogota, Lima, Quito", &["America/Bogota", "America/Lima"]),
    ("Argentina Standard Time", "(UTC-03:00) City of Buenos Aires", &["America/Buenos_Aires", "America/Argentina/Buenos_Aires"]),
    ("E. South America Standard Time", "(UTC-03:00) Brasilia", &["America/Sao_Paulo"]),
    ("UTC", "(UTC) Coordinated Universal Time", &["UTC", "Etc/UTC", "Etc/GMT", "GMT", "Universal", "Zulu"]),
    ("GMT Standard Time", "(UTC+00:00) Dublin, Edinburgh, Lisbon, London", &["Europe/London", "Europe/Dublin", "Europe/Lisbon", "Europe/Belfast"]),
    ("W. Europe Standard Time", "(UTC+01:00) Amsterdam, Berlin, Bern, Rome, Stockholm, Vienna", &["Europe/Berlin", "Europe/Amsterdam", "Europe/Rome", "Europe/Stockholm", "Europe/Vienna", "Europe/Zurich", "Europe/Oslo", "Europe/Luxembourg"]),
    ("Romance Standard Time", "(UTC+01:00) Brussels, Copenhagen, Madrid, Paris", &["Europe/Paris", "Europe/Madrid", "Europe/Brussels", "Europe/Copenhagen"]),
    ("Central Europe Standard Time", "(UTC+01:00) Belgrade, Bratislava, Budapest, Ljubljana, Prague", &["Europe/Prague", "Europe/Budapest", "Europe/Bratislava", "Europe/Belgrade", "Europe/Ljubljana"]),
    ("Central European Standard Time", "(UTC+01:00) Sarajevo, Skopje, Warsaw, Zagreb", &["Europe/Warsaw", "Europe/Zagreb", "Europe/Sarajevo", "Europe/Skopje"]),
    ("W. Central Africa Standard Time", "(UTC+01:00) West Central Africa", &["Africa/Lagos"]),
    ("GTB Standard Time", "(UTC+02:00) Athens, Bucharest", &["Europe/Athens", "Europe/Bucharest"]),
    ("FLE Standard Time", "(UTC+02:00) Helsinki, Kyiv, Riga, Sofia, Tallinn, Vilnius", &["Europe/Helsinki", "Europe/Kyiv", "Europe/Kiev", "Europe/Riga", "Europe/Sofia", "Europe/Tallinn", "Europe/Vilnius"]),
    ("Israel Standard Time", "(UTC+02:00) Jerusalem", &["Asia/Jerusalem", "Asia/Tel_Aviv"]),
    ("Egypt Standard Time", "(UTC+02:00) Cairo", &["Africa/Cairo"]),
    ("South Africa Standard Time", "(UTC+02:00) Harare, Pretoria", &["Africa/Johannesburg"]),
    ("Turkey Standard Time", "(UTC+03:00) Istanbul", &["Europe/Istanbul", "Asia/Istanbul"]),
    ("Arab Standard Time", "(UTC+03:00) Kuwait, Riyadh", &["Asia/Riyadh", "Asia/Kuwait", "Asia/Qatar", "Asia/Bahrain"]),
    ("E. Africa Standard Time", "(UTC+03:00) Nairobi", &["Africa/Nairobi"]),
    ("Arabian Standard Time", "(UTC+04:00) Abu Dhabi, Muscat", &["Asia/Dubai", "Asia/Muscat"]),
    ("Pakistan Standard Time", "(UTC+05:00) Islamabad, Karachi", &["Asia/Karachi"]),
    ("India Standard Time", "(UTC+05:30) Chennai, Kolkata, Mumbai, New Delhi", &["Asia/Kolkata", "Asia/Calcutta"]),
    ("SE Asia Standard Time", "(UTC+07:00) Bangkok, Hanoi, Jakarta", &["Asia/Bangkok", "Asia/Jakarta", "Asia/Ho_Chi_Minh", "Asia/Saigon"]),
    ("China Standard Time", "(UTC+08:00) Beijing, Chongqing, Hong Kong, Urumqi", &["Asia/Shanghai", "Asia/Hong_Kong", "Asia/Macau", "Asia/Chongqing", "PRC"]),
    ("Singapore Standard Time", "(UTC+08:00) Kuala Lumpur, Singapore", &["Asia/Singapore", "Asia/Kuala_Lumpur", "Asia/Manila"]),
    ("Taipei Standard Time", "(UTC+08:00) Taipei", &["Asia/Taipei"]),
    ("W. Australia Standard Time", "(UTC+08:00) Perth", &["Australia/Perth"]),
    ("Korea Standard Time", "(UTC+09:00) Seoul", &["Asia/Seoul", "ROK"]),
    ("Tokyo Standard Time", "(UTC+09:00) Osaka, Sapporo, Tokyo", &["Asia/Tokyo", "Japan"]),
    ("E. Australia Standard Time", "(UTC+10:00) Brisbane", &["Australia/Brisbane"]),
    ("AUS Eastern Standard Time", "(UTC+10:00) Canberra, Melbourne, Sydney", &["Australia/Sydney", "Australia/Melbourne", "Australia/Canberra"]),
    ("New Zealand Standard Time", "(UTC+12:00) Auckland, Wellington", &["Pacific/Auckland", "NZ"]),
];

#[derive(Clone, Debug, Serialize)]
pub struct TimeZone {
    pub id: String,
    pub label: String,
}

/// The list the window and `time-zones` show.
pub(crate) fn list() -> Vec<TimeZone> {
    ZONES.iter().map(|(id, label, _)| TimeZone { id: (*id).into(), label: (*label).into() }).collect()
}

/// The Windows ID for an IANA name, if the list has it.
pub(crate) fn from_iana(iana: &str) -> Option<&'static str> {
    let iana = iana.trim();
    ZONES.iter().find(|(_, _, names)| names.iter().any(|n| n.eq_ignore_ascii_case(iana))).map(|(id, _, _)| *id)
}

/// A Windows ID as the list spells it (any case), if the list has it.
pub(crate) fn known(id: &str) -> Option<&'static str> {
    let id = id.trim();
    ZONES.iter().find(|(z, _, _)| z.eq_ignore_ascii_case(id)).map(|(z, _, _)| *z)
}

/// Whether `id` can be a Windows time zone ID (letters, digits, spaces and
/// the few marks Windows uses, such as "UTC-11" or "Pacific Standard Time (Mexico)").
pub(crate) fn plausible(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || " .()+-".contains(c))
}

/// This computer's zone as a Windows ID, or None when it cannot be told.
pub(crate) fn local() -> Option<String> {
    if let Some(zone) = std::env::var("TZ").ok().and_then(|tz| from_iana(tz.trim_start_matches(':'))) {
        return Some(zone.into());
    }
    local_system()
}

#[cfg(windows)]
fn local_system() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let output = std::process::Command::new("tzutil")
        .arg("/g")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(crate::bootstrap::CREATE_NO_WINDOW)
        .output()
        .ok()?;
    // "Pacific Standard Time_dstoff" when daylight saving is turned off.
    let id = String::from_utf8_lossy(&output.stdout).trim().trim_end_matches("_dstoff").to_owned();
    (output.status.success() && plausible(&id)).then(|| known(&id).map(str::to_owned).unwrap_or(id))
}

#[cfg(not(windows))]
fn local_system() -> Option<String> {
    // macOS and Linux: /etc/localtime links to .../zoneinfo/<IANA name>.
    let target = std::fs::read_link("/etc/localtime").ok()?;
    let target = target.to_string_lossy();
    let iana = target.split("zoneinfo/").nth(1)?;
    from_iana(iana).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_office_zones_map_to_their_windows_ids() {
        assert_eq!(from_iana("Europe/Dublin"), Some("GMT Standard Time"));
        assert_eq!(from_iana("Europe/Madrid"), Some("Romance Standard Time"));
        assert_eq!(from_iana("america/toronto"), Some("Eastern Standard Time"));
        assert_eq!(from_iana("America/Phoenix"), Some("US Mountain Standard Time"));
        assert_eq!(from_iana("Asia/Calcutta"), Some("India Standard Time"));
        assert_eq!(from_iana("Asia/Hong_Kong"), Some("China Standard Time"));
        assert_eq!(from_iana("Mars/Olympus"), None);
        assert_eq!(known("korea standard time"), Some("Korea Standard Time"));
        assert!(plausible("Pacific Standard Time (Mexico)") && plausible("UTC-11") && !plausible("") && !plausible("a;b"));
    }

    #[test]
    fn each_zone_and_name_is_listed_once() {
        let mut ids: Vec<&str> = ZONES.iter().map(|(id, _, _)| *id).collect();
        let mut names: Vec<String> = ZONES.iter().flat_map(|(_, _, n)| n.iter().map(|n| n.to_ascii_lowercase())).collect();
        let (id_count, name_count) = (ids.len(), names.len());
        ids.sort();
        ids.dedup();
        names.sort();
        names.dedup();
        assert_eq!((ids.len(), names.len()), (id_count, name_count));
        assert!(ZONES.iter().all(|(id, _, _)| plausible(id)));
    }
}
