use std::collections::{BTreeMap, BTreeSet};
#[cfg(target_os = "linux")]
use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    },
    path::Path,
};

use crate::json::{Object, UniqueError, Value};
use crate::text::{Text, is_space, newlines, text};

#[cfg(target_os = "linux")]
pub(super) mod lease {
    pub(in crate::links) enum End<E> {
        Line(E),
        Stopped,
    }

    pub(in crate::links) fn live<E>(stop: &mut dyn FnMut() -> bool) -> Result<(), End<E>> {
        if stop() { Err(End::Stopped) } else { Ok(()) }
    }

    pub(in crate::links) fn settled<T, E>(
        stop: &mut dyn FnMut() -> bool,
        poll: std::time::Duration,
        mut open: impl FnMut() -> std::io::Result<T>,
    ) -> Result<std::io::Result<T>, End<E>> {
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            match open() {
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    live(stop)?;
                    let left = limit.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        return Ok(Err(error));
                    }
                    std::thread::sleep(left.min(poll));
                }
                result => return Ok(result),
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub(super) type End = lease::End<Text>;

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
pub(super) fn read(root: &Path, stop: &mut dyn FnMut() -> bool) -> Result<Registry, End> {
    let unreadable =
        |error: io::Error| End::Line(text!("unreadable ", REGISTRY, ": ", error.to_string()));
    let path = root.join(REGISTRY);
    let open = || {
        OpenOptions::new()
            .read(true)
            .custom_flags(READ_FLAGS)
            .open(&path)
    };
    let file = lease::settled(stop, crate::process::POLL, open)?.map_err(unreadable)?;
    let bytes = model_bytes(file).map_err(unreadable)?;
    from_bytes(&bytes).map_err(End::Line)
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

#[cfg(target_os = "linux")]
const READ_FLAGS: libc::c_int = libc::O_NONBLOCK | libc::O_NOCTTY;

/// The opened model supplies bytes only from beneath the held tree root.
#[cfg(target_os = "linux")]
pub(super) fn open_model(root: &Path, name: &Path) -> io::Result<Option<File>> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(root)?;
    match confined(&dir, name, 0) {
        Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {
            let cited = root.join(name);
            if let Ok(link) = cited.read_link()
                && let Ok(relative) = link.strip_prefix(root)
                && !relative.as_os_str().is_empty()
            {
                let spelling = link.as_os_str().as_bytes();
                let directory = (spelling.ends_with(b"/") || spelling.ends_with(b"/."))
                    .then(|| relative.join("."));
                let relative = directory.as_deref().unwrap_or(relative);
                match confined(&dir, relative, 0) {
                    Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {}
                    Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => {
                        return Ok(None);
                    }
                    result => return result.map(Some),
                }
            }
            let target = match cited.canonicalize() {
                Ok(target) => target,
                Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => return Ok(None),
                Err(error) => return Err(error),
            };
            let Ok(relative) = target.strip_prefix(root) else {
                return Ok(None);
            };
            let relative = if relative.as_os_str().is_empty() {
                Path::new(".")
            } else {
                relative
            };
            confined(&dir, relative, libc::RESOLVE_NO_SYMLINKS).map(Some)
        }
        Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => Ok(None),
        result => result.map(Some),
    }
}

#[cfg(target_os = "linux")]
fn confined(dir: &File, name: &Path, resolve: u64) -> io::Result<File> {
    type Word = libc::c_long;
    let name = CString::new(name.as_os_str().as_bytes())?;
    // SAFETY: All fields of `open_how` are integers, for which zero is valid.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = u64::from((READ_FLAGS | libc::O_CLOEXEC).cast_unsigned());
    how.resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS | resolve;
    // SAFETY: `dir` owns its descriptor; the pathname and `how` live across the syscall.
    // The six `c_long` words supply musl's variadic arguments. The kernel reads the first four.
    let opened = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            Word::from(dir.as_raw_fd()),
            name.as_ptr() as usize as Word,
            (&raw const how) as usize as Word,
            size_of::<libc::open_how>() as Word,
            0 as Word,
            0 as Word,
        )
    };
    if opened == -1 {
        return Err(io::Error::last_os_error());
    }
    let fd = libc::c_int::try_from(opened).map_err(io::Error::other)?;
    // SAFETY: Successful `openat2` transfers ownership of the new descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(target_os = "linux")]
pub(super) fn model_bytes(mut file: File) -> io::Result<Vec<u8>> {
    let kind = file.metadata()?.file_type();
    if kind.is_dir() {
        return Err(io::Error::from_raw_os_error(libc::EISDIR));
    }
    if !kind.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(target_os = "linux")]
pub(crate) fn beneath(root: &Path, name: &Path) -> io::Result<Vec<u8>> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open(root)?;
    model_bytes(confined(&dir, name, libc::RESOLVE_NO_SYMLINKS)?)
}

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
