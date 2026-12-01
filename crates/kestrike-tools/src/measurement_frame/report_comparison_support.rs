//! The comparison cases report campaigns built by [`Comparison`], which adds a revision or class
//! contrast, a calibration on host `h1`, a safety manifest over the hosts and volumes and seeded
//! blocks of fresh runs to a [`Campaign`]; [`run_report`] judges it under a passing hit gate.

use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::sync::LazyLock;

use crate::json::{self, Object, Value};
use crate::measurement_frame::binding::tests::COMMIT;
use crate::measurement_frame::campaign::campaign_id;
pub(crate) use crate::measurement_frame::measure_support::HORIZON;
use crate::measurement_frame::measure_support::{self, Valued, block_members, scored};
use crate::measurement_frame::moments::median;
use crate::measurement_frame::numbers::block_contrast;
use crate::measurement_frame::records::{RecordKind, Records};
use crate::measurement_frame::records_support::{Edit, committed, object};
use crate::measurement_frame::report_support::{Campaign, Seams, at, at_mut, supported, word};
use crate::measurement_frame::test_support::items;
use crate::measurement_frame::vocabulary::{
    ENVELOPE, H, NO_PATCH, PASS, REGRESSION, TAIL, UNDECIDED,
};
use crate::text::Text;

pub(crate) const BASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

pub(crate) const PATCH: &str = NO_PATCH;

pub(crate) static READ: LazyLock<Vec<&'static str>> = LazyLock::new(|| block_members().collect());

pub(crate) const WARM: &str = "warm-takeover";

pub(crate) const IDLE: &str = "idle";

/// The cell key of [`cited_receipt`]'s rto cell, in the layout of Python's `json.dumps`.
pub(crate) static TARGET: LazyLock<String> = LazyLock::new(|| {
    format!(
        r#"["measure-{}", "{COMMIT}", "{PATCH}", "Graviton", "{WARM}", "rto", "recovery", "hardware", "h1", null, 1]"#,
        "0".repeat(16)
    )
});

pub(crate) const AA_DERIVED: &str = "control aa derived 'null' from values the campaign driver \
                                     declares, which no judge on this revision derives from their \
                                     evidence";

pub(crate) const DRIFT_DERIVED: &str = "control calibration-drift derived 'stable' from values the \
                                        campaign driver declares, which no judge on this revision \
                                        derives from their evidence";

pub(crate) fn parsed(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text} is JSON: {error:?}"))
}

fn text(value: &Value) -> Text {
    match value {
        Value::String(text) => text.clone(),
        other => panic!("a text, not {other:?}"),
    }
}

/// The id of a campaign of [`COMMIT`] under `patch` over `records`, with the `commit` and
/// `patch_sha256` of `baseline` where one is given.
pub(crate) fn campaign_id_of(records: &Records, patch: &str, baseline: Option<&Value>) -> Text {
    let digests = RecordKind::ALL.map(|kind| Text::from(records.get(kind).sha256()));
    let pair = baseline.map(|b| [at(b, "commit"), at(b, "patch_sha256")].map(text));
    campaign_id(
        [&digests[0], &digests[1], &digests[2]],
        &Text::from(COMMIT),
        &Text::from(patch),
        pair.as_ref().map(|[commit, patch]| [commit, patch]),
    )
    .expect("the id's parts are UTF-8")
}

/// The hit gate's passing result on the main revision [`BASE`], with no bound run.
pub(crate) fn passing_gate() -> (Value, Object) {
    let result = parsed(&format!(
        r#"{{"verdict": "pass", "reasons": [], "gate": {{"main": "{BASE}"}}}}"#
    ));
    (result, Object::new())
}

pub(crate) fn deciding() -> Object {
    let mut readers = Object::new();
    readers.insert(H, word(PASS));
    readers.insert(TAIL, word(PASS));
    readers
}

/// A comparison campaign over a [`Campaign`] of `records`: a `contrast`, a calibration on host
/// `h1` and an AWS safety manifest over the hosts and volumes, and seeded blocks of fresh runs
/// through [`Comparison::blocks`] or [`Comparison::full`]. Its candidate carries `patch`, and a
/// revision contrast's baseline is the unpatched commit `baseline`.
///
/// The builder of blocks numbers its runs from 1 across every call and writes each run's evidence
/// exclusively in the campaign's scratch directory, so one builder serves the campaign's whole
/// life. It borrows that directory's path for as long, so `with` leaks one copy of the path.
pub(crate) struct Comparison {
    campaign: Campaign,
    builder: measure_support::Comparison<'static>,
    seed: Value,
}

