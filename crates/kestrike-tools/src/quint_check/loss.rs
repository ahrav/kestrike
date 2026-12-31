//! The `loss` family declares Quint volume-loss cases and the fixture schedule that its replay binds.

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs::File;
use std::io;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::sync::LazyLock;

use super::dispatch::{DETECT_WITNESS_REPLAY, Family, Module, read_sized};
#[cfg(target_os = "linux")]
use super::stepped::Stepped;
use super::{
    Case, CaseFields, Command, Depth, Expected, InputTexts, Refusal, Settings, Traces, forms,
};
use crate::fixtures::{
    self, PoolStyle, Trace,
    case::{module, turned},
};
use crate::json::{Integer, Object, Value};

#[path = "loss_overtaken.rs"]
mod overtaken;
#[path = "loss_replay_recipes.rs"]
mod replay_recipes;
#[path = "loss_succession.rs"]
mod succession;
#[path = "loss_unfenced.rs"]
mod unfenced;

#[cfg(test)]
#[path = "loss_tests.rs"]
mod tests;

const REPLAY_TEST: &str = "failover::reconcile_tests::loss_replay::generated_loss_traces_replay";
const BOUND: &str = "9";
const DIRECTED_SEED: u64 = 0x79f0;
const REPLAY_FREE_STEPS: usize = 20;
pub(crate) const REPLAY_STYLE: PoolStyle = PoolStyle::Standard;
const CONSTANTS: &[(&str, &str)] = &[("BOUND", BOUND)];

pub(super) const LOSS: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases: |_| listed(),
    },
    inputs,
    argv,
    binds_traces: Traces::Bound(replay_declaration),
};

fn listed() -> Result<Vec<Case>, Refusal> {
    let mut cases = generate(&roots(), &checkpoints())?;
    cases.extend(unfenced::cases()?);
    cases.extend(succession::cases()?);
    cases.extend(overtaken::cases()?);
    Ok(cases)
}

fn acts(actions: &[&str]) -> Vec<String> {
    actions.iter().map(|&action| action.into()).collect()
}

