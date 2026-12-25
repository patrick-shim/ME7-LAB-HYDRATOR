//! Lab option: start Perception's "Protect against a threat" playbook by
//! itself when Microsoft publishes a threat article (1.0.60).
//!
//! The Defender portal offers automation rules for incident playbooks only,
//! and Perception refuses to run a playbook for an identity that is not a
//! person. So the open app does it, as you: soon after you sign in, and then
//! every hour, the window asks for a [`look`]:
//!
//! 1. Read the newest article of the Microsoft Security Blog's threat
//!    intelligence feed. Go on only when it is a few days old at most.
//! 2. Read Perception's sessions. Go on only when the playbook has not run in
//!    the last 24 hours, and never on this article before. A run you started
//!    yourself, or from another computer, counts too.
//! 3. Start the playbook on the article.
//!
//! Each run is billed. So the lab's record keeps the app's own last start as
//! well, and what cannot be read starts nothing.

use super::journal::Journal;
use super::mcp::text;
use super::perception_mcp::{Perception, SESSIONS_AT_ONCE};
use super::scenario_view::PROTECT_THREAT;
use crate::api::Api;
use chrono::{DateTime, TimeDelta, Utc};
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

/// Perception's unique name of "Protect against a threat".
pub const PLAYBOOK: &str = "proactive-protection";
/// Microsoft's threat articles, newest first. Public: no sign-in, no token.
const FEED: &str = "https://www.microsoft.com/en-us/security/blog/topic/threat-intelligence/feed/";
/// Where an article must live to be given to Perception.
const BLOG: &str = "https://www.microsoft.com/en-us/security/blog/";
/// An older article is not news: the app was closed for a while.
const FRESH: TimeDelta = TimeDelta::days(3);
const ONE_DAY: TimeDelta = TimeDelta::hours(24);
/// The app's own last start on the lab's record: its time and the article's address.
pub const LAST_START: &str = "threat-article:last-start";

/// Whether to start the playbook on the newest article.
#[derive(Clone, Copy, PartialEq)]
pub enum StartOn {
    /// Only look.
    Nothing,
    /// When it is due: what the open window does every hour.
    WhenDue,
    /// Now, as you asked.
    Now,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Article {
    pub title: String,
    pub link: String,
    pub published: DateTime<Utc>,
}

/// What a look came to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub article: Article,
    /// Why the playbook is not started on it now; empty when it may start.
    pub why_not: String,
    /// Perception's session, once the playbook was started on it.
    pub session_id: String,
    /// Why a start that was sent brought no session. It may be under way.
    pub problem: String,
}

/// The newest article Microsoft published.
pub async fn newest_article() -> Result<Article, String> {
    let read = async {
        let client = reqwest::Client::builder().https_only(true).timeout(Duration::from_secs(30)).user_agent(concat!("ME7LabHydrator/", env!("CARGO_PKG_VERSION"))).build()?;
        client.get(FEED).send().await?.error_for_status()?.text().await
    };
    let feed = read.await.map_err(|e| format!("The Microsoft Security Blog could not be read: {}.", e.without_url()))?;
    newest(&feed).ok_or_else(|| "The Microsoft Security Blog's feed named no threat article the app could read.".into())
}

