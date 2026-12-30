//! The report cases judge campaigns that [`Campaign`] writes into a scratch directory of its own,
//! under the committed manifest and records, with the frame's sources planted by [`Tree`].

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use super::binding::hit_gate;
use super::binding::tests::{COMMIT, file, host, hosts};
use super::campaign::campaign_id;
use super::frame_support::{Tree, written};
use super::records::{RecordKind, Records, canonical, pin};
use super::records_support::{build, committed, object};
use super::report::{Binding, Held, Judges, Own, Reader, report_by};
use super::samples::per_request;
use super::samples_support::samples_file;
use super::test_support::members;
use super::tracked_tree::{environ, git, output};
use super::vocabulary::{CONTROLS, NO_PATCH, RECORDS_PATH};
use crate::environ::set;
use crate::hit_gate::run_support::{IDS, JUDGE, stand_in};
use crate::hit_gate::test_support::top;
use crate::hit_gate::{Form, MANIFEST, Refusal, read_document};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

static MANIFEST_READ: LazyLock<(Value, Text)> = LazyLock::new(|| {
    let (document, digest) = read_document(&top().join(MANIFEST), Form::Path)
        .unwrap_or_else(|refusal| panic!("the committed manifest reads: {refusal}"));
    (document, Text::from(digest))
});

/// The committed manifest as [`read_document`] decodes it.
pub(crate) fn manifest() -> &'static Value {
    &MANIFEST_READ.0
}

/// The SHA-256 of the committed manifest's bytes.
pub(crate) fn digest() -> &'static Text {
    &MANIFEST_READ.1
}

pub(crate) const CAMPAIGN_SHA256: &str =
    "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";

/// The report cases use distinct digests: `GATE_JUDGE` for the hit gate judge and [`JUDGE`] for
/// the frame judge.
pub(crate) const GATE_JUDGE: &str =
    "9999999999999999999999999999999999999999999999999999999999999999";

/// `UNBOUND` holds the two reasons a cell takes where the bound run of its samples digest matches
/// its stratum and host, in the receipt's order. The cell takes them whether its samples then
/// resolve, are summarized, or are served from the report's cache.
pub(crate) const UNBOUND: [&str; 2] = [
    "no hit-gate run binds a recovery class, so the cell's class is the campaign's statement",
    "the hit gate's run identity records no platform row or CPU identity, so the cell's are the \
     campaign's statement",
];

pub(super) use super::frame_support::integer;
pub(super) use super::vocabulary::string as word;
pub(crate) use crate::hit_gate::run_support::{at, at_mut};

/// The path at which a campaign's measured commit registers its target.
pub(crate) const CLAIMED: &str = "verification/measurement/claimed-improvement.json";

/// The record that registers the term of [`TARGET`](super::report::comparison_support::TARGET),
/// whose stratum `recovery` is no phase.
pub(crate) const REGISTERED: &str =
    r#"{"class": "warm-takeover", "field": "rto", "stratum": "all"}"#;

/// `pinned` maps each record path to the bytes its pin names: the committed file's for a record
/// whose SHA-256 matches the committed record's, else [`json::dump`] of the document, whose
/// SHA-256 [`build`] pins. The map holds no file at [`CLAIMED`]: it is what the held read serves of
/// a commit that registers no target.
pub(crate) fn pinned(records: &Records) -> HashMap<Text, Vec<u8>> {
    let (committed, _) = committed();
    RecordKind::ALL
        .into_iter()
        .map(|kind| {
            let record = records.get(kind);
            let path = format!("{RECORDS_PATH}/{}.json", kind.name());
            let bytes = if record.sha256() == committed.get(kind).sha256() {
                fs::read(top().join(&path)).unwrap_or_else(|error| panic!("{path}: {error}"))
            } else {
                json::dump(record.document()).into_bytes()
            };
            (Text::from(path), bytes)
        })
        .collect()
}

/// `held` maps each record path to the bytes [`pinned`] gives it, and [`CLAIMED`] to [`REGISTERED`].
/// The record at [`CLAIMED`] is a fixture of the held read here; a case that reports over a real
/// repository commits it at that path in the campaign's own tree.
pub(crate) fn held(records: &Records) -> HashMap<Text, Vec<u8>> {
    let mut files = pinned(records);
    files.insert(Text::from(CLAIMED), REGISTERED.as_bytes().to_vec());
    files
}

