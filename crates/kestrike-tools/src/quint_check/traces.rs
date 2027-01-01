//! Committed replay traces bind to the declaration [`Dispatch::replay_traces`] gives a replay case.
//! Binding reads each distinct declared model once and digests those bytes, then reads each declared
//! trace once and parses those bytes. Each read opens its file once, refuses a symbolic link at the
//! final path component and returns at most `LIMIT` bytes. The caller supplies trace and source
//! directories it trusts as part of the checkout.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::dispatch::{DETECT_WITNESS_REPLAY, Family, no_room};
use super::{Case, CaseFields, Command, Dispatch, Expected, Refusal};
use crate::fixtures::close;
use crate::json::{self, Integer, Object, Value};
use crate::ownership;
use crate::paths;
use crate::python;
use crate::text::Text;

#[cfg(test)]
#[path = "traces_tests.rs"]
mod tests;

const ENDING: &str = ".itf.json";

/// A reader refuses a trace or model text of more than `LIMIT` bytes.
/// A reader holds its text in memory, and the limit bounds that memory.
/// Each committed trace and model holds at most `LIMIT / 100` bytes.
pub(crate) const LIMIT: u64 = 64 << 20;

/// A model file that a trace pins beside its model: the file's name under `quint/`, and the member of the trace's
/// record that holds the SHA-256 of the whole file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub file: &'static str,
    pub member: &'static str,
}

/// `metadata` holds `steps`, `recipe` or both, so [`Trace::steps`] always has a count.
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    name: String,
    model: String,
    sources: &'static [Source],
    metadata: Object,
    steps: Integer,
    /// The leading steps the replay drives and compares.
    driven: Integer,
}

