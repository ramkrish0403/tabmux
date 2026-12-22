//! Groups bursts of address and title changes, so a page that rewrites its
//! title many times a second cannot flood the daemon and the interface.

use std::collections::HashMap;
use std::time::{Duration, Instant};

const PAUSE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageChange {
    pub url: Option<String>,
    pub title: Option<String>,
}

/// What the caller has to do after recording a change.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Send(PageChange),
    /// Call `flush` after this time.
    FlushIn(Duration),
    /// A flush is already on its way and will include this change.
    Nothing,
}

#[derive(Default)]
struct Tab {
    last_sent: Option<Instant>,
    waiting: Option<PageChange>,
}

#[derive(Default)]
pub struct Throttle {
    tabs: HashMap<String, Tab>,
}

impl Throttle {
    /// The first change goes out at once, later ones at most every 500 ms.
    pub fn record(&mut self, tab_id: &str, change: PageChange, now: Instant) -> Next {
        let tab = self.tabs.entry(tab_id.to_string()).or_default();
        if let Some(waiting) = &mut tab.waiting {
            waiting.url = change.url.or(waiting.url.take());
            waiting.title = change.title.or(waiting.title.take());
            return Next::Nothing;
        }
        let left = tab.last_sent.map_or(Duration::ZERO, |sent| {
            (sent + PAUSE).saturating_duration_since(now)
        });
        if left.is_zero() {
            tab.last_sent = Some(now);
            Next::Send(change)
        } else {
            tab.waiting = Some(change);
            Next::FlushIn(left)
        }
    }

    pub fn flush(&mut self, tab_id: &str, now: Instant) -> Option<PageChange> {
        let tab = self.tabs.get_mut(tab_id)?;
        let change = tab.waiting.take()?;
        tab.last_sent = Some(now);
        Some(change)
    }

    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.tabs.retain(|id, _| keep(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(text: &str) -> PageChange {
        PageChange {
            title: Some(text.into()),
            ..Default::default()
        }
    }

    fn url(text: &str) -> PageChange {
        PageChange {
            url: Some(text.into()),
            ..Default::default()
        }
    }

    #[test]
    fn throttle_sends_first_then_every_500ms() {
        let mut throttle = Throttle::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(
            throttle.record("a", title("1"), at(0)),
            Next::Send(title("1"))
        );
        assert_eq!(
            throttle.record("a", title("2"), at(100)),
            Next::FlushIn(Duration::from_millis(400))
        );
        // One timer is already running.
        assert_eq!(throttle.record("a", title("3"), at(200)), Next::Nothing);
        // Other tabs are not held back.
        assert_eq!(
            throttle.record("b", title("x"), at(200)),
            Next::Send(title("x"))
        );
        assert_eq!(throttle.flush("a", at(500)), Some(title("3")));
        // The pause starts again after each send.
        assert_eq!(
            throttle.record("a", title("4"), at(600)),
            Next::FlushIn(Duration::from_millis(400))
        );
        assert_eq!(throttle.flush("a", at(1000)), Some(title("4")));
        assert_eq!(
            throttle.record("a", title("5"), at(1500)),
            Next::Send(title("5"))
        );
    }

    #[test]
    fn throttle_keeps_last_value() {
        let mut throttle = Throttle::default();
        let start = Instant::now();
        throttle.record("a", url("https://a/1"), start);
        for n in 2..100 {
            throttle.record("a", url(&format!("https://a/{n}")), start);
            throttle.record("a", title(&format!("{n}")), start);
        }
        let last = PageChange {
            url: Some("https://a/99".into()),
            title: Some("99".into()),
        };
        assert_eq!(throttle.flush("a", start + PAUSE), Some(last));
        assert_eq!(throttle.flush("a", start + PAUSE), None);
    }

    #[test]
    fn closed_tabs_are_forgotten() {
        let mut throttle = Throttle::default();
        let now = Instant::now();
        throttle.record("a", title("1"), now);
        throttle.record("a", title("2"), now);
        throttle.retain(|id| id != "a");
        assert_eq!(throttle.flush("a", now + PAUSE), None);
    }
}
