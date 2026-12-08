//! A site's offset refers to the scanned source. `enclosing` identifies the innermost function containing
//! that offset, if any.

use std::collections::HashSet;

use super::scan::{
    boundary, first_bytes, search_at, skip_space, space, spaces_back, word_before, word_end,
};
use super::spans::{VIS, innermost};
use super::{End, Span, Store};
use crate::classes::{SPACE, compiled};
use crate::json::Value;
use crate::python::same;
use crate::rust_text::back;
use crate::text::Text;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub file: Text,
    pub enclosing: Option<Span>,
    pub offset: usize,
}

impl Site {
    pub fn name(&self) -> Option<&str> {
        self.enclosing.as_ref().map(|s| s.name.as_str())
    }
    pub(super) fn fn_text(&self) -> Text {
        Text::from(self.name().unwrap_or("None"))
    }
}

pub enum Caller {
    Site(Site),
    Refusal(&'static str, Text),
}

fn after_fn(scanned: &str, original: &str, start: usize) -> bool {
    let window = &scanned[back(original, start, 16)..start];
    let trimmed = window.trim_end_matches(space);
    trimmed.len() < window.len()
        && trimmed.ends_with("fn")
        && !word_before(trimmed, trimmed.len() - 2)
}

fn texts(files: &[Text]) -> Vec<Value> {
    files.iter().cloned().map(Value::String).collect()
}

impl Store {
    pub fn sites(
        &mut self,
        matcher: &dyn Fn(&str, usize) -> Option<usize>,
        starts: Option<&[u8]>,
        files: &[Text],
        needles: Option<&[&str]>,
    ) -> Result<Vec<Site>, End> {
        let names = self.globbed(&texts(files))?;
        let mut sites = Vec::new();
        for name in names.iter() {
            let key = Value::String(name.clone());
            let Some(source) = self.load(&key)? else {
                return Err(End::SiteSource(name.clone()));
            };
            let text = source.analysis.scanned();
            if needles.is_some_and(|n| !n.iter().any(|needle| text.contains(needle))) {
                continue;
            }
            let mut found = Vec::new();
            let mut at = 0;
            while let Some((start, end)) = search_at(text, at, starts, matcher) {
                // A match that opens on spaces takes one character of the source for each of them, so
                // it opens where that many characters ahead of its first other byte read as spaces.
                let rest = text[start..].trim_start_matches(' ');
                let lead = text.len() - start - rest.len();
                let opened = spaces_back(text, &source.original, start + lead, lead)
                    .filter(|&opened| opened == start || !word_before(text, opened));
                if let Some(opened) = opened
                    && !after_fn(text, &source.original, opened)
                {
                    found.push(opened);
                }
                if end > start {
                    at = end;
                } else if end < text.len() {
                    at = super::scan::next_char(text, end);
                } else {
                    break;
                }
            }
            if found.is_empty() {
                continue;
            }
            let spans = source.spans();
            sites.extend(found.into_iter().map(|offset| Site {
                file: name.clone(),
                enclosing: innermost(spans, offset).cloned(),
                offset,
            }));
        }
        Ok(sites)
    }

    pub fn definition(&mut self, file: &Value, name: &Text) -> Result<Option<String>, End> {
        let key = match file {
            Value::String(path) => (path.clone(), name.clone()),
            _ => return self.code(file).map(|_| None),
        };
        if let Some(found) = self.definitions.get(&key) {
            return Ok(found.clone());
        }
        let found = match (self.code(file)?, name.to_str()) {
            (Some(source), Some(name)) if source.contains(name) => header(source, name),
            _ => None,
        };
        self.definitions.insert(key, found.clone());
        Ok(found)
    }

