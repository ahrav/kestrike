//! Each boundary scenario crosses its boundary from below, a run that stays
//! below fails the scenario's witness, and the long run replays and its
//! planted failure reduces to a landed regression.

use crate::oracle::Obligation;
use crate::sim::action::ActionKind;
use crate::sim::choice::Chooser;
use crate::sim::manifest::Manifest;
use crate::sim::trace::{Event, Loaded, Outcome as Terminated, PAYLOAD, Terminal, load};
use crate::sim::turn::End;

use super::super::super::audit::Verdict;
use super::super::super::fetch::Outcome;
use super::super::super::frame::{Kind, Status};
use super::super::super::observe::Failure;
use super::super::super::owner_tests::{OWNER, client_config};
use super::super::super::rules::Bound;
use super::super::super::upload::UploadOutcome;
use super::super::bundle::{
    ACT, AUDIT, Collected, PUT, PutRecord, RULE, STOP, Scenario, UPLOAD, UploadState, WITNESS,
    admit, failure_code, named, traced,
};
use super::super::histories::warm_loads::{
    STRANGER_BEHIND_CRASH_CUT, STRANGER_BEHIND_POWER_CUT, STRANGER_BEHIND_SEALED_CLOSE,
    cut_was_torn, stranger_behind, stranger_behind_restart,
};
use super::super::histories::{History, STAY};
use super::super::nic_return_link;
use super::super::replay::{Edit, Replayed, Stop, premise, reduce, replay};
use super::super::{
    LIMITS, Mixed, Plant, Ran, SCRIPT, STRANGER, Step, WAIT_US, candidate, completed_step, key,
    mixed, mixed_run, sites_for, upload_code,
};
use super::{LARGE_LEN, collision_plan, mixed_size_plan};

/// The root every sample manifest names, so a direct run and a bundle of
/// one scenario make the same decisions.
const ROOT: u64 = 3;

const MIXED_SIZE_ROOT: u64 = 1;

/// Source slots the scene gives the uploading client.
const SOURCE_SLOTS: usize = 4;

/// The reduced scenario of the planted long run: the upload's invoke,
/// preparation, supply and outcome collection with one upload, every flag
/// cleared and every other budget zero.
const REDUCED: &str =
    "8023000000000000000000000100000000000000000000000000000000000000000000000000";

/// The manifest the reducer leaves the planted long run with: the reduced
/// scenario, the turns its last kept run took, and both link capacities
/// halved down to the last values that still keep the failure.
fn reduced_manifest() -> Manifest {
    manifest("long-planted")
        .with_scenario(REDUCED.into())
        .with("turns", 1031)
        .with("link_copy_bytes", 256)
        .with("tx_slots", 1)
}

/// Checks the bundle `loaded` of scenario `name` completed with a pass.
fn assert_passed(loaded: &Loaded, name: &str) {
    assert!(
        matches!(
            loaded.terminal,
            Terminal::Complete {
                outcome: Terminated::Pass,
                ..
            }
        ),
        "{name}: {:?}",
        loaded.terminal
    );
}

/// A manifest of `profile` pinning a placeholder executable.
fn manifest(profile: &str) -> Manifest {
    let text = crate::sim::manifest_tests::sample(profile, &"a".repeat(64), "x86_64-linux");
    Manifest::parse(&text).unwrap()
}

/// The bundle a run of `manifest` records, loaded.
fn recorded(manifest: &Manifest) -> (Vec<u8>, Loaded) {
    let bytes = traced(admit(manifest).unwrap(), Vec::new()).sink;
    let loaded = load(&bytes, u64::MAX).unwrap();
    (bytes, loaded)
}

/// Runs scenario `name` directly and checks it reached its goal with a
/// passing audit.
fn run(name: &str) -> Ran {
    let (profile, plan, goal) = named(name, ROOT).unwrap();
    let ran = mixed(&profile, plan, goal);
    assert_eq!(
        (ran.report.end, ran.audit),
        (End::Done, Verdict::Pass),
        "{name}"
    );
    ran
}

/// Runs scenario `name` under `plan` in place of its own, to its own goal.
fn run_as(name: &str, plan: super::super::Plan) -> Ran {
    let (profile, _, goal) = named(name, ROOT).unwrap();
    mixed(&profile, plan, goal)
}

/// The upload published with a grant from the owner whose receipt covered
/// every fragment of `fragments`.
fn accepted(ran: &Ran, fragments: u32) -> bool {
    let receipted = ran
        .seen
        .iter()
        .any(|seen| seen.receipt == Some((fragments, fragments)));
    receipted && matches!(ran.put, Some((Some(UploadOutcome::Published), _)))
}

/// The turn the action `kind` first ran with an outcome `outcome` accepts.
fn turn(ran: &Ran, kind: ActionKind, outcome: impl Fn(u64) -> bool) -> usize {
    ran.first(kind, outcome)
        .unwrap_or_else(|| panic!("{kind:?} never ran with the outcome"))
}

#[test]
fn the_uploaders_get_is_admitted_inside_its_reserve_and_a_full_share_refuses_the_next() {
    for root in 0..24 {
        let (profile, plan, goal) = named("boundary-tiny", root).unwrap();
        let ran = mixed(&profile, plan, goal);
        assert_eq!(
            (ran.report.end, ran.audit),
            (End::Done, Verdict::Pass),
            "root {root}"
        );
        let begun = turn(&ran, ActionKind::PutInvoke, |outcome| outcome > 0);
        assert!(ran.seen[..begun].iter().all(|seen| seen.live == 0));
        let mut own: Vec<_> = ran.decided.iter().filter(|get| get.client == 0).collect();
        own.sort_by_key(|get| get.issued);
        let outcomes: Vec<_> = own.iter().map(|get| (get.outcome, get.exact)).collect();
        assert_eq!(
            outcomes,
            [
                (Outcome::Complete, true),
                (Outcome::Pressure(Status::RequestPressure), false)
            ]
        );
        for get in &own {
            assert!(begun < get.issued, "the GET runs beside the upload");
            assert!(
                ran.seen[get.issued..=get.decided]
                    .iter()
                    .all(|seen| seen.uploading)
            );
        }
        assert_eq!(
            ran.seen[own[0].issued - 1].live,
            1,
            "the upload holds one record"
        );
        assert!(
            ran.seen[own[0].issued..own[0].decided]
                .iter()
                .any(|seen| seen.live == 2),
            "the admitted GET takes the share's reserved record"
        );
        assert_eq!(
            ran.seen[own[1].issued].live, 2,
            "the refused GET meets a full share"
        );
        assert!(
            own[0].decided < own[1].issued,
            "the refused GET is issued on the wire slot the collected GET left"
        );
        assert_eq!(ran.own_get, Some(Some(Outcome::Complete)));
        assert!(accepted(&ran, super::super::bundle::FRAGMENTS));
        assert_eq!(ran.get, Some((Some(Outcome::Complete), true)));
    }
}

/// The tiny-share run withholds every transmit reference until its NIC
/// return event: the uploading client's link held source fragments while
/// the client's slots held them, and a return event for a link lowered the
/// count that link withholds.
#[test]
fn withheld_transmits_return_on_their_nic_events() {
    let ran = run("boundary-tiny");
    assert!(
        ran.seen
            .iter()
            .any(|seen| seen.withheld[0] > 0 && seen.sources > 0),
        "the link withheld fragments the client's source slots held"
    );
    let returned = (1..ran.seen.len()).filter(|&at| {
        nic_return_link(&ran.report.turns[at].event)
            .is_some_and(|link| ran.seen[at].withheld[link] < ran.seen[at - 1].withheld[link])
    });
    assert!(
        returned.count() > 0,
        "a NIC return event released a reference"
    );
}

/// The owner's false-positive count at each turn of `ran`.
fn false_positives(ran: &Ran) -> Vec<u64> {
    ran.seen.iter().map(|seen| seen.false_positives).collect()
}

/// The first turn whose count is one, where `counts` holds one or more
/// zeros followed by one or more ones.
fn collision_turn(counts: &[u64]) -> Option<usize> {
    let rise = counts.iter().position(|&count| count != 0)?;
    (rise > 0 && counts[rise..].iter().all(|&count| count == 1)).then_some(rise)
}

fn uncounted(ran: &Ran) -> bool {
    !ran.seen.is_empty() && ran.seen.iter().all(|seen| seen.false_positives == 0)
}

fn collision_ran(root: u64, plan: Option<super::super::Plan>) -> Option<(Ran, Option<Failure>)> {
    let (profile, own, goal) = named("boundary-collision", root)?;
    let plan = plan.unwrap_or(own);
    let chooser = profile.recorder(&sites_for(&plan));
    let (ran, first, _) = mixed_run(chooser, &profile, plan, goal, LIMITS, &mut ());
    Some((ran, first))
}

