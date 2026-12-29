//! Each case that names rows of `rerun_recorded.json` holds [`ended`] or [`rerun`] to the object each
//! row records, and checks a row that names a control beside it, whose recorded object differs. One
//! case checks [`judged_record`] for rows with written bytes at exit 0 or 1: admitted records must
//! match, verdict conflicts require `Ok(Some)`, and other refusals require `Ok(None)`. The other
//! cases start a stand-in launcher through [`rerun`] where a child alone shows the rule, and check
//! the private steps by value. Four of them run [`rerun`], [`ended`] and [`judged_record`] under a
//! limit on the requests that the calling thread makes of the test allocator, which no child
//! shares: a record of the judge whose read or parse finds no room is the marked fault, and three
//! recorded rows read as recorded under the same limit. Four more hold the rerun's reads of its
//! judge's outputs: an error stream that no sentence quotes stays unread, standard output is read
//! to its 73rd byte, an error stream that a sentence quotes is read whole and is the marked fault
//! where it finds no room, and a fault of the conclusion goes ahead of a failed close. No case
//! bounds the bytes of an error stream that is used.
//!
//! A case that needs a process setting of its own (a working directory, an environment, a umask, a
//! file size limit or SIGCHLD's disposition) runs a role: one case of the test executable, started
//! again with that setting through [`role_ran`], which ends a started role at [`ROLE_LIMIT`].

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};

use super::*;
use crate::heap::{limited, refusals};
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::{UNFIT_LIMIT, file, padded, sparse};
use crate::measurement_frame::edits_support::string;
use crate::measurement_frame::test_support::{items, members};
use crate::paths::tests::{Scratch, names_in};
use crate::process::SIGCHLD_NOCLDWAIT;
use crate::process_support::{Pinned, Stat, marker};
use crate::restart::{Start, bounded, role_needs_its_token, started_again};

const RECORDED: &str = include_str!("rerun_recorded.json");

const SH: &str = "/bin/sh";
const BASH: &str = "/bin/bash";

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is an object with distinct keys, not {other:?}"),
});

fn rows() -> &'static [Value] {
    items(DOCUMENT.get("rows").expect("the document holds rows"))
}

fn member<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row holds the member {key}"))
}

fn plain(value: &Value) -> &str {
    string(value).to_str().expect("the text holds no surrogate")
}

fn name_of(row: &Object) -> &str {
    plain(member(row, "name"))
}

fn named(name: &str) -> &'static Object {
    rows()
        .iter()
        .map(members)
        .find(|row| name_of(row) == name)
        .unwrap_or_else(|| panic!("a row is named {name}"))
}

fn of_case(case: &str) -> Vec<&'static Object> {
    let found: Vec<_> = rows()
        .iter()
        .map(members)
        .filter(|row| plain(member(row, "case")) == case)
        .collect();
    assert!(!found.is_empty(), "rows name the case {case}");
    found
}

fn code(row: &Object) -> Option<i32> {
    match member(row, "code") {
        Value::Null => None,
        Value::Integer(code) => Some(code.to_string().parse().expect("a code fits an i32")),
        other => panic!("a code is an integer or null, not {other:?}"),
    }
}

fn flag(row: &Object, key: &str) -> bool {
    match member(row, key) {
        Value::Bool(flag) => *flag,
        other => panic!("the member {key} is a Boolean, not {other:?}"),
    }
}

fn bytes_of_hex(row: &Object, key: &str) -> Vec<u8> {
    let digits = plain(member(row, key)).as_bytes();
    digits
        .chunks(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair).expect("hexadecimal digits are ASCII");
            u8::from_str_radix(pair, 16).expect("two hexadecimal digits")
        })
        .collect()
}

/// `written` returns the bytes of the row's record, each surrogate U+DC80 to U+DCFF as the byte it
/// escapes, or `None` where the child wrote no record.
fn written(row: &Object) -> Option<Vec<u8>> {
    match member(row, "record") {
        Value::Null => None,
        Value::String(text) => Some(text.to_os().expect("a record has an encoding").into_vec()),
        other => panic!("a record is a text or null, not {other:?}"),
    }
}

fn expected(row: &Object) -> &Value {
    member(row, "expected")
}

fn row_evidence(row: &Object) -> Option<&Text> {
    match member(row, "evidence") {
        Value::Null => None,
        Value::String(text) => Some(text),
        other => panic!("an evidence path is a text or null, not {other:?}"),
    }
}

/// `controlled` checks that the row's control, where it names one, records another object than the row.
fn controlled(row: &Object) {
    if let Value::String(control) = member(row, "control") {
        let control = control.to_str().expect("a row's name holds no surrogate");
        assert_ne!(
            expected(named(control)),
            expected(row),
            "the row {} records the object of its control {control}",
            name_of(row)
        );
    }
}

fn octal(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("\\{byte:03o}")).collect()
}

/// `stand_in` is the `sh` text that prints the row's two outputs, writes its record at the path of
/// `--record=` and ends as the row's child ended, the text the recorder gave the script's rerun.
fn stand_in(row: &Object) -> String {
    let mut lines = vec![
        "for arg do".to_owned(),
        "  case $arg in --record=*) record=${arg#--record=} ;; esac".to_owned(),
        "done".to_owned(),
    ];
    let (printed, said) = (bytes_of_hex(row, "stdout"), bytes_of_hex(row, "stderr"));
    if !printed.is_empty() {
        lines.push(format!("printf '{}'", octal(&printed)));
    }
    if !said.is_empty() {
        lines.push(format!("printf '{}' >&2", octal(&said)));
    }
    if let Some(record) = written(row) {
        lines.push(format!("printf '{}' > \"$record\"", octal(&record)));
    }
    lines.push(if flag(row, "killed") {
        "kill -s KILL $$".to_owned()
    } else {
        format!("exit {}", code(row).unwrap_or(0))
    });
    lines.join("\n") + "\n"
}

fn put(path: &Path, bytes: &[u8]) {
    File::create_new(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{} is written: {error}", path.display()));
}

fn stands(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// `folder` makes a directory of mode 0700 under any umask.
fn folder(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .and_then(|()| fs::set_permissions(path, fs::Permissions::from_mode(0o700)))
        .unwrap_or_else(|error| panic!("{} is made: {error}", path.display()));
}

/// The first line of a stand-in that marks its start in the file [`Bench::marker`] names.
const STARTING: &str = ": > \"$0.started\"\n";

fn environ() -> Environ {
    vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))]
}

/// `ran_in` runs `command` with `more` behind its words through the shared start, in `environ`,
/// with the null device as its standard input, and returns its output.
fn ran_in(environ: &Environ, command: &[OsString], more: &[OsString]) -> std::process::Output {
    let started = git::spawned(environ, &command[0], |control| {
        control
            .args(&command[1..])
            .args(more)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    started
        .and_then(std::process::Child::wait_with_output)
        .expect("the control starts")
}

fn text_of(path: &Path) -> Text {
    Text::from_os(path.as_os_str())
}

/// A case's scratch directory with an `evidence` directory in it and the path of a `target` that the
/// rerun makes.
struct Bench {
    scratch: Scratch,
    evidence: PathBuf,
    target: PathBuf,
}

impl Bench {
    fn new() -> Self {
        let scratch = Scratch::new("readiness-rerun");
        let evidence = scratch.0.join("evidence");
        folder(&evidence);
        let target = scratch.0.join("target");
        Self {
            scratch,
            evidence,
            target,
        }
    }

    /// `launcher` writes `body` as the stand-in that `/bin/sh` runs and returns the launcher's words.
    fn launcher(&self, body: &str) -> Vec<OsString> {
        self.launcher_of(SH, body)
    }

    fn launcher_of(&self, shell: &str, body: &str) -> Vec<OsString> {
        let path = self.scratch.0.join("stand-in.sh");
        put(&path, body.as_bytes());
        vec![OsString::from(shell), path.into_os_string()]
    }

    fn marker(&self) -> PathBuf {
        self.scratch.0.join("stand-in.sh.started")
    }

    fn made(&self) -> PathBuf {
        self.scratch.0.join("stand-in.sh.made")
    }

    /// The file that the stand-in of [`moving`] moves to the path of `--record=`.
    fn fixture(&self) -> PathBuf {
        self.scratch.0.join("stand-in.sh.record")
    }

    fn rerun(&self, command: &[OsString], environ: &Environ) -> Result<Value, Refusal> {
        let evidence = text_of(&self.evidence);
        rerun(
            command,
            &self.target,
            Some(&evidence),
            &Value::Null,
            &Value::Null,
            environ,
        )
    }

    fn emptied(&self) {
        assert_eq!(names_in(&self.target), Vec::<String>::new());
    }
}

fn moved(expected: &Value, from: &Text, to: &Text) -> Value {
    let mut moved = expected.clone();
    if let Value::Object(members) = &mut moved
        && let Some(Value::String(sentence)) = members.get_mut("missing")
    {
        *sentence = sentence.replace(&Text::from(from.repr()), &Text::from(to.repr()));
    }
    moved
}

/// `ended_row` calls [`ended`] with the row's exit code, stdout, stderr, `at/record.json`, and
/// evidence.
fn ended_row(row: &Object, at: &Path) -> Value {
    let record = at.join("record.json");
    if let Some(bytes) = written(row) {
        put(&record, &bytes);
    }
    let evidence = row_evidence(row).expect("a row of an ended child names its evidence");
    ended(
        code(row),
        &bytes_of_hex(row, "stdout"),
        &bytes_of_hex(row, "stderr"),
        &record,
        evidence,
    )
    .expect("a row's record finds room")
}

fn holds_its_rows(case: &str) {
    for row in of_case(case) {
        let scratch = Scratch::new("readiness-rerun");
        assert_eq!(
            &ended_row(row, &scratch.0),
            expected(row),
            "the row {}",
            name_of(row)
        );
        controlled(row);
    }
}

const ROW_CASES: [&str; 12] = [
    "a_wrong_shaped_or_oversized_directory_is_the_judges_refusal_passed_on",
    "the_rerun_reads_the_tools_exit_its_last_line_and_its_image_line",
    "an_exit_127_gives_no_digest_whatever_standard_output_holds",
    "a_record_is_admitted_only_at_the_exit_its_verdict_gives",
    "a_refusal_that_names_an_entry_with_a_line_feed_is_passed_on_whole",
    "a_wait_that_finds_no_child_gives_no_record_and_no_digest",
    "each_sentence_of_an_ended_child_fires_alone_beside_its_control",
    "a_standard_error_off_utf_8_or_with_two_line_feeds_or_a_line_separator_reads_as_the_script_reads_it",
    "a_record_off_each_condition_of_judged_record_is_no_record",
    "an_image_field_off_utf_8_or_off_64_hexadecimal_digits_gives_no_digest",
    "a_record_is_judged_by_the_exit_then_by_its_shape_and_then_by_its_verdict",
    "each_state_of_the_first_three_steps_reads_as_the_script_gives",
];

#[test]
fn every_row_names_a_case_of_this_file_and_a_row_named_once() {
    let mut names = Vec::new();
    for row in rows().iter().map(members) {
        let case = plain(member(row, "case"));
        assert!(
            ROW_CASES.contains(&case),
            "the row {} names the case {case}",
            name_of(row)
        );
        names.push(name_of(row));
    }
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "a name stands on two rows");
    let recorded = members(
        DOCUMENT
            .get("recorded")
            .expect("the document opens with recorded"),
    );
    for key in ["commit", "script", "python", "command", "program"] {
        assert!(
            matches!(recorded.get(key), Some(Value::String(_))),
            "recorded names its {key}"
        );
    }
    for key in ["commit", "script"] {
        let name = plain(member(recorded, key));
        let lower = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        assert!(name.len() == 40 && name.bytes().all(lower), "{key} {name}");
    }
    assert_eq!(plain(member(recorded, "python")), "3.9.25");
}

#[test]
fn a_wrong_shaped_or_oversized_directory_is_the_judges_refusal_passed_on() {
    holds_its_rows("a_wrong_shaped_or_oversized_directory_is_the_judges_refusal_passed_on");
}

#[test]
fn the_rerun_reads_the_tools_exit_its_last_line_and_its_image_line() {
    holds_its_rows("the_rerun_reads_the_tools_exit_its_last_line_and_its_image_line");
    through_rerun(named("a signal"));
}

#[test]
fn an_exit_127_gives_no_digest_whatever_standard_output_holds() {
    holds_its_rows("an_exit_127_gives_no_digest_whatever_standard_output_holds");
}

#[test]
fn a_record_is_admitted_only_at_the_exit_its_verdict_gives() {
    holds_its_rows("a_record_is_admitted_only_at_the_exit_its_verdict_gives");
}

#[test]
fn a_refusal_that_names_an_entry_with_a_line_feed_is_passed_on_whole() {
    holds_its_rows("a_refusal_that_names_an_entry_with_a_line_feed_is_passed_on_whole");
}

/// The lost status is [`ended`] with no code, whatever the outputs and the record hold, and the wait
/// reads `ECHILD` alone as that status.
#[test]
fn a_wait_that_finds_no_child_gives_no_record_and_no_digest() {
    holds_its_rows("a_wait_that_finds_no_child_gives_no_record_and_no_digest");
    let lost = waited(Err(io::Error::from_raw_os_error(libc::ECHILD)));
    assert!(matches!(lost, Waited::Lost));
    let wait_failed = waited(Err(io::Error::from_raw_os_error(libc::EINVAL)));
    assert!(
        matches!(wait_failed, Waited::Failed(error) if error.raw_os_error() == Some(libc::EINVAL))
    );
    assert!(matches!(
        waited(Ok(ExitStatus::from_raw(0))),
        Waited::Code(0)
    ));
    assert!(matches!(
        waited(Ok(ExitStatus::from_raw(libc::SIGKILL))),
        Waited::Code(-9)
    ));
    let stopped = (libc::SIGTRAP << 8) | 0x7f;
    assert!(matches!(
        waited(Ok(ExitStatus::from_raw(stopped))),
        Waited::Stopped(libc::SIGTRAP)
    ));
}

#[test]
fn each_sentence_of_an_ended_child_fires_alone_beside_its_control() {
    holds_its_rows("each_sentence_of_an_ended_child_fires_alone_beside_its_control");
}

#[test]
fn a_standard_error_off_utf_8_or_with_two_line_feeds_or_a_line_separator_reads_as_the_script_reads_it()
 {
    holds_its_rows(
        "a_standard_error_off_utf_8_or_with_two_line_feeds_or_a_line_separator_reads_as_the_script_reads_it",
    );
}

#[test]
fn a_record_off_each_condition_of_judged_record_is_no_record() {
    holds_its_rows("a_record_off_each_condition_of_judged_record_is_no_record");
}

/// A field of 64 bytes between `sha256 ` and the line feed is a digest where each byte is a lower-case
/// hexadecimal digit; a byte outside UTF-8 or a character of two bytes among them gives null.
#[test]
fn an_image_field_off_utf_8_or_off_64_hexadecimal_digits_gives_no_digest() {
    holds_its_rows("an_image_field_off_utf_8_or_off_64_hexadecimal_digits_gives_no_digest");
}

/// A record whose shape fails is the failure's sentence at exit 0 and at exit 1, whatever its verdict
/// says against that exit. Exit 1 admits a well-formed record under any verdict other than `HELD`;
/// exit 2 and exit 127 admit no record.
#[test]
fn a_record_is_judged_by_the_exit_then_by_its_shape_and_then_by_its_verdict() {
    holds_its_rows("a_record_is_judged_by_the_exit_then_by_its_shape_and_then_by_its_verdict");
}

const CONTRADICTS: &str = "the game-day judge's exit ";

/// [`judged_record`] returns a row's record where the row's object holds it or words the exit against
/// its verdict, and `Ok(None)` for every other record of a row at exit 0 or 1.
#[test]
fn judged_record_returns_a_record_by_its_shape_alone() {
    let (mut shaped, mut refused) = (0, 0);
    for row in rows().iter().map(members) {
        let Some(bytes) = written(row).filter(|_| matches!(code(row), Some(0 | 1))) else {
            continue;
        };
        let scratch = Scratch::new("readiness-rerun");
        let path = scratch.0.join("record.json");
        put(&path, &bytes);
        let wanted = members(expected(row));
        let contradicted = wanted
            .get("missing")
            .is_some_and(|sentence| plain(sentence).starts_with(CONTRADICTS));
        let judged = judged_record(&path).expect("a row's record finds room");
        match (judged, wanted.get("record")) {
            (Some(record), Some(admitted)) => assert_eq!(&record, admitted, "{}", name_of(row)),
            (Some(_), None) => assert!(contradicted, "the row {} has a record", name_of(row)),
            (None, admitted) => {
                assert!(
                    admitted.is_none() && !contradicted,
                    "the row {} has no record",
                    name_of(row)
                );
                refused += 1;
                continue;
            }
        }
        shaped += 1;
    }
    assert!(
        shaped >= 10 && refused >= 10,
        "{shaped} records and {refused} refused"
    );
}

/// Each row of the first three steps runs [`rerun`] over the row's tree in a scratch directory, or
/// `reran` with the reading `SIGCHLD_IGNORED`; a row that ends ahead of the child leaves `target`
/// unmade and the stand-in's marker unwritten.
#[test]
fn each_state_of_the_first_three_steps_reads_as_the_script_gives() {
    for row in of_case("each_state_of_the_first_three_steps_reads_as_the_script_gives") {
        let bench = Bench::new();
        let command = bench.launcher(&format!("{STARTING}{}", stand_in(row)));
        let given = row_evidence(row).map(|relative| {
            let mut at = text_of(&bench.scratch.0);
            at.push_str("/");
            at.push_text(relative);
            at
        });
        if let Some(at) = given.as_ref().and_then(Text::to_os) {
            let at = PathBuf::from(at);
            if name_of(row) == "a path with an escaped byte" {
                assert!(
                    at.as_os_str().as_bytes().ends_with(b"/evidence\xff"),
                    "{at:?}"
                );
            }
            match plain(member(row, "tree")) {
                "directory" if at != bench.evidence => folder(&at),
                "dangling" => symlink("nowhere", &at).expect("linked"),
                _ => {}
            }
        }
        let (no_evidence, environ) = (Text::new(), environ());
        let evidence = given.as_ref().unwrap_or(&no_evidence);
        let request = request(&bench.target, &command, evidence, &environ);
        let got = match plain(member(row, "reading")) {
            "ignored" => reran(&request, Err(SIGCHLD_IGNORED.to_owned())),
            _ => rerun(
                &command,
                &bench.target,
                given.as_ref(),
                &Value::Null,
                &Value::Null,
                &environ,
            ),
        }
        .expect("the rerun ends");
        let wanted = match (row_evidence(row), &given) {
            (Some(relative), Some(at)) => moved(expected(row), relative, at),
            _ => expected(row).clone(),
        };
        assert_eq!(got, wanted, "the row {}", name_of(row));
        let started = members(expected(row)).get("image_sha256").is_some();
        assert_eq!(stands(&bench.target), started, "the row {}", name_of(row));
        assert_eq!(stands(&bench.marker()), started, "the row {}", name_of(row));
        if started {
            bench.emptied();
        }
        controlled(row);
    }
}

/// The rows whose `shape` is `ended` and whose `lost` is false run through [`rerun`] over the row's
/// own stand-in, which leaves `target` empty.
#[test]
fn every_row_of_an_ended_child_gives_its_object_through_rerun_over_its_stand_in() {
    for row in rows().iter().map(members) {
        if plain(member(row, "shape")) != "ended" || flag(row, "lost") {
            continue;
        }
        through_rerun(row);
    }
}

fn through_rerun(row: &Object) {
    let bench = Bench::new();
    let command = bench.launcher(&stand_in(row));
    let got = bench.rerun(&command, &environ()).expect("the rerun ends");
    let relative = row_evidence(row).expect("a row of an ended child names its evidence");
    let wanted = moved(expected(row), relative, &text_of(&bench.evidence));
    assert_eq!(got, wanted, "the row {}", name_of(row));
    bench.emptied();
}

fn request<'a>(
    target: &'a Path,
    command: &'a [OsString],
    evidence: &'a Text,
    environ: &'a Environ,
) -> Request<'a> {
    Request {
        command,
        target,
        evidence,
        path: evidence.to_os().unwrap_or_default(),
        catalog: &Value::Null,
        profiles: &Value::Null,
        environ,
        close: &close,
        unnamed: &unnamed,
    }
}

