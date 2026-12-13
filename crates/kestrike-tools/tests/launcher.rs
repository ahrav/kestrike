//! The tests run `scripts/tool.sh` against stand-ins for rustup, Cargo and the built binary. Each case
//! copies the launcher into a scratch tree whose top level holds `.github/workflows/agent-checks.yml`,
//! and starts the copy with `bash` by its absolute path. The first directory on `PATH` holds a stand-in
//! `rustup`, and a `git` and a `cargo` that each log a decoy line. The `rustup` stand-in prints its
//! `show`, `toolchain list` and `which` answers from files under `answers/`, writes a line to standard
//! error, and logs each call with its working directory, its rustup and Cargo homes and its rustup
//! variables. The `cargo` that `which` names stands beside a `rustc`, and each of the two writes a line
//! to each stream, logs its arguments and directory and records its environment; `rustc` fails where
//! its answer file says so, and `cargo` writes a binary that logs and prints its build's number, then
//! prints its arguments. The stand-ins log each argument in brackets,
//! so a merged, split or extra argument changes the logged line, and the scratch tree's path holds a space.
//! Each case checks the complete call log. A decoy's line, a missing resolution, a skipped build or an
//! earlier build's binary causes a log mismatch. A successful call's standard error must equal the
//! binary's line, and its standard output must start with the binary's marker. The pass-through, link and
//! `CDPATH` rows compare standard output in full.
//!
//! The `cargo` stand-in uses its last argument as the target directory. `build-noop` makes it skip the
//! write; `build-keeps` makes it preserve an existing binary.
//! When `build-says` exists, the `cargo` stand-in writes only that file's bytes to standard error and
//! exits 101. When `rustc-says` exists, the `rustc` stand-in writes only that file's bytes to standard
//! error and exits 1.
//! The `cargo` stand-in logs a `cargo metadata` call without counting a build and records the call's
//! environment in `metadata.env`. The call writes a line to each stream, repeats `build-says` on
//! standard error and exits 101. `configuration-loads` makes it exit 0, and `metadata-status` holds
//! another exit status. `cargo-leaves` makes a build remove the stand-in's own file, so the launcher's
//! next start of Cargo fails.
//!
//! The cases start the first `bash` on `PATH`, so a run under another release puts that release's
//! directory first there. Two rows tell forms of the attribute check apart on older releases alone: a
//! readonly `RUSTC` with no value on bash 4.4, where `${name@a}` is empty for such a name, and the values
//! that hold lines like records up to bash 5.1, where `declare -p` prints a value's line feed as it
//! stands.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

const HOST: &str = "stand-in-host";
const PIN: &str = "1.99.0";
const PATH_TAIL: &str = "/usr/bin:/bin";
const WRAPPER: &str = "/usr/bin/env";
/// A launcher call on stand-ins takes well under a second; a call that reaches this bound has hung.
const LIMIT: Duration = Duration::from_secs(60);
/// Bash may set these variables in the environment it passes to the binary.
const SHELL_SET: [&str; 4] = ["PWD", "OLDPWD", "SHLVL", "_"];
/// Variables the launcher clears or sets for the build, with at least one of each class it clears and
/// one whose name differs by case alone from `CARGO_BUILD_JOBS`, which it keeps.
const CLEARED: [&str; 14] = [
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_ENCODED_RUSTDOCFLAGS",
    "RUSTDOC",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_PROFILE_DEV_OPT_LEVEL",
    "CARGO_BUILD_TARGET",
    "CARGO_BUILD_RUSTC",
    "CARGO_BUILD_jobs",
    "CARGO_TARGET_DIR",
    "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
];

/// Names the launcher's attribute check reads: each name it lists one by one, and one of each prefix
/// class, which it reads where the name holds a value.
const CHECKED: [&str; 16] = [
    "RUSTUP_HOME",
    "CARGO_HOME",
    "RUSTUP_TOOLCHAIN",
    "RUSTUP_AUTO_INSTALL",
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_ENCODED_RUSTDOCFLAGS",
    "RUSTDOC",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_BUILD_DIR",
    "CARGO_PROFILE_DEV_OPT_LEVEL",
    "CARGO_BUILD_TARGET",
    "CARGO_TARGET_DIR",
];

/// `ALLOWED` mirrors the launcher's `allowed` list in order.
const ALLOWED: [&str; 21] = [
    "PATH",
    "HOME",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "RUSTUP_TOOLCHAIN",
    "RUSTUP_AUTO_INSTALL",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_BUILD_DIR",
    "CARGO_BUILD_JOBS",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "LC_COLLATE",
    "LC_CTYPE",
    "LC_MESSAGES",
    "LC_MONETARY",
    "LC_NUMERIC",
    "LC_TIME",
    "TERM",
];

const RUSTUP: &str = r#"#!/bin/sh
root='@ROOT@'
args=
for arg; do args="$args[$arg]"; done
printf 'rustup %s|%s|RUSTUP_HOME=%s|CARGO_HOME=%s|RUSTUP_TOOLCHAIN=%s|RUSTUP_AUTO_INSTALL=%s\n' "$args" \
  "$(pwd -P)" "${RUSTUP_HOME-unset}" "${CARGO_HOME-unset}" "${RUSTUP_TOOLCHAIN-unset}" \
  "${RUSTUP_AUTO_INSTALL-unset}" >> "$root/log"
echo 'info: the stand-in rustup on standard error' >&2
case $#$args in
'1[show]') [ ! -e "$root/answers/read-stdin" ] || cat > "$root/rustup.stdin"; cat "$root/answers/show" ;;
'2[toolchain][list]') [ ! -e "$root/answers/list-fails" ] && cat "$root/answers/list" ;;
'4[which][--toolchain]'*'][cargo]') [ ! -e "$root/answers/which-fails" ] && cat "$root/answers/cargo" ;;
*) exit 3 ;;
esac
"#;

const CARGO: &str = r#"#!/bin/sh
root='@ROOT@'
args=
for arg; do args="$args[$arg]"; done
started() {
  [ ! -r "/proc/$PPID/cmdline" ] || cat "/proc/$PPID/cmdline" > "$root/$1.argv"
  [ ! -r "/proc/$PPID/environ" ] || cat "/proc/$PPID/environ" > "$root/$1.start"
}
if [ "${1-}" = metadata ]; then
  printf 'cargo %s|%s\n' "$args" "$(pwd -P)" >> "$root/log"
  env > "$root/metadata.env"
  started metadata
  echo 'stand-in cargo metadata: standard output'
  [ ! -e "$root/answers/metadata-prints" ] || cat "$root/answers/metadata-prints"
  if [ -e "$root/answers/metadata-says" ]; then
    cat "$root/answers/metadata-says" >&2
  else
    echo 'warning: the stand-in cargo metadata on standard error' >&2
    [ ! -e "$root/answers/build-says" ] || cat "$root/answers/build-says" >&2
  fi
  [ ! -e "$root/answers/configuration-loads" ] || exit 0
  [ ! -e "$root/answers/metadata-status" ] || exit "$(cat "$root/answers/metadata-status")"
  exit 101
fi
build=$(( $(cat "$root/builds") + 1 ))
echo "$build" > "$root/builds"
printf 'cargo %s|%s\n' "$args" "$(pwd -P)" >> "$root/log"
env > "$root/cargo.env"
started cargo
[ ! -e "$root/answers/cargo-leaves" ] || rm -f -- "$0"
if [ -e "$root/answers/build-says" ]; then
  cat "$root/answers/build-says" >&2
  exit 101
fi
echo 'stand-in cargo: compiling'
echo 'warning: the stand-in cargo on standard error' >&2
if [ -e "$root/answers/build-fails" ]; then
  echo 'error: the stand-in build fails' >&2
  exit 101
fi
[ ! -e "$root/answers/build-noop" ] || exit 0
for arg; do target=$arg; done
binary="$target/@HOST@/debug/kestrike-tools"
[ ! -e "$root/answers/build-keeps" ] || [ ! -e "$binary" ] || exit 0
mkdir -p "${binary%/*}"
cat > "$binary.new" <<EOF
#!/bin/sh
echo "binary $build" >> '$root/log'
pwd -P > '$root/binary.dir'
env > '$root/binary.env'
cat > '$root/binary.stdin'
echo "marker $build"
printf '%s\n' "\$@"
echo 'the binary on standard error' >&2
exit 7
EOF
chmod 755 "$binary.new" && mv -f "$binary.new" "$binary"
"#;

const RUSTC: &str = r#"#!/bin/sh
root='@ROOT@'
args=
for arg; do args="$args[$arg]"; done
printf 'rustc %s|%s\n' "$args" "$(pwd -P)" >> "$root/log"
env > "$root/rustc.env"
[ ! -r "/proc/$PPID/cmdline" ] || cat "/proc/$PPID/cmdline" > "$root/rustc.argv"
[ ! -r "/proc/$PPID/environ" ] || cat "/proc/$PPID/environ" > "$root/rustc.start"
if [ -e "$root/answers/rustc-says" ]; then
  cat "$root/answers/rustc-says" >&2
  exit 1
fi
echo 'rustc 1.99.0 (stand-in)'
echo 'warning: the stand-in rustc on standard error' >&2
if [ -e "$root/answers/rustc-fails" ]; then
  echo 'error: the stand-in rustc fails' >&2
  exit 1
fi
"#;

const DECOY: &str = r#"#!/bin/sh
echo "decoy $0 $*" >> '@ROOT@/log'
exit 3
"#;

use crate::stand_in::executable as script;

/// The absolute path of `bash` on the test process's own `PATH`, resolved against the test process's
/// directory. Cases start it from any working directory with any `PATH` for the launcher.
fn bash() -> &'static Path {
    static BASH: OnceLock<PathBuf> = OnceLock::new();
    BASH.get_or_init(|| {
        let path = std::env::var_os("PATH").unwrap_or_else(|| OsString::from(PATH_TAIL));
        let found = std::env::split_paths(&path)
            .map(|directory| directory.join("bash"))
            .find(|candidate| {
                fs::metadata(candidate)
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            })
            .expect("bash is on PATH");
        std::path::absolute(found).expect("bash's path is made absolute")
    })
}

fn kill_group(group: u32) {
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{group}")])
        .stderr(Stdio::null())
        .status();
}

/// Runs `command` in a process group of its own with `stdin` on its standard input and both streams
/// captured. If the call is still running or a stream remains open at [`LIMIT`], `finish` kills the
/// whole group and panics.
fn finish(mut command: Command, stdin: &[u8]) -> Output {
    let mut child = command
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the call starts");
    let mut input = child.stdin.take().expect("standard input is a pipe");
    let bytes = stdin.to_vec();
    let writer = thread::spawn(move || {
        let _ = input.write_all(&bytes);
    });
    let drain = |mut stream: Box<dyn Read + Send>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).expect("the stream reads");
            bytes
        })
    };
    let stdout = drain(Box::new(child.stdout.take().expect("a pipe")));
    let stderr = drain(Box::new(child.stderr.take().expect("a pipe")));
    let deadline = Instant::now() + LIMIT;
    loop {
        let exited = child.try_wait().expect("the call is polled").is_some();
        if exited && writer.is_finished() && stdout.is_finished() && stderr.is_finished() {
            break;
        }
        if Instant::now() >= deadline {
            kill_group(child.id());
            let _ = child.wait();
            panic!("the call ran past {LIMIT:?}");
        }
        thread::sleep(Duration::from_millis(5));
    }
    let status = child.wait().expect("the call is reaped");
    writer.join().expect("the writer ends");
    Output {
        status,
        stdout: stdout.join().expect("standard output is drained"),
        stderr: stderr.join().expect("standard error is drained"),
    }
}

fn workflow_text(end: &str) -> String {
    [
        "name: checks",
        "env:",
        &format!("  STABLE: \"{PIN}\""),
        "jobs:",
        "  run: rustup toolchain install \"$STABLE\"",
        "",
    ]
    .join(end)
}

/// A scratch tree with the launcher's copy under `top/`, the stand-ins, their answers under `answers/`,
/// the call log and a caller's directory. It is removed on drop.
struct Tree {
    root: PathBuf,
}

impl Tree {
    fn new(workflow: &[u8]) -> Self {
        let env = fs::metadata(WRAPPER).expect("the cases need /usr/bin/env");
        assert!(
            env.is_file() && env.permissions().mode() & 0o111 != 0,
            "/usr/bin/env is executable"
        );
        let scratch = crate::scratch_support::scratch_root()
            .canonicalize()
            .expect("the scratch directory resolves");
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = loop {
            let at = NEXT.fetch_add(1, Ordering::Relaxed);
            let root = scratch.join(format!("launcher {} {at}", std::process::id()));
            match DirBuilder::new().mode(0o700).create(&root) {
                Ok(()) => break root,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{}: {error}", root.display()),
            }
        };
        let text = root
            .to_str()
            .expect("the scratch path reads as UTF-8")
            .to_owned();
        assert!(!text.contains('\''), "the scratch path holds no quote");
        assert!(
            !text.contains('='),
            "the scratch path holds no `=`, which gives the rustc path the empty wrappers"
        );
        let tree = Self { root };
        for directory in [
            "top/scripts",
            "top/.github/workflows",
            "top/crates/kestrike-tools/src",
            "bin",
            "decoy",
            "toolchain/bin",
            "answers",
            "caller",
        ] {
            fs::create_dir_all(tree.at(directory)).expect("the directory is made");
        }
        let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
        fs::copy(launcher, tree.launcher()).expect("the launcher is copied");
        fs::write(tree.workflow(), workflow).expect("the workflow is written");
        fs::write(tree.at("top/Cargo.lock"), "# the lock file\n")
            .expect("the lock file is written");
        fs::write(
            tree.at("top/crates/kestrike-tools/src/main.rs"),
            "fn main() {}\n",
        )
        .expect("the source is written");
        fs::write(tree.at("builds"), "0\n").expect("the build count is written");
        fs::write(tree.at("log"), "").expect("the log is written");
        tree.answer(
            "show",
            Some(&format!("Default host: {HOST}\nrustup home:  {text}\n")),
        );
        tree.answer(
            "list",
            Some(&format!("nightly-{HOST}\n{PIN}-{HOST} (default)\n")),
        );
        tree.answer("cargo", Some(&format!("{text}/toolchain/bin/cargo\n")));
        script(&tree.at("bin/rustup"), &tree.fill(RUSTUP));
        for decoy in ["bin/git", "bin/cargo", "decoy/rustup"] {
            script(&tree.at(decoy), &tree.fill(DECOY));
        }
        script(&tree.at("toolchain/bin/cargo"), &tree.fill(CARGO));
        script(&tree.at("toolchain/bin/rustc"), &tree.fill(RUSTC));
        tree
    }

    fn fill(&self, template: &str) -> String {
        let root = self.root.to_str().expect("the scratch path reads as UTF-8");
        template.replace("@ROOT@", root).replace("@HOST@", HOST)
    }

