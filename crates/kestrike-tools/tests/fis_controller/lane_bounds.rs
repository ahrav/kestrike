use std::fs;

use kestrike_tools::fis_controller::{
    ATTACHMENT_MODES, CLOSE_OUT_SECONDS, check_operator, cleanup_bound, episode_bound,
};
use kestrike_tools::json::Value;

use crate::fis_support::{hardware_manifest, member, operator, profiles, tree};

const STEP: &str = "FIS_STEP_SECONDS";

const LEAST: &str = "FIS_LEAST_BUDGET_SECONDS";

/// Across the checked-in profiles under a 60 s effect timeout and 60 s AWS calls: `cleanup` is the
/// maximum cleanup bound, `largest` the maximum total of episode bounds over one attachment mode,
/// and `least` the minimum episode bound.
struct Figures {
    cleanup: f64,
    largest: f64,
    least: f64,
}

fn figures() -> Figures {
    let profiles = profiles();
    let Value::Object(declared) = member(&profiles, &["profiles"]) else {
        panic!("the checked-in profiles are an object");
    };
    let operator = check_operator(&operator("60")).expect("the contract is admitted");
    let manifest = hardware_manifest();
    let (mut cleanup, mut least) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut sums = vec![0.0; ATTACHMENT_MODES.len()];
    assert!(
        !declared.is_empty(),
        "the checked-in file declares profiles"
    );
    for (name, profile) in declared.iter() {
        let bound = cleanup_bound(profile, &operator, 60.0, &manifest)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        cleanup = cleanup.max(bound);
        let bound = episode_bound(profile, &operator, 60.0, &manifest)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        least = least.min(bound);
        let mode = member(profile, &["attachment"]);
        let at = ATTACHMENT_MODES
            .iter()
            .position(|known| mode == &Value::String((*known).into()))
            .unwrap_or_else(|| panic!("{name}: the attachment {mode:?} is a known mode"));
        sums[at] += bound;
    }
    Figures {
        cleanup,
        largest: sums.into_iter().fold(f64::NEG_INFINITY, f64::max),
        least,
    }
}

fn assigned(lane: &str, name: &str) -> u64 {
    let prefix = format!("{name}=");
    let values: Vec<u64> = lane
        .lines()
        .filter_map(|line| line.strip_prefix(&prefix))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .map(|digits| digits.parse().expect("the digits fit"))
        .collect();
    let [value] = values.as_slice() else {
        panic!("the lane assigns {name} once: {values:?}");
    };
    *value
}

fn kill_after(workflow: &str) -> u64 {
    let (_, rest) = workflow
        .split_once("\n  fis:\n")
        .expect("the hardware workflow holds the job fis");
    let job: Vec<&str> = rest
        .lines()
        .take_while(|line| !(line.starts_with("  ") && !line.starts_with("   ")))
        .collect();
    let words: Vec<&str> = job
        .iter()
        .flat_map(|line| line.split_whitespace())
        .collect();
    let found: Vec<u64> = words
        .windows(5)
        .filter(|window| window[2..] == ["bash", "scripts/rust-lane.sh", "fis"])
        .filter_map(|window| {
            let seconds = window[0].strip_prefix("--kill-after=")?.strip_suffix('s')?;
            window[1].strip_suffix('m')?;
            seconds.parse().ok()
        })
        .collect();
    let [seconds] = found.as_slice() else {
        panic!("the job fis names one --kill-after for the lane: {found:?}");
    };
    *seconds
}

fn grace_holds(workflow: &str, figures: &Figures) -> bool {
    kill_after(workflow) as f64 >= figures.cleanup + f64::from(CLOSE_OUT_SECONDS)
}

fn step_holds(lane: &str, figures: &Figures) -> bool {
    assigned(lane, STEP) as f64 - 120.0 - figures.largest >= 300.0
}

fn least_holds(lane: &str, figures: &Figures) -> bool {
    assigned(lane, LEAST) as f64 == figures.least
}

fn moved(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from} stands once");
    text.replacen(from, to, 1)
}

#[test]
fn the_fis_step_s_grace_budget_and_least_budget_hold_the_controller_s_bounds() {
    let lane = fs::read_to_string(tree().join("scripts/rust-lane.sh")).expect("the lane reads");
    let workflow = fs::read_to_string(tree().join(".github/workflows/hardware.yml"))
        .expect("the hardware workflow reads");
    let figures = figures();
    assert_eq!(
        (
            figures.cleanup + f64::from(CLOSE_OUT_SECONDS),
            figures.largest,
            figures.least
        ),
        (880.0, 12900.0, 3195.0)
    );
    assert!(grace_holds(&workflow, &figures), "{}", figures.cleanup);
    assert!(step_holds(&lane, &figures), "{}", figures.largest);
    assert!(least_holds(&lane, &figures), "{}", figures.least);

    let kill = kill_after(&workflow);
    let short = (figures.cleanup + f64::from(CLOSE_OUT_SECONDS)).ceil() as u64 - 1;
    let (head, job) = workflow
        .split_once("\n  fis:\n")
        .expect("the hardware workflow holds the job fis");
    let job = moved(
        job,
        &format!("--kill-after={kill}s "),
        &format!("--kill-after={short}s "),
    );
    let workflow = format!("{head}\n  fis:\n{job}");
    assert!(
        !grace_holds(&workflow, &figures),
        "a grace of {short} s is refused"
    );

    let step = assigned(&lane, STEP);
    let tight = (figures.largest + 120.0 + 300.0).ceil() as u64 - 1;
    let stepped = moved(
        &lane,
        &format!("\n{STEP}={step}\n"),
        &format!("\n{STEP}={tight}\n"),
    );
    assert!(
        !step_holds(&stepped, &figures),
        "a step of {tight} s is refused"
    );

    let least = assigned(&lane, LEAST);
    let raised = least + 1;
    let lane = moved(
        &lane,
        &format!("\n{LEAST}={least}\n"),
        &format!("\n{LEAST}={raised}\n"),
    );
    assert!(
        !least_holds(&lane, &figures),
        "a least budget of {raised} s is refused"
    );
}
