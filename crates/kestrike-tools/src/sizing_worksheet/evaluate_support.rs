//! Each evaluation case uses the recorded evaluations, the self-test's fills of the worksheet and
//! the records, and a directory of its own for the evaluation's evidence files and receipts.
//!
//! The recorded document's first member `recorded` names the commit, the interpreter's release and
//! the commands that recorded it. A recorded file's text and an output's text write the case
//! directory as `{dir}`, and each file digest as the digest of that token form, so an evaluation
//! in a directory of its own compares with its recording.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::LazyLock;

use super::check_support::{self, Planted, checked, planted, records_with, word};
use super::{Constants, evaluate};
use crate::hit_gate::{Kind, Refusal, render};
use crate::json::{self, Object, Value};
use crate::measurement_frame::test_support::{Opens, items, members};
use crate::measurement_frame::{RecordKind, Records, Sources, pin};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

const TOKEN: &str = "{dir}";

pub(crate) static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    let document = json::parse_unique(include_str!("evaluate_recorded.json"))
        .expect("the recorded document is JSON");
    provenance(document).unwrap_or_else(|problem| panic!("{problem}"))
});

/// `provenance` returns the document where its first member `recorded` names a commit, an
/// interpreter's release below 3.12, the machine and the C library, a non-empty list of commands, the
/// token `{dir}`, and the SHA-256 of the worksheet's script, of its self-test, of the measurement
/// frame's judge, of the manifest and of the recorder. A release from 3.12 on sums floats by a
/// compensated sum, which can move a recorded time or sensitivity by its last bit.
///
/// # Errors
///
/// `provenance` returns the sentence of the first test that fails; a digest's sentence names the
/// digest's member.
pub(crate) fn provenance(document: Value) -> Result<Object, String> {
    let document = checked(document)?;
    let first = match document.get("recorded") {
        Some(Value::Object(first)) => first,
        _ => return Err("the recorded document's first member is no object".to_owned()),
    };
    let release = first.get("python").and_then(|release| match release {
        Value::String(release) => release.to_str(),
        _ => None,
    });
    let parts: Vec<u32> = release
        .unwrap_or_default()
        .split('.')
        .map_while(|part| part.parse().ok())
        .collect();
    if !matches!(parts[..], [3, minor, _, ..] if minor < 12) {
        return Err(format!(
            "the recorded release {release:?} is no release below 3.12"
        ));
    }
    for key in ["machine", "libc"] {
        if !matches!(first.get(key), Some(Value::String(text)) if !text.is_empty()) {
            return Err(format!(
                "the recorded document's first member names no {key}"
            ));
        }
    }
    if first.get("token") != Some(&Value::String(Text::from(TOKEN))) {
        return Err(format!(
            "the recorded document's first member names no token {TOKEN}"
        ));
    }
    for key in [
        "sizing_worksheet_sha256",
        "self_test_sha256",
        "measurement_frame_sha256",
        "manifest_sha256",
        "recorder_sha256",
    ] {
        let digest = match first.get(key) {
            Some(Value::String(digest)) => digest.to_str().unwrap_or_default(),
            _ => "",
        };
        if !(digest.len() == 64
            && digest
                .bytes()
                .all(|byte| b"0123456789abcdef".contains(&byte)))
        {
            return Err(format!(
                "the recorded document's first member names no {key}"
            ));
        }
    }
    Ok(document)
}

pub(crate) fn recorded(member: &str) -> &'static Value {
    DOCUMENT
        .get(member)
        .unwrap_or_else(|| panic!("the recorded document holds {member}"))
}

pub(crate) fn about(member: &str) -> &'static Value {
    members(recorded("recorded"))
        .get(member)
        .unwrap_or_else(|| panic!("the recorded document's first member holds {member}"))
}

/// `fills` is the self-test's table `group`: `owner`, `handoff`, `envelope`, `measured`,
/// `calibrated` or `uncertainty`.
pub(crate) fn fills(group: &str) -> &'static Object {
    members(
        members(recorded("fills"))
            .get(group)
            .unwrap_or_else(|| panic!("the recorded fills hold {group}")),
    )
}