fn tabled(ran: Ran, first: Option<&Failure>, label: &str) -> Result<Ran, String> {
    if let Some(first) = first {
        return Err(format!("{label}: first failure {first:?}"));
    }
    if ran.report.end != End::Done {
        return Err(format!(
            "{label}: the scenario reached no goal: the run ended {:?}",
            ran.report.end
        ));
    }
    if ran.get != Some((Some(Outcome::Missing), true)) {
        return Err(format!(
            "{label}: the read of the stranger key ended {:?}",
            ran.get
        ));
    }
    if ran.audit != Verdict::Pass {
        return Err(format!("{label}: the audit judged {:?}", ran.audit));
    }
    Ok(ran)
}

/// Each error begins with `{label}: `.
fn collision_run(root: u64, plan: Option<super::super::Plan>, label: &str) -> Result<Ran, String> {
    let (ran, first) = collision_ran(root, plan)
        .ok_or_else(|| format!("{label}: the catalog lacks the scenario"))?;
    tabled(ran, first.as_ref(), label)
}

/// The turn the owner's false-positive count rose from zero to one
/// ([`collision_turn`]).
///
/// # Errors
///
/// The error begins with `{label}: `.
fn counted(ran: &Ran, label: &str) -> Result<usize, String> {
    let counts = false_positives(ran);
    collision_turn(&counts).ok_or_else(|| {
        format!(
            "{label}: no collision formed: false positives {:?} to {:?}, at most {:?}",
            counts.first(),
            counts.last(),
            counts.iter().max()
        )
    })
}

/// The read of the stranger key was issued at or before the turn `counted`,
/// the one that counted the false positive.
///
/// # Errors
///
/// The error begins with `{label}: `.
fn read_then_counted(issued: Option<usize>, counted: usize, label: &str) -> Result<(), String> {
    if matches!(issued, Some(issued) if issued <= counted) {
        return Ok(());
    }
    Err(format!(
        "{label}: the false positive was counted at turn {counted}, the read issued at turn {issued:?}"
    ))
}

/// `ran` witnesses a fingerprint collision when the publication was
/// collected before the read of the stranger key was issued and the
/// false-positive count rose from zero to one ([`collision_turn`]) at or
/// after that issue.
///
/// # Errors
///
/// Each error begins with `{label}: `.
fn witnessed(ran: &Ran, label: &str) -> Result<(), String> {
    let counted = counted(ran, label)?;
    let published = upload_code(UploadOutcome::Published);
    let collected = ran.first(ActionKind::PutOutcome, |outcome| outcome == published);
    let issued = ran.first(ActionKind::Get, |outcome| outcome > 0);
    if !matches!((collected, issued), (Some(collected), Some(issued)) if collected < issued) {
        return Err(format!(
            "{label}: the publication was collected at turn {collected:?}, the read issued at turn {issued:?}"
        ));
    }
    read_then_counted(issued, counted, label)
}

/// The restart run of the collision scenario under `root`, `collide` and
/// `plant`: a tenure publishes a checkpoint that holds the resident key and
/// closes, its successor loads the checkpoint warm and serves the resident
/// key its exact bytes, and the GET client then reads the stranger key.
/// With `collide` false each index hashes every key apart. Returns the run,
/// its first failure and its [`premise_turns`].
fn restart_ran(
    root: u64,
    collide: bool,
    plant: Plant,
) -> (Ran, Option<Failure>, [Option<usize>; 3]) {
    stranger_ran(stranger_behind_restart(root, collide), plant)
}

/// Runs `scenario`, one of the plans that read the stranger key behind a
/// relaunch, under `plant`. Returns the run, its first failure and its
/// [`premise_turns`].
fn stranger_ran(
    (profile, plan, goal): Scenario,
    plant: Plant,
) -> (Ran, Option<Failure>, [Option<usize>; 3]) {
    let plan = super::super::Plan { plant, ..plan };
    let chooser = profile.recorder(&sites_for(&plan));
    let (ran, first, _) = mixed_run(chooser, &profile, plan, goal, LIMITS, &mut ());
    let premises = premise_turns(&ran, plan.script);
    (ran, first, premises)
}

/// The turns of `ran` on which the script advanced past the steps
/// `relaunch`, `look-up` and `judge-warm` of `script`, in that order: the
/// relaunch of the owner, the look-up that collected the resident key's GET
/// and the restore judgment. The look-up's turn is given only where a turn
/// of that step behind the relaunch's and ahead of the look-up's own, a
/// turn on which the step stayed, collected client 0's GET as complete:
/// a GET that ends `Complete` or `Missing` and passes the read check is
/// collected on a turn on which the step stays, and the step advances on a
/// later one; any other GET advances the step on the turn that collects
/// it. The warm-load state
/// keeps its index of the next key across the relaunch: after an earlier
/// step ran the look-up through every published key while the first
/// tenure lived, the `look-up` step behind the relaunch finds no key left
/// and advances with no GET, and its turn is `None`. A step that recorded
/// a failure advances too, so a turn alone shows neither a started
/// successor nor a passed judgment: [`tabled`] refuses a run with a first
/// failure. A step that the script lacks or that never advanced gives
/// `None`.
fn premise_turns(ran: &Ran, script: &[super::super::Step]) -> [Option<usize>; 3] {
    let turns = &ran.report.turns;
    let step = |name: &str| Some(script.iter().position(|step| step.name == name)? as u32);
    let advanced = |name: &str| {
        let step = step(name)?;
        turns
            .iter()
            .position(|turn| completed_step(&turn.event, turn.outcome) == Some(step))
    };
    let relaunched = advanced("relaunch");
    let served = || {
        let ended = advanced("look-up")?;
        let look_up = candidate(SCRIPT, 0, step("look-up")?);
        let complete = Collected::Get(0, 0, Outcome::Complete).code();
        turns
            .get(relaunched? + 1..ended)?
            .iter()
            .any(|turn| turn.event == look_up && turn.observation == complete)
            .then_some(ended)
    };
    [relaunched, served(), advanced("judge-warm")]
}

/// The read of the stranger key that `ran` collected.
fn stranger_read(ran: &Ran) -> Option<&super::super::Decided> {
    ran.decided.iter().find(|got| got.key == key(STRANGER))
}

/// Every turn of `turns` is present, and each stands behind the one before
/// it.
fn in_order(turns: &[Option<usize>]) -> bool {
    !turns.contains(&None) && turns.is_sorted_by(|before, after| before < after)
}

/// `ran` witnesses a fingerprint collision behind a restart when the
/// relaunch, the look-up of the resident key, the restore judgment and the
/// issue of the stranger key's read stand on turns in that order, the
/// first three given as [`premise_turns`], and the false-positive count
/// rose from zero to one ([`collision_turn`]) at or after that issue. The
/// count is the living owner's, so the rise is the successor's. A read
/// that ends `Missing` with no false positive fails the witness: the
/// keys-apart run's does, whose successor holds no entry on the stranger
/// key's fingerprint. A successor that restored nothing does not come this
/// far: the script's `judge-warm` step fails its run ahead of the
/// stranger's read, and [`restart_run`] reports that first failure.
///
/// # Errors
///
/// Each error begins with `{label}: `.
fn witnessed_behind(
    ran: &Ran,
    [relaunched, served, judged]: [Option<usize>; 3],
    label: &str,
) -> Result<(), String> {
    let counted = counted(ran, label)?;
    let issued = stranger_read(ran).map(|got| got.issued);
    if !in_order(&[relaunched, served, judged, issued]) {
        return Err(format!(
            "{label}: the owner relaunched at turn {relaunched:?}, the resident key was looked up at turn {served:?}, the restore was judged at turn {judged:?}, the read issued at turn {issued:?}"
        ));
    }
    read_then_counted(issued, counted, label)
}

/// Runs the restart run under `root`, `collide` and `plant` and holds it to
/// [`tabled`] and [`witnessed_behind`]. A run with no first failure that
/// ended `Done` ran its script's last step, which holds the marks of an
/// `Open` load, the resident key restored and served its exact bytes, and
/// the stranger's read ended `Missing` with no byte.
///
/// # Errors
///
/// Each error begins with `root {root} behind a restart: `.
fn restart_run(root: u64, collide: bool, plant: Plant) -> Result<(), String> {
    let label = format!("root {root} behind a restart");
    stranger_run(stranger_behind_restart(root, collide), plant, &label)
}

/// [`restart_run`] of `scenario`, whose errors begin with `{label}: `.
fn stranger_run(scenario: Scenario, plant: Plant, label: &str) -> Result<(), String> {
    let (ran, first, premises) = stranger_ran(scenario, plant);
    let ran = tabled(ran, first.as_ref(), label)?;
    witnessed_behind(&ran, premises, label)
}

fn root_line(root: u64, plan: Option<super::super::Plan>) -> Result<String, String> {
    let label = format!("root {root}");
    let ran = collision_run(root, plan, &label)?;
    witnessed(&ran, &label)?;
    Ok(format!(
        "boundary: collision: root {root}: the read of the stranger key ended Missing with no byte; false positives 0 to 1"
    ))
}

