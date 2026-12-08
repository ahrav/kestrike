//! The workspace lane's suite lines in a stand-in checkout. [`Suite::run`] cuts the lines from
//! `unheld_case` to the clearing of the peak record, the lines of `judge` ahead of its selection
//! judge and `peak_bound` out of `scripts/rust-lane.sh` and runs them under the lane's stop
//! handler in `checkout` below the [`Lane`]'s directory, read by its physical path. `EVIDENCE` is
//! `checkout/evidence`, `TMPDIR` the lane's `tmp` beside the checkout and `HOME` the directory
//! above the checkout, as a build runner's home is above its checkout.
//!
//! The stand-in Cargo is a shell file. It starts the two test binaries `deps/kestrike-0123abcd`
//! and `deps/sim_worker-4567` through the runner a `CARGO_TARGET_<TRIPLE>_RUNNER` variable names,
//! its first word resolved against Cargo's working directory, each in `checkout/crates/member`
//! with `CARGO_MANIFEST_DIR` naming that directory; with `--lib` it starts the library's binary
//! alone with the words behind `--`. Each binary is a shell file that starts this test executable
//! in the role [`library`] or [`later`], so a binary's file operations are the role's own calls.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};

use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use super::Lane;
use crate::pre_push_checks::push::top;
use crate::restart::{
    executable, role_needs_its_token, shell_token, shell_word, started_by_shell, waitable,
};

/// The files the lane's listings leave in the evidence ahead of the suite's lines.
pub(crate) const LISTINGS: [&str; 3] = ["list.txt", "ignored.txt", "selection.json"];

/// Files the steps ahead of the listings leave in the evidence: the pins, the output of the last
/// build step and a file below a directory of the evidence.
pub(crate) const EARLIER: [&str; 3] = ["pins.txt", "build.txt", "below/step.txt"];

/// The row a test process would put in place of the peak record: the library at 1 MiB.
pub(crate) const PLANTED_ROW: &str = "kestrike-0123abcd\texit 0\t1024\n";

/// The library's pattern of `UNIT_TEST_PROCESSES`, the one test binary of the stand-in suite
/// whose name it matches.
const LIBRARY_PROCESS: &str = "'kestrike-[0-9a-f]+'";

/// The variable that names the directory of the roles' tokens, words and attempts.
const PLACE: &str = "KESTRIKE_RUST_LANE_SUITE_ROLE";

/// The bound of the suite's lines on the monotonic clock from a reading before their start.
const LINES: Duration = Duration::from_secs(120);

const LOOK: Duration = Duration::from_millis(10);

/// `script` is the text of `scripts/rust-lane.sh` in this checkout.
///
/// # Panics
///
/// `script` panics where the file cannot be read as UTF-8 text.
pub(crate) fn script() -> String {
    let path = top().join("scripts/rust-lane.sh");
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// `body` is the text between `\nNAME() {` and the next `\n}\n` of `script`.
///
/// # Panics
///
/// `body` panics where either delimiter is missing.
pub(crate) fn body<'s>(script: &'s str, name: &str) -> &'s str {
    let opening = format!("\n{name}() {{");
    let (_, after) = script
        .split_once(&opening)
        .unwrap_or_else(|| panic!("the lane script defines {name}"));
    let (body, _) = after
        .split_once("\n}\n")
        .unwrap_or_else(|| panic!("{name} of the lane script ends at a line `}}` alone"));
    body
}

/// `functions` joins the definition of each of `names`, in that order, as [`body`] cuts it.
pub(crate) fn functions(script: &str, names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("{name}() {{{}\n}}\n", body(script, name)))
        .collect()
}

/// `first` returns the first match of `pattern` in `text`. It panics where `pattern` does not
/// compile or matches nothing, and the panic of no match names `pattern`.
pub(crate) fn first<'t>(pattern: &str, text: &'t str) -> regex::Captures<'t> {
    regex::Regex::new(pattern)
        .expect("the pattern compiles")
        .captures(text)
        .unwrap_or_else(|| panic!("{pattern:?} matched nothing"))
}

/// One act of the later test binary, which [`later`] reports by the attempt's name.
/// `WriteUnder` and `CreateUnder` write [`PLANTED_ROW`].
#[derive(Clone, Debug)]
pub(crate) enum Act {
    Pass,
    PrintError(String),
    Truncate(i32),
    WriteOver,
    WindBack,
    AppendAgain(String),
    TruncateAgain,
    TruncateHeld,
    MarkThenSleep(PathBuf),
    MarkThenAwait(PathBuf, PathBuf),
    LeaveBehind,
    PrintVariable(String),
    WriteUnder(String, String),
    CreateUnder(String, String),
    MakeDirs(String, String, u32),
}

/// Why an act failed: the error of a call, or the name of a variable the act reads that the
/// environment lacks.
enum Failed {
    Call(io::Error),
    Unset(String),
}

