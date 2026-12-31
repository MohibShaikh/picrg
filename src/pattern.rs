//! Builds the search pattern, forgiving the stray spaces OCR adds around symbols.
//!
//! OCR often reads `setError(x);` as `setError(x) ;` and `--flag` as `- -flag`.
//! So next to a symbol, spaces are optional. Between letters and digits they still
//! count: otherwise "cat" would match "magic at".

use anyhow::Result;
use regex::Regex;
use regex_syntax::ParserBuilder;
use regex_syntax::hir::{Class, Hir, HirKind, Repetition};

pub fn build(pattern: &str, plain_text: bool, ignore_case: bool) -> Result<Regex> {
    let pattern = if plain_text {
        regex::escape(pattern)
    } else {
        pattern.to_string()
    };
    let parsed = ParserBuilder::new()
        .case_insensitive(ignore_case)
        .build()
        .parse(&pattern)?;
    Ok(Regex::new(&forgive_spaces(&parsed).to_string())?)
}

fn forgive_spaces(hir: &Hir) -> Hir {
    match hir.kind() {
        HirKind::Literal(_) | HirKind::Concat(_) => {
            let mut parts = Vec::new();
            split(hir, &mut parts);
            join(parts)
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

    #[track_caller]
    fn check(pattern: &str, line: &str, expected: bool) {
        let found = build(pattern, false, false).unwrap().is_match(line);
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
    fn ordinary_regex_features_still_work() {
        check(r"^Error \d+$", "Error 500", true);
        check(r"^Error \d+$", "An Error 500", false);
        check(r"a.c", "abc", true);
        check(r"\bcat\b", "a cat sat", true);
        check("", "anything", true);
        assert!(build("error", false, true).unwrap().is_match("ERROR"));
        assert!(!build("error", false, false).unwrap().is_match("ERROR"));
        assert!(!build("a.c", true, false).unwrap().is_match("abc"));
        assert!(build("(", false, false).is_err());
    }
}
