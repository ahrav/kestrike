use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::supervise::{Supervised, Timed, output, supervise, timed};
use super::{Package, REJECTED, Stop, metadata};
use crate::environ::{self, Environ};
use crate::json::{self, Integer, Object, Value};
use crate::ownership::{Opened, open_regular};
use crate::paths;
use crate::process::Interrupt;
use crate::python::truthy;
use crate::red_green::runner::leg_directory;
use crate::text::{Text, newlines, text};

/// The names of the variables `open` records beside each `KESTRIKE_` variable.
const ENVIRONMENT: [&str; 22] = [
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUST_BACKTRACE",
    "RUST_MIN_STACK",
    "CARGO_BUILD_TARGET",
    "CARGO_UNSTABLE_BUILD_STD",
    "CARGO_PROFILE_DEV_OPT_LEVEL",
    "CARGO_PROFILE_DEV_DEBUG",
    "SPDK_PKG_CONFIG_PATH",
    "CARGO_PROFILE_RELEASE_CODEGEN_UNITS",
    "CARGO_PROFILE_RELEASE_LTO",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "RUSTUP_TOOLCHAIN",
    "ASAN_OPTIONS",
    "LOOM_MAX_PREEMPTIONS",
    "LOOM_MAX_BRANCHES",
    "LOOM_CHECKPOINT_FILE",
    "GITHUB_RUN_ID",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_JOB",
];

const ISOLATION: &str =
    "one test by exact ID in one executable, attempts run serially in fresh processes";

/// Release runs use the codegen-unit count that `LIBRARY_TEST_UNITS` in `scripts/rust-lane.sh` gives
/// the loom lane's release build of the library test target. [`release_settings`] sets
/// `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` to this value, and [`Run::open`] checks a release run's
/// first value of that variable against it.
pub const LIBRARY_TEST_UNITS: &str = "16";

/// Release runs use the LTO setting that `LIBRARY_TEST_LTO` in `scripts/rust-lane.sh` gives the same
/// build, set and checked as [`LIBRARY_TEST_UNITS`] is, under `CARGO_PROFILE_RELEASE_LTO`.
pub const LIBRARY_TEST_LTO: &str = "false";

const UNITS: &str = "CARGO_PROFILE_RELEASE_CODEGEN_UNITS";
const LTO: &str = "CARGO_PROFILE_RELEASE_LTO";

/// The variables of a release run's build, each with the value the loom lane gives it.
const RELEASE: [(&str, &str); 2] = [(UNITS, LIBRARY_TEST_UNITS), (LTO, LIBRARY_TEST_LTO)];

/// `release_settings` returns a copy of `environ` that names `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` once,
/// as [`LIBRARY_TEST_UNITS`], and `CARGO_PROFILE_RELEASE_LTO` once, as [`LIBRARY_TEST_LTO`]. Release runs
/// use that copy.
pub fn release_settings(environ: &Environ) -> Environ {
    let mut given = environ.clone();
    for (name, value) in RELEASE {
        environ::set(&mut given, name, OsString::from(value));
    }
    given
}

/// `open` joins `artifacts` with `<run id>-<attempt>-<lane>`, appending `.2`, `.3`, and so on for
/// collisions. Separators split the name into path components, and a component equal to `..` refers to
/// the parent directory. A nonempty `run_id` takes precedence when naming the run directory.
#[derive(Clone, Debug)]
pub struct Request {
    pub test: Text,
    pub package: Text,
    pub cargo: OsString,
    pub artifacts: PathBuf,
    pub run_id: Option<Text>,
    pub lane: String,
}

#[derive(Clone, Debug)]
pub struct Host {
    pub kernel: Text,
    pub architecture: Text,
    pub processors: Option<usize>,
    pub cpu: Text,
}

/// [`Run::reproducing`] records the fields as `target`, `attempts_requested`, `watchdog_seconds` and
/// `release`; [`build`](super::build()) reads `target` and `release`.
#[derive(Clone, Debug)]
pub struct Reproduction {
    pub target: Text,
    pub attempts: Integer,
    pub watchdog: f64,
    pub release: bool,
}

