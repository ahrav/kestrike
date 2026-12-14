use std::ffi::OsString;

use super::{USAGE, answer};
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::replay;

/// Each recorded row holds how an inline program of the fuzz lane ended under Python 3.9.25 for
/// a log and its operands, with the record it left, and the tool's word for the same judgment
/// ends alike and leaves the same bytes in the record.
#[test]
fn each_recorded_judgment_ends_as_the_program_did_and_leaves_its_record() {
    replay(include_str!("recorded.json"), |row| answer(&row.words()));
}

#[test]
fn a_command_line_of_another_form_is_refused_with_the_usage() {
    for words in [
        &[][..],
        &["control"],
        &["control", "log"],
        &["control", "log", "1", "2"],
        &["target", "record", "log", "campaign", "12"],
        &["judge", "log", "1"],
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        assert_eq!(answer(&args), Err(Stop::exit(2, USAGE)), "{words:?}");
    }
}

/// The log holds the audit's line ahead of the report of the signal, so the exit code alone
/// decides each row: a deadline's 124, an unread exit's 125 and the 129, 130, 137 and 143 of
/// SIGHUP, SIGINT, SIGKILL and SIGTERM earn no credit, and the codes beside them do.
#[test]
fn a_control_that_ends_with_a_stop_s_code_earns_no_credit() {
    let scratch = crate::paths::tests::Scratch::new("fuzz-credit-stopped");
    let log = scratch.0.join("control.txt");
    let text = "fuzz: audited and tore down planted: planted: complete violation\n\
                ==1== ERROR: libFuzzer: deadly signal\n";
    std::fs::write(&log, text).expect("the log is written");
    let judged = |code: &str| {
        let words = [OsString::from("control"), log.clone().into(), code.into()];
        answer(&words)
    };
    for code in ["124", "125", "129", "130", "137", "143"] {
        assert_eq!(judged(code), Err(Stop::exit(1, "")), "{code}");
    }
    for code in [
        "1", "77", "123", "126", "128", "131", "134", "136", "138", "142", "144",
    ] {
        assert_eq!(judged(code), Ok(String::new()), "{code}");
    }
}