pub(crate) fn number(value: &Value) -> f64 {
    match value {
        Value::Float(value) => *value,
        Value::Integer(integer) => integer
            .to_string()
            .parse()
            .expect("a recorded integer reads as a double"),
        other => panic!("a number, not {other:?}"),
    }
}

pub(crate) fn fill(group: &str, name: &str) -> f64 {
    number(
        fills(group)
            .get(name)
            .unwrap_or_else(|| panic!("the recorded {group} fills hold {name}")),
    )
}

/// `self_test_text` writes `document` as `json.dumps(document, indent=1)` with a final line feed:
/// members in document order, ASCII escapes, one space per level.
pub(crate) fn self_test_text(document: &Value) -> String {
    let mut out = String::new();
    for line in json::indented_in_order(document).split('\n') {
        let depth = line.len() - line.trim_start_matches(' ').len();
        out.push_str(&line[depth / 2..]);
        out.push('\n');
    }
    out
}

fn object_mut<'v>(value: &'v mut Value, key: &str) -> &'v mut Object {
    match value {
        Value::Object(object) => match object.get_mut(key) {
            Some(Value::Object(member)) => member,
            other => panic!("{key} holds an object, not {other:?}"),
        },
        other => panic!("an object, not {other:?}"),
    }
}

/// `records` returns the recorded records with the self-test's fills: the frame envelope's three
/// values, a statistics drift band of 0.05 and a policy foreground reservation of 0.25. Each edited
/// record goes in as the text the self-test writes, whose digest the recording holds.
pub(crate) fn records() -> Records {
    static FILLED: LazyLock<Records> = LazyLock::new(filled);
    FILLED.clone()
}

fn filled() -> Records {
    let texts = members(check_support::recorded("records"));
    let digests = members(recorded("records"));
    let mut overrides = Object::new();
    for kind in ["frame", "statistics", "policy"] {
        let file = format!("{kind}.json");
        let text = texts
            .get(&file)
            .unwrap_or_else(|| panic!("the recorded records hold {file}"));
        let mut document = json::parse(word(text)).expect("a recorded record is JSON");
        match kind {
            "frame" => {
                let envelope = object_mut(&mut document, "envelope");
                for (name, value) in fills("envelope").iter() {
                    envelope.insert(name.clone(), value.clone());
                }
            }
            "statistics" => set(&mut document, "drift_band", Value::Float(0.05)),
            _ => set(&mut document, "foreground_reservation", Value::Float(0.25)),
        }
        let written = self_test_text(&document);
        assert_eq!(
            Value::String(Text::from(hexdigest(written.as_bytes()))),
            *digests.get(kind).expect("the recording holds each digest"),
            "the {kind} record is written as the self-test writes it"
        );
        overrides.insert(file, Value::String(Text::from(written)));
    }
    records_with(&overrides)
}

fn set(document: &mut Value, key: &str, value: Value) {
    match document {
        Value::Object(object) => object.insert(key, value),
        other => panic!("an object, not {other:?}"),
    }
}

/// `worksheet` returns the recorded worksheet pinned to `held`, with each owner input's value, each
/// handoff input as an owner input of the same unit with its recorded value, and each scenario's
/// quantile `p99`.
pub(crate) fn worksheet(held: &Records) -> Value {
    let mut sheet = check_support::worksheet();
    for (key, kind) in [
        ("frame", RecordKind::Frame),
        ("statistics", RecordKind::Statistics),
    ] {
        set(
            &mut sheet,
            key,
            pin(held, kind).expect("a recorded record holds its version"),
        );
    }
    let inputs = object_mut(&mut sheet, "inputs");
    for (name, value) in fills("owner").iter() {
        match inputs.get_mut(&name.to_string()) {
            Some(entry @ Value::Object(_)) => set(entry, "value", value.clone()),
            other => panic!("the owner input {name} is an object, not {other:?}"),
        }
    }
    for (name, value) in fills("handoff").iter() {
        let unit = match inputs.get_text(name) {
            Some(Value::Object(entry)) => entry.get("unit").expect("an input holds a unit").clone(),
            other => panic!("the handoff input {name} is an object, not {other:?}"),
        };
        let mut owner = Object::new();
        owner.insert("kind", Value::String(Text::from("owner")));
        owner.insert("unit", unit);
        owner.insert("owner", Value::String(Text::from("test")));
        owner.insert("value", value.clone());
        inputs.insert(name.clone(), Value::Object(owner));
    }
    let scenarios = object_mut(&mut sheet, "scenarios");
    let names: Vec<Text> = scenarios.iter().map(|(name, _)| name.clone()).collect();
    for name in names {
        let scenario = scenarios
            .get_mut(&name.to_string())
            .expect("a listed scenario");
        set(scenario, "quantile", Value::String(Text::from("p99")));
    }
    sheet
}