/// `Run` holds the record of one run and the run directory, which [`Run::open`] creates and stores in
/// `dir`.
pub struct Run<'a> {
    request: Request,
    target: Text,
    release: bool,
    interrupt: &'a Interrupt,
    environ: &'a Environ,
    record: Object,
    dir: Option<PathBuf>,
    package_root: Option<Text>,
    package_id: Option<Text>,
    locked: bool,
    workspace: bool,
    binary: bool,
    top: Option<Text>,
    executable: Option<Text>,
}

impl<'a> Run<'a> {
    /// `new` records the target `lib`, one requested attempt, a `null` watchdog and no release build,
    /// so [`build`](super::build()) builds the library target's test executable at the dev profile.
    /// [`Run::reproducing`] takes a caller's four values.
    pub fn new(request: Request, interrupt: &'a Interrupt, environ: &'a Environ) -> Self {
        let target = Text::from("lib");
        let attempts = 1u64.into();
        Self::recording(request, target, attempts, None, false, interrupt, environ)
    }

    /// `reproducing` records the four values of `reproduction` as given. A release run's `environ` must
    /// supply [`LIBRARY_TEST_UNITS`] as the first value of `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` and
    /// [`LIBRARY_TEST_LTO`] as the first value of `CARGO_PROFILE_RELEASE_LTO`; [`Run::open`] checks both.
    pub fn reproducing(
        request: Request,
        reproduction: Reproduction,
        interrupt: &'a Interrupt,
        environ: &'a Environ,
    ) -> Self {
        let Reproduction {
            target,
            attempts,
            watchdog,
            release,
        } = reproduction;
        let watchdog = Some(watchdog);
        Self::recording(
            request, target, attempts, watchdog, release, interrupt, environ,
        )
    }

    fn recording(
        request: Request,
        target: Text,
        attempts: Integer,
        watchdog: Option<f64>,
        release: bool,
        interrupt: &'a Interrupt,
        environ: &'a Environ,
    ) -> Self {
        let mut record = Object::new();
        record.insert("test_id", Value::String(request.test.clone()));
        record.insert("package", Value::String(request.package.clone()));
        record.insert("target", Value::String(target.clone()));
        record.insert("isolation", string(ISOLATION));
        record.insert("attempts_requested", Value::Integer(attempts));
        record.insert(
            "watchdog_seconds",
            watchdog.map_or(Value::Null, Value::Float),
        );
        record.insert("release", Value::Bool(release));
        record.insert("attempts", Value::Array(Vec::new()));
        record.insert("result", Value::Null);
        record.insert("exit", Value::Null);
        Self {
            request,
            target,
            release,
            interrupt,
            environ,
            record,
            dir: None,
            package_root: None,
            package_id: None,
            locked: false,
            workspace: false,
            binary: false,
            top: None,
            executable: None,
        }
    }

    /// `locked` makes [`metadata`] and [`build`](super::build()) give Cargo `--locked`, so a tree whose
    /// `Cargo.lock` is absent or does not satisfy its manifests ends the run at `metadata` as a
    /// rejected input.
    #[must_use]
    pub fn locked(mut self) -> Self {
        self.locked = true;
        self
    }

    pub(super) fn is_locked(&self) -> bool {
        self.locked
    }

    /// `workspace` makes [`build`](super::build()) build the target over the workspace's packages,
    /// `--workspace` in the place of `-p <package>`, so that Cargo gives each package the features
    /// that the workspace's members ask of it, and take the test executable of the run's own
    /// package among those the build names, by the `id` that [`Run::resolve`] read for it. A run
    /// without it builds the one package, whose features no other member of the workspace reaches.
    #[must_use]
    pub fn workspace(mut self) -> Self {
        self.workspace = true;
        self
    }

    pub(super) fn is_workspace(&self) -> bool {
        self.workspace
    }

    #[must_use]
    pub fn binary(mut self) -> Self {
        self.binary = true;
        self
    }

    pub(super) fn is_binary(&self) -> bool {
        self.binary
    }