impl Trace {
    /// The count of steps is the integer `steps` where `metadata` holds it, else the length of `recipe`. The
    /// replay drives all of them unless [`Trace::driven`] says otherwise.
    ///
    /// # Errors
    ///
    /// `Trace::new` returns a `Refusal` if `steps` is present but not an integer (a float or a boolean
    /// included) or below 0, or if `steps` is absent and `recipe` is missing or has no length.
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
        if steps < Integer::from(0u64) {
            return Err(Refusal(format!(
                "{name}: declared steps must not be negative"
            )));
        }
        Ok(Self {
            name,
            model: model.into(),
            sources: &[],
            metadata,
            driven: steps.clone(),
            steps,
        })
    }

    /// Each member of the trace's record that holds a digest, with the pinned file and whether the digest is of the
    /// whole file.
    fn pins(&self) -> impl Iterator<Item = (&str, (&str, bool))> {
        let model = ("model_sha256", (&*self.model, !self.sources.is_empty()));
        let sources = self.sources.iter();
        std::iter::once(model).chain(sources.map(|source| (source.member, (source.file, true))))
    }

    /// The replay drives and compares the first `leading` steps alone, which may be all of them, and its report
    /// counts those.
    ///
    /// # Errors
    ///
    /// A `Refusal` names a trace that holds fewer steps than `leading`.
    pub fn driven(mut self, leading: usize) -> Result<Self, Refusal> {
        self.driven = Integer::from(leading);
        if self.driven > self.steps {
            return Err(Refusal(format!(
                "{}: a replay drives {} steps of a trace of {}",
                self.name, self.driven, self.steps
            )));
        }
        Ok(self)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn sources(&self) -> &'static [Source] {
        self.sources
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

    /// Has each trace pin each of `sources` beside its model. Such a trace pins its model by the whole file as well, and
    /// every other trace by the file's first module.
    pub(super) fn beside(mut self, sources: &'static [Source]) -> Self {
        for trace in &mut self.traces {
            trace.sources = sources;
        }
        self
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
    /// [`Dispatch::replay_traces`] and [`Dispatch::replay_steps`] return `Ok(None)` for its replays,
    /// except a replay named [`DETECT_WITNESS_REPLAY`].
    None,
    /// [`Dispatch::replay_traces`], [`Dispatch::replay_steps`] and [`Dispatch::inputs`] refuse its
    /// replays, except a replay named [`DETECT_WITNESS_REPLAY`] where the table registers `detect` as
    /// `Bound`.
    Pending,
    /// The function gives a replay case its declaration, which [`Dispatch::inputs`] verifies before the
    /// family reads its input texts. The family `detect` alone binds a replay named
    /// [`DETECT_WITNESS_REPLAY`].
    Bound(fn(&Case) -> Result<Declaration, Refusal>),
}

impl Dispatch {
    /// `family` must own `case`.
    pub(super) fn binding(&self, family: &Family, case: &Case) -> Traces {
        if case.fields().name != DETECT_WITNESS_REPLAY {
            return family.binds_traces;
        }
        match self.registered("detect").map(|detect| detect.binds_traces) {
            Some(bound @ Traces::Bound(_)) => bound,
            _ => Traces::Pending,
        }
    }

    /// For non-replay cases, `replay_traces` returns `Ok(None)` before family lookup. A replay named
    /// [`DETECT_WITNESS_REPLAY`] takes its declaration from the `Bound` function of the family
    /// registered as `detect`, whatever family owns the case.
    ///
    /// # Errors
    ///
    /// `replay_traces` propagates refusals from `family_checks` and the `Bound` function. A replay named
    /// [`DETECT_WITNESS_REPLAY`] requires committed traces unless the table registers `detect` as
    /// `Traces::Bound`. Other replays require committed traces when their family is `Traces::Pending`. A replay that
    /// binds committed traces gives the refusal of `unaltered` where it carries a setting, a mutation, a recipe or extra
    /// text, declares a violation, a depth or a lasso, or names an invariant, a temporal property or a step, unless it
    /// is a control by [`differing`], which names a trace of the declaration.
    pub fn replay_traces(&self, case: &Case) -> Result<Option<Declaration>, Refusal> {
        let f = case.fields();
        if f.command != Command::Replay {
            return Ok(None);
        }
        let family = self.family_checks(case)?;
        match self.binding(family, case) {
            Traces::None => Ok(None),
            Traces::Pending => Err(Refusal(format!(
                "{}: the {} replay requires committed traces",
                f.name, f.family
            ))),
            Traces::Bound(declare) => {
                unaltered(case)?;
                let declared = declare(case)?;
                if let Some(named) = differing(case)
                    && !declared.traces.iter().any(|trace| trace.name == named)
                {
                    return Err(Refusal(format!(
                        "{}: a regeneration's control names the trace {named}, which its replay does not declare",
                        f.name
                    )));
                }
                Ok(Some(declared))
            }
        }
    }

    /// `replay_steps` returns the count of steps the replay drives of each trace of the family's model, in
    /// declaration order, which the judge holds the replay's report to, and `Ok(None)` wherever
    /// [`Dispatch::replay_traces`] returns `Ok(None)`. That model is `joins.qnt` for the family `join` and
    /// `<family>.qnt` for every other.
    ///
    /// # Errors
    ///
    /// `replay_steps` propagates refusals from [`Dispatch::replay_traces`].
    pub fn replay_steps(&self, case: &Case) -> Result<Option<Vec<Integer>>, Refusal> {
        let model = match case.fields().family.as_str() {
            "join" => format!("{}.qnt", super::join::MODEL),
            family => format!("{family}.qnt"),
        };
        Ok(self.replay_traces(case)?.map(|declared| {
            declared
                .traces
                .iter()
                .filter(|t| t.model == model)
                .map(|t| t.driven.clone())
                .collect()
        }))
    }
}

/// What the test of a replay says behind a trace's name and `: ` where the trace it made again is not the committed
/// file. The tests of the `kestrike` crate hold the same words.
const DIFFERS: &str = ": the committed trace differs from the model's";

/// The trace that `case` names where it is the control of a regeneration: a replay that declares one replacement in its
/// model's text, of a text by another, and, as the violated property, the words by which its test reports the first trace
/// that differs from its committed file. `None` for every other case, one that carries or declares anything beside those
/// among them, and for a case of the name [`DETECT_WITNESS_REPLAY`], whose traces another family declares. Its family
/// is `capture`, whose replay stages the model with the replacement made: the replay of another family may stage its
/// model as it stands or under another name, as that of `join` does, and the runner then has no changed model to give.
pub(super) fn differing(case: &Case) -> Option<&str> {
    let f = case.fields();
    let plain = CaseFields {
        command: Command::Replay,
        family: super::capture::FAMILY_NAME.into(),
        expected: Expected::Violation,
        invariant: f.invariant.clone(),
        mutations: f.mutations.clone(),
        ..CaseFields::new(f.name.as_str())
    };
    let named = f.invariant.as_deref()?.strip_suffix(DIFFERS)?;
    let replaced = matches!(&f.mutations[..], [(old, new)] if old != new);
    (*f == plain && replaced && f.name != DETECT_WITNESS_REPLAY).then_some(named)
}

/// Refuses a replay of committed traces that carries a setting, a mutation, a recipe or extra text, that declares a
/// violation, a depth or a lasso, or that names an invariant, a temporal property or a step. Its test reads the
/// checkout's model and the declared recipes and would apply none of the first four, and its verdict is the agreement
/// of every trace, which shows none of the next three and checks no property or step. A setting is refused first, with
/// the sentence of `Dispatch::inputs`. A control by [`differing`] passes: the runner gives its replacement to the Quint
/// that the replay starts, and its verdict is the one failure it declares.
fn unaltered(replay: &Case) -> Result<(), Refusal> {
    if differing(replay).is_some() {
        return Ok(());
    }
    let f = replay.fields();
    if !f.settings.entries().is_empty() {
        return Err(Refusal(format!("{}: a replay applies no settings", f.name)));
    }
    if !(f.mutations.is_empty() && f.recipe.is_empty() && f.extra.is_empty()) {
        return Err(Refusal(format!(
            "{}: a replay of committed traces applies no mutation, recipe or extra text",
            f.name
        )));
    }
    if declares_more_than_agreement(replay) {
        return Err(Refusal(format!(
            "{}: a replay of committed traces shows no violation, depth or lasso",
            f.name
        )));
    }
    if names_a_property_or_step(replay) {
        return Err(Refusal(format!(
            "{}: a replay of committed traces checks no invariant, temporal property or step",
            f.name
        )));
    }
    Ok(())
}

pub(super) fn names_a_property_or_step(case: &Case) -> bool {
    let f = case.fields();
    f.invariant.is_some() || f.temporal.is_some() || f.step.is_some()
}

/// Holds where `case` declares an outcome that an agreement of traces does not show: a violation, a depth or a lasso.
pub(super) fn declares_more_than_agreement(case: &Case) -> bool {
    let f = case.fields();
    f.expected != Expected::Ok || f.depth.is_some() || f.lasso
}

/// `verify_fixtures` binds the traces in `directory` to `declared`, reading each model under `source` and
/// each trace's `#meta[key]` object. An empty `directory` lists the current directory. A trace binds when
/// each declared member other than `model_sha256` equals, by Python's `==`, the recorded member of that
/// name, an absent recorded member reading as null; when the recorded `model_sha256` equals the SHA-256
/// of the model byte prefix ending at the exclusive offset returned by `forms::opening_end`, or of the whole model
/// for a trace that pins sources beside it; when each source's recorded member equals the SHA-256 of the whole
/// source; and when the length of `states` is the declared steps plus one. `verify_fixtures` accepts additional recorded members.
///
/// # Errors
///
/// `verify_fixtures` returns the first refusal. A repeated name in `declared` gives `<name>: declared
/// twice`. When the directory's `.itf.json` names, with that suffix stripped, differ byte for byte from
/// the declared name set, it gives `<the directory's last component>: fixture names differ from the
/// declaration`; a path that holds a NUL byte, a missing path, a non-directory, a status error `ENOTDIR`,
/// `EBADF` or `ELOOP` and a denied scan give an empty listing. For every other status or scan error,
/// `verify_fixtures` reports the directory path and the system's error text. After the names match,
/// `verify_fixtures` reads each distinct model and source in first-declaration order. If such a read fails,
/// `verify_fixtures` reports the model's path under `source` before it reads any trace. It then checks
/// each trace in declaration order: a failed read, nesting past `json::MAX_DEPTH` and a reservation the
/// JSON reader cannot make name the trace's path; a trace that is no UTF-8 or JSON, or lacks the object,
/// `#meta` object, key object or `states` length the binding reads, gives `<name>: fixture is
/// malformed: <reason>`; a differing member or digest gives `<name>: fixture model, recipe or bounds
/// drifted`; and a wrong length of `states` gives `<name>: fixture stopped before its final action`.
/// A reservation that the read of a model or of a trace, or the JSON reader over a trace, is refused
/// leaves the thread's note through [`no_room`] beside its refusal: such a read says nothing of
/// the file. The read leaves it behind its file's close, and only where that close succeeds.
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
    for (_, (file, _)) in declared.iter().flat_map(Trace::pins) {
        if let Entry::Vacant(unread) = digests.entry(file) {
            let whole = read(&super::forms::pure_joined(source, file))?;
            let first = &whole[..super::forms::opening_end(&whole)];
            unread.insert([first, &whole].map(python::hexdigest));
        }
    }
    for trace in declared {
        check(directory, key, trace, &digests)?;
    }
    Ok(())
}

