//! The browser sign-in the app waits for now. Every sign-in (Connect, tenant
//! setup and its removal, one Microsoft asks for before a run) goes through
//! `auth::sign_in_as`, which holds a `Wait` while the browser is open. The
//! window shows it over every page, so a sign-in window behind the app is
//! never missed. One sign-in has one window: the app brings the one that is
//! open to the front, opens it again only once it was closed, and closes it
//! when the wait ends (`edge_window`).

use crate::edge_window::{self, EdgeWindow, Window};
use serde::Serialize;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;

/// What a sign-in is for: the window names the account to use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "name")]
pub enum Purpose {
    /// Tenant setup, or removing it.
    Setup,
    /// Sign in on Connect, or `cli sign-in`.
    Connect,
    /// One more sign-in Microsoft asks for before something goes on, for this service.
    Access(&'static str),
}

/// The sign-in window, as far as the app can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Seen {
    /// Asked for, and not there yet.
    Opening,
    Open,
    Closed,
    /// The app cannot tell: a tab of the default browser, or any browser on a Mac.
    Unknown,
}

/// What the window shows. The address and its token stay here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    pub id: u64,
    /// Milliseconds since 1970, as the window counts.
    pub ends_at: u64,
    /// The Edge profile it opened in, "inprivate", or none for the default browser.
    pub profile: Option<String>,
    pub purpose: Purpose,
    pub window: Seen,
}

/// The newest wait, or none. Numbered: an older one that arrives late is ignored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Now {
    pub change: u64,
    pub waiting: Option<Waiting>,
}

struct Open {
    url: String,
    /// The browser it opened in: Open sign-in again keeps to it, whatever lab was read meanwhile.
    browser: Option<String>,
    cancel: CancellationToken,
    window: Option<Arc<dyn Window>>,
    shown: Waiting,
}

struct Waits {
    change: u64,
    open: Vec<Open>,
}

impl Waits {
    fn now(&self) -> Now {
        Now { change: self.change, waiting: self.open.last().map(|o| o.shown.clone()) }
    }
}

/// Told of every change, and whether a sign-in just came back.
type Watcher = Box<dyn Fn(Now, bool) + Send + Sync>;

static WAITS: Mutex<Waits> = Mutex::new(Waits { change: 0, open: Vec::new() });
static WATCHER: OnceLock<Watcher> = OnceLock::new();

/// The window's: called once, at start. The command line has none.
pub fn watch(watcher: impl Fn(Now, bool) + Send + Sync + 'static) {
    let _ = WATCHER.set(Box::new(watcher));
}

/// Held while the browser is open. Dropped when the sign-in came back, timed
/// out or was cancelled, however the wait ends.
pub struct Wait {
    id: u64,
    answered: bool,
}

/// Opens the sign-in and waits for it. `cancel` is the token its caller
/// waits with: Cancel sign-in ends this sign-in and no other.
pub fn begin(url: &str, limit: Duration, purpose: Purpose, cancel: CancellationToken, open: impl FnOnce(&str) -> Result<(), String>) -> Result<Wait, String> {
    let before = edge_window::all();
    open(url)?;
    let ends = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() + limit;
    let browser = crate::browser::current();
    let profile = crate::browser::shown_name(browser.as_deref());
    // Only Edge, with a profile or InPrivate chosen, opens a window of its own.
    let follows = edge_window::FOLLOWS && profile.is_some();
    let window = if follows { Seen::Opening } else { Seen::Unknown };
    let mut id = 0;
    change(false, |waits| {
        id = waits.change;
        let shown = Waiting { id, ends_at: u64::try_from(ends.as_millis()).unwrap_or(u64::MAX), profile, purpose, window };
        waits.open.push(Open { url: url.to_owned(), browser, cancel, window: None, shown });
    });
    if follows {
        follow(id, before);
    }
    Ok(Wait { id, answered: false })
}

/// Looks for the window that opened for this wait, and stays with it.
fn follow(id: u64, before: Vec<EdgeWindow>) {
    std::thread::spawn(move || stay_with(id, || edge_window::opened_since(&before), FOUND_WITHIN, LOOK_EVERY));
}

/// Edge may have to start first.
const FOUND_WITHIN: Duration = Duration::from_secs(20);
const LOOK_EVERY: Duration = Duration::from_millis(100);

