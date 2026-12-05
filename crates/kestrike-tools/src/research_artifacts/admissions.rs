use std::collections::{HashMap, HashSet};

use crate::json::{self, Value};
use crate::text::Text;

pub const ADMISSIONS: &str = "verification/end-to-end-benchmarks.json";

pub const MANIFEST: &str = "Cargo.toml";

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Admission {
    /// The bench target `name` of the manifest at `manifest`, with the paths under `benches/` that
    /// [`covers`] gives it.
    Target { manifest: Text, name: Text },
    /// The file at the path, or with a `/` at its end each path below it.
    Path(Text),
}

/// The bench targets one manifest declares, each name with the `path` it gives, and `finds`, which is
/// `true` where the manifest holds a `[package]` table whose `autobenches` is anything but the boolean
/// `false`. A later target of one name replaces the earlier, and an unnamed target stands under `None`.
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
/// `admissions` returns an error, in this order, for invalid JSON, nesting deeper than [`DEPTH`] in
/// text that `json::parse` accepts, any root other than an object whose sole key `admitted` holds an
/// array, or the first invalid or repeated entry.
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
        let admission =
            admission(entry).map_err(|why| format!("{ADMISSIONS}: entry {at} {why}"))?;
        if !seen.insert(admission.clone()) {
            let repeated = match &admission {
                Admission::Target { manifest, name } => format!("{name} of {manifest}"),
                Admission::Path(path) => path.to_string(),
            };
            return Err(format!("{ADMISSIONS}: entry {at} repeats {repeated}"));
        }
        found.push(admission);
    }
    Ok(found)
}

fn shape() -> String {
    format!("{ADMISSIONS} is not an object whose one key `admitted` holds a list")
}

/// `admissions` rejects a document whose [`depth`] exceeds `DEPTH`, the deepest nesting that the
/// `json` module of Python 3.9.25 decodes under its default recursion limit. The count includes values
/// that repeated keys replace.
const DEPTH: usize = 992;

/// `depth` returns the most arrays and objects open at one byte of `text` outside JSON strings, with
/// one more at an `N` or `I` byte.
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
            b'N' | b'I' => deepest = deepest.max(depth + 1),
            _ => {}
        }
    }
    deepest
}

const KEYS: &str = "is not an object with the keys manifest, name and reason alone, or with the keys \
                    path and reason alone";

fn admission(entry: &Value) -> Result<Admission, &'static str> {
    fn string(value: &Value) -> Result<&Text, &'static str> {
        match value {
            Value::String(text) => Ok(text),
            _ => Err("holds a value that is not a string"),
        }
    }
    let Value::Object(object) = entry else {
        return Err(KEYS);
    };
    let field = |key| object.get(key);
    let fields = (field("manifest"), field("name"), field("path"));
    let (reason, form) = match (object.len(), field("reason"), fields) {
        (3, Some(reason), (Some(manifest), Some(name), None)) => {
            (reason, Ok((string(manifest)?, string(name)?)))
        }
        (2, Some(reason), (None, None, Some(path))) => (reason, Err(string(path)?)),
        _ => return Err(KEYS),
    };
    let reason = string(reason)?;
    if form.is_ok_and(|(_, name)| name.strip().is_empty()) {
        return Err("names no target");
    }
    if reason.strip().is_empty() {
        return Err("gives no reason");
    }
    let (manifest, name) = match form {
        Ok(target) => target,
        Err(path) => {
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
    let bytes = manifest.as_bytes();
    let directory = &bytes[..bytes.len().saturating_sub(MANIFEST.len())];
    let Some(rest) = path
        .as_bytes()
        .strip_prefix(directory)
        .and_then(|rest| after(rest, name.as_bytes()))
        .filter(|rest| *rest == b".rs" || rest.starts_with(b"/"))
    else {
        return false;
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
    (by_name && rest == b".rs") || ((by_name || inside) && rest.starts_with(b"/"))
}