    /// Returns each file matching `crates/kestrike/src/**/*.rs` that defines `name`, paired with its first
    /// matching visibility header.
    pub fn accessors(&mut self, name: &Text) -> Result<Vec<(Text, String)>, End> {
        if let Some(found) = self.accessors.get(name) {
            return Ok(found.clone());
        }
        let files = self.globbed(&[Value::String(Text::from("crates/kestrike/src/**/*.rs"))])?;
        let mut found = Vec::new();
        for file in files.iter() {
            if let Some(header) = self.definition(&Value::String(file.clone()), name)? {
                found.push((file.clone(), header));
            }
        }
        self.accessors.insert(name.clone(), found.clone());
        Ok(found)
    }

    pub fn callers(
        &mut self,
        file: &Value,
        name: &Text,
        via: Option<&Value>,
        reads: &Value,
        fields: &[Text],
        via_writers: &[Text],
    ) -> Result<Vec<Caller>, End> {
        let mut out = Vec::new();
        let Some(header) = self.definition(file, name)? else {
            let reason = crate::text::text!(crate::python::str_of(file), " defines no fn ", name);
            out.push(Caller::Refusal("missing-writer", reason));
            return Ok(out);
        };
        let Value::String(path) = file else {
            unreachable!("a definition stands in a text path")
        };
        let Some(accessor) = via.filter(|v| !matches!(v, Value::Null)) else {
            let word = name.to_str().ok_or(End::NameEncoding)?.to_owned();
            let files = self.visible(path, &header)?;
            let starts = first_bytes(&[&word, ":", "."]);
            let calls = self.sites(
                &|t, at| direct_call(t, at, &word),
                starts.as_deref(),
                &files,
                Some(&[&word]),
            )?;
            if calls.is_empty() {
                out.push(Caller::Refusal(
                    "unreached-writer",
                    crate::text::text!("no call of writer ", name, " appears where it is visible"),
                ));
            }
            out.extend(calls.into_iter().map(Caller::Site));
            return Ok(out);
        };
        let Value::String(accessor) = accessor else {
            return Err(End::Via);
        };
        let (mut reached, mut seen) = (false, HashSet::new());
        for (target, target_header) in self.accessors(accessor)? {
            let access = accessor.to_str().ok_or(End::NameEncoding)?.to_owned();
            let files = self.visible(&target, &target_header)?;
            let starts = first_bytes(&[&access]);
            let found = self.sites(
                &|t, at| accessor_call(t, at, &access),
                starts.as_deref(),
                &files,
                Some(&[&access]),
            )?;
            for site in found {
                if !seen.insert((site.file.clone(), site.offset)) || site.name() == Some(&access) {
                    continue;
                }
                let text = self.scanned(&Value::String(site.file.clone()))?;
                let method = chained_method(text, site.offset).map(str::to_owned);
                if method.as_deref().is_some_and(|m| name == &m) {
                    reached = true;
                    out.push(Caller::Site(site));
                    continue;
                }
                let tracked = match &method {
                    Some(m) => {
                        via_writers.iter().any(|w| w == &m.as_str())
                            || self.reads_only(&Text::from(m.as_str()), reads, fields)?
                    }
                    None => false,
                };
                if !tracked {
                    out.push(Caller::Refusal(
                        "untracked-access",
                        crate::text::text!(
                            site.file,
                            ", fn ",
                            site.fn_text(),
                            ", uses ",
                            accessor,
                            " beyond a declared read"
                        ),
                    ));
                }
            }
        }
        if !reached {
            out.push(Caller::Refusal(
                "unreached-writer",
                crate::text::text!(
                    "no call of writer ",
                    name,
                    " through ",
                    accessor,
                    " appears"
                ),
            ));
        }
        Ok(out)
    }