fn apart_line(roots: usize, plan: super::super::Plan) -> Result<String, String> {
    const APART: &str = "root 1 with the keys apart";
    let apart = collision_run(1, Some(plan), APART)?;
    if apart.seen.is_empty() {
        return Err(format!("{APART}: the run recorded no turn"));
    }
    if apart.seen.iter().any(|seen| seen.false_positives != 0) {
        return Err(format!("{APART}: a false positive was counted"));
    }
    Ok(format!(
        "boundary: collision: {roots} roots; root 1 with the keys apart ended Missing with no false positive"
    ))
}

/// The lines of `roots`, in root order, once every root's standing run and
/// restart run passed: `standing` returns a root's line and `restart`
/// judges its restart run. The roots end once each form has failed. A form
/// that panics on a root fails that root under the form's label
/// ([`contained`]): `root {root}` for `standing` and
/// `root {root} behind a restart` for `restart`.
///
/// # Errors
///
/// The first error of the standing run, then the first error of the
/// restart run, each the one its closure returned or its contained panic's
/// and each on a line of its own, so a failure of one form does not hide
/// the other's.
fn root_lines(
    roots: std::ops::RangeInclusive<u64>,
    standing: impl Fn(u64) -> Result<String, String>,
    restart: impl Fn(u64) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let (mut lines, mut stood, mut behind) = (Vec::new(), None, None);
    for root in roots {
        let line = contained(&format!("root {root}"), || standing(root));
        let restarted = contained(&format!("root {root} behind a restart"), || restart(root));
        match (line, restarted) {
            (Ok(line), Ok(())) => lines.push(line),
            (line, restarted) => {
                stood = stood.or(line.err());
                behind = behind.or(restarted.err());
            }
        }
        if stood.is_some() && behind.is_some() {
            break;
        }
    }
    let failed: Vec<String> = [stood, behind].into_iter().flatten().collect();
    if failed.is_empty() {
        Ok(lines)
    } else {
        Err(failed.join("\n"))
    }
}

/// `run`'s result, or for a panic that unwound out of it the error
/// `{label}: panicked at {identity}`, with the panic's identity as
/// [`crate::sim::unwind::caught`] gives it. That helper drops the payload
/// outside its `catch_unwind`, so a panic of the payload's destructor
/// unwinds out of the helper: a second `catch_unwind` around the helper's
/// call takes that unwind and forgets its payload undropped, and the error
/// is `{label}: panicked, and its payload's destructor panicked`.
fn contained<T>(label: &str, run: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let run = std::panic::AssertUnwindSafe(|| crate::sim::unwind::caught(run));
    match std::panic::catch_unwind(run) {
        Ok(caught) => caught.unwrap_or_else(|panic| Err(format!("{label}: panicked at {panic}"))),
        Err(payload) => {
            std::mem::forget(payload);
            Err(format!(
                "{label}: panicked, and its payload's destructor panicked"
            ))
        }
    }
}

/// [`root_lines`] over the collision case's two runs of each root of
/// `roots`, both under `plant`: the standing run, the `boundary-collision`
/// scenario's one tenure with no restart, and the restart run
/// ([`restart_run`]). An unplanted case runs the standing run under the
/// catalog's own plan, which `collision_plan(true)` builds. A run that
/// panics is its form's failure under that form's label ([`contained`]),
/// so it hides no failure of the other form.
fn case_lines(roots: std::ops::RangeInclusive<u64>, plant: Plant) -> Result<Vec<String>, String> {
    let planted = super::super::Plan {
        plant,
        ..collision_plan(true)
    };
    let plan = (plant != Plant::None).then_some(planted);
    let standing = |root| root_line(root, plan);
    let restart = |root| restart_run(root, true, plant);
    root_lines(roots, standing, restart)
}

/// A read of an unpublished key on the resident object's fingerprint ends
/// `Missing` with no byte on roots 1 to 16, in the standing run and in the
/// restart run ([`case_lines`]), and root 1 with the keys hashed apart
/// keeps the false-positive count at zero. The lines are returned once
/// every root's two runs and the keys-apart run passed.
///
/// # Errors
///
/// Errors of the keys-apart run begin with `root 1 with the keys apart`.
/// Failed roots err with the first failure of each form, each on a line of
/// its own: the standing run's begins with `root {root}: ` and the restart
/// run's with `root {root} behind a restart: `. A run that panicked errs
/// as its form's failure, in the words of [`contained`] behind its label.
#[allow(
    dead_code,
    reason = "its one caller, the simulation worker's case `a_key_on_a_resident_fingerprint_reads_missing_on_roots_1_to_16`, builds in the `sim_worker` target alone"
)]
pub(crate) fn collision_lines() -> Result<Vec<String>, String> {
    let mut lines = case_lines(1..=16, Plant::None)?;
    lines.push(apart_line(lines.len(), collision_plan(false))?);
    Ok(lines)
}

/// The stranger key hashes to the resident object's word, so the GET
/// client's read, issued after the upload published, finds the resident
/// record, sees another key in its header and ends `Missing` with no byte,
/// counted once as a false positive. The same run whose index hashes every
/// key apart ends `Missing` too, with no false positive, so it fails the
/// witness.
#[test]
fn a_shared_fingerprint_is_counted_once_and_answers_missing() {
    let label = format!("root {ROOT}");
    let ran = collision_run(ROOT, None, &label).unwrap();
    assert_eq!(witnessed(&ran, &label), Ok(()));
    assert!(accepted(&ran, super::super::bundle::FRAGMENTS));
    let label = format!("root {ROOT} with the keys apart");
    let apart = collision_run(ROOT, Some(collision_plan(false)), &label).unwrap();
    assert!(uncounted(&apart), "{:?}", false_positives(&apart));
    let refused = witnessed(&apart, &label).unwrap_err();
    assert!(
        refused.starts_with(&format!("{label}: no collision formed")),
        "{refused}"
    );
}

/// Behind a warm restart that restored the resident key, shown by a read
/// of its exact bytes, the stranger key hashes to the restored entry's
/// word: the GET client's read finds that entry, sees another key in its
/// header and ends `Missing` with no byte, counted once as a false positive
/// by the successor. The same run whose index hashes every key apart ends
/// `Missing` too, with no false positive, since its successor holds no
/// entry on the stranger key's fingerprint, so it fails the witness. A case
/// of one root whose two runs pass returns that root's line.
#[test]
fn a_shared_fingerprint_behind_a_restart_is_counted_once_and_answers_missing() {
    assert_eq!(restart_run(ROOT, true, Plant::None), Ok(()));
    assert_eq!(
        restart_run(ROOT, false, Plant::None),
        Err(format!(
            "root {ROOT} behind a restart: no collision formed: false positives Some(0) to Some(0), at most Some(0)"
        ))
    );
    assert_eq!(
        case_lines(ROOT..=ROOT, Plant::None),
        Ok(vec![format!(
            "boundary: collision: root {ROOT}: the read of the stranger key ended Missing with no byte; false positives 0 to 1"
        )])
    );
}

/// `history` under `root` holds the witness of the restart run
/// ([`stranger_run`]). Its run with the keys hashed apart, which goes first,
/// ends `Missing` as well and counts no false positive, so it fails that
/// witness.
fn holds_behind(history: &'static History, root: u64) {
    let label = format!("{} on root {root}", history.name);
    let run = |collide| stranger_run(stranger_behind(history, root, collide), Plant::None, &label);
    assert_eq!(
        run(false),
        Err(format!(
            "{label}: no collision formed: false positives Some(0) to Some(0), at most Some(0)"
        ))
    );
    assert_eq!(run(true), Ok(()));
}

/// Behind a proven stop that left the removal's block of another key
/// unwritten on the atomic layout, the successor restores the resident key
/// and the stranger key's read ends `Missing` with no byte, counted once.
#[test]
fn a_shared_fingerprint_behind_a_crash_cut_is_counted_once_and_answers_missing() {
    for root in [1, 2] {
        holds_behind(&STRANGER_BEHIND_CRASH_CUT, root);
    }
}

/// The same behind a power cut on the sealed layout that tore the caught
/// unit of a second capture pass.
#[test]
fn a_shared_fingerprint_behind_a_power_cut_is_counted_once_and_answers_missing() {
    for root in [1, 2] {
        holds_behind(&STRANGER_BEHIND_POWER_CUT, root);
        assert!(cut_was_torn(), "root {root}: the cut tore the unit");
    }
}

/// The same behind an orderly close on the sealed layout.
#[test]
fn a_shared_fingerprint_behind_a_sealed_close_is_counted_once_and_answers_missing() {
    for root in [1, ROOT] {
        holds_behind(&STRANGER_BEHIND_SEALED_CLOSE, root);
    }
}

