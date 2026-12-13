use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::{Host, USAGE, answer, started};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::replay;

/// Each recorded row holds how the GenMC recipe's inline program ended under Python 3.9.25 over
/// a provisioned prefix and stand-ins for `ldd`, the compilers and `rustc`, with the record it
/// printed and the `identity.json` it left, and the tool ends alike and leaves the same bytes.
/// A stand-in named by a bare word is the one in the row's `bin/`.
#[test]
fn each_recorded_prefix_gives_the_program_s_record() {
    let environ: Environ = std::env::vars_os().collect();
    replay(include_str!("recorded.json"), |row| {
        let start = |words: &[&OsStr]| {
            let stand_in = row.dir.join("bin").join(words[0]);
            let bare = !words[0].as_encoded_bytes().contains(&b'/');
            let mut placed = words.to_vec();
            if bare {
                placed[0] = stand_in.as_os_str();
            }
            started(row.dir, &environ, &placed)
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
        top: Path::new("."),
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

    let name = "a_started_command_reads_the_end_of_input";
    if let Some(second) = rerun_with_open_input(module_path!(), name) {
        if let Err(report) = second {
            panic!("{report}");
        }
        return;
    }
    let words = ["/bin/sh", "-c", "read -r line; echo $?"].map(OsStr::new);
    let environ: Environ = std::env::vars_os().collect();
    let (code, stdout, _) = started(Path::new("."), &environ, &words).expect("the shell starts");
    assert_eq!((code, stdout.as_slice()), (0, &b"1\n"[..]));
}

#[test]
fn a_start_searches_the_handed_path_and_hands_the_handed_variables() {
    let scratch = Scratch::new("genmc-record-handed");
    script(
        &scratch.0.join("handed-probe"),
        "#!/bin/sh\nprintf '%s' \"$HANDED_MARK\"\n",
    );
    assert_eq!(std::env::var_os("HANDED_MARK"), None);
    let environ: Environ = vec![
        ("PATH".into(), scratch.0.clone().into_os_string()),
        ("HANDED_MARK".into(), "handed".into()),
    ];
    let words = [OsStr::new("handed-probe")];
    let (code, stdout, _) = started(Path::new("."), &environ, &words).expect("the stand-in starts");
    assert_eq!((code, stdout.as_slice()), (0, &b"handed"[..]));
    let own: Environ = std::env::vars_os().collect();
    let missed = started(Path::new("."), &own, &words).map(|(code, _, _)| code);
    assert_eq!(
        missed.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::NotFound)
    );
}

/// The kernel returns `ENOEXEC` for executable shell text that lacks a `#!` line. A `ran` file
/// would reveal shell fallback after `ENOEXEC`.
#[test]
fn a_file_the_kernel_refuses_fails_the_start_and_its_text_never_runs() {
    let scratch = Scratch::new("genmc-record-refused");
    script(&scratch.0.join("refused"), "echo ran > ran\n");
    let environ: Environ = vec![("PATH".into(), scratch.0.clone().into_os_string())];
    let refused = started(&scratch.0, &environ, &[OsStr::new("refused")]).map(|(code, _, _)| code);
    assert_eq!(
        refused.map_err(|error| error.raw_os_error()),
        Err(Some(libc::ENOEXEC))
    );
    let ran = scratch.0.join("ran").try_exists().expect("the entry reads");
    assert!(!ran);
}
