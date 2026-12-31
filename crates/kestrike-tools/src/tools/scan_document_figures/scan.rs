//! [`compared`] reports verdicts for new text in changed `head` pages under `docs/`. Matching text anywhere
//! under `docs/` or in any `.md` file at `base` counts as existing text, even across paths.

use std::collections::{HashMap, HashSet};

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
    let pages: Vec<&str> = listed
        .iter()
        .filter(|entry| entry.path.starts_with(PAGES) || entry.path.ends_with(b".md"))
        .map(|entry| entry.id.as_str())
        .collect();
    let mut standing = HashSet::new();
    texts(start, &pages, &mut |_, bytes| {
        let read = page(&String::from_utf8_lossy(bytes));
        standing.extend(read.parts.into_iter().map(|part| part.text));
        standing.extend(read.untaken.into_iter().map(|(_, text)| text));
    })?;
    Ok(standing)
}

pub fn compared(start: Start<'_>, base: &str, head: &str) -> Result<Compared, String> {
    let before = entries(start, &Mode::Commit(base.to_owned()))?;
    let after = entries(start, &Mode::Commit(head.to_owned()))?;
    let held: HashMap<&[u8], &str> = before
        .iter()
        .map(|entry| (entry.path.as_slice(), entry.id.as_str()))
        .collect();
    let changed: Vec<&Entry> = after
        .iter()
        .filter(|entry| entry.path.starts_with(PAGES))
        .filter(|entry| held.get(entry.path.as_slice()) != Some(&entry.id.as_str()))
        .collect();
    let mut compared = Compared::default();
    if changed.is_empty() {
        return Ok(compared);
    }
    let standing = standing(start, &before)?;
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
            if !standing.contains(&text) {
                push(line, Verdict::Untaken, text);
            }
        }
        for part in page.parts {
            if standing.contains(&part.text) {
                continue;
            }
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
    Ok(compared)
}
