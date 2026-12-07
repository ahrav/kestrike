//! For each source that an index action or a README section anchors, the checks judge the repository
//! path, the bytes and the symbol in one read of the file the walk opened for the path as the anchor
//! spells it, so a file that two anchors name by two spellings is read once for each spelling.
//! [`check_sections`] compares the index's list of README sections with the sources the README cites.
//! The caller's [`Seen`] keeps, for one check, the bytes read for each spelling of a path and each
//! resolved anchor, where the anchor's path and symbol are texts; an anchor whose symbol is another
//! value reads its path again.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;

use super::reads::Walk;
use super::record::{self, refused_index};
use super::{
    INPUT_LIMIT, README, Reached, SECTION_KEYS, SOURCE_KEYS, Source, filled, lines, need_index,
    open_beneath, section_spans, sectioned, source_readings,
};
use crate::classes;
use crate::hit_gate::{Form, Refusal, read_open};
use crate::json::{Object, Value};
use crate::measurement_frame::{Sources, below, digest, repository_path, resolve};
use crate::python;
use crate::text::{Text, text};

const MARK: &[u8] = b"\xef\xbb\xbf";

static CODING: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A[ \t\x0c]*#.*?coding[:=][ \t]*([-A-Za-z0-9_.]+)"));

/// The result of [`source_text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decoding {
    Decodes,
    Undecodable,
    Codec(Text),
}

/// Where `path` does not end in `.py`, the bytes decode where they are UTF-8.
///
/// For a `.py` path, `source_text` skips a leading UTF-8 byte-order mark and reads a coding name as
/// the tokenizer does: from the first line, or from the second where the first holds only spaces, tabs
/// and form feeds before a `#`, a carriage return, a line feed or its end. A line read for the name
/// that is no UTF-8 gives [`Decoding::Undecodable`]. The tokenizer's rule reads a name as UTF-8 where
/// its first twelve characters, lower-cased with each `_` as `-`, are `utf-8` or start with `utf-8-`.
/// The lookup rule reads it as UTF-8 where the name, lower-cased, with each run of `-` and `_` as one
/// `_` and such runs cut at both ends, is `utf_8`, `utf8`, `u8`, `utf`, `cp65001`, `utf8_ucs2` or
/// `utf8_ucs4`, or is one of the last six once each `.` is `_`. With no mark, a name under either rule
/// decodes where `data` is UTF-8 and any other name gives [`Decoding::Codec`]. With a mark, a name
/// under the tokenizer's rule decodes where `data` is UTF-8 and any other name gives
/// [`Decoding::Undecodable`]. With no name, `data` decodes where it is UTF-8.
pub fn source_text(path: &Text, data: &[u8]) -> Decoding {
    let utf8 = || match std::str::from_utf8(data) {
        Ok(_) => Decoding::Decodes,
        Err(_) => Decoding::Undecodable,
    };
    if !path.ends_with(&Text::from(".py")) {
        return utf8();
    }
    let (marked, body) = match data.strip_prefix(MARK) {
        Some(body) => (true, body),
        None => (false, data),
    };
    let mut read = body.split_inclusive(|&byte| byte == b'\n');
    let first = read.next().unwrap_or_default();
    let mut name = match coding(first) {
        Err(()) => return Decoding::Undecodable,
        Ok(name) => name,
    };
    if name.is_none() && blank(first) {
        name = match read.next().map(coding) {
            Some(Err(())) => return Decoding::Undecodable,
            Some(Ok(name)) => name,
            None => None,
        };
    }
    match name {
        None => utf8(),
        Some(name) if tokenized(name) => utf8(),
        Some(_) if marked => Decoding::Undecodable,
        Some(name) if looked_up(name) => utf8(),
        Some(name) => Decoding::Codec(Text::from(name)),
    }
}

fn coding(line: &[u8]) -> Result<Option<&str>, ()> {
    let line = std::str::from_utf8(line).map_err(|_| ())?;
    Ok(CODING
        .captures(line)
        .and_then(|found| found.get(1))
        .map(|name| name.as_str()))
}

