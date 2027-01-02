use std::ffi::OsString;
use std::path::Path;

use super::batches::firsts;
use super::{USAGE, answer};
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::{Row, left, replay, with_row};

/// The count that `verification/reach/measure.sh` freezes `cluster-extent` under and hands to
/// `batches`: the `same_time` limit at which the profile's text states that each of its roots
/// ends done.
const EXTENT: &str = "same_time=800";

/// The row whose recovery profile has batches: its operand `RECOVERY` names `upload`, a profile
/// of the row's run, beside `cluster-long`, and its operand `RESTARTS` is `restarts=7`. The
/// manifest of `upload` that the row recorded states no `restarts`.
const SHARED: &str = "batches: a recovery profile and the long profile share a name";

/// The row [`SHARED`] with its count stated: the line that the replay puts behind the recorded
/// lines of `scratch/manifests/upload.manifest` ahead of the tool's word.
const SHARED_STATED: &str = "restarts = 7\n";

/// The three files that `batches` writes under its scratch directory.
const WRITTEN: [&str; 3] = ["run.json", "merge.list", "violations.txt"];

/// Fails where the directory `scratch` holds an entry under one of the names of [`WRITTEN`]. The
/// look follows no link ([`left`]), so a link that names nothing counts as an entry.
fn none_written(scratch: &Path, leg: &str) {
    for file in WRITTEN {
        assert_eq!(
            left(&scratch.join(file)),
            None,
            "{leg}: the word left {file}"
        );
    }
}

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

/// Takes the count of `cluster-extent` out of the record that the tool left at `record` for the
/// row `name`, and does nothing where the directory holds no entry at the path ([`left`]).
///
/// # Panics
///
/// `without_extent` panics as [`left`] does, at an entry that is no text of a file, so a record
/// that a refused word left behind is not passed over as absent, and where the record holds the
/// member another number of times than once.
fn without_extent(record: &Path, name: &str) {
    let Some(left) = left(record) else {
        return;
    };
    let counts = "\"counts\": {";
    let held = format!("{counts}\"cluster-extent\": \"{EXTENT}\", ");
    assert_eq!(left.matches(&held).count(), 1, "{name}: {left}");
    std::fs::write(record, left.replacen(&held, counts, 1)).expect("the record is written");
}

/// Each recorded row holds how an inline program of the reach measurement ended under Python
/// 3.9.25 over a build's messages or a run's scratch directory, with the three files it left,
/// and the tool's word ends alike and leaves the same bytes, but for one member of the record:
/// the tool names the count of `cluster-extent`, an operand the program did not take. Each
/// record the tool leaves holds that member first among its counts, with `EXTENT` as the row's
/// operand, and the replay takes it out ahead of the comparison.
///
/// NOT KEPT: on the row [`SHARED`] as it was recorded, whose program ended with 0 and left three
/// files, the tool ends with 2 and leaves none
/// ([`the_recorded_row_of_a_recovery_sweep_without_its_count_ends_with_2_and_no_file`]).
#[test]
fn each_recorded_step_ends_as_the_program_did_and_leaves_its_files() {
    replay(include_str!("recorded.json"), |row| {
        // The replay compares this one row's program with the tool under another input than the
        // recorded one: the row's files with its count stated in the manifest.
        if row.name == SHARED {
            let manifest = row.dir.join("scratch/manifests/upload.manifest");
            let mut stated = std::fs::read_to_string(&manifest).expect("the row's manifest");
            stated.push_str(SHARED_STATED);
            std::fs::write(&manifest, stated).expect("the manifest is written");
        }
        let ended = answer(&words(row, EXTENT), row.dir, || {
            lines(&row.text("stdin").unwrap_or_default())
        });
        without_extent(&row.dir.join("scratch/run.json"), row.name);
        ended
    });
}

/// The row [`SHARED`] as it was recorded: the program that `batches` replaced ended with 0 and
/// left the run's three files, and the tool ends with 2 and one line and leaves no entry under
/// the three names. The row's operands state `restarts=7` for `upload`, whose manifest states no
/// `restarts`.
#[test]
fn the_recorded_row_of_a_recovery_sweep_without_its_count_ends_with_2_and_no_file() {
    with_row(include_str!("recorded.json"), SHARED, |row| {
        assert_eq!(
            row.row.get("code"),
            Some(&Value::Integer(0u64.into())),
            "premise: the row's program ended with 0"
        );
        let Some(Value::Object(written)) = row.row.get("written") else {
            panic!("premise: the row's program left files");
        };
        for file in WRITTEN {
            let left = written.get(&format!("scratch/{file}"));
            assert!(
                matches!(left, Some(Value::String(_))),
                "premise: the row's program left {file}"
            );
        }
        let ended = answer(&words(row, EXTENT), row.dir, || {
            lines(&row.text("stdin").unwrap_or_default())
        });
        let line = "measure.sh: the manifest of the sweep upload states no restarts where the run states \
                    restarts=7 (scratch/manifests/upload.manifest)";
        assert_eq!(ended, Err(Stop::exit(2, line)));
        none_written(&row.dir.join("scratch"), SHARED);
    });
}