fn op(proc: u32, name: &str, shard: u32, requests: usize) -> Vec<String> {
    let mut actions = vec![format!(r#"begin({proc}, "{name}", {shard})"#)];
    actions.extend(std::iter::repeat_n(format!("request({proc})"), requests));
    actions
}

fn typed(name: &str, shard: u32, vol: u32, requests: usize) -> Vec<String> {
    let mut actions = vec![format!(r#"typed("{name}", {shard}, {vol})"#)];
    actions.extend(std::iter::repeat_n("request(0)".to_owned(), requests));
    actions
}

fn made(proc: u32, requests: usize) -> Vec<String> {
    let mut actions = vec![format!(r#"call({proc}, "make", true)"#)];
    actions.extend(std::iter::repeat_n(format!("request({proc})"), requests));
    actions
}

fn opened() -> Vec<String> {
    [acts(&["lose(1)"]), op(1, "replacement", 1, 3)].concat()
}

fn issued() -> Vec<String> {
    [opened(), op(1, "create", 1, 3)].concat()
}

fn created() -> Vec<String> {
    [issued(), made(1, 2)].concat()
}

fn spared() -> Vec<String> {
    [created(), op(1, "flip", 1, 4)].concat()
}

fn held() -> Vec<String> {
    [acts(&["lose(1)", "impair(2)"]), op(1, "replacement", 1, 3)].concat()
}

fn released() -> Vec<String> {
    [held(), op(0, "release", 1, 2)].concat()
}

fn latched() -> Vec<String> {
    [issued(), acts(&["impair(2)"]), op(2, "create", 1, 2)].concat()
}

fn covered() -> Vec<String> {
    [created(), acts(&["impair(2)"]), op(2, "create", 1, 2)].concat()
}

fn failed() -> Vec<String> {
    [created(), acts(&["lose(3)"]), op(1, "abandon", 1, 3)].concat()
}

fn racing() -> Vec<String> {
    [failed(), op(2, "flip", 1, 3)].concat()
}

fn flip() -> Vec<String> {
    op(1, "flip", 1, 11)
}

fn fenced() -> Vec<String> {
    [created(), acts(&["lose(3)"]), op(1, "flip", 1, 9)].concat()
}

fn flipped() -> Vec<String> {
    [created(), acts(&["lose(3)"]), flip()].concat()
}

/// The prefix of `spared` behind `named`: first volume records that name their shard, and a flip parked behind
/// its spare naming.
fn named_spared() -> Vec<String> {
    [acts(&["named"]), spared()].concat()
}

fn returned() -> Vec<String> {
    [created(), acts(&["relent(1)"])].concat()
}

fn withdrawing_fenced() -> Vec<String> {
    [
        fenced(),
        acts(&["withdraw(2, 1)"]),
        acts(&["request(2)"; 3]),
    ]
    .concat()
}

fn stale() -> Vec<String> {
    [
        issued(),
        op(2, "create", 1, 2),
        made(1, 2),
        acts(&["lose(3)"]),
        op(1, "abandon", 1, 7),
    ]
    .concat()
}

fn dueling() -> Vec<String> {
    [created(), op(1, "flip", 1, 10), op(2, "flip", 1, 7)].concat()
}

fn typed_before() -> Vec<String> {
    [
        typed("retire", 2, 3, 2),
        typed("flip", 2, 3, 2),
        typed("retire", 1, 2, 2),
    ]
    .concat()
}

fn typed_shard() -> Vec<String> {
    [
        created(),
        typed_before(),
        flip(),
        typed("retire", 2, 1, 2),
        typed("retire", 1, 1, 3),
        typed("retire", 1, 1, 2),
        typed("retire", 2, 1, 2),
    ]
    .concat()
}

fn unused_first() -> Vec<String> {
    [
        typed("flip", 2, 1, 2),
        created(),
        flip(),
        typed("flip", 2, 1, 2),
    ]
    .concat()
}

struct Root {
    name: &'static str,
    prefix: Vec<String>,
    free: i64,
    /// The action the root's `rooted` wrapper admits at every turn behind its prefix.
    moves: &'static str,
}

impl Root {
    /// The conjunction the root's search holds: the model's `safety` under [`FREE`], and under [`WITHDRAWING`]
    /// its `withdrawnSafety`, which leaves out the one statement that holds of `step` alone.
    fn holds(&self) -> &'static str {
        if self.moves == FREE {
            "safety"
        } else {
            "withdrawnSafety"
        }
    }
}

/// The scheduler that adds a loop's withdrawal, the operator's abandon and retirement by hand and the return
/// of a lost volume to [`FREE`].
const WITHDRAWING: &str = "withdrawing";

fn roots() -> Vec<Root> {
    let root = |name, prefix, free| Root {
        name,
        prefix,
        free,
        moves: FREE,
    };
    let withdrawing = |name, prefix, free| Root {
        name,
        prefix,
        free,
        moves: WITHDRAWING,
    };
    vec![
        root("init", Vec::new(), 13),
        root("opened", opened(), 9),
        root("issued", issued(), 9),
        root("created", created(), 9),
        root("spared", spared(), 9),
        root("held", held(), 9),
        root("released", released(), 9),
        root("latched", latched(), 9),
        root("covered", covered(), 9),
        root("failed", failed(), 9),
        root("racing", racing(), 9),
        root("fenced", fenced(), 9),
        root("flipped", flipped(), 9),
        root("dueling", dueling(), 9),
        root("stale", stale(), 9),
        root("named-spared", named_spared(), 7),
        withdrawing("withdrawing-created", returned(), 6),
        withdrawing("withdrawing-spared", spared(), 6),
        withdrawing("withdrawing-fenced", withdrawing_fenced(), 6),
    ]
}

macro_rules! all_idle {
    () => {
        "PROCS.forall(p => st.procs.get(p) == IDLE)"
    };
}

const STANDS: &[(&str, &str)] = &[
    (
        "opened",
        concat!(
            r#"st.rcpts.get(1) == {exists: true, attempt: 1, phase: "open", vol: 0, held: false, released: false, "#,
            "ver: 1} and ",
            all_idle!()
        ),
    ),
    (
        "issued",
        r#"st.rcpts.get(1).phase == "issued" and st.procs.get(1).pc == "call" and st.procs.get(1).rc.attempt == 1"#,
    ),
    (
        "created",
        concat!(
            r#"st.rcpts.get(1).phase == "created" and st.rcpts.get(1).vol == 3 "#,
            "and st.vrecs.get(3).state == PROVISIONED and ",
            all_idle!()
        ),
    ),
    (
        "spared",
        r#"st.shards.get(1).spare == 3 and st.procs.get(1).op == "flip" and st.procs.get(1).pc == "reread""#,
    ),
    (
        "held",
        concat!(
            r#"st.rcpts.get(1).held and st.rcpts.get(1).phase == "open" and "#,
            all_idle!()
        ),
    ),
    (
        "released",
        concat!(
            "st.rcpts.get(1).released and not(st.rcpts.get(1).held) and st.vols.get(2).health == IMPAIRED ",
            "and ",
            all_idle!()
        ),
    ),
    (
        "latched",
        concat!(
            r#"st.rcpts.get(1).held and st.rcpts.get(1).phase == "issued" and st.procs.get(1).pc == "call" "#,
            "and st.procs.get(2) == IDLE"
        ),
    ),
    (
        "covered",
        concat!(
            r#"st.rcpts.get(1).held and st.rcpts.get(1).phase == "created" and st.rcpts.get(1).vol == 3 "#,
            "and ",
            all_idle!()
        ),
    ),
    (
        "failed",
        r#"st.procs.get(1).op == "abandon" and st.procs.get(1).pc == "retire" and st.procs.get(1).vol == 3"#,
    ),
    (
        "racing",
        concat!(
            r#"st.procs.get(1).pc == "retire" and st.procs.get(1).vol == 3 and st.procs.get(2).op == "flip" "#,
            r#"and st.procs.get(2).pc == "spare" and st.procs.get(2).vol == 3"#
        ),
    ),
    (
        "fenced",
        concat!(
            r#"st.procs.get(1).op == "flip" and st.procs.get(1).pc == "recheck" and st.shards.get(1).spare == 3 "#,
            "and st.vrecs.get(3) == {state: PROVISIONED, ver: 2, shard: 1} and volRecs.get(1).shard == 1 ",
            "and st.vols.get(3).health == LOST"
        ),
    ),
    (
        "flipped",
        concat!(
            "st.shards.get(1).g == 2 and st.shards.get(1).active == 3 and st.vols.get(3).health == LOST ",
            "and ",
            all_idle!()
        ),
    ),
    (
        "dueling",
        concat!(
            r#"PROCS.exclude(Set(OPERATOR)).forall(p => st.procs.get(p).op == "flip" and st.procs.get(p).pc == "flip" "#,
            "and st.procs.get(p).vol == 3) and st.shards.get(1).g == 1 and st.shards.get(1).spare == 3"
        ),
    ),
    (
        "named-spared",
        concat!(
            r#"shardRecs.get(1).spare == 3 and processes.get(1).op == "flip" "#,
            r#"and processes.get(1).pc == "reread" "#,
            "and SHARDS.forall(s => volRecs.get(s) == {state: PROVISIONED, ver: 1, shard: s})"
        ),
    ),
    (
        "withdrawing-created",
        concat!(
            r#"receipts.get(1).phase == "created" and receipts.get(1).vol == 3 "#,
            "and volRecs.get(3).state == PROVISIONED and volumes.get(1).health == RETURNED and ",
            all_idle!()
        ),
    ),
    (
        "withdrawing-spared",
        r#"shardRecs.get(1).spare == 3 and processes.get(1).op == "flip" and processes.get(1).pc == "reread""#,
    ),
    (
        "withdrawing-fenced",
        concat!(
            r#"processes.get(2).op == "withdraw" and processes.get(2).pc == "unspare" "#,
            r#"and processes.get(2).vol == 3 and processes.get(1).op == "flip" "#,
            r#"and processes.get(1).pc == "recheck" and shardRecs.get(1).spare == 3"#
        ),
    ),
    (
        "stale",
        concat!(
            r#"st.procs.get(2).pc == "call" and st.procs.get(2).rc.attempt == 1 and st.procs.get(1) == IDLE "#,
            r#"and st.rcpts.get(1).attempt == 2 and st.rcpts.get(1).phase == "open" "#,
            "and st.vrecs.get(3).state == RETIRED"
        ),
    ),
];

const WITNESSES: &[(&str, &str)] = &[
    ("witnessHostLossRetains", "init"),
    ("witnessImpairedRetains", "init"),
    ("witnessIsolatedStart", "init"),
    ("witnessCorrelatedStart", "init"),
    ("witnessLatchDue", "opened"),
    ("witnessReplacementLatch", "opened"),
    ("witnessCreateLatch", "opened"),
    ("witnessHeldRefused", "held"),
    ("witnessHoldOutlivesRecovery", "held"),
    ("witnessRelease", "held"),
    ("witnessCreateAfterRelease", "latched"),
    ("witnessOpensOverReleased", "released"),
    ("witnessCallOverLatchedHold", "latched"),
    ("witnessIssued", "opened"),
    ("witnessMade", "issued"),
    ("witnessProviderFailed", "issued"),
    ("witnessMadeUnknown", "issued"),
    ("witnessKeptVolume", "issued"),
    ("witnessKeptFailed", "issued"),
    ("witnessStaleToken", "stale"),
    ("witnessRecorded", "issued"),
    ("witnessRecordRefused", "latched"),
    ("witnessFailedRaise", "issued"),
    ("witnessCrash", "opened"),
    ("witnessUnknownWrite", "opened"),
    ("witnessRetired", "failed"),
    ("witnessAbandoned", "failed"),
    ("witnessAbandonOpensHeld", "failed"),
    ("witnessNextTokenMakes", "failed"),
    ("witnessAbandonReplayed", "failed"),
    ("witnessAbandonHeld", "failed"),
    ("witnessProvisionFound", "issued"),
    ("witnessProvisionRetired", "stale"),
    ("witnessSpareNamed", "created"),
    ("witnessFlipOverNamedSpare", "spared"),
    ("witnessFlipped", "spared"),
    ("witnessFlipRefused", "dueling"),
    ("witnessFenceRefusesRetire", "racing"),
    ("witnessFlipRefusesHeld", "covered"),
    ("witnessBothHeld", "held"),
    ("witnessAbandonNamedActive", "flipped"),
    ("witnessAbandonNamedSpare", "fenced"),
    ("witnessSpareWithdrawn", "withdrawing-fenced"),
    ("witnessHandRefusesSpare", "withdrawing-spared"),
    ("witnessRetiredByHand", "withdrawing-created"),
    ("witnessReleaseAbsent", "init"),
    ("witnessReleaseUnheld", "opened"),
    ("witnessRetireForeignUnnamed", "init"),
    ("witnessRetireForeignNamed", "created"),
    ("witnessRetireForeignRetired", "stale"),
    ("witnessRetireNamed", "opened"),
    ("witnessDisplacedRetired", "flipped"),
    ("witnessRetireSettled", "flipped"),
    ("witnessRetireAbsent", "issued"),
    ("witnessSpareForeign", "created"),
    ("witnessSpareUnnamed", "init"),
    ("witnessDisplacedNamed", "spared"),
    ("witnessDisplacedFoundNamed", "fenced"),
];

fn runs() -> Vec<(&'static str, Vec<String>, &'static str)> {
    vec![
        (
            "loss-run-host-loss",
            [
                acts(&["hostLoss(1)"]),
                op(1, "replacement", 1, 1),
                op(2, "create", 1, 1),
                op(1, "abandon", 1, 1),
            ]
            .concat(),
            "not(st.rcpts.get(1).exists) and st.calls == Set() and st.shards.get(1).g == 1",
        ),
        (
            "loss-run-isolated-replacement",
            [
                issued(),
                acts(&[r#"call(1, "make", false)"#]),
                op(2, "create", 1, 2),
                made(2, 2),
                flip(),
            ]
            .concat(),
            concat!(
                "st.shards.get(1) == {g: 2, active: 3, spare: 0, ver: 3} and st.made.size() == 1 ",
                "and st.rcpts.get(1).attempt == 1"
            ),
        ),
        (
            "loss-run-correlated-release",
            [
                held(),
                op(1, "create", 1, 1),
                acts(&["recover(2)"]),
                op(1, "create", 1, 1),
                op(0, "release", 1, 2),
                op(1, "create", 1, 3),
                made(1, 2),
                flip(),
            ]
            .concat(),
            "st.shards.get(1).active == 3 and st.rcpts.get(1).released and not(st.rcpts.get(1).held)",
        ),
        (
            "loss-run-latch-after-issue",
            [
                latched(),
                made(1, 2),
                op(2, "create", 1, 1),
                op(0, "release", 1, 2),
                op(2, "create", 1, 2),
                made(2, 3),
            ]
            .concat(),
            concat!(
                r#"st.rcpts.get(1).phase == "created" and st.rcpts.get(1).vol == 3 and st.rcpts.get(1).released "#,
                "and st.made.size() == 1"
            ),
        ),
        (
            "loss-run-stale-token",
            [stale(), made(2, 3)].concat(),
            r#"st.ev.pc == "reread" and st.ev.res == "stale" and st.rcpts.get(1).attempt == 2 and st.made.size() == 1"#,
        ),
        (
            "loss-run-crash-at-call",
            [
                issued(),
                acts(&["crash(1)"]),
                op(2, "create", 1, 2),
                made(2, 2),
            ]
            .concat(),
            concat!(
                r#"st.rcpts.get(1).attempt == 1 and st.rcpts.get(1).phase == "created" and st.rcpts.get(1).vol == 3 "#,
                "and st.made == Set({shard: 1, attempt: 1, vol: 3})"
            ),
        ),
        (
            "loss-run-retirement",
            [
                created(),
                acts(&["lose(3)"]),
                op(1, "abandon", 1, 7),
                op(1, "create", 1, 3),
                acts(&[r#"call(1, "fail", true)"#, "request(1)"]),
                op(1, "create", 1, 3),
                made(1, 2),
                flip(),
            ]
            .concat(),
            "st.shards.get(1).active == 4 and st.rcpts.get(1).attempt == 3 and st.vrecs.get(3).state == RETIRED",
        ),
        (
            "loss-run-typed-shard",
            typed_shard(),
            concat!(
                "volRecs.get(1) == {state: RETIRED, ver: 3, shard: 1} and volRecs.get(2) == {state: ACTIVE, ver: 1, shard: 0} ",
                "and volRecs.get(3) == {state: PROVISIONED, ver: 2, shard: 1} ",
                "and shardRecs.get(2) == {g: 1, active: 2, spare: 0, ver: 1} and retireWrites == Set({shard: 1, vol: 1}) ",
                r#"and ev.pc == "settle" and ev.res == "foreign""#
            ),
        ),
        (
            "loss-run-unused-first-volume",
            unused_first(),
            concat!(
                "volRecs.get(1) == {state: ACTIVE, ver: 2, shard: 1} and shardRecs.get(1) == {g: 2, active: 3, spare: 0, ver: 3} ",
                "and shardRecs.get(2) == {g: 1, active: 2, spare: 0, ver: 1} and spareWrites.size() == 1 ",
                r#"and ev.op == "flip" and ev.pc == "volume" and ev.res == "conflict" and ev.vol == 1"#
            ),
        ),
    ]
}

/// The directed runs that open with `named`. The replay binds no trace of them.
fn named_runs() -> Vec<(&'static str, Vec<String>, &'static str)> {
    vec![(
        "loss-run-named-first-volume",
        [acts(&["named"]), created(), flip()].concat(),
        concat!(
            "volRecs.get(1) == {state: ACTIVE, ver: 2, shard: 1} ",
            "and shardRecs.get(1) == {g: 2, active: 3, spare: 0, ver: 3} ",
            "and volRecs.get(2) == {state: PROVISIONED, ver: 1, shard: 2}"
        ),
    )]
}

/// The directed runs that take a turn of [`WITHDRAWING`]. The replay binds no trace of them.
fn withdrawn_runs() -> Vec<(&'static str, Vec<String>, &'static str)> {
    vec![
        (
            "loss-run-withdrawn-spare",
            [
                spared(),
                acts(&["relent(1)", "withdraw(2, 1)"]),
                acts(&["request(2)"; 8]),
                acts(&["request(1)"]),
            ]
            .concat(),
            concat!(
                r#"receipts.get(1).attempt == 2 and receipts.get(1).phase == "open" "#,
                "and volRecs.get(3).state == RETIRED ",
                "and shardRecs.get(1) == {g: 1, active: 1, spare: 0, ver: 3} ",
                "and volumes.get(1).health == RETURNED and volumes.get(3).health == AVAILABLE ",
                r#"and ev.op == "flip" and ev.res == "conflict""#
            ),
        ),
        (
            "loss-run-abandon-by-hand",
            [
                created(),
                acts(&["withdraw(0, 1)"]),
                acts(&["request(0)"; 7]),
            ]
            .concat(),
            concat!(
                r#"ev.rw and ev.op == "abandon" and ev.proc == OPERATOR and receipts.get(1).attempt == 2 "#,
                "and volRecs.get(3).state == RETIRED and volumes.get(3).health == AVAILABLE"
            ),
        ),
    ]
}

type Checkpoints = Vec<(&'static str, Vec<(i64, &'static str)>)>;

fn turn(len: usize, plus: i64) -> i64 {
    i64::try_from(len)
        .ok()
        .and_then(|len| len.checked_add(plus))
        .expect("a recipe's turns fit an i64")
}

fn checkpoints() -> Checkpoints {
    let issued = issued().len();
    let typed_flip = [created(), typed_before(), flip()].concat().len();
    let created = created().len();
    vec![
        (
            "loss-run-isolated-replacement",
            vec![
                (
                    turn(issued, 1),
                    concat!(
                        r#"st.ev.act == "call" and st.ev.res == "unknown" and not(st.ev.kept) "#,
                        r#"and st.made == Set({shard: 1, attempt: 1, vol: 3}) and st.rcpts.get(1).phase == "issued""#
                    ),
                ),
                (
                    turn(issued, 5),
                    concat!(
                        r#"st.ev.act == "call" and st.ev.proc == 2 and st.ev.kept and st.ev.res == "volume" "#,
                        "and st.made.size() == 1 and st.procs.get(2).vol == 3"
                    ),
                ),
            ],
        ),
        (
            "loss-run-crash-at-call",
            vec![(
                turn(issued, 1),
                concat!(
                    r#"st.ev.act == "crash" and st.ev.proc == 1 and st.procs.get(1) == IDLE "#,
                    r#"and st.rcpts.get(1).phase == "issued" and st.calls == Set() and st.made == Set()"#
                ),
            )],
        ),
        (
            "loss-run-typed-shard",
            vec![
                (
                    turn(created, 3),
                    r#"ev.op == "retire" and ev.pc == "named" and ev.res == "foreign" and ev.vol == 3"#,
                ),
                (
                    turn(created, 6),
                    concat!(
                        r#"ev.op == "flip" and ev.pc == "volume" and ev.res == "foreign" "#,
                        "and shardRecs.get(2).spare == 0"
                    ),
                ),
                (
                    turn(created, 9),
                    concat!(
                        r#"ev.op == "retire" and ev.pc == "named" and ev.res == "foreign" and ev.vol == 2 "#,
                        "and volRecs.get(2).shard == 0"
                    ),
                ),
                (
                    turn(typed_flip, 3),
                    concat!(
                        r#"ev.op == "retire" and ev.res == "foreign" and ev.vol == 1 "#,
                        "and volRecs.get(1) == {state: ACTIVE, ver: 2, shard: 1}"
                    ),
                ),
                (
                    turn(typed_flip, 7),
                    concat!(
                        r#"ev.pc == "retire" and ev.res == "retire" "#,
                        "and volRecs.get(1).state == RETIRED"
                    ),
                ),
                (
                    turn(typed_flip, 10),
                    r#"ev.pc == "settle" and ev.res == "settled""#,
                ),
            ],
        ),
        (
            "loss-run-unused-first-volume",
            vec![
                (
                    3,
                    concat!(
                        r#"ev.op == "flip" and ev.pc == "volume" and ev.res == "foreign" and ev.vol == 1 "#,
                        "and volRecs.get(1) == {state: PROVISIONED, ver: 1, shard: 0} and shardRecs.get(2).spare == 0 ",
                        "and spareWrites == Set()"
                    ),
                ),
                (
                    turn(created, 3 + 10),
                    concat!(
                        r#"ev.pc == "displace" and ev.res == "ok" "#,
                        "and volRecs.get(1) == {state: ACTIVE, ver: 2, shard: 1}"
                    ),
                ),
            ],
        ),
    ]
}

#[cfg_attr(not(test), expect(dead_code))]
const CLAUSES: &[(&str, &[&str])] = &[
    (
        "HostLossCreatesNothing",
        &["receiptNeedsLoss", "callNeedsLoss", "flipNeedsLoss"],
    ),
    (
        "CorrelatedHold",
        &[
            "opensHeld",
            "latchFollows",
            "latchKeeps",
            "callNeedsIsolation",
            "holdNeedsImpairment",
        ],
    ),
    ("HeldReadCreatesNothing", &[]),
    ("OnlyOperatorReleases", &["clearIsRelease", "markIsRelease"]),
    ("ReleaseIsFinal", &["releasedUnheld", "releaseStays"]),
    (
        "CreateAfterIssue",
        &["callCarriesIssued", "callFollowsIssue"],
    ),
    ("OneVolumePerToken", &[]),
    (
        "AttemptAdvancesOnlyOnTerminal",
        &["advanceIsTerminal", "retiredIsLost"],
    ),
    (
        "EveryVolumeRecorded",
        &["madeIsRecorded", "createdIsMade", "recordedHasRecord"],
    ),
    (
        "ActivatesOnlyUnheld",
        &[
            "spareReadUnheld",
            "flipReadUnheld",
            "activeNotRetired",
            "activatesOnce",
        ],
    ),
    (
        "ShardFromRecords",
        &["madeKeepsShard", "flipNamesShard", "displacedLeftActive"],
    ),
    (
        "RetireUnderNamedShard",
        &["retireNamesShard", "namedActiveNotRetired"],
    ),
    ("NameUnderNamedShard", &[]),
];

#[cfg_attr(not(test), expect(dead_code))]
fn invariants() -> impl Iterator<Item = &'static str> {
    CLAUSES.iter().map(|&(invariant, _)| invariant)
}

#[cfg_attr(not(test), expect(dead_code))]
fn statements() -> Vec<&'static str> {
    CLAUSES
        .iter()
        .flat_map(|&(invariant, clauses)| {
            if clauses.is_empty() {
                vec![invariant]
            } else {
                clauses.to_vec()
            }
        })
        .collect()
}

#[cfg_attr(not(test), expect(dead_code))]
const REACHED_BY: &[(&str, &[&str])] = &[
    (
        "receiptNeedsLoss",
        &[
            "witnessIsolatedStart",
            "witnessHostLossRetains",
            "witnessImpairedRetains",
        ],
    ),
    ("callNeedsLoss", &["witnessMade"]),
    ("flipNeedsLoss", &["witnessFlipped"]),
    (
        "opensHeld",
        &["witnessCorrelatedStart", "witnessAbandonOpensHeld"],
    ),
    ("latchFollows", &["witnessLatchDue"]),
    (
        "latchKeeps",
        &["witnessReplacementLatch", "witnessCreateLatch"],
    ),
    ("callNeedsIsolation", &["witnessCreateAfterRelease"]),
    (
        "holdNeedsImpairment",
        &[
            "witnessCorrelatedStart",
            "witnessReplacementLatch",
            "witnessCreateLatch",
            "witnessAbandonOpensHeld",
        ],
    ),
    (
        "HeldReadCreatesNothing",
        &["witnessMade", "witnessCallOverLatchedHold"],
    ),
    ("clearIsRelease", &["witnessRelease"]),
    ("markIsRelease", &["witnessRelease"]),
    (
        "releasedUnheld",
        &["witnessRelease", "witnessOpensOverReleased"],
    ),
    ("releaseStays", &["witnessOpensOverReleased"]),
    ("callCarriesIssued", &["witnessMade"]),
    ("callFollowsIssue", &["witnessMade", "witnessKeptVolume"]),
    (
        "OneVolumePerToken",
        &["witnessKeptVolume", "witnessMadeUnknown"],
    ),
    (
        "advanceIsTerminal",
        &[
            "witnessFailedRaise",
            "witnessAbandoned",
            "witnessProvisionRetired",
        ],
    ),
    ("retiredIsLost", &["witnessRetired"]),
    (
        "madeIsRecorded",
        &["witnessNextTokenMakes", "witnessStaleToken"],
    ),
    ("createdIsMade", &["witnessRecorded"]),
    ("recordedHasRecord", &["witnessRecorded"]),
    ("spareReadUnheld", &["witnessSpareNamed"]),
    ("flipReadUnheld", &["witnessFlipped"]),
    (
        "activeNotRetired",
        &["witnessFlipped", "witnessAbandonNamedActive"],
    ),
    ("activatesOnce", &["witnessFlipped", "witnessFlipRefused"]),
    (
        "madeKeepsShard",
        &["witnessRecorded", "witnessSpareForeign"],
    ),
    (
        "flipNamesShard",
        &[
            "witnessFlipped",
            "witnessDisplacedNamed",
            "witnessDisplacedFoundNamed",
        ],
    ),
    (
        "displacedLeftActive",
        &["witnessFlipped", "witnessDisplacedNamed"],
    ),
    (
        "retireNamesShard",
        &["witnessRetired", "witnessDisplacedRetired"],
    ),
    (
        "namedActiveNotRetired",
        &[
            "witnessRetireNamed",
            "witnessRetireForeignUnnamed",
            "witnessAbandonNamedActive",
        ],
    ),
    (
        "NameUnderNamedShard",
        &[
            "witnessSpareNamed",
            "witnessSpareForeign",
            "witnessSpareUnnamed",
        ],
    ),
];

const EVIDENCE: &str = "= p.lost.contains(rec.active)";
const LATCH: &str =
    r#"else if (p.others > 0 and not(r.released) and not(r.held)) go({...p, rc: r}, "latch")"#;
const HOLD: &str = r#"else if (p.others > 0 and not(r.released)) go({...p, rc: r}, "hold")"#;
const START_WRITE: &str = "held: p.others > 0, released: false, ver: 1}";
const LATCH_WRITE: &str = r#"else if (p.pc == "latch") {...p.rc, held: true"#;
const HOLD_WRITE: &str = r#"else if (p.pc == "hold") {...p.rc, held: true"#;
const RECORD_WRITE: &str = r#"{...p.rc, phase: "created", vol: p.vol, ver: p.rc.ver + 1}"#;
const RELEASE_WRITE: &str = "{...p.rc, held: false, released: true, ver: p.rc.ver + 1}";
const NEXT_HOLD: &str = "held: others > 0 and not(r.released)";
const KNOWN: &str = "val known = st.prov.keys().contains(t)";
const NAMED: &str = "if (rec.active == p.vol or rec.spare == p.vol)";
const LOST_REPLY: &str = "val after = if (not(reply)) IDLE";
const FENCE_SKIPS_RECHECK: [(&str, &str); 2] = [
    (
        r#"if (p.dver > 0) "displace" else "recheck")"#,
        r#"if (p.dver > 0) "displace" else "flip")"#,
    ),
    (
        r#"go({...p, dver: 0}, "recheck")"#,
        r#"go({...p, dver: 0}, "flip")"#,
    ),
];
const UNUSED: &str = r#"else go({...p, vver: vrec.ver}, "displaced")"#;
const BELONGS: &str = "bool = named == shard";
const RETIRE_BELONGS: &str = "      else if (not(belongs(p.vshard, p.shard))) done(\"foreign\")\n";
const PROVISION_WRITE: &str = "{state: PROVISIONED, ver: 1, shard: p.shard}";
const SPARE_BELONGS: (&str, &str) = (
    "      else if (not(belongs(vrec.shard, p.shard))) done(\"foreign\")\n",
    "",
);
const FLIP_ACTIVATES: (&str, &str) = (
    "      else if (not(activates(vrec.shard, p.shard))) done(\"foreign\")\n",
    "",
);
const FENCE_WRITE: &str = "{...s.vrecs.get(p.vol), ver: p.vver + 1}";
const FENCE_NAMES: (&str, &str) = (
    FENCE_WRITE,
    "{...s.vrecs.get(p.vol), shard: p.shard, ver: p.vver + 1}",
);
const SPARE_NAMEABLE: (&str, &str) = (
    SPARE_BELONGS.0,
    "      else if (not(nameable(vrec.shard, p.shard))) done(\"foreign\")\n",
);
const TOKEN_OMITS_SHARD: (&str, &str) =
    ("(int, int) = (shard, attempt)", "(int, int) = (1, attempt)");
const HOST_LOSS_EVIDENCE: [(&str, &str); 1] = [(
    EVIDENCE,
    "= p.lost.contains(rec.active) or s.hostLost.contains(p.shard)",
)];
const NAMEABLE: &str = "bool = named == 0 or named == shard";

fn pairs(replacements: &[(&str, &str)]) -> Vec<(String, String)> {
    replacements
        .iter()
        .map(|&(old, new)| (old.into(), new.into()))
        .collect()
}

fn pair(old: impl Into<String>, new: impl Into<String>) -> (String, String) {
    (old.into(), new.into())
}

type Mutations = Vec<(String, String)>;

fn mutants() -> Vec<(&'static str, &'static str, &'static str, Mutations)> {
    vec![
        ("decide-reads-host-loss", "receiptNeedsLoss", "init", pairs(&HOST_LOSS_EVIDENCE)),
        ("decide-reads-impairment", "receiptNeedsLoss", "init", vec![pair(
            EVIDENCE,
            "= p.lost.contains(rec.active) or s.vols.get(rec.active).health == IMPAIRED",
        )]),
        ("create-ignores-absent", "callNeedsLoss", "init", vec![pair(
            "if (not(r.exists)) done(\"absent\")\n      else if (r.held) done(\"held\")",
            r#"if (r.held) done("held")"#,
        )]),
        ("start-opens-unheld", "opensHeld", "init", vec![pair(
            START_WRITE,
            "held: false, released: false, ver: 1}",
        )]),
        ("next-attempt-opens-unheld", "opensHeld", "failed", vec![pair(NEXT_HOLD, "held: false")]),
        ("create-ignores-others", "latchFollows", "issued", vec![pair(HOLD, "")]),
        ("replacement-skips-latch", "latchFollows", "opened", vec![pair(
            format!("{LATCH}\n      "),
            "",
        )]),
        ("hold-drops-volume", "latchKeeps", "created", vec![pair(
            format!("{HOLD_WRITE}, ver: p.rc.ver + 1}}"),
            format!(r#"{HOLD_WRITE}, phase: "issued", vol: 0, ver: p.rc.ver + 1}}"#),
        )]),
        ("latch-drops-volume", "latchKeeps", "created", vec![pair(
            format!("{LATCH_WRITE}, ver: p.rc.ver + 1}}"),
            format!(r#"{LATCH_WRITE}, phase: "issued", vol: 0, ver: p.rc.ver + 1}}"#),
        )]),
        ("latch-writes-unheld", "latchKeeps", "opened", vec![pair(
            LATCH_WRITE,
            r#"else if (p.pc == "latch") {...p.rc, held: p.rc.held"#,
        )]),
        ("hold-writes-unheld", "latchKeeps", "opened", vec![pair(
            HOLD_WRITE,
            r#"else if (p.pc == "hold") {...p.rc, held: p.rc.held"#,
        )]),
        ("hold-continues-to-call", "callNeedsIsolation", "issued", vec![pair(
            r#"else if (p.pc == "latch" or p.pc == "hold") done("held")"#,
            "else if (p.pc == \"latch\") done(\"held\")\n    else if (p.pc == \"hold\") go(p, \"shard\")",
        )]),
        ("others-forced-to-zero", "callNeedsIsolation", "opened", vec![pair(
            "others: seen, seen: seen",
            "others: 0, seen: seen",
        )]),
        ("start-holds-isolated", "holdNeedsImpairment", "init", vec![pair(
            START_WRITE,
            "held: true, released: false, ver: 1}",
        )]),
        ("replacement-latches-isolated", "holdNeedsImpairment", "opened", vec![pair(
            LATCH,
            r#"else if (not(r.released) and not(r.held)) go({...p, rc: r}, "latch")"#,
        )]),
        ("create-holds-isolated", "holdNeedsImpairment", "opened", vec![pair(
            HOLD,
            r#"else if (not(r.released)) go({...p, rc: r}, "hold")"#,
        )]),
        ("next-attempt-holds-isolated", "holdNeedsImpairment", "issued", vec![pair(
            NEXT_HOLD,
            "held: not(r.released)",
        )]),
        ("create-ignores-held", "HeldReadCreatesNothing", "held", vec![pair(
            "else if (r.held) done(\"held\")\n",
            "",
        )]),
        ("isolated-observation-clears-hold", "clearIsRelease", "held", vec![
            pair(
                LATCH,
                r#"else if (not(r.released) and (p.others > 0) != r.held) go({...p, rc: r}, "latch")"#,
            ),
            pair(LATCH_WRITE, r#"else if (p.pc == "latch") {...p.rc, held: p.others > 0"#),
        ]),
        ("release-leaves-unmarked", "clearIsRelease", "held", vec![pair(
            RELEASE_WRITE,
            "{...p.rc, held: false, released: false, ver: p.rc.ver + 1}",
        )]),
        ("release-drops-volume", "clearIsRelease", "covered", vec![pair(
            RELEASE_WRITE,
            r#"{...p.rc, held: false, released: true, phase: "issued", vol: 0, ver: p.rc.ver + 1}"#,
        )]),
        ("release-unheld", "markIsRelease", "opened", vec![pair(
            r#"else if (r.held) go({...p, rc: r}, "release") else done("unheld")"#,
            r#"else go({...p, rc: r}, "release")"#,
        )]),
        ("release-keeps-hold", "markIsRelease", "held", vec![pair(
            RELEASE_WRITE,
            "{...p.rc, held: true, released: true, ver: p.rc.ver + 1}",
        )]),
        ("reconciler-releases", "markIsRelease", "held", vec![pair(
            r#"(p == OPERATOR) == (op == "release"), "#,
            "",
        )]),
        ("next-attempt-ignores-release", "releasedUnheld", "released", vec![pair(
            NEXT_HOLD,
            "held: others > 0",
        )]),
        ("latch-ignores-release", "releasedUnheld", "released", vec![pair(
            LATCH,
            r#"else if (p.others > 0 and not(r.held)) go({...p, rc: r}, "latch")"#,
        )]),
        ("hold-ignores-release", "releasedUnheld", "released", vec![pair(
            HOLD,
            r#"else if (p.others > 0) go({...p, rc: r}, "hold")"#,
        )]),
        ("next-attempt-drops-release", "releaseStays", "released", vec![pair(
            format!("{NEXT_HOLD}, ver"),
            format!("{NEXT_HOLD}, released: false, ver"),
        )]),
        ("create-calls-over-created", "callCarriesIssued", "created", vec![pair(
            "if (p.rc.phase == \"created\") done(if (rec.g == 1) \"created\" else \"stale\")\n      else if (p.rc.phase == \"open\")",
            r#"if (p.rc.phase == "open")"#,
        )]),
        ("create-skips-issue", "callFollowsIssue", "opened", vec![pair(
            r#"(if (rec.g == 1) go(p, "issue") else done("stale"))"#,
            r#"(if (rec.g == 1) go(p, "call") else done("stale"))"#,
        )]),
        ("provider-forgets-tokens", "OneVolumePerToken", "issued", vec![pair(
            KNOWN,
            "val known = false",
        )]),
        ("abandon-skips-retire", "advanceIsTerminal", "created", vec![pair(
            r#"if (vrec.state == RETIRED) go(p, "current") else go({...p, vver: vrec.ver, vshard: vrec.shard}, "named")"#,
            r#"go(p, "current")"#,
        )]),
        ("dropped-create-raises-attempt", "advanceIsTerminal", "issued", vec![pair(
            LOST_REPLY,
            r#"val after = if (not(reply)) {...proc, pc: "raise"}"#,
        )]),
        ("provision-overwrites-record", "advanceIsTerminal", "stale", vec![pair(
            "s.vrecs.get(p.vol).state == ABSENT\n",
            "true\n",
        )]),
        ("abandon-ignores-loss", "retiredIsLost", "created", vec![pair(
            " and p.lost.contains(r.vol)",
            "",
        )]),
        ("withdrawal-ignores-version", "namedActiveNotRetired", "withdrawing-fenced", vec![pair(
            "else s.shards.get(p.shard).ver == p.sver\n",
            "else p.pc == \"unspare\" or s.shards.get(p.shard).ver == p.sver\n",
        )]),
        ("unknown-raises-attempt", "madeIsRecorded", "issued", vec![pair(
            LOST_REPLY,
            r#"val after = if (not(reply)) {...proc, pc: "raise"}"#,
        )]),
        ("provider-forgets-refusals", "madeIsRecorded", "issued", vec![pair(
            KNOWN,
            format!(
                r#"{KNOWN} and not(st.prov.get(t).kind == "failed" and proc.rc.attempt < st.rcpts.get(proc.shard).attempt)"#
            ),
        )]),
        ("record-writes-another-volume", "createdIsMade", "issued", vec![pair(
            RECORD_WRITE,
            r#"{...p.rc, phase: "created", vol: p.shard, ver: p.rc.ver + 1}"#,
        )]),
        ("record-skips-provision", "recordedHasRecord", "issued", vec![pair(
            r#"else if (out.kind == "volume") {...proc, pc: "provision", vol: out.vol}"#,
            r#"else if (out.kind == "volume") {...proc, pc: "record", vol: out.vol}"#,
        )]),
        ("spare-skips-receipt-read", "spareReadUnheld", "created", vec![pair(
            r#"else go(p, "receipt")"#,
            r#"else go(p, "spare")"#,
        )]),
        ("held-check-ignores-hold", "spareReadUnheld", "covered", vec![pair(
            r#"= r.held and r.phase == "created" and r.vol == vol"#,
            "= false",
        )]),
        ("spare-ignores-hold", "spareReadUnheld", "covered", vec![pair(
            r#"if (heldAt(r, p.vol)) done("held") else go({...p, rc: r}, "spare")"#,
            r#"go({...p, rc: r}, "spare")"#,
        )]),
        ("flip-ignores-hold", "flipReadUnheld", "fenced", vec![pair(
            r#"if (heldAt(r, p.vol)) done("held") else go({...p, rc: r}, "flip")"#,
            r#"go({...p, rc: r}, "flip")"#,
        )]),
        ("flip-skips-recheck", "flipReadUnheld", "spared", pairs(&FENCE_SKIPS_RECHECK)),
        ("flip-rechecks-before-fence", "flipReadUnheld", "spared", [
            vec![pair(
                UNUSED,
                "else if (heldAt(r, p.vol)) done(\"held\")\n      else go({...p, vver: vrec.ver, rc: r}, \"displaced\")",
            )],
            pairs(&FENCE_SKIPS_RECHECK),
        ].concat()),
        ("flip-skips-fence", "activeNotRetired", "racing", vec![pair(
            r#"0 else displaced.ver}, "fence")"#,
            r#"0 else displaced.ver}, "recheck")"#,
        )]),
        ("abandon-retires-active", "activeNotRetired", "flipped", vec![pair(
            NAMED,
            "if (rec.spare == p.vol)",
        )]),
        ("abandon-retires-spare", "activeNotRetired", "fenced", vec![pair(
            NAMED,
            "if (rec.active == p.vol)",
        )]),
        ("flip-write-ignores-version", "activatesOnce", "dueling", vec![pair(
            "else s.shards.get(p.shard).ver == p.sver\n",
            "else p.pc == \"flip\" or s.shards.get(p.shard).ver == p.sver\n",
        )]),
        ("provision-names-no-shard", "madeKeepsShard", "issued", vec![pair(
            PROVISION_WRITE,
            "{state: PROVISIONED, ver: 1, shard: 0}",
        )]),
        ("provision-names-other-shard", "madeKeepsShard", "issued", vec![pair(
            PROVISION_WRITE,
            "{state: PROVISIONED, ver: 1, shard: other(p.shard)}",
        )]),
        ("flip-renames-foreign-spare", "madeKeepsShard", "created", pairs(&[
            SPARE_BELONGS,
            FLIP_ACTIVATES,
            FENCE_NAMES,
        ])),
        ("flip-skips-displaced-name", "flipNamesShard", "spared", vec![pair(
            "dver: if (displaced.shard == p.shard) 0 else displaced.ver",
            "dver: 0",
        )]),
        ("fence-unnames-spare", "flipNamesShard", "spared", vec![pair(
            FENCE_WRITE,
            "{...s.vrecs.get(p.vol), shard: 0, ver: p.vver + 1}",
        )]),
        ("flip-skips-named-first-volume", "displacedLeftActive", "named-spared", vec![pair(
            "shard: if (stood.shard == p.shard and stood.state < ACTIVE) 0 else stood.shard",
            "shard: stood.shard",
        )]),
        ("displace-keeps-state", "displacedLeftActive", "spared", vec![pair(
            "state: displacedState(s.vrecs.get(first(p.shard)).state)",
            "state: s.vrecs.get(first(p.shard)).state",
        )]),
        ("belongs-admits-unnamed", "retireNamesShard", "init", vec![pair(
            BELONGS,
            "bool = named == shard or named == 0",
        )]),
        ("belongs-admits-other-shard", "retireNamesShard", "created", vec![pair(
            BELONGS,
            "bool = named != 0",
        )]),
        ("retire-ignores-shard", "namedActiveNotRetired", "init", vec![
            pair(format!(r#"{RETIRE_BELONGS}      else go(p, "retire")"#), r#"      else go(p, "retire")"#),
            pair(format!(r#"{RETIRE_BELONGS}      else done("settled")"#), r#"      else done("settled")"#),
        ]),
        ("spare-ignores-shard", "NameUnderNamedShard", "created", pairs(&[SPARE_BELONGS])),
        ("spare-admits-unnamed", "NameUnderNamedShard", "init", pairs(&[SPARE_NAMEABLE])),
    ]
}

fn colliding_token() -> Vec<String> {
    [
        created(),
        acts(&["lose(2)"]),
        op(2, "replacement", 2, 3),
        op(0, "release", 2, 2),
        op(2, "create", 2, 3),
        made(2, 3),
    ]
    .concat()
}

fn run_mutants() -> Vec<(&'static str, &'static str, Vec<String>, Mutations)> {
    vec![
        (
            "host-loss-flips",
            "flipNeedsLoss",
            [acts(&["hostLoss(1)"]), created()[1..].to_vec(), flip()].concat(),
            pairs(&HOST_LOSS_EVIDENCE),
        ),
        (
            "token-omits-shard",
            "createdIsMade",
            colliding_token(),
            pairs(&[
                TOKEN_OMITS_SHARD,
                (
                    r#"if (vrec.state == PROVISIONED and vrec.shard == p.shard) go(p, "record")"#,
                    r#"if (vrec.state == PROVISIONED) go(p, "record")"#,
                ),
            ]),
        ),
    ]
}

type Replacements = &'static [(&'static str, &'static str)];
type Refusals = &'static [(&'static str, &'static str)];

macro_rules! refused_spare {
    ($named:literal) => {
        concat!(
            r#"ev.op == "flip" and ev.pc == "unused" and ev.res == "foreign" "#,
            $named
        )
    };
}

/// Each guarded search names the statement it keeps, its root, its mutations and the refusals it must reach,
/// each with the name of the case that reaches it. With the spare naming's judgment out, a typed flip of
/// shard 2 reads at `unused` a spare whose record names shard 1, shard 1's replacement, or one whose record
/// names no shard, shard 1's first volume; `activates` refuses both, and each record has its own case.
const GUARDS: &[(&str, &str, &str, Replacements, Refusals)] = &[(
    "flip-refuses-foreign-spare",
    "madeKeepsShard",
    "created",
    &[SPARE_BELONGS],
    &[
        (
            "flip-refuses-foreign-spare-reached",
            refused_spare!(
                "and volRecs.get(ev.vol).shard != 0 and volRecs.get(ev.vol).shard != ev.shard"
            ),
        ),
        (
            "flip-refuses-unnamed-spare-reached",
            refused_spare!("and volRecs.get(ev.vol).shard == 0"),
        ),
    ],
)];

const BLOCKS: &[(&str, &str, &str, Replacements)] = &[
    (
        "nameable-refuses-own-shard",
        "witnessFlipped",
        "spared",
        &[(NAMEABLE, "bool = named == 0")],
    ),
    (
        "nameable-refuses-unnamed",
        "witnessDisplacedNamed",
        "spared",
        &[(NAMEABLE, "bool = named == shard")],
    ),
];

fn guard_runs() -> Vec<(
    &'static str,
    &'static str,
    Vec<String>,
    Mutations,
    &'static str,
)> {
    vec![(
        "record-name-refuses-colliding-token",
        "createdIsMade",
        colliding_token(),
        pairs(&[TOKEN_OMITS_SHARD]),
        concat!(
            r#"ev.op == "create" and ev.pc == "reread" and ev.res == "conflict" "#,
            r#"and receipts.get(2).phase == "issued" and volRecs.get(3).shard == 1 and madeVols.size() == 1"#
        ),
    )]
}

fn declaration(name: String) -> CaseFields {
    CaseFields {
        family: "loss".into(),
        ..CaseFields::new(name)
    }
}

fn bounded(bound: impl ToString) -> Settings {
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), bound.to_string());
    settings
}

fn find<'a>(roots: &'a [Root], name: &str) -> Result<&'a Root, Refusal> {
    roots
        .iter()
        .find(|root| root.name == name)
        .ok_or_else(|| Refusal(format!("loss: no root is named {name}")))
}

fn stand_of(root: &str) -> Option<&'static str> {
    STANDS
        .iter()
        .find(|&&(name, _)| name == root)
        .map(|&(_, stand)| stand)
}

fn stand(root: &str) -> Result<&'static str, Refusal> {
    stand_of(root).ok_or_else(|| Refusal(format!("loss: root {root} has no stand")))
}

/// The action a `rooted` wrapper admits at every turn behind its prefix.
const FREE: &str = "step";

/// The turn a `rooted` wrapper scripts behind its prefix where it holds the root's stand: the
/// stand ahead of `moves`.
fn guarded(stand: &str, moves: &str) -> String {
    format!("{stand}, {moves}")
}

fn rooted(prefix: &[String], stand: Option<&str>) -> String {
    rooted_under(prefix, stand, FREE)
}

/// The action `named`, which a case that opens its history with it defines in its own frame: each first
/// volume's record names its shard and stands provisioned, as the create of a shard's first records stores it.
const NAMED_FIRST: &str = concat!(
    "  action named = all { ev.act == \"init\", count,\n",
    "    st' = {...st, vrecs: SHARDS.mapBy(s => {state: PROVISIONED, ver: 1, shard: s}), ",
    "ev: envEvent(\"named\", 0)} }\n"
);

/// What the frame of a case defines ahead of its own definitions: [`NAMED_FIRST`] where `actions` open with
/// `named`.
fn opening(actions: &[String]) -> &'static str {
    if actions.first().is_some_and(|first| first == "named") {
        NAMED_FIRST
    } else {
        ""
    }
}

fn rooted_under(prefix: &[String], stand: Option<&str>, moves: &str) -> String {
    let len = prefix.len();
    let mut action = format!("{}  action rooted = any {{\n", opening(prefix));
    for (at, step) in prefix.iter().enumerate() {
        writeln!(action, "    all {{ turn == {at}, {step} }},")
            .expect("a String takes every write");
    }
    match stand.filter(|stand| !stand.is_empty()) {
        Some(stand) => writeln!(
            action,
            "    all {{ turn == {len}, {} }},\n    all {{ turn > {len}, {moves} }},",
            guarded(stand, moves)
        ),
        None => writeln!(action, "    all {{ turn >= {len}, {moves} }},"),
    }
    .expect("a String takes every write");
    action.push_str("  }\n");
    action
}

/// The cases [`generate`] gives over the family's tables, generated once a process, and none
/// where the generator refuses them, so that [`stepped`] then states nothing.
#[cfg(target_os = "linux")]
static GENERATED: LazyLock<Vec<Case>> =
    LazyLock::new(|| generate(&roots(), &checkpoints()).unwrap_or_default());

/// Each wrapper [`rooted_under`] writes over the family's roots with the turns it scripts and the
/// action it admits behind them, written once a process in the roots' order: a root's wrapper
/// with the root's prefix, then the wrapper that holds the root's stand, which scripts the stand
/// ahead of the root's action as one turn more.
#[cfg(target_os = "linux")]
static WRAPPERS: LazyLock<Vec<(String, Vec<String>, &'static str)>> = LazyLock::new(|| {
    let mut wrappers = Vec::new();
    for root in roots() {
        let moves = root.moves;
        let plain = rooted_under(&root.prefix, None, moves);
        wrappers.push((plain, root.prefix.clone(), moves));
        if let Some(stand) = stand_of(root.name) {
            let turns = root
                .prefix
                .iter()
                .cloned()
                .chain([guarded(stand, moves)])
                .collect();
            let held = rooted_under(&root.prefix, Some(stand), moves);
            wrappers.push((held, turns, moves));
        }
    }
    wrappers
});

/// `stepped` states what the `rooted` wrapper of the search `case` scripts: the turns of the
/// wrapper of [`WRAPPERS`] that the case's `extra` opens with, a root's prefix and one turn
/// more for a wrapper that holds the root's stand. Behind those turns runs the root's action,
/// the model's `step` or its `withdrawing`, from the model's own `init` and over the model as
/// the case's `mutations` leave it. A case the command runs under another step or under none states nothing, and
/// neither does a case that is none of [`GENERATED`]: a text that opens with a wrapper and
/// goes on otherwise than the generator writes it can narrow the action the wrapper names.
#[cfg(target_os = "linux")]
pub(super) fn stepped(case: &Case) -> Option<Stepped> {
    let f = case.fields();
    if f.step.as_deref() != Some("rooted") || !GENERATED.contains(case) {
        return None;
    }
    let carried = |(wrapper, _, _): &&(String, Vec<String>, &str)| f.extra.starts_with(wrapper);
    let (_, turns, moves) = WRAPPERS.iter().find(carried)?;
    Some(Stepped {
        step: "rooted".into(),
        turns: turns.clone(),
        action: (*moves).into(),
        model_init: true,
        reduced: false,
    })
}

fn bound(root: &Root) -> Result<Integer, Refusal> {
    let Ok(free @ 1..) = u64::try_from(root.free) else {
        return Err(Refusal(format!(
            "root {}: the search must take at least one free action after its prefix",
            root.name
        )));
    };
    Ok(
        Integer::sum([&Integer::from(root.prefix.len()), &Integer::from(free)])
            .expect("the sum of two 64-bit counts has fewer digits than the limit"),
    )
}

/// `runSafety` conjoins the run's checkpoint clauses in table order ahead of its outcome.
fn checked(
    name: &str,
    recipe: &[String],
    points: &[&(i64, &str)],
    outcome: &str,
) -> Result<[Case; 2], Refusal> {
    let steps: Vec<&str> = recipe.iter().map(String::as_str).collect();
    let [run, reached] = forms::directed("loss", name, &steps, outcome)?;
    if points.is_empty() {
        return Ok([run, reached]);
    }
    let checks: String = points
        .iter()
        .map(|(at, state)| format!(" and (turn == {at} implies ({state}))"))
        .collect();
    let len = recipe.len();
    let run = Case::try_from(CaseFields {
        extra: format!(
            "  val runSafety = safety{checks} and (turn == {len} implies ({outcome}))\n"
        ),
        ..run.fields().clone()
    })?;
    Ok([run, reached])
}

fn generate(
    roots: &[Root],
    checkpoints: &[(&str, Vec<(i64, &str)>)],
) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck("loss")?];
    cases.push(Case::try_from(CaseFields {
        command: Command::Replay,
        ..declaration("loss-replay".into())
    })?);
    for root in roots {
        let len = root.prefix.len();
        let conjunct = if len == 0 {
            String::new()
        } else {
            format!(" and (turn == {len} implies ({}))", stand(root.name)?)
        };
        let limit = bound(root)?;
        cases.push(Case::try_from(CaseFields {
            invariant: Some("rootSafety".into()),
            settings: bounded(&limit),
            step: Some("rooted".into()),
            extra: format!(
                "{}  val rootSafety = {}{conjunct}\n",
                rooted_under(&root.prefix, None, root.moves),
                root.holds()
            ),
            depth: Some(Depth::after(&limit)),
            ..declaration(format!("loss-safety-{}", root.name))
        })?);
    }
    for &(witness, name) in WITNESSES {
        let root = find(roots, name)?;
        cases.push(Case::try_from(CaseFields {
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            settings: bounded(bound(root)?),
            step: Some("rooted".into()),
            after: Some((root.prefix.len() + 1).into()),
            extra: format!(
                "{}  val unreached = not({witness})\n",
                rooted_under(&root.prefix, None, root.moves)
            ),
            ..declaration(format!("loss-reach-{witness}"))
        })?);
    }
    let runs = runs();
    for (name, points) in checkpoints {
        let Some((_, recipe, _)) = runs.iter().find(|(run, _, _)| run == name) else {
            return Err(Refusal(format!(
                "checkpoints name {name}, which is no directed run"
            )));
        };
        for (at, _) in points {
            if !usize::try_from(*at).is_ok_and(|at| 0 < at && at <= recipe.len()) {
                return Err(Refusal(format!(
                    "{name}: checkpoint turn {at} lies outside its recipe"
                )));
            }
        }
    }
    for (name, recipe, outcome) in &runs {
        let points: Vec<_> = checkpoints
            .iter()
            .filter(|(run, _)| run == name)
            .flat_map(|(_, points)| points)
            .collect();
        cases.extend(checked(name, recipe, &points, outcome)?);
    }
    for (name, recipe, outcome) in named_runs() {
        for case in checked(name, &recipe, &[], outcome)? {
            cases.push(Case::try_from(CaseFields {
                extra: format!("{}{}", opening(&recipe), case.fields().extra),
                ..case.fields().clone()
            })?);
        }
    }
    for (name, recipe, outcome) in withdrawn_runs() {
        let [run, reached] = checked(name, &recipe, &[], outcome)?;
        let len = recipe.len();
        let run = Case::try_from(CaseFields {
            extra: format!(
                "  val runSafety = withdrawnSafety and (turn == {len} implies ({outcome}))\n"
            ),
            ..run.fields().clone()
        })?;
        cases.extend([run, reached]);
    }
    for (name, statement, root, mutations) in mutants() {
        let stand = stand_of(root);
        let root = find(roots, root)?;
        cases.push(Case::try_from(CaseFields {
            invariant: Some(statement.into()),
            expected: Expected::Violation,
            settings: bounded(bound(root)?),
            step: Some("rooted".into()),
            after: Some((root.prefix.len() + 1).into()),
            extra: rooted_under(&root.prefix, stand, root.moves),
            mutations,
            ..declaration(format!("loss-mutant-{name}"))
        })?);
    }
    for (name, statement, recipe, mutations) in run_mutants() {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(statement.into()),
            expected: Expected::Violation,
            settings: bounded(recipe.len()),
            recipe,
            mutations,
            ..declaration(format!("loss-mutant-{name}"))
        })?);
    }
    for &(name, statement, root, mutations, refusals) in GUARDS {
        let root = find(roots, root)?;
        let len = root.prefix.len();
        let limit = bound(root)?;
        let guarded = CaseFields {
            settings: bounded(&limit),
            step: Some("rooted".into()),
            mutations: pairs(mutations),
            ..declaration(format!("loss-guard-{name}"))
        };
        let stand = stand(root.name)?;
        cases.push(Case::try_from(CaseFields {
            invariant: Some("guarded".into()),
            depth: Some(Depth::after(&limit)),
            extra: format!(
                "{}  val guarded = {statement} and (turn == {len} implies ({stand}))\n",
                rooted(&root.prefix, None)
            ),
            ..guarded.clone()
        })?);
        for &(reached, refusal) in refusals {
            cases.push(Case::try_from(CaseFields {
                name: format!("loss-guard-{reached}"),
                invariant: Some("unreached".into()),
                expected: Expected::Violation,
                after: Some((len + 1).into()),
                extra: format!(
                    "{}  val unreached = not({refusal})\n",
                    rooted(&root.prefix, Some(stand))
                ),
                ..guarded.clone()
            })?);
        }
    }
    for &(name, witness, root, mutations) in BLOCKS {
        let root = find(roots, root)?;
        let limit = bound(root)?;
        cases.push(Case::try_from(CaseFields {
            invariant: Some("blocked".into()),
            settings: bounded(&limit),
            step: Some("rooted".into()),
            mutations: pairs(mutations),
            depth: Some(Depth::after(&limit)),
            extra: format!(
                "{}  val blocked = not({witness}) and (turn == {} implies ({}))\n",
                rooted(&root.prefix, None),
                root.prefix.len(),
                stand(root.name)?
            ),
            ..declaration(format!("loss-block-{name}"))
        })?);
    }
    for (name, statement, recipe, mutations, outcome) in guard_runs() {
        let len = recipe.len();
        let guarded = CaseFields {
            recipe,
            mutations,
            settings: bounded(len),
            ..declaration(format!("loss-guard-{name}"))
        };
        cases.push(Case::try_from(CaseFields {
            invariant: Some("guarded".into()),
            extra: format!("  val guarded = {statement} and (turn == {len} implies ({outcome}))\n"),
            ..guarded.clone()
        })?);
        cases.push(Case::try_from(CaseFields {
            name: format!("loss-guard-{name}-reached"),
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            trace: Some((len + 1).into()),
            extra: format!("  val unreached = not(turn == {len} and ({outcome}))\n"),
            ..guarded
        })?);
    }
    Ok(cases)
}

