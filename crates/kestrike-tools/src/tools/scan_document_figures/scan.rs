//! [`compared`] reports verdicts for new text in changed `head` pages under `docs/`. [`Free`] states which
//! text of the other commits counts as existing text, even across paths.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use crate::tools::no_python::Start;
use crate::tools::tracker_references::{Entry, Mode, entries, texts};

use super::pages::{Mark, Page, Part, page};
use super::wording::bare;

const PAGES: &[u8] = b"docs/";

pub const PLACEHOLDERS: [&str; 2] = ["[held]", "[measured, record held by the campaign]"];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Verdict {
    Marked(Mark),
    Reading,
    Placeholder,
    Untaken,
    Unclosed,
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
/// file. Of `parents` and `tip` it is each sentence and row under `docs/` that has a verdict there, so that a
/// copy which no scan judges frees nothing. There a row frees a row under the same [`Part::under`] alone,
/// since the same cells say another thing in another table. A parent frees a text under the same verdict
/// alone, so a text that has lost its mark is judged again, and a mark that the tip adds frees the text.
#[derive(Debug, Default)]
pub struct Free {
    pub fork: Option<String>,
    pub parents: Vec<String>,
    pub tip: Option<String>,
}

fn placeholder(text: &str) -> bool {
    let read = bare(text);
    PLACEHOLDERS.iter().any(|word| read.contains(word))
}

/// `faults` takes out of `page` the marks that it refuses and its fenced blocks with no end.
fn faults(page: &mut Page) -> Vec<(usize, Verdict, String)> {
    let (untaken, unclosed) = (page.untaken.drain(..), page.unclosed.drain(..));
    let untaken = untaken.map(|(line, text)| (line, Verdict::Untaken, text));
    let unclosed = unclosed.map(|(line, text)| (line, Verdict::Unclosed, text));
    untaken.chain(unclosed).collect()
}

/// The verdict of `part`, where it has one.
fn verdict(part: &Part) -> Option<Verdict> {
    match &part.mark {
        _ if placeholder(&part.text) => Some(Verdict::Placeholder),
        _ if !part.reading => None,
        Some(mark) => Some(Verdict::Marked(mark.clone())),
        None => Some(Verdict::Reading),
    }
}

/// `pages_of` gives `take` each page that `listed` names, once for each text.
fn pages_of<'a>(
    start: Start<'_>,
    listed: impl Iterator<Item = &'a Entry>,
    take: &mut dyn FnMut(Page),
) -> Result<(), String> {
    let ids: BTreeSet<&str> = listed.map(|entry| entry.id.as_str()).collect();
    let ids: Vec<&str> = ids.into_iter().collect();
    texts(start, &ids, &mut |_, bytes| {
        take(page(&String::from_utf8_lossy(bytes)));
    })
}

/// `freed` takes out of `lines` the free text of the commits that [`Free`] names, read from the listings of the
/// fork, of the parents and of the tip.
fn freed(
    start: Start<'_>,
    [fork, parents, tip]: [&[Entry]; 3],
    lines: &mut Vec<Line>,
) -> Result<(), String> {
    let paged = |entry: &&Entry| entry.path.starts_with(PAGES);
    let texted = |entry: &&Entry| paged(entry) || entry.path.ends_with(b".md");
    let mut words: HashSet<String> = HashSet::new();
    pages_of(start, fork.iter().filter(texted), &mut |mut page| {
        words.extend(faults(&mut page).into_iter().map(|(.., text)| text));
        words.extend(page.parts.into_iter().map(|part| part.text));
    })?;
    // Each text by its place, with each verdict under which it is free: of a parent its own, and none for the
    // tip, which frees it under any. A set holds each once, however often the text stands there.
    let mut held: HashMap<Rc<str>, HashMap<String, HashSet<Option<Verdict>>>> = HashMap::new();
    for (listed, parent) in [(parents, true), (tip, false)] {
        pages_of(start, listed.iter().filter(paged), &mut |mut page| {
            let faults = (faults(&mut page).into_iter())
                .map(|(_, verdict, text)| (verdict, Rc::default(), text));
            let parts = (page.parts.into_iter())
                .filter_map(|part| Some((verdict(&part)?, part.under, part.text)));
            for (verdict, under, text) in faults.chain(parts) {
                let texts = held.entry(under).or_default();
                texts
                    .entry(text)
                    .or_default()
                    .insert(parent.then_some(verdict));
            }
        })?;
    }
    lines.retain(|line| {
        let stood = (held.get(&line.under)).and_then(|texts| texts.get(&line.text));
        let free = |stood: &HashSet<_>| {
            stood.contains(&None) || stood.contains(&Some(line.verdict.clone()))
        };
        !words.contains(&line.text) && !stood.is_some_and(free)
    });
    Ok(())
}

pub fn compared(start: Start<'_>, free: &Free, head: &str) -> Result<Compared, String> {
    let listed = |commit: &String| entries(start, &Mode::Commit(commit.clone()));
    let fork = free.fork.as_ref().map(listed).transpose()?;
    let fork = fork.unwrap_or_default();
    let mut parents = Vec::new();
    for commit in &free.parents {
        parents.extend(listed(commit)?);
    }
    let tip = free.tip.as_ref().map(listed).transpose()?;
    let tip = tip.unwrap_or_default();
    let after = listed(&head.to_owned())?;
    let held: HashSet<(&[u8], &str)> = fork
        .iter()
        .chain(&parents)
        .chain(&tip)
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
        let mut page = page(&String::from_utf8_lossy(bytes));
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
        for (line, verdict, text) in faults(&mut page) {
            push(line, verdict, Rc::default(), text);
        }
        for part in page.parts {
            if let Some(verdict) = verdict(&part) {
                push(part.line, verdict, part.under, part.text);
            }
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
        freed(start, [&fork, &parents, &tip], &mut compared.lines)?;
    }
    Ok(compared)
}
