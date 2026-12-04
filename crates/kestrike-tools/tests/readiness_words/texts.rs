//! Text functions that hand cases call on a guide's or a runbook's text.

use std::sync::LazyLock;

use kestrike_tools::classes;
use kestrike_tools::readiness;
use kestrike_tools::text::{self, Text};
use regex::Regex;

const CLOSING: &[u8] = b"])*_\"'";

pub(super) fn joined(text: &str) -> String {
    text::words(text).collect::<Vec<_>>().join(" ")
}

/// `table_lines` is `(id, line)` for each line that [`readiness::visible`] shows and that opens with a
/// cell holding one id in a code span: `` | `id` | ``, the id a lowercase letter or digit followed by
/// lowercase letters, digits and hyphens.
pub(crate) fn table_lines(text: &str) -> Vec<(String, &str)> {
    readiness::visible(text)
        .into_iter()
        .filter_map(|(_, line)| {
            let rest = line.strip_prefix("| `")?;
            let length = rest
                .bytes()
                .take_while(|byte| {
                    byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-'
                })
                .count();
            let id = &rest[..length];
            (id.bytes().next().is_some_and(|first| first != b'-')
                && rest[length..].starts_with("` |"))
            .then(|| (id.to_owned(), line))
        })
        .collect()
}

/// `sentences` cuts a table cell behind each `.`, `?` or `!` that a blank follows, where only the
/// closing marks of `CLOSING` and whole link destinations `](...)` stand between them, outside the
/// code spans [`readiness::spans`] gives and outside link destinations. `sentences` strips each part
/// and drops empty parts.
pub(crate) fn sentences(cell: &str) -> Vec<String> {
    let mut masked = cell.as_bytes().to_vec();
    for span in readiness::spans(cell) {
        masked[span].fill(b'x');
    }
    let mut at = 0;
    while let Some(found) = find(&masked[at..], b"](") {
        let open = at + found;
        match masked[open + 2..].iter().position(|&byte| byte == b')') {
            Some(close) => {
                let end = open + 2 + close + 1;
                masked[open..end].fill(b')');
                at = end;
            }
            None => break,
        }
    }
    let mut cuts = vec![0];
    let mut at = 0;
    while at < masked.len() {
        if b".?!".contains(&masked[at]) {
            let mut end = at + 1;
            while end < masked.len() && CLOSING.contains(&masked[end]) {
                end += 1;
            }
            if masked.get(end) == Some(&b' ') {
                cuts.push(end + 1);
                at = end + 1;
                continue;
            }
        }
        at += 1;
    }
    cuts.push(cell.len());
    cuts.windows(2)
        .map(|pair| text::strip_str(&cell[pair[0]..pair[1]]))
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `passages` collapses each whitespace run in a passage to one space. Each line starting with `|`
/// forms one passage, and each maximal run of other nonblank lines forms one passage; whitespace-only
/// lines count as blank. Lines are those of [`Text::splitlines`].
pub(crate) fn passages(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Text::from(text)
        .splitlines()
        .iter()
        .map(|line| {
            line.to_str()
                .expect("a line of UTF-8 text reads as UTF-8")
                .to_owned()
        })
        .collect();
    lines.push(String::new());
    let (mut found, mut run) = (Vec::new(), Vec::new());
    for line in lines {
        let blank = text::strip_str(&line).is_empty();
        if !blank && !line.starts_with('|') {
            run.push(line);
            continue;
        }
        if !run.is_empty() {
            found.push(joined(&run.join(" ")));
            run.clear();
        }
        if !blank {
            found.push(joined(&line));
        }
    }
    found
}

/// `links` returns `(file, anchor)` pairs for nonoverlapping `](file.md#anchor)` matches in
/// left-to-right order. A nonempty file holds at least four characters, uses only ASCII letters,
/// digits and `_./-`, and ends in `.md`. The anchor accepts nonwhitespace characters up to `)`. An
/// omitted file or anchor yields an empty string in its tuple position.
pub(crate) fn links(text: &str) -> Vec<(String, String)> {
    LINK.captures_iter(text)
        .map(|found| {
            let group = |at| found.get(at).map_or("", |group| group.as_str()).to_owned();
            (group(1), group(2))
        })
        .collect()
}

static LINK: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(&format!(
        r"\]\(([A-Za-z0-9_./-]+\.md)?(?:#([[^)]--{}]*))?\)",
        classes::SPACE
    ))
});

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
