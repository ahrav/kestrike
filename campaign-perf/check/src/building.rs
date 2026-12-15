use std::fs;
use std::io::{self, BufRead as _, Read as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::recipe::{self, Assignment};

pub(crate) const OUT: &str = "target/campaign-perf";

pub(crate) const DRIVER: &str = "campaign-perf/bench/Cargo.toml";

pub(crate) const NAMES: [&str; 3] = ["measure", "kestrike-tools", "driver"];

pub(crate) const LINK: &str = "CAMPAIGN_PERF_BUILD_LINK";

const PROBE: &str =
    "storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick";

const MEASURE_CASE: &str = "storage::device::spdk::hardware_tests::cell::measure::measure: test";

const ARMED: [&str; 2] = [
    "an_armed_refusal_fails_the_thread_s_next_allocation_or_growth_once_and_counts_it",
    "a_flush_whose_key_reservation_is_refused_writes_its_rows_once_and_its_phase_closes_with_no_compared_sum",
];

const RUN_LIMIT: Duration = Duration::from_secs(300);
const OUTPUT_LIMIT: usize = 65536;
const LISTING_LIMIT: usize = 64 << 20;

const LOCK_LIMIT: Duration = Duration::from_secs(1800);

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
    let path = std::env::var(LINK).map_err(|_| format!("{LINK} is unset or not UTF-8"))?;
    let held = Link::point(&path, top, LOCK_LIMIT)?;
    let target = directory(&top.join("target"))?;
    let out = directory(&top.join(OUT))?;
    unpublish(&out)?;
    let root = format!("{}/Cargo.toml", held.path);
    let tools_arguments = [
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
    let manifest = format!("{}/{DRIVER}", held.path);
    let driver_arguments = [
        "build",
        "--locked",
        "--release",
        "--manifest-path",
        &manifest,
        "--bin",
        "driver",
    ];
    let driver_target = directory(&target.join("campaign-perf-bench"))?;
    let built = measure(top, &target, &root, &assignments, &held)?;
    let measure = Staged::copy(&built, &out, NAMES[0])?;
    probe(&measure.path)?;
    unarmed(&measure.path)?;
    cargo(top, &target, &tools_arguments, &[], &held)?;
    let tools = Staged::copy(&target.join("release/kestrike-tools"), &out, NAMES[1])?;
    cargo(top, &driver_target, &driver_arguments, &[], &held)?;
    let driver = Staged::copy(&driver_target.join("release/driver"), &out, NAMES[2])?;
    for staged in [measure, tools, driver] {
        staged.publish()?;
    }
    sync_directory(&out)?;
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
    held: &Link,
) -> Result<PathBuf, String> {
    let arguments = [
        "test",
        "--locked",
        "--manifest-path",
        root,
        "-p",
        "kestrike",
        "--lib",
        "--release",
        "--no-run",
    ];
    let said = cargo(top, target, &arguments, assignments, held)?;
    executable(&said).map(|path| top.join(path))
}

pub(crate) fn executable(said: &str) -> Result<&str, String> {
    let found: Vec<&str> = said
        .lines()
        .filter_map(|line| {
            line.trim_start()
                .strip_prefix("Executable unittests src/lib.rs (")
        })
        .filter_map(|rest| rest.strip_suffix(')'))
        .collect();
    match found.as_slice() {
        [path] => Ok(path),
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
    held: &Link,
) -> Result<String, String> {
    let shown = format!("cargo {}", arguments.join(" "));
    let held_input = held
        .lock
        .try_clone()
        .map_err(|error| format!("{shown}: {error}"))?;
    let mut command = Command::new("cargo");
    command
        .args(arguments)
        .current_dir(top)
        .env("CARGO_TARGET_DIR", target)
        .env("CARGO_BUILD_BUILD_DIR", target)
        .env("CARGO_TERM_COLOR", "never")
        .env("CARGO_TERM_QUIET", "false")
        .env("CARGO_TERM_VERBOSE", "false")
        .stdin(Stdio::from(held_input))
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped());
    for taken in assignments {
        command.env(&taken.name, &taken.value);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("{shown}: cannot start: {error}"))?;
    let mut said = String::new();
    if let Some(stderr) = child.stderr.take() {
        for line in io::BufReader::new(stderr).lines() {
            let line =
                line.map_err(|error| format!("{shown}: its output cannot be read: {error}"))?;
            eprintln!("{line}");
            if line.trim_start().starts_with("Executable ") {
                said.push_str(&line);
                said.push('\n');
            }
        }
    }
    let status = child
        .wait()
        .map_err(|error| format!("{shown}: cannot be waited on: {error}"))?;
    if status.success() {
        Ok(said)
    } else {
        Err(format!("{shown} exited {status}"))
    }
}

fn probe(measure: &Path) -> Result<(), String> {
    let (status, said) = bounded(measure, &["--ignored", "--exact", PROBE], OUTPUT_LIMIT)?;
    if probed(status.success(), &said) {
        Ok(())
    } else {
        Err(format!(
            "{PROBE} exited {status}, and the measure executable is refused:\n{said}"
        ))
    }
}

pub(crate) fn probed(success: bool, said: &str) -> bool {
    let results: Vec<&str> = said
        .lines()
        .filter(|line| line.starts_with("test result: "))
        .collect();
    success
        && matches!(results.as_slice(), [only] if only.starts_with("test result: ok. 1 passed; 0 failed;"))
}

fn unarmed(measure: &Path) -> Result<(), String> {
    let (status, said) = bounded(measure, &["--list"], LISTING_LIMIT)?;
    if !status.success() {
        return Err(format!("{} --list exited {status}", measure.display()));
    }
    listed(&said)
}

pub(crate) fn listed(said: &str) -> Result<(), String> {
    if !said.lines().any(|line| line == MEASURE_CASE) {
        return Err(format!(
            "the measure executable lists no case {MEASURE_CASE:?}"
        ));
    }
    match ARMED.iter().find(|armed| said.contains(*armed)) {
        Some(armed) => Err(format!(
            "the measure executable lists the armed case {armed}"
        )),
        None => Ok(()),
    }
}

pub(crate) fn bounded(
    program: &Path,
    arguments: &[&str],
    limit: usize,
) -> Result<(ExitStatus, String), String> {
    let shown = format!("{} {}", program.display(), arguments.join(" "));
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("{shown}: cannot start: {error}"))?;
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let (mut said, mut above) = (Vec::new(), false);
        let read = stdout.map(|mut stdout| -> io::Result<()> {
            let mut chunk = [0u8; 8192];
            loop {
                let count = stdout.read(&mut chunk)?;
                if count == 0 {
                    return Ok(());
                }
                let room = limit.saturating_sub(said.len()).min(count);
                said.extend_from_slice(&chunk[..room]);
                above |= room < count;
            }
        });
        (read.transpose(), said, above)
    });
    let deadline = Instant::now() + RUN_LIMIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{shown} ran past {} seconds", RUN_LIMIT.as_secs()));
            }
            Err(error) => return Err(format!("{shown}: cannot be waited on: {error}")),
        }
    };
    let (read, said, above) = reader
        .join()
        .map_err(|_| format!("{shown}: the reader of its output panicked"))?;
    read.map_err(|error| format!("{shown}: its output cannot be read: {error}"))?;
    if above {
        return Err(format!("{shown}: its output runs above {limit} bytes"));
    }
    let said = String::from_utf8(said).map_err(|_| format!("{shown}: its output is not UTF-8"))?;
    Ok((status, said))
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

