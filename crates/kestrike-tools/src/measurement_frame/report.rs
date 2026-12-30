//! [`report`] judges a measurement campaign into its report receipt under the committed records, a
//! decoded value that [`crate::hit_gate::render`] writes as the receipt's text.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::binding::{demote, hit_gate};
use super::bound::{index, object, texts};
use super::campaign::{admit_hosts, campaign_id, check_shape, registration, unregistered};
use super::cell::{Summarized, judge_cell};
use super::check::check;
use super::columns::{columns, frame_gaps, frame_term, hardware_gaps, identity_values};
use super::controls::controls;
use super::level::level;
use super::measure::{Derived, list, measure, word};
use super::policy::outcome;
use super::records::{RecordKind, Records, evidence_problem, pin};
use super::repository::{Sources, held_show, own_commit};
use super::samples::per_request;
use super::values::VALUES;
use super::verdict::{DECLARED, authority_gaps, bound_verdict, cited, term};
use super::vocabulary::{
    CLASSES, DERIVED, ENVELOPE, FAMILY, HEADER, IDENTITY, KINDS, LAST_TARGETLESS, NO_PATCH,
    RECORDS_PATH, REGRESSION, SIZING,
};
use crate::hit_gate::judgment::reason;
use crate::hit_gate::{Kind, Lane, ObligationIds, Refusal, parse, worst};
use crate::json::{self, Integer, Object, Value};
use crate::python::{equal, hexdigest, repr, str_of, truthy};
use crate::text::{Text, text};

/// A blob at a campaign's commit and a repository path, as [`held_show`] reads it from `sources`:
/// the read refuses a commit that does not resolve to itself as a commit, ahead of the blob.
pub(super) type Held<'h> =
    dyn FnMut(&Sources, &Text, &Text) -> Result<Option<Vec<u8>>, Refusal> + 'h;

/// Whether an id resolves to itself as a commit, as [`own_commit`] asks Git from `sources`. The
/// report asks it for a campaign's baseline, where it is the report's one read.
pub(super) type Own<'o> = dyn FnMut(&Sources, &Text) -> Result<(), Refusal> + 'o;

/// The hit gate's result and bound runs for the campaign's `hit_gate` reference, its commit and its
/// admitted hosts, as [`hit_gate()`] returns them.
pub(super) type Binding<'b> =
    dyn Fn(Option<&Value>, &Value, &Object) -> Result<(Value, Object), Refusal> + 'b;

/// The summaries of one samples file, with the arguments of [`per_request`] in its order.
pub(super) type Reader<'r> = dyn Fn(
        &[u8],
        &Text,
        &Value,
        &Value,
        f64,
    ) -> Result<BTreeMap<&'static str, (Object, Vec<Text>)>, Refusal>
    + 'r;

const UNESTABLISHED: &str = "the campaign's registration or id is unestablished, so the hit \
                             gate's samples bind nothing and its verdict decides nothing";

const FAULTED: &str = "the campaign's header or controls are unestablished, so the hit gate's verdict decides nothing";

/// `UNHELD` is the refusal where the second held read of the policy record returns `Ok(None)`.
const UNHELD: &str = "the campaign's policy record is not JSON: the JSON object must be str, \
                      bytes or bytearray, not NoneType";