/// The kinds of entry that are no text of a file.
const NO_TEXT: [&str; 3] = [
    "bytes that are no UTF-8",
    "a link that names nothing",
    "a directory",
];

/// Makes an entry of `kind`, one of [`NO_TEXT`], at `path`.
fn no_text(path: &Path, kind: &str) {
    match kind {
        "bytes that are no UTF-8" => {
            std::fs::write(path, [0xff, 0xfe]).expect("premise: a file that is no UTF-8");
        }
        "a link that names nothing" => std::os::unix::fs::symlink("names-nothing", path)
            .expect("premise: a link that names nothing"),
        _ => std::fs::create_dir(path).expect("premise: a directory"),
    }
}

/// The replay passes over a record only where the directory holds no entry of its name. A record
/// that is no text, a link that names nothing and a directory at the record's path each fail
/// it, so a word that was refused and left a record behind is not compared as one that left
/// none.
#[test]
fn the_replay_fails_at_a_record_that_is_no_text_and_passes_over_an_absent_one() {
    let scratch = Scratch::new("reach-record");
    let record = scratch.0.join("run.json");
    without_extent(&record, "no record");
    let left = std::fs::read_dir(&scratch.0).expect("the directory lists");
    assert_eq!(
        left.count(),
        0,
        "the look at an absent record left an entry"
    );
    for kind in NO_TEXT {
        let scratch = Scratch::new("reach-record");
        let record = scratch.0.join("run.json");
        no_text(&record, kind);
        let passed = std::panic::catch_unwind(|| without_extent(&record, kind));
        assert!(
            passed.is_err(),
            "{kind} at the record's path passed as absent"
        );
    }
}

/// A recorded document of one row whose program was refused and left none of the three files.
const REFUSED: &str = r#"{"rows": [{"name": "a refused word", "dirs": ["scratch"], "code": 2,
    "stdout": "", "stderr": "refused\n", "written": {"scratch/run.json": null,
    "scratch/merge.list": null, "scratch/violations.txt": null}}]}"#;

/// The shared comparison of a replay takes a file as not left only where the directory holds no
/// entry of its name. A form that ends as the recorded program did and leaves nothing passes.
/// One that leaves, under any of the three names, bytes that are no UTF-8, a link that names
/// nothing or a directory fails at that entry.
#[test]
fn a_replay_fails_where_a_refused_form_left_an_entry_that_is_no_text() {
    let refused = || -> Result<String, Stop> { Err(Stop::exit(2, "refused")) };
    replay(REFUSED, |_| refused());
    for file in WRITTEN {
        for kind in NO_TEXT {
            let failed = std::panic::catch_unwind(|| {
                replay(REFUSED, |row| {
                    no_text(&row.dir.join("scratch").join(file), kind);
                    refused()
                });
            });
            let Err(panic) = failed else {
                panic!("{kind} at {file} passed as a file that was not left");
            };
            let message = panic.downcast_ref::<String>().expect("a panic with a text");
            assert!(
                message.contains("an entry stands and is no text"),
                "{kind} at {file}: {message}"
            );
        }
    }
}

/// The long profile's counts as `verification/reach/measure.sh` hands them to `batches`.
const LONG: &str = "turns=100000000,records=10000000,bytes=480000000";

/// The count lines of the three manifests of [`counted`] where each states its sweep's counts as
/// the script's operands state them, beside one count at the supervisor's default.
const STATED: [&str; 3] = [
    "restarts = 20\nsame_time = 400\n",
    "turns = 100000000\nrecords = 10000000\nbytes = 480000000\n",
    "same_time = 800\nturns = 20000\n",
];

/// The lines that a root of each sweep of [`counted`] prints for its counts, beside
/// the lines that every root prints, where those counts are the script's: the worker prints
/// `turns` and `same_time`, and of the script's counts `cluster-long` names the first and
/// `cluster-extent` the second.
const DECLARED: [&str; 3] = [
    "",
    "declared_turns: 100000000\n",
    "declared_same_time: 800\n",
];

