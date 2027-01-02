//! The measure build and what the tool reads of its output. [`compiled`] starts Cargo once in the start
//! tree with the install tick's variable at `shipped`, keeps Cargo's standard error in the start tree's
//! `target/measure-build.log`, and reads two things of it: that the library's test target was compiled
//! by one compiler line that sets the codegen units once, to 1 ([`one_unit`]), and the one executable
//! the build names ([`executable`]). It reads the lines Cargo displays and nothing else: it sees no
//! argument a line does not show, and none that a compiler wrapper passes on to the compiler.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use regex::Regex;

use super::environment::TICK;
use super::kind::Kind;
use crate::environ::{Environ, set};
use crate::git::spawned;
use crate::process::{Overlong, spawned_hooked};
use crate::tools::lane_supervise;

/// The name of the build's log in the start tree's `target` directory.
pub(super) const BUILD_LOG: &str = "measure-build.log";

/// How many of the log's last lines a failed build writes to the caller's standard error.
const SHOWN: usize = 40;

const LIMIT: &str = "6h";

/// `ended_with_parent` has the kernel send the process of `command` SIGTERM when the thread that
/// starts it ends, and ends that process ahead of its `exec` where the starting process is gone by
/// then. The build's supervisor starts with it, here and in the tool `start-form-overlays`, so the
/// death of the tool's process sends the supervisor SIGTERM. That delivery proves no end of the
/// build: a supervisor that does not act on SIGTERM leaves the build running.
pub(crate) fn ended_with_parent(command: &mut Command) {
    // SAFETY: `getpid` takes no argument and cannot fail.
    let parent = unsafe { libc::getpid() };
    // SAFETY: the hook runs in the forked child before `exec` and calls `prctl`, `getppid` and
    // `_exit`. The hook reads the child's copy of `parent`.
    unsafe {
        command.pre_exec(move || {
            let (death, unused): (libc::c_ulong, libc::c_ulong) =
                (libc::SIGTERM as libc::c_ulong, 0);
            if libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

/// A setting of the codegen units as it opens an argument, behind a space: `-C`, `--C` or
/// `--codegen` with `codegen-units=` or `codegen_units=` behind one space or one equals sign, or the
/// short form with that text joined to it, where the short form may close a group of short options.
const UNITS: &str = " ((-[A-Za-z]*C|--C|--codegen)[ =]|-[A-Za-z]*C)codegen[-_]units=[^ `]*";

/// The one setting a line of the library's test target must show.
const ONE_UNIT: &str = " -C codegen-units=1";

/// What the tool keeps of a build that passed its reads.
pub(super) struct Compiled {
    pub(super) executable: PathBuf,
    /// The line `rustc --version` prints in the start tree.
    pub(super) version: String,
}

/// `one_unit` reads the build's `log` for the compiler lines of the library's test target of
/// `package`, the lines that hold ` --crate-name PACKAGE ` and ` --test ` behind it, and passes where
/// there is one such line whose arguments, the text behind its first ` --crate-name PACKAGE `, hold
/// one setting of the codegen units, ` -C codegen-units=1`. A second setting is refused in each
/// spelling of [`UNITS`], also where it repeats the value 1. The same text behind another character
/// than a space is no setting.
///
/// # Errors
///
/// `the library's test target was not compiled once at one codegen unit: N line(s),SETTINGS`, with
/// the count of such lines and the settings read, each behind a comma.
pub(super) fn one_unit(package: &str, log: &str) -> Result<(), String> {
    let named = format!(" --crate-name {package} ");
    let lines: Vec<&str> = log
        .split('\n')
        .filter(|line| {
            line.split_once(named.as_str())
                .is_some_and(|(_, behind)| behind.contains(" --test "))
        })
        .collect();
    let setting = Regex::new(UNITS).expect("the pattern of a setting parses");
    let mut settings = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let arguments = match (at, line.split_once(named.as_str())) {
            (0, Some((_, behind))) => format!(" {behind}"),
            _ => (*line).to_owned(),
        };
        settings.extend(
            setting
                .find_iter(&arguments)
                .map(|found| found.as_str().to_owned()),
        );
    }
    match (lines.len(), settings.as_slice()) {
        (1, [one]) if one == ONE_UNIT => Ok(()),
        (count, _) => Err(format!(
            "the library's test target was not compiled once at one codegen unit: {count} line(s),{}",
            settings.join(",")
        )),
    }
}

/// `executable` returns the one path the build's `log` names as its executable: the text between
/// backticks on a line that holds, behind spaces alone, the word `Executable`, a space and that text
/// to the line's end. A relative path is read against `tree`, the build's working directory.
///
/// # Errors
///
/// `the build named no one executable` where the log holds no such line or several, or the path
/// names no regular file with an execute bit.
pub(super) fn executable(log: &str, tree: &Path) -> Result<PathBuf, String> {
    let named = Regex::new("^ *Executable `(.*)`$").expect("the pattern of the line parses");
    let mut paths = log
        .split('\n')
        .filter_map(|line| Some(named.captures(line)?.get(1)?.as_str()));
    let runs = |path: &PathBuf| {
        fs::metadata(path)
            .is_ok_and(|entry| entry.is_file() && entry.permissions().mode() & 0o111 != 0)
    };
    match (paths.next(), paths.next()) {
        (Some(one), None) if !one.is_empty() => Some(tree.join(one)).filter(runs),
        _ => None,
    }
    .ok_or_else(|| "the build named no one executable".to_owned())
}

/// `version` returns the one line that `rustc --version` prints in `tree`.
fn version(tree: &Path, children: &Environ) -> Result<String, String> {
    let started = spawned(children, "rustc", |rustc| {
        rustc.arg("--version").current_dir(tree);
        rustc.stdin(Stdio::null()).stdout(Stdio::piped());
        Ok(())
    });
    let printed = started
        .and_then(|rustc| rustc.wait_with_output())
        .ok()
        .filter(|ran| ran.status.success())
        .and_then(|ran| String::from_utf8(ran.stdout).ok());
    let line = printed.as_deref().map(str::trim_end).unwrap_or_default();
    match line.is_empty() || line.contains('\n') {
        true => Err("the compiler states no version".to_owned()),
        false => Ok(line.to_owned()),
    }
}

/// `compiled` builds the library's test target of the kind's package in `tree`, in release, with
/// the tracked lock and Cargo's verbose output, and returns the executable the build names with the
/// compiler's version. Cargo starts in `children` with the install tick's variable at `shipped`,
/// its standard output on this process's standard error and its standard error in the build's log.
///
/// # Errors
///
/// `the measure build failed`, behind the log's last 40 lines on `said`, for a Cargo that does not
/// start or exits with a failure; the path and the error's kind for a log that cannot be made or
/// read; the refusals of [`one_unit`] and [`executable`]; and `the compiler states no version` where
/// `rustc --version` fails in `tree` or prints another count of lines than one.
pub(super) fn compiled(
    kind: &Kind<'_>,
    [top, tree]: [&Path; 2],
    children: &Environ,
    image: &OsStr,
    said: &mut dyn Write,
) -> Result<Compiled, String> {
    let target = tree.join("target");
    let path = target.join(BUILD_LOG);
    let failed = |error: &io::Error| format!("{}: {:?}", path.display(), error.kind());
    fs::create_dir_all(&target).map_err(|error| failed(&error))?;
    let log = File::create(&path).map_err(|error| failed(&error))?;
    let shown = io::stderr().as_fd().try_clone_to_owned();
    let shown = shown.map_err(|error| format!("standard error: {:?}", error.kind()))?;
    let mut build = children.clone();
    set(&mut build, TICK.0, TICK.1.into());
    // The build proceeds even if writing the log path to `said` fails.
    let _ = writeln!(
        said,
        "{}: the build's lines go to {}; it writes nothing here for tens of minutes",
        super::NAME,
        path.display()
    );
    let started = spawned_hooked(image, &build, Overlong::Refused, &mut |supervisor| {
        supervisor.arg(top);
        supervisor.args([lane_supervise::NAME, "--drain", LIMIT]);
        supervisor.args(["cargo", "test", "--locked", "--release", "-p", kind.package]);
        supervisor
            .args(["--lib", "--no-run", "-v"])
            .current_dir(tree);
        supervisor.stdin(Stdio::null()).stdout(shown.try_clone()?);
        supervisor.stderr(log.try_clone()?);
        ended_with_parent(supervisor);
        Ok(())
    });
    drop(log);
    let built = started
        .and_then(|mut supervisor| supervisor.wait())
        .is_ok_and(|ended| ended.success());
    let bytes = fs::read(&path).map_err(|error| failed(&error))?;
    let text = String::from_utf8_lossy(&bytes);
    if !built {
        let lines: Vec<&str> = text.lines().collect();
        let last = lines[lines.len().saturating_sub(SHOWN)..].join("\n");
        // The refusal follows whether or not the caller's standard error took the lines.
        let _ = writeln!(said, "{last}");
        return Err("the measure build failed".to_owned());
    }
    one_unit(kind.package, &text)?;
    let executable = executable(&text, tree)?;
    let version = version(tree, children)?;
    Ok(Compiled {
        executable,
        version,
    })
}
