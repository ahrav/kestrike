use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::making::{
    Supplied, environment_digest, os_fault, overlaid, readiness_wait, role_environment,
};
use super::options::{Options, parsed};
use crate::args::Parsed;
use crate::cpuinfo::cpu_model;
use crate::environ::Environ;
use crate::fis_controller::SystemError;
use crate::fixtures::close;
use crate::hardware_host::{Kernel, Observer, System, host_facts};
use crate::hardware_lane::{
    ENVELOPE, Error, INTERRUPTED, OBSERVER_SECONDS, PLATFORM_NAMED_BY, platform_defect,
    platform_refusal, read_checked, stray_untracked,
};
use crate::host_stop::{Delivered, Record};
use crate::json::{self, Integer, Object, Value};
use crate::process::{self, Interrupt};
use crate::python::{repr, str_of};
use crate::test_run::{self, Request, Run, Stop};
use crate::text::{Text, text};

/// The names of the run record's environment that change what a build produces; the roles of a
/// profile share them.
const BUILD_ENVIRONMENT: [&str; 9] = [
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "CARGO_BUILD_TARGET",
    "CARGO_PROFILE_DEV_OPT_LEVEL",
    "CARGO_PROFILE_DEV_DEBUG",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "SPDK_PKG_CONFIG_PATH",
];

const UNCREDITED: u8 = 1;
const REJECTED: u8 = 2;

/// The record that the handlers `install` registers for SIGTERM and SIGINT keep for the role, and
/// that the steps of its run read.
static LANE: Interrupt = Interrupt::new();

/// The roots [`run`] reads the host facts from in place of `/proc` and `/sys`, with the kernel's
/// record and the path of the boot identity.
#[derive(Clone, Copy, Debug)]
pub struct FactSources<'a> {
    proc: &'a Path,
    sys: &'a Path,
    kernel: &'a Kernel,
    boot: &'a Path,
}

impl<'a> FactSources<'a> {
    pub fn new(proc: &'a Path, sys: &'a Path, kernel: &'a Kernel, boot: &'a Path) -> Self {
        Self {
            proc,
            sys,
            kernel,
            boot,
        }
    }

    pub fn boot(&self) -> &'a Path {
        self.boot
    }
}

/// Standard output of one run: each line goes to a terminal as it is said, and to any other stream
/// when `finish` writes the buffered lines.
struct Said<'w, W: Write> {
    out: &'w mut W,
    terminal: bool,
    kept: Vec<u8>,
}

impl<'w, W: Write> Said<'w, W> {
    fn new(out: &'w mut W, terminal: bool) -> Self {
        Self {
            out,
            terminal,
            kept: Vec::new(),
        }
    }

    fn line(&mut self, line: &Text) -> io::Result<()> {
        let mut bytes = line.to_string().into_bytes();
        bytes.push(b'\n');
        if self.terminal {
            self.out.write_all(&bytes)?;
            self.out.flush()
        } else {
            self.kept.extend_from_slice(&bytes);
            Ok(())
        }
    }

    fn finish(self) -> io::Result<()> {
        self.out.write_all(&self.kept)?;
        self.out.flush()
    }
}

/// How the role ends ahead of its lane.
#[derive(Debug)]
enum Short {
    /// `run` attempts the event `end` with status 2, ignores a failed append, then writes
    /// `rejected input: <sentence>` and exits 2.
    Rejected(Text),
    /// The role writes one line `hardware-lane: <message>` to standard error and exits with status 1;
    /// that line is the sole report of the failure.
    Unhandled(Text),
}

/// The role as [`made`] makes it from `run`'s options, ahead of its first child.
pub struct Made {
    document: Object,
    request: Request,
    observer: Observer,
    receipt: Object,
    environment: Environ,
}

impl Made {
    /// `environment` is the first variable of each name of the `environ` given to [`made`], with
    /// the pairs of the role's environment file over it. `environ` holds what
    /// `std::env::vars_os` reads from the block the starter wrote: the iterator skips `=first`,
    /// parses `=two=three` as the pair (`=two`, `three`), and yields duplicate names; `made` keeps
    /// the first value of each name.
    pub fn environment(&self) -> &Environ {
        &self.environment
    }
}

