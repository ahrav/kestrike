//! [`write`] reads a writer's command line and writes its traces as the module comment of `fixtures` states.
//!
//! The output is all or nothing for each trace up to the first failure: the traces before it are complete.
//! A failure after the trace's path is cleared and before Quint writes leaves no entry there. Once Quint has
//! written, the path holds Quint's raw trace until the whole rewrite is renamed over it, so a failure of the
//! state count, the `#meta` rules or the rewrite leaves Quint's bytes there. A directory or an entry the
//! writer cannot remove at a trace's path ends the run before Quint starts, and the entry stays.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, IntoRawFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use super::args::{self, Choice, Flag, Options};
use super::{case, quint};
use crate::args::Parsed;
use crate::json::{self, Integer, Object, Value};
use crate::paths;
use crate::python;
use crate::stream::{catch_file_size_signal, emit};

pub struct Model {
    pub tool: &'static str,
    pub about: &'static str,
    /// The stem of the model's file under `quint/` and the key of the writer's record under `#meta`.
    pub name: &'static str,
    pub style: Style,
    /// The time one `quint run` may take before the writer kills it with SIGKILL; `None` lets each run take
    /// as long as it takes.
    pub limit: Option<Duration>,
}

/// How a writer runs Quint and records each trace under `#meta`. Each variant fixes all of its points
/// together; a writer that differs on one point needs a variant of its own. The seeded step of
/// [`Trace::stepping`] and the fields of [`Trace::closing`] belong to the trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// The writer discards Quint's standard output. For a seeded trace, the writer passes `--step` only when
    /// [`Trace::stepping`] names the step. `#meta` becomes Quint's
    /// `format` followed by the record `model_sha256`, `seed`, `steps`, the trace's own fields and, for a
    /// directed trace, `recipe`. A trace whose `#meta` holds no `format` is refused.
    Format,
    /// Quint's standard output reaches the writer's, and a seeded trace passes `--step` and its step, `step`
    /// by default. `#meta` is
    /// replaced by the record alone: `recipe` (empty for a seeded trace), `seed`, `steps`, the trace's own
    /// fields and `model_sha256`. Quint's own `#meta` is never read; a trace without one gains `#meta` as its
    /// last key.
    Record,
    /// As under [`Style::Format`], the writer discards Quint's standard output and passes `--step` for a
    /// seeded trace only when [`Trace::stepping`] names the step.
    /// `#meta` becomes Quint's `format` followed by the record of [`Style::Record`]: `recipe`
    /// (empty for a seeded trace), `seed`, `steps`, the trace's own fields and `model_sha256`. The writer
    /// refuses a trace whose `#meta` holds no `format`.
    FormatRecord,
    /// The writer refuses a trace without a recipe, before it makes the trace's directory, with `<name>: a
    /// trace of this style follows a recipe`. As under [`Style::Record`], Quint's standard output reaches the
    /// writer's, and the writer replaces `#meta` with the record. The record is `recipe`, the trace's own
    /// fields and `model_sha256`. The `quint run` call uses Quint's default trace count. The writer returns
    /// `<name>: recipe stopped before its final action` when the trace's state count differs from the count
    /// the recipe requires.
    Recipe,
    /// Runs a recipe in `main` and keeps Quint's output. Adds the recipe record at `key` in Quint's
    /// `#meta` object. A missing or non-object `#meta` is refused.
    Kept {
        key: &'static str,
        main: &'static str,
    },
}

impl Style {
    fn stdout(self) -> Stdio {
        match self {
            Self::Format | Self::FormatRecord => Stdio::null(),
            Self::Record | Self::Recipe | Self::Kept { .. } => Stdio::inherit(),
        }
    }
}

/// The keys of the writer's record that [`Trace::new`] refuses in `meta`.
const RECORD: [&str; 4] = ["model_sha256", "seed", "steps", "recipe"];

