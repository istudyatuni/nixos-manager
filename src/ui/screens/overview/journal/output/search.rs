use std::{collections::VecDeque, ops::Range};

use regex::{Regex, RegexBuilder};

#[derive(Default)]
pub(super) struct Search {
    pub query: String,
    pattern: Option<Regex>,
    matches: VecDeque<Match>,
    current: usize,
    pub reveal: bool,
}

pub(super) struct Match {
    pub line: usize,
    pub bytes: Range<usize>,
}

impl Search {
    pub fn new(query: String) -> Self {
        let pattern = if query.is_empty() {
            None
        } else {
            RegexBuilder::new(&regex::escape(&query))
                .case_insensitive(true)
                .build()
                .ok()
        };
        Self {
            query,
            pattern,
            ..Self::default()
        }
    }

    pub fn scan(&mut self, line: usize, text: &str) {
        if let Some(pattern) = &self.pattern {
            let was_empty = self.matches.is_empty();
            self.matches
                .extend(pattern.find_iter(text).map(|found| Match {
                    line,
                    bytes: found.range(),
                }));
            self.reveal |= was_empty && !self.matches.is_empty();
        }
    }

    pub fn discard_before(&mut self, first: usize) {
        let removed = self.matches.partition_point(|found| found.line < first);
        self.matches.drain(..removed);
        self.reveal |= self.current < removed;
        self.current = self.current.saturating_sub(removed);
    }

    pub fn selected(&self) -> Option<&Match> {
        self.matches.get(self.current)
    }

    pub fn matches_in(
        &self,
        line: usize,
        bytes: Range<usize>,
    ) -> impl Iterator<Item = (&Match, bool)> {
        let start = self
            .matches
            .partition_point(|found| (found.line, found.bytes.end) <= (line, bytes.start));
        self.matches
            .range(start..)
            .take_while(move |found| found.line == line && found.bytes.start < bytes.end)
            .enumerate()
            .map(move |(offset, found)| (found, start + offset == self.current))
    }

    pub fn count(&self) -> (usize, usize) {
        let total = self.matches.len();
        ((self.current + 1).min(total), total)
    }

    pub fn advance(&mut self, forward: bool) {
        let total = self.matches.len();
        if total > 0 {
            self.current = if forward {
                (self.current + 1) % total
            } else {
                self.current.checked_sub(1).unwrap_or(total - 1)
            };
            self.reveal = true;
        }
    }
}
