//! A tenure replay starts at the fresh or serving root. Its declaration gives generation and
//! binding the same ordered actions and records the root alongside the recipe.

use std::collections::BTreeSet;

use super::handoff::{HANDOFF_FB, ISSUED, REFUSED, TRANSFERRED, UNKNOWN_UNCOMMITTED, acts};
use super::reclaim::position;
use super::{RECLAIM_INIT, RESUME_REGISTERED, arm, r_cas, r_takeover};
use crate::fixtures::{self, case};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::quint_check::{Declaration, Refusal, Trace};

const DIRECTORY: &str = "crates/kestrike/src/failover/tenure_replay_fixtures";
const HANDOFF_DIRECTORY: &str = "crates/kestrike/src/host/handoff_replay_fixtures";
const SEED: u64 = 0x7e00;
const ACTIONS: [&str; 32] = [
    "start",
    "decideAny",
    "decideOf",
    "reply",
    "timeout",
    "settle",
    "command",
    "observe",
    "freshReport",
    "freshWrite",
    "restartRecords",
    "restartReady",
    "restartReport1",
    "restartBump",
    "restartPreempt",
    "restartRegister",
    "restartReread",
    "restartLineagePreempt",
    "restartReport2",
    "restartDeviceFail",
    "resumeReport",
    "takeoverStart",
    "takeoverReport1",
    "takeoverPreempt",
    "takeoverCrash",
    "nameStandby",
    "fenceEnd",
    "fenceMark",
    "planDrain",
    "transferStart",
    "transferReply",
    "transferTimeout",
];

fn words<'a>(name: &str, recipe: &[&'a str]) -> Result<BTreeSet<&'a str>, Refusal> {
    recipe
        .iter()
        .map(|action| {
            let end = action.find(|c| !python::is_word(c)).unwrap_or(action.len());
            if end == 0 {
                return Err(Refusal(format!(
                    "{name}: a recipe action starts with no word"
                )));
            }
            Ok(&action[..end])
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
enum Root {
    Fresh,
    Serving,
}

impl Root {
    fn parse(name: &str) -> Result<Self, Refusal> {
        match name {
            "fresh" => Ok(Self::Fresh),
            "serving" => Ok(Self::Serving),
            unknown => Err(Refusal(python::repr_3_9(&Value::String(unknown.into())))),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Serving => "serving",
        }
    }

    fn initializer(self) -> &'static str {
        match self {
            Self::Fresh => "  action caseInit = init\n",
            Self::Serving => RECLAIM_INIT,
        }
    }
}

#[derive(Debug)]
struct Recipe<'a> {
    name: &'static str,
    root: Root,
    actions: Vec<&'a str>,
}

