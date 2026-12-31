//! [`compared`] reports verdicts for new text in changed `head` pages under `docs/`. Matching text anywhere
//! under `docs/` or in any `.md` file of a `free` commit counts as existing text, even across paths.

use std::collections::{BTreeSet, HashSet};

use crate::tools::no_python::Start;
use crate::tools::tracker_references::{Entry, Mode, entries, texts};

use super::pages::{Kind, page};
use super::wording::bare;

const PAGES: &[u8] = b"docs/";

pub const PLACEHOLDERS: [&str; 2] = ["[held]", "[measured, record held by the campaign]"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Marked(Kind),
    Reading,
    Placeholder,
    Untaken,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Line {
    pub path: Vec<u8>,
    pub line: usize,
    pub verdict: Verdict,
    pub text: String,
}

/// `unread` lists the changed files under `docs/` that have a NUL byte near their start. No line of such a
/// file has a verdict.
#[derive(Debug, Default)]
pub struct Compared {
    pub lines: Vec<Line>,
    pub unread: Vec<Vec<u8>>,
}

fn placeholder(text: &str) -> bool {
    let read = bare(text);
    PLACEHOLDERS.iter().any(|word| read.contains(word))
}

fn standing(start: Start<'_>, listed: &[Entry]) -> Result<HashSet<String>, String> {
    let pages: BTreeSet<&str> = listed
        .iter()
        .filter(|entry| entry.path.starts_with(PAGES) || entry.path.ends_with(b".md"))
        .map(|entry| entry.id.as_str())
        .collect();
    let pages: Vec<&str> = pages.into_iter().collect();
    let mut standing = HashSet::new();
    texts(start, &pages, &mut |_, bytes| {
        let read = page(&String::from_utf8_lossy(bytes));
        standing.extend(read.parts.into_iter().map(|part| part.text));
        standing.extend(read.untaken.into_iter().map(|(_, text)| text));
    })?;
    Ok(standing)
}

pub fn compared(start: Start<'_>, free: &[String], head: &str) -> Result<Compared, String> {
    let mut before = Vec::new();
    for commit in free {
        before.extend(entries(start, &Mode::Commit(commit.clone()))?);
    }
    let after = entries(start, &Mode::Commit(head.to_owned()))?;
    let held: HashSet<(&[u8], &str)> = before
        .iter()
        .map(|entry| (entry.path.as_slice(), entry.id.as_str()))
        .collect();
    let changed: Vec<&Entry> = after
        .iter()
        .filter(|entry| entry.path.starts_with(PAGES))
        .filter(|entry| !held.contains(&(entry.path.as_slice(), entry.id.as_str())))
        .collect();
    let mut compared = Compared::default();
    let ids: Vec<&str> = changed.iter().map(|entry| entry.id.as_str()).collect();
    let mut read = vec![false; ids.len()];
    texts(start, &ids, &mut |at, bytes| {
        read[at] = true;
        let path = &changed[at].path;
        let page = page(&String::from_utf8_lossy(bytes));
        let mut found: Vec<Line> = Vec::new();
        let mut push = |line, verdict, text| {
            found.push(Line {
                path: path.clone(),
                line,
                verdict,
                text,
            });
        };
        for (line, text) in page.untaken {
            push(line, Verdict::Untaken, text);
        }
        for part in page.parts {
            let verdict = match (placeholder(&part.text), part.mark) {
                (true, _) => Verdict::Placeholder,
                (false, _) if !part.reading => continue,
                (false, Some(kind)) => Verdict::Marked(kind),
                (false, None) => Verdict::Reading,
            };
            push(part.line, verdict, part.text);
        }
        found.sort_by_key(|line| line.line);
        compared.lines.extend(found);
    })?;
    compared.unread = changed
        .iter()
        .zip(read)
        .filter(|(_, read)| !read)
        .map(|(entry, _)| entry.path.clone())
        .collect();
    if !compared.lines.is_empty() {
        let standing = standing(start, &before)?;
        compared.lines.retain(|line| !standing.contains(&line.text));
    }
    Ok(compared)
}