fn sync_directory(path: &Path) -> Result<(), String> {
    fs::File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("{} cannot be synced: {error}", path.display()))
}

pub(crate) fn unpublish(out: &Path) -> Result<(), String> {
    for name in NAMES {
        let path = out.join(name);
        match fs::symlink_metadata(&path) {
            Ok(found) if found.is_dir() => {
                return Err(format!("{} is a directory", path.display()));
            }
            Ok(_) => fs::remove_file(&path)
                .map_err(|error| format!("{} cannot be removed: {error}", path.display()))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{} cannot be read: {error}", path.display())),
        }
    }
    sync_directory(out)
}

pub(crate) struct Staged {
    pub(crate) path: PathBuf,
    published: PathBuf,
    kept: bool,
}

impl Staged {
    pub(crate) fn copy(built: &Path, out: &Path, name: &str) -> Result<Self, String> {
        let published = out.join(name);
        let path = out.join(format!(".{name}.staged"));
        let shown = published.display().to_string();
        let failed = |error: io::Error| format!("{shown} cannot be staged: {error}");
        let source =
            fs::File::open(built).map_err(|error| format!("{}: {error}", built.display()))?;
        if !source.metadata().map_err(failed)?.is_file() {
            return Err(format!("{} is no regular file", built.display()));
        }
        match fs::symlink_metadata(&path) {
            Ok(found) if found.is_dir() => {
                return Err(format!("{} is a directory", path.display()));
            }
            Ok(_) => fs::remove_file(&path).map_err(failed)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(failed(error)),
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&path)
            .map_err(failed)?;
        let staged = Self {
            path,
            published,
            kept: false,
        };
        io::copy(&mut io::BufReader::new(source), &mut file)
            .and_then(|_| file.set_permissions(fs::Permissions::from_mode(0o755)))
            .and_then(|()| file.sync_all())
            .map_err(failed)?;
        Ok(staged)
    }

