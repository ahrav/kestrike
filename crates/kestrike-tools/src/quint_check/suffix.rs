//! The suffix family lists cases in this order: typecheck, free-scheduler safety, one case per property,
//! reachability witnesses, directed runs and planted mutants. Each case supplies input texts and argv.
//!
//! A run is a recipe of model actions that restricts the scheduler to one schedule. Its safety case checks
//! `safety` over the whole recipe and the run's outcome in its last state; its `-reached` twin shows the recipe
//! ends in a state holding that outcome. A mutant replaces model text and declares a violating trace of its
//! recipe's length plus one states. A case concatenates a recipe's parts in turn order, so related recipes
//! share turns.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::dispatch::InputTexts;
use super::{Case, CaseFields, Command, Expected, Refusal, Settings, forms};
use crate::fixtures::case::{grouped, module};
use crate::fixtures::close;
use crate::json::Integer;
use crate::paths;
use crate::text::newlines;

#[cfg(test)]
#[path = "suffix_tests.rs"]
mod tests;

const FAMILY: &str = "suffix";

pub(super) const CONSTANTS: &[(&str, &str)] = &[("BOUND", "12"), ("UNCERTIFIED", "4")];
const SEARCH_BOUND: usize = 9;

#[rustfmt::skip]
const INVARIANTS: &[&str] = &["OneOwner", "ReplayReflectsCut", "NoResurrection", "RecoveredIntact", "Retained",
                              "NoConflict", "HistoryNotReused", "InTenureCapacity", "RefusalChangesNothing",
                              "UncertifiedBounded"];

/// A cap that binds inside one tenure.
const TIGHT: &[(&str, &str)] = &[("UNCERTIFIED", "2")];

const WITNESSES: &[&str] = &[
    "witnessRecovered",
    "witnessDamage",
    "witnessRefused",
    "witnessWrapped",
];

