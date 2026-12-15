use std::fs;
use std::io::{self, BufRead as _, Read as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::custody::{self, Lock};
use crate::recipe::{self, Assignment};

pub(crate) const OUT: &str = "target/campaign-perf";

pub(crate) const DRIVER: &str = "campaign-perf/bench/Cargo.toml";

pub(crate) const MEASURE_NAME: &str = "measure";

pub(crate) const TOOLS_NAME: &str = "kestrike-tools";

pub(crate) const DRIVER_NAME: &str = "driver";

pub(crate) const NAMES: [&str; 3] = [MEASURE_NAME, TOOLS_NAME, DRIVER_NAME];

pub(crate) const LINK: &str = "CAMPAIGN_PERF_BUILD_LINK";

const PROBE: &str =
    "storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick";

const MEASURE_CASE: &str = "storage::device::spdk::hardware_tests::cell::measure::measure: test";

const ARMED: [&str; 2] = [
    "an_armed_refusal_fails_the_thread_s_next_allocation_or_growth_once_and_counts_it",
    "a_flush_whose_key_reservation_is_refused_writes_its_rows_once_and_its_phase_closes_with_no_compared_sum",
];

pub(crate) const RUN_LIMIT: Duration = Duration::from_secs(300);
pub(crate) const OUTPUT_LIMIT: usize = 65536;
const LISTING_LIMIT: usize = 64 << 20;

const LOCK_LIMIT: Duration = Duration::from_secs(1800);

pub(crate) fn build(top: &Path, recipe: &Path, survey: bool) -> ExitCode {
    match built(top, recipe, survey) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("check build: {reason}");
            ExitCode::from(1)
        }
    }
}

pub(crate) fn built(top: &Path, recipe: &Path, survey: bool) -> Result<(), String> {
    let target = directory(&top.join("target"))?;
    let out = directory(&top.join(OUT))?;
    unpublish(&out)?;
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
    let root = format!("{}/Cargo.toml", held.path);
    let tools_arguments = [
        "build",
        "--locked",
        "--release",
        "--message-format=json-render-diagnostics",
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
        "--message-format=json-render-diagnostics",
        "--manifest-path",
        &manifest,
        "--bin",
        "driver",
    ];
    let built = measure(top, &target, &root, &assignments, &held)?;
    let measure = Staged::copy(&built, &out, MEASURE_NAME)?;
    probe(&measure.path)?;
    unarmed(&measure.path)?;
    let said = cargo(top, &target, &tools_arguments, &[], &held)?;
    let tools = Staged::copy(&artifact(&said.artifacts)?, &out, TOOLS_NAME)?;
    finish(&out, vec![measure, tools], &held, || {
        if survey {
            return Ok(None);
        }
        bench(top)?;
        let driver_target = directory(&target.join("campaign-perf-bench"))?;
        let said = cargo(top, &driver_target, &driver_arguments, &[], &held)?;
        Staged::copy(&artifact(&said.artifacts)?, &out, DRIVER_NAME).map(Some)
    })?;
    drop(held);
    Ok(())
}

/// `finish` publishes `staged` and then runs the driver step, so a refused driver step leaves the
/// measure executable and `kestrike-tools` published and names its cause.
pub(crate) fn finish(
    out: &Path,
    staged: Vec<Staged>,
    held: &Link,
    driver: impl FnOnce() -> Result<Option<Staged>, String>,
) -> Result<(), String> {
    held.unmoved()?;
    for staged in staged {
        staged.publish().inspect_err(|_| {
            let _ = unpublish(out);
        })?;
    }
    sync_directory(out)?;
    let driver = driver().map_err(|cause| {
        format!("the driver step: {cause}; {MEASURE_NAME} and {TOOLS_NAME} stand published")
    })?;
    if let Some(driver) = driver {
        held.unmoved()?;
        driver.publish()?;
        sync_directory(out)?;
    }
    Ok(())
}

