//! [`host`] starts `bash scripts/tool.sh peak-rss run true` once for the test executable, as the
//! workspace lane's step `tool` does, with its record at the null device and up to [`BUILD`] for
//! the launcher's build, and then reads the pinned stable's host target with `rustc -vV`.
//! [`warmed`] makes that one call for a [`crate::rust_lane::Lane`] ahead of its first lane. The
//! cases whose lane lines start the tool through the launcher reuse the binary under
//! `target/tools/<host>/debug/` of this tree. Every start here and in those lines takes
//! `RUSTUP_HOME` and `CARGO_HOME` from [`homes`], so a lane line under a scratch `HOME` finds the
//! caller's toolchains.

use std::ffi::OsString;
use std::fs::{DirBuilder, File};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use crate::pre_push_checks::push::top;
use crate::restart::{bounded, executable, shell_word};
use crate::rust_lane::suite::{first, made};
use crate::rust_lane_workflows::workflow::{WORKFLOW, read};

/// The bound of the launcher's call, which can hold a cold build of the tools' binary.
const BUILD: Duration = Duration::from_secs(1800);

/// The bound of the `rustc -vV` that names the host target.
const PROBE: Duration = Duration::from_secs(60);

/// The sum of the limits of the two commands of [`warmed`], the launcher's call and the probe
/// behind it. A process that bounds a test process of its own, which makes that call, adds the
/// sum to the bound, as one budget for the whole of the started process. It is a sum of limits
/// and no measure of that process's longest wait.
pub(crate) const WARM: Duration = BUILD.saturating_add(PROBE);

/// The launcher's last line where it exits 127 for a missing `rustup` or pinned toolchain.
const MISSING: &str = r"\Atool\.sh: (?:no rustup on PATH|the pinned toolchain \S+ is not installed; install it with: rustup toolchain install \S+)\z";

/// `FOUND` caches this result of the launcher's call and the probe for the test executable.
enum Found {
    /// The host target that names the binary's directory.
    Host(String),
    /// The launcher's line for a missing toolchain or `rustup`.
    Missing(String),
    /// A diagnostic: the exit code and standard error of a failed launcher call, or the standard
    /// error of a probe that named no host target.
    Failed(String),
}

static FOUND: OnceLock<Found> = OnceLock::new();

/// `homes` is `RUSTUP_HOME` and `CARGO_HOME` as this test process resolves them, each an absolute
/// path: the variable's value, or `.rustup` and `.cargo` under `HOME` where it is unset or empty,
/// joined to the working directory where it is relative.
///
/// # Panics
///
/// `homes` panics if `HOME` is unset and either variable is unset or empty, or if the working
/// directory cannot be read.
pub(crate) fn homes() -> [(&'static str, PathBuf); 2] {
    let at = std::env::current_dir().expect("the working directory reads");
    [("RUSTUP_HOME", ".rustup"), ("CARGO_HOME", ".cargo")].map(|(name, default)| {
        let value = std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let home = std::env::var_os("HOME").expect("the test process has a HOME");
                PathBuf::from(home).join(default)
            });
        (name, at.join(value))
    })
}

pub(crate) fn peak_binary(host: &str) -> PathBuf {
    top().join(format!("target/tools/{host}/debug/kestrike-tools"))
}

/// When `$1 $2` equals `lane-read evidence`, the launcher delegates the call to Cargo's test
/// build of `kestrike-tools` with `.` as the top level.
pub(crate) fn evidence_line() -> String {
    format!(
        "[ \"${{1-}} ${{2-}}\" != 'lane-read evidence' ] || exec {} . \"$@\"\n",
        shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools")))
    )
}

pub(crate) fn evidenced(root: &Path) {
    let scripts = root.join("scripts");
    made(&scripts);
    executable(
        &scripts.join("tool.sh"),
        &format!("#!/bin/bash\n{}exit 97\n", evidence_line()),
    );
}

/// The `scripts/tool.sh` stand-in delegates selected calls to Cargo's test build of
/// `kestrike-tools`: `lane-read evidence`, the tool `native-install`, through whose word `answer`
/// the lane asks `pkg-config`, and, unless `launcher` contains the substring `lane-supervise`, the
/// tool `lane-supervise`. The added lines follow a leading `#!` line.
pub(crate) fn supervising(launcher: &str) -> String {
    let served = match launcher.contains("lane-supervise") {
        true => "native-install",
        false => "lane-supervise | native-install",
    };
    let lines = format!(
        "{}case \"${{1-}}\" in {served}) exec {} . \"$@\" ;; esac\n",
        evidence_line(),
        shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools")))
    );
    match launcher.split_once('\n') {
        Some((first, rest)) if first.starts_with("#!") => format!("{first}\n{lines}{rest}"),
        _ => format!("{lines}{launcher}"),
    }
}

pub(crate) fn stand_in_peak(root: &Path, host: &str, prober: Option<(&Path, u64)>) {
    made(root);
    let scripts = root.join("scripts");
    DirBuilder::new()
        .mode(0o700)
        .create(&scripts)
        .expect("create a private directory for the launcher");
    let holds = prober.map_or_else(String::new, |(path, seconds)| {
        format!(
            "if [ \"$#\" = 3 ] && [ \"$2\" = holds ]; then exec {} \"$3\" {seconds} pause; fi\n",
            shell_word(path)
        )
    });
    executable(
        &scripts.join("tool.sh"),
        &format!(
            "#!/bin/bash\ncase \"${{1-}}\" in peak-rss | lane-read | lane-supervise) ;; *) exit 97 ;; esac\n\
             {holds}exec {} . \"$@\"\n",
            shell_word(&peak_binary(host))
        ),
    );
    symlink(
        top().join("scripts/rust-lane.sh"),
        scripts.join("rust-lane.sh"),
    )
    .expect("the lane script is linked beside the launcher");
}