/// `Placed` is one evaluation's scratch directory, holding the recorded files of its arrangement, and
/// the inputs document that names them.
pub(crate) struct Placed {
    pub(crate) scratch: Scratch,
    directory: String,
    /// Each pair holds the digest of a file's token form and the digest of the bytes written.
    digests: Vec<(String, String)>,
    pub(crate) document: Value,
}

fn localized(text: &str, directory: &str, digests: &[(String, String)]) -> String {
    let mut text = text.replace(TOKEN, directory);
    for (token, written) in digests {
        text = text.replace(token, written);
    }
    text
}

impl Placed {
    pub(crate) fn of(index: usize) -> Self {
        let arrangement = members(&items(recorded("arrangements"))[index]);
        let texts = items(recorded("texts"));
        let scratch = Scratch::new("sizing-evaluate");
        let directory = scratch
            .0
            .to_str()
            .expect("TMPDIR and the scratch path are UTF-8")
            .to_owned();
        assert!(
            directory
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && !b"\"\\'{}".contains(&byte)),
            "the scratch path {directory} is written in JSON and in a sentence as it stands"
        );
        let mut digests = Vec::new();
        let files = arrangement.get("files").expect("an arrangement's files");
        for (name, at) in members(files).iter() {
            let token = word(&texts[index_of(at)]);
            let written = token.replace(TOKEN, &directory);
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(scratch.0.join(name.to_string()))
                .and_then(|mut file| file.write_all(written.as_bytes()))
                .expect("a recorded file is written");
            if written != token {
                digests.push((hexdigest(token.as_bytes()), hexdigest(written.as_bytes())));
            }
        }
        let document = arrangement
            .get("document")
            .expect("an arrangement's document");
        let document = json::parse(&localized(&json::text(document), &directory, &digests))
            .expect("the document is JSON");
        Self {
            scratch,
            directory,
            digests,
            document,
        }
    }

    pub(crate) fn tokened(&self, text: &str) -> String {
        let mut text = text.replace(&self.directory, TOKEN);
        for (token, written) in &self.digests {
            text = text.replace(written, token);
        }
        text
    }
}

pub(crate) fn index_of(value: &Value) -> usize {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a recorded index"),
        other => panic!("an index, not {other:?}"),
    }
}

fn digest(member: &str) -> Text {
    Text::from(word(about(member)))
}

/// `Run` evaluates the worksheets of one case under one `Sources` and one `Constants` of the planted
/// tree, and holds each evaluation to the case's next recorded one: the SHA-256 of the output's text
/// with sorted members and of its text in member order, the whole text where the recording holds it,
/// or the refusal's kind and the sentence of a refusal of the worksheet's rules.
pub(crate) struct Run {
    pub(crate) planted: Planted,
    sources: Sources,
    constants: Constants,
    case: &'static str,
    calls: &'static [Value],
    made: usize,
}

impl Run {
    pub(crate) fn of(case: &'static str) -> Self {
        let planted = planted();
        let (sources, constants) = planted.sources();
        let calls = members(recorded("cases"))
            .get(case)
            .unwrap_or_else(|| panic!("the recording holds the case {case}"));
        Self {
            planted,
            sources,
            constants,
            case,
            calls: items(calls),
            made: 0,
        }
    }

    pub(crate) fn evaluate(
        &mut self,
        worksheet: &Value,
        held: &Records,
        counts: &[&str],
    ) -> Result<Value, Refusal> {
        self.recorded(worksheet, held, counts, false).0
    }