    /// The record spells an absolute path below the working directory that [`Run::open`] read by
    /// its relative path, the directory itself as `.`, and any other absolute path by its last
    /// name. A relative path stands as given.
    pub(super) fn public(&self, path: &Text) -> Text {
        let slash = Text::from("/");
        if !path.starts_with(&slash) {
            return path.clone();
        }
        if let Some(top) = &self.top {
            if path == top {
                return Text::from(".");
            }
            let mut lead = top.clone();
            if !lead.ends_with(&slash) {
                lead.push_str("/");
            }
            if path.starts_with(&lead) {
                let mut below = Text::new();
                below.push_range(path, lead.as_bytes().len()..path.as_bytes().len());
                return below;
            }
        }
        path.rpartition(b'/').1
    }

    pub(crate) fn executable(&self) -> Option<&Text> {
        self.executable.as_ref()
    }

    pub(super) fn set_executable(&mut self, spelled: Text) {
        self.executable = Some(spelled);
    }

    /// `package_id` is Cargo's identifier of the run's package as [`Run::resolve`] read it from
    /// `cargo metadata`, and `None` ahead of that step or where the metadata states none as a text.
    pub(super) fn package_id(&self) -> Option<&Text> {
        self.package_id.as_ref()
    }

    pub fn record(&self) -> &Object {
        &self.record
    }

