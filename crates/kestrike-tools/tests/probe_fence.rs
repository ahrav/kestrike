//! The cases run the tool `probe-fence` of the `kestrike-tools` binary Cargo built for this test
//! executable over a scratch tree whose ledger holds one fence, or two, with stand-in commands,
//! and read the contract's validator for its findings on that fence. A stand-in ends at once,
//! but for the one that writes a gigabyte first and for those that wait on a gate of their case,
//! which the tool stops or the case ends, and among them the one that stops under the tool's
//! trace first.

#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use crate::chaos_receipt_replay::{
    ANSWER, Gate, Judge, adopting, defaulted, finished, started, waited,
};
use crate::host_stop_controller::listing_top;
use crate::paths::tests::Scratch;
use crate::pre_push_checks::push::signal as send;
use crate::restart::{
    bounded, role_needs_its_token, shell_token, shell_word, started_by_shell, try_trace_me,
};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The bound of one run of the tool. A stand-in ends at once, but for the one that writes a
/// gigabyte first and for those that wait on a gate of their case.
const RUN: Duration = Duration::from_secs(60);

const FENCE: &str = "one-fence";
const EXPECT: &str = "is not authorized";
/// The stand-in identity: it makes the file [`ASKED`] and prints its text. Each stand-in's string
/// holds two blanks between its words, so a receipt that records the words joined again records
/// another string than the row's.
const IDENTITY: &str = "/bin/sh  identity.sh";
/// The stand-in probe that is refused: it makes the file [`STARTED`], its refusal stands on its
/// standard error and its other line on its standard output, and it exits 3.
const REFUSED: &str = "/bin/sh  refused.sh";
/// The stand-in probe that goes through: it prints [`EXPECT`] and exits 0.
const THROUGH: &str = "/bin/sh  through.sh";
/// The stand-in identity that prints its text and exits 4.
const FAILED: &str = "/bin/sh  failed.sh";
/// The stand-in identity that prints blanks alone and exits 0.
const SILENT: &str = "/bin/sh  silent.sh";
/// A program that no tree holds.
const ABSENT: &str = "./absent-program";
/// A file its owner may execute and the kernel refuses as no executable: a shell's text with no
/// interpreter line, which a shell would run to an identity's text and status 0.
const UNFORMATTED: &str = "./unformatted";
/// The file [`IDENTITY`] makes in the top level as it starts.
const ASKED: &str = "identity.started";
/// The file [`REFUSED`] makes in the top level as it starts.
const STARTED: &str = "refused.started";
/// The fence's receipt, from the top level.
const PLACE: &str = "chaos/receipts/fences/one-fence.json";
/// The stand-in that makes the file [`ENDED`], prints the row's expected text and ends itself by
/// SIGKILL.
const KILLED: &str = "/bin/sh  killed.sh";
/// The file [`KILLED`] makes in the top level as it starts.
const ENDED: &str = "killed.started";
/// The id of a second fence, which a ledger of one fence does not hold.
const OTHER: &str = "other-fence";
/// The stand-in identity of [`OTHER`]: it makes the file [`OTHER_ASKED`] and prints its text.
const OTHER_IDENTITY: &str = "/bin/sh  other-identity.sh";
/// The stand-in probe of [`OTHER`] that is refused: it makes the file [`OTHER_STARTED`], writes
/// its refusal, which holds [`OTHER_EXPECT`], on its standard output alone and exits 1, the
/// stream and the status of a refusal that the reach probe of a credential fence gives.
const OTHER_REFUSED: &str = "/bin/sh  other-refused.sh";
/// The text the row of [`OTHER`] expects of a refusal, which the probe of [`FENCE`] does not
/// print, as the probe of [`OTHER`] does not print [`EXPECT`].
const OTHER_EXPECT: &str = "has no reach here";
/// The file [`OTHER_IDENTITY`] makes in the top level as it starts.
const OTHER_ASKED: &str = "other-identity.started";
/// The file [`OTHER_REFUSED`] makes in the top level as it starts.
const OTHER_STARTED: &str = "other-refused.started";
/// The receipt of [`OTHER`], from the top level.
const OTHER_PLACE: &str = "chaos/receipts/fences/other-fence.json";
/// The files the stand-ins of both fences make as they start.
const MADE: [&str; 4] = [ASKED, STARTED, OTHER_ASKED, OTHER_STARTED];
/// The receipt the tool writes for [`IDENTITY`] and [`REFUSED`], ahead of and behind the time of
/// its write: sorted keys, two spaces a level and one line feed at the end, the identity's output
/// without the line feed at its end, and the probe's standard output with its standard error
/// behind it.
const RECEIPT: [&str; 2] = [
    r#"{
  "command": "/bin/sh  refused.sh",
  "exit_status": 3,
  "fence": "one-fence",
  "identity": {
    "command": "/bin/sh  identity.sh",
    "output": "unix user stand-in"
  },
  "output": "probed\nstand-in: the caller is not authorized\n",
  "ran": ""#,
    r#"",
  "refused": true
}
"#,
];
/// The form of a receipt's time, with `0` for a digit.
const TIME: &str = "0000-00-00T00:00:00Z";

/// `row_of` is a row of the fence `id` with the three probe texts.
fn row_of(id: &str, identity: &str, command: &str, expect: &str) -> String {
    let stated = r#""text": "The stand-in has no reach.", "enforced_by": "a stand-in""#;
    format!(
        r#"{{"id": "{id}", {stated}, "probe": {{"identity": "{identity}", "command": "{command}", "expect": "{expect}"}}}}"#
    )
}

/// `row` is a row of [`FENCE`] with the three probe texts.
fn row(identity: &str, command: &str, expect: &str) -> String {
    row_of(FENCE, identity, command, expect)
}

/// `other_row` is the row of [`OTHER`] with its own stand-ins.
fn other_row() -> String {
    row_of(OTHER, OTHER_IDENTITY, OTHER_REFUSED, OTHER_EXPECT)
}

/// `listed` is a ledger whose fences are `rows`.
fn listed(rows: &[String]) -> String {
    format!(r#"{{"fences": [{}]}}"#, rows.join(", "))
}

fn ledger(identity: &str, command: &str, expect: &str) -> String {
    listed(&[row(identity, command, expect)])
}

/// `filled` makes `top` a top level whose ledger gives [`FENCE`] the three probe texts, with the
/// stand-ins of both fences beside it and an empty directory for the fences' receipts.
fn filled(top: &Path, identity: &str, command: &str, expect: &str) {
    fs::create_dir_all(top.join("chaos/receipts/fences")).expect("the receipts' directory is made");
    let files = [
        ("chaos/ledger.json", ledger(identity, command, expect)),
        (
            "identity.sh",
            format!(": > {ASKED}\necho 'unix user stand-in'\n"),
        ),
        (
            "refused.sh",
            format!(
                ": > {STARTED}\necho probed\necho 'stand-in: the caller {EXPECT}' >&2\nexit 3\n"
            ),
        ),
        (
            "through.sh",
            format!("echo 'stand-in: no caller {EXPECT}'\n"),
        ),
        (
            "failed.sh",
            "echo 'unix user stand-in'\nexit 4\n".to_owned(),
        ),
        ("silent.sh", "echo '  '\n".to_owned()),
        (
            "killed.sh",
            format!(": > {ENDED}\necho 'stand-in: the caller {EXPECT}'\nkill -KILL $$\n"),
        ),
        (
            "other-identity.sh",
            format!(": > {OTHER_ASKED}\necho 'unix user other stand-in'\n"),
        ),
        (
            "other-refused.sh",
            format!(
                ": > {OTHER_STARTED}\necho 'stand-in: the other caller {OTHER_EXPECT}'\nexit 1\n"
            ),
        ),
    ];
    for (name, text) in files {
        fs::write(top.join(name), text).expect("a file of the tree is written");
    }
    crate::stand_in::executable(&top.join("unformatted"), "echo 'unix user stand-in'\n");
}

/// `tree` makes a top level that is [`filled`] with the three probe texts.
fn tree(identity: &str, command: &str, expect: &str) -> Scratch {
    let scratch = Scratch::within(scratch_root(), "probe-fence");
    filled(&scratch.0, identity, command, expect);
    scratch
}

/// `scripted` writes the text of the stand-in `name` into `top` by a plain write. A row's string
/// names such a file as the argument of the shell it starts, and that shell reads it, so no
/// start takes the file itself.
fn scripted(top: &Path, name: &str, text: &str) {
    fs::write(top.join(name), text).expect("the stand-in is written");
}

/// `probed_at` runs the tool for `fence` with `top` as its top level and `ledger` as the ledger it
/// is given, and returns its ending.
fn probed_at(top: &Path, ledger: &Path, fence: &str) -> Output {
    let mut command = Command::new(BINARY);
    command.arg(top).arg("probe-fence").arg(ledger).arg(fence);
    bounded(command, RUN)
}

/// `probed` runs the tool for `fence` with `top` as its top level and the ledger of `top` named
/// by its whole path, and returns its ending.
fn probed(top: &Path, fence: &str) -> Output {
    probed_at(top, &top.join("chaos/ledger.json"), fence)
}

/// `probed_from` runs the tool for [`FENCE`] with `top` as its top level and `folder` as its
/// working directory, the ledger named from there as the chaos guide's step names it, and
/// returns its ending.
fn probed_from(top: &Path, folder: &Path) -> Output {
    let mut command = Command::new(BINARY);
    command
        .arg(top)
        .arg("probe-fence")
        .arg("chaos/ledger.json")
        .arg(FENCE)
        .current_dir(folder);
    bounded(command, RUN)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("the stream is UTF-8")
}

/// `receipts` is the names of the entries of the fences' receipt directory under `top`.
fn receipts(top: &Path) -> Vec<String> {
    listing_top(&top.join("chaos/receipts/fences"))
}

/// `seeded` puts a receipt of an earlier attempt at `place` under `top`.
fn seeded(top: &Path, place: &str) {
    fs::write(top.join(place), "{}\n").expect("the earlier receipt is written");
}

/// `earlier` puts a receipt of an earlier attempt at the fence's place.
fn earlier(top: &Path) {
    seeded(top, PLACE);
}

/// `kept` is the text at `place` under `top`, which is `{}` and a line feed where a receipt that
/// [`seeded`] put there stands as it was.
fn kept(top: &Path, place: &str) -> Option<String> {
    fs::read_to_string(top.join(place)).ok()
}

/// `made` is the files of [`MADE`] that stand in `top`: one for each stand-in that started there.
fn made(top: &Path) -> Vec<&'static str> {
    let stands = |file: &&str| top.join(file).exists();
    MADE.into_iter().filter(stands).collect()
}

