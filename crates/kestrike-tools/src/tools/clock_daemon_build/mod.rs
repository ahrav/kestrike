//! On Linux, `clock-daemon-build` builds the clock daemon and checks the executable against the audited
//! digest; on another host [`run`] refuses the build with exit 2.

#[cfg(target_os = "linux")]
use std::ffi::{OsStr, OsString};
#[cfg(target_os = "linux")]
use std::fs::File;
#[cfg(target_os = "linux")]
use std::io::{Read, Write};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::process::Stdio;
#[cfg(target_os = "linux")]
use std::time::Duration;

#[cfg(target_os = "linux")]
use sha2::{Digest, Sha256};

#[cfg(target_os = "linux")]
use crate::environ::{self, Environ};
#[cfg(target_os = "linux")]
use crate::git::REPOSITORY_VARIABLES;
#[cfg(target_os = "linux")]
use crate::process::{self, INTERRUPT};
use crate::tools::json_field::document::Stop;
#[cfg(target_os = "linux")]
use crate::tools::json_field::document::finish;

pub const NAME: &str = "clock-daemon-build";

pub const USAGE: &str = "usage: clock-daemon-build DIR";

pub const SOURCE: &str = "https://github.com/aws/clock-bound";
pub const COMMIT: &str = "75b754b234c7001021300a3ee10876e98cdfbc71";
pub const TREE: &str = "7184b75d617b3eedf9a40d804fe2a73bbaf0b25d";
pub const PATCH: &str =
    "crates/kestrike/clock-daemon/patches/0001-one-ordered-writer-keeps-the-segment.patch";
pub const PATCH_SHA256: &str = "dcc8967a8757a7737ab54bd5cf45a99c83b8be7a453faad0e40246315f5fce2c";
pub const TARGET: &str = "aarch64-unknown-linux-musl";
pub const AUDITED_SHA256: &str = "1bfd26ab3d8e509336e78ceca26ac4d777a1183c36f4a05573a983e81795af4b";

#[cfg(target_os = "linux")]
const PATCH_BYTES: u64 = 1 << 20;
#[cfg(target_os = "linux")]
const EXECUTABLE_BYTES: u64 = 1 << 28;
#[cfg(target_os = "linux")]
const GIT_LIMIT: Duration = Duration::from_secs(600);
#[cfg(target_os = "linux")]
const CARGO_LIMIT: Duration = Duration::from_secs(3600);

#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