    fn at(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    fn top(&self) -> String {
        self.at("top").display().to_string()
    }

    fn launcher(&self) -> PathBuf {
        self.at("top/scripts/tool.sh")
    }

    fn workflow(&self) -> PathBuf {
        self.at("top/.github/workflows/agent-checks.yml")
    }

    /// Cargo's cache of rustc's answers under the build directory.
    fn cache(&self) -> PathBuf {
        self.at("top/target/tools/.rustc_info.json")
    }

    fn binary(&self) -> PathBuf {
        self.at(&format!("top/target/tools/{HOST}/debug/kestrike-tools"))
    }

    /// Writes the answer file `name`, or removes it for `None`.
    fn answer(&self, name: &str, text: Option<&str>) {
        let path = self.at(&format!("answers/{name}"));
        match text {
            Some(text) => fs::write(&path, text).expect("the answer is written"),
            None => fs::remove_file(&path).expect("the answer is removed"),
        }
    }

    fn default_path(&self) -> String {
        format!("{}:{PATH_TAIL}", self.at("bin").display())
    }

    /// A `PATH` of the stand-ins' directory alone.
    fn isolated_path(&self) -> String {
        self.at("bin").display().to_string()
    }

    /// Starts `bash <launcher> <args>` in `caller` with an environment of `PATH` and `env` alone.
    fn start(
        &self,
        launcher: &Path,
        caller: &Path,
        path: &str,
        env: &[(&str, &str)],
        args: &[&str],
    ) -> Output {
        self.start_with_input(launcher, caller, path, env, args, b"")
    }

    fn start_with_input(
        &self,
        launcher: &Path,
        caller: &Path,
        path: &str,
        env: &[(&str, &str)],
        args: &[&str],
        stdin: &[u8],
    ) -> Output {
        let mut command = Command::new(bash());
        command
            .arg(launcher)
            .args(args)
            .current_dir(caller)
            .env_clear()
            .env("PATH", path)
            .envs(env.iter().copied());
        finish(command, stdin)
    }

    fn call(&self, args: &[&str]) -> Output {
        self.start(
            &self.launcher(),
            &self.at("caller"),
            &self.default_path(),
            &[],
            args,
        )
    }

    /// Returns the lines logged since the last read and empties the log.
    fn take_log(&self) -> Vec<String> {
        let text = fs::read_to_string(self.at("log")).expect("the log reads");
        fs::write(self.at("log"), "").expect("the log is emptied");
        text.lines().map(str::to_owned).collect()
    }

    fn environment(&self, name: &str) -> BTreeMap<String, String> {
        let text = fs::read_to_string(self.at(name)).expect("the environment record reads");
        text.lines()
            .map(|line| {
                let (name, value) = line.split_once('=').expect("each line is NAME=VALUE");
                (name.to_owned(), value.to_owned())
            })
            .filter(|(name, _)| !SHELL_SET.contains(&name.as_str()))
            .collect()
    }

    /// The log of a call that resolves `pin`, builds once and starts build `build`'s binary, with the
    /// rustup homes `homes` as rustup sees them.
    fn resolved(&self, pin: &str, homes: (&str, &str), build: u32) -> Vec<String> {
        let top = self.top();
        let (rustup_home, cargo_home) = homes;
        let rustup = |call: &str| {
            format!(
                "rustup {call}|{top}|RUSTUP_HOME={rustup_home}|CARGO_HOME={cargo_home}|\
                 RUSTUP_TOOLCHAIN=unset|RUSTUP_AUTO_INSTALL=0"
            )
        };
        vec![
            rustup("[show]"),
            rustup("[toolchain][list]"),
            rustup(&format!("[which][--toolchain][{pin}][cargo]")),
            format!("rustc [-vV]|{top}"),
            format!(
                "cargo [build][--locked][--quiet][--package][kestrike-tools][--bin][kestrike-tools][--target]\
                 [{HOST}][--target-dir][{top}/target/tools]|{top}"
            ),
            format!("binary {build}"),
        ]
    }

    /// The log of a call refused after its first `calls` entries of [`Tree::resolved`].
    fn resolved_until(&self, calls: usize) -> Vec<String> {
        let mut log = self.resolved(PIN, ("unset", "unset"), 0);
        log.truncate(calls);
        log
    }

    /// Builds the binary of build 1 through a successful call, so a later refusal has an old binary to
    /// leave unstarted.
    fn with_old_binary(self) -> Self {
        let output = self.call(&["first"]);
        ran("the old binary's build", &output, 1);
        assert_eq!(self.take_log(), self.resolved(PIN, ("unset", "unset"), 1));
        self
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("the stream reads as UTF-8")
}

/// Asserts that build `build`'s binary ran, and that standard error holds its line alone: the
/// preparation and the stand-ins it starts add nothing to either stream.
fn ran(row: &str, output: &Output, build: u32) {
    assert_eq!(output.status.code(), Some(7), "{row}: {output:?}");
    assert_eq!(
        text(&output.stderr),
        "the binary on standard error\n",
        "{row}"
    );
    let marker = format!("marker {build}\n");
    assert!(
        text(&output.stdout).starts_with(&marker),
        "{row}: {output:?}"
    );
}

/// Asserts that a call exited 127 with `stderr` as its whole standard error and an empty standard
/// output.
fn refused(row: &str, output: &Output, stderr: &str) {
    assert_eq!(output.status.code(), Some(127), "{row}: {output:?}");
    assert_eq!(text(&output.stderr), stderr, "{row}");
    assert!(output.stdout.is_empty(), "{row}: {output:?}");
}

/// Asserts that a call exited 127 with the one launcher line `line` and started neither rustup, Cargo
/// nor a binary.
fn refused_early(tree: &Tree, row: &str, output: &Output, line: &str) {
    refused(row, output, &format!("tool.sh: {line}\n"));
    assert_eq!(tree.take_log(), Vec::<String>::new(), "{row}");
}

/// The expected build environment combines retained `caller` values from [`ALLOWED`] with launcher settings.
fn built_with(tree: &Tree, caller: &[(&str, &str)], rustc: &str, wrapper: &str) {
    let pinned = format!("{PIN}-{HOST}");
    let mut expected: BTreeMap<String, String> = caller
        .iter()
        .filter(|(name, _)| ALLOWED.contains(name))
        .filter(|(name, _)| !CLEARED.contains(name))
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    expected.insert("PATH".to_owned(), tree.default_path());
    for (name, value) in [
        ("RUSTUP_TOOLCHAIN", pinned.as_str()),
        ("RUSTUP_AUTO_INSTALL", "0"),
        ("RUSTC", rustc),
        ("RUSTC_WRAPPER", wrapper),
        ("RUSTC_WORKSPACE_WRAPPER", wrapper),
        ("CARGO_BUILD_BUILD_DIR", "target/tools"),
    ] {
        expected.insert(name.to_owned(), value.to_owned());
    }
    assert_eq!(tree.environment("cargo.env"), expected);
    assert_eq!(tree.environment("rustc.env"), expected);
}

enum Pin {
    Read,
    NoneSingle,
    /// `NotInstalled` carries the workflow pin when rustup's installed toolchain list has zero matches.
    NotInstalled(&'static str),
}

/// Each row is a workflow text and what the launcher makes of it. A line ends at `\n`, `\r\n` or a lone
/// `\r`; a pin is `STABLE: "VALUE"` after spaces or tabs alone, with text after the closing quote allowed.
/// The launcher reads `Pin::NoneSingle` from an empty value, a value that holds a space, a tab or a NUL
/// byte, a value that reaches the line's end before its closing quote, a file with zero pin lines and a
/// file with two.
#[test]
fn the_pin_is_read_by_the_line_rule() {
    let lf = workflow_text("\n");
    let quoted = format!("\"{PIN}\"");
    let rows: Vec<(&str, String, Pin)> = vec![
        ("line feed", lf.clone(), Pin::Read),
        (
            "carriage return and line feed",
            workflow_text("\r\n"),
            Pin::Read,
        ),
        ("lone carriage return", workflow_text("\r"), Pin::Read),
        ("tab indent", lf.replace("  STABLE", "\tSTABLE"), Pin::Read),
        ("no indent", lf.replace("  STABLE", "STABLE"), Pin::Read),
        (
            "first line",
            format!("  STABLE: {quoted}\nname: checks\n"),
            Pin::Read,
        ),
        (
            "trailing space",
            lf.replace(&quoted, &format!("{quoted} ")),
            Pin::Read,
        ),
        (
            "trailing comment",
            lf.replace(&quoted, &format!("{quoted} # pinned \"x\"")),
            Pin::Read,
        ),
        (
            "an unclosed value on the line before",
            lf.replace("env:\n", "env:\n  STABLE: \"x\n"),
            Pin::Read,
        ),
        (
            "text before the key",
            lf.replace("  STABLE", "  x STABLE"),
            Pin::NoneSingle,
        ),
        (
            "a quote before the key",
            lf.replace("  STABLE", "  a: \"b\" STABLE"),
            Pin::NoneSingle,
        ),
        ("empty value", lf.replace(&quoted, "\"\""), Pin::NoneSingle),
        (
            "value with a space",
            lf.replace(&quoted, "\"1.99 .0\""),
            Pin::NoneSingle,
        ),
        (
            "value across lines",
            lf.replace(&quoted, "\"1.99\n.0\""),
            Pin::NoneSingle,
        ),
        (
            "no closing quote at the end",
            format!("name: x\n  STABLE: \"{PIN}"),
            Pin::NoneSingle,
        ),
        (
            "NUL in the key",
            lf.replace("STABLE", "STA\0BLE"),
            Pin::NoneSingle,
        ),
        ("no pin", lf.replace("STABLE", "UNSTABLE"), Pin::NoneSingle),
        (
            "two pins",
            lf.replace("env:\n", &format!("env:\n  STABLE: {quoted}\n")),
            Pin::NoneSingle,
        ),
        (
            "NUL in the value",
            lf.replace(&quoted, "\"1.99\0.0\""),
            Pin::NoneSingle,
        ),
        (
            "value with a tab",
            lf.replace(&quoted, "\"1.99\t.0\""),
            Pin::NoneSingle,
        ),
        (
            "value with a vertical tab",
            lf.replace(&quoted, "\"1.99\u{b}.0\""),
            Pin::NoneSingle,
        ),
        (
            "value with a form feed",
            lf.replace(&quoted, "\"1.99\u{c}.0\""),
            Pin::NoneSingle,
        ),
        (
            "a control byte in the value",
            lf.replace(&quoted, "\"1.99\u{2}.0\u{7f}\""),
            Pin::NoneSingle,
        ),
        (
            "bytes above ASCII in the value",
            lf.replace(&quoted, "\"1.99\u{a0}.0\u{2003}\""),
            Pin::NoneSingle,
        ),
        (
            "an empty value on the line before",
            lf.replace("env:\n", "env:\n  STABLE: \"\"\n"),
            Pin::Read,
        ),
        (
            "an unclosed value before a lone carriage return",
            lf.replace("env:\n", "env:\n  STABLE: \"x\r"),
            Pin::Read,
        ),
        (
            "a glob value",
            lf.replace(&quoted, "\"*\""),
            Pin::NotInstalled("*"),
        ),
        (
            "the closing quote at the end",
            format!("name: x\n  STABLE: {quoted}"),
            Pin::Read,
        ),
        ("an empty file", String::new(), Pin::NoneSingle),
    ];
    for (row, workflow, pin) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        fs::write(tree.workflow(), &workflow).expect("the row's workflow is written");
        let output = tree.call(&["scan-weakened-tests"]);
        match pin {
            Pin::Read => {
                ran(row, &output, 2);
                assert_eq!(
                    tree.take_log(),
                    tree.resolved(PIN, ("unset", "unset"), 2),
                    "{row}"
                );
            }
            Pin::NoneSingle => {
                let line = format!(
                    "{} pins no single STABLE toolchain",
                    tree.workflow().display()
                );
                refused_early(&tree, row, &output, &line);
            }
            Pin::NotInstalled(read) => {
                let line = format!(
                    "tool.sh: the pinned toolchain {read}-{HOST} is not installed; install it with: \
                     rustup toolchain install {read}\n"
                );
                refused(row, &output, &line);
                assert_eq!(tree.take_log(), tree.resolved_until(2), "{row}");
            }
        }
    }

    let tree = Tree::new(lf.as_bytes()).with_old_binary();
    fs::write(tree.workflow(), lf.replace("STABLE", "UNSTABLE")).expect("the workflow is written");
    fs::remove_file(tree.at("bin/rustup")).expect("the stand-in is removed");
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.isolated_path(),
        &[],
        &["scan-weakened-tests"],
    );
    let line = format!(
        "{} pins no single STABLE toolchain",
        tree.workflow().display()
    );
    refused_early(&tree, "no pin and no rustup", &output, &line);
}

/// `env` supplies the caller's locale variables, and `startup` holds the text of the startup file that
/// bash reads from `BASH_ENV`. `width` is the number of characters the shell counts in `é`, the bytes
/// 0xC3 0xA9: 1 in a UTF-8 locale and 2 in the C locale.
struct Shell {
    name: String,
    env: Vec<(&'static str, &'static str)>,
    startup: &'static str,
    width: &'static str,
}

fn shells(utf8: &'static str) -> Vec<Shell> {
    let shell = |name: &str, env: &[(&'static str, &'static str)], startup, width| Shell {
        name: format!("{name} with {utf8}"),
        env: env.to_vec(),
        startup,
        width,
    };
    let all = [("LC_ALL", utf8)];
    vec![
        shell("LC_ALL=C", &[("LC_ALL", "C")], "", "2"),
        shell("an environment with zero locale variables", &[], "", "2"),
        shell("LC_ALL", &all, "", "1"),
        shell("LC_CTYPE", &[("LC_CTYPE", utf8)], "", "1"),
        shell("LANG", &[("LANG", utf8)], "", "1"),
        shell("nocasematch", &all, "shopt -s nocasematch\n", "1"),
        shell("extglob", &all, "shopt -s extglob\n", "1"),
        shell(
            "ranges by collation",
            &all,
            "shopt -u globasciiranges\n",
            "1",
        ),
        shell(
            "the three options",
            &all,
            "shopt -s nocasematch extglob\nshopt -u globasciiranges\n",
            "1",
        ),
        shell(
            "an integer LC_ALL",
            &all,
            "shopt -s nocasematch\nshopt -u globasciiranges\ndeclare -i LC_ALL\n",
            "1",
        ),
        shell(
            "an inherited integer LC_ALL",
            &all,
            "shopt -s nocasematch localvar_inherit 2>/dev/null\nshopt -u globasciiranges\n\
             declare -i LC_ALL\n",
            "1",
        ),
        shell(
            "an inherited lower case LC_ALL",
            &all,
            "shopt -s nocasematch localvar_inherit 2>/dev/null\nshopt -u globasciiranges\n\
             declare -l LC_ALL\n",
            "1",
        ),
        shell(
            "LC_ALL as a name reference",
            &[("LANG", utf8)],
            "shopt -s nocasematch\nshopt -u globasciiranges\ndeclare -n LC_ALL=other\n",
            "1",
        ),
    ]
}

fn under(locale: &'static str, width: &'static str) -> Shell {
    Shell {
        name: format!("LC_ALL={locale}"),
        env: vec![("LC_ALL", locale)],
        startup: "",
        width,
    }
}

/// Bash reads `tree`'s `startup.sh` through `BASH_ENV` before it runs `script` from `tree`'s `caller`
/// directory.
fn start_from(tree: &Tree, shell: &Shell, script: &Path, path: &str) -> Output {
    let file = tree.at("startup.sh").display().to_string();
    let mut env = shell.env.clone();
    env.push(("BASH_ENV", file.as_str()));
    tree.start(
        script,
        &tree.at("caller"),
        path,
        &env,
        &["scan-weakened-tests"],
    )
}

/// `counted` returns bash's character count for `é` as text, followed by the probe's standard error.
fn counted(tree: &Tree, shell: &Shell) -> (String, String) {
    fs::write(tree.at("startup.sh"), shell.startup).expect("the startup file is written");
    fs::write(
        tree.at("width.sh"),
        "wide=$'\\xc3\\xa9'\nprintf '%s' \"${#wide}\"\n",
    )
    .expect("the probe is written");
    let output = start_from(tree, shell, &tree.at("width.sh"), &tree.default_path());
    (
        text(&output.stdout).to_owned(),
        text(&output.stderr).to_owned(),
    )
}

/// `pin` may contain invalid UTF-8; its bytes pass through unchanged.
fn workflow_pinning(pin: &[u8]) -> Vec<u8> {
    let text = workflow_text("\n");
    let (before, after) = text.split_once(PIN).expect("the workflow holds the pin");
    [before.as_bytes(), pin, after.as_bytes()].concat()
}

/// ASCII graphic bytes span 0x21 through 0x7E, inclusive.
#[test]
fn a_pin_holds_ascii_graphic_bytes_alone_from_every_shell() {
    let graphic: String = (0x21..=0x7E_u8)
        .filter(|&byte| byte != b'"')
        .map(char::from)
        .collect();
    let rows: [(&str, &[u8], bool); 13] = [
        ("an ordinary pin", PIN.as_bytes(), true),
        ("each graphic byte but the quote", graphic.as_bytes(), true),
        ("a no-break space", b"1.99\xC2\xA0.0", false),
        ("é in UTF-8", b"1.99\xC3\xA9.0", false),
        ("the byte 0x7F", b"1.99\x7F.0", false),
        ("a tab", b"1.99\t.0", false),
        ("a space", b"1.99 .0", false),
        ("the byte 0x01", b"1.99\x01.0", false),
        ("the Kelvin sign", b"1.99\xE2\x84\xAA.0", false),
        ("an ideographic space", b"1.99\xE3\x80\x80.0", false),
        ("a lone byte 0xE9", b"1.99\xE9.0", false),
        ("the byte 0x80", b"1.99\x80.0", false),
        ("the byte 0xFF", b"1.99\xFF.0", false),
    ];
    let mut locales = vec!["C.UTF-8"];
    let probe = Tree::new(workflow_text("\n").as_bytes());
    let collating = "en_US.UTF-8";
    if counted(&probe, &under(collating, "1")) == ("1".to_owned(), String::new()) {
        locales.push(collating);
    }
    for utf8 in locales {
        for shell in shells(utf8) {
            let tree = Tree::new(workflow_text("\n").as_bytes());
            assert_eq!(
                counted(&tree, &shell),
                (shell.width.to_owned(), String::new()),
                "{}: the cases need the locale {utf8}",
                shell.name
            );
            for (pin, bytes, accepted) in rows {
                let row = format!("{}, {pin}", shell.name);
                fs::write(tree.workflow(), workflow_pinning(bytes))
                    .expect("the row's workflow is written");
                let output = start_from(&tree, &shell, &tree.launcher(), &tree.default_path());
                if bytes == PIN.as_bytes() {
                    ran(&row, &output, 1);
                    assert_eq!(
                        tree.take_log(),
                        tree.resolved(PIN, ("unset", "unset"), 1),
                        "{row}"
                    );
                    if shell.startup.is_empty() {
                        let file = tree.at("startup.sh").display().to_string();
                        let mut caller = shell.env.clone();
                        caller.push(("BASH_ENV", file.as_str()));
                        let rustc = tree.at("toolchain/bin/rustc").display().to_string();
                        built_with(&tree, &caller, &rustc, WRAPPER);
                        let tool = tree.environment("binary.env");
                        for name in ["LC_ALL", "LC_CTYPE", "LANG"] {
                            let given = shell.env.iter().find(|(given, _)| *given == name);
                            assert_eq!(
                                tool.get(name).map(String::as_str),
                                given.map(|&(_, value)| value),
                                "{row}: the tool's {name}"
                            );
                        }
                    }
                } else if accepted {
                    let line = format!(
                        "tool.sh: the pinned toolchain {graphic}-{HOST} is not installed; install it \
                         with: rustup toolchain install {graphic}\n"
                    );
                    refused(&row, &output, &line);
                    assert_eq!(tree.take_log(), tree.resolved_until(2), "{row}");
                } else {
                    let line = format!(
                        "{} pins no single STABLE toolchain",
                        tree.workflow().display()
                    );
                    refused_early(&tree, &row, &output, &line);
                }
            }
        }
    }
}

#[test]
fn each_byte_value_in_a_pin_ends_the_same_way_under_the_c_and_utf_8_locales() {
    let mut differing = Vec::new();
    for locale in ["C", "C.UTF-8"] {
        let shell = under(locale, if locale == "C" { "2" } else { "1" });
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        assert_eq!(
            counted(&tree, &shell),
            (shell.width.to_owned(), String::new()),
            "the cases need the locale {locale}"
        );
        fs::remove_file(tree.at("bin/rustup")).expect("the stand-in is removed");
        for byte in 0..=u8::MAX {
            fs::write(
                tree.workflow(),
                workflow_pinning(&[b'1', b'.', byte, b'.', b'0']),
            )
            .expect("the row's workflow is written");
            let output = start_from(&tree, &shell, &tree.launcher(), &tree.isolated_path());
            let line = if (0x21..=0x7E).contains(&byte) {
                "tool.sh: no rustup on PATH\n".to_owned()
            } else {
                format!(
                    "tool.sh: {} pins no single STABLE toolchain\n",
                    tree.workflow().display()
                )
            };
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            let started = tree.take_log();
            if output.status.code() != Some(127)
                || stderr != line
                || !output.stdout.is_empty()
                || !started.is_empty()
            {
                differing.push((locale, format!("{byte:#04x}"), stderr, started));
            }
        }
    }
    assert_eq!(
        differing,
        [],
        "each byte from 0x21 to 0x7E reads as a pin's byte, and each other byte gives no single pin"
    );
}

#[test]
fn a_caller_s_readonly_lc_all_refuses_the_call() {
    let startups = [
        ("readonly", "readonly LC_ALL\n"),
        ("readonly with the value C", "readonly LC_ALL=C\n"),
        ("readonly in posix mode", "set -o posix\nreadonly LC_ALL\n"),
        (
            "readonly under inherit_errexit",
            "shopt -s inherit_errexit\nreadonly LC_ALL\n",
        ),
        (
            "readonly under localvar_inherit",
            "shopt -s localvar_inherit 2>/dev/null\nreadonly LC_ALL\n",
        ),
    ];
    for (name, startup) in startups {
        for env in [vec![], vec![("LC_ALL", "C.UTF-8")]] {
            let shell = Shell {
                name: format!("{name}, {env:?}"),
                env,
                startup,
                width: "",
            };
            let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
            fs::write(tree.at("startup.sh"), startup).expect("the startup file is written");
            let output = start_from(&tree, &shell, &tree.launcher(), &tree.default_path());
            refused_early(
                &tree,
                &shell.name,
                &output,
                "the variable LC_ALL is readonly",
            );

            fs::write(
                tree.workflow(),
                workflow_text("\n").replace("STABLE", "UNSTABLE"),
            )
            .expect("the workflow is written");
            let output = start_from(&tree, &shell, &tree.launcher(), &tree.default_path());
            let line = format!(
                "{} pins no single STABLE toolchain",
                tree.workflow().display()
            );
            refused_early(&tree, &format!("{}, no pin", shell.name), &output, &line);
        }
    }
}

/// What the launcher makes of a pin under one locale: it builds with the pin or it refuses the
/// workflow.
#[derive(Clone, Copy)]
enum Taken {
    Builds,
    Refused,
}

/// The chaos digests hash the pin's line where every byte of the pin is ASCII graphic, 0x21 to 0x7E, and
/// the launcher builds with such a pin under the C locale and under `C.UTF-8` alike. The digests refuse a
/// workflow whose pin holds another byte, and the launcher refuses the same workflow under both
/// locales: a pin with U+2003, a pin with a byte that is no UTF-8 and a pin with a tab. The case
/// fails on a host whose bash reads a letter of two bytes as one character under the C locale or as
/// two under `C.UTF-8`.
#[test]
fn a_pin_the_chaos_digests_hash_is_the_launcher_s_pin_under_each_locale() {
    use kestrike_tools::chaos_contract::projection::Input;
    use kestrike_tools::python::hexdigest;

    let locales = [("C", "2"), ("C.UTF-8", "1")];
    for (locale, letters) in locales {
        let mut command = Command::new(bash());
        command
            .args(["-c", r#"letter=$'\xc3\xa9'; printf '%s' "${#letter}""#])
            .env_clear()
            .env("LC_ALL", locale);
        let output = finish(command, b"");
        assert_eq!(output.status.code(), Some(0), "{locale}: {output:?}");
        assert_eq!(text(&output.stderr), "", "{locale}: bash takes the locale");
        assert_eq!(
            text(&output.stdout),
            letters,
            "{locale}: the characters bash counts in a letter of two bytes"
        );
    }
    let rows: [(&str, &[u8], bool, [Taken; 2]); 4] = [
        (
            "a plain pin",
            PIN.as_bytes(),
            true,
            [Taken::Builds, Taken::Builds],
        ),
        (
            "a pin with U+2003",
            "1.99\u{2003}.0".as_bytes(),
            false,
            [Taken::Refused, Taken::Refused],
        ),
        (
            "a pin with a byte that is no UTF-8",
            b"1.99\xff.0",
            false,
            [Taken::Refused, Taken::Refused],
        ),
        (
            "a pin with a tab",
            b"1.99\t.0",
            false,
            [Taken::Refused, Taken::Refused],
        ),
    ];
    for (row, pin, hashed, taken) in rows {
        let workflow = [
            &b"name: checks\nenv:\n  STABLE: \""[..],
            pin,
            b"\"\njobs:\n",
        ]
        .concat();
        match Input::Pin.sha256(&workflow) {
            Ok(digest) => {
                assert!(hashed, "{row}: the digests hash the pin's line");
                let line = [&b"  STABLE: \""[..], pin, b"\"\n"].concat();
                let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
                assert_eq!(digest, hexdigest(&line), "{row}");
            }
            Err(refusal) => {
                assert!(!hashed, "{row}: the digests refuse the workflow");
                assert!(refusal.reason().contains("no single STABLE"), "{row}");
            }
        }
        for ((locale, _), taken) in locales.into_iter().zip(taken) {
            let row = format!("{row} under {locale}");
            assert!(
                !hashed || matches!(taken, Taken::Builds),
                "{row}: the launcher builds with each pin the digests hash"
            );
            let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
            fs::write(tree.workflow(), &workflow).expect("the row's workflow is written");
            let output = tree.start(
                &tree.launcher(),
                &tree.at("caller"),
                &tree.default_path(),
                &[("LC_ALL", locale)],
                &["scan-weakened-tests"],
            );
            match taken {
                Taken::Builds => {
                    ran(&row, &output, 2);
                    assert_eq!(
                        tree.take_log(),
                        tree.resolved(text(pin), ("unset", "unset"), 2),
                        "{row}"
                    );
                }
                Taken::Refused => {
                    let line = format!(
                        "{} pins no single STABLE toolchain",
                        tree.workflow().display()
                    );
                    refused_early(&tree, &row, &output, &line);
                }
            }
        }
    }
}

/// The launcher follows workflow symlinks and checks the target type before opening the file, so it
/// rejects a FIFO before an open can block. The launcher reports `cannot read` if opening or reading a
/// regular file fails.
#[test]
fn the_workflow_file_must_be_a_regular_file() {
    type Make = fn(&Tree);
    let rows: [(&str, Make); 4] = [
        ("absent", |_| {}),
        ("a directory", |tree| {
            fs::create_dir(tree.workflow()).expect("the directory is made")
        }),
        ("a link to a device", |tree| {
            symlink("/dev/null", tree.workflow()).expect("the link is made");
        }),
        ("a FIFO", |tree| {
            let made = Command::new("mkfifo")
                .arg(tree.workflow())
                .status()
                .expect("mkfifo starts");
            assert!(made.success(), "the FIFO is made");
        }),
    ];
    for (row, make) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        fs::remove_file(tree.workflow()).expect("the workflow is removed");
        make(&tree);
        let output = tree.call(&["scan-weakened-tests"]);
        let line = format!("{} is not a regular file", tree.workflow().display());
        refused_early(&tree, row, &output, &line);
    }

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::set_permissions(tree.workflow(), fs::Permissions::from_mode(0o000))
        .expect("the mode is set");
    match File::open(tree.workflow()) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let output = tree.call(&["scan-weakened-tests"]);
            let line = format!("cannot read {}", tree.workflow().display());
            refused_early(&tree, "unreadable", &output, &line);
        }
        Err(error) => panic!("the mode 000 file: {error}"),
        Ok(_) => {
            eprintln!("the mode 000 row needs an account without CAP_DAC_OVERRIDE; it ran no call")
        }
    }

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::remove_file(tree.workflow()).expect("the workflow is removed");
    symlink("/proc/self/mem", tree.workflow()).expect("the link is made");
    let output = tree.call(&["scan-weakened-tests"]);
    let line = format!("cannot read {}", tree.workflow().display());
    refused_early(&tree, "a read error after the open", &output, &line);

    let tree = Tree::new(b"");
    fs::write(tree.at("pins.yml"), workflow_text("\n")).expect("the target is written");
    fs::remove_file(tree.workflow()).expect("the workflow is removed");
    symlink(tree.at("pins.yml"), tree.workflow()).expect("the link is made");
    let output = tree.call(&["scan-weakened-tests"]);
    ran("a link to a file", &output, 1);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));
}

/// A relative `RUSTUP_HOME` and `CARGO_HOME`, and a relative `PATH` entry that holds `rustup`, resolve
/// against the caller's directory for rustup and Cargo, which run in the top level; the binary gets the
/// caller's own values and runs in the caller's directory. The decoy `rustup` later on `PATH` is what a
/// lookup from the top level finds. An absolute `RUSTUP_HOME` and `CARGO_HOME` reach rustup unchanged.
/// When `RUSTUP_HOME` is unset, the launcher resolves a relative `CARGO_HOME` against the caller's
/// directory. An empty `CARGO_HOME` stays empty.
#[test]
fn relative_homes_and_path_resolve_against_the_callers_directory() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let homes = |file: &str, rustup: Option<&str>, cargo: Option<&str>| {
        let record = tree.environment(file);
        assert_eq!(
            record.get("RUSTUP_HOME").map(String::as_str),
            rustup,
            "{file}"
        );
        assert_eq!(
            record.get("CARGO_HOME").map(String::as_str),
            cargo,
            "{file}"
        );
    };
    let caller = tree.at("caller");
    fs::create_dir(caller.join("tools")).expect("the directory is made");
    script(&caller.join("tools/rustup"), &tree.fill(RUSTUP));
    let path = format!(
        "tools:{}:{}:{PATH_TAIL}",
        tree.at("decoy").display(),
        tree.at("bin").display()
    );
    let env = [
        ("RUSTUP_HOME", "rustup-home"),
        ("CARGO_HOME", "../cargo-home"),
    ];
    let output = tree.start(
        &tree.launcher(),
        &caller,
        &path,
        &env,
        &["scan-weakened-tests"],
    );
    ran("relative", &output, 1);
    let rustup_home = format!("{}/rustup-home", caller.display());
    let cargo_home = format!("{}/../cargo-home", caller.display());
    assert_eq!(
        tree.take_log(),
        tree.resolved(PIN, (&rustup_home, &cargo_home), 1)
    );
    let cargo = tree.environment("cargo.env");
    assert_eq!(cargo.get("RUSTUP_HOME"), Some(&rustup_home));
    assert_eq!(cargo.get("CARGO_HOME"), Some(&cargo_home));
    let binary = tree.environment("binary.env");
    assert_eq!(
        binary.get("RUSTUP_HOME").map(String::as_str),
        Some("rustup-home")
    );
    assert_eq!(
        binary.get("CARGO_HOME").map(String::as_str),
        Some("../cargo-home")
    );
    assert_eq!(binary.get("PATH"), Some(&path));
    let directory =
        fs::read_to_string(tree.at("binary.dir")).expect("the binary's directory reads");
    assert_eq!(directory, format!("{}\n", caller.display()));

    let env = [
        ("RUSTUP_HOME", "/x/rustup-home"),
        ("CARGO_HOME", "/x/cargo-home"),
    ];
    let output = tree.start(
        &tree.launcher(),
        &caller,
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("absolute", &output, 2);
    assert_eq!(
        tree.take_log(),
        tree.resolved(PIN, ("/x/rustup-home", "/x/cargo-home"), 2)
    );
    for file in ["cargo.env", "binary.env"] {
        homes(file, Some("/x/rustup-home"), Some("/x/cargo-home"));
    }

    let env = [("CARGO_HOME", "cargo-home")];
    let output = tree.start(
        &tree.launcher(),
        &caller,
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("cargo home alone", &output, 3);
    let cargo_home = format!("{}/cargo-home", caller.display());
    assert_eq!(
        tree.take_log(),
        tree.resolved(PIN, ("unset", &cargo_home), 3)
    );
    homes("cargo.env", None, Some(&cargo_home));
    homes("binary.env", None, Some("cargo-home"));

    let env = [("RUSTUP_HOME", ""), ("CARGO_HOME", "")];
    let output = tree.start(
        &tree.launcher(),
        &caller,
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("empty", &output, 4);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", ""), 4));
    homes("cargo.env", None, Some(""));
    homes("binary.env", Some(""), Some(""));

    let env = [
        ("RUSTUP_HOME", "rustup-home"),
        ("CARGO_HOME", "../cargo-home"),
    ];
    let output = tree.start(
        &tree.launcher(),
        &caller,
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("relative homes on an absolute PATH", &output, 5);
    assert_eq!(
        tree.take_log(),
        tree.resolved(
            PIN,
            (&rustup_home, &format!("{}/../cargo-home", caller.display())),
            5
        )
    );

    let env = [
        ("PWD", "/proc/self/cwd"),
        ("RUSTUP_HOME", "rustup-home"),
        ("CARGO_HOME", "cargo-home"),
    ];
    let output = tree.start(&tree.launcher(), &caller, &path, &env, &["x"]);
    ran("PWD through /proc/self/cwd", &output, 6);
    let cargo_home = format!("{}/cargo-home", caller.display());
    assert_eq!(
        tree.take_log(),
        tree.resolved(PIN, (&rustup_home, &cargo_home), 6)
    );
    homes("cargo.env", Some(&rustup_home), Some(&cargo_home));
    homes("binary.env", Some("rustup-home"), Some("cargo-home"));
}

/// Each call resolves the toolchain, starts the pinned `rustc -vV` once, runs one build and starts the
/// binary that build left: cold, warm twice, with the binary dated a day ahead, with a source dated in the
/// year 2000, and with the lock file changed and then absent. Each build and its `rustc -vV` get the
/// pinned toolchain's full name, the rustc beside its cargo, the `/usr/bin/env` wrappers and the cleared
/// variables. A successful call leaves Cargo's cache file as it stands.
#[test]
fn cargo_is_asked_on_every_call() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let dated = |path: &Path, time: SystemTime| {
        File::open(path)
            .expect("the file opens")
            .set_modified(time)
            .expect("the time is set");
    };
    type Change = Box<dyn Fn(&Tree)>;
    let changes: Vec<(&str, Change)> = vec![
        ("cold", Box::new(|_| {})),
        ("warm", Box::new(|_| {})),
        ("warm again", Box::new(|_| {})),
        (
            "binary in the future",
            Box::new(move |tree| {
                dated(
                    &tree.binary(),
                    SystemTime::now() + Duration::from_secs(86_400),
                );
            }),
        ),
        (
            "source in the past",
            Box::new(move |tree| {
                let past = SystemTime::UNIX_EPOCH + Duration::from_secs(946_684_800);
                dated(&tree.at("top/crates/kestrike-tools/src/main.rs"), past);
            }),
        ),
        (
            "lock changed",
            Box::new(|tree| fs::write(tree.at("top/Cargo.lock"), "# changed\n").expect("written")),
        ),
        (
            "lock absent",
            Box::new(|tree| fs::remove_file(tree.at("top/Cargo.lock")).expect("removed")),
        ),
    ];
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    let mut caller: Vec<(&str, &str)> = CLEARED
        .iter()
        .map(|&name| (name, "caller's value"))
        .collect();
    caller.push(("CARGO_BUILD_JOBS", "3"));
    let start = || {
        tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &caller,
            &["scan-weakened-tests", "--help"],
        )
    };
    for (build, (row, change)) in (1..).zip(changes) {
        change(&tree);
        let output = start();
        ran(row, &output, build);
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build),
            "{row}"
        );
        built_with(&tree, &caller, &rustc, WRAPPER);
    }

    fs::write(tree.cache(), "{}").expect("the cache is written");
    tree.answer("build-noop", Some(""));
    let output = start();
    ran("a build that compiles nothing", &output, 7);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 7));
    built_with(&tree, &caller, &rustc, WRAPPER);
    let cache = fs::read_to_string(tree.cache()).expect("a successful call keeps the cache");
    assert_eq!(cache, "{}");
}

