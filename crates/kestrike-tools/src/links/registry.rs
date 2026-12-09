use std::collections::{BTreeMap, BTreeSet};
#[cfg(target_os = "linux")]
use std::path::Path;

use crate::json::{Object, UniqueError, Value};
use crate::text::{Text, is_space, newlines, text};

pub(crate) const REGISTRY: &str = "verification/models/links.json";
const KINDS: [&str; 1] = [ACTION];
pub(super) const ACTION: &str = "action";
const REQUIRED: [&str; 1] = ["tla/Lifecycle.tla"];

pub(super) struct Model {
    pub(super) path: Text,
    pub(super) kinds: Vec<Text>,
}

/// One row of the registry. [`input_paths`] reads `anchors` on every target; the check, which builds
/// on Linux alone, reads the other fields.
pub(super) struct Row {
    #[cfg_attr(not(target_os = "linux"), expect(dead_code))]
    pub(super) model: Text,
    #[cfg_attr(not(target_os = "linux"), expect(dead_code))]
    pub(super) kind: Text,
    #[cfg_attr(not(target_os = "linux"), expect(dead_code))]
    pub(super) name: Text,
    pub(super) anchors: Option<Vec<Object>>,
    #[cfg_attr(not(target_os = "linux"), expect(dead_code))]
    pub(super) abstraction: bool,
}

pub(super) struct Registry {
    pub(super) models: Vec<Model>,
    pub(super) rows: Vec<Row>,
}

#[cfg(target_os = "linux")]
pub(super) fn read(root: &Path) -> Result<Registry, Text> {
    let bytes = std::fs::read(root.join(REGISTRY))
        .map_err(|error| text!("unreadable ", REGISTRY, ": ", error.to_string()))?;
    from_bytes(&bytes)
}

pub(super) fn from_bytes(bytes: &[u8]) -> Result<Registry, Text> {
    let data = parsed(bytes).map_err(|reason| text!("unreadable ", REGISTRY, ": ", reason))?;
    let mut data = shaped(
        data,
        &["models", "rows"],
        &["models", "rows"],
        &text!("the registry"),
    )?;
    let (Some(Value::Array(models)), Some(Value::Array(rows))) =
        (data.remove("models"), data.remove("rows"))
    else {
        return Err(text!(REGISTRY, ": models and rows are not lists"));
    };
    let models = enrolled(models)?;
    for required in REQUIRED {
        let action = models
            .iter()
            .any(|model| model.path == required && model.kinds.iter().any(|kind| *kind == ACTION));
        if !action {
            return Err(text!(
                REGISTRY,
                ": ",
                required,
                " is not enrolled for action rows"
            ));
        }
    }
    let rows = rows
        .into_iter()
        .enumerate()
        .map(|(at, row)| row_of(at, row))
        .collect::<Result<_, _>>()?;
    Ok(Registry { models, rows })
}

/// `parsed` normalizes `\r\n` and `\r` to `\n` in UTF-8 input before parsing JSON, and a repeated
/// object key is a parse error whose reason lists that object's repeated keys, sorted, as Python's
/// `repr` of a list.
fn parsed(bytes: &[u8]) -> Result<Value, String> {
    let read = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
    let read = newlines(read.to_owned());
    match crate::json::parse_unique(&read) {
        Ok(value) => Ok(value),
        Err(UniqueError::Syntax(error)) => Err(error.to_string()),
        Err(UniqueError::Repeated(_, keys)) => {
            let mut occurrences: BTreeMap<&Text, usize> = BTreeMap::new();
            for (key, count) in &keys {
                *occurrences.entry(key).or_default() += count;
            }
            let repeated = occurrences
                .into_iter()
                .filter(|(_, count)| *count > 1)
                .map(|(key, _)| key);
            let names = repeated.cloned().map(Value::String).collect();
            let names = crate::python::repr(&Value::Array(names));
            Err(format!("an object repeats {names}"))
        }
    }
}

/// Returns the file paths named in a validated registry, including the registry itself.
pub(crate) fn input_paths(bytes: &[u8]) -> Result<impl Iterator<Item = Text>, Text> {
    let registry = from_bytes(bytes)?;
    let models = registry.models.into_iter().map(|model| model.path);
    let anchors = registry
        .rows
        .into_iter()
        .filter_map(|row| row.anchors)
        .flatten()
        .map(|mut anchor| {
            let Some(Value::String(path)) = anchor.remove("path") else {
                unreachable!("a validated anchor has a path text");
            };
            path
        });
    Ok(std::iter::once(REGISTRY.into())
        .chain(models)
        .chain(anchors))
}

