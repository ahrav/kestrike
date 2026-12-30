//! [`write`] reads a writer's command line and writes its traces as the module comment of `fixtures` states.
//!
//! The output is all or nothing for each trace up to the first failure: the traces before it are complete.
//! A failure after the trace's path is cleared and before Quint writes leaves no entry there. Once Quint has
//! written, the path holds Quint's raw trace until the whole rewrite is renamed over it, so a failure of the
//! state count, the `#meta` rules or the rewrite leaves Quint's bytes there. A directory or an entry the
//! writer cannot remove at a trace's path ends the run before Quint starts, and the entry stays.

use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, IntoRawFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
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
    /// The time one `quint run` may take; `None` lets each run take as long as it takes. A pooled
    /// writer's `--timeout` replaces this default, and the rules below follow the limit in
    /// effect. At the limit a serial writer sends SIGKILL to its direct child. On Linux a pooled
    /// writer with a limit records SIGINT, SIGTERM and SIGHUP, and each of its jobs leads a
    /// process group of its own: at the limit, or at a recorded signal, the writer sends that
    /// group SIGTERM and then SIGKILL and reaps its leader within ten seconds. With no limit a
    /// pooled writer's jobs stay in its process group and it keeps the three signals'
    /// dispositions.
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
    /// fields and `model_sha256`. The `quint run` call uses Quint's default trace count. For a trace without
    /// [`Trace::declared`], the writer returns `<name>: recipe stopped before its final action` when the
    /// trace's state count differs from the count the recipe requires.
    Recipe,
    RecipeWithTraceCount,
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
            Self::Record | Self::Recipe | Self::RecipeWithTraceCount | Self::Kept { .. } => {
                Stdio::inherit()
            }
        }
    }
}

/// The keys of the writer's record that [`Trace::new`] refuses in `meta`.
const RECORD: [&str; 4] = ["model_sha256", "seed", "steps", "recipe"];

pub struct Trace {
    name: String,
    pub(super) seed: u64,
    pub(super) steps: usize,
    declared: Option<usize>,
    recipe: Option<Vec<String>>,
    step: Option<&'static str>,
    /// What Quint checks in every state of the run, and `safety` where it is `None`.
    invariant: Option<String>,
    case: String,
    pub(super) meta: Vec<(&'static str, Value)>,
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
        let recipe = recipe.filter(|recipe| !recipe.is_empty());
        let steps = recipe.map_or(steps, <[_]>::len);
        let case = case(steps, recipe);
        let recipe =
            recipe.map(|actions| actions.iter().map(|&action| action.to_owned()).collect());
        Self::from_parts(name, seed, steps, recipe, case, meta)
    }

