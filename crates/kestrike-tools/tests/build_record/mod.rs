#![cfg(target_os = "linux")]
//! The cases of the tool `build-record` over a scratch repository and a stand-in `cargo`. Each
//! case but the last two starts the built binary for a repository of one commit, which fixed
//! names, dates and content determine, with an environment of its own: a `PATH` whose first
//! directory holds the stand-in, and a home that holds no file. The last two cases start no
//! writer: one starts the stand-in alone and holds it to its case's directories, and the other
//! holds the names of the fixture's outputs to the binary targets that Cargo lists. The stand-in
//! lays the programs of the fixture `crates/kestrike/tests/support/build_record/`, small
//! scripts: six answer the two words the writer starts an output with, and the owner's refuses
//! every command line, so no case builds a program or starts a real owner. The fixture's
//! directory holds the record, the rows and `programs.rs`, the scripts' text in Rust source:
//! each case writes the seven scripts from that text into its own state directory and copies
//! the rows beside them. The fixture's `record` is written by hand: its digests are what
//! `sha256sum` prints for the written scripts, and the whole run is held to it byte for byte.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::json::{self, Value};

use crate::git_support::{git_under, unmaintained};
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
const COMMIT: &str = "4203e75750356301cee51d23affda72c71fe6414";

/// The stand-in for Cargo. It takes its case's directory from its own path and ends 101, ahead
/// of any write, for a start whose working directory is not the case's checkout `top`. It
/// answers the configuration read with an empty table. For a build it ends 101, ahead of any
/// write, where the target directory or the build directory it is given is not the case's
/// `built`, each held to that path and not to the other, or where the revision is another than
/// the case's. It notes the words of each start that it takes. For a build it then lays the
/// programs that `--bin` names as the case's state directory holds them, with the rows beside
/// them, the program that the state `deep` names under `release/deps/` with the rows beside it
/// there and nothing at `release/<name>`, runs the case's one step `during`, and prints a
/// library's artifact message and one for each named program, which names the path the program
/// was laid at.
const CARGO: &str = r#"#!/bin/bash
root=${0%/bin/cargo}
state=$root/state
[ . -ef "$root/top" ] || exit 101
if [ "$1" = -Zunstable-options ]; then
    printf '%s\n' "$*" >> "$state/words"
    printf '{}\n'
    exit 0
fi
words=$*
names=() directory=
while [ "$#" -gt 0 ]; do
    case $1 in
    --bin) names+=("$2"); shift ;;
    --target-dir) directory=$2; shift ;;
    esac
    shift