fn blank(line: &[u8]) -> bool {
    let mut rest = line.iter().skip_while(|byte| b" \t\x0c".contains(byte));
    rest.next().is_none_or(|byte| b"#\r\n".contains(byte))
}

fn tokenized(name: &str) -> bool {
    let read: String = name
        .chars()
        .take(12)
        .map(|code| match code.to_ascii_lowercase() {
            '_' => '-',
            lower => lower,
        })
        .collect();
    read == "utf-8" || read.starts_with("utf-8-")
}

fn looked_up(name: &str) -> bool {
    const ALIASES: [&str; 6] = ["utf8", "u8", "utf", "cp65001", "utf8_ucs2", "utf8_ucs4"];
    let (mut form, mut run) = (String::new(), false);
    for code in name.chars() {
        if matches!(code, '-' | '_') {
            run = true;
            continue;
        }
        if run && !form.is_empty() {
            form.push('_');
        }
        run = false;
        form.push(code.to_ascii_lowercase());
    }
    form == "utf_8"
        || ALIASES.contains(&form.as_str())
        || ALIASES.contains(&form.replace('.', "_").as_str())
}

/// The reads and resolved anchors of one check. By path, `reads` holds the resolved target and the
/// bytes of the one read of that source; by path and symbol, `anchors` holds the bytes each anchor
/// resolved in. [`anchored_source`] fills both where the path and the symbol are texts. Both maps key
/// a path by its text as written, so a file named by two spellings, such as its characters and the
/// escapes of their UTF-8 bytes, is read once for each spelling and resolved once for each pair of a
/// spelling and a symbol. `anchors` gains an anchor once it resolves and its source decodes, so a
/// later call on an anchor that was refused resolves it again in the bytes `reads` holds, and an
/// anchor whose path or symbol is non-text bypasses both maps. Every call that uses a given `Seen`
/// must use the same `Sources`, since `Seen` keys its caches by path and by `(path, symbol)`.
#[derive(Debug, Default)]
pub struct Seen {
    reads: HashMap<Text, (Option<PathBuf>, Arc<[u8]>)>,
    anchors: HashMap<(Text, Text), Arc<[u8]>>,
}

type Read<'s> = &'s dyn Fn(File, &Path, &Text, u64) -> Result<Vec<u8>, Refusal>;
type Locate<'s> = &'s dyn Fn(&Path, &Text) -> Result<PathBuf, Text>;

struct Steps<'s> {
    limit: u64,
    walk: Walk<'s>,
    read: Read<'s>,
    locate: Locate<'s>,
}

fn read_limited(file: File, at: &Path, what: &Text, limit: u64) -> Result<Vec<u8>, Refusal> {
    read_open(file, at, Form::Path, what, Some(limit))
}

const STEPS: Steps<'static> = Steps {
    limit: INPUT_LIMIT,
    walk: &open_beneath,
    read: &read_limited,
    locate: &repository_path,
};

/// `anchored_source` returns the bytes of the source at `path` in which the anchor `symbol` resolves
/// as production code, for the anchor of kind `kind` (`action` or `source`) that `owner` holds.
///
/// `anchored_source` returns cached bytes for a `(path, symbol)` hit in `seen`. Where the path and
/// the symbol are texts, a hit of the path's text alone reuses the target and bytes from that text's
/// first read; a non-text `symbol` bypasses both caches. On a miss, [`repository_path`] resolves a
/// [`filled`] path, and [`open_beneath`] opens it relative to the root of `sources`;
/// `anchored_source` checks the file size before reading once through the descriptor. For an
/// unresolved path, it passes empty bytes and `None` to [`resolve`]. For a resolved path, it passes
/// the supplied bytes and the target's text, which [`below`] joins from the root of `sources` and
/// `path`, and [`resolve`] reads parent module files to place a Rust source. Judging
/// an anchor can start Git, Cargo, the lister and the Python command of `sources` on the conditions
/// [`resolve`] states. The caller gives `sources` an absolute, resolved root, which
/// [`repository_path`] requires.
///
/// # Errors
///
/// `anchored_source` reports the following conditions in order with [`Refusal::refused`] under the
/// runbook index: the resolved target's root-relative path differs from `path`; [`open_beneath`]
/// gives [`Reached::Absent`] or [`Reached::Other`]; [`resolve`] gives a problem; [`source_text`] gives
/// [`Decoding::Undecodable`], or [`Decoding::Codec`] with the sentence `<owner> is STALE: its <kind>
/// source <path> declares the encoding <name>, which this check does not decode`. The read's refusal
/// and the faults of the walk, the read and [`resolve`] pass to the caller as they stand.
pub fn anchored_source(
    owner: &Text,
    kind: &str,
    path: &Value,
    symbol: &Value,
    seen: &mut Seen,
    sources: &mut Sources,
) -> Result<Arc<[u8]>, Refusal> {
    anchored(owner, kind, path, symbol, seen, sources, &STEPS)
}