    pub fn directed(
        name: String,
        seed: u64,
        recipe: Vec<String>,
        case: String,
        meta: Vec<(&'static str, Value)>,
    ) -> Self {
        assert!(!recipe.is_empty(), "a directed trace needs a recipe");
        Self::from_parts(name, seed, recipe.len(), Some(recipe), case, meta)
    }

    fn from_parts(
        name: String,
        seed: u64,
        steps: usize,
        recipe: Option<Vec<String>>,
        case: String,
        meta: Vec<(&'static str, Value)>,
    ) -> Self {
        assert!(
            !matches!(name.as_str(), "" | "." | "..") && !name.contains(['/', '{', '}', '\0']),
            "a trace's name is one path component without a template: {name:?}"
        );
        for (key, _) in &meta {
            own(key);
        }
        Self {
            name,
            seed,
            steps,
            declared: None,
            recipe,
            step: None,
            invariant: None,
            case,
            meta,
            closing: Vec::new(),
            unreadable: false,
        }
    }

    /// `max_steps` bounds the run; `steps` specifies the trace length.
    /// Under the styles `Format`, `FormatRecord`, `Record` and `Recipe`, a declared trace with a state count
    /// other than `steps + 1` reads `<name>: the trace holds <held> steps, not the <steps> declared`, and
    /// `read_trace` reports a UTF-8 decoding or JSON parsing failure of a declared trace as
    /// `<name>: the trace quint wrote is not JSON: <error>`.
    /// Under `Kept` and `RecipeWithTraceCount`, a declared trace keeps `<name>: recipe stopped before its
    /// final action` and `<name>: Quint wrote no readable trace: <error>`.
    /// Under every style, a trace that parses as a JSON value other than an object is reported by its file's path.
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

    /// A seeded trace can name an action that runs its prefix before the model's free steps.
    pub fn seeded_step(mut self, step: &'static str) -> Self {
        assert!(
            self.recipe.is_none(),
            "a directed trace takes its step from the recipe"
        );
        self.step = Some(step);
        self
    }

    pub fn recipe(&self) -> Option<&[String]> {
        self.recipe.as_deref()
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub fn stepping(mut self, step: &'static str) -> Self {
        self.step = Some(step);
        self
    }

    /// Has Quint check `invariant`, a name or an expression over the case text, in the place of `safety`.
    pub fn holding(mut self, invariant: String) -> Self {
        self.invariant = Some(invariant);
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

fn written(model: &Model, top: &Path, options: &Options, traces: &[Trace], rewrite: Rewrite) -> u8 {
    let outcome = paths::resolve(Path::new(&options.output))
        .map_err(|error| format!("--output: {error}"))
        .and_then(|output| generate(model, top, &options.quint, &output, traces, rewrite));
    match outcome {
        Ok(()) => 0,
        Err(message) => fail(model.tool, &message, 1),
    }
}

pub(super) fn options<T>(tool: &str, parsed: crate::args::Parsed<T>) -> Result<T, u8> {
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

pub(super) fn fail(tool: &str, message: &str, code: u8) -> u8 {
    report(&format!("{tool}: {message}\n"), code)
}

/// `report` returns `code` once `text` is written to standard error, and 120 when the write fails.
pub(super) fn report(text: &str, code: u8) -> u8 {
    match catch_file_size_signal().and_then(|()| emit(io::stderr().as_fd(), text)) {
        Ok(()) => code,
        Err(_) => 120,
    }
}

pub(super) fn at<E: fmt::Display>(path: &Path) -> impl FnOnce(E) -> String + '_ {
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
    let source = model_path(top, model);
    let bytes = read_model(&source, &mut close)?;
    let digest = crate::python::hexdigest(&bytes);
    // Every copy holds the model's bytes unchanged. A model that is not UTF-8 fails at the first trace, once
    // its directory exists.
    let copy = io::read_to_string(bytes.as_slice());
    for trace in traces {
        if matches!(
            model.style,
            Style::Recipe | Style::RecipeWithTraceCount | Style::Kept { .. }
        ) && trace.recipe.is_none()
        {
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
        write_inputs(model, trace, &directory, text, &mut close)?;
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
        checked_style_length(model.style, trace, count)?;
        rewrite(&mut data, trace).map_err(at(&file))?;
        let count = data
            .get("states")
            .and_then(python::len)
            .ok_or_else(|| format!("{}: the rewritten 'states' has no length", file.display()))?;
        checked_style_length(model.style, trace, count)?;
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
            Style::Record | Style::Recipe | Style::RecipeWithTraceCount => {}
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
        let text = json::dump(&Value::Object(data));
        if !u64::try_from(text.len()).is_ok_and(|held| held <= LIMIT) {
            return Err(format!(
                "{}: the rewritten trace holds more than {LIMIT} bytes",
                file.display()
            ));
        }
        let staged = directory.join(format!("{leaf}.new"));
        replace(&file, &staged, mode, &text)?;
    }
    Ok(())
}

pub(super) fn model_path(top: &Path, model: &Model) -> PathBuf {
    top.join("quint").join(format!("{}.qnt", model.name))
}

/// `read_model` follows the open and read rules of [`bounded`] and prefixes errors with `source.display()`.
pub(super) fn read_model(
    source: &Path,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Vec<u8>, String> {
    bounded(source, close)
        .map(|(bytes, _)| bytes)
        .map_err(at(source))
}

/// `laid` writes `bytes` to a new file at `path`.
pub(super) fn laid(
    path: &Path,
    bytes: &[u8],
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<()> {
    fits(bytes.len())?;
    let mut new = File::create_new(path)?;
    let written = new.write_all(bytes);
    written.and(close(new))
}

pub(super) fn write_inputs(
    model: &Model,
    trace: &Trace,
    dir: &Path,
    text: &str,
    mut close: impl FnMut(File) -> io::Result<()>,
) -> Result<(), String> {
    for (path, text) in [
        (dir.join(format!("{}.qnt", model.name)), text),
        (dir.join("case.qnt"), &trace.case),
    ] {
        laid(&path, text.as_bytes(), &mut close).map_err(at(&path))?;
    }
    Ok(())
}

fn checked_style_length(style: Style, trace: &Trace, count: usize) -> Result<(), String> {
    if trace.steps.checked_add(1) != Some(count)
        && (matches!(style, Style::Kept { .. })
            || style == Style::RecipeWithTraceCount
            || style == Style::Recipe && trace.declared.is_none())
    {
        return Err(format!(
            "{}: recipe stopped before its final action",
            trace.name
        ));
    }
    check_length(trace, count)
}

pub(super) fn check_length(trace: &Trace, count: usize) -> Result<(), String> {
    if trace.steps.checked_add(1) == Some(count) {
        return Ok(());
    }
    Err(match trace.declared {
        None => format!("{}: the trace stopped before its final action", trace.name),
        Some(_) => format!(
            "{}: the trace holds {} steps, not the {} declared",
            trace.name,
            count
                .checked_sub(1)
                .map_or_else(|| "-1".into(), |held| held.to_string()),
            trace.steps
        ),
    })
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
        Style::Recipe | Style::RecipeWithTraceCount | Style::Kept { .. } => {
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

pub(super) fn actions(recipe: &[String]) -> Value {
    Value::Array(
        recipe
            .iter()
            .map(|action| Value::String(action.as_str().into()))
            .collect(),
    )
}

/// `arguments` returns the `quint run` vector for `trace`, which writes the trace to `out`.
pub(crate) fn arguments(model: &Model, trace: &Trace, out: &Path) -> Vec<OsString> {
    arguments_with_frame(model, trace, out, None, None)
}

pub(super) fn arguments_with_frame(
    model: &Model,
    trace: &Trace,
    out: &Path,
    main: Option<&str>,
    init: Option<&str>,
) -> Vec<OsString> {
    let default_main = match model.style {
        Style::Kept { main, .. } => main.to_owned(),
        _ => format!("{}Case", model.name),
    };
    let seed = format!("{:#x}", trace.seed);
    let steps = trace.declared.unwrap_or(trace.steps).to_string();
    let step = if trace.recipe().is_some() {
        Some("recipe")
    } else {
        trace
            .step
            .or((model.style == Style::Record).then_some("step"))
    };
    let head = ["run", "case.qnt", "--main", main.unwrap_or(&default_main)];
    let tail = [
        "--backend",
        "typescript",
        "--mbt",
        "--invariant",
        trace.invariant.as_deref().unwrap_or("safety"),
        "--seed",
        &seed,
        "--max-samples",
        "1",
    ];
    let count: &[&str] = match model.style {
        Style::Recipe => &[],
        Style::Format
        | Style::Record
        | Style::FormatRecord
        | Style::RecipeWithTraceCount
        | Style::Kept { .. } => &["--n-traces", "1"],
    };
    let mut args: Vec<OsString> = head
        .into_iter()
        .chain(init.into_iter().flat_map(|name| ["--init", name]))
        .chain(step.into_iter().flat_map(|name| ["--step", name]))
        .chain(tail)
        .chain(["--max-steps", &steps])
        .chain(count.iter().copied())
        .chain(["--out-itf"])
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
#[cfg(target_os = "linux")]
pub(crate) fn drained(
    mut opened: File,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let read = opened.read_to_end(&mut bytes);
    let closed = close(opened);
    read.and(closed).map(|()| bytes)
}

/// `LIMIT` bounds each model and trace the writer reads. `quint_check::traces` reads under the same 64 MiB limit.
/// `write.rs` defines `LIMIT` locally to keep its `crate::` dependencies within `CHAOS_FILES`. `the_writers_bound_is_the_judges_bound` checks that `LIMIT` equals `quint_check::FIXTURE_LIMIT`.
pub(super) const LIMIT: u64 = 64 << 20;

/// `bounded` returns the bytes and low nine permission bits from a single open of `file`, taking the bits from pre-read metadata.
/// `O_NONBLOCK` lets a FIFO open for reading without waiting for a writer; on Linux it also makes the open fail at once with `EWOULDBLOCK` where another process holds a write lease on `file`.
/// `O_NOFOLLOW` makes the open fail if the final path component is a symbolic link, with `ELOOP` on Linux.
/// `O_NOCTTY` preserves the process's controlling-terminal status when `file` names a terminal.
/// After opening the file and reading its status, `bounded` returns `InvalidInput` for a nonregular file or `FileTooLarge` for a regular file whose reported size exceeds [`LIMIT`]. Both checks precede reading file contents.
/// `bounded` uses [`sized`] to require the byte count to match the file's pre-read size.
/// Each successful open triggers one `close` call, even after a metadata or read error. `bounded` returns that error if `close` also fails.
fn bounded(file: &Path, close: impl FnOnce(File) -> io::Result<()>) -> io::Result<(Vec<u8>, u32)> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
        .open(file)?;
    let read = opened.metadata().and_then(|status| {
        if !status.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the entry is no regular file",
            ));
        }
        if status.len() > LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!("the file holds more than {LIMIT} bytes"),
            ));
        }
        let bytes = sized(&opened, status.len())?;
        Ok((bytes, status.permissions().mode() & 0o777))
    });
    let closed = close(opened);
    read.and_then(|read| closed.map(|()| read))
}

/// `sized` probes for an extra byte to distinguish an exact match from a `size`-byte prefix of a longer stream.
/// Like `quint_check::dispatch::read_sized`, `sized` returns `FileTooLarge` for reads longer than `size` and `UnexpectedEof` for shorter reads. `sized` returns `OutOfMemory` if reserving `size.saturating_add(1)` bytes fails, and returns a read error as it is.
pub(super) fn sized(reader: impl Read, size: u64) -> io::Result<Vec<u8>> {
    let wanted = size.saturating_add(1);
    let mut bytes = Vec::new();
    usize::try_from(wanted)
        .ok()
        .and_then(|room| bytes.try_reserve_exact(room).ok())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::OutOfMemory,
                format!("{wanted} bytes do not fit in memory"),
            )
        })?;
    reader.take(wanted).read_to_end(&mut bytes)?;
    match u64::try_from(bytes.len()).map_or(Ordering::Greater, |read| read.cmp(&size)) {
        Ordering::Equal => Ok(bytes),
        Ordering::Greater => Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "the file grew while it was read",
        )),
        Ordering::Less => Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the file shrank while it was read",
        )),
    }
}