/// The restart witness needs the relaunch, the look-up of the resident key,
/// the restore judgment and the issue of the stranger key's read on turns
/// in that order, and the false positive counted at or after that issue. A
/// judgment on the issue's turn, a run with no judgment turn, a judgment on
/// the look-up's turn, a run with no look-up turn, a look-up on the
/// relaunch's turn, a look-up ahead of the relaunch, a run with no relaunch
/// turn, a count that rose on the turn before the issue and a run that
/// collected no read of the stranger key each fail it. The look-up has a
/// turn only where a turn of its step behind the relaunch's and ahead of
/// the look-up's own collected client 0's GET as complete: with that
/// collection turned into a miss or into another client's, taken away, or
/// moved to a turn of another event or to a turn of the step ahead of the
/// relaunch's, or with the look-up's own turn ahead of the collection, the
/// run has no look-up turn.
#[test]
fn a_run_edited_out_of_the_restart_turn_order_fails_the_witness() {
    let label = format!("root {ROOT} behind a restart");
    let (mut ran, first, premises) = restart_ran(ROOT, true, Plant::None);
    assert_eq!(first, None);
    assert_eq!(witnessed_behind(&ran, premises, &label), Ok(()));
    let [relaunched, served, judged] = premises;
    let issued = stranger_read(&ran).map(|got| got.issued);
    let at = issued.expect("the run collected the stranger's read");
    // The four turns of the order completed the steps the witness names.
    let script = stranger_behind_restart(ROOT, true).1.script;
    let completed = |turn: Option<usize>| {
        let turn = &ran.report.turns[turn?];
        completed_step(&turn.event, turn.outcome).map(|step| script[step as usize].name)
    };
    assert_eq!(
        [relaunched, served, judged, issued].map(completed),
        [
            Some("relaunch"),
            Some("look-up"),
            Some("judge-warm"),
            Some("get-stranger")
        ]
    );
    let order = |[relaunched, served, judged]: [Option<usize>; 3], issued: Option<usize>| {
        Err(format!(
            "{label}: the owner relaunched at turn {relaunched:?}, the resident key was looked up at turn {served:?}, the restore was judged at turn {judged:?}, the read issued at turn {issued:?}"
        ))
    };
    let before = relaunched.map(|turn| turn - 1);
    for unordered in [
        [relaunched, served, issued],
        [relaunched, served, None],
        [relaunched, served, served],
        [relaunched, None, judged],
        [relaunched, relaunched, judged],
        [relaunched, before, judged],
        [None, served, judged],
    ] {
        assert_eq!(
            witnessed_behind(&ran, unordered, &label),
            order(unordered, issued)
        );
    }
    // One turn of the look-up's step between the relaunch's and the
    // look-up's own collected client 0's GET as complete: an edit of that
    // collection leaves the run no look-up turn.
    let kept = ran.report.turns.clone();
    let look_up = script.iter().position(|step| step.name == "look-up");
    let look_up = candidate(SCRIPT, 0, look_up.expect("the script's look-up") as u32);
    let complete = Collected::Get(0, 0, Outcome::Complete).code();
    let collecting: Vec<usize> = (0..kept.len())
        .filter(|&at| kept[at].event == look_up && kept[at].observation == complete)
        .collect();
    let [collected] = collecting[..] else {
        panic!("{collecting:?}: one turn collects the resident key's GET");
    };
    assert!(relaunched < Some(collected) && Some(collected) < served);
    let uncredited = [relaunched, None, judged];
    for observation in [
        Collected::Get(0, 0, Outcome::Missing),
        Collected::Get(1, 0, Outcome::Complete),
        Collected::Absent,
    ] {
        ran.report.turns[collected].observation = observation.code();
        assert_eq!(premise_turns(&ran, script), uncredited, "{observation:?}");
    }
    // The collection moved to a turn of another event between the
    // relaunch's and the look-up's own.
    let between = relaunched.expect("the owner relaunched") + 1..served.expect("the look-up ended");
    let other = between.clone().find(|&at| kept[at].event != look_up);
    let other = other.expect("a turn of another event between them");
    ran.report.turns[other].observation = complete;
    assert_eq!(premise_turns(&ran, script), uncredited);
    ran.report.turns[other] = kept[other];
    // The collection moved to a turn of the look-up's step ahead of the
    // relaunch's, on which the step stayed.
    let early = before.expect("a turn ahead of the relaunch's");
    ran.report.turns[early] = crate::sim::turn::Turn {
        event: look_up,
        outcome: STAY,
        observation: complete,
        ..kept[early]
    };
    assert_eq!(premise_turns(&ran, script), uncredited);
    // The step advanced on its opening turn, ahead of the collection.
    ran.report.turns = kept.clone();
    let opening = between.clone().find(|&at| kept[at].event == look_up);
    let opening = opening.expect("a turn of the look-up's step");
    assert!(opening < collected);
    ran.report.turns[opening].outcome = 1;
    assert_eq!(premise_turns(&ran, script), uncredited);
    ran.report.turns = kept;
    assert_eq!(premise_turns(&ran, script), premises);
    // A count that rises on the turn that issued the read keeps the witness.
    for seen in &mut ran.seen[at..] {
        seen.false_positives = 1;
    }
    assert_eq!(witnessed_behind(&ran, premises, &label), Ok(()));
    // A count that rises one turn ahead of the issue fails it.
    ran.seen[at - 1].false_positives = 1;
    assert_eq!(
        witnessed_behind(&ran, premises, &label),
        Err(format!(
            "{label}: the false positive was counted at turn {}, the read issued at turn {issued:?}",
            at - 1
        ))
    );
    ran.decided.clear();
    assert_eq!(
        witnessed_behind(&ran, premises, &label),
        order(premises, None)
    );
}

/// The restart run's tape replays every turn: an execution that reads each
/// decision from the tape of the first takes the same turns and leaves the
/// same sampled state (`Ran::seen`) after each. The tape does not hold the
/// schedule of the scoped workers that run the busy shares of each warm
/// load that ends `Open`, which is the host's, or the thread's fixture
/// session sequence, under which the second execution runs later sessions.
/// The two executions sample that schedule twice. No bundle records the
/// run, so this replay in one process stands where a listed history has
/// its recorded bundle's replay.
#[test]
fn the_restart_run_replays_its_tape_turn_for_turn() {
    let (ran, first, _) = restart_ran(ROOT, true, Plant::None);
    assert_eq!((first, ran.report.end), (None, End::Done));
    let (turns, seen) = (ran.report.turns.clone(), ran.seen.clone());
    let (profile, plan, goal) = stranger_behind_restart(ROOT, true);
    let replay = Chooser::replay(&sites_for(&plan), ran.finish());
    let (again, second, _) = mixed_run(replay, &profile, plan, goal, LIMITS, &mut ());
    assert_eq!((second, again.report.end), (None, End::Done));
    assert_eq!(again.report.turns, turns, "the tape replays every turn");
    assert_eq!(again.seen, seen, "and each turn samples the same state");
    again.finish();
}

/// The case returns its lines once every root's two runs passed, and it
/// reports the first failure of each form, so the standing run's failure
/// does not hide the restart run's. Once each form has failed, no later
/// root runs. A restart run that fails on a later root alone is reported
/// with no line, and a form that panics, the standing run or the restart
/// run, is reported as failed under its own label beside the other form's
/// failure, also where the destructor of its panic's payload panics.
#[test]
fn a_roots_line_needs_both_runs_and_each_forms_first_failure_is_reported() {
    let line = |root: u64| Ok(format!("line {root}"));
    let passed = |_: u64| Ok(());
    let lines = ["line 1", "line 2", "line 3"].map(String::from).to_vec();
    assert_eq!(root_lines(1..=3, line, passed), Ok(lines));
    let standing = |root: u64| match root {
        1 => line(root),
        _ => Err(format!("root {root}: standing")),
    };
    let restarts = std::cell::RefCell::new(Vec::new());
    let restart = |root: u64| {
        restarts.borrow_mut().push(root);
        Err(format!("root {root} behind a restart: restarted"))
    };
    assert_eq!(
        root_lines(1..=3, standing, passed),
        Err("root 2: standing".into())
    );
    assert_eq!(
        root_lines(1..=3, line, restart),
        Err("root 1 behind a restart: restarted".into())
    );
    assert_eq!(restarts.take(), [1, 2, 3]);
    assert_eq!(
        root_lines(1..=3, standing, restart),
        Err("root 2: standing\nroot 1 behind a restart: restarted".into())
    );
    assert_eq!(restarts.take(), [1, 2]);
    // A restart run that fails on a later root alone is reported, and no
    // line is returned for the roots that passed.
    let late = |root: u64| {
        restarts.borrow_mut().push(root);
        match root {
            2 => Err(format!("root {root} behind a restart: restarted")),
            _ => Ok(()),
        }
    };
    assert_eq!(
        root_lines(1..=3, line, late),
        Err("root 2 behind a restart: restarted".into())
    );
    assert_eq!(restarts.take(), [1, 2, 3]);
    // A form that panics is reported as failed under its own label, and the
    // other form's failure stands beside it: the closures panic unguarded,
    // so the containment is the one `root_lines` gives each form.
    let panicking = |_: u64| -> Result<String, String> { panic!("standing") };
    let failed = root_lines(1..=3, panicking, restart).expect_err("both forms failed");
    let (stood, behind) = failed.split_once('\n').expect("a line a form");
    assert!(
        stood.starts_with("root 1: panicked at ") && stood.ends_with(": standing"),
        "{stood}"
    );
    assert_eq!(behind, "root 1 behind a restart: restarted");
    assert_eq!(restarts.take(), [1]);
    let panicking = |_: u64| -> Result<(), String> { panic!("restarted") };
    let failed = root_lines(1..=3, standing, panicking).expect_err("both forms failed");
    let (stood, behind) = failed.split_once('\n').expect("a line a form");
    assert_eq!(stood, "root 2: standing");
    assert!(
        behind.starts_with("root 1 behind a restart: panicked at ")
            && behind.ends_with(": restarted"),
        "{behind}"
    );
    // A form whose panic carries a payload with a panicking destructor is
    // contained as well. As the standing run: the restart run of that root
    // is still called, and both forms' lines come back.
    let bombed = "panicked, and its payload's destructor panicked";
    let bombing = |_: u64| -> Result<String, String> { std::panic::panic_any(Bomb) };
    assert_eq!(
        root_lines(1..=3, bombing, restart),
        Err(format!(
            "root 1: {bombed}\nroot 1 behind a restart: restarted"
        ))
    );
    assert_eq!(restarts.take(), [1]);
    // As the restart run: the standing run's failure of that root is kept
    // beside the restart run's line.
    let bombing = |_: u64| -> Result<(), String> { std::panic::panic_any(Bomb) };
    assert_eq!(
        root_lines(2..=3, standing, bombing),
        Err(format!(
            "root 2: standing\nroot 2 behind a restart: {bombed}"
        ))
    );
}