fn anchored(
    owner: &Text,
    kind: &str,
    path: &Value,
    symbol: &Value,
    seen: &mut Seen,
    sources: &mut Sources,
    steps: &Steps<'_>,
) -> Result<Arc<[u8]>, Refusal> {
    let key = match (path, symbol) {
        (Value::String(path), Value::String(symbol)) => Some((path.clone(), symbol.clone())),
        _ => None,
    };
    if let Some(data) = key.as_ref().and_then(|key| seen.anchors.get(key)) {
        return Ok(Arc::clone(data));
    }
    let held = key.as_ref().and_then(|(path, _)| seen.reads.get(path));
    let (target, data) = match held {
        Some(held) => held.clone(),
        None => {
            let read = first_read(owner, kind, path, sources, steps)?;
            if let Some((path, _)) = &key {
                seen.reads.insert(path.clone(), read.clone());
            }
            read
        }
    };
    let mut anchor = Object::new();
    anchor.insert("path", path.clone());
    anchor.insert("symbol", symbol.clone());
    let spelled = target
        .as_ref()
        .map(|_| below(sources.root(), &python::str_of(path)));
    let why = resolve(
        sources,
        &Value::Object(anchor),
        true,
        Some(&data),
        spelled.as_ref(),
    )?;
    let shown = python::str_of(path);
    if let Some(why) = why {
        return Err(refused_index(text!(
            owner,
            " is STALE: its ",
            kind,
            " anchor ",
            &shown,
            " ",
            python::repr(symbol),
            " does not resolve as production code: ",
            why
        )));
    }
    let tail = match source_text(&shown, &data) {
        Decoding::Decodes => None,
        Decoding::Undecodable => Some(Text::from(" does not decode as its language reads it")),
        Decoding::Codec(name) => Some(text!(
            " declares the encoding ",
            name,
            ", which this check does not decode"
        )),
    };
    if let Some(tail) = tail {
        return Err(refused_index(text!(
            owner,
            " is STALE: its ",
            kind,
            " source ",
            &shown,
            tail
        )));
    }
    if let Some(key) = key {
        seen.anchors.insert(key, Arc::clone(&data));
    }
    Ok(data)
}

fn first_read(
    owner: &Text,
    kind: &str,
    path: &Value,
    sources: &Sources,
    steps: &Steps<'_>,
) -> Result<(Option<PathBuf>, Arc<[u8]>), Refusal> {
    let unread = || Ok((None, Arc::from(Vec::new())));
    let (Value::String(named), true) = (path, filled(path)) else {
        return unread();
    };
    let root = sources.root();
    let Ok(target) = (steps.locate)(root, named) else {
        return unread();
    };
    let below = target.strip_prefix(root).ok();
    let spelled = named.to_os();
    need_index(
        below.is_some_and(|below| spelled.as_deref() == Some(below.as_os_str())),
        || {
            text!(
                owner,
                " ",
                kind,
                " ",
                named,
                " is not its source's repository-relative path"
            )
        },
    )?;
    let Reached::Opened(file, at) = (steps.walk)(root, named)? else {
        return Err(refused_index(text!(
            owner,
            " ",
            kind,
            " source ",
            named,
            " is no file in its own spelling"
        )));
    };
    let data = (steps.read)(file, &at, &text!(owner, " ", kind, " source"), steps.limit)?;
    Ok((Some(target), Arc::from(data)))
}