/// Where the pinned rustc's path holds a `=`, which `/usr/bin/env` would read as an assignment, both
/// wrappers are the empty value; elsewhere they are `/usr/bin/env`, as `cargo_is_asked_on_every_call`
/// shows.
#[test]
fn a_rustc_path_with_an_equals_sign_gets_the_empty_wrappers() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    fs::create_dir_all(tree.at("tool=chain/bin")).expect("the directory is made");
    fs::rename(
        tree.at("toolchain/bin/cargo"),
        tree.at("tool=chain/bin/cargo"),
    )
    .expect("moved");
    fs::rename(
        tree.at("toolchain/bin/rustc"),
        tree.at("tool=chain/bin/rustc"),
    )
    .expect("moved");
    let cargo = tree.at("tool=chain/bin/cargo").display().to_string();
    tree.answer("cargo", Some(&format!("{cargo}\n")));
    let output = tree.call(&["scan-weakened-tests"]);
    ran("equals sign", &output, 1);
    let rustc = tree.at("tool=chain/bin/rustc").display().to_string();
    built_with(&tree, &[], &rustc, "");
}

/// With a working binary of an earlier call in place, each state the launcher refuses exits 127 with its
/// line and starts no binary: rustup absent from `PATH`, a `show` that names no host, two, or an empty
/// one before the host, a host with a `/`, a failing `toolchain list`, a list without the pin, a failing
/// `which` or one whose reply is no absolute path, a `rustc` missing or not executable beside `cargo`, a
/// `rustc -vV` that fails or cannot start, a cache path that is a link, a dangling link or a directory,
/// a variable the launcher clears or sets given an attribute other than export through `BASH_ENV`, a read
/// of those variables' attributes that gives no record, and a failed build, which also prints Cargo's
/// output. The calls a refusal needs come first in the log, and nothing after them. A
/// failed probe or build removes the cache file, and the call after it builds again; a refused link
/// leaves its target unchanged. A launcher whose directory is gone, read through a descriptor of its
/// deleted file, cannot find the top level.
#[test]
fn each_refused_state_exits_127_and_starts_no_binary() {
    let pinned = format!("{PIN}-{HOST}");
    let no_host = "rustup names no single host".to_owned();
    type Make = fn(&Tree);
    let rows: [(&str, Make, usize, String); 10] = [
        (
            "no host",
            |tree| tree.answer("show", Some("rustup home: x\n")),
            1,
            no_host.clone(),
        ),
        (
            "two hosts",
            |tree| {
                let two = format!("Default host: {HOST}\nDefault host: other\n");
                tree.answer("show", Some(&two))
            },
            1,
            no_host.clone(),
        ),
        (
            "a host with a slash",
            |tree| tree.answer("show", Some("Default host: a/b\n")),
            1,
            no_host.clone(),
        ),
        (
            "an empty host before the host",
            |tree| {
                tree.answer(
                    "show",
                    Some(&format!("Default host: \nDefault host: {HOST}\n")),
                )
            },
            1,
            no_host,
        ),
        (
            "no toolchain list",
            |tree| tree.answer("list-fails", Some("")),
            2,
            "rustup lists no toolchains".to_owned(),
        ),
        (
            "pin not installed",
            |tree| tree.answer("list", Some(&format!("nightly-{HOST}\n{PIN}-other\n"))),
            2,
            format!(
                "the pinned toolchain {pinned} is not installed; install it with: rustup toolchain \
                 install {PIN}"
            ),
        ),
        (
            "no cargo",
            |tree| tree.answer("which-fails", Some("")),
            3,
            format!("the pinned toolchain {pinned} has no cargo"),
        ),
        (
            "a which reply that is no absolute path",
            |tree| tree.answer("cargo", Some("true\n")),
            3,
            format!("the pinned toolchain {pinned} has no cargo"),
        ),
        (
            "no rustc",
            |tree| fs::remove_file(tree.at("toolchain/bin/rustc")).expect("removed"),
            3,
            format!("the pinned toolchain {pinned} has no rustc"),
        ),
        (
            "rustc not executable",
            |tree| {
                let rustc = tree.at("toolchain/bin/rustc");
                fs::set_permissions(rustc, fs::Permissions::from_mode(0o644)).expect("set")
            },
            3,
            format!("the pinned toolchain {pinned} has no rustc"),
        ),
    ];
    // Each row runs once in bash's own mode and once in posix mode, which `POSIXLY_CORRECT` sets.
    for (row, make, calls, line) in rows {
        for posix in [&[][..], &[("POSIXLY_CORRECT", "1")][..]] {
            let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
            make(&tree);
            let output = tree.start(
                &tree.launcher(),
                &tree.at("caller"),
                &tree.default_path(),
                posix,
                &["scan-weakened-tests"],
            );
            refused(row, &output, &format!("tool.sh: {line}\n"));
            assert_eq!(tree.take_log(), tree.resolved_until(calls), "{row}");
        }
    }

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::remove_file(tree.at("bin/rustup")).expect("removed");
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.isolated_path(),
        &[],
        &["scan-weakened-tests"],
    );
    refused_early(&tree, "no rustup", &output, "no rustup on PATH");

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let home = tree.root.display().to_string();
    let env = [("HOME", home.as_str())];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        "~/bin",
        &env,
        &["scan-weakened-tests"],
    );
    refused_early(&tree, "a literal ~ entry", &output, "no rustup on PATH");

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(tree.cache(), "{}").expect("the cache is written");
    tree.answer("build-fails", Some(""));
    let output = tree.call(&["scan-weakened-tests"]);
    refused(
        "failed build",
        &output,
        "stand-in cargo: compiling\nwarning: the stand-in cargo on standard error\n\
         error: the stand-in build fails\ntool.sh: the build of kestrike-tools failed\n",
    );
    assert_eq!(tree.take_log(), tree.resolved_until(5));
    assert!(!tree.cache().exists(), "a failed build removes the cache");
    tree.answer("build-fails", None);
    let output = tree.call(&["scan-weakened-tests"]);
    ran("the build after a failed one", &output, 3);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 3));

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(tree.cache(), "{}").expect("the cache is written");
    tree.answer("rustc-fails", Some(""));
    let output = tree.call(&["scan-weakened-tests"]);
    refused(
        "a rustc that fails its probe",
        &output,
        "rustc 1.99.0 (stand-in)\nwarning: the stand-in rustc on standard error\n\
         error: the stand-in rustc fails\ntool.sh: the build of kestrike-tools failed\n",
    );
    assert_eq!(tree.take_log(), tree.resolved_until(4));
    assert!(!tree.cache().exists(), "a failed probe removes the cache");
    tree.answer("rustc-fails", None);
    let output = tree.call(&["scan-weakened-tests"]);
    ran("the call after a failed probe", &output, 2);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 2));

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    script(
        &tree.at("toolchain/bin/rustc"),
        "#!/nonexistent/interpreter\n",
    );
    let output = tree.call(&["scan-weakened-tests"]);
    assert_eq!(output.status.code(), Some(127), "{output:?}");
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    let lines: Vec<&str> = text(&output.stderr).lines().collect();
    assert!(
        lines.len() == 2
            && lines[0].contains(&format!("{rustc}: "))
            && lines[1] == "tool.sh: the build of kestrike-tools failed",
        "bash's line for the rustc that cannot start, then the launcher's: {output:?}"
    );
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        tree.take_log(),
        tree.resolved_until(3),
        "a rustc that cannot start"
    );

    type Place = fn(&Tree);
    let places: [(&str, Place); 3] = [
        ("a link to a file", |tree| {
            symlink(tree.at("outside.json"), tree.cache()).expect("the link is made")
        }),
        ("a dangling link", |tree| {
            symlink(tree.at("absent.json"), tree.cache()).expect("the link is made")
        }),
        ("a directory", |tree| {
            fs::create_dir(tree.cache()).expect("the directory is made")
        }),
    ];
    for (row, place) in places {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        fs::write(tree.at("outside.json"), "the link's target\n").expect("the target is written");
        place(&tree);
        let output = tree.call(&["scan-weakened-tests"]);
        let line = format!(
            "tool.sh: {} is not a regular file\n",
            tree.cache().display()
        );
        refused(row, &output, &line);
        assert_eq!(tree.take_log(), tree.resolved_until(4), "{row}");
        let target = fs::read_to_string(tree.at("outside.json")).expect("the target reads");
        assert_eq!(target, "the link's target\n", "{row}");
        assert!(!tree.at("absent.json").exists(), "{row}");
        assert!(
            fs::symlink_metadata(tree.cache()).is_ok(),
            "{row}: the path stays"
        );
    }

    // Each startup file runs in the launcher's shell through `BASH_ENV`, with `RUSTFLAGS` and
    // `CARGO_PROFILE_DEV_OPT_LEVEL` set by the caller. Bash reads no startup file in posix mode, so the
    // second call of each row sets that mode in the file's first line.
    let refused_at_startup = |row: &str, startup: &str, line: &str| {
        for startup in [startup.to_owned(), format!("set -o posix\n{startup}")] {
            let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
            fs::write(tree.at("startup.sh"), &startup).expect("the startup file is written");
            let file = tree.at("startup.sh").display().to_string();
            let env = [
                ("BASH_ENV", file.as_str()),
                ("RUSTFLAGS", "caller's value"),
                ("CARGO_PROFILE_DEV_OPT_LEVEL", "3"),
            ];
            let output = tree.start(
                &tree.launcher(),
                &tree.at("caller"),
                &tree.default_path(),
                &env,
                &["scan-weakened-tests"],
            );
            refused_early(&tree, &format!("{row}: {startup:?}"), &output, line);
        }
    };

    let readonly = [
        ("an exported RUSTFLAGS", "readonly RUSTFLAGS\n", "RUSTFLAGS"),
        ("an unset RUSTC", "declare -r RUSTC\n", "RUSTC"),
        (
            "a CARGO_PROFILE_ name",
            "readonly CARGO_PROFILE_DEV_OPT_LEVEL\n",
            "CARGO_PROFILE_DEV_OPT_LEVEL",
        ),
        (
            "a RUSTC made readonly with no value",
            "readonly RUSTC\n",
            "RUSTC",
        ),
        (
            "a readonly RUSTC_WRAPPER that holds a value",
            "readonly RUSTC_WRAPPER=/usr/bin/true\n",
            "RUSTC_WRAPPER",
        ),
    ];
    for (row, startup, name) in readonly {
        refused_at_startup(row, startup, &format!("the variable {name} is readonly"));
    }
    // One call for each name the check reads, so no earlier name's refusal stands in for a later one.
    for name in CHECKED {
        let startup = format!("export {name}=/value\nreadonly {name}\n");
        let line = format!("the variable {name} is readonly");
        refused_at_startup(&format!("a readonly {name}"), &startup, &line);
    }
    // Bash through 5.2 rejects `[` as a function name in POSIX mode, so each row starts the launcher in
    // the default mode.
    for status in [1, 0] {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        let startup = format!("[() {{ return {status}; }}\nreadonly RUSTFLAGS\n");
        fs::write(tree.at("startup.sh"), &startup).expect("the startup file is written");
        let file = tree.at("startup.sh").display().to_string();
        let env = [("BASH_ENV", file.as_str()), ("RUSTFLAGS", "caller's value")];
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &env,
            &["scan-weakened-tests"],
        );
        let line = "the variable RUSTFLAGS is readonly";
        refused_early(&tree, &format!("{startup:?}"), &output, line);
    }

    // `unset` and `export` of a name reference act on its target, so the name itself would reach the
    // build unset or with the target's name as its value.
    let references = [
        (
            "a reference named RUSTC",
            "declare -n RUSTC=OTHER\n",
            "RUSTC",
        ),
        (
            "a reference named RUSTC_WRAPPER",
            "declare -n RUSTC_WRAPPER=OTHER\n",
            "RUSTC_WRAPPER",
        ),
        (
            "a reference to a variable that holds a value",
            "OTHER=/usr/bin/true\ndeclare -n RUSTC=OTHER\n",
            "RUSTC",
        ),
        ("a reference with no target", "declare -n RUSTC\n", "RUSTC"),
        ("a readonly reference", "declare -rn RUSTC=OTHER\n", "RUSTC"),
        (
            "a reference named as the caller's RUSTFLAGS",
            "declare -n RUSTFLAGS=OTHER\n",
            "RUSTFLAGS",
        ),
        (
            "a reference named as the caller's CARGO_PROFILE_ name",
            "declare -n CARGO_PROFILE_DEV_OPT_LEVEL=OTHER\n",
            "CARGO_PROFILE_DEV_OPT_LEVEL",
        ),
    ];
    for (row, startup, name) in references {
        let line = format!("the variable {name} is a name reference");
        refused_at_startup(row, startup, &line);
    }

    // An array is not exported, and an assignment stores its value changed under the integer and case
    // attributes. The trace attribute stands for every attribute the launcher names no line for. A name
    // with two refused attributes gets the line of the earlier one in the order name reference,
    // readonly, array, integer, case, other. With `nocasematch` set, the name the launcher leaves alone
    // is still that exact name.
    let attributes = [
        (
            "an indexed array",
            "declare -a RUSTC\n",
            "RUSTC is an array",
        ),
        (
            "an exported indexed array",
            "declare -ax RUSTC_WRAPPER\n",
            "RUSTC_WRAPPER is an array",
        ),
        (
            "an associative array",
            "declare -A RUSTC_WORKSPACE_WRAPPER\n",
            "RUSTC_WORKSPACE_WRAPPER is an array",
        ),
        (
            "an integer",
            "declare -i CARGO_BUILD_BUILD_DIR\n",
            "CARGO_BUILD_BUILD_DIR is an integer",
        ),
        (
            "the caller's RUSTFLAGS made an integer",
            "declare -i RUSTFLAGS\n",
            "RUSTFLAGS is an integer",
        ),
        (
            "a lower case attribute",
            "declare -l RUSTC\n",
            "RUSTC carries a case attribute",
        ),
        (
            "an upper case attribute",
            "declare -u RUSTUP_TOOLCHAIN\n",
            "RUSTUP_TOOLCHAIN carries a case attribute",
        ),
        (
            "a capitalizing attribute",
            "declare -c RUSTUP_AUTO_INSTALL\n",
            "RUSTUP_AUTO_INSTALL carries a case attribute",
        ),
        (
            "a trace attribute on an exported name",
            "declare -tx RUSTDOC=/usr/bin/true\n",
            "RUSTDOC carries the attribute t",
        ),
        (
            "an array named as the caller's CARGO_PROFILE_ name",
            "declare -a CARGO_PROFILE_DEV_OPT_LEVEL\n",
            "CARGO_PROFILE_DEV_OPT_LEVEL is an array",
        ),
        (
            "a readonly array",
            "declare -ar RUSTC\n",
            "RUSTC is readonly",
        ),
        (
            "an integer array",
            "declare -ai RUSTC\n",
            "RUSTC is an array",
        ),
        (
            "an integer associative array",
            "declare -Ai RUSTC\n",
            "RUSTC is an array",
        ),
        (
            "a lower case integer",
            "declare -il RUSTC\n",
            "RUSTC is an integer",
        ),
        (
            "a traced lower case name",
            "declare -lt RUSTC\n",
            "RUSTC carries a case attribute",
        ),
        (
            "an associative array with nocasematch set",
            "shopt -s nocasematch\ndeclare -A RUSTC\n",
            "RUSTC is an array",
        ),
        (
            "a readonly CARGO_BUILD_jobs with nocasematch set",
            "shopt -s nocasematch\nexport CARGO_BUILD_jobs=3\nreadonly CARGO_BUILD_jobs\n",
            "CARGO_BUILD_jobs is readonly",
        ),
    ];
    for (row, startup, tail) in attributes {
        refused_at_startup(row, startup, &format!("the variable {tail}"));
    }

    // The check takes each name from the positional parameters, so an attribute that a working variable
    // inherits from the caller's variable of its name, under `localvar_inherit` from bash 5.0 on, changes
    // no name the check looks up. A function named `declare` is passed over for the builtin. Under
    // `inherit_errexit`, as in posix mode, the check's subshell starts with errexit set.
    let working = [
        (
            "a reference with a lower case name inherited",
            "shopt -s localvar_inherit 2>/dev/null\ndeclare -l name\ndeclare -n RUSTC=OTHER\n",
            "RUSTC is a name reference",
        ),
        (
            "a readonly RUSTFLAGS with a lower case name inherited",
            "shopt -s localvar_inherit 2>/dev/null\ndeclare -l name\nreadonly RUSTFLAGS\n",
            "RUSTFLAGS is readonly",
        ),
        (
            "a declare function that prints no record",
            "readonly RUSTC\ndeclare() { :; }\n",
            "RUSTC is readonly",
        ),
        (
            "a declare function that fails",
            "readonly RUSTC\ndeclare() { return 1; }\n",
            "RUSTC is readonly",
        ),
        (
            "errexit inherited by a command substitution",
            "shopt -s inherit_errexit\nreadonly RUSTC\n",
            "RUSTC is readonly",
        ),
    ];
    for (row, startup, tail) in working {
        refused_at_startup(row, startup, &format!("the variable {tail}"));
    }

    // The read gives no record for a name that is readonly: the `declare` builtin is disabled, or a
    // shell function stands in the place of `builtin`.
    let unread = [
        ("a disabled declare", "readonly RUSTC\nenable -n declare\n"),
        (
            "a builtin function that prints no record",
            "readonly RUSTC\nbuiltin() { :; }\n",
        ),
        (
            "a builtin function that prints another text",
            "readonly RUSTC\nbuiltin() { echo text; }\n",
        ),
        (
            "a builtin function that fails",
            "readonly RUSTC\nbuiltin() { return 1; }\n",
        ),
    ];
    for (row, startup) in unread {
        let line = "cannot read the attributes of the build's variables";
        refused_at_startup(row, startup, line);
    }

    // With `set` disabled the launcher refuses the shell ahead of every `set` it would run.
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(tree.at("startup.sh"), "readonly RUSTFLAGS\nenable -n set\n")
        .expect("the startup file is written");
    let file = tree.at("startup.sh").display().to_string();
    let env = [("BASH_ENV", file.as_str()), ("RUSTFLAGS", "caller's value")];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &env,
        &["scan-weakened-tests"],
    );
    assert_eq!(output.status.code(), Some(126), "{output:?}");
    assert_eq!(
        text(&output.stderr),
        format!("{REFUSED_AT}{DISABLED}\n"),
        "a disabled set: {output:?}"
    );
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(tree.take_log(), Vec::<String>::new(), "a disabled set");

    let tree = Tree::new(workflow_text("\n").as_bytes());
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            r#"exec 3<"$1" && rm -rf "$2" && exec "$3" /dev/fd/3 scan-weakened-tests"#,
            "sh",
        ])
        .arg(tree.launcher())
        .arg(tree.at("top"))
        .arg(bash())
        .current_dir(tree.at("caller"))
        .env_clear()
        .env("PATH", tree.default_path());
    let output = finish(command, b"");
    assert_eq!(output.status.code(), Some(127), "{output:?}");
    assert!(
        text(&output.stderr).ends_with("tool.sh: cannot find the top level\n"),
        "{output:?}"
    );
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(tree.take_log(), Vec::<String>::new());
}

/// The attribute check reads each name from that name's own record and passes a name that carries the
/// export attribute or none. A call runs where a caller's value holds lines that read as the records of
/// other names, where each name is exported and empty, set and not exported, exported with no value or
/// declared with no value, where `CARGO_BUILD_JOBS`, which the launcher neither clears nor sets, is
/// readonly or an array, where a working variable of the check inherits the integer attribute, and in
/// posix mode. The loop that clears the caller's prefix-class variables takes its names the same way and
/// keeps the one name `CARGO_BUILD_JOBS`, whose letters it reads exactly with `nocasematch` set or unset,
/// in posix mode too, and through no `[` command.
#[test]
fn a_writable_variable_passes_the_attribute_check() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    let file = tree.at("startup.sh").display().to_string();

    let caller = [
        ("RUSTFLAGS", "a\ndeclare -r RUSTC\nb"),
        (
            "CARGO_ENCODED_RUSTFLAGS",
            "a\ndeclare -n RUSTC_WRAPPER=\"OTHER\"\n",
        ),
        ("CARGO_PROFILE_DEV_OPT_LEVEL", "3\ndeclare -rx CARGO_HOME"),
        ("CARGO_TARGET_DIR", "\ndeclare -r RUSTFLAGS=\"a"),
    ];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &caller,
        &["x"],
    );
    ran("values that hold lines like records", &output, 1);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));
    built_with(&tree, &caller, &rustc, WRAPPER);

    let names = CHECKED.join(" ");
    let empty: Vec<(&str, &str)> = CHECKED.iter().map(|&name| (name, "")).collect();
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &empty,
        &["x"],
    );
    ran("each name exported and empty", &output, 2);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", ""), 2));
    built_with(&tree, &[("CARGO_HOME", "")], &rustc, WRAPPER);

    let assigned: String = CHECKED
        .iter()
        .map(|name| format!("{name}=/value\n"))
        .collect();
    let rows = [
        ("each name set and not exported", assigned, None),
        (
            "each name exported with no value",
            format!("export {names}\n"),
            None,
        ),
        (
            "each name declared with no value",
            format!("declare {names}\n"),
            None,
        ),
        (
            "a readonly CARGO_BUILD_JOBS",
            "readonly CARGO_BUILD_JOBS\n".to_owned(),
            Some("3"),
        ),
        (
            "an array CARGO_BUILD_JOBS",
            "declare -a CARGO_BUILD_JOBS=(3)\n".to_owned(),
            None,
        ),
        (
            "an integer name inherited",
            "shopt -s localvar_inherit 2>/dev/null\ndeclare -i name=0\n".to_owned(),
            None,
        ),
    ];
    for (build, (row, startup, jobs)) in (3..).zip(rows) {
        fs::write(tree.at("startup.sh"), startup).expect("the startup file is written");
        let mut caller = vec![("BASH_ENV", file.as_str())];
        caller.extend(jobs.map(|jobs| ("CARGO_BUILD_JOBS", jobs)));
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &caller,
            &["x"],
        );
        ran(row, &output, build);
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build),
            "{row}"
        );
        built_with(&tree, &caller, &rustc, WRAPPER);
    }

    // The clearing loop holds no name in a working variable either: with a caller's variable `name` that
    // is lower case under `localvar_inherit`, or readonly, each of the caller's prefix-class variables is
    // cleared.
    // Each `nocasematch` startup file exports `KESTRIKE_MATCH` when `[[ a == A ]]` gives the row's expected result.
    // Each row checks the binary's `KESTRIKE_MATCH` to verify that Bash read the startup file.
    // The last row's startup file exports `KESTRIKE_MATCH` when `[ a = b ]` succeeds, confirming that Bash
    // used the row's `[` function.
    let rows = [
        (
            "a lower case name inherited",
            "shopt -s localvar_inherit 2>/dev/null\ndeclare -l name\n",
            None,
        ),
        ("a readonly name", "readonly name\n", None),
        (
            "CARGO_BUILD_jobs with nocasematch unset",
            "shopt -u nocasematch\n[[ a == A ]] || export KESTRIKE_MATCH=exact\n",
            Some("exact"),
        ),
        (
            "CARGO_BUILD_jobs with nocasematch set",
            "shopt -s nocasematch\n[[ a == A ]] && export KESTRIKE_MATCH=folded\n",
            Some("folded"),
        ),
        (
            "CARGO_BUILD_jobs with nocasematch set in posix mode",
            "set -o posix\nshopt -s nocasematch\n[[ a == A ]] && export KESTRIKE_MATCH=posix\n",
            Some("posix"),
        ),
        (
            "a function named [ that answers 0",
            "[() { return 0; }\n[ a = b ] && export KESTRIKE_MATCH=function\n",
            Some("function"),
        ),
    ];
    for (build, (row, startup, marker)) in (9..).zip(rows) {
        fs::write(tree.at("startup.sh"), startup).expect("the startup file is written");
        let caller = [
            ("BASH_ENV", file.as_str()),
            ("CARGO_PROFILE_DEV_OPT_LEVEL", "3"),
            ("CARGO_BUILD_TARGET", "caller's value"),
            ("CARGO_TARGET_DIR", "caller's value"),
            ("CARGO_BUILD_JOBS", "3"),
            ("CARGO_BUILD_jobs", "4"),
        ];
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &caller,
            &["x"],
        );
        ran(row, &output, build);
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build),
            "{row}"
        );
        built_with(&tree, &caller, &rustc, WRAPPER);
        assert_eq!(
            tree.environment("binary.env")
                .get("KESTRIKE_MATCH")
                .map(String::as_str),
            marker,
            "{row}"
        );
    }

    let caller = [("POSIXLY_CORRECT", "y"), ("RUSTFLAGS", "caller's value")];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &caller,
        &["x"],
    );
    ran("posix mode", &output, 15);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 15));
    built_with(&tree, &caller, &rustc, WRAPPER);
}