done
[ "$directory" = "$root/built" ] && [ "${CARGO_BUILD_BUILD_DIR-}" = "$root/built" ] || exit 101
[ "${KESTRIKE_SOURCE_REVISION-}" = "$(< "$state/revision")" ] || exit 101
printf '%s\n' "$words" >> "$state/words"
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
    if said deep "$name"; then
        mkdir "$directory/release/deps"
        cp "$state"/programs/rows* "$directory/release/deps/"
        laid=$directory/release/deps/$name
    fi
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
    /// A case whose repository holds the one tracked file and no commit.
    fn uncommitted(label: &str) -> Self {
        let scratch = Scratch::within(scratch_root(), &format!("build-record-{label}"));
        let case = Self(scratch);
        for name in ["top", "bin", "state", "state/programs", "home"] {
            fs::create_dir(case.path(name)).expect("a directory of the case is made");
        }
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
        case.git(&["add", "source"]);
        case
    }

    /// A case whose repository stands at its one commit, [`COMMIT`].
    fn new(label: &str) -> Self {
        let case = Self::uncommitted(label);
        case.git(&["commit", "-q", "-m", "the source of a build"]);
        case
    }

    /// A case whose repository tracks, beside its source, the manifest of one crate,
    /// `crates/kestrike-aws/Cargo.toml`, and stands at its one commit, which each program of
    /// the state directory that states a commit states in the place of [`COMMIT`].
    fn with_crate(label: &str) -> Self {
        let case = Self::uncommitted(label);
        fs::create_dir_all(case.path("top/crates/kestrike-aws")).expect("the crate's root is made");
        let manifest = "crates/kestrike-aws/Cargo.toml";
        case.write(
            &format!("top/{manifest}"),
            "[package]\nname = \"kestrike-aws\"\n",
        );
        case.git(&["add", manifest]);
        case.git(&["commit", "-q", "-m", "the source of a build"]);
        let head = case.git(&["rev-parse", "--verify", "HEAD"]);
        let head = head.trim_end();
        for name in NAMES.into_iter().filter(|name| *name != "kestrike-owner") {
            case.rewrite(name, COMMIT, head);
        }
        case.write("state/revision", head);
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
        let mut tool = Command::new(BINARY);
        tool.arg(self.path("top")).arg("build-record").args(words);
        tool.env_clear().envs(self.environment());
        tool.envs(set.iter().copied()).stdin(Stdio::null());
        let done = tool.output().expect("the tool starts");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (done.status.code(), text(&done.stdout), text(&done.stderr))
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

    /// The words of each start of the stand-in, one start a line, and none where it never
    /// started.
    fn words(&self) -> Option<Vec<String>> {
        let noted = fs::read_to_string(self.path("state/words")).ok()?;
        Some(noted.lines().map(str::to_owned).collect())
    }

    /// The record's bytes, and none where the build's directory holds no record.
    fn record(&self) -> Option<Vec<u8>> {
        fs::read(self.path("built/build-record")).ok()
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

/// A failed write of the record's text leaves no entry of the record's name. The run stands under
/// a file size limit of four blocks of the shell's `ulimit -f`, 2,048 bytes or 4,096, which
/// each file the stand-in lays is shorter than and the record is longer than, so the write of
/// the record's text is the one write that fails. The run ends 2 with the write's error, and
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
    let built = case.text("built");
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", "ulimit -f 4 && exec \"$@\"", "sh", BINARY]);
    shell.arg(case.path("top")).arg("build-record");
    shell.args(["write", "--directory", &built]);
    shell.env_clear().envs(case.environment());
    let done = shell.stdin(Stdio::null()).output().expect("sh starts");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let line = format!(
        "the record {built}/build-record is not written and synced: File too large (os error 27)"
    );
    let said = (done.status.code(), text(&done.stdout), text(&done.stderr));
    assert_eq!(said, fault(&line));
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

/// The configuration read alone, the one start of the stand-in ahead of a build.
fn configuration_read() -> Option<Vec<String>> {
    Some(vec![
        "-Zunstable-options config get --format json".to_owned(),
    ])
}

/// A checkout whose tracked files are not those of one commit is refused: with no commit and
/// with a tracked file that differs, ahead of any build and with no directory made; and with a
/// tracked file that changes while Cargo runs or a commit that moves while it runs, behind the
/// builds and with no record written. The stand-in makes the two changes in its first build. A
/// writer that read the checkout once, ahead of the build, would write a record for a source
/// that is not the commit's. A `.git` that is no repository is no checkout without a commit:
/// Git ends its first read there at status 128, where it ends at status 1 for a branch with no
/// commit, and the run ends 2 with that status and no `refused:` line, ahead of any build. A
/// writer that read every failed first read as no commit would refuse that checkout at status
/// 1.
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
    assert_eq!(differing.written(), refused(&[&differs]));
    let emptied = Case::new("emptied");
    fs::remove_dir_all(emptied.path("top/.git")).expect("the repository is removed");
    fs::create_dir(emptied.path("top/.git")).expect("an empty .git is made");
    assert_eq!(
        emptied.written(),
        fault("git rev-parse --verify --quiet HEAD ended with exit status: 128")
    );
    for case in [&bare, &differing, &emptied] {
        assert_eq!(case.words(), configuration_read());
        assert!(!case.path("built").exists(), "no directory is made");
    }
    let changing = Case::new("changing");
    changing.write("state/during", "printf 'another source\\n' > source\n");
    let behind = format!("{differs} behind the build");
    assert_eq!(changing.written(), refused(&[&behind]));
    let moving = Case::new("moving");
    let commit = "printf 'a later source\\n' > source\ngit add source\ngit -c \
                  maintenance.auto=false -c user.name=Builder -c \
                  user.email=builder@example.invalid commit -q -m later\n";
    moving.write("state/during", commit);
    let said = moving.written();
    let later = moving.git(&["rev-parse", "--verify", "HEAD"]);
    let later = later.trim_end();
    assert_ne!(later, COMMIT, "premise: the stand-in made a second commit");
    let moved =
        format!("refused: the checkout's commit moved from {COMMIT} to {later} during the build");
    assert_eq!(said, refused(&[&moved]));
    for case in [&changing, &moving] {
        assert_eq!(
            case.words().map(|words| words.len()),
            Some(4),
            "three builds ran"
        );
        assert_eq!(case.record(), None);
    }
}

