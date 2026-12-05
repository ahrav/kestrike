//! The campaign builder writes each repeat into a run directory of its own under one scratch
//! directory, judges the campaign, and compares the outcome with its row in `judge_recorded.json`,
//! whose rows stand under the case's name and the call's number.
//!
//! A recorded receipt row holds the SHA-256 of the receipt as `json.dumps` writes it, with the scratch
//! directory as `{dir}` and `judge_sha256` as the recorder's text, beside its reasons, verdicts,
//! credit, verdict, identity and each repeat's run identity or `missing` text.

use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::sync::LazyLock;

use super::judge;
pub(crate) use super::repeat_support::text as recorded_text;
use super::repeat_support::{
    MANIFEST, REVISION, Run, Written, campaign, object, spelled, stand_in, string, write_run,
};
use crate::hit_gate::render;
pub(crate) use crate::hit_gate::run_support::{
    as_object_mut as object_of, at_mut as member_mut, integer_value as whole,
};
use crate::hit_gate::test_support::DIGEST;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::text::Text;

pub(crate) static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("judge_recorded.json")).expect("the recorded document is JSON")
});

pub(crate) fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
}

pub(crate) fn row(key: &str) -> &'static Value {
    member(
        member(&RECORDED, "rows").expect("the document holds rows"),
        key,
    )
    .unwrap_or_else(|| panic!("the recorded document holds the row {key}"))
}

pub(crate) fn judge_sha256() -> Text {
    Text::from(recorded_text(
        member(&RECORDED, "judge_sha256").expect("the document names its judge digest"),
    ))
}

pub(crate) fn strings(texts: &[&str]) -> Value {
    Value::Array(texts.iter().map(|text| string(text)).collect())
}

/// `safety` uses `campaign(package)` as its `kestrike-campaign` tag value and lists `standing` as its
/// standing resources. `preexisting` holds `vol-other` alone; `resources`, `teardown` and `residue`
/// are empty.
pub(crate) fn safety(package: &str, standing: &[&str]) -> Value {
    object([
        (
            "tag",
            object([
                ("key", string("kestrike-campaign")),
                ("value", string(campaign(package))),
            ]),
        ),
        ("owner", string("qualification")),
        ("budget_usd", whole(40)),
        ("deadline", string("2031-01-01T00:00:00Z")),
        ("teardown_on_failure", Value::Bool(true)),
        ("preexisting", strings(&["vol-other"])),
        ("resources", Value::Array(Vec::new())),
        ("teardown", Value::Array(Vec::new())),
        ("standing", strings(standing)),
        ("residue", Value::Array(Vec::new())),
    ])
}

pub(crate) const STANDING: [&str; 2] = ["i-1", "vol-1"];

/// `relaxed` shortens the whole-S witness in both profiles of `filled` and the SIGKILL witness in
/// `pk1-process-kill` to their line prefixes, so a repeat that breaks one of those rules reaches its
/// verdict.
pub(crate) fn relaxed() -> Value {
    let mut document = super::filled::filled();
    for (profile, exact, prefix) in [
        (
            "cr1-controller-reset",
            "observe: retained S 23/23 ",
            "observe: retained S ",
        ),
        (
            "pk1-process-kill",
            "observe: retained S 23/23 ",
            "observe: retained S ",
        ),
        (
            "pk1-process-kill",
            "observe: process-kill signal 9 ",
            "observe: process-kill signal ",
        ),
    ] {
        let profile = member_mut(member_mut(&mut document, "profiles"), profile);
        let role = member_mut(member_mut(profile, "roles"), "owner");
        let Value::Array(cases) = member_mut(role, "cases") else {
            panic!("the role's cases are a list");
        };
        let Value::Array(witnesses) = member_mut(&mut cases[0], "witnesses") else {
            panic!("the case's witnesses are a list");
        };
        let at = witnesses
            .iter()
            .position(|witness| *witness == string(exact))
            .expect("the case declares the exact witness");
        witnesses[at] = string(prefix);
    }
    document
}

/// In a recorded `missing` text, each marker introduces the interpreter's reason for a failed read
/// or a failed parse, and a case compares the text up to and with the marker.
const MARKERS: [&str; 2] = ["is unreadable: ", "is not JSON: "];

fn scrubbed(receipt: &Value, directory: &str) -> Value {
    let spelled = json::line(&string(directory));
    let line = json::line(receipt).replace(&spelled[1..spelled.len() - 1], "{dir}");
    json::parse(&line).expect("a receipt's line is JSON")
}

