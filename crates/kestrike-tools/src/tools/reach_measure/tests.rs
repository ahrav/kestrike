use std::ffi::OsString;
use std::path::Path;

use super::batches::firsts;
use super::{USAGE, answer};
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::{Row, left, replay, with_row};

/// The count that `verification/reach/measure.sh` freezes `cluster-extent` under and hands to
/// `batches`: the `same_time` limit at which the profile's text states that each of its roots
/// ends done.
const EXTENT: &str = "same_time=800";

/// The words of a recorded row, with `extent` as the sixth operand of `batches`: a recorded
/// row holds the ten operands of its program.
fn words(row: &Row<'_>, extent: &str) -> Vec<OsString> {
    let mut words = row.words();
    if words.first().is_some_and(|word| word == "batches") {
        words.insert(6, OsString::from(extent));
    }
    words
}

/// The lines of `text`, each with its line feed.
fn lines(text: &str) -> Vec<Result<String, Stop>> {
    text.split_inclusive('\n')
        .map(|line| Ok(line.to_owned()))
        .collect()
}

/// Each recorded row holds how an inline program of the reach measurement ended under Python
/// 3.9.25 over a build's messages or a run's scratch directory, with the three files it left,
/// and the tool's word ends alike and leaves the same bytes, but for one member of the record:
/// the tool names the count of `cluster-extent`, an operand the program did not take. Each
/// record the tool leaves holds that member first among its counts, with `EXTENT` as the row's
/// operand, and the replay takes it out ahead of the comparison. Two rows hold the tool's own
/// lines where the program said less: "batches: a profile with no pass and a violation" in
/// `violations.txt`, and "batches: a credited code with a terminal that is no pass" on standard
/// error, where the program named the first bad root alone. The manifest of "batches: a recovery
/// profile and the long profile share a name" holds the count that the row's operand states, as
/// each manifest of a run does; the program read no count of a manifest.
#[test]
fn each_recorded_step_ends_as_the_program_did_and_leaves_its_files() {
    replay(include_str!("recorded.json"), |row| {
        let ended = answer(&words(row, EXTENT), row.dir, || {
            lines(&row.text("stdin").unwrap_or_default())
        });
        let record = row.dir.join("scratch/run.json");
        if let Some(text) = left(&record) {
            let counts = "\"counts\": {";
            let held = format!("{counts}\"cluster-extent\": \"{EXTENT}\", ");
            assert_eq!(text.matches(&held).count(), 1, "{}: {text}", row.name);
            std::fs::write(&record, text.replacen(&held, counts, 1))
                .expect("the record is written");
        }
        ended
    });
}

/// The replay sees a record that a refused start left whatever its bytes are: a text, which the
/// comparison refuses, and bytes that are no text. With no record the same row passes.
#[test]
fn a_record_left_behind_a_refusal_fails_the_replay_whatever_its_bytes() {
    const REFUSED: &str = r#"{"rows": [{"name": "a refused start", "dirs": ["scratch"],
        "stdout": "", "stderr": "no run\n", "code": 2, "written": {"scratch/run.json": null}}]}"#;
    for (record, seen) in [
        (None, false),
        (Some(&b"{}\n"[..]), true),
        (Some(b"\xff\n"), true),
    ] {
        let replayed = std::panic::catch_unwind(|| {
            replay(REFUSED, |row| {
                if let Some(bytes) = record {
                    let place = row.dir.join("scratch/run.json");
                    std::fs::write(place, bytes).expect("the record is left");
                }
                Err(Stop::exit(2, "no run"))
            });
        });
        assert_eq!(replayed.is_err(), seen, "{record:?}");
    }
}

/// The record names the count of `cluster-extent` as the operand states it, so a change of the
/// script's count reaches the record: a limit other than the script's is recorded as given.
#[test]
fn the_record_names_the_count_of_the_extent_profile_as_the_operand_states_it() {
    let record = with_row(
        include_str!("recorded.json"),
        "batches: a run of two profiles in two batches each",
        |row| {
            answer(&words(row, "same_time=1600"), row.dir, Vec::new)
                .expect("the batches are judged");
            std::fs::read_to_string(row.dir.join("scratch/run.json")).expect("the run's record")
        },
    );
    let counts = "\"counts\": {\"cluster-extent\": \"same_time=1600\", \"cluster-long\": ";
    assert!(record.contains(counts), "{record}");
}

/// The block that a root of `profile` prints: `ending` gives its `code`, `terminal` and `counts`.
fn block(profile: &str, root: u32, ending: [&str; 3]) -> String {
    let [code, terminal, counts] = ending;
    format!(
        "root: {root}\nprofile: {profile}\ncode: {code}\nterminal: {terminal}\ncounts: {counts}\nend: {root}\n"
    )
}