fn recipe<'a>(name: &'static str, root: &str, parts: &[&[&'a str]]) -> Result<Recipe<'a>, Refusal> {
    let actions = parts.concat();
    if actions.is_empty() {
        return Err(Refusal(format!("{name}: the recipe is empty")));
    }
    let outside: Vec<_> = words(name, &actions)?
        .into_iter()
        .filter(|word| !ACTIONS.contains(word))
        .map(|word| Value::String(word.into()))
        .collect();
    if !outside.is_empty() {
        let outside = python::repr(&Value::Array(outside));
        return Err(Refusal(format!(
            "{name}: the recipe names {outside}, which the replay maps to no Rust call"
        )));
    }
    Ok(Recipe {
        name,
        root: Root::parse(root)?,
        actions,
    })
}

impl Recipe<'_> {
    fn binding(self) -> Result<Trace, Refusal> {
        let mut metadata = Object::new();
        metadata.insert("root", Value::String(self.root.name().into()));
        metadata.insert("seed", Value::String(format!("{SEED:#x}").into()));
        metadata.insert(
            "recipe",
            Value::Array(
                self.actions
                    .iter()
                    .map(|&action| Value::String(action.into()))
                    .collect(),
            ),
        );
        metadata.insert("steps", Value::Integer(Integer::from(self.actions.len())));
        Trace::new(self.name, "tenure.qnt", metadata)
    }

    fn frame(&self) -> String {
        case::tenure(
            &self.actions.len().to_string(),
            self.root.initializer(),
            &self.actions,
        )
    }

    fn writer(self) -> fixtures::Trace {
        let frame = self.frame();
        fixtures::Trace::directed(
            self.name.into(),
            SEED,
            self.actions.into_iter().map(str::to_owned).collect(),
            frame,
            vec![("root", Value::String(self.root.name().into()))],
        )
    }
}

fn restart_through_reply(p: u64) -> [String; 6] {
    [
        "restartRecords(\"h1\")".into(),
        format!("restartReady({p})"),
        format!("restartReport1({p})"),
        format!("restartBump({p})"),
        "decideAny".into(),
        format!("reply({p})"),
    ]
}

#[rustfmt::skip]
fn project<T>(make: impl Fn(Recipe<'_>) -> Result<T, Refusal>) -> Result<Vec<T>, Refusal> {
    let cas = r_cas("h2", 2);
    let cas: Vec<_> = cas.iter().map(String::as_str).collect();
    let taken = r_takeover("h2", 2);
    let taken: Vec<_> = taken.iter().map(String::as_str).collect();
    let arm = arm(3);
    let arm: Vec<_> = arm.iter().map(String::as_str).collect();
    let report = [r#"restartRecords("h2")"#, "restartReady(3)", "restartReport1(3)"];
    let owner = [r#"fenceEnd("h1")"#, r#"fenceMark("h1")"#];
    let third = [r#"fenceEnd("h3")"#, r#"fenceMark("h3")"#];
    let fence = [owner[0], owner[1], third[0], third[1]];
    let beside_h3 = [owner[0], owner[1], r#"fenceEnd("h2")"#, r#"fenceMark("h2")"#];
    let lost = [r#"takeoverStart("h2")"#, "decideAny", "timeout(2)"];
    let fresh = [r#"start("h1")"#, "decideAny", "reply(1)", "freshReport(1)", "freshWrite(1)"];
    let withdrawn = [r#"observe(1, "planned")"#];
    let own2 = restart_through_reply(2);
    let own2 = own2.each_ref().map(String::as_str);
    let own3 = restart_through_reply(3);
    let own3 = own3.each_ref().map(String::as_str);
    let pass2 = ["restartPreempt(2, false)", "restartReport2(2)"];
    let pass3 = ["restartPreempt(3, false)", "restartReport2(3)"];
    let win3 = ["takeoverReport1(3)", "takeoverPreempt(3)", "restartReport2(3)"];
    let h3 = [r#"takeoverStart("h3")"#, "decideAny", "reply(2)", "takeoverReport1(2)", "takeoverPreempt(2)",
              "restartReport2(2)"];
    let race = [r#"restartRecords("h1")"#, "restartReady(2)", "restartReport1(2)"];
    let racing = [r#"takeoverStart("h2")"#, "restartBump(2)"];
    let handed: Vec<_> = HANDOFF_FB.iter().map(String::as_str).collect();
    let unknown: Vec<_> = UNKNOWN_UNCOMMITTED.iter().map(String::as_str).collect();
    let refused: Vec<_> = REFUSED.iter().map(String::as_str).collect();
    let target_ends = [r#"nameStandby("h3")"#, r#"fenceEnd("h2")"#];
    let reread = position("handoff_target_reread_refused", &HANDOFF_FB, "restartReread(2)");
    let report2 = position("handoff_target_report2_refused", &HANDOFF_FB, "restartReport2(2)");
    let resumed: Vec<_> = RESUME_REGISTERED.iter().map(String::as_str).collect();
    let rows = [
        recipe("fresh_activates", "fresh", &[&fresh, &["command(1)", r#"observe(1, "newerFence")"#]]),
        recipe("fresh_reply_lost", "fresh", &[&[fresh[0], "decideAny", "timeout(1)"]]),
        recipe("fresh_settles_ahead_of_the_late_copy", "fresh", &[&[fresh[0], "settle(1)", "decideOf(2)", "reply(2)", "freshReport(2)", "freshWrite(2)", "decideOf(1)", "command(2)"]]),
        recipe("fresh_settles_behind_the_late_copy", "fresh", &[&[fresh[0], "settle(1)", "decideOf(1)", "decideOf(2)", "reply(2)"]]),
        recipe("fresh_timeout_then_commit", "fresh", &[&[fresh[0], "timeout(1)", "decideAny"]]),
        recipe("takeover_reaches_fb", "serving", &[&fence, &taken, &["command(2)", "command(1)", r#"observe(1, "laterTenure")"#, "command(2)"]]),
        recipe("takeover_unnamed_refuses", "serving", &[&[r#"takeoverStart("h3")"#], &fence, &[cas[0], "decideAny", "reply(3)"], &win3]),
        recipe("takeover_after_redesignation", "serving", &[&[r#"nameStandby("h3")"#], &beside_h3, &h3]),
        recipe("takeover_reply_lost_then_arm", "serving", &[&fence, &lost, &report, &arm, &["command(3)"]]),
        recipe("takeover_crash_then_arm", "serving", &[&fence, &cas, &["takeoverCrash(2)"], &report, &arm]),
        recipe("takeover_crash_registered_then_arm", "serving", &[&fence, &cas, &["takeoverReport1(2)", "takeoverCrash(2)"], &report, &arm]),
        recipe("arm_register_fails", "serving", &[&fence, &lost, &report, &arm[..3], &["restartDeviceFail(3)"]]),
        recipe("arm_preempt_fails", "serving", &[&fence, &lost, &report, &arm[..5], &["restartDeviceFail(3)"]]),
        recipe("restart_reaches_fb", "serving", &[&withdrawn, &own2, &pass2, &["command(2)"]]),
        recipe("restart_ready_fails_then_rerun", "serving", &[&withdrawn, &[own2[0], "restartDeviceFail(2)"], &own3, &pass3]),
        recipe("restart_report1_fails", "serving", &[&withdrawn, &own2[..2], &["restartDeviceFail(2)"]]),
        recipe("restart_preempt_fails_then_rerun", "serving", &[&withdrawn, &own2, &["restartDeviceFail(2)"], &own3, &pass3]),
        recipe("restart_report2_fails", "serving", &[&withdrawn, &own2, &[pass2[0], "restartDeviceFail(2)"]]),
        recipe("restart_reply_lost_then_rerun", "serving", &[&withdrawn, &own2[..5], &["timeout(2)"], &own3, &pass3]),
        recipe("restart_timeout_then_commit", "serving", &[&withdrawn, &own2[..4], &["timeout(2)", "decideAny"], &own3, &pass3]),
        recipe("restart_refuses_behind_the_fence", "serving", &[&withdrawn, &own2[..2], &[owner[0], "restartReport1(2)", owner[1]], &third, &cas[..1], &["decideAny", "reply(3)"], &win3]),
        recipe("restart_wins_the_race", "serving", &[&withdrawn, &own2[..5], &fence, &own2[5..], &pass2, &[cas[0], "decideAny", "reply(3)"], &win3]),
        recipe("takeover_wins_the_race", "serving", &[&withdrawn, &race, &fence, &racing, &["decideOf(3)", "decideOf(2)", "reply(2)", "reply(3)"], &win3]),
        recipe("handoff_target_reaches_fb", "serving", &[&handed]),
        recipe("handoff_target_commands", "serving", &[&handed, &["command(2)"]]),
        recipe("handoff_unknown_then_restart", "serving", &[&unknown]),
        recipe("handoff_refused_then_restart", "serving", &[&refused]),
        recipe("handoff_refused_restart_commands", "serving", &[&refused, &["command(2)"]]),
        recipe("handoff_target_reread_refused", "serving", &[&handed[..reread], &target_ends, &handed[reread..=reread]]),
        recipe("handoff_target_report2_refused", "serving", &[&handed[..report2], &target_ends, &handed[report2..=report2]]),
        recipe("resume_reaches_fb", "fresh", &[&resumed, &["resumeReport(2)", "freshWrite(2)", "command(2)"]]),
    ];
    rows.into_iter().map(|row| make(row?)).collect()
}

pub fn replay_declaration() -> Result<Declaration, Refusal> {
    Declaration::new(DIRECTORY, "tenure", project(|recipe| recipe.binding())?)
}

fn handoffs<T>(make: impl Fn(Recipe<'_>) -> T) -> [T; 3] {
    let behind = |actions: &[&str]| [ISSUED.as_slice(), &acts(actions)].concat();
    let committed = behind(&["decideAny", "transferTimeout(1)"]);
    let uncommitted = behind(&["transferTimeout(1)"]);
    [
        ("handoffAcknowledged", TRANSFERRED.as_slice()),
        ("handoffUnknownCommitted", &committed),
        ("handoffUnknownUncommitted", &uncommitted),
    ]
    .map(|(name, actions)| {
        make(Recipe {
            name,
            root: Root::Serving,
            actions: actions.iter().map(String::as_str).collect(),
        })
    })
}

pub fn handoff_declaration() -> Result<Declaration, Refusal> {
    let traces = handoffs(|recipe| recipe.binding())
        .into_iter()
        .collect::<Result<_, _>>()?;
    Declaration::new(HANDOFF_DIRECTORY, "tenure", traces)
}

pub(crate) fn fixture_traces(handoff: bool) -> Result<Vec<fixtures::Trace>, String> {
    if handoff {
        return Ok(handoffs(|recipe| recipe.writer()).into());
    }
    project(|recipe| Ok(recipe.writer())).map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