/// `check_action` returns the STALE reason of the runbook `name` when the action's `sha256` differs
/// from the lowercase hexadecimal SHA-256 of the bytes [`anchored_source`] returns for the action, and
/// `None` otherwise. `verified` tells whether the runbook's entry is verified.
///
/// # Errors
///
/// `check_action` returns [`Refusal::refused`] under the runbook index for the first matching
/// condition: a `sha256` that is neither null nor a [`digest`]; each refusal of [`anchored_source`]
/// under the owner `runbook <name>` and the kind `action`; a verified entry's action with a null
/// `sha256`, or a DRAFT entry's action with a non-null `sha256`. `check_action` returns the read's
/// refusal unchanged. It returns [`Refusal::fault`] if `action` lacks `path`, `symbol` or `sha256`,
/// and propagates each fault of [`anchored_source`]. `sources` needs the root that
/// [`anchored_source`] requires and can start its children on the same conditions.
pub fn check_action(
    name: &Text,
    action: &Object,
    verified: bool,
    seen: &mut Seen,
    sources: &mut Sources,
) -> Result<Option<Text>, Refusal> {
    action_with(name, action, verified, seen, sources, &STEPS)
}

fn action_with(
    name: &Text,
    action: &Object,
    verified: bool,
    seen: &mut Seen,
    sources: &mut Sources,
    steps: &Steps<'_>,
) -> Result<Option<Text>, Refusal> {
    let member = |key: &str| {
        action
            .get(key)
            .ok_or_else(|| Refusal::fault(text!("the action of runbook ", name, " holds no ", key)))
    };
    let (path, symbol, sha256) = (member("path")?, member("symbol")?, member("sha256")?);
    let shown = python::str_of(path);
    need_index(*sha256 == Value::Null || digest(sha256), || {
        text!(
            "runbook ",
            name,
            " action ",
            &shown,
            " ",
            python::repr(symbol),
            " sha256 is neither null nor a SHA-256"
        )
    })?;
    let owner = text!("runbook ", name);
    let data = anchored(&owner, "action", path, symbol, seen, sources, steps)?;
    need_index(verified == (*sha256 != Value::Null), || {
        let state = if verified {
            "verified without"
        } else {
            "DRAFT with"
        };
        text!(
            "runbook ",
            name,
            " is ",
            state,
            " the sha256 of its action source ",
            &shown
        )
    })?;
    Ok(match sha256 {
        Value::String(recorded) if *recorded != python::hexdigest(&data).as_str() => Some(text!(
            "runbook ",
            name,
            " is STALE: its action source ",
            &shown,
            " changed after its sha256 was recorded"
        )),
        _ => None,
    })
}

pub type Declaration = (Text, usize, usize, Text);

/// `Sections` maps each cited production source's path to the lowercase hexadecimal SHA-256 of its
/// file, the sorted numbers from 0 of the README lines that cite it, and the declarations the
/// sections list anchors in it, in the list's order. [`bound_sources`] finds a source's lines by
/// binary search, so it requires each list of line numbers in ascending order, as [`check_sections`]
/// returns it.
pub type Sections = BTreeMap<Text, (Text, Vec<usize>, Vec<Declaration>)>;

type Listed<'v> = Vec<(&'v Text, Vec<(&'v Value, &'v Value)>)>;

fn listed(sections: &Value) -> Option<Listed<'_>> {
    let Value::Array(items) = sections else {
        return None;
    };
    items
        .iter()
        .map(|section| {
            let Value::Object(section) = section else {
                return None;
            };
            let (Some(Value::String(anchor)), Some(Value::Array(anchored))) =
                (section.get("anchor"), section.get("sources"))
            else {
                return None;
            };
            let pairs: Option<Vec<_>> = anchored
                .iter()
                .map(|source| match source {
                    Value::Object(source) if source.len() == SOURCE_KEYS.len() => {
                        Some((source.get("path")?, source.get("symbol")?))
                    }
                    _ => None,
                })
                .collect();
            let pairs = pairs.filter(|pairs| !pairs.is_empty())?;
            (section.len() == SECTION_KEYS.len()).then_some((anchor, pairs))
        })
        .collect()
}

