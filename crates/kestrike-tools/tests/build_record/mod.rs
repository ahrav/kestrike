#![cfg(target_os = "linux")]
//! The cases of the tool `build-record` over a scratch repository and a stand-in `cargo`. Each
//! case but the last starts the built binary for a repository that fixed names, dates and content
//! determine, at one commit where the case makes no other, with an environment of its own: a
//! `PATH` whose first directory
//! holds the stand-in, and a home that holds no file. The last case starts no writer: it holds
//! the names of the fixture's outputs to the binary targets that Cargo lists. The stand-in lays
//! the programs of the fixture `crates/kestrike/tests/support/build_record/`, small scripts: six
//! answer the two words the writer starts an output with, and the owner's refuses every command
//! line, so no case builds a program or starts a real owner. The fixture's directory holds the
//! record, the rows and `programs.rs`, the scripts' text in Rust source: each case writes the
//! seven scripts from that text into its own state directory and copies the rows beside them.
//! The fixture's `record` is written by hand: its digests are what `sha256sum` prints for the
//! written scripts, and the whole run is held to it byte for byte.

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::json::{self, Value};

use crate::git_support::{git_under, unmaintained};
use crate::launcher::{Pin, pin_rows};
use crate::paths::tests::Scratch;
use crate::plant_runner::roots::pinned_cargo;
use crate::restart::bounded;
use crate::scratch_support::scratch_root;
use crate::stand_in::executable_private;

#[path = "../../../kestrike/tests/support/build_record/programs.rs"]
mod programs;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The bound of the pinned Cargo's listing of the packages, on the monotonic clock from a reading
/// before its start. The listing reads the checkout's manifests offline and builds nothing, so
/// a cold Cargo on a loaded runner ends well inside it, and a Cargo that never returns fails its
/// case there.
const LISTING: Duration = Duration::from_secs(60);

/// The outputs of a build, in the order of their names.
const NAMES: [&str; 7] = [
    "kestrike-bind",
    "kestrike-client",
    "kestrike-inspect",
    "kestrike-owner",
    "kestrike-reconciler",
    "kestrike-record",
    "kestrike-soak",
];

/// The commit of the scratch repository, which each program of the fixture but the owner's
/// states for `--version` and the fixture's record names as its source revision. The owner's
/// program refuses every command line and states no revision.
const COMMIT: &str = "c740a83d1f4e1feaced5b91bd93fbac0d80d970d";