fn field<'a>(receipt: &'a Value, key: &str) -> &'a Value {
    member(receipt, key).unwrap_or_else(|| panic!("the receipt holds {key}"))
}

fn repeats_mut(receipt: &mut Value) -> &mut Vec<Value> {
    match member_mut(receipt, "repeats") {
        Value::Array(repeats) => repeats,
        other => panic!("the repeats are a list, not {other:?}"),
    }
}

pub(crate) fn summary(receipt: &Value) -> Value {
    let Value::Array(repeats) = field(receipt, "repeats") else {
        panic!("the repeats are a list");
    };
    let named = repeats
        .iter()
        .map(|repeat| {
            member(repeat, "missing")
                .unwrap_or_else(|| field(repeat, "run"))
                .clone()
        })
        .collect();
    let digest = python::hexdigest(json::line(receipt).as_bytes());
    object([
        ("sha256", string(&digest)),
        ("reasons", field(receipt, "reasons").clone()),
        ("verdicts", field(receipt, "verdicts").clone()),
        ("credited", field(receipt, "credited").clone()),
        ("verdict", field(receipt, "verdict").clone()),
        ("identity", field(receipt, "identity").clone()),
        ("repeats", Value::Array(named)),
    ])
}

/// `adopted` copies the recorded `missing` text where both texts match through one of [`MARKERS`]
/// and the library's text holds a reason behind it.
fn adopted(receipt: &mut Value, recorded: &Value) {
    let Some(Value::Array(named)) = member(recorded, "repeats") else {
        panic!("the recorded row names its repeats");
    };
    for (repeat, recorded) in repeats_mut(receipt).iter_mut().zip(named) {
        let (Some(Value::String(found)), Value::String(wanted)) =
            (member(repeat, "missing"), recorded)
        else {
            continue;
        };
        let (Some(found), Some(wanted)) = (found.to_str(), wanted.to_str()) else {
            continue;
        };
        let agrees = MARKERS.iter().any(|marker| {
            found.find(marker).is_some_and(|at| {
                let head = at + marker.len();
                head < found.len() && wanted.get(..head) == Some(&found[..head])
            })
        });
        if agrees {
            let wanted = string(wanted);
            object_of(repeat).insert("missing", wanted);
        }
    }
}

pub(crate) fn campaign_of(package: &str, runs: Vec<Value>) -> Object {
    let Value::Object(campaign) = object([
        ("campaign", string(campaign(package))),
        ("package", string(package)),
        ("revision", string(REVISION)),
        ("runs", Value::Array(runs)),
        ("safety", safety(package, &STANDING)),
    ]) else {
        unreachable!("object builds an object");
    };
    campaign
}

pub(crate) struct Campaigns {
    scratch: Scratch,
    serial: usize,
    name: String,
    call: usize,
    campaign_sha256: Option<Text>,
}

impl Campaigns {
    pub(crate) fn new(name: &str) -> Self {
        let scratch = Scratch::new("recovery-judge");
        let directory = spelled(&scratch.0);
        assert_eq!(
            Text::from(directory.as_str()).repr(),
            format!("'{directory}'"),
            "the recorded rows spell the scratch directory as {{dir}} only where repr writes it as it is"
        );
        Self {
            scratch,
            serial: 0,
            name: name.to_owned(),
            call: 0,
            campaign_sha256: None,
        }
    }

    pub(crate) fn with_campaign_sha256(&mut self, digest: Option<&str>) {
        self.campaign_sha256 = digest.map(Text::from);
    }

    fn key(&self) -> String {
        format!("{}/{}", self.name, self.call)
    }

    pub(crate) fn directory(&self) -> String {
        spelled(&self.scratch.0)
    }

    pub(crate) fn write(&mut self, repeat: u64, run: &Run) -> (Value, Written) {
        let name = format!("{}-{repeat}-{}", run.package, self.serial);
        self.serial += 1;
        let directory = self.scratch.0.join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        let written = write_run(&directory, campaign(run.package), repeat, run);
        let receipt = string(&spelled(&written.receipt));
        (
            object([("repeat", whole(repeat)), ("receipt", receipt)]),
            written,
        )
    }

    pub(crate) fn run(&mut self, repeat: u64, run: &Run) -> Value {
        self.write(repeat, run).0
    }

