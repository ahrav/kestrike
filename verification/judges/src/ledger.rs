use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::CString;
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::{Judged, refuse};

/// [`read`] accepts files up to this size in bytes.
pub const READ_LIMIT: u64 = 64 << 20;

/// [`json`], [`row`] and [`pins`] accept documents up to this size in bytes.
pub const DOCUMENT_LIMIT: u64 = 16 << 20;

/// [`json`] and [`row`] decode at most this many JSON values of one document, nested ones
/// included.
pub const VALUE_LIMIT: usize = 1 << 20;

thread_local! {
    static UNSPENT: Cell<usize> = const { Cell::new(0) };
}

fn bounded(path: &Path, opened: io::Result<File>, limit: u64) -> Judged<Vec<u8>> {
    let shown = path.display();
    let fail = |error: io::Error| match error.raw_os_error() {
        Some(libc::ELOOP) => refuse(format!(
            "{shown} passes through a magic link or too many symbolic links"
        )),
        _ => refuse(format!("{shown}: {error}")),
    };
    let mut file = opened.map_err(fail)?;
    let meta = file.metadata().map_err(fail)?;
    if !meta.is_file() {
        return Err(refuse(format!("{shown} is no regular file")));
    }
    let over = || refuse(format!("{shown} holds more than {limit} bytes"));
    if meta.len() > limit {
        return Err(over());
    }
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).map_err(|_| over())?);
    file.by_ref()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(fail)?;
    if bytes.len() as u64 > limit {
        return Err(over());
    }
    Ok(bytes)
}

/// Reads a regular file of at most [`READ_LIMIT`] bytes and follows symbolic links.
pub fn read(path: &Path) -> Judged<Vec<u8>> {
    bounded(path, opened(path), READ_LIMIT)
}

