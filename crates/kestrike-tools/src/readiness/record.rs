//! The readiness record's vocabulary, patterns and predicates, and the check of its pins against the
//! pinned files' bytes. An array that stands for a set (the `*_KEYS` arrays, `KEYS`, and each list of
//! pairs in `GAMEDAY_BOUNDS`) holds it in code point order; every other array keeps the order in which
//! the checks read or report it. A check reads the pinned files' bytes through the [`Context`] its
//! caller builds.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;

use crate::acceptance;
use crate::classes;
use crate::gameday;
use crate::hit_gate::{self, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::EVIDENCE;
use crate::python;
use crate::text::{Piece, Text, is_space, text};

/// The subject a refusal of the readiness record names, as [`need`]'s `what`.
pub const SUBJECT: &str = "readiness record";

pub const KEYS: [&str; 12] = [
    "authority",
    "classes",
    "floors",
    "gates",
    "items",
    "kinds",
    "pins",
    "record",
    "sources",
    "unmapped",
    "version",
    "waves",
];

const _: () = assert!(EVIDENCE.len() == 4);

pub const KINDS: [&str; 7] = [
    EVIDENCE[0],
    EVIDENCE[1],
    EVIDENCE[2],
    EVIDENCE[3],
    "staging",
    "rehearsal",
    "review",
];

pub const GATE_KEYS: [&str; 3] = ["lifted", "lifts_when", "owner"];

pub const GATES: [&str; 19] = [
    "end-contract",
    "store-qualification",
    "real-path",
    "suffix-damage",
    "platform-row",
    "acceptance",
    "trace-replay",
    "models",
    "simulation",
    "monitors",
    "runbooks",
    "gamedays",
    "hardware-multi-shard",
    "fis-multi-attach",
    "attach-slots",
    "deploy-gate",
    "budgets",
    "authority",
    "evidence-age",
];

/// Each pin's key, the repository path of the file it pins, and the gate that a null pin leaves open,
/// or `None` for a file that is always pinned.
pub const PINS: [(&str, &str, Option<&str>); 6] = [
    (
        "acceptance_sha256",
        "verification/measurement/acceptance.json",
        None,
    ),
    ("hardware_profiles_sha256", hit_gate::MANIFEST, None),
    ("fis_profiles_sha256", gameday::PROFILES, None),
    ("gamedays_sha256", gameday::CATALOG, Some("gamedays")),
    (
        "runbooks_sha256",
        "docs/runbooks/failover/index.json",
        Some("runbooks"),
    ),
    (
        "alarms_sha256",
        "crates/kestrike/src/failover/report/alarms.json",
        Some("monitors"),
    ),
];

pub const OWNER_INPUTS: [&str; 3] = ["budgets", "authority", "evidence-age"];

pub const PLATFORM: &str = "aarch64-r8gb-";

pub const HARDWARE: [&str; 4] = [
    "platform-row",
    "real-path",
    "hardware-multi-shard",
    "fis-multi-attach",
];

pub const END: &str = "preserve-p4-retention-proposed";

pub const DEFERRED: [(&str, &str); 2] = [
    (
        "hardware-multi-shard",
        "the multi-shard hardware cells are deferred and this check holds no rule that judges them",
    ),
    (
        "fis-multi-attach",
        "the two-role fault-injection episode is deferred and this check holds no rule that judges it",
    ),
];

pub const FAILURE_CLASSES: [&str; 12] = [
    "FC1", "FC2", "FC3", "FC4", "FC5", "FC6", "FC7", "FC8", "FC9", "FC10", "FC11", "FC12",
];

pub const CLASS_KEYS: [&str; 6] = [
    "delegated",
    "evidence",
    "excluded",
    "failure_class",
    "meaning",
    "requirement",
];

pub const DELEGATE: &str = "acceptance";

pub const GAMEDAY: &str = "gameday";

pub const RECORD_LIMIT: u64 = 1 << 20;

pub const DELEGATED_FAILURE_CLASSES: [(&str, &str); 5] = [
    ("host-loss", "FC2"),
    ("same-host-restart", "FC1"),
    ("controller-reset", "FC1"),
    ("process-kill", "FC1"),
    ("actual-volume-loss", "FC8"),
];

pub const DOMAINS: [&str; 14] = [
    "scope-and-support",
    "slos-and-failure-semantics",
    "observability",
    "capacity-and-quotas",
    "change-and-compatibility",
    "dependencies",
    "overload-and-client-behavior",
    "degraded-modes",
    "data-protection",
    "security",
    "runbooks-and-training",
    "performance",
    "resilience-tests",
    "launch-execution",
];

pub const ITEM_KEYS: [&str; 12] = [
    "applicability",
    "class",
    "criterion",
    "domain",
    "floor",
    "gap_owner",
    "id",
    "invalidators",
    "kind",
    "max_age_days",
    "requirement",
    "source",
];

pub const FLOORS: [&str; 5] = [
    "activation",
    "safety",
    "retention",
    "wave-halt",
    "safety-alarms",
];

pub const ACTIVATION: [(&str, &str); 4] = [
    ("end-contract", "review"),
    ("store-qualification", "store"),
    ("real-path", "hardware"),
    ("suffix-damage", "review"),
];

pub const FLOOR_ITEMS: [(&str, &[(&str, &str)]); 2] = [
    ("wave-halt", &[("wave-halt", "staging")]),
    (
        "safety-alarms",
        &[
            ("safety-alarm-routing-staging", "staging"),
            ("safety-alarm-routing-production", "review"),
        ],
    ),
];

pub const INVALIDATORS: [(&str, &str); 8] = [
    (
        "revision",
        "a release revision other than the one the evidence ran on",
    ),
    (
        "manifest",
        "a change to scripts/hardware-profiles.json or scripts/fis-profiles.json",
    ),
    (
        "catalog",
        "a change to verification/obligations.json or to the alarm catalog",
    ),
    (
        "runbook",
        "a change to a runbook file or to the runbook index",
    ),
    ("format", "a change to the on-volume or wire format set"),
    ("incident", "a production incident in the item's domain"),
    ("guardrail", "a game-day guardrail that fired or changed"),
    (
        "policy",
        "a change to the owner's policy or to state outside the repository: the on-call roster, a \
         production route, a provider quota or a vendor contact",
    ),
];

pub const JOB_KINDS: [(&str, &str); 13] = [
    ("quint", "model"),
    ("tlc", "model"),
    ("kani", "model"),
    ("verus", "model"),
    ("loom", "model"),
    ("genmc", "model"),
    ("rc11", "model"),
    ("sweep", "model"),
    ("workspace", "simulation"),
    ("long-run", "simulation"),
    ("campaigns", "simulation"),
    ("search", "simulation"),
    ("search-nightly", "simulation"),
];

pub const ROLES: [&str; 2] = ["launch", "risk"];

pub const AUTHORIZATION: [&str; 8] = [
    "readiness_receipt_sha256",
    "exception_register_sha256",
    "release",
    "az",
    "color",
    "decision",
    "valid_until",
    "authority",
];

pub const INDEX: Index = Index {
    index: "failover-runbooks",
    version: 2,
};

pub const SECTION_KEYS: [&str; 2] = ["anchor", "sources"];

pub const SOURCE_KEYS: [&str; 2] = ["path", "symbol"];

pub const ACTION_KEYS: [&str; 3] = ["path", "sha256", "symbol"];

pub const ENTRY_KEYS: [&str; 12] = [
    "actions",
    "alarms",
    "file",
    "id",
    "kind",
    "limitations",
    "paths",
    "rehearsal",
    "rungs",
    "status",
    "verified_revision",
    "verified_sha256",
];

pub const SHARED: [&str; 8] = [
    "actions",
    "status",
    "verified_sha256",
    "verified_revision",
    "rungs",
    "paths",
    "limitations",
    "rehearsal",
];

pub const STATUSES: [&str; 3] = ["DRAFT", "VERIFIED", "VERIFIED WITH LIMITATIONS"];

pub const RUNGS: [&str; 3] = ["tabletop", "isolated-live", "game-day"];

pub const REHEARSAL_KEYS: [&str; 5] = ["author", "date", "executor", "record_sha256", "result"];

pub const RESULTS: [&str; 4] = ["MET", "PARTIAL", "NOT_MET", "INVALID"];

pub const VERIFIED: [(&str, bool); 2] = [("VERIFIED", false), ("VERIFIED WITH LIMITATIONS", true)];

pub const SEVERITIES: [&str; 2] = ["page", "ticket"];

pub const GAMEDAY_MODES: [(&str, &str); 14] = [
    ("GD-1", "rehearsal"),
    ("GD-2", "causal"),
    ("GD-3", "causal"),
    ("GD-4", "causal"),
    ("GD-5", "rehearsal"),
    ("GD-6", "causal"),
    ("GD-7", "causal"),
    ("GD-8", "causal"),
    ("GD-9", "causal"),
    ("GD-10", "causal"),
    ("GD-11", "tabletop"),
    ("GD-12", "rehearsal"),
    ("GD-13", "rehearsal"),
    ("GD-14", "rehearsal"),
];

pub const GAMEDAYS: [&str; 14] = [
    "GD-1", "GD-2", "GD-3", "GD-4", "GD-5", "GD-6", "GD-7", "GD-8", "GD-9", "GD-10", "GD-11",
    "GD-12", "GD-13", "GD-14",
];

pub const GAMEDAY_KEYS: [&str; 14] = [
    "claim",
    "class",
    "guardrail",
    "hypothesis",
    "id",
    "injection",
    "items",
    "judge",
    "mode",
    "not_claimed",
    "oracle",
    "prerequisites",
    "restoration",
    "runbooks",
];

pub const BUDGETS: [(&str, &str); 5] = [
    ("planned-handoff-dark-time", "s"),
    ("fresh-host-recovery-time", "s"),
    ("re-enrollment-drain", "s"),
    ("origin-load", "requests/s"),
    ("alarm-delivery-time", "s"),
];

pub const GAMEDAY_BOUNDS: [(&str, &[(&str, &str)]); 6] = [
    (
        "GD-1",
        &[
            ("planned-handoff-dark-time", "planned-handoff-staging"),
            ("re-enrollment-drain", "planned-handoff-staging"),
        ],
    ),
    (
        "GD-2",
        &[
            ("origin-load", "host-loss-multi-shard-staging"),
            ("re-enrollment-drain", "host-loss-multi-shard-staging"),
        ],
    ),
    (
        "GD-3",
        &[
            ("fresh-host-recovery-time", "owner-standby-loss-staging"),
            ("re-enrollment-drain", "owner-standby-loss-staging"),
        ],
    ),
    ("GD-5", &[("origin-load", "az-loss-return-staging")]),
    (
        "GD-7",
        &[
            ("re-enrollment-drain", "control-plane-outage-staging"),
            ("re-enrollment-drain", "reconciler-stop-staging"),
        ],
    ),
    (
        "GD-14",
        &[("alarm-delivery-time", "paging-route-drill-staging")],
    ),
];

pub const GAMEDAY_ACTIONS: [(&str, &str); 1] = [("GD-8", "aws:ebs:pause-volume-io")];

pub const RUNBOOK_INDEX: &str = "runbook index";

pub const GAMEDAY_PREREQUISITES: [(&str, u64); 14] = [
    ("GD-1", 11),
    ("GD-2", 6),
    ("GD-3", 7),
    ("GD-4", 5),
    ("GD-5", 6),
    ("GD-6", 7),
    ("GD-7", 6),
    ("GD-8", 8),
    ("GD-9", 5),
    ("GD-10", 6),
    ("GD-11", 4),
    ("GD-12", 9),
    ("GD-13", 12),
    ("GD-14", 4),
];

pub const GAMEDAY_SAFETY: [(&str, &[&str]); 11] = [
    ("GD-1", &["planned-handoff-staging-safety"]),
    ("GD-2", &["host-loss-multi-shard-staging-safety"]),
    ("GD-3", &["owner-standby-loss-staging-safety"]),
    ("GD-4", &["partition-loss-staging-safety"]),
    ("GD-5", &["az-loss-return-staging-safety"]),
    ("GD-6", &["store-outage-staging-safety"]),
    (
        "GD-7",
        &[
            "control-plane-outage-staging-safety",
            "reconciler-stop-staging-safety",
        ],
    ),
    ("GD-8", &["volume-impairment-hold-staging-safety"]),
    ("GD-10", &["attach-slots-exhausted-staging-safety"]),
    ("GD-12", &["deploy-restart-staging-safety"]),
    ("GD-13", &["rollback-refusal-staging-safety"]),
];

pub const MODE_KINDS: [(&str, &str); 3] = [
    ("causal", "staging"),
    ("rehearsal", "staging"),
    ("tabletop", "rehearsal"),
];

pub const RESTORATIONS: [&str; 3] = ["automatic", "persistent-manual", "destructive"];

pub const HOST_STOPS: [&str; 8] = [
    "GD-2", "GD-3", "GD-4", "GD-5", "GD-7", "GD-10", "GD-12", "GD-13",
];

pub const HOST_GUARD: [&str; 2] = [
    "any generation change",
    "any CreateVolume by the reconciler principal",
];

pub const TBD: &str = gameday::TBD;

pub const STANDING: [(&str, &str); 3] = [
    (
        "monitors",
        "this check judges the alarm rows' basis only; the judge grades the controls, clean twins and \
         routes from the observability and safety-alarms items",
    ),
    (
        "runbooks",
        "this check holds no inventory of operator actions, so the coverage of operator procedures \
         (item operator-procedures) is judged outside it",
    ),
    (
        "gamedays",
        "this check judges the catalog's definitions only; the judge grades the run records, which stay \
         outside the repository, and a package whose `judge` is null never reads VERIFIED, so the \
         gate's lift is contradicted until each package that grades an applicable item has an owning \
         judge",
    ),
];

pub const STANDING_PINS: [(&str, &str); 3] = [
    ("gamedays", "gamedays_sha256"),
    ("runbooks", "runbooks_sha256"),
    ("monitors", "alarms_sha256"),
];

pub const LIVE: [&str; 2] = ["isolated-live", "game-day"];

/// The head a runbook index holds beside its `sections` and `entries` lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Index {
    pub index: &'static str,
    pub version: u64,
}