/// The stand-in for Cargo. It notes the words of each start, the toolchain that rustup would take
/// from its environment and the revision that each build is given, runs the case's one step
/// `reading` at the configuration read and answers that read with the state's `config`, or with an
/// empty table where the case lays none. For a build it
/// ends 101 where the revision is another text than the state's `revision`, or the build
/// directory is another than the target
/// directory; else it lays the programs that `--bin` names as the case's state directory holds
/// them, with the rows beside them, runs the case's one step
/// `during`, and prints a library's artifact message and one for each named program.
const CARGO: &str = r#"#!/bin/bash
state=${0%/*}/../state
printf '%s\n' "$*" >> "$state/words"
printf '%s\n' "${RUSTUP_TOOLCHAIN-none}" >> "$state/toolchains"
if [ "$1" = -Zunstable-options ]; then
    if [ -e "$state/reading" ]; then
        mv "$state/reading" "$state/read"
        . "$state/read"
    fi
    if [ -e "$state/config" ]; then
        cat "$state/config"
    else
        printf '{}\n'
    fi
    exit 0
fi
names=() directory=
while [ "$#" -gt 0 ]; do
    case $1 in
    --bin) names+=("$2"); shift ;;
    --target-dir) directory=$2; shift ;;
    esac
    shift
done
printf '%s\n' "${KESTRIKE_SOURCE_REVISION-none}" >> "$state/revisions"
[ "${KESTRIKE_SOURCE_REVISION-}" = "$(< "$state/revision")" ] || exit 101
[ -n "$directory" ] && [ "${CARGO_BUILD_BUILD_DIR-}" = "$directory" ] || exit 101
mkdir -p "$directory/release"
cp "$state"/programs/rows* "$directory/release/"
if [ -e "$state/during" ]; then
    mv "$state/during" "$state/ran"
    . "$state/ran"
fi
said() { [ "$(cat "$state/$1" 2> /dev/null)" = "$2" ]; }
message() {
    printf '{"reason":"compiler-artifact","target":{"kind":["%s"],"name":"%s"},' "$1" "$2"
    printf '"profile":{"test":false},"filenames":["%s"],"executable":%s,"fresh":%s}\n' "$3" "$4" "$5"
}
message lib kestrike "$directory/release/libkestrike.rlib" null false
for name in "${names[@]}"; do
    laid=$directory/release/$name
    if [ -d "$state/programs/$name" ]; then
        mkdir "$laid"
    elif [ -e "$state/programs/$name" ]; then
        cp "$state/programs/$name" "$laid"
    fi
    fresh=false
    ! said fresh "$name" || fresh=true
    ! said outside "$name" || laid=$state/programs/$name
    message bin "$name" "$laid" "\"$laid\"" "$fresh"
    ! said twice "$name" || message bin "$name" "$laid" "\"$laid\"" "$fresh"
done
printf '{"reason":"build-finished","success":true}\n'
"#;

/// The pin of the case's checkout: a workflow file with the one line that names a toolchain.
const WORKFLOW: &str = "env:\n  STABLE: \"1.99.0\"\n";

/// The workflow file's place in the repository and in the case's directory.
const WORKFLOW_PATH: &str = ".github/workflows/agent-checks.yml";
const PINS: &str = "top/.github/workflows/agent-checks.yml";

/// What the stand-in of a failed build prints, on standard error and on standard output.
const OWN: &str = "cargo s own sentence ";
const MESSAGE: &str = r#"{"reason":"compiler-message","message":{"rendered":"the cause"}}"#;

/// A step of the stand-in that prints [`MESSAGE`] with a line feed and then [`OWN`], and ends the
/// build with an error.
const FAILS: &str = r#"printf '%s\n' '{"reason":"compiler-message","message":{"rendered":"the cause"}}'
printf 'cargo s own sentence ' >&2
exit 101
"#;

/// The sentence of a failed build of `package`, up to the words on what Cargo said.
fn ended(package: &str) -> String {
    format!(
        "the build of {package} failed: cargo build ended with exit status: 101, and what Cargo \
         said is"
    )
}

/// The fixture's directory in the checkout.
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike/tests/support/build_record")
}

/// The SHA-256 of the file at `path` as `/usr/bin/sha256sum` prints it, which no code of the
/// tool computes.
fn sha256sum(path: &Path) -> String {
    let summed = Command::new("/usr/bin/sha256sum").arg(path).output();
    let summed = summed.expect("sha256sum starts");
    assert!(summed.status.success(), "sha256sum {path:?}: {summed:?}");
    let printed = String::from_utf8(summed.stdout).expect("sha256sum prints UTF-8");
    let (digest, _) = printed.split_once(' ').expect("a digest and a path");
    digest.to_owned()
}

/// What one run of the tool left: its exit status and its two streams.
type Said = (Option<i32>, String, String);

/// A run that refused the checkout or an output: status 1 with `lines` on standard output, each
/// ended by a line feed, and nothing on standard error.
fn refused(lines: &[&str]) -> Said {
    (Some(1), lines.join("\n") + "\n", String::new())
}

/// A run that ended 2 with the one sentence `line` behind the tool's name on standard error.
fn fault(line: &str) -> Said {
    (Some(2), String::new(), format!("build-record: {line}\n"))
}

/// One case's scratch directory, removed with the value. It holds the repository `top`, the
/// stand-in's directory `bin` and its `state`, an empty `home`, and the path `built` for the
/// build's directory, at which nothing stands.
struct Case(Scratch);

impl Case {
    /// A case whose repository holds its two files, the source and the workflow that pins the
    /// toolchain, and no commit.
    fn uncommitted(label: &str) -> Self {
        let scratch = Scratch::within(scratch_root(), &format!("build-record-{label}"));
        let case = Self(scratch);
        for name in ["top", "bin", "state", "state/programs", "home"] {
            fs::create_dir(case.path(name)).expect("a directory of the case is made");
        }
        fs::create_dir_all(case.path("top/.github/workflows")).expect("the directories are made");
        case.write(PINS, WORKFLOW);
        for name in NAMES {
            let laid = case.path(&format!("state/programs/{name}"));
            executable_private(&laid, &programs::text(name));
        }
        let rows = case.path("state/programs/rows");
        fs::copy(fixture().join("rows"), rows).expect("the fixture's rows are copied");
        executable_private(&case.path("bin/cargo"), CARGO);
        case.write("state/revision", COMMIT);
        case.write("top/source", "the source of a build\n");
        case.git(&["init", "-q", "--template="]);
        case.git(&["add", "source", ".github"]);
        case
    }

    /// A case whose repository stands at its one commit, [`COMMIT`].
    fn new(label: &str) -> Self {
        let case = Self::uncommitted(label);
        case.git(&["commit", "-q", "-m", "the source of a build"]);
        case
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.0.join(name)
    }

    fn text(&self, name: &str) -> String {
        let path = self.path(name).into_os_string();
        path.into_string().expect("the scratch path is UTF-8")
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path(name), text).expect("a file of the case is written");
    }

    /// The full name of the repository's commit.
    fn head(&self) -> String {
        let named = self.git(&["rev-parse", "--verify", "HEAD"]);
        named.trim_end().to_owned()
    }

    /// Commits `workflow` behind [`COMMIT`] as the file that pins the toolchain. The stand-in then
    /// takes that commit alone as a build's revision, and lays programs that state it.
    fn repinned(&self, workflow: &str) -> String {
        self.write(PINS, workflow);
        self.git(&["commit", "-q", "-a", "-m", "another pin"]);
        let head = self.head();
        self.write("state/revision", &head);
        for name in NAMES.into_iter().filter(|name| *name != "kestrike-owner") {
            self.rewrite(name, COMMIT, &head);
        }
        head
    }

    /// The environment of the tool and of the case's Git: the stand-in's directory ahead of the
    /// host's `PATH`, and the empty home.
    fn environment(&self) -> [(&'static str, OsString); 2] {
        let mut path = self.path("bin").into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").expect("the test process has a PATH"));
        [("PATH", path), ("HOME", self.path("home").into_os_string())]
    }

    /// What Git prints for `words` in the repository, under the names and the dates that
    /// determine the commit and with no configuration of the host.
    fn git(&self, words: &[&str]) -> String {
        let environment = self.environment();
        let mut git = Command::new(git_under(&environment));
        unmaintained(&mut git).arg("-C").arg(self.path("top"));
        git.args(words).env_clear().envs(environment).envs([
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_AUTHOR_NAME", "A Builder"),
            ("GIT_AUTHOR_EMAIL", "builder@example.invalid"),
            ("GIT_AUTHOR_DATE", "@1767225600 +0000"),
            ("GIT_COMMITTER_NAME", "A Builder"),
            ("GIT_COMMITTER_EMAIL", "builder@example.invalid"),
            ("GIT_COMMITTER_DATE", "@1767225600 +0000"),
        ]);
        let output = git.output().expect("git starts");
        assert!(output.status.success(), "git {words:?}: {output:?}");
        String::from_utf8(output.stdout).expect("git prints UTF-8")
    }

    /// The tool's run for the repository with `words` behind its name, under the case's
    /// environment and `set`, with no standard input.
    fn said(&self, words: &[&str], set: &[(&str, &str)]) -> Said {
        self.ended(Command::new(BINARY), words, set)
    }

    /// What `tool`, a command that starts the tool with the words behind its own, leaves for
    /// `words`.
    fn ended(&self, mut tool: Command, words: &[&str], set: &[(&str, &str)]) -> Said {
        tool.arg(self.path("top")).arg("build-record").args(words);
        tool.env_clear().envs(self.environment());
        tool.envs(set.iter().copied()).stdin(Stdio::null());
        let done = tool.output().expect("the tool starts");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (done.status.code(), text(&done.stdout), text(&done.stderr))
    }

    /// The run of [`Case::written`] under a file size limit of four blocks of the shell's
    /// `ulimit -f`, 2,048 bytes or 4,096.
    fn limited(&self) -> Said {
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", "ulimit -f 4 && exec \"$@\"", "sh", BINARY]);
        self.ended(shell, &["write", "--directory", &self.text("built")], &[])
    }

    /// The run of `write --directory` with the path `built`.
    fn written(&self) -> Said {
        self.said(&["write", "--directory", &self.text("built")], &[])
    }

    /// The program `name` of the state directory with its one `from` replaced by `to`.
    fn rewrite(&self, name: &str, from: &str, to: &str) {
        let path = format!("state/programs/{name}");
        let text = fs::read_to_string(self.path(&path)).expect("the program reads");
        let stands = text.matches(from).count();
        assert_eq!(stands, 1, "premise: {from:?} stands once in {name}");
        self.write(&path, &text.replacen(from, to, 1));
    }

    /// The lines that the stand-in noted in the file `name` of the state directory, one for each of
    /// its starts, and none where no such file stands, since it never started. A file that does not
    /// read shows neither.
    fn noted(&self, name: &str) -> Option<Vec<String>> {
        match fs::read_to_string(self.path(&format!("state/{name}"))) {
            Ok(noted) => Some(noted.split_terminator('\n').map(str::to_owned).collect()),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => panic!("the stand-in's {name} does not read: {error}"),
        }
    }

    /// The words of each start of the stand-in.
    fn words(&self) -> Option<Vec<String>> {
        self.noted("words")
    }

    /// The record's bytes, and none where no entry stands at its path. A record that does not read
    /// shows neither.
    fn record(&self) -> Option<Vec<u8>> {
        match fs::read(self.path("built/build-record")) {
            Ok(record) => Some(record),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => panic!("the record does not read: {error}"),
        }
    }
}

/// The one line of standard output for an output whose answer to `format-set` is no set under
/// the digest that the tool computed over the output's file.
fn no_set(name: &str) -> String {
    format!(
        "refused: the output {name} prints no format set at status 0 under the SHA-256 of its \
         file"
    )
}

/// The names of the entries of the directory `path`, in their order.
fn listed(path: &Path) -> Vec<OsString> {
    let entries = fs::read_dir(path).expect("the directory lists");
    let mut names: Vec<OsString> = entries
        .map(|entry| entry.expect("an entry reads").file_name())
        .collect();
    names.sort_unstable();
    names
}

/// The whole run writes the fixture's record byte for byte, as a new file in a directory of
/// mode 0700 that it made, and prints the record's SHA-256 and its path. The directory's mode
/// is compared under the mask 0o777, since a parent directory can hand its group down to a
/// directory made in it. The directory lists the record and the stand-in's `release` alone: a
/// writer that left the name under which it wrote the text would list a third entry. The
/// stand-in ends 101
/// for a build that is not given the repository's commit as its revision or the directory as
/// its build directory, so a writer that gave a build no revision would end 2 here. The words
/// the stand-in noted are the configuration read and one build for each package, each program
/// by `--bin` and no feature word. The premises hold the fixture to the case: the repository's
/// commit is the one the programs state, and each digest of the record written by hand is what
/// `sha256sum` prints for the program of that name as the case wrote it.
#[test]
fn a_whole_run_writes_the_fixture_s_record_byte_for_byte_and_prints_its_digest_and_path() {
    let case = Case::new("whole");
    let head = case.git(&["rev-parse", "--verify", "HEAD"]);
    assert_eq!(head, format!("{COMMIT}\n"), "premise: the fixture's commit");
    let record = fixture().join("record");
    let expected = fs::read_to_string(&record).expect("the fixture's record reads");
    for name in NAMES {
        let digest = sha256sum(&case.path(&format!("state/programs/{name}")));
        let line = format!("output={name} executable-sha256={digest} ");
        assert!(
            expected.contains(&line),
            "premise: the fixture holds {line}"
        );
    }
    let built = case.text("built");
    let line = format!(
        "build-record-sha256={} path={built}/build-record\n",
        sha256sum(&record)
    );
    assert_eq!(case.written(), (Some(0), line, String::new()));
    assert_eq!(case.record(), Some(expected.into_bytes()));
    let made = fs::metadata(case.path("built")).expect("the build's directory stands");
    assert_eq!(made.permissions().mode() & 0o777, 0o700);
    assert_eq!(listed(&case.path("built")), ["build-record", "release"]);
    let build = "build --locked --release --message-format=json";
    let kernel = "--bin kestrike-bind --bin kestrike-client --bin kestrike-inspect --bin \
                  kestrike-record --bin kestrike-soak";
    let words = [
        "-Zunstable-options config get --format json".to_owned(),
        format!("{build} -p kestrike {kernel} --target-dir {built}"),
        format!("{build} -p kestrike-aws --bin kestrike-owner --target-dir {built}"),
        format!("{build} -p kestrike-reconciler --bin kestrike-reconciler --target-dir {built}"),
    ];
    assert_eq!(case.words(), Some(words.to_vec()));
}

/// Each start of Cargo, the configuration read and the three builds, is under the toolchain that
/// the recorded commit's workflow pins, where the caller names none and where the caller names
/// that one. A writer that left the choice to rustup would build a release with the host's default
/// toolchain, and the stand-in would note `none`. In the last two runs the file on the disk holds
/// another pin than the commit, and each read of the checkout passes, since the index marks the
/// file assume-unchanged: a file that changes and is put back between two reads looks the
/// same to them. A writer that read the disk would build the commit with a toolchain that the
/// commit does not pin, and one that held the caller's choice to the disk's pin would refuse the
/// commit's own.
///
/// A caller that names another toolchain is refused at exit 2 ahead of any start of Cargo, also
/// where the disk pins the one that he names, and so
/// is a commit whose workflow pins none or two, one that lacks the file while the disk holds it,
/// and one that holds a link to a file with a pin in its place: a writer that overrode the
/// caller's choice in silence, built with no pin or followed the disk would start the stand-in.
#[test]
fn each_build_of_a_release_starts_under_the_toolchain_that_the_checkout_pins() {
    for (pin, disk, given) in [
        ("1.99.0", "1.99.0", None),
        ("1.99.0", "1.99.0", Some("1.99.0")),
        ("1.97.2", "1.97.2", None),
        ("1.99.0", "1.97.2", None),
        ("1.99.0", "1.97.2", Some("1.99.0")),
    ] {
        let case = Case::new("toolchain");
        if pin != "1.99.0" {
            case.repinned(&WORKFLOW.replace("1.99.0", pin));
        }
        case.git(&["update-index", "--assume-unchanged", WORKFLOW_PATH]);
        case.write(PINS, &WORKFLOW.replace("1.99.0", disk));
        let set = given.map(|given| ("RUSTUP_TOOLCHAIN", given));
        let words = ["write", "--directory", &case.text("built")];
        let (status, _, err) = case.said(&words, set.as_slice());
        assert_eq!(
            (status, err.as_str()),
            (Some(0), ""),
            "{pin} {disk} {given:?}"
        );
        let under = case.noted("toolchains");
        assert_eq!(
            under,
            Some(vec![pin.to_owned(); 4]),
            "{pin} {disk} {given:?}"
        );
    }
    let single = "the workflow .github/workflows/agent-checks.yml pins no single STABLE toolchain";
    let other = "the environment sets RUSTUP_TOOLCHAIN to another toolchain than the commit's file \
                 .github/workflows/agent-checks.yml pins";
    let lacks = "the commit HEAD holds no file .github/workflows/agent-checks.yml";
    let stable = Some(("RUSTUP_TOOLCHAIN", "stable"));
    let disk = Some(("RUSTUP_TOOLCHAIN", "1.97.2"));
    for (label, set, line) in [
        ("other", stable, other),
        ("disk", disk, other),
        ("unpinned", None, single),
        ("twice", None, single),
        ("absent", None, lacks),
        ("link", None, lacks),
    ] {
        let case = Case::new(label);
        match label {
            "disk" => {
                case.git(&["update-index", "--assume-unchanged", WORKFLOW_PATH]);
                case.write(PINS, &WORKFLOW.replace("1.99.0", "1.97.2"));
            }
            "unpinned" => drop(case.repinned("env:\n")),
            "twice" => drop(case.repinned(&WORKFLOW.repeat(2))),
            "absent" => {
                case.git(&["rm", "-q", "--cached", WORKFLOW_PATH]);
                case.git(&["commit", "-q", "-m", "no pin"]);
            }
            "link" => {
                fs::rename(case.path(PINS), case.path("top/pins")).expect("the file moves");
                symlink("../../pins", case.path(PINS)).expect("the link is made");
                case.git(&["add", "-A"]);
                case.git(&["commit", "-q", "-m", "a link"]);
            }
            _ => {}
        }
        let line = line.replace("HEAD", &case.head());
        let words = ["write", "--directory", &case.text("built")];
        let said = case.said(&words, set.as_slice());
        assert_eq!(said, fault(&line), "{label}");
        assert!(!said.2.contains("1.99.0"), "{label}: a value of the file");
        assert_eq!(case.words(), None, "{label}: Cargo did not start");
        assert!(
            !case.path("built").exists(),
            "{label}: no directory is made"
        );
    }
}

/// The commit's pin is read by the launcher's own line rule, over the launcher's own texts: where the
/// launcher reads a pin, each start of Cargo is under it, and where it reads none, the run ends 2
/// ahead of Cargo. A reader that split the file at line feeds alone would refuse a file whose lines
/// end at carriage returns, and pass over a second pin behind one; one that took any value up to the
/// quote would hand rustup a blank or a control byte.
#[test]
fn the_commit_s_pin_is_read_by_the_launcher_s_line_rule() {
    for (row, workflow, pin) in pin_rows() {
        let case = Case::new("rule");
        case.repinned(&workflow);
        let (status, out, err) = case.written();
        let read = match pin {
            Pin::Read => "1.99.0",
            Pin::NotInstalled(read) => read,
            Pin::NoneSingle => {
                let line = format!("the workflow {WORKFLOW_PATH} pins no single STABLE toolchain");
                assert_eq!((status, out, err), fault(&line), "{row}");
                assert_eq!(case.words(), None, "{row}: Cargo did not start");
                continue;
            }
        };
        assert_eq!((status, err.as_str()), (Some(0), ""), "{row}");
        let under = case.noted("toolchains");
        assert_eq!(under, Some(vec![read.to_owned(); 4]), "{row}");
    }
}

/// A build that Cargo ends with an error leaves what Cargo said, and the line names the place. The
/// stand-in prints one text on each of its streams and ends 101. The run ends 2 with one line that
/// holds neither text, and writes no record; the directory holds one file of exactly the two
/// texts, standard error first, whose mode gives no access to others, and the line names its path.
/// A writer that dropped the two streams would leave the person a status and no cause. The second
/// run fails in the build of the second package, whose name the line and the file carry.
#[test]
fn a_failed_build_keeps_what_cargo_said_in_its_directory_and_the_line_names_the_file() {
    for (package, later) in [("kestrike", false), ("kestrike-aws", true)] {
        let case = Case::new(package);
        case.write(if later { "state/later" } else { "state/during" }, FAILS);
        if later {
            case.write("state/during", "mv \"$state/later\" \"$state/during\"\n");
        }
        let kept = case.text(&format!("built/cargo-{package}.txt"));
        let line = format!("{} in {kept}", ended(package));
        assert_eq!(case.written(), fault(&line));
        let said = fs::read_to_string(&kept).expect("the file of the failed build reads");
        assert_eq!(said, format!("{OWN}{MESSAGE}\n"));
        let mode = fs::metadata(&kept).expect("the file stands").permissions();
        assert_eq!(mode.mode() & 0o177, 0, "no more than 0600");
        let builds = case.words().map(|words| words.len() - 1);
        assert_eq!(builds, Some(1 + usize::from(later)));
        assert_eq!(case.record(), None);
    }
}

/// Where what Cargo said is not kept, or not whole, the line says which. With an entry at the
/// file's name nothing of it is touched: a directory there stays empty, and a plain file keeps its
/// bytes and its mode, which a writer that opened a standing file would change. Where the build's
/// directory has left its path the file is not made, and the line gives that error: a writer that
/// read each failed making as a standing entry would send the person to one that is not there.
/// With a limit on a file's length, as on a full disk, the
/// file holds what was written ahead of the error: a line that called it unwritten would keep the
/// person from the part that stands.
#[test]
fn a_failed_build_whose_output_is_not_kept_whole_says_what_stands_at_the_file_s_name() {
    let directory = "mkdir \"$directory/cargo-kestrike.txt\"";
    let plain = "printf 'an earlier text' > \"$directory/cargo-kestrike.txt\"\n\
                 chmod 640 \"$directory/cargo-kestrike.txt\"";
    let gone = "mv \"$directory\" \"$directory-gone\"";
    for (label, step) in [("taken", directory), ("plain", plain), ("gone", gone)] {
        let case = Case::new(label);
        case.write("state/during", &format!("{step}\n{FAILS}"));
        let kept = case.text("built/cargo-kestrike.txt");
        let why = match label {
            "gone" => format!("{kept} is not made: No such file or directory (os error 2)"),
            _ => format!("an entry stands at {kept}, of which nothing was touched"),
        };
        let line = format!("{} not kept: {why}", ended("kestrike"));
        assert_eq!(case.written(), fault(&line), "{label}");
        assert_eq!(case.record(), None, "{label}");
        match label {
            "taken" => assert_eq!(listed(Path::new(&kept)), [] as [&str; 0]),
            "plain" => {
                let text = fs::read_to_string(&kept).expect("the standing file reads");
                assert_eq!(text, "an earlier text");
                let mode = fs::metadata(&kept).expect("the file stands").permissions();
                assert_eq!(mode.mode() & 0o777, 0o640);
            }
            _ => assert!(!case.path("built").exists(), "premise: the directory left"),
        }
    }
    let limited = Case::new("part");
    let long = format!("printf '{OWN}' >&2\nprintf '%06000d\\n' 0\nexit 101\n");
    limited.write("state/during", &long);
    let kept = limited.text("built/cargo-kestrike.txt");
    let line = format!(
        "{} not kept whole: the write to {kept} ended with File too large (os error 27), and the \
         file can hold a part",
        ended("kestrike")
    );
    assert_eq!(limited.limited(), fault(&line));
    let part = fs::read_to_string(&kept).expect("the file of the failed build reads");
    assert!(part.starts_with(&format!("{OWN}0000")), "{part:?}");
    assert!(part.len() < 6000, "premise: the limit cut the file");
}

/// A failed write of the record's text leaves no entry of the record's name. The run stands under
/// a limit that each file the stand-in lays is shorter than and the record is longer than, so the
/// write of the record's text is the one write that fails. The run ends 2 with the write's error,
/// and
/// the build's directory lists the stand-in's `release` and the name that the help gives the
/// text's first file, `build-record.writing`, alone. A writer that wrote the text at the
/// record's own name would leave a part of a record under that name.
#[test]
fn a_write_of_the_record_that_fails_leaves_no_entry_of_the_record_s_name() {
    let case = Case::new("limited");
    let record = fs::read(fixture().join("record")).expect("the fixture's record reads");
    assert!(
        record.len() > 4096,
        "premise: the record is above the limit"
    );
    let line = format!(
        "the record {}/build-record is not written and synced: File too large (os error 27)",
        case.text("built")
    );
    assert_eq!(case.limited(), fault(&line));
    assert_eq!(
        listed(&case.path("built")),
        ["build-record.writing", "release"]
    );
}

/// An output whose print states the digest of another file is refused, and no record is
/// written: the client's stand-in sums the rows that the stand-in lays beside it, a file that
/// is no output and whose digest no output of the run prints, in the place of its own. A
/// writer that took an output's digest from the output's own print would bind the client's
/// name to that digest and write the record. The premise holds the rows' digest, as
/// `sha256sum` prints it, apart from every digest of the fixture's record.
#[test]
fn an_output_that_prints_another_file_s_digest_is_refused_and_no_record_is_written() {
    let case = Case::new("digest");
    let planted = sha256sum(&fixture().join("rows"));
    let record = fs::read_to_string(fixture().join("record")).expect("the fixture's record reads");
    assert!(
        !record.contains(&planted),
        "premise: no output of the fixture has the digest of the rows"
    );
    let own = "/usr/bin/sha256sum \"$0\"";
    let other = "/usr/bin/sha256sum \"${0%/*}/rows\"";
    case.rewrite("kestrike-client", own, other);
    assert_eq!(
        case.written(),
        refused(&[&no_set("kestrike-client")]),
        "an output prints the digest of a file that is no output of the build"
    );
    assert_eq!(case.record(), None);
}

/// A reconciler that refuses the word `format-set` is refused, and no record is written. The
/// inspector's print stands for the default owner's file alone: a writer that let it stand for
/// any program that printed no set would write a record whose reconciler never stated a set.
#[test]
fn a_reconciler_that_refuses_the_word_is_refused_and_the_inspector_s_print_does_not_stand_for_it() {
    let case = Case::new("reconciler");
    case.rewrite("kestrike-reconciler", "1:format-set)", "1:no-such-word)");
    assert_eq!(case.written(), refused(&[&no_set("kestrike-reconciler")]));
    assert_eq!(case.record(), None);
}

/// An owner that prints a set is refused, and no record is written: the owner's stand-in is
/// the binder's text under the owner's name, which answers `format-set` at status 0 with a set
/// under its own digest, as a lab build of the owner does. A writer that did not read the
/// owner's answer would record that file as a default build's.
#[test]
fn an_owner_that_prints_a_set_is_refused_and_no_record_is_written() {
    let case = Case::new("owner");
    let binder = programs::text("kestrike-bind");
    let printing = binder.replace("kestrike-bind", "kestrike-owner");
    assert_ne!(printing, binder, "premise: the text names its program");
    case.write("state/programs/kestrike-owner", &printing);
    let line = "refused: the output kestrike-owner answers format-set otherwise than with status \
                2 and an empty standard output, the refusal of a default build: a set from it \
                shows a lab build";
    assert_eq!(case.written(), refused(&[line]));
    assert_eq!(case.record(), None);
}

/// One print that differs from the others in one row is refused, and no record is written:
/// the soak program's stand-in prints the rows of a second file, whose one row of the frame
/// writes a further version. A writer that held one print for all six would write the record.
#[test]
fn a_print_that_differs_from_the_others_in_one_row_is_refused_and_no_record_is_written() {
    let case = Case::new("row");
    let rows = fs::read_to_string(fixture().join("rows")).expect("the rows read");
    let frame = "family=Frame reads=3-3 writes=3-3\n";
    assert_eq!(
        rows.matches(frame).count(),
        1,
        "premise: one row of the frame"
    );
    let other = rows.replace(frame, "family=Frame reads=3-4 writes=3-4\n");
    case.write("state/programs/rows-other", &other);
    case.rewrite("kestrike-soak", "/rows\"", "/rows-other\"");
    let line = "refused: the format set of kestrike-soak holds other rows than the set of \
                kestrike-bind";
    assert_eq!(case.written(), refused(&[line]));
    assert_eq!(case.record(), None);
}

/// A checkout whose tracked files are not those of one commit is refused: with no commit,
/// with a tracked file that differs and with a staged rename, whose line names both paths, ahead of
/// any start of Cargo and with no directory made; and
/// with a
/// tracked file that changes while Cargo runs or a commit that moves while it runs, behind the
/// builds and with no record written. The stand-in makes the two changes in its first build. Where
/// a tracked file differs from the commit that the checkout moved to, the line is the move's alone:
/// a writer that looked at the files first would name a difference from a commit that it does not
/// build. A
/// writer that read the checkout once, ahead of the build, would write a record for a source
/// that is not the commit's. A `.git` that is no repository is no checkout without a commit:
/// Git ends its first read there at status 128, where it ends at status 1 for a branch with no
/// commit, and the run ends 2 with that status and no `refused:` line, ahead of Cargo as well. A
/// writer that read every failed first read as no commit would give that checkout the refusal of
/// the first one. A tracked workflow file that changed and pins nothing is refused as each other
/// changed file, also beside a caller's other toolchain: a writer that judged the disk's pin, or
/// the commit's, ahead of the checkout would end at 2.
#[test]
fn a_checkout_that_is_not_one_commit_s_tracked_files_is_refused_ahead_of_the_build_and_behind_it() {
    let bare = Case::uncommitted("bare");
    assert_eq!(
        bare.written(),
        refused(&["refused: the checkout has no commit"])
    );
    let differing = Case::new("differing");
    differing.write("top/source", "another source\n");
    let differs =
        format!("refused: a tracked file of the checkout differs from the commit {COMMIT}");
    assert_eq!(
        differing.written(),
        refused(&[&format!("{differs}: source")])
    );
    let renamed = Case::new("renamed");
    renamed.git(&["config", "status.renames", "true"]);
    renamed.git(&["mv", "source", "another-source"]);
    assert_eq!(
        renamed.written(),
        refused(&[&format!("{differs}: source -> another-source")])
    );
    let unpinned = Case::new("unpinned");
    unpinned.write(PINS, "env:\n");
    let words = ["write", "--directory", &unpinned.text("built")];
    assert_eq!(
        unpinned.said(&words, &[("RUSTUP_TOOLCHAIN", "stable")]),
        refused(&[&format!("{differs}: {WORKFLOW_PATH}")])
    );
    let emptied = Case::new("emptied");
    fs::remove_dir_all(emptied.path("top/.git")).expect("the repository is removed");
    fs::create_dir(emptied.path("top/.git")).expect("an empty .git is made");
    assert_eq!(
        emptied.written(),
        fault("git rev-parse --verify --quiet HEAD ended with exit status: 128")
    );
    for case in [&bare, &differing, &renamed, &unpinned, &emptied] {
        assert_eq!(case.words(), None, "Cargo did not start");
        assert!(!case.path("built").exists(), "no directory is made");
    }
    let changing = Case::new("changing");
    changing.write("state/during", "printf 'another source\\n' > source\n");
    let behind = format!("{differs} behind the build: source");
    assert_eq!(changing.written(), refused(&[&behind]));
    let moving = |label: &str, workflow: &str, behind: &str| {
        let case = Case::new(label);
        let (laid, added) = match workflow == WORKFLOW {
            true => (String::new(), "source".to_owned()),
            false => {
                let text = workflow.replace('\n', "\\n");
                let laid = format!("printf '{text}' > {WORKFLOW_PATH}\n");
                (laid, format!("source {WORKFLOW_PATH}"))
            }
        };
        let git = "GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null git";
        let commit = format!(
            "printf 'a later source\\n' > source\n{laid}{git} add {added}\n{git} -c \
             maintenance.auto=false -c user.name=Builder -c \
             user.email=builder@example.invalid commit -q -m later\n{behind}"
        );
        case.write("state/during", &commit);
        let said = case.written();
        let later = case.head();
        assert_ne!(later, COMMIT, "premise: the stand-in made a second commit");
        let held = case.git(&["show", &format!("{later}:{WORKFLOW_PATH}")]);
        assert_eq!(held, workflow, "premise: the second commit's pin");
        let moved = format!(
            "refused: the checkout's commit moved from {COMMIT} to {later} during the build"
        );
        assert_eq!(said, refused(&[&moved]), "{label}");
        case
    };
    let moved = moving("moving", WORKFLOW, "");
    let repinned = moving("moving-pin", &WORKFLOW.replace("1.99.0", "1.97.2"), "");
    let edited = moving("moving-edit", WORKFLOW, "printf 'an edit\\n' > source\n");
    let status = edited.git(&["status", "--porcelain"]);
    assert_eq!(status, " M source\n", "premise: an edit behind the move");
    for case in [&changing, &moved, &repinned, &edited] {
        assert_eq!(
            case.words().map(|words| words.len()),
            Some(4),
            "three builds ran"
        );
        let given = case.noted("revisions");
        assert_eq!(given, Some(vec![COMMIT.to_owned(); 3]), "each build's own");
        let under = case.noted("toolchains");
        assert_eq!(under, Some(vec!["1.99.0".to_owned(); 4]), "the first pin");
        assert_eq!(case.record(), None);
    }
}

/// The pin is the one at the root of the commit's tree, also where the repository's work tree
/// begins above the checkout. The case's work tree is the directory above `top`, and the commit
/// holds one workflow file at its root and one with another pin below `top`. A writer that read
/// the tree from where the checkout stands would take the lower one.
#[test]
fn the_pin_is_the_root_s_where_the_work_tree_begins_above_the_checkout() {
    let case = Case::new("prefix");
    fs::create_dir_all(case.path(".github/workflows")).expect("the directories are made");
    case.write(WORKFLOW_PATH, WORKFLOW);
    fs::copy(case.path("top/source"), case.path("source")).expect("the source is copied");
    let moves = |from: &str, to: &str| {
        fs::rename(case.path(from), case.path(to)).expect("the repository moves");
    };
    moves("top/.git", ".git");
    case.git(&["add", WORKFLOW_PATH]);
    let head = case.repinned(&WORKFLOW.replace("1.99.0", "1.97.2"));
    let listed = case.git(&["ls-tree", "-r", "--name-only", "--full-tree", &head]);
    let files = format!("{WORKFLOW_PATH}\nsource\n{PINS}\n");
    assert_eq!(listed, files, "premise: the commit holds both files");
    moves(".git", "top/.git");
    case.git(&["config", "core.worktree", "../.."]);
    let (status, _, err) = case.written();
    assert_eq!((status, err.as_str()), (Some(0), ""));
    assert_eq!(case.noted("toolchains"), Some(vec!["1.99.0".to_owned(); 4]));
}

/// A checkout that changes while the run reads Cargo's configuration is refused ahead of the
/// builds: one whose tracked file changes there, which the first build would put back, one
/// that moves to another commit with another pin and one that moves to another commit with the same
/// pin. A writer that read the checkout ahead of the
/// configuration and behind the builds alone would see one commit with no change at both reads of
/// the first, and write a record of a build over another source. One that held the pin there, and
/// not the commit, would start the builds of the last.
#[test]
fn a_checkout_that_changes_at_the_configuration_read_is_refused_ahead_of_the_builds() {
    let restoring = Case::new("restoring");
    restoring.write("state/reading", "printf 'another source\\n' > source\n");
    let back = "printf 'the source of a build\\n' > source\n";
    restoring.write("state/during", back);
    let differs =
        format!("refused: a tracked file of the checkout differs from the commit {COMMIT}: source");
    assert_eq!(restoring.written(), refused(&[&differs]));
    let moving = |label: &str, workflow: &str| {
        let case = Case::new(label);
        case.write("top/source", "a later source\n");
        let second = case.repinned(workflow);
        let held = case.git(&["show", &format!("{second}:{WORKFLOW_PATH}")]);
        assert_eq!(held, workflow, "premise: the second commit's pin");
        case.git(&["checkout", "-q", COMMIT]);
        let moves = format!("git -C \"$state/../top\" checkout -q {second}\n");
        case.write("state/reading", &moves);
        let moved = format!(
            "refused: the checkout's commit moved from {COMMIT} to {second} ahead of the build"
        );
        assert_eq!(case.written(), refused(&[&moved]), "{label}");
        case
    };
    let repinned = moving("pins", &WORKFLOW.replace("1.99.0", "1.97.2"));
    let moved = moving("commits", WORKFLOW);
    for case in [&restoring, &repinned, &moved] {
        let under = case.noted("toolchains");
        assert_eq!(under, Some(vec!["1.99.0".to_owned()]), "no build started");
        assert!(!case.path("built").exists(), "no directory is made");
    }
}

/// The pin is the one of the objects that the commit names, also where a replacement ref names
/// another blob with another pin in the place of the workflow's, or another tree with such a
/// workflow in the place of the root's. A writer that let Git follow such a ref, at the read of the
/// file or at the read of the tree alone, would
/// build with a toolchain that no commit pins. The repository's own configuration turns such
/// refs on, over a host's that turns them off.
#[test]
fn the_pin_is_the_commit_s_own_where_a_replacement_ref_names_another_object() {
    let workflow = format!("HEAD:{WORKFLOW_PATH}");
    for name in [workflow.as_str(), "HEAD^{tree}"] {
        let case = Case::new("replaced");
        case.git(&["config", "core.useReplaceRefs", "true"]);
        let object = |words: &[&str]| case.git(words).trim_end().to_owned();
        let own = object(&["rev-parse", "--verify", name]);
        case.write(PINS, &WORKFLOW.replace("1.99.0", "1.97.2"));
        case.git(&["add", WORKFLOW_PATH]);
        let other = match name == workflow {
            true => object(&["rev-parse", "--verify", &format!(":{WORKFLOW_PATH}")]),
            false => object(&["write-tree"]),
        };
        case.write(PINS, WORKFLOW);
        case.git(&["add", WORKFLOW_PATH]);
        case.git(&["replace", &own, &other]);
        let read = case.git(&["cat-file", "blob", &workflow]);
        assert!(
            read.contains("1.97.2"),
            "premise: Git follows the ref of {name}: {read}"
        );
        let (status, _, err) = case.written();
        assert_eq!((status, err.as_str()), (Some(0), ""), "{name}");
        let under = case.noted("toolchains");
        assert_eq!(under, Some(vec!["1.99.0".to_owned(); 4]), "{name}");
    }
}

/// A checkout that differs from its commit in two or three tracked files is refused with the path of the
/// first and the count of the others. The first is an install record of the native layer, to
/// which the install's own last step adds two lines: a line that named no file would leave the
/// person to guess at a change that he did not make. Its name holds a letter outside ASCII and a
/// line feed, and Git's quoted spelling of both keeps the refusal on one line, also where the
/// repository's configuration asks Git to leave the letter as it is.
#[test]
fn a_checkout_refused_for_tracked_files_that_differ_names_the_first_and_counts_the_others() {
    let case = Case::new("install");
    let record = "installs/a r\u{e9}cord\nof a host.txt";
    fs::create_dir(case.path("top/installs")).expect("the directory is made");
    case.write(&format!("top/{record}"), "Target: a host\n");
    case.write("top/third", "a third file\n");
    case.git(&["add", "installs", "third"]);
    case.git(&["commit", "-q", "-m", "an install record"]);
    let commit = case.git(&["rev-parse", "--verify", "HEAD"]);
    let lines = "Target: a host\nSource: a commit\nPatches: a digest\n";
    case.write(&format!("top/{record}"), lines);
    case.write("top/source", "another source\n");
    case.git(&["config", "core.quotePath", "false"]);
    let line = |others: usize| {
        format!(
            "refused: a tracked file of the checkout differs from the commit {}: \
             \"installs/a r\\303\\251cord\\nof a host.txt\" and {others} more",
            commit.trim_end()
        )
    };
    assert_eq!(case.written(), refused(&[&line(1)]));
    case.write("top/third", "another third file\n");
    assert_eq!(case.written(), refused(&[&line(2)]));
    assert_eq!(case.words(), None, "Cargo did not start");
    assert!(!case.path("built").exists(), "no directory is made");
}

/// An output that is not the one file this build compiled for its program, at the build's
/// commit, is refused, each with no record written: one whose `--version` states another
/// commit, one that is absent and one that is a directory; and one whose message reads `fresh`
/// true, names a file outside the build's directory, or stands twice. A writer that took each
/// output at a spelled path below the directory would take the last three, whose files stand
/// there.
#[test]
fn an_output_that_is_not_this_build_s_one_file_of_its_program_is_refused() {
    let stated = Case::new("stated");
    stated.rewrite("kestrike-record", COMMIT, &"0".repeat(40));
    let line = format!(
        "refused: the output kestrike-record does not answer --version with status 0 and \
         kestrike-record {COMMIT} first"
    );
    assert_eq!(stated.written(), refused(&[&line]));
    assert_eq!(stated.record(), None);
    let unread =
        |cause: &str| format!("refused: the output kestrike-soak is not read whole: {cause}");
    let absent = Case::new("absent");
    fs::remove_file(absent.path("state/programs/kestrike-soak")).expect("removed");
    let cause = "No such file or directory (os error 2)";
    assert_eq!(absent.written(), refused(&[&unread(cause)]));
    assert_eq!(absent.record(), None);
    let directory = Case::new("directory");
    fs::remove_file(directory.path("state/programs/kestrike-soak")).expect("removed");
    fs::create_dir(directory.path("state/programs/kestrike-soak")).expect("made");
    assert_eq!(
        directory.written(),
        refused(&[&unread("not a regular file")])
    );
    assert_eq!(directory.record(), None);
    let rows = [
        (
            "fresh",
            "kestrike-inspect",
            "refused: the build compiled no output kestrike-inspect: Cargo's messages name no \
             executable of that program that this build compiled",
        ),
        (
            "outside",
            "kestrike-bind",
            "refused: Cargo's messages name the output kestrike-bind outside the build's \
             directory",
        ),
        (
            "twice",
            "kestrike-client",
            "refused: Cargo's messages name 2 compiled executables of kestrike-client, not one",
        ),
    ];
    for (state, name, line) in rows {
        let case = Case::new(state);
        case.write(&format!("state/{state}"), &format!("{name}\n"));
        assert_eq!(case.written(), refused(&[line]), "{state}");
        assert_eq!(case.record(), None, "{state}");
        assert!(
            case.path(&format!("built/release/{name}")).is_file(),
            "{state}"
        );
    }
}

/// A key of Cargo's configuration that shapes a build ends the run at 2 behind its one start of
/// Cargo, with no directory made. Beside a tracked file that differs the checkout's refusal comes
/// first, at 1 and with no start: the configuration is read under the pin of a commit that the
/// checkout has to hold.
#[test]
fn a_shaping_key_of_the_configuration_is_refused_behind_the_checkout_and_ahead_of_the_builds() {
    let case = Case::new("configured");
    let shaped = r#"{"build":{"rustflags":["-C","debuginfo=0"]}}"#;
    case.write("state/config", shaped);
    let line = "the cargo configuration sets build.rustflags, which shapes a build";
    assert_eq!(case.written(), fault(line));
    assert_eq!(case.words().map(|starts| starts.len()), Some(1));
    assert!(!case.path("built").exists(), "no directory is made");
    let differing = Case::new("configured-differing");
    differing.write("state/config", shaped);
    differing.write("top/source", "another source\n");
    let line =
        format!("refused: a tracked file of the checkout differs from the commit {COMMIT}: source");
    assert_eq!(differing.written(), refused(&[&line]));
    assert_eq!(differing.words(), None, "Cargo did not start");
    assert!(!differing.path("built").exists(), "no directory is made");
}

/// A run whose command line, directory or environment is refused ends 2 with nothing on
/// standard output, and Cargo does not start, for the configuration read either: other words
/// than the one command, each of them with the usage; a directory that is relative, holds a
/// `.` or a `..` component or a brace, or at which an entry stands; and an environment that
/// sets `RUSTFLAGS`, also beside a tracked file that differs, whose refusal at exit 1 comes behind
/// it. A writer that built ahead of its checks would have started the stand-in.
#[test]
fn a_refused_command_line_directory_or_environment_ends_2_and_cargo_does_not_start() {
    let case = Case::new("checks");
    let built = case.text("built");
    let lines: [&[&str]; 4] = [
        &[],
        &["write"],
        &["write", "--directory"],
        &["write", "--directory", &built, "--release"],
    ];
    for words in lines {
        let (status, out, err) = case.said(words, &[]);
        assert_eq!((status, out.as_str()), (Some(2), ""), "{words:?}: {err}");
        let usage = "usage: build-record write --directory DIRECTORY\n";
        assert!(err.starts_with(usage), "{words:?}: {err}");
    }
    let turned_back = |directory: &str, cause: &str| {
        let said = case.said(&["write", "--directory", directory], &[]);
        let line = format!("the directory {directory} is refused: {cause}");
        assert_eq!(said, fault(&line), "{directory}");
    };
    turned_back("built", "the path is not absolute");
    let component = "the path holds a . or a .. component";
    turned_back(&format!("{built}/./deep"), component);
    turned_back(&format!("{built}/../other"), component);
    turned_back(&format!("{built}/."), component);
    let brace = "the path holds a brace, which Cargo reads as a template";
    turned_back(&format!("{built}-{{name}}"), brace);
    turned_back(&format!("{built}-}}"), brace);
    fs::create_dir(case.path("built")).expect("the directory is made");
    turned_back(&built, "an entry stands at that path");
    fs::remove_dir(case.path("built")).expect("the directory is removed");
    let set = [("RUSTFLAGS", "-C debuginfo=0")];
    let shaped = fault("the environment sets RUSTFLAGS, which shapes a build");
    assert_eq!(case.said(&["write", "--directory", &built], &set), shaped);
    case.write("top/source", "another source\n");
    assert_eq!(
        case.said(&["write", "--directory", &built], &set),
        shaped,
        "beside a tracked file that differs"
    );
    assert_eq!(case.words(), None, "Cargo did not start");
    assert!(!case.path("built").exists(), "no directory is made");
}

/// The names of the fixture's outputs are the binary targets that Cargo lists for the three
/// packages of this checkout, without the end-to-end benchmark's program and the measuring
/// program, which no release ships. The whole run holds the tool to the fixture, so a program
/// that a package gains, and that the tool's table and the fixture then lack, fails here. Cargo
/// runs through [`bounded`] under [`LISTING`], at the head of a process group of its own that is
/// killed past the bound.
#[test]
fn the_fixture_s_outputs_are_the_binary_targets_cargo_lists_for_the_three_packages() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut cargo = Command::new(pinned_cargo());
    cargo
        .args(["metadata", "--locked", "--no-deps", "--offline"])
        .args(["--format-version", "1"])
        .current_dir(top);
    let listed = bounded(cargo, LISTING);
    assert!(listed.status.success(), "cargo metadata: {listed:?}");
    let listed = String::from_utf8(listed.stdout).expect("the list is UTF-8");
    let Ok(Value::Object(listed)) = json::parse(&listed) else {
        panic!("the list is no JSON object");
    };
    let Some(Value::Array(packages)) = listed.get("packages") else {
        panic!("the list holds no packages");
    };
    let text = |value: Option<&Value>| match value {
        Some(Value::String(text)) => text.to_str().map(str::to_owned),
        _ => None,
    };
    let mut binaries = Vec::new();
    for package in packages {
        let Value::Object(package) = package else {
            panic!("a package is no object");
        };
        let name = text(package.get("name")).expect("a package has a name");
        if !["kestrike", "kestrike-aws", "kestrike-reconciler"].contains(&name.as_str()) {
            continue;
        }
        let Some(Value::Array(targets)) = package.get("targets") else {
            panic!("the package {name} lists no targets");
        };
        for target in targets {
            let Value::Object(target) = target else {
                panic!("a target of {name} is no object");
            };
            let Some(Value::Array(kinds)) = target.get("kind") else {
                panic!("a target of {name} has no kinds");
            };
            if kinds
                .iter()
                .any(|kind| text(Some(kind)).as_deref() == Some("bin"))
            {
                binaries.push(text(target.get("name")).expect("a target has a name"));
            }
        }
    }
    binaries.retain(|name| name != "kestrike-end-to-end" && name != "kestrike-measure");
    binaries.sort_unstable();
    let record = fs::read_to_string(fixture().join("record")).expect("the fixture's record reads");
    let outputs: Vec<&str> = record
        .lines()
        .filter_map(|line| line.strip_prefix("output=")?.split(' ').next())
        .collect();
    assert_eq!(outputs, NAMES, "premise: the fixture's outputs");
    assert_eq!(binaries, NAMES);
}