/// The held read returns `Ok(Some(bytes))` for paths in `held(records)` and `Ok(None)` for other
/// paths, regardless of commit.
pub(crate) fn holding(records: &Records) -> Box<Held<'static>> {
    let files = held(records);
    Box::new(move |_, _, path| Ok(files.get(path).cloned()))
}

pub(crate) fn supported() -> Value {
    let mut document = manifest().clone();
    let row = at_mut(at_mut(&mut document, "platforms"), "x86_64-nitro-ebs");
    object(row).insert("supported", Value::Bool(true));
    document
}

pub(crate) struct Filled {
    pub(crate) document: Value,
    pub(crate) records: Records,
    pub(crate) log: Value,
}

/// `filled` returns the manifest with a declared protocol and a supported `x86_64-nitro-ebs` row,
/// and records whose frame pins that manifest's qualification, with their log.
pub(crate) fn filled() -> Filled {
    let mut document = supported();
    let q = at_mut(&mut document, "qualification");
    object(q).insert("offered_rate", integer(1000));
    let protocol = json::parse(
        r#"{"null_blocks": 2, "blocks": 2, "repeats": 1, "requests": 4000, "max_lag_us": 1000,
            "position_hits": 1000, "max_non_hits": 100, "band_coverage": 0.5,
            "tolerance_ms": {"p90": 0.05, "p99": 0.2}}"#,
    )
    .expect("the protocol is JSON");
    object(q).insert("protocol", protocol);
    let sha256 = Value::String(Text::from(canonical(q)));
    let pinned = move |frame: &mut Value| {
        object(at_mut(frame, "hit_gate")).insert("qualification_sha256", sha256.clone());
    };
    let (records, log) = build(Some(&pinned), None, None, true);
    Filled {
        document,
        records,
        log,
    }
}

/// `bind` returns a passing hit-gate result and one bound run `r` of `workload` and `phase` on the
/// client instance `host` for the samples digest of `cell`.
pub(crate) fn bind(cell: &Value, host: &str, phase: &str, workload: &str) -> (Value, Object) {
    let mut result = Object::new();
    result.insert("verdict", word("pass"));
    result.insert("reasons", Value::Array(Vec::new()));
    let mut run = Object::new();
    run.insert("run", word("r"));
    run.insert("workload", word(workload));
    run.insert("phase", word(phase));
    run.insert("client", word(host));
    let Value::String(digest) = at(at(cell, "samples"), "sha256") else {
        panic!("the cell's samples hold a text sha256");
    };
    let mut bound = Object::new();
    bound.insert(digest.clone(), Value::Object(run));
    (Value::Object(result), bound)
}

pub(crate) fn bound(cell: &Value) -> (Value, Object) {
    bind(cell, "i-h1", "idle", "request-weighted")
}

/// `only` panics unless `receipt.cells` is an object with exactly one entry.
pub(crate) fn only(receipt: &Value) -> &Value {
    let cells = members(at(receipt, "cells"));
    let [(_, cell)] = cells.iter().collect::<Vec<_>>()[..] else {
        panic!("the receipt holds one cell, not {cells:?}");
    };
    cell
}

/// An unset seam uses the held read of [`held`] for the committed records, which serves them and
/// the fixture's registered target at every commit, a check that passes every commit id as a
/// commit's own, the binding's own [`hit_gate`] under the report's manifest, or [`per_request`].
/// The fixture's commit ids name no object of a campaign's tree, so the two unset reads together
/// stand for a checkout that holds both commits; [`Campaign::published`] asks Git.
#[derive(Default)]
pub(crate) struct Seams<'s> {
    held: Option<Box<Held<'s>>>,
    own: Option<Box<Own<'s>>>,
    binding: Option<Box<Binding<'s>>>,
    reader: Option<Box<Reader<'s>>>,
}

impl<'s> Seams<'s> {
    #[must_use = "the seam applies only to the returned Seams"]
    pub(crate) fn held(
        mut self,
        held: impl FnMut(&super::Sources, &Text, &Text) -> Result<Option<Vec<u8>>, Refusal> + 's,
    ) -> Self {
        self.held = Some(Box::new(held));
        self
    }

    #[must_use = "the seam applies only to the returned Seams"]
    pub(crate) fn holding(mut self, records: &Records) -> Self {
        self.held = Some(holding(records));
        self
    }

