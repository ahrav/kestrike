use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;

use super::{gap, kept, kept_within, unheld};
use crate::paths::tests::Scratch;
use crate::tools::json_field::document::Stop;

const CASES: [&str; 5] = [
    "bind::walk_tests::first",
    "bind::walk_tests::second",
    "bind::pin_tests::third",
    "bind::pin_tests::fourth",
    "bind::view_tests::fifth",
];

fn script(cases: &[&str]) -> String {
    let lines: String = cases.iter().map(|case| format!("  {case}\n")).collect();
    format!("LIBRARY_PEAK_MIB=32\nMOUNT_CASE=(\n{lines})\nmkdir -p \"$EVIDENCE\"\n")
}

fn passing(cases: &[&str]) -> Vec<String> {
    cases.iter().map(|case| format!("{case} ... ok")).collect()
}

/// The layout is the test harness's under `--show-output`.
fn output(outcomes: &[String], bodies: &[&str]) -> String {
    let mut text = format!("\nrunning {} tests\n", outcomes.len());
    for outcome in outcomes {
        text.push_str(&format!("test {outcome}\n"));
    }
    text.push_str("\nsuccesses:\n\n");
    for case in bodies {
        text.push_str(&format!("---- {case} stdout ----\nbody ran {case}\n\n"));
    }
    text.push_str("test result: ok.\n");
    text
}

fn green(cases: &[&str]) -> String {
    output(&passing(cases), cases)
}

fn with(last: &'static str) -> [&'static str; 5] {
    [CASES[0], CASES[1], CASES[2], CASES[3], last]
}

#[test]
fn five_listed_tests_that_each_passed_and_ran_their_body_once_leave_no_gap() {
    assert_eq!(gap(&script(&CASES), &green(&CASES)), None);
    let mut reversed = CASES;
    reversed.reverse();
    assert_eq!(gap(&script(&CASES), &green(&reversed)), None);
    let unended = green(&CASES);
    assert_eq!(gap(&script(&CASES), unended.trim_end()), None);
}

/// Each output shows every listed case's two lines, so the count alone is the gap.
#[test]
fn a_list_of_another_count_than_five_cases_is_the_gap() {
    let six = [CASES.as_slice(), &["bind::view_tests::sixth"]].concat();
    for (cases, named) in [
        (&CASES[..4], "4 cases that mount"),
        (&six[..], "6 cases that mount"),
        (&CASES[..1], "1 case that mounts"),
    ] {
        assert_eq!(
            gap(&script(cases), &green(cases)),
            Some(format!("MOUNT_CASE lists {named}, not five")),
        );
    }
    let word = format!("MOUNT_CASE={}\n", CASES[0]);
    assert_eq!(
        gap(&word, &green(&CASES[..1])),
        Some("MOUNT_CASE lists 1 case that mounts, not five".to_owned()),
    );
}

/// The output shows the two lines of each listed name as the list spells it, so the name's form
/// alone is the gap.
#[test]
fn a_listed_name_that_is_no_path_of_a_test_is_the_gap() {
    for name in [
        "fifth",
        "bind::",
        "::fifth",
        "bind:::fifth",
        "bind:fifth",
        "bind::view-tests::fifth",
        "bind::view_tests::fifth*",
        "'bind::view_tests::fifth'",
        "bind::view_tests::f\u{ef}fth",
    ] {
        let cases = with(name);
        assert_eq!(
            gap(&script(&cases), &green(&cases)),
            Some(format!(
                "MOUNT_CASE lists '{name}', which is no exact name of a test"
            )),
        );
    }
}

/// A run of a list that names one test twice prints that test's lines once, so the repeat alone
/// is the gap.
#[test]
fn a_name_listed_twice_is_the_gap() {
    for (at, name) in CASES[..4].iter().enumerate() {
        let cases = with(name);
        assert_eq!(
            gap(&script(&cases), &green(&CASES[..4])),
            Some(format!("MOUNT_CASE lists {name} twice")),
            "{at}"
        );
    }
}

fn unrun(case: &str) -> Option<String> {
    Some(format!(
        "the case {case} did not run its body and pass once outside the hold"
    ))
}

