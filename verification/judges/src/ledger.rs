use std::collections::BTreeMap;
use std::ffi::CString;
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::{Judged, refuse};

/// [`read`] accepts files up to this size in bytes.
pub const READ_LIMIT: u64 = 64 << 20;

fn bounded(path: &Path, opened: io::Result<File>) -> Judged<Vec<u8>> {
    let shown = path.display();
    let fail = |error: io::Error| match error.raw_os_error() {
        Some(libc::ELOOP) => refuse(format!("{shown} passes through a symbolic link")),
        _ => refuse(format!("{shown}: {error}")),
    };
    let mut file = opened.map_err(fail)?;
    if !file.metadata().map_err(fail)?.is_file() {
        return Err(refuse(format!("{shown} is no regular file")));
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(READ_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(fail)?;
    if bytes.len() as u64 > READ_LIMIT {
        return Err(refuse(format!(
            "{shown} holds more than {READ_LIMIT} bytes"
        )));
    }
    Ok(bytes)
}

/// Reads a regular file of at most [`READ_LIMIT`] bytes and follows symbolic links.
pub fn read(path: &Path) -> Judged<Vec<u8>> {
    let mut options = File::options();
    bounded(
        path,
        options.read(true).custom_flags(libc::O_NONBLOCK).open(path),
    )
}

/// Opens `path` for reading. Path resolution fails if any component is a symbolic link.
fn unlinked(path: &Path) -> io::Result<File> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: `open_how` admits an all-zero bit pattern.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC) as u64;
    how.resolve = libc::RESOLVE_NO_SYMLINKS;
    // SAFETY: `name` is a NUL-terminated path, and `how` is a live `open_how` of the size passed.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            libc::AT_FDCWD,
            name.as_ptr(),
            &how,
            std::mem::size_of::<libc::open_how>(),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `openat2` returned a new descriptor, and this `File` is its only owner.
    Ok(unsafe { File::from_raw_fd(fd as i32) })
}

/// Reads a contract file as [`read`] does, and rejects a path with a symbolic link in any
/// component.
fn contract(path: &Path) -> Judged<Vec<u8>> {
    bounded(path, unlinked(path))
}

fn utf8(path: &Path, bytes: Vec<u8>) -> Judged<String> {
    String::from_utf8(bytes).map_err(|_| refuse(format!("{} is not UTF-8", path.display())))
}

pub fn text(path: &Path) -> Judged<String> {
    utf8(path, read(path)?)
}

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("a number that is not finite"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(de::Error::custom(format!("the key {key} occurs twice")));
            }
            let Strict(value) = map.next_value()?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}

/// Decodes one whole JSON document, refusing a repeated key in any object and trailing text.
fn strict(path: &Path, bytes: &[u8]) -> Judged<Value> {
    serde_json::from_slice(bytes)
        .map(|Strict(value)| value)
        .map_err(|error| refuse(format!("{}: {error}", path.display())))
}

pub fn json(path: &Path) -> Judged<Value> {
    strict(path, &read(path)?)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutant {
    pub path: String,
    pub old: String,
    pub new: String,
}

#[derive(Debug)]
pub struct Row {
    pub judge: Vec<String>,
    pub mutant: Option<Mutant>,
}

fn string<'a>(object: &'a Map<String, Value>, key: &str, what: &str) -> Judged<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| refuse(format!("{what} has no string {key}")))
}

/// `row` requires schema 1 and exactly one row matching `id`.
pub fn row(ledger: &Path, id: &str) -> Judged<Row> {
    let value = strict(ledger, &contract(ledger)?)?;
    let shown = ledger.display();
    if value.get("schema").and_then(Value::as_u64) != Some(1) {
        return Err(refuse(format!("{shown} is no ledger of schema 1")));
    }
    let rows = value
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse(format!("{shown} holds no rows list")))?;
    let mut matched = Vec::new();
    for row in rows {
        let object = row
            .as_object()
            .ok_or_else(|| refuse("a row of the ledger is no object"))?;
        if string(object, "id", "a row of the ledger")? == id {
            matched.push(object);
        }
    }
    let object = match matched.as_slice() {
        [one] => *one,
        [] => return Err(refuse(format!("the ledger holds no row {id}"))),
        many => return Err(refuse(format!("the ledger holds {} rows {id}", many.len()))),
    };
    let what = format!("row {id}");
    let judge = string(object, "judge", &what)?
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect();
    let mutant = match object.get("mutant") {
        None => None,
        Some(Value::Object(mutant)) => {
            let what = format!("row {id}'s mutant");
            Some(Mutant {
                path: string(mutant, "path", &what)?.to_owned(),
                old: string(mutant, "old", &what)?.to_owned(),
                new: string(mutant, "new", &what)?.to_owned(),
            })
        }
        Some(_) => return Err(refuse(format!("row {id}'s mutant is no object"))),
    };
    Ok(Row { judge, mutant })
}

/// `#` starts a comment at the start of a line or immediately after a space or tab.
fn uncommented(line: &str) -> &str {
    let bytes = line.as_bytes();
    let opens = (0..bytes.len())
        .find(|&at| bytes[at] == b'#' && (at == 0 || matches!(bytes[at - 1], b' ' | b'\t')));
    line[..opens.unwrap_or(line.len())].trim_end()
}

/// Reads the one `tools:` block list of the project file and returns the pin of each wanted
/// tool. Each `- <name> <version>` item must match the first item's indentation in bytes. A
/// tab in the indentation invalidates the item.
pub fn pins(project: &Path, wanted: &[&str]) -> Judged<BTreeMap<String, String>> {
    let text = utf8(project, contract(project)?)?;
    let shown = project.display();
    let mut found = BTreeMap::new();
    let (mut lists, mut inside, mut indent) = (0, false, None);
    for (number, line) in text.lines().enumerate() {
        let at = |why: &str| refuse(format!("{shown}:{}: {why}", number + 1));
        let content = uncommented(line);
        if content.trim().is_empty() {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            let key = content.split_once(':').map_or(content, |(key, _)| key);
            let tools = key.trim_end().trim_matches(['"', '\'']) == "tools";
            if tools && content != "tools:" {
                return Err(at("a tools key that is not the block form `tools:`"));
            }
            inside = tools;
            lists += usize::from(tools);
            continue;
        }
        if !inside {
            continue;
        }
        let lead = &line[..line.len() - line.trim_start().len()];
        if lead.contains('\t') || indent.is_some_and(|width| width != lead.len()) {
            return Err(at("a tools item at another indentation"));
        }
        indent = Some(lead.len());
        let mut words = content.split_whitespace();
        let item = (words.next(), words.next(), words.next(), words.next());
        let (Some("-"), Some(name), Some(version), None) = item else {
            return Err(at("a tools item is not `- <name> <version>`"));
        };
        if found.insert(name.to_owned(), version.to_owned()).is_some() {
            return Err(at("a repeated tools item"));
        }
    }
    if lists != 1 {
        return Err(refuse(format!("{shown} holds {lists} tools lists")));
    }
    let mut pins = BTreeMap::new();
    for name in wanted {
        let version = found
            .remove(*name)
            .ok_or_else(|| refuse(format!("{shown} pins no version of {name}")))?;
        pins.insert(name.to_string(), version);
    }
    Ok(pins)
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;