/// `judged` runs the contract's validator over `top` and returns its findings on `fence`, each
/// as its code and its detail. The tree's ledger holds fences alone, so the validator exits 1
/// with findings on the ledger's other sections, which `judged` leaves out with those on the
/// ledger's other fences.
fn judged(top: &Path, fence: &str) -> Vec<String> {
    let args: Vec<OsString> = vec![
        top.join("chaos/ledger.json").into(),
        "--root".into(),
        top.into(),
        "--receipts".into(),
        top.join("chaos/receipts").into(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = kestrike_tools::chaos_contract::entry::run(
        "chaos-validate-contract",
        &args,
        &Vec::new(),
        &mut out,
        &mut err,
    );
    assert_eq!((code, text(&err).as_str()), (1, ""), "the validator judges");
    let row = format!("{fence}: ");
    text(&out)
        .lines()
        .filter_map(|line| line.strip_prefix(&row).map(str::to_owned))
        .collect()
}

/// `command` is the tool's command as a caller writes it: the launcher's words and, behind them,
/// the words of the usage line that the tool writes for a start with no ledger and no fence.
fn command(top: &Path) -> String {
    let mut bare = Command::new(BINARY);
    bare.arg(top).arg("probe-fence");
    let ran = bounded(bare, RUN);
    let line = text(&ran.stderr);
    assert_eq!(
        (ran.status.code(), text(&ran.stdout).as_str()),
        (Some(2), ""),
        "{line}"
    );
    let words = line
        .strip_prefix("usage: ")
        .and_then(|rest| rest.strip_suffix('\n'));
    let words = words.expect("a start with no ledger and no fence writes the usage line");
    format!("bash scripts/tool.sh {words}")
}

const NONE: [&str; 0] = [];

/// Whether `cause` is one line behind the tool's name.
fn one_line(cause: &str) -> bool {
    cause.starts_with("probe-fence: ") && cause.ends_with('\n') && cause.lines().count() == 1
}

/// `stopped` holds a run to its exit status and to one line of cause on standard error, behind
/// the tool's name, with nothing on standard output.
#[track_caller]
fn stopped(ran: &Output, code: i32, row: &str) {
    let cause = text(&ran.stderr);
    assert_eq!(
        (ran.status.code(), text(&ran.stdout).as_str()),
        (Some(code), ""),
        "{row}: {cause}"
    );
    assert!(one_line(&cause), "{row}: {cause}");
}

/// `ended` holds a run to [`stopped`] and to no entry in the fences' receipt directory.
#[track_caller]
fn ended(ran: &Output, top: &Path, code: i32, row: &str) {
    stopped(ran, code, row);
    assert_eq!(receipts(top), NONE, "{row}");
}

/// A receipt the tool writes records its row's two strings and a refusal. The validator, which
/// states the fence's probe missing ahead of the run, states no finding on the fence behind it:
/// it reads the receipt at the fence's place, holds both recorded strings to the row's, and
/// finds the row's expected text in the recorded output, which the stand-in wrote on its
/// standard error. The finding of a missing probe tells its reader what to run, so it holds
/// [`command`], the launcher's words with the words of the tool's own usage line: a finding
/// that names a program the tree does not hold lacks them. The receipt's text is [`RECEIPT`]
/// around a time of the form [`TIME`], which the validator's reading alone does not hold: it
/// takes an identity's output with its line feed and a receipt of another layout. The tool's one
/// line on standard output names the fence.
#[test]
fn a_receipt_the_tool_writes_passes_the_validator_s_check_of_its_fence() {
    let tree = tree(IDENTITY, REFUSED, EXPECT);
    let command = command(&tree.0);
    let missing = judged(&tree.0, FENCE);
    assert!(
        matches!(
            &missing[..],
            [finding] if finding.starts_with("probe-missing: ") && finding.contains(&command)
        ),
        "{missing:?} names {command}"
    );
    let ran = probed(&tree.0, FENCE);
    assert_eq!(
        (ran.status.code(), text(&ran.stderr).as_str()),
        (Some(0), "")
    );
    let line = text(&ran.stdout);
    assert!(
        line.starts_with("one-fence: ") && line.ends_with('\n') && line.lines().count() == 1,
        "{line}"
    );
    assert_eq!(receipts(&tree.0), ["one-fence.json"]);
    assert!(
        tree.0.join(STARTED).exists(),
        "the probe that ran left its file"
    );
    let written = fs::read_to_string(tree.0.join(PLACE)).expect("the receipt reads");
    let time = written
        .strip_prefix(RECEIPT[0])
        .and_then(|rest| rest.strip_suffix(RECEIPT[1]));
    let formed = |time: &str| {
        let digit = |(byte, form): (u8, u8)| match form {
            b'0' => byte.is_ascii_digit(),
            _ => byte == form,
        };
        time.len() == TIME.len() && time.bytes().zip(TIME.bytes()).all(digit)
    };
    assert!(time.is_some_and(formed), "{written}");
    assert_eq!(judged(&tree.0, FENCE), NONE);
}

/// The control of the case above: with the row's probe string changed behind the tool's write,
/// the validator states the receipt stale, so its silence there is a judgment of the strings
/// the receipt records.
#[test]
fn a_receipt_for_another_command_than_its_row_s_reads_stale() {
    let tree = tree(IDENTITY, REFUSED, EXPECT);
    assert_eq!(probed(&tree.0, FENCE).status.code(), Some(0));
    let changed = ledger(IDENTITY, THROUGH, EXPECT);
    fs::write(tree.0.join("chaos/ledger.json"), changed).expect("the ledger is written");
    assert_eq!(
        judged(&tree.0, FENCE),
        ["stale-probe: the probe receipt is for another command than the row's"]
    );
}

/// The tool removes the fence's receipt ahead of its commands, so a receipt stands for the last
/// attempt alone: behind a probe that is not refused the fence has none, and the validator
/// states its probe missing. The stand-in exits 0 with the row's expected text in its output,
/// which a judgment by the text alone would record as a refusal. The line of cause holds what
/// the probe printed: the stand-in's words ahead of the expected text stand in it, which a line
/// that states the status and the expected text alone lacks.
#[test]
fn a_probe_that_is_not_refused_leaves_no_earlier_receipt() {
    let tree = tree(IDENTITY, THROUGH, EXPECT);
    earlier(&tree.0);
    let ran = probed(&tree.0, FENCE);
    ended(&ran, &tree.0, 1, "a probe that exits 0");
    let cause = text(&ran.stderr);
    assert!(cause.contains("stand-in: no caller "), "{cause}");
    let missing = judged(&tree.0, FENCE);
    assert!(
        matches!(&missing[..], [finding] if finding.starts_with("probe-missing: ")),
        "{missing:?}"
    );
}

/// A fence the ledger does not hold ends the tool with status 2, and a probe that exits 0 with
/// status 1: each with one line of cause and no receipt, a receipt that records the probe as not
/// refused included.
#[test]
fn an_unknown_fence_and_a_probe_that_exits_0_each_end_with_one_line_and_no_receipt() {
    let rows = [
        ("an unknown fence", REFUSED, "other-fence", 2),
        ("a probe that exits 0", THROUGH, FENCE, 1),
    ];
    for (row, command, fence, code) in rows {
        let tree = tree(IDENTITY, command, EXPECT);
        ended(&probed(&tree.0, fence), &tree.0, code, row);
    }
}

/// A command that cannot start, and an identity that exits with another status than 0 or prints
/// no text, each end the tool with status 2, one line of cause and no receipt. A missing program
/// stands as the identity's string and as the probe's, in a row that expects the system's words
/// for it, which a start through a shell would give beside a status other than 0 and so record
/// as a refusal. Behind a failed or a silent identity stands the probe that is refused. A tool
/// that started it would record it: behind the silent identity with an identity the validator
/// does not take, and behind the failed one with a text the validator takes, since the
/// validator reads an identity's text and no status of it. Each row
/// starts over a receipt of an earlier attempt, which is gone behind it: these endings stand
/// behind the tool's removal. No row starts the probe that is refused: the file it makes as it
/// starts is absent, where a tool that judged the identity behind both commands would leave it.
/// A file the kernel refuses as no executable stands as each string too: a start that hands such
/// a file to a shell, as the C library's search does behind a failed `execve`, runs its text,
/// which as the identity lets the refused probe through to a receipt and as the probe ends the
/// tool with status 1. The line of a failed and of a silent identity holds what the identity
/// printed, cut as a receipt cuts it and with the white space at its ends, which a receipt
/// strips, in the escaped form that keeps it one line: the failed
/// identity's text and the silent one's blanks, each with its line feed as `\n`.
#[test]
fn a_command_that_cannot_start_and_an_identity_that_fails_each_end_with_no_receipt() {
    let missing = "No such file or directory";
    let rows = [
        (
            "the identity's string names no program",
            ABSENT,
            REFUSED,
            missing,
        ),
        (
            "the probe's string names no program",
            IDENTITY,
            ABSENT,
            missing,
        ),
        ("an identity that exits 4", FAILED, REFUSED, EXPECT),
        (
            "an identity that prints blanks alone",
            SILENT,
            REFUSED,
            EXPECT,
        ),
        (
            "the identity's string names a file the kernel refuses",
            UNFORMATTED,
            REFUSED,
            EXPECT,
        ),
        (
            "the probe's string names a file the kernel refuses",
            IDENTITY,
            UNFORMATTED,
            EXPECT,
        ),
    ];
    let lines = [(FAILED, r"'unix user stand-in\n'"), (SILENT, r"'  \n'")];
    for (row, identity, command, expect) in rows {
        let tree = tree(identity, command, expect);
        earlier(&tree.0);
        let ran = probed(&tree.0, FENCE);
        ended(&ran, &tree.0, 2, row);
        assert!(!tree.0.join(STARTED).exists(), "{row}: the probe started");
        let cause = text(&ran.stderr);
        for (failed, printed) in lines {
            assert!(
                identity != failed || cause.contains(printed),
                "{row}: {cause}"
            );
        }
    }
}

/// The tool reads a refusal from the output a receipt keeps, its first 4,000 code points, where
/// the validator reads it. The stand-in writes a filler of two-byte characters on its standard
/// output and the row's expected text on its standard error, and exits 3. Where the text ends
/// on the 4,000th code point the tool writes a receipt and the validator states no finding on
/// the fence; where it ends one code point later the probe was not refused, and a judgment on
/// the whole output would write a receipt whose kept output lacks the text. The filler holds
/// two bytes a code point, so a cut at 4,000 bytes keeps none of the text in either run. The
/// stand-in writes more behind the expected text, and the output that the receipt of the first
/// run stores ends with the expected text: a tool that judges the first 4,000 code points and
/// stores more, the whole output or a few code points past the cut, stores what stands behind
/// that text.
#[test]
fn a_refusal_is_read_from_the_output_a_receipt_keeps() {
    let fits = 4000 - EXPECT.len();
    let tree = tree(IDENTITY, "/bin/sh  long.sh", EXPECT);
    let script = format!("/bin/cat filler\nprintf '{EXPECT} beyond the cut' >&2\nexit 3\n");
    scripted(&tree.0, "long.sh", &script);
    let written = |filled: usize| {
        fs::write(tree.0.join("filler"), "\u{e9}".repeat(filled)).expect("the filler is written");
    };
    written(fits);
    assert_eq!(probed(&tree.0, FENCE).status.code(), Some(0));
    assert_eq!(judged(&tree.0, FENCE), NONE);
    let stored = kept(&tree.0, PLACE).expect("the receipt reads");
    let output = stored
        .lines()
        .find(|line| line.starts_with("  \"output\": "));
    let output = output.expect("the receipt holds the probe's output");
    assert!(output.ends_with(&format!("{EXPECT}\",")), "{output}");
    written(fits + 1);
    let row = "a refusal that ends behind the kept output";
    ended(&probed(&tree.0, FENCE), &tree.0, 1, row);
}

/// The address space of the tool in the case of a stand-in that writes a gigabyte: half of what
/// the stand-in writes.
const SPACE: u64 = 512 << 20;

/// The tool keeps the first 16,000 bytes of each of a command's streams and reads the rest to
/// the stream's end without keeping it. The stand-in writes a gigabyte of one code point of four
/// bytes, U+1F512 with no line end, on its standard output, then a line on its standard error,
/// and exits 3, and the row expects two of that code point. The tool, started in an address
/// space of half a gigabyte, ends with status 0 behind a receipt on which the validator states
/// no finding and whose output is the stand-in's first 4,000 code points, its first 16,000
/// bytes, with nothing of the line that stands behind the gigabyte. A tool that keeps a stream
/// whole until its command ends has no room for the gigabyte and ends at a failed allocation
/// with no receipt. A tool that keeps fewer bytes of a stream than four for each code point of
/// a receipt records fewer than 4,000 of these code points.
#[test]
fn a_command_that_writes_a_gigabyte_is_recorded_by_the_first_bytes_the_tool_keeps() {
    let tree = tree(IDENTITY, "/bin/sh  flood.sh", "\u{1f512}\u{1f512}");
    let script = "yes \u{1f512} | tr -d '\\n' | head -c 1073741824\n\
                  echo 'stand-in: denied' >&2\nexit 3\n";
    scripted(&tree.0, "flood.sh", script);
    let mut command = Command::new(BINARY);
    command
        .arg(&tree.0)
        .arg("probe-fence")
        .arg(tree.0.join("chaos/ledger.json"))
        .arg(FENCE);
    // SAFETY: between `fork` and `execve` the closure makes one system call, `setrlimit64`, on
    // a limit of its own stack, and allocates nothing.
    unsafe {
        command.pre_exec(|| {
            let limit = libc::rlimit64 {
                rlim_cur: SPACE,
                rlim_max: SPACE,
            };
            match libc::setrlimit64(libc::RLIMIT_AS, &limit) {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        });
    }
    let ran = bounded(command, RUN);
    assert_eq!(
        (ran.status.code(), text(&ran.stderr).as_str()),
        (Some(0), ""),
        "the tool under an address space of {SPACE} bytes ended as {:?}",
        ran.status
    );
    assert_eq!(judged(&tree.0, FENCE), NONE);
    let stored = kept(&tree.0, PLACE).expect("the receipt reads");
    let output = stored
        .lines()
        .find(|line| line.starts_with("  \"output\": "));
    let first = format!("  \"output\": \"{}\",", "\\ud83d\\udd12".repeat(4000));
    assert!(
        output == Some(first.as_str()),
        "the receipt's output is a line of {:?} bytes, where the first 4,000 code points make one of {}",
        output.map(str::len),
        first.len()
    );
}

/// The tool takes the receipt's directory at its place alone: under `chaos/receipts/` of its top,
/// with no link on the way down to it. Where the fences' directory is a link to a directory
/// outside the tree that holds a receipt of an earlier attempt, and where the tree holds no
/// fences' directory, the tool ends with status 2 and one line ahead of its removal and of both
/// commands: the file behind the link stands as it was, and neither stand-in made its file. A
/// tool that removes by name takes the file behind the link away ahead of the identity and
/// writes its receipt there, and in a tree with no such directory it starts both commands.
#[test]
fn a_fences_directory_that_is_a_link_or_absent_ends_the_tool_ahead_of_both_commands() {
    let outside = Scratch::within(scratch_root(), "probe-fence-outside");
    let behind = outside.0.join("one-fence.json");
    fs::write(&behind, "{}\n").expect("the receipt behind the link is written");
    let rows = [
        ("a link at the fences' directory", true),
        ("no fences' directory", false),
    ];
    for (row, linked) in rows {
        let tree = tree(IDENTITY, REFUSED, EXPECT);
        let fences = tree.0.join("chaos/receipts/fences");
        fs::remove_dir(&fences).expect("the empty directory is removed");
        if linked {
            symlink(&outside.0, &fences).expect("the link is made");
        }
        stopped(&probed(&tree.0, FENCE), 2, row);
        let kept = fs::read_to_string(&behind).ok();
        assert_eq!(kept.as_deref(), Some("{}\n"), "{row}");
        for made in [ASKED, STARTED] {
            assert!(!tree.0.join(made).exists(), "{row}: {made}");
        }
    }
}

/// The tool takes its row from the ledger of the checkout it is started from and from no other:
/// the ledger it is given is that checkout's own `chaos/ledger.json`. Two tops hold the same
/// valid row and the same stand-ins. With the first as the tool's top and the second as its
/// working directory, the ledger's relative name leads to the second top's file, and the tool
/// ends with status 2 and one line ahead of its removal and of both commands: each top's earlier
/// receipt holds its bytes, and neither stand-in made its file in either top. A tool that reads
/// the ledger where its argument leads starts that row in the first top and replaces the receipt
/// there. Started in its own top, the same name leads to that top's ledger, and the tool starts
/// the probe and records its refusal.
#[test]
fn a_ledger_of_another_checkout_ends_the_tool_ahead_of_both_commands() {
    let own = tree(IDENTITY, REFUSED, EXPECT);
    let other = tree(IDENTITY, REFUSED, EXPECT);
    earlier(&own.0);
    earlier(&other.0);
    let name = "the ledger of another top";
    stopped(&probed_from(&own.0, &other.0), 2, name);
    for top in [&own.0, &other.0] {
        assert_eq!(kept(top, PLACE).as_deref(), Some("{}\n"), "{name}");
        assert_eq!(made(top), NONE, "{name}");
    }
    assert_eq!(probed_from(&own.0, &own.0).status.code(), Some(0));
    assert!(own.0.join(STARTED).exists(), "the top's own ledger");
    assert_eq!(receipts(&own.0), ["one-fence.json"]);
}

/// The tool starts the one row of the ledger's list that holds the fence's id. Where the list
/// holds the id twice, with a valid refusing row last or with two rows alike, the tool ends with
/// status 2 and one line ahead of its removal and of both commands: the earlier receipt holds
/// its bytes, and neither stand-in made its file. A tool that takes the last row of an id starts
/// it and records its refusal.
#[test]
fn a_fence_id_that_stands_twice_ends_the_tool_ahead_of_both_commands() {
    let refusing = row(IDENTITY, REFUSED, EXPECT);
    let lists = [
        (
            "another row ahead of a refusing one",
            row(IDENTITY, THROUGH, EXPECT),
        ),
        ("two rows alike", refusing.clone()),
    ];
    for (name, first) in lists {
        let tree = tree(IDENTITY, REFUSED, EXPECT);
        let twice = listed(&[first, refusing.clone()]);
        fs::write(tree.0.join("chaos/ledger.json"), twice).expect("the ledger is written");
        earlier(&tree.0);
        stopped(&probed(&tree.0, FENCE), 2, name);
        let kept = fs::read_to_string(tree.0.join(PLACE)).ok();
        assert_eq!(kept.as_deref(), Some("{}\n"), "{name}");
        for made in [ASKED, STARTED] {
            assert!(!tree.0.join(made).exists(), "{name}: {made}");
        }
    }
}

/// A refusal and an identity are read from an exit status, and a command that a signal ended has
/// none. The stand-in prints the row's expected text and ends itself by SIGKILL. As the probe it
/// ends the tool with status 2, one line that names the signal and no receipt, with the earlier
/// receipt gone: a tool that reads the signal's number as a status other than 0 records a
/// refusal that did not happen. As the identity it ends the tool so as well, ahead of the probe
/// that is refused, which does not start.
#[test]
fn a_command_that_a_signal_ended_ends_the_tool_with_no_receipt() {
    let rows = [
        ("a probe that a signal ended", IDENTITY, KILLED),
        ("an identity that a signal ended", KILLED, REFUSED),
    ];
    for (row, identity, command) in rows {
        let tree = tree(identity, command, EXPECT);
        earlier(&tree.0);
        let ran = probed(&tree.0, FENCE);
        ended(&ran, &tree.0, 2, row);
        let cause = text(&ran.stderr);
        let named = format!("signal {} ", libc::SIGKILL);
        assert!(cause.contains(&named), "{row}: {cause}");
        assert!(tree.0.join(ENDED).exists(), "{row}: the stand-in started");
        assert!(!tree.0.join(STARTED).exists(), "{row}: the probe started");
    }
}

/// The variable that names the traced stand-in's directory to it.
const TRACED_AT: &str = "PROBE_FENCE_TRACED";
/// The file of that directory that takes the stand-in's process record, which the case makes.
const RECORD: &str = "record";
/// The file of that directory that the traced stand-in makes once it runs on behind its stop.
const RAN_ON: &str = "record.ran";
/// The case's gate in that directory, on which the traced stand-in then waits.
const GATE: &str = "record.gate";
/// The file of that directory in which the stand-in leaves the refusal of a host that lets no
/// child be traced by its parent.
const UNTRACED: &str = "record.untraced";
const NO_RECORD: &str = "the case made the file of the stand-in's record";

fn traced_case() -> String {
    let name = "a_stand_in_prints_the_expected_text_and_stops_under_its_starter_s_trace";
    crate::case_id(module_path!(), name)
}

/// `traced_wrapper` is the text of the shell stand-in of the traced probe: it names `place` in
/// [`TRACED_AT`] and the record's file there in `MARK`, leaves the shell's token in `place` and
/// replaces the shell with the test executable's case of the traced stand-in.
fn traced_wrapper(place: &Path) -> String {
    format!(
        "{TRACED_AT}={}\nMARK={}\nexport {TRACED_AT} MARK\n{}exec {} --exact {} --nocapture --test-threads 1\n",
        shell_word(place),
        shell_word(&place.join(RECORD)),
        shell_token(TRACED_AT),
        shell_word(&std::env::current_exe().expect("the test executable")),
        traced_case()
    )
}

/// A process that claimed the wrapper's token writes its `/proc` record into the file the case
/// made, prints the row's expected text, makes its parent its tracer and replaces itself with a
/// shell whose two streams are the null device, which makes the file [`RAN_ON`] and waits for a
/// line of the case's gate, [`GATE`]. The `execve` of a traced process stops it with SIGTRAP,
/// which the stand-in sets to be ignored first: the stop is reported to the tracer all the
/// same, and the shell runs on once its tracer has ended, so its file shows that it did. Where
/// the host refuses the request to be traced, as under the Yama scope 3, a security module's
/// policy or a system call filter, the stand-in leaves the refusal in the file [`UNTRACED`] and
/// returns. Every other process returns at once.
#[test]
fn a_stand_in_prints_the_expected_text_and_stops_under_its_starter_s_trace() {
    let Some(place) = started_by_shell(TRACED_AT) else {
        return;
    };
    let mut record = OpenOptions::new()
        .write(true)
        .open(place.join(RECORD))
        .expect(NO_RECORD);
    let stat = fs::read("/proc/self/stat").expect("the stand-in's record reads");
    record.write_all(&stat).expect("the record is written");
    drop(record);
    let mut out = std::io::stdout();
    writeln!(out, "stand-in: the caller {EXPECT}")
        .and_then(|()| out.flush())
        .expect("the text is printed");
    // SAFETY: `signal` takes the signal and the action by value.
    let ignored = unsafe { libc::signal(libc::SIGTRAP, libc::SIG_IGN) };
    assert_ne!(
        ignored,
        libc::SIG_ERR,
        "{}",
        std::io::Error::last_os_error()
    );
    match try_trace_me() {
        Ok(()) => {}
        Err(refusal)
            if matches!(
                refusal.raw_os_error(),
                Some(libc::EPERM | libc::EACCES | libc::ENOSYS)
            ) =>
        {
            fs::write(place.join(UNTRACED), refusal.to_string()).expect("the refusal is written");
            return;
        }
        Err(other) => panic!("the starter traces the stand-in: {other}"),
    }
    let mut held = Command::new("/bin/sh");
    held.arg("-c")
        .arg(r#": > "$MARK.ran"; read -r line < "$MARK.gate""#)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    panic!("the stand-in is replaced: {}", held.exec());
}

#[test]
fn only_a_claimed_wrapper_start_plays_the_traced_stand_in() {
    role_needs_its_token(&traced_case(), &[TRACED_AT], TRACED_AT, NO_RECORD);
}

/// A command that makes the tool its tracer, closes both streams and stops reads to the shared
/// capture as ended, with a status that holds no exit code. The stand-in prints the row's
/// expected text ahead of its stop. The tool ends with status 2, one line that names the stop's
/// signal and no receipt, with the earlier receipt gone: a tool that reads the stop's signal as
/// a status other than 0 records a refusal with that child alive. The tool leaves the stopped
/// child, which runs on behind the tool's end: it makes its file and then waits on a gate the
/// case holds. The case waits for that file inside the bound of a wait, ten seconds, so a child
/// that stayed stopped or was ended fails it; it holds the child by a process descriptor, reads
/// through it that it runs, and ends it. The gate is declared ahead of the tool's start, so a
/// case that fails ahead of the child's guard drops it, which ends the read of a child that
/// waits on it; a child that found the gate's name ahead of the drop and opens it behind the
/// close waits on, as the gate's text states. On a host that refuses
/// the stand-in's request to be traced the case holds nothing: it prints the refusal and
/// returns, as the pre-push cases that stop a tool by a trace do.
#[test]
fn a_command_that_stops_under_the_tool_s_trace_ends_the_tool_with_no_receipt() {
    adopting();
    let tree = tree(IDENTITY, "/bin/sh  traced.sh", EXPECT);
    let place = tree.0.join("traced");
    fs::create_dir(&place).expect("the stand-in's directory is made");
    fs::write(place.join(RECORD), "").expect("the record's file is made");
    scripted(&tree.0, "traced.sh", &traced_wrapper(&place));
    earlier(&tree.0);
    let _gate = Gate::at(&place.join(GATE));
    let ran = probed(&tree.0, FENCE);
    if let Ok(refusal) = fs::read_to_string(place.join(UNTRACED)) {
        println!(
            "skipped: this host refuses a child's request to be traced by its parent ({refusal}), \
             and the case stops the stand-in by that trace"
        );
        return;
    }
    let child = Judge::published(&place.join(RECORD));
    let row = "a probe that stops under the tool's trace";
    ended(&ran, &tree.0, 2, row);
    let cause = text(&ran.stderr);
    let named = format!("signal {} stopped ", libc::SIGTRAP);
    assert!(cause.contains(&named), "{cause}");
    assert!(
        waited(|| place.join(RAN_ON).exists()),
        "the child the tool traced runs on behind the tool's end"
    );
    assert!(child.running(), "the child waits on the case's gate");
    assert!(child.kill(), "the case ends the child");
}

/// A SIGTERM, SIGINT or SIGHUP that reaches the tool while its probe waits ends the tool with
/// status 128 plus the signal's number and one line of cause, inside the bound of a wait, ten
/// seconds, which stands below the tool's own 120 seconds on a command, with
/// no entry in the fences' receipt directory, where a receipt of an earlier attempt stood ahead
/// of the run. The line names the signal and does not read `ahead of its removal`, the words by
/// which the chaos guide tells an ending that left the earlier receipt. The command the tool
/// started no longer runs. The stand-in probe writes its own
/// `/proc` record to a marker and waits for a line of the case's gate, which the case never
/// writes; a case that fails ahead of the stand-in's guard drops the gate, which ends the
/// read of a stand-in that waits on it, and a stand-in that found the gate's name ahead of the
/// drop and opens it behind the close waits on, as the gate's text states. The case opens a
/// process descriptor on the id of that record while the stand-in waits, and holds the descriptor
/// to a process that carries the case's marker in its environment and whose record names the
/// tool as its parent. A process descriptor names one process for good, so the answer the case
/// reads through it behind the tool's end, that the process is reaped, is that stand-in's, and no
/// process that takes its id later can give or withhold it. A tool with no handler ends by the
/// signal with no status and leaves the stand-in waiting, and a tool that ends its probe only
/// at its own limit ends behind the wait.
#[test]
fn a_signal_to_the_tool_ends_the_command_it_started_and_leaves_no_receipt() {
    adopting();
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        let tree = tree(IDENTITY, "/bin/sh  gated.sh", EXPECT);
        scripted(&tree.0, "gated.sh", ANSWER);
        earlier(&tree.0);
        let mark = tree.0.join("gated.record");
        let mut command = Command::new(BINARY);
        command
            .arg(&tree.0)
            .arg("probe-fence")
            .arg(tree.0.join("chaos/ledger.json"))
            .arg(FENCE)
            .env("MARK", &mark)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        defaulted(&mut command, &[libc::SIGINT, libc::SIGTERM, libc::SIGHUP]);
        // The gate and the stand-in's guard are declared ahead of the tool's, so a failing arm
        // drops the tool first, the stand-in behind it, and the gate last, whose drop ends the
        // read of a stand-in that waits on it with no guard yet.
        let _gate = Gate::at(&tree.0.join("gated.record.gate"));
        let waiting;
        let tool = started(&mut command);
        waiting = Judge::published(&mark);
        assert!(
            waiting.child_of(tool.id()),
            "signal {signal}: the record at the marker is that of a child of the tool"
        );
        let ending = tool.pinned();
        send(tool.id(), signal);
        assert!(
            waited(|| ending.ended()),
            "signal {signal}: the tool ends inside the bound"
        );
        let run = finished(tool);
        let cause = run.stderr.as_str();
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (Some(128 + signal), ""),
            "signal {signal}: {cause}"
        );
        assert!(one_line(cause), "signal {signal}: {cause}");
        let named = format!("signal {signal} ");
        assert!(
            cause.contains(&named) && !cause.contains("ahead of its removal"),
            "signal {signal}: {cause}"
        );
        assert_eq!(receipts(&tree.0), NONE, "signal {signal}");
        assert!(waiting.reaped(), "signal {signal}: the stand-in is reaped");
    }
}

/// `queued` is the count of bytes that wait in the pipe of `reader`.
fn queued(reader: &io::PipeReader) -> usize {
    let mut count: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes one `c_int` through the pointer, which names a local that
    // outlives the call, and `reader` keeps the descriptor open.
    let read = unsafe { libc::ioctl(reader.as_raw_fd(), libc::FIONREAD, &raw mut count) };
    assert_eq!(read, 0, "{}", io::Error::last_os_error());
    usize::try_from(count).expect("a count of bytes")
}

/// A signal ends the tool also where its line waits on a stream that takes nothing. The tool's
/// standard error is a pipe that the case filled. The identity stand-in publishes
/// its `/proc` record and waits for a line of the case's gate, which the case never writes, and
/// a SIGTERM reaches the tool while it waits. Where the case reads nothing from the pipe, the
/// tool ends inside the bound of a wait with status 128 plus the signal's number, nothing on
/// standard output and no entry in the fences' receipt directory; the stand-in is reaped, the
/// probe that is refused does not start, and
/// the pipe holds the filler alone: the tool dropped its line. In the control the case reads
/// the filler ahead of the signal, and the tool ends with the same status and its one line in
/// the pipe. A tool whose line goes through a write that retries an interrupted call reaps its
/// command and does not end in the first row, since its handlers only record the signal, and a
/// tool that goes on to its probe behind an identity the signal ended starts it in both rows.
#[test]
fn a_signal_ends_the_tool_whose_line_waits_on_a_pipe_that_takes_nothing() {
    adopting();
    for (row, read) in [
        ("a pipe that takes nothing", false),
        ("a pipe the case reads", true),
    ] {
        let tree = tree("/bin/sh  gated.sh", REFUSED, EXPECT);
        scripted(&tree.0, "gated.sh", ANSWER);
        earlier(&tree.0);
        let mark = tree.0.join("gated.record");
        let (mut reader, writer) = io::pipe().expect("the pipe is made");
        // A second open of the writing end, which does not block, fills the pipe until it takes
        // no further byte, so the end the tool takes blocks and finds no room.
        let filler = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(format!("/proc/self/fd/{}", writer.as_raw_fd()))
            .expect("the pipe's writing end opens again");
        let size = crate::pre_push_checks::push::filled(&filler);
        drop(filler);
        let mut command = Command::new(BINARY);
        command
            .arg(&tree.0)
            .arg("probe-fence")
            .arg(tree.0.join("chaos/ledger.json"))
            .arg(FENCE)
            .env("MARK", &mark)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(writer);
        defaulted(&mut command, &[libc::SIGINT, libc::SIGTERM, libc::SIGHUP]);
        // The gate and the stand-in's guard are declared ahead of the tool's, so a failing row
        // drops the tool first, the stand-in behind it, and the gate last, whose drop ends the
        // read of a stand-in that waits on it with no guard.
        let _gate = Gate::at(&tree.0.join("gated.record.gate"));
        let waiting;
        let tool = started(&mut command);
        // The command holds the case's copy of the pipe's writing end.
        drop(command);
        waiting = Judge::published(&mark);
        assert!(
            waiting.child_of(tool.id()),
            "{row}: the record at the marker is that of a child of the tool"
        );
        if read {
            let mut filler = vec![0; size];
            reader.read_exact(&mut filler).expect("the filler reads");
        }
        let ending = tool.pinned();
        send(tool.id(), libc::SIGTERM);
        assert!(
            waited(|| ending.ended()),
            "{row}: the tool ends inside the bound"
        );
        let run = finished(tool);
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (Some(128 + libc::SIGTERM), ""),
            "{row}"
        );
        assert_eq!(receipts(&tree.0), NONE, "{row}");
        assert!(waiting.reaped(), "{row}: the identity is reaped");
        assert_eq!(made(&tree.0), NONE, "{row}: the probe started");
        let held = queued(&reader);
        if read {
            let mut line = vec![0; held];
            reader.read_exact(&mut line).expect("the tool's line reads");
            let cause = text(&line);
            assert!(one_line(&cause), "{row}: {cause}");
            let named = format!("signal {} ", libc::SIGTERM);
            assert!(cause.contains(&named), "{row}: {cause}");
        } else {
            assert_eq!(held, size, "{row}: the pipe holds the filler alone");
        }
    }
}

/// A line for a full pipe waits for room on a second open of the pipe that does not block, and the
/// caller's descriptor keeps its mode. The case fills the pipe that is the tool's standard error ahead
/// of a start with no ledger and no fence. Once the case reads the filler, the pipe takes the usage
/// line and the tool exits 2. A tool that polls its caller's descriptor and then writes it can sleep in
/// that write where another writer fills the pipe between the two.
#[test]
fn a_line_for_a_full_pipe_waits_on_a_second_open_of_the_pipe() {
    let mut command = Command::new(BINARY);
    command
        .args([".", "probe-fence"])
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    assert_eq!(
        crate::chaos_receipt_replay::streams::line_behind_a_full_pipe(&mut command),
        (Some(2), "usage: probe-fence LEDGER FENCE\n".to_owned())
    );
}

/// The line of a probe that was not refused holds what the probe printed, as a receipt keeps it:
/// its standard output with its standard error behind it, in the escaped form that keeps the line
/// one line. The stand-in writes one line on its standard error, then one on its standard
/// output, neither with the row's expected text, and exits 3. The tool ends with status 1, and
/// its line holds the two lines in the receipt's order, each line feed as `\n`, between the
/// quotes of the escaped form.
#[test]
fn the_line_of_a_probe_that_is_not_refused_holds_both_streams_as_a_receipt_keeps_them() {
    let tree = tree(IDENTITY, "/bin/sh  streams.sh", EXPECT);
    let script = "echo 'stand-in: denied' >&2\necho probed\nexit 3\n";
    scripted(&tree.0, "streams.sh", script);
    let ran = probed(&tree.0, FENCE);
    ended(&ran, &tree.0, 1, "a probe that exits 3 without the text");
    let cause = text(&ran.stderr);
    assert!(cause.contains(r"'probed\nstand-in: denied\n'"), "{cause}");
}

/// The file the watching identity makes where the fence's receipt stands as it starts.
const STOOD: &str = "receipt.stood";

/// The earlier receipt is gone when the first command starts, and not only behind the commands.
/// The identity stand-in makes the file [`ASKED`] and, where the fence's receipt stands as it
/// starts, the file [`STOOD`]. Behind a run over a receipt of an earlier attempt the first file
/// stands and the second is absent: a tool that removes the earlier receipt at its endings,
/// behind the commands, starts the identity over it. In the control the case starts the
/// stand-in itself over the receipt the tool wrote, and the stand-in makes the second file.
#[test]
fn the_earlier_receipt_is_gone_when_the_identity_starts() {
    let tree = tree("/bin/sh  watching.sh", REFUSED, EXPECT);
    let script = format!(": > {ASKED}\n[ -e {PLACE} ] && : > {STOOD}\necho 'unix user stand-in'\n");
    scripted(&tree.0, "watching.sh", &script);
    earlier(&tree.0);
    assert_eq!(probed(&tree.0, FENCE).status.code(), Some(0));
    assert!(tree.0.join(ASKED).exists(), "the identity started");
    assert!(
        !tree.0.join(STOOD).exists(),
        "the identity started over the earlier receipt"
    );
    let mut control = Command::new("/bin/sh");
    control.arg("watching.sh").current_dir(&tree.0);
    assert!(bounded(control, RUN).status.success());
    assert!(
        tree.0.join(STOOD).exists(),
        "the stand-in makes its file over a receipt that stands"
    );
}

/// A fence the ledger does not hold ends the tool ahead of its removal: a receipt that stands
/// under the name the unknown id would take holds its bytes behind the refusal, and neither
/// stand-in made its file. A tool that removes the receipt of the id it is given ahead of its
/// read of the row takes that receipt away.
#[test]
fn an_unknown_fence_leaves_a_receipt_under_its_name_as_it_stands() {
    let tree = tree(IDENTITY, REFUSED, EXPECT);
    seeded(&tree.0, OTHER_PLACE);
    let name = "an unknown fence over a receipt under its name";
    stopped(&probed(&tree.0, OTHER), 2, name);
    assert_eq!(kept(&tree.0, OTHER_PLACE).as_deref(), Some("{}\n"));
    assert_eq!(made(&tree.0), NONE);
}

/// The tool judges the place of the receipts' directory a second time, ahead of its write. The
/// stand-in probe puts a link in the place of the fences' directory, writes the row's expected
/// text and exits 3. In the first row it removes the directory, which the tool's removal left
/// empty, and links its name to a directory outside the tree. In the second it moves the
/// directory aside and links its name to it, so the directory behind the link is the one the
/// tool's removal was synced through. The tool ends with status 2 and one line in both; the
/// link stands, and the directory behind it holds no entry. A tool that judges the place ahead
/// of its removal alone writes the receipt behind the link and ends with status 0. So does, in
/// the second row, a tool whose second judgment follows the link and holds the directory
/// behind it to the first by device and inode alone.
#[test]
fn a_fences_directory_put_behind_a_link_while_the_probe_runs_takes_no_receipt() {
    let outside = Scratch::within(scratch_root(), "probe-fence-outside");
    let (fences, aside) = ("chaos/receipts/fences", "chaos/receipts/aside");
    let rows = [
        (
            "a link to a directory outside the tree",
            format!(
                "/bin/rmdir {fences} && /bin/ln -s {} {fences}",
                shell_word(&outside.0)
            ),
            None,
        ),
        (
            "a link to the directory itself, moved aside",
            format!("/bin/mv {fences} {aside} && /bin/ln -s aside {fences}"),
            Some(aside),
        ),
    ];
    for (name, moved, behind) in rows {
        let tree = tree(IDENTITY, "/bin/sh  moving.sh", EXPECT);
        let script =
            format!("{moved} || exit 9\necho 'stand-in: the caller {EXPECT}' >&2\nexit 3\n");
        scripted(&tree.0, "moving.sh", &script);
        earlier(&tree.0);
        stopped(&probed(&tree.0, FENCE), 2, name);
        let linked =
            fs::symlink_metadata(tree.0.join(fences)).is_ok_and(|entry| entry.is_symlink());
        assert!(linked, "{name}: the stand-in put the link in place");
        let target = behind.map_or(outside.0.clone(), |aside| tree.0.join(aside));
        assert_eq!(listing_top(&target), NONE, "{name}");
    }
}

/// `recorded` runs the tool for `fence` in `top`, whose ledger holds two fences, and holds the
/// run to status 0, to the start of the stand-ins that made `started` and of no other, to a
/// receipt at `place` whose opening lines, from the probe's command to the identity's, are
/// those of a whole receipt's layout, with the fence's id, the two `strings` of its row and its
/// probe's `status` each as the member at its place, and to no finding of the contract's
/// validator on the fence, which reads the rest of the receipt against the fence's own row. It
/// removes the files of `started` and returns the receipt's text.
fn recorded(
    top: &Path,
    (fence, place): (&str, &str),
    strings: [&str; 2],
    status: u8,
    started: [&str; 2],
) -> String {
    let ran = probed(top, fence);
    assert_eq!(
        (ran.status.code(), text(&ran.stderr).as_str()),
        (Some(0), ""),
        "{fence}"
    );
    assert_eq!(made(top), started, "{fence}");
    for file in started {
        fs::remove_file(top.join(file)).expect("a stand-in's file is removed");
    }
    let written = kept(top, place).expect("the fence's receipt reads");
    let [identity, command] = strings;
    let opening = format!(
        r#"{{
  "command": "{command}",
  "exit_status": {status},
  "fence": "{fence}",
  "identity": {{
    "command": "{identity}",
"#
    );
    assert!(written.starts_with(&opening), "{fence}: {written}");
    assert_eq!(judged(top, fence), NONE, "{fence}: {written}");
    written
}

/// A ledger of two fences gives each fence its own row. In one tree the tool is asked for one
/// fence and then for the other, in either order. Each run starts the asked fence's two
/// stand-ins and neither of the other's, ends with status 0 and writes that fence's receipt
/// alone, with the fence's id, its row's two strings and its probe's exit status: behind the
/// first run a receipt of an earlier attempt at the other fence holds its bytes, and behind the
/// second run the first fence's receipt holds the bytes the first run wrote. Each row expects a
/// text of its own, which the other fence's probe does not print. The second fence's probe
/// refuses as the reach probe of a credential fence does, with its text on standard output
/// alone and exit 1, and behind each run the validator states no finding on the fence that was
/// asked. A guard that
/// refuses every ledger of more than one row ends each run with status 2, a tool that takes
/// the list's first row records the first fence under the second one's name, a tool that
/// takes the first row's expected text for the second fence finds no refusal in that fence's
/// output and ends with status 1, and so does one that takes an exit status of 1 for no
/// refusal or looks for the text on standard error alone. In the same tree the first fence's
/// row then names the second fence's probe, which prints the second row's text and not the
/// first's: the tool ends with status 1 and one line, the first fence's receipt is gone and
/// the second's holds its bytes. A tool that reads a refusal from any row's expected text
/// records that run, and one that clears the receipts' directory behind a probe that is not
/// refused takes the second fence's receipt.
#[test]
fn each_fence_of_a_ledger_of_two_is_recorded_from_its_own_row() {
    let one = ((FENCE, PLACE), [IDENTITY, REFUSED], 3, [ASKED, STARTED]);
    let two = (
        (OTHER, OTHER_PLACE),
        [OTHER_IDENTITY, OTHER_REFUSED],
        1,
        [OTHER_ASKED, OTHER_STARTED],
    );
    for [first, second] in [[one, two], [two, one]] {
        let tree = tree(IDENTITY, REFUSED, EXPECT);
        let both = listed(&[row(IDENTITY, REFUSED, EXPECT), other_row()]);
        fs::write(tree.0.join("chaos/ledger.json"), both).expect("the ledger is written");
        seeded(&tree.0, PLACE);
        seeded(&tree.0, OTHER_PLACE);
        let (asked, strings, status, started) = first;
        let before = recorded(&tree.0, asked, strings, status, started);
        let (beside, strings, status, started) = second;
        let order = format!("{} ahead of {}", asked.0, beside.0);
        assert_eq!(kept(&tree.0, beside.1).as_deref(), Some("{}\n"), "{order}");
        recorded(&tree.0, beside, strings, status, started);
        assert_eq!(kept(&tree.0, asked.1), Some(before), "{order}");
        let crossed = listed(&[row(IDENTITY, OTHER_REFUSED, EXPECT), other_row()]);
        fs::write(tree.0.join("chaos/ledger.json"), crossed).expect("the ledger is written");
        let other = kept(&tree.0, OTHER_PLACE);
        let name = "a probe that prints the other row's text";
        stopped(&probed(&tree.0, FENCE), 1, name);
        assert_eq!(kept(&tree.0, PLACE), None, "{name}, behind {order}");
        assert_eq!(kept(&tree.0, OTHER_PLACE), other, "{name}, behind {order}");
        assert_eq!(made(&tree.0), [ASKED, OTHER_STARTED], "{name}");
    }
}

/// The tool refuses the id its ledger holds twice, and no other: a ledger holds one fence once
/// and the other twice, around the first. Asked for the fence held once, the tool starts its
/// two stand-ins alone, ends with status 0 and writes its receipt. Asked for the fence held
/// twice, it ends with status 2 and one line ahead of its removal and of both commands: the
/// earlier receipt of that fence holds its bytes, and no stand-in made its file. A guard that
/// refuses a ledger for an id it holds twice, whichever fence is asked for, ends the first run
/// with status 2 as well.
#[test]
fn an_id_held_twice_is_refused_and_a_fence_held_once_beside_it_is_recorded() {
    let twice = listed(&[other_row(), row(IDENTITY, REFUSED, EXPECT), other_row()]);
    let once = tree(IDENTITY, REFUSED, EXPECT);
    fs::write(once.0.join("chaos/ledger.json"), &twice).expect("the ledger is written");
    assert_eq!(probed(&once.0, FENCE).status.code(), Some(0));
    assert_eq!(made(&once.0), [ASKED, STARTED]);
    assert_eq!(receipts(&once.0), ["one-fence.json"]);
    let held = tree(IDENTITY, REFUSED, EXPECT);
    fs::write(held.0.join("chaos/ledger.json"), &twice).expect("the ledger is written");
    seeded(&held.0, OTHER_PLACE);
    stopped(&probed(&held.0, OTHER), 2, "the fence held twice");
    assert_eq!(kept(&held.0, OTHER_PLACE).as_deref(), Some("{}\n"));
    assert_eq!(made(&held.0), NONE);
}

/// The ledger the tool is given is its top's own, also where it is named by its whole path. Two
/// trees and a checkout nested under the first hold the same valid row and the same stand-ins.
/// With the first tree as the tool's top, the second tree's ledger and the nested checkout's,
/// each named by its whole path, end the tool with status 2 and one line ahead of its removal
/// and of both commands: the earlier receipt of each of the three holds its bytes, and no
/// stand-in made its file in any of them. A tool that reads the ledger where a whole path leads
/// starts that row in the first tree, and so does, for the nested checkout, a guard that asks
/// only whether the ledger's path starts with the top's. Started with the nested checkout as its
/// top, the tool starts the probe there and records its refusal there, and the earlier receipts
/// of the two trees hold their bytes.
#[test]
fn a_ledger_named_by_its_whole_path_in_another_tree_or_a_nested_checkout_ends_the_tool() {
    let own = tree(IDENTITY, REFUSED, EXPECT);
    let other = tree(IDENTITY, REFUSED, EXPECT);
    let nested = own.0.join("nested");
    filled(&nested, IDENTITY, REFUSED, EXPECT);
    let tops = [&own.0, &other.0, &nested];
    for top in tops {
        earlier(top);
    }
    let holders = [
        ("the ledger of another tree", &other.0),
        ("the ledger of a nested checkout", &nested),
    ];
    for (name, holder) in holders {
        let ran = probed_at(&own.0, &holder.join("chaos/ledger.json"), FENCE);
        stopped(&ran, 2, name);
        for top in tops {
            let shown = top.display();
            assert_eq!(kept(top, PLACE).as_deref(), Some("{}\n"), "{name}: {shown}");
            assert_eq!(made(top), NONE, "{name}: {shown}");
        }
    }
    assert_eq!(probed(&nested, FENCE).status.code(), Some(0));
    assert_eq!(made(&nested), [ASKED, STARTED]);
    assert_eq!(receipts(&nested), ["one-fence.json"]);
    assert_ne!(kept(&nested, PLACE).as_deref(), Some("{}\n"));
    for top in [&own.0, &other.0] {
        assert_eq!(kept(top, PLACE).as_deref(), Some("{}\n"));
        assert_eq!(made(top), NONE);
    }
}

/// The tool writes into the directory its removal was synced through and into no other. The
/// stand-in probe moves the fences' directory aside, makes an empty directory at its name,
/// writes the row's expected text and exits 3. The tool ends with status 2 and one line, and
/// neither directory holds an entry, where a receipt of an earlier attempt stood ahead of the
/// run. A tool whose second judgment holds the name to its place alone finds a directory there
/// with no link on the way, writes the receipt into it and ends with status 0.
#[test]
fn a_fences_directory_replaced_while_the_probe_runs_takes_no_receipt() {
    let tree = tree(IDENTITY, "/bin/sh  replacing.sh", EXPECT);
    let (fences, aside) = ("chaos/receipts/fences", "chaos/receipts/aside");
    let script = format!(
        "/bin/mv {fences} {aside} && /bin/mkdir {fences} || exit 9\n\
         echo 'stand-in: the caller {EXPECT}' >&2\nexit 3\n"
    );
    scripted(&tree.0, "replacing.sh", &script);
    earlier(&tree.0);
    let name = "another directory put at the fences' directory while the probe runs";
    stopped(&probed(&tree.0, FENCE), 2, name);
    for folder in [fences, aside] {
        assert_eq!(listing_top(&tree.0.join(folder)), NONE, "{folder}");
    }
}

/// A removal the tool cannot sync starts no command. The tool is started over a receipt of an
/// earlier attempt with a filter of system calls that answers each `fsync` with `EIO`. It ends
/// with status 2 and one line that holds that error's words, no entry stands in the fences'
/// receipt directory, and neither stand-in made its file. A tool that does not sync its removal,
/// or that syncs it behind the commands, starts both stand-ins and fails at the sync of its
/// write.
#[test]
fn a_removal_that_cannot_be_synced_starts_no_command() {
    let tree = tree(IDENTITY, REFUSED, EXPECT);
    earlier(&tree.0);
    let mut command = Command::new(BINARY);
    command
        .arg(&tree.0)
        .arg("probe-fence")
        .arg(tree.0.join("chaos/ledger.json"))
        .arg(FENCE);
    // SAFETY: `call_answered` makes two system calls and allocates nothing where the kernel
    // takes the filter; where the kernel refuses it, the helper's panic aborts the started
    // process, which the case then reads as a status that is no code.
    unsafe {
        command.pre_exec(|| {
            crate::process_support::call_answered(libc::SYS_fsync, libc::EIO);
            Ok(())
        });
    }
    let ran = bounded(command, RUN);
    ended(&ran, &tree.0, 2, "a removal that cannot be synced");
    let cause = text(&ran.stderr);
    assert!(cause.contains("Input/output error"), "{cause}");
    assert_eq!(made(&tree.0), NONE);
}

/// The tool's one line is one line, also where the fence's id ends in a line feed, which the
/// ledger's form of an id admits. Such an id that the ledger does not hold, the id of the
/// ledger's one fence with a line feed behind it, ends the tool
/// with status 2 and one line on standard error, which holds the id with its line feed as
/// `\n`; no stand-in starts and no receipt stands. A row of that id is recorded: the tool ends
/// with status 0 and one line on standard
/// output that starts with the id in the same form, its receipt's name holds the id as it is,
/// and the receipt records it as it is. A tool that writes the id as it is into its line ends
/// either run with two lines, and a tool whose lookup drops the line feed records the first
/// run from the row of the other id.
#[test]
fn a_line_stays_one_line_where_the_fence_s_id_ends_in_a_line_feed() {
    let tree = tree(IDENTITY, REFUSED, EXPECT);
    let unknown = probed(&tree.0, "one-fence\n");
    stopped(&unknown, 2, "an unknown id that ends in a line feed");
    let cause = text(&unknown.stderr);
    assert!(cause.contains(r"one-fence\n"), "{cause}");
    assert_eq!(made(&tree.0), NONE);
    assert_eq!(receipts(&tree.0), NONE);
    let held = listed(&[row_of(r"one-fence\n", IDENTITY, REFUSED, EXPECT)]);
    fs::write(tree.0.join("chaos/ledger.json"), held).expect("the ledger is written");
    let ran = probed(&tree.0, "one-fence\n");
    assert_eq!(
        (ran.status.code(), text(&ran.stderr).as_str()),
        (Some(0), "")
    );
    let line = text(&ran.stdout);
    assert!(
        line.starts_with(r"one-fence\n: ") && line.ends_with('\n') && line.lines().count() == 1,
        "{line}"
    );
    assert_eq!(receipts(&tree.0), ["one-fence\n.json"]);
    let written = kept(&tree.0, "chaos/receipts/fences/one-fence\n.json");
    let recorded = written.is_some_and(|receipt| receipt.contains(r#""fence": "one-fence\n""#));
    assert!(recorded, "the receipt records the id with its line feed");
}

/// `ahead` holds a run to an ending ahead of the tool's removal: status 2 and one line of cause,
/// the receipt of an earlier attempt with its bytes, and no stand-in's file.
#[track_caller]
fn ahead(ran: &Output, top: &Path, row: &str) {
    stopped(ran, 2, row);
    assert_eq!(kept(top, PLACE).as_deref(), Some("{}\n"), "{row}");
    assert_eq!(made(top), NONE, "{row}");
}

/// Strings of six kinds that can never start end the tool ahead of its removal and of both
/// commands. A string that ends inside a quotation, one that ends behind a backslash that
/// escapes nothing, one with a word that holds a surrogate no byte encodes, one with a word
/// that holds a NUL, one whose first word is empty and one whose first word is a bare name of
/// one byte more than the system's limit of a name stand once as the identity's string and
/// once as the probe's. Each ends the tool with status 2 and one line that names the cause: the
/// quotation, the backslash, the encoding, the NUL, the empty word, the system's words for a
/// name too long. The earlier receipt holds its bytes, and
/// neither stand-in made its file. A tool that splits and encodes a string where it starts it
/// has removed the earlier receipt by then, and has started the identity ahead of a probe's
/// string; so has one that finds an empty program or prepares the start's search only at the
/// start. In the control the identity's first word is a bare name, which the start's search
/// finds on a search path the case sets, and an empty word stands behind it, which is an
/// argument: the stand-in ends with status 7 unless it got one empty argument. It is started,
/// and its probe recorded. A tool that hands a bare first word to the start with no search, or
/// that drops an empty word, ends that run with status 2.
#[test]
fn a_string_that_can_never_start_ends_the_tool_ahead_of_its_removal() {
    let long = "a".repeat(libc::NAME_MAX as usize + 1);
    let strings = [
        (
            "a string that ends inside a quotation",
            "/bin/sh  'never closed",
            "quotation",
        ),
        (
            "a string that ends behind a backslash",
            r"/bin/sh  identity.sh  \\",
            "backslash",
        ),
        (
            "a word with a surrogate no byte encodes",
            r"/bin/sh  \ud800",
            "encoded",
        ),
        ("a word with a NUL", r"/bin/sh  a\u0000b", "NUL"),
        ("a first word that is empty", "''  identity.sh", "empty"),
        (
            "a bare first word longer than a name",
            long.as_str(),
            "File name too long",
        ),
    ];
    for (what, string, named) in strings {
        let places = [
            ("the identity's", string, REFUSED),
            ("the probe's", IDENTITY, string),
        ];
        for (whose, identity, command) in places {
            let row = format!("{what} as {whose} string");
            let tree = tree(identity, command, EXPECT);
            earlier(&tree.0);
            let ran = probed(&tree.0, FENCE);
            ahead(&ran, &tree.0, &row);
            let cause = text(&ran.stderr);
            assert!(cause.contains(named), "{row}: {cause}");
        }
    }
    let tree = tree("sh  counted.sh  ''", REFUSED, EXPECT);
    let counted = format!(
        "[ \"$#\" -eq 1 ] && [ -z \"$1\" ] || exit 7\n: > {ASKED}\necho 'unix user stand-in'\n"
    );
    scripted(&tree.0, "counted.sh", &counted);
    let mut command = Command::new(BINARY);
    command
        .arg(&tree.0)
        .arg("probe-fence")
        .arg(tree.0.join("chaos/ledger.json"))
        .arg(FENCE)
        .env("PATH", "/bin");
    let ran = bounded(command, RUN);
    let cause = text(&ran.stderr);
    let control = "a bare first word with an empty argument";
    assert_eq!(ran.status.code(), Some(0), "{control}: {cause}");
    assert_eq!(made(&tree.0), [ASKED, STARTED], "{control}");
}

/// A write that fails is an ending of its own. A directory stands at the name of the write's
/// new file, `.one-fence.json.new`, in the fences' receipt directory, beside a receipt of an
/// earlier attempt, and the probe is refused.
/// The tool ends with status 2 and one line that holds `cannot write`, behind both commands;
/// the directory stands and no receipt does, the earlier one gone. A tool that drops the
/// write's error ends
/// with status 0 and the line of a recorded refusal, with no receipt, and a tool that puts the
/// earlier receipt back where its write fails leaves that one.
#[test]
fn a_write_that_fails_ends_the_tool_with_no_receipt() {
    let tree = tree(IDENTITY, REFUSED, EXPECT);
    let staged = ".one-fence.json.new";
    fs::create_dir(tree.0.join("chaos/receipts/fences").join(staged))
        .expect("the directory at the new file's name is made");
    earlier(&tree.0);
    let ran = probed(&tree.0, FENCE);
    stopped(&ran, 2, "a directory at the name of the write's new file");
    let cause = text(&ran.stderr);
    assert!(cause.contains("cannot write"), "{cause}");
    assert_eq!(made(&tree.0), [ASKED, STARTED]);
    assert_eq!(receipts(&tree.0), [staged]);
}

/// Each ending ahead of the tool's removal leaves what stands at the receipt's path and starts
/// no command. The rows: a start with SIGCHLD ignored, which `env` sets ahead of the tool; a
/// row whose expected text is empty; and a directory at the receipt's path, which the tool
/// cannot remove. Each ends the tool with status 2 and one line that holds its cause: the
/// refusal's own sentence, the member's name, the words `cannot remove`. The receipt of an
/// earlier attempt holds its bytes, or the directory stands, and neither stand-in made its
/// file. A tool that removes the earlier receipt ahead of its read of the row's texts or of its
/// look at SIGCHLD leaves the fence with no receipt, and one that goes on behind a removal that
/// failed starts both commands.
#[test]
fn each_ending_ahead_of_the_removal_leaves_the_receipt_s_path_and_starts_no_command() {
    let ignored = "SIGCHLD is ignored, so the child's exit cannot be read";
    let rows = [
        ("a start with SIGCHLD ignored", EXPECT, true, false, ignored),
        (
            "a row with an empty expected text",
            "",
            false,
            false,
            "expect",
        ),
        (
            "a directory at the receipt's path",
            EXPECT,
            false,
            true,
            "cannot remove",
        ),
    ];
    for (row, expect, ignoring, directory, said) in rows {
        let tree = tree(IDENTITY, REFUSED, expect);
        let place = tree.0.join(PLACE);
        if directory {
            fs::create_dir(&place).expect("the directory at the receipt's path is made");
        } else {
            earlier(&tree.0);
        }
        let mut command = Command::new("/usr/bin/env");
        if ignoring {
            command.arg("--ignore-signal=CHLD");
        }
        command
            .arg(BINARY)
            .arg(&tree.0)
            .arg("probe-fence")
            .arg(tree.0.join("chaos/ledger.json"))
            .arg(FENCE);
        let ran = bounded(command, RUN);
        stopped(&ran, 2, row);
        let cause = text(&ran.stderr);
        assert!(cause.contains(said), "{row}: {cause}");
        let stands = if directory {
            place.is_dir()
        } else {
            kept(&tree.0, PLACE).as_deref() == Some("{}\n")
        };
        assert!(stands, "{row}: the receipt's path holds what stood there");
        assert_eq!(made(&tree.0), NONE, "{row}");
    }
}
