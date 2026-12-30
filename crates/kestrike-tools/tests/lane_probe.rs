//! The cases start the tool `lane-probe` of the `kestrike-tools` binary Cargo built for this test
//! executable over commands of `bash`, and read its exit status and its two streams. The case of the
//! words the tool cannot read also reads a directory of its own, for a file that a started command
//! would have made.

#![cfg(target_os = "linux")]

use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

use kestrike_tools::text::newlines;
use kestrike_tools::tools::lane_probe::USAGE;

use crate::paths::tests::Scratch;
use crate::restart::{bounded, without_token_with};
use crate::rust_lane_workflows::workflow::read;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The bound of one run of the tool; each command of these cases ends at once.
const RUN: Duration = Duration::from_secs(60);

/// `probed` runs the tool with `words` behind its name, from the checkout's top as a tool's top
/// level, and returns its ending, as [`started`] starts the built binary.
fn probed(words: &[&str]) -> Output {
    started(Command::new(BINARY), words)
}

/// `started` runs `command`, a start of the built binary, with the checkout's top as a tool's top
/// level, the tool's name and `words` behind it, and returns its ending. The commands of these
/// cases are `bash` programs, which take the tool's environment: the helper takes out of it the
/// variables by which an environment gives a noninteractive `bash` a startup file or a trace, and
/// each variable whose name starts with `BASH_FUNC_`, by which it gives one an exported function,
/// and no other.
fn started(mut command: Command, words: &[&str]) -> Output {
    command
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .arg("lane-probe")
        .args(words);
    for name in ["BASH_ENV", "SHELLOPTS", "BASHOPTS", "BASH_XTRACEFD"] {
        command.env_remove(name);
    }
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("BASH_FUNC_") {
            command.env_remove(name);
        }
    }
    bounded(command, RUN)
}

/// `script` is the words that have the tool expect `status` and `line` behind `prefix` of the
/// `bash` program `program`.
fn script<'w>(status: &'w str, prefix: &'w str, line: &'w str, program: &'w str) -> [&'w str; 6] {
    [status, prefix, line, "bash", "-c", program]
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("the tool's stream is UTF-8")
}

const LAB: &str = "owner: a lab build";
const GUARD: &str = "error: the guard [refuses] a.c";

/// The tool exits 0 with no line of its own where the command ended with the given status and the
/// first line of its standard error that starts with the prefix is the given line. Its standard
/// error then holds the command's, byte for byte, and its standard output nothing: the command's
/// standard output reaches neither stream.
#[test]
fn a_command_that_ends_with_the_status_and_states_the_line_first_passes_with_its_standard_error_copied()
 {
    let rows = [
        (
            "the first line of a start",
            script(
                "2",
                "",
                LAB,
                "echo 'owner: a lab build' >&2; echo refused >&2; echo out; exit 2",
            ),
            "owner: a lab build\nrefused\n",
        ),
        (
            "the first error of a build, behind a line of progress and ahead of a quoted line",
            script(
                "101",
                "error",
                GUARD,
                "echo Compiling >&2; echo 'error: the guard [refuses] a.c' >&2; \
                 echo '  | error: the guard [refuses] a.c' >&2; echo 'error: could not compile' >&2; exit 101",
            ),
            "Compiling\nerror: the guard [refuses] a.c\n  | error: the guard [refuses] a.c\nerror: could not compile\n",
        ),
        (
            "a last line with no line feed",
            script("0", "", LAB, "printf 'owner: a lab build' >&2"),
            "owner: a lab build",
        ),
    ];
    for (row, words, copied) in rows {
        let ran = probed(&words);
        let (out, err) = (text(&ran.stdout), text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(0), "{row}: {out}{err}");
        assert_eq!((out.as_str(), err.as_str()), ("", copied), "{row}");
    }
}