    pub(crate) fn publish(mut self) -> Result<(), String> {
        fs::rename(&self.path, &self.published).map_err(|error| {
            format!("{} cannot be published: {error}", self.published.display())
        })?;
        self.kept = true;
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.kept {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(crate) struct Link {
    pub(crate) path: String,
    lock: fs::File,
}

impl Link {
    pub(crate) fn point(path: &str, top: &Path, limit: Duration) -> Result<Self, String> {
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
        let lock_path = format!("{path}.lock");
        let before = match fs::symlink_metadata(&lock_path) {
            Ok(found) if found.is_file() => Some((found.dev(), found.ino())),
            Ok(_) => return Err(format!("{LINK} {path}: {lock_path} is no regular file")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(failed("its lock file cannot be read", error)),
        };
        let lock = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&lock_path)
            .map_err(|error| failed("its lock file cannot be opened", error))?;
        let opened = lock
            .metadata()
            .map_err(|error| failed("its lock file cannot be read", error))?;
        let now = fs::symlink_metadata(&lock_path)
            .map_err(|error| failed("its lock file cannot be read", error))?;
        let same = now.is_file() && (opened.dev(), opened.ino()) == (now.dev(), now.ino());
        if !same || before.is_some_and(|before| before != (opened.dev(), opened.ino())) {
            return Err(format!(
                "{LINK} {path}: {lock_path} changed while it was opened"
            ));
        }
        let deadline = Instant::now() + limit;
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(fs::TryLockError::WouldBlock) => {
                    return Err(format!(
                        "{LINK} {path}: another build held {lock_path} for {} seconds",
                        limit.as_secs()
                    ));
                }
                Err(fs::TryLockError::Error(error)) => {
                    return Err(failed("its lock cannot be taken", error));
                }
            }
        }
        match fs::symlink_metadata(path) {
            Ok(found) if found.file_type().is_symlink() => {}
            Ok(_) => {
                return Err(format!(
                    "{LINK} {path} stands as an entry other than a link"
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(failed("cannot be read", error)),
        }
        let staged = format!("{path}.staged");
        let top = fs::canonicalize(top)
            .map_err(|error| failed("the checkout cannot be resolved", error))?;
        match fs::symlink_metadata(&staged) {
            Ok(found) if found.is_dir() => {
                return Err(format!("{LINK} {path}: {staged} is a directory"));
            }
            Ok(_) => fs::remove_file(&staged)
                .map_err(|error| failed("its staged name cannot be removed", error))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(failed("its staged name cannot be read", error)),
        }
        std::os::unix::fs::symlink(&top, &staged)
            .and_then(|()| fs::rename(&staged, path))
            .map_err(|error| {
                let _ = fs::remove_file(&staged);
                failed("cannot be pointed at the checkout", error)
            })?;
        Ok(Self {
            path: path.to_owned(),
            lock,
        })
    }
}