fn frame(limit: &str, extra: &str, recipe: Option<&[&str]>) -> String {
    let extra = format!("{extra}{}", turned(recipe));
    module("lossCase", "loss", &format!("BOUND = {limit}"), &extra)
}

fn replay_declaration(case: &Case) -> Result<super::Declaration, Refusal> {
    if case.fields().name == DETECT_WITNESS_REPLAY {
        return Err(Refusal(format!(
            "{DETECT_WITNESS_REPLAY}: the loss replay requires committed traces"
        )));
    }
    let traces = replay_jobs()?
        .iter()
        .map(|trace| {
            let mut metadata = Object::new();
            fixtures::trace_fields(&mut metadata, REPLAY_STYLE, trace);
            super::Trace::new(trace.name(), "loss.qnt", metadata)
        })
        .collect::<Result<_, _>>()?;
    super::Declaration::new(
        "crates/kestrike/src/failover/loss_replay_fixtures",
        "loss",
        traces,
    )
}

pub(crate) fn replay_jobs() -> Result<Vec<Trace>, Refusal> {
    let mut jobs = Vec::new();
    let directed = runs().into_iter().map(|(name, actions, _)| {
        let suffix = name
            .strip_prefix("loss-run-")
            .expect("a loss run has its family prefix");
        (format!("run_{}", suffix.replace('-', "_")), actions)
    });
    for (name, actions) in directed.chain(
        replay_recipes::recipes()
            .into_iter()
            .map(|(name, actions)| (name.into(), actions)),
    ) {
        let recipe: Vec<_> = actions.iter().map(String::as_str).collect();
        let text = frame(&actions.len().to_string(), "", Some(&recipe));
        jobs.push(Trace::directed(
            name,
            DIRECTED_SEED,
            actions,
            text,
            Vec::new(),
        ));
    }
    let bound = |root: &Root| root.moves == FREE && opening(&root.prefix).is_empty();
    for root in roots().into_iter().filter(bound) {
        let seeds = match root.name {
            "issued" | "released" | "failed" => [0x7900, 0x7901, 0x7902, 0x7904],
            "racing" => [0x7900, 0x7902, 0x7903, 0x7904],
            _ => [0x7900, 0x7901, 0x7902, 0x7903],
        };
        let steps = root
            .prefix
            .len()
            .checked_add(REPLAY_FREE_STEPS)
            .ok_or_else(|| Refusal(format!("loss: root {} exceeds the step count", root.name)))?;
        let extra = rooted(&root.prefix, None);
        let prefix = Value::Array(
            root.prefix
                .into_iter()
                .map(|action| Value::String(action.into()))
                .collect(),
        );
        for seed in seeds {
            let name = format!("step_{}_{seed:x}", root.name);
            let metadata = vec![
                ("root", Value::String(root.name.into())),
                ("prefix", prefix.clone()),
            ];
            let trace = Trace::new(
                name,
                seed,
                None,
                steps,
                |steps, _| frame(&steps.to_string(), &extra, None),
                metadata,
            );
            jobs.push(trace.seeded_step("rooted"));
        }
    }
    Ok(jobs)
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    if unfenced::owns(case) {
        return unfenced::inputs(case, source, |path| {
            model_text(path, super::traces::bounded)
        });
    }
    if succession::owns(case) {
        return succession::inputs(case, source, |path| {
            model_text(path, super::traces::bounded)
        });
    }
    if overtaken::owns(case) {
        return overtaken::inputs(case, source, |path| {
            model_text(path, super::traces::bounded)
        });
    }
    let bindings = forms::bindings(CONSTANTS, case);
    forms::framed_with(case, source, "loss", &bindings, turned, |path| {
        model_text(path, super::traces::bounded)
    })
}