pub(crate) fn bench(top: &Path) -> Result<(), String> {
    let directory = Path::new(DRIVER).parent().unwrap_or(Path::new(""));
    for name in ["Cargo.lock", "src/main.rs"] {
        let path = directory.join(name);
        if !fs::symlink_metadata(top.join(&path)).is_ok_and(|found| found.is_file()) {
            return Err(format!(
                "{} is no regular file of the checkout",
                path.display()
            ));
        }
    }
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
    executable(&said.executables).map(|path| top.join(path))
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

/// `artifact` requires exactly one executable path in Cargo's `compiler-artifact` messages. The path
/// must be absolute and contain zero backslashes because `artifact` uses the raw JSON string.
pub(crate) fn artifact(lines: &[String]) -> Result<PathBuf, String> {
    let found: Vec<&str> = lines
        .iter()
        .filter(|line| line.starts_with("{\"reason\":\"compiler-artifact\""))
        .filter_map(|line| line.split_once(",\"executable\":\""))
        .filter_map(|(_, rest)| rest.split_once('"'))
        .map(|(path, _)| path)
        .collect();
    match found.as_slice() {
        [path] if !path.contains('\\') && Path::new(path).is_absolute() => Ok(PathBuf::from(path)),
        _ => Err(format!(
            "Cargo names {} executables of the build, not one at a plain absolute path",
            found.len()
        )),
    }
}

pub(crate) struct Said {
    pub(crate) executables: String,
    pub(crate) artifacts: Vec<String>,
}

fn cargo(
    top: &Path,
    target: &Path,
    arguments: &[&str],
    assignments: &[Assignment],
    held: &Link,
) -> Result<Said, String> {
    let shown = format!("cargo {}", arguments.join(" "));
    let held_input = held
        .lock
        .descriptor()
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
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for taken in assignments {
        command.env(&taken.name, &taken.value);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("{shown}: cannot start: {error}"))?;
    let stdout = child.stdout.take();
    let messages = std::thread::spawn(move || {
        let mut artifacts = Vec::new();
        for line in stdout
            .into_iter()
            .flat_map(|out| io::BufReader::new(out).lines())
        {
            match line {
                Ok(line) if line.starts_with("{\"reason\":\"compiler-artifact\"") => {
                    artifacts.push(line);
                }
                Ok(line) => println!("{line}"),
                Err(error) => return Err(error),
            }
        }
        Ok(artifacts)
    });
    let mut executables = String::new();
    let mut unread = None;
    if let Some(stderr) = child.stderr.take() {
        let mut reader = io::BufReader::new(stderr);
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            match reader.read_until(b'\n', &mut bytes) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error) => {
                    unread = Some(error);
                    let _ = child.kill();
                    break;
                }
            }
            let line = String::from_utf8_lossy(&bytes);
            let line = line.trim_end_matches('\n');
            eprintln!("{line}");
            if line.trim_start().starts_with("Executable ") {
                executables.push_str(line);
                executables.push('\n');
            }
        }
    }
    let status = child
        .wait()
        .map_err(|error| format!("{shown}: cannot be waited on: {error}"))?;
    let artifacts = messages
        .join()
        .map_err(|_| format!("{shown}: the reader of its messages panicked"))?;
    if let Some(error) = unread {
        return Err(format!("{shown}: its output cannot be read: {error}"));
    }
    let artifacts =
        artifacts.map_err(|error| format!("{shown}: its messages cannot be read: {error}"))?;
    if status.success() {
        Ok(Said {
            executables,
            artifacts,
        })
    } else {
        Err(format!("{shown} exited {status}"))
    }
}

