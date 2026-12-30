//! `quint/succession.qnt` models the claim of a single-reach shard's next generation and the change to it.
//!
//! Each case carries `quint/succession.qnt` as its sole model input. Each root specifies the instance to search.

use std::path::Path;

use super::super::{Case, CaseFields, Command, Depth, Expected, InputTexts, Refusal, forms};
use super::{FREE, acts, bounded, declaration, pair, rooted_under};
use crate::fixtures::case::turned;
use crate::json::Integer;

#[cfg(test)]
#[path = "loss_succession_tests.rs"]
mod tests;

pub(super) const MODEL: &str = "succession.qnt";
const PREFIX: &str = "loss-succession-";
/// `REACH` limits witness and mutation searches to 40 turns after the root prefix. Each search stops at the first
/// violation.
const REACH: usize = 40;

pub(super) fn owns(case: &Case) -> bool {
    case.fields().name.starts_with(PREFIX)
}

fn requests(p: u32, count: usize) -> Vec<String> {
    vec![format!("request({p})"); count]
}

/// `picked` leaves loop `p` at its W3 for `disk`.
fn picked(p: u32, sh: u32, disk: u32) -> Vec<String> {
    [
        vec![format!("begin({p}, {sh}, true)"), format!("read({p})")],
        requests(p, 2),
        vec![format!("pick({p}, {disk})")],
    ]
    .concat()
}

/// `fenced` takes loop `p` from its W3 to its W7.
fn fenced(p: u32) -> Vec<String> {
    [
        requests(p, 2),
        vec![format!("look({p}, true)")],
        requests(p, 2),
    ]
    .concat()
}

fn flipped(p: u32) -> Vec<String> {
    let read = format!("read({p})");
    [requests(p, 1), vec![read.clone(), read], requests(p, 2)].concat()
}

/// `second` leaves shard 1 at generation 2 on disk 1 with its tenure lost. The actions of `held` run right after the
/// loss of generation 1.
fn second(held: &[&str]) -> Vec<String> {
    [
        acts(&["bump(1)", "hostLoss(4)"]),
        acts(held),
        picked(0, 1, 1),
        fenced(0),
        flipped(0),
        acts(&["bump(1)", "hostLoss(1)"]),
    ]
    .concat()
}

fn stray() -> Vec<String> {
    acts(&[
        "hostLoss(4)",
        "begin(0, 1, true)",
        "read(0)",
        "request(0)",
        "begin(1, 1, false)",
        "read(1)",
        "request(1)",
        "pick(1, 3)",
        "stop(0)",
        "begin(0, 1, false)",
        "read(0)",
        "pick(0, 2)",
        "request(0)",
        "request(1)",
        "request(1)",
        "stop(0)",
        "stop(1)",
        "sweep(0, 2)",
        "read(0)",
        "read(0)",
        "request(0)",
    ])
}

fn crossed() -> Vec<String> {
    [
        acts(&["hostLoss(4)"]),
        picked(0, 1, 2),
        fenced(0),
        acts(&[
            "begin(1, 1, false)",
            "read(1)",
            "hostLoss(2)",
            "look(1, false)",
            "read(1)",
            "send(0)",
            "send(1)",
        ]),
    ]
    .concat()
}

fn claimed() -> Vec<String> {
    [
        acts(&["park(1)"]),
        picked(0, 1, 2),
        requests(0, 2),
        acts(&["stop(0)"]),
    ]
    .concat()
}

#[derive(Clone, Copy)]
struct Instance {
    shards: &'static str,
    last: &'static str,
    lists: &'static str,
    late: &'static str,
}

const NARROW: &str = "Map(0 -> Set(1, 2), 1 -> Set(2))";
const WIDE: &str = "Map(0 -> Set(1, 2), 1 -> Set(2, 3))";

const fn one(last: &'static str, lists: &'static str, late: &'static str) -> Instance {
    Instance {
        shards: "Set(1)",
        last,
        lists,
        late,
    }
}

const fn both(last: &'static str, lists: &'static str, late: &'static str) -> Instance {
    Instance {
        shards: "Set(1, 2)",
        last,
        lists,
        late,
    }
}

