use std::collections::{HashMap, HashSet};

use crate::json::{self, Value};
use crate::text::Text;

pub const ADMISSIONS: &str = "verification/end-to-end-benchmarks.json";

pub const MANIFEST: &str = "Cargo.toml";

const TARGET_KEYS: [&str; 3] = ["manifest", "name", "reason"];

const PATH_KEYS: [&str; 2] = ["path", "reason"];

#[derive(Clone, PartialEq, Eq, Hash)]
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
    if depth(text) > DEPTH {
        return Err(format!(
            "{ADMISSIONS} is not JSON: nesting deeper than {DEPTH} levels"
        ));
    }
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

/// `admissions` rejects array or object nesting deeper than `DEPTH`, counting the root as level one.
/// The count includes values that repeated keys replace.
const DEPTH: usize = 992;

/// `depth` counts the deepest nesting of arrays and objects of `text`, a JSON document, by the
/// delimiters outside JSON strings.
fn depth(text: &str) -> usize {
    let (mut depth, mut deepest, mut string, mut escaped) = (0_usize, 0, false, false);
    for byte in text.bytes() {
        if string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => string = true,
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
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
/// admits paths only where `builds` holds its manifest and that manifest declares the target, or holds
/// a `[package]` whose `autobenches` is anything but `false`. Then it admits `benches/<name>.rs`
/// beside the manifest where the target names no source or names that file, and each path below
/// `benches/<name>/` where the target names no source, that file, or a source below that directory
/// with no `..` component. `covers` matches path spellings against the admission and `builds`.
pub fn covers(admission: &Admission, path: &Text, builds: &HashMap<Text, Build>) -> bool {
    fn after<'a>(text: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
        text.strip_prefix(b"benches/".as_slice())?
            .strip_prefix(name)
    }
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
    let declared = build.declared.get(&Some(name.clone()));
    if declared.is_none() && !build.finds {
        return false;
    }
    let name = name.as_bytes();
    let source = declared.and_then(Option::as_ref).map(Text::as_bytes);
    let by_name = source.is_none_or(|source| after(source, name) == Some(b".rs".as_slice()));
    let inside = source.is_some_and(|source| {
        after(source, name).is_some_and(|rest| rest.starts_with(b"/"))
            && !source.split(|&byte| byte == b'/').any(|part| part == b"..")
    });
    let bytes = manifest.as_bytes();
    let directory = &bytes[..bytes.len().saturating_sub(MANIFEST.len())];
    let Some(rest) = path
        .as_bytes()
        .strip_prefix(directory)
        .and_then(|rest| after(rest, name))
    else {
        return false;
    };
    (by_name && rest == b".rs") || ((by_name || inside) && rest.starts_with(b"/"))
}