/// The launcher's preparation reads no byte of the caller's standard input, so the binary receives every
/// byte the caller wrote, such as Git's ref lines.
#[test]
fn the_preparation_reads_no_byte_of_the_binary_s_standard_input() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    tree.answer("read-stdin", Some(""));
    let input = b"refs/heads/a 1 refs/heads/a 2\nrefs/heads/b 3 refs/heads/b 4\n";
    let output = tree.start_with_input(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &[],
        &["pre-push-checks"],
        input,
    );
    ran("input", &output, 1);
    let read = fs::read(tree.at("rustup.stdin")).expect("the preparation's read is recorded");
    assert_eq!(read, b"");
    let stdin = fs::read(tree.at("binary.stdin")).expect("the binary's standard input reads");
    assert_eq!(stdin, input);
}

/// A successful call prints nothing of its own: the binary's standard output, standard error and exit
/// code come back, the binary reads the caller's standard input, runs in the caller's directory with the
/// top level's canonical path and the caller's arguments, and sees the caller's environment unchanged
/// apart from the variables bash sets. The rustup calls see neither the caller's `RUSTUP_TOOLCHAIN` nor
/// its `RUSTUP_AUTO_INSTALL`, and the build sees the cleared variables removed. A launcher started
/// through a link to its file, a chain of links with a relative target, a link to the top level, or a
/// relative path with `CDPATH` set passes the same canonical path. A shell function named `rustup` in the
/// caller's environment is passed over for the `rustup` on `PATH`.
#[test]
fn a_successful_call_passes_the_caller_through() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let caller_dir = tree.at("caller");
    let mut caller: Vec<(&str, &str)> = CLEARED
        .iter()
        .map(|&name| (name, "caller's value"))
        .collect();
    caller.extend([
        ("CARGO_BUILD_JOBS", "3"),
        ("RUSTUP_TOOLCHAIN", "nightly"),
        ("RUSTUP_AUTO_INSTALL", "1"),
        ("KESTRIKE_CASE", "a value with spaces"),
        ("host", "the caller's host"),
        ("value", "the caller's value"),
    ]);
    let args = ["mutants-diff", "--base", "", "two words", "-x"];
    let output = tree.start_with_input(
        &tree.launcher(),
        &caller_dir,
        &tree.default_path(),
        &caller,
        &args,
        b"probe\n",
    );
    ran("pass-through", &output, 1);
    let mut printed = vec!["marker 1".to_owned(), tree.top()];
    printed.extend(args.iter().map(|arg| (*arg).to_owned()));
    assert_eq!(text(&output.stdout), format!("{}\n", printed.join("\n")));
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    built_with(&tree, &caller, &rustc, WRAPPER);
    let mut expected: BTreeMap<String, String> = caller
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    expected.insert("PATH".to_owned(), tree.default_path());
    assert_eq!(tree.environment("binary.env"), expected);
    let directory =
        fs::read_to_string(tree.at("binary.dir")).expect("the binary's directory reads");
    assert_eq!(directory, format!("{}\n", caller_dir.display()));
    let stdin = fs::read(tree.at("binary.stdin")).expect("the binary's standard input reads");
    assert_eq!(stdin, b"probe\n");

    symlink(tree.at("top"), tree.at("top-link")).expect("the link is made");
    symlink(tree.launcher(), tree.at("tool-link.sh")).expect("the link is made");
    symlink("top/scripts/tool.sh", tree.at("relative-link.sh")).expect("the link is made");
    symlink("relative-link.sh", tree.at("chain-link.sh")).expect("the link is made");
    let links = [
        tree.at("top-link/scripts/tool.sh"),
        tree.at("tool-link.sh"),
        tree.at("chain-link.sh"),
    ];
    for (build, launcher) in (2..).zip(links) {
        let output = tree.start(&launcher, &caller_dir, &tree.default_path(), &[], &["x"]);
        ran("a link", &output, build);
        assert_eq!(
            text(&output.stdout),
            format!("marker {build}\n{}\nx\n", tree.top())
        );
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build)
        );
    }

    let function = [("BASH_FUNC_rustup%%", "() { echo the function runs >&2; }")];
    let output = tree.start(
        &tree.launcher(),
        &caller_dir,
        &tree.default_path(),
        &function,
        &["x"],
    );
    ran("a rustup function", &output, 5);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 5));

    let decoy = tree.at("decoy/rustup").display().to_string();
    let cmds = [("BASH_CMDS", decoy.as_str())];
    let output = tree.start(
        &tree.launcher(),
        &caller_dir,
        &tree.default_path(),
        &cmds,
        &["x"],
    );
    ran("an exported BASH_CMDS", &output, 6);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 6));

    fs::write(tree.at("no-hash.sh"), "set +h\n").expect("the file is written");
    let startup = tree.at("no-hash.sh").display().to_string();
    let env = [("BASH_ENV", startup.as_str())];
    let output = tree.start(
        &tree.launcher(),
        &caller_dir,
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("command hashing off", &output, 7);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 7));

    fs::create_dir_all(tree.at("elsewhere/scripts")).expect("the directory is made");
    let cdpath = tree.at("elsewhere").display().to_string();
    let env = [("CDPATH", cdpath.as_str())];
    let relative = Path::new("scripts/tool.sh");
    let output = tree.start(
        relative,
        &tree.at("top"),
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("a relative path with CDPATH set", &output, 8);
    assert_eq!(
        text(&output.stdout),
        format!("marker 8\n{}\nx\n", tree.top())
    );
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 8));
}

/// The launcher's text holds no here-string and no here-document, which a bash before 5.1 keeps in a
/// file it makes under `TMPDIR`.
#[test]
fn the_launcher_holds_no_here_string_and_no_here_document() {
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    let text = fs::read_to_string(launcher).expect("the launcher reads");
    let found: Vec<String> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains("<<"))
        .map(|(at, line)| format!("{}: {line}", at + 1))
        .collect();
    assert_eq!(found, Vec::<String>::new());
}

/// Each of rustup's two answers is read line by line. `show` names the host in exactly one line that
/// starts with `Default host: `, wherever the line stands and whether or not the answer ends in a line
/// feed. `toolchain list` holds the pinned toolchain where it is the first field of a line, after
/// spaces and tabs and before a space, a tab or the line's end. A row that holds neither is refused
/// with the launcher's line for it.
#[test]
fn rustup_s_answers_are_read_by_the_line_rule() {
    let pinned = format!("{PIN}-{HOST}");
    let no_host = Some("rustup names no single host".to_owned());
    let not_installed = Some(format!(
        "the pinned toolchain {pinned} is not installed; install it with: rustup toolchain install {PIN}"
    ));
    let rows: Vec<(&str, &str, String, Option<String>)> = vec![
        (
            "one host line",
            "show",
            format!("Default host: {HOST}\n"),
            None,
        ),
        (
            "the host line last, without its line feed",
            "show",
            format!("rustup home: x\nDefault host: {HOST}"),
            None,
        ),
        (
            "empty lines around the host line",
            "show",
            format!("\n\nDefault host: {HOST}\n\n\n"),
            None,
        ),
        (
            "no host line",
            "show",
            "rustup home: x\n".to_owned(),
            no_host.clone(),
        ),
        (
            "two host lines, the second without its line feed",
            "show",
            format!("Default host: {HOST}\nDefault host: other"),
            no_host.clone(),
        ),
        (
            "an empty answer of show",
            "show",
            String::new(),
            no_host.clone(),
        ),
        (
            "a host line after a space",
            "show",
            format!(" Default host: {HOST}\n"),
            no_host.clone(),
        ),
        (
            "an empty host after the host",
            "show",
            format!("Default host: {HOST}\nDefault host: \n"),
            no_host.clone(),
        ),
        (
            "a host line that ends in a carriage return",
            "show",
            format!("Default host: {HOST}\r\n"),
            no_host,
        ),
        (
            "a toolchain line with its suffix",
            "list",
            format!("{pinned} (default)\n"),
            None,
        ),
        (
            "a toolchain line without a suffix",
            "list",
            format!("{pinned}\n"),
            None,
        ),
        (
            "the toolchain line last, without its line feed",
            "list",
            format!("nightly-{HOST}\n{pinned}"),
            None,
        ),
        (
            "blanks before the toolchain and a tab after it",
            "list",
            format!(" \t {pinned}\t(default)\n"),
            None,
        ),
        (
            "empty lines around the toolchain line",
            "list",
            format!("\n\n{pinned}\n\n"),
            None,
        ),
        (
            "an empty answer of list",
            "list",
            String::new(),
            not_installed.clone(),
        ),
        (
            "the toolchain as a line's second field",
            "list",
            format!("nightly-{HOST} {pinned}\n"),
            not_installed.clone(),
        ),
        (
            "a longer first field",
            "list",
            format!("{pinned}x (default)\n"),
            not_installed.clone(),
        ),
        (
            "a toolchain line that ends in a carriage return",
            "list",
            format!("{pinned}\r\n"),
            not_installed,
        ),
    ];
    for (row, answer, text, refusal) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes());
        tree.answer(answer, Some(&text));
        let output = tree.call(&["scan-weakened-tests"]);
        match refusal {
            None => ran(row, &output, 1),
            Some(line) => refused(row, &output, &format!("tool.sh: {line}\n")),
        }
    }
}

/// The preparation makes no entry under the directory `TMPDIR` names: over a call that builds nothing,
/// an empty directory there keeps the modification time the case gave it. A bash before 5.1 keeps every
/// here-string and here-document in a file under `TMPDIR`, and a later one does so at the compatibility
/// level 5.0, which the case sets through `BASH_COMPAT` for such a bash.
#[test]
fn the_preparation_makes_no_entry_under_tmpdir() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    tree.answer("build-noop", Some(""));
    let scratch = tree.at("scratch");
    DirBuilder::new()
        .mode(0o700)
        .create(&scratch)
        .expect("the directory is made");
    let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    File::open(&scratch)
        .and_then(|opened| opened.set_modified(past))
        .expect("the directory's time is set");
    let version = Command::new(bash())
        .args([
            "-c",
            r#"printf '%s' "$((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1]))""#,
        ])
        .output()
        .expect("bash starts");
    let version: u32 = text(&version.stdout)
        .parse()
        .expect("bash prints its version");
    let scratch_text = scratch.to_str().expect("the scratch path reads as UTF-8");
    let mut env = vec![("TMPDIR", scratch_text)];
    if version >= 501 {
        env.push(("BASH_COMPAT", "5.0"));
    }
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &env,
        &["scan-weakened-tests"],
    );
    ran("a call with its own TMPDIR", &output, 1);
    let modified = fs::metadata(&scratch)
        .and_then(|status| status.modified())
        .expect("the directory's time reads");
    assert_eq!(modified, past, "an entry was made or removed under TMPDIR");
    assert_eq!(
        fs::read_dir(&scratch).expect("the directory lists").count(),
        0
    );
}

/// `entries` maps descendant paths to `None` for directories and `Some(bytes)` for files.
fn entries(directory: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).expect("the directory lists") {
            let path = entry.expect("the entry reads").path();
            if path.is_dir() {
                pending.push(path.clone());
                found.insert(path, None);
            } else {
                let bytes = fs::read(&path).expect("the file reads");
                found.insert(path, Some(bytes));
            }
        }
    }
    found
}

/// `resolved_fresh` returns the expected log for one build in `directory` followed by a run of build
/// `build`'s binary.
fn resolved_fresh(tree: &Tree, directory: &str, build: u32) -> Vec<String> {
    let shared = format!("[--target-dir][{}/target/tools]", tree.top());
    let fresh = format!("[--target-dir][{directory}]");
    tree.resolved(PIN, ("unset", "unset"), build)
        .into_iter()
        .map(|line| line.replace(&shared, &fresh))
        .collect()
}

/// With `build-keeps`, the stand-in Cargo retains build 1's binary in the shared output. The failed
/// shared build serves as a positive control for the fresh builds' shared-output checks.
#[test]
fn a_fresh_build_starts_its_own_binary_and_leaves_the_shared_output() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(tree.cache(), "{}").expect("the cache is written");
    tree.answer("build-keeps", Some(""));
    let shared = entries(&tree.at("top/target/tools"));

    let output = tree.call(&["scan-weakened-tests", "--help"]);
    ran("the shared start", &output, 1);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));

    let fresh = tree.at("fresh");
    fs::create_dir(&fresh).expect("the directory is made");
    let fresh = fresh.to_str().expect("the path reads as UTF-8");
    let output = tree.call(&["--fresh-build", fresh, "scan-weakened-tests", "--help"]);
    ran("the fresh start", &output, 3);
    assert_eq!(
        text(&output.stdout),
        format!("marker 3\n{}\nscan-weakened-tests\n--help\n", tree.top())
    );
    assert_eq!(tree.take_log(), resolved_fresh(&tree, fresh, 3));
    assert_eq!(
        tree.environment("cargo.env")["CARGO_BUILD_BUILD_DIR"],
        fresh
    );
    assert!(
        Path::new(fresh)
            .join(HOST)
            .join("debug/kestrike-tools")
            .is_file()
    );
    assert_eq!(entries(&tree.at("top/target/tools")), shared);

    let failing = tree.at("failing");
    fs::create_dir(&failing).expect("the directory is made");
    let failing = failing.to_str().expect("the path reads as UTF-8");
    tree.answer("build-fails", Some(""));
    let failed = "stand-in cargo: compiling\nwarning: the stand-in cargo on standard error\n\
                  error: the stand-in build fails\ntool.sh: the build of kestrike-tools failed\n";
    let output = tree.call(&["--fresh-build", failing, "scan-weakened-tests"]);
    refused("a failed fresh build", &output, failed);
    let mut log = resolved_fresh(&tree, failing, 0);
    log.truncate(5);
    assert_eq!(tree.take_log(), log);
    assert_eq!(entries(&tree.at("top/target/tools")), shared);

    let output = tree.call(&["scan-weakened-tests"]);
    refused("a failed shared build", &output, failed);
    assert_eq!(tree.take_log(), tree.resolved_until(5));
    assert_ne!(entries(&tree.at("top/target/tools")), shared);
}

/// `--fresh-build` requires an absolute path whose final component is itself an empty directory.
/// The successful run after removing `held/entry` controls for the path and arguments in the
/// nonempty-directory case.
#[test]
fn a_fresh_build_needs_an_absolute_path_of_an_empty_directory() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let at = |name: &str| tree.at(name).display().to_string();
    for directory in ["empty", "held", "dotted", "hidden"] {
        fs::create_dir(tree.at(directory)).expect("the directory is made");
    }
    for file in ["file", "held/entry", "dotted/.entry", "hidden/entry"] {
        fs::write(tree.at(file), "").expect("the file is written");
    }
    symlink(tree.at("empty"), tree.at("link")).expect("the link is made");
    let unnamed = "--fresh-build names no absolute path".to_owned();
    let rows: Vec<(&str, Vec<String>, String)> = vec![
        ("no word", vec![], unnamed.clone()),
        ("an empty word", vec![String::new()], unnamed.clone()),
        (
            "a relative path of an empty directory",
            vec!["../empty".to_owned()],
            unnamed,
        ),
        (
            "an absent path",
            vec![at("absent")],
            format!("{} is not a directory", at("absent")),
        ),
        (
            "a file",
            vec![at("file")],
            format!("{} is not a directory", at("file")),
        ),
        (
            "a link to an empty directory",
            vec![at("link")],
            format!("{} is not a directory", at("link")),
        ),
        (
            "a directory that holds an entry",
            vec![at("held")],
            format!("{} is not an empty directory", at("held")),
        ),
        (
            "a directory that holds a dot entry",
            vec![at("dotted")],
            format!("{} is not an empty directory", at("dotted")),
        ),
    ];
    for (row, word, line) in rows {
        let mut args = vec!["--fresh-build"];
        args.extend(word.iter().map(String::as_str));
        if !word.is_empty() {
            args.push("scan-weakened-tests");
        }
        let output = tree.call(&args);
        refused_early(&tree, row, &output, &line);
    }

    let held = at("held");
    let args = ["--fresh-build", held.as_str(), "scan-weakened-tests"];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &[("GLOBIGNORE", "*")],
        &args,
    );
    let line = format!("{held} is not an empty directory");
    refused_early(&tree, "an entry that GLOBIGNORE names", &output, &line);

    let hidden = at("hidden");
    let mode = |mode| {
        fs::set_permissions(tree.at("hidden"), fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    };
    mode(0o300);
    match fs::read_dir(tree.at("hidden")) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let output = tree.call(&["--fresh-build", &hidden, "scan-weakened-tests"]);
            let line = format!("{hidden} is not an empty directory");
            refused_early(&tree, "a directory without read permission", &output, &line);
        }
        Err(error) => panic!("the mode 300 directory: {error}"),
        Ok(_) => {
            eprintln!("the mode 300 row needs an account without CAP_DAC_OVERRIDE; it ran no call")
        }
    }
    mode(0o700);

    fs::remove_file(tree.at("held/entry")).expect("the entry is removed");
    let output = tree.call(&args);
    ran("the directory once its entry is removed", &output, 2);
    assert_eq!(tree.take_log(), resolved_fresh(&tree, &held, 2));
}

const WITHHELD: &str = "tool.sh: Cargo could not load its configuration, and its output is withheld \
                        because it can quote a line of a configuration file; check .cargo/config.toml and \
                        .cargo/config in the top level and in each directory above it, and config.toml \
                        and config in the Cargo home\n";
const UNCONFIRMED: &str = "tool.sh: the build's output ends in the lines of Cargo's message for a \
                           configuration it could not load, and the launcher could not confirm their \
                           origin, so the output is withheld because it can quote a line of a \
                           configuration file; to read what Cargo reports, run the pinned toolchain's \
                           cargo metadata --no-deps --format-version 1 --locked --quiet in the top \
                           level\n";
const FAILED: &str = "tool.sh: the build of kestrike-tools failed\n";
const HEADER: &str = "error: could not load Cargo configuration";
const COLORED: &str = "\x1b[1m\x1b[91merror\x1b[0m: could not load Cargo configuration";
const QUOTED: &str = "marigold";
const COMPILED: &str =
    "error: could not compile `kestrike-tools` (bin \"kestrike-tools\") due to 1 previous error";

fn joined(lines: &[&str]) -> String {
    lines.join("\n") + "\n"
}

fn unparsed(header: &str) -> String {
    joined(&[
        header,
        "",
        "Caused by:",
        "  could not parse TOML configuration in `/cargo-home/config.toml`",
        "",
        "Caused by:",
        "  TOML parse error at line 2, column 29",
        "    |",
        &format!("  2 | token = \"{QUOTED}-unterminated"),
        "    |                             ^",
        "  invalid basic string, expected `\"`",
    ])
}

#[derive(Clone, Copy)]
enum Says<'a> {
    Rustc,
    Cargo,
    /// `cargo metadata` exits 0 after the failed build.
    Loads,
    /// `cargo metadata` exits 1 after the failed build.
    Fails,
    /// The failed build removes the Cargo file.
    Leaves,
    /// `cargo metadata` writes these bytes to standard error and exits 101 after the failed build.
    Answers(&'a str),
    /// `cargo metadata` writes these bytes to standard output and exits 101 after the failed build.
    Prints(&'a str),
}

/// A failed call's standard error. `asked` holds when the last program the call started was
/// `cargo metadata`.
#[derive(Debug, PartialEq)]
struct Left {
    stderr: String,
    asked: bool,
}

fn asked(tree: &Tree) -> String {
    format!(
        "cargo [metadata][--no-deps][--format-version][1][--locked][--quiet]|{}",
        tree.top()
    )
}

/// `failing` returns a tree with an old binary, a cache file and the stand-ins' answers for `says` and
/// `said`. The count includes every program the launcher starts through the failing program.
fn failing(says: Says<'_>, said: &str) -> (Tree, usize) {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(tree.cache(), "{}").expect("the cache is written");
    let (answer, calls) = match says {
        Says::Rustc => ("rustc-says", 4),
        Says::Cargo
        | Says::Loads
        | Says::Fails
        | Says::Leaves
        | Says::Answers(_)
        | Says::Prints(_) => ("build-says", 5),
    };
    tree.answer(answer, Some(said));
    match says {
        Says::Rustc | Says::Cargo => {}
        Says::Loads => tree.answer("configuration-loads", Some("")),
        Says::Fails => tree.answer("metadata-status", Some("1\n")),
        Says::Leaves => tree.answer("cargo-leaves", Some("")),
        Says::Answers(bytes) => tree.answer("metadata-says", Some(bytes)),
        Says::Prints(bytes) => {
            tree.answer("metadata-says", Some(""));
            tree.answer("metadata-prints", Some(bytes));
        }
    }
    (tree, calls)
}

/// `left` returns `Ok` when the launcher exits with status 127, writes nothing to standard output,
/// starts each program through the failing one, and removes the cache file. An optional final
/// `cargo metadata` call must use the build's environment.
fn left(tree: &Tree, calls: usize, output: &Output) -> Result<Left, String> {
    ended(tree, calls, output, true)
}

fn ended(tree: &Tree, calls: usize, output: &Output, same: bool) -> Result<Left, String> {
    let mut started = tree.take_log();
    let asked = started.len() > calls && started.last() == Some(&asked(tree));
    if asked {
        started.pop();
    }
    let cached = tree.cache().exists();
    let inherited = |record: &str| {
        let text = fs::read_to_string(tree.at(record)).unwrap_or_default();
        let set = |line: &&str| {
            SHELL_SET.iter().any(|name| {
                line.strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with('='))
            })
        };
        text.lines()
            .filter(|line| !set(line))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    if output.status.code() == Some(127)
        && output.stdout.is_empty()
        && started == tree.resolved_until(calls)
        && !cached
        && (!same || !asked || inherited("metadata.env") == inherited("cargo.env"))
    {
        Ok(Left {
            stderr: text(&output.stderr).to_owned(),
            asked,
        })
    } else {
        Err(format!(
            "{output:?}, started {started:?}, cargo metadata started: {asked}, the cache file remains: \
             {cached}"
        ))
    }
}

/// The launcher's Bash process reads `startup` as shell code through `BASH_ENV`.
fn failed_call(says: Says<'_>, said: &str, startup: &str) -> Result<Left, String> {
    let (tree, calls) = failing(says, said);
    fs::write(tree.at("startup.sh"), startup).expect("the startup file is written");
    let file = tree.at("startup.sh").display().to_string();
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &[("BASH_ENV", file.as_str())],
        &["scan-weakened-tests"],
    );
    left(&tree, calls, &output)
}

fn failed_with(row: &str, says: Says<'_>, said: &str, startup: &str) -> Left {
    failed_call(says, said, startup).unwrap_or_else(|other| panic!("{row}: {other}"))
}

fn whole(said: &str) -> String {
    format!("{}\n{FAILED}", said.trim_end_matches('\n'))
}

fn withheld() -> Left {
    Left {
        stderr: format!("{WITHHELD}{FAILED}"),
        asked: true,
    }
}

fn unconfirmed(asked: bool) -> Left {
    Left {
        stderr: format!("{UNCONFIRMED}{FAILED}"),
        asked,
    }
}

fn printed(said: &str) -> Left {
    Left {
        stderr: whole(said),
        asked: false,
    }
}

fn confirmed(said: &str) -> Left {
    Left {
        stderr: whole(said),
        asked: true,
    }
}