/// A run of three counted sweeps, the recovery profile `recover`, `cluster-long` and
/// `cluster-extent`, each with one batch of one root that passes, and the words of `batches`
/// over it with the script's counts. `counts` holds the count lines of each sweep's manifest,
/// in that order, and `declared` the lines that each sweep's root prints for its counts.
fn counted(counts: [&str; 3], declared: [&str; 3]) -> (Scratch, Vec<OsString>) {
    let scratch = Scratch::new("reach-counted");
    let file = |path: &str, text: &str| {
        let path = scratch.0.join(path);
        std::fs::create_dir_all(path.parent().expect("a file stands in a directory"))
            .expect("the file's directory is made");
        std::fs::write(path, text).expect("the file is written");
    };
    file(
        "archive/build",
        "{\"record\": {\"provenance\": {\"revision\": \"c0\", \"dirty\": false, \"untracked\": 0, \
         \"environment\": {\"RUSTFLAGS\": \"-C f\"}}}}",
    );
    let sweeps = ["recover", "cluster-long", "cluster-extent"];
    for ((profile, counts), declared) in sweeps.iter().zip(counts).zip(declared) {
        file(&format!("scratch/prof/{profile}-1-9.profraw"), "profile");
        file(
            &format!("scratch/out/{profile}-1.out"),
            &format!(
                "sweep: ready\nroot: 1\ncode: 0\nterminal: complete pass fired=03 required=03\n\
                 counts: true\nprofile: {profile}\n{declared}end: 1\n"
            ),
        );
        file(
            &format!("scratch/manifests/{profile}.manifest"),
            &format!("toolchain = t\nbuild = b\nexecutable = e\n{counts}"),
        );
    }
    let words = [
        "batches",
        "scratch",
        "recover cluster-long cluster-extent",
        "recover",
        "restarts=20",
        LONG,
        EXTENT,
        "c0",
        "-C f",
        "1",
        "1",
        "archive/build",
    ];
    (scratch, words.iter().map(OsString::from).collect())
}

/// The record's counts of the run of [`counted`], as the script's operands state them.
fn stated_counts() -> String {
    format!(
        "\"counts\": {{\"cluster-extent\": \"{EXTENT}\", \"cluster-long\": \"{LONG}\", \
         \"recover\": \"restarts=20\"}}"
    )
}

/// `batches` compares each count that the record states for a name among the run's profiles with
/// that name's manifest in the scratch directory. Where each manifest states its sweep's counts
/// the word writes the record with them. A manifest that states another value for one key of its
/// sweep, or none, ends the word with 2 and one line that names the sweep, the key, both values
/// and the manifest, and the word leaves none of its three files: the recovery sweep at the
/// supervisor's default, the long sweep with each of its three keys at the default by itself,
/// and the extent sweep at the default and without the key.
#[test]
fn a_manifest_that_states_another_count_than_the_run_states_ends_the_word_with_no_record() {
    let (scratch, words) = counted(STATED, DECLARED);
    let tally = answer(&words, &scratch.0, Vec::new);
    assert_eq!(
        tally.as_deref(),
        Ok(
            "recover: 1 of 1 roots pass\ncluster-long: 1 of 1 roots pass\n\
            cluster-extent: 1 of 1 roots pass\n"
        )
    );
    let record = std::fs::read_to_string(scratch.0.join("scratch/run.json")).expect("the record");
    assert!(record.contains(&stated_counts()), "{record}");
    let legs = [
        (
            0,
            "restarts = 1\n",
            "the manifest of the sweep recover states restarts = 1 where the run states restarts=20 \
             (scratch/manifests/recover.manifest)",
        ),
        (
            1,
            "turns = 20000\nrecords = 10000000\nbytes = 480000000\n",
            "the manifest of the sweep cluster-long states turns = 20000 where the run states \
             turns=100000000 (scratch/manifests/cluster-long.manifest)",
        ),
        (
            1,
            "turns = 100000000\nrecords = 1000000\nbytes = 480000000\n",
            "the manifest of the sweep cluster-long states records = 1000000 where the run states \
             records=10000000 (scratch/manifests/cluster-long.manifest)",
        ),
        (
            1,
            "turns = 100000000\nrecords = 10000000\nbytes = 48000000\n",
            "the manifest of the sweep cluster-long states bytes = 48000000 where the run states \
             bytes=480000000 (scratch/manifests/cluster-long.manifest)",
        ),
        (
            2,
            "same_time = 400\n",
            "the manifest of the sweep cluster-extent states same_time = 400 where the run states \
             same_time=800 (scratch/manifests/cluster-extent.manifest)",
        ),
        (
            2,
            "turns = 20000\n",
            "the manifest of the sweep cluster-extent states no same_time where the run states \
             same_time=800 (scratch/manifests/cluster-extent.manifest)",
        ),
    ];
    for (sweep, given, line) in legs {
        let mut counts = STATED;
        counts[sweep] = given;
        let (scratch, words) = counted(counts, DECLARED);
        let ended = answer(&words, &scratch.0, Vec::new);
        let stop = Stop::exit(2, &format!("measure.sh: {line}"));
        assert_eq!(ended, Err(stop), "{given:?}");
        none_written(&scratch.0.join("scratch"), given);
    }
}

