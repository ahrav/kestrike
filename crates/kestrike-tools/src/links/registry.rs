use std::collections::{BTreeMap, BTreeSet};
#[cfg(target_os = "linux")]
use std::{
    ffi::{CStr, CString, OsStr},
    fs::{File, Metadata, OpenOptions},
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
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

    /// Call `open` and return its result unless it fails with `WouldBlock`. After each
    /// `WouldBlock`, call `stop` before checking the one-second retry budget measured from entry.
    /// If `stop` returns `true`, return `Err(End::Stopped)`. Otherwise, if the budget is spent,
    /// return `Ok(Err(error))` with that attempt's error. If time remains, sleep for the shorter
    /// of `poll` and the remaining time, then call `open` again. The budget is checked only after
    /// a `WouldBlock`; it does not time out `open`.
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

/// `open_model` resolves relative names beneath the held root and returns `Ok(None)` for absolute names.
#[cfg(target_os = "linux")]
pub(super) fn open_model(root: &Path, name: &Path) -> io::Result<Option<File>> {
    if name.is_absolute() {
        return Ok(None);
    }
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(root)?;
    let name = CString::new(name.as_os_str().as_bytes())?;
    match confined(&dir, &name, READ_FLAGS, 0) {
        Err(error) if error.raw_os_error() == Some(libc::EXDEV) => walk(&dir, root, &name, true),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            match walk(&dir, root, &name, false) {
                Ok(None) => Ok(None),
                _ => Err(error),
            }
        }
        result => result.map(Some),
    }
}

#[cfg(target_os = "linux")]
const NO_LINKS: u64 = libc::RESOLVE_NO_SYMLINKS;

/// `walk` strips the held root's spelling from an absolute target before resolving the suffix from the root.
#[cfg(target_os = "linux")]
fn walk(root: &File, spelling: &Path, name: &CStr, data: bool) -> io::Result<Option<File>> {
    let mut route = Vec::new();
    let mut dir = None;
    let mut pending = Vec::new();
    let mut links = 40_u8;
    let mut expanding = Vec::new();
    let mut require_dir = false;
    queue(&mut pending, name.to_bytes(), &mut require_dir);
    loop {
        let current = dir.as_ref().unwrap_or(root);
        let part = pending.pop().unwrap_or_else(|| b".".to_vec());
        while expanding
            .last()
            .is_some_and(|(suffix, _)| *suffix > pending.len())
        {
            expanding.pop();
        }
        if part == b".." {
            confined(current, c".", libc::O_PATH, NO_LINKS)?;
            if route.pop().is_none() {
                return Ok(None);
            }
            dir = reopen(root, &route)?;
            continue;
        }
        let part = CString::new(part)?;
        let probe = confined(current, &part, libc::O_PATH | libc::O_NOFOLLOW, NO_LINKS)?;
        let status = probe.metadata()?;
        if status.is_symlink() {
            let identity = (
                route
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect::<Vec<_>>(),
                part,
            );
            if expanding.iter().any(|(_, link)| *link == identity) {
                return Ok(None);
            }
            expanding.push((pending.len(), identity));
            links = links
                .checked_sub(1)
                .ok_or_else(|| io::Error::from_raw_os_error(libc::ELOOP))?;
            let target = link_text(&probe)?;
            if target.starts_with(b"/") {
                let Ok(relative) = Path::new(OsStr::from_bytes(&target)).strip_prefix(spelling)
                else {
                    return Ok(None);
                };
                route.clear();
                dir = None;
                require_dir |= pending.is_empty() && target.ends_with(b"/");
                if target
                    .rsplit(|byte| *byte == b'/')
                    .find(|part| !part.is_empty())
                    == Some(b".")
                {
                    pending.push(b".".to_vec());
                }
                queue(
                    &mut pending,
                    relative.as_os_str().as_bytes(),
                    &mut require_dir,
                );
            } else {
                queue(&mut pending, &target, &mut require_dir);
            }
        } else if pending.is_empty() {
            if !data {
                return Err(io::Error::from_raw_os_error(libc::ELOOP));
            }
            let dir = reopen(root, &route)?;
            let flags = READ_FLAGS | if require_dir { libc::O_DIRECTORY } else { 0 };
            let file = confined(dir.as_ref().unwrap_or(root), &part, flags, NO_LINKS)?;
            matches_entry(&status, &file)?;
            return Ok(Some(file));
        } else if !status.is_dir() {
            return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
        } else if part != c"." {
            route.push((part, status));
            dir = Some(probe);
        }
    }
}

