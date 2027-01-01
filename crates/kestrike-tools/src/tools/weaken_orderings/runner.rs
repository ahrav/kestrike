//! One `run`'s copy of the checkout, its pins and the runs of its tests: each loom test and each GenMC
//! lane call once per plant, judged for each entry that names it.
//!
//! The copy is the tree of the revision the report names, as it stands at the checkout's top: once
//! `git archive` has filled it, each file and link of that tree is compared with the copy by its blob id,
//! and a copy that differs ends the run before any file of it is used. A GenMC case name and a loom test's log name are each one plain
//! file-name component before a path is built from them or a lane starts; that holds the name alone, and
//! the work directory they are joined to is the caller's.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use super::execute::{GENMC_DEADLINE, GENMC_SETUP, LOOM_DEADLINE, Launch, with_defaults};
use super::files::sha256;
use super::halt::Halt;
use super::pins::{
    LIBRARY_TEST_LTO, LIBRARY_TEST_UNITS, LTO, Pins, UNITS, lane_env, overlay, pin, workflow_pins,
};
use crate::environ::set;
use crate::genmc::configuration::{NotTable, projected};
use crate::genmc::correspondence::check_correspondence;
use crate::genmc::evidence::{Roots, check_config};
use crate::genmc::input::listed;
use crate::genmc::refusal::Error;
use crate::genmc::transcription::check_transcription;
use crate::genmc::{check_names, is_case_name, is_file, name_refusal, read_decoded};
use crate::json::{self, Integer, Object, Text, Value};
use crate::orderings::check::{GENMC, Models, OUTSIDE, family_kernel, lookup_name, row_entries};
use crate::orderings::sources::{Reader, Unread, kernel_texts, message_literals, module_file};
use crate::orderings::verdicts::{LOOM_REBUILT, case_exit, genmc_result, loom_result};
use crate::ownership::PathError;
use crate::paths::{Outside, single};
use crate::process::{Environment, Interrupt};
use crate::python::{hexdigest, returncode, truthy};
use crate::red_green::tree::{Malformed, SUBMODULE, named_entries, tree_difference};
use crate::shell::join;
use crate::text::{newlines, text};
use crate::tools::cargo_config::{LIMIT, printed};

/// The run of a test's command, `(exit code, seconds)`, as [`super::execute::execute`] gives it.
pub(super) type Execute = fn(
    &Launch<'_>,
    &[OsString],
    &Path,
    Option<&[(OsString, OsString)]>,
    Duration,
    &Path,
) -> Result<(Option<i32>, f64), Halt>;

/// A test's run under one plant: its report members, and the loom output's text or the GenMC lane's
/// evidence directory.
pub(super) struct Ran {
    members: Object,
    code: Option<i32>,
    exit: Option<Integer>,
    text: String,
    evidence: PathBuf,
    /// Whether the roots of a GenMC case's first passed command check were the first roots of its
    /// evidence directory. It is unset until a command check of the case passes.
    matched: OnceCell<bool>,
}

/// The runs of one plant, by lane and test.
pub(super) type Runs = BTreeMap<(&'static str, Text), Ran>;

/// A recorded read's failure: the refusal of a path outside the checkout, or the kind and the text of
/// any other error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Outside(Outside),
    Other(io::ErrorKind, String),
}

impl Failure {
    /// The failure that records `error`.
    pub(super) fn of(error: io::Error) -> Self {
        match Outside::from_error(error) {
            Ok(outside) => Self::Outside(outside),
            Err(error) => Self::Other(error.kind(), error.to_string()),
        }
    }
}

/// One read of a file: its text with the file's own line endings, the SHA-256 of its bytes, and
/// `exact`, which is true when the text holds no `\r`. A run plants in the text with each line end
/// as `\n` and writes that text back, which restores an exact file byte for byte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Source {
    pub(super) text: String,
    pub(super) digest: String,
    pub(super) exact: bool,
}

impl Source {
    /// The read of a file that holds `bytes`.
    ///
    /// # Errors
    ///
    /// Invalid UTF-8 in `bytes` produces the same error as reading the file as text.
    pub(super) fn of(mut bytes: &[u8]) -> io::Result<Self> {
        let digest = hexdigest(bytes);
        let mut text = String::new();
        bytes.read_to_string(&mut text)?;
        let exact = !text.contains('\r');
        Ok(Self {
            text,
            digest,
            exact,
        })
    }
}

/// `Checked` maps each path the check read to the result of its one read: the file as a [`Source`],
/// or the read's failure.
pub(super) type Checked = BTreeMap<String, Result<Source, Failure>>;

/// `recorded` is the read `checked` holds for `path`.
///
/// # Errors
///
/// `recorded` returns the failure of that read: [`Outside::into_error`] for a path outside the
/// checkout, and for any other failure an error with the recorded kind and text. A path absent from
/// `checked` gives an error that names the path.
pub(super) fn recorded<'c>(checked: &'c Checked, path: &str) -> io::Result<&'c Source> {
    match checked.get(path) {
        Some(Ok(source)) => Ok(source),
        Some(Err(Failure::Outside(outside))) => Err(outside.clone().into_error()),
        Some(Err(Failure::Other(kind, text))) => Err(io::Error::new(*kind, text.clone())),
        None => Err(io::Error::other(format!(
            "the copy's check did not read {path}"
        ))),
    }
}

