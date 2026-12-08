//! Episode cases check safety and `WITNESSES` with `ARMABLE` true, safety again and
//! `UNARMED_WITNESSES` with `ARMABLE` false, `RUNS` with `ARMABLE` true and `UNARMED_RUNS` with it
//! false, then one mutant for each row of `MUTANTS`.

use std::path::Path;

use super::dispatch::Module;
use super::{Case, Family, InputTexts, Refusal, Settings, forms};
use crate::fixtures::case::{grouped, module};

#[cfg(test)]
#[path = "episode_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "episode";
const BOUND: &str = "5";
const CONSTANTS: &[(&str, &str)] = &[("BOUND", BOUND), ("ARMABLE", "true")];

#[rustfmt::skip]
const WITNESSES: [&str; 28] = [
    "witnessSent", "witnessUncertainKept", "witnessUncertainUntaken", "witnessPoisoned", "witnessSendClosed",
    "witnessReturned", "witnessIdle", "witnessReclaimClosed", "witnessCleanup", "witnessLost", "witnessRecovered",
    "witnessSecondEpisode", "witnessDown", "witnessDownStale", "witnessLostAfterRestart", "witnessExpiredStop",
    "witnessExpiredStopProvenQuarantine", "witnessExpiredRecheck", "witnessExpiredReset",
    "witnessExpiredReinitialize", "witnessExpiredRestart", "witnessExpiredSecondStop",
    "witnessExpiredLaterEpisode", "witnessHanded", "witnessHandedContained", "witnessSettled", "witnessUnsettled",
    "witnessGone",
];

const UNARMED_WITNESSES: [&str; 2] = ["witnessRefused", "witnessSettledRefused"];