    /// `own` sets the check of the baseline's commit id, which the report asks once for a campaign
    /// that names a policy and a baseline.
    #[must_use = "the seam applies only to the returned Seams"]
    pub(crate) fn own(
        mut self,
        own: impl FnMut(&super::Sources, &Text) -> Result<(), Refusal> + 's,
    ) -> Self {
        self.own = Some(Box::new(own));
        self
    }

    #[must_use = "the seam applies only to the returned Seams"]
    pub(crate) fn binding(
        mut self,
        binding: impl Fn(Option<&Value>, &Value, &Object) -> Result<(Value, Object), Refusal> + 's,
    ) -> Self {
        self.binding = Some(Box::new(binding));
        self
    }

    /// `pair` binds every report to `pair`, whatever reference, commit and hosts it passes.
    #[must_use = "the seam applies only to the returned Seams"]
    pub(crate) fn pair(self, pair: (Value, Object)) -> Self {
        self.binding(move |_, _, _| Ok(pair.clone()))
    }

    #[must_use = "the seam applies only to the returned Seams"]
    pub(crate) fn reader(
        mut self,
        reader: impl Fn(
            &[u8],
            &Text,
            &Value,
            &Value,
            f64,
        ) -> Result<BTreeMap<&'static str, (Object, Vec<Text>)>, Refusal>
        + 's,
    ) -> Self {
        self.reader = Some(Box::new(reader));
        self
    }
}

/// `Campaign` starts with the pins and id of `records` at [`COMMIT`] and an unpatched tree, a
/// header that matches the frame's envelope, the admitted hosts `ref` and `h1`, and each control
/// reporting its declared outcome. Its files stand in a scratch directory of its own, and
/// [`Campaign::report`] checks the records against the planted sources in its tree.
pub(crate) struct Campaign {
    scratch: Scratch,
    sources: super::Sources,
    tree: Tree,
    pub(crate) records: Records,
    pub(crate) value: Value,
}

