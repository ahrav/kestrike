use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufRead as _, Read, Seek as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::custody::{self, Lock};
use crate::{recipe, sha256, system};

pub(crate) const OUT: &str = "target/campaign-perf";

pub(crate) const DRIVER: &str = "campaign-perf/bench/Cargo.toml";

pub(crate) const MEASURE_NAME: &str = "measure";

pub(crate) const TOOLS_NAME: &str = "kestrike-tools";

pub(crate) const DRIVER_NAME: &str = "driver";

pub(crate) const CHECK_NAME: &str = "check";

/// When the build runs from the published check, `/proc/self/exe` still exposes the running executable after [`withdraw`] unlinks its published path.
const OWN: &str = "/proc/self/exe";

pub(crate) const NAMES: [&str; 4] = [MEASURE_NAME, TOOLS_NAME, CHECK_NAME, DRIVER_NAME];

pub(crate) const TURN: &str = "campaign-perf.lock";

pub(crate) const LINK: &str = "CAMPAIGN_PERF_BUILD_LINK";

pub(crate) const RUN_LIMIT: Duration = Duration::from_secs(300);
pub(crate) const OUTPUT_LIMIT: usize = 65536;
pub(crate) const LINE_LIMIT: usize = 1 << 20;

pub(crate) const RECIPE_LIMIT: u64 = 1 << 20;

/// `measure` and `kestrike-tools` are built in a directory of `target/` that an ordinary Cargo build of the checkout leaves alone.
pub(crate) const NATIVE: &str = "campaign-perf-native";

/// The largest executable that `check build` stages, the limit of `measure-symbols` as well.
pub(crate) const BUILT_LIMIT: u64 = 1 << 30;

/// The two variables of the dev profile that may stand: no build here reads that profile.
pub(crate) const DEV: [&str; 2] = ["CARGO_PROFILE_DEV_OPT_LEVEL", "CARGO_PROFILE_DEV_DEBUG"];

const EXCERPT: usize = 4096;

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
    built_by(top, recipe, survey, limit, sync_directory)
}

/// `built_by` withdraws the published executables ahead of its first sync.
pub(crate) fn built_by(
    top: &Path,
    recipe: &Path,
    survey: bool,
    limit: Duration,
    sync: impl Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let target = made(&top.join("target"))?;
    let turn = Lock::take(&target.join(TURN), limit)?;
    let out = made(&top.join(OUT))?;
    withdraw(&out, &NAMES, &sync)?;
    sync(top)?;
    sync(&target)?;
    let mut names = std::env::vars_os().filter_map(|(name, _)| name.into_string().ok());
    if let Some(name) = names.find(|name| refused(name)) {
        return Err(format!(
            "the environment sets {name}, which the recipe's block refuses or this build leaves unset"
        ));
    }
    let words = measure_words(top, recipe)?;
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
    regulars(top, &["Cargo.toml", "Cargo.lock"])?;
    let native = made(&target.join(NATIVE))?;
    sync(&target)?;
    let tools = cargo(top, &native, TOOLS_NAME, &tools_arguments, &held)?;
    let tools = Staged::copy(&tools, &out, TOOLS_NAME)?;
    configured(top, &tools.path)?;
    let mut measure_arguments = vec!["build", "--manifest-path", &root];
    measure_arguments.extend(words);
    let measure = cargo(top, &native, "kestrike-measure", &measure_arguments, &held)?;
    let measure = Staged::copy(&measure, &out, MEASURE_NAME)?;
    let measure = vetted(top, &tools.path, measure)?;
    let check = Staged::copy(Path::new(OWN), &out, CHECK_NAME)?;
    let core = vec![measure, tools, check];
    let driver = || {
        if survey {
            return Ok(None);
        }
        let bench = Path::new(DRIVER).parent().unwrap_or(Path::new(""));
        regulars(
            top,
            &["Cargo.lock", "src/main.rs"].map(|name| bench.join(name)),
        )?;
        let driver_target = made(&target.join("campaign-perf-bench"))?;
        sync(&target)?;
        let driver = cargo(top, &driver_target, DRIVER_NAME, &driver_arguments, &held)?;
        Staged::copy(&driver, &out, DRIVER_NAME).map(Some)
    };
    finish_by(&out, core, &held, driver, &sync)?;
    drop(held);
    drop(turn);
    Ok(())
}