pub(crate) fn first_module(source: &Path, model: &str) -> Result<Vec<u8>, Refusal> {
    let mut bytes = read(&super::forms::pure_joined(source, model))?;
    bytes.truncate(super::forms::opening_end(&bytes));
    Ok(bytes)
}

fn unique(traces: &[Trace]) -> Result<BTreeSet<&str>, Refusal> {
    let mut seen = BTreeSet::new();
    if let Some(trace) = traces.iter().find(|t| !seen.insert(t.name.as_str())) {
        return Err(Refusal(format!("{}: declared twice", trace.name)));
    }
    Ok(seen)
}

/// `digests` holds, for each file of the trace's [`pins`](Trace::pins), the digest of its first module and that of the
/// whole file.
fn check(
    directory: &Path,
    key: &str,
    trace: &Trace,
    digests: &BTreeMap<&str, [String; 2]>,
) -> Result<(), Refusal> {
    let name = &trace.name;
    let path = directory.join(format!("{name}{ENDING}"));
    let bytes = read(&path)?;
    let malformed = |reason: &str| Refusal(format!("{name}: fixture is malformed: {reason}"));
    let text = std::str::from_utf8(&bytes).map_err(|e| malformed(&e.to_string()))?;
    let data = match json::try_parse_unique(text) {
        Ok(Ok(data)) => data,
        Ok(Err(json::UniqueError::Syntax(e))) if e.reason() == json::DEPTH_REASON => {
            return Err(Refusal(format!("{}: {e}", path.display())));
        }
        Ok(Err(e)) => return Err(malformed(&e.to_string())),
        Err(unfit) => {
            no_room();
            return Err(Refusal(format!("{}: {unfit}", path.display())));
        }
    };
    let (recorded, states) = parts(&data, key).map_err(malformed)?;
    let member = |field: &str| recorded.get(field).unwrap_or(&Value::Null);
    let stale = |(field, (file, whole)): (&str, (&str, bool))| {
        let digest = Value::String(Text::from(digests[file][usize::from(whole)].as_str()));
        !python::equal(member(field), &digest)
    };
    let drifted = trace.pins().any(stale)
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
    let Value::Array(states) = states else {
        return Err("states is no array");
    };
    if !states.iter().all(|state| matches!(state, Value::Object(_))) {
        return Err("a state is no object");
    }
    Ok((recorded, states.len()))
}