static REQUIREMENT: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A(?:(takeover )?R([1-9]|1[0-2]))\z"));

static NAME: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A(?:[a-z0-9]+(-[a-z0-9]+)*)\z"));

static SLUG: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A(?:[A-Za-z0-9][A-Za-z0-9_-]*)\z"));

/// Each pattern's classes are ASCII, so a text that holds a lone surrogate matches none of them.
fn whole(pattern: &Regex, text: &Text) -> bool {
    text.to_str().is_some_and(|text| pattern.is_match(text))
}

/// Whether `text` is a requirement: `R1` to `R12`, alone or behind `takeover `.
pub fn is_requirement(text: &Text) -> bool {
    whole(&REQUIREMENT, text)
}

/// Whether `text` is a name: runs of lowercase ASCII letters and digits joined by single hyphens.
pub fn is_name(text: &Text) -> bool {
    whole(&NAME, text)
}

/// Whether `text` is a runbook slug: an ASCII letter or digit, then ASCII letters, digits, `-` and `_`.
pub fn is_slug(text: &Text) -> bool {
    whole(&SLUG, text)
}

/// `need` refuses with `malformed <what>: <message>` where `condition` is false, and builds the
/// message only then.
///
/// # Errors
///
/// A [`Kind::Refused`](crate::hit_gate::Kind::Refused) refusal where `condition` is false.
pub fn need(condition: bool, message: impl FnOnce() -> Text, what: &str) -> Result<(), Refusal> {
    acceptance::need(condition, message, what)
}