impl Deref for Comparison {
    type Target = Campaign;

    fn deref(&self) -> &Campaign {
        &self.campaign
    }
}

impl DerefMut for Comparison {
    fn deref_mut(&mut self) -> &mut Campaign {
        &mut self.campaign
    }
}

impl Comparison {
    /// A revision contrast of [`COMMIT`] under [`PATCH`] against the baseline [`BASE`].
    pub(crate) fn new(records: &Records) -> Self {
        Self::with(records, "revision", BASE, PATCH)
    }

    /// Each position's outcomes and the calibration's terms come from the committed frame.
    ///
    /// # Panics
    ///
    /// `with` panics when the frame of `records` and the committed frame have different SHA-256
    /// digests, and when the campaign's scratch directory already holds an evidence file the
    /// builder of blocks creates.
    pub(crate) fn with(records: &Records, contrast: &str, baseline: &str, patch: &str) -> Self {
        let frame = committed().0.get(RecordKind::Frame);
        assert_eq!(
            records.get(RecordKind::Frame).sha256(),
            frame.sha256(),
            "the campaign's frame is the committed frame"
        );
        let mut campaign = Campaign::new(records);
        let revision = at_mut(&mut campaign.value, "revision");
        object(revision).insert("patch_sha256", word(patch));
        let revision = revision.clone();
        let baseline = (contrast == "revision").then(|| {
            parsed(&format!(
                r#"{{"commit": "{baseline}", "patch_sha256": "{PATCH}"}}"#
            ))
        });
        let id = campaign_id_of(records, patch, baseline.as_ref());
        let directory: &'static Path = Box::leak(campaign.dir().to_path_buf().into_boxed_path());
        let mut builder = measure_support::Comparison::new(
            directory,
            frame.document(),
            &id,
            contrast,
            revision,
            baseline,
        );
        let part = builder.campaign_mut().clone();
        let fields = campaign.fields();
        for key in ["contrast", "baseline"] {
            if let Some(member) = part.get(key) {
                fields.insert(key, member.clone());
            }
        }
        fields.insert("campaign", Value::String(id.clone()));
        let safety = parsed(&format!(
            r#"{{"tag": {{"key": "campaign", "value": "{id}"}}, "owner": "owner",
                "budget_usd": 50, "host_hours": 4, "deadline": "2030-01-01T00:00:00Z",
                "teardown_on_failure": true, "preexisting": [], "resources": [], "teardown": [],
                "standing": ["i-ref", "i-h1", "vol-h1", "vol-cal"], "residue": []}}"#
        ));
        fields.insert("safety", safety);
        for key in ["calibration", "blocks"] {
            let member = part.get(key).expect("the builder holds the member");
            fields.insert(key, member.clone());
        }
        Self {
            campaign,
            builder,
            seed: Value::String(id),
        }
    }

    /// `blocks` adds `n` blocks of `kind`, `cls` and `posture` through the builder, which schedules
    /// them under the campaign id and decides their cold class by the contrast the builder took in
    /// [`Comparison::with`].
    ///
    /// # Panics
    ///
    /// `blocks` panics where the campaign's `campaign` or `contrast` member differs from the
    /// builder's.
    pub(crate) fn blocks(
        &mut self,
        kind: &str,
        n: u32,
        value: Valued<'_>,
        cls: &str,
        posture: &str,
    ) {
        assert_eq!(
            at(&self.campaign.value, "campaign"),
            &self.seed,
            "the blocks are scheduled under the campaign's id"
        );
        let contrast = self.campaign.fields().get("contrast").cloned();
        assert_eq!(
            contrast.as_ref(),
            self.builder.campaign_mut().get("contrast"),
            "the blocks take the campaign's contrast"
        );
        self.builder.blocks(kind, n, value, cls, posture);
        let Some(Value::Array(added)) = self.builder.campaign_mut().get_mut("blocks") else {
            panic!("the builder holds a list of blocks");
        };
        let added = std::mem::take(added);
        match at_mut(&mut self.campaign.value, "blocks") {
            Value::Array(blocks) => blocks.extend(added),
            other => panic!("the campaign's blocks are a list, not {other:?}"),
        }
    }

    /// `full` adds 12 null, 3 pilot and 12 held-out blocks of `cls` and posture [`IDLE`].
    pub(crate) fn full(&mut self, value: Valued<'_>, cls: &str) {
        for (kind, n) in [("null", HORIZON), ("pilot", 3), ("held-out", HORIZON)] {
            self.blocks(kind, n, value, cls, IDLE);
        }
    }

    /// `cite` writes `receipt`, or [`cited_receipt`] for `None` or an empty object, to
    /// `cited.json` in the layout of Python's `json.dumps`, sets the campaign's `target` to that
    /// file and the cell [`TARGET`], and returns the bytes written.
    pub(crate) fn cite(&mut self, receipt: Option<&Value>) -> Vec<u8> {
        let receipt = match receipt {
            Some(Value::Object(members)) if members.is_empty() => cited_receipt(),
            Some(receipt) => receipt.clone(),
            None => cited_receipt(),
        };
        let data = json::line(&receipt).into_bytes();
        let mut target = Object::new();
        target.insert("receipt", self.campaign.file("cited.json", &data));
        target.insert("cell", word(&TARGET));
        self.campaign
            .fields()
            .insert("target", Value::Object(target));
        data
    }

    /// The tolerance `ln(1 + 10 / m)` for rto at the smallest effect 10, where `m` is the median of
    /// the pilot blocks' uncensored arm A values.
    pub(crate) fn pilot_tolerance(&self) -> f64 {
        let mut values = Vec::new();
        for block in items(at(&self.campaign.value, "blocks")) {
            if *at(block, "set") == word("pilot") {
                let (_, arm_a, _) = block_contrast(block, &Text::from("rto"), None, &word("lower"))
                    .expect("the pilot block's rto contrast reads")
                    .expect("the pilot block holds an rto contrast");
                values.extend(arm_a);
            }
        }
        let center = median(&values).expect("the pilot holds arm A values");
        (1.0 + 10.0 / center).ln()
    }
}

