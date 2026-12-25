//! Lab option New threat articles: which article is the newest, when the
//! playbook is due on it, and what Perception is asked to start.

use super::*;
use crate::api::PERCEPTION_MCP;
use crate::engine::threat_articles::{in_feed, lines, Article, Look, StartOn, LAST_START, PLAYBOOK};
use chrono::{DateTime, Utc};

const LINK: &str = "https://www.microsoft.com/en-us/security/blog/2026/12/23/what-attackers-reveal/";

fn at(time: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(time).unwrap().to_utc()
}

fn article() -> Article {
    Article { title: "What attackers reveal".into(), link: LINK.into(), published: at("2026-12-23T22:22:29Z") }
}

/// Perception's MCP server, with one tool answer per call after the hello.
fn perception(answers: Vec<Value>) -> FakeApi {
    let api = FakeApi::new();
    api.expect(Method::Post, PERCEPTION_MCP, 200, json!({ "id": 1, "result": {} })).expect(Method::Post, PERCEPTION_MCP, 200, Value::Null);
    for answer in answers {
        api.expect(Method::Post, PERCEPTION_MCP, 200, json!({ "id": 2, "result": { "structuredContent": answer } }));
    }
    api
}

fn tools(api: &FakeApi) -> Vec<String> {
    api.calls_matching(Method::Post, PERCEPTION_MCP).iter().flatten().filter_map(|c| c.pointer("/params/name")?.as_str().map(str::to_owned)).collect()
}

fn session(created: &str, playbook: &str) -> Value {
    json!({ "id": "s-1", "status": "succeeded", "createdAt": created, "tags": ["input:threat-intelligence=EXTERNAL", format!("playbookId={playbook}")] })
}

/// A run of the playbook as Perception lists it, on the article at `link`.
fn run_on(created: &str, status: &str, link: &str) -> Value {
    let mut run = session(created, PLAYBOOK);
    run["status"] = json!(status);
    run["inputs"] = json!([{ "value": "EXTERNAL", "type": "defenderThreatIntelligenceId", "displayName": link, "entityUrl": link }]);
    run
}

fn playbooks() -> Value {
    let takes = json!([{ "key": "article", "required": true, "acceptedInputTypes": ["defenderThreatIntelligenceId"], "displayNameRequired": true }]);
    json!({ "value": [{ "id": "other", "uniqueName": "other" }, { "id": "pb-1", "uniqueName": PLAYBOOK, "triggers": [{ "inputs": takes }] }] })
}

const NOW: &str = "2026-12-25T06:00:00Z";

async fn look(api: &FakeApi, journal: &Journal, on: StartOn, now: &str) -> Result<Look, String> {
    crate::engine::threat_articles::look(api, journal, "abc123", article(), on, at(now), &|| true).await
}

#[test]
fn the_newest_article_of_the_feed_is_taken() {
    let feed = r#"<?xml version="1.0" encoding="UTF-8"?><rss xmlns:atom="http://www.w3.org/2005/Atom" xmlns:content="http://purl.org/rss/1.0/modules/content/"><channel>
        <title>Threat intelligence | Microsoft Security Blog</title><atom:link href="https://www.microsoft.com/feed/" rel="self" /><link>https://www.microsoft.com/en-us/security/blog/</link>
        <item><title>Older</title><link>https://www.microsoft.com/en-us/security/blog/older/</link><pubDate>Mon, 21 Dec 2026 10:00:00 +0000</pubDate></item>
        <item><title>Attackers&#8217; tools &amp; <![CDATA[<habits>]]></title><link>https://www.microsoft.com/en-us/security/blog/newer/</link>
            <pubDate>Wed, 23 Dec 2026 22:22:29 +0000</pubDate><description><![CDATA[<title>not this</title>]]></description><content:encoded><![CDATA[<link>nor this</link>]]></content:encoded></item>
        <item><title>Not on the blog</title><link>https://example.com/x/</link><pubDate>Thu, 24 Dec 2026 10:00:00 +0000</pubDate></item>
        <item><title>No date</title><link>https://www.microsoft.com/en-us/security/blog/undated/</link></item>
        </channel></rss>"#;
    let found = in_feed(feed);
    assert_eq!(found.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), ["Attackers’ tools & <habits>", "Older"], "newest first");
    let newest = &found[0];
    assert_eq!((newest.title.as_str(), newest.link.as_str()), ("Attackers’ tools & <habits>", "https://www.microsoft.com/en-us/security/blog/newer/"));
    assert_eq!(newest.published, at("2026-12-23T22:22:29Z"));
    assert_eq!(in_feed("<html>sign in to this network</html>"), []);
}