fn model_text(
    path: &Path,
    sized: impl FnOnce(&File, &Path) -> Result<u64, Refusal>,
) -> Result<String, Refusal> {
    let failed = |e: io::Error| Refusal(format!("{}: {e}", path.display()));
    let file = super::traces::open_for_read(path).map_err(failed)?;
    match sized(&file, path) {
        Ok(size) => read_sized(file, size, crate::fixtures::close).map_err(failed),
        Err(refusal) => {
            crate::fixtures::close(file).map_err(failed)?;
            Err(refusal)
        }
    }
}

fn argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _model: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    match f.command {
        Command::Replay => return Ok(forms::replay_argv(REPLAY_TEST)),
        Command::Typecheck => {
            let model = if unfenced::owns(case) {
                unfenced::MODEL
            } else if succession::owns(case) {
                succession::MODEL
            } else if overtaken::owns(case) {
                overtaken::MODEL
            } else {
                "loss.qnt"
            };
            return Ok(forms::typecheck_argv(quint, model));
        }
        Command::Tlc | Command::Simulate => {}
    }
    let Some(invariant) = f
        .invariant
        .as_deref()
        .filter(|invariant| !invariant.is_empty())
    else {
        return Err(Refusal(format!(
            "{}: the loss command names no invariant",
            f.name
        )));
    };
    let step = if f.recipe.is_empty() {
        f.step.as_deref().filter(|step| !step.is_empty())
    } else {
        Some("recipe")
    };
    Ok(forms::verify_argv(
        quint, directory, port, "lossCase", invariant, step,
    ))
}
