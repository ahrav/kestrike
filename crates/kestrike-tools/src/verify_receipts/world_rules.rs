//! The spans these readers compare are byte offsets of one masked code. The masked code holds one
//! byte for each byte of its source, so the offset of a string literal places it inside or outside
//! an array's span.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::fault::Fault;
use super::source::crate_source;
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::json::Text;
use crate::production_text::closing;

pub(super) const WORLD_TESTS: &str = "crates/kestrike/src/net/world_tests";

static TEXT_ARRAY: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"const ({WORD}+): &\[&str\] = &\[")));

pub(super) fn starts_word(masked: &str, at: usize) -> bool {
    !masked[..at].chars().next_back().is_some_and(is_word)
}

/// `array_bodies` returns, by the name group 1 of `pattern` captures, the span between the `[`
/// that ends each match of `pattern` in `masked` and the `]` that closes it. A match that starts
/// behind a word character and a bracket that never closes give no span, and a later array of one
/// name replaces the earlier one.
pub(super) fn array_bodies<'a>(masked: &'a str, pattern: &Regex) -> HashMap<&'a str, Range<usize>> {
    let mut bodies = HashMap::new();
    for found in pattern.captures_iter(masked) {
        let (whole, name) = (found.get_match(), found.get(1).expect("group 1"));
        if !starts_word(masked, whole.start()) {
            continue;
        }
        let mut depth = 0usize;
        for (at, byte) in masked.bytes().enumerate().skip(whole.end() - 1) {
            match byte {
                b'[' => depth += 1,
                b']' => depth = depth.saturating_sub(1),
                _ => continue,
            }
            if depth == 0 {
                bodies.insert(name.as_str(), whole.end()..at);
                break;
            }
        }
    }
    bodies
}

/// `fn_body` returns the masked text from behind the `{` that opens the first function `name` of
/// `masked` to the offset [`closing`] returns for that `{`, or the empty text. A header starts a
/// line with optional blanks and an optional `pub` visibility, names `fn <name>` ahead of a
/// non-word character, and reaches its `{` before any `;`.
pub(super) fn fn_body<'a>(masked: &'a str, name: &str) -> &'a str {
    let header = compiled(&format!(
        r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?{SPACE}+)?fn {}",
        regex::escape(name)
    ));
    for found in header.find_iter(masked) {
        let rest = &masked[found.end()..];
        if rest.chars().next().is_some_and(is_word) {
            continue;
        }
        let Some(brace) = rest
            .find(['{', ';'])
            .filter(|&at| rest[at..].starts_with('{'))
        else {
            continue;
        };
        let opened = found.end() + brace;
        return closing(masked, opened).map_or("", |end| &masked[opened + 1..end]);
    }
    ""
}

fn constants(body: &str) -> impl Iterator<Item = &str> {
    body.split(|c| !is_word(c)).filter(|word| {
        word.starts_with(|c: char| c.is_ascii_uppercase())
            && word
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    })
}

/// `rule_texts` returns the rule texts of `narrate/rules.rs` under the world tests of `top`: the
/// value of each string literal that starts inside a `const <NAME>: &[&str] = &[` array whose name
/// the body of `scoped` holds as a whole word.
///
/// # Errors
///
/// `rule_texts` returns the [`Fault`] of [`crate_source`] for `narrate/rules.rs`.
pub fn rule_texts(top: &Path) -> Result<HashSet<Text>, Fault> {
    let under = top.join(WORLD_TESTS);
    let source = crate_source(&under.join("narrate/rules.rs"), &under)?;
    let masked = source.views.masked();
    let arrays = array_bodies(masked, &TEXT_ARRAY);
    let listed: Vec<&Range<usize>> = constants(fn_body(masked, "scoped"))
        .filter_map(|name| arrays.get(name))
        .collect();
    Ok(source
        .views
        .strings()
        .filter(|(at, _)| listed.iter().any(|body| body.contains(at)))
        .map(|(_, value)| Text::from(value))
        .collect())
}