fn probe(measure: &Path) -> Result<(), String> {
    let (status, said) = bounded(
        measure,
        &["--ignored", "--exact", PROBE],
        OUTPUT_LIMIT,
        RUN_LIMIT,
    )?;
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
    let (status, said) = bounded(measure, &["--list"], LISTING_LIMIT, RUN_LIMIT)?;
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
    run_limit: Duration,
) -> Result<(ExitStatus, String), String> {
    let shown = format!("{} {}", program.display(), arguments.join(" "));
    let mut child = Command::new(program)
        .args(arguments)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("{shown}: cannot start: {error}"))?;
    let group = child.id();
    let stdout = child.stdout.take();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut said, mut total) = (Vec::new(), 0usize);
        let read = stdout.map(|mut stdout| -> io::Result<()> {
            let mut chunk = [0u8; 8192];
            loop {
                let count = stdout.read(&mut chunk)?;
                if count == 0 {
                    return Ok(());
                }
                total = total.saturating_add(count);
                let room = limit.saturating_sub(said.len()).min(count);
                said.extend_from_slice(&chunk[..room]);
            }
        });
        let _ = sender.send((read.transpose(), said, total));
    });
    let deadline = Instant::now() + run_limit;
    let ended = |child: &mut std::process::Child| {
        end(group);
        let _ = child.kill();
        let _ = child.wait();
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                ended(&mut child);
                return Err(format!("{shown} ran past {} seconds", run_limit.as_secs()));
            }
            Err(error) => {
                ended(&mut child);
                return Err(format!("{shown}: cannot be waited on: {error}"));
            }
        }
    };
    let left = deadline.saturating_duration_since(Instant::now());
    let Ok((read, said, total)) = receiver.recv_timeout(left) else {
        end(group);
        return Err(format!(
            "{shown}: its output stayed open past {} seconds",
            run_limit.as_secs()
        ));
    };
    read.map_err(|error| format!("{shown}: its output cannot be read: {error}"))?;
    if total >= limit {
        return Err(format!("{shown}: its output reaches {limit} bytes"));
    }
    let said = String::from_utf8(said).map_err(|_| format!("{shown}: its output is not UTF-8"))?;
    Ok((status, said))
}

fn end(group: u32) {
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{group}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn directory(path: &Path) -> Result<PathBuf, String> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => Ok(path.to_owned()),
        Ok(_) => Err(format!("{} is no directory", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => match fs::create_dir(path) {
            Ok(()) => sync_directory(path.parent().unwrap_or(path)).map(|()| path.to_owned()),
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
        custody::remove_entry(&out.join(name))?;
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
        custody::remove_entry(&path)?;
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

/// `Link` holds the lock of `<path>.lock` while `path` names the checkout it was pointed at.
pub(crate) struct Link {
    pub(crate) path: String,
    lock: Lock,
    top: PathBuf,
}

impl Link {
    pub(crate) fn point(path: &str, top: &Path, limit: Duration) -> Result<Self, String> {
        if !custody::plain(path) {
            return Err(format!(
                "{LINK} is no absolute path in normal form: {path:?}"
            ));
        }
        let named = |reason: String| format!("{LINK} {path}: {reason}");
        let parent = Path::new(path).parent().unwrap_or(Path::new("/"));
        custody::trusted(parent).map_err(named)?;
        let lock = Lock::take(Path::new(&format!("{path}.lock")), limit).map_err(named)?;
        match fs::symlink_metadata(path) {
            Ok(found) if found.file_type().is_symlink() => {}
            Ok(_) => return Err(named("it stands as an entry other than a link".to_owned())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(named(format!("it cannot be read: {error}"))),
        }
        let top = fs::canonicalize(top)
            .map_err(|error| named(format!("the checkout cannot be resolved: {error}")))?;
        let staged = format!("{path}.staged");
        custody::remove_entry(Path::new(&staged)).map_err(named)?;
        std::os::unix::fs::symlink(&top, &staged)
            .and_then(|()| fs::rename(&staged, path))
            .map_err(|error| {
                let _ = fs::remove_file(&staged);
                named(format!("it cannot be pointed at the checkout: {error}"))
            })?;
        Ok(Self {
            path: path.to_owned(),
            lock,
            top,
        })
    }

    /// `unmoved` refuses where the lock's name or the link has moved since [`Link::point`] returned.
    pub(crate) fn unmoved(&self) -> Result<(), String> {
        self.lock.named()?;
        match fs::read_link(&self.path) {
            Ok(target) if target == self.top => Ok(()),
            _ => Err(format!(
                "{LINK} {}: it names another entry than the checkout it was pointed at",
                self.path
            )),
        }
    }
}