/// `resolved` is the absolute form of `path` with every link it reaches resolved. A NUL in `path` is
/// rejected if `walks_whole` completes the components ahead of the one that holds it, or if the
/// resolved path contains a NUL.
///
/// # Errors
///
/// [`Short::Rejected`] with `ValueError: embedded null byte` for a rejected NUL and with the
/// `os_fault` text of an error that `raw_os_error` names, and [`Short::Unhandled`] with the error's
/// own text otherwise.
fn resolved(path: &OsStr) -> Result<PathBuf, Short> {
    let failed = |error: io::Error| match error.raw_os_error() {
        Some(_) => Short::Rejected(os_fault(&error, &[])),
        None => Short::Unhandled(Text::from(error.to_string())),
    };
    let refused = || Short::Rejected(Text::from("ValueError: embedded null byte"));
    let raw = path.as_bytes();
    if let Some(nul) = raw.iter().position(|&byte| byte == 0) {
        let before = raw[..nul]
            .iter()
            .rposition(|&byte| byte == b'/')
            .map_or(0, |slash| slash + 1);
        if crate::paths::walks_whole(&raw[..before]).map_err(failed)? {
            return Err(refused());
        }
    }
    let resolved = crate::paths::resolve(Path::new(path)).map_err(failed)?;
    if resolved.as_os_str().as_bytes().contains(&0) {
        return Err(refused());
    }
    Ok(resolved)
}

/// `made` reads and checks the manifest, finds the profile, the role and the platform row, checks
/// `--controller` and the readiness wait, reads the role's environment file and lays its pairs over
/// `environ`, and builds the run's request, the observer and the receipt's first ten members, in
/// the order of those steps.
fn made(options: &Options, environ: &Environ) -> Result<Made, Short> {
    if options.manifest.as_os_str().as_bytes().contains(&0) {
        return Err(Short::Rejected(Text::from(
            "ValueError: embedded null byte",
        )));
    }
    let pure = crate::paths::pure_os(options.manifest.as_os_str().as_bytes());
    let (document, digest) = read_checked(&options.manifest, close).map_err(|error| {
        Short::Rejected(match error {
            Error::System(error) => os_fault(&error, &[Path::new(OsStr::from_bytes(&pure))]),
            Error::Refused(sentence) => sentence,
            Error::NoNumber => Text::from(error.to_string()),
        })
    })?;
    let (profile, role) = role_of(&document, &options.profile, &options.role).ok_or_else(|| {
        Short::Rejected(text!(
            "no role ",
            options.role.repr(),
            " in profile ",
            options.profile.repr()
        ))
    })?;
    let platforms = checked(&document, "platforms");
    let named = options.platform.as_ref();
    if named.is_none_or(|name| platforms.get_text(name).is_none()) {
        let refusal = platform_refusal(named, PLATFORM_NAMED_BY);
        return Err(Short::Rejected(Text::from(refusal.to_string())));
    }
    if let Some(controller) = &options.controller {
        match crate::shell::split(controller) {
            Err(error) => {
                let reason = match error {
                    crate::shell::Error::UnclosedQuotation => "No closing quotation",
                    crate::shell::Error::TrailingBackslash => "No escaped character",
                };
                return Err(Short::Rejected(text!(
                    "--controller is not a shell command: ",
                    reason
                )));
            }
            Ok(words) if words.is_empty() => {
                return Err(Short::Rejected(Text::from("--controller names no command")));
            }
            Ok(_) => {}
        }
    }
    readiness_wait(profile, &options.role).map_err(Short::Rejected)?;
    let label = options.label();
    let pairs = match &options.environment {
        Some(path) => {
            let supplied = Supplied {
                role,
                label: &label,
            };
            role_environment(path, Some(supplied)).map_err(Short::Rejected)?
        }
        None => Vec::new(),
    };
    let environment = overlaid(environ, pairs);
    let request = Request {
        test: options.role.clone(),
        package: Text::from("kestrike"),
        cargo: options.cargo.clone(),
        artifacts: resolved(&options.artifacts)?,
        run_id: options.run_id.clone(),
        lane: format!("hardware-{}-{}", options.profile, options.role),
    };
    let observer = lane_observer(options);
    let environment_file = match &options.environment {
        Some(path) => {
            let mut file = Object::new();
            file.insert("path", Value::String(Text::from_os(path)));
            let digest = environment_digest(path).map_err(Short::Rejected)?;
            file.insert("sha256", Value::String(digest));
            Value::Object(file)
        }
        None => Value::Null,
    };
    let mut section = Object::new();
    for (key, value) in [
        ("profile", Value::String(options.profile.clone())),
        ("role", Value::String(options.role.clone())),
        ("episode", Value::String(Text::from_os(&options.episode))),
        ("attempts_allowed", Value::Integer(Integer::from(1_u64))),
        ("retries", Value::Integer(Integer::from(0_u64))),
        ("cases", Value::Array(Vec::new())),
        ("first_failure", Value::Null),
        ("credited", Value::Bool(false)),
        ("manifest_sha256", Value::String(digest)),
        ("environment_file", environment_file),
    ] {
        section.insert(key, value);
    }
    let mut receipt = Object::new();
    receipt.insert("envelope", ENVELOPE.clone());
    receipt.insert("hardware", Value::Object(section));
    Ok(Made {
        document,
        request,
        observer,
        receipt,
        environment,
    })
}