fn opened(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

/// A checkout's root directory, held open so that each contract file resolves beneath it.
pub struct Root {
    dir: File,
    path: PathBuf,
}

impl Root {
    pub fn open(path: &Path) -> Judged<Root> {
        let mut options = File::options();
        let dir = options
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
            .open(path)
            .map_err(|error| refuse(format!("the root {}: {error}", path.display())))?;
        let path = path.to_path_buf();
        Ok(Root { dir, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Opens `relative` beneath `root`. Resolution fails with `EXDEV` where an absolute path, a
/// `..` or a symbolic link would leave the root. Resolution follows ordinary relative symbolic
/// links within `root` and rejects magic links with `ELOOP`.
fn beneath(root: &Root, relative: &Path) -> io::Result<File> {
    let name = CString::new(relative.as_os_str().as_bytes())?;
    // SAFETY: `open_how` admits an all-zero bit pattern.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC) as u64;
    how.resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS;
    let fd = loop {
        // SAFETY: `name` is a NUL-terminated path and `how` a live `open_how` of the size
        // passed; the call passes six words of C's `long`, of which the kernel reads four.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                libc::c_long::from(root.dir.as_raw_fd()),
                name.as_ptr() as libc::c_long,
                &raw const how as libc::c_long,
                std::mem::size_of::<libc::open_how>() as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
            )
        };
        if fd >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            break fd;
        }
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `openat2` returned a new descriptor, and this `File` is its only owner.
    Ok(unsafe { File::from_raw_fd(fd as i32) })
}

/// Reads the contract file `relative` beneath `root` as [`read`] does.
fn contract(root: &Root, relative: &str) -> Judged<(PathBuf, Vec<u8>)> {
    let path = root.path.join(relative);
    let opened = beneath(root, Path::new(relative));
    let bytes = match opened {
        Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {
            return Err(refuse(format!(
                "{} resolves outside the root {}",
                path.display(),
                root.path.display()
            )));
        }
        opened => bounded(&path, opened, DOCUMENT_LIMIT)?,
    };
    Ok((path, bytes))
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
        let unspent = UNSPENT.with(|left| left.replace(left.get().saturating_sub(1)));
        if unspent == 0 {
            return Err(de::Error::custom(format!("more than {VALUE_LIMIT} values")));
        }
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

/// Decodes one whole JSON document, refusing a repeated key in any object, trailing text and
/// more than [`VALUE_LIMIT`] values.
fn strict(path: &Path, bytes: &[u8]) -> Judged<Value> {
    UNSPENT.with(|left| left.set(VALUE_LIMIT));
    serde_json::from_slice(bytes)
        .map(|Strict(value)| value)
        .map_err(|error| refuse(format!("{}: {error}", path.display())))
}

pub fn json(path: &Path) -> Judged<Value> {
    strict(path, &bounded(path, opened(path), DOCUMENT_LIMIT)?)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutant {
    pub path: String,
    pub old: String,
    pub new: String,
}

#[derive(Debug)]
pub struct Row {
    judge: String,
    pub mutant: Option<Mutant>,
}

impl Row {
    pub fn judge(&self) -> std::str::SplitAsciiWhitespace<'_> {
        self.judge.split_ascii_whitespace()
    }
}

fn string<'a>(object: &'a Map<String, Value>, key: &str, what: &str) -> Judged<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| refuse(format!("{what} has no string {key}")))
}

/// `row` reads the ledger `relative` beneath `root` and requires schema 1 and exactly one row
/// matching `id`.
pub fn row(root: &Root, relative: &str, id: &str) -> Judged<Row> {
    let (ledger, bytes) = contract(root, relative)?;
    let value = strict(&ledger, &bytes)?;
    drop(bytes);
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
    let judge = string(object, "judge", &what)?.to_owned();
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
    line[..opens.unwrap_or(line.len())].trim_end_matches([' ', '\t'])
}

/// `BREAKS` covers characters that YAML or readers may interpret as line endings.
const BREAKS: [char; 9] = [
    '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}',
];

fn plain(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// Reads the one `tools:` block list of the project file `relative` beneath `root` and returns
/// the pin of each wanted tool. Each top-level entry starts with a plain key followed by a
/// colon, and each indentation is of spaces. Each `- <name> <version>` item must match the
/// first item's indentation.
pub fn pins(root: &Root, relative: &str, wanted: &[&str]) -> Judged<BTreeMap<String, String>> {
    let (project, bytes) = contract(root, relative)?;
    let text = utf8(&project, bytes)?;
    let shown = project.display();
    let (mut names, mut pins) = (Vec::new(), BTreeMap::new());
    let (mut lists, mut inside, mut indent) = (0, false, None);
    for (number, line) in text.split_inclusive('\n').enumerate() {
        let line = match line.strip_suffix('\n') {
            Some(ended) => ended.strip_suffix('\r').unwrap_or(ended),
            None => line,
        };
        let at = |why: &str| refuse(format!("{shown}:{}: {why}", number + 1));
        if line.contains(BREAKS) {
            return Err(at("a line break other than a line feed"));
        }
        let content = uncommented(line);
        if content.trim_start_matches([' ', '\t']).is_empty() {
            continue;
        }
        let lead = line.len() - line.trim_start_matches(' ').len();
        if line[lead..].starts_with(char::is_whitespace) {
            return Err(at("an indentation of another character than a space"));
        }
        if lead == 0 {
            let Some((key, value)) = content.split_once(':') else {
                return Err(at("a top-level line that is no `<key>:` entry"));
            };
            if !plain(key) {
                return Err(at("a top-level key that is no plain key"));
            }
            let tools = key == "tools";
            if tools && !value.is_empty() {
                return Err(at("a tools key that is not the block form `tools:`"));
            }
            if tools && lists > 0 {
                return Err(at("a second tools list, so the file holds more than one"));
            }
            inside = tools;
            lists += usize::from(tools);
            continue;
        }
        if !inside {
            continue;
        }
        if indent.is_some_and(|width| width != lead) {
            return Err(at("a tools item at another indentation"));
        }
        indent = Some(lead);
        if content.contains(|c: char| c.is_whitespace() && !matches!(c, ' ' | '\t')) {
            return Err(at(
                "a tools item holds a space character other than a space or a tab",
            ));
        }
        let mut words = content.split_ascii_whitespace();
        let item = (words.next(), words.next(), words.next(), words.next());
        let (Some("-"), Some(name), Some(version), None) = item else {
            return Err(at("a tools item is not `- <name> <version>`"));
        };
        names.push(name);
        if wanted.contains(&name) {
            pins.insert(name.to_owned(), version.to_owned());
        }
    }
    if lists != 1 {
        return Err(refuse(format!("{shown} holds no tools list")));
    }
    names.sort_unstable();
    if let Some(pair) = names.windows(2).find(|pair| pair[0] == pair[1]) {
        return Err(refuse(format!(
            "{shown} holds a repeated tools item {}",
            pair[0]
        )));
    }
    match wanted.iter().find(|name| !pins.contains_key(**name)) {
        Some(name) => Err(refuse(format!("{shown} pins no version of {name}"))),
        None => Ok(pins),
    }
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;