/// `read_trace` returns the trace at `file` with the permission bits (`0o777`) of the file it read.
/// `read_trace` parses the trace only from a regular file of at most [`LIMIT`] bytes whose byte count matches its pre-read size.
/// [`bounded`] opens a FIFO in nonblocking mode and returns `InvalidInput` if the open succeeds.
/// A symbolic link at `file` fails the open with `ELOOP` on Linux, and an absent path fails it with `ENOENT`.
/// `read_trace` prefixes I/O errors with `trace.name` for `Style::RecipeWithTraceCount`, `Style::Kept { .. }`, or `trace.unreadable`; otherwise it prefixes them with `file.display()`.
pub(crate) fn read_trace(
    file: &Path,
    trace: &Trace,
    style: Style,
    close: &mut impl FnMut(File) -> io::Result<()>,
) -> Result<(Object, u32), String> {
    let named_refusal = matches!(style, Style::RecipeWithTraceCount | Style::Kept { .. });
    let unreadable = |error: &dyn fmt::Display| {
        if named_refusal {
            format!("{}: Quint wrote no readable trace: {error}", trace.name)
        } else if trace.unreadable {
            format!("{}: the trace is unreadable: {error}", trace.name)
        } else {
            format!("{}: {error}", file.display())
        }
    };
    let io_failure = |error| {
        if style == Style::RecipeWithTraceCount {
            unreadable(&at(file)(error))
        } else {
            unreadable(&error)
        }
    };
    let (bytes, mode) = bounded(file, close).map_err(io_failure)?;
    let parsed = match String::from_utf8(bytes) {
        Ok(text) => json::try_parse(&text)
            .map_err(|_| {
                format!(
                    "{}: the parsed trace does not fit in memory",
                    file.display()
                )
            })?
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    match parsed {
        Ok(Value::Object(data)) => Ok((data, mode)),
        Ok(_) => Err(format!(
            "{}: the trace is a JSON value other than an object",
            file.display()
        )),
        Err(error) if named_refusal || trace.declared.is_none() => Err(unreadable(&error)),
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
    stage(staged, mode, text)?;
    fs::rename(staged, file)
        .map_err(at(file))
        .map_err(|line| remove_staged(staged, line))
}

pub(super) fn stage(staged: &Path, mode: u32, text: &str) -> Result<(), String> {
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
    prepared
        .and(closed)
        .map_err(at(staged))
        .map_err(|line| remove_staged(staged, line))
}

fn remove_staged(staged: &Path, line: String) -> String {
    match fs::remove_file(staged) {
        Ok(()) => line,
        Err(removal) => format!("{line}; removing {} failed: {removal}", staged.display()),
    }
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