#[test]
fn a_case_whose_passing_line_stands_no_times_or_twice_is_the_gap() {
    let script = script(&CASES);
    for case in CASES {
        let others: Vec<&str> = CASES.into_iter().filter(|other| *other != case).collect();
        let absent = output(&passing(&others), &CASES);
        assert_eq!(gap(&script, &absent), unrun(case), "{absent}");
        let mut outcomes = passing(&CASES);
        outcomes.push(format!("{case} ... ok"));
        let twice = output(&outcomes, &CASES);
        assert_eq!(gap(&script, &twice), unrun(case), "{twice}");
        for outcome in ["FAILED", "ignored", "ok ", "ok\r"] {
            let mut outcomes = passing(&others);
            outcomes.push(format!("{case} ... {outcome}"));
            let other = output(&outcomes, &CASES);
            assert_eq!(gap(&script, &other), unrun(case), "{other}");
        }
        let renamed = green(&CASES).replace(&format!("test {case} "), &format!("test {case}_ "));
        assert_eq!(gap(&script, &renamed), unrun(case), "{renamed}");
    }
}

#[test]
fn a_case_whose_body_line_stands_no_times_or_twice_is_the_gap() {
    let script = script(&CASES);
    for case in CASES {
        let others: Vec<&str> = CASES.into_iter().filter(|other| *other != case).collect();
        let absent = output(&passing(&CASES), &others);
        assert_eq!(gap(&script, &absent), unrun(case), "{absent}");
        let twice = output(&passing(&CASES), &[CASES.as_slice(), &[case]].concat());
        assert_eq!(gap(&script, &twice), unrun(case), "{twice}");
        let indented = green(&CASES).replace(
            &format!("\nbody ran {case}\n"),
            &format!("\n body ran {case}\n"),
        );
        assert_eq!(gap(&script, &indented), unrun(case), "{indented}");
    }
}

#[test]
fn the_gap_names_the_first_listed_case_that_did_not_run() {
    let ran = [CASES[0], CASES[2], CASES[4]];
    assert_eq!(gap(&script(&CASES), &green(&ran)), unrun(CASES[1]));
    assert_eq!(gap(&script(&CASES), ""), unrun(CASES[0]));
}

fn further(found: usize) -> String {
    format!(
        "unheld.txt holds {found} outcome and body lines, more than one of each for each of the 5 \
         cases that mount"
    )
}

/// `word` starts the word on a script that lists `CASES` and on a file that holds `output`.
fn word(output: &str) -> Result<String, Stop> {
    let scratch = Scratch::new("unheld-further");
    let file = |name: &str, text: &str| {
        let path = scratch.0.join(name);
        File::create_new(&path)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        path.into_os_string()
    };
    unheld(
        &file("rust-lane.sh", &script(&CASES)),
        &file("unheld.txt", output),
    )
}

/// The file shows the two lines of each listed case once, so the further passing line alone is
/// the gap.
#[test]
fn a_run_that_passes_another_case_as_well_fails_the_lane_with_the_count_of_lines() {
    let mut outcomes = passing(&CASES);
    outcomes.push("bind::another::case ... ok".to_owned());
    let another = output(&outcomes, &CASES);
    assert_eq!(gap(&script(&CASES), &another), Some(further(11)));
    assert_eq!(
        word(&another),
        Err(Stop::exit(1, "").after(format!("{}\n", further(11))))
    );
    assert_eq!(word(&green(&CASES)), Ok(String::new()));
}

/// Each file shows the two lines of each listed case once and one further line of another case,
/// in each form the credit reads as a case's line and as a body's line.
#[test]
fn one_more_outcome_or_body_line_of_another_case_is_the_gap_and_the_word_exits_1_with_it() {
    for outcome in [
        "bind::another::case ... FAILED",
        "bind::another::case ... ignored",
        "bind::another::case ... ok, with a note",
        "bind::another::case - should panic ... ok",
        "bind::another::case ...",
        "another case ... ok",
    ] {
        let mut outcomes = passing(&CASES);
        outcomes.push(outcome.to_owned());
        let stopped = word(&output(&outcomes, &CASES)).expect_err("the word stops");
        let sentence = format!("{}\n", further(11));
        assert_eq!((stopped.code, stopped.stdout), (1, sentence), "{outcome}");
    }
    for body in ["bind::another::case", ""] {
        let bodies = [CASES.as_slice(), &[body]].concat();
        let stopped = word(&output(&passing(&CASES), &bodies)).expect_err("the word stops");
        let sentence = format!("{}\n", further(11));
        assert_eq!((stopped.code, stopped.stdout), (1, sentence), "{body:?}");
    }
    let mut outcomes = passing(&CASES);
    outcomes.push("bind::another::case ... ok".to_owned());
    let bodies = [CASES.as_slice(), &["bind::another::case"]].concat();
    assert_eq!(
        word(&output(&outcomes, &bodies)),
        Err(Stop::exit(1, "").after(format!("{}\n", further(12))))
    );
}