const WHOLE: Instance = both("3", WIDE, "2");

impl Instance {
    /// The frame's import carries the instance because `Dispatch::inputs` accepts only the loss model's constants as
    /// settings.
    fn imported(self, bound: usize, closed: bool, noted: bool) -> String {
        let Self {
            shards,
            last,
            lists,
            late,
        } = self;
        format!(
            "  import succession(BOUND = {bound}, CLOSED = {closed}, SHARDS = {shards}, LAST = {last}, \
             LISTS = {lists}, LATE = {late}, NOTED = {noted}).* from \"./succession\"\n"
        )
    }
}

struct Root {
    name: &'static str,
    instance: Instance,
    prefix: Vec<String>,
    /// `free` counts the free turns after the prefix. `None` searches the root's whole state graph.
    free: Option<usize>,
    stand: &'static str,
    /// The action the root's `rooted` wrapper admits at every turn behind its prefix.
    moves: &'static str,
}

/// The scheduler that adds a loop's read of a created disk that its disk list omits to [`FREE`].
const OMITTING: &str = "omitting";

impl Root {
    fn len(&self) -> usize {
        self.prefix.len()
    }

    /// `bound` is the model's `BOUND`. An unbounded search takes the root's own turn and one more, where the model's
    /// count stands still.
    fn bound(&self) -> usize {
        self.len() + self.free.unwrap_or(2)
    }
}

macro_rules! idle {
    () => {
        "LOOPS.forall(p => w.loops.get(p) == IDLE)"
    };
}

const AT_REST: &str = concat!(
    "SHARDS.forall(sh => w.shards.get(sh).g == 1 and w.receipts.get(sh).g == 0) and w.lost == Set() and ",
    idle!()
);
const AT_SECOND: &str = concat!(
    "w.shards.get(1) == {g: 2, vol: 1, ten: {e: 1, label: false}} and records(w.receipts.get(1), 1) ",
    r#"and w.lost == Set(1) and w.vols.get(4).state == "retired" and "#,
    idle!()
);

const CLAIMED: &str = concat!(
    r#"records(w.receipts.get(1), 2) and w.vols.get(2).state == "provisioning" "#,
    "and w.lost == Set(1) and w.down == Set() and ",
    idle!()
);

fn roots() -> Vec<Root> {
    let root = |name, instance, prefix, free, stand| Root {
        name,
        instance,
        prefix,
        free,
        stand,
        moves: FREE,
    };
    vec![
        root(
            "generations",
            one("3", NARROW, "0"),
            Vec::new(),
            None,
            AT_REST,
        ),
        root("flights", one("2", NARROW, "2"), Vec::new(), None, AT_REST),
        root(
            "labeled",
            one("2", WIDE, "0"),
            acts(&["bump(1)", "sign(1)", "hostLoss(4)"]),
            None,
            "w.shards.get(1).ten == {e: 1, label: false} and w.signing == Set(1) and w.lost == Set(1)",
        ),
        root("second", one("3", WIDE, "2"), second(&[]), None, AT_SECOND),
        root(
            "stale",
            one("3", WIDE, "2"),
            second(&["begin(1, 1, true)"]),
            None,
            concat!(
                r#"w.loops.get(1).pc == "receipt" and w.loops.get(1).g == 1 and w.loops.get(1).known "#,
                "and w.shards.get(1).g == 2 and w.lost == Set(1)"
            ),
        ),
        root(
            "stray",
            one("2", WIDE, "2"),
            stray(),
            None,
            concat!(
                "records(w.receipts.get(1), 3) and adoptable(w.vols.get(2), 1) ",
                r#"and w.loops.get(0).pc == "A2" and w.loops.get(0).disk == 2 and stands(w.loops.get(0))"#
            ),
        ),
        root(
            "shards",
            both("2", NARROW, "0"),
            acts(&["hostLoss(4)", "hostLoss(5)"]),
            None,
            concat!("w.lost == Set(1, 2) and w.down == Set(4, 5) and ", idle!()),
        ),
        root("whole", WHOLE, Vec::new(), Some(12), AT_REST),
        root("moved", WHOLE, second(&[]), Some(14), AT_SECOND),
        root(
            "contended",
            WHOLE,
            [
                acts(&["hostLoss(4)", "hostLoss(5)"]),
                picked(0, 1, 2),
                picked(1, 2, 2),
            ]
            .concat(),
            Some(14),
            concat!(
                r#"LOOPS.forall(p => w.loops.get(p).pc == "W3" and w.loops.get(p).disk == 2 "#,
                "and w.loops.get(p).shard == p + 1)"
            ),
        ),
        root(
            "crossed",
            WHOLE,
            crossed(),
            Some(14),
            concat!(
                r#"w.late.map(x => x.row) == Set("W7", "A1") and records(w.receipts.get(1), 2) "#,
                "and w.down.contains(2) and ",
                idle!()
            ),
        ),
        Root {
            moves: OMITTING,
            ..root(
                "omitted",
                one("3", NARROW, "2"),
                claimed(),
                Some(18),
                CLAIMED,
            )
        },
        root(
            "claimed",
            one("3", NARROW, "2"),
            claimed(),
            Some(18),
            CLAIMED,
        ),
    ]
}