fn found() -> Found {
    let mut launcher = Command::new("bash");
    launcher
        .arg(top().join("scripts/tool.sh"))
        .args(["peak-rss", "run", "true"])
        .current_dir(top())
        .env("PEAK_RSS_RECORD", "/dev/null")
        .env_remove("PEAK_RSS_HOLD")
        .env("RUSTUP_AUTO_INSTALL", "0")
        .envs(homes())
        .stdin(Stdio::null());
    let ended = bounded(launcher, BUILD);
    let stderr = String::from_utf8_lossy(&ended.stderr).into_owned();
    let last = stderr.lines().last().unwrap_or_default();
    let missing = regex::Regex::new(MISSING).expect("the pattern compiles");
    match ended.status.code() {
        Some(0) => {}
        Some(127) if missing.is_match(last) => return Found::Missing(last.to_owned()),
        code => {
            return Found::Failed(format!(
                "the launcher's first call of peak-rss ended {code:?}: {stderr}"
            ));
        }
    }
    let stable = first(r#"(?m)^  STABLE: "([^"\n]+)"$"#, &read(WORKFLOW))[1].to_owned();
    let mut probe = Command::new("rustc");
    probe
        .arg(OsString::from(format!("+{stable}")))
        .arg("-vV")
        .env("RUSTUP_AUTO_INSTALL", "0")
        .envs(homes())
        .stdin(Stdio::null());
    let probed = bounded(probe, PROBE);
    let text = String::from_utf8_lossy(&probed.stdout);
    let host = regex::Regex::new(r"(?m)^host: (\S+)$").expect("the pattern compiles");
    match host.captures(&text) {
        Some(named) if probed.status.success() => Found::Host(named[1].to_owned()),
        _ => Found::Failed(format!(
            "rustc +{stable} -vV gave no host target: {}",
            String::from_utf8_lossy(&probed.stderr)
        )),
    }
}

/// `warmed` makes the launcher's one call of this test process, where no case has made it yet,
/// and waits for it: up to [`BUILD`] for a build of the tools' binary. A lane's own limit then
/// covers no such build, whichever of its lines starts a tool through the launcher first. A
/// launcher that finds no toolchain, or fails another way, is left to the cases that need it.
pub(crate) fn warmed() {
    FOUND.get_or_init(found);
}

/// `host` is the host target of the tools' binary that the launcher's call built, or `None` with
/// a `skipped:` line on standard output where the launcher found no `rustup` or no pinned
/// toolchain.
///
/// # Panics
///
/// `host` panics where the launcher's call or the probe failed another way, with its output, and
/// where either did not end inside its bound.
pub(crate) fn host() -> Option<String> {
    match FOUND.get_or_init(found) {
        Found::Host(host) => Some(host.clone()),
        Found::Missing(line) => {
            println!(
                "skipped: the lane's lines start the tool peak-rss through the launcher: {line}"
            );
            None
        }
        Found::Failed(output) => panic!("{output}"),
    }
}

/// The lines that open a stand-in for a command which `lane-supervise` stops at its limit, where
/// the stand-in stays at its `TERM` until the tool's line stands. The stand-in keeps the
/// standard error it was started with, which is the tool's own, at descriptor 3 and sends its
/// own lines to the null device, so the shell's word for a child that a signal ended reaches no
/// file. `said` returns once the file at descriptor 3 holds a line of the tool's, or after 400
/// looks a twentieth of a second apart, twenty seconds, which end inside the tool's grace of
/// thirty. The tool lives until its command has left, and the thread that writes its line with
/// it, so the write's time is the stand-in's and not the second the tool waits for it.
pub(crate) const SAID: &str = "exec 3>&2 2> /dev/null\n\
    said() {\n  local turn\n  for ((turn = 0; turn < 400; turn++)); do\n    \
    [[ $(< /dev/fd/3) != *'deadline: '* ]] || return 0\n    sleep 0.05\n  done\n}\n";

/// `staying` is a stand-in for a command of a lane's search path, as `sleep`, that runs until a
/// signal and stays at its `TERM` as [`SAID`] states. It drops the first directory of its
/// search path, where the case placed it, so its own `sleep` is the host's.
pub(crate) fn staying() -> String {
    format!(
        "#!/bin/bash\nPATH=${{PATH#*:}}\n{SAID}trap 'said; exit 143' TERM\n\
         while :; do sleep 0.1; done\n"
    )
}

/// `unread` is the lines of a launcher stand-in, ahead of its start of the tool, that give
/// `lane-supervise` a standard error which takes no byte: the write end `taking` of a pipe of
/// this test process that is full and whose read end the case holds and never reads, as
/// [`crate::lane_supervise::full`] leaves the two. The lines hand the launcher's own standard
/// error on at descriptor 9, and a `bash` ahead of the command takes it back, so the command
/// writes where the lane sent it and the tool's lines alone meet the pipe.
pub(crate) fn unread(taking: &File) -> String {
    format!(
        "if [ \"${{1-}}\" = lane-supervise ]; then\n  shift\n  ahead=()\n  while :; do\n    \
         case ${{1-}} in\n      --drain) ahead+=(\"$1\"); shift ;;\n      \
         --end) ahead+=(\"$1\" \"$2\"); shift 2 ;;\n      *) break ;;\n    esac\n  done\n  \
         exec 9>&2 2> /proc/{}/fd/{}\n  \
         set -- lane-supervise \"${{ahead[@]}}\" \"$1\" bash -c 'exec 2>&9 9>&-; exec \"$@\"' bash \"${{@:2}}\"\n\
         fi\n",
        std::process::id(),
        taking.as_raw_fd()
    )
}