impl Campaign {
    pub(crate) fn new(records: &Records) -> Self {
        let scratch = Scratch::new("report");
        let tree = Tree::committed(&[], &[]);
        let sources = tree.sources();
        let e_max = at(
            at(records.get(RecordKind::Frame).document(), "envelope"),
            "e_max",
        )
        .clone();
        let header = json::parse(&format!(
            r#"{{"rate": 1000, "locality": "zipf 1.1", "ticks_per_second": 1000, "b_pages": 1,
                "k_slots": 1, "s_units_per_slot": 1, "n_max": 1, "e_max": {}, "device_model": "nvme",
                "cpu_family": "Graviton", "objects_measured": 1, "always_miss_saturates": false,
                "volume_size_bytes": 1, "iops": 1, "host_sharing": "dedicated",
                "platform_row": "x86_64-nitro-ebs", "workload_sha256": "{}", "c_page": 1}}"#,
            json::line(&e_max),
            "d".repeat(64)
        ))
        .expect("the header is JSON");
        let dir = scratch.0.as_path();
        let mut value = Object::new();
        for kind in RecordKind::ALL {
            value.insert(
                kind.name(),
                pin(records, kind).expect("a record holds its version"),
            );
        }
        value.insert("campaign", Value::String(id_of(records, NO_PATCH)));
        let mut revision = Object::new();
        revision.insert("commit", word(COMMIT));
        revision.insert("patch_sha256", word(NO_PATCH));
        value.insert("revision", Value::Object(revision));
        value.insert("header", header);
        value.insert("hosts", Value::Array(hosts(dir)));
        let mut controls = Object::new();
        for (name, expected) in CONTROLS {
            let mut control = Object::new();
            control.insert("observed", word(expected));
            control.insert("evidence", file(dir, &format!("control-{name}"), b"seen\n"));
            controls.insert(name, Value::Object(control));
        }
        value.insert("controls", Value::Object(controls));
        value.insert("cells", Value::Array(Vec::new()));
        Self {
            scratch,
            sources,
            tree,
            records: records.clone(),
            value: Value::Object(value),
        }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.scratch.0
    }

    /// The top of the campaign's tree, the repository whose commits [`Campaign::commit`] makes and
    /// [`Campaign::published`] reads. The campaign's evidence stands in [`Campaign::dir`], outside
    /// it.
    pub(crate) fn root(&self) -> &Path {
        self.tree.root()
    }

    /// `commit` stages tracked changes and new unignored files in the campaign's tree, commits
    /// them and returns the commit's id. Git hashes the tree, parent, author and committer
    /// metadata, and message. Fixing the metadata and message makes the commit ID and derived gate
    /// seed repeatable for the same tree and parent.
    pub(crate) fn commit(&self) -> String {
        let root = self.tree.root();
        git(root, &["add", "--all"]);
        let mut dated = environ();
        for name in ["GIT_AUTHOR_DATE", "GIT_COMMITTER_DATE"] {
            set(&mut dated, name, "2000-01-01T00:00:00+00:00".into());
        }
        let commit = ["-c", "user.name=case", "-c", "user.email=case@example.com"]
            .into_iter()
            .chain(["commit", "--quiet", "--no-verify", "--allow-empty"])
            .chain(["-m", "the tree"])
            .collect::<Vec<_>>();
        let output = output(root, &dated, &commit);
        assert!(
            output.status.success(),
            "git commit: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let head = git(root, &["rev-parse", "HEAD"]).stdout;
        String::from_utf8(head)
            .expect("an id is UTF-8")
            .trim()
            .to_owned()
    }

    /// `commit_records` creates exclusively, at each record path of the campaign's tree, the file
    /// [`pinned`] gives for the campaign's records, commits the tree and returns the commit's id.
    /// The commit holds no file at [`CLAIMED`].
    pub(crate) fn commit_records(&self) -> String {
        for (path, bytes) in pinned(&self.records) {
            let relative = path.to_str().expect("a record path is UTF-8");
            written(&self.tree.root().join(relative), &bytes);
        }
        self.commit()
    }

    pub(crate) fn fields(&mut self) -> &mut Object {
        object(&mut self.value)
    }

    /// `file` writes `data` over the file `name` of the scratch directory and returns its reference.
    pub(crate) fn file(&self, name: &str, data: &[u8]) -> Value {
        file(self.dir(), name, data)
    }

    /// `host` returns a trusted 16-core host of family `Graviton` whose `outcome` file holds
    /// `outcome`, or the reference host's bytes for `None`, with the members of `extra` set last.
    pub(crate) fn host(
        &self,
        name: &str,
        reference: bool,
        outcome: Option<&[u8]>,
        extra: &[(&str, Value)],
    ) -> Value {
        let mut declared = host(self.dir(), name, reference);
        if let Some(bytes) = outcome {
            let written = self.file(&format!("outcome-{name}"), bytes);
            object(&mut declared).insert("outcome", written);
        }
        for (key, value) in extra {
            object(&mut declared).insert(*key, value.clone());
        }
        declared
    }

    /// `cell` appends a cell of class `warm-takeover` and stratum `idle` whose samples file
    /// `cell-<n>` holds `data`, or 4,000 hits of 700 µs for `None`, with the members of `extra`
    /// set last, and returns it.
    pub(crate) fn cell(
        &mut self,
        field: &str,
        evidence: &str,
        host: &str,
        data: Option<&[u8]>,
        extra: &[(&str, Value)],
    ) -> Value {
        let count = match at(&self.value, "cells") {
            Value::Array(cells) => cells.len(),
            other => panic!("the campaign's cells are a list, not {other:?}"),
        };
        let default;
        let bytes = match data {
            Some(given) => given,
            None => {
                default = samples_file(&[700; 4000], "hit", "request-weighted", 0, &[]);
                &default
            }
        };
        let mut built = Object::new();
        built.insert("class", word("warm-takeover"));
        built.insert("field", word(field));
        built.insert("stratum", word("idle"));
        built.insert("evidence", word(evidence));
        built.insert("host", word(host));
        built.insert("samples", self.file(&format!("cell-{count}"), bytes));
        for (key, value) in extra {
            built.insert(*key, value.clone());
        }
        let cell = Value::Object(built);
        if let Value::Array(cells) = at_mut(&mut self.value, "cells") {
            cells.push(cell.clone());
        }
        cell
    }

    pub(crate) fn hit(&mut self, data: Option<&[u8]>, extra: &[(&str, Value)]) -> Value {
        self.cell("hit_latency", "hardware", "h1", data, extra)
    }

    /// `report` judges the campaign under its own records, `log` and `document`, with the digests
    /// [`CAMPAIGN_SHA256`] and [`digest`], [`JUDGE`] as the frame judge's and [`GATE_JUDGE`] as the
    /// hit gate judge's.
    pub(crate) fn report(
        &mut self,
        log: &Value,
        document: &Value,
        seams: Seams<'_>,
    ) -> Result<Value, Refusal> {
        let Self {
            sources,
            records,
            value,
            ..
        } = self;
        judged(sources, records, log, value, document, seams)
    }

    /// `report_value` judges `value` in place of the campaign under `records`.
    pub(crate) fn report_value(
        &mut self,
        records: &Records,
        log: &Value,
        value: &Value,
        document: &Value,
        seams: Seams<'_>,
    ) -> Result<Value, Refusal> {
        judged(&mut self.sources, records, log, value, document, seams)
    }

    /// `reported` judges the campaign under the committed log and manifest and the held read of
    /// [`held`] for the committed records, whatever records the campaign was built under, and
    /// panics on a refusal.
    pub(crate) fn reported(&mut self) -> Value {
        self.report(&committed().1, manifest(), Seams::default())
            .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"))
    }

    /// `published` judges the campaign through the public [`super::report`] under its own records,
    /// `log`, `document` and `lane`, with the digests of [`Campaign::report`]; its held read is
    /// [`super::held_show`] and its check of the baseline's commit id [`super::own_commit`], both
    /// over the campaign's tree.
    pub(crate) fn published(
        &mut self,
        log: &Value,
        document: &Value,
        lane: &crate::hit_gate::Lane<'_>,
    ) -> Result<Value, Refusal> {
        self.published_under(
            log,
            document,
            digest(),
            lane,
            Judges {
                frame: &Text::from(JUDGE),
                hit_gate: &Text::from(GATE_JUDGE),
            },
        )
    }

    /// `published_under` is [`Campaign::published`] under the manifest digest `manifest_sha256`
    /// and the judge digests `judges`.
    pub(crate) fn published_under(
        &mut self,
        log: &Value,
        document: &Value,
        manifest_sha256: &Text,
        lane: &crate::hit_gate::Lane<'_>,
        judges: Judges<'_>,
    ) -> Result<Value, Refusal> {
        super::report(
            &mut self.sources,
            &self.records,
            log,
            &self.value,
            &Text::from(CAMPAIGN_SHA256),
            document,
            manifest_sha256,
            &IDS,
            lane,
            judges,
        )
    }
}