/// `check_sections` checks `sections`, the index's list of README sections, against the README text
/// `readme` (`None` where the README is absent), and returns the sources the README cites. Each
/// section names a unique README anchor (the empty anchor covers the whole README) and the
/// production sources it cites, each by a `{path, symbol}` anchor that [`anchored_source`] resolves
/// with the anchors `seen` of this check. Each README line that a reading of [`source_readings`]
/// finds citing a production source lies in a listed section that anchors that file. The lines
/// returned for a source are those that the first reading cites. A README that
/// [`sectioned`]
/// rejects is one span, so each listed section counts as the whole README. Where such a README forms
/// sections with each code span's two sides joined
/// ([`sectioned_joined`](super::sections::sectioned_joined)), each listed section is held to its
/// extent there as well, and the sections returned keep the whole README as their span. `sources`
/// needs the root
/// that [`anchored_source`] requires; the anchors and the citation scan of [`source_readings`] can
/// start Git, Cargo, the lister and the Python command on the conditions [`resolve`] states.
///
/// # Errors
///
/// `check_sections` returns [`Refusal::refused`] under the runbook index for the first matching
/// condition: `sections` is no list of sections of the keys `anchor` and `sources` with a text anchor
/// and a nonempty list of `{path, symbol}` sources; two sections share an anchor; the list is
/// nonempty and the README absent; a nonempty anchor names no span of a README in form; each refusal
/// of [`anchored_source`], section by section; the README cites a Rust source that the module tree
/// does not place, links an untracked source file, names a source file on a line read in part, or
/// cites a path that names more than one production source; a listed source that no line of its
/// section cites; a citing line that no listed section of that file holds. The conditions on the
/// README's citations apply to both readings: `check_sections` checks the first reading of
/// [`source_readings`] before the second. `check_sections` returns the read's refusal and each
/// refusal and fault of [`source_readings`] unchanged, and propagates
/// each fault of [`anchored_source`]. A cited path with no listed anchor is a [`Refusal::fault`],
/// which the refusal of an unanchored citing line precedes.
/// A refusal or fault from the scan of either reading precedes both bindings.
pub fn check_sections(
    sections: &Value,
    readme: Option<&str>,
    seen: &mut Seen,
    sources: &mut Sources,
) -> Result<Sections, Refusal> {
    sections_with(sections, readme, seen, sources, &STEPS)
}

fn sections_with(
    sections: &Value,
    readme: Option<&str>,
    seen: &mut Seen,
    sources: &mut Sources,
    steps: &Steps<'_>,
) -> Result<Sections, Refusal> {
    let Some(listed) = listed(sections) else {
        return Err(refused_index(text!(
            "the sections are no list of ",
            record::listed(SECTION_KEYS),
            " with ",
            record::listed(SOURCE_KEYS),
            " sources"
        )));
    };
    let anchors: BTreeSet<&Text> = listed.iter().map(|(anchor, _)| *anchor).collect();
    need_index(anchors.len() == listed.len(), || {
        text!("a section of ", README, " repeats in the sections list")
    })?;
    let Some(readme) = readme else {
        need_index(listed.is_empty(), || {
            text!(
                "the sections list names sections of ",
                README,
                ", which is absent"
            )
        })?;
        return Ok(Sections::new());
    };
    let formed = sectioned(readme);
    // A README whose lines form sections with each code span's two sides joined is held to its
    // sections' extents. The check over the whole text refuses only where that one refuses.
    let extents = formed || super::sections::sectioned_joined(readme);
    let (spans, count) = if extents {
        let (spans, parts, _) = section_spans(readme);
        (spans, parts.len())
    } else {
        (BTreeMap::new(), lines(readme).len())
    };
    let whole = 0..count;
    let span_of = |anchor: &Text| {
        if anchor.is_empty() || !extents {
            return Some(whole.clone());
        }
        anchor
            .to_str()
            .and_then(|anchor| spans.get(anchor))
            .cloned()
    };
    let mut unknown = anchors;
    unknown.retain(|anchor| span_of(anchor).is_none());
    need_index(unknown.is_empty(), || {
        text!(
            "the sections list names sections ",
            record::listed(unknown.iter().copied()),
            ", which ",
            README,
            " does not hold"
        )
    })?;
    let mut digests = BTreeMap::new();
    for (anchor, pairs) in &listed {
        let owner = text!(README, " section ", anchor.repr());
        for &(path, symbol) in pairs {
            let data = anchored(&owner, "source", path, symbol, seen, sources, steps)?;
            digests
                .entry(python::str_of(path))
                .or_insert_with(|| Text::from(python::hexdigest(&data)));
        }
    }
    let anchored_paths: Vec<Text> = digests.keys().cloned().collect();
    let folder = README.rsplit_once('/').map_or("", |(folder, _)| folder);
    // Each reading must satisfy the section citation checks. A scan failure in either reading takes
    // precedence over a binding failure. The first reading is bound ahead of the second, so its
    // refusal stands where both bindings refuse.
    let (first, second) = source_readings(readme, &anchored_paths, folder, sources)?;
    let bound = |citations| bound_sections(citations, &listed, &digests, &span_of, &whole);
    let mut read = bound(first)?;
    if let Some(second) = second {
        bound(second)?;
    }
    if !formed {
        // The sections returned are those of the README as one span, which `bound_sources` reads.
        for (_, _, declared) in read.values_mut() {
            for (_, first, last, _) in declared {
                (*first, *last) = (whole.start, whole.end);
            }
        }
    }
    Ok(read)
}