/// `role_of` is the profile `profile` of a checked manifest and its role `role`.
fn role_of<'d>(
    document: &'d Object,
    profile: &Text,
    role: &Text,
) -> Option<(&'d Object, &'d Object)> {
    let Some(Value::Object(profile)) = checked(document, "profiles").get_text(profile) else {
        return None;
    };
    let Some(Value::Object(roles)) = profile.get("roles") else {
        return None;
    };
    match roles.get_text(role) {
        Some(Value::Object(role)) => Some((profile, role)),
        _ => None,
    }
}

/// `checked` is the object `key` of a manifest that `check_manifest` accepted, which holds its
/// `platforms` and `profiles` as objects.
fn checked<'d>(document: &'d Object, key: &str) -> &'d Object {
    match document.get(key) {
        Some(Value::Object(object)) => object,
        _ => unreachable!("a checked manifest's platforms and profiles are objects"),
    }
}

fn lane_observer(options: &Options) -> Observer {
    Observer::new(
        &options.observer,
        &options.episode,
        options.profile.clone(),
        options.role.clone(),
        Duration::from_secs_f64(OBSERVER_SECONDS),
    )
}

/// `ended` appends the event `end` with `status` to `observer`'s log under the system's clocks and a
/// fresh unarmed signal record, so a lock wait runs to its own deadline.
fn ended(observer: &Observer, status: u8) -> Result<(), crate::hardware_host::ObserverError> {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut fields = Object::new();
    fields.insert("status", Value::Integer(Integer::from(u64::from(status))));
    observer
        .append(&mut System, &mut record, "end", fields)
        .map(drop)
}

/// The run of one role and its receipt, whose member `hardware` each step fills.
struct Carried<'r> {
    run: Run<'r>,
    receipt: Object,
}

/// How [`execute`] ends short of its code.
enum Exit {
    /// A step's refusal or fault, the role's first failure.
    Stop(Stop),
    /// After the role creates the run directory and saves the run record, it handles this error
    /// like [`Short::Unhandled`].
    Unhandled(Text),
}

impl From<Short> for Exit {
    fn from(short: Short) -> Self {
        match short {
            Short::Rejected(fault) => Self::Stop(Stop::Fault(fault)),
            Short::Unhandled(message) => Self::Unhandled(message),
        }
    }
}

impl From<Stop> for Exit {
    fn from(stop: Stop) -> Self {
        Self::Stop(stop)
    }
}