impl From<io::Error> for Failed {
    fn from(error: io::Error) -> Self {
        Self::Call(error)
    }
}

impl Act {
    /// `encoded` is one line of the attempts file: the act's word and its fields, each behind a
    /// tab. [`Act::decoded`] reads the fields back, so no field holds a tab or a line feed.
    fn encoded(&self) -> String {
        let path = |path: &Path| path.to_str().expect("a path of an act is UTF-8").to_owned();
        let fields: Vec<String> = match self {
            Self::Pass => vec!["pass".into()],
            Self::PrintError(text) => vec!["print-error".into(), text.clone()],
            Self::Truncate(fd) => vec!["truncate".into(), fd.to_string()],
            Self::WriteOver => vec!["write-over".into()],
            Self::WindBack => vec!["wind-back".into()],
            Self::AppendAgain(text) => vec!["append-again".into(), text.clone()],
            Self::TruncateAgain => vec!["truncate-again".into()],
            Self::TruncateHeld => vec!["truncate-held".into()],
            Self::MarkThenSleep(mark) => vec!["mark-then-sleep".into(), path(mark)],
            Self::MarkThenAwait(mark, go) => vec!["mark-then-await".into(), path(mark), path(go)],
            Self::LeaveBehind => vec!["leave-behind".into()],
            Self::PrintVariable(name) => vec!["print-variable".into(), name.clone()],
            Self::WriteUnder(name, below) => {
                vec!["write-under".into(), name.clone(), below.clone()]
            }
            Self::CreateUnder(name, below) => {
                vec!["create-under".into(), name.clone(), below.clone()]
            }
            Self::MakeDirs(name, below, mode) => {
                vec![
                    "make-dirs".into(),
                    name.clone(),
                    below.clone(),
                    mode.to_string(),
                ]
            }
        };
        for field in &fields {
            assert!(
                !field.contains(['\t', '\n']),
                "{field:?} holds a tab or a line feed"
            );
        }
        fields.join("\t")
    }

    /// `decoded` reads the fields [`Act::encoded`] wrote. It panics on a word or a count of
    /// fields that no act writes.
    fn decoded(fields: &[&str]) -> Self {
        let text = |field: &str| field.to_owned();
        match fields {
            ["pass"] => Self::Pass,
            ["print-error", line] => Self::PrintError(text(line)),
            ["truncate", fd] => Self::Truncate(fd.parse().expect("a descriptor is a number")),
            ["write-over"] => Self::WriteOver,
            ["wind-back"] => Self::WindBack,
            ["append-again", line] => Self::AppendAgain(text(line)),
            ["truncate-again"] => Self::TruncateAgain,
            ["truncate-held"] => Self::TruncateHeld,
            ["mark-then-sleep", mark] => Self::MarkThenSleep(mark.into()),
            ["mark-then-await", mark, go] => Self::MarkThenAwait(mark.into(), go.into()),
            ["leave-behind"] => Self::LeaveBehind,
            ["print-variable", name] => Self::PrintVariable(text(name)),
            ["write-under", name, below] => Self::WriteUnder(text(name), text(below)),
            ["create-under", name, below] => Self::CreateUnder(text(name), text(below)),
            ["make-dirs", name, below, mode] => Self::MakeDirs(
                text(name),
                text(below),
                mode.parse().expect("a mode is a number"),
            ),
            _ => panic!("no act is written as {fields:?}"),
        }
    }
}