/// A checkout in which an untracked `build.rs` stands beside a manifest that the index tracks is
/// refused, ahead of any build and with no directory made: Cargo compiles and runs a `build.rs`
/// that it finds at the root of a crate whose manifest names no build script, and Git's status of
/// the tracked files passes over the file. It is refused as well where Git ignores the file, here
/// by the repository's own list of excluded names, and behind the builds where the file arrives
/// while Cargo runs, which the stand-in's step of its first build lays. A writer that read the
/// tracked files alone would write a record for each of the three, of a build whose script no
/// commit holds. The premises hold the cases to the point: the repository of these cases, whose
/// one commit tracks the manifest, gives a record with no such file, also where an untracked
/// `build.rs` stands in a directory with no manifest, which is no crate's root; and Git lists the
/// file as untracked in the one case and as ignored in the other.
#[test]
fn an_untracked_build_script_beside_a_tracked_manifest_is_refused_ahead_of_the_build_and_behind_it()
{
    let script = "crates/kestrike-aws/build.rs";
    let laid = format!("top/{script}");
    let sound = Case::with_crate("crate");
    fs::create_dir(sound.path("top/notes")).expect("a directory with no manifest is made");
    sound.write("top/notes/build.rs", "fn main() {}\n");
    let (status, _, errors) = sound.written();
    assert_eq!((status, errors.as_str()), (Some(0), ""), "premise: the run");
    assert!(sound.record().is_some(), "premise: a record is written");
    let line = "refused: an untracked build.rs stands beside a tracked Cargo.toml of the checkout, \
                where Cargo takes a build.rs as the build script of a crate whose manifest names \
                none";
    let untracked = Case::with_crate("script");
    untracked.write(&laid, "fn main() {}\n");
    let listed = untracked.git(&["status", "--porcelain", "--ignored"]);
    assert_eq!(
        listed,
        format!("?? {script}\n"),
        "premise: an untracked file"
    );
    assert_eq!(untracked.written(), refused(&[line]));
    let ignored = Case::with_crate("ignored");
    ignored.write(&laid, "fn main() {}\n");
    fs::create_dir(ignored.path("top/.git/info")).expect("the directory of the list is made");
    ignored.write("top/.git/info/exclude", "build.rs\n");
    let listed = ignored.git(&["status", "--porcelain", "--ignored"]);
    assert_eq!(listed, format!("!! {script}\n"), "premise: an ignored file");
    assert_eq!(ignored.written(), refused(&[line]));
    for case in [&untracked, &ignored] {
        assert_eq!(case.words(), configuration_read());
        assert!(!case.path("built").exists(), "no directory is made");
    }
    let arriving = Case::with_crate("arriving");
    arriving.write(
        "state/during",
        &format!("printf 'fn main() {{}}\\n' > {script}\n"),
    );
    let behind = "refused: an untracked build.rs stands beside a tracked Cargo.toml of the checkout \
                  behind the build, where Cargo takes a build.rs as the build script of a crate \
                  whose manifest names none";
    assert_eq!(arriving.written(), refused(&[behind]));
    assert!(arriving.path(&laid).is_file(), "premise: the step ran");
    assert_eq!(
        arriving.words().map(|words| words.len()),
        Some(4),
        "three builds ran"
    );
    assert_eq!(arriving.record(), None);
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

/// An output is taken at the path that Cargo's message names for it inside the build's directory,
/// and at no path that the program's name gives: the stand-in lays the recorder's program at
/// `release/deps/kestrike-record`, with the rows beside it and nothing at
/// `release/kestrike-record`, and names that path in its message. The run writes the fixture's
/// record byte for byte, as the whole run does. A writer that took each output at
/// `release/<name>` below the directory would find no file of the recorder there and write no
/// record.
#[test]
fn an_output_is_taken_at_the_path_of_cargo_s_message_with_nothing_at_the_path_of_its_name() {
    let case = Case::new("deep");
    case.write("state/deep", "kestrike-record\n");
    let record = fixture().join("record");
    let built = case.text("built");
    let line = format!(
        "build-record-sha256={} path={built}/build-record\n",
        sha256sum(&record)
    );
    assert_eq!(case.written(), (Some(0), line, String::new()));
    let expected = fs::read(&record).expect("the fixture's record reads");
    assert_eq!(case.record(), Some(expected));
    assert!(
        case.path("built/release/deps/kestrike-record").is_file(),
        "premise: the program stands at the path of the message"
    );
    assert!(
        !case.path("built/release/kestrike-record").exists(),
        "premise: nothing stands at the path of the name"
    );
}

/// A started output sees neither the writer's environment nor its standard input. The writer is
/// given a variable, `BUILD_RECORD_CASE`, and a file of one line as its standard input, and the
/// client's program notes at each of its starts, in a file beside itself, what it holds under
/// that name and what it reads as a line of its own standard input. The run writes a record, and
/// the program's two starts each note no variable and no line. A writer that passed its
/// environment on to an output would have the program note the variable's value, and one that
/// passed its standard input on would have the first start note the line.
#[test]
fn a_started_output_sees_neither_the_writer_s_environment_nor_its_standard_input() {
    let case = Case::new("apart");
    let noting = "#!/bin/sh\nIFS= read -r line\nprintf 'variable=%s input=%s\\n' \
                  \"${BUILD_RECORD_CASE-unset}\" \"$line\" >> \"${0%/*}/saw\"\n";
    case.rewrite("kestrike-client", "#!/bin/sh\n", noting);
    case.write("state/input", "a line of standard input\n");
    let input = fs::File::open(case.path("state/input")).expect("the input opens");
    let mut tool = Command::new(BINARY);
    tool.arg(case.path("top")).arg("build-record");
    tool.args(["write", "--directory", &case.text("built")]);
    tool.env_clear().envs(case.environment());
    tool.env("BUILD_RECORD_CASE", "given").stdin(input);
    let done = tool.output().expect("the tool starts");
    let errors = String::from_utf8_lossy(&done.stderr);
    assert_eq!((done.status.code(), &*errors), (Some(0), ""));
    assert!(case.record().is_some(), "a record is written");
    let saw = fs::read_to_string(case.path("built/release/saw"));
    let saw = saw.expect("the client's program noted its starts");
    assert_eq!(saw, "variable=unset input=\n".repeat(2));
}

/// A print and the exit status of its start are read apart, each for what it is: an owner that
/// ends at status 2 with a line on its standard output, an owner that ends at status 1 with an
/// empty standard output, and a client that prints a whole set under its own digest and ends at
/// status 3 are each refused, and none leaves a record. The default owner's refusal is status 2
/// and an empty standard output together, and a set counts at status 0 alone. A writer that read
/// the owner's status alone would take the first, one that read the owner's output alone would
/// take the second, and one that read a set whatever the status of its start would take the
/// third, and each would write a record.
#[test]
fn an_answer_is_held_to_its_status_and_to_its_output_and_one_of_the_two_alone_is_refused() {
    let owner = "refused: the output kestrike-owner answers format-set otherwise than with status \
                 2 and an empty standard output, the refusal of a default build: a set from it \
                 shows a lab build";
    let printing = Case::new("printing");
    let line = "echo 'a line of standard output'\nexit 2\n";
    printing.rewrite("kestrike-owner", "exit 2\n", line);
    assert_eq!(printing.written(), refused(&[owner]));
    assert_eq!(printing.record(), None);
    let silent = Case::new("silent");
    silent.rewrite("kestrike-owner", "exit 2\n", "exit 1\n");
    assert_eq!(silent.written(), refused(&[owner]));
    assert_eq!(silent.record(), None);
    let ending = Case::new("ending");
    ending.rewrite("kestrike-client", "/rows\"\n", "/rows\"\n    exit 3\n");
    assert_eq!(ending.written(), refused(&[&no_set("kestrike-client")]));
    assert_eq!(ending.record(), None);
}

/// A run whose command line, directory or environment is refused ends 2 with nothing on
/// standard output, and Cargo does not start, for the configuration read either: other words
/// than the one command, each of them with the usage; a directory that is relative, holds a
/// `.` or a `..` component or a brace, or at which an entry stands; and an environment that
/// sets `RUSTFLAGS`. A writer that built ahead of its checks would have started the stand-in.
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
    assert_eq!(
        case.said(&["write", "--directory", &built], &set),
        fault("the environment sets RUSTFLAGS, which shapes a build")
    );
    assert_eq!(case.words(), None, "Cargo did not start");
    assert!(!case.path("built").exists(), "no directory is made");
}

