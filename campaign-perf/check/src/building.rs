//! `check build <recipe>` publishes `measure`, `kestrike-tools`, and `driver` under [`OUT`].

use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use crate::recipe::{self, Assignment};

/// The checkout-relative directory where `build` publishes the executables.
pub(crate) const OUT: &str = "target/campaign-perf";

/// The checkout-relative path of the driver's manifest.
pub(crate) const DRIVER: &str = "campaign-perf/bench/Cargo.toml";

const PROBE: &str =
    "storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick";

const PROBE_LIMIT: Duration = Duration::from_secs(300);

pub(crate) fn build(top: &Path, recipe: &Path) -> ExitCode {
    match built(top, recipe) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("check build: {reason}");
            ExitCode::from(1)
        }
    }
}

fn built(top: &Path, recipe: &Path) -> Result<(), String> {
    let names: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .collect();
    if let Some(name) = names.iter().find(|name| refused(name)) {
        return Err(format!(
            "the environment sets {name}, which the recipe's block refuses"
        ));
    }
    let assignments = assignments(top, recipe)?;
    if let Some(taken) = assignments.iter().find(|taken| names.contains(&taken.name)) {
        return Err(format!(
            "the environment sets {}, which the measure build line of {} assigns",
            taken.name,
            recipe.display()
        ));
    }
    let held = Link::point(top)?;
    let root = format!("{}/Cargo.toml", held.path);
    let target = directory(&top.join("target"))?;
    let out = directory(&top.join(OUT))?;
    let measure = measure(top, &target, &root, &assignments)?;
    probe(&measure)?;
    publish(&measure, &out.join("measure"))?;
    let tools = [
        "build",
        "--locked",
        "--release",
        "--manifest-path",
        &root,
        "-p",
        "kestrike-tools",
        "--bin",
        "kestrike-tools",
    ];
    cargo(top, &target, &tools, &[])?;
    publish(
        &target.join("release/kestrike-tools"),
        &out.join("kestrike-tools"),
    )?;
    let driven = directory(&target.join("campaign-perf-bench"))?;
    let manifest = format!("{}/{DRIVER}", held.path);
    let driver = [
        "build",
        "--locked",
        "--release",
        "--manifest-path",
        &manifest,
        "--bin",
        "driver",
    ];
    cargo(top, &driven, &driver, &[])?;
    publish(&driven.join("release/driver"), &out.join("driver"))?;
    drop(held);
    Ok(())
}

pub(crate) fn assignments(top: &Path, recipe: &Path) -> Result<Vec<Assignment>, String> {
    let text = fs::read_to_string(top.join(recipe))
        .map_err(|error| format!("{}: cannot be read: {error}", recipe.display()))?;
    recipe::measure_assignments(&text).map_err(|refusal| format!("{}: {refusal}", recipe.display()))
}

pub(crate) fn refused(name: &str) -> bool {
    let target = |end: &str| name.starts_with("CARGO_TARGET_") && name.ends_with(end);
    matches!(
        name,
        "RUSTFLAGS"
            | "CARGO_ENCODED_RUSTFLAGS"
            | "CARGO_BUILD_RUSTFLAGS"
            | "CARGO_INCREMENTAL"
            | "CARGO_BUILD_INCREMENTAL"
            | "CARGO_BUILD_TARGET"
    ) || (name.starts_with("CARGO_PROFILE_")
        && !matches!(
            name,
            "CARGO_PROFILE_DEV_OPT_LEVEL" | "CARGO_PROFILE_DEV_DEBUG"
        ))
        || target("_RUSTFLAGS")
        || target("_LINKER")
        || target("_RUNNER")
}

fn measure(
    top: &Path,
    target: &Path,
    root: &str,
    assignments: &[Assignment],
) -> Result<PathBuf, String> {
    let arguments = [
        "test",
        "--locked",
        "--manifest-path",
        root,
        "-p",
        "kestrike",
        "--lib",
    ];
    let arguments = [&arguments[..], &["--release", "--no-run"]].concat();
    let said = cargo(top, target, &arguments, assignments)?;
    let found: Vec<&str> = said
        .lines()
        .filter_map(|line| {
            line.trim_start()
                .strip_prefix("Executable unittests src/lib.rs (")
        })
        .filter_map(|rest| rest.strip_suffix(')'))
        .collect();
    match found.as_slice() {
        [path] => Ok(top.join(path)),
        _ => Err(format!(
            "the measure build names {} library test executables, not one",
            found.len()
        )),
    }
}

