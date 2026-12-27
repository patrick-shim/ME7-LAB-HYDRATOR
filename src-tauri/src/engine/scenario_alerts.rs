//! Which alerts the last set of Perception signals has raised so far, read
//! with Defender advanced hunting (the lab app's ThreatHunting.Read.All).
//! The scenarios page and the command line say it, so nobody has to search
//! the Defender portal to know whether a demo can start.
//!
//! Defender raises each alert on its own clock: the endpoint test's within
//! about 10 minutes, Defender for Cloud's sample alerts within minutes, and
//! the reported phish's 10 to 30 minutes after you report it. Only alerts
//! from the set's time on count, so an older set never answers for it.

use crate::api::{Api, ApiError, Method, GRAPH};
use chrono::{Local, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::identity::{computer_name, Role};
use super::journal::Journal;
use super::playbooks::Target;
use super::scenario_phish;
use super::scenarios::{KINDS_BEFORE_1029, SIGNALS_AT, SIGNAL_KINDS};

/// What the last set raised, by the kind of signal that was sent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalAlerts {
    /// When the set was sent, as the scenarios page shows it.
    pub signals_at: String,
    pub kinds: Vec<KindAlerts>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KindAlerts {
    /// endpoint, cloud or phish, as the set recorded it.
    pub kind: String,
    /// Alerts Defender shows for it since the set was sent.
    pub count: u64,
    /// The newest one's time, as Defender gives it (UTC).
    pub last: Option<String>,
    /// With none since the set: alerts an earlier set raised, which are there
    /// to work on. `last` is then the newest of those.
    #[serde(default)]
    pub earlier: u64,
}

/// The query: the set's alerts since it was sent, counted by kind. The
/// detection test's alert carries no fixed title (Defender names what it saw),
/// so every Defender for Endpoint alert on the lab VM (`vm_prefix`) counts
/// for the endpoint. Defender adds a test repeated on the same VM to the
/// alert the first one raised instead of raising another (seen 2026-12-19),
/// so an endpoint alert counts by its evidence on the VM since the set, not
/// by when the alert was made. It may not even add new evidence (seen
/// 2026-12-25: the alert still held only the first test's processes), so the alerts an earlier test raised are counted apart.
pub fn query(since_utc: &str, vm_prefix: &str) -> String {
    format!(
        "let Since = datetime({since_utc});
let Endpoint = AlertInfo
| where Timestamp > ago(30d) and ServiceSource == \"Microsoft Defender for Endpoint\"
| distinct AlertId;
union
    (AlertInfo
    | where Timestamp > Since
    | where Title has \"test alert\" or Title has \"sample alert\" or ServiceSource == \"Microsoft Defender for Cloud\" or Title == \"{phish}\"
    | project AlertId, At = Timestamp, Kind = case(Title == \"{phish}\", \"phish\", ServiceSource == \"Microsoft Defender for Cloud\" or Title has \"sample alert\", \"cloud\", \"endpoint\")),
    (AlertEvidence
    | where Timestamp > ago(30d) and DeviceName startswith \"{vm_prefix}\" and AlertId in (Endpoint)
    | project AlertId, At = Timestamp, Kind = \"endpoint\")
| summarize At = max(At) by AlertId, Kind
| summarize Alerts = countif(At > Since), Earlier = countif(At <= Since), Last = max(At) by Kind",
        phish = scenario_phish::ALERT
    )
}

/// The set's local time ("%Y-%m-%d %H:%M", as recorded) in UTC, five
/// minutes early: an alert can carry a time just before the call returned.
pub fn since_utc(signals_at: &str) -> Option<String> {
    let local = NaiveDateTime::parse_from_str(signals_at, "%Y-%m-%d %H:%M").ok()?;
    let at = Local.from_local_datetime(&local).earliest()?.with_timezone(&Utc) - chrono::Duration::minutes(5);
    Some(at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// Reads what the last set raised. Says why when no set was sent or the
/// lab app may not run hunting queries.
pub async fn read(api: &dyn Api, journal: &Journal, lab_id: &str) -> Result<SignalAlerts, String> {
    let Some(signals_at) = journal.output(lab_id, SIGNALS_AT)? else {
        return Err("No signals were sent yet: choose Send the signals again on Threat signals first.".into());
    };
    let since = since_utc(&signals_at).ok_or_else(|| format!("The time of the last set ({signals_at}) could not be read: choose Send the signals again."))?;
    // As the scenarios page reads it: a set sent before 1.0.29 named no kinds.
    let kinds = journal.output(lab_id, SIGNAL_KINDS)?.unwrap_or_else(|| KINDS_BEFORE_1029.into());
    let sent: Vec<String> = kinds.split(',').filter(|k| !k.is_empty()).map(str::to_owned).collect();
    let result = hunt(api, query(&since, &super::hunting::vm_prefix(lab_id))).await?;
    Ok(SignalAlerts { signals_at, kinds: by_kind(&result, &sent) })
}

/// One entry per kind the set sent, in the order endpoint, cloud, phish.
pub fn by_kind(result: &Value, sent: &[String]) -> Vec<KindAlerts> {
    let rows = result.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    ["endpoint", "cloud", "phish"]
        .iter()
        .filter(|kind| sent.iter().any(|s| s == *kind))
        .map(|kind| {
            let row = rows.iter().find(|r| r.get("Kind").and_then(Value::as_str) == Some(kind));
            let number = |column: &str| row.and_then(|r| r.get(column)).and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0);
            let last = row.and_then(|r| r.get("Last")).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
            KindAlerts { kind: (*kind).to_owned(), count: number("Alerts"), last, earlier: number("Earlier") }
        })
        .collect()
}

/// The command line's lines: SIGNAL_ALERTS, then one ALERTS line per kind.
pub fn lines(alerts: &SignalAlerts) -> Vec<String> {
    let mut out = vec![format!("SIGNAL_ALERTS set of {}", alerts.signals_at)];
    for kind in &alerts.kinds {
        let what = match kind.kind.as_str() {
            "endpoint" => r"the endpoint detection test (Defender for Endpoint, MDE)",
            "cloud" => r"Defender for Cloud's sample alerts (MDC)",
            _ => r"the test phish, once you report it in Outlook (Defender for Office 365, MDO)",
        };
        out.push(match (&kind.last, kind.count) {
            (Some(last), count) if count > 0 => format!("ALERTS {} {count} | {what}, newest {last}", kind.kind),
            (Some(last), _) if kind.earlier > 0 => format!("ALERTS {} 0 | {what}: none since this set, {} from an earlier one, newest {last}. Defender often raises no second alert for the same test on the same VM: use that one", kind.kind, kind.earlier),
            _ => format!("ALERTS {} 0 | {what}: none yet", kind.kind),
        });
    }
    // Only for what is still missing.
    let waits: Vec<&str> = alerts
        .kinds
        .iter()
        .filter(|k| k.count == 0 && k.earlier == 0)
        .map(|k| match k.kind.as_str() {
            "endpoint" => "the endpoint test's alert comes in about 10 minutes",
            "cloud" => "Defender for Cloud's sample alerts come within minutes",
            _ => "the reported phish's alert comes 10 to 30 minutes after you report it",
        })
        .collect();
    if !waits.is_empty() {
        out.push(format!("NOTE {}: check again later.", waits.join(", and ")));
    }
    out
}

/// The query for the newest alerts Defender raised on the lab, three of each
/// kind: from its computers, the test phish and Defender for Cloud's samples.
fn on_the_lab_query(lab_id: &str) -> String {
    let computers = [super::hunting::vm_prefix(lab_id), computer_name(lab_id, Role::Dc), computer_name(lab_id, Role::Ws)];
    let on_the_lab: Vec<String> = computers.iter().map(|name| format!(r#"DeviceName startswith "{name}""#)).collect();
    format!(
        "let OnLab = AlertEvidence
| where Timestamp > ago(30d) and ({on_the_lab})
| distinct AlertId;
AlertInfo
| where Timestamp > ago(30d)
| summarize arg_max(Timestamp, Title, ServiceSource) by AlertId
| where AlertId in (OnLab) or Title has \"sample alert\" or Title == \"{phish}\"
| extend Kind = case(Title == \"{phish}\", 1, ServiceSource == \"Microsoft Defender for Cloud\" or Title has \"sample alert\", 3, 2)
| sort by Kind asc, Timestamp desc
| extend Place = row_number(1, prev(Kind) != Kind)
| where Place <= 3
| project AlertId, Title, Timestamp",
        on_the_lab = on_the_lab.join(" or "),
        phish = scenario_phish::ALERT
    )
}

/// The newest alerts of the lab, for a playbook that works on one.
pub async fn on_the_lab(api: &dyn Api, lab_id: &str) -> Result<Vec<Target>, String> {
    let result = hunt(api, on_the_lab_query(lab_id)).await?;
    let rows = result.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    let cell = |row: &Value, column: &str| row.get(column).and_then(Value::as_str).unwrap_or_default().to_owned();
    Ok(rows.iter().map(|row| Target { value: cell(row, "AlertId"), label: cell(row, "Title"), at: cell(row, "Timestamp") }).filter(|t| !t.value.is_empty()).collect())
}

/// Runs a query in Defender advanced hunting.
async fn hunt(api: &dyn Api, query: String) -> Result<Value, String> {
    try_hunt(api, &query).await?
}

/// The same, with a query Defender did not answer kept apart (the inner
/// error) from a permission no query runs without (the outer one).
pub(super) async fn try_hunt(api: &dyn Api, query: &str) -> Result<Result<Value, String>, String> {
    match api.call(Method::Post, &format!("{GRAPH}/v1.0/security/runHuntingQuery"), Some(json!({ "Query": query }))).await {
        Ok(result) => Ok(Ok(result)),
        Err(ApiError::Permission(_)) => {
            Err("The lab app needs Defender hunting read (ThreatHunting.Read.All) to see the alerts. On Connect, choose Set up this tenant again and sign in as a Global Administrator.".into())
        }
        Err(e) => Ok(Err(format!("Defender advanced hunting did not answer: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_counts_only_the_sets_alerts_by_kind() {
        let q = query("2026-12-18T16:05:00Z", "e7lab-abc123");
        assert!(q.starts_with("let Since = datetime(2026-12-18T16:05:00Z);") && q.contains("| where Timestamp > Since\n"), "{q}");
        // The detection test's alert has no fixed title: any Defender for Endpoint alert on the lab VM counts,
        // by its evidence since the set (a repeated test is added to the first test's alert).
        assert!(q.contains("where Timestamp > ago(30d) and DeviceName startswith \"e7lab-abc123\" and AlertId in (Endpoint)"), "{q}");
        assert!(q.contains("ServiceSource == \"Microsoft Defender for Endpoint\""), "{q}");
        assert!(q.contains("summarize At = max(At) by AlertId, Kind"), "an alert counts once");
        assert!(q.contains("Title == \"Email reported by user as malware or phish\""), "{q}");
        assert!(q.ends_with("summarize Alerts = countif(At > Since), Earlier = countif(At <= Since), Last = max(At) by Kind"), "{q}");
    }

    #[test]
    fn the_sets_time_is_read_as_local_time_and_moved_a_little_earlier() {
        let since = since_utc("2026-12-19 01:16").unwrap();
        let expected = Local.from_local_datetime(&NaiveDateTime::parse_from_str("2026-12-19 01:11", "%Y-%m-%d %H:%M").unwrap()).earliest().unwrap().with_timezone(&Utc);
        assert_eq!(since, expected.format("%Y-%m-%dT%H:%M:%SZ").to_string());
        assert!(since_utc("yesterday").is_none());
    }

    #[test]
    fn each_kind_sent_gets_a_line_and_one_not_sent_none() {
        let result = json!({ "results": [
            { "Kind": "cloud", "Alerts": 104, "Last": "2026-12-18T16:15:59Z" },
            { "Kind": "phish", "Alerts": "1", "Last": "2026-12-18T16:41:02Z" },
        ] });
        let kinds = by_kind(&result, &["endpoint".into(), "cloud".into(), "phish".into()]);
        assert_eq!(kinds.iter().map(|k| (k.kind.as_str(), k.count)).collect::<Vec<_>>(), vec![("endpoint", 0), ("cloud", 104), ("phish", 1)]);
        let alerts = SignalAlerts { signals_at: "2026-12-19 01:16".into(), kinds };
        let lines = lines(&alerts);
        assert_eq!(lines[0], "SIGNAL_ALERTS set of 2026-12-19 01:16");
        assert_eq!(lines[1], "ALERTS endpoint 0 | the endpoint detection test (Defender for Endpoint, MDE): none yet");
        assert_eq!(lines[2], "ALERTS cloud 104 | Defender for Cloud's sample alerts (MDC), newest 2026-12-18T16:15:59Z");
        assert!(lines[4].starts_with("NOTE "));
        // The test was repeated: the first one's alert is the one to use, not something to wait for.
        let repeated = by_kind(&json!({ "results": [{ "Kind": "endpoint", "Alerts": 0, "Earlier": 1, "Last": "2026-12-25T07:44:59Z" }] }), &["endpoint".into()]);
        assert_eq!((repeated[0].count, repeated[0].earlier), (0, 1));
        let said = super::lines(&SignalAlerts { signals_at: "2026-12-25 18:41".into(), kinds: repeated });
        assert!(said.len() == 2 && said[1].contains("1 from an earlier one, newest 2026-12-25T07:44:59Z"), "{said:?}");
        // A kind the set did not send is not asked about.
        assert_eq!(by_kind(&result, &["phish".into()]).len(), 1);
    }
}
