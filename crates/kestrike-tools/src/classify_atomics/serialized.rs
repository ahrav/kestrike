//! The locked region of a serialized surface runs from the end of the statement that binds its guard to
//! the guard's release or the end of the guard's block, less each closure or async body inside it.
//!
//! A member of a listed struct can stand apart from the surface's words, in an entry of `apart`: `of`, the struct;
//! `member`; the `reason` why its writers need no common lock; and the `writers`. Where the entry names the member's
//! own `struct` with its `path`, each write of that struct's words lies in one of those writers, and each of them
//! writes one. Who calls them is the reason's to say, and no rule here reads it.

use super::scan::{
    boundary, loose, next_char, past_place, search, skip_space, space, word_before, write_call,
};
use super::sites::{Caller, Site};
use super::words::Fields;
use super::words::entry_repr;
use super::{End, Span, Store};
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::json::{Object, Value};
use crate::production_text::closing;
use crate::python::{iterated, same, str_of, truthy};
use crate::rust_text::{ahead, back};
use crate::text::{Text, text};

pub type Refusals = Vec<(&'static str, Text)>;

struct Lock {
    start: usize,
    end: usize,
}

fn same_text(value: &Value, text: &Text) -> bool {
    matches!(value, Value::String(s) if s == text)
}

fn region(
    source: &str,
    lock: &Lock,
    span: &Span,
    guard: &str,
    out: &mut Refusals,
) -> (usize, usize) {
    let mut depth = 0i64;
    let mut start = span.end;
    for (i, c) in source.get(lock.end..span.end).unwrap_or("").char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => (),
        }
        if depth < 0 {
            break;
        }
        if c == ';' && depth == 0 {
            start = lock.end + i + 1;
            break;
        }
    }
    let mut depth = 0i64;
    let mut block = span.end;
    for (i, c) in source[start..span.end].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => (),
        }
        if depth < 0 {
            block = start + i;
            break;
        }
    }
    let limited = &source[..block];
    let ending = search(limited, start, |t, at| release(t, at, guard)).map(|(s, _)| s);
    let end = ending.unwrap_or(block);
    let inside = &source[start..end];
    if search(inside, 0, |t, at| {
        (boundary(t, at) && t[at..].starts_with(guard) && boundary(t, at + guard.len()))
            .then_some(at + guard.len())
    })
    .is_some()
    {
        out.push((
            "moved-guard",
            text!(
                "the guard ",
                guard,
                " is used inside its locked region beyond its release"
            ),
        ));
    }
    (start, end)
}

fn release(text: &str, at: usize, guard: &str) -> Option<usize> {
    if boundary(text, at) && text[at..].starts_with(guard) {
        let q = skip_space(text, at + guard.len());
        if text[q..].starts_with('.') {
            let q = skip_space(text, q + 1);
            if let Some(end) = super::scan::then_char(text, q, "release", '(') {
                return Some(end);
            }
        }
    }
    if boundary(text, at) && text[at..].starts_with("drop") {
        let q = skip_space(text, at + 4);
        if text[q..].starts_with('(') {
            let q = skip_space(text, q + 1);
            return super::scan::then_char(text, q, guard, ')');
        }
    }
    None
}

fn head(source: &str, at: usize) -> Option<usize> {
    let before = &source[..at];
    let mut prior = before.chars().rev();
    let last = prior.next();
    let second = prior.next();
    let context = last.is_some_and(|c| "(,;{&".contains(c))
        || (last == Some('=') && second.is_some_and(|c| !"=<>!".contains(c)))
        || before.ends_with("=>")
        || (before.ends_with("return") && !word_before(before, before.len() - "return".len()));
    if context && let Some(end) = closure_head(source, at) {
        return Some(end);
    }
    if boundary(source, at) && source[at..].starts_with("async") && boundary(source, at + 5) {
        let q = skip_space(source, at + 5);
        if source[q..].starts_with("move") && boundary(source, q + 4) {
            return Some(q + 4);
        }
        return Some(at + 5);
    }
    None
}

