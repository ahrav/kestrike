//! The target check on the rows of `rows.json` over the fake plane, and the mappings file's bound.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::fis_controller::{
    Deadlines, Failure, MAPPINGS_BYTES, Operator, Target, Targets, Template, Verdict,
    check_operator, check_targets, least_latency, mapped_volume, words,
};
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};
use kestrike_tools::json::{Object, Text, Value};
use kestrike_tools::python::equal;

use crate::fis_support::calls::Reply;
use crate::fis_support::clock::Clock;
use crate::fis_support::plane::Plane;
use crate::fis_support::rows::{RAISES, SECOND_READER, changed, is, patch, rows, text};
use crate::fis_support::takeover::takeover_free;
use crate::fis_support::{Scratch, VOLUME, delivered, member, operator, profiles, tree, value};

const START: f64 = 100.0;

fn request(operator: &Operator) -> Vec<OsString> {
    let mut words: Vec<OsString> = ["ec2", "describe-volumes", "--volume-ids"]
        .map(OsString::from)
        .into();
    let shown = |text: &kestrike_tools::json::Text| OsString::from(text.to_str().expect("UTF-8"));
    words.extend(operator.volumes().iter().map(shown));
    words.extend([OsString::from("--region"), shown(operator.region())]);
    words.extend(["--output", "json"].map(OsString::from));
    words
}

struct Answer {
    got: Value,
    least: Value,
    lines: Vec<String>,
}

fn answer(row: &Object) -> Answer {
    let scratch = Scratch::new("targets");
    let contract = changed(&operator("2"), row, "operator");
    let operator = check_operator(&contract).expect("the row's contract is admitted");
    let file = changed(&profiles(), row, "profiles");
    let name = row.get("profile").map_or("fis-read-latency", text);
    let profile = member(&file, &["profiles", name]);
    let path = scratch.path().join("mappings");
    let mappings = match row.get("mappings").map(text) {
        Some("<unset>") => None,
        Some("<absent>") => Some(path.as_os_str()),
        written => {
            let default =
                format!("format=4\nnvme.volume={VOLUME}\nnvme.kind=ebs\nnvme.pci=1d0f:8061\n");
            scratch.file("mappings", written.unwrap_or(&default).as_bytes());
            Some(path.as_os_str())
        }
    };
    let described = row.get("described").expect("the row holds a reply");
    let (reply, takes) = if is(Some(described), "<none>") {
        (None, Duration::ZERO)
    } else if is(Some(described), "<slow>") {
        (Some(value("{}")), Duration::from_secs(1))
    } else {
        (Some(described.clone()), Duration::ZERO)
    };
    let deadline = match row.get("deadline").map(text) {
        None | Some("none") => None,
        Some("live") => Some(START + 60.0),
        Some("spent") => Some(START - 1.0),
        Some("expiring") => Some(START + 0.05),
        other => panic!("no deadline {other:?}"),
    };
    let scripted = Reply {
        request: request(&operator),
        value: reply,
        takes,
        teardown: Duration::ZERO,
    };
    let mut plane = Plane::new(Clock::at(START), vec![scripted]);
    let deadlines = Deadlines::new(0.05, 10.0).expect("the seconds are admitted");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let targets = Targets::new(&operator, &file, profile);
    let default = least_latency(&profiles()).expect("the checked-in file holds the default");
    let mut least = row.get("least").cloned().unwrap_or(default);
    let checked = check_targets(
        &mut plane,
        &deadlines,
        &mut record,
        &targets,
        mappings,
        deadline,
        &mut least,
    );
    let shown = Text::from_os(scratch.path().join("mappings").as_os_str()).repr();
    let (kind, verdict, sentence) = match &checked {
        Ok(Target::Eligible) => ("eligible", "HELD", Value::Null),
        Ok(Target::Cut) => ("cut", "HELD", Value::Null),
        Ok(Target::Refused(verdict, sentence)) => {
            let sentence = sentence
                .to_str()
                .expect("UTF-8")
                .replace(&shown, "'<mappings>'");
            ("refused", verdict.as_str(), Value::String(sentence.into()))
        }
        Err(Failure::Unreadable(_)) => (RAISES, "HELD", Value::Null),
        Err(other) => panic!("the check ends with {other}"),
    };
    let calls: Vec<Value> = plane
        .calls
        .log
        .iter()
        .map(|call| {
            let (words, tail) = call.words.split_at(call.words.len() - 4);
            assert_eq!(tail[0], "--region");
            assert_eq!(&tail[2..], ["--output", "json"]);
            Value::Array(
                words
                    .iter()
                    .map(|word| Value::String(word.to_string_lossy().as_ref().into()))
                    .collect(),
            )
        })
        .collect();
    let lines = plane
        .calls
        .log
        .iter()
        .map(|call| {
            let shown: Vec<_> = call.words[..2]
                .iter()
                .map(|w| w.to_string_lossy())
                .collect();
            shown.join(" ")
        })
        .collect();
    let mut got = Object::new();
    got.insert("answer", Value::String(kind.into()));
    got.insert("verdict", Value::String(verdict.into()));
    got.insert("sentence", sentence);
    got.insert("calls", Value::Array(calls));
    Answer {
        got: Value::Object(got),
        least,
        lines,
    }
}