/// `replaying` is a reader over `checked` alone: for each path it returns the text or the failure
/// that [`recorded`] gives.
pub(super) fn replaying(checked: &Checked) -> impl Fn(&str) -> io::Result<String> + '_ {
    move |path| recorded(checked, path).map(|source| source.text.clone())
}

pub(super) struct Runner<'l> {
    pub(super) work: PathBuf,
    pub(super) copy: PathBuf,
    pub(super) evidence: PathBuf,
    pub(super) revision: String,
    pub(super) pins: Pins,
    pub(super) environ: Vec<(OsString, OsString)>,
    pub(super) launch: &'l Launch<'l>,
    pub(super) execute: Execute,
    /// Each output's serial number keeps its path apart from every other output of the run.
    serial: u64,
    /// The row whose plant the loom build holds: a row's first loom test rebuilds the crate, and its
    /// later tests reuse that build.
    rebuilt: Option<Text>,
    declared: Value,
    kernels: BTreeMap<String, String>,
    /// The model source of each loom test, `None` where a lookup found none: the tests of every `kill`
    /// and `unrun` loom entry of the catalog take the one the copy's check held them to, and any other
    /// test the one its first judgment with a failure looks up, under the plant then in place.
    pub(super) models: RefCell<BTreeMap<Text, Option<(String, String)>>>,
    /// The roots of the first case with roots of each GenMC lane call, by the call's evidence directory.
    /// Every later case of that directory is held to them, whichever entry judges it.
    first: BTreeMap<PathBuf, Roots>,
}

/// `text_of` is `path` as Python's `str` of a path writes it.
pub(super) fn text_of(path: &Path) -> Text {
    Text::from_os(path.as_os_str())
}

/// `os_of` is `text` as an argument, or a failure for a lone surrogate no byte stands behind.
pub(super) fn os_of(text: &Text) -> Result<OsString, Halt> {
    text.to_os()
        .ok_or_else(|| Halt::failed(text!("surrogates not allowed: ", text.repr())))
}

fn status_failed(command: &str, code: i32) -> Halt {
    Halt::failed(format!(
        "Command '{command}' returned non-zero exit status {code}."
    ))
}