fn closure_head(source: &str, at: usize) -> Option<usize> {
    let q = skip_space(source, at);
    let moved = source[q..]
        .strip_prefix("move")
        .filter(|rest| rest.starts_with(space))
        .map(|_| skip_space(source, q + 4))
        .filter(|&r| source[r..].starts_with('|'));
    let open = moved.unwrap_or(q);
    if !source[open..].starts_with('|') {
        return None;
    }
    let close = open + 1 + source[open + 1..].find(['|', '\n'])?;
    if !source[close..].starts_with('|') {
        return None;
    }
    let after = close + 1;
    let arrow = skip_space(source, after);
    if source[arrow..].starts_with("->") {
        return Some(
            source[arrow + 2..]
                .find('{')
                .map_or(source.len(), |n| arrow + 2 + n),
        );
    }
    Some(after)
}

fn deferred(source: &str, start: usize, end: usize) -> Vec<(usize, usize)> {
    let limited = &source[..end];
    let mut spans = Vec::new();
    let mut from = start;
    while let Some((_, found)) = search(limited, from, head) {
        from = found;
        let at = skip_space(limited, found);
        if at < end && limited[at..].starts_with('{') {
            spans.push((at, closing(source, at).unwrap_or(end).min(end)));
            continue;
        }
        let (mut depth, mut stop, mut index) = (0i64, end, at);
        while index < end {
            let c = limited[index..].chars().next().expect("a code point");
            if c == '{' && depth == 0 {
                index = closing(source, index).unwrap_or(end);
                continue;
            }
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                _ => (),
            }
            if depth < 0 || (depth == 0 && ";,}".contains(c)) {
                stop = index;
                break;
            }
            index += c.len_utf8();
        }
        spans.push((at, stop));
    }
    spans
}

fn binds_refusal(binding: &str) -> bool {
    let trimmed = binding.trim_end_matches(space);
    if let Some(rest) = trimmed.strip_suffix(';')
        && rest.trim_end_matches(space).ends_with('?')
    {
        return true;
    }
    UNWRAP.is_match(binding)
}

static UNWRAP: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| compiled(&format!(r"\.{SPACE}*(?:unwrap|expect){SPACE}*\(")));

static GUARD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    compiled(&format!(r"let{SPACE}+(?:mut{SPACE}+)?({WORD}+){SPACE}*="))
});

fn guard_name(text: &str) -> Option<String> {
    crate::classes::captures_bounded(&GUARD, text, 0).map(|found| found[1].to_owned())
}

fn struct_named(scanned: &str, offset: usize, structs: &[String]) -> bool {
    structs.iter().any(|name| {
        scanned[offset..].starts_with(name.as_str()) && boundary(scanned, offset + name.len())
    })
}

fn type_position(window: &str) -> bool {
    let trimmed = window.trim_end_matches(space);
    let spaced = trimmed.len() < window.len();
    if trimmed.ends_with("->") || trimmed.ends_with('&') {
        return true;
    }
    if let Some(rest) = trimmed.strip_suffix(':')
        && !rest.ends_with(':')
    {
        return true;
    }
    if !spaced {
        return false;
    }
    let keyword =
        |word: &str| trimmed.ends_with(word) && !word_before(trimmed, trimmed.len() - word.len());
    if keyword("struct") || keyword("for") || keyword("impl") {
        return true;
    }
    if let Some(head) = trimmed.strip_suffix('>') {
        let open = head.rfind('>').map_or(0, |n| n + 1);
        if head[open..]
            .match_indices('<')
            .any(|(i, _)| keyword_at(head, open + i, "impl"))
        {
            return true;
        }
    }
    let word_start = trimmed.trim_end_matches(is_word);
    if word_start.len() < trimmed.len() && word_start.ends_with('\'') {
        let amp = word_start[..word_start.len() - 1].trim_end_matches(space);
        return amp.ends_with('&');
    }
    false
}

fn keyword_at(text: &str, end: usize, word: &str) -> bool {
    text[..end].ends_with(word) && !word_before(text, end - word.len())
}

fn ampersand(text: &str, at: usize, field: &str) -> Option<usize> {
    if !text[at..].starts_with('&') || text[..at].ends_with('&') || text[at + 1..].starts_with('&')
    {
        return None;
    }
    let q = skip_space(text, at + 1);
    let mut starts = Vec::new();
    if let Some(rest) = text[q..].strip_prefix("mut")
        && rest.starts_with(space)
    {
        starts.push(skip_space(text, q + 3));
    }
    starts.push(q);
    for chain in starts {
        let mut ends = Vec::new();
        let (mut p, mut open) = (chain, 0);
        while text[p..].starts_with('(') {
            (p, open) = (skip_space(text, p + 1), open + 1);
        }
        loop {
            let word = super::scan::word_end(text, p);
            if word == p {
                break;
            }
            let dot = skip_space(text, word);
            if !text[dot..].starts_with('.') {
                break;
            }
            p = skip_space(text, dot + 1);
            ends.push(p);
        }
        for &p in ends.iter().rev() {
            let end = p + field.len();
            if text[p..].starts_with(field) && boundary(text, end) {
                let next = text[past_place(text, end, open)..].chars().next();
                if !next.is_some_and(|c| matches!(c, '.' | '(')) {
                    return Some(end);
                }
            }
        }
    }
    None
}

