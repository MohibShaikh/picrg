//! Builds the search pattern, forgiving the stray spaces OCR adds around symbols.
//!
//! OCR often reads `setError(x);` as `setError(x) ;` and `--flag` as `- -flag`.
//! So next to a symbol, spaces are optional. OCR also splits long words, so
//! `reverted` finds `rever ted`, but only as whole words: otherwise "cat" would
//! match "magic at".

use crate::Args;
use anyhow::Result;
use regex::Regex;
use regex_syntax::ParserBuilder;
use regex_syntax::hir::{Class, Hir, HirKind, Look, Repetition};

pub fn build(args: &Args) -> Result<Regex> {
    let patterns: Vec<String> = args
        .patterns
        .iter()
        .chain(&args.pattern)
        .map(|pattern| match args.fixed_strings {
            true => regex::escape(pattern),
            false => pattern.clone(),
        })
        .collect();
    let mut pattern = match patterns.as_slice() {
        [only] => only.clone(),
        several => format!("(?:{})", several.join(")|(?:")),
    };
    let ignore_case = args.ignore_case || !(args.case_sensitive || has_capital(&pattern));
    if args.word_regexp {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    parse(&pattern, ignore_case).map_err(|e| match args.fixed_strings {
        true => e,
        false => e.context(
            "that isn't a valid regular expression. Add -F to search for it as plain text",
        ),
    })
}

/// Whether the pattern has a capital letter, not counting codes such as `\S`.
fn has_capital(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c.is_uppercase() {
            return true;
        }
    }
    false
}

fn parse(pattern: &str, ignore_case: bool) -> Result<Regex> {
    let parsed = ParserBuilder::new()
        .case_insensitive(ignore_case)
        .build()
        .parse(pattern)?;
    Ok(Regex::new(&forgive_spaces(&parsed).to_string())?)
}

fn forgive_spaces(hir: &Hir) -> Hir {
    match hir.kind() {
        HirKind::Literal(_) | HirKind::Concat(_) => {
            let mut parts = Vec::new();
            split(hir, &mut parts);
            join(forgive_splits(parts))
        }
        HirKind::Alternation(options) => {
            Hir::alternation(options.iter().map(forgive_spaces).collect())
        }
        HirKind::Capture(group) => forgive_spaces(&group.sub),
        HirKind::Repetition(rep) => {
            let mut sub = forgive_spaces(&rep.sub);
            if is_symbol(&rep.sub) {
                sub = Hir::concat(vec![sub, spaces()]); // `-{2}` should match "- -"
            }
            Hir::repetition(Repetition {
                sub: Box::new(sub),
                ..rep.clone()
            })
        }
        HirKind::Empty | HirKind::Class(_) | HirKind::Look(_) => hir.clone(),
    }
}

/// Breaks a sequence into single characters and other pieces.
fn split(hir: &Hir, parts: &mut Vec<Hir>) {
    match hir.kind() {
        HirKind::Concat(items) => items.iter().for_each(|item| split(item, parts)),
        HirKind::Literal(text) => match std::str::from_utf8(&text.0) {
            Ok(text) => parts.extend(
                text.chars()
                    .map(|c| Hir::literal(c.to_string().into_bytes())),
            ),
            Err(_) => parts.push(hir.clone()),
        },
        _ => parts.push(forgive_spaces(hir)),
    }
}

/// Lets each word of 5 or more letters contain one stray space.
fn forgive_splits(parts: Vec<Hir>) -> Vec<Hir> {
    let mut out = Vec::new();
    for run in parts.chunk_by(|a, b| is_letter(a) == is_letter(b)) {
        if !is_letter(&run[0]) || run.len() < 5 {
            out.extend_from_slice(run);
            continue;
        }
        let (start, end) = (word_edge(&run[0]), word_edge(&run[run.len() - 1]));
        let mut ways = vec![Hir::concat(run.to_vec())];
        // Splits leave at least two letters on each side.
        ways.extend((2..run.len() - 1).map(|at| {
            let mut way = vec![start.clone()];
            way.extend_from_slice(&run[..at]);
            way.push(Hir::literal(*b" "));
            way.extend_from_slice(&run[at..]);
            way.push(end.clone());
            Hir::concat(way)
        }));
        out.push(Hir::alternation(ways));
    }
    out
}

/// The edge of a word, next to this letter. The regex engine is many times slower with
/// the edge that knows every alphabet, so only use it for letters that need it.
fn word_edge(letter: &Hir) -> Hir {
    let plain = match letter.kind() {
        HirKind::Class(Class::Unicode(class)) => {
            class.ranges().first().is_some_and(|r| r.start().is_ascii())
        }
        _ => literal_char(letter).is_some_and(|c| c.is_ascii()),
    };
    Hir::look(if plain {
        Look::WordAscii
    } else {
        Look::WordUnicode
    })
}