/// `report` returns the report receipt of `campaign` under `records`, `log` and the manifest
/// `document`, or the first refusal of its checks.
///
/// Every receipt holds `envelope`, `frame`, `statistics`, `policy`, `records`, `manifest_sha256`,
/// `campaign_sha256`, `judge_sha256`, `campaign`, `open`, `reasons` and `verdict`. After the
/// applicable checks pass, a campaign without a policy pin reads `exploratory`, and one under
/// another policy pin than the records' reads `inconclusive` with its provenance reasons or
/// `retained`; these three receipts hold those members alone. A campaign under the records' policy
/// gets the full receipt, whose verdict can read `inconclusive` too: it adds `cells`, `outcomes`,
/// `hosts`, `hit_gate`, `columns`, `ranking` and `sizing`, and `comparison` for a campaign with a
/// contrast. `hit_gate` is the binding's result with the report's demotions. For a revision
/// contrast, `report` judges the `ticket` in `comparison` from the binding's undemoted result.
///
/// `report` derives the id of a campaign that names a policy with [`campaign_id`], whatever the
/// campaign's own `campaign` member holds, and a campaign it judges under the records' policy has
/// every block's order seeded with that id. Where the campaign's policy pin names a version above
/// `LAST_TARGETLESS`, the last version whose ids leave the target out, the id also takes the class,
/// the field and the projected stratum of the cell key its `target` names, where that key names a
/// term: the test [`cited`] applies to the form of those three words of a cited cell's key. Those
/// three parts are all that the id takes from the target, and the id takes them whether or not the
/// target resolves. For such a campaign [`cited`] resolves the target on further conditions, which
/// give the id nothing: the cited receipt's entry for the cell holds one of the four evidence
/// kinds, the key names the receipt's campaign as a nonempty text, and the frame of `records`
/// defines the key's field, as a field or as a stage, does not exclude the key's class for it
/// (`comparison.row_classes` does not name the field without the class, and the field is no
/// warm-only one under the cold class) and admits the entry's kind and the key's evidence word
/// under it, as [`cited`] states. The pin decides the id's form,
/// whatever policy
/// `records` hold, so a later policy alone leaves a campaign's id as it was; a build that changes
/// which strata are phases can change it. A pin whose version differs from the one the policy record
/// at the campaign's commit states is a reason of the receipt, and so is a pin above
/// `LAST_TARGETLESS` over a record that states none, so neither campaign reads `retained`. The
/// derivation reads the key from the campaign and opens no receipt. A
/// citation problem is a reason of the ticket of a revision contrast judged under the records'
/// policy, and there the key still gives the id its words. The seeded order is held against the
/// order in which the campaign lists its blocks, which is the driver's declaration: a block listed
/// in another order is a reason of the comparison, and blocks in the seeded order do not show that
/// they ran in it.
///
/// A campaign whose policy pin names a version above `LAST_TARGETLESS` and that names a target
/// stands only where its commit registers that target's term. `unregistered` of the campaign
/// module reads the record from the commit's tree, and the module's documentation states its
/// form: a commit that holds no such record, a refused read of it, a record off its form and a
/// record of another term are each a reason of the receipt, also for a target whose key names no
/// term. A campaign that draws such a reason does not read `retained`; judged under the records'
/// policy, the reason withholds the ticket's verdict, demotes the hit gate's result and binds no
/// gate samples, as an unestablished registration does. The tree so fixes at most one term for
/// such a campaign, and a campaign that names another term there draws that reason also where
/// its whole blocks are relisted in the order the other term's id seeds. The registered term can
/// be one the commit inherits and no choice made anew, and it dates neither the commit nor the
/// blocks. A
/// second commit that registers the other term gives no such reason; the ticket of a campaign
/// there leaves H undecided without gate runs of that commit, since the binding takes a gate's
/// verdict for the candidate the gate judged alone. A campaign with no target, and one whose pin
/// names a version at or below `LAST_TARGETLESS`, reads no such record.
///
/// A campaign's `revision.commit` and, for a revision contrast, its `baseline.commit` are each held
/// to a commit's own id, in the checkout of `sources`. What the check gates: the credit of a
/// record at the revision, `retained`, a decided
/// ticket, the hit gate's samples and the naming of one build as both arms. Under the records'
/// policy the comparison's bounds and member verdicts are still computed from the two arms as the
/// campaign writes them, also behind a refusal. The campaign's shape admits each id by its
/// spelling, the forty hexadecimal digits of a SHA-1 object id, which the id of an annotated tag
/// has too, and Git peels a tag that ends at a commit to that commit. Each read at the revision
/// is [`held_show`], which refuses an id that Git resolves to another commit and one it resolves
/// to none; the baseline takes one call of [`own_commit`], the report's one read there, ahead of
/// the derivation of the campaign id, for every campaign that names a policy and a baseline,
/// whatever reasons the registration gave. A refusal at the revision opens the registration's
/// reason, and above `LAST_TARGETLESS` with a target the registered target's as well; a refusal
/// at the baseline opens a reason that ends `, so the campaign's baseline is unestablished`. The
/// reasons stand in the receipt in this order: the registration's, the baseline's, the campaign
/// id's, the registered target's, and the held policy version's, which arises only under another
/// policy pin than the records' and only where the registration gave none: a held record that
/// states another version than the pin's, or none under a pin above `LAST_TARGETLESS`. Under
/// another policy pin each of them withholds `retained`. Under the records' policy each of the
/// first four leaves a revision contrast's ticket undecided, demotes the hit gate's result and
/// binds no gate samples, as an unestablished registration does. The comparison names both arms
/// as the campaign writes them, and it names one build run as both arms only where two equal
/// arms are a commit's own id. A clone that lacks the baseline's commit, as a shallow clone of
/// the candidate does, gives the baseline's reason, so a report of a revision contrast needs both
/// commits in its clone. An id that passes is the id of a commit of that checkout and no more:
/// nothing states when the commit was made, and the build of each arm is the campaign's
/// declaration, which no check ties to a block.
///
/// `records` and `log` are what [`load`](super::load) returns; `document` is a manifest that passed
/// the whole-manifest check of [`read_document`](crate::hit_gate::read_document) and the hit gate's
/// [`check`](crate::hit_gate::check), and `manifest_sha256` is the SHA-256 of its bytes.
/// `campaign_sha256` and `judges.frame`
/// stand in the receipt as given, the second as `judge_sha256`, and `ids`, `lane` and
/// `judges.hit_gate` reach the hit gate's judgment through [`hit_gate()`]. `log`, `campaign` and
/// `document` must satisfy the JSON reader's nesting limit of [`json::MAX_DEPTH`] levels.
///
/// The root of `sources` is an absolute, resolved path, as [`check`] requires. [`check`] can start
/// Git, the lister's build and the lister of `sources`, and [`held_show`] starts
/// Git for each record at the campaign's commit and, for a campaign that names a target under a
/// pin above `LAST_TARGETLESS`, for one more path there, the registered target's; [`own_commit`]
/// starts it once more for the baseline of a revision contrast that names a policy. The caller is
/// each child's only waiter until it is
/// reaped: `SIGCHLD` stays at its default disposition or at a handler without `SA_NOCLDWAIT`, and
/// `SIGPIPE` stays ignored until the call returns. `sources` sets the time limit of each
/// Cargo and lister child and of Git's listing of the tracked files, counted from its spawn
/// (default: 600 seconds; a limit past what `Instant`
/// holds sets no deadline), and the byte limit of each blob [`held_show`] reads and of each source
/// file and each Cargo manifest of the working tree that [`check`] reads. `report` waits with
/// no bound to reap a child killed at its limit, and the Git children of [`held_show`] and
/// [`own_commit`] run with no
/// time limit, so the
/// whole call has no bound on its runtime. `report` reads the evidence files the campaign names and
/// the files [`check`] reads.
///
/// # Errors
///
/// On every path: a refusal of [`check`] or [`check_shape`], and a pin outside the log's list of its
/// kind. For a campaign that names a policy: a missing frame, statistics or revision; a revision
/// contrast without a baseline, or a baseline or a target on a campaign without a revision contrast;
/// blocks, a calibration or a safety manifest without a contrast. Under another policy pin than the
/// records', where [`registration`] gives no reason: a refusal of the second held read of the policy
/// record, a read returning `Ok(None)`, a second read whose SHA-256 is not the campaign's policy
/// pin (`commit <commit> does not hold policy version <version> at the report's second read of
/// its record: its SHA-256 is <found>, not the campaign's <pin>`), invalid JSON, a non-object
/// value, or an object naming another frame or statistics. [`registration`] hashes each record it
/// reads and keeps no bytes, so the second read is held to the pin before it is parsed, and
/// `retained` rests on bytes of the pinned digest. Under the records' policy: another frame or
/// statistics pin, header
/// keys other than those of [`HEADER`], and a refusal of the binding. The held policy record is
/// invalid JSON where it nests past [`json::MAX_DEPTH`] levels or holds an integer of more than
/// 4,300 digits (`json::MAX_INTEGER_DIGITS`).
///
/// `report` returns the faults of its callees, with two exceptions: a fault of [`per_request`]
/// becomes the cell's reason, and a refusal or a fault that the hit gate's judgment meets while it
/// admits a gate cell's scheduled runs, checks them against one another and judges the cell, a
/// fault of `lane` among them, becomes that gate cell's reason in
/// `hit_gate.gate.cells`. Among the callees' faults is that of [`campaign_id`] for a target's key
/// that names a term and whose field or stratum holds a lone surrogate, under a policy pin above
/// `LAST_TARGETLESS`. Among them too is the [`Refusal::unfit`] of [`identity_values`], where the
/// decode of a cell key fails a reservation: the marked fault with an empty sentence that the parse
/// of a campaign file's JSON gives for a failed reservation. It is returned for the target's key
/// under a policy pin above `LAST_TARGETLESS`, ahead of the id and of every receipt behind it, a
/// `retained` one included; for the cited cell's key in [`cited`]; and for a judged cell's key in
/// [`columns`] and in the sizing hand-off. A key that is no JSON names no cell, unless its parse
/// fails a reservation ahead of the syntax error: the failed reservation outranks it, as
/// `identity_values` states. `report` faults
/// where a member it reads is missing or of another type than
/// the shape check admits; a header value off its type is a reason of the receipt. A fault while reading a
/// control's evidence or a cell's samples ends the report, and so do a fault of the held read of
/// the target a commit registers, the [`Refusal::unfit`] of that record's parse and a fault of the
/// check of the baseline's id, a Git that does not start among them. A refused read
/// of a record in [`registration`], of the registered target in `unregistered`, of a control's
/// evidence or of a cell's samples, a refused check of the baseline's id, and a refusal of
/// [`per_request`], are reasons of the receipt or of its cell, and the binding and [`cited`] write
/// the problems of their references as reasons.
#[allow(clippy::too_many_arguments)]
pub fn report(
    sources: &mut Sources,
    records: &Records,
    log: &Value,
    campaign: &Value,
    campaign_sha256: &Text,
    document: &Value,
    manifest_sha256: &Text,
    ids: &ObligationIds,
    lane: &Lane<'_>,
    judges: Judges<'_>,
) -> Result<Value, Refusal> {
    let binding = |reference: Option<&Value>, commit: &Value, hosts: &Object| {
        hit_gate(
            reference,
            commit,
            hosts,
            document,
            manifest_sha256,
            ids,
            lane,
            judges.hit_gate,
        )
    };
    let mut held = held_show;
    let mut own = own_commit;
    report_with(
        sources,
        records,
        log,
        campaign,
        Named {
            campaign_sha256,
            document,
            manifest_sha256,
            judge_sha256: judges.frame,
        },
        &mut held,
        &mut own,
        &binding,
        &per_request,
    )
}