#[tokio::test]
async fn it_is_due_on_a_new_article_the_playbook_did_not_run_on() {
    let journal = Journal::in_memory().unwrap();
    let api = perception(vec![json!({ "value": [run_on("2026-12-23T23:00:00Z", "succeeded", "https://www.microsoft.com/en-us/security/blog/older/"), session("2026-12-25T05:00:00Z", "red-web-pentest")] })]);
    let seen = look(&api, &journal, StartOn::Nothing, NOW).await.unwrap();
    assert_eq!(seen.why_not, "");
    assert_eq!(tools(&api), ["list_sessions"], "a look starts nothing");
    assert_eq!(journal.output("abc123", LAST_START).unwrap(), None);
}

#[tokio::test]
async fn it_never_runs_twice_a_day_nor_twice_on_an_article() {
    let journal = Journal::in_memory().unwrap();
    let listed = |session: Value| perception(vec![playbooks(), json!({ "value": [session] })]);
    // Perception's times come with and without a zone; one it cannot read counts as a run.
    for created in ["2026-12-24T07:00:00Z", "2026-12-24T07:00:00.1234567", ""] {
        let api = listed(session(created, PLAYBOOK));
        assert!(look(&api, &journal, StartOn::WhenDue, NOW).await.unwrap().why_not.contains("in the last 24 hours"), "{created}");
    }
    // A session without tags is told by its name.
    let api = listed(json!({ "id": "s-1", "createdAt": "2026-12-25T05:00:00Z", "displayName": "Protect against a threat - EXTERNAL" }));
    assert!(look(&api, &journal, StartOn::WhenDue, NOW).await.unwrap().why_not.contains("in the last 24 hours"));
    let api = listed(run_on("2026-12-23T23:00:00Z", "succeeded", LINK));
    assert!(look(&api, &journal, StartOn::WhenDue, NOW).await.unwrap().why_not.contains("on this article already"));
}

/// Each run is billed: were Perception's list to change its form or to come
/// late, the app's own record still holds the next start back.
#[tokio::test]
async fn its_own_last_start_holds_the_next_one_back() {
    let journal = Journal::in_memory().unwrap();
    let empty = || json!({ "value": [] });
    let api = perception(vec![playbooks(), empty(), json!({ "id": "s-9" })]);
    assert_eq!(look(&api, &journal, StartOn::WhenDue, NOW).await.unwrap().session_id, "s-9");
    assert_eq!(tools(&api), ["list_playbooks", "list_sessions", "start_session"], "nothing between the list and the start");
    let api = perception(vec![playbooks(), empty()]);
    assert!(look(&api, &journal, StartOn::WhenDue, "2026-12-25T07:00:00Z").await.unwrap().why_not.contains("in the last 24 hours"));
    let api = perception(vec![playbooks(), empty()]);
    assert!(look(&api, &journal, StartOn::WhenDue, "2026-12-26T07:00:00Z").await.unwrap().why_not.contains("on this article already"));
}

#[tokio::test]
async fn a_start_without_a_session_is_said_and_not_tried_again_that_day() {
    let journal = Journal::in_memory().unwrap();
    let api = perception(vec![playbooks(), json!({ "value": [] }), json!({ "message": "accepted" })]);
    let seen = look(&api, &journal, StartOn::WhenDue, NOW).await.unwrap();
    assert!(seen.session_id.is_empty() && seen.problem.contains("did not say which session"));
    assert!(lines(&seen).unwrap_err().contains("did not say which session"));
    assert!(journal.output("abc123", LAST_START).unwrap().unwrap().ends_with(LINK));
}

