//! The cases start the tool `lane-probe` of the `kestrike-tools` binary Cargo built for this test
//! executable over commands of `bash`, and read its exit status and its two streams.

#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

use kestrike_tools::tools::lane_probe::USAGE;

use crate::restart::bounded;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The bound of one run of the tool; each command of these cases ends at once.
const RUN: Duration = Duration::from_secs(60);

/// `probed` runs the tool with `words` behind its name, from the checkout's top as a tool's top
/// level, and returns its ending.
fn probed(words: &[&str]) -> Output {
    let mut command = Command::new(BINARY);
    command
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .arg("lane-probe")
        .args(words);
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

/// Every other ending exits 1 with one line behind the command's standard error, which names each
/// fault: another status, a signal's end, another first line, a first line that holds the line
/// and more, an error ahead of the given one, a line that would match the given one as a pattern
/// and does not by its bytes, and no line at all. A status that a deadline's stop gives a command
/// is another status and nothing more.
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
    ];
    for (row, words, copied, fault) in rows {
        let ran = probed(&words);
        let (out, err) = (text(&ran.stdout), text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(1), "{row}: {out}{err}");
        assert_eq!(
            (out.as_str(), err),
            ("", format!("{copied}lane-probe: {fault}\n")),
            "{row}"
        );
    }
}

/// The owner program's renderer of a pair, `pair` of `crates/kestrike-aws/src/bin/kestrike-owner/lab.rs`, by
/// its two lines. The case below holds that file's text to [`RENDERER`], so the pairs it feeds the tool are
/// the ones the program writes, for an install's digest and for none.
fn rendered(install: Option<&str>, commit: &str) -> String {
    let install = install.map_or_else(|| "null".to_owned(), |digest| format!("\"{digest}\""));
    format!("{{\"install\":{install},\"commit\":\"{commit}\"}}")
}

/// The body of the owner program's renderer, as its file holds it.
const RENDERER: &str = concat!(
    "    let install = install.map_or_else(|| \"null\".to_owned(), |digest| format!(\"\\\"{digest}\\\"\"));\n",
    "    format!(\"{{\\\"install\\\":{install},\\\"commit\\\":\\\"{commit}\\\"}}\")\n",
);

/// Behind the word `pair` the tool takes the line as the opening of the first line and holds, behind it to
/// the line's end, a pair of digests to its form: a start that states the opening and a pair passes with its
/// standard error copied, for an install's digest and for an install that gave none, and a start that states
/// the opening alone, as a program without the pair does, or a pair outside the form exits 1 with the fault
/// that names the opening and the pair. The pairs that pass are the owner program's own: its renderer's two
/// lines write them here, and the program's file holds those two lines once, so a renderer and a form that
/// part fail this case on either arm, whatever digest the install of the lane's host gives. The word is read
/// in the first place alone: without it the opening alone is the line, and behind the status the word is a
/// prefix and a line as any other.
#[test]
fn behind_the_word_pair_the_first_line_is_the_given_opening_and_a_pair_of_digests() {
    const OPENING: &str = "owner: a lab build patches=";
    let lab =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike-aws/src/bin/kestrike-owner/lab.rs");
    let lab = std::fs::read_to_string(lab).expect("the owner program's lab module reads");
    assert_eq!(lab.matches(RENDERER).count(), 1, "{lab}");
    let digest = "a5".repeat(32);
    let pairs = [rendered(Some(&digest), &digest), rendered(None, &digest)];
    assert_eq!(
        pairs,
        [
            format!(r#"{{"install":"{digest}","commit":"{digest}"}}"#),
            format!(r#"{{"install":null,"commit":"{digest}"}}"#),
        ]
    );
    for pair in &pairs {
        let program = format!("echo '{OPENING}{pair}' >&2; echo refused >&2; echo out; exit 2");
        let ran = probed(&["pair", "2", "", OPENING, "bash", "-c", &program]);
        let (out, err) = (text(&ran.stdout), text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(0), "{pair}: {out}{err}");
        assert_eq!(
            (out.as_str(), err),
            ("", format!("{OPENING}{pair}\nrefused\n")),
            "{pair}"
        );
    }
    let fault = format!(
        "lane-probe: the first line of its standard error is not '{OPENING}' with a pair of digests behind \
         it, {{\"install\":H,\"commit\":H}}, each H 64 lowercase hexadecimal digits in double quotes or null \
         in the install's place"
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

/// Words the tool cannot read exit 2 with the usage and start no command: fewer than a status, a
/// prefix, a line and a command, behind the word `pair` as without it, and a status that is no number of 0 to
/// 255 in decimal digits.
#[test]
fn words_the_tool_cannot_read_exit_2_with_the_usage_and_start_no_command() {
    let rows: [&[&str]; 9] = [
        &[],
        &["2", "", LAB],
        &["pair"],
        &["pair", "2", "", LAB],
        &["pair", "two", "", LAB, "bash", "-c", "echo started >&2"],
        &["two", "", LAB, "bash", "-c", "echo started >&2"],
        &["256", "", LAB, "bash", "-c", "echo started >&2"],
        &["-1", "", LAB, "bash", "-c", "echo started >&2"],
        &["", "", LAB, "bash", "-c", "echo started >&2"],
    ];
    for words in rows {
        let ran = probed(words);
        let (out, err) = (text(&ran.stdout), text(&ran.stderr));
        assert_eq!(ran.status.code(), Some(2), "{words:?}: {out}{err}");
        assert_eq!((out.as_str(), err), ("", format!("{USAGE}\n")), "{words:?}");
    }
}
