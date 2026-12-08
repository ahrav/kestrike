//! Role preflight records refusals under the requested identity even when the manifest lacks that role.

use std::cell::OnceCell;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::environment::assignments;
use super::options::{Options, read};
use super::role::Execution;
use crate::args::Parsed;
use crate::environ::Environ;
use crate::fixtures::close;
use crate::hardware_host::{Kernel, Observer, System};
use crate::hardware_lane as hl;
use crate::host_stop::{Delivered, Record};
use crate::json::{Object, Value};
use crate::process::Interrupt;
use crate::test_run::{Request, Run};
use crate::text::{Text, text};
use crate::{paths, shell};

/// `boot` names the file containing the boot identity. Preflight accepts these paths before host inspection.
#[derive(Clone, Copy, Debug)]
pub struct RoleHost<'a> {
    pub proc_root: &'a Path,
    pub sys_root: &'a Path,
    pub kernel: &'a Kernel,
    pub boot: &'a Path,
}

fn observer(args: &Options) -> Observer {
    Observer::new(
        &args.observer,
        &args.episode,
        args.profile.clone(),
        args.role.clone(),
        Duration::from_secs_f64(hl::OBSERVER_SECONDS),
    )
}

/// The caller must verify that `value` is a `Value::Object`.
#[track_caller]
pub(super) fn object(value: &Value) -> &Object {
    let Value::Object(o) = value else {
        unreachable!("checked manifest object")
    };
    o
}

/// Validation establishes that the role's `cases` array holds case objects.
#[track_caller]
pub(super) fn cases(role: &Object) -> &[Value] {
    let Some(Value::Array(entries)) = role.get("cases") else {
        unreachable!("checked nonempty case list")
    };
    entries
}

/// Each predecessor can publish readiness during its last case, after waiting for its own predecessors.
pub(super) fn readiness_wait(profile: &Text, name: &Text, roles: &Object, role: &Value) -> f64 {
    // Each case budgets five lock waits: one each for the final readiness poll, acknowledgement, start, readiness and exit.
    const OBSERVER_OPERATIONS_PER_CASE: f64 = 5.0;
    let mut wait = 0.0;
    hl::predecessors(profile, roles, name, role, |ancestor| {
        wait += cases(object(ancestor))
            .iter()
            .map(|case| {
                let seconds = object(case)
                    .get("deadline")
                    .and_then(super::lane::seconds_of)
                    .expect("checked finite deadline");
                seconds + OBSERVER_OPERATIONS_PER_CASE * hl::OBSERVER_SECONDS
            })
            .sum::<f64>();
    })
    .expect("checked predecessor chain")
    .expect("acyclic role chain");
    wait
}

fn fields<const N: usize>(entries: [(&str, Value); N]) -> Object {
    let mut o = Object::new();
    for (k, v) in entries {
        o.insert(k, v);
    }
    o
}

fn receipt(args: &Options, manifest: Text, file: Value) -> Object {
    let hardware = fields([
        ("profile", Value::String(args.profile.clone())),
        ("role", Value::String(args.role.clone())),
        ("episode", Value::String(Text::from_os(&args.episode))),
        ("attempts_allowed", Value::Integer(1_u64.into())),
        ("retries", Value::Integer(0_u64.into())),
        ("cases", Value::Array(Vec::new())),
        ("first_failure", Value::Null),
        ("credited", Value::Bool(false)),
        ("manifest_sha256", Value::String(manifest)),
        ("environment_file", file),
    ]);
    fields([
        ("envelope", hl::ENVELOPE.clone()),
        ("hardware", Value::Object(hardware)),
    ])
}

pub(super) struct Prepared<'a> {
    pub(super) wait: f64,
    pub(super) environment: Environ,
    pub(super) run: Run<'a>,
    pub(super) run_artifacts: std::path::PathBuf,
    pub(super) run_environ: &'a Environ,
    pub(super) observer: Observer,
    pub(super) receipt: Object,
    pub(super) manifest: Object,
}

#[derive(Debug)]
enum Failure {
    Refused(Text),
    ResolutionFault(String),
}

impl From<Text> for Failure {
    fn from(reason: Text) -> Self {
        Self::Refused(reason)
    }
}