/// The newest article in an RSS feed.
pub fn newest(feed: &str) -> Option<Article> {
    let mut reader = quick_xml::Reader::from_str(feed);
    let mut articles = vec![];
    // Title, link and publication date of the item being read, and which of them the text belongs to.
    let mut item = [const { String::new() }; 3];
    let mut part = None;
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) => match tag.name().as_ref() {
                "item" => item = Default::default(),
                "title" => part = Some(0),
                "link" => part = Some(1),
                "pubDate" => part = Some(2),
                _ => part = None,
            },
            Event::Text(said) => part.iter().for_each(|&p| item[p].push_str(&said.xml10_content())),
            Event::CData(said) => part.iter().for_each(|&p| item[p].push_str(&said.xml10_content())),
            // &amp;, &#8217; and the like.
            Event::GeneralRef(code) => {
                let named = || quick_xml::escape::resolve_xml_entity(&code).map(str::to_owned);
                let said = code.resolve_char_ref().ok().flatten().map(String::from).or_else(named).unwrap_or_default();
                part.iter().for_each(|&p| item[p].push_str(&said));
            }
            Event::End(tag) => {
                part = None;
                if tag.name().as_ref() == "item" {
                    articles.extend(article(&item));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    articles.into_iter().max_by_key(|a| a.published)
}

fn article([title, link, date]: &[String; 3]) -> Option<Article> {
    let published = DateTime::parse_from_rfc2822(date.trim()).ok()?.to_utc();
    link.trim().starts_with(BLOG).then(|| Article { title: title.trim().to_owned(), link: link.trim().to_owned(), published })
}

/// Looks whether the playbook is due on the article, and starts it as `on`
/// says. `still_wanted` is asked last, right before a start.
pub async fn look(api: &dyn Api, journal: &Journal, lab_id: &str, article: Article, on: StartOn, now: DateTime<Utc>, still_wanted: &(dyn Fn() -> bool + Sync)) -> Result<Look, String> {
    let mut look = Look { article, why_not: String::new(), session_id: String::new(), problem: String::new() };
    if on != StartOn::Now && now - look.article.published > FRESH {
        look.why_not = "The newest article is more than three days old.".into();
        return Ok(look);
    }
    let mut perception = Perception::connect(api).await?;
    // What a start needs is read first, so nothing lies between the list of
    // sessions and the start: another computer may look at the same time.
    let ready = if on == StartOn::Nothing {
        None
    } else {
        let playbook = perception.playbook(PLAYBOOK, PROTECT_THREAT).await?;
        let inputs = inputs(&playbook, &look.article.link)?;
        Some((playbook, inputs))
    };
    let sessions = perception.sessions().await?;
    if on == StartOn::Now {
        if sessions.iter().any(|s| of_playbook(s) && on_article(s, &look.article) && !ended(s) && within(s, ONE_DAY, now)) {
            return Err(format!("{PROTECT_THREAT} works on this article already. Follow it in the Defender portal under Perception > Sessions."));
        }
    } else {
        look.why_not = why_not(&sessions, journal.output(lab_id, LAST_START)?.as_deref(), &look.article, now)?;
    }
    let Some((playbook, inputs)) = ready.filter(|_| look.why_not.is_empty()) else { return Ok(look) };
    if !still_wanted() {
        look.why_not = "New threat articles was turned off.".into();
        return Ok(look);
    }
    journal.set_output(lab_id, LAST_START, &format!("{} {}", now.to_rfc3339(), look.article.link))?;
    match perception.start(&playbook, inputs).await {
        Ok(session) => look.session_id = text(&session, "/id"),
        Err(problem) => look.problem = problem,
    }
    Ok(look)
}

/// Why the playbook is not due on the article; empty when it is.
fn why_not(sessions: &[Value], last_start: Option<&str>, article: &Article, now: DateTime<Utc>) -> Result<String, String> {
    if sessions.len() >= SESSIONS_AT_ONCE && sessions.iter().all(|s| within(s, ONE_DAY, now)) {
        return Err("Perception ran more sessions in the last 24 hours than the app can read, so it cannot tell whether the playbook ran.".into());
    }
    let (started, on) = last_start.and_then(|s| s.split_once(' ')).unwrap_or_default();
    let by_the_app = last_start.is_some() && recent(started, ONE_DAY, now);
    let runs = || sessions.iter().filter(|s| of_playbook(s));
    Ok(if by_the_app || runs().any(|run| within(run, ONE_DAY, now)) {
        format!("{PROTECT_THREAT} ran in the last 24 hours already.")
    } else if on == article.link || runs().any(|run| on_article(run, article)) {
        format!("{PROTECT_THREAT} ran on this article already.")
    } else {
        String::new()
    })
}

/// By its tag; one without it, by the name Perception gave the session.
fn of_playbook(session: &Value) -> bool {
    let tags = session.get("tags").map(Value::to_string).unwrap_or_default();
    if tags.contains("playbookId=") { tags.contains(&format!("playbookId={PLAYBOOK}")) } else { text(session, "/displayName").contains(PROTECT_THREAT) }
}

/// Which of a session's fields names the article differs by how it was
/// started, but the address is the same.
fn on_article(session: &Value, article: &Article) -> bool {
    session.to_string().contains(&article.link)
}

fn ended(session: &Value) -> bool {
    matches!(text(session, "/status").as_str(), "succeeded" | "failed")
}

fn within(session: &Value, time: TimeDelta, now: DateTime<Utc>) -> bool {
    recent(&text(session, "/createdAt"), time, now)
}

/// Whether `at` lies within the time before now. One that cannot be read
/// counts as just now.
fn recent(at: &str, time: TimeDelta, now: DateTime<Utc>) -> bool {
    let read = DateTime::parse_from_rfc3339(at).or_else(|_| DateTime::parse_from_rfc3339(&format!("{at}Z")));
    read.map_or(true, |at| now - at.to_utc() < time)
}

/// The article by its address, which Perception takes without a name.
fn inputs(playbook: &Value, link: &str) -> Result<Vec<Value>, String> {
    let taken = playbook.pointer("/triggers/0/inputs").and_then(Value::as_array).cloned().unwrap_or_default();
    let required = |input: &&Value| input.get("required").and_then(Value::as_bool) == Some(true);
    if let Some(unknown) = taken.iter().filter(required).find(|input| text(input, "/key") != "article") {
        return Err(super::perception_mcp::asks_for_more(unknown));
    }
    let article = taken.iter().find(|input| text(input, "/key") == "article").ok_or("Perception's playbook no longer takes an article from the app. Start it in the Defender portal.")?;
    let kind = Some(text(article, "/acceptedInputTypes/0")).filter(|kind| !kind.is_empty()).unwrap_or_else(|| "defenderThreatIntelligenceId".into());
    Ok(vec![json!({ "key": "article", "type": kind, "values": [link] })])
}

/// The lines the command line prints; the problem of a start without a session.
pub fn lines(look: &Look) -> Result<Vec<String>, String> {
    if !look.problem.is_empty() {
        return Err(look.problem.clone());
    }
    let mut lines = vec![format!("ARTICLE {} ({})", look.article.title, look.article.published.format("%Y-%m-%d %H:%M UTC")), format!("LINK {}", look.article.link)];
    lines.push(if !look.session_id.is_empty() {
        format!("STARTED Perception's {PROTECT_THREAT} on it (session {}). Follow it in the Defender portal under Perception > Sessions.", look.session_id)
    } else if look.why_not.is_empty() {
        "DUE the app starts the playbook on it by itself when New threat articles is on in Lab options. Pass --yes to start it now: Perception bills the run.".to_owned()
    } else {
        format!("NOT DUE {} Pass --yes to start it all the same: Perception bills the run.", look.why_not)
    });
    Ok(lines)
}