#[test]
fn cargo_s_message_for_a_configuration_it_cannot_load_is_withheld() {
    let unread = joined(&[
        HEADER,
        "",
        "Caused by:",
        "  failed to read configuration file `/cargo-home/config.toml`",
        "",
        "Caused by:",
        "  Permission denied (os error 13)",
    ]);
    let warned = joined(&[
        "warning: both `/cargo-home/config` and `/cargo-home/config.toml` exist. Using \
         `/cargo-home/config`",
        "warning: `/cargo-home/config` is deprecated in favor of `config.toml`",
        "  |",
        "  = help: if you need to support cargo 1.38 or earlier, you can symlink `config` to \
         `config.toml`",
    ]) + &unparsed(HEADER);
    let patterned = joined(&[
        HEADER,
        "",
        "Caused by:",
        "  could not parse TOML configuration in `/cargo-home/config.toml`",
        "",
        "Caused by:",
        "  TOML parse error at line 1, column 1",
        "    |",
        &format!("  1 | *[?] = \"{QUOTED}\""),
        "    | ^",
        "  invalid key",
    ]);
    let rows = [
        ("a file that does not parse", unparsed(HEADER), ""),
        ("a file that cannot be read", unread, ""),
        ("warnings ahead of the message", warned, ""),
        (
            "the message twice",
            unparsed(HEADER) + &unparsed(HEADER),
            "",
        ),
        ("color sequences around error", unparsed(COLORED), ""),
        (
            "nocasematch set",
            unparsed(HEADER),
            "shopt -s nocasematch\n",
        ),
        ("posix mode", unparsed(HEADER), "set -o posix\n"),
        ("noglob set", unparsed(HEADER), "set -f\n"),
        ("a caller's IFS", unparsed(HEADER), "IFS=:\n"),
        (
            "a line of pattern characters with failglob set",
            patterned,
            "shopt -s failglob\n",
        ),
    ];
    let mut differing = Vec::new();
    for (row, said, startup) in rows {
        let left = failed_with(row, Says::Cargo, &said, startup);
        if left != withheld() {
            differing.push((row, left));
        }
    }
    assert_eq!(differing, [], "each row's standard error is the two lines");

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    tree.answer("build-says", Some(&unparsed(HEADER)));
    let fresh = tree.at("fresh");
    fs::create_dir(&fresh).expect("the directory is made");
    let fresh = fresh.to_str().expect("the path reads as UTF-8");
    let output = tree.call(&["--fresh-build", fresh, "scan-weakened-tests"]);
    refused("a fresh build", &output, &withheld().stderr);
    let mut log = resolved_fresh(&tree, fresh, 0);
    log.truncate(5);
    log.push(asked(&tree));
    assert_eq!(tree.take_log(), log);
    tree.answer("build-says", None);
    let output = tree.call(&["scan-weakened-tests"]);
    ran("the build after a withheld one", &output, 3);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 3));
}

#[test]
fn a_failed_log_with_the_same_words_outside_cargo_s_last_message_prints_whole() {
    let diagnostic = joined(&[
        HEADER,
        "  --> crates/kestrike-tools/src/main.rs:12:1",
        "   |",
        "12 | compile_error!(\"could not load Cargo configuration\");",
        "   | ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^",
        "",
        COMPILED,
    ]);
    let script = joined(&[
        "error: failed to run custom build command for `kestrike-tools v0.1.0 (/top/crates/kestrike-tools)`",
        "",
        "Caused by:",
        "  process didn't exit successfully: `/top/target/tools/debug/build/kestrike-tools-1/build-script-build` (exit status: 101)",
        "  --- stderr",
        "  error: could not load Cargo configuration",
        "",
        "  Caused by:",
        "    could not parse TOML configuration in `/cargo-home/config.toml`",
    ]);
    let unindented = joined(&[
        HEADER,
        "  --> crates/kestrike-tools/build.rs:112:5",
        "    |",
    ]);
    let both_sides = "\x1b[0m\x1b[0m\x1b[1m\x1b[31merror\x1b[0m\x1b[1m:\x1b[0m could not load Cargo \
                      configuration";
    let rows = [
        ("rustc's probe", Says::Rustc, unparsed(HEADER), ""),
        (
            "rustc's probe with color sequences",
            Says::Rustc,
            unparsed(COLORED),
            "",
        ),
        (
            "a diagnostic that opens with the header",
            Says::Cargo,
            diagnostic,
            "",
        ),
        (
            "a later line of Cargo's after the message",
            Says::Cargo,
            unparsed(HEADER) + COMPILED + "\n",
            "",
        ),
        (
            "a build script that writes the message",
            Says::Cargo,
            script,
            "",
        ),
        ("the header alone", Says::Cargo, joined(&[HEADER]), ""),
        (
            "indented lines under the header with no Caused by: line",
            Says::Cargo,
            unindented,
            "",
        ),
        (
            "text ahead of the header on its line",
            Says::Cargo,
            unparsed("note: error: could not load Cargo configuration"),
            "",
        ),
        (
            "text ahead of the colored header on its line",
            Says::Cargo,
            unparsed(&format!("note: {COLORED}")),
            "",
        ),
        (
            "a summary that goes on",
            Says::Cargo,
            unparsed("error: could not load Cargo configuration files"),
            "",
        ),
        (
            "another summary that ends with the words",
            Says::Cargo,
            unparsed("error: a registry could not load Cargo configuration"),
            "",
        ),
        (
            "color sequences on both sides of the colon",
            Says::Cargo,
            unparsed(both_sides),
            "",
        ),
        (
            "an escape sequence that sets no color",
            Says::Cargo,
            unparsed("\x1b[2Kerror: could not load Cargo configuration"),
            "",
        ),
        (
            "a last line indented by one space",
            Says::Cargo,
            unparsed(HEADER) + " one space\n",
            "",
        ),
        (
            "a last line indented by a tab",
            Says::Cargo,
            unparsed(HEADER) + "\ta tab\n",
            "",
        ),
        (
            "other letter case with nocasematch set",
            Says::Cargo,
            unparsed("ERROR: Could Not Load Cargo Configuration"),
            "shopt -s nocasematch\n",
        ),
        (
            "a lower case summary with nocasematch set",
            Says::Cargo,
            unparsed("error: could not load cargo configuration"),
            "shopt -s nocasematch\n",
        ),
        (
            "a lower case first caused by: line with nocasematch set",
            Says::Cargo,
            joined(&[HEADER, "", "caused by:", "  a cause"]),
            "shopt -s nocasematch\n",
        ),
        (
            "an upper case later CAUSED BY: line with nocasematch set",
            Says::Cargo,
            joined(&[
                HEADER,
                "",
                "Caused by:",
                "  a cause",
                "",
                "CAUSED BY:",
                "  another cause",
            ]),
            "shopt -s nocasematch\n",
        ),
    ];
    let mut differing = Vec::new();
    for (row, says, said, startup) in rows {
        let left = failed_with(row, says, &said, startup);
        if left != printed(&said) {
            differing.push((row, left));
        }
    }
    assert_eq!(differing, [], "each row's standard error is its whole log");
}

#[test]
fn a_failed_build_with_another_message_of_cargo_s_prints_whole() {
    let compile = joined(&[
        "error[E0308]: mismatched types",
        " --> crates/kestrike-tools/src/main.rs:3:18",
        "  |",
        "3 |     let n: u32 = \"three\";",
        "  |            ---   ^^^^^^^ expected `u32`, found `&str`",
        "  |            |",
        "  |            expected due to this",
        "",
        "For more information about this error, try `rustc --explain E0308`.",
        COMPILED,
    ]);
    let script = joined(&[
        "error: failed to run custom build command for `kestrike-tools v0.1.0 (/top/crates/kestrike-tools)`",
        "",
        "Caused by:",
        "  process didn't exit successfully: `/top/target/tools/debug/build/kestrike-tools-1/build-script-build` (exit status: 1)",
        "  --- stderr",
        "  kestrike-tools build script: /top/crates/kestrike-tools/tests/stray: an entry that is no case",
    ]);
    let locked = joined(&[
        "error: the lock file /top/Cargo.lock needs to be updated but --locked was passed to prevent this",
        "If you want to try to generate the lock file without accessing the network, remove the --locked \
         flag and use --offline instead.",
    ]);
    let download = joined(&[
        "error: failed to get `libc` as a dependency of package `campaign-monitor v0.1.0 (/top/crates/campaign-monitor)`",
        "",
        "Caused by:",
        "  failed to load source for dependency `libc`",
        "",
        "Caused by:",
        "  unable to update registry `crates-io`",
        "",
        "Caused by:",
        "  failed to connect to 127.0.0.1: Connection refused; class=Os (2)",
    ]);
    let rows = [
        ("a source that does not compile", compile),
        ("a build script that fails", script),
        ("a lock file the manifests do not satisfy", locked),
        ("a download that fails", download),
        ("no output", String::new()),
    ];
    let mut differing = Vec::new();
    for (row, said) in rows {
        let left = failed_with(row, Says::Cargo, &said, "");
        if left != printed(&said) {
            differing.push((row, left));
        }
    }
    assert_eq!(differing, [], "each row's standard error is its whole log");
}

const MARKER: &str = "Caused by:";
const UNPARSED: &str = "  could not parse TOML configuration in `/cargo-home/config.toml`";
const REFUSED: &str = "  kestrike-tools build script: /top/crates/kestrike-tools/tests/stray: an entry that is no case";

fn quoting() -> String {
    format!("  2 | token = \"{QUOTED}-unterminated")
}

/// `printed_otherwise` gives each row's bytes to the launcher as the stand-in Cargo's failed output
/// and returns each row whose call started `cargo metadata` or left a standard error other than the
/// row's lines followed by the launcher's last line.
fn printed_otherwise(rows: &[(&'static str, String)]) -> Vec<(&'static str, Left)> {
    let mut differing = Vec::new();
    for (row, said) in rows {
        let left = failed_with(row, Says::Cargo, said, "");
        if left != printed(said) {
            differing.push((*row, left));
        }
    }
    differing
}

#[test]
fn a_log_that_ends_at_a_caused_by_line_prints_whole() {
    let rows = [
        (
            "the header and a Caused by: line",
            joined(&[HEADER, "", MARKER]),
        ),
        (
            "the colored header and a Caused by: line",
            joined(&[COLORED, "", MARKER]),
        ),
        (
            "a cause and a last Caused by: line",
            joined(&[HEADER, "", MARKER, UNPARSED, "", MARKER]),
        ),
        (
            "a cause that quotes a line and a last Caused by: line",
            unparsed(HEADER) + &joined(&["", MARKER]),
        ),
        (
            "empty lines after the last Caused by: line",
            joined(&[HEADER, "", MARKER, "", ""]),
        ),
    ];
    assert_eq!(
        printed_otherwise(&rows),
        [],
        "each row's standard error is its whole log"
    );
}

#[test]
fn a_caused_by_line_with_no_indented_line_under_it_prints_whole() {
    let quoting = quoting();
    let rows = [
        (
            "two Caused by: lines and a cause",
            joined(&[HEADER, "", MARKER, "", MARKER, UNPARSED, &quoting]),
        ),
        (
            "two Caused by: lines and a cause under the colored header",
            joined(&[COLORED, "", MARKER, "", MARKER, UNPARSED, &quoting]),
        ),
        (
            "a cause, two Caused by: lines and a cause",
            joined(&[
                HEADER, "", MARKER, UNPARSED, "", MARKER, "", MARKER, &quoting,
            ]),
        ),
        (
            "a Caused by: line, an unindented line and an indented line",
            joined(&[HEADER, "", MARKER, "note: the cause follows", &quoting]),
        ),
        (
            "a cause, a Caused by: line, an unindented line and an indented line",
            joined(&[
                HEADER,
                "",
                MARKER,
                UNPARSED,
                "",
                MARKER,
                "note: the cause follows",
                &quoting,
            ]),
        ),
    ];
    assert_eq!(
        printed_otherwise(&rows),
        [],
        "each row's standard error is its whole log"
    );
}

#[test]
fn a_build_script_s_lines_with_the_header_and_caused_by_lines_print_whole() {
    let exited = "  process didn't exit successfully: `/top/target/tools/debug/build/kestrike-tools-1/build-script-build` (exit status: 1)";
    let ran = "error: failed to run custom build command for `kestrike-tools v0.1.0 (/top/crates/kestrike-tools)`";
    let rows = [
        (
            "the header, two Caused by: lines and the script's indented lines",
            joined(&[HEADER, MARKER, MARKER, exited, "  --- stderr", REFUSED]),
        ),
        (
            "the header, a cause, two Caused by: lines and the script's indented lines",
            joined(&[
                HEADER,
                MARKER,
                UNPARSED,
                MARKER,
                MARKER,
                exited,
                "  --- stderr",
                REFUSED,
            ]),
        ),
        (
            "the header, two Caused by: lines and Cargo's message for the script",
            joined(&[
                HEADER,
                MARKER,
                MARKER,
                ran,
                "",
                MARKER,
                exited,
                "  --- stderr",
                REFUSED,
            ]),
        ),
        (
            "the header, a cause and Cargo's message for the script",
            joined(&[
                HEADER,
                MARKER,
                UNPARSED,
                ran,
                "",
                MARKER,
                exited,
                "  --- stderr",
                REFUSED,
            ]),
        ),
    ];
    assert_eq!(
        printed_otherwise(&rows),
        [],
        "each row's standard error is its whole log"
    );
}

/// Lines in the shape of Cargo's message can end the log of a build whose configuration loads, for
/// example where a program writes them into Cargo's standard error after Cargo's own lines. For
/// such a log the launcher starts `cargo metadata`, and the command's exit status 0 makes it print
/// the log whole. Standard error and standard output hold no byte the command wrote.
#[test]
fn a_log_that_ends_in_the_shape_prints_whole_when_cargo_metadata_succeeds() {
    let listed =
        "  kestrike-tools build script: the listing of /top/crates/kestrike-tools/tests ends here";
    let rows = [
        ("the message's own lines", unparsed(HEADER)),
        ("the colored header", unparsed(COLORED)),
        (
            "the header, a Caused by: line and a script's indented lines",
            joined(&[HEADER, MARKER, REFUSED, listed]),
        ),
        (
            "two causes of a script's with the empty lines Cargo writes",
            joined(&[HEADER, "", MARKER, REFUSED, "", MARKER, listed]),
        ),
        (
            "Cargo's warning ahead of a script's lines",
            joined(&[
                "warning: kestrike-tools@0.1.0: the build script lists its cases",
                HEADER,
                MARKER,
                REFUSED,
            ]),
        ),
    ];
    let mut differing = Vec::new();
    for (row, said) in rows {
        let left = failed_with(row, Says::Loads, &said, "");
        if left != confirmed(&said) {
            differing.push((row, left));
        }
    }
    assert_eq!(differing, [], "each row's standard error is its whole log");
}

#[test]
fn a_log_that_ends_in_the_shape_is_withheld_when_cargo_metadata_fails_or_cannot_start() {
    let message = unparsed(HEADER);
    let script = joined(&[HEADER, MARKER, REFUSED]);
    let rows = [
        (
            "cargo metadata exits 101 with the message",
            Says::Cargo,
            &message,
            withheld(),
        ),
        (
            "cargo metadata exits 1 with the message",
            Says::Fails,
            &message,
            withheld(),
        ),
        (
            "the build removes the Cargo file",
            Says::Leaves,
            &message,
            unconfirmed(false),
        ),
        (
            "the build removes the Cargo file after a script's lines",
            Says::Leaves,
            &script,
            unconfirmed(false),
        ),
    ];
    let mut differing = Vec::new();
    for (row, says, said, expected) in rows {
        let left = failed_with(row, says, said, "");
        if left != expected {
            differing.push((row, left));
        }
    }
    assert_eq!(differing, [], "each row's standard error is its two lines");
}

const UNREAD: &str =
    "error: failed to read `/top/Cargo.toml`\n\nCaused by:\n  Permission denied (os error 13)\n";

fn elsewhere(header: &str) -> String {
    unparsed(header).replace("/cargo-home/", "/top/.cargo/")
}

#[test]
fn a_failed_cargo_metadata_without_the_log_s_first_cause_leaves_the_origin_unconfirmed() {
    let message = unparsed(HEADER);
    let script = joined(&[HEADER, MARKER, REFUSED]);
    let cased = message.replace("/cargo-home/config.toml", "/cargo-home/CONFIG.toml");
    let shorter = message.replace("/cargo-home/config.toml`", "/cargo-home/config.toml");
    let longer = message.replace("/cargo-home/config.toml`", "/cargo-home/config.toml`s");
    let starred = message.replace("/cargo-home/config.toml", "/cargo-home/*");
    let trailed = format!("{message}error: the command ends with another line\n");
    let second = format!("{message}{}", elsewhere(HEADER));
    let dangling = joined(&[HEADER, "", MARKER]);
    let bare = joined(&[HEADER, UNPARSED]);
    let worded = message.replace(HEADER, &format!("{HEADER} file"));
    let headless = message.replace(&format!("{HEADER}\n"), "");
    let other = elsewhere(HEADER);
    let colored = elsewhere(COLORED);
    let rows = [
        (
            "a script's lines, and a manifest Cargo cannot read",
            "",
            &script,
            Says::Answers(UNREAD),
        ),
        (
            "Cargo's message, and a manifest Cargo cannot read",
            "",
            &message,
            Says::Answers(UNREAD),
        ),
        (
            "a script's lines, and Cargo's message",
            "",
            &script,
            Says::Answers(&message),
        ),
        (
            "the header over another first cause",
            "",
            &message,
            Says::Answers(&other),
        ),
        (
            "the colored header over another first cause",
            "",
            &message,
            Says::Answers(&colored),
        ),
        (
            "a first cause that differs by case alone, with nocasematch set",
            "shopt -s nocasematch\n",
            &message,
            Says::Answers(&cased),
        ),
        (
            "a first cause that the log's first cause starts with",
            "",
            &message,
            Says::Answers(&shorter),
        ),
        (
            "a first cause that starts with the log's first cause",
            "",
            &message,
            Says::Answers(&longer),
        ),
        (
            "a log's first cause that reads as a pattern",
            "",
            &starred,
            Says::Answers(&message),
        ),
        (
            "the command's first cause that reads as a pattern",
            "",
            &message,
            Says::Answers(&starred),
        ),
        (
            "the message ahead of another line",
            "",
            &message,
            Says::Answers(&trailed),
        ),
        (
            "the message ahead of a header over another first cause",
            "",
            &message,
            Says::Answers(&second),
        ),
        (
            "the header and a Caused by: line alone",
            "",
            &message,
            Says::Answers(&dangling),
        ),
        (
            "the first cause directly under the header",
            "",
            &message,
            Says::Answers(&bare),
        ),
        (
            "the header's words in a longer line",
            "",
            &message,
            Says::Answers(&worded),
        ),
        ("no byte on standard error", "", &message, Says::Answers("")),
        (
            "the message's causes with no header over them",
            "",
            &message,
            Says::Answers(&headless),
        ),
        (
            "the message on standard output alone",
            "",
            &message,
            Says::Prints(&message),
        ),
    ];
    let mut differing = Vec::new();
    for (row, startup, said, says) in rows {
        let left = failed_with(row, says, said, startup);
        if left != unconfirmed(true) {
            differing.push((row, left));
        }
    }
    assert_eq!(differing, [], "each row's standard error is the two lines");
}

#[test]
fn a_failed_cargo_metadata_that_ends_with_the_log_s_first_cause_confirms_cargo_s_message() {
    let message = unparsed(HEADER);
    let tinted = unparsed(COLORED);
    let recounted = message.replace("line 2, column 29", "line 3, column 1");
    let starred = message.replace("/cargo-home/config.toml", "/cargo-home/*[?]");
    let both = format!("{}{message}", elsewhere(HEADER));
    let rows = [
        (
            "the command's other second cause",
            "",
            &message,
            Says::Answers(&recounted),
        ),
        (
            "the command's colored header under the log's plain one",
            "",
            &message,
            Says::Answers(&tinted),
        ),
        (
            "the command's plain header under the log's colored one",
            "",
            &tinted,
            Says::Answers(&message),
        ),
        (
            "a log of two messages, and the command's message with the last one's first cause",
            "",
            &both,
            Says::Answers(&message),
        ),
        (
            "the command's two messages, the last with the log's first cause",
            "",
            &message,
            Says::Answers(&both),
        ),
        (
            "a first cause of pattern characters with failglob and nocasematch set",
            "shopt -s failglob nocasematch\n",
            &starred,
            Says::Answers(&starred),
        ),
    ];
    let mut differing = Vec::new();
    for (row, startup, said, says) in rows {
        let left = failed_with(row, says, said, startup);
        if left != withheld() {
            differing.push((row, left));
        }
    }
    assert_eq!(differing, [], "each row's standard error is the two lines");
}

/// A caller's variable can affect a local of `prepare` with the same name. A readonly variable
/// refuses the local's declaration and each assignment to it. With `localvar_inherit` in bash 5.0 or
/// later, a local inherits a same-named caller variable's integer attribute and evaluates
/// assignments as arithmetic. When the command substitution inherits errexit, under
/// `inherit_errexit`, the refused declaration ends the preparation's subshell.
/// The scan stores its state in `value` and matches both headers against literals. Even when the
/// caller declares `withheld`, `plain` or `colored` readonly or integer, a failed build prints its
/// lines, exits 127 and removes the cache file, and a successful build starts its binary.
/// `named_for_the_scan` replaces `NAME` in each startup text with `withheld`, `plain` and `colored`
/// in turn and returns each call that deviates from its expected build outcome, along with its
/// standard error or a description of the deviation.
fn named_for_the_scan(startups: &[(&str, &str)]) -> Vec<(String, Result<Left, String>)> {
    let dangling = joined(&[HEADER, "", MARKER]);
    let logs = [
        ("Cargo's message", unparsed(HEADER), withheld()),
        (
            "a log that ends at a Caused by: line",
            dangling.clone(),
            printed(&dangling),
        ),
    ];
    let mut differing = Vec::new();
    for name in ["withheld", "plain", "colored"] {
        for (attribute, startup) in startups {
            let startup = startup.replace("NAME", name);
            for (log, said, expected) in &logs {
                let left = failed_call(Says::Cargo, said, &startup);
                if left.as_ref() != Ok(expected) {
                    differing.push((format!("{name} {attribute}, {log}"), left));
                }
            }
            let tree = Tree::new(workflow_text("\n").as_bytes());
            fs::write(tree.at("startup.sh"), &startup).expect("the startup file is written");
            let file = tree.at("startup.sh").display().to_string();
            let output = tree.start(
                &tree.launcher(),
                &tree.at("caller"),
                &tree.default_path(),
                &[("BASH_ENV", file.as_str())],
                &["scan-weakened-tests"],
            );
            let started = tree.take_log();
            if output.status.code() != Some(7)
                || text(&output.stderr) != "the binary on standard error\n"
                || !text(&output.stdout).starts_with("marker 1\n")
                || started != tree.resolved(PIN, ("unset", "unset"), 1)
            {
                differing.push((
                    format!("{name} {attribute}, a successful build"),
                    Err(format!("{output:?}, started {started:?}")),
                ));
            }
        }
    }
    differing
}

#[test]
fn a_caller_s_readonly_variable_named_for_the_scan_changes_no_call() {
    let startups = [
        (
            "readonly under inherit_errexit",
            "shopt -s inherit_errexit\nreadonly NAME\n",
        ),
        (
            "readonly under localvar_inherit",
            "shopt -s localvar_inherit 2>/dev/null\nreadonly NAME\n",
        ),
    ];
    assert_eq!(
        named_for_the_scan(&startups),
        [],
        "each row's call ends as the row names it"
    );
}

#[test]
fn a_caller_s_integer_variable_named_for_the_scan_changes_no_call() {
    let startups = [
        (
            "an integer under localvar_inherit",
            "shopt -s localvar_inherit 2>/dev/null\ndeclare -i NAME=0\n",
        ),
        (
            "an integer under inherit_errexit",
            "shopt -s inherit_errexit\ndeclare -i NAME=0\n",
        ),
    ];
    assert_eq!(
        named_for_the_scan(&startups),
        [],
        "each row's call ends as the row names it"
    );
}

/// `prepare` clears the integer and case attributes that its locals inherit from a caller's variables
/// under `localvar_inherit`. A case attribute kept on `log` or `lines` changes the letters of the header
/// that the scan compares, and an integer attribute kept on `built` stores the empty value as 0, which
/// reads as a finished build. Each row's failed build prints its lines, exits 127, removes the cache
/// file and stops before the old binary's start.
#[test]
fn an_inherited_case_or_integer_attribute_changes_no_build() {
    let message = unparsed(HEADER);
    let withheld = withheld();
    let dangling = joined(&[HEADER, "", MARKER]);
    let printed = printed(&dangling);
    let rows = [
        ("a lower case log", "declare -l log\n", &message, &withheld),
        ("an upper case log", "declare -u log\n", &message, &withheld),
        (
            "a capitalized log",
            "declare -c log 2>/dev/null\n",
            &message,
            &withheld,
        ),
        (
            "lower case lines",
            "declare -l lines\n",
            &message,
            &withheld,
        ),
        (
            "upper case lines",
            "declare -u lines\n",
            &message,
            &withheld,
        ),
        (
            "capitalized lines",
            "declare -c lines 2>/dev/null\n",
            &message,
            &withheld,
        ),
        (
            "a lower case found",
            "declare -l found\n",
            &message,
            &withheld,
        ),
        (
            "an upper case found",
            "declare -u found\n",
            &message,
            &withheld,
        ),
        (
            "a capitalized found",
            "declare -c found 2>/dev/null\n",
            &message,
            &withheld,
        ),
        (
            "an integer built with Cargo's message",
            "declare -i built\n",
            &message,
            &withheld,
        ),
        (
            "an integer built with a log that ends at a Caused by: line",
            "declare -i built\n",
            &dangling,
            &printed,
        ),
    ];
    let mut differing = Vec::new();
    for (row, declared, said, expected) in rows {
        let startup = format!("shopt -s localvar_inherit 2>/dev/null\n{declared}");
        let left = failed_call(Says::Cargo, said, &startup);
        if left.as_ref() != Ok(expected) {
            differing.push((row, left));
        }
    }
    assert_eq!(
        differing,
        [],
        "each row's call ends as a failed build with its lines"
    );

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(
        tree.at("startup.sh"),
        "shopt -s localvar_inherit 2>/dev/null\ndeclare -i built\n",
    )
    .expect("the startup file is written");
    let file = tree.at("startup.sh").display().to_string();
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &[("BASH_ENV", file.as_str())],
        &["scan-weakened-tests"],
    );
    ran("an integer built with a successful build", &output, 2);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 2));
}