fn cargo(
    top: &Path,
    target: &Path,
    arguments: &[&str],
    assignments: &[Assignment],
) -> Result<String, String> {
    let mut command = Command::new("cargo");
    command
        .args(arguments)
        .current_dir(top)
        .env("CARGO_TARGET_DIR", target)
        .env("CARGO_BUILD_BUILD_DIR", target)
        .env("CARGO_TERM_COLOR", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped());
    for taken in assignments {
        command.env(&taken.name, &taken.value);
    }
    let shown = format!("cargo {}", arguments.join(" "));
    let output = command
        .output()
        .map_err(|error| format!("{shown}: cannot start: {error}"))?;
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    let _ = io::stderr().write_all(said.as_bytes());
    if output.status.success() {
        Ok(said)
    } else {
        Err(format!("{shown} exited {}", output.status))
    }
}

fn probe(measure: &Path) -> Result<(), String> {
    let mut child = Command::new(measure)
        .args(["--ignored", "--exact", PROBE])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("{}: cannot start: {error}", measure.display()))?;
    let deadline = Instant::now() + PROBE_LIMIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{PROBE} ran past {} seconds",
                    PROBE_LIMIT.as_secs()
                ));
            }
            Err(error) => return Err(format!("{PROBE}: cannot be waited on: {error}")),
        }
    };
    let mut said = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        io::Read::read_to_string(&mut stdout, &mut said)
            .map_err(|error| format!("{PROBE}: its output cannot be read: {error}"))?;
    }
    let passed = said
        .lines()
        .filter(|line| line.starts_with("test result: "))
        .eq(said
            .lines()
            .filter(|line| line.starts_with("test result: ok. 1 passed; 0 failed;")));
    let results = said
        .lines()
        .filter(|line| line.starts_with("test result: "))
        .count();
    if status.success() && passed && results == 1 {
        Ok(())
    } else {
        Err(format!(
            "{PROBE} exited {status}, and the measure executable is refused:\n{said}"
        ))
    }
}

fn directory(path: &Path) -> Result<PathBuf, String> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => Ok(path.to_owned()),
        Ok(_) => Err(format!("{} is no directory", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => match fs::create_dir(path) {
            Ok(()) => Ok(path.to_owned()),
            Err(error) => Err(format!("{} cannot be made: {error}", path.display())),
        },
        Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
    }
}

fn publish(built: &Path, published: &Path) -> Result<(), String> {
    let failed = |error: io::Error| format!("{} cannot be published: {error}", published.display());
    let source = fs::File::open(built).map_err(|error| format!("{}: {error}", built.display()))?;
    let found = source.metadata().map_err(failed)?;
    if !found.is_file() {
        return Err(format!("{} is no regular file", built.display()));
    }
    let parent = published
        .parent()
        .ok_or_else(|| failed(io::ErrorKind::InvalidInput.into()))?;
    let name = published.file_name().unwrap_or_default().to_string_lossy();
    let staged = parent.join(format!(".{name}.{}.staged", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o755)
        .open(&staged)
        .map_err(failed)?;
    let copied = io::copy(&mut io::BufReader::new(source), &mut file)
        .and_then(|_| file.set_permissions(fs::Permissions::from_mode(0o755)))
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&staged, published));
    if let Err(error) = copied {
        let _ = fs::remove_file(&staged);
        return Err(failed(error));
    }
    Ok(())
}

const LINK: &str = "CAMPAIGN_PERF_BUILD_LINK";

/// `CAMPAIGN_PERF_BUILD_LINK` names a symlink to one checkout. `Link` holds the exclusive lock of
/// `<link>.lock` until it drops, so one build at a time reads through the link.
struct Link {
    path: String,
    _lock: fs::File,
}

impl Link {
    fn point(top: &Path) -> Result<Self, String> {
        let path = std::env::var(LINK).map_err(|_| format!("{LINK} is unset or not UTF-8"))?;
        let plain = path.starts_with('/')
            && !path.ends_with('/')
            && path
                .split('/')
                .skip(1)
                .all(|part| !matches!(part, "" | "." | ".."));
        if !plain {
            return Err(format!(
                "{LINK} is no absolute path in normal form: {path:?}"
            ));
        }
        let failed = |what: &str, error: io::Error| format!("{LINK} {path}: {what}: {error}");
        let lock = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(format!("{path}.lock"))
            .map_err(|error| failed("its lock file cannot be opened", error))?;
        lock.lock()
            .map_err(|error| failed("its lock cannot be taken", error))?;
        match fs::symlink_metadata(&path) {
            Ok(found) if found.file_type().is_symlink() => {}
            Ok(_) => {
                return Err(format!(
                    "{LINK} {path} stands as an entry other than a link"
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(failed("cannot be read", error)),
        }
        let staged = format!("{path}.{}.staged", std::process::id());
        let top = fs::canonicalize(top)
            .map_err(|error| failed("the checkout cannot be resolved", error))?;
        std::os::unix::fs::symlink(&top, &staged)
            .and_then(|()| fs::rename(&staged, &path))
            .map_err(|error| {
                let _ = fs::remove_file(&staged);
                failed("cannot be pointed at the checkout", error)
            })?;
        Ok(Self { path, _lock: lock })
    }
}