/// When `condition` is false, `need_index` evaluates `message` and returns a
/// `malformed runbook index: <message>` refusal.
pub fn need_index(condition: bool, message: impl FnOnce() -> Text) -> Result<(), Refusal> {
    need(condition, message, RUNBOOK_INDEX)
}

/// The refusal `malformed runbook index: <message>`, which [`need_index`] returns for a false
/// condition.
pub(super) fn refused_index(message: Text) -> Refusal {
    Refusal::refused(text!(acceptance::MALFORMED, RUNBOOK_INDEX, ": ", message))
}

/// Whether the keys of `object` are exactly `keys`, a list of distinct names.
pub(super) fn keyed(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
}

/// `items` in order as Python writes a list of texts: `['a', 'b']`, each text as [`Text::repr`]
/// writes it.
pub(super) fn listed<P: Piece>(items: impl IntoIterator<Item = P>) -> String {
    python::repr(&Value::Array(
        items
            .into_iter()
            .map(|item| Value::String(text!(item)))
            .collect(),
    ))
}

/// The bytes `files` holds under `key`, `None` for an absent file. A `files` that holds `key` zero
/// times or more than once is a fault.
pub(super) fn pinned_bytes<'f>(
    files: &'f [(&'static str, Option<Vec<u8>>)],
    key: &str,
) -> Result<Option<&'f [u8]>, Refusal> {
    let mut held = files.iter().filter(|(name, _)| *name == key);
    match (held.next(), held.next()) {
        (Some((_, data)), None) => Ok(data.as_deref()),
        (None, _) => Err(Refusal::fault(text!(
            "the pinned files hold no member ",
            key
        ))),
        (Some(_), Some(_)) => Err(Refusal::fault(text!(
            "the pinned files hold the member ",
            key,
            " twice"
        ))),
    }
}