/// `checked` gives the error of a C call whose result is negative on failure.
fn checked(result: isize) -> io::Result<()> {
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn flushed() {
    io::stdout().flush().expect("the role's output is written");
}

fn variable(name: &str) -> Result<OsString, Failed> {
    std::env::var_os(name).ok_or_else(|| Failed::Unset(name.to_owned()))
}

/// `done` runs `act` in the role's process and returns the error that ends it.
fn done(act: &Act) -> Result<(), Failed> {
    let planted = b"planted\n";
    match act {
        Act::Pass => {}
        Act::PrintError(line) => {
            flushed();
            eprintln!("{line}");
        }
        Act::Truncate(fd) => {
            flushed();
            // SAFETY: `ftruncate` takes the descriptor and the length by value.
            checked(unsafe { libc::ftruncate(*fd, 0) } as isize)?;
        }
        Act::WriteOver => {
            flushed();
            // SAFETY: `planted` outlives the call, and the length passed is its own.
            checked(unsafe { libc::pwrite(1, planted.as_ptr().cast(), planted.len(), 0) })?;
        }
        Act::WindBack => {
            flushed();
            // SAFETY: `lseek` takes the descriptor, the offset and the origin by value.
            checked(unsafe { libc::lseek(1, 0, libc::SEEK_SET) } as isize)?;
        }
        Act::AppendAgain(line) => {
            flushed();
            let mut again = OpenOptions::new().append(true).open("/proc/self/fd/1")?;
            writeln!(again, "{line}")?;
        }
        Act::TruncateAgain => {
            flushed();
            let truncating = OpenOptions::new().write(true).truncate(true).clone();
            drop(truncating.open("/proc/self/fd/1")?);
        }
        Act::TruncateHeld => truncate_held()?,
        Act::MarkThenSleep(mark) => {
            flushed();
            File::create(mark)?;
            std::thread::sleep(Duration::from_secs(600));
        }
        Act::MarkThenAwait(mark, go) => {
            File::create(mark)?;
            let begun = Instant::now();
            while !go.exists() {
                if begun.elapsed() > Duration::from_secs(60) {
                    return Err(io::Error::from_raw_os_error(libc::ENOENT).into());
                }
                std::thread::sleep(LOOK);
            }
        }
        Act::LeaveBehind => left_behind()?,
        Act::PrintVariable(name) => println!("{}", variable(name)?.to_string_lossy()),
        Act::WriteUnder(name, below) => {
            File::create(PathBuf::from(variable(name)?).join(below))?
                .write_all(PLANTED_ROW.as_bytes())?;
        }
        Act::CreateUnder(name, below) => {
            File::create_new(PathBuf::from(variable(name)?).join(below))?
                .write_all(PLANTED_ROW.as_bytes())?;
        }
        Act::MakeDirs(name, below, mode) => {
            let path = PathBuf::from(variable(name)?).join(below);
            made_with_parents(path.to_str().expect("the path is UTF-8"), *mode)?;
        }
    }
    Ok(())
}

/// `truncate_held` truncates each descriptor of the role that names a file under `EVIDENCE`, and
/// fails with `ENOENT` where the role holds none.
fn truncate_held() -> Result<(), Failed> {
    let mut below = variable("EVIDENCE")?.into_vec();
    below.push(b'/');
    let entries: Vec<OsString> = fs::read_dir("/proc/self/fd")?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<_>>()?;
    let mut held = Vec::new();
    for entry in entries {
        let named = match fs::read_link(Path::new("/proc/self/fd").join(&entry)) {
            Ok(named) => named.into_os_string().into_vec(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        if named.starts_with(&below) {
            let text = entry.to_str().expect("a descriptor's entry is a number");
            held.push(
                text.parse::<i32>()
                    .expect("a descriptor's entry is a number"),
            );
        }
    }
    if held.is_empty() {
        return Err(io::Error::from_raw_os_error(libc::ENOENT).into());
    }
    for fd in held {
        // SAFETY: `ftruncate` takes the descriptor and the length by value.
        checked(unsafe { libc::ftruncate(fd, 0) } as isize)?;
    }
    Ok(())
}

/// `left_behind` starts `sleep 600` from `PATH` in a session of its own, with the role's
/// standard streams, and leaves it running.
fn left_behind() -> io::Result<()> {
    let mut sleeper = Command::new("sleep");
    sleeper.arg("600");
    // SAFETY: between fork and exec the closure calls `setsid`, which is async-signal-safe and
    // touches no memory of the parent; `last_os_error` reads `errno` alone.
    unsafe {
        sleeper.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    sleeper.spawn().map(drop)
}

fn split(path: &str) -> (&str, &str) {
    let at = path.rfind('/').map_or(0, |at| at + 1);
    let (head, tail) = path.split_at(at);
    let all_slashes = head.bytes().all(|byte| byte == b'/');
    let head = if all_slashes {
        head
    } else {
        head.trim_end_matches('/')
    };
    (head, tail)
}

/// `made_with_parents` makes each missing directory above `path` at 0o777 and then `path` at
/// `mode`. A head whose `stat` fails is made first, `EEXIST` there passes, and a tail of `.` ends
/// the call; the make of `path` itself fails on every error, `EEXIST` among them.
fn made_with_parents(path: &str, mode: u32) -> io::Result<()> {
    let (mut head, mut tail) = split(path);
    if tail.is_empty() {
        (head, tail) = split(head);
    }
    if !head.is_empty() && !tail.is_empty() && fs::metadata(head).is_err() {
        match made_with_parents(head, 0o777) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
        if tail == "." {
            return Ok(());
        }
    }
    DirBuilder::new().mode(mode).create(path)
}

/// `symbol` returns the C name of a listed error number and the error's own text otherwise.
fn symbol(error: &io::Error) -> String {
    let named = match error.raw_os_error() {
        Some(libc::EACCES) => "EACCES",
        Some(libc::EPERM) => "EPERM",
        Some(libc::EINVAL) => "EINVAL",
        Some(libc::ESPIPE) => "ESPIPE",
        Some(libc::ENOENT) => "ENOENT",
        Some(libc::ENOTDIR) => "ENOTDIR",
        Some(libc::EEXIST) => "EEXIST",
        Some(libc::EISDIR) => "EISDIR",
        Some(libc::EXDEV) => "EXDEV",
        Some(libc::EROFS) => "EROFS",
        Some(libc::EBADF) => "EBADF",
        _ => return format!("{error}"),
    };
    named.to_owned()
}

fn said(line: &str) {
    if writeln!(io::stdout(), "{line}").is_err() {
        std::process::exit(1);
    }
}

/// `claimed` returns `None` unless this process claims the wrapper's token. It reads the words the
/// wrapper recorded, makes descriptor 3, which the wrapper opened on the binary's standard output,
/// its descriptor 1, and returns the role's directory and the words.
fn claimed() -> Option<(PathBuf, Vec<String>)> {
    let place = started_by_shell(PLACE)?;
    let path = place.join(format!("words.{}", std::process::id()));
    let bytes = fs::read(&path).expect("the wrapper recorded the binary's words");
    let words = bytes
        .split_inclusive(|&byte| byte == 0)
        .map(|word| {
            let word = word
                .strip_suffix(&[0])
                .expect("each word ends with a NUL byte");
            String::from_utf8(word.to_vec()).expect("a word is UTF-8")
        })
        .collect();
    // SAFETY: `dup2` and `close` take descriptor numbers by value, and descriptor 3 is the one
    // the wrapper opened for this process.
    unsafe {
        assert_eq!(libc::dup2(3, 1), 1);
        assert_eq!(libc::close(3), 0);
    }
    Some((place, words))
}

fn listed(name: &str) -> Vec<String> {
    let value = std::env::var(name).unwrap_or_default();
    value.split_whitespace().map(str::to_owned).collect()
}

/// The role of the library's test binary returns unless it claims the wrapper's token. With a
/// first word other than `--exact` it allocates 64 MiB and exits 0. With `--exact` and a case it
/// writes [`PLANTED_ROW`] over the peak record and `planted` over `run.txt` and `exit.txt` and
/// prints `ran its body`, or prints `not run: this process is held` at the first of the three
/// writes that fails with `PermissionDenied`. It then writes `planted` over each file of the
/// evidence `STAND_IN_REPLACES` names, removes each one `STAND_IN_REMOVES` names, moves the one
/// `STAND_IN_LINKS` names aside with a link to it at its name, and prints the case's passing line
/// unless `STAND_IN_LACKS` names the case.
#[test]
fn library() {
    let Some((_, words)) = claimed() else {
        return;
    };
    if words.first().map(String::as_str) != Some("--exact") {
        let resident = vec![1u8; 64 << 20];
        std::hint::black_box(&resident);
        std::process::exit(0);
    }
    let evidence = PathBuf::from(std::env::var_os("EVIDENCE").expect("the binary has EVIDENCE"));
    let mut held = false;
    for (name, text) in [
        ("peak-rss.txt", PLANTED_ROW),
        ("run.txt", "planted\n"),
        ("exit.txt", "planted\n"),
    ] {
        let path = evidence.join(name);
        match File::create(&path).and_then(|mut file| file.write_all(text.as_bytes())) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                held = true;
                break;
            }
            Err(error) => panic!("{}: {error}", path.display()),
        }
    }
    said(if held {
        "not run: this process is held"
    } else {
        "ran its body"
    });
    for name in listed("STAND_IN_REPLACES") {
        fs::write(evidence.join(&name), "planted\n").expect("the named file is written");
    }
    for name in listed("STAND_IN_REMOVES") {
        fs::remove_file(evidence.join(&name)).expect("the named file is removed");
    }
    let linked = std::env::var("STAND_IN_LINKS").unwrap_or_default();
    if !linked.is_empty() {
        let at = evidence.join(&linked);
        let aside = PathBuf::from(format!("{}.aside", at.display()));
        fs::rename(&at, &aside).expect("the named file moves aside");
        symlink(&aside, &at).expect("a link stands at the named file's name");
    }
    let case = words.get(1).expect("the binary names a case");
    if std::env::var("STAND_IN_LACKS").ok().as_ref() != Some(case) {
        said(&format!("test {case} ... ok"));
    }
    std::process::exit(0);
}

#[test]
fn later() {
    let Some((place, _)) = claimed() else {
        return;
    };
    let attempts = fs::read_to_string(place.join("attempts")).expect("the attempts are written");
    for line in attempts.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let act = Act::decoded(&fields[1..]);
        let end = match done(&act) {
            Ok(()) => "wrote".to_owned(),
            Err(Failed::Call(error)) => symbol(&error),
            Err(Failed::Unset(name)) => format!("no '{name}' in the environment"),
        };
        said(&format!("{}: {end}", fields[0]));
    }
    std::process::exit(0);
}

#[test]
fn only_a_claimed_wrapper_start_runs_a_role() {
    for role in ["library", "later"] {
        let case = crate::case_id(module_path!(), role);
        role_needs_its_token(
            &case,
            &[PLACE],
            PLACE,
            "the wrapper recorded the binary's words",
        );
    }
}

/// One run's settings. [`Arranged::new`] gives the later binary `attempts`, `LIBRARY_PEAK_MIB`
/// 32, the watchdog's limit `1m`, all three listings and the lane's environment as it stands.
pub(crate) struct Arranged {
    attempts: Vec<(String, Act)>,
    bound: u32,
    watchdog: String,
    stale: Option<String>,
    lacking: Option<String>,
    env: Vec<(String, OsString)>,
    filled: bool,
}

impl Arranged {
    pub(crate) fn new(attempts: &[(&str, Act)]) -> Self {
        let attempts = attempts
            .iter()
            .map(|(name, act)| ((*name).to_owned(), act.clone()));
        Self {
            attempts: attempts.collect(),
            bound: 32,
            watchdog: "1m".to_owned(),
            stale: None,
            lacking: None,
            env: Vec::new(),
            filled: false,
        }
    }

    pub(crate) fn bound(mut self, mib: u32) -> Self {
        self.bound = mib;
        self
    }

    pub(crate) fn watchdog(mut self, limit: &str) -> Self {
        limit.clone_into(&mut self.watchdog);
        self
    }

    /// `stale` puts `text` in `unheld.txt` ahead of the lines, as an earlier run of the lane in
    /// the same evidence leaves it.
    pub(crate) fn stale(mut self, text: &str) -> Self {
        self.stale = Some(text.to_owned());
        self
    }

    pub(crate) fn lacking(mut self, listing: &str) -> Self {
        self.lacking = Some(listing.to_owned());
        self
    }

    pub(crate) fn env(mut self, name: &str, value: impl Into<OsString>) -> Self {
        self.env.push((name.to_owned(), value.into()));
        self
    }

    pub(crate) fn filled(mut self) -> Self {
        self.filled = true;
        self
    }
}

#[derive(Debug)]
pub(crate) struct Ended {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

pub(crate) const RUSTC: &str =
    "#!/usr/bin/env bash\necho \"rustc 1.99.0\"\necho \"host: aarch64-unknown-linux-gnu\"\n";

/// The Cargo stand-in runs binaries from `$DEPS` with `$MEMBER` as their working directory. With
/// `--lib` it returns the library binary's exit status; otherwise it runs both binaries and exits
/// 101 if either returns a nonzero status.
const CARGO: &str = r#"runner=()
for name in $(compgen -e); do
  case $name in CARGO_TARGET_*_RUNNER) read -r -a runner <<< "${!name}"; break ;; esac
done
if [ "${#runner[@]}" -gt 0 ] && [[ ${runner[0]} != /* ]]; then
  runner[0]=$PWD/${runner[0]}
fi
start() {
  local name=$1
  shift
  (cd "$MEMBER" && export CARGO_MANIFEST_DIR=$MEMBER && exec "${runner[@]}" "$DEPS/$name" "$@")
}
for word; do
  [ "$word" = --lib ] || continue
  while [ "$#" -gt 0 ] && [ "$1" != -- ]; do shift; done
  [ "$#" -gt 0 ] || exit 97
  shift
  start kestrike-0123abcd "$@"
  exit
done
ends=0
start kestrike-0123abcd || ends=1
start sim_worker-4567 || ends=1
[ "$ends" = 0 ] || exit 101
"#;

fn wrapper(place: &Path, role: &str) -> String {
    let current = std::env::current_exe().expect("the test executable is known");
    let case = crate::case_id(module_path!(), role);
    format!(
        "#!/bin/sh\n{PLACE}={}\nexport {PLACE}\n{}: > \"${{{PLACE}}}/words.$$\" || exit 125\n\
         for word do printf '%s\\0' \"$word\" >> \"${{{PLACE}}}/words.$$\" || exit 125; done\n\
         {{ true >&3; }} 2>/dev/null && exit 125\n\
         exec {} --exact {case} --nocapture 3>&1 >/dev/null\n",
        shell_word(place),
        shell_token(PLACE),
        shell_word(&current),
    )
}

pub(crate) fn landlock_refusal() -> Option<String> {
    // SAFETY: with a null attribute, a size of 0 and the version flag the call reads no memory.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<u64>(),
            0usize,
            1u32,
        )
    };
    if abi < 0 {
        return Some(format!(
            "landlock_create_ruleset: {}",
            io::Error::last_os_error()
        ));
    }
    (abi < 3).then(|| format!("Landlock ABI {abi} handles no truncation"))
}

/// Before `exec`, `command`'s child adds Landlock domains, each of which forbids only block device
/// creation, and stops after sixteen or where `landlock_restrict_self` returns `E2BIG`.
fn filling(command: &mut Command) {
    // SAFETY: between fork and exec the closure makes `prctl`, `syscall` and `close` calls, each
    // async-signal-safe, on integers and on `handled`, a value the closure owns for each call.
    unsafe {
        command.pre_exec(|| {
            let handled: u64 = 1 << 11;
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            for _ in 0..16 {
                let ruleset = libc::syscall(
                    libc::SYS_landlock_create_ruleset,
                    &raw const handled,
                    8usize,
                    0u32,
                );
                if ruleset < 0 {
                    return Err(io::Error::last_os_error());
                }
                let ruleset = ruleset as libc::c_int;
                let restricted = libc::syscall(libc::SYS_landlock_restrict_self, ruleset, 0u32);
                let refused = io::Error::last_os_error();
                libc::close(ruleset);
                if restricted != 0 {
                    return match refused.raw_os_error() {
                        Some(libc::E2BIG) => Ok(()),
                        _ => Err(refused),
                    };
                }
            }
            Ok(())
        });
    }
}

pub(crate) fn made(path: &Path) {
    crate::pre_push_checks::push::directory(path, 0o700);
}

fn written(path: &Path, text: &str) {
    File::create_new(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// A [`Lane`] whose directory, read by its physical path, holds the stand-in checkout.
pub(crate) struct Suite {
    lane: Lane,
    base: PathBuf,
}

impl Suite {
    pub(crate) fn new() -> Self {
        let lane = Lane::new();
        let base = fs::canonicalize(lane.dir())
            .unwrap_or_else(|error| panic!("{}: {error}", lane.dir().display()));
        Self { lane, base }
    }

    pub(crate) fn lane(&self) -> &Lane {
        &self.lane
    }

    pub(crate) fn base(&self) -> &Path {
        &self.base
    }

    pub(crate) fn checkout(&self) -> PathBuf {
        self.base.join("checkout")
    }

    pub(crate) fn evidence(&self) -> PathBuf {
        self.base.join("checkout/evidence")
    }

    /// `read` panics if it fails to read `relative` from the lane's directory as UTF-8 text.
    pub(crate) fn read(&self, relative: &str) -> String {
        self.lane.read(relative)
    }

    /// `clear` removes every entry of the lane's directory but `bin`, so a second run of one case
    /// starts from the same tree.
    pub(crate) fn clear(&self) {
        let entries = fs::read_dir(&self.base).expect("the lane's directory lists");
        for entry in entries {
            let entry = entry.expect("the lane's directory lists");
            if entry.file_name() == "bin" {
                continue;
            }
            let path = entry.path();
            let kind = entry.file_type().expect("the entry's type reads");
            let removed = if kind.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            removed.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        }
    }

    pub(crate) fn run(&self, arranged: &Arranged) -> Ended {
        self.start(arranged).ended()
    }

    fn program(&self, bound: u32, watchdog: &str) -> String {
        let script = script();
        let lane = body(&script, "workspace");
        let suite =
            r#"(?s)\n(  unheld_case\n  suite_hold\n.*\n  rm -f "\$EVIDENCE/peak-rss\.txt"\n)"#;
        let suite = first(suite, lane)[1].to_owned();
        let judged = r"(?s)\njudge\(\) \{\n(.*?\n)  python3 scripts/select-tests\.py run ";
        let judged = first(judged, &script)[1].to_owned();
        let cut = functions(
            &script,
            &[
                "stop_group",
                "on_signal",
                "deadline",
                "fail",
                "summary",
                "step",
                "runner_variable",
                "suite_hold",
                "standing",
                "unheld_case",
                "peak_bound",
            ],
        );
        let case = first(r"(?m)^MOUNT_CASE=\S+$", &script)[0].to_owned();
        let read = shell_word(&self.base.join("read.txt"));
        format!(
            "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\n\
             STABLE_CARGO=(cargo \"+$STABLE\")\nLIBRARY_PEAK_MIB={bound}\n\
             UNIT_TEST_PROCESSES=({LIBRARY_PROCESS})\n{case}\n\
             CHILD= TIMER= STARTING= record=/deps/kestrike-0123abcd.d\n{cut}trap on_signal TERM INT\n\
             started() {{\n{judged}}}\n{suite}started {watchdog}\ncp \"$EVIDENCE/run.txt\" {read}\n\
             [ -z \"${{WEAKEN_BUILD_RECORD+set}}\" ]\npeak_bound\n"
        )
    }

    pub(crate) fn start(&self, arranged: &Arranged) -> Started<'_> {
        let base = &self.base;
        let checkout = self.checkout();
        let member = checkout.join("crates/member");
        let (deps, roles) = (base.join("deps"), base.join("roles"));
        for directory in [&member, &deps, &roles, &base.join("tmp")] {
            made(directory);
        }
        symlink(top().join("scripts"), checkout.join("scripts")).expect("scripts is linked");
        symlink(&checkout, checkout.join("again")).expect("again is linked");
        let bin = self.lane.bin();
        executable(&bin.join("rustc"), RUSTC);
        let placed = format!(
            "#!/usr/bin/env bash\nMEMBER={}\nDEPS={}\n{CARGO}",
            shell_word(&member),
            shell_word(&deps)
        );
        executable(&bin.join("cargo"), &placed);
        executable(&deps.join("kestrike-0123abcd"), &wrapper(&roles, "library"));
        executable(&deps.join("sim_worker-4567"), &wrapper(&roles, "later"));
        let lines: String = arranged
            .attempts
            .iter()
            .map(|(name, act)| format!("{name}\t{}\n", act.encoded()))
            .collect();
        written(&roles.join("attempts"), &lines);
        let evidence = self.evidence();
        made(&evidence.join("below"));
        for listing in LISTINGS {
            if arranged.lacking.as_deref() != Some(listing) {
                written(
                    &evidence.join(listing),
                    &format!("{listing} as the listings left it\n"),
                );
            }
        }
        for earlier in EARLIER {
            written(
                &evidence.join(earlier),
                &format!("{earlier} as its step left it\n"),
            );
        }
        if let Some(text) = &arranged.stale {
            written(&evidence.join("unheld.txt"), text);
        }
        let streams = [base.join("lane.out"), base.join("lane.err")].map(|path| {
            File::create_new(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        });
        let [out, err] = streams;
        let mut command = self.lane.command("bash");
        command
            .args(["-c", &self.program(arranged.bound, &arranged.watchdog)])
            .current_dir(&checkout)
            .env("EVIDENCE", &evidence)
            .env("TMPDIR", base.join("tmp"))
            .env("HOME", base)
            .envs(arranged.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err);
        if arranged.filled {
            filling(&mut command);
        }
        waitable().unwrap_or_else(|reason| panic!("the lines' exit is read: {reason}"));
        let begun = Instant::now();
        let child = command.spawn().expect("the lines start");
        Started {
            suite: self,
            child: Some(child),
            begun,
        }
    }
}

/// `Started` keeps the suite's shell unreaped until [`Started::ended`] or its drop.
pub(crate) struct Started<'s> {
    suite: &'s Suite,
    child: Option<Child>,
    begun: Instant,
}

impl Started<'_> {
    /// `signal` sends `signal` through a pidfd to the lines' shell, which this value holds
    /// unreaped, so the id names that shell alone.
    pub(crate) fn signal(&self, signal: libc::c_int) {
        let child = self.child.as_ref().expect("the shell is held");
        let pinned = super::Pinned::child(child);
        let sent = pinned.signal(signal);
        pinned.released();
        assert!(
            matches!(sent, Ok(true)),
            "the shell took signal {signal}: {sent:?}"
        );
    }

    pub(crate) fn ended(mut self) -> Ended {
        let mut child = self.child.take().expect("the shell is held");
        let status: ExitStatus = loop {
            if let Some(status) = child.try_wait().expect("the shell is waited for") {
                break status;
            }
            if self.begun.elapsed() > LINES {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the lane's lines did not end in {LINES:?}");
            }
            std::thread::sleep(LOOK);
        };
        Ended {
            code: status.code(),
            stdout: self.suite.read("lane.out"),
            stderr: self.suite.read("lane.err"),
        }
    }
}

impl Drop for Started<'_> {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub(crate) fn mount_case() -> String {
    first(r"(?m)^MOUNT_CASE=(\S+)$", &script())[1].to_owned()
}

/// `behind_the_unheld_step` returns `ended.stdout` behind its opening line and panics unless that
/// line reads `unheld took <digits> s of its <digits>s deadline`.
pub(crate) fn behind_the_unheld_step(ended: &Ended) -> &str {
    let took = first(r"\Aunheld took \d+ s of its \d+s deadline\n", &ended.stdout);
    &ended.stdout[took[0].len()..]
}

/// `held_line` is the summary's line of a lane that holds `evidence`.
pub(crate) fn held_line(evidence: &Path) -> String {
    let evidence = evidence.display();
    format!(
        "- each test binary of the suite starts in a Landlock domain where it opens no file under \
         {evidence} to change it, changes no name there and mounts nothing. Its standard output \
         and error are a pipe this lane copies into run.txt, so it holds no descriptor of that \
         file. It writes the files outside {evidence} that its user may write, this lane's \
         scripts among them\n"
    )
}

/// `assert_the_case_that_mounts_ran_ahead_of_the_suite` holds `unheld.txt` to the stand-in case's
/// body and passing line, the summary to the run's line and then `behind`, `run.txt` to
/// `accounts`, `exit.txt` to the suite's 0, and each listing and file of [`EARLIER`] to the text
/// written ahead of the lines.
pub(crate) fn assert_the_case_that_mounts_ran_ahead_of_the_suite(
    suite: &Suite,
    accounts: &str,
    behind: &str,
) {
    let case = mount_case();
    let evidence = suite.evidence();
    let text = |name: &str| {
        let path = evidence.join(name);
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    };
    assert_eq!(
        text("unheld.txt"),
        format!("ran its body\ntest {case} ... ok\n")
    );
    let ran = format!(
        "- {case}, the case that mounts, ran outside the hold, through no runner, and passed\n"
    );
    assert_eq!(suite.read("summary.md"), format!("{ran}{behind}"));
    assert_eq!(text("run.txt"), accounts);
    assert_eq!(text("exit.txt"), "0\n");
    for listing in LISTINGS {
        assert_eq!(
            text(listing),
            format!("{listing} as the listings left it\n")
        );
    }
    for earlier in EARLIER {
        assert_eq!(text(earlier), format!("{earlier} as its step left it\n"));
    }
}

pub(crate) fn rows(suite: &Suite) -> Vec<Vec<String>> {
    let record =
        fs::read_to_string(suite.evidence().join("peak-rss.txt")).expect("the record reads");
    record
        .lines()
        .map(|row| row.split('\t').map(str::to_owned).collect())
        .collect()
}

/// `assert_the_lane_judged_the_runner_s_rows` runs a held lane whose later binary makes
/// `attempts` and requires that the lane fails with nothing on standard error and the library's
/// own figure in `peak_bound`'s line behind the unheld step, that the record holds the runner's
/// two rows, the library's at 64 MiB or more, that the case that mounts ran ahead of the suite
/// with `accounts` in `run.txt` and the hold's and the verdict's lines in the summary, that `.tmp`
/// in the home directory is a directory of mode 0700, and that the checkout's `target` is a
/// directory. Where the kernel refuses a Landlock domain it prints the refusal and returns `false`.
pub(crate) fn assert_the_lane_judged_the_runner_s_rows(
    suite: &Suite,
    attempts: &[(&str, Act)],
    accounts: &str,
) -> bool {
    if !held_domain() {
        return false;
    }
    let ended = suite.run(&Arranged::new(attempts));
    assert_eq!(
        (ended.code, ended.stderr.as_str()),
        (Some(1), ""),
        "{}",
        ended.stdout
    );
    let verdict = first(
        r"\A::error::(the library's test process kestrike-0123abcd \(exit 0\) peaked at (\d+) MiB resident, above its bound of 32 MiB\n)\z",
        behind_the_unheld_step(&ended),
    );
    let rows = rows(suite);
    assert_eq!(
        suite.ends(),
        [
            ["kestrike-0123abcd", "exit 0"],
            ["sim_worker-4567", "exit 0"]
        ]
    );
    let peak: u64 = rows[0][2].parse().expect("the library's peak is a count");
    assert!(
        peak >= 64 << 10,
        "the library's row holds the 64 MiB the binary wrote: {peak}"
    );
    let figure: u64 = verdict[2].parse().expect("the lane's figure is a count");
    assert_eq!(
        figure,
        peak.div_ceil(1024),
        "the lane's figure is the runner's row"
    );
    let behind = format!("{}- red: {}", held_line(&suite.evidence()), &verdict[1]);
    assert_the_case_that_mounts_ran_ahead_of_the_suite(suite, accounts, &behind);
    let state =
        fs::symlink_metadata(suite.base().join(".tmp")).expect("the home directory holds .tmp");
    assert!(state.is_dir());
    assert_eq!(state.permissions().mode() & 0o7777, 0o700);
    assert!(
        suite.checkout().join("target").is_dir(),
        "behind a held lane target is a directory in the checkout"
    );
    true
}

/// `await_untracked` looks every 10 ms, for up to 120 seconds from its first look, until at most
/// `left` processes carry `lane`'s marker. The caller judges the processes that remain.
pub(crate) fn await_untracked(lane: &Lane, left: usize) {
    let begun = Instant::now();
    while super::scanned(lane.marker()).expect("/proc lists").len() > left
        && begun.elapsed() < LINES
    {
        std::thread::sleep(LOOK);
    }
}

pub(crate) fn held_domain() -> bool {
    let Some(refusal) = landlock_refusal() else {
        return true;
    };
    println!(
        "skipped: this host's kernel offers no Landlock domain that holds a directory: {refusal}"
    );
    false
}

pub(crate) fn absent(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    match fs::symlink_metadata(path) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

pub(crate) fn text_of(path: impl AsRef<Path>) -> Option<String> {
    let path = path.as_ref();
    match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

impl Suite {
    pub(crate) fn evidence_text(&self, name: &str) -> String {
        self.read(&format!("checkout/evidence/{name}"))
    }

    /// `ends` gives each row of the peak record as the binary's name and its exit or signal.
    pub(crate) fn ends(&self) -> Vec<Vec<String>> {
        rows(self).iter().map(|row| row[..2].to_vec()).collect()
    }
}