    /// `watched` evaluates as [`Run::evaluate`] does and also returns, in order, the names of the
    /// evaluation's files that the call opened.
    pub(crate) fn watched(
        &mut self,
        worksheet: &Value,
        held: &Records,
        counts: &[&str],
    ) -> (Result<Value, Refusal>, Vec<String>) {
        self.recorded(worksheet, held, counts, true)
    }

    fn recorded(
        &mut self,
        worksheet: &Value,
        held: &Records,
        counts: &[&str],
        watch: bool,
    ) -> (Result<Value, Refusal>, Vec<String>) {
        let (case, at) = (self.case, self.made);
        let call = members(
            self.calls
                .get(at)
                .unwrap_or_else(|| panic!("{case} makes evaluation {at}, which is not recorded")),
        );
        self.made += 1;
        let placed = Placed::of(self.arrangement(at));
        let mut opens = watch.then(|| Opens::of(&placed.scratch.0));
        let judges = (
            &digest("measurement_frame_sha256"),
            &digest("sizing_worksheet_sha256"),
        );
        let result = self.call(worksheet, held, &placed, judges, counts);
        let opened = opens.as_mut().map(Opens::opened).unwrap_or_default();
        let recorded = |member: &str| call.get(member).map(word);
        match (&result, recorded("sha256")) {
            (Ok(out), Some(sha256)) => {
                let written = placed.tokened(&render(out));
                if let Some(whole) = recorded("text") {
                    assert_eq!(
                        written, whole,
                        "{case} evaluation {at} writes the script's text"
                    );
                }
                assert_eq!(
                    hexdigest(written.as_bytes()),
                    sha256,
                    "{case} evaluation {at} writes the text of the script's SHA-256"
                );
                let ordered = placed.tokened(&json::line(out));
                assert_eq!(
                    Some(hexdigest(ordered.as_bytes()).as_str()),
                    recorded("order_sha256"),
                    "{case} evaluation {at} holds its members in the script's order"
                );
            }
            (Err(refusal), None) => {
                let raised = recorded("raised").expect("a refused call's exception");
                if raised == "Refusal" {
                    assert_eq!(
                        refusal.kind(),
                        Kind::Refused,
                        "{case} evaluation {at}: {refusal}"
                    );
                    assert_eq!(
                        Some(placed.tokened(&refusal.sentence().to_string()).as_str()),
                        recorded("sentence"),
                        "{case} evaluation {at} refuses with the script's sentence"
                    );
                } else {
                    assert_eq!(
                        refusal.kind(),
                        Kind::Fault,
                        "{case} evaluation {at}: {refusal}"
                    );
                }
            }
            (Ok(_), None) => panic!("{case} evaluation {at} passes where the script raises"),
            (Err(refusal), Some(_)) => {
                panic!("{case} evaluation {at} refuses where the script passes: {refusal}")
            }
        }
        (result, opened)
    }

    fn call(
        &mut self,
        worksheet: &Value,
        held: &Records,
        placed: &Placed,
        judges: (&Text, &Text),
        counts: &[&str],
    ) -> Result<Value, Refusal> {
        evaluate(
            worksheet,
            held,
            &placed.document,
            &Text::from("0".repeat(64)),
            &Text::from("1".repeat(64)),
            &digest("manifest_sha256"),
            judges,
            &mut self.sources,
            &mut self.constants,
            counts,
        )
    }

    pub(crate) fn done(&self) {
        assert_eq!(
            self.made,
            self.calls.len(),
            "{} makes each of its recorded evaluations",
            self.case
        );
    }

    pub(crate) fn renew(&mut self) {
        (self.sources, self.constants) = self.planted.sources();
    }

    pub(crate) fn arrangement(&self, at: usize) -> usize {
        index_of(
            members(&self.calls[at])
                .get("arrangement")
                .expect("a call's arrangement"),
        )
    }

    pub(crate) fn judged(
        &mut self,
        worksheet: &Value,
        held: &Records,
        at: usize,
        judges: (&Text, &Text),
    ) -> (Result<Value, Refusal>, Placed) {
        let placed = Placed::of(self.arrangement(at));
        let result = self.call(worksheet, held, &placed, judges, &super::COUNTS);
        (result, placed)
    }
}