/// The helper's removal of exported functions, held end to end. This test executable is started again
/// over the case above, whose programs call `echo`, with a function `echo` exported to that start alone
/// that puts a word ahead of what `echo` writes; the case runs there and passes. Without the helper's
/// loop the function reaches each program and that case fails on its first row. The case
/// shows the removal as `bash` reads it and sets no variable of this process. It does not hold the
/// helper to the variables it leaves: a helper that emptied the tool's environment passes it, since the
/// tool's start still finds `bash` along the system's default path.
#[test]
fn an_exported_shell_function_of_the_caller_reaches_no_command_of_the_cases() {
    const CASE: &str = "lane_probe::a_command_that_ends_with_the_status_and_states_the_line_first_passes_with_its_standard_error_copied";
    let exported = [("BASH_FUNC_echo%%", "() { builtin echo \"x $*\"; }")];
    without_token_with(CASE, &[], &exported).passed();
}

/// Every other ending exits 1 with one line behind the command's standard error, which names each
/// fault: another status, a signal's end, another first line, a first line that holds the line
/// and more, an error ahead of the given one, a line that would match the given one as a pattern
/// and does not by its bytes, and no line at all. A status that a deadline's stop gives a command
/// is another status and nothing more. The tool's line stands on a line of its own: behind a last
/// line that the command left without a line feed the tool writes one, the last byte of that row's
/// third text, and behind every other standard error, an empty one among them, it writes none.
#[test]
fn every_other_ending_exits_1_with_one_line_that_names_each_fault() {
    let rows = [
        (
            "the line first and another status",
            script("2", "", LAB, "echo 'owner: a lab build' >&2"),
            "owner: a lab build\n",
            "the command exited 0, where it exits 2".to_owned(),
        ),
        (
            "the line first and the status of a command its deadline stopped",
            script("2", "", LAB, "echo 'owner: a lab build' >&2; exit 124"),
            "owner: a lab build\n",
            "the command exited 124, where it exits 2".to_owned(),
        ),
        (
            "a signal's end",
            script(
                "137",
                "",
                LAB,
                "echo 'owner: a lab build' >&2; kill -KILL $$",
            ),
            "owner: a lab build\n",
            "signal 9 ended the command, where it exits 137".to_owned(),
        ),
        (
            "another line first",
            script(
                "2",
                "",
                LAB,
                "echo refused >&2; echo 'owner: a lab build' >&2; exit 2",
            ),
            "refused\nowner: a lab build\n",
            format!("the first line of its standard error is not '{LAB}'"),
        ),
        (
            "a first line that holds the line and more",
            script(
                "2",
                "",
                LAB,
                "echo 'owner: a lab build, serving' >&2; exit 2",
            ),
            "owner: a lab build, serving\n",
            format!("the first line of its standard error is not '{LAB}'"),
        ),
        (
            "another error ahead of the given one",
            script(
                "101",
                "error",
                GUARD,
                "echo 'error[E0308]: mismatched types' >&2; echo 'error: the guard [refuses] a.c' >&2; exit 101",
            ),
            "error[E0308]: mismatched types\nerror: the guard [refuses] a.c\n",
            format!(
                "the first line of its standard error that starts with 'error' is not '{GUARD}'"
            ),
        ),
        (
            "an error the line matches as a pattern and not by its bytes",
            script(
                "101",
                "error",
                GUARD,
                "echo 'error: the guard r abc' >&2; exit 101",
            ),
            "error: the guard r abc\n",
            format!(
                "the first line of its standard error that starts with 'error' is not '{GUARD}'"
            ),
        ),
        (
            "a build that passes and states no error",
            script("101", "error", GUARD, "echo Compiling >&2; echo out"),
            "Compiling\n",
            format!(
                "the command exited 0, where it exits 101, and its standard error holds no line that \
                 starts with 'error', where the first is '{GUARD}'"
            ),
        ),
        (
            "a command that writes nothing",
            script("2", "", LAB, "exit 2"),
            "",
            format!("its standard error holds no line, where the first is '{LAB}'"),
        ),
        (
            "a last line with no line feed and another status",
            script("2", "", LAB, "printf 'owner: a lab build' >&2"),
            "owner: a lab build\n",
            "the command exited 0, where it exits 2".to_owned(),
        ),
    ];
    for (row, words, ahead, fault) in rows {
        let ran = probed(&words);
        let (out, err) = (text(&ran.stdout), text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(1), "{row}: {out}{err}");
        assert_eq!(
            (out.as_str(), err),
            ("", format!("{ahead}lane-probe: {fault}\n")),
            "{row}"
        );
    }
}

