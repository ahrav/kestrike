use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use kestrike_tools::fis_controller::{
    Deadlines, Failure, MAPPINGS_BYTES, Operator, Target, Targets, check_operator, check_targets,
    least_latency, mapped_volume,
};
use kestrike_tools::host_stop::{Delivered, Record};
use kestrike_tools::json::{Object, Value};
use kestrike_tools::python::equal;

use crate::fis_support::calls::Reply;
use crate::fis_support::clock::Clock;
use crate::fis_support::plane::Plane;
use crate::fis_support::rows::{RAISES, changed, is, rows};
use crate::fis_support::takeover::takeover_free;
use crate::fis_support::{Scratch, VOLUME, member, operator, profiles, value};

const START: f64 = 100.0;

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the row's text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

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
            let default = format!("format=3\nnvme.volume={VOLUME}\n");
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
    let mut least = least_latency(&profiles()).expect("the checked-in file holds the default");
    let checked = check_targets(
        &mut plane,
        &deadlines,
        &mut record,
        &targets,
        mappings,
        deadline,
        &mut least,
    );
    let shown = scratch.path().join("mappings").display().to_string();
    let (kind, verdict, sentence) = match &checked {
        Ok(Target::Eligible) => ("eligible", "HELD", Value::Null),
        Ok(Target::Cut) => ("cut", "HELD", Value::Null),
        Ok(Target::Refused(verdict, sentence)) => {
            let sentence = sentence
                .to_str()
                .expect("UTF-8")
                .replace(&shown, "<mappings>");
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
    rows("validate", Some(case))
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
                "row {at}: no FIS call follows the check: {lines:?}"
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
    let line = format!("nvme.volume={VOLUME}\n").into_bytes();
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
            let name = CString::new(path.as_os_str().as_bytes()).expect("a path holds no NUL");
            // SAFETY: `name` is a NUL-terminated path that lives through the call.
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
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
            let sentence = format!(
                "the mappings file cannot be read: [Errno 22] not a regular file: '{}'",
                path.display()
            );
            assert_eq!(
                checked,
                Target::Refused(
                    kestrike_tools::fis_controller::Verdict::Invalid,
                    sentence.into()
                )
            );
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
