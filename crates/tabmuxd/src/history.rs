//! What a terminal has printed, with the size it had at the time. Programs move the
//! cursor for the width they know, so the same output needs the same size again.
use std::collections::VecDeque;
use tabmux_protocol::{SizeChange, TermSize};

pub const CAP: usize = 256 * 1024;

pub struct History {
    bytes: VecDeque<u8>,
    /// How many bytes came before the first one that is kept.
    dropped: u64,
    /// The sizes, and after how many bytes each began. Never empty.
    sizes: VecDeque<(u64, TermSize)>,
}

/// Output that was printed in one size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub size: TermSize,
    pub bytes: Vec<u8>,
}

impl History {
    pub fn new(size: TermSize) -> Self {
        Self {
            bytes: VecDeque::new(),
            dropped: 0,
            sizes: VecDeque::from([(0, size)]),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
        let extra = self.bytes.len().saturating_sub(CAP);
        self.bytes.drain(..extra);
        self.dropped += extra as u64;
        while self
            .sizes
            .get(1)
            .is_some_and(|(from, _)| *from <= self.dropped)
        {
            self.sizes.pop_front();
        }
    }

    pub fn resize(&mut self, size: TermSize) {
        let end = self.dropped + self.bytes.len() as u64;
        // Nothing was printed in the size before, so nobody needs to know about it.
        if self.sizes.back().is_some_and(|(from, _)| *from == end) {
            self.sizes.pop_back();
        }
        if self.sizes.back().is_none_or(|(_, last)| *last != size) {
            self.sizes.push_back((end, size));
        }
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn as_slices(&self) -> (&[u8], &[u8]) {
        self.bytes.as_slices()
    }

    /// The sizes in order, for output that is sent after `before` other bytes.
    pub fn sizes(&self, before: usize) -> Vec<SizeChange> {
        let place = |from: u64| match from.saturating_sub(self.dropped) as usize {
            0 => 0,
            at => before + at,
        };
        let sizes = self.sizes.iter();
        sizes
            .map(|(from, size)| SizeChange {
                at: place(*from),
                size: *size,
            })
            .collect()
    }

    /// Whether what is kept was printed in several widths.
    pub fn changed_width(&self) -> bool {
        let mut widths = self.sizes.iter().map(|(_, size)| size.cols);
        let first = widths.next();
        widths.any(|cols| Some(cols) != first)
    }

    /// The last `limit` bytes or less, from the start of a line. The final part has
    /// the current size and may be empty.
    pub fn parts(&self, limit: usize) -> Vec<Part> {
        let mut start = self.bytes.len().saturating_sub(limit);
        if start > 0 {
            let line = self.bytes.range(start..).position(|b| *b == b'\n');
            start = line.map_or(self.bytes.len(), |at| start + at + 1);
        }
        let mut parts = Vec::new();
        for (idx, (from, size)) in self.sizes.iter().enumerate() {
            let next = self.sizes.get(idx + 1);
            let place = |at: u64| at.saturating_sub(self.dropped) as usize;
            let end = next.map_or(self.bytes.len(), |(from, _)| place(*from));
            let from = place(*from).max(start);
            if from < end || next.is_none() {
                let bytes = self.bytes.range(from.min(end)..end).copied().collect();
                parts.push(Part { size: *size, bytes });
            }
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: TermSize = TermSize {
        cols: 120,
        rows: 40,
    };
    const NARROW: TermSize = TermSize { cols: 50, rows: 30 };

    fn part(size: TermSize, text: &str) -> Part {
        Part {
            size,
            bytes: text.into(),
        }
    }

    #[test]
    fn keeps_the_size_of_every_output() {
        let mut history = History::new(WIDE);
        assert_eq!(history.parts(100), [part(WIDE, "")]);
        history.push(b"one\n");
        history.resize(NARROW);
        history.push(b"two\n");
        history.resize(WIDE);
        assert_eq!(
            history.parts(100),
            [part(WIDE, "one\n"), part(NARROW, "two\n"), part(WIDE, "")]
        );
    }

    #[test]
    fn forgets_sizes_nothing_was_printed_in() {
        let mut history = History::new(WIDE);
        history.push(b"one\n");
        for size in [NARROW, WIDE, NARROW, WIDE] {
            history.resize(size);
        }
        history.push(b"two\n");
        assert_eq!(history.parts(100), [part(WIDE, "one\ntwo\n")]);
    }

    #[test]
    fn a_limit_cuts_between_lines() {
        let mut history = History::new(WIDE);
        history.push(b"one\ntwo\n");
        history.resize(NARROW);
        history.push(b"three\nfour\n");
        assert_eq!(history.parts(9), [part(NARROW, "four\n")]);
        assert_eq!(history.parts(12), [part(NARROW, "three\nfour\n")]);
        assert_eq!(history.parts(3), [part(NARROW, "")]);
    }

    #[test]
    fn stays_within_its_cap() {
        let mut history = History::new(WIDE);
        history.push(&vec![b'a'; CAP - 2]);
        history.resize(NARROW);
        history.push(b"bcd");
        let parts = history.parts(usize::MAX);
        assert_eq!(parts[0].bytes.len(), CAP - 3);
        assert_eq!(parts[1], part(NARROW, "bcd"));
        history.push(&vec![b'e'; CAP]);
        let parts = history.parts(usize::MAX);
        assert_eq!(
            (parts.len(), parts[0].size, parts[0].bytes.len()),
            (1, NARROW, CAP)
        );
    }
}