/// Each script lacks a declaration of either accepted form, and the output shows the five cases'
/// lines, so the declaration alone is the gap.
#[test]
fn a_script_without_a_declaration_of_either_form_is_the_gap() {
    let listed = script(&CASES);
    for text in [
        String::new(),
        "MOUNT_CASES=(\n  bind::walk_tests::first\n)\n".to_owned(),
        "MOUNT_CASE=()\n".to_owned(),
        "MOUNT_CASE=(\n)\n".to_owned(),
        listed.replace("  bind::pin_tests::third\n", "  bind::pin_tests third\n"),
        listed.replace("  bind::pin_tests::third\n", "    bind::pin_tests::third\n"),
        listed.replace("  bind::pin_tests::third\n", "\tbind::pin_tests::third\n"),
        listed.replace("\nMOUNT_CASE=(", "\n  MOUNT_CASE=("),
        listed.replace("\n)\n", "\n) # five\n"),
    ] {
        assert_eq!(
            gap(&text, &green(&CASES)),
            Some("scripts/rust-lane.sh names no MOUNT_CASE, the cases that mount".to_owned()),
            "{text}"
        );
    }
}

#[test]
fn the_word_prints_nothing_for_a_shown_run_and_the_gap_with_exit_1_and_refuses_an_unread_file() {
    let scratch = Scratch::new("unheld");
    let file = |name: &str, text: &str| {
        let path = scratch.0.join(name);
        File::create_new(&path)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        path.into_os_string()
    };
    let listed = file("rust-lane.sh", &script(&CASES));
    let returns = file("returns.sh", &script(&CASES).replace('\n', "\r\n"));
    let four = file("four.sh", &script(&CASES[..4]));
    let shown = file("unheld.txt", &green(&CASES));
    let lacking = file("lacking.txt", &green(&CASES[1..]));
    let absent: OsString = scratch.0.join("absent").into_os_string();
    let stop = |line: &str| Err(Stop::exit(1, "").after(format!("{line}\n")));
    assert_eq!(unheld(&listed, &shown), Ok(String::new()));
    assert_eq!(unheld(&returns, &shown), Ok(String::new()));
    assert_eq!(
        unheld(&listed, &lacking),
        stop(&unrun(CASES[0]).expect("a gap"))
    );
    assert_eq!(
        unheld(&four, &shown),
        stop("MOUNT_CASE lists 4 cases that mount, not five")
    );
    for (script, output) in [(&absent, &shown), (&listed, &absent)] {
        let refused = unheld(script, output).expect_err("an absent file is refused");
        assert_eq!((refused.code, refused.stdout.as_str()), (1, ""));
        assert!(
            refused.named && refused.stderr.contains("/absent: "),
            "{}",
            refused.stderr
        );
    }
}

/// The SHA-256 of the three bytes `abc`.
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

/// The SHA-256 of the four bytes `abc` and a line feed.
const ABC_LINE: &str = "edeaaff3f1774ad2888673770c6d64097e391bc362d7d6fb34982ddf0efd18cb";