/// `waited` waits for each of `children`, polling them and `interrupt` at pauses from 0.5 ms that double
/// up to 20 ms. A recorded signal, or a wait that fails, kills each other child that still runs with
/// SIGKILL and reaps it; the child whose wait failed, whose state is then unknown, gets no signal.
fn waited(children: &mut [Child], interrupt: &Interrupt) -> Result<Vec<ExitStatus>, Halt> {
    let mut statuses: Vec<Option<ExitStatus>> = vec![None; children.len()];
    let mut pause = Duration::from_micros(500);
    loop {
        let mut failed = None;
        for (at, (child, status)) in children.iter_mut().zip(&mut statuses).enumerate() {
            if status.is_none() && failed.is_none() {
                match child.try_wait() {
                    Ok(found) => *status = found,
                    Err(error) => failed = Some((at, Halt::from(error))),
                }
            }
        }
        if failed.is_none() && statuses.iter().all(Option::is_some) {
            return Ok(statuses.into_iter().flatten().collect());
        }
        let ended = match failed {
            Some((at, halt)) => Some((Some(at), halt)),
            None => interrupt
                .check()
                .err()
                .map(|interrupted| (None, interrupted.into())),
        };
        if let Some((unknown, halt)) = ended {
            for (at, (child, status)) in children.iter_mut().zip(&statuses).enumerate() {
                if status.is_none() && Some(at) != unknown {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
            return Err(halt);
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

/// `git` is a Git command in the checkout `top` that reads each object as the repository stores it:
/// `GIT_NO_REPLACE_OBJECTS=1` keeps a `refs/replace` entry from standing in for one, so the revision,
/// the archive and the listing of one run name the same objects.
fn git(top: &Path) -> Command {
    let mut git = Command::new("git");
    git.arg("-C").arg(top).env("GIT_NO_REPLACE_OBJECTS", "1");
    git
}

/// `same_tree` holds the copy at `copy` to the tree of the commit `revision` at the checkout `top`, the
/// tree `git archive` copies from there: it lists that tree with `git ls-tree -r -z` and compares the
/// copy with it as [`tree_difference`] does, each file's bytes and each link's text by blob id with no
/// filter between. `git archive` applies the tree's `export-ignore` and `export-subst` attributes and
/// Git's conversions, so a tracked attribute can leave a path out of the copy or change its bytes.
///
/// A path the tree names as a submodule holds no file of the archive, and the comparison holds it to the
/// empty directory `git archive` writes there. That shows the path was copied; the submodule's commit and
/// contents are in neither the archive nor the comparison.
///
/// # Errors
///
/// A refusal of exit 2 that names the first path, in code point order, at which the copy differs; a
/// recorded signal; a listing that cannot start, exits nonzero or holds a record of another form; or a
/// file of the copy that cannot be read.
fn same_tree(top: &Path, revision: &str, copy: &Path, interrupt: &Interrupt) -> Result<(), Halt> {
    let mut listing = git(top);
    listing.args(["ls-tree", "-r", "-z", revision]);
    with_defaults(&mut listing, Environment::Inherited)?;
    let listed = crate::process::capture(&mut listing, interrupt)??;
    let code = returncode(listed.status);
    if code != 0 {
        return Err(status_failed("git ls-tree -r -z", code));
    }
    let named = named_entries(&listed.stdout).map_err(|Malformed(record)| {
        Halt::failed(format!(
            "git ls-tree gave a record of another form: {}",
            String::from_utf8_lossy(&record)
        ))
    })?;
    let unplaced = named
        .iter()
        .filter(|(_, entry)| entry.mode == SUBMODULE)
        .map(|(path, _)| path)
        .find(|path| {
            let placed = path.to_os().is_some_and(|relative| {
                let at = copy.join(relative);
                fs::symlink_metadata(&at).is_ok_and(|status| status.is_dir())
                    && fs::read_dir(&at).is_ok_and(|mut entries| entries.next().is_none())
            });
            !placed
        });
    let differs = tree_difference(copy, &named).map_err(Halt::failed)?;
    let first = match (unplaced, differs.as_ref()) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (left, right) => left.or(right),
    };
    match first {
        None => Ok(()),
        Some(path) => Err(Halt::stop(
            2,
            text!(
                "the copy is not the tree of ",
                revision,
                ": it differs at ",
                path.repr()
            ),
        )),
    }
}

impl<'l> Runner<'l> {
    /// `new` copies the checkout `top`'s `HEAD` into `work/copy`, with `git archive` piped into
    /// `tar -x`, holds the copy to that commit's tree as [`same_tree`] compares them, and reads the
    /// copy's workflow pins; `environ` is the run's environment.
    ///
    /// # Errors
    ///
    /// A recorded signal, a Git or tar call that fails or exits nonzero, a refusal of exit 2 for a copy
    /// that differs from the commit's tree, or a refusal of the pins.
    pub(super) fn new(
        top: &Path,
        work: &Path,
        environ: Vec<(OsString, OsString)>,
        launch: &'l Launch<'l>,
    ) -> Result<Self, Halt> {
        let interrupt = launch.interrupt;
        let mut parse = git(top);
        parse.args(["rev-parse", "HEAD"]);
        let shown = format!(
            "['git', '-C', {}, 'rev-parse', 'HEAD']",
            text_of(top).repr()
        );
        with_defaults(&mut parse, Environment::Inherited)?;
        let parsed = crate::process::capture(&mut parse, interrupt)??;
        let code = returncode(parsed.status);
        if code != 0 {
            return Err(status_failed(&shown, code));
        }
        let revision = Text::from(
            String::from_utf8(parsed.stdout)
                .map_err(Halt::failed)?
                .as_str(),
        )
        .strip()
        .to_string();
        let copy = work.join("copy");
        let mut archive = git(top);
        archive.args(["archive", &revision]).stdout(Stdio::piped());
        with_defaults(&mut archive, Environment::Inherited)?;
        let mut archiving = archive.spawn()?;
        let mut tar = Command::new("tar");
        tar.arg("-x").arg("-C").arg(&copy);
        if let Some(stream) = archiving.stdout.take() {
            tar.stdin(stream);
        }
        let extracting =
            match with_defaults(&mut tar, Environment::Inherited).and_then(|()| tar.spawn()) {
                Ok(extracting) => extracting,
                Err(error) => {
                    let _ = archiving.kill();
                    let _ = archiving.wait();
                    return Err(error.into());
                }
            };
        // The command holds this process's copy of the pipe's read end; dropping it leaves `tar` the only
        // reader, so `git archive` gets a broken pipe when `tar` ends early.
        drop(tar);
        let mut children = [archiving, extracting];
        let statuses = waited(&mut children, interrupt)?;
        let codes: Vec<i32> = statuses.into_iter().map(returncode).collect();
        if let Some(&code) = codes.iter().find(|&&code| code != 0) {
            return Err(status_failed("git archive | tar -x", code));
        }
        same_tree(top, &revision, &copy, interrupt)?;
        let pins = workflow_pins(&copy)?;
        Ok(Self {
            work: work.to_owned(),
            evidence: work.join("evidence"),
            copy,
            revision,
            pins,
            environ,
            launch,
            execute: super::execute::execute,
            serial: 0,
            rebuilt: None,
            declared: Value::Null,
            kernels: BTreeMap::new(),
            models: RefCell::new(BTreeMap::new()),
            first: BTreeMap::new(),
        })
    }

    /// # Errors
    ///
    /// The read fails, as when the file cannot be read as UTF-8.
    pub(super) fn read(&self, path: &str) -> io::Result<String> {
        read_decoded(&self.copy, path)
    }

    /// `source` reads `path` in the copy once and returns the text [`Runner::read`] gives with the
    /// digest of the bytes read. A path whose last component ends in `.rs` goes through
    /// [`read_decoded`], which refuses an entry that is no regular file and waits on none. Every other
    /// path is read as it stands, a special file included.
    pub(super) fn source(&self, path: &str) -> io::Result<Source> {
        if path.ends_with(".rs") {
            return Source::of(read_decoded(&self.copy, path)?.as_bytes());
        }
        let relative: PathBuf = Path::new(path)
            .components()
            .filter(|component| *component != Component::CurDir)
            .collect();
        Source::of(&fs::read(self.copy.join(relative))?)
    }

    /// `model` is the name and the text of loom test `test`'s model source: the one the run remembers for
    /// `test`, or else the one its first lookup in this run finds, `None` where that lookup finds none.
    /// The lookup searches under the name [`lookup_name`] gives for `test`, and the cache keys each
    /// result, `None` included, by the full name. The name is the model source's path as the lookup
    /// joins it from the declarations it follows, which is the path the compiler records for the file
    /// and a panic in it reports where the compiler builds the module from that file; the lookup
    /// follows module declarations regardless of their `cfg` conditions. The lookup reads each module
    /// file at the path it finds under the copy.
    ///
    /// # Errors
    ///
    /// `model` returns exit 2 when path validation finds a module file outside the copy before reading
    /// it, when the token reader refuses a module file whose declarations the lookup reads, or when a
    /// file the lookup reads, the model source included, holds a lone `\r`. The lookup reads the model
    /// source's tokens only where the test stands in an inline module of it.
    pub(super) fn model(&self, test: &Text) -> Result<Option<(String, String)>, Halt> {
        if let Some(found) = self.models.borrow().get(test) {
            return Ok(found.clone());
        }
        let read = |path: &str| self.read(path);
        let found = match lookup_name(test) {
            Some(name) => module_file(&name, &self.copy, &read).map_err(|unread| match unread {
                Unread::Outside(outside) => Halt::stop(2, text!(OUTSIDE, outside.to_string())),
                Unread::NoRust { .. } => Halt::stop(2, text!(unread.to_string())),
            })?,
            None => None,
        };
        self.models.borrow_mut().insert(test.clone(), found.clone());
        Ok(found)
    }

    /// `remember_models` stores, for each loom test of a `kill` or an `unrun` entry of `catalog`, the
    /// model source `models` holds for the test: the file's name and the text the copy's check
    /// validated the test against. The stored source replaces any model the cache holds for the test.
    /// Each test uses the validated model even if the copy changes after the check.
    ///
    /// # Errors
    ///
    /// `remember_models` returns `KeyError: 'rows'` if `catalog.rows` is missing or has a type other
    /// than array. A non-object row yields `a catalog row is no object`. An error from [`row_entries`]
    /// yields `ValueError: ` followed by the error reason. A test of those entries that `models` lacks
    /// is refused with exit 2 and a sentence that names it.
    pub(super) fn remember_models(&self, catalog: &Value, models: &Models) -> Result<(), Halt> {
        let Some(Value::Array(rows)) = json_path(catalog, &["rows"]) else {
            return Err(Halt::failed("KeyError: 'rows'"));
        };
        for row in rows {
            let Value::Object(row) = row else {
                return Err(Halt::failed("a catalog row is no object"));
            };
            let (entries, wanted) =
                row_entries(row).map_err(|reason| Halt::failed(text!("ValueError: ", reason)))?;
            if wanted == Some("survived") {
                continue;
            }
            for entry in entries {
                if entry.get("lane") != Some(&Value::String(Text::from("loom"))) {
                    continue;
                }
                if let Some(Value::Array(tests)) = entry.get("tests") {
                    for test in tests {
                        let Value::String(test) = test else {
                            continue;
                        };
                        let Some(found) = models.get(test) else {
                            return Err(Halt::stop(
                                2,
                                text!(
                                    "the copy's check held the loom test ",
                                    test.repr(),
                                    " to no model source"
                                ),
                            ));
                        };
                        let mut remembered = self.models.borrow_mut();
                        remembered.insert(test.clone(), Some(found.clone()));
                    }
                }
            }
        }
        Ok(())
    }

    /// The kernel package's directory in the copy.
    fn package(&self) -> Result<PathBuf, Halt> {
        match json_path(&self.declared, &["package"]) {
            Some(Value::String(package)) => Ok(self.copy.join(os_of(package)?)),
            _ => Err(Halt::failed("KeyError: 'package'")),
        }
    }

    /// `prepare` takes the copy's GenMC declaration from `read`, reads the copy's kernel texts for the
    /// names of the kernel files, and validates each declared case name with [`check_names`].
    ///
    /// # Errors
    ///
    /// The declaration or a kernel file cannot be read, or a refusal of exit 2 for a case name of
    /// another shape.
    pub(super) fn prepare(&mut self, read: Reader<'_>) -> Result<(), Halt> {
        let source = read(GENMC)
            .map_err(|error| Halt::failed(PathError::new(&self.copy.join(GENMC), error)))?;
        let path = self.copy.join(GENMC);
        self.declared = json::parse(&source)
            .map_err(|error| Halt::failed(format!("{}: {error}", path.display())))?;
        check_names(&self.declared).map_err(|reason| Halt::stop(2, reason))?;
        self.kernels = kernel_texts(&self.package()?, &self.copy)?;
        Ok(())
    }

    /// `output` names the next output under the evidence directory: its serial number, `label` and
    /// `name`.
    pub(super) fn output(&mut self, label: &str, name: &str) -> PathBuf {
        self.serial += 1;
        self.evidence
            .join(format!("{:03}-{label}-{name}", self.serial))
    }
}

impl Runner<'_> {
    /// `check_configs` stops the run where the merged Cargo configuration that a selected lane builds
    /// under holds an entry that shapes a build, as the GenMC judge reads one: the copy's for both lanes,
    /// the kernel package's for GenMC. A loom selection also stops on a `LOOM_*` environment entry.
    /// Each read records the configuration's projection, [`projected`], as `cargo-config.json` in an
    /// evidence directory of its own. Cargo's standard output reaches the run's memory alone and its
    /// standard error the null device, since either can hold a registry token or a URL with
    /// credentials.
    ///
    /// # Errors
    ///
    /// A refusal of exit 2 for a read that fails, by an error of [`printed`], or an entry that shapes
    /// the build; a recorded signal; a failure for an output or a start that fails.
    pub(super) fn check_configs(&mut self, lanes: &BTreeSet<&str>) -> Result<(), Halt> {
        let mut probes = vec![("copy", self.copy.clone())];
        if lanes.contains("genmc") {
            probes.push(("kernels", self.package()?));
        }
        for (name, directory) in probes {
            let recorded = self.output("config", name);
            fs::create_dir(&recorded)
                .map_err(|error| Halt::failed(PathError::new(&recorded, error)))?;
            let nightly = format!("+{}", pin(&self.pins, "NIGHTLY"));
            let words = [
                "cargo",
                &nightly,
                "-Zunstable-options",
                "config",
                "get",
                "--format",
                "json",
            ];
            let mut command = Command::new(words[0]);
            command
                .args(&words[1..])
                .current_dir(&directory)
                .env_clear()
                .envs(lane_env(&self.environ, &self.work, &self.pins))
                .stdin(Stdio::inherit())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            with_defaults(&mut command, Environment::Cleared)?;
            let child = command.spawn()?;
            let merged = printed(child, LIMIT, self.launch.interrupt)?.map_err(|ended| {
                let shown: Vec<Text> = words.iter().map(|word| Text::from(*word)).collect();
                Halt::stop(
                    2,
                    text!(
                        join(&shown),
                        " in ",
                        text_of(&directory),
                        " ",
                        String::from(ended)
                    ),
                )
            })?;
            let shapes = |refusal: &dyn std::fmt::Display| {
                Halt::stop(
                    2,
                    text!(
                        "the Cargo configuration of ",
                        text_of(&directory),
                        " shapes the build: ",
                        refusal.to_string()
                    ),
                )
            };
            let projection = projected(&merged).map_err(|NotTable(key)| {
                shapes(&format_args!(
                    "the cargo configuration's {key} is a value other than a table"
                ))
            })?;
            let config = recorded.join("cargo-config.json");
            let line = format!(
                "{}\n",
                json::text_sorted(&Value::Object(projection.clone()))
            );
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&config)
                .and_then(|mut record| record.write_all(line.as_bytes()))
                .map_err(|error| Halt::failed(PathError::new(&config, error)))?;
            match check_config(&recorded) {
                Ok(()) => {}
                Err(error @ (Error::Refusal(_) | Error::Value(_) | Error::Type(_))) => {
                    return Err(shapes(&error));
                }
                Err(error) => return Err(Halt::failed(error)),
            }
            if !lanes.contains("loom") {
                continue;
            }
            let loom = loom_entries(&Value::Object(projection));
            if !loom.is_empty() {
                let named: Vec<Text> = loom.iter().map(|entry| text!("env.", entry)).collect();
                return Err(Halt::stop(
                    2,
                    text!(
                        "the Cargo configuration of ",
                        text_of(&directory),
                        " sets ",
                        Text::join(", ", &named)
                    ),
                ));
            }
        }
        Ok(())
    }

    /// `check_declaration` stops the run where the GenMC judge refuses the copy's declaration against the
    /// unweakened copy: a binding whose kernel or production operation drifted, a declared file of a
    /// strength or a binding that names no file under the copy, or a case that disagrees with the litmus
    /// tests it names. A plant then differs from the judged sources in its one site.
    ///
    /// # Errors
    ///
    /// A refusal of exit 2 for the judge's refusal, a failed read or a misshapen declaration; a failure
    /// for nesting past the reader's depth or a binding with no occurrence to read.
    pub(super) fn check_declaration(&self) -> Result<(), Halt> {
        let judged = check_transcription(&self.copy, &self.declared)
            .and_then(|()| check_correspondence(&self.copy, &self.declared));
        match judged {
            Ok(()) => Ok(()),
            Err(
                error @ (Error::Refusal(_)
                | Error::Os(_)
                | Error::Type(_)
                | Error::Key(_)
                | Error::Value(_)),
            ) => Err(Halt::stop(
                2,
                text!(
                    "the copy's GenMC judge refuses its declaration: ",
                    error.to_string()
                ),
            )),
            Err(error) => Err(Halt::failed(error)),
        }
    }
}

/// `loom_entries` is the sorted names of the `env` table of the merged Cargo configuration `parsed` that
/// start `LOOM_`.
pub(crate) fn loom_entries(parsed: &Value) -> Vec<Text> {
    let mut loom: Vec<Text> = match json_path(parsed, &["env"]) {
        Some(Value::Object(env)) => env
            .iter()
            .map(|(entry, _)| entry.clone())
            .filter(|entry| entry.starts_with(&Text::from("LOOM_")))
            .collect(),
        _ => Vec::new(),
    };
    loom.sort();
    loom
}

/// `label_of` is the label of a run's outputs: the row's label under a plant, `baseline` on the
/// unweakened copy.
fn label_of(row: Option<&Text>) -> String {
    row.map_or_else(|| "baseline".to_owned(), ToString::to_string)
}

fn code_value(code: Option<i32>) -> Value {
    code.map_or(Value::Null, |code| {
        let digits = code.unsigned_abs().to_string();
        let integer = Integer::from_digits(code < 0, &digits);
        Value::Integer(integer.expect("an i32's digits spell an integer"))
    })
}

impl Runner<'_> {
    /// `loom` is the result of loom test `test` judged for `failure`, the entry's JSON value, running the
    /// test once per plant into `runs`: on the unweakened copy where `row` is `None`, else under the plant
    /// of the row it labels. A failure Python reads as false names no site. Otherwise the site is the one
    /// message literal of the test's model source, as [`Runner::model`] gives it, that holds a text
    /// failure; a text with a lone surrogate is held by no literal. The test's log is named after the
    /// test, so a test whose log name is no one file-name component is refused before any path is built
    /// from it.
    ///
    /// # Errors
    ///
    /// A refusal of exit 2 for a test whose log name holds a `/` or a NUL byte, before the test starts;
    /// the run of the test halts or its output cannot be read; after the run, a failure Python reads as
    /// true that is no text, where the model source holds a message literal, fails; or the judgment fails.
    pub(super) fn loom(
        &mut self,
        test: &Text,
        failure: &Value,
        row: Option<&Text>,
        runs: &mut Runs,
    ) -> Result<Value, Halt> {
        let key = ("loom", test.clone());
        if !runs.contains_key(&key) {
            let name = test.replace(&Text::from("::"), &Text::from("."));
            let log = format!("loom-{name}.txt");
            if !single(std::ffi::OsStr::new(&log)) {
                return Err(Halt::stop(
                    2,
                    text!(
                        "the loom test ",
                        test.repr(),
                        " names no log of its own: its name holds a / or a NUL byte"
                    ),
                ));
            }
            let output = self.output(&label_of(row), &log);
            let env = lane_env(&self.environ, &self.work, &self.pins);
            let stable = Text::from(format!("+{}", pin(&self.pins, "STABLE")).as_str());
            let words: Vec<Text> = [
                Text::from("cargo"),
                stable,
                Text::from("test"),
                Text::from("-p"),
                Text::from("kestrike"),
                Text::from("--lib"),
                Text::from("--release"),
                test.clone(),
                Text::from("--"),
                Text::from("--exact"),
            ]
            .into();
            let argv = words.iter().map(os_of).collect::<Result<Vec<_>, _>>()?;
            let (code, seconds) = (self.execute)(
                self.launch,
                &argv,
                &self.copy,
                Some(&env),
                LOOM_DEADLINE,
                &output,
            )?;
            let bytes =
                fs::read(&output).map_err(|error| Halt::failed(PathError::new(&output, error)))?;
            let text = newlines(String::from_utf8_lossy(&bytes).into_owned());
            if let Some(row) = row
                && LOOM_REBUILT.is_match(&text)
            {
                self.rebuilt = Some(row.clone());
            }
            let mut members = Object::new();
            members.insert(
                "command",
                Value::String(text!(
                    "RUSTFLAGS=\"--cfg loom\" ",
                    UNITS,
                    "=",
                    LIBRARY_TEST_UNITS,
                    " ",
                    LTO,
                    "=",
                    LIBRARY_TEST_LTO,
                    " ",
                    join(&words)
                )),
            );
            members.insert("exit", code_value(code));
            members.insert("seconds", Value::Float(seconds));
            members.insert("output", Value::String(text_of(&output)));
            let digest = hexdigest(&bytes);
            members.insert("digest", Value::String(Text::from(digest.as_str())));
            runs.insert(
                key.clone(),
                Ran {
                    members,
                    code,
                    exit: None,
                    text,
                    evidence: PathBuf::new(),
                    matched: OnceCell::new(),
                },
            );
        }
        let site = if truthy(failure) {
            match self.model(test)? {
                None => None,
                Some((path, text)) => site_of(&path, &text, failure)?,
            }
        } else {
            None
        };
        let ran = &runs[&key];
        let text = match failure {
            Value::String(failure) => failure.to_str().unwrap_or_default(),
            _ => "",
        };
        let code = ran.code;
        let rebuilt = row.is_none() || self.rebuilt.as_ref() == row;
        let (verdict, reason) = loom_result(
            &ran.text,
            code,
            text,
            rebuilt,
            site.as_ref().map(|(path, line)| (path.as_str(), *line)),
        )
        .map_err(Halt::failed)?;
        let result = result_record("loom", test, &ran.members, verdict.name(), &reason);
        Ok(Value::Object(result))
    }
}

/// `site_of` is the site in the model source `text` at `path` of `failure`, a value Python reads as true:
/// the line of its one message literal that holds the failure's text, `None` where no literal or more
/// than one does, where a candidate literal of [`message_literals`] holds it too, or `failure` contains
/// a lone surrogate.
///
/// # Errors
///
/// A failure that is no text, where `text` holds a message literal or a candidate literal, fails with
/// the tool's sentence that the failure is no text.
/// If the token reader rejects `text`, `site_of` stops the run with exit code 2 and the diagnostic
/// `{path}:{line}: {reason}`.
fn site_of(path: &str, text: &str, failure: &Value) -> Result<Option<(String, usize)>, Halt> {
    let refused = |refusal: crate::rust_tokens::Refusal| {
        Halt::stop(
            2,
            text!(
                path,
                ":",
                refusal.line(),
                ": ",
                refusal.reason().to_string()
            ),
        )
    };
    let (sites, unsplit) = message_literals(text).map_err(refused)?;
    let failure = match failure {
        Value::String(failure) => failure.to_str(),
        _ if sites.is_empty() && unsplit.is_empty() => return Ok(None),
        _ => {
            return Err(Halt::failed(
                "a loom entry's failure is no text, so no message literal of its model can hold it",
            ));
        }
    };
    let holds = |content: &String| failure.is_some_and(|failure| content.contains(failure));
    let lines: Vec<usize> = sites
        .into_iter()
        .filter(|(content, _)| holds(content))
        .map(|(_, line)| line)
        .collect();
    Ok(match lines.as_slice() {
        [line] if !unsplit.iter().any(holds) => Some((path.to_owned(), *line)),
        _ => None,
    })
}

impl Runner<'_> {
    /// `genmc` is the results of GenMC `cases` judged for `failure`, the entry's JSON value, running each
    /// case once per plant into `runs`: the cases not yet run go to one lane call, with the profile
    /// [`profile`] chooses.
    ///
    /// Of the cases of one lane call's evidence directory, the first whose command check passed gives
    /// that directory's [`Roots`], and the runner holds them to the end of the run. A later case of the
    /// same directory whose roots differ gets no verdict and no executions, in this call and in each
    /// later call that names it, and a case with the first roots is judged on its evidence. A case keeps
    /// the answer of its first passed command check for the plant: a later judgment admits it only where
    /// that answer and the roots its recorded command names then both match the directory's first
    /// roots. A case is compared with the roots of its own lane call's directory alone.
    ///
    /// Each of `cases` is one plain file-name component, as [`is_case_name`] holds it, before the lane
    /// starts and before any path is built from it: the lane names a directory of the kernel package and
    /// its evidence files after each case.
    ///
    /// # Errors
    ///
    /// A refusal of exit 2 for a case name of another shape, before any directory is made; the profile's
    /// failure as [`profile`] gives it, before the lane call; the lane call halts, its evidence directory
    /// cannot be made, an output cannot be read, or a judgment fails.
    pub(super) fn genmc(
        &mut self,
        cases: &[Text],
        failure: &Value,
        row: Option<&Text>,
        runs: &mut Runs,
    ) -> Result<Vec<Value>, Halt> {
        if let Some(case) = cases.iter().find(|case| !is_case_name(case)) {
            return Err(Halt::stop(2, name_refusal("a catalog entry", case)));
        }
        let mut fresh: Vec<&Text> = Vec::new();
        for case in cases {
            if !fresh.contains(&case) && !runs.contains_key(&("genmc", case.clone())) {
                fresh.push(case);
            }
        }
        if !fresh.is_empty() {
            let evidence = self.output(&label_of(row), "genmc");
            let profile = profile(&self.declared, &fresh)?;
            let mut words: Vec<Text> = ["bash", "scripts/rust-lane.sh", "genmc", profile]
                .map(Text::from)
                .into();
            words.extend(fresh.iter().map(|case| (*case).clone()));
            let argv = words.iter().map(os_of).collect::<Result<Vec<_>, _>>()?;
            let mut env = self.environ.clone();
            overlay(&mut env, &self.pins);
            set(&mut env, "EVIDENCE", evidence.clone().into_os_string());
            set(
                &mut env,
                "GITHUB_STEP_SUMMARY",
                evidence.join("summary.md").into_os_string(),
            );
            fs::create_dir(&evidence)
                .map_err(|error| Halt::failed(PathError::new(&evidence, error)))?;
            let count = u32::try_from(fresh.len()).unwrap_or(u32::MAX);
            let deadline = GENMC_DEADLINE
                .saturating_mul(count)
                .saturating_add(GENMC_SETUP);
            let (code, seconds) = (self.execute)(
                self.launch,
                &argv,
                &self.copy,
                Some(&env),
                deadline,
                &evidence.join("lane.txt"),
            )?;
            for case in fresh {
                let named = case.to_str().unwrap_or_default();
                let output = evidence.join(format!("genmc-{named}.txt"));
                let exit = case_exit(&evidence, named);
                let mut members = Object::new();
                members.insert("command", Value::String(join(&words)));
                members.insert("exit", exit.clone().map_or(Value::Null, Value::Integer));
                members.insert("lane_exit", code_value(code));
                members.insert("seconds", Value::Float(seconds));
                members.insert("output", Value::String(text_of(&output)));
                let digest = if is_file(&output)? {
                    let digest = sha256(&output)
                        .map_err(|error| Halt::failed(PathError::new(&output, error)))?;
                    Value::String(Text::from(digest.as_str()))
                } else {
                    Value::Null
                };
                members.insert("digest", digest);
                let ran = Ran {
                    members,
                    code,
                    exit,
                    text: String::new(),
                    evidence: evidence.clone(),
                    matched: OnceCell::new(),
                };
                runs.insert(("genmc", case.clone()), ran);
            }
        }
        let mut results = Vec::new();
        for case in cases {
            let ran = &runs[&("genmc", case.clone())];
            let (verdict, reason, executions) = if ran.code.is_none() {
                (
                    "no verdict",
                    "the lane passed its deadline".to_owned(),
                    Value::Null,
                )
            } else {
                let kernel = family_kernel(case, &self.kernels).map(|(path, _)| path);
                let kill = kernel.map(|kernel| (failure, kernel));
                let named = case.to_str().unwrap_or_default();
                let outcome = genmc_result(
                    &self.copy,
                    &self.declared,
                    named,
                    kill,
                    &ran.evidence,
                    row.is_some(),
                    ran.exit.as_ref(),
                    |roots| {
                        let held = self
                            .first
                            .entry(ran.evidence.clone())
                            .or_insert_with(|| roots.clone());
                        let matches = held == roots;
                        *ran.matched.get_or_init(|| matches) && matches
                    },
                )
                .map_err(Halt::failed)?;
                let executions = outcome
                    .executions()
                    .cloned()
                    .map_or(Value::Null, Value::Integer);
                (
                    outcome.verdict().name(),
                    outcome.reason().to_owned(),
                    executions,
                )
            };
            let mut result = result_record("genmc", case, &ran.members, verdict, &reason);
            result.insert("executions", executions);
            results.push(Value::Object(result));
        }
        Ok(results)
    }

    /// `each` gives `yielded` the results of one lane entry as each is judged: a list per loom test, and
    /// one list for a GenMC batch. The entry's `failure` reaches the lane as its JSON value, `null` where
    /// it is missing. `runs` holds each test's run under the same plant, so a test that two entries name
    /// runs once.
    ///
    /// # Errors
    ///
    /// A run or a judgment halts, as [`Runner::loom`] and [`Runner::genmc`] say, or `yielded` does.
    pub(super) fn each(
        &mut self,
        entry: &Object,
        row: Option<&Text>,
        runs: &mut Runs,
        yielded: &mut dyn FnMut(Vec<Value>) -> Result<(), Halt>,
    ) -> Result<(), Halt> {
        let failure = entry.get("failure").unwrap_or(&Value::Null);
        let loom = entry.get("lane") == Some(&Value::String(Text::from("loom")));
        let tests: Vec<Text> = match entry.get("tests") {
            Some(Value::Array(tests)) => tests
                .iter()
                .filter_map(|test| match test {
                    Value::String(test) => Some(test.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        if loom {
            for test in &tests {
                let result = self.loom(test, failure, row, runs)?;
                yielded(vec![result])?;
            }
            Ok(())
        } else {
            let results = self.genmc(&tests, failure, row, runs)?;
            yielded(results)
        }
    }
}

/// `result_record` is a result's report members: its lane, its test, the members of its run, its verdict
/// and its reason, in that order.
fn result_record(lane: &str, test: &Text, members: &Object, verdict: &str, reason: &str) -> Object {
    let mut result = Object::new();
    result.insert("lane", Value::String(Text::from(lane)));
    result.insert("test", Value::String(test.clone()));
    for (name, value) in members.iter() {
        result.insert(name.clone(), value.clone());
    }
    result.insert("result", Value::String(Text::from(verdict)));
    result.insert("reason", Value::String(Text::from(reason)));
    result
}

/// `profile` is the lane profile of a call that runs the `fresh` cases of the declaration `declared`:
/// `pr` where the set Python builds of `profiles.pr`, an array's elements, an object's keys or a string's
/// code points, holds each case, and `scheduled` otherwise.
///
/// # Errors
///
/// Python's `KeyError` where `declared` holds no `profiles` member or its `profiles` no `pr` member; a
/// failure where `profiles` is no object, where `pr` is a number, a boolean or null, or where an array
/// `pr` holds an array or an object among its members.
fn profile(declared: &Value, fresh: &[&Text]) -> Result<&'static str, Halt> {
    let pr = match json_path(declared, &["profiles"]) {
        None => return Err(Halt::failed("KeyError: 'profiles'")),
        Some(Value::Object(profiles)) => match profiles.get("pr") {
            Some(pr) => listed(pr, "the pr profile").map_err(Halt::failed)?,
            None => return Err(Halt::failed("KeyError: 'pr'")),
        },
        Some(_) => return Err(Halt::failed("the profiles member is no object")),
    };
    if pr
        .iter()
        .any(|named| matches!(named, Value::Array(_) | Value::Object(_)))
    {
        return Err(Halt::failed(
            "the pr profile holds an array or an object, and its members must be names of cases",
        ));
    }
    let held = fresh.iter().all(|case| {
        pr.iter()
            .any(|named| *named == Value::String((*case).clone()))
    });
    Ok(if held { "pr" } else { "scheduled" })
}

/// `json_path` is the member that `keys` reach from `value` through objects.
pub(super) fn json_path<'v>(value: &'v Value, keys: &[&str]) -> Option<&'v Value> {
    keys.iter().try_fold(value, |value, key| match value {
        Value::Object(object) => object.get(key),
        _ => None,
    })
}

#[cfg(test)]
#[path = "runner_tests.rs"]
mod tests;