fn exit_zero(evidence: &Text) -> Value {
    let sentence = text!(
        "the game-day judge fails on the evidence directory ",
        evidence.repr(),
        ": exit 0: "
    );
    with_image(sentence, Value::Null)
}

#[test]
fn an_ignored_sigchld_ends_the_rerun_before_the_tool_starts() {
    let bench = Bench::new();
    let marker = bench.marker();
    let command = bench.launcher(&format!("{STARTING}exit 0\n"));
    let (evidence, environ) = (text_of(&bench.evidence), environ());
    let request = request(&bench.target, &command, &evidence, &environ);
    let ignored = reran(&request, Err(SIGCHLD_IGNORED.to_owned())).expect("the rerun ends");
    assert_eq!(&ignored, expected(named("an ignored SIGCHLD")));
    assert_eq!((stands(&marker), stands(&bench.target)), (false, false));
    let control = reran(&request, Ok(())).expect("the rerun ends");
    assert!(stands(&marker), "the control starts the stand-in");
    assert_eq!(control, exit_zero(&evidence));
    bench.emptied();
}

#[test]
fn a_reading_of_sigchld_other_than_ignored_lets_the_rerun_start_its_child() {
    let readings = [
        Err(SIGCHLD_NOCLDWAIT.to_owned()),
        Err("SIGCHLD's disposition cannot be read: Invalid argument".to_owned()),
        Ok(()),
    ];
    for reading in readings {
        let bench = Bench::new();
        let marker = bench.marker();
        let command = bench.launcher(&format!("{STARTING}exit 0\n"));
        let (evidence, environ) = (text_of(&bench.evidence), environ());
        let request = request(&bench.target, &command, &evidence, &environ);
        let got = reran(&request, reading.clone()).expect("ends");
        assert_eq!(got, exit_zero(&evidence), "the reading {reading:?}");
        assert!(
            stands(&marker),
            "the reading {reading:?} starts the stand-in"
        );
        bench.emptied();
    }
}

fn record_text(seal: &str) -> String {
    format!(
        r#"{{"schema": 1, "run_status": "COMPLETED", "verdict": "HELD", "seal": {{"sha256": "{seal}", "algorithm": "sha256"}}}}"#
    )
}

#[test]
fn the_rerun_reads_its_own_record_past_the_read_limit() {
    let scratch = Scratch::new("readiness-rerun");
    let path = scratch.0.join("record.json");
    let record = record_text("a seal whose digest runs past the sixty-four bytes of the limit");
    assert!(record.len() > 64);
    put(&path, record.as_bytes());
    let what = Text::from(RECORD_WHAT);
    let refused = read_file(&path, Form::Text, &what, Some(64)).expect_err("the limit refuses it");
    assert_eq!(refused.kind(), Kind::Refused);
    let parsed = json::parse_unique(&record).expect("the record is JSON");
    assert_eq!(judged_record(&path), Ok(Some(parsed)));
}

#[test]
fn the_limit_of_the_rerun_s_read_of_its_record_lies_above_the_default_read_limit() {
    assert_eq!(
        JUDGED_RECORD_LIMIT.cmp(&crate::hit_gate::READ_LIMIT),
        std::cmp::Ordering::Greater,
        "{JUDGED_RECORD_LIMIT} bytes"
    );
    assert_eq!(JUDGED_RECORD_LIMIT, u64::MAX);
}

#[test]
fn judged_record_reads_a_regular_file_of_utf_8_json_alone() {
    let scratch = Scratch::new("readiness-rerun");
    let record = record_text("a seal");
    let folded = scratch.0.join("folder");
    folder(&folded);
    assert_eq!(judged_record(&folded), Ok(None));
    assert_eq!(judged_record(&scratch.0.join("absent")), Ok(None));
    let wide = scratch.0.join("wide.json");
    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend(record.encode_utf16().flat_map(u16::to_le_bytes));
    put(&wide, &utf16);
    assert_eq!(judged_record(&wide), Ok(None));
    let marked = scratch.0.join("marked.json");
    put(&marked, &[b"\xef\xbb\xbf", record.as_bytes()].concat());
    let parsed = json::parse_unique(&record).expect("the record is JSON");
    assert_eq!(judged_record(&marked), Ok(Some(parsed)));
    let surrogate = scratch.0.join("surrogate.json");
    let bytes = record_text("a seal S").into_bytes();
    let at = bytes.iter().position(|&byte| byte == b'S').expect("marked");
    put(
        &surrogate,
        &[&bytes[..at], b"\xed\xa0\x80", &bytes[at + 1..]].concat(),
    );
    assert_eq!(judged_record(&surrogate), Ok(None));
    let escaped = scratch.0.join("escaped.json");
    let record_escaped = record_text("a seal \\ud800");
    put(&escaped, record_escaped.as_bytes());
    let parsed = json::parse_unique(&record_escaped).expect("the record is JSON");
    assert_eq!(
        judged_record(&escaped),
        Ok(Some(parsed)),
        "the escape is admitted"
    );
    for (levels, admitted) in [(json::MAX_DEPTH, true), (json::MAX_DEPTH + 1, false)] {
        let nested = scratch.0.join(format!("nested-{levels}.json"));
        let (open, shut) = ("[".repeat(levels - 1), "]".repeat(levels - 1));
        let record = record.replacen('{', &format!("{{\"deep\": {open}{shut}, "), 1);
        put(&nested, record.as_bytes());
        let wanted = admitted.then(|| json::parse_unique(&record).expect("the record is JSON"));
        assert_eq!(judged_record(&nested), Ok(wanted), "{levels} levels");
    }
}

#[test]
fn a_child_that_cannot_start_and_a_target_that_is_a_file_leave_no_scratch_directory() {
    let bench = Bench::new();
    let absent = vec![bench.scratch.0.join("no-launcher").into_os_string()];
    let refused = bench
        .rerun(&absent, &environ())
        .expect_err("the launcher cannot start");
    assert_eq!(refused.kind(), Kind::Fault);
    let sentence = "the game-day judge cannot start: No such file or directory";
    assert_eq!(refused.sentence(), &Text::from(sentence));
    bench.emptied();
    let made = bench.made();
    let command = bench.launcher(&locking(false));
    let control = bench
        .rerun(&command, &environ())
        .expect("the launcher starts");
    assert_eq!(control, exit_zero(&text_of(&bench.evidence)));
    let stood = path_in(&made);
    assert_eq!(stood.parent(), Some(bench.target.as_path()));
    bench.emptied();
    let filed = Bench::new();
    put(&filed.target, b"a file\n");
    let refused = filed
        .rerun(&command, &environ())
        .expect_err("the target is a file");
    assert_eq!(refused.kind(), Kind::Fault);
    let sentence = text!(
        "the directory ",
        text_of(&filed.target).repr(),
        " cannot be made: File exists"
    );
    assert_eq!(refused.sentence(), &sentence);
    assert_eq!(fs::read(&filed.target).expect("reads"), b"a file\n");
    assert_eq!(names_in(&filed.scratch.0), ["evidence", "target"]);
}

const HERE_ROLE: &str = "KESTRIKE_TOOLS_READINESS_RERUN_HERE_ROLE";
const HERE_STARTED: &str = "KESTRIKE_TOOLS_READINESS_RERUN_HERE_STARTED";

fn marking_input(top: &Path) {
    folder(&top.join("evidence"));
    put(
        &top.join("stand-in.sh"),
        format!("{STARTING}exit 0\n").as_bytes(),
    );
}

fn here_input(top: &Path) {
    marking_input(top);
    folder(&top.join("here"));
}

/// `long_ago` is the modification time the role sets on its working directory before each step.
/// Making or removing an entry in the directory sets that time to the clock's reading.
fn long_ago() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

fn kept_its_time(directory: &Path) -> bool {
    let modified = fs::metadata(directory).and_then(|status| status.modified());
    modified.expect("the directory has a modification time") == long_ago()
}

/// `outcome` is the rerun's object under `result`, or its refusal's sentence under `fault` beside the
/// refusal's kind.
fn outcome(result: Result<Value, Refusal>) -> Value {
    let mut outcome = Object::new();
    match result {
        Ok(value) => {
            outcome.insert("result", value);
        }
        Err(refusal) => {
            outcome.insert("fault", Value::String(refusal.sentence().clone()));
            let kind = format!("{:?}", refusal.kind());
            outcome.insert("kind", Value::String(Text::from(kind)));
        }
    }
    Value::Object(outcome)
}

fn faulted(sentence: Text) -> Value {
    outcome(Err(Refusal::fault(sentence)))
}

fn listed(directory: &Path) -> Value {
    let names = names_in(directory).into_iter();
    Value::Array(names.map(|name| Value::String(Text::from(name))).collect())
}

/// The role reruns with an empty target and with the target `.` in its working directory, and reports
/// for each the outcome, whether the stand-in started, the directory's entries and whether the
/// directory kept the time it was given. Its last step makes and removes a directory there itself.
#[test]
fn here_role() {
    if started_again(HERE_STARTED).is_none() {
        return;
    }
    let top = role_top(HERE_ROLE);
    let marker = top.join("stand-in.sh.started");
    let command = [OsString::from(SH), top.join("stand-in.sh").into_os_string()];
    let evidence = text_of(&top.join("evidence"));
    let here = std::env::current_dir().expect("the working directory");
    let dated = || {
        let directory = File::open(&here).expect("the working directory opens");
        directory.set_modified(long_ago()).expect("the time is set");
    };
    let mut report = Object::new();
    report.insert("here", Value::String(text_of(&here)));
    for (key, target) in [("empty", ""), ("dot", ".")] {
        dated();
        let result = rerun(
            &command,
            Path::new(target),
            Some(&evidence),
            &Value::Null,
            &Value::Null,
            &environ(),
        );
        let started = stands(&marker);
        let _ = fs::remove_file(&marker);
        let seen = vec![
            outcome(result),
            Value::Bool(started),
            listed(&here),
            Value::Bool(kept_its_time(&here)),
        ];
        report.insert(key, Value::Array(seen));
    }
    dated();
    let made = here.join(format!("{SCRATCH_PREFIX}made-by-the-role"));
    folder(&made);
    fs::remove_dir(&made).expect("the role removes its directory");
    let seen = vec![listed(&here), Value::Bool(kept_its_time(&here))];
    report.insert("made", Value::Array(seen));
    put(&top.join("ended"), b"");
    println!("{REPORTED}{}", json::line(&Value::Object(report)));
}

/// The role runs in a working directory the case made, so each entry and each change of the
/// directory's time there is the role's or its rerun's. A directory made and removed there leaves the
/// listing as it was and moves the directory's time, which the rerun with the target `.` and the
/// role's own step show; the empty target keeps the time.
#[test]
fn an_empty_target_is_a_fault_that_makes_no_entry_in_the_working_directory() {
    let scratch = Scratch::new("readiness-rerun");
    here_input(&scratch.0);
    let here = scratch.0.join("here");
    let mut role = role(&[], "here_role");
    role.env(HERE_ROLE, &scratch.0).current_dir(&here);
    let report = reported(&role_ran(role, HERE_STARTED));
    let report = members(&report);
    assert_eq!(member(report, "here"), &Value::String(text_of(&here)));
    let sentence = "the directory '' is an empty path and holds no scratch directory";
    let nothing = || Value::Array(Vec::new());
    let empty = vec![
        faulted(Text::from(sentence)),
        Value::Bool(false),
        nothing(),
        Value::Bool(true),
    ];
    assert_eq!(member(report, "empty"), &Value::Array(empty));
    let ran = outcome(Ok(exit_zero(&text_of(&scratch.0.join("evidence")))));
    let dot = vec![ran, Value::Bool(true), nothing(), Value::Bool(false)];
    assert_eq!(member(report, "dot"), &Value::Array(dot));
    let made = vec![nothing(), Value::Bool(false)];
    assert_eq!(member(report, "made"), &Value::Array(made));
}

#[test]
fn a_target_that_takes_no_entry_is_a_fault_that_names_the_scratch_directory() {
    let bench = Bench::new();
    folder(&bench.target);
    fs::set_permissions(&bench.target, fs::Permissions::from_mode(0o500)).expect("mode set");
    if File::create_new(bench.target.join("probe")).is_ok() {
        fs::set_permissions(&bench.target, fs::Permissions::from_mode(0o700)).expect("mode set");
        return;
    }
    let command = bench.launcher(&format!("{STARTING}exit 0\n"));
    let refused = bench
        .rerun(&command, &environ())
        .expect_err("the scratch directory cannot be made");
    fs::set_permissions(&bench.target, fs::Permissions::from_mode(0o700)).expect("mode set");
    assert_eq!(refused.kind(), Kind::Fault);
    let sentence = refused.sentence().to_str().expect("plain").to_owned();
    let after = " cannot be made: Permission denied";
    assert!(
        names_scratch_entry(&sentence, "the directory ", &bench.target, "", after),
        "{sentence}"
    );
    assert!(!stands(&bench.marker()), "the child started");
    bench.emptied();
    let control = bench.rerun(&command, &environ()).expect("the rerun ends");
    assert_eq!(control, exit_zero(&text_of(&bench.evidence)));
    assert!(stands(&bench.marker()), "the control starts the stand-in");
    bench.emptied();
}

#[test]
fn a_scratch_file_is_created_exclusively() {
    let scratch = Scratch::new("readiness-rerun");
    let path = scratch.0.join("catalog.json");
    let first = Value::String(Text::from("the first"));
    assert_eq!(dumped(path.clone(), &first, &close).expect("written"), path);
    let refused = dumped(path.clone(), &Value::Null, &close).expect_err("the name is taken");
    assert_eq!(refused.kind(), Kind::Fault);
    let sentence = text!(
        "the file ",
        text_of(&path).repr(),
        " cannot be written: File exists"
    );
    assert_eq!(refused.sentence(), &sentence);
    assert_eq!(fs::read(&path).expect("reads"), b"\"the first\"");
}

#[test]
fn a_null_catalog_and_null_profiles_are_written_as_null_with_no_line_feed() {
    let body = "for arg do\n  case $arg in\n    --catalog=*) catalog=${arg#--catalog=} ;;\n    \
                --profiles=*) profiles=${arg#--profiles=} ;;\n  esac\ndone\n\
                /usr/bin/cp \"$catalog\" \"$0.catalog\"\n/usr/bin/cp \"$profiles\" \"$0.profiles\"\nexit 3\n";
    let object = catalog();
    let cases: [(&Value, &Value, &[u8], &[u8]); 3] = [
        (&Value::Null, &Value::Null, b"null", b"null"),
        (&object, &Value::Null, CATALOG_TEXT.as_bytes(), b"null"),
        (&Value::Null, &object, b"null", CATALOG_TEXT.as_bytes()),
    ];
    for (catalog, profiles, catalog_bytes, profiles_bytes) in cases {
        let bench = Bench::new();
        let command = bench.launcher(body);
        let evidence = text_of(&bench.evidence);
        let got = rerun(
            &command,
            &bench.target,
            Some(&evidence),
            catalog,
            profiles,
            &environ(),
        )
        .expect("the rerun ends");
        let sentence = text!(
            "the game-day judge fails on the evidence directory ",
            evidence.repr(),
            ": exit 3: "
        );
        assert_eq!(got, with_image(sentence, Value::Null));
        let copy = |suffix: &str| {
            fs::read(bench.scratch.0.join(format!("stand-in.sh.{suffix}")))
                .expect("the stand-in copied the file")
        };
        assert_eq!(copy("catalog"), catalog_bytes);
        assert_eq!(copy("profiles"), profiles_bytes);
        bench.emptied();
    }
}

/// These first lines of a stand-in exit with 9 unless `--record=` names an absent `record.json` in a
/// directory whose name matches the shell pattern `readiness-rerun-?*` and whose entry is a directory
/// rather than a symlink directly under the `target` directory beside the stand-in. They leave that
/// directory's path in `d`.
const CONFINED: &str = "for arg do\n  case $arg in --record=*) r=${arg#--record=}; d=${r%/*} ;; esac\n\
     done\ncase ${d%/*} in \"${0%/*}/target\") ;; *) exit 9 ;; esac\n\
     case ${d##*/} in readiness-rerun-?*) ;; *) exit 9 ;; esac\n\
     test \"$r\" = \"$d/record.json\" && test -d \"$d\" && test ! -L \"$d\" || exit 9\n\
     test ! -e \"$r\" && test ! -L \"$r\" || exit 9\n";

#[test]
fn a_stand_in_changes_a_scratch_directory_directly_under_its_target_alone() {
    let bench = Bench::new();
    folder(&bench.target);
    let inside = bench.target.join("readiness-rerun-inside");
    let taken = bench.target.join("readiness-rerun-taken");
    let sibling = bench.scratch.0.join("readiness-rerun-sibling");
    let kept = [&inside, &taken, &sibling, &bench.target.join("other")];
    for directory in kept {
        folder(directory);
        put(&directory.join("entry"), b"kept");
    }
    put(&taken.join("record.json"), b"");
    symlink(&sibling, bench.target.join("readiness-rerun-link")).expect("linked");
    let command = bench.launcher(&format!("{CONFINED}/usr/bin/rm -r \"$d\"\nexit 0\n"));
    let ran = |record: &str| {
        let record = joined("--record=", bench.target.join(record).as_os_str());
        let ran = ran_in(&environ(), &command[..2], &[record]);
        ran.status.code()
    };
    for refused in [
        "../readiness-rerun-sibling/record.json",
        "readiness-rerun-link/record.json",
        "readiness-rerun-inside/../../readiness-rerun-sibling/record.json",
        "other/record.json",
        "record.json",
        "readiness-rerun-inside/entry",
        "readiness-rerun-taken/record.json",
    ] {
        assert_eq!(ran(refused), Some(9), "{refused}");
        for directory in kept {
            let entry = fs::read(directory.join("entry")).ok();
            assert_eq!(entry.as_deref(), Some(&b"kept"[..]), "{refused}");
        }
    }
    assert_eq!(ran("readiness-rerun-inside/record.json"), Some(0));
    assert!(!stands(&inside), "the control removes its directory");
    let entry = fs::read(sibling.join("entry")).ok();
    assert_eq!(entry.as_deref(), Some(&b"kept"[..]));
}

