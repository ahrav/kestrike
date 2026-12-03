//! Each case that names rows of `rerun_recorded.json` holds [`ended`] or [`rerun`] to the object each
//! row records, and checks each row beside its control, whose recorded object differs. The other cases
//! start a stand-in launcher through [`rerun`] where a child alone shows the rule, and check the
//! private steps by value.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::measurement_frame::edits_support::string;
use crate::measurement_frame::test_support::{items, members};
use crate::paths::tests::{Scratch, names_in};
use crate::process::SIGCHLD_NOCLDWAIT;
use crate::restart::{Start, role_needs_its_token, started_again};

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

const ROW_CASES: [&str; 10] = [
    "a_wrong_shaped_or_oversized_directory_is_the_judges_refusal_passed_on",
    "the_rerun_reads_the_tools_exit_its_last_line_and_its_image_line",
    "an_exit_127_gives_no_digest_whatever_standard_output_holds",
    "a_record_is_admitted_only_at_the_exit_its_verdict_gives",
    "a_refusal_that_names_an_entry_with_a_line_feed_is_passed_on_whole",
    "a_wait_that_finds_no_child_gives_no_record_and_no_digest",
    "each_sentence_of_an_ended_child_fires_alone_beside_its_control",
    "a_standard_error_off_utf_8_or_with_two_line_feeds_or_a_line_separator_reads_as_the_script_reads_it",
    "a_record_off_each_condition_of_judged_record_is_no_record",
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
    assert_eq!(judged_record(&path), Some(parsed));
}

