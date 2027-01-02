//! Atomic fields retain declaration order. Repeated declarations merge visible paths; a static of the same name replaces the path list.

use regex::Regex;
use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{Arc, LazyLock},
};

use super::{
    End, Store,
    scan::bracketed,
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
static MEMBER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"^({})({WORD}+){SPACE}*:{SPACE}*((?s:.+?)){SPACE}*$",
        *VIS
    ))
});
static MEMBER_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"^(?:\[{SPACE}*)*(?:[{WORD}:]*::)?({WORD}+)(?:<[^<>]*>)?(?:{SPACE}*;[^,:;]*\])*$"
    ))
});

// A refusal escapes code points outside the assigned set of Unicode 13.0.
static UNASSIGNED: LazyLock<Regex> = LazyLock::new(|| compiled(r"[\P{age:13.0}\p{Cn}]"));

pub(super) fn entry_repr(word: &Value) -> String {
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

pub type Fields = Vec<(Text, Arc<[Text]>)>;

fn slot<'a>(
    fields: &'a mut Fields,
    positions: &mut HashMap<Text, usize>,
    name: Text,
) -> &'a mut Arc<[Text]> {
    let i = *positions.entry(name.clone()).or_insert_with(|| {
        fields.push((name, Arc::from([])));
        fields.len() - 1
    });
    &mut fields[i].1
}

fn declaration_text<'a>(source: &'a super::Source, name: &Text) -> Cow<'a, str> {
    let scanned = source.analysis.scanned();
    if !name.as_bytes().contains(&b' ') || source.original.is_ascii() {
        return Cow::Borrowed(scanned);
    }
    Cow::Owned(
        source
            .original
            .char_indices()
            .map(|(i, c)| {
                if scanned.as_bytes()[i] == b' ' {
                    ' '
                } else {
                    c
                }
            })
            .collect(),
    )
}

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
        let rest = literal.trim_start_matches(space);
        let leading = literal.len() - rest.len();
        // The first nonspace in the literal must align with the first nonspace after the keyword.
        let start = if rest.is_empty() {
            spaces.rfind(literal)
        } else {
            spaces.len().checked_sub(leading)
        };
        if let Some(start) = start.filter(|&s| s > 0)
            && after.get(start..).is_some_and(|s| s.starts_with(literal))
            && let Some(found) = tail(
                cap.get(1)
                    .expect("both declaration prefixes capture visibility")
                    .as_str(),
                hit.end() + start + literal.len(),
            )
        {
            return Some(found);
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

/// A member of a struct: its visibility, its name, and the last name of its type, or of the elements of its array. A
/// type of any other form has no such name, and neither has a part of the struct that reads as no member.
struct Member {
    header: String,
    name: Text,
    kind: Option<String>,
}

/// The parts of a struct's body between its commas, where no bracket is open.
fn elements(body: &str) -> Vec<&str> {
    let (mut depth, mut start, mut last) = (0i64, 0, ' ');
    let mut found = Vec::new();
    for (i, c) in body.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            '>' if last == '-' => (),
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                found.push(&body[start..i]);
                start = i + 1;
            }
            _ => (),
        }
        last = c;
    }
    found.push(&body[start..]);
    found
}

fn past_attributes(mut element: &str) -> &str {
    let space = |c| is_space(u32::from(c));
    loop {
        element = element.trim_start_matches(space);
        let Some(end) = element
            .starts_with('#')
            .then(|| bracketed(element, 1))
            .flatten()
        else {
            return element;
        };
        element = &element[end..];
    }
}