/// The sections that one reading of the README's citations binds: each listed source is cited in its
/// section, and each citing line stands in a section that anchors its source.
fn bound_sections(
    citations: super::Citations,
    listed: &Listed<'_>,
    digests: &BTreeMap<Text, Text>,
    span_of: &dyn Fn(&Text) -> Option<Range<usize>>,
    whole: &Range<usize>,
) -> Result<Sections, Refusal> {
    let listed = listed.clone();
    cited_in_full(&citations)?;
    let mut cited: BTreeMap<Text, BTreeSet<usize>> = BTreeMap::new();
    for (path, held) in citations.found.values() {
        cited.entry(path.clone()).or_default().extend(held);
    }
    let mut declared = BTreeMap::<Text, Vec<Declaration>>::new();
    for (anchor, pairs) in &listed {
        let span = span_of(anchor).unwrap_or_else(|| whole.clone());
        for &(path, symbol) in pairs {
            let shown = python::str_of(path);
            let held = cited.get(&shown);
            need_index(
                held.is_some_and(|held| held.range(span.clone()).next().is_some()),
                || {
                    text!(
                        "the sections list anchors ",
                        &shown,
                        " for section ",
                        anchor.repr(),
                        " of ",
                        README,
                        ", which cites no such source"
                    )
                },
            )?;
            declared.entry(shown).or_default().push((
                (*anchor).clone(),
                span.start,
                span.end,
                python::str_of(symbol),
            ));
        }
    }
    let loose = loose_lines(&cited, &declared);
    need_index(loose.is_empty(), || {
        text!(
            README,
            " cites the production sources ",
            record::listed(&loose),
            ", which the sections list of the index anchors for no section that holds the line: a ",
            "change that cites a production source in the README anchors one declaration of it in ",
            "that list"
        )
    })?;
    let mut bound = Sections::new();
    for (path, held) in cited {
        let (Some(digest), Some(anchored)) = (digests.get(&path), declared.remove(&path)) else {
            return Err(Refusal::fault(text!(
                "the cited source ",
                path,
                " has no listed anchor"
            )));
        };
        bound.insert(path, (digest.clone(), held.into_iter().collect(), anchored));
    }
    Ok(bound)
}

fn loose_lines(
    cited: &BTreeMap<Text, BTreeSet<usize>>,
    declared: &BTreeMap<Text, Vec<Declaration>>,
) -> Vec<Text> {
    let mut loose = Vec::new();
    for (path, held) in cited {
        let declarations = declared.get(path).into_iter().flatten();
        let covered = merged(declarations.map(|(_, first, last, _)| *first..*last));
        loose.extend(
            held.iter()
                .filter(|line| !within(&covered, **line))
                .map(|line| text!(path, " (line ", line + 1, ")")),
        );
    }
    loose.sort();
    loose
}