#[cfg(target_os = "linux")]
fn queue(pending: &mut Vec<Vec<u8>>, name: &[u8], require_dir: &mut bool) {
    *require_dir |= pending.is_empty() && name.ends_with(b"/");
    pending.extend(
        name.rsplit(|&byte| byte == b'/')
            .filter(|part| !part.is_empty())
            .map(<[u8]>::to_vec),
    );
}

/// Reopening one directory name at a time checks each recorded device and inode from `root`.
#[cfg(target_os = "linux")]
fn reopen(root: &File, route: &[(CString, Metadata)]) -> io::Result<Option<File>> {
    let mut dir = None;
    for (part, status) in route {
        let next = confined(
            dir.as_ref().unwrap_or(root),
            part,
            libc::O_PATH | libc::O_DIRECTORY,
            NO_LINKS,
        )?;
        matches_entry(status, &next)?;
        dir = Some(next);
    }
    Ok(dir)
}

#[cfg(target_os = "linux")]
fn matches_entry(expected: &Metadata, file: &File) -> io::Result<()> {
    let found = file.metadata()?;
    ((expected.dev(), expected.ino()) == (found.dev(), found.ino()))
        .then_some(())
        .ok_or_else(|| io::Error::from_raw_os_error(libc::ESTALE))
}

#[cfg(target_os = "linux")]
fn link_text(link: &File) -> io::Result<Vec<u8>> {
    let mut text = vec![0_u8; libc::PATH_MAX as usize];
    // SAFETY: `link` stays open for the call, the name is NUL-terminated, and `text` is writable for its length.
    let read = unsafe {
        libc::readlinkat(
            link.as_raw_fd(),
            c"".as_ptr(),
            text.as_mut_ptr().cast(),
            text.len(),
        )
    };
    let read = usize::try_from(read).map_err(|_| io::Error::last_os_error())?;
    if read >= text.len() {
        return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    }
    text.truncate(read);
    Ok(text)
}

#[cfg(target_os = "linux")]
fn confined(dir: &File, name: &CStr, flags: libc::c_int, resolve: u64) -> io::Result<File> {
    confined_with(
        dir,
        name,
        flags,
        resolve,
        |number, fd, name, how, size, fifth, sixth| {
            // SAFETY: The borrowed directory, pathname and open parameters outlive the callback.
            let opened = unsafe { libc::syscall(number, fd, name, how, size, fifth, sixth) };
            if opened == -1 {
                return Err(io::Error::last_os_error());
            }
            let fd = libc::c_int::try_from(opened).map_err(io::Error::other)?;
            // SAFETY: Successful `openat2` transfers ownership of the new descriptor.
            Ok(unsafe { File::from_raw_fd(fd) })
        },
    )
}

#[cfg(target_os = "linux")]
type Word = libc::c_long;

#[cfg(target_os = "linux")]
pub(super) fn confined_with(
    dir: &File,
    name: &CStr,
    flags: libc::c_int,
    resolve: u64,
    call: impl FnOnce(Word, Word, Word, Word, Word, Word, Word) -> io::Result<File>,
) -> io::Result<File> {
    const { assert!(size_of::<usize>() <= size_of::<Word>()) };
    // SAFETY: All fields of `open_how` are integers, for which zero is valid.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = u64::from((flags | libc::O_CLOEXEC).cast_unsigned());
    how.resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS | resolve;
    call(
        libc::SYS_openat2,
        Word::from(dir.as_raw_fd()),
        name.as_ptr() as usize as Word,
        (&raw const how) as usize as Word,
        size_of::<libc::open_how>() as Word,
        0,
        0,
    )
    .map_err(|error| {
        let reason = match error.raw_os_error() {
            Some(libc::ENOSYS) => "confined lookup requires openat2 (Linux 5.6 or later)",
            Some(libc::EPERM) => "confined lookup with openat2 was denied",
            _ => return error,
        };
        io::Error::new(error.kind(), format!("{reason}: {error}"))
    })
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