const PASS: [&str; 3] = ["0", "complete pass at turn 9", "true"];
const VIOLATION: [&str; 3] = ["1", "complete violation of a rule", "false"];
const CAPPED: [&str; 3] = ["3", "infrastructure cap", "false"];

/// The ending of `batches` over two profiles of two batches each, with the endings of the roots
/// of each batch of `changed` in the place of a pass, behind `further` on the row's directory. No
/// file of the run's record stands behind it.
fn stopped(changed: &[(&str, u32, [[&str; 3]; 2])], further: impl FnOnce(&Path)) -> Stop {
    with_row(
        include_str!("recorded.json"),
        "batches: a run of two profiles in two batches each",
        |row| {
            for &(profile, first, [one, other]) in changed {
                let text = format!(
                    "sweep: ready\n{}{}",
                    block(profile, first, one),
                    block(profile, first + 1, other)
                );
                let out = row.dir.join(format!("scratch/out/{profile}-{first}.out"));
                std::fs::write(out, text).expect("the batch's output is written");
            }
            further(row.dir);
            let stop = answer(&words(row, EXTENT), row.dir, Vec::new)
                .expect_err("the run is no complete one");
            for file in ["run.json", "merge.list", "violations.txt"] {
                let left = std::fs::symlink_metadata(row.dir.join("scratch").join(file));
                let absent = left.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
                assert!(absent, "{file} stands behind {stop:?}");
            }
            stop
        },
    )
}

/// The line of a bad root that [`CAPPED`] ended.
fn bad(profile: &str, first: u32, root: u32) -> String {
    format!(
        "measure.sh: the batch {profile} {first}: root {root} is no complete run of {profile} \
         (code 3, terminal 'infrastructure cap', counts false, profile {profile})\n"
    )
}

/// The line of a violating root.
fn violating(profile: &str, first: u32, root: u32) -> String {
    format!(
        "measure.sh: {profile} root {root} ended in a violation (scratch/out/{profile}-{first}.out); \
         run it again with `campaign sim run --archive archive --manifest COPY`, where COPY is a \
         copy of scratch/manifests/{profile}.manifest whose `root` is {root}\n"
    )
}

/// One stop names the first bad root of each batch that holds one, in the order of the batches:
/// a batch with two names one, and a batch of complete runs none.
#[test]
fn one_stop_names_the_bad_root_of_each_batch() {
    let stop = stopped(
        &[
            ("upload", 1, [PASS, CAPPED]),
            ("cluster", 1, [PASS, PASS]),
            ("cluster", 3, [CAPPED, CAPPED]),
        ],
        |_| {},
    );
    let lines = [bad("upload", 1, 2), bad("cluster", 3, 3)].concat();
    assert_eq!(stop, Stop::exit(2, lines.trim_end()));
}

/// A stop at a bad root names each violation of the run behind the bad roots: one of a batch
/// ahead of the bad root, one of its own batch behind it and one of a later profile.
#[test]
fn a_stop_at_a_bad_root_names_the_violations_that_the_run_found() {
    let stop = stopped(
        &[
            ("upload", 1, [PASS, VIOLATION]),
            ("upload", 3, [CAPPED, VIOLATION]),
            ("cluster", 3, [VIOLATION, PASS]),
        ],
        |_| {},
    );
    let lines = [
        bad("upload", 3, 3),
        violating("upload", 1, 2),
        violating("upload", 3, 4),
        violating("cluster", 3, 3),
    ];
    assert_eq!(stop, Stop::exit(2, lines.concat().trim_end()));
}

/// A fault in a batch's form and a file that cannot be read each end the read at their batch,
/// with their own status and line, behind the bad root and ahead of the violation read by then.
/// The violation of the last batch stays unread.
#[test]
fn an_end_at_a_batch_names_what_the_batches_ahead_of_it_hold() {
    let changed = [
        ("upload", 1, [VIOLATION, CAPPED]),
        ("cluster", 3, [VIOLATION, PASS]),
    ];
    let around = |own: &str| {
        let lines = [
            bad("upload", 1, 2),
            own.to_owned(),
            violating("upload", 1, 1),
        ];
        lines.concat()
    };
    let unwritten = stopped(&changed, |dir| {
        let profile = dir.join("scratch/prof/cluster-1-4242.profraw");
        std::fs::remove_file(profile).expect("the batch's profile is removed");
    });
    let own = "measure.sh: the batch cluster 1 wrote 0 profiles\n";
    assert_eq!(unwritten, Stop::exit(2, around(own).trim_end()));
    let unread = stopped(&changed, |dir| {
        let out = dir.join("scratch/out/cluster-1.out");
        std::fs::write(out, b"sweep: ready\n\xff\n").expect("the batch's output is written");
    });
    let (lines, tail) = (
        unread.stderr.as_str(),
        "cluster-1.out: bytes that are no UTF-8\n",
    );
    let own = lines
        .strip_prefix(&bad("upload", 1, 2))
        .and_then(|rest| rest.strip_suffix(&violating("upload", 1, 1)));
    assert!(
        own.is_some_and(|own| own.starts_with("reach-measure: ") && own.ends_with(tail)),
        "{lines}"
    );
    assert_eq!((unread.code, unread.named), (1, false), "{lines}");
}

