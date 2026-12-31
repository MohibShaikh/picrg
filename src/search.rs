//! Matches a search against the text of one image. Nothing here is remembered between
//! images, so any number of threads can do it at once.

use crate::Args;
use crate::cache::Saved;
use crate::ocr::Page;
use crate::pattern;
use anyhow::Result;
use regex::Regex;

/// What the user asked for. Give each thread its own clone: threads sharing one `Regex`
/// queue for its scratch space.
#[derive(Clone)]
pub struct Query {
    pub pattern: Regex,
    max_count: usize,
    /// List images whose text may be incomplete, instead of matching.
    unsure: bool,
}

/// What one image gave.
pub enum Answer {
    /// The page, and which of its lines match.
    Found(Page, Vec<usize>),
    /// `unsure`: some of its text may be missing, so "nothing found" is not certain.
    Nothing { unsure: bool },
}

impl Query {
    pub fn new(args: &Args) -> Result<Query> {
        Ok(Query {
            pattern: pattern::build(args)?,
            max_count: args.max_count.unwrap_or(usize::MAX),
            unsure: args.unsure,
        })
    }

    pub fn saved(&self, saved: &Saved) -> Answer {
        let unsure = saved.unclear > 0 || saved.lines().next().is_none();
        self.decide(self.hits(saved.lines()), unsure, || saved.unpack())
    }

    pub fn page(&self, page: Page) -> Answer {
        let hits = self.hits(page.lines.iter().map(|line| line.text.as_str()));
        let unsure = page.lines.is_empty() || page.unclear > 0;
        self.decide(hits, unsure, || page)
    }

    fn hits<'a>(&self, lines: impl Iterator<Item = &'a str>) -> Vec<usize> {
        if self.unsure {
            return Vec::new();
        }
        lines
            .enumerate()
            .filter(|(_, text)| self.pattern.is_match(text))
            .map(|(i, _)| i)
            .take(self.max_count)
            .collect()
    }

    fn decide(&self, hits: Vec<usize>, unsure: bool, page: impl FnOnce() -> Page) -> Answer {
        if !hits.is_empty() || (self.unsure && unsure) {
            Answer::Found(page(), hits)
        } else {
            Answer::Nothing { unsure }
        }
    }
}