#[test]
fn a_link_at_the_scratch_directorys_name_is_a_fault_and_stays() {
    let bench = Bench::new();
    let row = named("exit 0 with a held record and its image line");
    let writing = stand_in(row);
    let writing = writing.strip_suffix("exit 0\n").expect("the row exits 0");
    let body = format!(
        "{CONFINED}{writing}/usr/bin/mv \"$d\" \"$0.moved\"\n\
         /usr/bin/ln -s \"$0.moved\" \"$d\"\nprintf '%s' \"$d\" > \"$0.made\"\nexit 0\n"
    );
    let command = bench.launcher(&body);
    let refused = bench
        .rerun(&command, &environ())
        .expect_err("a link stands at the scratch directory's name");
    let scratch = path_in(&bench.made());
    assert_eq!(refused.kind(), Kind::Fault);
    let sentence = text!(
        "the directory ",
        text_of(&scratch).repr(),
        " cannot be removed: a symbolic link stands at its name"
    );
    assert_eq!(refused.sentence(), &sentence);
    let moved = bench.scratch.0.join("stand-in.sh.moved");
    assert_eq!(fs::read_link(&scratch).expect("the link stays"), moved);
    assert_eq!(
        names_in(&moved),
        ["build", "catalog.json", "profiles.json", "record.json"]
    );
    assert_eq!(
        scratch.parent(),
        Some(bench.target.as_path()),
        "the stand-in names a path outside the case's target"
    );
    fs::remove_file(&scratch).expect("the link is removed");
    bench.emptied();
    through_rerun(row);
}

#[test]
fn an_empty_launcher_is_a_fault_ahead_of_the_target_and_the_child() {
    let bench = Bench::new();
    let refused = bench
        .rerun(&[], &environ())
        .expect_err("no launcher is named");
    assert_eq!(refused.kind(), Kind::Fault);
    let sentence = "the launcher's words are empty, so the game-day judge cannot start";
    assert_eq!(refused.sentence(), &Text::from(sentence));
    assert!(!stands(&bench.target), "the target is made for no child");
    let wordless = bench
        .rerun(&[OsString::new()], &environ())
        .expect_err("the launcher's first word is empty");
    assert_eq!(wordless.kind(), Kind::Fault);
    assert_eq!(wordless.sentence(), &Text::from(sentence));
    assert!(!stands(&bench.target), "the target is made for no child");
    let command = bench.launcher("exit 0\n");
    let control = bench.rerun(&command, &environ()).expect("the rerun ends");
    assert_eq!(control, exit_zero(&text_of(&bench.evidence)));
    bench.emptied();
}

#[test]
fn a_variable_name_with_an_equals_sign_is_a_fault_ahead_of_the_child() {
    let bench = Bench::new();
    let marker = bench.marker();
    let seen = bench.scratch.0.join("stand-in.sh.environ");
    let body = format!("{STARTING}/usr/bin/cat /proc/$$/environ > \"$0.environ\"\nexit 0\n");
    let command = bench.launcher(&body);
    let mut given = environ();
    given.push((OsString::from("A=B"), OsString::from("a value")));
    let refused = bench
        .rerun(&command, &given)
        .expect_err("the name is refused");
    assert_eq!(refused.kind(), Kind::Fault);
    let sentence = "the game-day judge cannot start: illegal environment variable name";
    assert_eq!(refused.sentence(), &Text::from(sentence));
    assert!(!stands(&marker), "the child of A=B started");
    bench.emptied();
    let opening: [(&str, &str); 2] = [("=A", "a value\r"), ("=B", "b value")];
    for count in [1, 2] {
        let mut given = environ();
        given.extend(
            opening[..count]
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value))),
        );
        let control = bench.rerun(&command, &given).expect("the rerun ends");
        assert_eq!(control, exit_zero(&text_of(&bench.evidence)));
        assert!(stands(&marker), "the control starts the stand-in");
        let raw = fs::read(&seen).expect("the stand-in wrote its variables");
        fs::remove_file(&seen).expect("the variables are removed");
        let mut entries: Vec<&[u8]> = raw
            .strip_suffix(b"\0")
            .expect("each entry ends with a NUL byte")
            .split(|&byte| byte == 0)
            .collect();
        entries.sort_unstable();
        let mut wanted: Vec<Vec<u8>> = opening[..count]
            .iter()
            .map(|(name, value)| format!("{name}={value}").into_bytes())
            .collect();
        wanted.push(b"PATH=/usr/bin:/bin".to_vec());
        wanted.sort_unstable();
        assert_eq!(entries, wanted, "{count} entries that open with =");
    }
}

fn locking(lock: bool) -> String {
    let chmod = if lock {
        "chmod 000 \"$d/locked\"\n"
    } else {
        ""
    };
    format!(
        "{CONFINED}mkdir -m 700 \"$d/locked\" || exit 8\n: > \"$d/locked/entry\"\n\
         {chmod}printf '%s' \"$d\" > \"$0.made\"\nexit 0\n"
    )
}

#[test]
fn a_scratch_directory_that_cannot_be_removed_is_a_fault_in_the_place_of_the_result() {
    let control = Bench::new();
    let command = control.launcher(&locking(false));
    let unlocked_result = control.rerun(&command, &environ()).expect("the rerun ends");
    assert_eq!(unlocked_result, exit_zero(&text_of(&control.evidence)));
    control.emptied();
    let bench = Bench::new();
    let _unlocking = Unlocking(bench.scratch.0.clone());
    let probe = bench.scratch.0.join("probe");
    folder(&probe);
    put(&probe.join("entry"), b"");
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o000)).expect("locked");
    if fs::remove_dir_all(&probe).is_ok() {
        return;
    }
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).expect("unlocked");
    fs::remove_dir_all(&probe).expect("the probe is removed");
    let made = bench.made();
    let command = bench.launcher(&locking(true));
    let refused = bench
        .rerun(&command, &environ())
        .expect_err("the removal fails");
    let scratch = path_in(&made);
    assert_eq!(refused.kind(), Kind::Fault);
    let sentence = text!(
        "the directory ",
        text_of(&scratch).repr(),
        " cannot be removed: Permission denied"
    );
    assert_eq!(refused.sentence(), &sentence);
    assert_eq!(scratch.parent(), Some(bench.target.as_path()));
    let locked = scratch.join("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).expect("unlocked");
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

fn path_in(file: &Path) -> PathBuf {
    let bytes = fs::read(file).unwrap_or_else(|error| panic!("{} reads: {error}", file.display()));
    PathBuf::from(OsString::from_vec(bytes))
}

fn unlocked(path: &Path) {
    let Ok(status) = fs::symlink_metadata(path) else {
        return;
    };
    if !status.is_dir() {
        return;
    }
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            unlocked(&entry.path());
        }
    }
}

/// On drop, `Unlocking` tries to set mode 0700 on each directory it reaches, so a [`Scratch`]
/// declared ahead of it removes a tree a failed case left locked.
struct Unlocking(PathBuf);

impl Drop for Unlocking {
    fn drop(&mut self) {
        unlocked(&self.0);
    }
}

/// `Sleeping` holds a 60-second sleep process. On drop, it calls `kill` and then `wait`, so cleanup
/// runs on both return and panic unwinding.
struct Sleeping(Child);

impl Drop for Sleeping {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn sleeping() -> Sleeping {
    let child = Command::new("/usr/bin/sleep")
        .arg("60")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("sleep starts");
    Sleeping(child)
}

fn offsets(out: &File, err: &File) -> [Option<u64>; 2] {
    let (mut out, mut err) = (out, err);
    [out.stream_position().ok(), err.stream_position().ok()]
}

/// The case leaves each output file's offset at 1 ahead of the stopped and the failed wait: a rewind
/// moves it to 0 and a read to the file's end, so an offset of 1 shows that neither happened.
#[test]
fn a_failed_wait_kills_the_child_and_waits_for_it_again() {
    let scratch = Scratch::new("readiness-rerun");
    let (out, err) = (
        unnamed(&scratch.0).expect("made"),
        unnamed(&scratch.0).expect("made"),
    );
    let printed = format!("sha256 {}\n", "ab".repeat(32));
    (&out).write_all(printed.as_bytes()).expect("written");
    (&err).write_all(b"the last line\n").expect("written");
    assert_eq!(offsets(&out, &err), [Some(72), Some(14)]);
    for file in [&out, &err] {
        let mut file = file;
        file.seek(SeekFrom::Start(1)).expect("the offset is set");
    }
    let mut child = sleeping();
    let pinned = Pinned::child(&child.0);
    let Err(stopped) = reaped(&mut child.0, Waited::Stopped(libc::SIGSTOP), &out, &err) else {
        panic!("a stopped child is a fault");
    };
    assert_eq!(stopped.kind(), Kind::Fault);
    let sentence = format!(
        "the game-day judge stopped on signal {} and has not ended",
        libc::SIGSTOP
    );
    assert_eq!(stopped.sentence(), &Text::from(sentence));
    assert_eq!(
        offsets(&out, &err),
        [Some(1), Some(1)],
        "the stopped arm rewound or read an output"
    );
    assert!(
        matches!(child.0.try_wait(), Ok(None)),
        "the stopped arm reaped the child"
    );
    let wait_failed = Waited::Failed(io::Error::from_raw_os_error(libc::EINVAL));
    let Err(fault) = reaped(&mut child.0, wait_failed, &out, &err) else {
        panic!("a failed wait is a fault");
    };
    assert_eq!(fault.kind(), Kind::Fault);
    let sentence = "the wait for the game-day judge failed: Invalid argument";
    assert_eq!(fault.sentence(), &Text::from(sentence));
    assert_eq!(
        offsets(&out, &err),
        [Some(1), Some(1)],
        "the failed wait rewound or read an output"
    );
    assert!(
        pinned.reaped(),
        "the failed wait left the killed child unreaped"
    );
    let status = child.0.try_wait().expect("the status is held");
    assert_eq!(
        status.and_then(|status| status.signal()),
        Some(libc::SIGKILL)
    );
    let mut ended_child = sleeping();
    ended_child.0.kill().expect("killed");
    let status = waited(ended_child.0.wait());
    let Ok(Ran::Ended { code, image }) = reaped(&mut ended_child.0, status, &out, &err) else {
        panic!("an ended child's standard output is read");
    };
    assert_eq!(code, -libc::SIGKILL);
    assert_eq!(image.as_deref(), Some("ab".repeat(32).as_str()));
    assert_eq!(
        offsets(&out, &err),
        [Some(72), Some(0)],
        "standard error is rewound and unread"
    );
}

#[test]
fn a_case_that_ends_early_leaves_no_sleeping_child() {
    let held = std::cell::RefCell::new(None);
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut child = sleeping();
        let pinned = Pinned::child(&child.0);
        let running = matches!(child.0.try_wait(), Ok(None)) && !pinned.ended();
        *held.borrow_mut() = Some((pinned, running));
        panic!("the case ends early");
    }));
    assert!(ended.is_err());
    let (pinned, running) = held.into_inner().expect("the child started");
    assert!(running, "the child ran until the panic");
    assert!(pinned.reaped(), "the child runs or stands unreaped");
}

/// `unseekable` is the reading end of a pipe, whose rewind fails with `ESPIPE`.
fn unseekable() -> File {
    let (reader, _writer) = io::pipe().expect("a pipe is made");
    File::from(std::os::fd::OwnedFd::from(reader))
}

/// `unopened` is a descriptor opened with `O_PATH`, whose rewind fails with `EBADF`.
fn unopened(directory: &Path) -> File {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(directory)
        .expect("the directory opens as a path")
}

fn filled(scratch: &Path, bytes: &[u8]) -> File {
    let filled = unnamed(scratch).expect("made");
    let mut file = &filled;
    file.write_all(bytes).expect("written");
    file.seek(SeekFrom::Start(1)).expect("the offset is set");
    filled
}

/// The fault of a failed rewind names the error of standard output's file where both fail, and a
/// failed rewind of standard error's file leaves standard output's file rewound and unread.
#[test]
fn both_outputs_are_rewound_ahead_of_either_read_and_standard_output_first() {
    let scratch = Scratch::new("readiness-rerun");
    let mut child = sleeping();
    child.0.kill().expect("killed");
    let ended = |child: &mut Sleeping| waited(child.0.wait());
    let fault = |result: Result<Ran, Refusal>| {
        let Err(refusal) = result else {
            panic!("a failed rewind is a fault");
        };
        assert_eq!(refusal.kind(), Kind::Fault);
        plain_text(refusal.sentence()).to_owned()
    };
    let unread = "an output of the game-day judge cannot be read: ";
    let (pipe, path) = (unseekable(), unopened(&scratch.0));
    let status = ended(&mut child);
    let first = fault(reaped(&mut child.0, status, &pipe, &path));
    assert_eq!(first, format!("{unread}Illegal seek"));
    let status = ended(&mut child);
    let second = fault(reaped(&mut child.0, status, &path, &pipe));
    assert_eq!(second, format!("{unread}Bad file descriptor"));
    let printed = format!("sha256 {}\n", "ab".repeat(32));
    let out = filled(&scratch.0, printed.as_bytes());
    let status = ended(&mut child);
    let third = fault(reaped(&mut child.0, status, &out, &pipe));
    assert_eq!(third, format!("{unread}Illegal seek"));
    assert_eq!(
        (&out).stream_position().ok(),
        Some(0),
        "standard output is rewound and unread"
    );
    let err = filled(&scratch.0, b"the last line\n");
    (&out).seek(SeekFrom::Start(1)).expect("the offset is set");
    let status = ended(&mut child);
    let Ok(Ran::Ended { code, image }) = reaped(&mut child.0, status, &out, &err) else {
        panic!("the control's standard output is read");
    };
    assert_eq!(code, -libc::SIGKILL);
    assert_eq!(image.as_deref(), Some("ab".repeat(32).as_str()));
    assert_eq!(
        offsets(&out, &err),
        [Some(72), Some(0)],
        "standard error is rewound and unread"
    );
}

fn with_variable(name: &str, value: &Path) -> Environ {
    let mut full_env = environ();
    full_env.push((OsString::from(name), value.as_os_str().to_owned()));
    full_env
}

#[test]
fn a_startup_file_named_by_bash_env_does_not_run_in_the_reruns_child() {
    let bench = Bench::new();
    let startup = bench.scratch.0.join("startup.sh");
    let mark = bench.scratch.0.join("startup.sh.mark");
    let image = "12".repeat(32);
    let body = format!(": > \"${{BASH_SOURCE[0]}}.mark\"\nprintf 'sha256 {image}\\n'\nexit 2\n");
    put(&startup, body.as_bytes());
    let command = bench.launcher_of(BASH, "echo 'the stand-in ran' >&2\nexit 3\n");
    let full_env = with_variable("BASH_ENV", &startup);
    let again = bench.rerun(&command, &full_env).expect("the rerun ends");
    let sentence = text!(
        "the game-day judge fails on the evidence directory ",
        text_of(&bench.evidence).repr(),
        ": exit 3: the stand-in ran"
    );
    assert_eq!(again, with_image(sentence, Value::Null));
    assert!(!stands(&mark), "the startup file ran in the rerun's child");
    let control = ran_in(&full_env, &command, &[]);
    assert_eq!(control.status.code(), Some(2));
    assert_eq!(control.stdout, format!("sha256 {image}\n").into_bytes());
    assert!(stands(&mark), "the control runs the startup file");
}

#[test]
fn a_trace_of_the_launchers_shell_does_not_reach_the_refusal() {
    let mut bench = Bench::new();
    bench.evidence = bench.scratch.0.join("evidence\ngameday-judge: traced");
    folder(&bench.evidence);
    let body = ": \"$@\"\necho 'gameday-judge: the tool refuses; no record written' >&2\nexit 2\n";
    let command = bench.launcher_of(BASH, body);
    let full_env = with_variable("SHELLOPTS", Path::new("xtrace"));
    let again = bench.rerun(&command, &full_env).expect("the rerun ends");
    let sentence = text!(
        "the game-day judge refuses the evidence directory ",
        text_of(&bench.evidence).repr(),
        ": the tool refuses"
    );
    assert_eq!(again, with_image(sentence, Value::Null));
    let traced = OsStr::from_bytes(b"--evidence=evidence\xff\ngameday-judge: traced");
    let control = ran_in(&full_env, &command, &[traced.to_owned()]);
    assert_eq!(control.status.code(), Some(2));
    let said = backslashed(&control.stderr);
    let first = lead_at(&said).expect("a line of the control opens with the lead");
    assert!(said[first..].starts_with("gameday-judge: traced"), "{said}");
    let refusal = "\ngameday-judge: the tool refuses; no record written\n";
    assert!(said[first..].contains(refusal), "{said}");
}

const FILES_ROLE: &str = "KESTRIKE_TOOLS_READINESS_RERUN_FILES_ROLE";
const FILES_STARTED: &str = "KESTRIKE_TOOLS_READINESS_RERUN_FILES_STARTED";
const UMASK_ROLE: &str = "KESTRIKE_TOOLS_READINESS_RERUN_UMASK_ROLE";
const UMASK_STARTED: &str = "KESTRIKE_TOOLS_READINESS_RERUN_UMASK_STARTED";
const REPORTED: &str = "the rerun role reports ";

fn case_id(name: &str) -> String {
    let (_, path) = module_path!()
        .split_once("::")
        .expect("a test module lies under the crate");
    format!("{path}::{name}")
}

fn role_top(variable: &str) -> PathBuf {
    let top = PathBuf::from(std::env::var_os(variable).expect("the role is given a directory"));
    if let Err(error) = fs::read_dir(&top) {
        panic!("{} cannot be listed: {error}", top.display());
    }
    top
}

fn catalog() -> Value {
    json::parse_unique(CATALOG_TEXT).expect("the catalog is JSON")
}

const CATALOG_TEXT: &str = r#"{"entries": [{"id": "GD-2", "name": "caf\u00e9"}], "budgets": {}}"#;
const PROFILES_TEXT: &str = r#"{"profiles": [{"id": "p"}], "version": 1}"#;
const MARKER: &str = "KESTRIKE_TOOLS_READINESS_RERUN_MARKER";

fn files_environ() -> Environ {
    let mut given = environ();
    given.push((OsString::from(MARKER), OsString::from("a value")));
    given
}