    /// Returns `true` when `reads` declares `method`, the scan finds at least one definition, and every
    /// matching body accesses `fields` only through `load` and calls no method on `self`.
    pub fn reads_only(
        &mut self,
        method: &Text,
        reads: &Value,
        fields: &[Text],
    ) -> Result<bool, End> {
        let declared = match reads {
            Value::Array(items) => items
                .iter()
                .any(|v| same(v, &Value::String(method.clone()))),
            Value::String(text) => text.contains(method),
            Value::Object(object) => object.get_text(method).is_some(),
            _ => return Err(End::Reads),
        };
        if !declared {
            return Ok(false);
        }
        let mut bodies = Vec::new();
        for (file, _) in self.accessors(method)? {
            let key = Value::String(file);
            let spans = self.spans(&key)?.to_vec();
            let text = self.scanned(&key)?;
            bodies.extend(
                spans
                    .iter()
                    .filter(|s| method == &s.name.as_str())
                    .map(|s| text[s.start..s.end].to_owned()),
            );
        }
        Ok(!bodies.is_empty() && !bodies.iter().any(|b| touches(b, fields) || calls_self(b)))
    }
}

fn header(source: &str, name: &str) -> Option<String> {
    let pattern = compiled(&format!(
        r"(?m)^({})(?:const{SPACE}+)?(?:unsafe{SPACE}+)?fn{SPACE}+{}",
        *VIS,
        regex::escape(name)
    ));
    let mut at = 0;
    while let Some(found) = pattern.captures_at(source, at) {
        let whole = found.get_match();
        if boundary(source, whole.end()) {
            return Some(found[1].to_owned());
        }
        at = super::scan::next_char(source, whole.start());
    }
    None
}

fn direct_call(text: &str, at: usize, name: &str) -> Option<usize> {
    if !word_before(text, at)
        && let Some(end) = super::scan::then_char(text, at, name, '(')
    {
        return Some(end);
    }
    let sep = if text[at..].starts_with("::") {
        2
    } else if text[at..].starts_with('.') {
        1
    } else {
        return None;
    };
    let q = skip_space(text, at + sep);
    let end = q + name.len();
    if !text[q..].starts_with(name) || !boundary(text, end) {
        return None;
    }
    let next = text[skip_space(text, end)..].chars().next();
    let followed = next.is_some_and(|c| matches!(c, '(' | '.' | '[') || crate::classes::is_word(c));
    (!followed).then_some(end)
}

fn accessor_call(text: &str, at: usize, accessor: &str) -> Option<usize> {
    if !boundary(text, at) {
        return None;
    }
    super::scan::then_char(text, at, accessor, '(')
}

fn chained_method(text: &str, offset: usize) -> Option<&str> {
    let open = offset + text[offset..].find('(')?;
    let mut depth = 0i64;
    let mut index = open;
    for (i, c) in text[open..].char_indices() {
        index = open + i;
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => (),
        }
        if depth == 0 {
            break;
        }
    }
    let rest = index + text[index..].chars().next().map_or(0, char::len_utf8);
    let q = skip_space(text, rest);
    if !text[q..].starts_with('.') {
        return None;
    }
    let start = skip_space(text, q + 1);
    let end = word_end(text, start);
    let after = skip_space(text, end);
    (end > start && text[after..].starts_with('(')).then(|| &text[start..end])
}

fn touches(body: &str, fields: &[Text]) -> bool {
    let mut at = 0;
    while at < body.len() {
        let c = body[at..].chars().next().expect("a code point");
        if !crate::classes::is_word(c) {
            at += c.len_utf8();
            continue;
        }
        let end = word_end(body, at);
        let word = &body[at..end];
        if fields.iter().any(|f| f == &word) && !loads(body, end) {
            return true;
        }
        at = end;
    }
    false
}

fn loads(body: &str, end: usize) -> bool {
    let q = skip_space(body, end);
    if !body[q..].starts_with('.') {
        return false;
    }
    let q = skip_space(body, q + 1);
    super::scan::then_char(body, q, "load", '(').is_some()
}

fn calls_self(body: &str) -> bool {
    crate::classes::captures_bounded(&SELF_CALL, body, 0).is_some()
}

static SELF_CALL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    compiled(&format!(
        r"self{SPACE}*\.{SPACE}*{}+{SPACE}*\(",
        crate::classes::WORD
    ))
});