const WITNESSES: &[(&str, &str)] = &[
    ("witnessReceiptOpened", "flights"),
    ("witnessReceiptIssued", "flights"),
    ("witnessMarkRaised", "claimed"),
    ("witnessLabelPastMark", "labeled"),
    ("witnessLabelJudged", "labeled"),
    ("witnessShardConfirmed", "second"),
    ("witnessSweepCostsDisk", "stray"),
    ("witnessDisplacedSwept", "second"),
    ("witnessDiskClaimed", "contended"),
    ("witnessClaimRefused", "contended"),
    ("witnessDiskAdopted", "contended"),
    ("witnessVolumeRecorded", "contended"),
    ("witnessTwoInFlight", "contended"),
    ("witnessLateMoveLands", "crossed"),
    ("witnessLateMoveRefused", "crossed"),
    ("witnessVolumeAttached", "claimed"),
    ("witnessVolumeFenced", "claimed"),
    ("witnessShardMoved", "claimed"),
    ("witnessFinishWithoutEvidence", "claimed"),
    ("witnessDisplacedRetired", "claimed"),
    ("witnessClaimFenced", "claimed"),
    ("witnessClaimRetired", "claimed"),
    ("witnessNextAttempt", "claimed"),
    ("witnessAttachRefused", "claimed"),
    ("witnessFenceRefused", "claimed"),
    ("witnessMoveRefused", "claimed"),
    ("witnessRetireRefused", "claimed"),
    ("witnessOmittedRetired", "omitted"),
];

type Mutant = (
    &'static str,
    &'static str,
    &'static str,
    (&'static str, &'static str),
);

const PICKS_USED: (&str, &str) = (
    r#"= v.state == "provisioning" and v.shard == sh and not(v.attached)"#,
    r#"= v.shard == sh and v.state != "retired""#,
);
const TAKES_FOREIGN: (&str, &str) = (
    "behind(s.loops.get(p), w.shards.get(l.shard).vol) else IDLE",
    r#"behind(s.loops.get(p), w.shards.get(l.shard).vol) else if (l.pc == "W3") {...l, pc: "W4"} else IDLE"#,
);