#[test]
fn a_quoted_workflow_field_that_reads_cause_withholds_no_output() {
    let rows = [
        (
            "rustc's probe fails",
            "rustc-says",
            4,
            "error: the probe fails\n",
        ),
        ("Cargo fails with no output", "build-says", 5, ""),
    ];
    for word in ["cause", "confirmed", "unconfirmed"] {
        let workflow = format!("{}  UNSTABLE: \"{word}\"\n", workflow_text("\n"));
        for (row, answer, calls, said) in rows {
            let tree = Tree::new(workflow.as_bytes()).with_old_binary();
            tree.answer(answer, Some(said));
            let output = tree.call(&["scan-weakened-tests"]);
            refused(&format!("{word}, {row}"), &output, &whole(said));
            assert_eq!(tree.take_log(), tree.resolved_until(calls), "{word}, {row}");
        }
    }
}

const PROBED: &str = "nasturtium";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Traced {
    Option,
    /// Bash enables tracing at startup when it inherits `SHELLOPTS=xtrace`.
    Exported,
    /// Bash writes trace output to the descriptor named by `BASH_XTRACEFD`.
    Descriptor,
}

impl Traced {
    const ALL: [Self; 3] = [Self::Option, Self::Exported, Self::Descriptor];

    /// Call `turn_on` after `env_clear` and before appending the launcher's path. `Descriptor` writes
    /// its startup file and its trace into `directory`.
    fn turn_on(self, command: &mut Command, directory: &Path) {
        match self {
            Self::Option => {
                command.arg("-x");
            }
            Self::Exported => {
                command.env("SHELLOPTS", "xtrace");
            }
            Self::Descriptor => {
                let trace = directory.join("xtrace.out");
                let trace = trace.to_str().expect("the path reads as UTF-8");
                assert!(!trace.contains('\''), "the path holds no quote");
                let startup = directory.join("xtrace.sh");
                fs::write(
                    &startup,
                    format!("exec 9>'{trace}'\nBASH_XTRACEFD=9\nset -x\n"),
                )
                .expect("the startup file is written");
                command.env("BASH_ENV", startup);
            }
        }
    }

    fn trace(self, directory: &Path, output: &Output) -> String {
        match self {
            Self::Option | Self::Exported => text(&output.stderr).to_owned(),
            Self::Descriptor => {
                fs::read_to_string(directory.join("xtrace.out")).expect("the trace reads")
            }
        }
    }
}

/// `streams_otherwise` reports token-count mismatches for `QUOTED` and `PROBED`. Standard output must
/// contain zero occurrences of each; standard error must match the counts in `expected`, and must hold
/// each nonempty line of `expected` as a line of its own as often as `expected` does.
fn streams_otherwise(output: &Output, expected: &str) -> Vec<String> {
    let mut faults = Vec::new();
    let stderr = text(&output.stderr);
    let streams = [
        ("standard output", text(&output.stdout), ""),
        ("standard error", stderr, expected),
    ];
    for (name, stream, printed) in streams {
        for token in [QUOTED, PROBED] {
            let held = stream.matches(token).count();
            if held != printed.matches(token).count() {
                faults.push(format!("{name} holds the token {token} {held} times"));
            }
        }
    }
    let mut lines: Vec<&str> = expected.lines().filter(|line| !line.is_empty()).collect();
    lines.sort_unstable();
    lines.dedup();
    for line in lines {
        let stands = |stream: &str| stream.lines().filter(|other| *other == line).count();
        if stands(stderr) != stands(expected) {
            faults.push(format!(
                "standard error holds {} lines {line:?}",
                stands(stderr)
            ));
        }
    }
    faults
}

struct Ending {
    row: &'static str,
    said: String,
    command: Option<(bool, String)>,
    expected: Left,
}

impl Ending {
    fn tree(&self) -> (Tree, usize) {
        let (tree, calls) = failing(Says::Cargo, &self.said);
        if let Some((loads, answer)) = &self.command {
            tree.answer("metadata-says", Some(answer));
            if *loads {
                tree.answer("configuration-loads", Some(""));
            }
        }
        (tree, calls)
    }
}

fn endings() -> [Ending; 4] {
    let ahead = format!("warning: `{QUOTED}` stands ahead of the message");
    let named =
        format!("  could not parse TOML configuration in `/cargo-home/{QUOTED}/config.toml`");
    let quoted = format!("  2 | token = \"{QUOTED}-unterminated");
    let refused =
        format!("  kestrike-tools build script: /top/{QUOTED}/stray: an entry that is no case");
    let message = joined(&[&ahead, HEADER, "", MARKER, &named, "", MARKER, &quoted]);
    let other = message.replace(QUOTED, PROBED);
    let same = joined(&[
        &ahead.replace(QUOTED, PROBED),
        HEADER,
        "",
        MARKER,
        &named,
        "",
        MARKER,
        &quoted.replace(QUOTED, PROBED),
    ]);
    let script = joined(&[&ahead, HEADER, MARKER, &refused]);
    let compiled = joined(&[&ahead, COMPILED, &format!("note: `{QUOTED}` ends the log")]);
    [
        Ending {
            row: "a log outside the shape prints whole",
            expected: printed(&compiled),
            said: compiled,
            command: None,
        },
        Ending {
            row: "a log in the shape prints whole where the command exits 0",
            expected: confirmed(&message),
            said: message.clone(),
            command: Some((true, other.clone())),
        },
        Ending {
            row: "the first fixed line",
            expected: withheld(),
            said: message,
            command: Some((false, same)),
        },
        Ending {
            row: "the second fixed line",
            expected: unconfirmed(true),
            said: script,
            command: Some((false, other)),
        },
    ]
}

/// The launcher resolves `rm` through `PATH`, so `bin/rm` captures the environment used for cache
/// removal in `rm.env` and then starts the next `rm` on `PATH` with its arguments.
fn recording_rm(tree: &Tree) {
    let text = format!("#!/bin/sh\nenv > '@ROOT@/rm.env'\nPATH={PATH_TAIL}\nexec rm \"$@\"\n");
    script(&tree.at("bin/rm"), &tree.fill(&text));
}

fn started_with(tree: &Tree, env: &[(&str, &str)]) -> Output {
    tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        env,
        &["scan-weakened-tests"],
    )
}

fn through_a_bash(tree: &Tree) {
    let bash = bash().to_str().expect("bash's path reads as UTF-8");
    assert!(!bash.contains('\''), "bash's path holds no quote");
    fs::rename(
        tree.at("toolchain/bin/cargo"),
        tree.at("toolchain/stand-in"),
    )
    .expect("the stand-in is moved");
    let lines = tree.fill("'@ROOT@/toolchain/stand-in' \"$@\"\nexit \"$?\"\n");
    fs::write(tree.at("toolchain/wrapped"), lines).expect("the script is written");
    let starter = format!("#!/bin/sh\nexec '{bash}' '@ROOT@/toolchain/wrapped' \"$@\"\n");
    script(&tree.at("toolchain/bin/cargo"), &tree.fill(&starter));
}

#[test]
fn a_cargo_that_is_a_bash_script_reads_no_startup_file_of_the_caller() {
    let endings = endings();
    let mut differing = Vec::new();
    for ending in &endings {
        let (tree, calls) = ending.tree();
        through_a_bash(&tree);
        let startup = "trap 'echo \"the startup file ran in $0\" >&2' EXIT\n";
        fs::write(tree.at("startup.sh"), startup).expect("the startup file is written");
        let file = tree.at("startup.sh").display().to_string();
        let output = started_with(&tree, &[("BASH_ENV", file.as_str())]);
        let expected = Left {
            stderr: ending.expected.stderr.clone(),
            asked: ending.expected.asked,
        };
        let mut faults = Vec::new();
        let asked = match ended(&tree, calls, &output, true) {
            Ok(left) if left == expected => left.asked,
            Ok(left) => {
                faults.push(format!("the call left {left:?}"));
                left.asked
            }
            Err(other) => {
                faults.push(other);
                false
            }
        };
        faults.extend(carried(&tree, "cargo.env"));
        if asked {
            faults.extend(carried(&tree, "metadata.env"));
        }
        if !faults.is_empty() {
            differing.push((ending.row, faults));
        }
    }
    assert_eq!(
        differing,
        [],
        "each row's standard error holds the launcher's lines alone: the launcher clears the EXIT trap"
    );
}

const RECORDED: &str = "${log-}${rest-}${lines[*]-}${line-}${entry-}${found-}";

const SHELL: &str = "/bin/bash";

const REFUSED_AT: &str = "tool.sh: no build outside a clean shell: ";

const RECORDERS: &str = "record() { builtin printf '%s\\n' \"@SLOTS@\" >> '@ROOT@/hooked'; }\n\
                         noted() { command printf '%s\\n' \"@SLOTS@\" >> '@ROOT@/hooked'; }\n";

#[derive(Clone, Copy, PartialEq)]
enum Trace {
    Off,
    StandardError,
    Descriptor,
}

struct Caller {
    row: &'static str,
    startup: &'static str,
    env: &'static [(&'static str, &'static str)],
    words: &'static [&'static str],
    trace: Trace,
    loud: bool,
}

const QUIET: Caller = Caller {
    row: "",
    startup: "",
    env: &[],
    words: &[],
    trace: Trace::Off,
    loud: false,
};

impl Caller {
    fn start(&self, tree: &Tree) -> Output {
        let fill = |text: &str| tree.fill(&text.replace("@SLOTS@", RECORDED));
        let startup = format!("{RECORDERS}{}", self.startup);
        fs::write(tree.at("startup.sh"), fill(&startup)).expect("the startup file is written");
        let mut command = Command::new(bash());
        command
            .args(self.words)
            .arg(tree.launcher())
            .arg("scan-weakened-tests")
            .current_dir(tree.at("caller"))
            .env_clear()
            .env("PATH", tree.default_path())
            .env("BASH_ENV", tree.at("startup.sh"));
        for (name, value) in self.env {
            command.env(name, fill(value));
        }
        finish(command, b"")
    }
}

fn tokens(name: &str, text: &str) -> Vec<String> {
    [QUOTED, PROBED]
        .into_iter()
        .filter(|token| text.contains(token))
        .map(|token| format!("{name} holds the token {token}"))
        .collect()
}

fn carried(tree: &Tree, record: &str) -> Vec<String> {
    let text = match fs::read_to_string(tree.at(record)) {
        Ok(text) => text,
        Err(error) => return vec![format!("{record} does not read: {error}")],
    };
    let mut faults = tokens(record, &text);
    let named = |name: &&str| {
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_%".contains(&byte))
    };
    let mut others: Vec<&str> = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, _)| name)
        .filter(named)
        .filter(|name| !ALLOWED.contains(name) && !SHELL_SET.contains(name))
        .collect();
    others.sort_unstable();
    others.dedup();
    if !others.is_empty() {
        faults.push(format!("{record} holds the names {others:?}"));
    }
    faults
}

fn words(tree: &Tree, record: &str) -> Result<Vec<String>, String> {
    let bytes =
        fs::read(tree.at(record)).map_err(|error| format!("{record} does not read: {error}"))?;
    let text = String::from_utf8(bytes).map_err(|error| format!("{record}: {error}"))?;
    Ok(text.split_terminator('\0').map(str::to_owned).collect())
}

fn vector(tree: &Tree) -> Vec<String> {
    let top = tree.top();
    vec![
        SHELL.to_owned(),
        "--noprofile".to_owned(),
        "--norc".to_owned(),
        "--".to_owned(),
        tree.launcher().display().to_string(),
        "--build".to_owned(),
        tree.at("toolchain/bin/cargo").display().to_string(),
        tree.at("toolchain/bin/rustc").display().to_string(),
        HOST.to_owned(),
        format!("{top}/target/tools"),
        top,
    ]
}

fn entered(tree: &Tree, program: &str) -> Vec<String> {
    let mut faults = Vec::new();
    match words(tree, &format!("{program}.argv")) {
        Ok(argv) if argv == vector(tree) => {}
        Ok(argv) => faults.push(format!("{program} started under {argv:?}")),
        Err(other) => faults.push(other),
    }
    match words(tree, &format!("{program}.start")) {
        Ok(start) => {
            let mut given = BTreeMap::new();
            for word in &start {
                let listed = word
                    .split_once('=')
                    .filter(|(name, _)| ALLOWED.contains(name));
                let once = listed.is_some_and(|(name, value)| {
                    given.insert(name.to_owned(), value.to_owned()).is_none()
                });
                if !once {
                    faults.push(format!("{program}'s shell started with {word:?}"));
                }
            }
            let listed = |record: &str| {
                let text = fs::read_to_string(tree.at(record)).unwrap_or_default();
                let mut lines: Vec<String> = text
                    .lines()
                    .filter(|line| {
                        line.split_once('=')
                            .is_none_or(|(name, _)| !SHELL_SET.contains(&name))
                    })
                    .map(str::to_owned)
                    .collect();
                lines.sort_unstable();
                lines
            };
            let mut held: Vec<String> = given
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect();
            held.sort_unstable();
            if held != listed(&format!("{program}.env")) {
                faults.push(format!(
                    "{program} inherited another environment than {given:?}"
                ));
            }
        }
        Err(other) => faults.push(other),
    }
    faults
}

fn traced_otherwise(trace: &str, printed: Option<&str>) -> Vec<String> {
    let mut faults = Vec::new();
    if printed.is_none() {
        faults.extend(tokens("the trace", trace));
    }
    let lines: Vec<&str> = trace.lines().collect();
    let execs: Vec<usize> = (0..lines.len())
        .filter(|at| lines[*at].contains("+ builtin exec /usr/bin/env -i "))
        .collect();
    let [exec] = execs[..] else {
        faults.push(format!(
            "the trace holds {} starts of the build's shell",
            execs.len()
        ));
        return faults;
    };
    for started in [
        "/rustc -vV",
        "/rustc' -vV",
        "/cargo build --locked",
        "/cargo' build --locked",
        "/cargo metadata --no-deps",
        "/cargo' metadata --no-deps",
    ] {
        if trace.contains(started) {
            faults.push(format!("the traced shell started `{started}`"));
        }
    }
    if let Some(printed) = printed {
        let plain: Vec<&str> = lines[exec + 1..]
            .iter()
            .copied()
            .filter(|line| !line.starts_with('+'))
            .collect();
        if plain != printed.lines().collect::<Vec<_>>() {
            faults.push(format!(
                "after the start of the build's shell the trace holds {plain:?}"
            ));
        }
    }
    faults
}

impl Caller {
    fn wrote(&self, tree: &Tree, output: &Output, printed: &str) -> Vec<String> {
        let mut faults = Vec::new();
        if let Ok(hooked) = fs::read_to_string(tree.at("hooked")) {
            faults.extend(tokens("the caller's record", &hooked));
        }
        match self.trace {
            Trace::Off => {}
            Trace::StandardError => {
                faults.extend(traced_otherwise(text(&output.stderr), Some(printed)));
            }
            Trace::Descriptor => match fs::read_to_string(tree.at("xtrace.out")) {
                Ok(trace) => faults.extend(traced_otherwise(&trace, None)),
                Err(error) => faults.push(format!("the trace does not read: {error}")),
            },
        }
        faults
    }

    fn failed_otherwise(
        &self,
        tree: &Tree,
        calls: usize,
        output: &Output,
        expected: &Left,
    ) -> Vec<String> {
        let mut faults = Vec::new();
        let asked = match ended(tree, calls, output, true) {
            Ok(left) => {
                if left.asked != expected.asked {
                    faults.push(format!("cargo metadata started: {}", left.asked));
                }
                if !self.loud && left.stderr != expected.stderr {
                    faults.push(format!("standard error is {:?}", left.stderr));
                }
                left.asked
            }
            Err(other) => {
                faults.push(other);
                false
            }
        };
        faults.extend(streams_otherwise(output, &expected.stderr));
        faults.extend(self.wrote(tree, output, &expected.stderr));
        let mut programs = vec!["rustc", "cargo"];
        if asked {
            programs.push("metadata");
        }
        for program in programs {
            faults.extend(carried(tree, &format!("{program}.env")));
            faults.extend(entered(tree, program));
        }
        faults.extend(carried(tree, "rm.env"));
        faults
    }
}

type Failed = Vec<(&'static str, &'static str, Vec<String>)>;

fn failed_under(callers: &[Caller]) -> Failed {
    let endings = endings();
    let mut differing = Vec::new();
    for caller in callers {
        for ending in &endings {
            let (tree, calls) = ending.tree();
            recording_rm(&tree);
            let output = caller.start(&tree);
            let faults = caller.failed_otherwise(&tree, calls, &output, &ending.expected);
            if !faults.is_empty() {
                differing.push((caller.row, ending.row, faults));
            }
        }
    }
    differing
}

fn built_under(callers: &[Caller]) -> Vec<(&'static str, Vec<String>)> {
    let printed = "the binary on standard error\n";
    let mut differing = Vec::new();
    for caller in callers {
        let tree = Tree::new(workflow_text("\n").as_bytes());
        let output = caller.start(&tree);
        let stderr = text(&output.stderr);
        let mut faults = caller.wrote(&tree, &output, printed);
        let written = |file: &str| fs::read_to_string(tree.at(file)).unwrap_or_default();
        let streams = [
            ("standard error", stderr.to_owned()),
            ("the caller's record", written("hooked")),
            ("the trace", written("xtrace.out")),
        ];
        for (name, stream) in streams {
            if stream.contains("stand-in cargo") || stream.contains("stand-in rustc") {
                faults.push(format!("{name} holds a line of the build's output"));
            }
        }
        if !caller.loud && stderr != printed {
            faults.push(format!("standard error is {stderr:?}"));
        }
        let started = tree.take_log();
        if output.status.code() != Some(7)
            || !text(&output.stdout).starts_with("marker 1\n")
            || !stderr.lines().any(|line| line == printed.trim_end())
            || started != tree.resolved(PIN, ("unset", "unset"), 1)
        {
            faults.push(format!(
                "the call ended as {:?} and started {started:?}",
                output.status
            ));
        }
        for program in ["rustc", "cargo"] {
            faults.extend(carried(&tree, &format!("{program}.env")));
            faults.extend(entered(&tree, program));
        }
        if !faults.is_empty() {
            differing.push((caller.row, faults));
        }
    }
    differing
}

fn held_under(callers: &[Caller]) {
    assert_eq!(
        failed_under(callers),
        [],
        "each failed call prints the launcher's lines alone, and the caller's code reads no token"
    );
    assert_eq!(
        built_under(callers),
        [],
        "each successful call starts the binary and prints no line of the build"
    );
}

#[test]
fn a_startup_file_s_xtrace_and_ps4_write_no_line_of_a_capture() {
    held_under(&[
        Caller {
            row: "set -x and a PS4 that names the slots",
            startup: "PS4='@SLOTS@+ '\nset -x\n",
            trace: Trace::StandardError,
            loud: true,
            ..QUIET
        },
        Caller {
            row: "the trace on the descriptor BASH_XTRACEFD names",
            startup: "exec 9>'@ROOT@/xtrace.out'\nBASH_XTRACEFD=9\nPS4='@SLOTS@+ '\nset -x\n",
            trace: Trace::Descriptor,
            ..QUIET
        },
        Caller {
            row: "bash -x with PS4 in the environment",
            env: &[("PS4", "@SLOTS@+ ")],
            words: &["-x"],
            trace: Trace::StandardError,
            loud: true,
            ..QUIET
        },
        Caller {
            row: "a PS4 that runs the caller's function",
            startup: "PS4='$(record)+ '\nset -x\n",
            trace: Trace::StandardError,
            loud: true,
            ..QUIET
        },
        Caller {
            row: "a DEBUG trap that turns xtrace on ahead of each command",
            startup: "PS4='@SLOTS@+ '\nset -T\ntrap 'set -x' DEBUG\n",
            trace: Trace::StandardError,
            loud: true,
            ..QUIET
        },
    ]);
}

#[test]
fn under_allexport_a_started_program_inherits_the_listed_names_alone() {
    held_under(&[Caller {
        row: "set -a in the startup file",
        startup: "set -a\n",
        ..QUIET
    }]);
}

#[test]
fn a_caller_s_debug_err_and_return_traps_read_no_line_of_a_capture() {
    held_under(&[
        Caller {
            row: "a DEBUG trap under functrace",
            startup: "set -T\ntrap record DEBUG\n",
            ..QUIET
        },
        Caller {
            row: "an ERR trap under errtrace",
            startup: "set -E\ntrap record ERR\n",
            ..QUIET
        },
        Caller {
            row: "a RETURN trap under functrace",
            startup: "set -T\ntrap record RETURN\n",
            ..QUIET
        },
        Caller {
            row: "a DEBUG trap that sets extdebug",
            startup: "trap 'shopt -s extdebug; record' DEBUG\n",
            ..QUIET
        },
        Caller {
            row: "the three traps under errtrace and functrace",
            startup: "set -ET\ntrap record DEBUG ERR RETURN\n",
            ..QUIET
        },
        Caller {
            row: "a DEBUG trap that skips each command that turns xtrace off or removes a trap",
            startup: "trap 'shopt -s extdebug; case $BASH_COMMAND in *\"set +x\"* | *\"trap - \"*) \
                      false ;; *) record ;; esac' DEBUG\n",
            ..QUIET
        },
    ]);
}

#[test]
fn a_builtin_the_caller_disabled_changes_no_capture_s_reach() {
    held_under(&[
        Caller {
            row: "command disabled",
            startup: "enable -n command\n",
            ..QUIET
        },
        Caller {
            row: "unset disabled",
            startup: "enable -n unset\n",
            loud: true,
            ..QUIET
        },
        Caller {
            row: "break disabled",
            startup: "enable -n break\n",
            ..QUIET
        },
    ]);
}

#[test]
fn a_caller_s_function_under_a_command_s_name_reads_no_line_of_a_capture() {
    held_under(&[
        Caller {
            row: "a function builtin",
            startup: "builtin() { noted; command builtin \"$@\"; }\n",
            ..QUIET
        },
        Caller {
            row: "a function command",
            startup: "command() { record; builtin command \"$@\"; }\n",
            ..QUIET
        },
        Caller {
            row: "a function printf",
            startup: "printf() { record; builtin printf \"$@\"; }\n",
            ..QUIET
        },
        Caller {
            row: "a function exec that starts the program",
            startup: "exec() { record; builtin exec \"$@\"; }\n",
            ..QUIET
        },
        Caller {
            row: "functions under the launcher's own four names",
            startup: "fail() { record; }\nallowed() { record; }\nprepare() { record; }\n\
                      build() { record; }\n",
            ..QUIET
        },
    ]);
}

#[test]
fn a_caller_s_alias_for_a_command_or_a_reserved_word_reads_no_line_of_a_capture() {
    held_under(&[
        Caller {
            row: "an alias for builtin",
            startup: "shopt -s expand_aliases\nalias builtin='record; builtin'\n",
            ..QUIET
        },
        Caller {
            row: "an alias for the reserved word for",
            startup: "shopt -s expand_aliases\nalias for='record; for'\n",
            ..QUIET
        },
        Caller {
            row: "an alias for the reserved word if",
            startup: "shopt -s expand_aliases\nalias if='record; if'\n",
            ..QUIET
        },
        Caller {
            row: "an alias for the reserved word [[",
            startup: "shopt -s expand_aliases\nalias '[['='record; [['\n",
            ..QUIET
        },
        Caller {
            row: "an alias for exec that starts the program",
            startup: "shopt -s expand_aliases\nalias exec='record; exec'\n",
            ..QUIET
        },
        Caller {
            row: "aliases for printf, unset and command",
            startup: "shopt -s expand_aliases\nalias printf='record; printf'\n\
                      alias unset='record; unset'\nalias command='record; command'\n",
            ..QUIET
        },
    ]);
}

