use std::fs;
use std::io::{self, BufRead as _, Read};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::custody::{self, Lock};
use crate::recipe::{self, Assignment};
use crate::system;

pub(crate) const OUT: &str = "target/campaign-perf";

pub(crate) const DRIVER: &str = "campaign-perf/bench/Cargo.toml";

pub(crate) const MEASURE_NAME: &str = "measure";

pub(crate) const TOOLS_NAME: &str = "kestrike-tools";

pub(crate) const DRIVER_NAME: &str = "driver";

pub(crate) const CHECK_NAME: &str = "check";

pub(crate) const NAMES: [&str; 4] = [MEASURE_NAME, TOOLS_NAME, CHECK_NAME, DRIVER_NAME];

pub(crate) const TURN: &str = "campaign-perf.lock";

pub(crate) const LINK: &str = "CAMPAIGN_PERF_BUILD_LINK";

const PROBE: &str =
    "storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick";

const MEASURE_CASE: &str = "storage::device::spdk::hardware_tests::cell::measure::measure: test";

const UNIT_TESTS: &str = "Executable unittests src/lib.rs (";

const ARMED: [&str; 2] = [
    "an_armed_refusal_fails_the_thread_s_next_allocation_or_growth_once_and_counts_it",
    "a_flush_whose_key_reservation_is_refused_writes_its_rows_once_and_its_phase_closes_with_no_compared_sum",
];

pub(crate) const RUN_LIMIT: Duration = Duration::from_secs(300);
pub(crate) const OUTPUT_LIMIT: usize = 65536;
const LISTING_LIMIT: usize = 64 << 20;
pub(crate) const LINE_LIMIT: usize = 1 << 20;

pub(crate) const LOCK_LIMIT: Duration = Duration::from_secs(1800);

pub(crate) fn build(top: &Path, recipe: &Path, survey: bool) -> ExitCode {
    match built(top, recipe, survey, LOCK_LIMIT) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("check build: {reason}");
            ExitCode::from(1)
        }
    }
}

/// `built` holds `target/campaign-perf.lock` from before it withdraws the published executables until
/// it returns, and waits up to `limit` for it and for the build link's lock.
pub(crate) fn built(
    top: &Path,
    recipe: &Path,
    survey: bool,
    limit: Duration,
) -> Result<(), String> {
    let target = directory(&top.join("target"))?;
    let turn = Lock::take(&target.join(TURN), limit)?;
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
    let held = Link::point(&path, top, limit)?;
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
    let exe = std::env::current_exe()
        .map_err(|error| format!("the check's own executable cannot be found: {error}"))?;
    let check = Staged::copy(&exe, &out, CHECK_NAME)?;
    finish(&out, vec![measure, tools, check], &held, || {
        if survey {
            return Ok(None);
        }
        bench(top)?;
        let driver_target = directory(&target.join("campaign-perf-bench"))?;
        let said = cargo(top, &driver_target, &driver_arguments, &[], &held)?;
        Staged::copy(&artifact(&said.artifacts)?, &out, DRIVER_NAME).map(Some)
    })?;
    drop(held);
    drop(turn);
    Ok(())
}

/// If the driver step refuses to run, `measure`, `kestrike-tools`, and `check` remain published.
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
        format!("the driver step: {cause}; {MEASURE_NAME}, {TOOLS_NAME} and {CHECK_NAME} stand published")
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
        .filter_map(|line| line.trim_start().strip_prefix(UNIT_TESTS))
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

#[derive(Debug, Default)]
pub(crate) struct Said {
    pub(crate) executables: String,
    pub(crate) artifacts: Vec<String>,
    kept: usize,
}

impl Said {
    pub(crate) fn diagnostic(&mut self, line: &str) {
        if self.kept < KEPT && line.trim_start().starts_with(UNIT_TESTS) {
            self.kept += 1;
            self.executables.push_str(line);
            self.executables.push('\n');
        }
    }

