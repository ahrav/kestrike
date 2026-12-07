//! Atomic fields retain declaration order. Repeated declarations merge visible paths; a static of the same name replaces the path list.

use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};

use super::{
    End, Store,
    spans::{VIS, body_start},
};
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::json::Value;
use crate::production_text::closing;
use crate::python::{repr, truthy};
use crate::text::{Text, is_space, text};

static STRUCT: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"(?m)^({})struct", *VIS)));
static STATIC: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"(?m)^({})static", *VIS)));
static ATOMIC: LazyLock<String> =
    LazyLock::new(|| format!(r"{SPACE}*:{SPACE}*(?:[{WORD}:]*::)?Atomic{WORD}+"));
static STATIC_TYPE: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"^{}", *ATOMIC)));
static FIELD: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?m)^({})({WORD}+){}", *VIS, *ATOMIC)));

// A refusal escapes code points outside the assigned set of Unicode 13.0.
static UNASSIGNED: LazyLock<Regex> = LazyLock::new(|| compiled(r"[\P{age:13.0}\p{Cn}]"));

fn entry_repr(word: &Value) -> String {
    UNASSIGNED
        .replace_all(&repr(word), |c: &regex::Captures| {
            let code = u32::from(c[0].chars().next().expect("one code point"));
            if code <= 0xffff {
                format!("\\u{code:04x}")
            } else {
                format!("\\U{code:08x}")
            }
        })
        .into_owned()
}

pub type Fields = Vec<(Text, Vec<Text>)>;

fn named<'a, T>(
    source: &'a str,
    literal: &str,
    prefix: &Regex,
    mut tail: impl FnMut(&'a str, usize) -> Option<T>,
) -> Option<T> {
    let mut at = 0;
    while let Some(cap) = prefix.captures_at(source, at) {
        let hit = cap.get_match();
        let after = &source[hit.end()..];
        let space = |c| is_space(u32::from(c));
        let spaces = &after[..after.len() - after.trim_start_matches(space).len()];
        for (start, c) in spaces.char_indices().rev() {
            let start = start + c.len_utf8();
            if after[start..].starts_with(literal)
                && let Some(found) = tail(cap.get(1)?.as_str(), hit.end() + start + literal.len())
            {
                return Some(found);
            }
            if !literal.is_empty() && !literal.starts_with(space) {
                break;
            }
        }
        at = hit.start() + 1;
    }
    None
}

fn static_header<'a>(source: &'a str, name: &Text) -> Option<&'a str> {
    named(source, name.to_str()?, &STATIC, |header, end| {
        STATIC_TYPE.is_match(&source[end..]).then_some(header)
    })
}

fn struct_fields(source: &str, name: &Text) -> Option<Vec<(Text, String)>> {
    let open = named(source, name.to_str()?, &STRUCT, |_, after| {
        let word = |c: Option<char>| c.is_some_and(is_word);
        if word(source[..after].chars().next_back()) == word(source[after..].chars().next()) {
            return None;
        }
        body_start(source, after)
    })?;
    let end = closing(source, open)?;
    Some(
        FIELD
            .captures_iter(&source[open + 1..end - 1])
            .map(|c| (Text::from(&c[2]), c[1].to_owned()))
            .collect(),
    )
}

impl Store {
    /// Word entries must come from a census with at most 256 levels of nesting, since a refusal
    /// formats the whole entry recursively. The sink receives each refusal before the next entry.
    pub fn atomics(
        &mut self,
        words: &[Value],
        mut refuse: impl FnMut(&'static str, Text),
    ) -> Result<Fields, End> {
        let mut fields = Fields::new();
        let mut positions = HashMap::new();
        for word in words {
            let Value::Object(entry) = word else {
                return Err(End::WordEntry);
            };
            let path = entry.get("path");
            let name = entry
                .get("struct")
                .filter(|v| truthy(v))
                .or_else(|| entry.get("static"));
            let source = match path {
                Some(v @ Value::String(_)) => self.code(v)?,
                _ => None,
            };
            let (Some(source), Some(Value::String(path)), Some(Value::String(name))) =
                (source, path, name)
            else {
                refuse(
                    "missing-source",
                    text!(
                        "words entry ",
                        entry_repr(word),
                        " names no readable declaration"
                    ),
                );
                continue;
            };
            if entry.get("static").is_some() {
                if let Some(header) = static_header(source, name) {
                    let header = header.to_owned();
                    let paths = self.visible(path, &header)?;
                    let i = *positions.entry(name.clone()).or_insert(fields.len());
                    if i == fields.len() {
                        fields.push((name.clone(), paths));
                    } else {
                        fields[i].1 = paths;
                    }
                } else {
                    refuse(
                        "missing-source",
                        text!(path, " declares no atomic static ", name),
                    );
                }
                continue;
            }
            let Some(declared) = struct_fields(source, name) else {
                refuse("missing-source", text!(path, " declares no struct ", name));
                continue;
            };
            if declared.is_empty() {
                refuse(
                    "missing-source",
                    text!("struct ", name, " in ", path, " holds no atomic field"),
                );
            }
            for (field, header) in declared {
                let reachable = self.visible(path, &header)?;
                let i = *positions.entry(field.clone()).or_insert(fields.len());
                if i == fields.len() {
                    fields.push((field, reachable));
                } else {
                    let files = &mut fields[i].1;
                    for file in reachable {
                        if !files.contains(&file) {
                            files.push(file);
                        }
                    }
                }
            }
        }
        Ok(fields)
    }
}