#[test]
fn a_function_the_caller_s_environment_exports_reads_no_line_of_a_capture() {
    held_under(&[
        Caller {
            row: "an exported function builtin",
            env: &[(
                "BASH_FUNC_builtin%%",
                "() { noted 2>/dev/null; command builtin \"$@\"; }",
            )],
            ..QUIET
        },
        Caller {
            row: "an exported function command",
            env: &[(
                "BASH_FUNC_command%%",
                "() { record 2>/dev/null; builtin command \"$@\"; }",
            )],
            ..QUIET
        },
        Caller {
            row: "exported functions printf and true",
            env: &[
                (
                    "BASH_FUNC_printf%%",
                    "() { record 2>/dev/null; builtin printf \"$@\"; }",
                ),
                (
                    "BASH_FUNC_true%%",
                    "() { record 2>/dev/null; builtin true; }",
                ),
            ],
            ..QUIET
        },
        Caller {
            row: "an exported function exec that starts the program",
            env: &[(
                "BASH_FUNC_exec%%",
                "() { record 2>/dev/null; builtin exec \"$@\"; }",
            )],
            ..QUIET
        },
        Caller {
            row: "exported functions under the launcher's own four names",
            env: &[
                ("BASH_FUNC_fail%%", "() { record; }"),
                ("BASH_FUNC_allowed%%", "() { record; }"),
                ("BASH_FUNC_prepare%%", "() { record; }"),
                ("BASH_FUNC_build%%", "() { record; }"),
            ],
            ..QUIET
        },
    ]);
}

#[test]
fn an_exported_shellopts_or_bashopts_reaches_no_command_of_the_build() {
    held_under(&[
        Caller {
            row: "SHELLOPTS with allexport",
            env: &[("SHELLOPTS", "allexport")],
            ..QUIET
        },
        Caller {
            row: "SHELLOPTS with xtrace, and PS4 in the environment",
            env: &[("SHELLOPTS", "xtrace"), ("PS4", "@SLOTS@+ ")],
            trace: Trace::StandardError,
            loud: true,
            ..QUIET
        },
        Caller {
            row: "SHELLOPTS with errtrace and functrace under the three traps",
            startup: "trap record DEBUG ERR RETURN\n",
            env: &[("SHELLOPTS", "errtrace:functrace")],
            ..QUIET
        },
        Caller {
            row: "BASHOPTS with expand_aliases under an alias for a reserved word",
            startup: "alias for='record; for'\n",
            env: &[("BASHOPTS", "expand_aliases")],
            ..QUIET
        },
        Caller {
            row: "BASHOPTS with extdebug under a DEBUG trap",
            startup: "trap record DEBUG\n",
            env: &[("BASHOPTS", "extdebug")],
            loud: true,
            ..QUIET
        },
        Caller {
            row: "IFS, CDPATH, ENV and PS4 in the environment",
            env: &[
                ("IFS", ":"),
                ("CDPATH", "/"),
                ("ENV", "/dev/null"),
                ("PS4", "@SLOTS@+ "),
            ],
            ..QUIET
        },
        Caller {
            row: "both names with every option of the other rows",
            startup: "alias for='record; for'\ntrap record DEBUG ERR RETURN\n",
            env: &[
                ("SHELLOPTS", "allexport:errtrace:functrace:xtrace"),
                ("BASHOPTS", "expand_aliases:extdebug"),
                ("PS4", "@SLOTS@+ "),
            ],
            trace: Trace::StandardError,
            loud: true,
            ..QUIET
        },
    ]);
}

fn in_place(tree: &Tree, bash: &str, words: &[String], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(bash);
    command
        .args(words)
        .current_dir(tree.at("top"))
        .env_clear()
        .env("PATH", tree.default_path())
        .envs(env.iter().copied());
    finish(command, b"")
}

fn left_in_place(tree: &Tree, output: &Output) -> Result<Left, String> {
    let top = tree.top();
    let mut started = tree.take_log();
    let asked = started.last() == Some(&asked(tree));
    if asked {
        started.pop();
    }
    let mut expected = tree.resolved(PIN, ("unset", "unset"), 0);
    expected.drain(..3);
    expected.truncate(2);
    let cached = tree.cache().exists();
    if output.status.code() == Some(127)
        && output.stdout == b"failed"
        && started == expected
        && !cached
    {
        Ok(Left {
            stderr: text(&output.stderr).to_owned(),
            asked,
        })
    } else {
        Err(format!(
            "{output:?}, started {started:?} in {top}, the cache file remains: {cached}"
        ))
    }
}

const WORDS_DIFFER: &str = "/proc/self/cmdline is not the launcher's start of the build's shell";
const NAMES_DIFFER: &str = "/proc/self/environ is not the launcher's list of names";
const UNPROVEN: &str = "the build's shell gave no proof of its start";
const DISABLED: &str = "the trap, set or local builtin is disabled";
const OLD: &str = "bash is older than bash 4.4";

fn refused_otherwise(
    tree: &Tree,
    output: &Output,
    what: &str,
    printed: &str,
    started: usize,
) -> Vec<String> {
    let mut faults = Vec::new();
    if output.status.code() != Some(126) {
        faults.push(format!("the call ended as {:?}", output.status));
    }
    let stderr = text(&output.stderr);
    if stderr != format!("{REFUSED_AT}{what}\n") {
        faults.push(format!("standard error is {stderr:?}"));
    }
    let stdout = text(&output.stdout);
    if stdout != printed {
        faults.push(format!("standard output is {stdout:?}"));
    }
    let log = tree.take_log();
    if log != tree.resolved_until(started) {
        faults.push(format!("the call started {log:?}"));
    }
    if !tree.cache().exists() {
        faults.push("the cache file is removed".to_owned());
    }
    faults
}

#[test]
fn a_caller_s_exec_that_returns_ends_the_call_ahead_of_the_build() {
    let rows = [
        ("exec disabled", "enable -n exec\n"),
        (
            "a function builtin that starts nothing for exec",
            "builtin() { [[ $1 != exec ]] || return 1; command builtin \"$@\"; }\n",
        ),
        (
            "an alias that puts a function that skips exec in the place of builtin",
            "shopt -s expand_aliases\nskip() { [[ $1 == exec ]] || command builtin \"$@\"; }\n\
             alias builtin=skip\n",
        ),
        (
            "a DEBUG trap that skips the exec",
            "trap 'shopt -s extdebug; case $BASH_COMMAND in \"builtin exec /usr/bin/env\"*) false ;; \
             esac' DEBUG\n",
        ),
    ];
    let line = format!("{REFUSED_AT}exec did not start the build's shell\n");
    for (row, startup) in rows {
        for ending in &endings() {
            let (tree, _) = ending.tree();
            let caller = Caller { startup, ..QUIET };
            let output = caller.start(&tree);
            let stderr = text(&output.stderr);
            assert_eq!(output.status.code(), Some(126), "{row}: {output:?}");
            assert!(output.stdout.is_empty(), "{row}: {output:?}");
            assert_eq!(stderr, line, "{row}: the fixed line alone");
            assert_eq!(tree.take_log(), tree.resolved_until(3), "{row}");
            assert!(tree.cache().exists(), "{row}: the cache file stays");
            assert_eq!(
                caller.wrote(&tree, &output, ""),
                Vec::<String>::new(),
                "{row}"
            );
        }
    }
}

#[test]
fn a_start_of_the_build_s_shell_that_differs_from_the_launcher_s_own_builds_nothing() {
    let through = [
        (
            Caller {
                row: "a function builtin that adds a name to the environment of the build's shell",
                startup: "builtin() { if [[ $1 == exec ]]; then command exec \"$2\" \"$3\" OTHER=1 \"${@:4}\"; else command builtin \"$@\"; fi; }\n",
                ..QUIET
            },
            NAMES_DIFFER,
        ),
        (
            Caller {
                row: "a function builtin that names the caller's startup file to the build's shell",
                startup: "builtin() { if [[ $1 == exec ]]; then command exec \"$2\" \"$3\" BASH_ENV='@ROOT@/startup.sh' \"${@:4}\"; else command builtin \"$@\"; fi; }\n",
                ..QUIET
            },
            NAMES_DIFFER,
        ),
        (
            Caller {
                row: "a function builtin that keeps the caller's environment",
                startup: "builtin() { if [[ $1 == exec ]]; then command exec \"$2\" \"${@:4}\"; else command builtin \"$@\"; fi; }\n",
                ..QUIET
            },
            NAMES_DIFFER,
        ),
        (
            Caller {
                row: "a function builtin that adds an option to the build's shell",
                startup: "builtin() { if [[ $1 == exec ]]; then command exec \"${@:2:$#-9}\" +B \"${@:$#-7}\"; else command builtin \"$@\"; fi; }\n",
                ..QUIET
            },
            WORDS_DIFFER,
        ),
    ];
    let endings = endings();
    let mut differing = Vec::new();
    for (caller, what) in &through {
        for ending in &endings {
            let (tree, _) = ending.tree();
            let output = caller.start(&tree);
            let mut faults = refused_otherwise(&tree, &output, what, "", 3);
            faults.extend(caller.wrote(&tree, &output, ""));
            if !faults.is_empty() {
                differing.push((caller.row, ending.row, faults));
            }
        }
    }
    assert_eq!(
        differing,
        [],
        "each call ends with status 126 and the line of its record, behind three rustup calls"
    );

    type Change = fn(&mut Vec<String>);
    type Start = (
        &'static str,
        Change,
        &'static [(&'static str, &'static str)],
        Option<&'static str>,
    );
    let rows: [Start; 9] = [
        ("the launcher's own start", |_| {}, &[], None),
        (
            "TERM behind PATH, in the list's order",
            |_| {},
            &[("TERM", "dumb")],
            None,
        ),
        (
            "LC_ALL ahead of PATH, out of the list's order",
            |_| {},
            &[("LC_ALL", "C")],
            Some(NAMES_DIFFER),
        ),
        (
            "a name outside the list",
            |_| {},
            &[("OTHER", "1")],
            Some(NAMES_DIFFER),
        ),
        (
            "BASH_ENV in the environment",
            |_| {},
            &[("BASH_ENV", "/dev/null")],
            Some(NAMES_DIFFER),
        ),
        (
            "an exported function in the environment",
            |_| {},
            &[("BASH_FUNC_other%%", "() { :; }")],
            Some(NAMES_DIFFER),
        ),
        (
            "the two options in the other order",
            |words| words.swap(0, 1),
            &[],
            Some(WORDS_DIFFER),
        ),
        (
            "no -- ahead of the file",
            |words| {
                words.remove(2);
            },
            &[],
            Some(WORDS_DIFFER),
        ),
        (
            "one option more ahead of the file",
            |words| words.insert(2, "-B".to_owned()),
            &[],
            Some(WORDS_DIFFER),
        ),
    ];
    let mut differing = Vec::new();
    for (row, change, env, refusal) in rows {
        for ending in [&endings[0], &endings[2]] {
            let (tree, _) = ending.tree();
            let mut words = vector(&tree).split_off(1);
            change(&mut words);
            let output = in_place(&tree, SHELL, &words, env);
            let mut faults = match refusal {
                Some(what) => refused_otherwise(&tree, &output, what, "no-clean-shell", 0),
                None => match left_in_place(&tree, &output) {
                    Ok(left) if left == ending.expected => Vec::new(),
                    other => vec![format!("the call left {other:?}")],
                },
            };
            faults.extend(tokens("standard output", text(&output.stdout)));
            if !faults.is_empty() {
                differing.push((row, ending.row, faults));
            }
        }
    }
    assert_eq!(
        differing,
        [],
        "a start that differs from the launcher's own in a word or a name starts no program"
    );

    let (tree, _) = endings[2].tree();
    let link = tree.at("bash-link");
    symlink(SHELL, &link).expect("the link is made");
    let words = vector(&tree).split_off(1);
    let output = in_place(&tree, link.to_str().expect("UTF-8"), &words, &[]);
    assert_eq!(
        refused_otherwise(&tree, &output, WORDS_DIFFER, "no-clean-shell", 0),
        Vec::<String>::new(),
        "another path of the same bash"
    );

    let (tree, _) = endings[2].tree();
    let mut words = vector(&tree).split_off(1);
    words.push("one word more".to_owned());
    let output = in_place(&tree, SHELL, &words, &[]);
    assert_eq!(output.status.code(), Some(127), "a sixth word: {output:?}");
    assert_eq!(
        text(&output.stderr),
        "tool.sh: --build is the launcher's own word\n",
        "a sixth word after --build"
    );
    assert_eq!(text(&output.stdout), "failed", "a sixth word after --build");
    assert_eq!(tree.take_log(), Vec::<String>::new());
}

#[test]
fn a_trap_that_skips_the_refusal_in_a_shell_the_caller_starts_reaches_no_rustc_and_no_cargo() {
    let skips = "set -T\n\
                 trap 'shopt -s extdebug; case $BASH_COMMAND in refuse\\ *) false ;; esac' DEBUG\n";
    let caller = Caller {
        startup: "builtin() { if [[ $1 == exec ]]; then command exec \"$2\" \"$3\" BASH_ENV='@ROOT@/second.sh' \"${@:4}\"; else command builtin \"$@\"; fi; }\n",
        ..QUIET
    };
    for ending in &endings() {
        let (tree, _) = ending.tree();
        fs::write(tree.at("second.sh"), skips).expect("the second startup file is written");
        let output = caller.start(&tree);
        let row = ending.row;
        assert_eq!(output.status.code(), Some(126), "{row}: {output:?}");
        assert!(output.stdout.is_empty(), "{row}: {output:?}");
        assert_eq!(
            text(&output.stderr),
            format!("{REFUSED_AT}{UNPROVEN}\n"),
            "{row}: the fixed line alone"
        );
        assert_eq!(tree.take_log(), tree.resolved_until(3), "{row}");
        assert!(tree.cache().exists(), "{row}: the cache file stays");
        let mut faults = tokens("standard error", text(&output.stderr));
        faults.extend(caller.wrote(&tree, &output, ""));
        assert_eq!(faults, Vec::<String>::new(), "{row}");
    }
}

#[test]
fn a_log_outside_the_shape_prints_whole() {
    let ahead = format!("warning: `{QUOTED}` stands ahead of the error");
    let compiled = joined(&[&ahead, COMPILED]);
    let logs = [
        ("a compile error", Says::Cargo, compiled),
        (
            "a log that ends at a Caused by: line",
            Says::Cargo,
            joined(&[HEADER, "", MARKER]),
        ),
        (
            "a Caused by: line directly under another",
            Says::Cargo,
            joined(&[HEADER, "", MARKER, "", MARKER, UNPARSED]),
        ),
        (
            "an indented line directly under the header",
            Says::Cargo,
            joined(&[HEADER, UNPARSED]),
        ),
        (
            "an unindented line after the message",
            Says::Cargo,
            format!("{}error: aborting\n", unparsed(HEADER)),
        ),
        (
            "another message of Cargo's",
            Says::Cargo,
            joined(&[
                "error: failed to parse manifest at `/top/Cargo.toml`",
                "",
                MARKER,
                "  expected `.`, `=`",
            ]),
        ),
        ("no output", Says::Cargo, String::new()),
        ("rustc's output in the shape", Says::Rustc, unparsed(HEADER)),
    ];
    let mut differing = Vec::new();
    for (row, says, said) in &logs {
        let left = failed_call(*says, said, "");
        if left.as_ref() != Ok(&printed(said)) {
            differing.push((*row, left));
        }
    }
    assert_eq!(differing, [], "each row's log prints whole");
}

fn rewrite(tree: &Tree, from: &str, to: &str, times: usize) {
    let text = fs::read_to_string(tree.launcher()).expect("the launcher reads");
    assert_eq!(
        text.matches(from).count(),
        times,
        "the launcher holds `{from}` {times} times"
    );
    fs::write(tree.launcher(), text.replace(from, &tree.fill(to)))
        .expect("the launcher's copy is rewritten");
}

fn built_before() -> Tree {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(tree.cache(), "{}").expect("the cache is written");
    tree
}

#[test]
fn a_copy_of_the_launcher_that_finds_no_program_or_record_of_the_build_s_shell_builds_nothing() {
    fn words(tree: &Tree) -> String {
        let mut words = vector(tree);
        words.remove(3);
        words.join("\0") + "\0"
    }
    fn names(tree: &Tree) -> String {
        format!("PATH={}\0OTHER=1\0", tree.default_path())
    }
    fn merged(tree: &Tree) -> String {
        let mut words = vector(tree);
        let second = words.remove(2);
        words[1].push_str(&second);
        words.join("\0") + "\0"
    }
    fn halved(tree: &Tree) -> String {
        format!("PATH=\0{}\0", tree.default_path())
    }
    type Record = Option<fn(&Tree) -> String>;
    let none: Record = None;
    let rows: [(&str, &str, usize, &str, Record, &str, usize); 10] = [
        (
            "no executable /usr/bin/env",
            "-x /usr/bin/env",
            2,
            "-x '@ROOT@/absent'",
            none,
            "/usr/bin/env is no executable file",
            0,
        ),
        (
            "no executable /bin/bash",
            "-x /bin/bash",
            1,
            "-x '@ROOT@/absent'",
            none,
            "/bin/bash is no executable file",
            0,
        ),
        (
            "no /proc/self/cmdline for the launcher's own shell",
            "-r /proc/self/cmdline",
            1,
            "-r '@ROOT@/absent'",
            none,
            "/proc/self/cmdline is not readable",
            0,
        ),
        (
            "no /proc/self/environ for the launcher's own shell",
            "-r /proc/self/environ",
            1,
            "-r '@ROOT@/absent'",
            none,
            "/proc/self/environ is not readable",
            0,
        ),
        (
            "no /proc/self/cmdline for the build's shell",
            "< /proc/self/cmdline",
            1,
            "< '@ROOT@/absent'",
            none,
            "/proc/self/cmdline is not readable",
            3,
        ),
        (
            "no /proc/self/environ for the build's shell",
            "< /proc/self/environ",
            1,
            "< '@ROOT@/absent'",
            none,
            "/proc/self/environ is not readable",
            3,
        ),
        (
            "a record of the words without the --",
            "< /proc/self/cmdline",
            1,
            "< '@ROOT@/record'",
            Some(words),
            WORDS_DIFFER,
            3,
        ),
        (
            "a record of the names with one name more",
            "< /proc/self/environ",
            1,
            "< '@ROOT@/record'",
            Some(names),
            NAMES_DIFFER,
            3,
        ),
        (
            "a record of the same bytes with two words in one field",
            "< /proc/self/cmdline",
            1,
            "< '@ROOT@/record'",
            Some(merged),
            WORDS_DIFFER,
            3,
        ),
        (
            "a record of the same bytes with one name in two fields",
            "< /proc/self/environ",
            1,
            "< '@ROOT@/record'",
            Some(halved),
            NAMES_DIFFER,
            3,
        ),
    ];
    let mut differing = Vec::new();
    for (row, from, times, to, record, what, started) in rows {
        let (failing, _) = endings()[2].tree();
        for (kind, tree) in [("a build that fails", failing), ("a build", built_before())] {
            rewrite(&tree, from, to, times);
            if let Some(record) = record {
                fs::write(tree.at("record"), record(&tree)).expect("the record is written");
            }
            let output = tree.call(&["scan-weakened-tests"]);
            let faults = refused_otherwise(&tree, &output, what, "", started);
            if !faults.is_empty() {
                differing.push((row, kind, faults));
            }
        }
    }
    assert_eq!(
        differing,
        [],
        "each copy ends with status 126 and its line, and starts no rustc, Cargo or binary"
    );

    let tree = built_before();
    rewrite(&tree, "-r /proc/self/cmdline", "-r '@ROOT@/absent'", 1);
    let fresh = tree.at("fresh");
    fs::create_dir(&fresh).expect("the directory is made");
    let directory = fresh.to_str().expect("the path reads as UTF-8");
    let output = tree.call(&["--fresh-build", directory, "scan-weakened-tests"]);
    assert_eq!(
        refused_otherwise(&tree, &output, "/proc/self/cmdline is not readable", "", 0),
        Vec::<String>::new(),
        "a fresh build"
    );
    assert_eq!(
        fs::read_dir(&fresh).expect("the directory lists").count(),
        0
    );

    let tree = built_before();
    rewrite(&tree, "-x /bin/bash", "-x '@ROOT@/absent'", 1);
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "exec \"$@\" 2>&-", "sh"])
        .arg(bash())
        .arg(tree.launcher())
        .arg("scan-weakened-tests")
        .current_dir(tree.at("caller"))
        .env_clear()
        .env("PATH", tree.default_path());
    let output = finish(command, b"");
    assert_eq!(output.status.code(), Some(126), "{output:?}");
    assert!(
        output.stdout.is_empty() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(tree.take_log(), Vec::<String>::new());
}

#[test]
fn in_a_mount_namespace_without_a_program_or_proc_the_launcher_builds_nothing() {
    let unshare = ["--user", "--map-root-user", "--mount"];
    let both = "mount --bind /dev/null /usr/bin/env && mount -t tmpfs tmpfs /proc";
    let given = Command::new("unshare")
        .args(unshare)
        .args(["/bin/sh", "-c", both])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !given {
        eprintln!(
            "the rows need a user and mount namespace that takes a mount, which this host does not \
             give; none ran"
        );
        return;
    }
    let rows = [
        (
            "/dev/null at /usr/bin/env",
            "mount --bind /dev/null /usr/bin/env",
            "/usr/bin/env is no executable file",
        ),
        (
            "/dev/null at /bin/bash",
            "mount --bind /dev/null /bin/bash",
            "/bin/bash is no executable file",
        ),
        (
            "an empty file system at /proc",
            "mount -t tmpfs tmpfs /proc",
            "/proc/self/cmdline is not readable",
        ),
    ];
    for (row, mount, what) in rows {
        let (tree, _) = endings()[2].tree();
        let shell = tree.at("bash");
        fs::copy(bash(), &shell).expect("bash is copied");
        let mut command = Command::new("unshare");
        command
            .args(unshare)
            .arg(&shell)
            .args(["-c", &format!("{mount} && exec \"$@\""), "sh"])
            .arg(&shell)
            .arg(tree.launcher())
            .arg("scan-weakened-tests")
            .current_dir(tree.at("caller"))
            .env_clear()
            .env("PATH", tree.default_path());
        let output = finish(command, b"");
        assert_eq!(
            refused_otherwise(&tree, &output, what, "", 0),
            Vec::<String>::new(),
            "{row}"
        );
    }
}

const SLOTS: &str = "set -euo pipefail\n\
                     [[ ${1-} != --build ]] || {\n  set -T\n  trap 'printf \"%s:%s\\n\" \
                     \"${FUNCNAME[0]-main}\" \"${log+log }${rest+rest }${line+line }${entry+entry }\
                     ${found+found }$(declare -p lines 2>/dev/null)\" >> \"@ROOT@/slots\"' RETURN EXIT\n}\n";

