//! Committed replay traces bind to the declaration their family gives a replay case. Binding reads each
//! distinct declared model once and digests those bytes, then reads each declared trace once and parses
//! those bytes. Each read opens its file once, refuses a symbolic link at the final path component and
//! takes at most `LIMIT` bytes. The caller supplies trace and source directories it trusts as part of
//! the checkout.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::{Case, Command, Dispatch, Refusal};
use crate::fixtures::close;
use crate::json::{self, Integer, Object, Value};
use crate::paths;
use crate::python;
use crate::text::Text;

#[cfg(test)]
#[path = "traces_tests.rs"]
mod tests;

const ENDING: &str = ".itf.json";

/// The largest trace or model [`read`] takes, in bytes.
const LIMIT: u64 = 64 << 20;

/// `metadata` holds `steps`, `recipe` or both, so [`Trace::steps`] always has a count.
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    name: String,
    model: String,
    metadata: Object,
    steps: Integer,
}

impl Trace {
    /// The count of steps is the integer `steps` where `metadata` holds it, else the length of `recipe`.
    ///
    /// # Errors
    ///
    /// `Trace::new` returns a `Refusal` if `steps` is present but not an integer, or if `steps` is absent
    /// and `recipe` is missing or has no length.
    pub fn new(
        name: impl Into<String>,
        model: impl Into<String>,
        metadata: Object,
    ) -> Result<Self, Refusal> {
        let name = name.into();
        let steps = match (metadata.get("steps"), metadata.get("recipe")) {
            (Some(Value::Integer(steps)), _) => steps.clone(),
            (Some(_), _) => {
                return Err(Refusal(format!(
                    "{name}: declared steps must be an integer"
                )));
            }
            (None, Some(recipe)) => match python::len(recipe) {
                Some(len) => Integer::from(len),
                None => return Err(Refusal(format!("{name}: a declared recipe needs a length"))),
            },
            (None, None) => {
                return Err(Refusal(format!(
                    "{name}: a declaration gives steps or a recipe"
                )));
            }
        };
        Ok(Self {
            name,
            model: model.into(),
            metadata,
            steps,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn metadata(&self) -> &Object {
        &self.metadata
    }

    pub fn steps(&self) -> &Integer {
        &self.steps
    }
}

/// The traces of a replay: their directory under the repository's top, their `#meta` key and each trace
/// once by name, in declaration order.
#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    directory: String,
    key: String,
    traces: Vec<Trace>,
}

impl Declaration {
    /// # Errors
    ///
    /// A `Refusal` names the first trace name that `traces` repeats.
    pub fn new(
        directory: impl Into<String>,
        key: impl Into<String>,
        traces: Vec<Trace>,
    ) -> Result<Self, Refusal> {
        unique(&traces)?;
        Ok(Self {
            directory: directory.into(),
            key: key.into(),
            traces,
        })
    }

    pub fn directory(&self) -> &str {
        &self.directory
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn traces(&self) -> &[Trace] {
        &self.traces
    }
}

/// The `Bound` function takes the case because one family's replays can name distinct directories.
#[derive(Clone, Copy, Debug)]
pub enum Traces {
    /// [`Dispatch::replay_traces`] and [`Dispatch::replay_steps`] return `Ok(None)` for its replays.
    None,
    /// [`Dispatch::replay_traces`], [`Dispatch::replay_steps`] and [`Dispatch::inputs`] refuse its
    /// replays.
    Pending,
    /// The function gives a replay case its declaration, which [`Dispatch::inputs`] verifies before the
    /// family reads its input texts.
    Bound(fn(&Case) -> Result<Declaration, Refusal>),
}

impl Dispatch {
    /// For non-replay cases, `replay_traces` returns `Ok(None)` before family lookup.
    ///
    /// # Errors
    ///
    /// `replay_traces` propagates refusals from `family_checks` and the `Bound` function, and refuses a
    /// `Traces::Pending` family.
    pub fn replay_traces(&self, case: &Case) -> Result<Option<Declaration>, Refusal> {
        let f = case.fields();
        if f.command != Command::Replay {
            return Ok(None);
        }
        match self.family_checks(case)?.binds_traces {
            Traces::None => Ok(None),
            Traces::Pending => Err(Refusal(format!(
                "{}: the {} replay requires committed traces",
                f.name, f.family
            ))),
            Traces::Bound(declare) => declare(case).map(Some),
        }
    }

    /// `replay_steps` returns step counts for traces matching `<family>.qnt`, in declaration order.
    ///
    /// # Errors
    ///
    /// `replay_steps` propagates refusals from [`Dispatch::replay_traces`].
    pub fn replay_steps(&self, case: &Case) -> Result<Option<Vec<Integer>>, Refusal> {
        let model = format!("{}.qnt", case.fields().family);
        Ok(self.replay_traces(case)?.map(|declared| {
            declared
                .traces
                .iter()
                .filter(|t| t.model == model)
                .map(|t| t.steps.clone())
                .collect()
        }))
    }
}

/// `verify_fixtures` binds the traces in `directory` to `declared`, reading each model under `source` and
/// each trace's `#meta[key]` object.
///
/// # Errors
///
/// `verify_fixtures` returns the first refusal. A repeated name in `declared` gives `<name>: declared
/// twice`. When the directory's `.itf.json` names, with that suffix stripped, differ from the declared
/// name set, it gives `<the directory's last component>: fixture names differ from the declaration`; a
/// missing path, a non-directory, a link loop or a denied scan gives an empty listing, and other listing
/// failures name the directory's path. After the names match, `verify_fixtures` reads each distinct model
/// in the order the declaration first names it, then checks each trace in declaration order: a failed
/// read, nesting past `json::MAX_DEPTH` and a reservation the JSON reader cannot make name the trace's
/// path, and the other refusals are `<name>: fixture is malformed: <reason>`, `<name>: fixture model,
/// recipe or bounds drifted` and `<name>: fixture stopped before its final action`.
pub fn verify_fixtures(
    directory: &Path,
    source: &Path,
    key: &str,
    declared: &[Trace],
) -> Result<(), Refusal> {
    let names = unique(declared)?;
    let found = listed(directory)?;
    let same = found.len() == names.len()
        && found
            .iter()
            .all(|stem| stem.to_str().is_some_and(|stem| names.contains(stem)));
    if !same {
        return Err(Refusal(format!(
            "{}: fixture names differ from the declaration",
            paths::name(&directory.to_string_lossy())
        )));
    }
    let mut digests = BTreeMap::new();
    for trace in declared {
        if !digests.contains_key(trace.model.as_str()) {
            let bytes = read(&source.join(&trace.model))?;
            digests.insert(trace.model.as_str(), python::hexdigest(&bytes));
        }
    }
    for trace in declared {
        check(directory, key, trace, &digests[trace.model.as_str()])?;
    }
    Ok(())
}

fn unique(traces: &[Trace]) -> Result<BTreeSet<&str>, Refusal> {
    let mut seen = BTreeSet::new();
    if let Some(trace) = traces.iter().find(|t| !seen.insert(t.name.as_str())) {
        return Err(Refusal(format!("{}: declared twice", trace.name)));
    }
    Ok(seen)
}

fn check(directory: &Path, key: &str, trace: &Trace, digest: &str) -> Result<(), Refusal> {
    let name = &trace.name;
    let path = directory.join(format!("{name}{ENDING}"));
    let bytes = read(&path)?;
    let malformed = |reason: &str| Refusal(format!("{name}: fixture is malformed: {reason}"));
    let text = std::str::from_utf8(&bytes).map_err(|e| malformed(&e.to_string()))?;
    let data = match json::try_parse(text) {
        Ok(Ok(data)) => data,
        Ok(Err(e)) if e.reason() == json::DEPTH_REASON => {
            return Err(Refusal(format!("{}: {e}", path.display())));
        }
        Ok(Err(e)) => return Err(malformed(&e.to_string())),
        Err(unfit) => return Err(Refusal(format!("{}: {unfit}", path.display()))),
    };
    let (recorded, states) = parts(&data, key).map_err(malformed)?;
    let digest = Value::String(Text::from(digest));
    let member = |field: &str| recorded.get(field).unwrap_or(&Value::Null);
    let drifted = !python::equal(member("model_sha256"), &digest)
        || trace.metadata.iter().any(|(field, value)| {
            *field != "model_sha256"
                && !python::equal(recorded.get_text(field).unwrap_or(&Value::Null), value)
        });
    if drifted {
        return Err(Refusal(format!(
            "{name}: fixture model, recipe or bounds drifted"
        )));
    }
    if Integer::from(states).minus_one().as_ref() != Some(&trace.steps) {
        return Err(Refusal(format!(
            "{name}: fixture stopped before its final action"
        )));
    }
    Ok(())
}

fn parts<'d>(data: &'d Value, key: &str) -> Result<(&'d Object, usize), &'static str> {
    let Value::Object(data) = data else {
        return Err("the trace is no object");
    };
    let Some(Value::Object(meta)) = data.get("#meta") else {
        return Err("the trace holds no #meta object");
    };
    let Some(Value::Object(recorded)) = meta.get(key) else {
        return Err("#meta holds no object under the key");
    };
    let states = data.get("states").ok_or("the trace holds no states")?;
    let states = python::len(states).ok_or("the states have no length")?;
    Ok((recorded, states))
}

fn listed(directory: &Path) -> Result<Vec<OsString>, Refusal> {
    let failed = |e: io::Error| Refusal(format!("{}: {e}", directory.display()));
    match fs::metadata(directory) {
        Ok(info) if info.is_dir() => {}
        Ok(_) => return Ok(Vec::new()),
        Err(e) if unlisted(&e) => return Ok(Vec::new()),
        Err(e) => return Err(failed(e)),
    }
    match scanned(directory) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(Vec::new()),
        scan => scan.map_err(failed),
    }
}

/// `listed` returns an empty listing when `unlisted` matches a status error: `InvalidInput` (including a
/// NUL in the path), `ENOENT`, `ENOTDIR`, `EBADF` and `ELOOP`.
fn unlisted(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::InvalidInput
        || matches!(
            e.raw_os_error(),
            Some(libc::ENOENT | libc::ENOTDIR | libc::EBADF | libc::ELOOP)
        )
}

fn scanned(directory: &Path) -> io::Result<Vec<OsString>> {
    let mut stems = Vec::new();
    for entry in fs::read_dir(directory)? {
        let name = entry?.file_name();
        if let Some(stem) = name.as_bytes().strip_suffix(ENDING.as_bytes()) {
            stems.push(OsStr::from_bytes(stem).to_owned());
        }
    }
    Ok(stems)
}

/// `read` returns the bytes of the regular file at `path`. The one open uses `O_NOFOLLOW | O_NONBLOCK`,
/// so a link at the last component fails the open and a named pipe opens at once and is refused as no
/// regular file. The type and the size come from the opened file, and the read asks for one byte past
/// the size to tell a file that grew. A failed close replaces every other outcome.
fn read(path: &Path) -> Result<Vec<u8>, Refusal> {
    #[cfg(test)]
    tests::OPENED.with_borrow_mut(|opened| opened.push(path.to_path_buf()));
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(Refusal(format!(
            "{}: the path holds a NUL byte",
            path.display()
        )));
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| unread(path, &e))?;
    let outcome = whole(&file, path);
    match close(file) {
        Ok(()) => outcome,
        Err(e) => Err(Refusal(format!("{}: {}", path.display(), reason(&e)))),
    }
}

fn whole(file: &File, path: &Path) -> Result<Vec<u8>, Refusal> {
    let info = file.metadata().map_err(|e| unread(path, &e))?;
    if !info.is_file() {
        return Err(Refusal(format!("{} is no regular file", path.display())));
    }
    let size = info.len();
    if size > LIMIT {
        return Err(Refusal(format!(
            "{} holds more than {LIMIT} bytes",
            path.display()
        )));
    }
    let mut bytes = Vec::new();
    file.take(size.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| unread(path, &e))?;
    if u64::try_from(bytes.len()).is_ok_and(|read| read > size) {
        return Err(Refusal(format!(
            "{} grew while it was read",
            path.display()
        )));
    }
    Ok(bytes)
}

fn unread(path: &Path, e: &io::Error) -> Refusal {
    Refusal(format!("{} cannot be read: {}", path.display(), reason(e)))
}

fn reason(e: &io::Error) -> String {
    let shown = e.to_string();
    match e.raw_os_error() {
        Some(code) => shown
            .strip_suffix(&format!(" (os error {code})"))
            .map_or_else(|| shown.clone(), str::to_owned),
        None => shown,
    }
}