impl Carried<'_> {
    fn section(&mut self) -> &mut Object {
        match self.receipt.get_mut("hardware") {
            Some(Value::Object(section)) => section,
            _ => unreachable!("the receipt holds its hardware section from its making"),
        }
    }

    /// Later failures preserve the first recorded reason.
    fn fail(&mut self, reason: Text) {
        let section = self.section();
        if section.get("first_failure") == Some(&Value::Null) {
            section.insert("first_failure", Value::String(reason));
        }
    }

    fn recorded(&self, key: &str) -> Result<Value, Stop> {
        let member = self.run.record().get(key).cloned();
        member.ok_or_else(|| Stop::Fault(text!("the run's record holds no ", key)))
    }

    /// If the run has a directory, `save` writes the receipt to `receipt.json` there and returns that
    /// file's path.
    ///
    /// # Errors
    ///
    /// The `OSError` text of a failed open, write or close.
    fn save(&self) -> Result<Option<PathBuf>, Text> {
        let Some(dir) = self.run.dir() else {
            return Ok(None);
        };
        let path = dir.join("receipt.json");
        let failed = |error: &io::Error, names: &[&Path]| {
            Text::from(SystemError::of(error, names).to_string())
        };
        let mut written = json::indented_by_nonfinite(&Value::Object(self.receipt.clone()), 2);
        written.push('\n');
        let mut file = fs::File::create(&path).map_err(|error| failed(&error, &[&path]))?;
        let wrote = file.write_all(written.as_bytes());
        let closed = close(file);
        wrote.and(closed).map_err(|error| failed(&error, &[]))?;
        Ok(Some(path))
    }
}

/// `stopped` is the first failure and the code of a step of the run that ended in `stop`.
fn stopped(stop: Stop) -> (Text, u8) {
    match stop {
        Stop::Refused { code, reason } if code == test_run::INTERRUPTED => (reason, INTERRUPTED),
        Stop::Refused { reason, .. } | Stop::Fault(reason) => (reason, REJECTED),
    }
}

fn relative(path: &Path, start: &Path) -> Text {
    let names = |path: &Path| -> Vec<Vec<u8>> {
        path.as_os_str()
            .as_bytes()
            .split(|&byte| byte == b'/')
            .filter(|name| !name.is_empty())
            .map(<[u8]>::to_vec)
            .collect()
    };
    let (path, start) = (names(path), names(start));
    let common = path.iter().zip(&start).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<Vec<u8>> = vec![b"..".to_vec(); start.len() - common];
    parts.extend(path[common..].iter().cloned());
    if parts.is_empty() {
        return Text::from(".");
    }
    Text::from_os(OsStr::from_bytes(&parts.join(&b'/')))
}