fn ends(tree: &Tree) -> Vec<String> {
    let text = fs::read_to_string(tree.at("slots")).unwrap_or_default();
    text.lines()
        .filter(|line| {
            ["build:", "fail:", "refuse:"]
                .iter()
                .any(|end| line.starts_with(end))
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn each_end_of_the_build_s_shell_leaves_its_capture_variables_unset() {
    let probed = |tree: Tree| {
        rewrite(&tree, "set -euo pipefail\n", SLOTS, 1);
        tree
    };
    let mut differing = Vec::new();
    let mut check = |row: &str, tree: &Tree, output: &Output, status: i32, end: &str| {
        let ends = ends(tree);
        if output.status.code() != Some(status) || ends != [format!("{end}:")] {
            differing.push((row.to_owned(), format!("{output:?}"), ends));
        }
    };

    let tree = probed(Tree::new(workflow_text("\n").as_bytes()));
    let output = tree.call(&["scan-weakened-tests"]);
    check("a build", &tree, &output, 7, "build");

    let (tree, _) = failing(Says::Rustc, &unparsed(HEADER));
    let tree = probed(tree);
    let output = tree.call(&["scan-weakened-tests"]);
    check("a rustc that fails", &tree, &output, 127, "fail");

    let tree = probed(built_before());
    fs::remove_file(tree.cache()).expect("the cache file is removed");
    fs::create_dir(tree.cache()).expect("the directory is made");
    let output = tree.call(&["scan-weakened-tests"]);
    check(
        "a cache path that is a directory",
        &tree,
        &output,
        127,
        "fail",
    );

    for ending in &endings() {
        let (tree, calls) = ending.tree();
        let tree = probed(tree);
        let output = tree.call(&["scan-weakened-tests"]);
        check(ending.row, &tree, &output, 127, "fail");
        assert_eq!(
            left(&tree, calls, &output).as_ref(),
            Ok(&ending.expected),
            "{}",
            ending.row
        );
    }

    type Change = fn(&mut Vec<String>);
    type Start = (
        &'static str,
        Change,
        &'static [(&'static str, &'static str)],
    );
    let starts: [Start; 2] = [
        (
            "a start with the two options in the other order",
            |words| words.swap(0, 1),
            &[],
        ),
        (
            "a start with a name outside the list",
            |_| {},
            &[("OTHER", "1")],
        ),
    ];
    for (row, change, env) in starts {
        let tree = probed(built_before());
        let mut words = vector(&tree).split_off(1);
        change(&mut words);
        let output = in_place(&tree, SHELL, &words, env);
        check(row, &tree, &output, 126, "refuse");
    }

    assert_eq!(
        differing,
        [],
        "each row writes one record at its end, and the record names no variable"
    );
}

#[test]
fn a_failed_call_with_standard_error_closed_ends_as_with_it_open() {
    for ending in &endings() {
        let (tree, calls) = ending.tree();
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "exec \"$@\" 2>&-", "sh"])
            .arg(bash())
            .arg(tree.launcher())
            .arg("scan-weakened-tests")
            .current_dir(tree.at("caller"))
            .env_clear()
            .env("PATH", tree.default_path());
        let output = finish(command, b"");
        let expected = Left {
            stderr: String::new(),
            asked: ending.expected.asked,
        };
        assert_eq!(
            ended(&tree, calls, &output, true),
            Ok(expected),
            "{}",
            ending.row
        );
    }
}

#[test]
fn the_build_s_shell_holds_each_listed_name_the_caller_exports_and_no_other() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    let startup = tree.at("startup.sh").display().to_string();
    fs::write(&startup, "").expect("the startup file is written");
    let listed = [
        ("HOME", "/x/a home"),
        ("CARGO_HOME", "/x/cargo home"),
        ("RUSTUP_HOME", "/x/rustup=home"),
        ("CARGO_BUILD_JOBS", "3"),
        ("TMPDIR", "/x/tmp"),
        ("LANG", "C"),
        ("LC_ALL", "C"),
        ("LC_COLLATE", "C"),
        ("LC_CTYPE", "C"),
        ("LC_MESSAGES", "C"),
        ("LC_MONETARY", "C"),
        ("LC_NUMERIC", "C"),
        ("LC_TIME", "C"),
        ("TERM", "a term"),
    ];
    let others = [
        ("BASH_ENV", startup.as_str()),
        ("ENV", "/dev/null"),
        ("CDPATH", "/"),
        ("GLOBIGNORE", "*"),
        ("CLICOLOR_FORCE", "1"),
        ("CARGO_TERM_COLOR", "always"),
        ("HTTPS_PROXY", "http://proxy.invalid"),
        ("CC", "caller's compiler"),
        ("USER", "caller"),
        ("KESTRIKE_CASE", "a value with spaces"),
    ];
    let caller: Vec<(&str, &str)> = listed.into_iter().chain(others).collect();
    let start = || {
        tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &caller,
            &["scan-weakened-tests"],
        )
    };
    let output = start();
    ran("each name exported", &output, 1);
    let homes = ("/x/rustup=home", "/x/cargo home");
    assert_eq!(tree.take_log(), tree.resolved(PIN, homes, 1));
    built_with(&tree, &caller, &rustc, WRAPPER);
    let mut binary: BTreeMap<String, String> = caller
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    binary.insert("PATH".to_owned(), tree.default_path());
    assert_eq!(tree.environment("binary.env"), binary);
    for program in ["rustc", "cargo"] {
        assert_eq!(entered(&tree, program), Vec::<String>::new());
    }

    let changed = "export -n TERM\ndeclare -a TMPDIR\nunset HOME\nexport CARGO_BUILD_JOBS=7\n\
                   LC_TIME=POSIX\nLC_NUMERIC=()\n";
    fs::write(&startup, changed).expect("the startup file is written");
    let output = start();
    ran("names the startup file changes", &output, 2);
    assert_eq!(tree.take_log(), tree.resolved(PIN, homes, 2));
    let kept: Vec<(&str, &str)> = listed
        .into_iter()
        .filter(|(name, _)| !["TERM", "TMPDIR", "HOME", "LC_NUMERIC"].contains(name))
        .map(|(name, value)| match name {
            "CARGO_BUILD_JOBS" => (name, "7"),
            "LC_TIME" => (name, "POSIX"),
            _ => (name, value),
        })
        .collect();
    built_with(&tree, &kept, &rustc, WRAPPER);
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scratch(prefix: &str) -> Scratch {
    let root = crate::scratch_support::scratch_root()
        .canonicalize()
        .expect("the scratch directory resolves");
    Scratch(
        kestrike_tools::temp_dir::make_temp_dir(prefix, &root)
            .expect("the scratch directory is made"),
    )
}

fn private(directory: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(directory)
        .expect("the directory is made");
}

/// `pinned` starts `launcher` with `--fresh-build` into `build` from `directory`. The launcher finds
/// the real rustup on the test process's `PATH` and builds with the pinned Cargo. `home` is the Cargo
/// home, so the configuration files of the user's own Cargo home stay out of the build, and
/// `CLICOLOR_FORCE` holds `forced` or is unset.
fn pinned(
    traced: Option<Traced>,
    launcher: &Path,
    directory: &Path,
    home: &Path,
    build: &Path,
    forced: Option<&str>,
) -> Output {
    finish(
        pinned_command(traced, launcher, directory, home, build, forced),
        b"",
    )
}

fn pinned_with_a_name_more(
    launcher: &Path,
    directory: &Path,
    home: &Path,
    build: &Path,
    forced: Option<&str>,
) -> Output {
    let startup = directory.join("held.sh");
    let name = forced.map_or("OTHER=1".to_owned(), |value| {
        format!("CLICOLOR_FORCE={value}")
    });
    let exec = format!(
        "builtin() {{ if [[ $1 == exec ]]; then command exec \"$2\" \"$3\" {name} \"${{@:4}}\"; else \
         command builtin \"$@\"; fi; }}\n"
    );
    fs::write(&startup, exec).expect("the startup file is written");
    let mut command = pinned_command(None, launcher, directory, home, build, forced);
    command.env("BASH_ENV", startup);
    finish(command, b"")
}

fn pinned_command(
    traced: Option<Traced>,
    launcher: &Path,
    directory: &Path,
    home: &Path,
    build: &Path,
    forced: Option<&str>,
) -> Command {
    let [(rustup_home, rustup_path), _] = crate::rust_lane::tool::homes();
    let mut command = Command::new(bash());
    if let Some(how) = traced {
        how.turn_on(&mut command, directory);
    }
    command
        .arg(launcher)
        .arg("--fresh-build")
        .arg(build)
        .args(["no-python", "--help"])
        .current_dir(directory)
        .env("CARGO_HOME", home)
        .env(rustup_home, &rustup_path)
        .env_remove("CLICOLOR_FORCE")
        .envs(forced.map(|value| ("CLICOLOR_FORCE", value)));
    command
}

fn unterminated() -> String {
    format!("[registry]\n{} = \"{QUOTED}-unterminated\n", "token")
}

#[test]
fn the_pinned_cargo_s_message_for_a_configuration_file_it_cannot_parse_is_withheld() {
    let scratch = scratch("launcher-cargo-");
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    let rows: [(&str, &[&str], Option<&str>); 4] = [
        ("config.toml", &["config.toml"], None),
        ("CLICOLOR_FORCE set", &["config.toml"], Some("1")),
        ("config", &["config"], None),
        (
            "config beside config.toml",
            &["config", "config.toml"],
            None,
        ),
    ];
    let mut differing = Vec::new();
    for (at, (row, files, forced)) in rows.into_iter().enumerate() {
        let home = scratch.0.join(format!("home-{at}"));
        let build = scratch.0.join(format!("build-{at}"));
        for directory in [&home, &build] {
            private(directory);
        }
        for file in files {
            fs::write(home.join(file), unterminated()).expect("the configuration file is written");
        }
        let output = pinned(None, &launcher, &scratch.0, &home, &build, forced);
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(127), "{row}: {output:?}");
        assert!(output.stdout.is_empty(), "{row}: {output:?}");
        if stderr != withheld().stderr {
            differing.push((row, stderr.to_owned()));
        }
        assert_eq!(
            fs::read_dir(&build).expect("the directory lists").count(),
            0,
            "{row}: Cargo wrote into the build directory"
        );
        let output = pinned_with_a_name_more(&launcher, &scratch.0, &home, &build, forced);
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(126), "{row}: {output:?}");
        assert!(output.stdout.is_empty(), "{row}: {output:?}");
        if stderr != format!("{REFUSED_AT}{NAMES_DIFFER}\n") {
            differing.push((row, stderr.to_owned()));
        }
        assert_eq!(
            fs::read_dir(&build).expect("the directory lists").count(),
            0,
            "{row}: Cargo wrote into the build directory"
        );
    }
    assert_eq!(
        differing,
        [],
        "each row's standard error is the two lines, and the one line where the start differs"
    );
}

#[test]
fn the_pinned_cargo_s_compile_error_prints_whole() {
    let package = Package::new(None);
    let source = format!("fn main() {{\n    let _: u32 = \"{QUOTED}\";\n}}\n");
    fs::write(package.top().join("src/main.rs"), source).expect("the source is written");
    let output = package.build();
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(127), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(
        stderr.starts_with("error[E0308]: mismatched types\n")
            && stderr.contains(&format!("let _: u32 = \"{QUOTED}\";"))
            && stderr.ends_with(&format!("{COMPILED}\n{FAILED}")),
        "{stderr}"
    );
}

/// A package named `kestrike-tools` with no dependency in `above/top`, under a copy of the launcher
/// and of the checkout's workflow file, with an empty Cargo home and an empty build directory beside
/// `above`. The launcher's copy builds the package with the pinned Cargo. The manifest's empty
/// `[workspace]` table keeps Cargo's search for a workspace inside the package.
struct Package(Scratch);

impl Package {
    /// With `script`, the package builds through a build script whose `main` holds `script`, beside
    /// the file `shape.txt` that holds the lines of Cargo's message.
    fn new(script: Option<&str>) -> Self {
        let package = Self(scratch("launcher-package-"));
        for directory in [
            "above/top/scripts",
            "above/top/.github/workflows",
            "above/top/src",
            "home",
            "build",
        ] {
            private(&package.0.0.join(directory));
        }
        let top = package.top();
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for file in ["scripts/tool.sh", ".github/workflows/agent-checks.yml"] {
            fs::copy(checkout.join(file), top.join(file)).expect("the file is copied");
        }
        let files = [
            (
                "Cargo.toml",
                "[package]\nname = \"kestrike-tools\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                 [workspace]\n"
                    .to_owned(),
            ),
            (
                "Cargo.lock",
                "version = 4\n\n[[package]]\nname = \"kestrike-tools\"\nversion = \"0.1.0\"\n"
                    .to_owned(),
            ),
            ("src/main.rs", "fn main() {}\n".to_owned()),
        ];
        for (file, text) in files {
            fs::write(top.join(file), text).expect("the file is written");
        }
        if let Some(script) = script {
            let source = format!(
                "const SHAPE: &str = include_str!(\"shape.txt\");\n\nfn main() {{\n{script}\n}}\n"
            );
            fs::write(top.join("build.rs"), source).expect("the build script is written");
            fs::write(top.join("shape.txt"), unparsed(HEADER)).expect("the lines are written");
        }
        package
    }

    fn top(&self) -> PathBuf {
        self.0.0.join("above/top")
    }

    fn build_directory(&self) -> PathBuf {
        self.0.0.join("build")
    }

    fn build(&self) -> Output {
        self.build_under(None)
    }

    fn build_under(&self, traced: Option<Traced>) -> Output {
        pinned(
            traced,
            &self.top().join("scripts/tool.sh"),
            &self.0.0,
            &self.0.0.join("home"),
            &self.build_directory(),
            None,
        )
    }
}

#[test]
fn the_pinned_cargo_s_message_for_a_configuration_file_in_or_above_the_top_level_is_withheld() {
    let rows = [
        (
            "config.toml in the top level",
            "above/top/.cargo",
            "config.toml",
        ),
        ("config in the top level", "above/top/.cargo", "config"),
        (
            "config.toml in a directory above",
            "above/.cargo",
            "config.toml",
        ),
        ("config in a directory above", "above/.cargo", "config"),
    ];
    let mut differing = Vec::new();
    for (row, directory, file) in rows {
        let package = Package::new(None);
        let directory = package.0.0.join(directory);
        private(&directory);
        fs::write(directory.join(file), unterminated()).expect("the configuration file is written");
        let output = package.build();
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(127), "{row}: {output:?}");
        assert!(output.stdout.is_empty(), "{row}: {output:?}");
        if stderr != withheld().stderr {
            differing.push((row, stderr.to_owned()));
        }
        assert_eq!(
            fs::read_dir(package.build_directory())
                .expect("the directory lists")
                .count(),
            0,
            "{row}: Cargo wrote into the build directory"
        );
    }
    assert_eq!(differing, [], "each row's standard error is the two lines");
}

const EXITED: &str = "  process didn't exit successfully\n";

/// The body of a build script whose child holds Cargo's standard error open and writes the lines of
/// `shape.txt` to it once Cargo has exited. The child waits up to 30 seconds for that exit and writes
/// only after it. The script itself exits 1 at once, so Cargo writes its message for the failed script
/// first.
const AFTER: &str = r#"    use std::process::{Command, Stdio};
    if let Some(cargo) = std::env::args().nth(1) {
        for _ in 0..3000 {
            let stat = std::fs::read_to_string(format!("/proc/{cargo}/stat")).unwrap_or_default();
            let state = stat.rsplit(')').next().unwrap_or_default().trim_start();
            if state.is_empty() || state.starts_with('Z') {
                print!("{SHAPE}");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        return;
    }
    let cargo = std::os::unix::process::parent_id();
    let log = std::fs::OpenOptions::new()
        .write(true)
        .open(format!("/proc/{cargo}/fd/2"))
        .expect("Cargo's standard error opens");
    Command::new(std::env::current_exe().expect("the script's path reads"))
        .arg(cargo.to_string())
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(Stdio::null())
        .spawn()
        .expect("the writer starts");
    std::process::exit(1);"#;

/// Cargo prints a failed build script's captured standard error and standard output indented under
/// its own `failed to run custom build command` message. That log ends in another shape than
/// Cargo's message for a configuration it cannot load, and the launcher prints it whole. On Linux a
/// third script's child writes the lines into Cargo's standard error after Cargo's own, so that log
/// ends in the shape of the message. The pinned Cargo's configuration loads there, `cargo metadata`
/// exits 0, and the launcher prints that log whole as well.
#[test]
fn a_build_script_s_lines_in_the_whole_shape_of_cargo_s_message_print_whole() {
    let shape = unparsed(HEADER);
    let indented: String = shape
        .lines()
        .map(|line| match line {
            "" => "\n".to_owned(),
            line => format!("  {line}\n"),
        })
        .collect();
    let mut rows = vec![
        (
            "the script writes the lines to standard error",
            "    eprint!(\"{SHAPE}\");\n    std::process::exit(1);",
            format!("  --- stderr\n{indented}"),
        ),
        (
            "the script writes the lines to standard output",
            "    print!(\"{SHAPE}\");\n    std::process::exit(1);",
            format!("  --- stdout\n{indented}"),
        ),
    ];
    if cfg!(target_os = "linux") {
        rows.push((
            "the script's child writes the lines after Cargo's own",
            AFTER,
            shape.clone(),
        ));
    }
    let mut differing = Vec::new();
    for (row, script, under) in rows {
        let package = Package::new(Some(script));
        let output = package.build();
        assert_eq!(output.status.code(), Some(127), "{row}: {output:?}");
        assert!(output.stdout.is_empty(), "{row}: {output:?}");
        let stderr: String = text(&output.stderr)
            .split_inclusive('\n')
            .map(|line| {
                if line.starts_with("  process didn't exit successfully: `")
                    && line.ends_with("/build-script-build` (exit status: 1)\n")
                {
                    EXITED
                } else {
                    line
                }
            })
            .collect();
        let expected = format!(
            "error: failed to run custom build command for `kestrike-tools v0.1.0 ({})`\n\nCaused \
             by:\n{EXITED}{under}{FAILED}",
            package.top().display()
        );
        if stderr != expected {
            differing.push((row, stderr));
        }
    }
    assert_eq!(differing, [], "each row's standard error is its whole log");
}

#[cfg(target_os = "linux")]
fn opens_without_permission(directory: &Path) -> bool {
    let file = directory.join("unreadable");
    fs::write(&file, "").expect("the file is written");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    File::open(&file).is_ok()
}

/// `leaves_configuration` generates statements for a build script's `main` that write `text` to
/// `.cargo/config.toml` in the package's directory.
fn leaves_configuration(text: &str) -> String {
    format!(
        "    let directory = concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/.cargo\");\n    \
         std::fs::create_dir_all(directory).expect(\"the directory is made\");\n    \
         std::fs::write(format!(\"{{directory}}/config.toml\"), {text:?})\n        \
         .expect(\"the configuration file is written\");"
    )
}

#[cfg(target_os = "linux")]
#[test]
fn a_build_script_s_lines_are_withheld_as_unconfirmed_when_the_pinned_cargo_s_metadata_fails() {
    let manifest = "concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/Cargo.toml\")";
    let broken = format!(
        "    std::fs::write({manifest}, \"[package\\n\").expect(\"the manifest is written\");"
    );
    let unreadable = format!(
        "    std::fs::set_permissions(\n        {manifest},\n        \
         <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o000),\n    )\n    \
         .expect(\"the mode is set\");"
    );
    let configured = leaves_configuration(&unterminated());
    let mut rows = vec![
        ("the script leaves a manifest that does not parse", broken),
        (
            "the script leaves a configuration file that does not parse",
            configured,
        ),
    ];
    let probe = scratch("launcher-mode-");
    if opens_without_permission(&probe.0) {
        eprintln!(
            "the unreadable manifest row needs an account without CAP_DAC_OVERRIDE; it ran no call"
        );
    } else {
        rows.push(("the script leaves a manifest Cargo cannot read", unreadable));
    }
    let mut differing = Vec::new();
    for (row, action) in rows {
        let package = Package::new(Some(&format!("{action}\n{AFTER}")));
        let output = package.build();
        assert_eq!(output.status.code(), Some(127), "{row}: {output:?}");
        assert!(output.stdout.is_empty(), "{row}: {output:?}");
        let stderr = text(&output.stderr);
        if stderr != format!("{UNCONFIRMED}{FAILED}") {
            differing.push((row, stderr.to_owned()));
        }
    }
    assert_eq!(differing, [], "each row's standard error is the two lines");
}

#[test]
fn a_traced_call_on_the_pinned_cargo_writes_no_token_of_a_configuration_file() {
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    let leaves = leaves_configuration(&unterminated().replace(QUOTED, PROBED));
    let mut differing = Vec::new();
    for how in Traced::ALL {
        let scratch = scratch("launcher-traced-");
        let home = scratch.0.join("home");
        let build = scratch.0.join("build");
        for directory in [&home, &build] {
            private(directory);
        }
        fs::write(home.join("config.toml"), unterminated())
            .expect("the configuration file is written");
        let mut rows = vec![(
            "a malformed configuration file in the Cargo home",
            scratch.0.clone(),
            pinned(Some(how), &launcher, &scratch.0, &home, &build, None),
            WITHHELD,
        )];
        let package = Package::new(Some(&format!("{leaves}\n{AFTER}")));
        if cfg!(target_os = "linux") {
            rows.push((
                "a build script's lines, and a malformed configuration file the script leaves",
                package.0.0.clone(),
                package.build_under(Some(how)),
                UNCONFIRMED,
            ));
        }
        for (row, directory, output, line) in rows {
            let printed = format!("{line}{FAILED}");
            let stderr = text(&output.stderr);
            let within = match how {
                Traced::Option | Traced::Exported => Some(printed.as_str()),
                Traced::Descriptor => None,
            };
            let mut faults = traced_otherwise(&how.trace(&directory, &output), within);
            faults.extend(tokens("standard output", text(&output.stdout)));
            faults.extend(tokens("standard error", stderr));
            if how == Traced::Descriptor && stderr != printed {
                faults.push(format!("standard error is {stderr:?}"));
            }
            if output.status.code() != Some(127) || !output.stdout.is_empty() {
                faults.push(format!(
                    "the call ended as {:?} with {} bytes of standard output",
                    output.status,
                    output.stdout.len()
                ));
            }
            if !faults.is_empty() {
                differing.push((how, row, faults));
            }
        }
    }
    assert_eq!(
        differing,
        [],
        "each row's trace ends at the start of the build's shell and holds no token"
    );
}

const TRAPS: &str = "trap 'builtin printf chld >> \"@ROOT@/trapped\"' CHLD\n\
                     trap 'builtin printf exit >> \"@ROOT@/trapped\"; exit 0' EXIT\n";

#[test]
fn a_caller_s_chld_and_exit_traps_run_at_no_end_of_a_call() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let caller = Caller {
        startup: TRAPS,
        ..QUIET
    };
    let output = caller.start(&tree);
    ran("a build under the traps", &output, 1);
    assert!(!tree.at("trapped").exists(), "a build under the traps");

    let (tree, _) = endings()[2].tree();
    let output = caller.start(&tree);
    assert_eq!(
        output.status.code(),
        Some(127),
        "a failed build: {output:?}"
    );
    assert!(
        !tree.at("trapped").exists(),
        "a failed build under the traps"
    );

    let refused = Caller {
        startup: "trap 'builtin printf chld >> \"@ROOT@/trapped\"' CHLD\n\
                  trap 'builtin printf exit >> \"@ROOT@/trapped\"; exit 0' EXIT\n\
                  builtin() { if [[ $1 == exec ]]; then command exec \"$2\" \"$3\" OTHER=1 \"${@:4}\"; \
                  else command builtin \"$@\"; fi; }\n",
        ..QUIET
    };
    let (tree, _) = endings()[2].tree();
    let output = refused.start(&tree);
    assert_eq!(
        refused_otherwise(&tree, &output, NAMES_DIFFER, "", 3),
        Vec::<String>::new(),
        "a start the proof refuses, under the traps"
    );
    assert!(!tree.at("trapped").exists(), "a refusal under the traps");

    let kept = [
        (
            "trap disabled under a DEBUG trap",
            "set -T\ntrap record DEBUG\nenable -n trap\n",
        ),
        (
            "trap disabled under an EXIT trap that exits 0",
            "trap 'builtin printf exit >> \"@ROOT@/trapped\"; exit 0' EXIT\nenable -n trap\n",
        ),
    ];
    for (row, startup) in kept {
        for tree in [endings()[2].tree().0, built_before()] {
            let caller = Caller { startup, ..QUIET };
            let output = caller.start(&tree);
            assert_eq!(
                refused_otherwise(&tree, &output, DISABLED, "", 0),
                Vec::<String>::new(),
                "{row}"
            );
            assert!(!tree.at("trapped").exists(), "{row}");
        }
    }
}

#[test]
fn a_shell_with_set_or_local_disabled_is_refused_ahead_of_rustup() {
    let rows = [
        ("set disabled", "enable -n set\n"),
        ("local disabled", "enable -n local\n"),
        ("set and local disabled", "enable -n set local\n"),
    ];
    for (row, startup) in rows {
        for tree in [endings()[2].tree().0, built_before()] {
            let caller = Caller { startup, ..QUIET };
            let output = caller.start(&tree);
            assert_eq!(
                refused_otherwise(&tree, &output, DISABLED, "", 0),
                Vec::<String>::new(),
                "{row}"
            );
        }
    }
}

#[test]
fn a_program_of_the_build_s_shell_that_does_not_start_ends_the_call_with_the_refusal() {
    let rows = [
        (
            "an env that the exec builtin cannot start",
            "builtin exec /usr/bin/env -i",
            3,
            "builtin exec '@ROOT@/unstartable' -i",
        ),
        (
            "a bash that env cannot start",
            " /bin/bash --noprofile",
            4,
            " '@ROOT@/unstartable' --noprofile",
        ),
    ];
    for (row, from, times, to) in rows {
        for tree in [endings()[2].tree().0, built_before()] {
            script(&tree.at("unstartable"), "#!/nonexistent/interpreter\n");
            rewrite(&tree, from, to, times);
            let output = tree.call(&["scan-weakened-tests"]);
            assert_eq!(
                refused_otherwise(&tree, &output, UNPROVEN, "", 3),
                Vec::<String>::new(),
                "{row}"
            );
        }
    }
}

#[test]
fn a_bash_older_than_4_4_is_refused_in_the_launcher_s_shell_and_in_the_build_s_shell() {
    for tree in [endings()[2].tree().0, built_before()] {
        rewrite(
            &tree,
            "BASH_VERSINFO[0] < 4 ||",
            "BASH_VERSINFO[0] < 99 ||",
            1,
        );
        let output = tree.call(&["scan-weakened-tests"]);
        assert_eq!(
            refused_otherwise(&tree, &output, OLD, "", 0),
            Vec::<String>::new(),
            "the launcher's own shell"
        );
        let words = vector(&tree).split_off(1);
        let output = in_place(&tree, SHELL, &words, &[]);
        assert_eq!(
            refused_otherwise(&tree, &output, OLD, "no-clean-shell", 0),
            Vec::<String>::new(),
            "the build's shell"
        );
    }
}

#[test]
fn the_binary_starts_in_the_caller_s_environment_and_the_build_in_the_listed_names() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let caller = Caller {
        startup: "export OUTSIDE=boundary\n",
        env: &[("KESTRIKE_CASE", "a value with spaces")],
        ..QUIET
    };
    let output = caller.start(&tree);
    ran("the binary boundary", &output, 1);
    let binary = tree.environment("binary.env");
    let cargo = tree.environment("cargo.env");
    for name in ["OUTSIDE", "KESTRIKE_CASE", "BASH_ENV"] {
        assert!(binary.contains_key(name), "the binary holds {name}");
        assert!(!cargo.contains_key(name), "Cargo holds no {name}");
    }
    assert_eq!(binary["OUTSIDE"], "boundary");
    let directory =
        fs::read_to_string(tree.at("binary.dir")).expect("the binary's directory reads");
    assert_eq!(directory, format!("{}\n", tree.at("caller").display()));
}