pub struct Trace {
    name: String,
    seed: u64,
    steps: usize,
    declared: Option<usize>,
    recipe: Option<Vec<String>>,
    case: String,
    meta: Vec<(&'static str, Value)>,
    step: Option<&'static str>,
    closing: Vec<(&'static str, Value)>,
    unreadable: bool,
}

impl Trace {
    /// A recipe with at least one action makes a directed trace of one step per action; `None` or an empty
    /// recipe makes a seeded trace of `steps` steps. `case` receives the step count and the recipe and returns
    /// the text of `case.qnt`.
    ///
    /// `name` names the trace directory `<output>/<name>/`, the trace `<output>/<name>.itf.json` and Quint's
    /// `--out-itf ../<name>.itf.json`, so it is one path component that Quint expands nothing in.
    ///
    /// # Panics
    ///
    /// `Trace::new` panics if `name` is empty, `.` or `..`, or holds `/`, `{`, `}` or a NUL byte, and if
    /// `meta` contains one of the keys `model_sha256`, `seed`, `steps` and `recipe`.
    pub fn new(
        name: String,
        seed: u64,
        recipe: Option<&[&str]>,
        steps: usize,
        case: impl FnOnce(usize, Option<&[&str]>) -> String,
        meta: Vec<(&'static str, Value)>,
    ) -> Self {
        assert!(
            !matches!(name.as_str(), "" | "." | "..") && !name.contains(['/', '{', '}', '\0']),
            "a trace's name is one path component without a template: {name:?}"
        );
        let recipe = recipe.filter(|recipe| !recipe.is_empty());
        let steps = recipe.map_or(steps, <[_]>::len);
        for (key, _) in &meta {
            own(key);
        }
        Self {
            case: case(steps, recipe),
            name,
            seed,
            steps,
            declared: None,
            recipe: recipe.map(|recipe| recipe.iter().map(|&action| action.to_owned()).collect()),
            meta,
            step: None,
            closing: Vec::new(),
            unreadable: false,
        }
    }

    /// `max_steps` bounds the run; `steps` specifies the trace length.
    ///
    /// # Panics
    ///
    /// `declared` panics if `max_steps` is below `steps`.
    pub fn declared(mut self, max_steps: usize) -> Self {
        assert!(
            max_steps >= self.steps,
            "a run's bound is below its trace's steps"
        );
        self.declared = Some(max_steps);
        self
    }

    pub fn recipe(&self) -> Option<&[String]> {
        self.recipe.as_deref()
    }

    pub fn stepping(mut self, step: &'static str) -> Self {
        self.step = Some(step);
        self
    }

    /// The writer's record ends with these fields. Repeated `closing` calls preserve field order within and
    /// across calls.
    ///
    /// # Panics
    ///
    /// `closing` panics if `fields` contains one of the keys that [`Trace::new`] refuses in `meta`, or a key
    /// that `meta`, an earlier `closing` call or an earlier entry of `fields` holds.
    pub fn closing(mut self, fields: Vec<(&'static str, Value)>) -> Self {
        for (at, (key, _)) in fields.iter().enumerate() {
            own(key);
            let held = self.meta.iter().chain(&self.closing);
            let taken = held.chain(&fields[..at]).any(|(k, _)| k == key);
            assert!(!taken, "the writer's record holds {key} once");
        }
        self.closing.extend(fields);
        self
    }

    pub fn unreadable(mut self) -> Self {
        self.unreadable = true;
        self
    }
}

fn own(key: &str) {
    assert!(
        !RECORD.contains(&key),
        "the writer's record sets {key} itself"
    );
}

/// The traces of a model whose `case.qnt` sets `BOUND` alone: each recipe under `recipe_seed`, then a seeded
/// trace of `steps` steps for each named seed, in the given orders.
pub fn traces(
    model: &Model,
    recipes: &[(&str, &'static [&'static str])],
    recipe_seed: u64,
    seeds: &[(&str, u64)],
    steps: usize,
) -> Vec<Trace> {
    let case = |steps, recipe: Option<&[&str]>| case::bounded(model.name, steps, recipe);
    let directed = recipes
        .iter()
        .map(|&(name, recipe)| (name, recipe_seed, Some(recipe)));
    let seeded = seeds.iter().map(|&(name, seed)| (name, seed, None));
    directed
        .chain(seeded)
        .map(|(name, seed, recipe)| {
            Trace::new(name.to_owned(), seed, recipe, steps, case, Vec::new())
        })
        .collect()
}

/// The hook a writer runs on the parsed trace after the state count check.
pub type Rewrite = fn(&mut Object, &Trace) -> Result<(), String>;

pub fn keep(_: &mut Object, _: &Trace) -> Result<(), String> {
    Ok(())
}

/// The caller reserves all waits that could reap a Quint child for this function, including waits
/// in other threads and signal handlers. Keep SIGCHLD at its default disposition or a non-reaping
/// handler with `SA_NOCLDWAIT` clear throughout the run.
pub fn write(
    model: &Model,
    top: &Path,
    args: &[OsString],
    traces: &[Trace],
    rewrite: Rewrite,
) -> u8 {
    match options(model.tool, args::parse(model.tool, model.about, args)) {
        Ok(options) => written(model, top, &options, traces, rewrite),
        Err(code) => code,
    }
}

/// When `args::parse_chosen` returns `Parsed::Run`, `write_chosen` calls `build(chosen)` exactly once and
/// writes its traces as [`write`] does.
pub fn write_chosen(
    tool: &'static str,
    about: &str,
    choice: &Choice,
    top: &Path,
    args: &[OsString],
    build: impl FnOnce(&'static str) -> (Model, Vec<Trace>),
    rewrite: Rewrite,
) -> u8 {
    match options(tool, args::parse_chosen(tool, about, choice, args)) {
        Ok((options, chosen)) => {
            let (model, traces) = build(chosen);
            written(&model, top, &options, &traces, rewrite)
        }
        Err(code) => code,
    }
}

/// `write_flagged` reads the command line with `flag`, builds the traces from whether the flag appeared and
/// writes them as [`write`] does.
pub fn write_flagged(
    model: &Model,
    flag: &Flag,
    top: &Path,
    args: &[OsString],
    traces: impl FnOnce(bool) -> Vec<Trace>,
    rewrite: Rewrite,
) -> u8 {
    match options(
        model.tool,
        args::parse_flagged(model.tool, model.about, flag, args),
    ) {
        Ok((options, set)) => written(model, top, &options, &traces(set), rewrite),
        Err(code) => code,
    }
}

fn options<T>(tool: &str, parsed: crate::args::Parsed<T>) -> Result<T, u8> {
    match parsed {
        Parsed::Run(options) => Ok(options),
        Parsed::Help(text) => Err(
            match catch_file_size_signal().and_then(|()| emit(io::stdout().as_fd(), &text)) {
                Ok(()) => 0,
                Err(error) => fail(tool, &format!("standard output: {error}"), 120),
            },
        ),
        Parsed::Refused { code, text } => Err(report(&text, code)),
    }
}

fn written(model: &Model, top: &Path, options: &Options, traces: &[Trace], rewrite: Rewrite) -> u8 {
    let outcome = paths::resolve(Path::new(&options.output))
        .map_err(|error| format!("--output: {error}"))
        .and_then(|output| generate(model, top, &options.quint, &output, traces, rewrite));
    match outcome {
        Ok(()) => 0,
        Err(message) => fail(model.tool, &message, 1),
    }
}

fn fail(tool: &str, message: &str, code: u8) -> u8 {
    report(&format!("{tool}: {message}\n"), code)
}

/// `report` returns `code` once `text` is written to standard error, and 120 when the write fails.
fn report(text: &str, code: u8) -> u8 {
    match catch_file_size_signal().and_then(|()| emit(io::stderr().as_fd(), text)) {
        Ok(()) => code,
        Err(_) => 120,
    }
}

fn at<E: fmt::Display>(path: &Path) -> impl FnOnce(E) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
}

pub(crate) fn generate(
    model: &Model,
    top: &Path,
    quint: &OsStr,
    output: &Path,
    traces: &[Trace],
    rewrite: Rewrite,
) -> Result<(), String> {
    generate_closing(model, top, quint, output, traces, rewrite, close)
}

pub(crate) fn generate_closing(
    model: &Model,
    top: &Path,
    quint: &OsStr,
    output: &Path,
    traces: &[Trace],
    rewrite: Rewrite,
    mut close: impl FnMut(File) -> io::Result<()>,
) -> Result<(), String> {
    let source = top.join("quint").join(format!("{}.qnt", model.name));
    let bytes = File::open(&source)
        .and_then(|opened| drained(opened, &mut close))
        .map_err(at(&source))?;
    let digest = crate::python::hexdigest(&bytes);
    // Every copy holds the model's bytes unchanged. A model that is not UTF-8 fails at the first trace, once
    // its directory exists.
    let copy = io::read_to_string(bytes.as_slice());
    for trace in traces {
        if matches!(model.style, Style::Recipe | Style::Kept { .. }) && trace.recipe.is_none() {
            return Err(format!(
                "{}: a trace of this style follows a recipe",
                trace.name
            ));
        }
        let leaf = format!("{}.itf.json", trace.name);
        let file = output.join(&leaf);
        let directory = output.join(&trace.name);
        create(&directory).map_err(at(&directory))?;
        let text = copy.as_deref().map_err(at(&source))?;
        for (name, text) in [
            (format!("{}.qnt", model.name), text),
            ("case.qnt".to_owned(), &trace.case),
        ] {
            let path = directory.join(name);
            fits(text.len())
                .and_then(|()| File::create(&path))
                .and_then(|mut new| {
                    let written = new.write_all(text.as_bytes());
                    let closed = close(new);
                    written.and(closed)
                })
                .map_err(at(&path))?;
        }
        clear(&file).map_err(at(&file))?;
        let args = arguments(model, trace, &Path::new("..").join(&leaf));
        quint::run(
            quint,
            &args,
            &directory,
            || model.style.stdout(),
            model.limit,
        )
        .map_err(|failure| format!("{}: {failure}", trace.name))?;
        let (mut data, mode) = read_trace(&file, trace, model.style, &mut close)?;
        let states = data
            .get("states")
            .ok_or_else(|| format!("{}: the trace has no key 'states'", file.display()))?;
        let count = python::len(states)
            .ok_or_else(|| format!("{}: 'states' has no length", file.display()))?;
        if trace.steps.checked_add(1) != Some(count) {
            let stopped = match model.style {
                Style::Recipe | Style::Kept { .. } => "recipe",
                Style::Format | Style::Record | Style::FormatRecord => "the trace",
            };
            return Err(match (model.style, trace.declared) {
                (Style::Kept { .. }, _) | (_, None) => {
                    format!("{}: {stopped} stopped before its final action", trace.name)
                }
                (_, Some(_)) => format!(
                    "{}: the trace holds {} steps, not the {} declared",
                    trace.name,
                    count
                        .checked_sub(1)
                        .map_or_else(|| "-1".into(), |held| held.to_string()),
                    trace.steps
                ),
            });
        }
        rewrite(&mut data, trace).map_err(at(&file))?;
        // Quint's other `#meta` fields record the time of the run, so the written trace replaces them with
        // the writer's record, which depends on the model and the trace alone.
        let mut meta = Object::new();
        let mut key = model.name;
        match model.style {
            Style::Format | Style::FormatRecord => {
                let format = match data.get("#meta") {
                    Some(Value::Object(meta)) => meta.get("format").cloned(),
                    _ => None,
                }
                .ok_or_else(|| {
                    format!(
                        "{}: the trace has no '#meta' record with a 'format'",
                        file.display()
                    )
                })?;
                meta.insert("format", format);
            }
            Style::Record | Style::Recipe => {}
            Style::Kept { key: kept, .. } => {
                let Some(Value::Object(quint)) = data.get("#meta") else {
                    return Err(format!(
                        "{}: the trace has no '#meta' object",
                        file.display()
                    ));
                };
                meta = quint.clone();
                key = kept;
            }
        }
        meta.insert(key, Value::Object(record(model.style, &digest, trace)));
        data.insert("#meta", Value::Object(meta));
        let staged = directory.join(format!("{leaf}.new"));
        replace(&file, &staged, mode, &json::dump(&Value::Object(data)))?;
    }
    Ok(())
}

fn record(style: Style, digest: &str, trace: &Trace) -> Object {
    let mut record = Object::new();
    match style {
        Style::Format => {
            record.insert("model_sha256", Value::String(digest.into()));
            fields(&mut record, trace);
            if let Some(recipe) = trace.recipe() {
                record.insert("recipe", actions(recipe));
            }
        }
        Style::Record | Style::FormatRecord => {
            record.insert("recipe", actions(trace.recipe().unwrap_or_default()));
            fields(&mut record, trace);
            record.insert("model_sha256", Value::String(digest.into()));
        }
        Style::Recipe | Style::Kept { .. } => {
            record.insert("recipe", actions(trace.recipe().unwrap_or_default()));
            given(&mut record, trace);
            record.insert("model_sha256", Value::String(digest.into()));
        }
    }
    for (key, value) in &trace.closing {
        record.insert(*key, value.clone());
    }
    record
}

/// `fields` inserts `seed`, `steps` and the trace's own fields, in that order.
fn fields(record: &mut Object, trace: &Trace) {
    record.insert("seed", Value::String(format!("{:#x}", trace.seed).into()));
    record.insert("steps", Value::Integer(Integer::from(trace.steps)));
    given(record, trace);
}

fn given(record: &mut Object, trace: &Trace) {
    for (key, value) in &trace.meta {
        record.insert(*key, value.clone());
    }
}

fn actions(recipe: &[String]) -> Value {
    Value::Array(
        recipe
            .iter()
            .map(|action| Value::String(action.as_str().into()))
            .collect(),
    )
}

/// `arguments` returns the `quint run` vector for `trace`, which writes the trace to `out`.
pub(crate) fn arguments(model: &Model, trace: &Trace, out: &Path) -> Vec<OsString> {
    let main = match model.style {
        Style::Kept { main, .. } => main.to_owned(),
        _ => format!("{}Case", model.name),
    };
    let seed = format!("{:#x}", trace.seed);
    let steps = trace.declared.unwrap_or(trace.steps).to_string();
    let step: &[&str] = match (&trace.recipe, trace.step, model.style) {
        (Some(_), _, _) => &["--step", "recipe"],
        (None, Some(step), _) => &["--step", step],
        (None, None, Style::Record | Style::Recipe | Style::Kept { .. }) => &["--step", "step"],
        (None, None, Style::Format | Style::FormatRecord) => &[],
    };
    let head = ["run", "case.qnt", "--main", &main];
    let tail = [
        "--backend",
        "typescript",
        "--mbt",
        "--invariant",
        "safety",
        "--seed",
        &seed,
        "--max-samples",
        "1",
    ];
    let count: &[&str] = match model.style {
        Style::Recipe => &[],
        Style::Format | Style::Record | Style::FormatRecord | Style::Kept { .. } => {
            &["--n-traces", "1"]
        }
    };
    let mut args: Vec<OsString> = head
        .iter()
        .chain(step)
        .chain(&tail)
        .chain(&["--max-steps", &steps])
        .chain(count)
        .chain(&["--out-itf"])
        .map(OsString::from)
        .collect();
    args.push(out.as_os_str().to_owned());
    args
}

/// `create` creates missing ancestors and returns an error if `directory` already exists.
fn create(directory: &Path) -> io::Result<()> {
    match fs::create_dir(directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = directory.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::create_dir(directory)
        }
        other => other,
    }
}

/// `clear` removes the entry at `file`, a symbolic link itself and not its target, and succeeds when no
/// entry is there, so the trace read after Quint exits is one this run's Quint wrote. A directory at `file`,
/// or an entry the process cannot remove, returns the system's error (`EISDIR` for a directory on Linux).
fn clear(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `drained` calls `close` even if reading fails and returns the read error if both operations fail.
pub(crate) fn drained(
    mut opened: File,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let read = opened.read_to_end(&mut bytes);
    let closed = close(opened);
    read.and(closed).map(|()| bytes)
}

/// `read_trace` returns the trace at `file` with the permission bits (`0o777`) of the file it read.
pub(crate) fn read_trace(
    file: &Path,
    trace: &Trace,
    style: Style,
    close: &mut impl FnMut(File) -> io::Result<()>,
) -> Result<(Object, u32), String> {
    let unreadable = |error: &dyn fmt::Display| {
        if matches!(style, Style::Kept { .. }) {
            format!("{}: Quint wrote no readable trace: {error}", trace.name)
        } else if trace.unreadable {
            format!("{}: the trace is unreadable: {error}", trace.name)
        } else {
            format!("{}: {error}", file.display())
        }
    };
    let opened = File::open(file).map_err(|error| unreadable(&error))?;
    let mode = match opened.metadata() {
        Ok(status) => status.permissions().mode() & 0o777,
        Err(error) => {
            drop(close(opened));
            return Err(unreadable(&error));
        }
    };
    let bytes = drained(opened, close).map_err(|error| unreadable(&error))?;
    let parsed = String::from_utf8(bytes)
        .map_err(|error| error.to_string())
        .and_then(|text| json::parse(&text).map_err(|error| error.to_string()));
    match parsed {
        Ok(Value::Object(data)) => Ok((data, mode)),
        Ok(_) => Err(format!(
            "{}: the trace is a JSON value other than an object",
            file.display()
        )),
        Err(error) if matches!(style, Style::Kept { .. }) || trace.declared.is_none() => {
            Err(unreadable(&error))
        }
        Err(error) => Err(format!(
            "{}: the trace quint wrote is not JSON: {error}",
            trace.name
        )),
    }
}

/// `replace` creates `staged`, which must be new, writes `text` to it, gives it the permission bits `mode`,
/// syncs and closes it, so a deferred write error such as `ENOSPC` is reported here, and renames it over
/// `file`. While the host stays up, `file` holds either its earlier bytes or the whole `text`; no directory
/// is synced. A `text` longer than the soft `RLIMIT_FSIZE` is refused with `EFBIG` before the write, which leaves
/// `SIGXFSZ` unraised. On a failure after the creation, `replace` removes `staged` and returns one line that
/// names the failed step's path, `staged` or, for the rename, `file`, and the removal's error when the
/// removal fails too.
pub(crate) fn replace(file: &Path, staged: &Path, mode: u32, text: &str) -> Result<(), String> {
    let mut new = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(staged)
        .map_err(at(staged))?;
    let prepared = fits(text.len())
        .and_then(|()| new.write_all(text.as_bytes()))
        .and_then(|()| new.set_permissions(fs::Permissions::from_mode(mode)))
        .and_then(|()| new.sync_all());
    let closed = close(new);
    let written = prepared.and(closed).map_err(at(staged));
    written
        .and_then(|()| fs::rename(staged, file).map_err(at(file)))
        .map_err(|line| match fs::remove_file(staged) {
            Ok(()) => line,
            Err(removal) => format!("{line}; removing {} failed: {removal}", staged.display()),
        })
}

/// `close` closes `file` once and returns the error `close(2)` reports. The descriptor is released even on
/// an error, so it is never closed again.
pub(crate) fn close(file: File) -> io::Result<()> {
    let descriptor = file.into_raw_fd();
    // SAFETY: `into_raw_fd` hands this function the sole ownership of `descriptor`, which is closed here once.
    if unsafe { libc::close(descriptor) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `fits` refuses with `EFBIG` a write of `len` bytes at offset 0 that the soft `RLIMIT_FSIZE` forbids.
pub(crate) fn fits(len: usize) -> io::Result<()> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which refers to a live local.
    if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let ceiling = usize::try_from(limit.rlim_cur).unwrap_or(usize::MAX);
    if limit.rlim_cur == libc::RLIM_INFINITY || len <= ceiling {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(libc::EFBIG))
    }
}
