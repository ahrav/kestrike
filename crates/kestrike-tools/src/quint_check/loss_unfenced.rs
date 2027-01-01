//! `quint/unfenced.qnt` models how a reconciler replaces an unfenced generation.
//!
//! Each case's frame imports the whole model. The `rooted` wrapper holds the turn bound.

use std::fmt::Write as _;
use std::path::Path;

use super::super::{Case, CaseFields, Command, Depth, Expected, InputTexts, Refusal, forms};
use super::{bounded, declaration, pair};
use crate::fixtures::case::turned;
use crate::json::Integer;

#[cfg(test)]
#[path = "loss_unfenced_tests.rs"]
mod tests;

pub(super) const MODEL: &str = "unfenced.qnt";
const PREFIX: &str = "loss-unfenced-";
const FREE: &str = "step";

pub(super) fn owns(case: &Case) -> bool {
    case.fields().name.starts_with(PREFIX)
}

fn reps(action: &str, count: usize) -> Vec<String> {
    vec![action.to_owned(); count]
}

fn loss_op(name: &str, requests: usize) -> Vec<String> {
    let mut actions = vec![format!(r#"lossBegin(1, "{name}", 1)"#)];
    actions.extend(reps("lossRequest(1)", requests));
    actions
}

fn owner(g: u32, requests: usize) -> Vec<String> {
    let mut actions = vec![format!("ownerStart({g})")];
    actions.extend(reps(&format!("ownerRequest({g})"), requests));
    actions
}

fn replaced() -> Vec<String> {
    [
        owner(1, 7),
        vec!["ownerCover(1)".into(), "lossLose(1)".into()],
        loss_op("replacement", 3),
        loss_op("create", 3),
        vec![r#"lossCall(1, "make", true)"#.into()],
        reps("lossRequest(1)", 2),
        loss_op("flip", 11),
    ]
    .concat()
}

fn lost() -> Vec<String> {
    [replaced(), vec!["lossHostLoss(1)".into()]].concat()
}

fn step(p: u32, requests: usize) -> Vec<String> {
    let mut actions = vec![format!("loopBegin({p})")];
    actions.extend(reps(&format!("loopRequest({p})"), requests));
    actions
}

fn sealed() -> Vec<String> {
    [lost(), step(1, 4)].concat()
}

fn listed() -> Vec<String> {
    [
        vec!["loopRequest(1)".into(), "leave(2)".into()],
        reps("loopRequest(1)", 2),
    ]
    .concat()
}

struct Root {
    name: &'static str,
    prefix: Vec<String>,
    free: usize,
    moves: &'static str,
    stand: &'static str,
}

macro_rules! idle {
    () => {
        r#"LOOPS.forall(p => loop(p).pc == "idle")"#
    };
}

fn roots() -> Vec<Root> {
    let root = |name, prefix, free, stand| Root {
        name,
        prefix,
        free,
        moves: FREE,
        stand,
    };
    let spared = Root {
        moves: "spared",
        ..root(
            "spared",
            lost(),
            14,
            concat!(
                "record.g == 2 and replaced and ownerLost and ex.marks == Set() and ",
                idle!()
            ),
        )
    };
    let holding = Root {
        moves: "holding",
        ..root(
            "holding",
            lost(),
            14,
            concat!(
                "record.g == 2 and replaced and ownerLost and ex.marks == Set() and ",
                idle!()
            ),
        )
    };
    vec![
        root(
            "fresh",
            vec!["lossHostLoss(1)".into()],
            12,
            concat!(
                "record.g == 1 and ownerLost and ex.page.fence == 0 and ",
                idle!()
            ),
        ),
        root(
            "living",
            replaced(),
            12,
            concat!(
                "record.g == 2 and replaced and not(ownerLost) and ",
                idle!()
            ),
        ),
        root(
            "replaced",
            lost(),
            20,
            concat!(
                r#"record.g == 2 and replaced and ownerLost and own(1).pc == "cover" and own(2).pc == "idle" and "#,
                idle!()
            ),
        ),
        root(
            "fencing",
            [lost(), owner(2, 6)].concat(),
            14,
            concat!(
                r#"own(2).pc == "fence" and ex.activated.contains(2) and ex.page.fence == session(1, 1) and "#,
                idle!()
            ),
        ),
        root(
            "raced",
            [lost(), owner(2, 6), step(1, 3)].concat(),
            14,
            r#"own(2).pc == "fence" and loop(1).pc == "seal" and own(2).pver == loop(1).pver"#,
        ),
        root(
            "served",
            [lost(), owner(2, 7)].concat(),
            12,
            concat!(
                "own(2).serving and ex.page.fence == session(2, 1) and ",
                idle!()
            ),
        ),
        root(
            "sealed",
            sealed(),
            16,
            r#"ex.page.fence == sealOver(2) and loop(1).pc == "detach" and record.g == 2"#,
        ),
        root(
            "exited",
            [sealed(), listed(), reps("loopRequest(1)", 2)].concat(),
            14,
            concat!(
                "record.g == 3 and ex.exits == Set({read: 2, over: 2}) and ",
                idle!()
            ),
        ),
        root(
            "dueling",
            [
                sealed(),
                listed(),
                vec!["loopRequest(1)".into()],
                step(2, 6),
            ]
            .concat(),
            12,
            r#"LOOPS.forall(p => loop(p).pc == "flip") and record.g == 2"#,
        ),
        spared,
        holding,
        root(
            "lossy",
            [lost(), vec!["lossLoseActive".into()]].concat(),
            12,
            concat!(
                "record.g == 2 and replaced and ownerLost and activeLost and ",
                idle!()
            ),
        ),
        root(
            "dying",
            [lost(), owner(2, 6), vec!["lossLoseActive".into()]].concat(),
            14,
            concat!(
                r#"own(2).pc == "fence" and ex.activated.contains(2) and activeLost and "#,
                idle!()
            ),
        ),
    ]
}

const WITNESSES: &[(&str, &str)] = &[
    ("witnessNewShardWaits", "fresh"),
    ("witnessLivingRetained", "living"),
    ("witnessSealed", "replaced"),
    ("witnessFenceBehindSeal", "raced"),
    ("witnessSealWithdraws", "raced"),
    ("witnessSealBehindFence", "raced"),
    ("witnessFencedRetained", "raced"),
    ("witnessExitOverActivation", "raced"),
    ("witnessSealFound", "sealed"),
    ("witnessExit", "sealed"),
    ("witnessFlipBehindBump", "sealed"),
    ("witnessBumpBehindFlip", "sealed"),
    ("witnessReturnBehindDetach", "sealed"),
    ("witnessSuccessorServes", "exited"),
    ("witnessSealedRespared", "spared"),
    ("witnessOwnerReturnsUnderMove", "spared"),
    ("witnessHoldStopsSeal", "holding"),
    ("witnessSealStopsHold", "holding"),
    ("witnessExitEnded", "dying"),
];

const SEALS: &str = concat!(
    "else stepped(if (marked(\"barred\")) {...ex, marks: ex.marks.union(Set(\"blind\"))} else ex,\n",
    "        p, {...l, pc: \"back\", pver: ex.page.ver, pent: ex.page.entries}, \"\")"
);
const SPARE: &str =
    "      else if (marked(\"bare\")) rest(p, \"spare\")\n      else if (marked(\"barred\"))";
const LOSS_ROAD: &str = concat!(
    "      else if (activeLost) on(p, {...l, pc: \"detach\"})\n",
    "      else if (marked(\"bare\")) rest(p, \"spare\")\n      else if (marked(\"barred\"))"
);
const SKIPS_SEAL: (&str, &str) = (SEALS, r#"else on(p, {...l, pc: "detach"})"#);
const FENCED: &str = concat!(
    "      if (fencedAt(ex.page.fence, l.gen) and not(marked(\"ended\"))) rest(p, \"fenced\")\n",
    "      else if (ex.page.fence == sealOver"
);

const UNLOST: (&str, &str) = (
    r#"all { activeLost, ownerLost, began(p, "lost") }"#,
    r#"all { ownerLost, began(p, "lost") }"#,
);

type Mutant = (
    &'static str,
    &'static str,
    &'static str,
    (&'static str, &'static str),
);

const MUTANTS: &[Mutant] = &[
    ("step-skips-seal", "ServesOwnVolume", "fencing", SKIPS_SEAL),
    (
        "seal-below-next-generation",
        "ServesOwnVolume",
        "raced",
        (
            "pure def sealOver(g: int): int = (g + 1) * 8",
            "pure def sealOver(g: int): int = g * 8",
        ),
    ),
    (
        "seal-ignores-version",
        "ackedOnPage",
        "replaced",
        (
            r#"if (l.pc == "seal") ex.page.ver == l.pver else"#,
            r#"if (l.pc == "seal") true else"#,
        ),
    ),
    (
        "seal-drops-entries",
        "ackedOnPage",
        "replaced",
        (
            "{fence: sealOver(l.gen), entries: l.pent, ver:",
            "{fence: sealOver(l.gen), entries: Set(), ver:",
        ),
    ),
    (
        "step-ignores-fence",
        "exitNeedsUnfenced",
        "served",
        (FENCED, "      if (ex.page.fence == sealOver"),
    ),
    (
        "step-admits-first-generation",
        "HostLossCreatesNothing",
        "fresh",
        (
            r#"if (not(replaced)) rest(p, "outside")"#,
            r#"if (false) rest(p, "outside")"#,
        ),
    ),
    (
        "step-ignores-living-owner",
        "exitNeedsLoss",
        "living",
        ("      else if (not(l.lost)) rest(p, \"retain\")\n", ""),
    ),
    (
        "flip-ignores-version",
        "exitReplacesRead",
        "dueling",
        (
            "ex.page.ver == l.pver else record.ver == l.sver",
            "ex.page.ver == l.pver else true",
        ),
    ),
    (
        "step-detaches-unsealed-beside-lost-volume",
        "detachBehindSeal",
        "lossy",
        (SPARE, LOSS_ROAD),
    ),
    (
        "withdrawal-keeps-page-version",
        "sealBehindBarrier",
        "spared",
        (
            "{...drawing, page: {...ex.page, ver: ex.page.ver + 1}, bar: ex.page.ver + 1}",
            "{...drawing, bar: ex.page.ver + 1}",
        ),
    ),
    (
        "seal-ignores-move",
        "sealReadsNoMove",
        "spared",
        (
            concat!(
                "      else if (marked(\"barred\")) ",
                "stepped({...ex, marks: ex.marks.union(Set(\"waited\"))}, p, REST, \"attacher\")\n"
            ),
            "",
        ),
    ),
    (
        "seal-ignores-withdrawn-spare",
        "sealReadsSpare",
        "spared",
        (
            SPARE,
            concat!(
                "      else if (marked(\"bare\")) ",
                "stepped({...ex, marks: ex.marks.union(Set(\"spareless\"))},\n",
                "        p, {...l, pc: \"back\", pver: ex.page.ver, pent: ex.page.entries}, \"\")\n",
                "      else if (marked(\"barred\"))"
            ),
        ),
    ),
    (
        "seal-writes-no-receipt-back",
        "SealOrHold",
        "holding",
        (
            concat!(
                "      else stepped(remarked(written(l.pc == \"end\"), Set(), \"\"), p,\n",
                "        {...l, pc: if (l.pc == \"end\") \"detach\" else \"seal\"}, \"\")"
            ),
            "      else on(p, {...l, pc: if (l.pc == \"end\") \"detach\" else \"seal\"})",
        ),
    ),
    (
        "hold-writes-no-page-back",
        "SealOrHold",
        "holding",
        (
            concat!(
                "stored({...remarked(Set(\"holding\"), Set(), \"hold\"), ",
                "page: {...ex.page, ver: ex.page.ver + 1}}, \"kept\", 0)"
            ),
            "stored(remarked(Set(\"holding\"), Set(), \"hold\"), \"kept\", 0)",
        ),
    ),
    (
        "end-ignores-volume-loss",
        "lossEndNeedsLost",
        "fencing",
        UNLOST,
    ),
    (
        "end-displaces-served-volume",
        "ServesOwnVolume",
        "fencing",
        UNLOST,
    ),
    (
        "fence-adopts-no-entry",
        "ackedCovered",
        "replaced",
        (
            "held: true, cov: o.pent, serving: true}",
            "held: true, cov: Set(), serving: true}",
        ),
    ),
];

fn whole() -> Vec<String> {
    [
        lost(),
        vec!["ownerRequest(1)".into()],
        step(1, 5),
        vec!["leave(2)".into()],
        reps("loopRequest(1)", 4),
        owner(3, 7),
        vec!["ownerCover(3)".into(), "ownerRequest(3)".into()],
    ]
    .concat()
}

fn retried() -> Vec<String> {
    [
        sealed(),
        owner(2, 1),
        listed(),
        vec![
            "loopRequest(1)".into(),
            "ownerRequest(2)".into(),
            "loopRequest(1)".into(),
            "ownerRequest(2)".into(),
        ],
        step(1, 7),
    ]
    .concat()
}

fn fenced_behind_read() -> Vec<String> {
    [
        lost(),
        owner(2, 6),
        step(1, 2),
        vec![
            "ownerRequest(2)".into(),
            "ownerCover(2)".into(),
            "ownerRequest(2)".into(),
            "loopRequest(1)".into(),
            "leave(2)".into(),
        ],
        reps("loopRequest(1)", 4),
    ]
    .concat()
}

/// The exit ends as a volume loss between the first owner's page read and its fence: the step of a loop with no
/// release reads an unfenced page, the first owner's fence lands, and the end, the detach and the flip follow
/// with no seal. Generation 3's owner then fences and serves with the acknowledged INVALIDATE in its coverage.
fn loss_road() -> Vec<String> {
    let step = |requests| reps("loopRequest(1)", requests);
    [
        lost(),
        vec!["ownerRequest(1)".into()],
        owner(2, 6),
        vec!["lossLoseActive".into(), "loopBeginLost(1)".into()],
        step(2),
        vec!["ownerRequest(2)".into()],
        step(2),
        vec!["leave(2)".into()],
        step(4),
        owner(3, 7),
    ]
    .concat()
}

fn runs() -> Vec<(&'static str, Vec<String>, &'static str)> {
    vec![
        (
            "loss-unfenced-run-whole",
            whole(),
            concat!(
                "record.g == 3 and ex.exits == Set({read: 2, over: 2}) and ex.page.fence == session(3, 1) ",
                "and own(3).serving and own(3).cov == Set(1, 3) and ex.acked == Set(1, 3) ",
                r#"and own(2).pc == "idle" and not(ex.fenced.contains(2))"#
            ),
        ),
        (
            "loss-unfenced-run-refused-flip-retried",
            retried(),
            concat!(
                "record.g == 3 and ex.exits == Set({read: 2, over: 2}) and ex.page.fence == sealOver(2) ",
                "and ex.ten == {g: 2, e: 1, ck: false} and not(ex.fenced.contains(2))"
            ),
        ),
        (
            "loss-unfenced-run-loss-road-behind-a-fence",
            loss_road(),
            concat!(
                "record.g == 3 and marked(\"ended\") and not(marked(\"sealed\")) and own(2).held ",
                "and own(3).serving and own(3).cov == Set(1) and ex.acked == Set(1)"
            ),
        ),
    ]
}

fn limit(root: &Root) -> usize {
    root.prefix.len() + root.free
}

fn rooted(root: &Root, gated: bool) -> String {
    let (len, moves) = (root.prefix.len(), root.moves);
    let bound = limit(root);
    let mut action = String::from("  action rooted = any {\n");
    for (at, step) in root.prefix.iter().enumerate() {
        writeln!(action, "    all {{ turn == {at}, {step} }},")
            .expect("a String takes every write");
    }
    if gated {
        writeln!(
            action,
            "    all {{ turn == {len}, {}, {moves} }},\n    all {{ turn > {len}, turn < {bound}, {moves} }},",
            root.stand
        )
    } else {
        writeln!(
            action,
            "    all {{ turn >= {len}, turn < {bound}, {moves} }},"
        )
    }
    .expect("a String takes every write");
    action.push_str("  }\n");
    action
}

fn find<'a>(roots: &'a [Root], name: &str) -> Result<&'a Root, Refusal> {
    roots
        .iter()
        .find(|root| root.name == name)
        .ok_or_else(|| Refusal(format!("loss: no unfenced root is named {name}")))
}

fn searched(root: &Root, name: String) -> CaseFields {
    CaseFields {
        settings: bounded(limit(root)),
        step: Some("rooted".into()),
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
        let len = root.prefix.len();
        cases.push(Case::try_from(CaseFields {
            invariant: Some("rootSafety".into()),
            extra: format!(
                "{}  val rootSafety = safety and (turn == {len} implies ({}))\n",
                rooted(root, false),
                root.stand
            ),
            depth: Some(Depth::after(&Integer::from(limit(root)))),
            ..searched(root, format!("{PREFIX}safety-{}", root.name))
        })?);
    }
    for &(witness, name) in WITNESSES {
        let root = find(&roots, name)?;
        cases.push(Case::try_from(CaseFields {
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            after: Some((root.prefix.len() + 1).into()),
            extra: format!("{}  val unreached = not({witness})\n", rooted(root, false)),
            ..searched(root, format!("{PREFIX}reach-{witness}"))
        })?);
    }
    for (name, recipe, outcome) in runs() {
        let steps: Vec<&str> = recipe.iter().map(String::as_str).collect();
        cases.extend(forms::directed("loss", name, &steps, outcome)?);
    }
    for &(name, statement, root, (old, new)) in MUTANTS {
        let root = find(&roots, root)?;
        cases.push(Case::try_from(CaseFields {
            invariant: Some(statement.into()),
            expected: Expected::Violation,
            after: Some((root.prefix.len() + 1).into()),
            extra: rooted(root, true),
            mutations: vec![pair(old, new)],
            ..searched(root, format!("{PREFIX}mutant-{name}"))
        })?);
    }
    let recipe = fenced_behind_read();
    cases.push(Case::try_from(CaseFields {
        invariant: Some("exitNeedsUnfenced".into()),
        expected: Expected::Violation,
        settings: bounded(recipe.len()),
        trace: Some((recipe.len() + 1).into()),
        recipe,
        mutations: vec![pair(SKIPS_SEAL.0, SKIPS_SEAL.1)],
        ..declaration(format!("{PREFIX}mutant-step-skips-seal-replaces-fenced"))
    })?);
    Ok(cases)
}

/// The inputs of a case: the loss model without its doc comments, the model, and the frame. A case's string
/// holds both modules, and the loss model's doc comments take about 126,000 of its characters.
pub(super) fn inputs(
    case: &Case,
    source: &Path,
    read: impl Fn(&Path) -> Result<String, Refusal>,
) -> Result<InputTexts, Refusal> {
    let loss = forms::undocumented(&read(&forms::pure_joined(source, "loss.qnt"))?);
    let model = forms::mutate(case, read(&forms::pure_joined(source, MODEL))?)?;
    let f = case.fields();
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let frame = format!(
        "module lossCase {{\n  import unfenced.* from \"./unfenced\"\n{}{}}}\n",
        f.extra,
        turned(Some(&recipe))
    );
    Ok(vec![
        ("loss.qnt".into(), loss),
        (MODEL.into(), model),
        ("case.qnt".into(), frame),
    ])
}