/// The stand-in lays files for the start that the writer makes of it in its own case, and for no
/// other: a start from a second scratch directory, and one that is given a target directory or a
/// build directory in that second directory, each ends 101 with nothing on standard output and
/// lays nothing, in the second directory, in the case's build directory or by the case's step.
/// Each start names the case's commit as its revision, so the revision alone does not end it. In
/// the first start the two build paths are the case's and the working directory is not; in the
/// second the two agree with each other and neither is the case's; in the third and the fourth
/// one of the two is the case's. A stand-in that held the two paths to each other alone would
/// lay its `release` in the second directory at the second start, and one that never asked for
/// its working directory would run the case's step there at the first, which writes a file by a
/// relative name. No such start is noted among the stand-in's words. The premise is the start
/// the writer makes, from the case's checkout with both paths the case's own: it ends 0, lays
/// the owner's program in the case's build directory and runs the step in the checkout.
#[test]
fn the_stand_in_cargo_ends_101_and_lays_nothing_for_a_start_outside_its_case_s_directories() {
    let case = Case::new("confined");
    let other = Scratch::within(scratch_root(), "build-record-elsewhere");
    let (top, built, apart) = (case.path("top"), case.path("built"), other.0.join("built"));
    case.write("state/during", "printf 'laid by the step\\n' > laid\n");
    let started = |from: &Path, target: &Path, build: &Path| {
        let mut cargo = Command::new(case.path("bin/cargo"));
        cargo.args(["build", "--locked", "--release", "--message-format=json"]);
        cargo.args(["-p", "kestrike-aws", "--bin", "kestrike-owner"]);
        cargo.arg("--target-dir").arg(target).current_dir(from);
        cargo.env_clear().envs(case.environment());
        cargo.env("KESTRIKE_SOURCE_REVISION", COMMIT);
        cargo.env("CARGO_BUILD_BUILD_DIR", build);
        let done = cargo.stdin(Stdio::null()).output();
        let done = done.expect("the stand-in starts");
        let printed = String::from_utf8_lossy(&done.stdout).into_owned();
        (done.status.code(), printed)
    };
    let starts: [(&str, &Path, &Path, &Path); 4] = [
        ("a second working directory", &other.0, &built, &built),
        (
            "a second directory for both build paths",
            &top,
            &apart,
            &apart,
        ),
        ("a second target directory", &top, &apart, &built),
        ("a second build directory", &top, &built, &apart),
    ];
    for (start, from, target, build) in starts {
        let (status, printed) = started(from, target, build);
        let laid = (
            listed(&other.0),
            built.exists(),
            case.path("state/ran").exists(),
        );
        assert_eq!(
            (laid, status, printed.as_str()),
            ((Vec::new(), false, false), Some(101), ""),
            "{start}"
        );
    }
    assert_eq!(case.words(), None, "no start is noted");
    let (status, printed) = started(&top, &built, &built);
    assert_eq!(status, Some(0), "premise: the writer's start: {printed}");
    assert!(
        built.join("release/kestrike-owner").is_file() && top.join("laid").is_file(),
        "premise: the writer's start lays the program and runs the step in the checkout"
    );
    assert_eq!(listed(&other.0), Vec::<OsString>::new());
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