fn struct_members(source: &str, name: &Text) -> Option<Vec<Member>> {
    let open = named(source, name.to_str()?, &STRUCT, |_, after| {
        let word = |c: Option<char>| c.is_some_and(is_word);
        if word(source[..after].chars().next_back()) == word(source[after..].chars().next()) {
            return None;
        }
        body_start(source, after)
    })?;
    let end = closing(source, open)?;
    let member = |element: &str| match MEMBER.captures(element) {
        Some(c) => Member {
            header: c[1].to_owned(),
            name: Text::from(&c[2]),
            kind: MEMBER_TYPE.captures(&c[3]).map(|c| c[1].to_owned()),
        },
        None => Member {
            header: String::new(),
            name: Text::from(element.trim()),
            kind: None,
        },
    };
    Some(
        elements(&source[open + 1..end - 1])
            .into_iter()
            .map(past_attributes)
            .filter(|element| !element.is_empty())
            .map(member)
            .collect(),
    )
}

impl Store {
    /// Word entries must come from a depth-bounded census: refusal formatting recurses once per level. The sink receives each refusal before the next entry.
    /// Each member of a listed struct is an atomic by name or an array of them, has a listed struct as its type, or is
    /// one for which `apart`, asked with the struct and the member, answers true. Every other member is refused.
    /// A struct field that a `pub` or `pub(super)` static of its name already holds grows that static's list
    /// in place: every holder in `fields` and in the store's glob cache that shares the list takes the grown
    /// one, so a later `globbed` of that glob returns it too, while lists returned earlier keep their files.
    pub fn atomics(
        &mut self,
        words: &[Value],
        mut apart: impl FnMut(&Text, &Text) -> bool,
        mut refuse: impl FnMut(&'static str, Text),
    ) -> Result<Fields, End> {
        let mut fields = Fields::new();
        let mut positions = HashMap::new();
        let listed: Vec<&Text> = words
            .iter()
            .filter_map(|word| match word {
                Value::Object(entry) => match entry.get("struct") {
                    Some(Value::String(name)) => Some(name),
                    _ => None,
                },
                _ => None,
            })
            .collect();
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
                Some(v @ Value::String(_)) => self.load(v)?,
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
            let source = declaration_text(source, name);
            if entry.get("static").is_some() {
                if let Some(header) = static_header(&source, name) {
                    let header = header.to_owned();
                    let paths = self.visible(path, &header)?;
                    *slot(&mut fields, &mut positions, name.clone()) = paths;
                } else {
                    refuse(
                        "missing-source",
                        text!(path, " declares no atomic static ", name),
                    );
                }
                continue;
            }
            let Some(members) = struct_members(&source, name) else {
                refuse("missing-source", text!(path, " declares no struct ", name));
                continue;
            };
            let mut declared = Vec::new();
            for member in members {
                let kind = member.kind.as_deref().unwrap_or("");
                if kind.len() > "Atomic".len() && kind.starts_with("Atomic") {
                    declared.push((member.name, member.header));
                } else if !listed.iter().any(|name| *name == &kind) && !apart(name, &member.name) {
                    refuse(
                        "unread-member",
                        text!(
                            "member ",
                            member.name,
                            " of struct ",
                            name,
                            " in ",
                            path,
                            " is no atomic by name, of no listed struct and not named apart"
                        ),
                    );
                }
            }
            if declared.is_empty() {
                refuse(
                    "missing-source",
                    text!("struct ", name, " in ", path, " holds no atomic field"),
                );
            }
            for (field, header) in declared {
                let reachable = self.visible(path, &header)?;
                let fresh = !positions.contains_key(&field);
                let files = slot(&mut fields, &mut positions, field);
                if fresh {
                    *files = reachable.iter().cloned().collect();
                    continue;
                }
                let mut grown = files.to_vec();
                for file in reachable.iter() {
                    if !grown.contains(file) {
                        grown.push(file.clone());
                    }
                }
                if grown.len() > files.len() {
                    let old = Arc::clone(files);
                    let grown: Arc<[Text]> = grown.into();
                    for (_, held) in fields.iter_mut() {
                        if Arc::ptr_eq(held, &old) {
                            *held = Arc::clone(&grown);
                        }
                    }
                    for held in self.globs.values_mut() {
                        if Arc::ptr_eq(held, &old) {
                            *held = Arc::clone(&grown);
                        }
                    }
                }
            }
        }
        Ok(fields)
    }
}