fn artifact_error(error: io::Error) -> Failure {
    let reason = error.to_string();
    if error.raw_os_error() == Some(libc::ELOOP) {
        return Failure::ResolutionFault(reason);
    }
    if error.kind() == io::ErrorKind::Other {
        if let Some(path) = reason.strip_prefix("symlink loop from ") {
            return Failure::ResolutionFault(format!(
                "symlink loop from {}",
                Text::from(path).repr()
            ));
        }
        if reason.starts_with("links nest more than ") {
            return Failure::ResolutionFault(reason.escape_debug().to_string());
        }
    }
    Failure::Refused(Text::from(reason))
}

fn prepare<'a>(
    args: &Options,
    interrupt: &'a Interrupt,
    ambient: &'a OnceCell<Environ>,
) -> Result<Prepared<'a>, Failure> {
    let (document, digest) = hl::read_checked(&args.manifest, close).map_err(|e| match e {
        hl::Error::System(err) => text!(
            "the hardware manifest ",
            Text::from_os(args.manifest.as_os_str()).repr(),
            " cannot be read: ",
            err.to_string()
        ),
        hl::Error::Refused(reason) => reason,
        hl::Error::NoNumber => Text::from(e.to_string()),
    })?;
    let roles = object(document.get("profiles").expect("checked profiles"))
        .get_text(&args.profile)
        .and_then(|p| object(p).get("roles"))
        .map(object);
    let (roles, role) = roles
        .and_then(|rs| Some((rs, rs.get_text(&args.role)?)))
        .ok_or_else(|| {
            text!(
                "no role ",
                args.role.repr(),
                " in profile ",
                args.profile.repr()
            )
        })?;
    let platforms = object(document.get("platforms").expect("checked platforms"));
    if !args
        .platform
        .as_ref()
        .is_some_and(|p| platforms.get_text(p).is_some())
    {
        return Err(Text::from(
            hl::platform_refusal(args.platform.as_ref(), hl::PLATFORM_NAMED_BY).to_string(),
        )
        .into());
    }
    if let Some(controller) = &args.controller {
        let words = shell::split(controller).map_err(|e| {
            text!(
                "--controller is not a shell command: ",
                match e {
                    shell::Error::UnclosedQuotation => "No closing quotation",
                    shell::Error::TrailingBackslash => "No escaped character",
                }
            )
        })?;
        if words.is_empty() {
            return Err(Text::from("--controller names no command").into());
        }
    }
    let wait = readiness_wait(&args.profile, &args.role, roles, role);
    let ambient = ambient.get_or_init(|| std::env::vars_os().collect());
    let mut environment = ambient.clone();
    let file = match &args.environment {
        Some(path) => {
            let values = assignments(path, object(role), &text!(&args.profile, "/", &args.role))?;
            environment.retain(|(k, _)| !k.to_str().is_some_and(|k| values.pairs.contains_key(k)));
            environment.extend(values.pairs.into_iter().map(|(k, v)| (k.into(), v.into())));
            Value::Object(fields([
                ("path", Value::String(Text::from_os(path.as_os_str()))),
                ("sha256", Value::String(values.digest)),
            ]))
        }
        None => Value::Null,
    };
    let request = request(args)?;
    let run_artifacts = request.artifacts.clone();
    let run = Run::new(request, interrupt, ambient);
    Ok(Prepared {
        wait,
        environment,
        run,
        run_artifacts,
        run_environ: ambient,
        observer: observer(args),
        receipt: receipt(args, digest, file),
        manifest: document,
    })
}

fn request(args: &Options) -> Result<Request, Failure> {
    if args.artifacts.as_os_str().as_bytes().contains(&0) {
        return Err(Text::from("the artifacts path contains NUL").into());
    }
    Ok(Request {
        test: args.role.clone(),
        package: Text::from("kestrike"),
        cargo: args.cargo.clone(),
        artifacts: paths::resolve(&args.artifacts).map_err(artifact_error)?,
        run_id: args.run_id.clone(),
        lane: format!("hardware-{}-{}", args.profile, args.role),
    })
}