/// The owner program's renderer of a pair, whole, as `crates/kestrike-aws/src/bin/kestrike-owner/lab.rs`
/// holds it.
const RENDERER: &str = concat!(
    "pub(crate) fn pair((install, commit): (Option<&str>, &str)) -> String {\n",
    "    let install = install.map_or_else(|| \"null\".to_owned(), |digest| format!(\"\\\"{digest}\\\"\"));\n",
    "    format!(\"{{\\\"install\\\":{install},\\\"commit\\\":\\\"{commit}\\\"}}\")\n",
    "}\n",
);

/// The owner program's renderer, compiled here: the text of [`RENDERER`] behind its visibility. The case
/// below holds the program's lab module and this file to that text, each once, so the pairs this function
/// writes are the ones the program writes.
fn pair((install, commit): (Option<&str>, &str)) -> String {
    let install = install.map_or_else(|| "null".to_owned(), |digest| format!("\"{digest}\""));
    format!("{{\"install\":{install},\"commit\":\"{commit}\"}}")
}

/// Behind the word `pair` the tool takes the line as the opening of the first line and holds, behind it to
/// the line's end, a pair of digests to its form: a start that states the opening and a pair passes with its
/// standard error copied, for an install's digest and for a build that handed none on, and a start that
/// states the opening alone, as a program without the pair does, or a pair outside the form exits 1 with the
/// fault that names the opening and the pair. The pairs that pass are the owner program's own: the program's
/// lab module holds its renderer as [`RENDERER`] states it, this file holds the same function once, and that
/// function writes them here, so a renderer of another text, and a form that no longer takes what that
/// function writes for an install's digest or for none, fail this case, whatever digest the install of the
/// lane's host gives. The lab module's text is the checkout's file, and this file's text is the one compiled
/// into this executable, so the count is of the source the running `pair` was compiled from and no later
/// state of the file on disk answers for it. Each text has its line ends brought to line feeds, as
/// [`RENDERER`] states its lines, so a checkout with other line ends holds the same two texts. The case feeds
/// one digest's value and two lines outside the form: the table of the
/// tool's reader holds the sixteen digits, a digest's length and every other line outside the form. The
/// program's lab cases hold the renderer's two texts. The
/// word is read in the first place alone: without it the opening alone is the line, and behind the status
/// the word is a prefix and a line as any other.
#[test]
fn behind_the_word_pair_the_first_line_is_the_given_opening_and_a_pair_of_digests() {
    const OPENING: &str = "owner: a lab build patches=";
    let lab = read("crates/kestrike-aws/src/bin/kestrike-owner/lab.rs");
    assert_eq!(lab.matches(RENDERER).count(), 1, "{RENDERER}");
    let compiled = RENDERER
        .strip_prefix("pub(crate) ")
        .expect("the renderer is its crate's own");
    let own = newlines(include_str!("lane_probe.rs").to_owned());
    assert_eq!(own.matches(compiled).count(), 1, "{compiled}");
    let digest = "a5".repeat(32);
    let pairs = [pair((Some(&digest), &digest)), pair((None, &digest))];
    for stated in &pairs {
        let program = format!("echo '{OPENING}{stated}' >&2; echo refused >&2; echo out; exit 2");
        let ran = probed(&["pair", "2", "", OPENING, "bash", "-c", &program]);
        let (out, err) = (text(&ran.stdout), text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(0), "{stated}: {out}{err}");
        assert_eq!(
            (out.as_str(), err),
            ("", format!("{OPENING}{stated}\nrefused\n")),
            "{stated}"
        );
    }
    let fault = format!(
        "lane-probe: the first line of its standard error is not '{OPENING}' with a pair of digests as the \
         rest of the line, {{\"install\":H,\"commit\":H}}, each H 64 lowercase hexadecimal digits in double \
         quotes or null in the install's place"
    );
    let other = [
        ("the opening alone", OPENING.to_owned()),
        (
            "a digest of uppercase digits",
            format!("{OPENING}{}", pairs[0].replace("a5", "A5")),
        ),
    ];
    for (row, stated) in other {
        let program = format!("echo '{stated}' >&2; exit 2");
        let ran = probed(&["pair", "2", "", OPENING, "bash", "-c", &program]);
        let (out, err) = (text(&ran.stdout), text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(1), "{row}: {out}{err}");
        assert_eq!(
            (out.as_str(), err),
            ("", format!("{stated}\n{fault}\n")),
            "{row}"
        );
    }
    let program = format!("echo '{OPENING}{}' >&2; exit 2", pairs[0]);
    let ran = probed(&["2", "", OPENING, "bash", "-c", &program]);
    assert_eq!(
        (ran.status.code(), text(&ran.stderr)),
        (
            Some(1),
            format!(
                "{OPENING}{}\nlane-probe: the first line of its standard error is not '{OPENING}'\n",
                pairs[0]
            )
        ),
        "without the word, the opening alone is the line"
    );
    let ran = probed(&["2", "pair", "pair", "bash", "-c", "echo pair >&2; exit 2"]);
    assert_eq!(
        (ran.status.code(), text(&ran.stderr)),
        (Some(0), "pair\n".to_owned()),
        "behind the status the word is a prefix and a line"
    );
}