fn held(case: &str) -> Vec<(usize, Value, Vec<String>)> {
    rows("validate", case)
        .into_iter()
        .map(|(at, row)| {
            let Answer { got, least, lines } = answer(&row);
            let Some(Value::Object(want)) = row.get("want") else {
                panic!("row {at} holds its value");
            };
            let mut want = want.clone();
            assert_eq!(
                want.remove("least"),
                Some(least),
                "row {at}: the least latency"
            );
            let want = Value::Object(want);
            assert!(equal(&got, &want), "row {at}: {got:?} is not {want:?}");
            assert!(
                lines.iter().all(|line| !line.starts_with("fis ")),
                "row {at}: the check itself makes no FIS call: {lines:?}"
            );
            (at, got, lines)
        })
        .collect()
}

fn refusals(case: &str, verdict: &str) {
    let held = held(case);
    let mut eligible = 0;
    for (at, got, lines) in &held {
        let answer = text(member(got, &["answer"]));
        if answer == "eligible" {
            eligible += 1;
            assert_eq!(*lines, ["ec2 describe-volumes"], "row {at}");
        } else {
            assert_eq!(answer, "refused", "row {at}");
            assert_eq!(text(member(got, &["verdict"])), verdict, "row {at}");
        }
        assert!(takeover_free(lines.iter().map(String::as_str)), "row {at}");
    }
    assert_eq!(eligible, 1, "one row of {case} holds the eligible target");
    assert!(held.len() > 1, "{case} holds refusals");
}

#[test]
fn a_target_the_contract_refuses_is_invalid_before_any_injection() {
    refusals("refuses", "INVALID");
}

#[test]
fn a_standard_volume_runs_the_latency_profiles() {
    for (at, got, lines) in held("standard") {
        assert_eq!(text(member(&got, &["answer"])), "eligible", "row {at}");
        assert_eq!(lines, ["ec2 describe-volumes"], "row {at}");
    }
}

#[test]
fn a_multi_attach_profile_refuses_any_other_volume_before_any_injection() {
    refusals("multi", "INVALID");
}

#[test]
fn a_described_or_reported_volume_must_be_the_target() {
    for (at, got, lines) in held("described") {
        let sentence = text(member(&got, &["sentence"]));
        assert!(
            sentence.starts_with("a target volume was not described: the reply names ["),
            "row {at}: {sentence}"
        );
        assert_eq!(text(member(&got, &["verdict"])), "INVALID", "row {at}");
        assert_eq!(lines, ["ec2 describe-volumes"], "row {at}");
    }
}

#[test]
fn a_target_check_under_an_unimplemented_attachment_mode_is_invalid() {
    for (at, got, _) in held("mode") {
        assert_eq!(
            text(member(&got, &["sentence"])),
            format!(
                "{VOLUME} is checked under the attachment mode 'shared', which no target check implements"
            ),
            "row {at}"
        );
        assert_eq!(text(member(&got, &["verdict"])), "INVALID", "row {at}");
    }
}

#[test]
fn the_target_check_gives_one_answer_whatever_the_episode_has_done() {
    let held = held("one-answer");
    for pair in held.chunks(2) {
        let [(first, open, _), (second, windowed, _)] = pair else {
            panic!("each description stands in two rows");
        };
        assert!(
            equal(open, windowed),
            "rows {first} and {second} give one answer with and without a window's deadline"
        );
    }
    let answers = |kind: &str| {
        held.iter()
            .filter(|(_, got, _)| text(member(got, &["answer"])) == kind)
            .count()
    };
    assert_eq!(answers("eligible"), 6, "the eligible rows of both modes");
    assert_eq!(answers("refused"), held.len() - 6);
}

#[test]
fn the_takeover_check_fails_on_a_call_outside_fis_that_describes_nothing() {
    assert!(takeover_free([]));
    assert!(takeover_free([
        "fis create-experiment-template",
        "ec2 describe-volumes",
        "ec2 describe-volume-status"
    ]));
    assert!(!takeover_free([
        "ec2 describe-volumes",
        "ec2 detach-volume"
    ]));
    assert!(!takeover_free(["ec2 attach-volume"]));
    assert!(!takeover_free([
        "fis-other stop",
        "sts get-caller-identity"
    ]));
}