const MUTANTS: &[Mutant] = &[
    (
        "retire-reads-volume-behind-fence",
        "activeNotRetired",
        "claimed",
        (
            "bool = l.cur.contains(record(l.pc))",
            r#"bool = l.pc == "A2" or l.cur.contains(record(l.pc))"#,
        ),
    ),
    (
        "move-reads-shard-behind-fence",
        "activeNotRetired",
        "claimed",
        (
            r#"l.pc == "W6", not(l.cur.contains("S"))"#,
            r#"l.pc == "W7", not(l.cur.contains("S"))"#,
        ),
    ),
    (
        "claim-overwrites-later-receipt",
        "markStays",
        "stale",
        (
            "if (l.known and r.g <= l.g and l.g < LAST)",
            "if (l.known and not(ahead(r, l.g)) and l.g < LAST)",
        ),
    ),
    (
        "claim-retires-unfenced",
        "activeNotRetired",
        "claimed",
        (
            r#"pc: "again", cur: dropping({...l, cur: holding(l, "V")}, "S")"#,
            r#"pc: "A2", cur: holding(l, "V")"#,
        ),
    ),
    (
        "move-skips-volume-fence",
        "activeNotRetired",
        "claimed",
        (
            r#"{...l, pc: "W6", cur: holding(l, "V")}"#,
            r#"{...l, pc: "W7", cur: holding(l, "V")}"#,
        ),
    ),
    (
        "sweep-retires-unfenced",
        "activeNotRetired",
        "claimed",
        (
            r#"{...l, pc: "A1", g: 0, adoptable: false"#,
            r#"{...l, pc: "A2", g: 0, adoptable: false"#,
        ),
    ),
    (
        "sweep-takes-adoptable",
        "sweepSparesAdoptable",
        "flights",
        ("else if (held or adopts) IDLE", "else if (held) IDLE"),
    ),
    (
        "finish-ignores-mark",
        "moveNeedsLoss",
        "claimed",
        ("= ahead(r, g) and r.mark == ten", "= ahead(r, g)"),
    ),
    (
        "finish-ignores-label",
        "moveReadsMark",
        "labeled",
        (
            "= ahead(r, g) and r.mark == ten",
            "= ahead(r, g) and r.mark.e == ten.e",
        ),
    ),
    (
        "pick-takes-used-disk",
        "diskServesOnce",
        "second",
        PICKS_USED,
    ),
    (
        "refused-claim-takes-foreign-disk",
        "namesOwnUsed",
        "contended",
        TAKES_FOREIGN,
    ),
    (
        "refused-claim-shares-disk",
        "diskServesOnce",
        "contended",
        TAKES_FOREIGN,
    ),
    (
        "next-attempt-needs-memory",
        "finishOwed",
        "claimed",
        (
            r#"if (attemptLeft(l.shard) or not(l.cur.contains("R"))) {...l, pc: "A3", disk: 0} else IDLE"#,
            "IDLE",
        ),
    ),
];

fn judged_anew() -> Vec<String> {
    [
        acts(&["bump(1)", "sign(1)", "park(1)"]),
        picked(0, 1, 2),
        acts(&["label(1, true)"]),
        fenced(0),
        requests(0, 1),
        acts(&[
            "begin(1, 1, false)",
            "read(1)",
            "look(1, true)",
            "begin(1, 1, true)",
            "read(1)",
            "request(1)",
            "look(1, true)",
        ]),
        requests(1, 2),
    ]
    .concat()
}

fn returned_twice() -> Vec<String> {
    [
        second(&[]),
        acts(&["begin(1, 1, true)", "read(1)"]),
        requests(1, 3),
        acts(&["pick(1, 2)"]),
        fenced(1),
        flipped(1),
    ]
    .concat()
}

fn sent_twice() -> Vec<String> {
    [
        acts(&["park(1)"]),
        picked(0, 1, 2),
        fenced(0),
        acts(&[
            "send(0)",
            "hostLoss(2)",
            "begin(0, 1, false)",
            "read(0)",
            "look(0, false)",
            "read(0)",
            "send(0)",
        ]),
        acts(&[r#"land("A1")"#, r#"land("W7")"#]),
        acts(&["begin(1, 1, false)", "read(1)", "look(1, false)", "read(1)"]),
        requests(1, 3),
    ]
    .concat()
}

fn runs() -> Vec<(&'static str, Instance, Vec<String>, &'static str)> {
    vec![
        (
            "late-label-is-judged-anew",
            one("2", NARROW, "0"),
            judged_anew(),
            concat!(
                "w.shards.get(1) == {g: 2, vol: 2, ten: FIRST} ",
                r#"and w.receipts.get(1) == {g: 2, attempt: 1, phase: "created", vol: 2, mark: {e: 1, label: true}}"#
            ),
        ),
        (
            "owner-returns-in-each-generation",
            one("3", WIDE, "0"),
            returned_twice(),
            concat!(
                "w.shards.get(1) == {g: 3, vol: 2, ten: FIRST} ",
                r#"and w.receipts.get(1) == {g: 3, attempt: 1, phase: "created", vol: 2, mark: {e: 1, label: false}} "#,
                r#"and w.vols.get(1).state == "retired" and w.vols.get(4).state == "retired""#
            ),
        ),
        (
            "two-late-writes-of-one-loop",
            one("2", NARROW, "2"),
            sent_twice(),
            concat!(
                "w.shards.get(1) == {g: 1, vol: 4, ten: FIRST} and w.late == Set() ",
                r#"and w.receipts.get(1) == {g: 2, attempt: 2, phase: "open", vol: 0, mark: FIRST} "#,
                r#"and w.vols.get(2).state == "retired""#
            ),
        ),
    ]
}

fn find<'a>(roots: &'a [Root], name: &str) -> Result<&'a Root, Refusal> {
    roots
        .iter()
        .find(|root| root.name == name)
        .ok_or_else(|| Refusal(format!("loss: no succession root is named {name}")))
}