/// If the driver step refuses to run, `measure`, `kestrike-tools`, and `check` remain published.
/// `finish_by` withdraws what a failed publication or a failed sync behind it leaves: every name for the first three, and `driver` alone for the driver.
pub(crate) fn finish_by(
    out: &Path,
    staged: Vec<Staged>,
    held: &Link,
    driver: impl FnOnce() -> Result<Option<Staged>, String>,
    sync: impl Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let withdrawn = |cause: String, names: &[&str]| match withdraw(out, names, &sync) {
        Ok(()) => cause,
        Err(left) => format!("{cause}; the withdrawal behind it failed: {left}"),
    };
    held.unmoved()?;
    let published = staged.into_iter().try_for_each(Staged::publish);
    let published = published.and_then(|()| sync(out));
    published.map_err(|cause| withdrawn(cause, &NAMES))?;
    let driver = driver().map_err(|cause| {
        format!("the driver step: {cause}; {MEASURE_NAME}, {TOOLS_NAME} and {CHECK_NAME} stand published")
    })?;
    if let Some(driver) = driver {
        held.unmoved()?;
        let published = driver.publish().and_then(|()| sync(out));
        published.map_err(|cause| withdrawn(cause, &[DRIVER_NAME]))?;
    }
    Ok(())
}

pub(crate) fn regulars(top: &Path, paths: &[impl AsRef<Path>]) -> Result<(), String> {
    for path in paths {
        let path = path.as_ref();
        if !fs::symlink_metadata(top.join(path)).is_ok_and(|found| found.is_file()) {
            return Err(format!(
                "{} is no regular file of the checkout",
                path.display()
            ));
        }
    }
    Ok(())
}

/// `measure_words` returns the arguments of the measure build once the recipe's line is held to them.
pub(crate) fn measure_words(top: &Path, recipe: &Path) -> Result<&'static [&'static str], String> {
    let named = |fault: String| format!("{}: {fault}", recipe.display());
    let file = custody::regular(&top.join(recipe)).map_err(named)?;
    let mut held = Vec::new();
    file.take(RECIPE_LIMIT + 1)
        .read_to_end(&mut held)
        .map_err(|error| named(format!("it cannot be read: {error}")))?;
    if held.len() as u64 > RECIPE_LIMIT {
        return Err(named(format!("it passes {RECIPE_LIMIT} bytes")));
    }
    let text = String::from_utf8(held).map_err(|_| named("it is not UTF-8".to_owned()))?;
    recipe::measure_build(&text).map_err(|refusal| named(refusal.to_string()))?;
    Ok(&recipe::ARGUMENTS)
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
            | "CARGO_RESOLVER_LOCKFILE_PATH"
            | "RUSTC"
            | "RUSTC_WRAPPER"
            | "RUSTC_WORKSPACE_WRAPPER"
            | "CARGO_BUILD_RUSTC"
            | "CARGO_BUILD_RUSTC_WRAPPER"
            | "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER"
    ) || (name.starts_with("CARGO_PROFILE_") && !DEV.contains(&name))
        || target("_RUSTFLAGS")
        || target("_LINKER")
        || target("_RUNNER")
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
    wanted: String,
    pub(crate) artifacts: Vec<String>,
}

impl Said {
    /// `artifacts` keeps the records of the bin target `bin`, by the text that opens Cargo's target object.
    pub(crate) fn of(bin: &str) -> Self {
        Self {
            wanted: format!(
                ",\"target\":{{\"kind\":[\"bin\"],\"crate_types\":[\"bin\"],\"name\":\"{bin}\","
            ),
            artifacts: Vec::new(),
        }
    }

