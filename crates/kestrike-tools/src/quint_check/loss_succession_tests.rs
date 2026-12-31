use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::super::super::DISPATCH;
use super::*;

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn model() -> String {
    std::fs::read_to_string(source().join(MODEL)).unwrap()
}

fn named(name: &str) -> Case {
    let cases = cases().unwrap();
    let found = cases.into_iter().find(|case| case.fields().name == name);
    found.unwrap_or_else(|| panic!("no case {name}"))
}

fn frame(case: &Case) -> String {
    let inputs = DISPATCH.inputs(case, &source()).unwrap();
    let [(_, _), (name, frame)] = &inputs[..] else {
        panic!("{} inputs", inputs.len());
    };
    assert_eq!(name, "case.qnt");
    frame.clone()
}

#[test]
fn the_family_lists_the_cases_together_and_each_reads_the_model_with_its_own_mutation_alone() {
    let family = (super::super::LOSS.module.cases)(None).unwrap();
    let own = cases().unwrap();
    let at = family.iter().position(owns).unwrap();
    let (ours, behind) = family[at..].split_at(own.len());
    assert_eq!(ours, own);
    assert!(behind.iter().all(|case| !owns(case)));
    let model = model();
    for case in &own {
        let f = case.fields();
        assert!(owns(case), "{}", f.name);
        assert_eq!(f.family, "loss", "{}", f.name);
        let inputs = DISPATCH.inputs(case, &source()).unwrap();
        let expected = match &f.mutations[..] {
            [] => model.clone(),
            [(old, new)] => model.replacen(old.as_str(), new, 1),
            more => panic!("{}: {} mutations", f.name, more.len()),
        };
        assert_eq!(inputs[0], (MODEL.into(), expected), "{}", f.name);
    }
}

#[test]
fn each_root_bounds_its_search_or_runs_it_to_the_end_behind_a_prefix_of_the_stated_length() {
    for (root, prefix, bound, closed, depth, moves) in [
        ("generations", 0, 2, true, None, "step"),
        ("flights", 0, 2, true, None, "step"),
        ("labeled", 3, 5, true, None, "step"),
        ("second", 19, 21, true, None, "step"),
        ("stale", 20, 22, true, None, "step"),
        ("stray", 21, 23, true, None, "step"),
        ("shards", 2, 4, true, None, "step"),
        ("whole", 0, 12, false, Some("13"), "step"),
        ("moved", 19, 33, false, Some("34"), "step"),
        ("contended", 12, 26, false, Some("27"), "step"),
        ("crossed", 18, 32, false, Some("33"), "step"),
        ("omitted", 9, 27, false, Some("28"), "omitting"),
        ("claimed", 9, 27, false, Some("28"), "step"),
    ] {
        let case = named(&format!("loss-succession-safety-{root}"));
        let f = case.fields();
        assert_eq!(
            forms::setting(&case, "BOUND", ""),
            bound.to_string(),
            "{root}"
        );
        assert_eq!(f.depth.as_ref().map(Depth::as_str), depth, "{root}");
        let frame = frame(&case);
        assert!(
            frame.contains(&format!("(BOUND = {bound}, CLOSED = {closed}, ")),
            "{root}"
        );
        assert!(
            frame.contains(&format!("    all {{ turn >= {prefix}, {moves} }},\n")),
            "{root}"
        );
        assert_eq!(
            frame.matches("    all { turn == ").count(),
            prefix,
            "{root}"
        );
        assert!(
            frame.contains(&format!("(turn == {prefix} implies (")),
            "{root}"
        );
    }
    assert_eq!(roots().len(), 13);
}

#[test]
fn a_frame_binds_the_instance_and_checks_the_root_s_stand_at_the_prefix_s_last_turn() {
    assert_eq!(
        frame(&named("loss-succession-safety-shards")),
        concat!(
            "module lossCase {\n",
            "  import succession(BOUND = 4, CLOSED = true, SHARDS = Set(1, 2), LAST = 2, ",
            "LISTS = Map(0 -> Set(1, 2), 1 -> Set(2)), LATE = 0, NOTED = false).* from \"./succession\"\n",
            "  action rooted = any {\n",
            "    all { turn == 0, hostLoss(4) },\n",
            "    all { turn == 1, hostLoss(5) },\n",
            "    all { turn >= 2, step },\n",
            "  }\n",
            "  val rootSafety = safety and (turn == 2 implies (w.lost == Set(1, 2) and w.down == Set(4, 5) and ",
            "LOOPS.forall(p => w.loops.get(p) == IDLE)))\n",
            "}\n"
        )
    );
}