    pub fn record_mut(&mut self) -> &mut Object {
        &mut self.record
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    pub fn package_root(&self) -> Option<&Text> {
        self.package_root.as_ref()
    }

    pub(super) fn request(&self) -> &Request {
        &self.request
    }

    pub(super) fn target(&self) -> &Text {
        &self.target
    }

    pub(super) fn release(&self) -> bool {
        self.release
    }

    /// `variable` is the first value of `name` in the run's environment.
    fn variable(&self, name: &str) -> Option<Text> {
        environ::get(self.environ, name).map(|value| Text::from_os(value))
    }

    /// `dir_or_fault` is the run directory, or the fault of a `step` that runs before [`Run::open`].
    pub(super) fn dir_or_fault(&self, step: &str) -> Result<&Path, Stop> {
        self.dir()
            .ok_or_else(|| Stop::Fault(text!(step, ": the run has no directory")))
    }

    /// `open` makes the run directory `<artifacts>/<run id>-<attempt>-<lane>` with its parents, or, where
    /// that name is taken, the same name with `.2`, `.3` and so on, then probes the tree with Git in the
    /// working directory, records the run's identity, tree, environment and `host`, and saves. The Git
    /// probes' output stands in the record whatever their status: a failed `git status` with no output
    /// reads as a clean tree.
    ///
    /// `open` uses the first nonempty value from `request.run_id` and `GITHUB_RUN_ID`, or uses `fallback`
    /// verbatim if neither supplies one; the attempt is `GITHUB_RUN_ATTEMPT`, or `1` where that variable
    /// is unset.
    ///
    /// # Errors
    ///
    /// A release run whose environment names `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` first as another value
    /// than [`LIBRARY_TEST_UNITS`] or `CARGO_PROFILE_RELEASE_LTO` first as another value than
    /// [`LIBRARY_TEST_LTO`], or names either not at all, is a fault before the directory is made. A directory
    /// that cannot be made is a fault, and so is a failed read of a probe's files or a failed
    /// save. A probe's refusal leaves the record as it was when `open` began.
    pub fn open(&mut self, fallback: &Text, host: Host) -> Result<(), Stop> {
        for (name, value) in RELEASE {
            let named = environ::get(self.environ, name).map(OsString::as_os_str);
            if self.release && named != Some(OsStr::new(value)) {
                return Err(Stop::Fault(text!(
                    "open: a release run's environment names ",
                    name,
                    " as ",
                    named.map_or_else(
                        || "no value".to_owned(),
                        |named| Text::from_os(named).repr()
                    ),
                    ", where release_settings names ",
                    value
                )));
            }
        }
        let run_id = [self.request.run_id.clone(), self.variable("GITHUB_RUN_ID")]
            .into_iter()
            .flatten()
            .find(|id| !id.is_empty())
            .unwrap_or_else(|| fallback.clone());
        let attempt = self
            .variable("GITHUB_RUN_ATTEMPT")
            .unwrap_or_else(|| Text::from("1"));
        let name = leg_directory(&run_id, &attempt, &self.request.lane);
        self.dir = Some(made(&self.request.artifacts, &name)?);
        self.top = std::env::current_dir()
            .ok()
            .map(|here| Text::from_os(here.as_os_str()));
        let status = probe(
            self,
            "git-status",
            &words(&["git", "status", "--porcelain", "--untracked-files=all"]),
        )?
        .splitlines();
        let ci_run = match (
            self.variable("GITHUB_SERVER_URL"),
            self.variable("GITHUB_REPOSITORY"),
            self.variable("GITHUB_RUN_ID"),
        ) {
            (Some(server), Some(repository), Some(id))
                if !server.is_empty() && !repository.is_empty() && !id.is_empty() =>
            {
                Value::String(text!(server, "/", repository, "/actions/runs/", id))
            }
            _ => Value::Null,
        };
        let revision = probe(self, "git-revision", &words(&["git", "rev-parse", "HEAD"]))?;
        let untracked = Text::from("??");
        let dirty = status.iter().any(|line| !line.starts_with(&untracked));
        let listed = status
            .iter()
            .filter(|line| line.starts_with(&untracked))
            .map(|line| {
                Value::String(
                    Text::from_code_points(line.code_points().skip(3))
                        .expect("the code points of a text form a text"),
                )
            })
            .collect();
        let mut recorded = Object::new();
        let chosen: Environ = self
            .environ
            .iter()
            .filter(|(name, _)| {
                let name = name.as_encoded_bytes();
                ENVIRONMENT.iter().any(|listed| name == listed.as_bytes())
                    || name.starts_with(b"KESTRIKE_")
            })
            .cloned()
            .collect();
        for (name, value) in environ::first_of_each(chosen) {
            recorded.insert(Text::from_os(&name), Value::String(Text::from_os(&value)));
        }
        let mut facts = Object::new();
        facts.insert("kernel", Value::String(host.kernel));
        facts.insert("architecture", Value::String(host.architecture));
        let processors = host.processors.map(Integer::from);
        facts.insert("processors", processors.map_or(Value::Null, Value::Integer));
        facts.insert("cpu", Value::String(host.cpu));
        for (key, value) in [
            ("run_id", Value::String(run_id)),
            ("run_attempt", Value::String(attempt)),
            ("lane", string(&self.request.lane)),
            ("ci_run", ci_run),
            ("revision", Value::String(revision)),
            ("dirty", Value::Bool(dirty)),
            ("untracked", Value::Array(listed)),
            ("environment", Value::Object(recorded)),
            ("host", Value::Object(facts)),
        ] {
            self.record.insert(key, value);
        }
        self.save()
    }

    /// `resolve` reads the packages through [`metadata`], sets `package_root` to the directory of the one
    /// package named `request.package` and keeps that package's `id`, then probes `rustc -vV`, using
    /// `RUSTC` in place of `rustc` where
    /// the environment sets it, and `<cargo> -V`, records the toolchain, the sorted dependencies and the
    /// package root, and saves.
    ///
    /// # Errors
    ///
    /// `resolve` returns `cargo metadata names <n> packages called <repr>` with code [`REJECTED`] when
    /// the number of packages named `request.package` is zero or greater than one. After both probes
    /// succeed, `resolve` returns a fault for a truthy non-text `source`. `resolve` propagates errors
    /// from [`metadata`] and both probes. A failed save returns a fault.
    pub fn resolve(&mut self) -> Result<(), Stop> {
        let packages = metadata(self)?;
        let named: Vec<&Package> = packages
            .iter()
            .filter(|package| package.name == self.request.package)
            .collect();
        let [package] = named.as_slice() else {
            return Err(Stop::refused(
                REJECTED,
                text!(
                    "cargo metadata names ",
                    named.len(),
                    " packages called ",
                    self.request.package.repr()
                ),
            ));
        };
        let root = dirname(&package.manifest_path);
        self.package_root = Some(root.clone());
        self.package_id = package.id.clone();
        let rustc = environ::get(self.environ, "RUSTC")
            .cloned()
            .unwrap_or_else(|| OsString::from("rustc"));
        let compiler = probe(self, "rustc", &[rustc, OsString::from("-vV")])?;
        let cargo = probe(
            self,
            "cargo",
            &[self.request.cargo.clone(), OsString::from("-V")],
        )?;
        let mut dependencies = Vec::with_capacity(packages.len());
        for package in &packages {
            let mut parts: Vec<&Text> = [&package.name, &package.version]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect();
            match &package.source {
                Some(Value::String(source)) if !source.is_empty() => parts.push(source),
                Some(source) if truthy(source) => {
                    return Err(Stop::Fault(text!(
                        "resolve: cargo metadata names the source ",
                        crate::python::repr(source),
                        ", which is no text"
                    )));
                }
                _ => {}
            }
            dependencies.push(Text::join(" ", parts));
        }
        dependencies.sort();
        let mut toolchain = Object::new();
        toolchain.insert("rustc", Value::String(compiler));
        toolchain.insert("cargo", Value::String(cargo));
        self.record.insert("toolchain", Value::Object(toolchain));
        self.record.insert(
            "dependencies",
            Value::Array(dependencies.into_iter().map(Value::String).collect()),
        );
        let recorded = self.public(&root);
        self.record.insert("package_root", Value::String(recorded));
        self.save()
    }

    /// `save` writes the record to `artifact.json` of the run directory by truncation: JSON formatted like
    /// `json.dumps(record, indent=2, sort_keys=True)`, including `NaN`, `Infinity` and `-Infinity`, and a
    /// line feed. It opens the file as the run opens each of its output files, through `output` of
    /// `supervise.rs`: the open waits for no reader of a FIFO, follows no link at the name and gives
    /// a regular file alone. Before [`Run::open`] creates the run directory, `save` returns `Ok(())` immediately. The
    /// caller ignores or catches SIGXFSZ, so a write past the soft file size limit returns `EFBIG`; under
    /// the signal's default action that write ends the process.
    ///
    /// # Errors
    ///
    /// `save` returns a fault if opening, writing or closing `artifact.json` fails, and where the
    /// entry at that name is no regular file. A failed write can
    /// leave the file empty or partially written. When `save` cannot reserve memory for the record's
    /// text, it returns the fault `save: <path>: the record does not fit in memory` before it opens
    /// `artifact.json`, preserving any existing file contents. `save` clones the record before
    /// rendering it. Allocation failure in `clone` ends the process.
    pub fn save(&self) -> Result<(), Stop> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        let path = dir.join("artifact.json");
        let failed = |error: &dyn std::fmt::Display| {
            Stop::Fault(text!("save: ", &path, ": ", error.to_string()))
        };
        let unfit = || failed(&"the record does not fit in memory");
        // Rust drops the cloned record at this statement's semicolon, before `save` constructs an
        // `unfit` fault, appends the line feed, or opens `artifact.json`.
        let rendered = json::try_indented_by_nonfinite(&Value::Object(self.record.clone()), 2);
        let mut written = rendered.map_err(|_| unfit())?;
        written.try_reserve_exact(1).map_err(|_| unfit())?;
        written.push('\n');
        let mut file = output(&path).map_err(|error| failed(&error))?;
        let wrote = file.write_all(written.as_bytes());
        let closed = crate::fixtures::close(file);
        wrote.and(closed).map_err(|error| failed(&error))
    }
}