#[test]
fn the_target_check_reads_the_members_no_earlier_check_holds() {
    let held = held("checks");
    let answers = |kind: &str| {
        held.iter()
            .filter(|(_, got, _)| text(member(got, &["answer"])) == kind)
            .count()
    };
    assert_eq!(
        answers("cut"),
        2,
        "a spent deadline and one that passes in the call"
    );
    assert!(answers(RAISES) > 0 && answers("eligible") > 0 && answers("refused") > 0);
}

#[test]
fn the_kind_and_pair_the_mappings_record_decide_whether_the_volume_is_a_target() {
    let held = held("record");
    let mut eligible = 0;
    for (at, got, lines) in &held {
        if text(member(got, &["answer"])) == "eligible" {
            eligible += 1;
            assert_eq!(*lines, ["ec2 describe-volumes"], "row {at}");
            continue;
        }
        assert_eq!(text(member(got, &["verdict"])), "INVALID", "row {at}");
        let sentence = text(member(got, &["sentence"]));
        assert!(
            sentence.starts_with("the mappings record kind [")
                && sentence.ends_with("], which is no EBS volume"),
            "row {at}: {sentence}"
        );
        assert!(lines.is_empty(), "row {at}: nothing was described");
    }
    assert_eq!(eligible, 6, "row count of eligible records");
    assert_eq!(held.len() - eligible, 14, "row count of refused records");
    let scratch = Scratch::new("record");
    for (at, row) in rows("validate", "record") {
        let mappings = text(row.get("mappings").expect("the row holds its mappings"));
        let path = scratch.file(&format!("mappings-{at}"), mappings.as_bytes());
        let want = row.get("want").expect("the row holds its value");
        let expected = match text(member(want, &["answer"])) {
            "eligible" => Ok(VOLUME.to_owned()),
            _ => Err(text(member(want, &["sentence"])).to_owned()),
        };
        assert_eq!(mapped(&path), expected, "row {at}: the reader's own answer");
    }
}

#[test]
fn the_second_reader_of_the_record_rows_defines_its_case() {
    let second = fs::read_to_string(tree().join(SECOND_READER)).expect("the second reader reads");
    let lines: Vec<&str> = second.lines().map(str::trim_start).collect();
    for name in [
        "def record_rows():",
        r#"return [row for row in rows if (row["fn"], row["case"]) == ("validate", "record")]"#,
        "def test_the_kind_and_pair_the_mappings_record_decide_whether_the_volume_is_a_target(self):",
    ] {
        assert!(
            lines.contains(&name),
            "{SECOND_READER} holds the line {name}"
        );
    }
}

fn mapped(path: &Path) -> Result<String, String> {
    mapped_volume(Some(path.as_os_str()))
        .map(|volume| volume.to_str().expect("UTF-8").to_owned())
        .map_err(|rejected| rejected.sentence().to_str().expect("UTF-8").to_owned())
}