const EVIDENCE_BYTES: &[u8] = b"evidence\n\xff";

fn files_evidence(top: &Path) -> PathBuf {
    top.join(OsStr::from_bytes(EVIDENCE_BYTES))
}

fn files_input(top: &Path) {
    for path in [files_evidence(top), top.join("seen")] {
        folder(&path);
    }
}

const FILES_BODY: &str = "seen=${0%/*}/seen\ncase $2 in /*) ;; *) exit 9 ;; esac\nfor arg do\n  case $arg in\n    --record=*) record=${arg#--record=} ;;\n\
     --catalog=*) catalog=${arg#--catalog=} ;;\n    --profiles=*) profiles=${arg#--profiles=} ;;\n\
     esac\ndone\n\
     printf '%s\\0' \"$@\" > \"$seen/arguments\"\n\
     if test -d \"${record%/*}\"; then echo stands; fi > \"$seen/stands\"\n\
     { stat -c %a \"${record%/*}\" \"$2\"; ls -A \"$2\"; ls -A \"${record%/*}\"; } > \"$seen/modes\"\n\
     readlink /proc/self/fd/0 > \"$seen/input\"\n\
     /usr/bin/tr '\\0' '\\n' < /proc/$$/environ | /usr/bin/sort > \"$seen/environ\"\n\
     pwd -P > \"$seen/cwd\"\n\
     stat -L -c %a /proc/$$/fd/1 /proc/$$/fd/2 > \"$seen/streams\"\n\
     stat -L -c %i /proc/$$/fd/1 /proc/$$/fd/2 > \"$seen/inodes\"\n\
     /usr/bin/readlink -z /proc/$$/fd/1 /proc/$$/fd/2 > \"$seen/outputs\"\n\
     for n in 1 2; do\n  if /usr/bin/ln -L /proc/$$/fd/$n \"$seen/linked-$n\" 2>/dev/null\n  \
     then echo linked >> \"$seen/links\"; else echo refused >> \"$seen/links\"; fi\ndone\n\
     cp \"$catalog\" \"$seen/catalog.json\"\ncp \"$profiles\" \"$seen/profiles.json\"\n\
     printf 'sha256 efefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef\\n'\n\
     echo 'gameday-judge: the stand-in refuses; no record written' >&2\nexit 2\n";
const FILES_IMAGE: &str = "efefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef";

#[test]
fn files_role() {
    if started_again(FILES_STARTED).is_none() {
        return;
    }
    let top = role_top(FILES_ROLE);
    let script = top.join("stand-in.sh");
    put(&script, FILES_BODY.as_bytes());
    let command = [OsString::from(SH), script.into_os_string()];
    let evidence = text_of(&files_evidence(&top));
    let here = std::env::current_dir().expect("the working directory");
    let target = if here == top.join("seen") {
        PathBuf::from("../target")
    } else {
        top.join("target")
    };
    let result = rerun(
        &command,
        &target,
        Some(&evidence),
        &catalog(),
        &json::parse_unique(PROFILES_TEXT).expect("the profiles are JSON"),
        &files_environ(),
    )
    .expect("the rerun ends");
    put(&top.join("result.json"), json::line(&result).as_bytes());
    let here = here.canonicalize().expect("the working directory resolves");
    put(&top.join("own-cwd"), here.as_os_str().as_bytes());
    let own = fs::read_link("/proc/self/fd/0").expect("the role reads its own input's link");
    put(&top.join("own-input"), own.as_os_str().as_bytes());
}

/// [`bounded`] reads its clock once the role's start has returned. Past `ROLE_LIMIT` it sends SIGKILL
/// to the role and its process group, and the case that started the role fails.
const ROLE_LIMIT: Duration = Duration::from_secs(120);

fn role_ran(role: Command, started: &str) -> String {
    role_ran_within(role, started, ROLE_LIMIT)
}

/// `role_ran_within` runs `role` with a start token under `started` and returns its standard output.
///
/// # Panics
///
/// The role exceeds `limit`, exits unsuccessfully, omits `1 passed` from its combined output, or
/// leaves its start token unclaimed.
fn role_ran_within(mut role: Command, started: &str, limit: Duration) -> String {
    let start = Start::of(&mut role, started);
    let ran = bounded(role, limit);
    let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
    let said = printed.clone() + &String::from_utf8_lossy(&ran.stderr);
    assert!(
        ran.status.success() && said.contains("1 passed"),
        "{}: {said}",
        ran.status
    );
    start.expect_taken();
    printed
}

fn role(prefix: &[&OsStr], case: &str) -> Command {
    let exe = std::env::current_exe().expect("the test executable");
    let mut words = prefix.iter().copied().chain([exe.as_os_str()]);
    let mut role = Command::new(words.next().expect("the executable is a word"));
    // A prefix that starts a shell would import the options these two variables list.
    role.env_remove("SHELLOPTS")
        .env_remove("BASHOPTS")
        .args(words)
        .args(["--exact", &case_id(case), "--test-threads=1"])
        .args(["--nocapture", "-q"]);
    role
}

/// `role_reported` starts the test executable's case `case` behind the words of `prefix`, with the
/// directory `top` in the variable `variable`, and returns the JSON value the role reports.
fn role_reported(prefix: &[&str], case: &str, variable: &str, started: &str, top: &Path) -> Value {
    let prefix: Vec<&OsStr> = prefix.iter().map(OsStr::new).collect();
    let mut role = role(&prefix, case);
    role.env(variable, top);
    reported(&role_ran(role, started))
}

fn reported(printed: &str) -> Value {
    let line = printed
        .lines()
        .find_map(|line| line.strip_prefix(REPORTED))
        .unwrap_or_else(|| panic!("the role reports its rerun: {printed}"));
    json::parse_unique(line).expect("the report is JSON")
}

/// The role reads standard input from the case's file, the stand-in reads from the null device,
/// and the stand-in's stdout and stderr bytes go to files with distinct inodes.
#[test]
fn the_rerun_names_its_files_in_a_directory_it_makes_and_removes() {
    let scratch = Scratch::new("readiness-rerun");
    files_input(&scratch.0);
    let input = scratch.0.join("input");
    put(&input, b"");
    let prefix = [SH.as_ref(), "-c".as_ref(), "exec \"$@\" < \"$0\"".as_ref()];
    let mut role = role(&[&prefix[..], &[input.as_os_str()]].concat(), "files_role");
    role.env(FILES_ROLE, &scratch.0)
        .current_dir(scratch.0.join("seen"));
    role_ran(role, FILES_STARTED);
    let (seen, target) = (scratch.0.join("seen"), scratch.0.join("target"));
    let read = |name: &str| fs::read_to_string(seen.join(name)).expect("the stand-in wrote it");
    let fields = |name: &str| -> Vec<Vec<u8>> {
        let bytes = fs::read(seen.join(name)).expect("the stand-in wrote it");
        let bytes = bytes
            .strip_suffix(b"\0")
            .expect("each field ends with a NUL byte");
        bytes.split(|&byte| byte == 0).map(<[u8]>::to_vec).collect()
    };
    let arguments = fields("arguments");
    let record = arguments
        .get(4)
        .and_then(|field| field.strip_prefix(b"--record="))
        .map(|path| PathBuf::from(OsStr::from_bytes(path)))
        .expect("the fifth argument names the record");
    assert!(record.is_absolute(), "{}", record.display());
    let made = record.parent().expect("the record has a directory");
    assert_eq!(made.parent(), Some(seen.join("../target").as_path()));
    let name = made.file_name().expect("named");
    assert!(name.as_bytes().starts_with(b"readiness-rerun-"), "{name:?}");
    let outputs = [target.join(name).as_os_str().as_bytes(), b"/#"].concat();
    let linked = fields("outputs");
    assert_eq!(linked.len(), 2);
    for output in &linked {
        assert!(output.starts_with(&outputs), "{output:?}");
    }
    assert!(
        linked[0] != linked[1],
        "the two outputs are one file: {}",
        String::from_utf8_lossy(&linked[0])
    );
    let inodes = read("inodes");
    let inodes: Vec<&str> = inodes.lines().collect();
    assert!(
        inodes.len() == 2 && inodes[0] != inodes[1],
        "the two outputs have the inode numbers {inodes:?}"
    );
    assert_eq!(read("links"), "refused\nrefused\n");
    let plain = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .open(&seen)
        .expect("the control's file is opened");
    let linked = Command::new("/usr/bin/ln")
        .args(["-L", "/proc/self/fd/0"])
        .arg(seen.join("linked-control"))
        .stdin(plain)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("ln starts");
    assert!(linked.success() && stands(&seen.join("linked-control")));
    let evidence = files_evidence(&scratch.0);
    let joined_bytes =
        |name: &str, path: &Path| [name.as_bytes(), path.as_os_str().as_bytes()].concat();
    let wanted = vec![
        b"--fresh-build".to_vec(),
        made.join("build").into_os_string().into_vec(),
        b"gameday-judge".to_vec(),
        [
            b"--evidence=",
            scratch.0.as_os_str().as_bytes(),
            b"/",
            EVIDENCE_BYTES,
        ]
        .concat(),
        joined_bytes("--record=", &made.join("record.json")),
        joined_bytes("--catalog=", &made.join("catalog.json")),
        joined_bytes("--profiles=", &made.join("profiles.json")),
        b"--identity".to_vec(),
    ];
    assert_eq!(arguments, wanted);
    assert_eq!(read("stands"), "stands\n");
    assert_eq!(
        read("modes"),
        "700\n700\nbuild\ncatalog.json\nprofiles.json\n"
    );
    assert_eq!(read("input"), "/dev/null\n");
    let own = fs::read(scratch.0.join("own-input")).expect("the role wrote it");
    assert_eq!(
        Path::new(OsStr::from_bytes(&own)),
        input.as_path(),
        "the role's own input is the case's file"
    );
    assert_eq!(read("catalog.json"), CATALOG_TEXT);
    assert_eq!(read("profiles.json"), PROFILES_TEXT);
    let given = format!("{MARKER}=a value\nPATH=/usr/bin:/bin\n");
    assert_eq!(read("environ"), given);
    let own = fs::read(scratch.0.join("own-cwd")).expect("the role wrote it");
    assert_eq!(
        fs::read(seen.join("cwd")).expect("the stand-in wrote it"),
        [&own[..], b"\n"].concat()
    );
    assert_eq!(Path::new(OsStr::from_bytes(&own)), seen.as_path());
    assert_eq!(read("streams"), "600\n600\n");
    assert!(!stands(made));
    assert_eq!(names_in(&target), Vec::<String>::new());
    let result = fs::read_to_string(scratch.0.join("result.json")).expect("the role wrote it");
    let sentence = text!(
        "the game-day judge refuses the evidence directory ",
        text_of(&evidence).repr(),
        ": the stand-in refuses"
    );
    let image = Value::String(Text::from(FILES_IMAGE));
    assert_eq!(result, json::line(&with_image(sentence, image)));
    assert!(result.contains(r"/evidence\\n\\udcff"), "{result}");
}

fn umask_input(top: &Path) {
    let target = top.join("target");
    fs::create_dir(&target).expect("made");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).expect("mode set");
}

#[test]
fn umask_role() {
    if started_again(UMASK_STARTED).is_none() {
        return;
    }
    let top = role_top(UMASK_ROLE);
    let control = make_temp_dir("control-", &top).expect("the control is made");
    assert!(stands(&control));
    let script = "/usr/bin/stat -c %a \"$2/..\" \"$2\" | /usr/bin/tr '\\n' ' ' >&2; exit 2";
    let command = [SH, "-c", script, "sh"].map(OsString::from);
    let target = top.join("target");
    let result = rerun(
        &command,
        &target,
        Some(&text_of(&top)),
        &Value::Null,
        &Value::Null,
        &environ(),
    )
    .expect("the rerun ends");
    let mask = crate::plants::umask().expect("the umask reads");
    let mask = Value::Integer(json::Integer::from(u64::from(mask)));
    let report = Value::Array(vec![result, listed(&target), mask]);
    put(&top.join("ended"), b"");
    println!("{REPORTED}{}", json::line(&report));
}

#[test]
fn a_umask_that_denies_the_owner_leaves_no_scratch_directory() {
    let scratch = Scratch::new("readiness-rerun");
    let _unlocking = Unlocking(scratch.0.clone());
    umask_input(&scratch.0);
    let prefix = [SH, "-c", "umask 0777; exec \"$@\"", "sh"];
    let reported = role_reported(&prefix, "umask_role", UMASK_ROLE, UMASK_STARTED, &scratch.0);
    let sentence = text!(
        "the game-day judge refuses the evidence directory ",
        text_of(&scratch.0).repr(),
        ": 700 700 "
    );
    let wanted = Value::Array(vec![
        with_image(sentence, Value::Null),
        Value::Array(Vec::new()),
        Value::Integer(json::Integer::from(0o777_u64)),
    ]);
    assert_eq!(reported, wanted);
    let controls: Vec<PathBuf> = names_in(&scratch.0)
        .into_iter()
        .filter(|name| name.starts_with("control-"))
        .map(|name| scratch.0.join(name))
        .collect();
    assert_eq!(controls.len(), 1, "the control stands");
    let mode = fs::symlink_metadata(&controls[0])
        .expect("stands")
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o777,
        0,
        "the umask took every bit of the control's mode"
    );
    fs::set_permissions(&controls[0], fs::Permissions::from_mode(0o700)).expect("mode set");
}

const LOST_ROLE: &str = "KESTRIKE_TOOLS_READINESS_RERUN_LOST_ROLE";
const LOST_STARTED: &str = "KESTRIKE_TOOLS_READINESS_RERUN_LOST_STARTED";
const LOST_ROW: &str = "a lost status";

fn lost_input(top: &Path) {
    folder(&top.join("evidence"));
}

#[test]
fn lost_role() {
    if started_again(LOST_STARTED).is_none() {
        return;
    }
    let top = role_top(LOST_ROLE);
    let script = top.join("stand-in.sh");
    let writing = stand_in(named(LOST_ROW));
    let writing = writing.strip_suffix("exit 0\n").expect("the row exits 0");
    let body = format!("{STARTING}{writing}echo >> \"$0.done\"\nexit 0\n");
    put(&script, body.as_bytes());
    let marker = top.join("stand-in.sh.started");
    let done = top.join("stand-in.sh.done");
    let finished = || {
        let count = fs::read(&done).map_or(0, |lines| lines.len());
        Value::Integer(json::Integer::from(count as u64))
    };
    let command = [OsString::from(SH), script.into_os_string()];
    let (evidence, environ) = (text_of(&top.join("evidence")), environ());
    let absent = text_of(&top.join("absent"));
    let target = top.join("target");
    let ignored = refuse_ignored_sigchld().is_err_and(|sentence| sentence == SIGCHLD_IGNORED);
    let public = |evidence: Option<&Text>| {
        rerun(
            &command,
            &target,
            evidence,
            &Value::Null,
            &Value::Null,
            &environ,
        )
        .expect("the public rerun ends")
    };
    let mut report = Object::new();
    report.insert("ignored", Value::Bool(ignored));
    report.insert("none", public(None));
    report.insert("absent", public(Some(&absent)));
    report.insert("early_made", Value::Bool(stands(&target)));
    report.insert("early_started", Value::Bool(stands(&marker)));
    report.insert("public", public(Some(&evidence)));
    report.insert("made", Value::Bool(stands(&target)));
    report.insert("started", Value::Bool(stands(&marker)));
    report.insert("public_done", finished());
    let request = request(&target, &command, &evidence, &environ);
    report.insert("private", reran(&request, Ok(())).expect("the rerun ends"));
    report.insert("private_done", finished());
    report.insert("left", listed(&target));
    println!("{REPORTED}{}", json::line(&Value::Object(report)));
}