/// A sweep whose manifest holds another count than the operand states ends the run with no record
/// and one line that names the sweep, both values and the manifest: a recovery profile, the long
/// profile, whose count is three settings, and the extent profile, which holds no such setting
/// here. A violation of the run stands behind the line. The manifests that hold the stated counts
/// leave the record.
#[test]
fn a_count_that_a_sweep_s_manifest_does_not_hold_ends_the_run_with_no_record() {
    const LONG: &str = "turns=100000000,records=10000000,bytes=480000000";
    let long = |turns: &str| format!("turns = {turns}\nrecords = 10000000\nbytes = 480000000\n");
    let legs = [
        (
            "recover-a",
            "restarts=20",
            "restarts = 20\n".to_owned(),
            "restarts=1",
            "restarts = 1\n".to_owned(),
        ),
        (
            "cluster-long",
            LONG,
            long("100000000"),
            "turns=20000,records=10000000,bytes=480000000",
            long("20000"),
        ),
        (
            "cluster-extent",
            EXTENT,
            format!("same_time = {}\n", 800),
            "same_time=None",
            String::new(),
        ),
    ];
    for (profile, stated, right, held, wrong) in legs {
        for (text, differs) in [(right, false), (wrong, true)] {
            with_row(
                include_str!("recorded.json"),
                "batches: a run of two profiles in two batches each",
                |row| {
                    let scratch = row.dir.join("scratch");
                    let write = |path: String, text: String| {
                        std::fs::write(scratch.join(path), text).expect("a file of the run");
                    };
                    for (first, ending) in [(1, VIOLATION), (3, PASS)] {
                        let roots = [
                            block(profile, first, ending),
                            block(profile, first + 1, PASS),
                        ];
                        let text = format!("sweep: ready\n{}", roots.concat());
                        write(format!("out/{profile}-{first}.out"), text);
                        write(
                            format!("prof/{profile}-{first}-7.profraw"),
                            "raw".to_owned(),
                        );
                    }
                    write(
                        format!("manifests/{profile}.manifest"),
                        format!("version = 2\n{text}"),
                    );
                    let mut words = words(row, EXTENT);
                    words[2] = OsString::from(format!("upload {profile}"));
                    let ended = answer(&words, row.dir, Vec::new);
                    let record = scratch.join("run.json");
                    if !differs {
                        assert!(ended.is_ok(), "{profile}: {ended:?}");
                        assert!(record.is_file(), "{profile}");
                        return;
                    }
                    let line = format!(
                        "measure.sh: the sweep {profile} is stated to run under {stated}, and its \
                         manifest scratch/manifests/{profile}.manifest holds {held}\n"
                    );
                    let lines = [line, violating(profile, 1, 1)].concat();
                    assert_eq!(ended, Err(Stop::exit(2, lines.trim_end())), "{profile}");
                    assert!(!record.exists(), "{profile}");
                },
            );
        }
    }
}

/// The read of the build's messages ends at the first line that refuses it: the lines behind
/// that line are not taken, so a build that stalls behind it holds the tool no longer.
#[test]
fn a_message_that_ends_the_read_ends_it_before_the_next_line_is_taken() {
    let args = [OsString::from("campaign-executable")];
    for fatal in [
        "not json\n",
        "[]\n",
        "{\"reason\": \"compiler-artifact\"}\n",
    ] {
        let mut taken = 0;
        let behind = std::iter::from_fn(|| {
            taken += 1;
            match taken {
                1 => Some(Ok("{\"reason\": \"build-script-executed\"}\n".to_owned())),
                2 => Some(Ok(fatal.to_owned())),
                _ => panic!("{fatal:?}: a line behind the fatal one is taken"),
            }
        });
        let ended = answer(&args, Path::new("."), || behind);
        assert!(
            matches!(&ended, Err(stop) if *stop != Stop::exit(2, USAGE)),
            "{fatal:?}: {ended:?}"
        );
    }
}

/// The batch starts are made one at a time, so a count of batches that no memory holds is
/// checked from its first batch on.
#[test]
fn the_batch_starts_are_made_as_they_are_taken() {
    let starts = |last, width, count| -> Vec<i64> {
        let starts = firsts(last, width).expect("a width that is not zero");
        starts.take(count).collect()
    };
    assert_eq!(starts(i64::MAX, 1, 3), [1, 2, 3]);
    assert_eq!(starts(i64::MAX, i64::MAX, 3), [1]);
    assert_eq!(starts(12, 5, 9), [1, 6, 11]);
    assert_eq!(starts(-5, -2, 9), [1, -1, -3]);
    assert_eq!(starts(0, 1, 9), [] as [i64; 0]);
    assert!(firsts(9, 0).is_err());
}