/// `judged` reports `value` through [`report_by`] over `sources` with the digests
/// [`CAMPAIGN_SHA256`] and [`digest`] and [`JUDGE`] as the frame judge's. An unset seam of `seams`
/// takes the held read of [`held`] for the committed records, a check that passes every commit id,
/// the
/// binding's [`hit_gate`] under `document`, [`digest`] and [`GATE_JUDGE`], or [`per_request`].
fn judged(
    sources: &mut super::Sources,
    records: &Records,
    log: &Value,
    value: &Value,
    document: &Value,
    seams: Seams<'_>,
) -> Result<Value, Refusal> {
    let gate = Text::from(GATE_JUDGE);
    let real = |reference: Option<&Value>, commit: &Value, hosts: &Object| {
        hit_gate(
            reference,
            commit,
            hosts,
            document,
            digest(),
            &IDS,
            &stand_in,
            &gate,
        )
    };
    let mut held = seams.held.unwrap_or_else(|| holding(&committed().0));
    let mut own = seams.own.unwrap_or_else(|| Box::new(|_, _| Ok(())));
    let binding: &Binding<'_> = match &seams.binding {
        Some(binding) => binding.as_ref(),
        None => &real,
    };
    let reader: &Reader<'_> = match &seams.reader {
        Some(reader) => reader.as_ref(),
        None => &per_request,
    };
    report_by(
        sources,
        records,
        log,
        value,
        &Text::from(CAMPAIGN_SHA256),
        document,
        digest(),
        &Text::from(JUDGE),
        held.as_mut(),
        own.as_mut(),
        binding,
        reader,
    )
}

/// The id of a campaign of `records` at [`COMMIT`] and `patch` with no baseline.
pub(crate) fn id_of(records: &Records, patch: &str) -> Text {
    id_at(records, COMMIT, patch)
}

/// The id of a campaign of `records` at `commit` and `patch` with no baseline.
pub(crate) fn id_at(records: &Records, commit: &str, patch: &str) -> Text {
    let digests = RecordKind::ALL.map(|kind| Text::from(records.get(kind).sha256()));
    campaign_id(
        [&digests[0], &digests[1], &digests[2]],
        &Text::from(commit),
        &Text::from(patch),
        None,
        None,
    )
    .expect("the id's parts are UTF-8")
}