/// The SHA-256 of no bytes.
const NONE: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn written(scratch: &Scratch, name: &str, bytes: &[u8]) -> OsString {
    let path = scratch.0.join(name);
    File::create_new(&path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    path.into_os_string()
}

fn refused(file: &OsStr, reason: &str) -> Result<String, Stop> {
    Err(Stop::refused(format!(
        "{}: {reason}",
        Path::new(file).display()
    )))
}

#[test]
fn a_regular_file_whose_bytes_have_the_named_sha_256_is_kept() {
    let scratch = Scratch::new("kept");
    let log = written(&scratch, "unheld.txt", b"abc");
    assert_eq!(kept(&log, OsStr::new(ABC)), Ok(String::new()));
    let empty = written(&scratch, "empty.txt", b"");
    assert_eq!(kept(&empty, OsStr::new(NONE)), Ok(String::new()));
    let words = [OsString::from("unheld-kept"), log, OsString::from(ABC)];
    assert_eq!(
        super::super::answer(&words, OsStr::new("absent.json")),
        Ok(String::new())
    );
}

#[test]
fn bytes_of_another_sha_256_are_refused_with_both_digests() {
    let scratch = Scratch::new("kept-other");
    let rows: [(&str, &[u8], &str, &str); 3] = [
        ("longer.txt", b"abc\n", ABC_LINE, ABC),
        ("emptied.txt", b"", NONE, ABC),
        ("filled.txt", b"abc", ABC, NONE),
    ];
    for (name, bytes, held, named) in rows {
        let file = written(&scratch, name, bytes);
        let shown = Path::new(&file).display().to_string();
        assert_eq!(
            kept(&file, OsStr::new(named)),
            Err(Stop::refused(format!(
                "{shown} holds bytes of the SHA-256 {held}, not {named}"
            ))),
            "{name}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_no_regular_file_is_refused_by_its_kind_whatever_bytes_it_would_give() {
    use std::fs;
    use std::io::Read;
    use std::os::unix::fs::symlink;

    let scratch = Scratch::new("kept-kinds");
    let at = |name: &str| scratch.0.join(name).into_os_string();
    let log = written(&scratch, "log.txt", b"abc");
    symlink(&log, at("link.txt")).expect("the link is made");
    assert_eq!(
        kept(&at("link.txt"), OsStr::new(ABC)),
        refused(
            &at("link.txt"),
            "[Errno 40] Too many levels of symbolic links"
        )
    );
    let fifo = rustix::fs::Mode::from_raw_mode(0o600);
    rustix::fs::mknodat(
        rustix::fs::CWD,
        Path::new(&at("fifo.txt")),
        rustix::fs::FileType::Fifo,
        fifo,
        0,
    )
    .expect("the FIFO is made");
    let mut both = (File::options().read(true).write(true))
        .open(at("fifo.txt"))
        .expect("the FIFO opens for reading and writing");
    both.write_all(b"abc").expect("the FIFO takes the bytes");
    assert_eq!(
        kept(&at("fifo.txt"), OsStr::new(ABC)),
        refused(&at("fifo.txt"), "it is no regular file")
    );
    let mut unread = [0u8; 3];
    both.read_exact(&mut unread)
        .expect("the FIFO still holds the bytes");
    assert_eq!(&unread, b"abc");
    fs::create_dir(at("directory")).expect("the directory is made");
    assert_eq!(
        kept(&at("directory"), OsStr::new(NONE)),
        refused(&at("directory"), "[Errno 21] Is a directory")
    );
    assert_eq!(
        kept(&at("absent.txt"), OsStr::new(NONE)),
        refused(&at("absent.txt"), "[Errno 2] No such file or directory")
    );
}

#[test]
fn a_file_at_the_byte_bound_is_read_and_one_byte_more_is_refused() {
    let scratch = Scratch::new("kept-bound");
    let log = written(&scratch, "unheld.txt", b"abc");
    assert_eq!(kept_within(&log, OsStr::new(ABC), 3), Ok(String::new()));
    assert_eq!(
        kept_within(&log, OsStr::new(ABC), 2),
        refused(&log, "it holds more than 2 bytes")
    );
}

#[test]
fn a_digest_of_another_form_is_refused_ahead_of_the_open_of_an_absent_file() {
    let scratch = Scratch::new("kept-digest");
    let absent = scratch.0.join("absent.txt").into_os_string();
    let upper = ABC.to_uppercase();
    let line = format!("{ABC}  -");
    let other = ABC.replacen('b', "g", 1);
    let rows = ["", &ABC[..63], &line, &upper, &other, "sha256"];
    for digest in rows {
        assert_eq!(
            kept(&absent, OsStr::new(digest)),
            Err(Stop::refused(format!(
                "the digest '{digest}' is not 64 lowercase hexadecimal digits"
            ))),
            "{digest:?}"
        );
    }
    let mut bytes = ABC.as_bytes().to_vec();
    bytes[0] = 0xff;
    let stopped = kept(&absent, &OsString::from_vec(bytes)).expect_err("the digest is refused");
    assert!(
        stopped.named && stopped.stderr.starts_with("the digest '"),
        "{}",
        stopped.stderr
    );
}