/// The two judges' SHA-256 digests that the caller of [`report`] holds, each as lowercase
/// hexadecimal.
#[derive(Clone, Copy, Debug)]
pub struct Judges<'a> {
    /// The measurement frame judge's digest, which the report's receipt writes as `judge_sha256`.
    pub frame: &'a Text,
    /// The hit gate judge's digest, which the gate's receipt writes as `judge_sha256`: where the
    /// campaign's `hit_gate` file is judged, it stands in the report's receipt as
    /// `hit_gate.gate.judge_sha256` and is part of the bytes of the gate's whole receipt, which
    /// `hit_gate.receipt_sha256` digests.
    pub hit_gate: &'a Text,
}

/// The digests and the manifest a receipt names.
struct Named<'n> {
    campaign_sha256: &'n Text,
    document: &'n Value,
    manifest_sha256: &'n Text,
    judge_sha256: &'n Text,
}

fn refused(sentence: impl Into<Text>) -> Refusal {
    Refusal::refused(sentence.into())
}

fn listed(items: &Value, item: &Value, what: &str) -> Result<bool, Refusal> {
    Ok(list(items, what)?.iter().any(|found| equal(found, item)))
}

fn ended(mut receipt: Object, verdict: &str, reasons: &[Text]) -> Value {
    receipt.insert("reasons", texts(reasons));
    receipt.insert("verdict", Value::String(Text::from(verdict)));
    Value::Object(receipt)
}