#[cfg(target_os = "linux")]
fn words(words: &[&'static str]) -> Vec<&'static OsStr> {
    words.iter().map(|word| OsStr::new(*word)).collect()
}

#[cfg(target_os = "linux")]
fn whole(path: &Path, limit: u64) -> Result<Vec<u8>, Stop> {
    let unread = |error: String| Stop::refused(format!("{} is not read: {error}", path.display()));
    let file = File::open(path).map_err(|error| unread(error.to_string()))?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| unread(error.to_string()))?;
    if bytes.len() as u64 > limit {
        return Err(unread(format!("it holds more than {limit} bytes")));
    }
    Ok(bytes)
}

#[cfg(target_os = "linux")]
fn ran(
    program: &str,
    args: &[&OsStr],
    dir: &Path,
    environ: &Environ,
    limit: Duration,
) -> Result<Vec<u8>, Stop> {
    let step = args
        .iter()
        .find(|arg| !arg.as_encoded_bytes().starts_with(b"+"))
        .map_or_else(String::new, |arg| arg.to_string_lossy().into_owned());
    let failed = |said: &[u8], reason: String| Stop {
        code: 1,
        stdout: String::new(),
        stderr: format!(
            "{}{NAME}: {program} {step} {reason}\n",
            String::from_utf8_lossy(said)
        ),
        named: false,
    };
    let started = crate::git::spawned(environ, program, |command| {
        command
            .args(args)
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    let child = started.map_err(|error| failed(&[], format!("is not started: {error}")))?;
    let output = match process::captured_within(child, limit, &INTERRUPT) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            return Err(failed(&[], format!("ran past {} seconds", limit.as_secs())));
        }
        Ok(Err(error)) => return Err(failed(&[], format!("is not followed: {error}"))),
        Err(stop) => return Err(failed(&[], format!("was interrupted by signal {}", stop.0))),
    };
    match process::exit_code(output.status) {
        0 => Ok(output.stdout),
        code => Err(failed(&output.stderr, format!("exited {code}"))),
    }
}

pub fn verdict(built: &str, executable: &Path) -> Result<String, Stop> {
    let built_line = format!("built {built} {}\n", executable.display());
    let table = format!("table {AUDITED_SHA256}\n");
    if built == AUDITED_SHA256 {
        return Ok(built_line + &table);
    }
    Err(Stop {
        code: 1,
        stdout: built_line,
        stderr: format!(
            "{table}{NAME}: the executable's SHA-256 is no entry of the table: do not install it\n"
        ),
        named: false,
    })
}

#[cfg(target_os = "linux")]
pub fn build(top: &Path, args: &[OsString], environ: &Environ) -> Result<String, Stop> {
    let [dir] = args else {
        return Err(Stop::exit(2, &format!("{NAME}: {USAGE}")));
    };
    process::refuse_ignored_sigchld().map_err(|said| Stop::exit(2, &format!("{NAME}: {said}")))?;
    let home = environ::get(environ, "HOME")
        .filter(|home| !home.is_empty())
        .ok_or_else(|| Stop::exit(2, &format!("{NAME}: HOME is not set")))?;

    let patch = whole(&top.join(PATCH), PATCH_BYTES)?;
    let patched = hex(&patch);
    if patched != PATCH_SHA256 {
        return Err(Stop::refused(format!(
            "the patch {PATCH} has the SHA-256 {patched}, and the build takes {PATCH_SHA256}"
        )));
    }

    let unmade = |what: &Path, error: std::io::Error| {
        Stop::refused(format!("{} is not made: {error}", what.display()))
    };
    let dir = Path::new(dir);
    std::fs::create_dir(dir).map_err(|error| unmade(dir, error))?;
    let here = std::fs::canonicalize(dir).map_err(|error| unmade(dir, error))?;
    let Some(text) = here
        .to_str()
        .filter(|text| !text.contains(char::is_whitespace))
    else {
        return Err(Stop::refused(format!(
            "the path of {} holds white space or is no UTF-8, and RUSTFLAGS separates its flags by blanks",
            here.display()
        )));
    };
    let copy = here.join("patch");
    File::create_new(&copy)
        .and_then(|mut file| file.write_all(&patch))
        .map_err(|error| unmade(&copy, error))?;

    let source = here.join("src");
    let mut unredirected = environ.clone();
    for name in REPOSITORY_VARIABLES {
        environ::remove(&mut unredirected, name);
    }
    let git = |args: &[&OsStr], dir: &Path| ran("git", args, dir, &unredirected, GIT_LIMIT);
    git(&words(&["init", "-q", "src"]), &here)?;
    git(
        &words(&["fetch", "-q", "--depth", "1", SOURCE, COMMIT]),
        &source,
    )?;
    git(&words(&["checkout", "-q", "FETCH_HEAD"]), &source)?;
    let tree = git(&words(&["rev-parse", "HEAD^{tree}"]), &source)?;
    if tree != format!("{TREE}\n").as_bytes() {
        return Err(Stop::refused(format!(
            "another source tree: {COMMIT} of {SOURCE} gave the tree {}, and the build takes {TREE}",
            String::from_utf8_lossy(&tree).trim_end()
        )));
    }
    git(&[OsStr::new("apply"), copy.as_os_str()], &source)?;

    let executable = built_under(text, home, &source, environ)?;
    verdict(&hex(&whole(&executable, EXECUTABLE_BYTES)?), &executable)
}

#[cfg(target_os = "linux")]
fn built_under(
    here: &str,
    home: &OsStr,
    source: &Path,
    environ: &Environ,
) -> Result<PathBuf, Stop> {
    let mut cargo = environ.clone();
    let joined = |parts: &[&OsStr]| -> OsString { parts.iter().copied().collect() };
    if environ::get(&cargo, "RUSTUP_HOME").is_none_or(|value| value.is_empty()) {
        let rustup = joined(&[home, OsStr::new("/.rustup")]);
        environ::set(&mut cargo, "RUSTUP_HOME", rustup);
    }
    let path = environ::get(&cargo, "PATH").cloned().unwrap_or_default();
    let path = joined(&[home, OsStr::new("/.cargo/bin:"), &path]);
    environ::set(&mut cargo, "PATH", path);
    for (name, value) in [
        ("CARGO_HOME", format!("{here}/cargo")),
        ("CARGO_INCREMENTAL", "0".to_owned()),
        ("CARGO_TARGET_DIR", format!("{here}/target")),
        (
            "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER",
            "rust-lld".to_owned(),
        ),
        (
            "RUSTFLAGS",
            format!(
                "--remap-path-prefix={here}/src=/clock-bound --remap-path-prefix={here}/cargo=/cargo -C target-feature=+crt-static -C relocation-model=static"
            ),
        ),
    ] {
        environ::set(&mut cargo, name, OsString::from(value));
    }
    let args = words(&[
        "+1.99.0",
        "build",
        "--locked",
        "--release",
        "--target",
        TARGET,
        "-p",
        "clock-bound-d",
        "--bin",
        "clockbound",
    ]);
    ran("cargo", &args, source, &cargo, CARGO_LIMIT)?;
    Ok(Path::new(here).join(format!("target/{TARGET}/release/clockbound")))
}

#[cfg(target_os = "linux")]
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let environ: Environ = std::env::vars_os().collect();
    finish(NAME, || {
        process::install_handlers()
            .map_err(|error| Stop::exit(2, &format!("{NAME}: the signal handlers: {error}")))?;
        build(top, args, &environ)
    })
}

/// `run` refuses the build with exit 2 on a host other than Linux, whose process controls the
/// build's steps need.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"clock-daemon-build: error: the tool needs Linux\n");
    2
}