    /// A `true` result tells the caller to suppress the line on stdout, even when `artifacts` is full.
    pub(crate) fn message(&mut self, line: &[u8]) -> bool {
        if !line.starts_with(b"{\"reason\":\"compiler-artifact\"") {
            return false;
        }
        if self.artifacts.len() < KEPT
            && holds(line, self.wanted.as_bytes())
            && holds(line, b",\"executable\":\"")
        {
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
    bin: &str,
    arguments: &[&str],
    held: &Link,
) -> Result<PathBuf, String> {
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
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TERM_COLOR", "never")
        .env("CARGO_TERM_QUIET", "false")
        .env("CARGO_TERM_VERBOSE", "false")
        .process_group(0)
        .stdin(Stdio::from(held_input))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("{shown}: cannot start: {error}"))?;
    let group = child.id();
    let stdout = child.stdout.take();
    let mut said = Said::of(bin);
    let messages = std::thread::spawn(move || {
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
    let read = child.stderr.take().map(|stderr| {
        lines(stderr, |line| {
            eprintln!("{}", String::from_utf8_lossy(line));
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
        artifact(&artifacts)
    } else {
        Err(format!("{shown} exited {status}"))
    }
}

/// `configured` refuses the checkout where `cargo-config` finds a setting that changes the compiler, its flags, the profile or the lock file. It reads the settings once, behind the build of `tools` and ahead of the other two builds.
fn configured(top: &Path, tools: &Path) -> Result<(), String> {
    let mut arguments: Vec<&OsStr> = vec![
        top.as_os_str(),
        "cargo-config".as_ref(),
        "check".as_ref(),
        "--directory".as_ref(),
        top.as_os_str(),
    ];
    for name in ["CARGO_TARGET_DIR"].iter().chain(&DEV) {
        arguments.extend::<[&OsStr; 2]>(["--assigned".as_ref(), name.as_ref()]);
    }
    match bounded(tools, &arguments, RUN_LIMIT)? {
        (status, _) if status.success() => Ok(()),
        (status, said) => Err(format!("cargo-config exited {status}:\n{said}")),
    }
}

fn vetted(top: &Path, tools: &Path, mut measure: Staged) -> Result<Staged, String> {
    let digest = measure.digest()?;
    let arguments = [
        top.as_os_str(),
        "measure-symbols".as_ref(),
        measure.path.as_os_str(),
    ];
    let (status, said) = bounded(tools, &arguments, RUN_LIMIT)?;
    if !passed(status.success(), &said, &digest) {
        return Err(format!(
            "measure-symbols exited {status}, and the measure executable of SHA-256 {digest} is refused:\n{said}"
        ));
    }
    measure.vetted = Some(digest);
    Ok(measure)
}

/// A pass of `measure-symbols` prints one line: the SHA-256 of the file it read, two spaces and `passed`.
pub(crate) fn passed(success: bool, said: &str, digest: &str) -> bool {
    success && said.strip_suffix("  passed\n") == Some(digest)
}

const REAP_LIMIT: Duration = Duration::from_secs(5);

/// `bounded` keeps the child unreaped so its PID remains reserved while cleanup targets its process
/// group.
pub(crate) fn bounded(
    program: &Path,
    arguments: &[&OsStr],
    run_limit: Duration,
) -> Result<(ExitStatus, String), String> {
    let mut shown = program.display().to_string();
    for argument in arguments {
        shown.push(' ');
        shown.push_str(&argument.to_string_lossy());
    }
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
    let (mut source, writer) = io::pipe().map_err(failed)?;
    command
        .stdout(writer.try_clone().map_err(failed)?)
        .stderr(writer);
    let spawned = command.spawn();
    drop(command);
    let mut child = spawned.map_err(failed)?;
    let group = child.id();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut said, mut total) = (Vec::new(), 0usize);
        let mut chunk = [0u8; 8192];
        let read = loop {
            match source.read(&mut chunk) {
                Ok(0) => break Ok(()),
                Ok(count) => {
                    total = total.saturating_add(count);
                    let room = OUTPUT_LIMIT.saturating_sub(said.len()).min(count);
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
    if total >= OUTPUT_LIMIT {
        let opening = String::from_utf8_lossy(&said[..said.len().min(EXCERPT)]);
        return Err(format!(
            "{shown} exited {status}, and its output reaches {OUTPUT_LIMIT} bytes; it opens:\n{opening}"
        ));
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

/// `made` leaves the sync of the parent to its caller.
fn made(path: &Path) -> Result<PathBuf, String> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => {}
        Ok(_) => return Err(format!("{} is no directory", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(path)
            .map_err(|error| format!("{} cannot be made: {error}", path.display()))?,
        Err(error) => return Err(format!("{} cannot be read: {error}", path.display())),
    }
    Ok(path.to_owned())
}

pub(crate) fn sync_directory(path: &Path) -> Result<(), String> {
    let flags = custody::DIRECTORY | custody::NONBLOCK;
    let mut options = fs::OpenOptions::new();
    let opened = options.read(true).custom_flags(flags).open(path);
    opened
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("{} cannot be synced: {error}", path.display()))
}

/// `withdraw` tries to remove each of `names` and then syncs `out`, and returns each fault.
pub(crate) fn withdraw(
    out: &Path,
    names: &[&str],
    sync: impl Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let removed = names
        .iter()
        .map(|name| custody::remove_entry(&out.join(name)));
    let mut faults: Vec<String> = removed.filter_map(Result::err).collect();
    faults.extend(sync(out).err());
    match faults.is_empty() {
        true => Ok(()),
        false => Err(faults.join("; ")),
    }
}

pub(crate) type Rename = fn(&Path, &Path) -> io::Result<()>;

pub(crate) struct Staged {
    pub(crate) path: PathBuf,
    published: PathBuf,
    pub(crate) held: fs::File,
    limit: u64,
    pub(crate) vetted: Option<String>,
    pub(crate) rename: Rename,
    kept: bool,
}

impl Staged {
    pub(crate) fn copy(built: &Path, out: &Path, name: &str) -> Result<Self, String> {
        Self::copied(built, out, name, BUILT_LIMIT)
    }

    pub(crate) fn copied(built: &Path, out: &Path, name: &str, limit: u64) -> Result<Self, String> {
        let published = out.join(name);
        let path = out.join(format!(".{name}.staged"));
        let shown = published.display().to_string();
        let failed = |error: io::Error| format!("{shown} cannot be staged: {error}");
        let named = |fault: String| format!("{}: {fault}", built.display());
        let source = custody::regular(built).map_err(named)?;
        custody::remove_entry(&path)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&path)
            .map_err(failed)?;
        let opened = file
            .set_permissions(fs::Permissions::from_mode(0o755))
            .map_err(failed)
            .and_then(|()| custody::regular(&path).map_err(|fault| format!("{shown}: {fault}")));
        let staged = Self {
            held: opened.inspect_err(|_| {
                let _ = fs::remove_file(&path);
            })?,
            path,
            published,
            limit,
            vetted: None,
            rename: |from, to| fs::rename(from, to),
            kept: false,
        };
        if !same(&staged.held, &file.metadata().map_err(failed)?).map_err(failed)? {
            return Err(failed(io::Error::other("its staging name was replaced")));
        }
        let copied = io::copy(&mut source.take(limit + 1), &mut file).map_err(failed)?;
        if copied > limit {
            return Err(named(format!("it passes {limit} bytes")));
        }
        file.sync_all().map_err(failed)?;
        Ok(staged)
    }

    /// `digest` hashes the staged file through the descriptor opened when it was made.
    pub(crate) fn digest(&self) -> Result<String, String> {
        let (mut held, limit) = (&self.held, self.limit);
        let mut bytes = Vec::new();
        held.rewind()
            .and_then(|()| held.take(limit + 1).read_to_end(&mut bytes))
            .map_err(|error| format!("{} cannot be read: {error}", self.path.display()))?;
        if bytes.len() as u64 > limit {
            return Err(format!("{} passes {limit} bytes", self.path.display()));
        }
        Ok(sha256::hex(&bytes))
    }

    /// `publish` renames the staged file. Ahead of the rename and behind it, the name has to be the staged file's own, and a file that `measure-symbols` passed has to hold its passed bytes.
    pub(crate) fn publish(mut self) -> Result<(), String> {
        let shown = self.published.display().to_string();
        let failed = |error: io::Error| format!("{shown} cannot be published: {error}");
        self.passed_at(&self.path)?;
        (self.rename)(&self.path, &self.published).map_err(failed)?;
        self.kept = true;
        self.passed_at(&self.published)
    }

    fn passed_at(&self, path: &Path) -> Result<(), String> {
        if let Some(vetted) = &self.vetted
            && self.digest()? != *vetted
        {
            return Err(format!(
                "{} holds other bytes than measure-symbols passed",
                path.display()
            ));
        }
        let named = fs::symlink_metadata(path).and_then(|named| same(&self.held, &named));
        match named {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!(
                "{} is another file than the staged one",
                path.display()
            )),
            Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
        }
    }
}

fn same(held: &fs::File, other: &fs::Metadata) -> io::Result<bool> {
    let held = held.metadata()?;
    Ok((held.dev(), held.ino()) == (other.dev(), other.ino()))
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
