//! Atomic fields retain declaration order. Repeated declarations merge visible paths; a static of the same name replaces the path list.

use regex::Regex;
use std::sync::LazyLock;

use super::{End, Store};
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::json::Value;
use crate::production_text::closing;
use crate::python::{repr, truthy};
use crate::text::{Text, text};

static VIS: LazyLock<String> = LazyLock::new(|| format!(r"[ \t]*(?:pub(?:\([^)]*\))?{SPACE}+)?"));
static ATOMIC: LazyLock<String> =
    LazyLock::new(|| format!(r"{SPACE}*:{SPACE}*(?:[\p{{L}}\p{{N}}_:]*::)?Atomic{WORD}+"));
static FIELD: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?m)^({})({WORD}+){}", *VIS, *ATOMIC)));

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

fn declarations(
    source: &str,
    name: &Text,
    is_static: bool,
) -> Result<Option<Vec<(Text, String)>>, End> {
    let Some(literal) = name.to_str().filter(|s| source.contains(s)) else {
        return Ok(None);
    };
    let quoted = regex::escape(literal);
    let item = if is_static { "static" } else { "struct" };
    let tail = if is_static { ATOMIC.as_str() } else { "" };
    let re = Regex::new(&format!(r"(?m)^({}){item}{SPACE}+{quoted}{tail}", *VIS))
        .map_err(|_| End::PatternSize)?;
    for cap in re.captures_iter(source) {
        if is_static {
            return Ok(Some(vec![(name.clone(), cap[1].to_owned())]));
        }
        let after = cap.get(0).expect("the whole match").end();
        if source[..after].chars().next_back().is_some_and(is_word)
            == source[after..].chars().next().is_some_and(is_word)
        {
            continue;
        }
        let Some(i) = source[after..].find(['{', ';']) else {
            continue;
        };
        let open = after + i;
        if source.as_bytes()[open] == b';' {
            continue;
        }
        let Some(end) = closing(source, open) else {
            break;
        };
        return Ok(Some(
            FIELD
                .captures_iter(&source[open + 1..end - 1])
                .map(|c| (Text::from(&c[2]), c[1].to_owned()))
                .collect(),
        ));
    }
    Ok(None)
}

impl Store {
    pub fn atomics(
        &mut self,
        words: &[Value],
        mut refuse: impl FnMut(&'static str, Text),
    ) -> Result<Fields, End> {
        let mut fields = Fields::new();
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
            let is_static = entry.get("static").is_some();
            let Some(declared) = declarations(source, name, is_static)? else {
                let kind = if is_static { "atomic static" } else { "struct" };
                refuse(
                    "missing-source",
                    text!(path, " declares no ", kind, " ", name),
                );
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
                if let Some((_, files)) = fields.iter_mut().find(|(key, _)| *key == field) {
                    if is_static {
                        *files = reachable;
                    } else {
                        for file in reachable {
                            if !files.contains(&file) {
                                files.push(file);
                            }
                        }
                    }
                } else {
                    fields.push((field, reachable));
                }
            }
        }
        Ok(fields)
    }
}