/// A command that does not start exits 1 with the system's reason and no other line.
#[test]
fn a_command_that_does_not_start_exits_1_with_the_reason() {
    let ran = probed(&["2", "", LAB, "/nonexistent/lane-probe/command"]);
    let (out, err) = (text(&ran.stdout), text(&ran.stderr));
    assert_eq!(ran.status.code(), Some(1), "{out}{err}");
    assert_eq!(out, "");
    let lines: Vec<&str> = err.lines().collect();
    assert_eq!(lines.len(), 1, "{err}");
    assert!(
        lines[0].starts_with("lane-probe: the command is not started: "),
        "{err}"
    );
}

/// Where the tool cannot read its command's exit, it exits 1 with one line that gives the system's
/// reason, behind the copy as each refusal there stands: on a line of its own behind a last line
/// with no line feed, and with no byte of the tool's ahead of it behind a last line that ended and
/// behind no output. `env` starts the tool with SIGCHLD ignored, in the tool's process alone, so
/// the system takes the command's exit itself and the tool's wait for it fails with `ECHILD`. `env`
/// reads an operand that holds an equals sign as an assignment and not as its command, so the case
/// names `nice -n 0` as the command and the tool's path behind it, as the lane script starts the
/// owner binary: the tool then starts wherever its path lies. The
/// case states the reason as the system's text of that error and compares both streams whole, so
/// a line that gives another reason, or a second line, fails it.
#[test]
fn a_command_whose_exit_is_not_read_exits_1_with_the_reason_on_a_line_of_its_own() {
    let rows = [
        (
            "a last line with no line feed",
            "printf 'owner: a lab build' >&2; exit 2",
            "owner: a lab build\n",
        ),
        (
            "a last line that ended",
            "echo 'owner: a lab build' >&2; exit 2",
            "owner: a lab build\n",
        ),
        ("no output", "exit 2", ""),
    ];
    for (row, program, ahead) in rows {
        let mut ignoring = Command::new("/usr/bin/env");
        let words = ["--ignore-signal=CHLD", "--", "nice", "-n", "0"];
        ignoring.args(words).arg(BINARY);
        let ran = started(ignoring, &script("2", "", LAB, program));
        let (out, err) = (text(&ran.stdout), text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(1), "{row}: {out}{err}");
        let reason = std::io::Error::from_raw_os_error(libc::ECHILD);
        let line = format!("{ahead}lane-probe: the command's exit was not read: {reason}\n");
        assert_eq!((out.as_str(), err), ("", line), "{row}");
    }
}