#[test]
fn judged_record_reads_a_regular_file_of_utf_8_json_alone() {
    let scratch = Scratch::new("readiness-rerun");
    let record = record_text("a seal");
    let folded = scratch.0.join("folder");
    folder(&folded);
    assert_eq!(judged_record(&folded), None);
    assert_eq!(judged_record(&scratch.0.join("absent")), None);
    let wide = scratch.0.join("wide.json");
    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend(record.encode_utf16().flat_map(u16::to_le_bytes));
    put(&wide, &utf16);
    assert_eq!(judged_record(&wide), None);
    let marked = scratch.0.join("marked.json");
    put(&marked, &[b"\xef\xbb\xbf", record.as_bytes()].concat());
    let parsed = json::parse_unique(&record).expect("the record is JSON");
    assert_eq!(judged_record(&marked), Some(parsed));
    let surrogate = scratch.0.join("surrogate.json");
    let bytes = record_text("a seal S").into_bytes();
    let at = bytes.iter().position(|&byte| byte == b'S').expect("marked");
    put(
        &surrogate,
        &[&bytes[..at], b"\xed\xa0\x80", &bytes[at + 1..]].concat(),
    );
    assert_eq!(judged_record(&surrogate), None);
    let escaped = scratch.0.join("escaped.json");
    let record_escaped = record_text("a seal \\ud800");
    put(&escaped, record_escaped.as_bytes());
    let parsed = json::parse_unique(&record_escaped).expect("the record is JSON");
    assert_eq!(
        judged_record(&escaped),
        Some(parsed),
        "the escape is admitted"
    );
    for (levels, admitted) in [(json::MAX_DEPTH, true), (json::MAX_DEPTH + 1, false)] {
        let nested = scratch.0.join(format!("nested-{levels}.json"));
        let (open, shut) = ("[".repeat(levels - 1), "]".repeat(levels - 1));
        let record = record.replacen('{', &format!("{{\"deep\": {open}{shut}, "), 1);
        put(&nested, record.as_bytes());
        let wanted = admitted.then(|| json::parse_unique(&record).expect("the record is JSON"));
        assert_eq!(judged_record(&nested), wanted, "{levels} levels");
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
    let stood = PathBuf::from(fs::read_to_string(&made).expect("the stand-in names its directory"));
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
    let empty_target = rerun(
        &command,
        Path::new(""),
        Some(&text_of(&bench.evidence)),
        &Value::Null,
        &Value::Null,
        &environ(),
    )
    .expect_err("an empty target is refused");
    assert_eq!(empty_target.kind(), Kind::Fault);
    let sentence = "the directory '' is an empty path and holds no scratch directory";
    assert_eq!(empty_target.sentence(), &Text::from(sentence));
    let here = std::env::current_dir().expect("the working directory");
    let made = names_in(&here);
    assert!(
        !made.iter().any(|name| name.starts_with(SCRATCH_PREFIX)),
        "{made:?}"
    );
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
    let quoted = text_of(&bench.target).repr();
    let quote = quoted.chars().last().expect("the path is quoted");
    let unclosed = quoted.strip_suffix(quote).expect("the path is quoted");
    let opening = format!("the directory {unclosed}/readiness-rerun-");
    assert!(sentence.starts_with(&opening), "{sentence}");
    assert!(
        sentence.ends_with(&format!("{quote} cannot be made: Permission denied")),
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
    assert_eq!(dumped(path.clone(), &first).expect("written"), path);
    let refused = dumped(path.clone(), &Value::Null).expect_err("the name is taken");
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

#[test]
fn a_link_at_the_scratch_directorys_name_is_a_fault_and_stays() {
    let bench = Bench::new();
    let row = named("exit 0 with a held record and its image line");
    let writing = stand_in(row);
    let writing = writing.strip_suffix("exit 0\n").expect("the row exits 0");
    let body = format!(
        "{writing}d=${{record%/*}}\n/usr/bin/mv \"$d\" \"$0.moved\"\n\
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
        "for arg do\n  case $arg in --record=*) d=${{arg#--record=}}; d=${{d%/*}} ;; esac\ndone\n\
         mkdir -m 700 \"$d/locked\"\n: > \"$d/locked/entry\"\n{chmod}printf '%s' \"$d\" > \"$0.made\"\nexit 0\n"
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

fn sleeping() -> Child {
    Command::new("/usr/bin/sleep")
        .arg("60")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("sleep starts")
}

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
    let mut child = sleeping();
    let Err(stopped) = reaped(&mut child, Waited::Stopped(libc::SIGSTOP), &out, &err) else {
        panic!("a stopped child is a fault");
    };
    assert_eq!(stopped.kind(), Kind::Fault);
    let sentence = format!(
        "the game-day judge stopped on signal {} and has not ended",
        libc::SIGSTOP
    );
    assert_eq!(stopped.sentence(), &Text::from(sentence));
    let offsets = [(&out).stream_position(), (&err).stream_position()];
    assert_eq!(
        offsets.map(Result::ok),
        [Some(72), Some(14)],
        "an output was read"
    );
    assert!(
        matches!(child.try_wait(), Ok(None)),
        "the stopped arm reaped the child"
    );
    let wait_failed = Waited::Failed(io::Error::from_raw_os_error(libc::EINVAL));
    let Err(fault) = reaped(&mut child, wait_failed, &out, &err) else {
        panic!("a failed wait is a fault");
    };
    assert_eq!(fault.kind(), Kind::Fault);
    let sentence = "the wait for the game-day judge failed: Invalid argument";
    assert_eq!(fault.sentence(), &Text::from(sentence));
    let record = PathBuf::from(format!("/proc/{}", child.id()));
    assert!(!stands(&record), "the killed child is reaped");
    let status = child.try_wait().expect("the status is held");
    assert_eq!(
        status.and_then(|status| status.signal()),
        Some(libc::SIGKILL)
    );
    let mut ended_child = sleeping();
    ended_child.kill().expect("killed");
    let status = waited(ended_child.wait());
    let Ok(Ran::Ended { code, image, said }) = reaped(&mut ended_child, status, &out, &err) else {
        panic!("an ended child's outputs are read");
    };
    assert_eq!(code, -libc::SIGKILL);
    assert_eq!(image.as_deref(), Some("ab".repeat(32).as_str()));
    assert_eq!(said, b"the last line\n");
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
    let control = git::command(&full_env, &command[0])
        .args(&command[1..])
        .stdin(Stdio::null())
        .output()
        .expect("the control starts");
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
    let control = git::command(&full_env, &command[0])
        .args(&command[1..])
        .arg(joined("--evidence=", bench.evidence.as_os_str()))
        .stdin(Stdio::null())
        .output()
        .expect("the control starts");
    assert_eq!(control.status.code(), Some(2));
    let said = String::from_utf8(control.stderr).expect("the trace is UTF-8");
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
     /usr/bin/readlink -z /proc/$$/fd/1 /proc/$$/fd/2 > \"$seen/outputs\"\n\
     for n in 1 2; do\n  if /usr/bin/ln -L /proc/$$/fd/$n \"$seen/linked-$n\" 2>/dev/null\n  \
     then echo linked >> \"$seen/links\"; else echo refused >> \"$seen/links\"; fi\ndone\n\
     cp \"$catalog\" \"$seen/catalog.json\"\ncp \"$profiles\" \"$seen/profiles.json\"\nexit 2\n";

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

fn role_ran(mut role: Command, started: &str) -> String {
    let start = Start::of(&mut role, started);
    let ran = role.output().expect("the role starts");
    let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
    let said = printed.clone() + &String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success() && said.contains("1 passed"), "{said}");
    start.expect_taken();
    printed
}

/// `role_reported` starts the test executable's case `case` behind the words of `prefix`, with the
/// directory `top` in the variable `variable`, and returns the JSON value the role reports.
fn role_reported(prefix: &[&str], case: &str, variable: &str, started: &str, top: &Path) -> Value {
    let (program, words) = prefix.split_first().expect("the prefix names a program");
    let mut role = Command::new(program);
    role.args(words)
        .arg(std::env::current_exe().expect("the test executable"))
        .args(["--exact", &case_id(case), "--test-threads=1"])
        .args(["--nocapture", "-q"])
        .env(variable, top)
        .stdin(Stdio::null());
    let printed = role_ran(role, started);
    reported(&printed)
}

fn reported(printed: &str) -> Value {
    let line = printed
        .lines()
        .find_map(|line| line.strip_prefix(REPORTED))
        .unwrap_or_else(|| panic!("the role reports its rerun: {printed}"));
    json::parse_unique(line).expect("the report is JSON")
}

#[test]
fn the_rerun_names_its_files_in_a_directory_it_makes_and_removes() {
    let scratch = Scratch::new("readiness-rerun");
    files_input(&scratch.0);
    let mut role = Command::new(std::env::current_exe().expect("the test executable"));
    role.args(["--exact", &case_id("files_role"), "--test-threads=1", "-q"])
        .env(FILES_ROLE, &scratch.0)
        .current_dir(scratch.0.join("seen"))
        .stdin(Stdio::piped());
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
    for output in linked {
        assert!(output.starts_with(&outputs), "{output:?}");
    }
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
    let own = fs::read_to_string(scratch.0.join("own-input")).expect("the role wrote it");
    assert!(
        own.starts_with("pipe:["),
        "the role's own input is a pipe: {own}"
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
        ": "
    );
    assert_eq!(result, json::line(&with_image(sentence, Value::Null)));
    assert!(result.contains(r"/evidence\\n\\udcff'"), "{result}");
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
    let left = names_in(&target)
        .into_iter()
        .map(|name| Value::String(Text::from(name)))
        .collect();
    let mask = crate::plants::umask().expect("the umask reads");
    let mask = Value::Integer(json::Integer::from(u64::from(mask)));
    let report = Value::Array(vec![result, Value::Array(left), mask]);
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
    let left = names_in(&target)
        .into_iter()
        .map(|name| Value::String(Text::from(name)))
        .collect();
    report.insert("left", Value::Array(left));
    println!("{REPORTED}{}", json::line(&Value::Object(report)));
}

fn lost_ran(disposition: &str) -> (Value, Text) {
    let scratch = Scratch::new("readiness-rerun");
    lost_input(&scratch.0);
    let prefix = ["/usr/bin/env", disposition];
    let reported = role_reported(&prefix, "lost_role", LOST_ROLE, LOST_STARTED, &scratch.0);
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
    for (disposition, ignored) in [
        ("--ignore-signal=CHLD", true),
        ("--default-signal=CHLD", false),
    ] {
        let (report, absent) = lost_ran(disposition);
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
        &fsize_input,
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

fn holds_raw(environ: &[u8]) -> bool {
    environ
        .split(|&byte| byte == 0)
        .any(|entry| entry == raw_entry())
}

#[test]
fn raw_role() {
    if started_again(RAW_STARTED).is_none() {
        return;
    }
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
    let mut report = Object::new();
    let held = fs::read("/proc/self/environ").expect("the role reads its own variables");
    report.insert("held", Value::Bool(holds_raw(&held)));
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
        let child = fs::read(&seen).map_or(Value::Null, |raw| Value::Bool(holds_raw(&raw)));
        let _ = fs::remove_file(&seen);
        report.insert(key, Value::Array(vec![result, child]));
    }
    println!("{REPORTED}{}", json::line(&Value::Object(report)));
}

#[test]
fn the_reruns_child_takes_its_variables_from_the_environment_it_is_given() {
    let scratch = Scratch::new("readiness-rerun");
    raw_input(&scratch.0);
    let mut role = Command::new(std::env::current_exe().expect("the test executable"));
    role.args(["--exact", &case_id("raw_role"), "--test-threads=1"])
        .args(["--nocapture", "-q"])
        .env(RAW_ROLE, &scratch.0)
        .env("", RAW_VALUE)
        .stdin(Stdio::null());
    let report = reported(&role_ran(role, RAW_STARTED));
    let report = members(&report);
    assert_eq!(member(report, "held"), &Value::Bool(true));
    assert_eq!(member(report, "parsed"), &Value::Bool(false));
    let ran = exit_zero(&text_of(&scratch.0.join("evidence")));
    let own = Value::Array(vec![ran.clone(), Value::Bool(false)]);
    assert_eq!(member(report, "own"), &own);
    let named_too = Value::Array(vec![ran, Value::Bool(true)]);
    assert_eq!(member(report, "named"), &named_too);
}

const FSIZE_ROLE: &str = "KESTRIKE_TOOLS_READINESS_RERUN_FSIZE_ROLE";
const FSIZE_STARTED: &str = "KESTRIKE_TOOLS_READINESS_RERUN_FSIZE_STARTED";

fn fsize_input(top: &Path) {
    folder(&top.join("evidence"));
    put(
        &top.join("stand-in.sh"),
        format!("{STARTING}exit 0\n").as_bytes(),
    );
}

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
        )
        .unwrap_or_else(|refusal| {
            let mut fault = Object::new();
            fault.insert("fault", Value::String(refusal.sentence().clone()));
            Value::Object(fault)
        });
        let started = stands(&marker);
        let _ = fs::remove_file(&marker);
        let left = names_in(&target)
            .into_iter()
            .map(|name| Value::String(Text::from(name)))
            .collect();
        report.insert(
            key,
            Value::Array(vec![result, Value::Bool(started), Value::Array(left)]),
        );
    }
    println!("{REPORTED}{}", json::line(&Value::Object(report)));
}

#[test]
fn a_scratch_file_past_the_file_size_limit_is_a_fault_ahead_of_the_child() {
    let scratch = Scratch::new("readiness-rerun");
    fsize_input(&scratch.0);
    let prefix = [
        "/usr/bin/env",
        "--default-signal=XFSZ",
        SH,
        "-c",
        "ulimit -f 1; exec \"$@\"",
        "sh",
    ];
    let report = role_reported(&prefix, "fsize_role", FSIZE_ROLE, FSIZE_STARTED, &scratch.0);
    let report = members(&report);
    assert_eq!(member(report, "limited"), &Value::Bool(true));
    let opening = format!(
        "the file {}/readiness-rerun-",
        text_of(&scratch.0.join("target"))
            .repr()
            .trim_end_matches('\'')
    );
    for name in ["catalog", "profiles"] {
        let entry = items(member(report, name));
        let sentence = plain(member(members(&entry[0]), "fault"));
        assert!(sentence.starts_with(&opening), "{sentence}");
        let closing = format!("/{name}.json' cannot be written: File too large");
        assert!(sentence.ends_with(&closing), "{sentence}");
        assert_eq!(
            entry[1..],
            [Value::Bool(false), Value::Array(Vec::new())],
            "{name}"
        );
    }
    let ran = exit_zero(&text_of(&scratch.0.join("evidence")));
    let fitting = Value::Array(vec![ran, Value::Bool(true), Value::Array(Vec::new())]);
    assert_eq!(member(report, "fits"), &fitting);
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

#[test]
fn a_scratch_file_holds_a_value_nested_to_the_readers_depth() {
    let scratch = Scratch::new("readiness-rerun");
    for levels in [1, json::MAX_DEPTH] {
        let mut nested = Value::Array(Vec::new());
        for _ in 1..levels {
            nested = Value::Array(vec![nested]);
        }
        let path = scratch.0.join(format!("nested-{levels}.json"));
        assert_eq!(dumped(path.clone(), &nested).expect("written"), path);
        let wanted = format!("{}{}", "[".repeat(levels), "]".repeat(levels));
        assert_eq!(
            fs::read(&path).expect("reads"),
            wanted.into_bytes(),
            "{levels} levels"
        );
    }
}
