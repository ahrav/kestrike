//! `clock-daemon-build` builds the clock daemon and checks the executable against the audited digest.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::environ::{self, Environ};
use crate::genmc::configuration::unshaped_variables;
use crate::git::REPOSITORY_VARIABLES;
use crate::process::{self, INTERRUPT};
use crate::tools::json_field::document::{Stop, finish};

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

const PATCH_BYTES: u64 = 1 << 20;
const EXECUTABLE_BYTES: u64 = 1 << 28;
const GIT_LIMIT: Duration = Duration::from_secs(600);
const CARGO_LIMIT: Duration = Duration::from_secs(3600);

#[cfg(test)]
mod tests;

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

fn words(words: &[&'static str]) -> Vec<&'static OsStr> {
    words.iter().map(|word| OsStr::new(*word)).collect()
}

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

/// The Cargo configuration files above `dir`, the nearest first. A build in `dir` reads them,
/// whatever `CARGO_HOME` names.
fn configurations(dir: &Path) -> Vec<PathBuf> {
    let above = dir.ancestors().skip(1);
    let files =
        above.flat_map(|dir| ["config.toml", "config"].map(|name| dir.join(".cargo").join(name)));
    files.filter(|file| file.exists()).collect()
}

/// The two lines of the built and the audited digest. `configurations` are the files that
/// [`configurations`] names.
///
/// # Errors
///
/// Exit 1 where the two digests differ, with a line that names each of `configurations`.
pub fn verdict(built: &str, executable: &Path, configurations: &[PathBuf]) -> Result<String, Stop> {
    let built_line = format!("built {built} {}\n", executable.display());
    let table = format!("table {AUDITED_SHA256}\n");
    if built == AUDITED_SHA256 {
        return Ok(built_line + &table);
    }
    let files: Vec<String> = (configurations.iter())
        .map(|file| file.display().to_string())
        .collect();
    let read = match files.is_empty() {
        true => String::new(),
        false => format!(
            "{NAME}: these Cargo configuration files above the directory can change the executable: {}\n",
            files.join(", ")
        ),
    };
    Err(Stop {
        code: 1,
        stdout: built_line,
        stderr: format!(
            "{table}{NAME}: the executable's SHA-256 is no entry of the table: do not install it\n{read}"
        ),
        named: false,
    })
}

pub fn build(top: &Path, args: &[OsString], environ: &Environ) -> Result<String, Stop> {
    let usage = || Stop::exit(2, &format!("{NAME}: {USAGE}"));
    let [dir] = args else {
        return Err(usage());
    };
    if dir == "-h" || dir == "--help" {
        return Ok(format!("{USAGE}\n"));
    }
    if dir.as_encoded_bytes().starts_with(b"-") {
        return Err(usage());
    }
    let refused = |said: String| Stop::exit(2, &format!("{NAME}: {said}"));
    process::refuse_ignored_sigchld().map_err(refused)?;
    unshaped_variables(environ, &settings("").map(|(name, _)| name)).map_err(refused)?;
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
    let digest = hex(&whole(&executable, EXECUTABLE_BYTES)?);
    verdict(&digest, &executable, &configurations(&here))
}

/// The variables that the build sets for Cargo over its caller's, for the directory `here`.
fn settings(here: &str) -> [(&'static str, String); 5] {
    [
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
    ]
}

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
    for (name, value) in settings(here) {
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

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let environ: Environ = std::env::vars_os().collect();
    finish(NAME, || {
        process::install_handlers()
            .map_err(|error| Stop::exit(2, &format!("{NAME}: the signal handlers: {error}")))?;
        build(top, args, &environ)
    })
}