    /// A `true` result tells the caller to suppress the line on stdout, even when `artifacts` is full.
    pub(crate) fn message(&mut self, line: &[u8]) -> bool {
        if !line.starts_with(b"{\"reason\":\"compiler-artifact\"") {
            return false;
        }
        if self.artifacts.len() < KEPT && holds(line, b",\"executable\":\"") {
            self.artifacts
                .push(String::from_utf8_lossy(line).into_owned());
        }
        true
    }
}

/// `KEPT` lines of one kind tell one line from more than one.
const KEPT: usize = 2;

/// `lines` hands each line of `source` to `take` without its newline, and returns an error for a line
/// longer than [`LINE_LIMIT`] bytes.
pub(crate) fn lines(source: impl Read, mut take: impl FnMut(&[u8])) -> io::Result<()> {
    let mut reader = io::BufReader::new(source);
    let mut bytes = Vec::new();
    let cap = u64::try_from(LINE_LIMIT + 1).unwrap_or(u64::MAX);
    loop {
        bytes.clear();
        let read = (&mut reader).take(cap).read_until(b'\n', &mut bytes)?;
        if read == 0 {
            return Ok(());
        }
        if bytes.last() == Some(&b'\n') {
            bytes.pop();
        } else if read > LINE_LIMIT {
            return Err(io::Error::other(format!(
                "a line passes {LINE_LIMIT} bytes"
            )));
        }
        take(&bytes);
    }
}

fn holds(line: &[u8], part: &[u8]) -> bool {
    line.windows(part.len()).any(|window| window == part)
}

/// `cargo` waits for both readers to finish before reaping Cargo, so each signal to Cargo's process
/// group on a read fault targets the original process group.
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
        .process_group(0)
        .stdin(Stdio::from(held_input))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for taken in assignments {
        command.env(&taken.name, &taken.value);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("{shown}: cannot start: {error}"))?;
    let group = child.id();
    let stdout = child.stdout.take();
    let messages = std::thread::spawn(move || {
        let mut said = Said::default();
        let read = stdout.map(|out| {
            lines(out, |line| {
                if !said.message(line) {
                    println!("{}", String::from_utf8_lossy(line));
                }
            })
        });
        let read = read.transpose().map(drop);
        let signalled = read.as_ref().err().map(|_| system::end_group(group));
        (read, signalled, said.artifacts)
    });
    let mut said = Said::default();
    let read = child.stderr.take().map(|stderr| {
        lines(stderr, |line| {
            let line = String::from_utf8_lossy(line);
            eprintln!("{line}");
            said.diagnostic(&line);
        })
    });
    let read = read.transpose().map(drop);
    let mut faults = Vec::new();
    if let Err(error) = &read {
        faults.push(format!("its diagnostics cannot be read: {error}"));
        if let Err(error) = system::end_group(group) {
            faults.push(format!("its process group cannot be signalled: {error}"));
        }
    }
    let artifacts = match messages.join() {
        Ok((read, signalled, artifacts)) => {
            if let Err(error) = read {
                faults.push(format!("its messages cannot be read: {error}"));
            }
            if let Some(Err(error)) = signalled {
                faults.push(format!("its process group cannot be signalled: {error}"));
            }
            artifacts
        }
        Err(_) => {
            faults.push("the reader of its messages panicked".to_owned());
            if let Err(error) = system::end_group(group) {
                faults.push(format!("its process group cannot be signalled: {error}"));
            }
            Vec::new()
        }
    };
    let status = child
        .wait()
        .map_err(|error| format!("{shown}: cannot be waited on: {error}"))?;
    if !faults.is_empty() {
        return Err(format!("{shown}: {}", faults.join("; ")));
    }
    if status.success() {
        said.artifacts = artifacts;
        Ok(said)
    } else {
        Err(format!("{shown} exited {status}"))
    }
}