fn enrolled(models: Vec<Value>) -> Result<Vec<Model>, Text> {
    let mut enrolled: Vec<Model> = Vec::new();
    let mut paths: BTreeSet<Text> = BTreeSet::new();
    for (at, model) in models.into_iter().enumerate() {
        let label = text!("model ", at);
        let model = shaped(model, &["path", "kinds"], &["path", "kinds"], &label)?;
        let kinds = match model.get("kinds") {
            Some(Value::Array(kinds)) => kinds
                .iter()
                .map(|kind| match kind {
                    Value::String(kind) if KINDS.iter().any(|known| kind == known) => {
                        Some(kind.clone())
                    }
                    _ => None,
                })
                .collect::<Option<Vec<Text>>>()
                .filter(|kinds| !kinds.is_empty() && distinct(kinds)),
            _ => None,
        };
        let Some(kinds) = kinds else {
            return Err(text!(
                REGISTRY,
                ": model ",
                at,
                " kinds are not a list of distinct ",
                in_order(&KINDS)
            ));
        };
        let path = text_field(&model, "path", &label)?.clone();
        if !paths.insert(path.clone()) {
            return Err(text!(REGISTRY, ": model ", path, " is enrolled twice"));
        }
        enrolled.push(Model { path, kinds });
    }
    Ok(enrolled)
}

fn distinct(items: &[Text]) -> bool {
    items
        .iter()
        .enumerate()
        .all(|(at, item)| !items[..at].contains(item))
}

fn row_of(at: usize, row: Value) -> Result<Row, Text> {
    let keys = ["model", "kind", "name", "anchors", "abstraction", "note"];
    let at_row = text!("row ", at);
    let mut row = shaped(row, &keys, &["model", "kind", "name", "note"], &at_row)?;
    let model = text_field(&row, "model", &at_row)?.clone();
    let kind = text_field(&row, "kind", &at_row)?.clone();
    let name = text_field(&row, "name", &at_row)?.clone();
    text_field(&row, "note", &at_row)?;
    let label = text!("row ", at, " (", model, " ", kind, " ", name, ")");
    let abstraction = row.get("abstraction").is_some();
    if abstraction {
        text_field(&row, "abstraction", &label)?;
    }
    let anchors = match row.remove("anchors") {
        None => None,
        Some(Value::Array(anchors)) if !anchors.is_empty() => Some(anchors_of(&label, anchors)?),
        Some(_) => {
            return Err(text!(
                REGISTRY,
                ": ",
                label,
                " anchors are not a non-empty list"
            ));
        }
    };
    Ok(Row {
        model,
        kind,
        name,
        anchors,
        abstraction,
    })
}

fn anchors_of(label: &Text, anchors: Vec<Value>) -> Result<Vec<Object>, Text> {
    let mut shaped_anchors = Vec::with_capacity(anchors.len());
    for (number, anchor) in anchors.into_iter().enumerate() {
        let label = text!(label, " anchor ", number);
        let anchor = shaped(
            anchor,
            &["path", "quote", "digest"],
            &["path", "quote"],
            &label,
        )?;
        text_field(&anchor, "path", &label)?;
        text_field(&anchor, "quote", &label)?;
        let digest = match anchor.get("digest") {
            None => true,
            Some(Value::String(digest)) => hex64(digest),
            Some(_) => false,
        };
        if !digest {
            return Err(text!(
                REGISTRY,
                ": ",
                label,
                " digest is not 64 lowercase hex digits"
            ));
        }
        shaped_anchors.push(anchor);
    }
    Ok(shaped_anchors)
}

fn hex64(digest: &Text) -> bool {
    digest.len() == 64
        && digest
            .code_points()
            .all(|code| matches!(code, 0x30..=0x39 | 0x61..=0x66))
}

fn shaped(value: Value, keys: &[&str], required: &[&str], label: &Text) -> Result<Object, Text> {
    let refused = || {
        text!(
            REGISTRY,
            ": ",
            label,
            " is not an object with ",
            listed(required),
            " among ",
            listed(keys)
        )
    };
    let Value::Object(object) = value else {
        return Err(refused());
    };
    let complete = required.iter().all(|key| object.get(key).is_some());
    let known = object
        .iter()
        .all(|(key, _)| keys.iter().any(|known| key == known));
    if complete && known {
        Ok(object)
    } else {
        Err(refused())
    }
}

fn text_field<'a>(object: &'a Object, key: &str, label: &Text) -> Result<&'a Text, Text> {
    match object.get(key) {
        Some(Value::String(text)) if text.code_points().any(|code| !is_space(code)) => Ok(text),
        _ => Err(text!(REGISTRY, ": ", label, " has no ", key, " text")),
    }
}

/// `utf8` reads `path` as strict UTF-8 with `\r\n` and `\r` as `\n`. Its error is the read's
/// `io::Error` text or the decode's `Utf8Error` text.
#[cfg(target_os = "linux")]
pub(super) fn utf8(path: &Path) -> Result<String, String> {
    decoded(std::fs::read(path).map_err(|error| error.to_string())?)
}

/// `decoded` reads `bytes` as [`utf8`] reads a file's bytes.
#[cfg(target_os = "linux")]
pub(super) fn decoded(bytes: Vec<u8>) -> Result<String, String> {
    let read = String::from_utf8(bytes).map_err(|error| error.utf8_error().to_string())?;
    Ok(newlines(read))
}

fn listed(names: &[&str]) -> String {
    let mut names = names.to_vec();
    names.sort_unstable();
    in_order(&names)
}

fn in_order(names: &[&str]) -> String {
    let names = names
        .iter()
        .map(|name| Value::String(Text::from(*name)))
        .collect();
    crate::python::repr(&Value::Array(names))
}
