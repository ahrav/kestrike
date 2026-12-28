//! The children the tool starts, each under a time limit, and the names of one instrumented build.
//!
//! A child's standard output goes to a file of the tool's scratch directory, so no pipe fills while
//! the tool waits. At the limit the tool kills the child and reaps it.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};

use super::text::{self, Profile};

const BUILD: Duration = Duration::from_secs(3600);
const HELP: Duration = Duration::from_secs(60);
const MERGE: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_millis(20);

/// The checkout, the scratch directory of one run of the tool and the toolchain's `llvm-profdata`.
pub struct Run {
    pub top: PathBuf,
    pub scratch: PathBuf,
    profdata: PathBuf,
    files: usize,
}

/// `ended` starts `command` and returns its status, or kills and reaps it at `limit`.
fn ended(command: &mut Command, limit: Duration, what: &str) -> Result<ExitStatus, String> {
    let mut child = command
        .spawn()
        .map_err(|error| format!("{what} does not start: {error}"))?;
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(POLL),
            waited => {
                let killed = child.kill().and_then(|()| child.wait());
                return Err(match (waited, killed) {
                    (Err(error), _) => format!("the wait for {what} failed: {error}"),
                    (_, Err(error)) => {
                        format!("{what} passed {limit:?} and was not reaped: {error}")
                    }
                    _ => format!("{what} passed {limit:?} and was killed"),
                });
            }
        }
    }
}

impl Run {
    /// `new` makes the scratch directory under `target` of the checkout and finds `llvm-profdata`
    /// beside the target libraries of the `rustc` the checkout's directory selects.
    pub fn new(top: PathBuf) -> Result<Self, String> {
        let target = top.join("target");
        fs::create_dir_all(&target).map_err(|error| format!("{}: {error}", target.display()))?;
        let scratch = kestrike_tools::temp_dir::make_temp_dir("release-profile-", &target)
            .map_err(|error| format!("no scratch directory under {}: {error}", target.display()))?;
        let mut run = Self {
            top,
            scratch,
            profdata: PathBuf::new(),
            files: 0,
        };
        let mut rustc = Command::new("rustc");
        rustc.args(["--print", "target-libdir"]);
        let libraries = run.output(&mut rustc, HELP, "rustc --print target-libdir")?;
        let libraries = String::from_utf8_lossy(&libraries);
        run.profdata = Path::new(libraries.trim_end()).with_file_name("bin/llvm-profdata");
        if !run.profdata.is_file() {
            return Err(format!(
                "{} is no file: the tool needs the component llvm-tools of the toolchain, as \
                 `rustup component add llvm-tools` installs it",
                run.profdata.display()
            ));
        }
        Ok(run)
    }

    /// `compiler` returns the line of `rustc --version` for the `rustc` the checkout's directory
    /// selects.
    pub fn compiler(&mut self) -> Result<String, String> {
        let mut rustc = Command::new("rustc");
        rustc.arg("--version");
        let line = self.output(&mut rustc, HELP, "rustc --version")?;
        Ok(String::from_utf8_lossy(&line).trim().to_owned())
    }

    /// `file` returns a path of the scratch directory that no earlier call returned.
    pub fn file(&mut self, suffix: &str) -> PathBuf {
        self.files += 1;
        self.scratch.join(format!("{}{suffix}", self.files))
    }

    /// `output` runs `command` in the checkout's top and returns its standard output.
    ///
    /// # Errors
    ///
    /// The child does not start, passes `limit` or exits with another status than 0.
    fn output(
        &mut self,
        command: &mut Command,
        limit: Duration,
        what: &str,
    ) -> Result<Vec<u8>, String> {
        let path = self.file(".out");
        let out =
            File::create_new(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        command
            .current_dir(&self.top)
            .stdin(Stdio::null())
            .stdout(out);
        let status = ended(command, limit, what)?;
        if !status.success() {
            return Err(format!("{what} ended with {status}"));
        }
        fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))
    }

    /// `merged` runs `llvm-profdata merge` with `mode` over `inputs` into `output`.
    pub fn merged(&mut self, mode: &str, inputs: &[PathBuf], output: &Path) -> Result<(), String> {
        let mut merge = Command::new(&self.profdata);
        merge.args(["merge", mode, "-o"]).arg(output).args(inputs);
        let profdata = self.profdata.display().to_string();
        self.output(&mut merge, MERGE, &format!("{profdata} merge {mode}"))
            .map(drop)
    }

    /// `profile` returns the profile of `inputs`, merged and read in its text form.
    pub fn profile(&mut self, inputs: &[PathBuf]) -> Result<Profile, String> {
        let merged = self.file(".txt");
        self.merged("-text", inputs, &merged)?;
        let text = fs::read_to_string(&merged)
            .map_err(|error| format!("{}: {error}", merged.display()))?;
        text::parse(&text)
    }

    /// `built` builds `words` instrumented through `scripts/release-build.sh`, into the directory
    /// `target/instrumented-<at>` of the checkout, runs each program the build made with `--help`
    /// and returns the programs' file names and the profile of those runs: a record for each
    /// function the programs hold, whatever its counts. `at` is the build's place among the
    /// command's builds, so each keeps a directory under its own flags from one run to the next.
    ///
    /// # Errors
    ///
    /// The build fails or passes its limit, it makes no program, a program does not start or
    /// passes its limit, or the programs write no profile.
    pub fn built(
        &mut self,
        at: usize,
        words: &[OsString],
    ) -> Result<(Vec<String>, Profile), String> {
        let named = words.join(OsStr::new(" ")).to_string_lossy().into_owned();
        let mut build = Command::new("bash");
        build
            .arg(self.top.join("scripts/release-build.sh"))
            .args(["--instrumented", "--message-format=json-render-diagnostics"])
            .arg("--target-dir")
            .arg(self.top.join(format!("target/instrumented-{at}")))
            .args(words);
        let messages = self.output(
            &mut build,
            BUILD,
            &format!("the instrumented build of {named}"),
        )?;
        let mut programs = Vec::new();
        for line in String::from_utf8_lossy(&messages).lines() {
            if let Ok(Value::Object(message)) = json::parse(line)
                && let Some(Value::String(program)) = message.get("executable")
                && let Some(program) = program.to_str()
            {
                programs.push(PathBuf::from(program));
            }
        }
        if programs.is_empty() {
            return Err(format!("the instrumented build of {named} made no program"));
        }
        let raw = self.file("-raw");
        fs::create_dir(&raw).map_err(|error| format!("{}: {error}", raw.display()))?;
        for program in &programs {
            let mut help = Command::new(program);
            help.arg("--help")
                .env("LLVM_PROFILE_FILE", raw.join("%p-%m.profraw"))
                .current_dir(&raw)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            ended(&mut help, HELP, &format!("{} --help", program.display()))?;
        }
        let written = fs::read_dir(&raw).map_err(|error| format!("{}: {error}", raw.display()))?;
        let mut profiles = Vec::new();
        for entry in written {
            profiles.push(
                entry
                    .map_err(|error| format!("{}: {error}", raw.display()))?
                    .path(),
            );
        }
        if profiles.is_empty() {
            return Err(format!(
                "the programs of {named} wrote no profile under --help"
            ));
        }
        let names = programs.iter().filter_map(|program| program.file_name());
        let names = names
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        Ok((names, self.profile(&profiles)?))
    }
}