fn violated(root: &Root, name: String, invariant: &str, noted: bool) -> CaseFields {
    let bound = root.len() + REACH;
    CaseFields {
        settings: bounded(bound),
        step: Some("rooted".into()),
        invariant: Some(invariant.into()),
        expected: Expected::Violation,
        after: Some((root.len() + 1).into()),
        extra: root.instance.imported(bound, false, noted)
            + &rooted_under(&root.prefix, Some(root.stand), root.moves),
        ..declaration(name)
    }
}

pub(super) fn cases() -> Result<Vec<Case>, Refusal> {
    let roots = roots();
    let mut cases = vec![Case::try_from(CaseFields {
        command: Command::Typecheck,
        ..declaration(format!("{PREFIX}typecheck"))
    })?];
    for root in &roots {
        cases.push(Case::try_from(CaseFields {
            settings: bounded(root.bound()),
            step: Some("rooted".into()),
            invariant: Some("rootSafety".into()),
            extra: format!(
                "{}{}  val rootSafety = safety and (turn == {} implies ({}))\n",
                root.instance
                    .imported(root.bound(), root.free.is_none(), false),
                rooted_under(&root.prefix, None, root.moves),
                root.len(),
                root.stand
            ),
            depth: root
                .free
                .map(|_| Depth::after(&Integer::from(root.bound()))),
            ..declaration(format!("{PREFIX}safety-{}", root.name))
        })?);
    }
    for &(witness, name) in WITNESSES {
        let root = find(&roots, name)?;
        let mut fields = violated(root, format!("{PREFIX}reach-{witness}"), "unreached", true);
        fields.extra += &format!("  val unreached = not({witness})\n");
        cases.push(Case::try_from(fields)?);
    }
    for (name, instance, recipe, outcome) in runs() {
        let steps: Vec<&str> = recipe.iter().map(String::as_str).collect();
        let imported = instance.imported(steps.len(), false, true);
        for case in forms::directed("loss", &format!("{PREFIX}run-{name}"), &steps, outcome)? {
            cases.push(Case::try_from(CaseFields {
                extra: imported.clone() + &case.fields().extra,
                ..case.fields().clone()
            })?);
        }
    }
    for &(name, statement, root, (old, new)) in MUTANTS {
        let root = find(&roots, root)?;
        cases.push(Case::try_from(CaseFields {
            mutations: vec![pair(old, new)],
            ..violated(root, format!("{PREFIX}mutant-{name}"), statement, false)
        })?);
    }
    Ok(cases)
}

pub(super) fn inputs(
    case: &Case,
    source: &Path,
    read: impl FnOnce(&Path) -> Result<String, Refusal>,
) -> Result<InputTexts, Refusal> {
    let model = forms::mutate(case, read(&forms::pure_joined(source, MODEL))?)?;
    let f = case.fields();
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let frame = format!(
        "module lossCase {{\n{}{}}}\n",
        f.extra,
        turned(Some(&recipe))
    );
    Ok(vec![(MODEL.into(), model), ("case.qnt".into(), frame)])
}