    fn outcome(&mut self, document: &Value, campaign: &Value) -> (String, Result<Value, Refusal>) {
        let key = self.key();
        self.call += 1;
        let digest = Text::from(DIGEST);
        let outcome = judge(
            document,
            &digest,
            campaign,
            &stand_in,
            self.campaign_sha256.as_ref(),
            &judge_sha256(),
        );
        (key, outcome)
    }

    fn receipt_and_row(
        &mut self,
        document: &Value,
        campaign: &Value,
    ) -> (String, Value, &'static Value) {
        let (key, outcome) = self.outcome(document, campaign);
        let receipt = outcome.unwrap_or_else(|refusal| panic!("{key}: {refusal:?}"));
        let recorded = member(row(&key), "receipt")
            .unwrap_or_else(|| panic!("{key}: the script returns {:?}", row(&key)));
        (key, receipt, recorded)
    }

    pub(crate) fn judged_as(
        &mut self,
        document: &Value,
        campaign: &Value,
        difference: fn(&mut Value),
    ) -> Value {
        let (key, receipt, recorded) = self.receipt_and_row(document, campaign);
        let mut found = scrubbed(&receipt, &self.directory());
        difference(&mut found);
        adopted(&mut found, recorded);
        assert_eq!(json::line(&summary(&found)), json::line(recorded), "{key}");
        if let Some(rendered) = member(row(&key), "rendered") {
            assert_eq!(
                render(&found).expect("the text fits"),
                recorded_text(rendered),
                "{key}"
            );
        }
        receipt
    }

    pub(crate) fn judged(&mut self, document: &Value, campaign: &Value) -> Value {
        self.judged_as(document, campaign, |_| {})
    }

    pub(crate) fn agreed(&mut self, document: &Value, campaign: &Value) -> Result<Value, Refusal> {
        let recorded = row(&self.key());
        if member(recorded, "refused").is_some() {
            Err(self.refused(document, campaign))
        } else if member(recorded, "fault").is_some() {
            Err(self.faulted(document, campaign))
        } else {
            Ok(self.judged(document, campaign))
        }
    }

    pub(crate) fn judged_apart(
        &mut self,
        document: &Value,
        campaign: &Value,
    ) -> (Value, &'static Value) {
        let (_, receipt, recorded) = self.receipt_and_row(document, campaign);
        (scrubbed(&receipt, &self.directory()), recorded)
    }

    pub(crate) fn judge(&mut self, package: &str, runs: Vec<Value>, document: &Value) -> Value {
        self.judged(document, &Value::Object(campaign_of(package, runs)))
    }

    pub(crate) fn refused(&mut self, document: &Value, campaign: &Value) -> Refusal {
        let (key, outcome) = self.outcome(document, campaign);
        let refusal = outcome.expect_err(&key);
        let recorded = member(row(&key), "refused")
            .unwrap_or_else(|| panic!("{key}: the script returns {:?}", row(&key)));
        assert_eq!(refusal.kind(), Kind::Refused, "{key}: {refusal}");
        assert_eq!(refusal.to_string(), recorded_text(recorded), "{key}");
        refusal
    }

    pub(crate) fn faulted(&mut self, document: &Value, campaign: &Value) -> Refusal {
        let (key, outcome) = self.outcome(document, campaign);
        let refusal = outcome.expect_err(&key);
        assert!(
            member(row(&key), "fault").is_some(),
            "{key}: {:?}",
            row(&key)
        );
        assert_eq!(refusal.kind(), Kind::Fault, "{key}: {refusal}");
        refusal
    }

    pub(crate) fn finished(&self) {
        let rows = member(&RECORDED, "rows").expect("the document holds rows");
        let Value::Object(rows) = rows else {
            panic!("the rows are an object");
        };
        let held = calls_held(rows, &self.name);
        let calls: Vec<String> = (0..self.call).map(|call| call.to_string()).collect();
        assert_eq!(held, calls, "{}: rows held against calls judged", self.name);
        assert!(self.call > 0, "{} judged no campaign", self.name);
    }
}

pub(crate) fn manifest() -> Value {
    MANIFEST.clone()
}

/// `calls_held` is the key suffix of each row under `<name>/`, in the document's order. It panics with
/// the key's debug form at a key that is no UTF-8 text, under any prefix.
pub(crate) fn calls_held<'a>(rows: &'a Object, name: &str) -> Vec<&'a str> {
    let prefix = format!("{name}/");
    rows.iter()
        .filter_map(|(key, _)| {
            key.to_str()
                .unwrap_or_else(|| panic!("a recorded key is no UTF-8 text: {key:?}"))
                .strip_prefix(prefix.as_str())
        })
        .collect()
}