/// A panic payload whose destructor panics.
struct Bomb;

impl Drop for Bomb {
    fn drop(&mut self) {
        panic!("the payload's destructor");
    }
}

/// A collision requires at least one zero before the first one, and a
/// count of one on every later turn.
#[test]
fn a_false_positive_count_collides_only_by_one_rise_from_zero_to_one() {
    assert_eq!(collision_turn(&[0, 0, 0, 1, 1, 1]), Some(3));
    assert_eq!(collision_turn(&[0, 1]), Some(1));
    for counts in [
        &[0, 0, 0, 1, 0, 1][..],
        &[0, 2, 0, 1],
        &[0, 1, 2, 1],
        &[0, 1, 2],
        &[0, 2],
        &[1, 1],
        &[0, 0],
        &[],
    ] {
        assert_eq!(collision_turn(counts), None, "{counts:?}");
    }
}

/// A hit of the stranger key that the harness plant hands out fails the
/// standing run's root through the unpublished-hit rule. The harness
/// reports that the plant acted (`Ran::acted`): a read that the owner
/// itself completed would end in the same rule with the plant idle, and
/// fails the control.
#[test]
fn control_a_hit_of_the_stranger_key_fails_its_root_through_the_unpublished_hit_rule() {
    let rule = Failure::Violation(
        Obligation::History,
        rule!("a hit of a version no linearized fill published"),
    );
    let planted = super::super::Plan {
        plant: Plant::UnpublishedHit,
        ..collision_plan(true)
    };
    for root in [1, ROOT] {
        let (ran, first) = collision_ran(root, Some(planted)).expect("the catalog's scenario");
        assert!(ran.acted, "root {root}: the plant acted");
        assert_eq!(first.as_ref(), Some(&rule), "root {root}");
        assert_eq!(
            root_line(root, Some(planted)),
            Err(format!("root {root}: first failure {rule:?}"))
        );
    }
}

/// Under the harness plant that hands a `Missing` read the resident
/// object's bytes as a complete read, the restart run fails at the read of
/// the stranger key, which its script issues behind the relaunch. The plant
/// acts in the world's read action alone, and the script's look-up collects
/// the resident key's read in its own step, so the stranger's read is the
/// one read the plant reaches, and it stands behind the relaunch, the
/// look-up and the restore judgment. The run ends in the unpublished-hit
/// rule with the harness's report that the plant acted (`Ran::acted`): a
/// read that the successor itself completed would end in the same rule with
/// the plant idle, and fails the control. The case over planted runs
/// reports the restart run's failure under its own label beside the
/// standing run's, each naming the root the case was given.
#[test]
fn control_a_hit_of_the_stranger_key_behind_a_restart_fails_through_the_unpublished_hit_rule() {
    let rule = Failure::Violation(
        Obligation::History,
        rule!("a hit of a version no linearized fill published"),
    );
    let (ran, first, [relaunched, served, judged]) = restart_ran(ROOT, true, Plant::UnpublishedHit);
    assert!(ran.acted, "the plant acted on the stranger's read");
    assert_eq!(first.as_ref(), Some(&rule));
    let hit = stranger_read(&ran).expect("the run collected the stranger's read");
    assert_eq!(hit.outcome, Outcome::Complete);
    let turns = [relaunched, served, judged, Some(hit.issued)];
    assert!(
        in_order(&turns),
        "{turns:?}: the planted read was issued behind the relaunch, the look-up and the restore judgment"
    );
    for root in [1, ROOT] {
        assert_eq!(
            case_lines(root..=root, Plant::UnpublishedHit),
            Err(format!(
                "root {root}: first failure {rule:?}\nroot {root} behind a restart: first failure {rule:?}"
            ))
        );
    }
}

/// Under the harness plant that hands a `Missing` read the resident
/// object's bytes as a complete read, each plan behind a crash cut, a power
/// cut and a sealed close fails at the stranger key's read, issued behind
/// the relaunch, the look-up and the restore judgment. The look-up collects
/// its reads in its own step, a miss of the crash cut's key 2 among them,
/// so the plant reaches the stranger's read alone, and `Ran::acted` tells
/// the planted hit from one that the successor served.
#[test]
fn control_a_hit_of_the_stranger_key_behind_a_cut_or_a_sealed_close_fails_through_the_unpublished_hit_rule()
 {
    let rule = Failure::Violation(
        Obligation::History,
        rule!("a hit of a version no linearized fill published"),
    );
    for history in [
        &STRANGER_BEHIND_CRASH_CUT,
        &STRANGER_BEHIND_POWER_CUT,
        &STRANGER_BEHIND_SEALED_CLOSE,
    ] {
        let name = history.name;
        let (ran, first, [relaunched, served, judged]) =
            stranger_ran(stranger_behind(history, 1, true), Plant::UnpublishedHit);
        assert!(ran.acted, "{name}: the plant acted on the stranger's read");
        assert_eq!(first.as_ref(), Some(&rule), "{name}");
        let hit = stranger_read(&ran).expect("the run collected the stranger's read");
        assert_eq!(hit.outcome, Outcome::Complete, "{name}");
        let turns = [relaunched, served, judged, Some(hit.issued)];
        assert!(in_order(&turns), "{name}: {turns:?}");
    }
}

/// A second GET of client 1, of the resident key, beside its read of the
/// stranger key. The owner answers it with DATA frames of the resident
/// object, which travel toward client 1 on the link that the stranger's
/// GET tapped.
fn resident_beside(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match world.scene.clients[1].get(key(1), 0, 1 << 20, now, WAIT_US) {
        Ok(_) => 1,
        Err(_) => STAY,
    }
}

/// Client 1's read of the stranger key is decided, and its link was handed
/// a DATA frame toward the client.
fn decided_beside_data(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    let decided = world.gets[1]
        .as_ref()
        .is_some_and(|get| world.scene.clients[1].outcome(get.id).is_some());
    let net = world.scene.nets[1].borrow();
    let data = |capture: &super::super::super::rules::Capture| {
        capture.kind == Some(Kind::Data) && capture.toward == 0
    };
    decided && net.rules().captures().iter().any(data)
}

/// The restart run's script under `root` with one step more: a GET of the
/// resident key by the GET client beside its read of the stranger key,
/// which is collected once it is decided and the link was handed a DATA
/// frame toward the client. Returns the run and its first failure.
fn beside_ran(root: u64) -> (Ran, Option<Failure>) {
    let (profile, plan, goal) = stranger_behind_restart(root, true);
    let mut steps = plan.script.to_vec();
    let get = steps.iter().position(|step| step.name == "get-stranger");
    let collect = get.expect("the script issues the stranger's read") + 1;
    assert_eq!(steps[collect].name, "collect-stranger");
    steps[collect].ready = decided_beside_data;
    let beside = Step {
        name: "resident-beside",
        ready: |_, _| true,
        run: resident_beside,
    };
    steps.insert(collect, beside);
    // A plan borrows its script for the life of the process, so each call
    // leaks its one edited copy.
    let plan = super::super::Plan {
        script: Box::leak(steps.into_boxed_slice()),
        ..plan
    };
    let chooser = profile.recorder(&sites_for(&plan));
    let (ran, first, _) = mixed_run(chooser, &profile, plan, goal, LIMITS, &mut ());
    (ran, first)
}