/// Words the tool cannot read exit 2 with the usage and start no command: fewer than a status, a
/// prefix, a line and a command, behind the word `pair` as without it, and a status that is no number of 0 to
/// 255 in decimal digits. Each row of such a status names a command that does not exist: a tool that started
/// its command ahead of its read of the status would exit 1 with the reason of the failed start, and with no
/// usage. The usage is stated here once by its text, and each row holds the tool's line to the constant.
/// Behind the rows, six starts with such a status, `two`, `256` and `+2`, each plain and behind the word
/// `pair`, name a command that can start: a `bash` program that makes a file in a directory of the case's
/// own. `+2` is a word that a number's reader takes for 2 and that no command gives as a status, so a tool
/// that read its status with such a reader would start the command behind it. A
/// start ahead of the six, with the same command behind a status the tool can read, shows that the command
/// makes that file where the tool starts it, and the case then removes the file. Behind the usage of each
/// of the six no entry stands at that file's name, so a tool that ran its command and then stated the
/// usage fails here, where it passes each row of the missing command if it passes over a start that fails.
/// A tool that started the command and did not wait for it can pass: the case reads the name once, behind
/// the tool's exit.
#[test]
fn words_the_tool_cannot_read_exit_2_with_the_usage_and_start_no_command() {
    const MISSING: &str = "/nonexistent/lane-probe/command";
    assert_eq!(
        USAGE,
        "usage: lane-probe [pair] STATUS PREFIX LINE COMMAND [ARGUMENT ...]"
    );
    let rows: [&[&str]; 9] = [
        &[],
        &["2", "", LAB],
        &["pair"],
        &["pair", "2", "", LAB],
        &["pair", "two", "", LAB, MISSING],
        &["two", "", LAB, MISSING],
        &["256", "", LAB, MISSING],
        &["-1", "", LAB, MISSING],
        &["", "", LAB, MISSING],
    ];
    for words in rows {
        let ran = probed(words);
        let (out, err) = (text(&ran.stdout), text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(2), "{words:?}: {out}{err}");
        assert_eq!((out.as_str(), err), ("", format!("{USAGE}\n")), "{words:?}");
    }
    let scratch = Scratch::within(scratch_root(), "lane-probe");
    let marker = scratch.0.join("started");
    let path = marker.to_str().expect("a scratch's path is UTF-8");
    let command = ["", LAB, "bash", "-c", ": > \"$1\"", "bash", path];
    let ran = probed(&[&["0"][..], &command].concat());
    let (out, err) = (text(&ran.stdout), text(&ran.stderr));
    assert_eq!(ran.status.code(), Some(1), "the control: {out}{err}");
    let made = marker.symlink_metadata().is_ok_and(|entry| entry.is_file());
    assert!(made, "the control: the started command makes its file");
    std::fs::remove_file(&marker).expect("the control's file is removed");
    let statuses: [&[&str]; 6] = [
        &["two"],
        &["pair", "two"],
        &["256"],
        &["pair", "256"],
        &["+2"],
        &["pair", "+2"],
    ];
    for status in statuses {
        let words = [status, &command].concat();
        let ran = probed(&words);
        let (out, err) = (text(&ran.stdout), text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(2), "{words:?}: {out}{err}");
        assert_eq!((out.as_str(), err), ("", format!("{USAGE}\n")), "{words:?}");
        let absent = marker
            .symlink_metadata()
            .is_err_and(|error| error.kind() == ErrorKind::NotFound);
        assert!(absent, "{words:?}: the command ran and made its file");
    }
}