fn probe(measure: &Path) -> Result<(), String> {
    let (status, said) = bounded(
        measure,
        &["--ignored", "--exact", PROBE],
        Capture::Combined,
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
    let (status, said) = bounded(
        measure,
        &["--list"],
        Capture::Stdout,
        LISTING_LIMIT,
        RUN_LIMIT,
    )?;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Capture {
    Stdout,
    Combined,
}

const REAP_LIMIT: Duration = Duration::from_secs(5);

/// `bounded` keeps the child unreaped so its PID remains reserved while cleanup targets its process
/// group.
pub(crate) fn bounded(
    program: &Path,
    arguments: &[&str],
    capture: Capture,
    limit: usize,
    run_limit: Duration,
) -> Result<(ExitStatus, String), String> {
    let shown = format!("{} {}", program.display(), arguments.join(" "));
    let deadline = Instant::now().checked_add(run_limit).ok_or_else(|| {
        format!(
            "{shown}: a limit of {} seconds passes the clock's range",
            run_limit.as_secs()
        )
    })?;
    let failed = |error: io::Error| format!("{shown}: cannot start: {error}");
    let mut command = Command::new(program);
    command
        .args(arguments)
        .process_group(0)
        .stdin(Stdio::null());
    let mut combined = None;
    match capture {
        Capture::Stdout => {
            command.stdout(Stdio::piped()).stderr(Stdio::inherit());
        }
        Capture::Combined => {
            let (reader, writer) = io::pipe().map_err(failed)?;
            command
                .stdout(writer.try_clone().map_err(failed)?)
                .stderr(writer);
            combined = Some(reader);
        }
    }
    let spawned = command.spawn();
    drop(command);
    let mut child = spawned.map_err(failed)?;
    let group = child.id();
    let source: Box<dyn Read + Send> = match (combined, child.stdout.take()) {
        (Some(reader), _) => Box::new(reader),
        (None, Some(stdout)) => Box::new(stdout),
        (None, None) => {
            return Err(ended(&mut child, group, format!("{shown}: no output pipe")));
        }
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut source = source;
        let (mut said, mut total) = (Vec::new(), 0usize);
        let mut chunk = [0u8; 8192];
        let read = loop {
            match source.read(&mut chunk) {
                Ok(0) => break Ok(()),
                Ok(count) => {
                    total = total.saturating_add(count);
                    let room = limit.saturating_sub(said.len()).min(count);
                    said.extend_from_slice(&chunk[..room]);
                }
                Err(error) => break Err(error),
            }
        };
        let _ = sender.send((read, said, total));
    });
    let left = deadline.saturating_duration_since(Instant::now());
    let (read, said, total) = match receiver.recv_timeout(left) {
        Ok(output) => output,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            let reason = format!(
                "{shown} ran or held its output open past {} seconds",
                run_limit.as_secs()
            );
            return Err(ended(&mut child, group, reason));
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            let reason = format!("{shown}: the reader of its output ended");
            return Err(ended(&mut child, group, reason));
        }
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let reason = format!("{shown} ran past {} seconds", run_limit.as_secs());
                return Err(ended(&mut child, group, reason));
            }
            Err(error) => {
                let reason = format!("{shown}: cannot be waited on: {error}");
                return Err(ended(&mut child, group, reason));
            }
        }
    };
    read.map_err(|error| format!("{shown}: its output cannot be read: {error}"))?;
    if total >= limit {
        return Err(format!("{shown}: its output reaches {limit} bytes"));
    }
    let said = String::from_utf8(said).map_err(|_| format!("{shown}: its output is not UTF-8"))?;
    Ok((status, said))
}

/// `ended` targets the unreaped child's process group, then waits up to [`REAP_LIMIT`] for the child
/// to exit.
fn ended(child: &mut std::process::Child, group: u32, reason: String) -> String {
    let signalled = system::end_group(group);
    let _ = child.kill();
    let deadline = Instant::now() + REAP_LIMIT;
    let reaped = loop {
        match child.try_wait() {
            Ok(Some(_)) => break true,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => break false,
        }
    };
    match (signalled, reaped) {
        (Err(error), _) => format!("{reason}; its process group cannot be signalled: {error}"),
        (Ok(()), false) => format!(
            "{reason}; it stayed unreaped {} seconds behind SIGKILL",
            REAP_LIMIT.as_secs()
        ),
        (Ok(()), true) => reason,
    }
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
