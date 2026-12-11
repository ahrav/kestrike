use std::ffi::{OsStr, OsString};

use super::{Host, USAGE, answer, started};
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::replay;

/// Each recorded row holds how the GenMC recipe's inline program ended under Python 3.9.25 over
/// a provisioned prefix and stand-ins for `ldd`, the compilers and `rustc`, with the record it
/// printed and the `identity.json` it left, and the tool ends alike and leaves the same bytes.
/// A stand-in named by a bare word is the one in the row's `bin/`.
#[test]
fn each_recorded_prefix_gives_the_program_s_record() {
    replay(include_str!("recorded.json"), |row| {
        let start = |words: &[&OsStr]| {
            let stand_in = row.dir.join("bin").join(words[0]);
            let bare = !words[0].as_encoded_bytes().contains(&b'/');
            let mut placed = words.to_vec();
            if bare {
                placed[0] = stand_in.as_os_str();
            }
            started(row.dir, &placed)
        };
        let host = Host {
            top: row.dir,
            start: &start,
        };
        answer(&row.words(), &host)
    });
}

#[test]
fn another_count_of_operands_is_refused_with_the_usage() {
    let host = Host {
        top: std::path::Path::new("."),
        start: &|_| panic!("a refused command line starts no command"),
    };
    for count in [0, 7, 9] {
        let args = vec![OsString::from("word"); count];
        assert_eq!(answer(&args, &host), Err(Stop::exit(2, USAGE)), "{count}");
    }
}

/// A command the record starts reads the end of input at once, as under the inline program,
/// whose commands inherited its exhausted here-document: the tool's own standard input, an
/// open pipe here, does not reach the command.
#[test]
fn a_started_command_reads_the_end_of_input() {
    use crate::tools::json_field::replay_support::rerun_with_open_input;

    let name = "tools::genmc_record::tests::a_started_command_reads_the_end_of_input";
    if let Some(passed) = rerun_with_open_input(name) {
        assert!(passed, "the command waited on the tool's standard input");
        return;
    }
    let words = ["/bin/sh", "-c", "read -r line; echo $?"].map(OsStr::new);
    let (code, stdout, _) = started(std::path::Path::new("."), &words).expect("the shell starts");
    assert_eq!((code, stdout.as_slice()), (0, &b"1\n"[..]));
}