/// Whether `value` is a text that holds a code point other than white space, as [`is_space`] reads it.
pub fn filled(value: &Value) -> bool {
    matches!(value, Value::String(text) if text.code_points().any(|code| !is_space(code)))
}

/// Whether `value` is an array of one member or more, each [`filled`], no two equal.
pub fn distinct_texts(value: &Value) -> bool {
    let Value::Array(items) = value else {
        return false;
    };
    let mut seen = BTreeSet::new();
    !items.is_empty()
        && items
            .iter()
            .all(|item| matches!(item, Value::String(text) if filled(item) && seen.insert(text)))
}

/// Whether `value` is the text `applicable`, or an object of exactly the members `not_applicable`,
/// [`filled`], and `approver`, null or [`filled`].
pub fn applicable(value: &Value) -> bool {
    match value {
        Value::String(text) => *text == "applicable",
        Value::Object(object) => {
            object.len() == 2
                && object.get("not_applicable").is_some_and(filled)
                && object
                    .get("approver")
                    .is_some_and(|approver| matches!(approver, Value::Null) || filled(approver))
        }
        _ => false,
    }
}

/// Whether `value` is a text that [`is_slug`] admits: the id of a runbook index entry.
pub fn runbook_slug(value: &Value) -> bool {
    matches!(value, Value::String(text) if is_slug(text))
}

