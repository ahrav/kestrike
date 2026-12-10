//! Path membership for the Verus inventory and model-links registry.

use std::collections::HashSet;

use crate::json::{self, Value};
use crate::text::Text;

/// The texts of a set of the values a document names; a number, a Boolean or `null` in the set equals no
/// path, so the set keeps none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Members {
    texts: HashSet<Text>,
}

impl Members {
    /// `holds` holds when `path` is a member.
    pub fn holds(&self, path: &str) -> bool {
        self.texts.contains(&Text::from(path))
    }

    pub(super) fn paths(&self) -> Option<Vec<&str>> {
        let mut paths = self
            .texts
            .iter()
            .map(Text::to_str)
            .collect::<Option<Vec<_>>>()?;
        if paths.iter().any(|path| {
            !path
                .split('/')
                .all(|part| crate::paths::single(std::ffi::OsStr::new(part)))
        }) {
            return None;
        }
        paths.sort_unstable();
        Some(paths)
    }

    pub(super) fn add_checkout_attributes(&mut self) {
        let attributes: Vec<_> = self
            .texts
            .iter()
            .filter_map(Text::to_str)
            .flat_map(|path| {
                path.match_indices('/')
                    .map(move |(at, _)| Text::from(format!("{}/.gitattributes", &path[..at])))
            })
            .collect();
        self.texts.extend(attributes);
        self.texts.insert(Text::from(".gitattributes"));
    }

    /// `insert` adds `value` and returns `None` for an array or an object, which no set holds.
    fn insert(&mut self, value: &Value) -> Option<()> {
        match value {
            Value::String(text) => {
                self.texts.insert(text.clone());
            }
            Value::Array(_) | Value::Object(_) => return None,
            Value::Integer(_) | Value::Float(_) | Value::Bool(_) | Value::Null => {}
        }
        Some(())
    }
}

impl<S: AsRef<str>> FromIterator<S> for Members {
    fn from_iter<I: IntoIterator<Item = S>>(paths: I) -> Self {
        Self {
            texts: paths
                .into_iter()
                .map(|path| Text::from(path.as_ref()))
                .collect(),
        }
    }
}

/// `each` gives `visit` each value iterating `value` yields, in order, and stops at the first `None`: an
/// object's keys, an array's items, and a string's code points, each a one-code-point string. A number, a
/// Boolean and `null` cannot be iterated and read as `None`.
fn each(value: &Value, mut visit: impl FnMut(&Value) -> Option<()>) -> Option<()> {
    match value {
        Value::Object(object) => object
            .iter()
            .try_for_each(|(key, _)| visit(&Value::String(key.clone()))),
        Value::Array(items) => items.iter().try_for_each(visit),
        Value::String(text) => text.code_points().try_for_each(|code| {
            visit(&Value::String(
                Text::from_code_points([code]).expect("a code point of a text is one"),
            ))
        }),
        Value::Integer(_) | Value::Float(_) | Value::Bool(_) | Value::Null => None,
    }
}

/// `document` reads `bytes` as strict UTF-8 and then as one JSON document.
fn document(bytes: &[u8]) -> Option<Value> {
    json::parse(std::str::from_utf8(bytes).ok()?).ok()
}

/// `verus_sources` reads the Verus inventory `bytes`: the members of the value of its `sources` key, or
/// none when the key is absent. An inventory that is no object, or whose `sources` is a number, a Boolean,
/// `null`, or an array that holds an array or an object, reads as `None`.
pub(super) fn verus_sources(bytes: &[u8]) -> Option<Members> {
    let Value::Object(inventory) = document(bytes)? else {
        return None;
    };
    let mut members = Members::default();
    if let Some(sources) = inventory.get("sources") {
        each(sources, |item| members.insert(item))?;
    }
    Some(members)
}

pub(super) fn link_inputs(bytes: &[u8]) -> Option<Members> {
    let paths = crate::links::input_paths(bytes).ok()?;
    Some(Members {
        texts: paths.collect(),
    })
}