/// A measurement-frame receipt of the campaign `measure-0000000000000000` that holds the judged
/// rto cell [`TARGET`].
pub(crate) fn cited_receipt() -> Value {
    let mut cell = Object::new();
    cell.insert("verdict", word("inconclusive"));
    let mut cells = Object::new();
    cells.insert(TARGET.as_str(), Value::Object(cell));
    let mut receipt = Object::new();
    receipt.insert("envelope", ENVELOPE.clone());
    receipt.insert("campaign_sha256", word(&"e".repeat(64)));
    receipt.insert("campaign", word(&format!("measure-{}", "0".repeat(16))));
    receipt.insert("cells", Value::Object(cells));
    Value::Object(receipt)
}

pub(crate) fn entry<'a>(section: &'a Value, member: &str, cls: &str, posture: &str) -> &'a Value {
    at(at(at(at(section, "bounds"), cls), posture), member)
}

/// `document` defaults to the manifest of [`supported`].
///
/// # Panics
///
/// `run_report` panics where the report refuses the campaign.
pub(crate) fn run_report(
    campaign: &mut Comparison,
    records: &Records,
    log: &Value,
    document: Option<&Value>,
) -> Value {
    let document = document.cloned().unwrap_or_else(supported);
    let seams = Seams::default().holding(records).pair(passing_gate());
    campaign
        .report(log, &document, seams)
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"))
}

pub(crate) fn scored_campaign(
    value: Valued<'_>,
    policy: Edit<'_>,
    strata: &[&str],
) -> (Comparison, Records, Value) {
    let (records, log) = scored(policy, strata);
    let mut campaign = Comparison::new(&records);
    campaign.full(value, WARM);
    campaign.cite(None);
    (campaign, records, log)
}

/// A fault `reason` withholds the regression verdict: rto still bounds as a regression and the
/// ticket reads [`UNDECIDED`] naming `reason`.
pub(crate) fn assert_withheld(receipt: &Value, reason: &str) {
    let ticket = at(at(receipt, "comparison"), "ticket");
    assert_eq!(
        at(at(ticket, "members"), &format!("{WARM}/{IDLE}/rto")),
        &word(REGRESSION)
    );
    assert_eq!(at(ticket, "verdict"), &word(UNDECIDED));
    let reasons = items(at(ticket, "reasons"));
    assert!(
        reasons.contains(&word(reason)),
        "{reason:?} stands in {reasons:?}"
    );
}
