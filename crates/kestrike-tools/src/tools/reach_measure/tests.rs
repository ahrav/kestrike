use std::ffi::OsString;
use std::path::Path;

use super::batches::firsts;
use super::{USAGE, answer};
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::replay;

/// The lines of `text`, each with its line feed.
fn lines(text: &str) -> Vec<Result<String, Stop>> {
    text.split_inclusive('\n')
        .map(|line| Ok(line.to_owned()))
        .collect()
}

/// Each recorded row holds how an inline program of the reach measurement ended under Python
/// 3.9.25 over a build's messages or a run's scratch directory, with the three files it left,
/// and the tool's word ends alike and leaves the same bytes.
#[test]
fn each_recorded_step_ends_as_the_program_did_and_leaves_its_files() {
    replay(include_str!("recorded.json"), |row| {
        answer(&row.words(), row.dir, || {
            lines(&row.text("stdin").unwrap_or_default())
        })
    });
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
fn a_hold_off_its_process_s_command_line_leaves_the_caller_s_descriptors_open() {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    let (stop, stop_write) = std::io::pipe().expect("premise: a pipe");
    drop(stop_write);
    let (mut status_read, status) = std::io::pipe().expect("premise: a second pipe");
    let words = [
        stop.as_raw_fd().to_string(),
        status.as_raw_fd().to_string(),
        "true".to_owned(),
    ];
    let args: Vec<OsString> = words.iter().map(OsString::from).collect();
    let said = std::cell::RefCell::new(Vec::new());
    let checked = super::hold::checked(&args, &|line| said.borrow_mut().push(line.to_owned()));
    assert_eq!(checked.err(), Some(2), "{words:?}");
    let refusal = format!(
        "reach-measure: hold takes descriptors {} and {} once, from the command line of its own \
         process",
        words[0], words[1]
    );
    assert_eq!(said.take(), [refusal], "{words:?}");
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
            "a_hold_off_its_process_s_command_line_leaves_the_caller_s_descriptors_open",
        ),
    ];
    let cases: Vec<&str> = refusals.iter().map(String::as_str).collect();
    crate::restart::quiet(
        "tools::reach_measure::",
        &case_id(module_path!(), NAME),
        &cases,
    );
}
