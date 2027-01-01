//! [`compared`] reports verdicts for new text in changed `head` pages under `docs/`. [`Free`] states which
//! text of the other commits counts as existing text, even across paths.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use crate::tools::no_python::Start;
use crate::tools::tracker_references::{Entry, Mode, entries, texts};

use super::pages::{Kind, Part, page};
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
    /// As [`Part::under`].
    pub under: Rc<str>,
    pub text: String,
}

/// `unread` lists the changed files under `docs/` that have a NUL byte near their start. No line of such a
/// file has a verdict.
#[derive(Debug, Default)]
pub struct Compared {
    pub lines: Vec<Line>,
    pub unread: Vec<Vec<u8>>,
}

/// The commits whose text is free. Of `fork` that is each sentence and row under `docs/` or in any `.md`
/// file. Of each commit of `judged` it is each sentence and row under `docs/` that has a verdict there, so
/// that a copy which no scan judges frees nothing. There a row frees a row under the same [`Part::under`]
/// alone, since the same cells say another thing in another table.
#[derive(Debug, Default)]
pub struct Free {
    pub fork: Option<String>,
    pub judged: Vec<String>,
}

fn placeholder(text: &str) -> bool {
    let read = bare(text);
    PLACEHOLDERS.iter().any(|word| read.contains(word))
}

/// Texts by the [`Part::under`] of the place where each stands.
type Held = HashMap<Rc<str>, HashSet<String>>;

/// `texts_of` adds to `held` the text of each part that `kept` takes, and of each untaken mark, from the pages
/// that `listed` names.
fn texts_of<'a>(
    start: Start<'_>,
    listed: impl Iterator<Item = &'a Entry>,
    kept: fn(&Part) -> bool,
    held: &mut Held,
) -> Result<(), String> {
    let ids: BTreeSet<&str> = listed.map(|entry| entry.id.as_str()).collect();
    let ids: Vec<&str> = ids.into_iter().collect();
    texts(start, &ids, &mut |_, bytes| {
        let read = page(&String::from_utf8_lossy(bytes));
        for part in read.parts.into_iter().filter(kept) {
            held.entry(part.under).or_default().insert(part.text);
        }
        let untaken = read.untaken.into_iter().map(|(_, text)| text);
        held.entry(Rc::default()).or_default().extend(untaken);
    })
}

/// `freed` takes out of `lines` the free text of the commits that [`Free`] names, read from their listings.
fn freed(
    start: Start<'_>,
    (fork, judged): (&[Entry], &[Entry]),
    lines: &mut Vec<Line>,
) -> Result<(), String> {
    let page = |entry: &&Entry| entry.path.starts_with(PAGES);
    let texted = |entry: &&Entry| page(entry) || entry.path.ends_with(b".md");
    let (mut words, mut held) = (Held::new(), Held::new());
    texts_of(start, fork.iter().filter(texted), |_| true, &mut words)?;
    let words: HashSet<String> = words.into_values().flatten().collect();
    let told = |part: &Part| part.reading || placeholder(&part.text);
    texts_of(start, judged.iter().filter(page), told, &mut held)?;
    lines.retain(|line| {
        let placed = held.get(&line.under);
        !words.contains(&line.text) && !placed.is_some_and(|texts| texts.contains(&line.text))
    });
    Ok(())
}

pub fn compared(start: Start<'_>, free: &Free, head: &str) -> Result<Compared, String> {
    let listed = |commit: &String| entries(start, &Mode::Commit(commit.clone()));
    let fork = free.fork.as_ref().map(listed).transpose()?;
    let fork = fork.unwrap_or_default();
    let mut judged = Vec::new();
    for commit in &free.judged {
        judged.extend(listed(commit)?);
    }
    let after = listed(&head.to_owned())?;
    let held: HashSet<(&[u8], &str)> = fork
        .iter()
        .chain(&judged)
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
        let mut push = |line, verdict, under, text| {
            found.push(Line {
                path: path.clone(),
                line,
                verdict,
                under,
                text,
            });
        };
        for (line, text) in page.untaken {
            push(line, Verdict::Untaken, Rc::default(), text);
        }
        for part in page.parts {
            let verdict = match (placeholder(&part.text), part.mark) {
                (true, _) => Verdict::Placeholder,
                (false, _) if !part.reading => continue,
                (false, Some(kind)) => Verdict::Marked(kind),
                (false, None) => Verdict::Reading,
            };
            push(part.line, verdict, part.under, part.text);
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
        freed(start, (&fork, &judged), &mut compared.lines)?;
    }
    Ok(compared)
}