/// The restart run reads the wire of the stranger's read. A DATA frame
/// handed to the GET client's link between the read's issue and its
/// collection refuses the mark of the miss, though the client reports the
/// read `Missing` with no byte. The control runs the restart run's script
/// with one step more ([`beside_ran`]), on two roots. Its DATA frame
/// answers the second GET: the tap holds a frame's kind and direction and
/// not its request. The script's own collecting step ends the run
/// Unsuccessful under its mark, and the client's report of the stranger's
/// read is the one that [`tabled`] accepts.
#[test]
fn control_data_toward_the_strangers_client_refuses_the_mark_of_the_miss() {
    for root in [1, ROOT] {
        let (ran, first) = beside_ran(root);
        assert_eq!(
            first,
            Some(Failure::Unsuccessful("the stranger's read ended Missing")),
            "root {root}"
        );
        assert_eq!(
            ran.get,
            Some((Some(Outcome::Missing), true)),
            "root {root}: the client reports a miss with no byte"
        );
    }
}

#[test]
fn a_root_outside_the_collision_table_earns_no_line() {
    assert_eq!(
        root_line(ROOT, None),
        Ok(format!(
            "boundary: collision: root {ROOT}: the read of the stranger key ended Missing with no byte; false positives 0 to 1"
        ))
    );
    let resident = super::super::Plan {
        read_stranger: false,
        read_resident: true,
        ..collision_plan(true)
    };
    assert_eq!(
        root_line(ROOT, Some(resident)),
        Err(format!(
            "root {ROOT}: the read of the stranger key ended {:?}",
            Some((Some(Outcome::Complete), true))
        ))
    );
    assert_eq!(
        root_line(ROOT, Some(collision_plan(false))),
        Err(format!(
            "root {ROOT}: no collision formed: false positives Some(0) to Some(0), at most Some(0)"
        ))
    );
    let unordered = super::super::Plan {
        read_after_publish: false,
        ..collision_plan(true)
    };
    let early = root_line(ROOT, Some(unordered)).unwrap_err();
    assert!(
        early.starts_with(&format!(
            "root {ROOT}: the publication was collected at turn"
        )),
        "{early}"
    );
    assert_eq!(
        apart_line(16, collision_plan(true)),
        Err("root 1 with the keys apart: a false positive was counted".into())
    );
}

#[test]
fn a_run_edited_out_of_the_collision_table_is_refused_by_the_state_it_left() {
    let label = format!("root {ROOT}");
    type Edit = fn(&mut Ran);
    let judged = |edit: Edit, first: Option<Failure>| {
        let (mut ran, observed) = collision_ran(ROOT, None).unwrap();
        assert_eq!(observed, None);
        edit(&mut ran);
        tabled(ran, first.as_ref(), &label).map(|_| ())
    };
    assert_eq!(judged(|_| (), None), Ok(()));
    let edits: [(Edit, Option<Failure>, &str); 6] = [
        (
            |_| (),
            Some(Failure::Unsuccessful("a premise")),
            "first failure Unsuccessful(\"a premise\")",
        ),
        (
            |ran| ran.report.end = End::Halted,
            None,
            "the scenario reached no goal: the run ended Halted",
        ),
        (
            |ran| ran.get = Some((None, true)),
            None,
            "the read of the stranger key ended Some((None, true))",
        ),
        (
            |ran| ran.get = Some((Some(Outcome::Complete), true)),
            None,
            "the read of the stranger key ended Some((Some(Complete), true))",
        ),
        (
            |ran| ran.get = Some((Some(Outcome::Missing), false)),
            None,
            "the read of the stranger key ended Some((Some(Missing), false))",
        ),
        (
            |ran| ran.audit = Verdict::Inconclusive(Bound::Records),
            None,
            "the audit judged Inconclusive(Records)",
        ),
    ];
    for (edit, first, text) in edits {
        assert_eq!(judged(edit, first), Err(format!("{label}: {text}")));
    }
}

#[test]
fn a_run_edited_out_of_the_collision_turn_order_fails_the_witness() {
    let label = format!("root {ROOT}");
    let published = upload_code(UploadOutcome::Published);
    let ran = collision_run(ROOT, None, &label).unwrap();
    let collected = turn(&ran, ActionKind::PutOutcome, |outcome| outcome == published);
    let issued = turn(&ran, ActionKind::Get, |outcome| outcome > 0);
    assert!(1 < issued, "a turn with a zero count precedes the edit");
    let judged = |edit: &dyn Fn(&mut Ran)| {
        let mut ran = collision_run(ROOT, None, &label).unwrap();
        edit(&mut ran);
        witnessed(&ran, &label)
    };
    assert_eq!(judged(&|_| ()), Ok(()));
    let order = |collected: Option<usize>, issued: Option<usize>| {
        Err(format!(
            "{label}: the publication was collected at turn {collected:?}, the read issued at turn {issued:?}"
        ))
    };
    let collected_at = |at: usize| {
        move |ran: &mut Ran| {
            for act in &mut ran.acts {
                if act.kind == ActionKind::PutOutcome {
                    act.turn = at;
                }
            }
        }
    };
    assert_eq!(judged(&collected_at(issued - 1)), Ok(()));
    assert_eq!(
        judged(&collected_at(issued)),
        order(Some(issued), Some(issued))
    );
    let uncollected = |ran: &mut Ran| ran.acts.retain(|act| act.kind != ActionKind::PutOutcome);
    assert_eq!(judged(&uncollected), order(None, Some(issued)));
    let unissued = |ran: &mut Ran| ran.acts.retain(|act| act.kind != ActionKind::Get);
    assert_eq!(judged(&unissued), order(Some(collected), None));
    let counted_from = |from: usize| {
        move |ran: &mut Ran| {
            for seen in &mut ran.seen[from..] {
                seen.false_positives = 1;
            }
        }
    };
    assert_eq!(judged(&counted_from(issued)), Ok(()));
    assert_eq!(
        judged(&counted_from(issued - 1)),
        Err(format!(
            "{label}: the false positive was counted at turn {}, the read issued at turn {:?}",
            issued - 1,
            Some(issued)
        ))
    );
}

/// This test checks `apart_line`'s 16-root closing line using one
/// scenario run. The long-run case
/// `boundary::a_key_on_a_resident_fingerprint_reads_missing_on_roots_1_to_16`
/// in `worker.rs` covers roots 1 through 16.
#[test]
fn the_keys_apart_run_on_root_1_ends_the_16_root_lines_with_no_false_positive() {
    assert_eq!(
        apart_line(16, collision_plan(false)),
        Ok(
            "boundary: collision: 16 roots; root 1 with the keys apart ended Missing with no false positive"
                .into()
        )
    );
}

fn fills_reuse_the_hole(extents: &super::super::Extents) -> Result<(), String> {
    let (Some(local), Some(upload)) = (&extents.local, &extents.upload) else {
        return Err("the local object or the upload never placed".into());
    };
    if local.end > upload.start {
        return Err("the local object lies past the upload".into());
    }
    if extents.pressure.first() != Some(local) {
        return Err("the first fill left the freed extent".into());
    }
    if extents.pressure.len() < 2 {
        return Err("no fill followed the one in the freed extent".into());
    }
    if !extents.pressure[1..]
        .iter()
        .all(|fill| fill.start >= upload.end)
    {
        return Err("a later fill landed below the upload".into());
    }
    Ok(())
}

#[test]
fn a_lone_fill_in_the_hole_fails_the_fragmentation_witness() {
    let extents = |pressure: Vec<std::ops::Range<usize>>| super::super::Extents {
        local: Some(100..200),
        pressure,
        upload: Some(200..400),
    };
    assert_eq!(
        fills_reuse_the_hole(&extents(vec![100..200, 400..500])),
        Ok(())
    );
    assert!(
        fills_reuse_the_hole(&extents(std::iter::once(100..200).collect())).is_err(),
        "no fill past the upload"
    );
}

/// The local object publishes into the extent after the resident one and
/// the upload into the extent after it. The local object's expiry returns
/// its extent on one turn: the storage's retired bytes fall to zero and its
/// free bytes rise by exactly the local object's extent, with no pressure
/// fill reserved before that turn. The first fill pressure reserves after
/// it takes exactly the freed extent, below the upload's, and the next
/// takes fresh space past the upload.
#[test]
fn a_fill_after_an_expiry_lands_in_the_freed_extent() {
    let ran = run("boundary-fragmentation");
    let extents = &ran.extents;
    assert_eq!(fills_reuse_the_hole(extents), Ok(()), "{extents:?}");
    let local = extents.local.clone().expect("the local object published");
    let raw: Vec<_> = ran
        .seen
        .iter()
        .map(|seen| seen.raw.expect("the ledger reads"))
        .collect();
    let freed = (1..raw.len())
        .find(|&at| {
            let (before, after) = (raw[at - 1], raw[at]);
            before.retired > 0 && after.retired == 0 && after.free == before.free + local.len()
        })
        .expect("the expiry returned the local object's extent");
    let reserved = turn(&ran, ActionKind::Pressure, |outcome| outcome > 0);
    assert!(freed < reserved, "pressure reserves into the opened hole");
    assert_eq!(ran.get, Some((Some(Outcome::Complete), true)));
    assert!(accepted(&ran, super::super::bundle::FRAGMENTS));
}