/// `batches` compares a count that the record states and the worker prints for a root, `turns`
/// of `cluster-long` and `same_time` of `cluster-extent`, with the line `declared_<key>` of each
/// root of that profile's batches, which the worker writes from the manifest it ran the root
/// under. The manifest in the scratch directory does not stand in for that line: with each
/// manifest there stating the record's counts, a root that declares the supervisor's default,
/// no number or no such count at all, and a root that declares the count twice, each end the
/// word with 2 and one line that names the batch and the root, and the word leaves none of its
/// three files.
#[test]
fn a_root_that_declares_another_count_than_the_run_states_ends_the_word_with_no_record() {
    let legs = [
        (
            2,
            "declared_same_time: 400\n",
            "the batch cluster-extent 1: root 1 declares same_time = 400 where the run states \
             same_time=800",
        ),
        (
            2,
            "declared_same_time: unavailable\n",
            "the batch cluster-extent 1: root 1 declares same_time = unavailable where the run \
             states same_time=800",
        ),
        (
            2,
            "",
            "the batch cluster-extent 1: root 1 declares no same_time where the run states \
             same_time=800",
        ),
        (
            2,
            "declared_same_time: 400\ndeclared_same_time: 800\n",
            "the batch cluster-extent 1: root 1 prints `declared_same_time` twice",
        ),
        (
            1,
            "declared_turns: 20000\n",
            "the batch cluster-long 1: root 1 declares turns = 20000 where the run states \
             turns=100000000",
        ),
        (
            1,
            "",
            "the batch cluster-long 1: root 1 declares no turns where the run states \
             turns=100000000",
        ),
        (
            1,
            "declared_turns: 20000\ndeclared_turns: 100000000\n",
            "the batch cluster-long 1: root 1 prints `declared_turns` twice",
        ),
    ];
    for (sweep, printed, line) in legs {
        let mut declared = DECLARED;
        declared[sweep] = printed;
        let (scratch, words) = counted(STATED, declared);
        let ended = answer(&words, &scratch.0, Vec::new);
        let stop = Stop::exit(2, &format!("measure.sh: {line}"));
        assert_eq!(ended, Err(stop), "{printed:?}");
        none_written(&scratch.0.join("scratch"), printed);
    }
}

/// A name of `RECOVERY` that is also the long profile's takes the long profile's operand alone:
/// its count in the record is `LONG`, and its manifest is compared with `LONG` and not with
/// `RESTARTS`, which that manifest does not state.
#[test]
fn a_name_of_recovery_that_is_the_long_profile_takes_the_long_operand_alone() {
    let (scratch, mut words) = counted(STATED, DECLARED);
    words[3] = OsString::from("recover cluster-long");
    let tally = answer(&words, &scratch.0, Vec::new);
    assert!(tally.is_ok(), "{tally:?}");
    let record = std::fs::read_to_string(scratch.0.join("scratch/run.json")).expect("the record");
    assert!(record.contains(&stated_counts()), "{record}");
}

/// A counted name is compared by its place among `PROFILES`, not by its batches: with a last
/// root of 0 no profile has a batch, and a manifest that states another count than the record's
/// still ends the word.
#[test]
fn a_counted_profile_with_no_batch_is_compared_by_its_place_among_the_profiles() {
    let mut counts = STATED;
    counts[2] = "same_time = 400\n";
    let (scratch, mut words) = counted(counts, DECLARED);
    words[9] = OsString::from("0");
    let ended = answer(&words, &scratch.0, Vec::new);
    let line = "measure.sh: the manifest of the sweep cluster-extent states same_time = 400 where the run \
                states same_time=800 (scratch/manifests/cluster-extent.manifest)";
    assert_eq!(ended, Err(Stop::exit(2, line)));
    none_written(&scratch.0.join("scratch"), "a last root of 0");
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