static IMPL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^[ \t]*(?:unsafe{SPACE}+)?impl(?:[^{{;]*{SPACE}for{SPACE}|[^{{;]*?>{SPACE}+|{SPACE}+)(?:[{WORD}:]*::)?({WORD}+)(?:<[^{{;]*>)?{SPACE}*(?:where[^{{;]*)?\{{"
    ))
});

/// The end of a pattern of `Self` at `at` that binds `field`, inside an `impl` of one of `structs`: one with a rest, or
/// one with a `=`, a `:` or a `|` behind it. A literal of `Self` makes a new value and writes no word that stands.
fn self_pattern(text: &str, at: usize, field: &str, structs: &[String]) -> Option<usize> {
    let body = super::scan::then_char(text, at, "Self", '{')?;
    let end = closing(text, body - 1)?;
    let inner = text[body..end - 1].trim_end_matches(space);
    let after = &text[skip_space(text, end)..];
    let next = after.chars().nth(1);
    let bound = match after.chars().next() {
        Some('=') => next != Some('='),
        Some(':') => next != Some(':'),
        Some('|') => next != Some('|'),
        _ => false,
    };
    let names = (inner.match_indices(field))
        .any(|(i, _)| !word_before(inner, i) && boundary(inner, i + field.len()));
    let of_struct = || {
        IMPL.captures_iter(&text[..at]).any(|found| {
            structs.iter().any(|name| *name == found[1])
                && closing(text, found.get(0).expect("a whole match").end() - 1)
                    .is_some_and(|end| at < end)
        })
    };
    (names && (inner.ends_with("..") || bound) && of_struct()).then_some(end)
}

fn write_site(
    text: &str,
    at: usize,
    field: &str,
    is_static: bool,
    structs: &[String],
) -> Option<usize> {
    let receiver = if is_static {
        (!word_before(text, at)).then_some(at)
    } else {
        text[at..]
            .starts_with('.')
            .then(|| skip_space(text, at + 1))
    };
    if let Some(r) = receiver
        && text[r..].starts_with(field)
    {
        let q = past_place(text, r + field.len(), usize::MAX);
        if let Some(end) = write_call(text, q) {
            return Some(end);
        }
    }
    if let Some(end) = ampersand(text, at, field) {
        return Some(end);
    }
    if !structs.is_empty() && !word_before(text, at) {
        if let Some(end) = self_pattern(text, at, field, structs) {
            return Some(end);
        }
        for name in structs {
            if let Some(end) = super::scan::then_char(text, at, name, '{') {
                return Some(end);
            }
        }
    }
    None
}

struct Foreign {
    path: Value,
    func: Value,
    word: Value,
    receiver: Value,
}

impl Foreign {
    fn members(&self) -> [&Value; 4] {
        [&self.path, &self.func, &self.word, &self.receiver]
    }
    fn tuple(&self) -> String {
        let parts: Vec<String> = self.members().iter().map(|v| entry_repr(v)).collect();
        format!("({})", parts.join(", "))
    }
}

fn foreign_entries(site: &Object) -> Result<Vec<Foreign>, End> {
    let listed = match site.get("foreign") {
        None => return Ok(Vec::new()),
        Some(value) => iterated(value).ok_or(End::Foreign)?.into_owned(),
    };
    let mut entries: Vec<Foreign> = Vec::new();
    for entry in listed {
        let Value::Object(entry) = entry else {
            continue;
        };
        let member = |key: &str| entry.get(key).cloned().unwrap_or(Value::Null);
        let found = Foreign {
            path: member("path"),
            func: member("fn"),
            word: member("word"),
            receiver: member("receiver"),
        };
        if found
            .members()
            .iter()
            .any(|v| matches!(v, Value::Array(_) | Value::Object(_)))
        {
            return Err(End::Foreign);
        }
        if !entries.iter().any(|e| {
            e.members()
                .iter()
                .zip(found.members())
                .all(|(a, b)| same(a, b))
        }) {
            entries.push(found);
        }
    }
    Ok(entries)
}

fn stale_foreign(foreign: &[Foreign], used: &[bool], out: &mut Refusals) {
    let mut stale: Vec<String> = foreign
        .iter()
        .zip(used)
        .filter(|(_, u)| !**u)
        .map(|(f, _)| f.tuple())
        .collect();
    stale.sort();
    for tuple in stale {
        out.push((
            "stale-foreign",
            text!("foreign entry ", tuple, " matches no write"),
        ));
    }
}

fn receives(scanned: &str, original: &str, offset: usize, receiver: &str, field: &str) -> bool {
    let window = back(original, offset, 80);
    let stop = ahead(original, offset, 80);
    let slice = &scanned[window..stop];
    let rel = offset - window;
    let first = slice[rel..].chars().next().map_or(0, char::len_utf8);
    let pattern = loose(receiver);
    let mut at = 0;
    while let Some(found) = pattern.find_at(slice, at) {
        match field_after(slice, found.end(), field) {
            Some(end) => {
                if found.start() <= rel + first && rel < end {
                    return true;
                }
                at = end;
            }
            None if found.start() >= slice.len() => break,
            None => at = next_char(slice, found.start()),
        }
    }
    false
}

fn field_after(text: &str, at: usize, field: &str) -> Option<usize> {
    let q = skip_space(text, at);
    if !text[q..].starts_with('.') {
        return None;
    }
    let q = skip_space(text, q + 1);
    let end = q + field.len();
    (text[q..].starts_with(field) && boundary(text, end)).then_some(end)
}

struct Guard<'a> {
    root: (&'a Value, String),
    region: (usize, usize),
    deferred: Vec<(usize, usize)>,
    listed: &'a [((Value, Text), &'a Object)],
}

impl Guard<'_> {
    fn holds(&self, file: &Text, enclosing: Option<&Span>, offset: usize) -> bool {
        let Some(span) = enclosing else {
            return false;
        };
        if same_text(self.root.0, file) && span.name == self.root.1 {
            return (self.region.0..self.region.1).contains(&offset)
                && !self.deferred.iter().any(|&(s, e)| (s..e).contains(&offset));
        }
        self.listed
            .iter()
            .any(|((path, name), _)| same_text(path, file) && name == &span.name.as_str())
    }
}

fn plain_word(name: &str) -> bool {
    !name.is_empty() && name.chars().all(is_word)
}

/// The names by which [`Store::writes`] looks for the holders of the words: the statics, the structs named in the
/// census, and those of them whose literals and patterns count as a write.
struct Holders<'a> {
    statics: &'a [Text],
    named: &'a [String],
    structs: &'a [String],
}

pub(super) fn objects(value: Option<&Value>) -> Vec<&Object> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    (items.iter())
        .filter_map(|item| match item {
            Value::Object(object) => Some(object),
            _ => None,
        })
        .collect()
}

fn unlisted(field: &Text, found: &Site, writers: &str) -> (&'static str, Text) {
    (
        "unlisted-writer",
        text!(
            "a write of ",
            field,
            " in ",
            found.file,
            ", fn ",
            found.fn_text(),
            ", lies outside ",
            writers
        ),
    )
}

impl Store {
    /// Each write of the words in `fields`, with its word, less those that an entry of `foreign` takes, which are marked
    /// in `used`.
    fn writes(
        &mut self,
        fields: &Fields,
        holders: &Holders<'_>,
        foreign: &[Foreign],
        used: &mut [bool],
    ) -> Result<Vec<(Text, Site)>, End> {
        let mut writes = Vec::new();
        for (field, files) in fields {
            let name = field.to_str().ok_or(End::NameEncoding)?.to_owned();
            let is_static = holders.statics.contains(field);
            if is_static && !plain_word(&name) {
                return Err(End::StaticName(field.clone()));
            }
            let mut needles: Vec<&str> = vec![&name];
            needles.extend(holders.named.iter().map(String::as_str));
            let needles = plain_word(&name).then_some(needles.as_slice());
            let mut firsts: Vec<&str> = vec![".", "&"];
            if is_static {
                firsts.push(&name);
            }
            firsts.extend(holders.structs.iter().map(String::as_str));
            firsts.push("Self");
            let starts = super::scan::first_bytes(&firsts);
            let sites = self.sites(
                &|t, at| write_site(t, at, &name, is_static, holders.structs),
                starts.as_deref(),
                files,
                needles,
            )?;
            for found in sites {
                let key = Value::String(found.file.clone());
                let source = self.load(&key)?.expect("a scanned site's source");
                let (original, scanned) = (source.original.as_str(), source.analysis.scanned());
                if struct_named(scanned, found.offset, holders.structs)
                    && type_position(&scanned[back(original, found.offset, 40)..found.offset])
                {
                    continue;
                }
                let fits = foreign.iter().position(|f| {
                    same_text(&f.path, &found.file)
                        && match (found.name(), &f.func) {
                            (Some(n), Value::String(s)) => s == &n,
                            (None, Value::Null) => true,
                            _ => false,
                        }
                        && same_text(&f.word, field)
                        && matches!(&f.receiver, Value::String(r)
                            if r.to_str().is_some_and(|r| receives(scanned, original, found.offset, r, &name)))
                });
                match fits {
                    Some(index) => used[index] = true,
                    None => writes.push((field.clone(), found)),
                }
            }
        }
        Ok(writes)
    }

    /// Refuses an entry of `apart` that no member met, one with no reason or no writer, a write of its struct's words
    /// outside its writers, and a writer that writes none.
    fn judge_apart(
        &mut self,
        entry: &Object,
        met: bool,
        path: &Value,
        out: &mut Refusals,
    ) -> Result<(), End> {
        let member = str_of(entry.get("member").unwrap_or(&Value::Null));
        let writers = objects(entry.get("writers"));
        if !met {
            out.push((
                "stale-apart",
                text!("no listed struct leaves a member ", member, " unread"),
            ));
            return Ok(());
        }
        if !entry.get("reason").is_some_and(truthy) || writers.is_empty() {
            out.push((
                "unargued-apart",
                text!(
                    "member ",
                    member,
                    " stands apart with no reason or no writer"
                ),
            ));
            return Ok(());
        }
        let Some(Value::String(name)) = entry.get("struct") else {
            return Ok(());
        };
        let mut word = Object::new();
        word.insert("struct", Value::String(name.clone()));
        word.insert("path", entry.get("path").unwrap_or(path).clone());
        let word = [Value::Object(word)];
        let fields = self.atomics(&word, |_, _| false, |code, reason| out.push((code, reason)))?;
        let named = [name.to_str().ok_or(End::NameEncoding)?.to_owned()];
        let holders = Holders {
            statics: &[],
            named: &named,
            structs: &named,
        };
        let foreign = foreign_entries(entry)?;
        let mut used = vec![false; foreign.len()];
        let mut wrote = vec![false; writers.len()];
        for (field, found) in self.writes(&fields, &holders, &foreign, &mut used)? {
            let writes = writers.iter().position(|writer| {
                same_text(writer.get("path").unwrap_or(path), &found.file)
                    && matches!((writer.get("fn"), found.name()), (Some(Value::String(f)), Some(n)) if f == &n)
            });
            match writes {
                Some(at) => wrote[at] = true,
                None => {
                    let writers = format!("the writers that {member} names");
                    out.push(unlisted(&field, &found, &writers));
                }
            }
        }
        stale_foreign(&foreign, &used, out);
        for (writer, _) in writers.iter().zip(wrote).filter(|(_, wrote)| !wrote) {
            let name = str_of(writer.get("fn").unwrap_or(&Value::Null));
            out.push((
                "writer-without-write",
                text!("listed writer ", name, " writes no word of ", member),
            ));
        }
        Ok(())
    }

    pub fn judge_serialized(
        &mut self,
        site: &Object,
        path: &Value,
        operations: &[Text],
        writers: &[&Object],
        out: &mut Refusals,
    ) -> Result<(), End> {
        let exclusion = match site.get("exclusion") {
            Some(Value::Object(e)) => Some(e),
            _ => None,
        };
        let lock_text = match exclusion.and_then(|e| e.get("text")) {
            Some(Value::String(t)) => Some(t),
            _ => None,
        };
        let flat = |t: &Text| Text::join(" ", &t.split());
        if let Some(t) = lock_text.filter(|t| t.to_str().is_none()) {
            let apart =
                !t.strip().is_empty() && !operations.iter().any(|op| flat(t).contains(&flat(op)));
            if apart {
                let fn_name = exclusion
                    .and_then(|e| e.get("fn"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let place = exclusion
                    .and_then(|e| e.get("path"))
                    .unwrap_or(path)
                    .clone();
                self.code(&place)?;
                out.push(lock_refusal(&fn_name, &place));
                return Ok(());
            }
        }
        let lock_text = lock_text.and_then(|t| t.to_str().map(str::to_owned));
        let Some(lock_text) = lock_text.filter(|t| {
            !crate::text::strip_str(t).is_empty()
                && !operations.iter().any(|op| {
                    op.to_str()
                        .is_some_and(|op| super::flat(t).contains(&super::flat(op)))
                })
        }) else {
            out.push((
                "inferred-thread-count",
                Text::from("a serialized surface needs an exclusion apart from its own operations"),
            ));
            return Ok(());
        };
        let exclusion = exclusion.expect("an exclusion with a text is an object");
        let fn_name = exclusion.get("fn").cloned().unwrap_or(Value::Null);
        let place = exclusion.get("path").unwrap_or(path).clone();
        let found = match self.code(&place)? {
            Some(source) => loose(&lock_text).find(source).map(|m| Lock {
                start: m.start(),
                end: m.end(),
            }),
            None => None,
        };
        let span = match &found {
            Some(lock) => super::innermost(self.spans(&place)?, lock.start).cloned(),
            None => None,
        };
        let guard = guard_name(&lock_text);
        let locks = ["try_lock(", ".lock("]
            .iter()
            .any(|k| lock_text.contains(k));
        let (Some(guard), Some(lock), Some(span), true) =
            (guard.filter(|g| g != "_"), found, span, locks)
        else {
            out.push(lock_refusal(&fn_name, &place));
            return Ok(());
        };
        if !same_text(&fn_name, &Text::from(span.name.as_str())) {
            out.push(lock_refusal(&fn_name, &place));
            return Ok(());
        }
        let source = self
            .code(&place)?
            .expect("a readable exclusion source")
            .to_owned();
        let region = region(&source, &lock, &span, &guard, out);
        if !binds_refusal(&source[lock.end..region.0.max(lock.end)]) {
            out.push((
                "inferred-thread-count",
                text!(
                    "the statement that binds ",
                    guard,
                    " keeps a refused acquisition; it needs `?`, `unwrap` or `expect`"
                ),
            ));
            return Ok(());
        }
        let deferred = deferred(&source, region.0, region.1);
        let mut listed: Vec<((Value, Text), &Object)> = Vec::new();
        for writer in writers {
            let Some(Value::String(name)) = writer.get("fn") else {
                continue;
            };
            let file = writer.get("path").unwrap_or(path).clone();
            if matches!(file, Value::Array(_) | Value::Object(_)) {
                return Err(End::WriterPath);
            }
            match listed
                .iter_mut()
                .find(|((p, n), _)| same(p, &file) && n == name)
            {
                Some(entry) => entry.1 = writer,
                None => listed.push(((file, name.clone()), writer)),
            }
        }
        listed.retain(|((p, n), _)| !(same(p, &place) && n == &span.name.as_str()));
        let guarded = Guard {
            root: (&place, span.name.clone()),
            region,
            deferred,
            listed: &listed,
        };
        let words = match site.get("words") {
            Some(Value::Array(words))
                if !words.is_empty() && words.iter().all(|w| matches!(w, Value::Object(_))) =>
            {
                words.clone()
            }
            _ => {
                out.push((
                    "missing-words",
                    Text::from(
                        "a serialized surface names the structs or statics that hold its words",
                    ),
                ));
                return Ok(());
            }
        };
        let apart = objects(site.get("apart"));
        let mut met = vec![false; apart.len()];
        let named_apart = |owner: &Text, member: &Text| {
            let at = apart.iter().position(|entry| {
                let is = |key: &str, text| entry.get(key).is_some_and(|v| same_text(v, text));
                is("of", owner) && is("member", member)
            });
            at.inspect(|&at| met[at] = true).is_some()
        };
        let fields = self.atomics(&words, named_apart, |code, reason| out.push((code, reason)))?;
        if fields.is_empty() {
            return Ok(());
        }
        let foreign = foreign_entries(site)?;
        let mut used = vec![false; foreign.len()];
        let mut active: Vec<(Value, Text)> = Vec::new();
        let mut writes: Vec<(Text, usize)> = Vec::new();
        let member = |w: &Value, key: &str| match w {
            Value::Object(o) => match o.get(key) {
                Some(Value::String(s)) => Some(s.clone()),
                _ => None,
            },
            _ => None,
        };
        let statics: Vec<Text> = words.iter().filter_map(|w| member(w, "static")).collect();
        let declared: Vec<Text> = words.iter().filter_map(|w| member(w, "struct")).collect();
        let named: Vec<String> = declared
            .iter()
            .filter_map(|s| s.to_str().map(str::to_owned))
            .collect();
        let structs = if declared.len() > 1 || declared.iter().any(|s| !s.is_empty()) {
            named.clone()
        } else {
            Vec::new()
        };
        let holders = Holders {
            statics: &statics,
            named: &named,
            structs: &structs,
        };
        for (field, found) in self.writes(&fields, &holders, &foreign, &mut used)? {
            writes.push((found.file.clone(), found.offset));
            if !guarded.holds(&found.file, found.enclosing.as_ref(), found.offset) {
                out.push(unlisted(&field, &found, "the guarded writers"));
            } else if let Some(n) = found.name() {
                active.push((Value::String(found.file.clone()), Text::from(n)));
            }
        }
        for (entry, met) in apart.iter().zip(met) {
            self.judge_apart(entry, met, path, out)?;
        }
        stale_foreign(&foreign, &used, out);
        for operation in operations {
            let Some(op) = operation.to_str() else {
                if super::scan::calls_write(&super::scan::unpaired(operation)) {
                    out.push((
                        "uncovered-operation",
                        text!(
                            entry_repr(&Value::String(operation.clone())),
                            " writes no word the census reads from its declarations"
                        ),
                    ));
                }
                continue;
            };
            if !super::scan::calls_write(op) {
                continue;
            }
            let scanned = self.scanned(path)?;
            let covered = loose(op).find(scanned).is_some_and(|m| {
                writes.iter().any(|(file, offset)| {
                    same_text(path, file) && (m.start()..m.end()).contains(offset)
                })
            });
            if !covered {
                out.push((
                    "uncovered-operation",
                    text!(
                        entry_repr(&Value::String(operation.clone())),
                        " writes no word the census reads from its declarations"
                    ),
                ));
            }
        }
        let via_writers: Vec<Text> = listed
            .iter()
            .filter(|(_, w)| w.get("via").is_some_and(truthy))
            .map(|((_, n), _)| n.clone())
            .collect();
        let field_names: Vec<Text> = fields.iter().map(|(f, _)| f.clone()).collect();
        let reads = site
            .get("reads")
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        for ((file, name), writer) in &listed {
            for caller in self.callers(
                file,
                name,
                writer.get("via"),
                &reads,
                &field_names,
                &via_writers,
            )? {
                let site = match caller {
                    Caller::Refusal(code, reason) => {
                        out.push((code, reason));
                        continue;
                    }
                    Caller::Site(site) => site,
                };
                if !guarded.holds(&site.file, site.enclosing.as_ref(), site.offset) {
                    out.push(unguarded(&site, name));
                } else if let Some(n) = site.name() {
                    active.push((Value::String(site.file.clone()), Text::from(n)));
                }
            }
        }
        let mut idle: Vec<(String, &Value, &Text)> = listed
            .iter()
            .filter(|((p, n), _)| !active.iter().any(|(ap, an)| same(ap, p) && an == n))
            .map(|((p, n), _)| {
                (
                    format!(
                        "({}, {})",
                        entry_repr(p),
                        entry_repr(&Value::String(n.clone()))
                    ),
                    p,
                    n,
                )
            })
            .collect();
        idle.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, path, name) in idle {
            out.push((
                "writer-without-write",
                text!(
                    "listed writer ",
                    name,
                    " in ",
                    str_of(path),
                    " neither writes the surface nor calls a writer"
                ),
            ));
        }
        Ok(())
    }
}

fn unguarded(site: &Site, name: &Text) -> (&'static str, Text) {
    (
        "unguarded-caller",
        text!(
            site.file,
            ", fn ",
            site.fn_text(),
            ", reaches ",
            name,
            " outside the guarded writers"
        ),
    )
}

fn lock_refusal(fn_name: &Value, place: &Value) -> (&'static str, Text) {
    (
        "inferred-thread-count",
        text!(
            "the exclusion must take a lock into a named guard inside fn ",
            entry_repr(fn_name),
            " of ",
            str_of(place),
            "; a counter's purpose, its own write or a lock elsewhere admits no writer count"
        ),
    )
}