/// Without the fragmenting gate pressure reserves while the local object
/// is still resident, so its first fill lands past the upload's extent and
/// never in the local object's.
#[test]
fn a_fill_before_the_expiry_lands_past_the_upload() {
    let (_, plan, _) = named("boundary-fragmentation", ROOT).unwrap();
    let ran = run_as(
        "boundary-fragmentation",
        super::super::Plan {
            fragmenting: false,
            ..plan
        },
    );
    assert_eq!(ran.audit, Verdict::Pass);
    let extents = &ran.extents;
    let (local, upload) = (
        extents.local.clone().expect("the local object published"),
        extents.upload.clone().expect("the upload is bound"),
    );
    let first = extents.pressure.first().expect("pressure reserved a fill");
    assert!(first.start >= upload.end, "{extents:?}");
    assert!(!extents.pressure.contains(&local), "{extents:?}");
}

/// A six-fragment upload outgrows the uploading client's four source slots
/// and the owner's PUT window of four. The slots fill one at a time to
/// four, a supply is refused while all four hold fragments, and a later
/// supply is taken. A receipt with base zero grants exactly the window,
/// short of the object, every grant stays within the window past the
/// receipt base, and the last receipt covers all six. The uploading
/// client's GET of the 1000-byte resident object completes and the other
/// client's GET of the upload reads exactly.
#[test]
fn a_six_fragment_upload_crosses_its_source_slots_and_window() {
    let (profile, plan, goal) = named("boundary-mixed-size", MIXED_SIZE_ROOT).unwrap();
    let ran = mixed(&profile, plan, goal);
    assert_eq!((ran.report.end, ran.audit), (End::Done, Verdict::Pass));
    let fragments = LARGE_LEN.div_ceil(super::super::FRAGMENT_LEN);
    assert_eq!(fragments, 6);
    let window = OWNER.put.window;
    assert!(window < fragments && SOURCE_SLOTS < fragments as usize);
    let rose = ran
        .seen
        .windows(2)
        .any(|pair| pair[0].sources == SOURCE_SLOTS - 1 && pair[1].sources == SOURCE_SLOTS);
    assert!(rose, "the slots filled from below");
    assert!(ran.seen.iter().all(|seen| seen.sources <= SOURCE_SLOTS));
    let refused = ran
        .acts
        .iter()
        .find(|act| {
            act.kind == ActionKind::Supply
                && act.outcome == super::super::REFUSED
                && ran.seen[act.turn].sources == SOURCE_SLOTS
        })
        .expect("a supply was refused while every slot held a fragment");
    assert!(
        ran.acts.iter().any(|act| act.kind == ActionKind::Supply
            && act.outcome > 0
            && act.turn > refused.turn)
    );
    let receipts: Vec<(u32, u32)> = ran.seen.iter().filter_map(|seen| seen.receipt).collect();
    assert!(receipts.contains(&(0, window)), "{receipts:?}");
    assert!(
        receipts
            .iter()
            .all(|&(base, grant)| grant <= (base + window).min(fragments))
    );
    assert!(accepted(&ran, fragments), "{receipts:?}");
    assert_eq!(ran.own_get, Some(Some(Outcome::Complete)));
    assert_eq!(ran.get, Some((Some(Outcome::Complete), true)));
}

/// The mixed-size upload's PUT core needs two write commands on its
/// busiest owner turn. With two per turn, the owner's write commands rise
/// by two on that turn and no consume pass waits for one. With one per
/// turn, they rise by at most one per turn, a consume pass waits on the
/// turn the first command is spent, and the upload still publishes with
/// every fragment receipted, the uploading client's GET completes and the
/// other client's GET reads the upload exactly.
#[test]
fn a_one_command_turn_quota_holds_received_data_until_the_next_turn() {
    let rises = |ran: &Ran| -> Vec<(u64, u64)> {
        ran.seen
            .windows(2)
            .map(|pair| {
                let (before, after) = (pair[0].writes, pair[1].writes);
                (after.0 - before.0, after.1 - before.1)
            })
            .collect()
    };
    let fragments = LARGE_LEN.div_ceil(super::super::FRAGMENT_LEN);
    let run_under = |commands| {
        let (profile, _, goal) = named("boundary-mixed-size", MIXED_SIZE_ROOT).unwrap();
        mixed(&profile, mixed_size_plan(Some(commands)), goal)
    };
    let at = run_under(2);
    assert_eq!((at.report.end, at.audit), (End::Done, Verdict::Pass));
    let at_rises = rises(&at);
    assert_eq!(at_rises.iter().map(|rise| rise.0).max(), Some(2));
    assert!(at.seen.iter().all(|seen| seen.writes.1 == 0));
    let below = run_under(1);
    assert_eq!((below.report.end, below.audit), (End::Done, Verdict::Pass));
    let below_rises = rises(&below);
    assert!(
        below_rises.iter().all(|rise| rise.0 <= 1),
        "{below_rises:?}"
    );
    let first = below_rises
        .iter()
        .position(|rise| rise.0 > 0)
        .expect("a write command was submitted");
    assert_eq!(below_rises[first], (1, 1), "the quota was spent and waited");
    assert!(accepted(&below, fragments));
    assert_eq!(below.own_get, Some(Some(Outcome::Complete)));
    assert_eq!(below.get, Some((Some(Outcome::Complete), true)));
}

fn resends_reach(steps: &[(usize, bool)], limit: usize) -> Result<(), String> {
    if steps.windows(2).any(|pair| pair[1].0 > pair[0].0 + 1) {
        return Err("the dropped BEGINs rose by more than one in a turn".into());
    }
    let decided = steps
        .iter()
        .position(|&(begins, uploading)| !uploading && begins > 0)
        .ok_or("the upload was never decided")?;
    if steps[decided].0 != limit {
        return Err(format!("decided after {} BEGINs", steps[decided].0));
    }
    for want in [limit - 1, limit] {
        if !steps[..decided].iter().any(|&(begins, _)| begins == want) {
            return Err(format!("no undecided turn after {want} BEGINs"));
        }
    }
    if steps.iter().any(|&(begins, _)| begins > limit) {
        return Err("more BEGINs than the limit".into());
    }
    Ok(())
}

#[test]
fn a_decision_on_the_last_resend_fails_the_resend_witness() {
    let waited = [(0, true), (1, true), (2, true), (3, true), (3, false)];
    assert_eq!(resends_reach(&waited, 3), Ok(()));
    let at_once = [(0, true), (1, true), (2, true), (3, false)];
    assert!(
        resends_reach(&at_once, 3).is_err(),
        "the upload decided on the turn its last BEGIN dropped"
    );
}

/// Every PUT BEGIN on the uploading client's link is dropped: the dropped
/// count rises by at most one per turn, the upload stays undecided at the
/// client's resend limit and through its last resend, and it ends `Unknown`
/// on a later turn with exactly the first send and every resend dropped.
/// The GET of the resident object beside it reads exactly.
#[test]
fn begin_resends_count_to_their_limit_and_the_upload_ends_unknown() {
    let ran = run("boundary-real-counter");
    let limit = client_config(0).upload.attempts as usize + 1;
    let steps: Vec<(usize, bool)> = ran
        .seen
        .iter()
        .map(|seen| (seen.begins, seen.uploading))
        .collect();
    assert_eq!(resends_reach(&steps, limit), Ok(()));
    assert_eq!(ran.put, Some((Some(UploadOutcome::Unknown), 0)));
    assert_eq!(ran.get, Some((Some(Outcome::Complete), true)));
}

/// Bytes each event kind lays out; the rest of its payload is zero.
fn laid_out(kind: u8) -> Option<usize> {
    match kind {
        ACT | WITNESS => Some(9),
        PUT => Some(43),
        UPLOAD => Some(22),
        AUDIT => Some(8),
        RULE => Some(33),
        STOP => Some(15),
        _ => None,
    }
}

const BOUNDARIES: [&str; 5] = [
    "boundary-tiny",
    "boundary-collision",
    "boundary-fragmentation",
    "boundary-mixed-size",
    "boundary-real-counter",
];

/// Every boundary scenario's frames and records leave their reserved
/// fields zero. At every turn the newest datagram in flight in each
/// direction parses as a frame, so its reserved fields are zero, since the
/// parser refuses a nonzero one; some turn parsed at least one. Each scenario's bundle passes
/// and replays, and every event's payload past its laid-out fields is zero.
#[test]
fn boundary_frames_and_records_keep_reserved_fields_zero() {
    for name in BOUNDARIES {
        let ran = run(name);
        let errors: Vec<_> = ran
            .seen
            .iter()
            .flat_map(|seen| seen.frames.1)
            .flatten()
            .collect();
        assert!(errors.is_empty(), "{name}: {errors:?}");
        assert!(ran.seen.iter().any(|seen| seen.frames.0 > 0), "{name}");
        let (bytes, loaded) = recorded(&manifest(name));
        assert_passed(&loaded, name);
        assert_eq!(replay(&bytes).unwrap().0, Replayed::Reproduced, "{name}");
        for event in &loaded.events {
            let len = laid_out(event.kind).unwrap_or(PAYLOAD);
            assert!(
                event.payload[len..].iter().all(|&byte| byte == 0),
                "{name}: {event:?}"
            );
        }
    }
}