fn merged(spans: impl IntoIterator<Item = Range<usize>>) -> Vec<Range<usize>> {
    let mut spans: Vec<Range<usize>> = spans.into_iter().filter(|span| !span.is_empty()).collect();
    spans.sort_by_key(|span| span.start);
    let mut joined: Vec<Range<usize>> = Vec::new();
    for span in spans {
        match joined.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => joined.push(span),
        }
    }
    joined
}

/// `within` tells whether `line` lies in a span of `joined` by binary search. `joined` is the output
/// of [`merged`]: spans in ascending order, each of which ends before the next starts.
fn within(joined: &[Range<usize>], line: usize) -> bool {
    let at = joined.partition_point(|span| span.end <= line);
    joined.get(at).is_some_and(|span| span.start <= line)
}

fn cited_in_full(citations: &super::Citations) -> Result<(), Refusal> {
    need_index(citations.unplaced.is_empty(), || {
        text!(
            README,
            " cites a Rust source this check cannot place in a build: ",
            Text::join("; ", &citations.unplaced)
        )
    })?;
    need_index(citations.links.is_empty(), || {
        text!(
            README,
            " links the source files ",
            record::listed(&citations.links),
            ", which git does not track: a local link to a `.rs` or `.py` file names a file of the ",
            "revision by its path from the README's directory"
        )
    })?;
    need_index(citations.unread.is_empty(), || {
        let lines: Vec<String> = citations.unread.iter().map(usize::to_string).collect();
        text!(
            README,
            " names a source file on a line this check does not read in full (line ",
            lines.join(", "),
            "): a line that names a `.rs` or `.py` file keeps to plain text"
        )
    })?;
    need_index(citations.shared.is_empty(), || {
        text!(
            README,
            " cites ",
            record::listed(&citations.shared),
            ", each of which names more than one production source: the README cites a source by ",
            "a path that names one file"
        )
    })
}

/// `bound_sources` returns the production sources an entry rests on through the README anchors
/// `cited` its runbook links, from the README text `readme` and the `sources_of` that
/// [`check_sections`] returned. Each source with a cited line in a linked span gives its path, the
/// sorted pairs of section anchor and symbol whose span holds such a line, and its digest, in path
/// order. `readme` is the text [`check_sections`] read to build `sources_of`, since the lines and
/// spans `sources_of` holds are that text's. `bound_sources` finds the lines of a source by binary
/// search, so `sources_of` holds each source's line numbers in ascending order, as [`check_sections`]
/// returns them; over a list in another order it can leave out a declaration whose span holds a
/// cited line. Every line counts as linked where `cited` holds the empty anchor or [`sectioned`]
/// rejects `readme`. With no anchor or no README, the list is empty.
pub fn bound_sources(
    cited: &BTreeSet<String>,
    readme: Option<&str>,
    sources_of: &Sections,
) -> Vec<Source> {
    let Some(readme) = readme.filter(|_| !cited.is_empty()) else {
        return Vec::new();
    };
    let linked: Option<Vec<Range<usize>>> = (!cited.contains("") && sectioned(readme)).then(|| {
        let spans = section_spans(readme).0;
        merged(cited.iter().filter_map(|anchor| spans.get(anchor).cloned()))
    });
    let mut bound = Vec::new();
    for (path, (digest, held, anchored)) in sources_of {
        let read: Vec<usize> = held
            .iter()
            .copied()
            .filter(|line| linked.as_ref().is_none_or(|linked| within(linked, *line)))
            .collect();
        if read.is_empty() {
            continue;
        }
        let pairs: BTreeSet<(Text, Text)> = anchored
            .iter()
            .filter(|(_, first, last, _)| {
                let at = read.partition_point(|line| line < first);
                read.get(at).is_some_and(|line| line < last)
            })
            .map(|(anchor, _, _, symbol)| (anchor.clone(), symbol.clone()))
            .collect();
        bound.push((path.clone(), pairs.into_iter().collect(), digest.clone()));
    }
    bound
}

#[cfg(test)]
#[path = "sources_tests.rs"]
pub(crate) mod tests;