/// Whether `value` is a text `YYYY-MM-DD` of ASCII digits that names a day of the years 1 to 9999.
pub fn dated(value: &Value) -> bool {
    gameday::calendar(value)
}

/// Each code point that Python 3.9.25's `str.casefold` changes under Unicode 13.0.0, in ascending order,
/// with the code points it folds to.
///
/// # Panics
///
/// The first read panics if the table fails to parse as a JSON object, `folds` is not an array of
/// pairs, or a pair fails validation: source integers fit in `u32` and strictly increase, and each
/// target array holds code points that `Text::from_code_points` accepts.
static FOLDS: LazyLock<Vec<(u32, Text)>> = LazyLock::new(|| {
    let table = json::parse(include_str!("folds_recorded.json")).expect("the folds table is JSON");
    let Value::Object(table) = table else {
        panic!("the folds table is an object");
    };
    let Some(Value::Array(folds)) = table.get("folds") else {
        panic!("the folds table holds a list of folds");
    };
    let folds: Vec<(u32, Text)> = folds
        .iter()
        .map(|fold| {
            let Value::Array(pair) = fold else {
                panic!("a fold is a list");
            };
            let [from, Value::Array(to)] = pair.as_slice() else {
                panic!("a fold is a code point and a list of code points");
            };
            let to = Text::from_code_points(to.iter().map(code_point)).expect("a code point");
            (code_point(from), to)
        })
        .collect();
    assert!(
        folds.windows(2).all(|pair| pair[0].0 < pair[1].0),
        "the folds ascend by code point"
    );
    folds
});