/// `probe` runs `argv` through [`supervise()`] into `<name>.stdout` and `<name>.stderr` of the run
/// directory, `name` being one file name, and returns standard output when nonempty, otherwise standard
/// error, decoded with U+FFFD for each invalid UTF-8 sequence, with `\r\n` and `\r` normalized to `\n`,
/// and stripped. `probe` uses the same output selection for every child exit status. A child that
/// cannot start gives `unavailable: <error>`.
///
/// # Errors
///
/// `probe` propagates the refusals and faults of [`supervise()`], and returns a fault before
/// [`Run::open`] and for a file it cannot read: one that is no regular file, and one longer than
/// [`OUTPUT_BYTES`].
pub fn probe(run: &Run<'_>, name: &str, argv: &[OsString]) -> Result<Text, Stop> {
    let (supervised, out, err) = started(run, name, argv)?;
    if let Supervised::Unstarted(error) = supervised {
        return Ok(text!("unavailable: ", error.to_string()));
    }
    let stdout = decoded(&read("probe", &out, OUTPUT_BYTES)?);
    if !stdout.is_empty() {
        return Ok(stdout.strip());
    }
    Ok(decoded(&read("probe", &err, OUTPUT_BYTES)?).strip())
}

fn started(
    run: &Run<'_>,
    name: &str,
    argv: &[OsString],
) -> Result<(Supervised, PathBuf, PathBuf), Stop> {
    let dir = run.dir_or_fault(name)?;
    let out = dir.join(format!("{name}.stdout"));
    let err = dir.join(format!("{name}.stderr"));
    let supervised = supervise(run.interrupt, argv, &out, &err, None, run.environ)?;
    Ok((supervised, out, err))
}