#[rustfmt::skip]
const RUNS: [(&str, &[&str], &str); 3] = [
    ("episode-run-stalled-reset",
        &[r#"send("untaken")"#, r#"reclaim(false, "Reset", true, "ok", true)"#, r#"send("no")"#, "close(true)"],
        concat!(r#"st.link == "Lost" and st.contained and st.requests == 1 and st.released == 1 and "#,
                r#"st.ep.expiredAt == "Reset" and st.held == 0 and st.gone and st.resets == 1 and st.recoveries == 0"#)),
    ("episode-run-stalled-stop-keeps-quarantine",
        &[r#"send("no")"#, r#"send("kept")"#, r#"reclaim(true, "Stop", true, "ok", true)"#, "close(true)"],
        concat!(r#"st.link == "Lost" and st.contained and st.quar == "returned" and "#,
                "st.returned == 0 and st.released == 0 and st.dev == 0 and st.held == 0 and st.gone")),
    ("episode-run-rearms",
        &[r#"reclaim(true, "none", true, "ok", true)"#, r#"reclaim(true, "Stop2", true, "ok", true)"#,
          r#"reclaim(true, "Stop2", true, "fail", true)"#],
        concat!(r#"st.link == "Lost" and st.resets == 3 and st.recoveries == 2 and st.requests == 1 and "#,
                r#"st.ep.n == 3 and st.ep.expiredAt == "Stop" and st.log.length() == 6"#)),
];

#[rustfmt::skip]
const UNARMED_RUNS: [(&str, &[&str], &str); 1] = [
    ("episode-run-refused",
        &[r#"send("untaken")"#, r#"reclaim(false, "Stop", true, "ok", true)"#, r#"reclaim(true, "none", true, "ok", true)"#,
          "close(true)"],
        concat!(r#"st.link == "Lost" and st.ep.refused and st.resets == 1 and st.requests == 0 and "#,
                "st.released == 1 and st.held == 0 and st.gone")),
];

/// Each mutant holds its name, whose part before the first `-` names its invariant, its `ARMABLE`
/// setting, its recipe and its one mutation.
#[rustfmt::skip]
const MUTANTS: [(&str, bool, &[&str], forms::Mutation); 6] = [
    ("RefusedBeforeAnyStage", false, &[r#"reclaim(true, "none", true, "ok", true)"#],
        ("link: \"Lost\", ep: {...IDLE, n: base.resets, refused: true},\n        log: List(),",
         "link: \"Lost\", ep: {...IDLE, n: base.resets, refused: true},\n        log: FULL.slice(0, 1),")),
    ("NoStageAfterExpiry", true, &[r#"reclaim(true, "Reset", true, "ok", true)"#],
        (r#"else if (stall == "Reset") expired(settled, "Reset", FULL.slice(0, 3))"#,
         r#"else if (stall == "Reset") expired(settled, "Reset", FULL.slice(0, 4))"#)),
    ("ExpiryLosesLinkAndContainsOnce", true, &[r#"reclaim(true, "Restart", true, "ok", true)"#],
        (r#"else if (stall == "Restart") expired(settled, "Restart", FULL)"#,
         r#"else if (stall == "Restart") {...expired(settled, "Restart", FULL), link: "Up"}"#)),
    ("ExpiryKeepsQuarantine-stop", true, &[r#"send("untaken")"#, r#"reclaim(false, "Stop", true, "ok", true)"#],
        (r#"expired(if (proven) returnedOnly(base) else base, "Stop", FULL.slice(0, 1))"#,
         r#"expired(if (proven) settled else base, "Stop", FULL.slice(0, 1))"#)),
    ("ExpiryKeepsQuarantine-close", true,
        &[r#"send("untaken")"#, r#"reclaim(false, "Stop", false, "ok", true)"#, "close(true)"],
        (r#"else if (st.quar == "none" or st.contained) {...st, gone: true, ev: event("close", "Handed")}"#,
         r#"else if (st.quar == "none") {...st, gone: true, ev: event("close", "Handed")}"#)),
    ("FaultFreeDisarms", true, &[r#"reclaim(true, "none", true, "ok", true)"#],
        (r#"else {...ended(settled, "Up", "Restart", FULL, "Recovered"), recoveries: st.recoveries + 1}"#,
         r#"else {...ended(settled, "Up", "Restart", FULL, "Recovered"), requests: st.requests + 1}"#)),
];

fn armed(case: Case, armable: &str) -> Result<Case, Refusal> {
    let mut f = case.fields().clone();
    f.settings.insert("ARMABLE".into(), armable.into());
    Case::try_from(f)
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    let mut unarmed = forms::safety(FAMILY_NAME)?.fields().clone();
    unarmed.name.push_str("-unarmed");
    cases.push(armed(Case::try_from(unarmed)?, "false")?);
    for witness in WITNESSES {
        cases.push(forms::reach(FAMILY_NAME, witness)?);
    }
    for witness in UNARMED_WITNESSES {
        cases.push(armed(forms::reach(FAMILY_NAME, witness)?, "false")?);
    }
    for (armable, runs) in [("true", &RUNS[..]), ("false", &UNARMED_RUNS[..])] {
        for &(name, recipe, outcome) in runs {
            for case in forms::directed(FAMILY_NAME, name, recipe, outcome)? {
                cases.push(armed(case, armable)?);
            }
        }
    }
    for (name, armable, recipe, mutation) in MUTANTS {
        let invariant = name.split('-').next().unwrap_or(name);
        let mutant = forms::mutant(
            FAMILY_NAME,
            format!("{FAMILY_NAME}-mutant-{name}"),
            invariant,
            &[recipe],
            mutation,
            None,
        )?;
        cases.push(armed(mutant, if armable { "true" } else { "false" })?);
    }
    Ok(cases)
}

/// Returns the texts of [`forms::instance`] with `case.qnt` binding each entry of [`CONSTANTS`] in
/// table order at the case's setting where it holds one, followed by the case's other settings.
fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let mut texts = forms::instance(case, source, FAMILY_NAME, BOUND, grouped)?;
    let f = case.fields();
    let mut constants = Settings::default();
    for &(name, value) in CONSTANTS {
        constants.insert(name.into(), value.into());
    }
    for (name, value) in f.settings.entries() {
        constants.insert(name.clone(), value.clone());
    }
    let bindings: Vec<String> = constants
        .entries()
        .iter()
        .map(|(name, value)| format!("{name} = {value}"))
        .collect();
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    let extra = f.extra.clone() + &grouped(Some(&recipe));
    texts[1].1 = module("episodeCase", FAMILY_NAME, &bindings.join(", "), &extra);
    Ok(texts)
}

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs,
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: false,
};