#[test]
fn a_command_line_of_another_form_is_refused_with_the_usage() {
    for words in [
        &[][..],
        &["campaign-executable", "-"],
        &["batches", "scratch", "upload"],
        // Ten operands: one short of the eleven `batches` takes.
        &["batches", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10"],
        &["merge"],
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let refused = answer(&args, Path::new("."), || -> Vec<Result<String, Stop>> {
            panic!("no word reads standard input")
        });
        assert_eq!(refused, Err(Stop::exit(2, USAGE)), "{words:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_hold_over_descriptors_that_are_no_pipe_ends_of_their_side_ends_with_2() {
    use std::os::fd::AsRawFd;
    let (read, write) = std::io::pipe().expect("premise: a pipe");
    let (other, _kept) = std::io::pipe().expect("premise: a second pipe");
    let file = std::fs::File::open("/dev/null").expect("premise: the null device opens");
    let sink = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("premise: the null device opens for writing");
    let (read, write, other, file, sink) = (
        read.as_raw_fd().to_string(),
        write.as_raw_fd().to_string(),
        other.as_raw_fd().to_string(),
        file.as_raw_fd().to_string(),
        sink.as_raw_fd().to_string(),
    );
    let side = |number: &str, side: &str| {
        format!("reach-measure: descriptor {number} is no {side} end of a pipe")
    };
    let legs: [(&[&str], String); 9] = [
        (&[], USAGE.to_owned()),
        (&["--group", &read, &write], USAGE.to_owned()),
        (&["0", &write, "true"], USAGE.to_owned()),
        (&[&read, &read, "true"], side(&read, "write")),
        (&[&format!("0{read}"), &write, "true"], USAGE.to_owned()),
        (&[&write, &read, "true"], side(&write, "read")),
        (&[&file, &write, "true"], side(&file, "read")),
        (&[&read, &sink, "true"], side(&sink, "write")),
        (&[&read, &other, "true"], side(&other, "write")),
    ];
    for (words, line) in legs {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let said = std::cell::RefCell::new(Vec::new());
        let checked = super::hold::checked(&args, &|line| said.borrow_mut().push(line.to_owned()));
        assert_eq!(checked.err(), Some(2), "{words:?}");
        assert_eq!(said.take(), [line], "{words:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_hold_through_the_tool_s_entry_leaves_the_caller_s_descriptors_open() {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    let (stop, stop_write) = std::io::pipe().expect("premise: a pipe");
    drop(stop_write);
    let (mut status_read, status) = std::io::pipe().expect("premise: a second pipe");
    let words = [
        "hold".to_owned(),
        stop.as_raw_fd().to_string(),
        status.as_raw_fd().to_string(),
        "true".to_owned(),
    ];
    let args: Vec<OsString> = words.iter().map(OsString::from).collect();
    let refused = answer(&args, Path::new("."), || -> Vec<Result<String, Stop>> {
        panic!("no word reads standard input")
    });
    assert_eq!(refused, Err(Stop::exit(2, super::HELD)), "{words:?}");
    // SAFETY: `F_GETFD` takes the descriptor number by value and reads its flags.
    let open =
        unsafe { libc::fcntl(status.as_raw_fd(), libc::F_GETFD, libc::c_long::from(0_u8)) } != -1;
    assert!(open, "the caller's status end was closed");
    drop(status);
    let mut text = String::new();
    status_read
        .read_to_string(&mut text)
        .expect("the status pipe reads");
    assert_eq!(text, "", "the tool wrote to the caller's status end");
}

/// The cases of `reach-measure` run in a child of the test executable, and the child's standard
/// error stays empty: each refusal of `hold` reaches the sink its case reads.
#[cfg(target_os = "linux")]
#[test]
fn the_cases_of_reach_measure_leave_the_standard_error_of_their_process_empty() {
    use crate::restart::case_id;
    const NAME: &str = "the_cases_of_reach_measure_leave_the_standard_error_of_their_process_empty";
    let refusals = [
        case_id(
            module_path!(),
            "a_hold_over_descriptors_that_are_no_pipe_ends_of_their_side_ends_with_2",
        ),
        case_id(
            module_path!(),
            "a_hold_through_the_tool_s_entry_leaves_the_caller_s_descriptors_open",
        ),
    ];
    let cases: Vec<&str> = refusals.iter().map(String::as_str).collect();
    crate::restart::quiet(
        "tools::reach_measure::",
        &case_id(module_path!(), NAME),
        &cases,
    );
}