/// `execute` reads the CPU model. Invalid UTF-8 in `/proc/cpuinfo` ends the role with code 2 ahead
/// of the run directory. `execute` then opens the run directory and goes through these stages in
/// order: the tree record, the host's facts and the platform check, the toolchain and the
/// dependencies, the clean tree, the untracked files outside the artifacts, and the build. It
/// returns 1 for a role that a check ends, with `first_failure` set, and 1 with `first_failure`
/// still null after a successful build; a failed build or step propagates as [`Exit::Stop`].
fn execute(
    carried: &mut Carried<'_>,
    document: &Object,
    options: &Options,
    sources: FactSources<'_>,
) -> Result<u8, Exit> {
    let kernel = sources.kernel;
    let cpu = cpu_model(None, sources.proc, kernel.machine(), kernel.processor())
        .map_err(|error| Stop::Fault(super::making::undecodable(&error)))?;
    let wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let fallback = text!(
        "local-",
        wall.to_string(),
        "-",
        std::process::id().to_string()
    );
    let host = test_run::Host {
        uname: kernel.uname(),
        cpu,
    };
    carried.run.open(&fallback, host)?;
    let Some(Value::Object(environment)) = carried.run.record_mut().get_mut("environment") else {
        return Err(Exit::Stop(Stop::Fault(Text::from(
            "the run's record holds no environment object",
        ))));
    };
    let kept: Vec<(Text, Value)> = environment
        .iter()
        .filter(|(name, _)| !name.starts_with(&Text::from("KESTRIKE_")))
        .cloned()
        .collect();
    *environment = Object::new();
    let mut build_environment = Object::new();
    for (name, value) in kept {
        if BUILD_ENVIRONMENT.iter().any(|listed| name == *listed) {
            build_environment.insert(name.clone(), value.clone());
        }
        environment.insert(name, value);
    }
    carried.run.save()?;
    let name = options
        .platform
        .as_ref()
        .expect("the making refused a role with no platform row");
    let Some(Value::Object(row)) = checked(document, "platforms").get_text(name) else {
        unreachable!("the making refused a platform row the manifest lacks");
    };
    let facts = host_facts(
        sources.proc,
        sources.sys,
        kernel,
        &Value::Object(row.clone()),
    )
    .map_err(|fault| match fault.handled() {
        true => Exit::Stop(Stop::Fault(Text::from(fault.to_string()))),
        false => Exit::Unhandled(Text::from(fault.to_string())),
    })?;
    let revision = carried.recorded("revision")?;
    let dirty = carried.recorded("dirty")?;
    let mut platform = Object::new();
    platform.insert("row", Value::String(name.clone()));
    for (key, value) in row.iter() {
        platform.insert(key.clone(), value.clone());
    }
    let section = carried.section();
    section.insert("revision", revision);
    section.insert("build_environment", Value::Object(build_environment));
    section.insert("host", Value::Object(facts.clone()));
    section.insert("dirty", dirty.clone());
    section.insert("platform", Value::Object(platform));
    let Some(Value::Object(profile)) = checked(document, "profiles").get_text(&options.profile)
    else {
        unreachable!("the making refused a profile the manifest lacks");
    };
    if let Some(defect) = platform_defect(name, row, profile, &facts).map_err(Stop::Fault)? {
        carried.fail(defect);
        return Ok(UNCREDITED);
    }
    carried.run.resolve()?;
    let (toolchain, dependencies) = (
        carried.recorded("toolchain")?,
        carried.recorded("dependencies")?,
    );
    let section = carried.section();
    section.insert("toolchain", toolchain);
    section.insert("dependencies", dependencies);
    if crate::python::truthy(&dirty) {
        carried.fail(Text::from("the role ran from a modified tree"));
        return Ok(UNCREDITED);
    }
    let artifacts = resolved(&options.artifacts)?;
    let here = std::env::current_dir().map_err(|error| Stop::Fault(os_fault(&error, &[])))?;
    let artifacts = Value::String(relative(&artifacts, &here));
    let untracked = carried.recorded("untracked")?;
    let section = carried.section();
    section.insert("untracked", untracked.clone());
    section.insert("artifacts", artifacts.clone());
    let stray = stray_untracked(&untracked, &artifacts).map_err(Stop::Fault)?;
    if !stray.is_empty() {
        carried.fail(text!(
            "the tree holds untracked files ",
            repr(&Value::Array(stray)),
            " outside the artifacts"
        ));
        return Ok(UNCREDITED);
    }
    test_run::build(&mut carried.run)?;
    let executable = carried.recorded("executable")?;
    carried.section().insert("executable", executable);
    Ok(UNCREDITED)
}

/// `install` registers handlers that record the number of a SIGTERM or a SIGINT in [`LANE`],
/// whatever disposition the process inherited, and unblocks the two in the calling thread. The two
/// stay blocked while the handlers register and while `handled` reads each disposition back; the
/// unblock lets a signal pending in the thread arrive. If registration or `handled` fails,
/// `install` returns with both signals still blocked, so a pending signal waits behind the refusal.
///
/// # Errors
///
/// A mask change or a registration fails, or `handled` reads a default or ignored disposition after
/// a registration.
fn install() -> io::Result<()> {
    // SAFETY: `sigemptyset` initializes `set`, and `sigaddset` adds two valid signal numbers to it.
    let set = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        set
    };
    process::mask(libc::SIG_BLOCK, &set)?;
    for signal in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: `Interrupt::record` runs a lock-free compare-exchange and a lock-free bounded
        // increment on the static `LANE`, so the action is async-signal-safe.
        unsafe { signal_hook::low_level::register(signal, move || LANE.record(signal)) }?;
        handled(signal)?;
    }
    process::mask(libc::SIG_UNBLOCK, &set)
}