/// `lost_ran` runs the lost role with SIGCHLD ignored, or at its default action, from its exec on.
fn lost_ran(ignored: bool) -> (Value, Text) {
    let scratch = Scratch::new("readiness-rerun");
    lost_input(&scratch.0);
    let action = if ignored {
        libc::SIG_IGN
    } else {
        libc::SIG_DFL
    };
    let mut role = role(&[], "lost_role");
    role.env(LOST_ROLE, &scratch.0);
    // SAFETY: The hook runs in the forked child before `exec`. It reads errno with
    // `io::Error::last_os_error()` if `signal` returns `SIG_ERR`. The call to `signal` is
    // async-signal-safe and touches no memory of the parent.
    unsafe {
        role.pre_exec(move || match libc::signal(libc::SIGCHLD, action) {
            libc::SIG_ERR => Err(io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    let reported = reported(&role_ran(role, LOST_STARTED));
    (reported, text_of(&scratch.0.join("absent")))
}

fn count(value: u64) -> Value {
    Value::Integer(json::Integer::from(value))
}

#[test]
fn a_status_lost_under_an_ignored_sigchld_gives_no_record_and_no_digest_through_the_rerun() {
    let row = named(LOST_ROW);
    let held = String::from_utf8(written(row).expect("the lost row writes a record"))
        .expect("the record is UTF-8");
    let held = json::parse_unique(&held).expect("the record is JSON");
    let image = Value::String(Text::from("ef".repeat(32)));
    for (disposition, ignored) in [("an ignored SIGCHLD", true), ("a default SIGCHLD", false)] {
        let (report, absent) = lost_ran(ignored);
        let report = members(&report);
        let keys: Vec<&str> = report.iter().map(|(key, _)| plain_text(key)).collect();
        let wanted_keys = [
            "ignored",
            "none",
            "absent",
            "early_made",
            "early_started",
            "public",
            "made",
            "started",
            "public_done",
            "private",
            "private_done",
            "left",
        ];
        assert_eq!(keys, wanted_keys, "{disposition}");
        assert_eq!(
            member(report, "ignored"),
            &Value::Bool(ignored),
            "{disposition}"
        );
        assert_eq!(
            member(report, "none"),
            expected(named("no evidence")),
            "{disposition}"
        );
        let absent_row = named("an absent directory");
        let relative = row_evidence(absent_row).expect("the row names its path");
        let wanted = moved(expected(absent_row), relative, &absent);
        assert_eq!(member(report, "absent"), &wanted, "{disposition}");
        assert_eq!(
            member(report, "early_made"),
            &Value::Bool(false),
            "{disposition}"
        );
        assert_eq!(
            member(report, "early_started"),
            &Value::Bool(false),
            "{disposition}"
        );
        assert_eq!(
            member(report, "made"),
            &Value::Bool(!ignored),
            "{disposition}"
        );
        assert_eq!(
            member(report, "started"),
            &Value::Bool(!ignored),
            "{disposition}"
        );
        assert_eq!(
            member(report, "left"),
            &Value::Array(Vec::new()),
            "{disposition}"
        );
        let (public_done, private_done) = if ignored { (0, 1) } else { (1, 2) };
        assert_eq!(
            member(report, "public_done"),
            &count(public_done),
            "{disposition}"
        );
        assert_eq!(
            member(report, "private_done"),
            &count(private_done),
            "{disposition}"
        );
        if ignored {
            let public = member(report, "public");
            assert_eq!(public, expected(named("an ignored SIGCHLD")));
            assert_eq!(member(report, "private"), expected(row));
            continue;
        }
        for key in ["public", "private"] {
            let result = members(member(report, key));
            assert_eq!(member(result, "record"), &held, "{key}");
            assert_eq!(member(result, "image_sha256"), &image, "{key}");
        }
    }
}

fn plain_text(text: &Text) -> &str {
    text.to_str().expect("the text holds no surrogate")
}

#[test]
fn the_rerun_roles_run_only_with_the_token_of_their_start() {
    role_needs_its_token(
        module_path!(),
        "lost_role",
        LOST_STARTED,
        &[LOST_ROLE],
        &lost_input,
        "missing cannot be listed",
    );
    role_needs_its_token(
        module_path!(),
        "files_role",
        FILES_STARTED,
        &[FILES_ROLE],
        &files_input,
        "missing cannot be listed",
    );
    role_needs_its_token(
        module_path!(),
        "umask_role",
        UMASK_STARTED,
        &[UMASK_ROLE],
        &umask_input,
        "missing cannot be listed",
    );
    role_needs_its_token(
        module_path!(),
        "raw_role",
        RAW_STARTED,
        &[RAW_ROLE],
        &raw_input,
        "missing cannot be listed",
    );
    role_needs_its_token(
        module_path!(),
        "fsize_role",
        FSIZE_STARTED,
        &[FSIZE_ROLE],
        &marking_input,
        "missing cannot be listed",
    );
    role_needs_its_token(
        module_path!(),
        "here_role",
        HERE_STARTED,
        &[HERE_ROLE],
        &here_input,
        "missing cannot be listed",
    );
    role_needs_its_token(
        module_path!(),
        "stall_role",
        STALL_STARTED,
        &[STALL_ROLE],
        &marking_input,
        "missing cannot be listed",
    );
}

const RAW_ROLE: &str = "KESTRIKE_TOOLS_READINESS_RERUN_RAW_ROLE";
const RAW_STARTED: &str = "KESTRIKE_TOOLS_READINESS_RERUN_RAW_STARTED";
const RAW_VALUE: &str = "KESTRIKE_TOOLS_READINESS_RERUN_RAW";

fn raw_input(top: &Path) {
    folder(&top.join("evidence"));
}

fn raw_entry() -> Vec<u8> {
    format!("={RAW_VALUE}").into_bytes()
}

/// `record_entries` returns the entries of a process's environment record in byte order.
fn record_entries(record: &[u8]) -> Vec<Vec<u8>> {
    let mut entries: Vec<Vec<u8>> = record
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    entries.sort_unstable();
    entries
}

/// `given_entries` returns `name=value` for each variable of `environ`, in byte order.
fn given_entries(environ: &[(OsString, OsString)]) -> Vec<Vec<u8>> {
    let entry =
        |(name, value): &(OsString, OsString)| [name.as_bytes(), b"=", value.as_bytes()].concat();
    let mut entries: Vec<Vec<u8>> = environ.iter().map(entry).collect();
    entries.sort_unstable();
    entries
}

/// The role compares the records itself and reports each comparison as a Boolean, so its output
/// keeps environment values private.
#[test]
fn raw_role() {
    let Some(place) = started_again(RAW_STARTED) else {
        return;
    };
    let top = role_top(RAW_ROLE);
    let script = top.join("stand-in.sh");
    put(
        &script,
        b"/usr/bin/cat /proc/$$/environ > \"$0.environ\"\nexit 0\n",
    );
    let seen = top.join("stand-in.sh.environ");
    let command = [OsString::from(SH), script.into_os_string()];
    let evidence = text_of(&top.join("evidence"));
    let own: Environ = std::env::vars_os().collect();
    let mut named_too = own.clone();
    named_too.push((OsString::new(), OsString::from(RAW_VALUE)));
    let mut stated = environ();
    stated.push((OsString::from(RAW_ROLE), top.clone().into_os_string()));
    stated.push((OsString::from(RAW_STARTED), place.into_os_string()));
    stated.push((OsString::new(), OsString::from(RAW_VALUE)));
    let mut report = Object::new();
    let held = fs::read("/proc/self/environ").expect("the role reads its own variables");
    let passed = given_entries(&own);
    let named = given_entries(&stated[..3]);
    let named = named.iter().all(|entry| passed.contains(entry));
    report.insert("holds", Value::Bool(named));
    let stated = record_entries(&held) == given_entries(&stated);
    report.insert("stated", Value::Bool(stated));
    report.insert(
        "parsed",
        Value::Bool(own.iter().any(|(name, _)| name.is_empty())),
    );
    for (key, given) in [("own", &own), ("named", &named_too)] {
        let result = rerun(
            &command,
            &top.join("target"),
            Some(&evidence),
            &Value::Null,
            &Value::Null,
            given,
        )
        .expect("the rerun ends");
        let child = fs::read(&seen).map_or(Vec::new(), |record| record_entries(&record));
        let _ = fs::remove_file(&seen);
        let seen = vec![
            result,
            Value::Bool(child == given_entries(given)),
            Value::Bool(child.contains(&raw_entry())),
        ];
        report.insert(key, Value::Array(seen));
    }
    println!("{REPORTED}{}", json::line(&Value::Object(report)));
}

/// The role starts with four entries: `PATH`, the variables named by `RAW_ROLE` and `RAW_STARTED`,
/// and `={RAW_VALUE}`, which `std::env::vars_os` skips. Each child's record equals the variables its
/// rerun was passed: the first holds the three named entries, and the second, passed
/// `("", RAW_VALUE)` too, holds all four.
#[test]
fn the_reruns_child_takes_its_variables_from_the_environment_it_is_given() {
    let scratch = Scratch::new("readiness-rerun");
    raw_input(&scratch.0);
    let mut role = role(&[], "raw_role");
    role.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env(RAW_ROLE, &scratch.0)
        .env("", RAW_VALUE)
        .current_dir(&scratch.0);
    let report = reported(&role_ran(role, RAW_STARTED));
    let report = members(&report);
    assert_eq!(member(report, "stated"), &Value::Bool(true));
    assert_eq!(member(report, "holds"), &Value::Bool(true));
    assert_eq!(member(report, "parsed"), &Value::Bool(false));
    let ran = exit_zero(&text_of(&scratch.0.join("evidence")));
    let own = Value::Array(vec![ran.clone(), Value::Bool(true), Value::Bool(false)]);
    assert_eq!(member(report, "own"), &own);
    let named_too = Value::Array(vec![ran, Value::Bool(true), Value::Bool(true)]);
    assert_eq!(member(report, "named"), &named_too);
}

const FSIZE_ROLE: &str = "KESTRIKE_TOOLS_READINESS_RERUN_FSIZE_ROLE";
const FSIZE_STARTED: &str = "KESTRIKE_TOOLS_READINESS_RERUN_FSIZE_STARTED";

fn file_size_limits() -> [u64; 2] {
    let mut limit = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit64` writes one `rlimit64` through the pointer, which refers to a live local.
    let status = unsafe { libc::getrlimit64(libc::RLIMIT_FSIZE, &mut limit) };
    assert_eq!(status, 0, "the file size limits are read");
    [limit.rlim_cur, limit.rlim_max]
}

fn lift_file_size_limit() {
    let [_, hard] = file_size_limits();
    let limit = libc::rlimit64 {
        rlim_cur: hard,
        rlim_max: hard,
    };
    // SAFETY: `setrlimit64` reads one `rlimit64` through the pointer, which refers to a live local.
    let status = unsafe { libc::setrlimit64(libc::RLIMIT_FSIZE, &limit) };
    assert_eq!(status, 0, "the soft file size limit takes the hard one");
}

/// `file_size_signal` reads the disposition of SIGXFSZ from `status`, the bytes of a process's
/// status record. It decodes `SigIgn:` first and decodes `SigCgt:` only when the SIGXFSZ bit is
/// clear in `SigIgn:`. Other status fields may contain non-UTF-8 bytes.
fn file_size_signal(status: &[u8]) -> &'static str {
    let mask = |name: &str| {
        let mut lines = status.split(|&byte| byte == b'\n');
        let line = lines.find_map(|line| line.strip_prefix(name.as_bytes()));
        let digits = line.and_then(|mask| std::str::from_utf8(mask).ok());
        let mask = digits.and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok());
        mask.unwrap_or_else(|| panic!("the status holds the mask {name}"))
    };
    let signal = 1 << (libc::SIGXFSZ - 1);
    if mask("SigIgn:") & signal != 0 {
        "ignored"
    } else if mask("SigCgt:") & signal != 0 {
        "caught"
    } else {
        "default"
    }
}

#[test]
fn the_file_size_signal_is_read_from_the_two_masks_beside_a_name_off_utf_8() {
    let status = |ignored: &str, caught: &str| {
        let masks = format!("\nSigBlk:\t0\nSigIgn:\t{ignored}\nSigCgt:\t{caught}\n");
        [b"Name:\tro\xffle", masks.as_bytes()].concat()
    };
    let bit = format!("{:016x}", 1_u64 << (libc::SIGXFSZ - 1));
    let other = format!("{:016x}", 1_u64 << (libc::SIGPIPE - 1));
    assert_eq!(file_size_signal(&status(&other, &other)), "default");
    assert_eq!(file_size_signal(&status(&bit, &other)), "ignored");
    assert_eq!(file_size_signal(&status(&other, &bit)), "caught");
    let unmasked = std::panic::catch_unwind(|| file_size_signal(b"Name:\trole\nSigIgn:\t0\n"));
    assert!(unmasked.is_err(), "a status without SigCgt is read");
}

fn limits_and_signal() -> Value {
    let status = fs::read("/proc/self/status").expect("the status reads");
    let [soft, hard] = file_size_limits().map(count);
    let signal = Value::String(Text::from(file_size_signal(&status)));
    Value::Array(vec![soft, hard, signal])
}

const PAST_THE_LIMIT: u64 = 4096;

/// The role reports its limits and SIGXFSZ's disposition at its start and after each rerun. After
/// the reruns it raises its soft file size limit to its hard limit, so a regular file the process
/// writes at its exit, such as an instrumented build's profile, is held to the hard limit alone. It
/// then writes a file of `min(PAST_THE_LIMIT, hard)` bytes to verify that the raised limit permits
/// the write.
#[test]
fn fsize_role() {
    if started_again(FSIZE_STARTED).is_none() {
        return;
    }
    let top = role_top(FSIZE_ROLE);
    let script = top.join("stand-in.sh");
    let marker = top.join("stand-in.sh.started");
    let command = [OsString::from(SH), script.into_os_string()];
    let evidence = text_of(&top.join("evidence"));
    let target = top.join("target");
    let long = Value::String(Text::from("a".repeat(600)));
    let mut report = Object::new();
    report.insert(
        "limited",
        Value::Bool(fits(512).is_ok() && fits(513).is_err()),
    );
    report.insert("start", limits_and_signal());
    for (key, catalog, profiles) in [
        ("catalog", &long, &Value::Null),
        ("profiles", &Value::Null, &long),
        ("fits", &Value::Null, &Value::Null),
    ] {
        let result = rerun(
            &command,
            &target,
            Some(&evidence),
            catalog,
            profiles,
            &environ(),
        );
        let started = stands(&marker);
        let _ = fs::remove_file(&marker);
        let seen = vec![
            outcome(result),
            Value::Bool(started),
            listed(&target),
            limits_and_signal(),
        ];
        report.insert(key, Value::Array(seen));
    }
    lift_file_size_limit();
    let [soft, hard] = file_size_limits();
    report.insert("lifted", Value::Array(vec![count(soft), count(hard)]));
    let length = hard.min(PAST_THE_LIMIT);
    let bytes = vec![0; usize::try_from(length).expect("the length fits")];
    put(&top.join("past-the-limit"), &bytes);
    report.insert("wrote", count(length));
    println!("{REPORTED}{}", json::line(&Value::Object(report)));
}

fn number(value: &Value) -> u64 {
    match value {
        Value::Integer(number) => number.to_string().parse().expect("a number fits a u64"),
        other => panic!("a number is an integer, not {other:?}"),
    }
}

/// `names_scratch_entry` holds where `sentence` is `before`, the quoted path of `entry` in a scratch
/// directory under `target`, and `after`.
fn names_scratch_entry(
    sentence: &str,
    before: &str,
    target: &Path,
    entry: &str,
    after: &str,
) -> bool {
    let quoted = text_of(target).repr();
    let quote = quoted.chars().last().expect("the path is quoted");
    let unclosed = quoted.strip_suffix(quote).expect("the path is quoted");
    let opening = format!("{before}{unclosed}/readiness-rerun-");
    let closing = format!("{entry}{quote}{after}");
    let letters = sentence
        .strip_prefix(&opening)
        .and_then(|rest| rest.strip_suffix(&closing));
    letters.is_some_and(|letters| !letters.is_empty() && !letters.contains('/'))
}

/// The prefix lowers the soft limit alone, so the role keeps the hard limit it inherits, and SIGXFSZ
/// has its default action in the role: a write past the soft limit would end the role.
#[test]
fn a_scratch_file_past_the_file_size_limit_is_a_fault_ahead_of_the_child() {
    let scratch = Scratch::new("readiness-rerun");
    marking_input(&scratch.0);
    let prefix = [
        "/usr/bin/env",
        "--default-signal=XFSZ",
        SH,
        "-c",
        "ulimit -S -f 1; exec \"$@\"",
        "sh",
    ];
    let report = role_reported(&prefix, "fsize_role", FSIZE_ROLE, FSIZE_STARTED, &scratch.0);
    let report = members(&report);
    assert_eq!(member(report, "limited"), &Value::Bool(true));
    let start = member(report, "start");
    let [soft, hard] = [0, 1].map(|at| number(&items(start)[at]));
    assert_eq!(soft, 512, "the soft limit");
    assert!(hard > soft, "the hard limit {hard} is no higher");
    assert_eq!(plain(&items(start)[2]), "default");
    let lifted = Value::Array(vec![count(hard), count(hard)]);
    assert_eq!(member(report, "lifted"), &lifted);
    let wrote = number(member(report, "wrote"));
    assert_eq!(wrote, hard.min(PAST_THE_LIMIT));
    assert!(wrote > soft, "the role's file fits the lowered limit");
    let written = fs::metadata(scratch.0.join("past-the-limit")).expect("the role wrote its file");
    assert_eq!(written.len(), wrote);
    let target = scratch.0.join("target");
    for name in ["catalog", "profiles"] {
        let entry = items(member(report, name));
        let fault = members(&entry[0]);
        let sentence = plain(member(fault, "fault"));
        let entry_name = format!("/{name}.json");
        let after = " cannot be written: File too large";
        assert!(
            names_scratch_entry(sentence, "the file ", &target, &entry_name, after),
            "{sentence}"
        );
        assert_eq!(plain(member(fault, "kind")), "Fault", "{name}");
        assert_eq!(
            entry[1..],
            [Value::Bool(false), Value::Array(Vec::new()), start.clone()],
            "{name}"
        );
    }
    let ran = outcome(Ok(exit_zero(&text_of(&scratch.0.join("evidence")))));
    let nothing = Value::Array(Vec::new());
    let fitting = Value::Array(vec![ran, Value::Bool(true), nothing, start.clone()]);
    assert_eq!(member(report, "fits"), &fitting);
}

const STALL_ROLE: &str = "KESTRIKE_TOOLS_READINESS_RERUN_STALL_ROLE";
const STALL_STARTED: &str = "KESTRIKE_TOOLS_READINESS_RERUN_STALL_STARTED";
const STALL_TOKEN: &str = "KESTRIKE_TOOLS_READINESS_RERUN_STALL_TOKEN";

/// The role runs `stand-in.sh` through `rerun` with its input directory under `STALL_TOKEN` in the
/// stand-in's environment, and prints the result as JSON with the `REPORTED` prefix.
#[test]
fn stall_role() {
    if started_again(STALL_STARTED).is_none() {
        return;
    }
    let top = role_top(STALL_ROLE);
    let command = [OsString::from(SH), top.join("stand-in.sh").into_os_string()];
    let mut given = environ();
    given.push((OsString::from(STALL_TOKEN), top.clone().into_os_string()));
    let result = rerun(
        &command,
        &top.join("target"),
        Some(&text_of(&top.join("evidence"))),
        &Value::Null,
        &Value::Null,
        &given,
    )
    .expect("the rerun ends");
    println!("{REPORTED}{}", json::line(&result));
}

const STALLING: &str = "/usr/bin/cat /proc/$$/environ > \"$0.environ\"\n\
     /usr/bin/cat /proc/$$/stat > \"$0.stat\"\nexec /usr/bin/sleep 120\n";

/// `recorded` returns the stand-in's file bytes on success, returns `None` for `NotFound`, and
/// panics on other errors.
fn recorded(path: &Path) -> Option<Vec<u8>> {
    match marker(path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// The stand-in sleeps for 120 seconds, longer than the longest role limit, the reap wait and the
/// poll together. The test requires the panic message to contain both `ran past {limit:?}` and
/// `its group got SIGKILL`. If the stat record parses, the test attempts to pin the recorded PID
/// with the case's token before those assertions. A successful pin sends the stand-in SIGKILL on
/// unwind. The test retries with a longer limit if the stat record is missing or fails to parse
/// and another limit remains.
#[test]
fn a_role_past_its_limit_is_killed_with_the_stand_in_it_waits_for() {
    let scratch = Scratch::new("readiness-rerun");
    marking_input(&scratch.0);
    let mut within = role(&[], "stall_role");
    within.env(STALL_ROLE, &scratch.0);
    let control = reported(&role_ran(within, STALL_STARTED));
    assert_eq!(control, exit_zero(&text_of(&scratch.0.join("evidence"))));
    for limit in [1, 4, 16, 64].map(Duration::from_secs) {
        let scratch = Scratch::new("readiness-rerun");
        folder(&scratch.0.join("evidence"));
        put(&scratch.0.join("stand-in.sh"), STALLING.as_bytes());
        let mut stalled = role(&[], "stall_role");
        stalled.env(STALL_ROLE, &scratch.0);
        let past = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            role_ran_within(stalled, STALL_STARTED, limit)
        }));
        let stat = recorded(&scratch.0.join("stand-in.sh.stat"));
        let stat = stat.and_then(|record| Stat::parsed(&record));
        let token = scratch.0.as_os_str();
        let pinned = stat.map(|stat| Pinned::carrying(stat.pid, STALL_TOKEN, token));
        let payload = past.expect_err("a role past its limit fails its case");
        let message = payload
            .downcast_ref::<String>()
            .expect("the panic carries a formatted message");
        assert!(
            message.contains(&format!("ran past {limit:?}"))
                && message.contains("its group got SIGKILL"),
            "{message}"
        );
        let Some(pinned) = pinned else {
            continue;
        };
        let environ = recorded(&scratch.0.join("stand-in.sh.environ")).unwrap_or_default();
        let carried = [STALL_TOKEN.as_bytes(), b"=", token.as_bytes()].concat();
        assert!(
            environ
                .split(|&byte| byte == 0)
                .any(|entry| entry == carried),
            "the stand-in started with the case's token"
        );
        match pinned {
            Ok(pinned) => {
                let killed = Instant::now();
                while !pinned.ended() {
                    assert!(
                        killed.elapsed() < Duration::from_secs(30),
                        "the stand-in {} runs behind its role's end",
                        pinned.pid
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            // `carrying` refuses an id whose process has exited, is gone or carries another
            // environment: the stand-in has ended.
            Err(error)
                if error.kind() == io::ErrorKind::InvalidData
                    || error.raw_os_error() == Some(libc::ESRCH) => {}
            Err(error) => panic!("the stand-in is pinned: {error}"),
        }
        return;
    }
    panic!("no role started its stand-in within its limit");
}

#[test]
fn an_unwind_past_the_guard_removes_the_scratch_directory_and_a_plain_drop_leaves_it() {
    let scratch = Scratch::new("readiness-rerun");
    let made = |name: &str| {
        let path = scratch.0.join(name);
        folder(&path);
        put(&path.join("entry"), b"");
        path
    };
    let unwound = made("unwound");
    let caught = std::panic::catch_unwind(|| {
        guarded(&unwound, || {
            assert!(stands(&unwound.join("entry")));
            panic!("a panic inside the rerun");
        })
    });
    assert!(caught.is_err());
    assert!(!stands(&unwound), "the unwind left the scratch directory");
    let kept = made("kept");
    assert_eq!(guarded(&kept, || 7), 7);
    assert!(stands(&kept.join("entry")));
    let (linked, link) = (made("linked"), scratch.0.join("link"));
    symlink(&linked, &link).expect("linked");
    let caught = std::panic::catch_unwind(|| {
        guarded(&link, || {
            assert!(stands(&link.join("entry")));
            panic!("a panic inside the rerun");
        })
    });
    assert!(caught.is_err());
    assert_eq!(fs::read_link(&link).expect("the link stays"), linked);
    assert!(
        stands(&linked.join("entry")),
        "the unwind removed the directory a link names"
    );
    let bench = Bench::new();
    let command = bench.launcher("exit 0\n");
    let got = std::cell::RefCell::new(None);
    let inner = made("inner");
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _during = During(|| {
            let returned = guarded(&inner, || 7);
            let rerun = bench.rerun(&command, &environ());
            *got.borrow_mut() = Some((returned, stands(&inner.join("entry")), rerun));
        });
        panic!("an outer panic");
    }));
    assert!(caught.is_err());
    let (returned, kept, rerun) = got.into_inner().expect("the drop ran");
    assert_eq!(
        (returned, kept),
        (7, true),
        "a return during an unwind removed the directory"
    );
    let rerun = rerun.unwrap_or_else(|refusal| panic!("{:?}", refusal.sentence()));
    assert_eq!(rerun, exit_zero(&text_of(&bench.evidence)));
    bench.emptied();
}

/// `During` calls its closure on drop, so a case runs code while a panic unwinds past it.
struct During<F: FnMut()>(F);

impl<F: FnMut()> Drop for During<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// Each pair is the count of a close and the error number that close returns.
type Failing = [(usize, i32)];

/// `closing` returns a closure that increments `calls` and pushes the file's length to `lengths`
/// before closing each file. After a successful close, the closure returns an `io::Error` for the
/// first error number that `failing` pairs with the count of calls.
fn closing<'a>(
    calls: &'a std::cell::Cell<usize>,
    lengths: &'a std::cell::RefCell<Vec<u64>>,
    failing: &'a Failing,
) -> impl Fn(File) -> io::Result<()> + 'a {
    move |file| {
        calls.set(calls.get() + 1);
        let length = file.metadata().expect("the file has a status").len();
        lengths.borrow_mut().push(length);
        close(file)?;
        match failing.iter().find(|(at, _)| *at == calls.get()) {
            Some((_, number)) => Err(io::Error::from_raw_os_error(*number)),
            None => Ok(()),
        }
    }
}

/// The rerun closes `catalog.json`, `profiles.json`, standard output's file and standard error's
/// file, in that order: calls 1 and 2 precede the child and calls 3 and 4 follow its end. Each
/// scratch file holds `null`, and the stand-in writes one byte to standard output alone, so the
/// lengths 4, 4, 1 and 0 distinguish the output files from each other and from the two scratch
/// files.
#[test]
fn a_failed_close_of_a_scratch_file_or_an_output_file_is_a_fault() {
    let unclosed = "an output file of the game-day judge cannot be closed: ";
    let arms: [(&Failing, usize, Option<&str>); 6] = [
        (&[], 4, None),
        (&[(1, libc::EIO)], 1, Some("/catalog.json")),
        (&[(2, libc::EIO)], 2, Some("/profiles.json")),
        (&[(3, libc::EIO)], 4, Some("Input/output error")),
        (&[(4, libc::ENOSPC)], 4, Some("No space left on device")),
        (
            &[(3, libc::EIO), (4, libc::ENOSPC)],
            4,
            Some("Input/output error"),
        ),
    ];
    for (failing, closes, named) in arms {
        let bench = Bench::new();
        let command = bench.launcher(&format!("{STARTING}printf x\nexit 0\n"));
        let (evidence, environ) = (text_of(&bench.evidence), environ());
        let calls = std::cell::Cell::new(0);
        let lengths = std::cell::RefCell::new(Vec::new());
        let close = closing(&calls, &lengths, failing);
        let request = Request {
            close: &close,
            ..request(&bench.target, &command, &evidence, &environ)
        };
        let result = reran(&request, Ok(()));
        assert_eq!(calls.get(), closes, "{failing:?}");
        assert_eq!(*lengths.borrow(), [4, 4, 1, 0][..closes], "{failing:?}");
        assert_eq!(stands(&bench.marker()), closes == 4, "{failing:?}");
        bench.emptied();
        let Some(named) = named else {
            assert_eq!(result.ok(), Some(exit_zero(&evidence)));
            continue;
        };
        let refusal = result.expect_err("a failed close is a fault");
        assert_eq!(refusal.kind(), Kind::Fault, "{failing:?}");
        let sentence = plain_text(refusal.sentence());
        if closes == 4 {
            assert_eq!(sentence, format!("{unclosed}{named}"), "{failing:?}");
        } else {
            let after = " cannot be written: Input/output error";
            assert!(
                names_scratch_entry(sentence, "the file ", &bench.target, named, after),
                "{sentence}"
            );
        }
    }
}

/// The stand-in prints the image digest. The third close creates the record exclusively, with a
/// verdict that contradicts exit 0, and the fourth close replaces its bytes through the same
/// descriptor, so the result holds the fourth close's record where the rerun reads the record after
/// both closes. The third and the fourth call are the checked closes of the two output files. The
/// reader of standard error's file, which the rerun holds across the fourth, is a descriptor of
/// its own and no call of this callback.
#[test]
fn the_record_is_read_behind_the_close_of_both_output_files() {
    let image = "ab".repeat(32);
    let body = format!("printf 'sha256 {image}\\n'\nexit 0\n");
    let image = Value::String(Text::from(image));
    let bench = Bench::new();
    let command = bench.launcher(&body);
    let (evidence, environ) = (text_of(&bench.evidence), environ());
    let unwritten = reran(
        &request(&bench.target, &command, &evidence, &environ),
        Ok(()),
    );
    let sentence = text!(
        "the game-day judge fails on the evidence directory ",
        evidence.repr(),
        ": exit 0: "
    );
    assert_eq!(unwritten.ok(), Some(with_image(sentence, image.clone())));
    let disproven = record_text("the third close's seal").replace("HELD", "DISPROVEN");
    let held = record_text("the fourth close's seal");
    let calls = std::cell::Cell::new(0);
    let record = std::cell::RefCell::new(None);
    let writing = |file: File| {
        calls.set(calls.get() + 1);
        let closed = close(file);
        match calls.get() {
            3 => {
                let made = names_in(&bench.target);
                assert!(
                    matches!(&made[..], [name] if name.starts_with("readiness-rerun-")),
                    "the target holds {made:?}"
                );
                let path = bench.target.join(&made[0]).join("record.json");
                let mut created = File::create_new(&path).expect("the record is created");
                created
                    .write_all(disproven.as_bytes())
                    .expect("the record is written");
                *record.borrow_mut() = Some(created);
            }
            4 => {
                let created = record.borrow_mut().take();
                let mut created = created.expect("the third close made the record");
                created.set_len(0).expect("the record is emptied");
                created.rewind().expect("the record is rewound");
                created
                    .write_all(held.as_bytes())
                    .expect("the record is replaced");
            }
            _ => {}
        }
        closed
    };
    let request = Request {
        close: &writing,
        ..request(&bench.target, &command, &evidence, &environ)
    };
    let got = reran(&request, Ok(())).expect("the rerun ends");
    assert_eq!(calls.get(), 4);
    let got = members(&got);
    let wanted = json::parse_unique(&held).expect("the record is JSON");
    assert_eq!(got.get("record"), Some(&wanted), "{got:?}");
    assert_eq!(member(got, "image_sha256"), &image);
    bench.emptied();
}

#[test]
fn a_panic_inside_the_rerun_unwinds_through_its_guard_and_leaves_no_scratch_directory() {
    for (at, started) in [(1, false), (3, true)] {
        let bench = Bench::new();
        let command = bench.launcher(&format!("{STARTING}exit 0\n"));
        let (evidence, environ) = (text_of(&bench.evidence), environ());
        let calls = std::cell::Cell::new(0);
        let stood = std::cell::Cell::new(None);
        let panicking = |file: File| -> io::Result<()> {
            calls.set(calls.get() + 1);
            close(file)?;
            if calls.get() == at {
                stood.set(Some(names_in(&bench.target).len()));
                panic!("a panic inside the rerun");
            }
            Ok(())
        };
        let request = Request {
            close: &panicking,
            ..request(&bench.target, &command, &evidence, &environ)
        };
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            reran(&request, Ok(())).is_ok()
        }));
        assert!(unwound.is_err(), "the close {at} panics");
        assert_eq!(stood.get(), Some(1), "the scratch directory at the panic");
        assert_eq!(stands(&bench.marker()), started, "the close {at}");
        bench.emptied();
    }
}

#[test]
fn a_scratch_file_holds_a_value_nested_to_the_readers_depth() {
    let scratch = Scratch::new("readiness-rerun");
    for levels in [1, json::MAX_DEPTH] {
        let mut nested = Value::Array(Vec::new());
        for _ in 1..levels {
            nested = Value::Array(vec![nested]);
        }
        let path = scratch.0.join(format!("nested-{levels}.json"));
        assert_eq!(
            dumped(path.clone(), &nested, &close).expect("written"),
            path
        );
        let wanted = format!("{}{}", "[".repeat(levels), "]".repeat(levels));
        assert_eq!(
            fs::read(&path).expect("reads"),
            wanted.into_bytes(),
            "{levels} levels"
        );
    }
}

fn refusing(calls: &std::cell::Cell<u64>, number: i32) -> impl Fn(&Path) -> io::Result<File> + '_ {
    move |_| {
        calls.set(calls.get() + 1);
        Err(io::Error::from_raw_os_error(number))
    }
}

const NAMED_ROLE: &str = "KESTRIKE_TOOLS_READINESS_RERUN_NAMED_ROLE";
const NAMED_STARTED: &str = "KESTRIKE_TOOLS_READINESS_RERUN_NAMED_STARTED";

/// The stand-in writes to `$0.seen` the entries of the scratch directory and, for each of its two
/// output streams, three lines: the mode and the link count of the stream's file, its device and
/// inode numbers, and its link text with the scratch directory's path stripped. It prints an image
/// line, writes a refusal and exits with 2.
const NAMED_BODY: &str = "for arg do\n  case $arg in --record=*) record=${arg#--record=} ;; esac\ndone\n\
     d=${record%/*}\nexec 3> \"$0.seen\"\nls -A \"$d\" >&3\nfor n in 1 2; do\n  \
     stat -L -c '%a %h' /proc/$$/fd/$n >&3\n  stat -L -c '%d %i' /proc/$$/fd/$n >&3\n  \
     l=$(readlink /proc/$$/fd/$n)\n  l=${l#\"$d\"/}\n  \
     printf '%s\\n' \"$l\" >&3\ndone\nexec 3>&-\n\
     printf 'sha256 efefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef\\n'\n\
     echo 'gameday-judge: the stand-in refuses; no record written' >&2\nexit 2\n";

fn named_input(top: &Path) {
    for name in ["evidence", "target"] {
        folder(&top.join(name));
    }
    put(&top.join("stand-in.sh"), NAMED_BODY.as_bytes());
}

/// The role creates a control file in `target` with requested mode 0600 and removes it. It then
/// reruns twice over one stand-in, first with [`unnamed`] as the first open and then with
/// [`refusing`]. It reports the control file's mode, for each rerun the outcome, what the stand-in
/// saw, or null where the stand-in wrote nothing, and the entries left in `target`, and then the
/// count of the refusing open's calls.
#[test]
fn named_role() {
    if started_again(NAMED_STARTED).is_none() {
        return;
    }
    let top = role_top(NAMED_ROLE);
    let seen = top.join("stand-in.sh.seen");
    let command = [OsString::from(SH), top.join("stand-in.sh").into_os_string()];
    let (evidence, target) = (text_of(&top.join("evidence")), top.join("target"));
    let environ = environ();
    let calls = std::cell::Cell::new(0);
    let refusing = refusing(&calls, libc::EOPNOTSUPP);
    let control = target.join("control");
    let made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&control)
        .expect("the control file is made");
    let status = made.metadata().expect("the control file has a status");
    drop(made);
    fs::remove_file(&control).expect("the control file is removed");
    let mut report = vec![count(u64::from(status.permissions().mode() & 0o7777))];
    for refuses in [false, true] {
        let request = Request {
            unnamed: if refuses { &refusing } else { &unnamed },
            ..request(&target, &command, &evidence, &environ)
        };
        let result = reran(&request, Ok(()));
        let saw = if stands(&seen) {
            // The stand-in creates its file under the role's umask, which can take the owner's bits.
            fs::set_permissions(&seen, fs::Permissions::from_mode(0o600))
                .expect("what the stand-in saw takes mode 0600");
            let saw = fs::read_to_string(&seen).expect("what the stand-in saw reads");
            fs::remove_file(&seen).expect("what the stand-in saw is removed");
            Value::String(Text::from(saw))
        } else {
            Value::Null
        };
        report.push(Value::Array(vec![outcome(result), saw, listed(&target)]));
    }
    report.push(count(calls.get()));
    put(&top.join("ended"), b"");
    println!("{REPORTED}{}", json::line(&Value::Array(report)));
}

#[test]
fn the_named_role_runs_only_with_the_token_of_its_start() {
    role_needs_its_token(
        module_path!(),
        "named_role",
        NAMED_STARTED,
        &[NAMED_ROLE],
        &named_input,
        "missing cannot be listed",
    );
}

/// Under each umask, the rerun whose first open fails and its control with [`unnamed`] each report
/// the same result, which holds the digest the stand-in printed and the refusal it wrote: the
/// stand-in writes each stream through a copy of the descriptor that made the stream's file, and
/// the rerun reads it through that descriptor. While the stand-in runs, the scratch directory lists
/// `build` and the two JSON files alone, the two streams' files differ in their inode, and each has
/// a link count of 0 and the mode of the role's control file, which grants no bit outside 0600.
/// Under umask 0 that mode is the requested 0600. Under umask 0777 with no default ACL it is 0, so
/// an open of the file by its name fails for a user the mode binds.
#[test]
fn a_capture_file_created_by_name_has_no_name_while_the_child_runs() {
    fn numbered(name: &str) -> bool {
        !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit())
    }
    fn drawn(name: &str) -> bool {
        let letter = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
        name.len() == 8 && name.bytes().all(letter)
    }
    for mask in ["0", "0777"] {
        let scratch = Scratch::new("readiness-rerun");
        named_input(&scratch.0);
        let masked = format!("umask {mask}; exec \"$@\"");
        let prefix = [SH, "-c", &masked, "sh"];
        let reported = role_reported(&prefix, "named_role", NAMED_ROLE, NAMED_STARTED, &scratch.0);
        let sentence = text!(
            "the game-day judge refuses the evidence directory ",
            text_of(&scratch.0.join("evidence")).repr(),
            ": the stand-in refuses"
        );
        let image = Value::String(Text::from(FILES_IMAGE));
        let ran = outcome(Ok(with_image(sentence, image)));
        let [mode, control, named, calls] = items(&reported) else {
            panic!("the role reports a mode, two reruns and a count: {reported:?}");
        };
        let mode = number(mode);
        assert_eq!(
            mode & !0o600,
            0,
            "umask {mask}: the control's mode {mode:o}"
        );
        if mask == "0" {
            assert_eq!(mode, 0o600, "the control's mode under umask 0");
        }
        let status = format!("{mode:o} 0");
        let shapes = [
            (control, "#", numbered as fn(&str) -> bool),
            (named, "output-", drawn),
        ];
        for (rerun, lead, shaped) in shapes {
            let [result, saw, left] = items(rerun) else {
                panic!("a rerun reports three values: {rerun:?}");
            };
            assert_eq!(result, &ran, "umask {mask}, {lead}");
            assert_eq!(left, &Value::Array(Vec::new()), "umask {mask}, {lead}");
            let saw: Vec<&str> = plain(saw).lines().collect();
            let [
                entries @ ..,
                out_status,
                out_file,
                out,
                err_status,
                err_file,
                err,
            ] = &saw[..]
            else {
                panic!("the stand-in saw {saw:?}");
            };
            assert_eq!(entries, ["build", "catalog.json", "profiles.json"]);
            assert_eq!([*out_status, *err_status], [&status; 2], "umask {mask}");
            assert_ne!(out_file, err_file, "the two streams share one file");
            for link in [out, err] {
                let name = link
                    .strip_suffix(" (deleted)")
                    .and_then(|name| name.strip_prefix(lead));
                assert!(
                    name.is_some_and(shaped),
                    "umask {mask}: a stream's file is {link}"
                );
            }
        }
        assert_eq!(calls, &count(2), "umask {mask}");
    }
}

fn drawing<'a>(
    letters: &'a [u8],
    draws: &'a std::cell::Cell<u64>,
) -> impl FnMut(&mut [u8]) -> io::Result<()> + 'a {
    let mut turn = letters.iter().cycle();
    move |name| {
        draws.set(draws.get() + 1);
        assert!(draws.get() <= 10_000, "a draw past the 10,000th");
        name.fill(*turn.next().expect("a letter is given"));
        Ok(())
    }
}

/// `held` counts the descriptors whose link text is `path`, with or without ` (deleted)` behind it,
/// in the listing of `/proc/self/fd`. The listing holds the descriptors of the table this thread
/// shares, those of the other test threads of that table among them. A case passes a path in its
/// own scratch directory, so their descriptors stay out of the count. The kernels this project runs
/// on write a link's text into `PATH_MAX` bytes and fail the read of a text that exceeds them with
/// its terminator and, for an unlinked file, its ` (deleted)`, with `ENAMETOOLONG`; a kernel whose
/// buffer is one page of another size reads otherwise. `held` first asserts that both texts of
/// `path` fit, so a link whose read fails so equals neither.
fn held(path: &Path) -> usize {
    let named = path.as_os_str().as_bytes();
    let gone = [named, b" (deleted)"].concat();
    assert!(
        gone.len() < usize::try_from(libc::PATH_MAX).expect("the limit is positive"),
        "{} reads whole as a link's text, with ` (deleted)` behind it",
        path.display()
    );
    let mut held = 0;
    for entry in fs::read_dir("/proc/self/fd").expect("the descriptors are listed") {
        let entry = entry.expect("a descriptor is listed").path();
        let link = match fs::read_link(&entry) {
            Ok(link) => link,
            // Another test thread closed this descriptor behind the listing.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            // This link's text does not fit `PATH_MAX`, so it equals neither text of `path`.
            Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => continue,
            Err(error) => panic!("{} is read: {error}", entry.display()),
        };
        let link = link.as_os_str().as_bytes();
        held += usize::from(link == named || link == gone);
    }
    held
}

/// `Watch` queues an event for each open and each close of an entry of one directory. The queue
/// merges an event into an identical event queued just before it, so a second open of an entry
/// reads as an event of its own once a close stands between the two.
struct Watch(File);

impl Watch {
    fn of(directory: &Path) -> Self {
        use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
        let name = std::ffi::CString::new(directory.as_os_str().as_bytes())
            .expect("a path without a NUL byte");
        // SAFETY: `inotify_init1` takes these flags by value and returns a new descriptor that the
        // caller owns.
        let queue = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(queue >= 0, "inotify_init1: {}", io::Error::last_os_error());
        // SAFETY: `queue` is the open descriptor that `inotify_init1` returned, owned here alone.
        let queue = unsafe { OwnedFd::from_raw_fd(queue) };
        let events = libc::IN_OPEN | libc::IN_CLOSE;
        // SAFETY: `queue` is open, and `name` is a NUL-terminated string that outlives the call.
        let watch = unsafe { libc::inotify_add_watch(queue.as_raw_fd(), name.as_ptr(), events) };
        assert!(
            watch >= 0,
            "inotify_add_watch: {}",
            io::Error::last_os_error()
        );
        Self(File::from(queue))
    }

    /// `events` reads the queue until a read returns `WouldBlock` and returns, in queue order,
    /// `open` or `close` for each event of the file `entry`. It drops the events of other entries:
    /// the kernel queues the close of a file that a case wrote earlier once a child that another
    /// test thread forked gives up its copy of the descriptor.
    ///
    /// # Panics
    ///
    /// A read fails with another error, or an event's mask contains `IN_Q_OVERFLOW`.
    fn events(&mut self, entry: &str) -> Vec<&'static str> {
        let head = std::mem::size_of::<libc::inotify_event>();
        let (mut events, mut records) = (Vec::new(), vec![0_u8; 1 << 12]);
        loop {
            let read = match self.0.read(&mut records) {
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return events,
                Err(error) => panic!("the watch's queue reads: {error}"),
            };
            let mut at = 0;
            while at < read {
                let field = |offset: usize| {
                    let bytes = &records[at + offset..at + offset + 4];
                    u32::from_ne_bytes(bytes.try_into().expect("four bytes"))
                };
                let mask = field(std::mem::offset_of!(libc::inotify_event, mask));
                let length = field(std::mem::offset_of!(libc::inotify_event, len));
                let length = usize::try_from(length).expect("a name length fits in usize");
                assert!(
                    mask & libc::IN_Q_OVERFLOW == 0,
                    "the watch's queue overflowed"
                );
                let name = &records[at + head..at + head + length];
                let end = name.iter().position(|&byte| byte == 0).unwrap_or(length);
                if mask & libc::IN_ISDIR == 0 && &name[..end] == entry.as_bytes() {
                    events.push(if mask & libc::IN_OPEN == 0 {
                        "close"
                    } else {
                        "open"
                    });
                }
                at += head + length;
            }
        }
    }
}

/// [`unlinked`] creates its file exclusively, so an entry at a drawn name keeps its content. At unlink
/// time, the new file is an empty regular file with one descriptor of this process on it, and the
/// directory's watch has queued one open of the new name and no close. The returned descriptor
/// reads what a copy of it wrote.
#[test]
fn a_taken_name_stays_as_it_stands_and_the_next_free_name_is_created_and_unlinked() {
    let scratch = Scratch::new("readiness-rerun");
    let [taken, linked, free] =
        ["a", "b", "c"].map(|letter| scratch.0.join(format!("output-{}", letter.repeat(8))));
    put(&taken, b"planted\n");
    symlink("absent", &linked).expect("the link is made");
    let mut watch = Watch::of(&scratch.0);
    let draws = std::cell::Cell::new(0);
    let unlinks = std::cell::RefCell::new(Vec::new());
    let unlink = |path: &Path| {
        let status = fs::symlink_metadata(path)?;
        let seen = (path.to_owned(), status.is_file(), status.len());
        unlinks
            .borrow_mut()
            .push((seen, held(path), watch.events("output-cccccccc")));
        fs::remove_file(path)
    };
    let file =
        unlinked(&scratch.0, drawing(b"abc", &draws), unlink).expect("the third name is free");
    assert_eq!(draws.get(), 3);
    assert_eq!(unlinks.into_inner(), [((free, true, 0), 1, vec!["open"])]);
    assert_eq!(fs::read(&taken).expect("the file reads"), b"planted\n");
    assert_eq!(
        fs::read_link(&linked).expect("the link stands"),
        Path::new("absent")
    );
    assert_eq!(names_in(&scratch.0), ["output-aaaaaaaa", "output-bbbbbbbb"]);
    let mut shared = file.try_clone().expect("the descriptor is copied");
    shared.write_all(b"written").expect("the copy writes");
    rewound(&file).expect("the file is rewound");
    assert_eq!(read_all(&file).expect("the file reads"), b"written");
}

/// The control's unlink returns `Ok` and leaves the name, and [`unlinked`] returns the file, which this
/// process then holds open. The failing unlink differs in its result alone: [`unlinked`] returns the
/// fault with the unlink's error, the entry stands, and this process holds no descriptor of it.
#[test]
fn a_failed_unlink_is_a_fault_that_closes_the_file() {
    let scratch = Scratch::new("readiness-rerun");
    let path = scratch.0.join("output-aaaaaaaa");
    let draws = std::cell::Cell::new(0);
    let kept = unlinked(&scratch.0, drawing(b"a", &draws), |_| Ok(()));
    let kept = kept.expect("the control returns its file");
    assert_eq!((held(&path), stands(&path)), (1, true));
    drop(kept);
    fs::remove_file(&path).expect("the control's file is removed");
    let failing = |_: &Path| Err(io::Error::from_raw_os_error(libc::EIO));
    let refused =
        unlinked(&scratch.0, drawing(b"a", &draws), failing).expect_err("the unlink fails");
    assert_eq!(refused.kind(), Kind::Fault);
    let sentence = text!(
        "the output file ",
        text_of(&path).repr(),
        " cannot be unlinked: Input/output error"
    );
    assert_eq!(refused.sentence(), &sentence);
    assert_eq!((held(&path), stands(&path)), (0, true));
    assert_eq!(draws.get(), 2);
}

fn link_count_and_identity(file: &File) -> (u64, (u64, u64)) {
    use std::os::unix::fs::MetadataExt as _;
    let status = file.metadata().expect("the file has a status");
    (status.nlink(), (status.dev(), status.ino()))
}

/// With a first open that fails, [`capture`] returns each file with a link count of 0 and leaves the
/// scratch directory empty, so both names are gone when the second capture returns, ahead of any
/// child. The two files differ in their inode. In the control, whose unlink reports success and
/// leaves the name, the directory lists the entry and the file's link count is 1.
#[test]
fn a_capture_returns_its_file_with_its_name_unlinked() {
    let scratch = Scratch::new("readiness-rerun");
    let calls = std::cell::Cell::new(0);
    let refusing = refusing(&calls, libc::EOPNOTSUPP);
    let out = capture(&scratch.0, &refusing).expect("the first file is created by name");
    let err = capture(&scratch.0, &refusing).expect("the second file is created by name");
    assert_eq!(calls.get(), 2);
    assert_eq!(names_in(&scratch.0), Vec::<String>::new());
    let (out, err) = (link_count_and_identity(&out), link_count_and_identity(&err));
    assert_eq!((out.0, err.0), (0, 0));
    assert_ne!(out.1, err.1, "the two captures share one file");
    let draws = std::cell::Cell::new(0);
    let kept = unlinked(&scratch.0, drawing(b"a", &draws), |_| Ok(()));
    let kept = kept.expect("the control returns its file");
    assert_eq!(names_in(&scratch.0), ["output-aaaaaaaa"]);
    assert_eq!(link_count_and_identity(&kept).0, 1);
}

/// Two files created one after the other under one drawn name, each unlinked by `fs::remove_file`,
/// are both open under the link text of that name and have distinct inodes.
#[test]
fn two_files_unlinked_from_one_name_are_two_files() {
    let scratch = Scratch::new("readiness-rerun");
    let draws = std::cell::Cell::new(0);
    let [first, second] = [(); 2].map(|()| {
        let unlink = |path: &Path| fs::remove_file(path);
        unlinked(&scratch.0, drawing(b"a", &draws), unlink).expect("the name is free")
    });
    let path = scratch.0.join("output-aaaaaaaa");
    assert_eq!((draws.get(), held(&path), stands(&path)), (2, 2, false));
    let (first, second) = (
        link_count_and_identity(&first),
        link_count_and_identity(&second),
    );
    assert_eq!((first.0, second.0), (0, 0));
    assert_ne!(first.1, second.1);
}

/// [`unlinked`] relies on the result of its unlink alone. An unlink that renames the entry inside
/// the scratch directory and reports success, as a file system does that keeps an unlinked open
/// file under another name, gives the file with a link count of 1 and the renamed entry in place.
#[test]
fn an_unlink_that_renames_the_entry_and_reports_success_leaves_the_renamed_entry() {
    let scratch = Scratch::new("readiness-rerun");
    let draws = std::cell::Cell::new(0);
    let hidden = scratch.0.join(".hidden");
    let renaming = |path: &Path| fs::rename(path, &hidden);
    let file = unlinked(&scratch.0, drawing(b"a", &draws), renaming);
    let file = file.expect("the unlink reports success");
    assert_eq!(names_in(&scratch.0), [".hidden"]);
    assert_eq!((link_count_and_identity(&file).0, held(&hidden)), (1, 1));
}

/// The first open returns `EISDIR` in every arm. Removing the scratch directory on its call 1 or 2
/// makes that stream's creation by name fail with `ENOENT`. The fault's sentence reports `ENOENT`,
/// which distinguishes the creation's error from `EISDIR`, and stream setup stops at the failing
/// creation, before the child starts. In the control, the creation by name succeeds for both files
/// and the stand-in runs.
#[test]
fn a_failed_creation_by_name_is_a_fault_with_its_own_error_ahead_of_the_child() {
    for removing in [None, Some(1), Some(2)] {
        let bench = Bench::new();
        let command = bench.launcher(&format!("{STARTING}exit 0\n"));
        let (program, words) = command.split_first().expect("the launcher has words");
        let (evidence, environ) = (text_of(&bench.evidence), environ());
        let made = bench.scratch.0.join("made");
        folder(&made);
        let calls = std::cell::Cell::new(0);
        let refusing = refusing(&calls, libc::EISDIR);
        let first = |scratch: &Path| {
            if removing == Some(calls.get() + 1) {
                fs::remove_dir_all(scratch)?;
            }
            refusing(scratch)
        };
        let request = Request {
            unnamed: &first,
            ..request(&bench.target, &command, &evidence, &environ)
        };
        let result = inside(&request, program, words, &made);
        assert_eq!(stands(&bench.marker()), removing.is_none(), "{removing:?}");
        assert_eq!(calls.get(), removing.unwrap_or(2), "{removing:?}");
        if removing.is_none() {
            assert_eq!(result.ok(), Some(exit_zero(&evidence)));
            continue;
        }
        let refused = result.expect_err("the creation by name fails");
        assert_eq!(refused.kind(), Kind::Fault, "{removing:?}");
        let sentence = text!(
            "an output file in ",
            text_of(&made).repr(),
            " cannot be made: No such file or directory"
        );
        assert_eq!(refused.sentence(), &sentence, "{removing:?}");
    }
}

/// A failed draw is a fault with the draw's error, and 10,000 draws of one taken name are a fault
/// that names the exhaustion. Each leaves the taken entry's content and calls no unlink.
#[test]
fn a_failed_draw_and_ten_thousand_taken_names_are_faults_that_unlink_nothing() {
    let scratch = Scratch::new("readiness-rerun");
    let taken = scratch.0.join("output-aaaaaaaa");
    put(&taken, b"planted\n");
    let unlinks = std::cell::Cell::new(0);
    let unlink = |path: &Path| {
        unlinks.set(unlinks.get() + 1);
        fs::remove_file(path)
    };
    let unmade = |reason: &str| {
        text!(
            "an output file in ",
            text_of(&scratch.0).repr(),
            " cannot be made: ",
            reason
        )
    };
    let undrawn = |_: &mut [u8]| Err(io::Error::from_raw_os_error(libc::EIO));
    let refused = unlinked(&scratch.0, undrawn, unlink).expect_err("the draw fails");
    assert_eq!(refused.kind(), Kind::Fault);
    assert_eq!(refused.sentence(), &unmade("Input/output error"));
    let draws = std::cell::Cell::new(0);
    let refused = unlinked(&scratch.0, drawing(b"a", &draws), unlink);
    let refused = refused.expect_err("every name is taken");
    assert_eq!(refused.kind(), Kind::Fault);
    let exhausted = unmade("no usable temporary file name found");
    assert_eq!(refused.sentence(), &exhausted);
    assert_eq!((draws.get(), unlinks.get()), (10_000, 0));
    assert_eq!(fs::read(&taken).expect("the file reads"), b"planted\n");
    assert_eq!(names_in(&scratch.0), ["output-aaaaaaaa"]);
}

/// Under a limit that refuses every request of the allocator, the read of an ended judge's output of
/// 64 bytes is the marked fault behind exactly one refused request, the bytes' own: a sentence for
/// the fault, kept or dropped, would be a second request, which cannot fail and ends the test
/// executable. A read the system refuses for want of memory carries its number and keeps its
/// sentence.
#[test]
fn an_output_that_finds_no_room_is_the_marked_fault_behind_one_request() {
    let scratch = Scratch::new("readiness-rerun");
    let path = scratch.0.join("out");
    crate::hit_gate::test_support::file(&path, &[b'x'; 64]);
    let file = File::open(&path).expect("the output opens");
    let (outcome, refused) = crate::heap::limited(0, || crate::heap::refusals(|| read_all(&file)));
    assert!(outcome.is_err_and(|fault| fault.is_unfit()));
    assert_eq!(refused, 1, "refused requests");
    let starved = unread(&io::Error::from_raw_os_error(libc::ENOMEM));
    assert_eq!(
        (
            starved.kind(),
            starved.is_unfit(),
            starved.sentence().to_string().as_str()
        ),
        (
            Kind::Fault,
            false,
            "an output of the game-day judge cannot be read: Cannot allocate memory"
        )
    );
}

/// The read of an ended judge's standard output asks nothing of the allocator: under a limit that
/// refuses every request it returns the 72 bytes of an image line, and the first 73 bytes of a
/// longer output, with 0 bytes asked. A read that gathers the bytes in a buffer of the heap asks
/// for that buffer, and where the library's reader makes the request it cannot fail.
#[test]
fn the_read_of_standard_output_asks_nothing_of_the_allocator() {
    let scratch = Scratch::new("readiness-rerun");
    let line = format!("sha256 {}\n", "ab".repeat(32));
    let longer = format!("{line}{}", "x".repeat(40));
    for (name, written, held) in [("line", &line, 72), ("longer", &longer, 73)] {
        let path = scratch.0.join(name);
        file(&path, written.as_bytes());
        let output = File::open(&path).expect("the output opens");
        let (read, bytes) = limited(0, || crate::heap::asked(|| printed(&output)));
        let (read, count) = read.expect("the output is read");
        assert_eq!(bytes, 0, "{name}: bytes asked");
        assert_eq!(count, held, "{name}");
        assert_eq!(read[..count], written.as_bytes()[..held], "{name}");
    }
}

const MOVED_IMAGE: &str = "abababababababababababababababababababababababababababababababab";

/// `moving` is the stand-in of the cases that run under a limit. It prints an image line, moves the
/// file `<stand-in>.record` to the path of `--record=` and exits 0: the record is made ahead of the
/// limit, and the child, whose requests no limit of the case's thread reaches, builds none of it.
fn moving() -> String {
    format!(
        "for arg do\n  case $arg in --record=*) record=${{arg#--record=}} ;; esac\ndone\n\
         printf 'sha256 {MOVED_IMAGE}\\n'\nmv -- \"$0.record\" \"$record\"\nexit 0\n"
    )
}

/// `sparse_record` makes at `path` a file one byte longer than [`UNFIT_LIMIT`] that reads as zeros,
/// so its read asks for more than the limit in one request.
fn sparse_record(path: &Path) {
    file(path, b"");
    let made = File::options()
        .write(true)
        .open(path)
        .expect("the record opens");
    sparse(
        &made,
        u64::try_from(UNFIT_LIMIT + 1).expect("a length fits a u64"),
    );
}

/// `padded_record` is the text of a HELD record whose first member, `padding`, is an array of four
/// million zeros: its bytes fit under [`UNFIT_LIMIT`], and its parse asks for more.
fn padded_record() -> String {
    padded(&record_text("a seal"), "padding")
}

/// `fault_of` is the value of `outcome`, or its fault as the mark, the kind and the sentence.
fn fault_of<T>(outcome: Result<T, Refusal>) -> Result<T, (bool, Kind, String)> {
    outcome.map_err(|fault| (fault.is_unfit(), fault.kind(), fault.sentence().to_string()))
}

/// The marked fault as [`fault_of`] gives it: the mark, the kind `Fault` and no sentence.
fn mark<T>() -> Result<T, (bool, Kind, String)> {
    Err((true, Kind::Fault, String::new()))
}

/// Under [`UNFIT_LIMIT`] on the case's thread, a judge that exits 0 with an image line and a record
/// one byte longer than the limit gives [`rerun`] the marked fault of the record's read: no
/// sentence, exactly one refused request, and an empty `target` behind it. A rerun that drops the
/// read's fault gives `missing` with the sentence that the judge fails, and one that words the
/// fault gives a sentence and no mark.
#[test]
fn a_record_whose_bytes_find_no_room_is_the_marked_fault_of_the_rerun() {
    let bench = Bench::new();
    let command = bench.launcher(&moving());
    sparse_record(&bench.fixture());
    let (outcome, refused) = limited(UNFIT_LIMIT, || {
        refusals(|| bench.rerun(&command, &environ()))
    });
    assert_eq!(fault_of(outcome), mark());
    assert_eq!(refused, 1, "refused requests");
    bench.emptied();
}

/// Under the same limit, a record whose bytes fit and whose parse asks for more gives [`rerun`] the
/// marked fault of the parse, behind one refused request and with an empty `target`. With no limit
/// the same bytes are admitted with their image, so the limit alone makes the fault: the admitted
/// padding holds as many zeros as the fixture's text, and the other members are the small record's.
#[test]
fn a_record_whose_parse_finds_no_room_is_the_marked_fault_of_the_rerun() {
    let record = padded_record();
    let bench = Bench::new();
    let command = bench.launcher(&moving());
    file(&bench.fixture(), record.as_bytes());
    let (outcome, refused) = limited(UNFIT_LIMIT, || {
        refusals(|| bench.rerun(&command, &environ()))
    });
    assert_eq!(fault_of(outcome), mark());
    assert_eq!(refused, 1, "refused requests");
    bench.emptied();
    file(&bench.fixture(), record.as_bytes());
    let admitted = bench.rerun(&command, &environ()).expect("the rerun ends");
    let admitted = members(&admitted);
    let written = members(member(admitted, "record"));
    let (open, shut) = (record.find('['), record.find(']'));
    let (open, shut) = (open.expect("an array opens"), shut.expect("it shuts"));
    let zeros: Vec<&str> = record[open + 1..shut].split(',').collect();
    assert!(
        zeros.iter().all(|zero| *zero == "0"),
        "the fixture's padding holds zeros alone"
    );
    let zero = Value::Integer(json::Integer::from(0_u64));
    let padding = items(member(written, "padding"));
    assert!(
        padding.len() == zeros.len() && padding.iter().all(|item| *item == zero),
        "the admitted padding holds {} members where the fixture holds {} zeros",
        padding.len(),
        zeros.len()
    );
    let small = json::parse_unique(&record_text("a seal")).expect("the small record is JSON");
    let small = members(&small);
    assert_eq!(written.len(), small.len() + 1, "the record's members");
    for (key, value) in small.iter() {
        assert_eq!(written.get(plain_text(key)), Some(value), "{key}");
    }
    let image = Value::String(Text::from(MOVED_IMAGE));
    assert_eq!(admitted.get("image_sha256"), Some(&image));
    bench.emptied();
}

/// Under the same limit three recorded rows read through [`rerun`] as recorded, with no request
/// refused: a judge that wrote no record, one whose record is no JSON, which the parse refuses
/// with a sentence, and one that wrote a small record, which is admitted. Both refusing rows are
/// of kind `Refused`: a rerun that returns every refusal of the record's read or parse gives them
/// no object.
#[test]
fn under_the_limit_a_judge_that_wrote_no_record_or_no_json_or_a_small_record_reads_as_recorded() {
    const FAILS: &str = "the game-day judge fails on the evidence directory ";
    let unwritten = named("exit 0 with no record");
    let unparsed = named("a record of no JSON");
    let small = named("exit 0 with a held record and its image line");
    let fails = |row: &Object| {
        let sentence = members(expected(row)).get("missing");
        sentence.is_some_and(|sentence| plain(sentence).starts_with(FAILS))
    };
    assert!(written(unwritten).is_none() && fails(unwritten));
    assert!(written(unparsed).as_deref() == Some(b"{".as_slice()) && fails(unparsed));
    assert!(members(expected(small)).get("record").is_some());
    for row in [unwritten, unparsed, small] {
        let bench = Bench::new();
        let command = bench.launcher(&stand_in(row));
        let (got, refused) = limited(UNFIT_LIMIT, || {
            refusals(|| bench.rerun(&command, &environ()))
        });
        let relative = row_evidence(row).expect("a row of an ended child names its evidence");
        let wanted = moved(expected(row), relative, &text_of(&bench.evidence));
        assert_eq!(got, Ok(wanted), "the row {}", name_of(row));
        assert_eq!(refused, 0, "the row {}: refused requests", name_of(row));
        bench.emptied();
    }
}

/// [`judged_record`] returns the marked fault for a record whose bytes find no room and for one
/// whose parse does, and [`ended`] returns it at exit 0 and at exit 1, each behind one refused
/// request. A wrapper that reads the mark as no record gives `Ok(None)` or `missing` in its place.
///
/// A fault of the reader that holds a sentence and no mark is no record to both: the process's
/// memory opens as a regular file whose read fails, `judged_record` gives `Ok(None)` for it and
/// `ended` gives `missing` at exit 0. A `parsed` that returns every refusal of kind `Fault` gives
/// both an error.
#[test]
fn judged_record_and_ended_return_the_marked_fault_of_a_record_that_finds_no_room() {
    let scratch = Scratch::new("readiness-rerun");
    let (unread, unparsed) = (scratch.0.join("sparse.json"), scratch.0.join("padded.json"));
    sparse_record(&unread);
    file(&unparsed, padded_record().as_bytes());
    let evidence = text_of(&scratch.0.join("evidence"));
    for (name, path) in [("the read", &unread), ("the parse", &unparsed)] {
        let (probed, refused) = limited(UNFIT_LIMIT, || refusals(|| judged_record(path)));
        assert_eq!(fault_of(probed), mark(), "{name}: the probe");
        assert_eq!(refused, 1, "{name}: the probe's refused requests");
        for code in [0, 1] {
            let (read, refused) = limited(UNFIT_LIMIT, || {
                refusals(|| ended(Some(code), b"", b"", path, &evidence))
            });
            assert_eq!(fault_of(read), mark(), "{name}: exit {code}");
            assert_eq!(refused, 1, "{name}: exit {code}: refused requests");
        }
    }
    let memory = Path::new("/proc/self/mem");
    let what = Text::from(RECORD_WHAT);
    let failed = read_file(memory, Form::Text, &what, Some(JUDGED_RECORD_LIMIT));
    let failed = failed.expect_err("the read of the process's memory fails");
    assert_eq!((failed.kind(), failed.is_unfit()), (Kind::Fault, false));
    assert_eq!(judged_record(memory), Ok(None));
    let read = ended(
        Some(0),
        b"",
        b"the last line\n",
        memory,
        &Text::from("evidence"),
    );
    let mut wanted = Object::new();
    wanted.insert(
        "missing",
        Value::String(Text::from(
            "the game-day judge fails on the evidence directory 'evidence': exit 0: the last line",
        )),
    );
    wanted.insert("image_sha256", Value::Null);
    assert_eq!(read, Ok(Value::Object(wanted)));
}

/// One byte more than [`UNFIT_LIMIT`]: a read of a stream of this length asks for more than the
/// limit in one request.
const FLOOD: usize = UNFIT_LIMIT + 1;

const IMAGE_LINE: &str =
    "printf 'sha256 abababababababababababababababababababababababababababababababab\\n'";
const LAST_LINE: &str = "printf 'the last line\\n' >&2";

/// The stand-in's line that writes [`FLOOD`] zeros to its standard output.
fn flood() -> String {
    format!("/usr/bin/head -c {FLOOD} /dev/zero")
}

/// `streaming` is a stand-in that runs `printed`, which writes its standard output, and `said`,
/// which writes its standard error, moves the file `<stand-in>.record` to the path of `--record=`
/// where the case made one, and exits `code`. The child writes each stream itself, so no byte of
/// one is a request of the case's thread.
fn streaming(printed: &str, said: &str, code: i32) -> String {
    format!(
        "for arg do\n  case $arg in --record=*) record=${{arg#--record=}} ;; esac\ndone\n\
         {printed}\n{said}\n\
         if [ -e \"$0.record\" ]; then mv -- \"$0.record\" \"$record\"; fi\nexit {code}\n"
    )
}

fn worded(sentence: String, image: Option<&str>) -> Value {
    let image = image.map_or(Value::Null, |image| Value::String(Text::from(image)));
    let mut wanted = Object::new();
    wanted.insert("missing", Value::String(Text::from(sentence)));
    wanted.insert("image_sha256", image);
    Value::Object(wanted)
}

/// `keeping` counts the closes of a rerun and keeps a second descriptor of each output file, the
/// third and the fourth file closed, which shares the file's offset: read behind the rerun's
/// return, the offset is where the rerun's last read of that file ended.
fn keeping<'a>(
    calls: &'a std::cell::Cell<usize>,
    kept: &'a std::cell::RefCell<Vec<File>>,
) -> impl Fn(File) -> io::Result<()> + 'a {
    move |file| {
        calls.set(calls.get() + 1);
        if calls.get() > 2 {
            let shared = file.try_clone().expect("the output file is shared");
            kept.borrow_mut().push(shared);
        }
        close(file)
    }
}

/// `kept_offsets` runs the stand-in `body` through `reran` and returns the result with the offsets
/// of standard output's file and of standard error's file behind the return.
fn kept_offsets(bench: &Bench, body: &str) -> (Result<Value, Refusal>, [Option<u64>; 2]) {
    let command = bench.launcher(body);
    let (evidence, environ) = (text_of(&bench.evidence), environ());
    let calls = std::cell::Cell::new(0);
    let kept = std::cell::RefCell::new(Vec::new());
    let close = keeping(&calls, &kept);
    let request = Request {
        close: &close,
        ..request(&bench.target, &command, &evidence, &environ)
    };
    let result = reran(&request, Ok(()));
    assert_eq!(calls.get(), 4, "the closes of the rerun");
    let kept = kept.borrow();
    (result, offsets(&kept[0], &kept[1]))
}

/// Under [`UNFIT_LIMIT`], a judge whose standard error holds one byte more than the limit gives
/// [`rerun`] the whole object where no sentence quotes that stream, with no request refused: beside
/// a HELD record that exit 0 admits, and beside a DISPROVEN record that exit 0 contradicts. A
/// rerun that reads the stream it does not use returns the marked fault of that read. Behind the
/// return of the admitting rerun the stream's offset stands at 0.
#[test]
fn an_error_stream_that_finds_no_room_and_is_not_used_leaves_the_rerun_s_object_whole() {
    let flood = format!("{} >&2", flood());
    let body = streaming(IMAGE_LINE, &flood, 0);
    let held = record_text("a seal");
    let disproven = held.replace("HELD", "DISPROVEN");
    let mut identity = Object::new();
    for (key, value) in [
        ("seal_sha256", "a seal"),
        ("run_status", "COMPLETED"),
        ("verdict", "HELD"),
    ] {
        identity.insert(key, Value::String(Text::from(value)));
    }
    let mut admitted = Object::new();
    admitted.insert(
        "record",
        json::parse_unique(&held).expect("the record is JSON"),
    );
    admitted.insert("identity", Value::Object(identity));
    admitted.insert("image_sha256", Value::String(Text::from(MOVED_IMAGE)));
    let contradicted = worded(
        "the game-day judge's exit 0 contradicts its record's verdict DISPROVEN".to_owned(),
        Some(MOVED_IMAGE),
    );
    for (record, wanted) in [(&held, Value::Object(admitted)), (&disproven, contradicted)] {
        let bench = Bench::new();
        crate::hit_gate::test_support::fitting(&bench.target, FLOOD);
        let command = bench.launcher(&body);
        file(&bench.fixture(), record.as_bytes());
        let (got, refused) = limited(UNFIT_LIMIT, || {
            refusals(|| bench.rerun(&command, &environ()))
        });
        assert_eq!(got, Ok(wanted));
        assert_eq!(refused, 0, "refused requests");
        bench.emptied();
    }
    let bench = Bench::new();
    file(&bench.fixture(), held.as_bytes());
    let (got, [_, said]) = kept_offsets(&bench, &body);
    assert!(got.is_ok_and(|got| members(&got).get("record").is_some()));
    assert_eq!(said, Some(0), "standard error's offset behind the return");
    bench.emptied();
}

/// [`rerun`] reads standard output to its 73rd byte and no further. Under [`UNFIT_LIMIT`] an
/// output one byte longer than the limit, at exit 0 with no record, gives the object of a judge
/// that failed with a null digest and no request refused, where a rerun that reads the output
/// whole returns the marked fault. The 73 bytes of a good image line and one more give no digest,
/// where a rerun that reads 72 bytes takes the line's; the 72 bytes alone give it. Behind the
/// return, the offset of standard output's file stands at 73 for both longer outputs and at 72 for
/// the line.
#[test]
fn standard_output_is_read_to_its_seventy_third_byte_alone() {
    let bench = Bench::new();
    crate::hit_gate::test_support::fitting(&bench.target, FLOOD);
    let command = bench.launcher(&streaming(&flood(), ":", 0));
    let (got, refused) = limited(UNFIT_LIMIT, || {
        refusals(|| bench.rerun(&command, &environ()))
    });
    assert_eq!(got, Ok(exit_zero(&text_of(&bench.evidence))));
    assert_eq!(refused, 0, "refused requests");
    bench.emptied();
    let longer = format!("{IMAGE_LINE}\nprintf x");
    for (printed, image, offset) in [
        (flood(), None, 73),
        (longer, None, 73),
        (IMAGE_LINE.to_owned(), Some(MOVED_IMAGE), 72),
    ] {
        let bench = Bench::new();
        let (got, [read, _]) = kept_offsets(&bench, &streaming(&printed, ":", 0));
        let sentence = format!(
            "the game-day judge fails on the evidence directory {}: exit 0: ",
            text_of(&bench.evidence).repr()
        );
        assert_eq!(got, Ok(worded(sentence, image)), "{printed}");
        assert_eq!(read, Some(offset), "{printed}: standard output's offset");
        bench.emptied();
    }
}

/// Where a sentence of the result quotes standard error, [`rerun`] reads that stream whole: at
/// exit 2, at another failing exit, and at exit 0 with no record. Under [`UNFIT_LIMIT`] a stream
/// one byte longer than the limit is the marked fault of that read behind exactly one refused
/// request, with an empty `target` behind it, where a rerun that drops the text or swallows its
/// fault gives an object. A short stream gives each sentence with its last line. No
/// bound on the bytes of a stream that is used is held here.
#[test]
fn an_error_stream_that_is_used_and_finds_no_room_is_the_marked_fault() {
    let flood = format!("{} >&2", flood());
    for code in [2, 3, 0] {
        let bench = Bench::new();
        crate::hit_gate::test_support::fitting(&bench.target, FLOOD);
        let command = bench.launcher(&streaming(":", &flood, code));
        let (outcome, refused) = limited(UNFIT_LIMIT, || {
            refusals(|| bench.rerun(&command, &environ()))
        });
        assert_eq!(fault_of(outcome), mark(), "exit {code}");
        assert_eq!(refused, 1, "exit {code}: refused requests");
        bench.emptied();
    }
    for (code, lead, tail) in [
        (2, "the game-day judge refuses the evidence directory ", ""),
        (
            3,
            "the game-day judge fails on the evidence directory ",
            "exit 3: ",
        ),
        (
            0,
            "the game-day judge fails on the evidence directory ",
            "exit 0: ",
        ),
    ] {
        let bench = Bench::new();
        let command = bench.launcher(&streaming(":", LAST_LINE, code));
        let got = bench.rerun(&command, &environ());
        let evidence = text_of(&bench.evidence).repr();
        let sentence = format!("{lead}{evidence}: {tail}the last line");
        assert_eq!(got, Ok(worded(sentence, None)), "exit {code}");
        bench.emptied();
    }
}

/// `failing_fourth` counts the closes of a rerun and keeps the name that the fourth file closed,
/// standard error's, reads under among this process's descriptors; behind that close it returns
/// `ENOSPC`.
fn failing_fourth<'a>(
    calls: &'a std::cell::Cell<usize>,
    named: &'a std::cell::RefCell<Option<PathBuf>>,
) -> impl Fn(File) -> io::Result<()> + 'a {
    move |file| {
        use std::os::fd::AsRawFd as _;
        calls.set(calls.get() + 1);
        if calls.get() < 4 {
            return close(file);
        }
        let link = format!("/proc/self/fd/{}", file.as_raw_fd());
        *named.borrow_mut() = Some(fs::read_link(link).expect("the descriptor's link is read"));
        close(file)?;
        Err(io::Error::from_raw_os_error(libc::ENOSPC))
    }
}

/// A fault of the conclusion goes ahead of a failed close, and a failed close replaces the object
/// of a conclusion that succeeded. The fourth close, of standard error's file, fails in every row.
/// Beside a record that exit 0 admits, the rerun returns the close's fault. At exit 2, and at
/// exit 0 with no record, where the result quotes standard error, under [`UNFIT_LIMIT`] with a
/// stream one byte longer than the limit, it returns the marked fault of the read behind one
/// refused request, where a rerun that takes the first failed close ahead of the conclusion's
/// fault returns the close's. In every row the rerun makes its four closes, and behind its return
/// no descriptor of this process holds standard error's file: the reader that the first row holds
/// across the fourth close is closed as well.
#[test]
fn a_conclusion_s_fault_goes_ahead_of_a_failed_close_and_every_descriptor_is_closed() {
    let flood = format!("{} >&2", flood());
    let unclosed = "an output file of the game-day judge cannot be closed: No space left on device";
    for (body, record, limit) in [
        (streaming(IMAGE_LINE, ":", 0), true, usize::MAX),
        (streaming(":", &flood, 2), false, UNFIT_LIMIT),
        (streaming(":", &flood, 0), false, UNFIT_LIMIT),
    ] {
        let bench = Bench::new();
        crate::hit_gate::test_support::fitting(&bench.target, FLOOD);
        let command = bench.launcher(&body);
        if record {
            file(&bench.fixture(), record_text("a seal").as_bytes());
        }
        let (evidence, environ) = (text_of(&bench.evidence), environ());
        let calls = std::cell::Cell::new(0);
        let named = std::cell::RefCell::new(None);
        let close = failing_fourth(&calls, &named);
        let request = Request {
            close: &close,
            ..request(&bench.target, &command, &evidence, &environ)
        };
        let (outcome, refused) = limited(limit, || refusals(|| reran(&request, Ok(()))));
        let fault = outcome.expect_err("the rerun ends in a fault");
        if record {
            assert_eq!(
                (fault.kind(), fault.is_unfit(), plain_text(fault.sentence())),
                (Kind::Fault, false, unclosed)
            );
            assert_eq!(refused, 0, "refused requests");
        } else {
            assert_eq!(fault_of::<()>(Err(fault)), mark());
            assert_eq!(refused, 1, "refused requests");
        }
        assert_eq!(calls.get(), 4, "the closes of the rerun");
        let named = named
            .take()
            .expect("the fourth close saw standard error's file");
        assert_eq!(held(&named), 0, "descriptors of standard error's file");
        bench.emptied();
    }
}