/// `header_faults` returns the faults of the campaign's `header` and the qualification's offered
/// rate. The faults stand in three groups: each non-null value off its type, in the header's
/// order; each non-null value that differs from a non-null value of the frame's envelope, in the
/// envelope's order; and a non-null rate that differs from a non-null offered rate.
///
/// # Errors
///
/// A refusal with the sorted keys of [`HEADER`] where `header` is no object of exactly those keys.
/// A fault where the frame holds no envelope object, where the envelope names a key the header
/// lacks, or where the qualification holds no `offered_rate`.
fn header_faults<'q>(
    header: &Value,
    frame: &Value,
    qualification: &'q Value,
) -> Result<(Vec<Text>, &'q Value), Refusal> {
    let keys = match &*HEADER {
        Value::Object(keys) => keys,
        _ => unreachable!("HEADER is an object of the header's keys"),
    };
    let header_fields = match header {
        Value::Object(members)
            if members.len() == keys.len()
                && members.iter().all(|(key, _)| keys.get_text(key).is_some()) =>
        {
            members
        }
        _ => {
            let mut sorted: Vec<&Text> = keys.iter().map(|(key, _)| key).collect();
            sorted.sort();
            let sorted = sorted.into_iter().cloned().map(Value::String).collect();
            return Err(refused(text!(
                "the campaign header keys are not ",
                repr(&Value::Array(sorted))
            )));
        }
    };
    let mut faults = Vec::new();
    for (key, value) in header_fields.iter() {
        let test = key.to_str().and_then(|key| VALUES.get(key));
        let test = test.unwrap_or_else(|| unreachable!("VALUES tests each key of HEADER"));
        if !matches!(value, Value::Null) && !test(value) {
            faults.push(text!("header ", key, " ", repr(value), " is off its type"));
        }
    }
    for (key, value) in object(index(frame, "frame", "envelope")?, "frame's envelope")?.iter() {
        let stated = header_fields
            .get_text(key)
            .ok_or_else(|| Refusal::fault(text!("the campaign header holds no ", key)))?;
        if !matches!(value, Value::Null) && !matches!(stated, Value::Null) && !equal(stated, value)
        {
            faults.push(text!(
                "header ",
                key,
                " is not the envelope's ",
                str_of(value)
            ));
        }
    }
    let offered = index(qualification, "qualification", "offered_rate")?;
    let rate = index(header, "campaign header", "rate")?;
    if !matches!(offered, Value::Null) && !matches!(rate, Value::Null) && !equal(rate, offered) {
        faults.push(text!(
            "header rate ",
            str_of(rate),
            " is not the qualification's offered rate ",
            str_of(offered)
        ));
    }
    Ok((faults, offered))
}

/// Each cell key uses these report-wide inputs: the campaign's derived id, its commit and patch,
/// the header's `n_max` and the evidence kinds `n_max` applies to.
struct Identified<'i> {
    campaign: &'i Text,
    commit: &'i Value,
    patch: &'i Text,
    n_max: &'i Value,
    n_max_kinds: &'i Value,
}

impl Identified<'_> {
    /// `key` is the receipt's key of `cell`: [`json::line`] of the values of [`IDENTITY`] in its
    /// order. `host` is the admission of the host the cell names, or `None` for an undeclared host,
    /// whose family reads `undeclared`. A cell's own header `n_max` replaces the campaign's, and a
    /// cell of an evidence kind outside `n_max_kinds` holds a null `n_max`.
    ///
    /// # Errors
    ///
    /// `key` returns a fault if `cell`, present `samples`, or a supplied host admission has a
    /// non-object value. It checks a present cell header's object type only when `n_max_kinds`
    /// includes the cell's evidence kind. `key` also returns a fault if `cell` lacks `evidence` or
    /// an `IDENTITY` field that `key` reads directly from `cell`.
    fn key(&self, cell: &Value, host: Option<&Value>) -> Result<Text, Refusal> {
        let at = |key: &str| index(cell, "cell", key);
        let cell_fields = object(cell, "cell")?;
        let host_family = match host {
            Some(admission) => object(admission, "host's admission")?.get("cpu_family"),
            None => None,
        };
        let applies = listed(self.n_max_kinds, at("evidence")?, "header's evidence kinds")?;
        let held_n_max = if applies {
            match cell_fields.get("header") {
                Some(own) => object(own, "cell's header")?
                    .get("n_max")
                    .unwrap_or(self.n_max),
                None => self.n_max,
            }
        } else {
            &Value::Null
        };
        let samples_sha256 = match cell_fields.get("samples") {
            Some(samples) => object(samples, "cell's samples")?.get("sha256"),
            None => None,
        };
        let mut values = Vec::with_capacity(IDENTITY.len());
        for key in IDENTITY {
            values.push(match key {
                "campaign" => Value::String(self.campaign.clone()),
                "commit" => self.commit.clone(),
                "patch_sha256" => Value::String(self.patch.clone()),
                "cpu_family" => host_family
                    .cloned()
                    .unwrap_or_else(|| Value::String(Text::from("undeclared"))),
                "samples_sha256" => samples_sha256.cloned().unwrap_or(Value::Null),
                "n_max" => held_n_max.clone(),
                key => at(key)?.clone(),
            });
        }
        Ok(Text::from(json::line(&Value::Array(values))))
    }
}