/// One letter, or the two forms of it when ignoring case.
fn is_letter(hir: &Hir) -> bool {
    match hir.kind() {
        HirKind::Class(Class::Unicode(class)) => {
            let ranges = class.ranges();
            ranges.len() <= 3
                && ranges
                    .iter()
                    .all(|r| r.len() == 1 && r.start().is_alphabetic())
        }
        _ => literal_char(hir).is_some_and(char::is_alphabetic),
    }
}

/// Puts the pieces back together with optional spaces around each symbol.
fn join(parts: Vec<Hir>) -> Hir {
    let symbol: Vec<bool> = parts.iter().map(is_symbol).collect();
    let mut out = Vec::new();
    for (i, part) in parts.into_iter().enumerate() {
        let after_symbol = i > 0 && symbol[i - 1];
        let before_symbol = symbol.get(i + 1) == Some(&true);
        if literal_char(&part) == Some(' ') && (after_symbol || before_symbol) {
            out.push(spaces());
            continue;
        }
        if i > 0 && (symbol[i] || after_symbol) {
            out.push(spaces());
        }
        out.push(part);
    }
    Hir::concat(out)
}

/// ` *`
fn spaces() -> Hir {
    let sub = Box::new(Hir::literal(*b" "));
    Hir::repetition(Repetition {
        min: 0,
        max: None,
        greedy: true,
        sub,
    })
}

fn is_symbol(hir: &Hir) -> bool {
    let symbol = |c: char| !c.is_alphanumeric() && !c.is_whitespace();
    match hir.kind() {
        // A small set such as [;:] counts too, but not a wide one such as `.` or `\W`.
        HirKind::Class(Class::Unicode(class)) => class
            .ranges()
            .iter()
            .all(|r| r.len() <= 8 && (r.start()..=r.end()).all(symbol)),
        _ => literal_char(hir).is_some_and(symbol),
    }
}

fn literal_char(hir: &Hir) -> Option<char> {
    let HirKind::Literal(text) = hir.kind() else {
        return None;
    };
    let mut chars = std::str::from_utf8(&text.0).ok()?.chars();
    chars.next().filter(|_| chars.next().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn search_for(args: &[&str]) -> Result<Regex> {
        // `--` for patterns such as `--release`.
        let (options, pattern) = args.split_at(args.len() - 1);
        let args = [&["picrg"], options, &["--"], pattern].concat();
        build(&Args::parse_from(args))
    }

    #[test]
    fn options_work_like_rg() {
        let finds = |args: &[&str], line: &str| search_for(args).unwrap().is_match(line);
        assert!(finds(&["error"], "ERROR"));
        assert!(!finds(&["Error"], "ERROR"));
        assert!(
            finds(&[r"error\S"], "ERROR!"),
            "\\S is not a capital letter"
        );
        assert!(finds(&["-w", "cat|dog"], "a dog ran"));
        assert!(!finds(&["-w", "cat|dog"], "dogs and concat"));
    }

    #[track_caller]
    fn check(pattern: &str, line: &str, expected: bool) {
        let found = search_for(&[pattern]).unwrap().is_match(line);
        assert_eq!(found, expected, "{pattern:?} on {line:?}");
    }

    #[test]
    fn stray_spaces_near_symbols_are_ignored() {
        check(r"setError\(undefined\);", "setError(undefined) ;", true);
        check("--release", "cargo build - -release", true);
        check("-{2}release", "cargo build - -release", true);
        check("regex::escape", "regex: : escape", true);
        check("MAX_RETRIES", "MAX _RETRIES", true);
        check(r#""retry_after":\d+"#, r#""retry_after" :30"#, true);
        check(r"(foo|bar)\(\)", "bar( )", true);
        // Also the other way round: the pattern has a space that OCR missed.
        check("Settings > Privacy", "Settings> Privacy", true);
    }

    #[test]
    fn spaces_between_words_still_count() {
        check("cat", "magic at", false);
        check("not able", "notable", false);
        check("INV-20", "INV-2 0", false);
        check("not able", "not able", true);
    }

    #[test]
    fn split_words_are_found() {
        check("reverted", "invest rever ted", true);
        check("invest reverted now", "invest rever ted now", true);
        check("reverted", "it never ted", false);
        check("reverted", "re ver ted", false);
        check("eaten", "great en", false);
        assert!(
            search_for(&["-i", "REVERTED"])
                .unwrap()
                .is_match("Rever ted")
        );
    }

    #[test]
    fn ordinary_regex_features_still_work() {
        check(r"^Error \d+$", "Error 500", true);
        check(r"^Error \d+$", "An Error 500", false);
        check(r"a.c", "abc", true);
        check(r"\bcat\b", "a cat sat", true);
        check("", "anything", true);
        assert!(search_for(&["-i", "error"]).unwrap().is_match("ERROR"));
        assert!(!search_for(&["-s", "error"]).unwrap().is_match("ERROR"));
        assert!(!search_for(&["-F", "a.c"]).unwrap().is_match("abc"));
        assert!(search_for(&["("]).is_err());
    }
}