fn stay_with<W: Window + 'static>(id: u64, find: impl Fn() -> Option<W>, within: Duration, every: Duration) {
    let until = Instant::now() + within;
    // Also when the wait has ended meanwhile: a sign-in that needed no click
    // leaves its window behind just the same.
    let window: Arc<dyn Window> = loop {
        if let Some(window) = find() {
            break Arc::new(window);
        }
        if Instant::now() >= until {
            see(id, Seen::Unknown, None);
            return;
        }
        std::thread::sleep(every);
    };
    window.place();
    // Windows does not always give a new window the front.
    window.show();
    let mut waits = see(id, Seen::Open, Some(window.clone()));
    while waits && window.is_open() {
        std::thread::sleep(every);
        waits = is_waiting(id);
    }
    if waits {
        see(id, Seen::Closed, None);
    } else {
        window.close();
    }
}

/// Notes what became of a wait's window; whether the app still waits.
fn see(id: u64, seen: Seen, window: Option<Arc<dyn Window>>) -> bool {
    if !is_waiting(id) {
        return false;
    }
    change(false, |waits| {
        if let Some(open) = waits.open.iter_mut().find(|o| o.shown.id == id) {
            open.shown.window = seen;
            open.window = window;
        }
    });
    true
}

fn is_waiting(id: u64) -> bool {
    WAITS.lock().is_ok_and(|waits| waits.open.iter().any(|o| o.shown.id == id))
}

impl Wait {
    /// Microsoft answered: the app may come back to the front.
    pub fn answered(mut self) {
        self.answered = true;
    }
}

impl Drop for Wait {
    fn drop(&mut self) {
        change(self.answered, |waits| waits.open.retain(|o| o.shown.id != self.id));
    }
}

fn change(answered: bool, with: impl FnOnce(&mut Waits)) {
    let Ok(mut waits) = WAITS.lock() else { return };
    waits.change += 1;
    with(&mut waits);
    let now = waits.now();
    drop(waits);
    if let Some(watcher) = WATCHER.get() {
        watcher(now, answered);
    }
}

pub fn current() -> Option<Now> {
    WAITS.lock().ok().map(|waits| waits.now())
}

const NOT_WAITING: &str = "The app is not waiting for this sign-in any more.";

/// Brings the sign-in window to the front. One that was closed opens again,
/// at the same address; so does one the app cannot see.
pub fn show(id: u64) -> Result<(), String> {
    let found = WAITS.lock().ok().and_then(|waits| waits.open.iter().find(|o| o.shown.id == id).map(|o| (o.url.clone(), o.browser.clone(), o.window.clone(), o.shown.window)));
    let (url, browser, window, seen) = found.ok_or(NOT_WAITING)?;
    match (seen, window) {
        // It comes to the front by itself.
        (Seen::Opening, _) => Ok(()),
        (Seen::Open, Some(window)) if window.is_open() => {
            window.show();
            Ok(())
        }
        // Seen closed a moment before its follower did: that one says so next.
        (Seen::Open, _) => Ok(()),
        (Seen::Closed, _) => {
            // Marked first: a second click does not open a second window.
            see(id, Seen::Opening, None);
            let before = edge_window::all();
            crate::browser::open_sign_in_with(&url, browser.as_deref()).inspect_err(|_| {
                see(id, Seen::Closed, None);
            })?;
            follow(id, before);
            Ok(())
        }
        (Seen::Unknown, _) => crate::browser::open_sign_in_with(&url, browser.as_deref()),
    }
}