#[test]
fn the_mappings_file_is_a_regular_file_within_the_binder_s_byte_bound() {
    assert_eq!(MAPPINGS_BYTES, 3_276_766);
    let scratch = Scratch::new("mappings");
    let path = scratch.path().join("mappings");
    let line = format!("nvme.volume={VOLUME}\nnvme.kind=ebs\nnvme.pci=1d0f:8061\n").into_bytes();
    let filled = |comment: usize| [vec![b'#'; comment], b"\n".to_vec(), line.clone()].concat();
    let exact = filled(MAPPINGS_BYTES - line.len() - 1);
    assert_eq!(exact.len(), MAPPINGS_BYTES);
    fs::write(&path, exact).expect("the file is written");
    assert_eq!(mapped(&path), Ok(VOLUME.to_owned()));
    for longer in [
        filled(MAPPINGS_BYTES - line.len()),
        "\u{e9}".repeat(1_638_384).into_bytes(),
    ] {
        assert!(longer.len() > MAPPINGS_BYTES);
        fs::write(&path, longer).expect("the file is written");
        assert_eq!(
            mapped(&path),
            Err("the mappings file is larger than 3276766 bytes".to_owned())
        );
    }
    fs::write(&path, [b"\xff=1\n", &line[..]].concat()).expect("the file is written");
    assert_eq!(
        mapped(&path),
        Ok(VOLUME.to_owned()),
        "a byte that is no UTF-8"
    );
    assert_eq!(
        mapped_volume(None).map_err(|rejected| rejected.sentence().clone()),
        Err("KESTRIKE_MAPPINGS names no mappings file".into())
    );
    assert_eq!(
        mapped_volume(Some(OsStr::new(""))).map_err(|rejected| rejected.sentence().clone()),
        Err("KESTRIKE_MAPPINGS names no mappings file".into())
    );
    for fifo in [true, false] {
        fs::remove_file(&path).expect("the file is removed");
        if fifo {
            let made = Command::new("/usr/bin/mkfifo")
                .args(["-m", "600"])
                .arg(&path)
                .stdin(Stdio::null())
                .output()
                .expect("/usr/bin/mkfifo starts");
            assert!(made.status.success(), "{made:?}");
        } else {
            fs::write(&path, &line).expect("the file is written");
        }
        let contract = operator("2");
        let operator = check_operator(&contract).expect("the contract is admitted");
        let file = profiles();
        let profile = member(&file, &["profiles", "fis-read-latency"]);
        let described = value(&format!(
            r#"{{"Volumes": [{{"VolumeId": "{VOLUME}", "VolumeType": "gp3",
                "Tags": [{{"Key": "disposable", "Value": "true"}}],
                "Attachments": [{{"InstanceId": "i-1", "State": "attached"}}]}}]}}"#
        ));
        let scripted = Reply {
            request: request(&operator),
            value: Some(described),
            takes: Duration::ZERO,
            teardown: Duration::ZERO,
        };
        let mut plane = Plane::new(Clock::at(START), vec![scripted]);
        let deadlines = Deadlines::new(0.05, 10.0).expect("the seconds are admitted");
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut least = least_latency(&file).expect("the file holds the default");
        let checked = check_targets(
            &mut plane,
            &deadlines,
            &mut record,
            &Targets::new(&operator, &file, profile),
            Some(path.as_os_str()),
            None,
            &mut least,
        )
        .expect("the check ends");
        if fifo {
            let Target::Refused(Verdict::Invalid, sentence) = &checked else {
                panic!("{checked:?} is the refusal");
            };
            let sentence = sentence.to_str().expect("the sentence is UTF-8");
            let shown = path.to_str().expect("the scratch path is UTF-8");
            let double = shown.contains('\'') && !shown.contains('"');
            let quote = if double { '"' } else { '\'' };
            let mut quoted = String::from(quote);
            for character in shown.chars() {
                if character == '\\' || character == quote {
                    quoted.push('\\');
                }
                quoted.push(character);
            }
            quoted.push(quote);
            assert_eq!(
                sentence,
                format!(
                    "the mappings file cannot be read: [Errno 22] not a regular file: {quoted}"
                )
            );
            if crate::fis_support::window::role().as_deref() == Some("quoted") {
                let parent = scratch.path().parent().and_then(Path::file_name);
                assert_eq!(parent, Some(OsStr::new("it's a \\ \"dir")));
                let name = scratch.path().file_name().and_then(OsStr::to_str);
                let name = name.expect("the scratch directory's name is text");
                assert!(
                    sentence.ends_with(&format!("/it\\'s a \\\\ \"dir/{name}/mappings'")),
                    "{sentence}"
                );
            }
            assert!(
                plane.calls.log.is_empty(),
                "nothing was described or injected"
            );
        } else {
            assert_eq!(checked, Target::Eligible);
            assert_eq!(
                plane.calls.log.len(),
                1,
                "the regular file's volume is described"
            );
        }
    }
}

const ELIGIBLE: &str = r#"{"Volumes": [{"VolumeId": "vol-0123456789abcdef0", "VolumeType": "gp3",
    "Tags": [{"Key": "disposable", "Value": "true"}],
    "Attachments": [{"InstanceId": "i-1", "State": "attached"}]}]}"#;

struct Checked {
    answer: Result<Target, Failure>,
    least: Value,
    calls: usize,
}

fn check(
    contract: &Value,
    file: &Value,
    name: &str,
    described: Option<&str>,
    run: Option<f64>,
    deadline: Option<f64>,
) -> Checked {
    let scratch = Scratch::new("targets-check");
    let mappings = scratch.file(
        "mappings",
        format!("format=4\nnvme.volume={VOLUME}\nnvme.kind=ebs\nnvme.pci=1d0f:8061\n").as_bytes(),
    );
    let operator = check_operator(contract).expect("the contract is admitted");
    let profile = member(file, &["profiles", name]);
    let scripted = described.map(|described| Reply {
        request: request(&operator),
        value: Some(value(described)),
        takes: Duration::ZERO,
        teardown: Duration::ZERO,
    });
    let mut plane = Plane::new(Clock::at(START), scripted.into_iter().collect());
    let mut deadlines = Deadlines::new(0.05, 10.0).expect("the seconds are admitted");
    deadlines.set_run(run);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut least = least_latency(&profiles()).expect("the checked-in file holds the default");
    let answer = check_targets(
        &mut plane,
        &deadlines,
        &mut record,
        &Targets::new(&operator, file, profile),
        Some(mappings.as_os_str()),
        deadline,
        &mut least,
    );
    Checked {
        answer,
        least,
        calls: plane.calls.log.len(),
    }
}