/// `behind_the_lane` makes SIGTERM and SIGINT record into `interrupt` whatever disposition the
/// process inherited, refuses a start with SIGCHLD ignored, and marks every descriptor above 2
/// close-on-exec, so a child closes an inherited sweep reservation at its exec.
fn behind_the_lane(interrupt: &'static Interrupt) -> Result<(), Text> {
    for signal in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: `Interrupt::record` runs a lock-free compare-exchange and a lock-free bounded
        // increment, so the action is async-signal-safe.
        unsafe { signal_hook::low_level::register(signal, move || interrupt.record(signal)) }
            .map_err(|error| text!("the signal handlers are not installed: ", error.to_string()))?;
    }
    crate::process::refuse_ignored_sigchld().map_err(Text::from)?;
    const ZERO: libc::c_long = 0;
    let last = libc::c_long::from(libc::c_int::MAX);
    let flags = libc::c_long::from(libc::CLOSE_RANGE_CLOEXEC as libc::c_int);
    // SAFETY: `close_range` reads its three integer arguments and touches no memory; the six
    // `c_long` words are the number musl's `syscall` reads.
    let closed = unsafe { libc::syscall(libc::SYS_close_range, 3, last, flags, ZERO, ZERO, ZERO) };
    if closed == -1 {
        let error = io::Error::last_os_error();
        return Err(text!(
            "the inherited descriptors cannot be marked close-on-exec: ",
            error.to_string()
        ));
    }
    Ok(())
}

pub(super) fn written(stream: &mut dyn Write, bytes: &[u8], code: u8) -> io::Result<u8> {
    stream.write_all(bytes)?;
    stream.flush()?;
    Ok(code)
}

/// Pass the words after `run`. Help returns 0 on `out`; usage faults return 2 on `err`.
/// `top` supplies the default manifest; relative artifacts resolve from the working directory.
/// The platform defaults from the environment and the episode from wall time and PID.
/// Appending `end` can create its directory and log. Allow an 8 MiB calling stack for
/// [`paths::DEPTH`] nested links. A stack overflow aborts the process before `end`.
/// A resolver loop or nesting fault returns 1 on `err`. Other preparation errors attempt an `end`
/// with status 2. An encodable refusal then returns 2 on `out`; an unencodable one returns 1 on `err`.
/// The manifest, role file and existing observer log must fit in memory. The caller trusts their
/// directories and ignores `SIGXFSZ` for observer writes. The observer timeout bounds the lock wait.
/// Behind a successful preparation `run` records SIGTERM and SIGINT into its interrupt, refuses an
/// ignored SIGCHLD, marks each inherited descriptor above 2 close-on-exec, and runs the role with the
/// rows `registry` returns for the manifest's `profiles`; an `Err` of `registry` is the role's first
/// failure with code 2.
///
/// # Errors
///
/// Returns a failed write or flush of either output stream.
pub fn run<E: std::fmt::Display>(
    top: &Path,
    arguments: &[OsString],
    host: &RoleHost<'_>,
    registry: impl FnOnce(&Value) -> Result<Object, E>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<u8> {
    const REJECTED: u8 = 2;
    let args = match read(top, arguments, || (SystemTime::now(), std::process::id())) {
        Parsed::Run(args) => args,
        Parsed::Help(help) => return written(out, help.as_bytes(), 0),
        Parsed::Refused { code, text } => return written(err, text.as_bytes(), code),
    };
    let ambient = OnceCell::new();
    let interrupt: &'static Interrupt = Box::leak(Box::new(Interrupt::new()));
    let reason = match prepare(&args, interrupt, &ambient) {
        Ok(prepared) => match behind_the_lane(interrupt) {
            Ok(()) => {
                let mut execution = Execution::new(&args, host, prepared, interrupt);
                let profiles = execution
                    .prepared
                    .manifest
                    .get("profiles")
                    .expect("checked profiles")
                    .clone();
                let ended = match registry(&profiles) {
                    Ok(rows) => {
                        execution.rows = rows;
                        execution.execute()
                    }
                    Err(error) => Err(execution.faulted(Text::from(error.to_string())).into()),
                };
                return execution.finish(ended, out, err);
            }
            Err(reason) => reason,
        },
        Err(Failure::Refused(reason)) => reason,
        Err(Failure::ResolutionFault(reason)) => {
            return written(err, format!("hardware-lane: {reason}\n").as_bytes(), 1);
        }
    };
    let observer = observer(&args);
    let status = fields([("status", Value::Integer(u64::from(REJECTED).into()))]);
    let _ = observer.append(
        &mut System,
        &mut Record::new(&Delivered::new()),
        "end",
        status,
    );
    let line = text!("rejected input: ", reason, "\n");
    match line.to_os() {
        Some(bytes) => written(out, bytes.as_bytes(), REJECTED),
        None => written(
            err,
            b"hardware-lane: the refusal line is not encodable\n",
            1,
        ),
    }
}

#[cfg(test)]
#[path = "entry_tests.rs"]
mod tests;
