use std::collections::{HashMap, HashSet};

use crate::json::{self, Value};
use crate::text::Text;

pub const ADMISSIONS: &str = "verification/end-to-end-benchmarks.json";

pub const MANIFEST: &str = "Cargo.toml";

const TARGET_KEYS: [&str; 3] = ["manifest", "name", "reason"];

const PATH_KEYS: [&str; 2] = ["path", "reason"];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Admission {
    /// The bench target `name` of the manifest at `manifest`, with its source files.
    Target { manifest: Text, name: Text },
    /// The file at the path, or with a `/` at its end each path below it.
    Path(Text),
}

/// The bench targets one manifest declares, each name with the `path` it gives, and whether its
/// package lets Cargo find bench targets under `benches/`. A later target of one name replaces the
/// earlier, and an unnamed target stands under `None`.
pub struct Build {
    pub declared: HashMap<Option<Text>, Option<Text>>,
    pub finds: bool,
}

/// `admissions` returns the entries in file order or stops at the first error. For each entry, in
/// order, it checks the keys, the values' type, a blank `name`, a blank `reason`, the form of `path`
/// or of `manifest`, and an entry listed twice; an entry's error names its zero-based index. A value
/// prints as [`Text`]'s `Display` writes it.
///
/// # Errors
///
/// `admissions` returns an error for invalid JSON, any root other than an object whose sole key
/// `admitted` holds an array, or the first invalid or repeated entry.
pub fn admissions(text: &str) -> Result<Vec<Admission>, String> {
    let data = json::parse(text).map_err(|error| format!("{ADMISSIONS} is not JSON: {error}"))?;
    let entries = match &data {
        Value::Object(object) if object.len() == 1 => match object.get("admitted") {
            Some(Value::Array(entries)) => entries,
            _ => return Err(shape()),
        },
        _ => return Err(shape()),
    };
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for (at, entry) in entries.iter().enumerate() {
        let place = format!("{ADMISSIONS}: entry {at}");
        let admission = admission(entry).map_err(|why| format!("{place} {why}"))?;
        if !seen.insert(admission.clone()) {
            let repeated = match &admission {
                Admission::Target { manifest, name } => format!("{name} of {manifest}"),
                Admission::Path(path) => path.to_string(),
            };
            return Err(format!("{place} repeats {repeated}"));
        }
        found.push(admission);
    }
    Ok(found)
}

fn shape() -> String {
    format!("{ADMISSIONS} is not an object whose one key `admitted` holds a list")
}

const KEYS: &str = "is not an object with the keys manifest, name and reason alone, or with the keys \
                    path and reason alone";

fn admission(entry: &Value) -> Result<Admission, &'static str> {
    let Value::Object(object) = entry else {
        return Err(KEYS);
    };
    let keyed = |keys: &[&str]| {
        object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
    };
    if !keyed(&TARGET_KEYS) && !keyed(&PATH_KEYS) {
        return Err(KEYS);
    }
    if object
        .iter()
        .any(|(_, value)| !matches!(value, Value::String(_)))
    {
        return Err("holds a value that is not a string");
    }
    let text = |key| match object.get(key) {
        Some(Value::String(value)) => Some(value),
        _ => None,
    };
    if text("name").is_some_and(|name| name.strip().is_empty()) {
        return Err("names no target");
    }
    if text("reason").is_some_and(|reason| reason.strip().is_empty()) {
        return Err("gives no reason");
    }
    if let Some(path) = text("path") {
        let bytes = path.as_bytes();
        let parts = bytes.strip_suffix(b"/").unwrap_or(bytes);
        if parts
            .split(|&byte| byte == b'/')
            .any(|part| [&b""[..], b".", b".."].contains(&part))
        {
            return Err("names a path that is no path from the top of the tree");
        }
        return Ok(Admission::Path(path.clone()));
    }
    let (Some(manifest), Some(name)) = (text("manifest"), text("name")) else {
        return Err(KEYS);
    };
    let bytes = manifest.as_bytes();
    if bytes != MANIFEST.as_bytes() && !bytes.ends_with(format!("/{MANIFEST}").as_bytes()) {
        return Err("names a manifest that is no Cargo.toml path");
    }
    Ok(Admission::Target {
        manifest: manifest.clone(),
        name: name.clone(),
    })
}

/// A path entry admits its own file, or with a `/` at its end each path below it. A target entry
/// admits paths only where `builds` holds its manifest and that manifest declares the target or lets
/// Cargo find it under `benches/`. Then it admits `benches/<name>.rs` beside the manifest where the
/// target names no source or names that file, and each path below `benches/<name>/` where the target
/// names no source, that file, or a source below that directory with no `..` component.
pub fn covers(admission: &Admission, path: &Text, builds: &HashMap<Text, Build>) -> bool {
    let (manifest, name) = match admission {
        Admission::Path(admitted) => {
            return *path == *admitted
                || (admitted.as_bytes().ends_with(b"/") && path.starts_with(admitted));
        }
        Admission::Target { manifest, name } => (manifest, name),
    };
    let Some(build) = builds.get(manifest) else {
        return false;
    };
    let key = Some(name.clone());
    if !build.declared.contains_key(&key) && !build.finds {
        return false;
    }
    let source = build.declared.get(&key).cloned().flatten();
    let suffixed = |base: &Text, tail: &str| {
        let mut text = base.clone();
        text.push_str(tail);
        text
    };
    let mut own = Text::from("benches/");
    own.push_text(name);
    let points: Vec<u32> = manifest.code_points().collect();
    let directory = points.len().saturating_sub(MANIFEST.len());
    let mut home = Text::from_code_points(points[..directory].iter().copied())
        .expect("the code points of a text are each at most U+10FFFF");
    home.push_text(&own);
    let own_directory = suffixed(&own, "/");
    let by_name = source
        .as_ref()
        .is_none_or(|source| *source == suffixed(&own, ".rs"));
    let inside = source.as_ref().is_some_and(|source| {
        source.starts_with(&own_directory)
            && !source
                .as_bytes()
                .split(|&byte| byte == b'/')
                .any(|part| part == b"..")
    });
    (by_name && *path == suffixed(&home, ".rs"))
        || ((by_name || inside) && path.starts_with(&suffixed(&home, "/")))
}