fn set(document: &Value, path: &[&str], new: Option<Value>) -> Value {
    let mut out = document.clone();
    patch(&mut out, path, new);
    out
}

fn could_not_describe() -> Result<Target, Failure> {
    Ok(Target::Refused(
        Verdict::Inconclusive,
        Text::from("the volumes could not be described"),
    ))
}

#[test]
fn a_spent_run_deadline_makes_no_describe_and_a_live_one_makes_it() {
    let (contract, file) = (operator("2"), profiles());
    let name = "fis-read-latency";
    let spent = check(
        &contract,
        &file,
        name,
        Some(ELIGIBLE),
        Some(START - 1.0),
        None,
    );
    assert_eq!(spent.answer, could_not_describe());
    assert_eq!(
        spent.calls, 0,
        "a spent run deadline leaves no time for a call"
    );
    let live = check(
        &contract,
        &file,
        name,
        Some(ELIGIBLE),
        Some(START + 60.0),
        None,
    );
    assert_eq!(live.answer, Ok(Target::Eligible));
    assert_eq!(live.calls, 1, "a live run deadline lets the describe start");
    let phase = check(
        &contract,
        &file,
        name,
        Some(ELIGIBLE),
        None,
        Some(START - 1.0),
    );
    assert_eq!(phase.answer, Ok(Target::Cut));
    assert_eq!(phase.calls, 0);
}

fn with_point(prefix: &str, point: u32) -> Text {
    let mut text = Text::from(prefix);
    text.push_code_point(point).expect("a code point");
    text
}

#[test]
fn a_region_no_argument_can_carry_makes_no_describe() {
    let file = profiles();
    let name = "fis-read-latency";
    for (point, calls) in [(0xd800, 0), (0, 0), (u32::from(b'1'), 1)] {
        let region = Value::String(with_point("us-east-", point));
        let contract = set(&operator("2"), &["region"], Some(region));
        let described = (calls == 1).then_some(ELIGIBLE);
        let open = check(&contract, &file, name, described, None, None);
        let shut = check(&contract, &file, name, None, None, Some(START - 1.0));
        assert_eq!(shut.answer, Ok(Target::Cut), "{point:#x}");
        assert_eq!(shut.calls, 0, "{point:#x}");
        let answer = if calls == 1 {
            Ok(Target::Eligible)
        } else {
            could_not_describe()
        };
        assert_eq!(open.answer, answer, "{point:#x}");
        assert_eq!(open.calls, calls, "{point:#x}");
        let admitted = check_operator(&contract).expect("the contract is admitted");
        let word = Text::from("ec2");
        assert_eq!(
            words(&[&word], &admitted).is_some(),
            calls == 1,
            "{point:#x}"
        );
    }
    let contract = operator("2");
    let admitted = check_operator(&contract).expect("the contract is admitted");
    assert_eq!(words(&[&with_point("x", 0xd800)], &admitted), None);
    assert_eq!(words(&[&with_point("x", 0)], &admitted), None);
    let escaped = words(&[&with_point("x", 0xdc80)], &admitted).expect("the word is an argument");
    assert_eq!(
        std::os::unix::ffi::OsStrExt::as_bytes(escaped[0].as_os_str()),
        b"x\x80"
    );
}

/// Under calls of 3,000,000 s, past the range of a call's timeout, a region that holds a lone
/// surrogate or U+0000 reads as a describe with no reply and no seam call, and a plain region's
/// describe is refused at its limit.
#[test]
fn a_region_no_argument_can_carry_is_no_reply_where_a_plain_region_s_limit_is_refused() {
    let wide = Deadlines::new(0.05, 3_000_000.0).expect("the seconds are admitted");
    for (point, refused) in [(0, false), (0xd800, false), (u32::from(b'1'), true)] {
        let region = Value::String(with_point("us-east-", point));
        let contract = set(&operator("2"), &["region"], Some(region));
        let store = delivered();
        let mut record = Record::new(store);
        let clock = Clock::at(START);
        let (answer, calls) =
            describe_under(&contract, &clock, Vec::new(), &mut record, &wide, None);
        if refused {
            assert!(
                matches!(answer, Err(Failure::Refused(_))),
                "{point:#x}: {answer:?}"
            );
        } else {
            assert_eq!(answer, could_not_describe(), "{point:#x}");
        }
        assert_eq!(calls, 0, "{point:#x}: the seam is not called");
    }
}