/// `report_with` is [`report`] with the held read, the check of the baseline's id, the binding and
/// the samples reader its caller passes.
#[allow(clippy::too_many_arguments)]
fn report_with(
    sources: &mut Sources,
    records: &Records,
    log: &Value,
    campaign: &Value,
    named: Named<'_>,
    held: &mut Held<'_>,
    own: &mut Own<'_>,
    binding: &Binding<'_>,
    reader: &Reader<'_>,
) -> Result<Value, Refusal> {
    let [frame, statistics, policy] = RecordKind::ALL.map(|kind| records.get(kind).document());
    let document = named.document;
    let qualification = index(document, "manifest", "qualification")?;
    let open = check(sources, records, log, qualification, None)?;
    check_shape(campaign)?;
    let fields = object(campaign, "campaign")?;
    let get = |key: &str| fields.get(key).unwrap_or(&Value::Null);
    let mut receipt = Object::new();
    receipt.insert("envelope", ENVELOPE.clone());
    for kind in KINDS {
        receipt.insert(kind, get(kind).clone());
    }
    let mut pins = Object::new();
    for kind in RecordKind::ALL {
        pins.insert(kind.name(), pin(records, kind)?);
    }
    receipt.insert("records", Value::Object(pins));
    for (key, digest) in [
        ("manifest_sha256", named.manifest_sha256),
        ("campaign_sha256", named.campaign_sha256),
        ("judge_sha256", named.judge_sha256),
    ] {
        receipt.insert(key, Value::String(digest.clone()));
    }
    receipt.insert("campaign", get("campaign").clone());
    receipt.insert("open", texts(&open));
    receipt.insert("reasons", Value::Array(Vec::new()));
    for kind in KINDS {
        let pinned = get(kind);
        if !matches!(pinned, Value::Null)
            && !listed(
                index(log, "revision log", kind)?,
                pinned,
                "revision log's entries",
            )?
        {
            return Err(refused(text!(
                "the campaign names ",
                kind,
                " ",
                str_of(pinned),
                ", which the revision log does not hold"
            )));
        }
    }
    if matches!(get("policy"), Value::Null) {
        let unpolicied =
            Text::from("the campaign names no policy version, so it counts for nothing");
        return Ok(ended(receipt, "exploratory", &[unpolicied]));
    }
    if KINDS.iter().any(|kind| matches!(get(kind), Value::Null)) || fields.get("revision").is_none()
    {
        return Err(refused(
            "a campaign naming a policy names no frame, statistics or revision",
        ));
    }
    let contrast = get("contrast");
    let revision_contrast = matches!(contrast, Value::String(kind) if *kind == "revision");
    if fields.get("baseline").is_some() != revision_contrast
        || fields.get("target").is_some() && !revision_contrast
    {
        return Err(refused(
            "a revision contrast names a baseline and may cite a target; no other campaign names \
             either",
        ));
    }
    let contrasted = !matches!(contrast, Value::Null);
    if !contrasted
        && ["blocks", "calibration", "safety"]
            .iter()
            .any(|key| fields.get(key).is_some())
    {
        return Err(refused(
            "blocks, a calibration and a safety manifest belong to a campaign that declares a \
             contrast",
        ));
    }
    let registered = registration(campaign, |commit: &Text, path: &Text| {
        held(sources, commit, path)
    })?;
    let revision = get("revision");
    let commit_value = index(revision, "revision", "commit")?;
    let commit = word(commit_value, "revision's commit")?;
    let patch = word(
        index(revision, "revision", "patch_sha256")?,
        "revision's patch",
    )?;
    let mut digests = Vec::with_capacity(KINDS.len());
    for kind in KINDS {
        digests.push(word(index(get(kind), kind, "sha256")?, "pin's sha256")?);
    }
    let baseline = match fields.get("baseline").filter(|baseline| truthy(baseline)) {
        None => None,
        Some(baseline) => Some([
            word(index(baseline, "baseline", "commit")?, "baseline's commit")?,
            word(
                index(baseline, "baseline", "patch_sha256")?,
                "baseline's patch",
            )?,
        ]),
    };
    let targeted = matches!(
        index(get("policy"), "campaign's policy", "version")?,
        Value::Integer(version) if *version > Integer::from(LAST_TARGETLESS)
    );
    let named = match fields.get("target") {
        Some(Value::Object(target)) if targeted => match target.get("cell") {
            Some(Value::String(cell)) => term(cell)?,
            _ => None,
        },
        _ => None,
    };
    // The baseline's commit is held to a commit's own id before the campaign id is derived from
    // it and before two equal arms are named one build. This lookup is the report's one read at
    // the baseline, and it shows that the checkout holds the commit.
    let unestablished = match baseline {
        None => None,
        Some([id, _]) => match own(sources, id) {
            Ok(()) => None,
            Err(refusal) if refusal.kind() == Kind::Refused => Some(text!(
                refusal.sentence(),
                ", so the campaign's baseline is unestablished"
            )),
            Err(fault) => return Err(fault),
        },
    };
    // Two written arms name one build only where the baseline is a commit's own id. Equal arms
    // are one text, and each read at the revision held that text to the same check.
    let established = unestablished.is_none();
    let expected = campaign_id(
        [digests[0], digests[1], digests[2]],
        commit,
        patch,
        baseline,
        named.as_ref().map(|term| term.words.each_ref()),
    )?;
    let mut provenance = registered.clone();
    provenance.extend(unestablished);
    if !equal(get("campaign"), &Value::String(expected.clone())) {
        provenance.push(text!(
            "the campaign id is not ",
            &expected,
            ", the one its records and revision derive"
        ));
    }
    // The check runs for each campaign that names a target under the id's rule, also where the
    // target's key names no term: no record registers such a target.
    if targeted && fields.get("target").is_some() {
        let words = named.as_ref().map(|term| term.words.each_ref());
        let read = |commit: &Text, path: &Text| held(sources, commit, path);
        provenance.extend(unregistered(commit, words, read)?);
    }
    let another_frame =
        || refused("the campaign names another frame or statistics version than its policy");
    if !equal(get("policy"), &pin(records, RecordKind::Policy)?) {
        if registered.is_empty() {
            let path = text!(RECORDS_PATH, "/policy.json");
            let Some(data) = held(sources, commit, &path)? else {
                return Err(refused(UNHELD));
            };
            // `retained` rests on the bytes the campaign pins. The registration hashed its own
            // read of this record and kept none of its bytes, so this read is hashed as well,
            // against the pin the campaign names as its policy's.
            let policy_sha256 = word(index(get("policy"), "policy", "sha256")?, "pin's sha256")?;
            let found = hexdigest(&data);
            if *policy_sha256 != found.as_str() {
                return Err(Refusal::refused(text!(
                    "commit ",
                    commit,
                    " does not hold policy version ",
                    str_of(index(get("policy"), "campaign's policy", "version")?),
                    " at the report's second read of its record: its SHA-256 is ",
                    found,
                    ", not the campaign's ",
                    policy_sha256
                )));
            }
            let policy_record = parse(&data, &Text::from("the campaign's policy record"))?;
            let pinned = |key: &str| match &policy_record {
                Value::Object(members) => equal(members.get(key).unwrap_or(&Value::Null), get(key)),
                _ => false,
            };
            if !(pinned("frame") && pinned("statistics")) {
                return Err(another_frame());
            }
            // The pin's version selects the id's form, so the held record must state it. A record
            // that states none passes under a pin at or below `LAST_TARGETLESS` alone.
            let stated = match &policy_record {
                Value::Object(members) => members.get("version"),
                _ => None,
            };
            let label = index(get("policy"), "campaign's policy", "version")?;
            let states = match stated {
                Some(stated) if equal(stated, label) => None,
                Some(stated) => Some(text!("version ", str_of(stated))),
                None => targeted.then(|| Text::from("no version")),
            };
            if let Some(states) = states {
                provenance.push(text!(
                    "commit ",
                    commit,
                    " holds a policy record that states ",
                    states,
                    ", not version ",
                    str_of(label),
                    ", so nothing shows it preceded the runs"
                ));
            }
        }
        if !provenance.is_empty() {
            return Ok(ended(receipt, "inconclusive", &provenance));
        }
        let retained = text!(
            "the campaign is registered under policy version ",
            str_of(index(get("policy"), "campaign's policy", "version")?),
            ", its commit holding the records it names; policy version ",
            str_of(index(policy, "policy", "version")?),
            " does not re-judge it, and this receipt establishes no verdict for it: whether it \
             was judged, and with what verdict, is for a receipt issued under its own version to \
             show"
        );
        return Ok(ended(receipt, "retained", &[retained]));
    }
    if !(equal(get("frame"), &pin(records, RecordKind::Frame)?)
        && equal(get("statistics"), &pin(records, RecordKind::Statistics)?))
    {
        return Err(another_frame());
    }
    let header = get("header");
    let (mut faults, offered) = header_faults(header, frame, qualification)?;
    let listed_hosts = match fields.get("hosts") {
        None => &[][..],
        Some(hosts) => list(hosts, "campaign's hosts")?,
    };
    let family = index(header, "campaign header", "cpu_family")?;
    let hosts_value = Value::Object(admit_hosts(listed_hosts, family)?);
    let hosts = object(&hosts_value, "hosts")?;
    let (section, derived): (Option<Object>, Derived) = if truthy(contrast) {
        let (section, derived) = measure(
            campaign,
            &expected,
            hosts,
            frame,
            statistics,
            policy,
            established,
        )?;
        (Some(section), derived)
    } else {
        let unreached = || (None, vec![Text::from("the campaign declares no contrast")]);
        (None, DERIVED.map(|name| (name, unreached())))
    };
    let (controlled, unjudged) = controls(campaign, &derived)?;
    faults.extend(controlled.iter().cloned());
    let mut reasons: Vec<Text> = provenance.iter().chain(&faults).cloned().collect();
    let (_, _, z) = level(statistics, policy)?;
    let reference = fields.get("hit_gate");
    let (gate_result, mut bound) = binding(reference, commit_value, hosts)?;
    let mut demoted = None;
    if !provenance.is_empty() {
        demoted = Some(demote(&gate_result, &[Text::from(UNESTABLISHED)])?);
        bound = Object::new();
    } else if !faults.is_empty() {
        demoted = Some(demote(&gate_result, &[Text::from(FAULTED)])?);
    }
    if !matches!(reference, None | Some(Value::Null)) && *patch != NO_PATCH {
        let unpatched = text!(
            "the hit gate's lane admits only an unmodified tree of the commit, so no gate run is \
             a build of patch ",
            patch,
            "; an unpatched campaign declares ",
            NO_PATCH
        );
        demoted = Some(demote(
            demoted.as_ref().unwrap_or(&gate_result),
            &[unpatched],
        )?);
        bound = Object::new();
    }
    // The ticket of a revision contrast reads the binding's result without the report's
    // demotions.
    let (h, undemoted) = match demoted {
        Some(h) => (h, revision_contrast.then_some(gate_result)),
        None => (gate_result, None),
    };
    let platforms = index(document, "manifest", "platforms")?;
    let envelope = index(frame, "frame", "envelope")?;
    let stages = object(index(frame, "frame", "stages")?, "frame's stages")?;
    let frame_fields = object(index(frame, "frame", "fields")?, "frame's fields")?;
    let mut samples = Samples {
        cache: HashMap::new(),
        reader,
        policy,
        qualification,
        z,
    };
    let listed_cells = match fields.get("cells") {
        None => &[][..],
        Some(cells) => list(cells, "campaign's cells")?,
    };
    let identified = Identified {
        campaign: &expected,
        commit: commit_value,
        patch,
        n_max: index(header, "campaign header", "n_max")?,
        n_max_kinds: index(&HEADER, "header", "n_max")?,
    };
    let mut cells = Object::new();
    let mut seen = HashSet::new();
    let admissions: HashMap<&Text, &Value> = hosts.iter().map(|(id, entry)| (id, entry)).collect();
    for cell in listed_cells {
        let at = |key: &str| index(cell, "cell", key);
        let entry = match at("host")? {
            Value::String(host) => admissions.get(host).copied(),
            _ => None,
        };
        let identity = identified.key(cell, entry)?;
        if !seen.insert(identity.clone()) {
            reasons.push(text!("cell ", identity, " repeats a run identity"));
            continue;
        }
        let term = match at("field")? {
            Value::String(field) => frame_term(stages, frame_fields, field),
            _ => None,
        };
        let judged = judge_cell(
            cell,
            term.unwrap_or(&Value::Null),
            entry.unwrap_or(&Value::Null),
            header,
            envelope,
            offered,
            platforms,
            &bound,
            |evidence: &Value, workload: &Value| samples.summarized(evidence, workload),
        )?;
        cells.insert(identity, Value::Object(judged));
    }
    drop(samples);
    let mut outcomes = Object::new();
    for (class, _) in CLASSES {
        let mut rows = Object::new();
        for member in FAMILY {
            rows.insert(
                member,
                Value::String(Text::from(outcome(policy, class, member)?)),
            );
        }
        outcomes.insert(class, Value::Object(rows));
    }
    let evidence_columns = columns(frame, header, &cells, platforms)?;
    let definition = index(frame, "frame", "comparison")?;
    let sized = index(
        index(definition, "comparison", "sizing")?,
        "sizing",
        "fields",
    )?;
    let mut sizing_cells = Vec::new();
    for (identity, _) in cells.iter() {
        let field = identity_values(identity)?
            .get("field")
            .cloned()
            .ok_or_else(|| Refusal::fault(text!("the cell key ", identity, " holds no field")))?;
        if listed(sized, &field, "sizing fields")? {
            sizing_cells.push(Value::String(identity.clone()));
        }
    }
    let mut verdicts = vec![Value::String(Text::from("inconclusive"))];
    for (_, host) in hosts.iter() {
        if !truthy(index(host, "host's admission", "admitted")?) {
            verdicts.push(Value::String(Text::from("inconclusive")));
        }
    }
    let comparison = match section {
        None => None,
        Some(mut section) => {
            let mut gaps = authority_gaps(campaign, policy, &hosts_value)?;
            gaps.extend(hardware_gaps(header, platforms)?);
            let section_reasons = match section.get_mut("reasons") {
                Some(Value::Array(found)) => {
                    found.extend(gaps.into_iter().map(Value::String));
                    found
                }
                _ => {
                    return Err(Refusal::fault(Text::from(
                        "the section holds no reasons list",
                    )));
                }
            };
            if revision_contrast {
                let (target, problem) = match cited(get("target"), targeted.then_some(frame))? {
                    Ok(target) => (Value::Object(target), None),
                    Err(problem) => (Value::Null, Some(problem)),
                };
                let drift = derived
                    .iter()
                    .find(|(name, _)| *name == "calibration-drift")
                    .map_or(&[][..], |(_, (_, why))| why.as_slice());
                let mut validity: Vec<Value> = provenance
                    .iter()
                    .chain(faults.iter().filter(|fault| !unjudged.contains(fault)))
                    .cloned()
                    .map(Value::String)
                    .collect();
                validity.extend(section_reasons.iter().cloned());
                let section_value = Value::Object(section);
                let calibration = index(&section_value, "section", "calibration")?;
                for found in list(
                    index(calibration, "calibration", "reasons")?,
                    "calibration's reasons",
                )? {
                    if !matches!(found, Value::String(found) if drift.contains(found)) {
                        validity.push(found.clone());
                    }
                }
                validity.extend(problem.map(Value::String));
                let mut uncredited = unjudged;
                uncredited.push(Text::from(DECLARED));
                uncredited.extend(frame_gaps(frame)?);
                let ticket = bound_verdict(
                    &section_value,
                    undemoted.as_ref().unwrap_or(&h),
                    &Value::Array(validity),
                    &texts(&uncredited),
                    statistics,
                    frame,
                    &target,
                )?;
                if matches!(ticket.get("verdict"), Some(Value::String(verdict)) if *verdict == REGRESSION)
                {
                    verdicts.push(Value::String(Text::from("fail")));
                }
                let Value::Object(found) = section_value else {
                    unreachable!("the section is the object measure returned");
                };
                section = found;
                section.insert("ticket", Value::Object(ticket));
            }
            section.insert("declared", Value::String(Text::from(DECLARED)));
            Some(section)
        }
    };
    verdicts.push(index(&h, "hit gate's result", "verdict")?.clone());
    for (_, entry) in cells.iter() {
        verdicts.push(index(entry, "cell's entry", "verdict")?.clone());
    }
    for (_, rows) in outcomes.iter() {
        for (_, verdict) in object(rows, "outcomes")?.iter() {
            let unscored = matches!(verdict, Value::String(found) if *found == "unscored");
            verdicts.push(if unscored {
                Value::String(Text::from("inconclusive"))
            } else {
                verdict.clone()
            });
        }
    }
    receipt.insert("reasons", texts(&reasons));
    receipt.insert("cells", Value::Object(cells));
    receipt.insert("outcomes", Value::Object(outcomes));
    receipt.insert("hosts", hosts_value);
    receipt.insert("hit_gate", h);
    receipt.insert("columns", Value::Object(evidence_columns));
    let mut ranking = Object::new();
    ranking.insert("withheld", texts(&controlled));
    receipt.insert("ranking", Value::Object(ranking));
    let mut sizing = Object::new();
    sizing.insert("owner", Value::String(Text::from(SIZING)));
    sizing.insert("cells", Value::Array(sizing_cells));
    receipt.insert("sizing", Value::Object(sizing));
    if let Some(section) = comparison {
        receipt.insert("comparison", Value::Object(section));
    }
    receipt.insert("verdict", Value::String(Text::from(worst(&verdicts))));
    Ok(Value::Object(receipt))
}