pub(super) fn code_point(value: &Value) -> u32 {
    match value {
        Value::Integer(code) => code.to_string().parse().expect("a code point of 32 bits"),
        _ => panic!("a code point is an integer"),
    }
}

/// `text` as the recorded interpreter's `str.casefold` gives it. A code point that Unicode assigned after
/// 13.0.0 keeps itself, so U+2C2F folds to itself.
pub fn casefold(text: &Text) -> Text {
    let mut folded = Text::new();
    for code in text.code_points() {
        match FOLDS.binary_search_by_key(&code, |(from, _)| *from) {
            Ok(at) => folded.push_text(&FOLDS[at].1),
            Err(_) => folded
                .push_code_point(code)
                .expect("a code point of a text is a code point"),
        }
    }
    folded
}

/// Handles compare under the recorded Unicode 13.0.0 folding, so a code point assigned later keeps
/// itself on both sides.
pub fn same_person(a: &Text, b: &Text) -> bool {
    let handle = |text: &Text| {
        let folded = casefold(&text.strip());
        let mention = usize::from(folded.starts_with(&Text::from("@")));
        Text::from_code_points(folded.code_points().skip(mention))
    };
    handle(a) == handle(b)
}

/// The inputs a readiness check reads beside the record. [`check_pins`] holds `files` to the record's
/// pins. The caller parses `acceptance`, `fis` and `gamedays` from the bytes `files` holds under their
/// pins, derives `acceptance_cited` from `acceptance` and `packages` from `gamedays`, and reads
/// `catalog` directly from the obligation catalog.
#[derive(Clone, Debug)]
pub struct Context {
    /// Each pin's key in the order of [`PINS`], with its file's bytes, or `None` where the file is absent.
    pub files: Vec<(&'static str, Option<Vec<u8>>)>,
    pub acceptance: Value,
    /// The acceptance record's source names and the ids it cites.
    pub acceptance_cited: Cited,
    /// Each obligation record under its id.
    pub catalog: Object,
    /// The parsed fault-injection profiles.
    pub fis: Value,
    /// The parsed game-day catalog, or `None` where its file is absent.
    pub gamedays: Option<Value>,
    /// The game-day catalog's entries by id, or `None` until the caller sets them from `gamedays`.
    pub packages: Option<Object>,
    /// The repository root that runbook files resolve against.
    pub root: PathBuf,
}

/// What the acceptance record cites, each the identity of a receipt whose home is that record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cited {
    pub sources: BTreeSet<Text>,
    /// The catalog record ids its sources list and the package ids of its classes.
    pub ids: BTreeSet<Text>,
}