/// Where attempt `attempt`'s source custody stands in `events`: the
/// position of the first state of the attempt showing a device holding a
/// source slot, and the position of the state immediately after the
/// attempt's final slot-holding state, counting only states recorded before
/// the next attempt's first record. A held count that rises after the
/// attempt's published state fails the witness.
fn custody(events: &[Event], attempt: u16) -> Result<(usize, usize), String> {
    let attempt_of = |event: &Event| {
        UploadState::of(event)
            .map(|state| state.attempt)
            .or_else(|| PutRecord::of(event).map(|put| put.attempt))
    };
    let next = events
        .iter()
        .position(|event| attempt_of(event).is_some_and(|other| other > attempt))
        .unwrap_or(events.len());
    let states: Vec<(usize, UploadState)> = events[..next]
        .iter()
        .enumerate()
        .filter_map(|(at, event)| UploadState::of(event).map(|state| (at, state)))
        .filter(|(_, state)| state.attempt == attempt)
        .collect();
    let held = states
        .iter()
        .position(|(_, state)| state.held > 0)
        .ok_or("no device held a source slot")?;
    let last_held = states
        .iter()
        .rposition(|(_, state)| state.held > 0)
        .expect("the first held state is a held state");
    let returned = Some(last_held + 1)
        .filter(|&at| at < states.len())
        .ok_or("its source slots did not return before the next attempt")?;
    let published = UploadState::code(UploadOutcome::Published);
    let from = states
        .iter()
        .position(|(_, state)| state.outcome == published)
        .ok_or("no state shows the attempt published")?;
    if states[from..]
        .windows(2)
        .any(|pair| pair[1].1.held > pair[0].1.held)
    {
        return Err("a source slot was taken again after the publication".into());
    }
    Ok((states[held].0, states[returned].0))
}

fn upload_event(attempt: u16, held: u16, outcome: u8) -> Event {
    let mut payload = [0; PAYLOAD];
    payload[0..2].copy_from_slice(&attempt.to_le_bytes());
    payload[18..20].copy_from_slice(&held.to_le_bytes());
    payload[20] = outcome;
    Event {
        kind: UPLOAD,
        payload,
    }
}

#[test]
fn custody_requires_every_slot_returned_at_the_attempts_last_state() {
    let published = UploadState::code(UploadOutcome::Published);
    let events = |held: [u16; 4]| -> Vec<Event> {
        held.iter()
            .enumerate()
            .map(|(at, &held)| upload_event(1, held, if at >= 2 { published } else { 0 }))
            .chain([upload_event(2, 0, 0)])
            .collect()
    };
    assert!(
        custody(&events([1, 0, 1, 1]), 1).is_err(),
        "a slot still held when the next attempt begins"
    );
    assert_eq!(custody(&events([1, 0, 1, 0]), 1), Ok((0, 3)));
}

/// The long mixed run replays `Reproduced`, and its bundle carries the
/// witnesses: two upload attempts with distinct fill serials each publish,
/// each with an outcome collected as published and a bound key; for each
/// published attempt a device held a source slot and every slot returned
/// before the next attempt's first record, with no slot taken again after
/// the publication; and every planned GET ran.
#[test]
fn the_long_mixed_run_replays_with_its_witnesses() {
    let (bytes, loaded) = recorded(&manifest("long"));
    assert_passed(&loaded, "long");
    assert!(loaded.work.turns > u64::from(super::LONG_DRAIN));
    assert_eq!(replay(&bytes).unwrap().0, Replayed::Reproduced);
    let states: Vec<UploadState> = loaded.events.iter().filter_map(UploadState::of).collect();
    let published = UploadState::code(UploadOutcome::Published);
    // An attempt's serial clears once its sources return and it publishes, so a publishing attempt's serial is read from any of its states.
    let bound: std::collections::BTreeSet<u16> = states
        .iter()
        .filter(|state| state.outcome == published && state.bound)
        .map(|state| state.attempt)
        .collect();
    let serials: std::collections::BTreeSet<u64> = states
        .iter()
        .filter(|state| bound.contains(&state.attempt) && state.serial > 0)
        .map(|state| state.serial)
        .collect();
    assert_eq!(serials.len(), 2, "{states:?}");
    let attempts: std::collections::BTreeSet<u16> = states
        .iter()
        .filter(|state| state.outcome == published)
        .map(|state| state.attempt)
        .collect();
    assert_eq!(attempts.len(), 2);
    for &attempt in &attempts {
        let custody = custody(&loaded.events, attempt);
        assert!(custody.is_ok(), "attempt {attempt}: {custody:?}");
    }
    let collected = loaded
        .events
        .iter()
        .filter_map(PutRecord::of)
        .filter(|put| {
            put.kind == Some(ActionKind::PutOutcome)
                && u64::from(put.outcome) == upload_code(UploadOutcome::Published)
        });
    assert_eq!(collected.count(), 2);
    let gets = loaded.events.iter().filter(|event: &&Event| {
        event.kind == WITNESS && event.payload[0] == ActionKind::Get as u8
    });
    assert_eq!(gets.count(), 4);
}

/// Replays `bytes` in process and says whether it reproduced.
fn reproduced(bytes: &[u8], _: &super::super::replay::Identity) -> Result<bool, String> {
    Ok(matches!(replay(bytes), Ok((Replayed::Reproduced, _))))
}

/// The violation a changed published record raises at the next stopped
/// boundary.
fn changed_record() -> [u8; PAYLOAD] {
    failure_code(&Failure::Violation(
        Obligation::Bytes,
        rule!("a bound slot's record fails its header or chunk checks"),
    ))
}

/// The long run with a payload byte of its first published record changed
/// ends in that record's `Bytes` violation. The reducer keeps the violation
/// and the plant's premise, and lands on a scenario that declares exactly
/// the upload's invoke, preparation, supply and outcome collection with
/// one upload and no GET, both link capacities and the turn bound at most
/// the original's, a smaller bundle, and a replay that reproduces.
#[test]
fn the_planted_long_run_reduces_to_its_regression() {
    let original = manifest("long-planted");
    let (bytes, loaded) = recorded(&original);
    assert_eq!(loaded.violation, Some(changed_record()));
    let reduced = reduce(&bytes, &mut reproduced).unwrap();
    assert_eq!(reduced.stop, Stop::Exhausted, "{:?}", reduced.steps);
    let ran = load(&reduced.bundle, u64::MAX).unwrap();
    assert_eq!(ran.violation, loaded.violation);
    assert_eq!(premise(Plant::PublishedByte, &ran), Some(true));
    let (profile, plan, _) = named("long-planted", ROOT).unwrap();
    let edit = Edit::decode(&reduced.manifest.scenario).expect("an encoded edit");
    let (kept, plan) = edit.apply(&profile, plan).expect("the edit applies");
    assert_eq!(
        kept.declared,
        [
            ActionKind::PutInvoke,
            ActionKind::PutPrepare,
            ActionKind::Supply,
            ActionKind::PutOutcome,
        ],
        "{:?}",
        reduced.steps
    );
    assert_eq!((plan.puts, plan.gets), (1, [0, 0]));
    for bound in ["link_copy_bytes", "tx_slots", "turns"] {
        assert!(
            reduced.manifest.count(bound) <= original.count(bound),
            "{bound}"
        );
    }
    assert!(reduced.bundle.len() < bytes.len());
    assert_eq!(replay(&reduced.bundle).unwrap().0, Replayed::Reproduced);
}

/// The landed regression of the planted long run: its scenario keeps one
/// upload's invoke, preparation, supply and outcome collection, and its run
/// still ends in the changed record's `Bytes` violation with the plant's
/// premise, and replays.
#[test]
fn the_reduced_long_run_keeps_its_violation() {
    let (profile, plan, _) = named("long-planted", ROOT).unwrap();
    let edit = Edit::decode(REDUCED).unwrap();
    let (kept, reduced) = edit.apply(&profile, plan).unwrap();
    assert_eq!(
        kept.declared,
        [
            ActionKind::PutInvoke,
            ActionKind::PutPrepare,
            ActionKind::Supply,
            ActionKind::PutOutcome,
        ]
    );
    assert_eq!((reduced.puts, reduced.gets), (1, [0, 0]));
    assert!(!reduced.link_faults && reduced.plant == Plant::PublishedByte);
    let (bytes, loaded) = recorded(&reduced_manifest());
    assert!(matches!(
        loaded.terminal,
        Terminal::Complete {
            outcome: Terminated::Violation,
            ..
        }
    ));
    assert_eq!(loaded.violation, Some(changed_record()));
    assert_eq!(premise(Plant::PublishedByte, &loaded), Some(true));
    assert_eq!(replay(&bytes).unwrap().0, Replayed::Reproduced);
}