fn unreadable(sentence: &str) -> Failure {
    Failure::Unreadable(Text::from(sentence))
}

#[test]
fn a_member_read_without_a_check_of_its_own_fails_the_step_with_its_sentence() {
    let file = profiles();
    for (path, sentence) in [
        (&["bounds"][..], "the FIS profiles file holds no bounds"),
        (
            &["bounds", "latency_min_ms"],
            "bounds holds no latency_min_ms",
        ),
        (
            &["bounds", "latency_min_ms", "default"],
            "bounds.latency_min_ms holds no default",
        ),
    ] {
        assert_eq!(
            least_latency(&set(&file, path, None)),
            Err(unreadable(sentence)),
            "{path:?}"
        );
    }
    let contract = operator("2");
    let latency = ["profiles", "fis-read-latency"];
    let pause = ["profiles", "fis-pause"];
    let at = |base: [&'static str; 2], key: &'static str| [base[0], base[1], key];
    let list = |text: &str| Some(value(text));
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "fis-read-latency",
            set(&file, &["eligible_types"], None),
            "the FIS profiles file holds no eligible_types",
        ),
        (
            "fis-read-latency",
            set(&file, &at(latency, "attachment"), None),
            "the FIS profile holds no attachment",
        ),
        (
            "fis-read-latency",
            set(
                &file,
                &["eligible_types", "aws:ebs:volume-io-latency"],
                list("5"),
            ),
            "the eligible types 5 of the profile's action list no volume type",
        ),
        (
            "fis-read-latency",
            set(&file, &["bounds", "latency_max_ms"], None),
            "bounds holds no latency_max_ms",
        ),
        (
            "fis-read-latency",
            set(&file, &["bounds", "latency_max_ms"], list(r#""60000""#)),
            "the latency bound 2000 and '60000' are no two numbers to compare",
        ),
        (
            "fis-pause",
            set(
                &set(&file, &["eligible_types"], list(r#"[["gp3"]]"#)),
                &at(pause, "action"),
                list("5"),
            ),
            "the FIS profiles file's eligible_types [['gp3']] holds no member for the action 5",
        ),
        (
            "fis-pause",
            set(
                &set(
                    &set(&file, &at(pause, "latency_ms"), list(r#""5""#)),
                    &["bounds", "latency_min_ms", "default"],
                    list(r#""1""#),
                ),
                &["bounds", "latency_max_ms"],
                list(r#""9""#),
            ),
            "the latency bound '1' and '5' are no two numbers to compare",
        ),
        (
            "fis-pause",
            set(
                &set(
                    &set(&file, &at(pause, "latency_ms"), list("[5]")),
                    &["bounds", "latency_min_ms", "default"],
                    list("[1]"),
                ),
                &["bounds", "latency_max_ms"],
                list("[9]"),
            ),
            "the latency bound [1] and [5] are no two numbers to compare",
        ),
        (
            "fis-read-latency",
            set(&file, &["bounds", "latency_min_ms"], list("5")),
            "bounds.latency_min_ms is no object to look a volume type up in",
        ),
        (
            "fis-read-latency",
            set(&file, &["bounds", "latency_min_ms", "default"], None),
            "bounds.latency_min_ms holds no default",
        ),
        (
            "fis-read-latency",
            set(&file, &["bounds", "latency_min_ms"], None),
            "bounds holds no latency_min_ms",
        ),
        (
            "fis-read-latency",
            set(&file, &["bounds"], None),
            "the FIS profiles file holds no bounds",
        ),
        (
            "fis-read-latency",
            set(&file, &at(latency, "action"), None),
            "the FIS profile holds no action",
        ),
        (
            "fis-read-latency",
            set(
                &file,
                &["eligible_types"],
                list(r#"{"aws:ebs:pause-volume-io": ["gp3"]}"#),
            ),
            "the FIS profiles file's eligible_types {'aws:ebs:pause-volume-io': ['gp3']} holds no member for the action 'aws:ebs:volume-io-latency'",
        ),
        (
            "fis-pause",
            set(
                &set(&file, &["eligible_types"], list("[true]")),
                &at(pause, "action"),
                list("true"),
            ),
            "the FIS profiles file's eligible_types [True] holds no member for the action True",
        ),
    ];
    for (name, changed, sentence) in cases {
        let checked = check(&contract, &changed, name, Some(ELIGIBLE), None, None);
        assert_eq!(checked.answer, Err(unreadable(sentence)), "{sentence}");
    }
}

#[test]
fn the_template_takes_the_least_latency_the_target_check_wrote() {
    let contract = operator("2");
    let file = set(
        &profiles(),
        &["bounds", "latency_min_ms", "default"],
        Some(value("7")),
    );
    assert_eq!(least_latency(&file), Ok(value("7")));
    let operator = check_operator(&contract).expect("the contract is admitted");
    let (name, episode) = (Text::from("fis-read-latency"), Text::from("unit"));
    let profile = member(&file, &["profiles", "fis-read-latency"]);
    let template = Template::new(&operator, profile, &name, &episode);
    for (kind, least) in [("gp3", "7"), ("io2", "1")] {
        let described = ELIGIBLE.replace("gp3", kind);
        let checked = check(
            &contract,
            &file,
            "fis-read-latency",
            Some(&described),
            None,
            None,
        );
        assert_eq!(checked.answer, Ok(Target::Eligible), "{kind}");
        assert_eq!(checked.least, value(least), "{kind}");
        let document = template
            .document(&Text::from("request"), &checked.least)
            .expect("the template is built");
        let parameters = member(&document, &["actions", "fault", "parameters"]);
        let read = |key| text(member(parameters, &[key])).to_owned();
        assert_eq!(
            [
                read("readIOPercentage"),
                read("readIOLatencyMilliseconds"),
                read("writeIOPercentage"),
                read("writeIOLatencyMilliseconds"),
            ],
            ["100", "2000", "0.1", least],
            "{kind}"
        );
    }
}

/// `describe_under` runs the target check of the checked-in profile over `replies` on `clock`, with
/// `record` and `deadlines`, and returns its answer with the count of calls the plane logged.
fn describe_under(
    contract: &Value,
    clock: &Clock,
    replies: Vec<Reply>,
    record: &mut Record<'_>,
    deadlines: &Deadlines,
    deadline: Option<f64>,
) -> (Result<Target, Failure>, usize) {
    let scratch = Scratch::new("targets-under");
    let mappings = scratch.file(
        "mappings",
        format!("format=4\nnvme.volume={VOLUME}\nnvme.kind=ebs\nnvme.pci=1d0f:8061\n").as_bytes(),
    );
    let operator = check_operator(contract).expect("the contract is admitted");
    let file = profiles();
    let profile = member(&file, &["profiles", "fis-read-latency"]);
    let mut plane = Plane::new(clock.clone(), replies);
    let mut least = least_latency(&file).expect("the checked-in file holds the default");
    let answer = check_targets(
        &mut plane,
        deadlines,
        record,
        &Targets::new(&operator, &file, profile),
        Some(mappings.as_os_str()),
        deadline,
        &mut least,
    );
    (answer, plane.calls.log.len())
}

#[test]
fn the_target_check_ends_on_a_signal_a_clock_error_or_a_limit_refusal() {
    let contract = operator("2");
    let operator = check_operator(&contract).expect("the contract is admitted");
    let reply = |takes| Reply {
        request: request(&operator),
        value: Some(value(ELIGIBLE)),
        takes,
        teardown: Duration::ZERO,
    };
    let deadlines = Deadlines::new(0.05, 10.0).expect("the seconds are admitted");
    let terminate = Err(Failure::Interrupted(Interrupted(Signal::Terminate)));
    for armed in [true, false] {
        let store = delivered();
        store.deliver(Signal::Terminate);
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let clock = Clock::at(START);
        let (answer, calls) = describe_under(
            &contract,
            &clock,
            vec![reply(Duration::ZERO)],
            &mut record,
            &deadlines,
            None,
        );
        if armed {
            assert_eq!(answer, terminate);
            assert_eq!(calls, 0, "a stored signal makes no describe");
        } else {
            assert_eq!(answer, Ok(Target::Eligible));
            assert_eq!(calls, 1);
        }
    }

    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let clock = Clock::at(START);
    clock.signal_at(START + 0.5, Signal::Interrupt, store);
    let (answer, calls) = describe_under(
        &contract,
        &clock,
        vec![reply(Duration::from_secs(1))],
        &mut record,
        &deadlines,
        Some(START + 60.0),
    );
    assert_eq!(
        answer,
        Err(Failure::Interrupted(Interrupted(Signal::Interrupt))),
        "a signal in the describe is no refusal and no cut"
    );
    assert_eq!(calls, 1);

    let region = Value::String(with_point("us-east-", 0xd800));
    let unencodable = set(&contract, &["region"], Some(region));
    for armed in [true, false] {
        let store = delivered();
        store.deliver(Signal::Terminate);
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let clock = Clock::at(START);
        let (answer, calls) = describe_under(
            &unencodable,
            &clock,
            Vec::new(),
            &mut record,
            &deadlines,
            None,
        );
        if armed {
            assert_eq!(
                answer, terminate,
                "a stored signal wins ahead of the refusal"
            );
        } else {
            assert_eq!(answer, could_not_describe());
        }
        assert_eq!(calls, 0, "a region no argument can carry makes no describe");
    }

    let store = delivered();
    let mut record = Record::new(store);
    let clock = Clock::at(START);
    clock.fail();
    let (answer, calls) = describe_under(
        &unencodable,
        &clock,
        Vec::new(),
        &mut record,
        &deadlines,
        Some(START + 60.0),
    );
    assert!(
        matches!(answer, Err(Failure::System(_))),
        "the clock read behind a lost reply fails the step: {answer:?}"
    );
    assert_eq!(calls, 0);

    let wide = Deadlines::new(0.05, 3_000_000.0).expect("the seconds are admitted");
    let store = delivered();
    let mut record = Record::new(store);
    let clock = Clock::at(START);
    let (answer, calls) = describe_under(
        &contract,
        &clock,
        vec![reply(Duration::ZERO)],
        &mut record,
        &wide,
        None,
    );
    assert!(matches!(answer, Err(Failure::Refused(_))), "{answer:?}");
    assert_eq!(calls, 0, "a limit past the call's range makes no describe");
}

/// A signal stored at the clock reading that classifies a describe with no reply ends the check with
/// the interruption under an armed record. Each reading moves the clock by one second, and the signal
/// is set for the middle of the last reading's step. Under an unarmed record the check gives its
/// refusal or its cut and the signal stays stored.
#[test]
fn a_signal_stored_at_the_reading_behind_a_describe_with_no_reply_ends_the_check() {
    let contract = operator("2");
    let admitted = check_operator(&contract).expect("the contract is admitted");
    let region = Value::String(with_point("us-east-", 0xd800));
    let unencodable = set(&contract, &["region"], Some(region));
    let deadlines = Deadlines::new(0.05, 10.0).expect("the seconds are admitted");
    let lost = || Reply {
        request: request(&admitted),
        value: None,
        takes: Duration::ZERO,
        teardown: Duration::ZERO,
    };
    let (standing, spent) = (Some(START + 60.0), Some(START - 1.0));
    for (label, contract, asked, deadline, readings, unarmed) in [
        (
            "a lost describe",
            &contract,
            true,
            standing,
            2_u32,
            could_not_describe(),
        ),
        (
            "no argument, standing",
            &unencodable,
            false,
            standing,
            1,
            could_not_describe(),
        ),
        (
            "no argument, spent",
            &unencodable,
            false,
            spent,
            1,
            Ok(Target::Cut),
        ),
        (
            "a spent deadline",
            &contract,
            false,
            spent,
            2,
            Ok(Target::Cut),
        ),
    ] {
        for armed in [true, false] {
            let store = delivered();
            let mut record = Record::new(store);
            if armed {
                record.arm();
            }
            let clock = Clock::at(START);
            clock.step(Duration::from_secs(1));
            clock.signal_at(START + f64::from(readings) - 0.5, Signal::Terminate, store);
            let replies = if asked { vec![lost()] } else { Vec::new() };
            let (answer, calls) =
                describe_under(contract, &clock, replies, &mut record, &deadlines, deadline);
            assert_eq!(clock.readings(), readings as usize, "{label}");
            assert_eq!(calls, usize::from(asked), "{label}");
            if armed {
                assert_eq!(
                    answer,
                    Err(Failure::Interrupted(Interrupted(Signal::Terminate))),
                    "{label}: the stored signal ends the check"
                );
            } else {
                assert_eq!(answer, unarmed, "{label}");
                record.arm();
                assert_eq!(
                    record.read(),
                    Err(Interrupted(Signal::Terminate)),
                    "{label}: the last reading stored the signal"
                );
            }
        }
    }
}

/// An unassigned code point of a target's name stands in the refusal as itself, and an ASCII name as
/// Python writes it.
#[test]
fn a_refused_target_name_keeps_an_unassigned_code_point_as_itself() {
    let file = profiles();
    for (volume, sentence) in [
        (
            with_point("vol-", 0x378),
            "unexpected targets ['vol-\u{378}']",
        ),
        (Text::from("vol-other"), "unexpected targets ['vol-other']"),
    ] {
        let volumes = Value::Array(vec![Value::String(volume)]);
        let contract = set(&operator("2"), &["volumes"], Some(volumes));
        let checked = check(&contract, &file, "fis-read-latency", None, None, None);
        assert_eq!(
            checked.answer,
            Ok(Target::Refused(Verdict::Invalid, Text::from(sentence))),
            "{sentence}"
        );
        assert_eq!(checked.calls, 0, "{sentence}");
    }
}