pub fn cancel(id: u64) -> Result<(), String> {
    let found = WAITS.lock().ok().and_then(|waits| waits.open.iter().find(|o| o.shown.id == id).map(|o| o.cancel.clone()));
    found.ok_or(NOT_WAITING)?.cancel();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_is_shown_until_it_ends_and_its_cancel_ends_no_other() {
        // One process, many tests: only this test's own waits are looked at.
        let shown = |id: u64| WAITS.lock().unwrap().open.iter().any(|o| o.shown.id == id);
        let limit = Duration::from_secs(300);
        let (one, two) = (CancellationToken::new(), CancellationToken::new());
        let first = begin("https://login.microsoftonline.com/one", limit, Purpose::Connect, one.clone(), |_| Ok(())).unwrap();
        let second = begin("https://login.microsoftonline.com/two", limit, Purpose::Access("Azure"), two.clone(), |_| Ok(())).unwrap();
        let (a, b) = (first.id, second.id);
        assert!(a != b && shown(a) && shown(b));
        cancel(a).unwrap();
        assert!(one.is_cancelled() && !two.is_cancelled());
        second.answered();
        assert!(shown(a) && !shown(b));
        assert_eq!(cancel(b).unwrap_err(), NOT_WAITING);
        assert_eq!(show(b).unwrap_err(), NOT_WAITING);
        drop(first);
        assert!(!shown(a));
        assert_eq!(begin("https://login.microsoftonline.com/three", limit, Purpose::Setup, one, |_| Err("no browser".into())).err().as_deref(), Some("no browser"));
    }

    /// A window that is there, and counts what the app does with it.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<(bool, u32, u32)>>);

    impl Window for Fake {
        fn is_open(&self) -> bool {
            self.0.lock().unwrap().0
        }
        fn place(&self) {}
        fn show(&self) {
            self.0.lock().unwrap().1 += 1;
        }
        fn close(&self) {
            let mut fake = self.0.lock().unwrap();
            (fake.0, fake.2) = (false, fake.2 + 1);
        }
    }

    fn seen(id: u64) -> Option<Seen> {
        WAITS.lock().unwrap().open.iter().find(|o| o.shown.id == id).map(|o| o.shown.window)
    }

    fn until(what: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !what() {
            assert!(Instant::now() < end, "it never happened");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn waits() -> Wait {
        begin("https://login.microsoftonline.com/x", Duration::from_secs(300), Purpose::Connect, CancellationToken::new(), |_| Ok(())).unwrap()
    }

    const SOON: Duration = Duration::from_millis(5);

    #[test]
    fn one_sign_in_has_one_window_and_the_app_closes_it_at_the_end() {
        let (wait, window) = (waits(), Fake::default());
        window.0.lock().unwrap().0 = true;
        let (id, there) = (wait.id, window.clone());
        let follower = std::thread::spawn(move || stay_with(id, || Some(there.clone()), Duration::from_secs(5), SOON));
        until(|| seen(id) == Some(Seen::Open));
        show(id).unwrap();
        show(id).unwrap();
        assert_eq!(*window.0.lock().unwrap(), (true, 3, 0), "each time the same window comes to the front");
        wait.answered();
        follower.join().unwrap();
        assert_eq!(*window.0.lock().unwrap(), (false, 3, 1), "signed in: the app closes it");
    }

    #[test]
    fn a_closed_window_is_said_and_not_closed_again() {
        let (wait, window) = (waits(), Fake::default());
        window.0.lock().unwrap().0 = true;
        let (id, there) = (wait.id, window.clone());
        let follower = std::thread::spawn(move || stay_with(id, || Some(there.clone()), Duration::from_secs(5), SOON));
        until(|| seen(id) == Some(Seen::Open));
        window.0.lock().unwrap().0 = false;
        follower.join().unwrap();
        assert_eq!(seen(id), Some(Seen::Closed));
        assert_eq!(window.0.lock().unwrap().2, 0);
    }

    #[test]
    fn a_window_that_comes_after_the_sign_in_is_closed_and_one_never_seen_is_unknown() {
        let (wait, window) = (waits(), Fake::default());
        window.0.lock().unwrap().0 = true;
        let id = wait.id;
        drop(wait);
        let late = window.clone();
        stay_with(id, move || Some(late.clone()), Duration::from_secs(5), SOON);
        assert_eq!(window.0.lock().unwrap().2, 1);

        let wait = waits();
        stay_with(wait.id, || None::<Fake>, Duration::from_millis(20), SOON);
        assert_eq!(seen(wait.id), Some(Seen::Unknown));
    }

    #[test]
    fn the_window_is_told_what_it_shows_and_never_the_address() {
        let waiting = Waiting { id: 3, ends_at: 5, profile: Some("Lab".into()), purpose: Purpose::Access("Azure"), window: Seen::Open };
        assert_eq!(serde_json::to_value(Now { change: 4, waiting: Some(waiting) }).unwrap(), serde_json::json!({ "change": 4, "waiting": { "id": 3, "endsAt": 5, "profile": "Lab", "purpose": { "kind": "access", "name": "Azure" }, "window": "open" } }));
        assert_eq!(serde_json::to_value(Purpose::Setup).unwrap(), serde_json::json!({ "kind": "setup" }));
    }
}
