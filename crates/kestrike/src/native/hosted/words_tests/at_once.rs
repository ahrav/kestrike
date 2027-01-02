//! The threaded step's showing that gets were under way at one time, over a loopback beside an owner on the simulated link. The cases rest on no clock: one lock around each get makes the threads run one behind the other ([`APART`]), and a barrier behind each get's submit holds two gets at one time ([`HELD`]).
//!
//! Every expected reading is formed here from the content generator and SHA-256 directly, and from none of the module's own functions.

use super::*;

/// The fact of `concurrent-gets` for two threads and eight gets that each returned its object's bytes, with `most` gets under way at one time: the two counts, each object of the fill set read twice, and the number under its name.
fn fact(most: u32) -> String {
    let each: Vec<String> = (filled().iter())
        .map(|reading| format!("{reading}:2"))
        .collect();
    format!("2/8;{};atonce:{most}", each.join(","))
}

const LINE: &str = "concurrent-gets --seed 7 --threads 2 --gets 8 --limit-ms 30000";

/// A runtime whose owner holds the fill set, and the service that put it.
fn filled_start(gate: &Arc<Gate>) -> (Runtime, Service) {
    let runtime = roomy(gate);
    let mut service = Service::default();
    let reply = step(
        &mut service,
        &runtime.handle(),
        "fill --seed 7 --limit-ms 30000",
    );
    assert!(reply.starts_with("ok "), "{reply}");
    (runtime, service)
}

/// Threads that run one behind the other fail the step, though every get is exact. Two threads make eight gets of the fill set, and each holds one lock around each of its gets, from ahead of its submit to behind its wait, so no two gets are under way at one time. Each get returns its object's bytes, and the fact states so, with one get at one time; the reply reads `failed` with `check:concurrent`, and the status keeps the fact.
///
/// The case rejects a step that passes by its count of exact gets alone, which threads that ran one behind the other satisfy, one that states the threads that started where it should state the gets under way, and one that states no number of the gets under way.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn threads_that_run_one_behind_the_other_fail_the_step_though_every_get_is_exact() {
    let gate = Arc::default();
    let (runtime, mut service) = filled_start(&gate);
    let handle = runtime.handle();
    APART.set(true);
    let reply = step(&mut service, &handle, LINE);
    APART.set(false);
    let stated = format!("failed code=check:concurrent concurrent={} ", fact(1));
    assert!(reply.starts_with(&stated), "{reply}");
    let status = step(&mut service, &handle, "status");
    assert_eq!(pairs(&status)["concurrent"], fact(1), "{status}");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// Two gets held at one time pass the step with two. Each get of the step's two threads stands at a barrier of two behind the return of its submit and ahead of its wait, so each is under way while one other is, and none while two others are: the fact states two, and the reply reads `ok`.
///
/// The case rejects a step that counts no get at the return of its submit, under which the two that stand at the barrier read as fewer than two, and a step that asks more gets at one time than two.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn two_gets_held_at_one_time_pass_the_step_with_two() {
    let gate = Arc::default();
    let (runtime, mut service) = filled_start(&gate);
    let handle = runtime.handle();
    HELD.set(Some(Arc::new(std::sync::Barrier::new(2))));
    let reply = step(&mut service, &handle, LINE);
    let stated = format!("ok concurrent={} ", fact(2));
    assert!(reply.starts_with(&stated), "{reply}");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}