/// The parts of a recipe in turn order.
type Recipe = &'static [&'static [&'static str]];
type Pairs = &'static [(&'static str, &'static str)];

const FILL_X: &str = "fill(1, 1, false)";
const FILL_Y: &str = "fill(2, 2, false)";
const COMPLETE: &str = "nondet b = pending.oneOf() complete(b)";
const EVICT_X: &str = "nondet r = live.filter(x => x.key == 1).oneOf() evict(r)";
const REPLACE_X: &str = "nondet r = live.oneOf() replace(r, 2, true)";
const PUBLISHED_X: &[&str] = &[FILL_X, "seal", COMPLETE, "publish"];
const EVICT_SEALED: &[&str] = &[EVICT_X, "seal"];

/// The recipe inserts X and replaces it on unit 2 by a record that spans LSNs 1 and 2; both blocks become
/// durable and certified, and a fill of key 2 takes X's released unit in the open block after an extension.
#[rustfmt::skip]
const SPLIT_TOMB: &[&str] = &[FILL_X, "seal", COMPLETE, REPLACE_X, "seal", COMPLETE, COMPLETE, "certify", "extend",
                              "fill(2, 1, false)"];
const SPLIT_TOMB_OUTCOME: &str =
    "damage and recovered.exists(r => r.id == 1 and payload.get(r.unit) != r.id)";
#[rustfmt::skip]
const WRAP_REFUSED: &[&str] = &[FILL_X, "seal", COMPLETE, "lose", "recover", FILL_Y, "seal", COMPLETE, EVICT_X];
const CAP_HEAD: &[&str] = &[FILL_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE, EVICT_X];

/// The third field specifies the predicate each run's final state must satisfy.
#[rustfmt::skip]
const RUNS: &[(&str, Recipe, &str)] = &[
    ("tombLost", &[PUBLISHED_X, EVICT_SEALED, &["lose", "recover"]],
     "recovered.size() == 1 and recovered.forall(r => r.key == 1) and not(damage)"),
    ("replaceOther", &[PUBLISHED_X, &[REPLACE_X, "seal",
                                      "nondet b = pending.filter(b => b.recs.length() == 1).oneOf() land(b)", "lose", "recover"]],
     "recovered.size() == 1 and recovered.forall(r => r.key == 1 and r.unit == 1) and not(damage)"),
    ("replaceWhole", &[PUBLISHED_X, &[REPLACE_X, "seal", "nondet b = pending.filter(b => b.lsn == 1).oneOf() complete(b)",
                                      COMPLETE, "lose", "recover"]],
     r#"recovered.size() == 1 and recovered.forall(r => r.key == 1 and r.unit == 2 and r.kind == "rep")"#),
    ("removeLostInsertRetained", &[PUBLISHED_X, &[EVICT_X, "seal", COMPLETE, "certify", "fill(2, 1, false)", "seal",
                                                  COMPLETE, "corrupt(1)", "lose", "recover"]],
     "damage and recovered.size() == 1 and recovered.forall(r => r.key == 1) and not(conflict)"),
    ("splitCut", &[&["fill(1, 1, true)", "seal", "nondet b = pending.filter(b => b.lsn == 0).oneOf() land(b)", "lose",
                    "recover"]],
     "recovered.size() == 0 and not(damage)"),
    ("midRegion", &[&[FILL_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE, "publish",
                     "nondet r = live.filter(x => x.key == 2).oneOf() evict(r)", "seal", COMPLETE, "lose", "recover"]],
     "cut == 2 and recovered.size() == 1 and recovered.forall(r => r.key == 1) and supersededIds.size() == 0"),
    ("logFull", &[&[FILL_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE, EVICT_X, "seal", COMPLETE, FILL_X, "extend",
                   FILL_X]],
     r#"ev == "fill" and lsnHead == 3 and open.length() == 1 and reserved == 4 and live.size() == 2"#),
    ("chainABC", &[&[FILL_X, "seal", COMPLETE, "lose", "recover", FILL_Y, "seal", "lose", "recover"]],
     "recovered.size() == 1 and recovered.forall(r => r.key == 1) and session == 6 and chain.length() == 2"),
    ("ringReuse", &[PUBLISHED_X, &["lose", "recover", EVICT_X, "seal", COMPLETE, "fill(1, 2, false)", "seal", COMPLETE,
                                   "lose", "recover"]],
     "replaced == 0 and lsnHead == 5 and recovered.size() == 1 and recovered.forall(r => r.unit == 2)"),
    ("wrapRefused", &[WRAP_REFUSED],
     r#"ev == "refusedRange" and lsnHead == 4 and reserved == 4 and capacity == 4 and live.size() == 2"#),
    ("sameLevelDamage", &[&[FILL_X, "seal", COMPLETE, EVICT_X, "seal", COMPLETE, "certify", "fill(2, 1, false)", "seal",
                           COMPLETE, "corrupt(1)", "lose", "recover"]],
     "damage and recovered.size() == 1 and recovered.forall(r => r.key == 1) and droppedIds.size() == 1"),
    ("frontierBehindHole", &[PUBLISHED_X, &[FILL_Y, "seal", EVICT_X, "seal",
                                            "nondet b = pending.filter(b => b.lsn == 2).oneOf() land(b)", "lose", "recover"]],
     "recovered.size() == 0 and excludedIds == Set(1)"),
    ("crossLevelDamage", &[PUBLISHED_X, &[EVICT_X, "seal", COMPLETE, "certify", "lose", "recover", "fill(2, 1, false)",
                                          "seal", COMPLETE, "corrupt(1)", "lose", "recover"]],
     "recovered.size() == 1 and recovered.forall(r => r.key == 2) and supersededIds.size() == 1 and not(conflict)"),
    ("exhaustedSuccessor", &[&[FILL_X, "seal", COMPLETE, "extend", FILL_Y, "seal", COMPLETE, EVICT_X, "seal", COMPLETE,
                              "nondet r = live.oneOf() evict(r)", "seal", COMPLETE, "lose", "recover", FILL_X, "publish",
                              "extend", FILL_X]],
     r#"ev == "fill" and lsnHead == 4 and capacity == 8 and open.length() == 1"#),
    ("staleUnit", &[PUBLISHED_X, &[FILL_Y, "seal", "lose", "recover", FILL_Y, "seal", COMPLETE, "lose", "recover"]],
     "recovered.size() == 2 and recovered.forall(r => r.unit != 2 or r.id == 3)"),
    ("publishAfterRecordedRemoval", &[&[FILL_X, "seal", COMPLETE, "startPass", EVICT_X, "seal", COMPLETE,
                                       "fill(2, 1, false)", "seal", COMPLETE, "publishPass", "lose", "recover"]],
     "cut == 1 and base.exists(r => r.key == 1) and recovered.size() == 1 \
      and recovered.forall(r => r.key == 2 and r.unit == 1) and excludedIds == Set(1)"),
    ("uncertifiedCap", &[CAP_HEAD, &["certify", EVICT_X]],
     r#"ev == "evict" and certified == 2 and lsnHead == 2 and open.length() == 1"#),
    ("damagedTombReused", &[&[FILL_X, "seal", "publish", EVICT_X, "seal", COMPLETE, COMPLETE, "certify", "fill(2, 1, false)",
                             "corrupt(1)", "lose", "recover", "publish", "lose", "recover", FILL_Y, "seal",
                             "nondet b = pending.oneOf() land(b)", "lose", "recover"]],
     "replaced == 1 and not(damage) and recovered.exists(r => r.key == 1 and payload.get(r.unit) != r.id)"),
    ("splitTombFirstDamaged", &[SPLIT_TOMB, &["corrupt(1)", "lose", "recover"]], SPLIT_TOMB_OUTCOME),
    ("splitTombLastDamaged", &[SPLIT_TOMB, &["corrupt(2)", "lose", "recover"]], SPLIT_TOMB_OUTCOME),
    ("removedAgain", &[&[FILL_X, "seal", COMPLETE, EVICT_X, "seal", COMPLETE, "certify", "fill(2, 1, false)", "lose",
                        "corrupt(1)", "recover", EVICT_X, "seal", "lose", "recover"]],
     "damage and tombAt.get(1).size() == 2 and recovered.exists(r => r.id == 1 and payload.get(r.unit) != r.id)"),
];

const RUN_SETTINGS: &[(&str, Pairs)] = &[("uncertifiedCap", TIGHT)];

#[rustfmt::skip]
const SKIP_HOLES: (&str, &str) = (r#"lsns(ks._2).filter(l => l < firstHole(ks._2))).filter(r => r.kind != "rem")"#,
                                  r#"lsns(ks._2)).filter(r => r.kind != "rem")"#);
const LOADED: &str = "val loaded = candidates.filter(p => candidates.forall(q => q == p or q._2.unit != p._2.unit or q._1 < p._1))";
const EXCLUDED: &str =
    r#"acc.union(recordsOf(ks._2, lsns(ks._2)).filter(r => r.kind != "ins").map(r => r.old)))"#;
#[rustfmt::skip]
const RELEASE_EARLY: &[(&str, &str)] = &[("        held' = held.union(Set(r.unit)), removedIds' = removedIds.union(Set(r.id)),",
                                          "        held' = held, removedIds' = removedIds.union(Set(r.id)),")];
const TOMB_BLOCKS: &str = "damagedLsns.contains(t._1) or damagedLsns.contains(t._2)";

/// Each mutant uses the second field's run settings and default recipe. The third field names the property
/// the mutant must violate.
#[rustfmt::skip]
const MUTANTS: &[(&str, &str, &str, Pairs)] = &[
    ("skip-holes", "sameLevelDamage", "NoConflict", &[SKIP_HOLES]),
    ("blind-skip", "sameLevelDamage", "OneOwner", &[SKIP_HOLES, (LOADED, "val loaded = candidates")]),
    ("partial-record", "replaceOther", "Retained",
     &[("ls.filter(l => whole(sfx, l))", "ls.filter(l => valid(sfx, l))")]),
    ("no-exclusion", "midRegion", "NoResurrection", &[(EXCLUDED, "acc)")]),
    ("frontier-before-hole", "frontierBehindHole", "NoResurrection",
     &[(EXCLUDED, r#"acc.union(recordsOf(ks._2, lsns(ks._2).filter(l => l < firstHole(ks._2))).filter(r => r.kind != "ins").map(r => r.old)))"#)]),
    ("withhold-across-levels", "crossLevelDamage", "Retained",
     &[("q._2.unit != p._2.unit or q._1 < p._1))", "q._2.unit != p._2.unit))")]),
    ("wrap-before-floor", "wrapRefused", "HistoryNotReused",
     &[("val capacityNext = (if (floor < reserved) floor else reserved) + J", "val capacityNext = reserved + J")]),
    ("rebase-past-start", "tombLost", "InTenureCapacity",
     &[("val raised = (if (lsnHead < start) lsnHead else start) + J", "val raised = lsnHead + J")]),
    ("recover-installs-nothing", "tombLost", "ReplayReflectsCut",
     &[(LOADED, "val loaded = candidates.filter(p => false)")]),
    ("drop-intact", "staleUnit", "Retained",
     &[(r#"recordsOf(ks._2, lsns(ks._2).filter(l => l < firstHole(ks._2))).filter(r => r.kind != "rem")"#,
        r#"recordsOf(ks._2, lsns(ks._2).filter(l => l < firstHole(ks._2) and l < 3)).filter(r => r.kind != "rem")"#)]),
    ("refusal-writes", "wrapRefused", "RefusalChangesNothing",
     &[("sameRecord, sameLive, phase' = phase }",
        "sameRecord, live' = Set(), ever' = ever, nextId' = nextId, held' = held, payload' = payload, \
         sameGhost, phase' = phase }")]),
    ("release-before-durable", "tombLost", "RecoveredIntact", RELEASE_EARLY),
    ("cut-at-publish", "publishAfterRecordedRemoval", "RecoveredIntact",
     &[("cut' = passCut, base' = passBase,", "cut' = lsnHead, base' = passBase,")]),
    ("cap-skipped", "uncertifiedCap", "UncertifiedBounded",
     &[("last < reserved and last < certified + UNCERTIFIED", "last < reserved")]),
    ("release-beside-damage", "tombLost", "RecoveredIntact", RELEASE_EARLY),
    ("tomb-first-block-unread", "splitTombFirstDamaged", "RecoveredIntact",
     &[(TOMB_BLOCKS, "damagedLsns.contains(t._2)")]),
    ("tomb-last-block-unread", "splitTombLastDamaged", "RecoveredIntact",
     &[(TOMB_BLOCKS, "damagedLsns.contains(t._1)")]),
    ("forgets-damaged-tombstone", "removedAgain", "RecoveredIntact",
     &[("tombAt.setBy(open[0].old, ts => ts.union(Set((lsnHead, lsnHead + blocks - 1))))",
        "tombAt.put(open[0].old, Set((lsnHead, lsnHead + blocks - 1)))")]),
];

/// A mutant listed here follows this recipe in place of its run's.
#[rustfmt::skip]
const MUTANT_RECIPES: &[(&str, Recipe)] = &[
    ("wrap-before-floor", &[WRAP_REFUSED, &["seal", COMPLETE]]),
    ("rebase-past-start", &[PUBLISHED_X]),
    ("cap-skipped", &[CAP_HEAD, &["seal"]]),
    ("release-before-durable", &[PUBLISHED_X, EVICT_SEALED, &["fill(2, 1, false)", "seal",
                                                              "nondet b = pending.filter(b => b.lsn == 2).oneOf() land(b)",
                                                              "lose", "recover"]]),
    ("release-beside-damage", &[&[FILL_X, "seal", COMPLETE, "certify", "publish", EVICT_X, "seal", "fill(1, 1, false)",
                                  "corrupt(0)", "lose", "recover"]]),
];

fn declaration(name: String) -> CaseFields {
    CaseFields {
        family: FAMILY.into(),
        ..CaseFields::new(name)
    }
}

fn settings(bound: usize, more: &[(&str, &str)]) -> Settings {
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), bound.to_string());
    for &(name, value) in more {
        settings.insert(name.into(), value.into());
    }
    settings
}

fn run_settings(run: &str) -> Pairs {
    RUN_SETTINGS
        .iter()
        .find(|(name, _)| *name == run)
        .map_or(&[], |&(_, settings)| settings)
}

/// `cases` returns cases in module order and takes witness names from `WITNESSES`.
///
/// # Errors
///
/// `cases` returns `Refusal` for an unknown mutant run name or a case validation failure.
pub(super) fn cases(_witness_model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY)?, forms::safety(FAMILY)?];
    for &name in INVARIANTS {
        let mut f = declaration(format!("{FAMILY}-{name}"));
        f.invariant = Some(name.into());
        let tight = if name == "UncertifiedBounded" {
            TIGHT
        } else {
            &[]
        };
        f.settings = settings(SEARCH_BOUND, tight);
        cases.push(Case::try_from(f)?);
    }
    for &witness in WITNESSES {
        let mut f = forms::reach(FAMILY, witness)?.fields().clone();
        f.settings = settings(SEARCH_BOUND, &[]);
        cases.push(Case::try_from(f)?);
    }
    for &(name, recipe, outcome) in RUNS {
        let recipe = recipe.concat();
        let bound = settings(recipe.len(), run_settings(name));
        cases.extend(run_cases(name, &recipe, outcome, bound, None)?);
    }
    for &(name, run, property, mutations) in MUTANTS {
        let case = format!("{FAMILY}-mutant-{name}");
        let Some(&(_, run_recipe, _)) = RUNS.iter().find(|row| row.0 == run) else {
            return Err(Refusal(format!("{case}: no run is named {run}")));
        };
        let recipe = MUTANT_RECIPES
            .iter()
            .find(|row| row.0 == name)
            .map_or(run_recipe, |row| row.1)
            .concat();
        let mut f = declaration(case);
        f.invariant = Some(property.into());
        f.expected = Expected::Violation;
        f.settings = settings(recipe.len(), run_settings(run));
        f.trace = Some(Integer::from(recipe.len() + 1));
        f.recipe = recipe.into_iter().map(String::from).collect();
        f.mutations = mutations
            .iter()
            .map(|&(old, new)| (old.into(), new.into()))
            .collect();
        cases.push(Case::try_from(f)?);
    }
    Ok(cases)
}

/// A run's safety case and its `-reached` twin share the recipe and `settings`. The twin checks `unreached`.
fn run_cases(
    name: &str,
    recipe: &[&str],
    outcome: &str,
    settings: Settings,
    trace: Option<Integer>,
) -> Result<[Case; 2], Refusal> {
    let len = recipe.len();
    let mut run = declaration(format!("{FAMILY}-run-{name}"));
    run.recipe = recipe.iter().map(|&action| action.into()).collect();
    run.settings = settings;
    let mut reached = run.clone();
    run.invariant = Some("runSafety".into());
    run.extra = format!("  val runSafety = safety and (turn == {len} implies ({outcome}))\n");
    reached.name.push_str("-reached");
    reached.invariant = Some("unreached".into());
    reached.expected = Expected::Violation;
    reached.trace = trace;
    reached.extra = format!("  val unreached = not(turn == {len} and ({outcome}))\n");
    Ok([Case::try_from(run)?, Case::try_from(reached)?])
}

/// A packet-mode pipe discards the unread tail of a packet. Each packet holds at most `PIPE_BUF` bytes.
/// On a pipe containing only packet-mode writes, a 64 KiB read request can hold any single packet.
fn read(path: &Path, close: impl FnOnce(File) -> io::Result<()>) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut bytes = Vec::new();
    let mut chunk = [0; 1 << 16];
    let read = loop {
        match file.read(&mut chunk) {
            Ok(0) => break Ok(()),
            Ok(n) if bytes.try_reserve(n).is_err() => break Err(io::ErrorKind::OutOfMemory.into()),
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => break Err(e),
        }
    };
    close(file)?;
    read?;
    let undecodable = |_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        )
    };
    String::from_utf8(bytes).map(newlines).map_err(undecodable)
}

/// `inputs` relies on the caller to trust `source` when opening `source/suffix.qnt`.
pub(super) fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let f = case.fields();
    let path = PathBuf::from(OsString::from_vec(paths::pure_bytes(&paths::join(
        source.as_os_str().as_bytes(),
        b"suffix.qnt",
    ))));
    let model =
        read(&path, close).map_err(|e| Refusal(format!("{}: {}: {e}", f.name, path.display())))?;
    let model = forms::mutate(case, model)?;
    let bindings = CONSTANTS
        .iter()
        .map(|&(name, default)| {
            let set = f.settings.entries().iter().find(|(key, _)| key == name);
            format!("{name} = {}", set.map_or(default, |(_, value)| value))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let extra = f.extra.clone() + &grouped(Some(&recipe));
    Ok(vec![
        ("suffix.qnt".into(), model),
        (
            "case.qnt".into(),
            module("suffixCase", FAMILY, &bindings, &extra),
        ),
    ])
}

/// # Errors
///
/// `command` returns an error when a non-typecheck suffix command has invariant `None`.
pub(super) fn command(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _witness_model: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    if f.command == Command::Typecheck {
        return Ok(forms::typecheck_argv(quint, "suffix.qnt"));
    }
    let Some(invariant) = f.invariant.as_deref() else {
        return Err(Refusal(format!(
            "{}: a {FAMILY} command other than a typecheck needs an invariant",
            f.name
        )));
    };
    let step = if f.recipe.is_empty() {
        f.step.as_deref().filter(|step| !step.is_empty())
    } else {
        Some("recipe")
    };
    Ok(forms::verify_argv(
        quint,
        directory,
        port,
        "suffixCase",
        invariant,
        step,
    ))
}