#[test]
fn a_search_for_a_violation_starts_at_its_root_s_stand_and_only_a_witness_keeps_the_note() {
    let roots = roots();
    let violations =
        WITNESSES
            .iter()
            .map(|&(witness, root)| (format!("reach-{witness}"), root, "unreached", true))
            .chain(MUTANTS.iter().map(|&(name, statement, root, _)| {
                (format!("mutant-{name}"), root, statement, false)
            }));
    for (name, root, invariant, noted) in violations {
        let root = find(&roots, root).unwrap();
        let case = named(&format!("loss-succession-{name}"));
        let f = case.fields();
        assert_eq!(f.invariant.as_deref(), Some(invariant), "{name}");
        assert_eq!(f.expected, Expected::Violation, "{name}");
        assert_eq!(f.after, Some((root.prefix.len() + 1).into()), "{name}");
        let frame = frame(&case);
        let gate = format!(
            "    all {{ turn == {}, {}, {} }},\n",
            root.prefix.len(),
            root.stand,
            root.moves
        );
        assert!(frame.contains(&gate), "{name}");
        let bound = root.prefix.len() + 40;
        assert!(
            frame.contains(&format!("(BOUND = {bound}, CLOSED = false, ")),
            "{name}"
        );
        assert!(frame.contains(&format!(", NOTED = {noted}).*")), "{name}");
    }
}

#[test]
fn each_statement_of_safety_has_a_mutation_that_breaks_it_and_each_witness_a_search() {
    let model = model();
    let (_, conjuncts) = model.split_once("  val safety = ").unwrap();
    let (conjuncts, _) = conjuncts.split_once("\n\n").unwrap();
    let mut statements: Vec<&str> = conjuncts.split("and ").map(str::trim).collect();
    let mut broken: Vec<&str> = MUTANTS
        .iter()
        .map(|&(_, statement, _, _)| statement)
        .collect();
    statements.sort_unstable();
    broken.sort_unstable();
    broken.dedup();
    assert_eq!(broken, statements);
    let mut defined: Vec<&str> = forms::witnesses(&model).collect();
    let mut declared: Vec<&str> = WITNESSES.iter().map(|&(witness, _)| witness).collect();
    defined.sort_unstable();
    declared.sort_unstable();
    assert_eq!(declared, defined);
    for &(name, _, _, (old, new)) in MUTANTS {
        assert_eq!(model.matches(old).count(), 1, "{name}");
        assert_ne!(old, new, "{name}");
    }
}

#[test]
fn a_typecheck_names_the_model_and_a_search_its_frame_property_and_step() {
    let argv = |name: &str| -> Vec<OsString> {
        let directory = Path::new("/evidence");
        DISPATCH
            .command(&named(name), OsStr::new("quint"), directory, Some(1), None)
            .unwrap()
    };
    assert_eq!(
        argv("loss-succession-typecheck"),
        ["quint", "typecheck", "succession.qnt"].map(OsString::from)
    );
    for (name, invariant, step) in [
        ("safety-second", "rootSafety", "rooted"),
        ("reach-witnessShardMoved", "unreached", "rooted"),
        (
            "mutant-sweep-takes-adoptable",
            "sweepSparesAdoptable",
            "rooted",
        ),
        ("run-late-label-is-judged-anew", "runSafety", "recipe"),
        (
            "run-late-label-is-judged-anew-reached",
            "runWitness",
            "recipe",
        ),
    ] {
        let argv = argv(&format!("loss-succession-{name}"));
        assert_eq!(
            argv[2..5],
            ["case.qnt", "--main", "lossCase"].map(OsString::from),
            "{name}"
        );
        let end = ["--invariant", invariant, "--step", step].map(OsString::from);
        assert!(argv.ends_with(&end), "{name}");
    }
}