/// `Samples` caches the reader's first result for each samples digest within one report.
struct Samples<'s> {
    cache: HashMap<Text, Summarized>,
    reader: &'s Reader<'s>,
    policy: &'s Value,
    qualification: &'s Value,
    z: f64,
}

impl Samples<'_> {
    /// `summarized` checks `reference` with [`evidence_problem`] on every call, ahead of the digest
    /// cache. On an evidence problem, `summarized` returns `(None, vec![problem])` and leaves the
    /// cache unchanged. On a cache hit, `summarized` returns the cached result for `sha256`. The
    /// digest alone keys the cache: each cell passes the workload of the one run that the report's
    /// bound runs hold for its samples digest, so every call under one digest passes one workload. On a
    /// miss, `workload` must be a text, and `summarized` caches the reader's result: each field's
    /// summary paired with that field's reasons, with an empty list of reasons, or, where the reader
    /// refuses or faults, no summary and that refusal's reason. `summarized` faults where
    /// [`evidence_problem`] faults and, on a miss, where `workload` is no text.
    fn summarized(&mut self, reference: &Value, workload: &Value) -> Result<Summarized, Refusal> {
        let data = match evidence_problem(reference, &Text::from("cell samples"))? {
            Ok(data) => data,
            Err(problem) => return Ok((None, vec![problem])),
        };
        let digest = word(
            index(reference, "cell's samples", "sha256")?,
            "samples' sha256",
        )?;
        if let Some(kept) = self.cache.get(digest) {
            return Ok(kept.clone());
        }
        let workload = word(workload, "bound run's workload")?;
        let found = match (self.reader)(&data, workload, self.policy, self.qualification, self.z) {
            Ok(summaries) => {
                let mut pairs = Object::new();
                for (field, (summary, reasons)) in summaries {
                    pairs.insert(
                        field,
                        Value::Array(vec![Value::Object(summary), texts(&reasons)]),
                    );
                }
                (Some(pairs), Vec::new())
            }
            Err(refusal) => match reason(&refusal) {
                Value::String(sentence) => (None, vec![sentence]),
                _ => unreachable!("a refusal's reason is a text"),
            },
        };
        self.cache.insert(digest.clone(), found.clone());
        Ok(found)
    }
}

/// `report_by` is [`report`] with the held read, the check of the baseline's id, the binding and
/// the samples reader its caller passes. It writes `judge_sha256` into the receipt as the frame
/// judge's digest, and the caller supplies the gate's digest through `binding`, which gives the
/// hit gate's result.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(super) fn report_by(
    sources: &mut Sources,
    records: &Records,
    log: &Value,
    campaign: &Value,
    campaign_sha256: &Text,
    document: &Value,
    manifest_sha256: &Text,
    judge_sha256: &Text,
    held: &mut Held<'_>,
    own: &mut Own<'_>,
    binding: &Binding<'_>,
    reader: &Reader<'_>,
) -> Result<Value, Refusal> {
    let named = Named {
        campaign_sha256,
        document,
        manifest_sha256,
        judge_sha256,
    };
    report_with(
        sources, records, log, campaign, named, held, own, binding, reader,
    )
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "report_blocks_tests.rs"]
mod blocks_tests;

#[cfg(test)]
#[path = "report_comparison_support.rs"]
pub(crate) mod comparison_support;

#[cfg(test)]
#[path = "report_authority_tests.rs"]
mod authority_tests;