#[tokio::test]
async fn an_option_turned_off_meanwhile_starts_nothing() {
    let journal = Journal::in_memory().unwrap();
    let api = perception(vec![playbooks(), json!({ "value": [] })]);
    let seen = crate::engine::threat_articles::look(&api, &journal, "abc123", article(), StartOn::WhenDue, at(NOW), &|| false).await.unwrap();
    assert!(seen.why_not.contains("turned off") && seen.session_id.is_empty());
    assert_eq!(journal.output("abc123", LAST_START).unwrap(), None);
}

#[tokio::test]
async fn asked_for_it_starts_again_unless_a_run_on_the_article_goes_on() {
    let journal = Journal::in_memory().unwrap();
    let api = perception(vec![playbooks(), json!({ "value": [run_on("2026-12-25T05:59:00Z", "running", LINK)] })]);
    assert!(look(&api, &journal, StartOn::Now, NOW).await.unwrap_err().contains("works on this article already"));
    let api = perception(vec![playbooks(), json!({ "value": [run_on("2026-12-25T05:59:00Z", "succeeded", LINK)] }), json!({ "id": "s-9" })]);
    assert_eq!(look(&api, &journal, StartOn::Now, NOW).await.unwrap().session_id, "s-9");
}

#[tokio::test]
async fn an_old_article_asks_perception_nothing_and_an_unread_list_starts_nothing() {
    let journal = Journal::in_memory().unwrap();
    let api = FakeApi::new();
    assert!(look(&api, &journal, StartOn::WhenDue, "2026-12-27T06:00:00Z").await.unwrap().why_not.contains("three days"));
    assert!(api.calls.lock().unwrap().is_empty());
    let api = perception(vec![playbooks(), json!({ "message": "try later" })]);
    assert!(look(&api, &journal, StartOn::WhenDue, NOW).await.unwrap_err().contains("no list of sessions"));
    // A full page that does not reach back a day may hide the last run.
    let api = perception(vec![playbooks(), json!({ "value": vec![session("2026-12-25T05:00:00Z", "red-web-pentest"); 100] })]);
    assert!(look(&api, &journal, StartOn::WhenDue, NOW).await.unwrap_err().contains("cannot tell whether the playbook ran"));
}

#[tokio::test]
async fn the_playbook_starts_on_the_articles_address() {
    let journal = Journal::in_memory().unwrap();
    let api = perception(vec![playbooks(), json!({ "value": [] }), json!({ "id": "s-9" })]);
    look(&api, &journal, StartOn::WhenDue, NOW).await.unwrap();
    let sent = api.calls_matching(Method::Post, PERCEPTION_MCP);
    // Perception takes an address without a name.
    assert_eq!(sent[4].as_ref().unwrap()["params"]["arguments"], json!({ "playbookId": "pb-1", "method": "manual", "inputs": [{ "key": "article", "type": "defenderThreatIntelligenceId", "values": [LINK] }] }));

    let mut more = playbooks();
    more["value"][1]["triggers"][0]["inputs"] = json!([{ "key": "article", "required": true }, { "key": "scope", "displayName": "Scope", "required": true }]);
    let api = perception(vec![more]);
    assert!(look(&api, &journal, StartOn::Now, NOW).await.unwrap_err().contains("now also asks for Scope"));
    assert_eq!(tools(&api), ["list_playbooks"], "nothing it does not know is started");
}

#[test]
fn the_command_line_says_what_it_would_do() {
    let mut look = Look { article: article(), why_not: "The newest article is more than three days old.".into(), session_id: String::new(), problem: String::new() };
    assert_eq!(lines(&look).unwrap()[0], "ARTICLE What attackers reveal (2026-12-23 22:22 UTC)");
    assert!(lines(&look).unwrap()[2].starts_with("NOT DUE The newest article is"));
    look.why_not.clear();
    assert!(lines(&look).unwrap()[2].starts_with("DUE ") && lines(&look).unwrap()[2].contains("--yes"));
    look.session_id = "s-9".into();
    assert!(lines(&look).unwrap()[2].starts_with("STARTED "));
}