/// `handled` fails where the disposition of `signal` reads as `SIG_DFL` or `SIG_IGN`.
fn handled(signal: libc::c_int) -> io::Result<()> {
    // SAFETY: `sigaction` with a null new action only writes the present action of `signal` into
    // `old`, a zeroed `sigaction` this frame owns.
    let old = unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(signal, std::ptr::null(), &mut old) != 0 {
            return Err(io::Error::last_os_error());
        }
        old
    };
    if old.sa_sigaction == libc::SIG_DFL || old.sa_sigaction == libc::SIG_IGN {
        return Err(io::Error::other(format!(
            "signal {signal} keeps its default or ignored disposition behind its registration"
        )));
    }
    Ok(())
}

/// `close_on_exec` sets `FD_CLOEXEC` on every descriptor from 3 up and keeps each open, so the role
/// holds a lock it inherited, such as a host reservation, for its own life. A successful `exec`
/// closes each descriptor that has `FD_CLOEXEC` set.
///
/// # Errors
///
/// `close_on_exec` returns the OS error of a failed `close_range`. `CLOSE_RANGE_CLOEXEC` requires
/// Linux 5.11 or later.
fn close_on_exec() -> io::Result<()> {
    // SAFETY: `close_range` with `CLOSE_RANGE_CLOEXEC` changes the flags of the calling process's own
    // descriptors and reads no memory of the caller.
    let status = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3_u32,
            u32::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    };
    if status == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Before the role starts its first child, `started` rejects an ignored SIGCHLD disposition,
/// installs the handlers of SIGTERM and SIGINT, and marks descriptors 3 and above close-on-exec.
fn started(made: Made) -> Result<Made, Short> {
    process::refuse_ignored_sigchld().map_err(|reason| Short::Rejected(Text::from(reason)))?;
    install().map_err(|error| {
        Short::Rejected(text!(
            "the signal handlers cannot be installed: ",
            error.to_string()
        ))
    })?;
    close_on_exec().map_err(|error| {
        Short::Rejected(text!(
            "the descriptors above 2 cannot be set close-on-exec: ",
            error.to_string()
        ))
    })?;
    Ok(made)
}

fn finished(
    carried: &mut Carried<'_>,
    observer: &Observer,
    interrupt: &Interrupt,
    label: &Text,
    code: u8,
) -> u8 {
    let mut code = code;
    if let Some(signal) = interrupt.recorded() {
        carried.fail(text!("interrupted by signal ", signal));
        code = INTERRUPTED;
    }
    if code != 0 {
        carried.fail(text!(
            "no case of ",
            label,
            " ran: this library does not run a role's cases yet"
        ));
    }
    if let Err(error) = ended(observer, code) {
        carried.fail(text!(
            "the role could not record its end: ",
            error.to_string()
        ));
        if code == 0 {
            code = REJECTED;
        }
    }
    if code == 0
        && let Some(signal) = interrupt.recorded()
    {
        carried.fail(text!("interrupted by signal ", signal));
        code = INTERRUPTED;
    }
    carried.section().insert("credited", Value::Bool(code == 0));
    code
}

fn unhandled(err: &mut dyn Write, message: &Text) -> io::Result<u8> {
    err.write_all(format!("hardware-lane: {message}\n").as_bytes())?;
    err.flush()?;
    Ok(1)
}