/// `listed` lists `.` for an empty `directory`.
fn listed(directory: &Path) -> Result<Vec<OsString>, Refusal> {
    let directory = spelled(directory);
    let status = ownership::status(directory)
        .map(|found| found.map(|info| info.is_dir()))
        .map_err(ownership::PathError::into_error);
    classified(directory, status, || scanned(directory))
}

fn spelled(directory: &Path) -> &Path {
    if directory.as_os_str().is_empty() {
        Path::new(".")
    } else {
        directory
    }
}

/// `status` is `Ok(Some(is_dir))` for an entry and `Ok(None)` for an entry `ownership::status` reads as
/// absent; `classified` calls `scan` only when `status` is `Ok(Some(true))`.
fn classified(
    directory: &Path,
    status: io::Result<Option<bool>>,
    scan: impl FnOnce() -> io::Result<Vec<OsString>>,
) -> Result<Vec<OsString>, Refusal> {
    let failed = |e: io::Error| Refusal(format!("{}: {}", directory.display(), reason(&e)));
    match status {
        Ok(Some(true)) => {}
        Ok(_) => return Ok(Vec::new()),
        Err(e) => return Err(failed(e)),
    }
    scan().map_err(failed)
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

#[cfg(test)]
thread_local! {
    /// While `OPENED` holds `Some`, `read` appends the path before each open attempt, including attempts
    /// that fail.
    static OPENED: std::cell::RefCell<Option<Vec<std::path::PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

/// `read` returns the bytes of the regular file at `path`, with the sentences of `gameday::read_file`
/// for an unsynced read, `<path>: the path holds a NUL byte` when `path` contains a NUL byte, and
/// `<path>: <reason>` for a failed close. The one open uses `O_NOFOLLOW | O_NONBLOCK`,
/// so a link at the last component fails the open and a named pipe opens at once and is refused as no
/// regular file. The type and the size come from the opened file, and the read asks for one byte past
/// the size to tell a file that grew. A failed close replaces every other outcome.
pub(super) fn read(path: &Path) -> Result<Vec<u8>, Refusal> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(Refusal(format!(
            "{}: the path holds a NUL byte",
            path.display()
        )));
    }
    #[cfg(test)]
    OPENED.with_borrow_mut(|opened| {
        if let Some(opened) = opened {
            opened.push(path.to_path_buf());
        }
    });
    let file = open_for_read(path).map_err(|e| unread(path, &e))?;
    let outcome = whole(&file, path);
    closed(outcome, close(file), path)
}

