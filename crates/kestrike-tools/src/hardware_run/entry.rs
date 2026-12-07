//! Input refusals use the requested identity even when the manifest declares a different role.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use super::environment::assignments;
use super::options::{Options, read};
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

pub(super) fn object(value: &Value) -> &Object {
    let Value::Object(o) = value else {
        unreachable!("checked manifest object")
    };
    o
}

pub(super) fn cases(role: &Object) -> &[Value] {
    let Some(Value::Array(entries)) = role.get("cases") else {
        unreachable!("checked nonempty case list")
    };
    entries
}

fn readiness_wait(args: &Options, roles: &Object, role: &Value) -> f64 {
    const OBSERVER_OPERATIONS_PER_CASE: f64 = 5.0;
    let mut wait = 0.0;
    hl::predecessors(&args.profile, roles, &args.role, role, |ancestor| {
        wait += cases(object(ancestor))
            .iter()
            .map(|case| {
                let seconds = match object(case).get("deadline") {
                    Some(Value::Integer(n)) => n
                        .to_string()
                        .parse::<f64>()
                        .expect("checked finite deadline"),
                    Some(Value::Float(n)) => *n,
                    _ => unreachable!("checked numeric deadline"),
                };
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

struct Prepared<'a> {
    _wait: f64,
    _environment: Environ,
    _run: Run<'a>,
    observer: Observer,
    _receipt: Object,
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

/// A resolver fault carries `Other`; its opening words distinguish a link loop or a nesting limit from a refused input.
fn artifact_error(error: io::Error) -> Failure {
    let reason = error.to_string();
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
    ambient: &'a mut Environ,
) -> Result<Prepared<'a>, Failure> {
    let (document, digest) = hl::read_checked(&args.manifest, close).map_err(|e| match e {
        hl::Error::System(err) => text!(
            "the hardware manifest ",
            Text::from_os(args.manifest.as_os_str()).repr(),
            " cannot be read: ",
            err.to_string()
        ),
        hl::Error::Refused(reason) => reason,
        hl::Error::NoNumber => unreachable!("manifest errors are system errors or refusals"),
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
    let wait = readiness_wait(args, roles, role);
    *ambient = std::env::vars_os().collect();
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
    let request = Request {
        test: args.role.clone(),
        package: Text::from("kestrike"),
        cargo: args.cargo.clone(),
        artifacts: paths::resolve(&args.artifacts).map_err(artifact_error)?,
        run_id: args.run_id.clone(),
        lane: format!("hardware-{}-{}", args.profile, args.role),
    };
    Ok(Prepared {
        _wait: wait,
        _environment: environment,
        _run: Run::new(request, interrupt, ambient),
        observer: observer(args),
        _receipt: receipt(args, digest, file),
    })
}

/// The caller trusts the named directories and ignores `SIGXFSZ` for observer writes.
/// A successful preparation ends with a refusal before the run directory opens.
///
/// # Errors
///
/// Returns a failed write or flush of either output stream.
pub fn run<E>(
    top: &Path,
    arguments: &[OsString],
    _host: &RoleHost<'_>,
    _registry: impl FnOnce(&Value) -> Result<(), E>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<u8> {
    let args = match read(top, arguments) {
        Parsed::Run(args) => args,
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
    let mut ambient = Environ::new();
    let interrupt = Interrupt::new();
    let (observer, reason) = match prepare(&args, &interrupt, &mut ambient) {
        Ok(lane) => (
            lane.observer,
            Text::from("this library does not run a role past its lane yet"),
        ),
        Err(Failure::Refused(reason)) => (observer(&args), reason),
        Err(Failure::ResolutionFault(reason)) => {
            writeln!(err, "hardware-lane: {reason}")?;
            err.flush()?;
            return Ok(1);
        }
    };
    let status = fields([("status", Value::Integer(2_u64.into()))]);
    let _ = observer.append(
        &mut System,
        &mut Record::new(&Delivered::new()),
        "end",
        status,
    );
    let line = text!("rejected input: ", reason, "\n");
    match line.to_os() {
        Some(bytes) => out.write_all(bytes.as_bytes())?,
        None => out.write_all(line.to_string().as_bytes())?,
    }
    out.flush()?;
    Ok(2)
}

#[cfg(test)]
#[path = "entry_tests.rs"]
mod tests;