/// `run` builds the hardware role named by the lane's `run` arguments and returns the exit code: 0
/// for `-h`, with the help on `out`; 1 for a role a check ends or whose build succeeds; 2 for a
/// usage fault, written to `err`, rejected input, a failed step and a failed save of the receipt; 5
/// for a SIGTERM or SIGINT the role's record holds when its steps end. If resolving the artifacts
/// path fails with an error whose `raw_os_error()` is `None`, as for a link loop, or `run` meets an
/// unhandled host fact, `run` writes one line `hardware-lane: <message>` to `err` as its sole
/// failure report and returns 1. `top` contains the default manifest for `--manifest`; the Git
/// probes, Cargo and a relative `--artifacts` use the process's working directory. `sources`
/// supplies the host facts. After `made` and `started` succeed, `run` calls `registry` with the
/// manifest's `profiles`; its error is the role's first failure.
///
/// The caller runs `run` on a thread whose stack holds the walk of `--artifacts` by
/// [`paths::resolve`](crate::paths::resolve), which recurses once for each nested link up to
/// [`paths::DEPTH`](crate::paths::DEPTH) links.
///
/// The caller ignores SIGXFSZ, so a write past the soft file size limit fails with `EFBIG`. The
/// caller is the one waiter of each child `run` starts, from the Git probes through the build, until
/// `run` returns, as [`supervise`](crate::test_run::supervise()) requires; `started` rejects an
/// ignored SIGCHLD disposition. The caller calls
/// `run` at most once in a process, from the one thread that can receive SIGTERM and SIGINT, with no
/// handler of its own installed for either: `started` registers a handler for each signal, which
/// calls `LANE.record(signal)` behind any handler that stands, and both stay registered. A start
/// whose handlers `install` refuses returns with SIGTERM and SIGINT still blocked in the calling
/// thread.
///
/// # Errors
///
/// `run` propagates errors from writing to or flushing `out` or `err`.
pub fn run<E: fmt::Display, W: Write + IsTerminal>(
    top: &Path,
    arguments: &[OsString],
    sources: FactSources<'_>,
    registry: impl FnOnce(&Value) -> Result<Object, E>,
    out: &mut W,
    err: &mut dyn Write,
) -> io::Result<u8> {
    let options = match parsed(top, arguments) {
        Parsed::Run(options) => options,
        Parsed::Help(help) => {
            out.write_all(help.as_bytes())?;
            out.flush()?;
            return Ok(0);
        }
        Parsed::Refused { code, text } => {
            err.write_all(text.as_bytes())?;
            err.flush()?;
            return Ok(code);
        }
    };
    let terminal = out.is_terminal();
    let mut said = Said::new(out, terminal);
    let environ: Environ = std::env::vars_os().collect();
    let made = match made(&options, &environ).and_then(started) {
        Ok(made) => made,
        Err(Short::Rejected(sentence)) => {
            let _ = ended(&lane_observer(&options), REJECTED);
            said.line(&text!("rejected input: ", sentence))?;
            said.finish()?;
            return Ok(REJECTED);
        }
        Err(Short::Unhandled(message)) => return unhandled(err, &message),
    };
    let mut carried = Carried {
        run: Run::new(made.request.clone(), &LANE, &environ),
        receipt: made.receipt.clone(),
    };
    let profiles = made
        .document
        .get("profiles")
        .expect("the making checked the manifest's profiles");
    let mut code = match registry(profiles) {
        Err(error) => {
            carried.fail(Text::from(error.to_string()));
            REJECTED
        }
        Ok(_) => match execute(&mut carried, &made.document, &options, sources) {
            Ok(code) => code,
            Err(Exit::Stop(stop)) => {
                let (reason, code) = stopped(stop);
                carried.fail(reason);
                code
            }
            Err(Exit::Unhandled(message)) => return unhandled(err, &message),
        },
    };
    code = finished(&mut carried, &made.observer, &LANE, &options.label(), code);
    match carried.save() {
        Err(error) => {
            said.line(&text!(
                "rejected input: receipt.json could not be written (",
                error,
                ")"
            ))?;
            code = REJECTED;
        }
        Ok(saved) => {
            let failure = carried
                .section()
                .get("first_failure")
                .map_or_else(|| Text::from("None"), str_of);
            let verdict = match (&options.platform, code) {
                (Some(row), 0) => text!("credited on platform row ", row),
                _ => text!("not credited: ", failure),
            };
            said.line(&text!(options.label(), ": ", verdict))?;
            if let Some(path) = saved {
                err.write_all(
                    format!("receipt: {}\n", Text::from_os(path.as_os_str())).as_bytes(),
                )?;
                err.flush()?;
            }
        }
    }
    said.finish()?;
    Ok(code)
}

#[cfg(test)]
#[path = "entry_tests.rs"]
mod tests;