/// Each pin's value for each entry of `table` in order: `None` for a null pin and the SHA-256 of its
/// file's bytes for any other, ending at the first refusal.
///
/// The walk refuses `pins` that are no object of exactly the keys of `table`, then for each entry in
/// turn a null pin for an ungated entry and a non-null pin whose file is `None`. The walk looks up each
/// key in `files` when it reaches the entry; a missing or duplicate key causes a fault at that entry.
pub fn pin_digests<'a>(
    pins: &'a Value,
    files: &'a [(&'static str, Option<Vec<u8>>)],
    table: &'a [(&'static str, &'a str, Option<&'a str>)],
) -> impl Iterator<Item = Result<(&'static str, Option<String>), Refusal>> + 'a {
    let values = pin_values(pins, table);
    let head = need(
        values.is_some(),
        || text!("pins are not ", sorted_keys(table)),
        SUBJECT,
    );
    let walk = values.into_iter().flat_map(move |values| {
        table
            .iter()
            .zip(values)
            .map(move |(entry, value)| digest(entry, value, files))
    });
    through_first_error(head.err().map(Err).into_iter().chain(walk))
}

fn through_first_error<T, E>(
    mut items: impl Iterator<Item = Result<T, E>>,
) -> impl Iterator<Item = Result<T, E>> {
    let mut stopped = false;
    std::iter::from_fn(move || {
        if stopped {
            return None;
        }
        let item = items.next();
        stopped = !matches!(item, Some(Ok(_)));
        item
    })
}

/// The member of `pins` under each key of `table`, in its order, where the keys of `pins` and of
/// `table` form one set.
fn pin_values<'a>(pins: &'a Value, table: &[(&str, &str, Option<&str>)]) -> Option<Vec<&'a Value>> {
    let Value::Object(pins) = pins else {
        return None;
    };
    let named: BTreeSet<&str> = table.iter().map(|(key, ..)| *key).collect();
    if pins.len() != named.len() {
        return None;
    }
    table.iter().map(|(key, ..)| pins.get(key)).collect()
}

/// The keys of `table` in code point order, written as Python writes a list of texts.
fn sorted_keys(table: &[(&str, &str, Option<&str>)]) -> String {
    let mut keys: Vec<&str> = table.iter().map(|(key, ..)| *key).collect();
    keys.sort_unstable();
    keys.dedup();
    listed(keys)
}

fn digest(
    &(key, path, opens): &(&'static str, &str, Option<&str>),
    value: &Value,
    files: &[(&'static str, Option<Vec<u8>>)],
) -> Result<(&'static str, Option<String>), Refusal> {
    let data = pinned_bytes(files, key)?;
    if matches!(value, Value::Null) {
        need(
            opens.is_some(),
            || text!("pin ", key, " is null: ", path, " is always pinned"),
            SUBJECT,
        )?;
        return Ok((key, None));
    }
    need(
        data.is_some(),
        || text!("pin ", key, " names ", path, ", which is absent"),
        SUBJECT,
    )?;
    Ok((key, data.map(python::hexdigest)))
}

/// Refuses the first pin of [`PINS`] that [`pin_digests`] refuses or that differs from the value it
/// gives. A missing `pins` member in `record` causes a fault.
pub fn check_pins(record: &Object, ctx: &Context) -> Result<(), Refusal> {
    let Some(pins) = record.get("pins") else {
        return Err(Refusal::fault(text!(
            "the readiness record holds no member pins"
        )));
    };
    let object = match pins {
        Value::Object(pins) => Some(pins),
        _ => None,
    };
    for (&(_, path, _), item) in PINS.iter().zip(pin_digests(pins, &ctx.files, &PINS)) {
        let (key, digest) = item?;
        let expected = digest.map_or(Value::Null, |digest| Value::String(Text::from(digest)));
        need(
            object
                .and_then(|pins| pins.get(key))
                .is_some_and(|pin| python::equal(&expected, pin)),
            || text!("pin ", key, " is not the SHA-256 of ", path),
            SUBJECT,
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