/// What [`whole`] and [`sized`] return in the bytes' place: the refusal of the read, with the
/// reservation that the allocator refused apart from every other, since it alone says nothing of
/// the file.
#[derive(Debug, PartialEq)]
pub(super) enum Unfilled {
    /// The refusal of the reservation of the file's size and one byte.
    NoRoom(Refusal),
    /// Every other refusal of the read.
    Refused(Refusal),
}

impl From<Refusal> for Unfilled {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

/// `closed` returns the read's `outcome` behind a `close` that succeeded, and the refusal of a
/// failed close in every outcome's place. Behind a close that succeeded it leaves the thread's
/// note through [`no_room`] for a refused reservation, beside that refusal. A failed close
/// leaves none: the refusal it returns is the close's, and the note would mark it as a read that
/// found no room.
fn closed(
    outcome: Result<Vec<u8>, Unfilled>,
    close: io::Result<()>,
    path: &Path,
) -> Result<Vec<u8>, Refusal> {
    if let Err(e) = close {
        return Err(Refusal(format!("{}: {}", path.display(), reason(&e))));
    }
    outcome.map_err(|unfilled| match unfilled {
        Unfilled::NoRoom(refusal) => {
            no_room();
            refusal
        }
        Unfilled::Refused(refusal) => refusal,
    })
}

pub(super) fn open_for_read(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

pub(super) fn whole(file: &File, path: &Path) -> Result<Vec<u8>, Unfilled> {
    let size = bounded(file, path)?;
    sized(file, size, path)
}

/// The size of `file`, which is a regular file of at most [`LIMIT`] bytes.
pub(super) fn bounded(file: &File, path: &Path) -> Result<u64, Refusal> {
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
    Ok(size)
}

/// `sized` attempts to reserve `size.saturating_add(1)` bytes and reads at most that many from `reader`;
/// a read past `size` gives the refusal of a file that grew. A refused reservation is
/// [`Unfilled::NoRoom`], for which [`closed`] leaves the thread's note.
fn sized(reader: impl Read, size: u64, path: &Path) -> Result<Vec<u8>, Unfilled> {
    let wanted = size.saturating_add(1);
    let mut bytes = Vec::new();
    usize::try_from(wanted)
        .ok()
        .and_then(|wanted| bytes.try_reserve_exact(wanted).ok())
        .ok_or_else(|| {
            Unfilled::NoRoom(Refusal(format!(
                "{}: {wanted} more bytes do not fit in memory",
                path.display()
            )))
        })?;
    reader
        .take(wanted)
        .read_to_end(&mut bytes)
        .map_err(|e| unread(path, &e))?;
    if u64::try_from(bytes.len()).is_ok_and(|read| read > size) {
        let grown = format!("{} grew while it was read", path.display());
        return Err(Refusal(grown).into());
    }
    if u64::try_from(bytes.len()).is_ok_and(|read| read < size) {
        let shrunk = format!("{} shrank while it was read", path.display());
        return Err(Refusal(shrunk).into());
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