pub(super) fn decoded(bytes: &[u8]) -> Text {
    Text::from(newlines(String::from_utf8_lossy(bytes).into_owned()))
}

/// The most bytes the run reads of one output of a step: a probe's standard output or standard
/// error, `metadata.stdout`, `build.stdout` and an attempt's standard output. Each is the
/// transcript of one supervised child, and the number is the one the hardware lane reads of a
/// case's transcript. It is a guard of the run's memory, which holds an output and its decoded
/// text together, and no model of a run: a probe prints some lines, `cargo metadata` one JSON
/// document of the workspace's packages, and the build one JSON line for each unit and each
/// diagnostic. The number stands with the runner's contract in `red_green/runner.rs`, where the
/// tool `red-green` names it for a leg's attempt outputs.
pub(super) const OUTPUT_BYTES: usize = crate::red_green::runner::OUTPUT_BYTES;

/// The bytes of the output file at `path`, which a step of the run named `step` wrote, where the
/// file holds at most `most` bytes. The open goes through the crate's opener,
/// [`open_regular`], so it waits for no writer of a FIFO and gives a regular file alone, and the
/// read stops one byte past `most`: no part of a longer file is returned.
///
/// # Errors
///
/// `read` returns a fault containing `step`, `path` and the cause: the sentence of a missing
/// file where no entry stands at `path`, `the entry is no regular file`, the opener's or the
/// read's own error, and `longer than <most> bytes`.
pub(super) fn read(step: &str, path: &Path, most: usize) -> Result<Vec<u8>, Stop> {
    let fault = |cause: &dyn std::fmt::Display| {
        Stop::Fault(text!(step, ": ", path, ": ", cause.to_string()))
    };
    let file = match open_regular(path) {
        Ok(Opened::File(file)) => file,
        Ok(Opened::Absent) => return Err(fault(&io::Error::from_raw_os_error(libc::ENOENT))),
        Ok(Opened::Other) => return Err(fault(&"the entry is no regular file")),
        Err(error) => return Err(fault(error.error())),
    };
    let past = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    file.take(past)
        .read_to_end(&mut bytes)
        .map_err(|error| fault(&error))?;
    if bytes.len() > most {
        return Err(fault(&format!("longer than {most} bytes")));
    }
    Ok(bytes)
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

/// `exited` runs `argv` through [`supervise()`] into `<step>.stdout` and `<step>.stderr` of the run
/// directory and returns the child's status and the path of its standard output.
///
/// # Errors
///
/// `exited` propagates the refusals and faults of [`supervise()`], and returns a fault before
/// [`Run::open`] and for a program that cannot start.
pub(super) fn exited(run: &Run<'_>, step: &str, argv: &[OsString]) -> Result<(i32, PathBuf), Stop> {
    match started(run, step, argv)? {
        (Supervised::Exited(status), out, _) => Ok((status, out)),
        (Supervised::Unstarted(error), ..) => Err(Stop::Fault(text!(
            step,
            ": ",
            argv.first().map_or(OsStr::new(""), OsString::as_os_str),
            " cannot start: ",
            error.to_string()
        ))),
    }
}

/// `within` runs `argv` in `cwd` through [`timed`] under `limit` into `<step>.stdout` and
/// `<step>.stderr` of the run directory. It returns `Some(status)` for an exit or `None` for the
/// limit's expiry, beside the path of `<step>.stdout`.
///
/// # Errors
///
/// `within` propagates the refusals and faults of [`timed`], and returns a fault before [`Run::open`]
/// and for a program that cannot start.
pub(super) fn within(
    run: &Run<'_>,
    step: &str,
    argv: &[OsString],
    cwd: &Path,
    limit: Option<Duration>,
) -> Result<(Option<i32>, PathBuf), Stop> {
    let dir = run.dir_or_fault(step)?;
    let out = dir.join(format!("{step}.stdout"));
    let err = dir.join(format!("{step}.stderr"));
    let ended = timed(
        run.interrupt,
        argv,
        &out,
        &err,
        Some(cwd),
        run.environ,
        limit,
        &mut |_| (),
    )?;
    match ended {
        Timed::Within(Supervised::Exited(status)) => Ok((Some(status), out)),
        Timed::Expired => Ok((None, out)),
        Timed::Within(Supervised::Unstarted(error)) => Err(Stop::Fault(text!(
            step,
            ": ",
            argv.first().map_or(OsStr::new(""), OsString::as_os_str),
            " cannot start: ",
            error.to_string()
        ))),
    }
}

/// `dirname` takes the prefix of `path` through its last `/` and strips trailing slashes unless the
/// prefix is all slashes.
fn dirname(path: &Text) -> Text {
    let (head, _) = paths::split(path.as_bytes());
    let mut kept = Text::new();
    kept.push_range(path, 0..head.len());
    kept
}

/// `made` makes the first free name of `<artifacts>/<name>`, `<name>.2`, `<name>.3` and so on, by an
/// exclusive `mkdir` that leaves a taken name as it is.
///
/// # Errors
///
/// A name that cannot be encoded, a parent that cannot be made, a `mkdir` that fails other than on a
/// taken name, and exhaustion of the base name and all suffixes from `.2` through `.{u64::MAX}` are
/// faults that name the path.
pub(super) fn made(artifacts: &Path, name: &Text) -> Result<PathBuf, Stop> {
    let fault = |path: &[u8], error: &dyn std::fmt::Display| {
        Stop::Fault(text!(
            "open: the run directory ",
            OsStr::from_bytes(path),
            " cannot be made: ",
            error.to_string()
        ))
    };
    let encoded = name
        .to_os()
        .ok_or_else(|| fault(name.as_bytes(), &"the name holds a surrogate"))?;
    let base = paths::pure_os(&paths::join(
        artifacts.as_os_str().as_bytes(),
        encoded.as_bytes(),
    ));
    let mut candidate = base.clone();
    let mut suffix: u64 = 1;
    loop {
        if created(&candidate).map_err(|(path, error)| fault(&path, &error))? {
            return Ok(PathBuf::from(OsStr::from_bytes(&candidate)));
        }
        suffix = suffix
            .checked_add(1)
            .ok_or_else(|| fault(&base, &"every suffix is taken"))?;
        candidate = [base.as_slice(), b".", suffix.to_string().as_bytes()].concat();
    }
}

fn created(path: &[u8]) -> Result<bool, (Vec<u8>, io::Error)> {
    let at = Path::new(OsStr::from_bytes(path));
    let made = |at: &Path| match fs::create_dir(at) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    };
    match made(at) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = paths::parent_os(path);
            fs::create_dir_all(OsStr::from_bytes(&parent)).map_err(|error| (parent, error))?;
            made(at).map_err(|error| (path.to_vec(), error))
        }
        other => other.map_err(|error| (path.to_vec(), error)),
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
