//! Keeps a page from locking the window by showing one message after another.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A message this soon after the user closed the last one was not expected.
const AGAIN: Duration = Duration::from_secs(1);
/// A stopped page may show messages again after being quiet for this long.
const QUIET: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Show { may_stop: bool },
    /// The user does not want to see it.
    Skip,
}

#[derive(Default)]
pub struct Messages {
    pages: HashMap<String, Page>,
}

enum Page {
    /// The user closed its last message then.
    Closed(Instant),
    /// The user wants no more of them. It last tried then.
    Stopped(Instant),
}

impl Page {
    fn is_over(&self, now: Instant) -> bool {
        let (since, limit) = match self {
            Page::Closed(at) => (at, AGAIN),
            Page::Stopped(at) => (at, QUIET),
        };
        now.saturating_duration_since(*since) > limit
    }
}

impl Messages {
    /// What to do with a message this page wants to show now.
    pub fn next(&mut self, page: &str, now: Instant) -> Decision {
        self.pages.retain(|_, page| !page.is_over(now));
        match self.pages.get_mut(page) {
            None => Decision::Show { may_stop: false },
            Some(Page::Closed(_)) => Decision::Show { may_stop: true },
            Some(Page::Stopped(at)) => {
                *at = now;
                Decision::Skip
            }
        }
    }

    pub fn closed(&mut self, page: &str, stop: bool, now: Instant) {
        let state = if stop { Page::Stopped(now) } else { Page::Closed(now) };
        self.pages.insert(page.to_string(), state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOW: Decision = Decision::Show { may_stop: false };
    const OFFER: Decision = Decision::Show { may_stop: true };

    fn after(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    #[test]
    fn a_page_showing_one_message_after_another_can_be_stopped() {
        let mut messages = Messages::default();
        let start = Instant::now();
        assert_eq!(messages.next("a", start), SHOW);
        // However long the user took to read it.
        messages.closed("a", false, after(start, 60_000));
        assert_eq!(messages.next("a", after(start, 60_100)), OFFER);
        messages.closed("a", false, after(start, 61_000));
        assert_eq!(messages.next("a", after(start, 61_100)), OFFER);
        messages.closed("a", true, after(start, 62_000));
        assert_eq!(messages.next("a", after(start, 62_100)), Decision::Skip);
    }

    #[test]
    fn a_question_now_and_then_is_nothing_special() {
        let mut messages = Messages::default();
        let start = Instant::now();
        assert_eq!(messages.next("a", start), SHOW);
        messages.closed("a", false, after(start, 500));
        assert_eq!(messages.next("a", after(start, 1_600)), SHOW);
    }

    // Reloading must not help a page either, so only being quiet does.
    #[test]
    fn a_stopped_page_stays_stopped_while_it_goes_on() {
        let mut messages = Messages::default();
        let start = Instant::now();
        messages.next("a", start);
        messages.closed("a", true, start);
        for second in [5, 14, 23, 32] {
            let now = after(start, second * 1000);
            assert_eq!(messages.next("a", now), Decision::Skip, "{second}");
        }
        assert_eq!(messages.next("a", after(start, 42_001)), SHOW);
    }

    #[test]
    fn pages_do_not_affect_each_other() {
        let mut messages = Messages::default();
        let start = Instant::now();
        messages.next("a", start);
        messages.closed("a", true, start);
        assert_eq!(messages.next("b", start), SHOW);
        assert_eq!(messages.next("a", start), Decision::Skip);
    }

    #[test]
    fn closed_pages_are_forgotten() {
        let mut messages = Messages::default();
        let start = Instant::now();
        for n in 0..100 {
            messages.next(&format!("page {n}"), start);
            messages.closed(&format!("page {n}"), n % 2 == 0, start);
        }
        messages.next("a", after(start, 10_001));
        assert!(messages.pages.len() <= 1, "{}", messages.pages.len());
    }
}
