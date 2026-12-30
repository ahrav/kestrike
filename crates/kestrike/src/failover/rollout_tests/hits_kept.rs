use super::handed::rollback;
use super::handover::successor;
use super::owner_ends::{restarted, starts_again, step, wave};
use super::refused::taken_by;
use super::rules::handoff;
use super::*;

type Counts = (Option<u64>, Option<u64>);
type Read = (State, Option<Reason>);

const fn gets(served: u64, missed: u64) -> Counts {
    (Some(served), Some(missed))
}

const SOUND: Counts = gets(900, 100);
const LOST: Counts = gets(100, 900);
const QUIET: Counts = gets(10, 0);
const HALTED: Read = (State::Halted, Some(Reason::HitsLost));
const DONE: Read = (State::Done, None);
const UNREAD: Read = (State::Done, Some(Reason::HitsUnread));

fn answers(world: &mut World, at: u32, (served, missed): Counts) {
    let entry = world.entry(at);
    (entry.served, entry.missed) = (served, missed);
}

fn all_answer(world: &mut World, counts: Counts) {
    for at in 1..=5 {
        answers(world, at, counts);
    }
}

fn of(outcome: &TickOutcome) -> Read {
    (outcome.state, outcome.reason)
}

fn lands(gate: &Gate, world: &mut World, action: &Action, behind: Counts) {
    world.complete(action);
    let target = gate.installed().map(|(held, _)| held.target);
    world.hosts.get_mut(&action.host).unwrap().digest = target;
    answers(world, action.shard.0.get(), behind);
}

fn runs(
    gate: &mut Gate,
    world: &mut World,
    mut commands: Vec<Command>,
    behind: impl Fn(u32) -> Counts,
) -> (Vec<u32>, Read) {
    let mut order = Vec::new();
    for _ in 0..12 {
        let read = step(gate, world, std::mem::take(&mut commands));
        if matches!(read.state, State::Done | State::Halted) {
            return (order, of(&read));
        }
        for action in &read.admitted {
            let at = action.shard.0.get();
            lands(gate, world, action, behind(at));
            order.push(at);
        }
    }
    panic!("the wave stands behind {order:?}");
}

#[test]
fn a_share_below_one_half_of_the_earlier_one_halts_where_both_tenures_answered_1000_gets() {
    const MOST: u64 = u64::MAX;
    let rows = [
        ("one half", SOUND, gets(450, 550), DONE),
        ("one hit under it", SOUND, gets(449, 551), HALTED),
        ("a hair under it", gets(3, 997), gets(4, 2_663), HALTED),
        ("the 1,000th GET behind", SOUND, gets(1, 999), HALTED),
        ("no hit behind", SOUND, gets(0, 1_000), HALTED),
        ("one GET short behind", SOUND, gets(1, 998), UNREAD),
        ("the 1,000th GET ahead", gets(999, 1), gets(1, 999), HALTED),
        ("one GET short ahead", gets(999, 0), gets(1, 999), UNREAD),
        ("a low share that stays", LOST, gets(100, 1_900), DONE),
        ("a low share that falls", LOST, gets(99, 1_901), HALTED),
        ("no hit ahead", gets(0, 1_000), gets(1, 999), DONE),
        ("no miss counted behind", SOUND, (Some(1), None), UNREAD),
        ("no miss counted ahead", (Some(1_000), None), LOST, UNREAD),
        ("no hit counted ahead", (None, Some(1_000)), LOST, UNREAD),
        ("the most of each", gets(MOST, MOST), gets(MOST, 0), DONE),
        ("the most of one", gets(MOST, 0), gets(1, MOST), HALTED),
    ];
    for (name, ahead, behind, wanted) in rows {
        let (mut gate, mut world, commands) = wave();
        all_answer(&mut world, QUIET);
        answers(&mut world, 1, ahead);
        let counts = |at| if at == 1 { behind } else { QUIET };
        let (order, last) = runs(&mut gate, &mut world, commands, counts);
        assert_eq!(last, wanted, "{name}");
        let reached: &[u32] = if wanted == HALTED { &[1] } else { &[1, 5, 2] };
        assert_eq!(order, reached, "{name}");
    }
}

#[test]
fn a_restart_is_read_ahead_of_its_release_and_behind_it() {
    for released in [false, true] {
        let (mut gate, mut world, commands) = wave();
        all_answer(&mut world, SOUND);
        let canary = step(&mut gate, &mut world, commands).admitted[0];
        lands(&gate, &mut world, &canary, QUIET);
        if !released {
            world.unenrolled.push(canary.shard.0);
        }
        step(&mut gate, &mut world, Vec::new());
        let stands = gate.unreleased().any(|row| row.id == canary.id);
        assert_eq!(stands, !released);
        assert_eq!(gate.halt(), None, "released {released}: 10 GETs");
        answers(&mut world, 1, LOST);
        let read = step(&mut gate, &mut world, Vec::new());
        assert_eq!(of(&read), HALTED, "released {released}");
        assert_eq!(admitted_pairs(&read), []);
    }
}

#[test]
fn the_first_restart_that_can_be_read_is_the_only_one_that_is() {
    let rows: [(&str, [Counts; 3], &[u32], Read); 4] = [
        ("the canary", [LOST, SOUND, SOUND], &[1], HALTED),
        ("a quiet canary", [QUIET, LOST, SOUND], &[1, 5], HALTED),
        (
            "one behind a kept one",
            [SOUND, LOST, LOST],
            &[1, 5, 2],
            DONE,
        ),
        ("the last", [QUIET, QUIET, LOST], &[1, 5, 2], HALTED),
    ];
    for (name, [first, second, third], reached, wanted) in rows {
        let (mut gate, mut world, commands) = wave();
        all_answer(&mut world, SOUND);
        let counts = |at| match at {
            1 => first,
            5 => second,
            _ => third,
        };
        let (order, last) = runs(&mut gate, &mut world, commands, counts);
        assert_eq!((&order[..], last), (reached, wanted), "{name}");
        if wanted == DONE {
            let second = vec![start(B, release(1, NEW))];
            let (_, last) = runs(&mut gate, &mut world, second, |_| LOST);
            assert_eq!(last, DONE, "{name}: the second color");
        }
    }
}

#[test]
fn a_restart_whose_own_first_tenure_did_not_open_warm_is_passed_over_for_the_next() {
    type Opened = fn(&mut World);
    let opened: [(&str, Opened); 3] = [
        ("a cold open where no checkpoint stood", |world| {
            world.entry(1).retention = None;
        }),
        ("a roll behind the restart", |world| {
            starts_again(world, 1, Some(crate::failover::report::Ended::Rerun));
            answers(world, 1, LOST);
        }),
        ("a later generation on the host", |world| {
            let record = world.records.get_mut(&shard(1)).unwrap();
            let generation = record.generation.get() + 1;
            record.generation = crate::net::ownership::ShardGeneration::new(generation).unwrap();
            let entry = serving_entry(record);
            world.entries.insert(shard(1), entry);
            answers(world, 1, LOST);
        }),
    ];
    for (name, open) in opened {
        let (mut gate, mut world, commands) = wave();
        all_answer(&mut world, SOUND);
        let canary = step(&mut gate, &mut world, commands).admitted[0];
        assert!(!canary.saved, "{name}");
        lands(&gate, &mut world, &canary, QUIET);
        let next = step(&mut gate, &mut world, Vec::new()).admitted[0];
        assert_eq!(next.shard.0, shard(5), "{name}");
        answers(&mut world, 1, LOST);
        open(&mut world);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "{name}");
        lands(&gate, &mut world, &next, LOST);
        let read = step(&mut gate, &mut world, Vec::new());
        assert_eq!(of(&read), HALTED, "{name}: the next restart");
    }
}

#[test]
fn an_unready_entry_leaves_the_reading_to_a_later_tick() {
    type Turned = fn(&mut World, bool);
    let turns: [(&str, Turned); 4] = [
        ("a stale report", |world, short| {
            world.hosts.get_mut(&host(1)).unwrap().fresh = !short;
        }),
        ("another build", |world, short| {
            let digest = if short { OLD } else { NEW };
            world.hosts.get_mut(&host(1)).unwrap().digest = Some(digest);
        }),
        ("reads withheld", |world, short| {
            world.entry(1).withheld = short;
        }),
        ("an owner out of service", |world, short| {
            let serving = if short {
                Serving::Recovering
            } else {
                Serving::Serving
            };
            world.entry(1).serving = Some(serving);
        }),
    ];
    for (name, turn) in turns {
        let (mut gate, mut world, commands) = wave();
        all_answer(&mut world, SOUND);
        let canary = step(&mut gate, &mut world, commands).admitted[0];
        lands(&gate, &mut world, &canary, LOST);
        turn(&mut world, true);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "{name}");
        turn(&mut world, false);
        let read = step(&mut gate, &mut world, Vec::new());
        assert_eq!(of(&read), HALTED, "{name}: past it");
    }
}

#[test]
fn a_standby_that_took_the_shard_is_passed_over_and_so_is_the_host_that_takes_it_back() {
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    let canary = step(&mut gate, &mut world, commands).admitted[0];
    lands(&gate, &mut world, &canary, QUIET);
    let next = step(&mut gate, &mut world, Vec::new()).admitted[0];
    let takeover = (State::Halted, Some(Reason::Takeover));
    for owner in [3, 1] {
        taken_by(&mut world, 1, owner);
        answers(&mut world, 1, LOST);
        let taken = step(&mut gate, &mut world, Vec::new());
        assert_eq!(of(&taken), takeover, "host {owner}");
        let resumed = step(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(resumed.decisions, [Decision::Accepted]);
        assert_eq!(gate.halt(), None, "host {owner}");
    }
    lands(&gate, &mut world, &next, LOST);
    let read = step(&mut gate, &mut world, Vec::new());
    assert_eq!(of(&read), HALTED, "the next restart");
}

#[test]
fn a_shard_that_the_release_restarts_again_is_not_read_against_the_release_s_own_tenure() {
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    let canary = step(&mut gate, &mut world, commands).admitted[0];
    lands(&gate, &mut world, &canary, QUIET);
    let first = step(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!(first.shard.0, shard(5));
    step(&mut gate, &mut world, Vec::new());
    lands(&gate, &mut world, &first, LOST);
    world.unenrolled.push(first.shard.0);
    world.hosts.get_mut(&host(1)).unwrap().fresh = false;
    step(&mut gate, &mut world, Vec::new());
    let abandon = Command::Abandon { id: first.id };
    let ended = step(&mut gate, &mut world, vec![abandon]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    world.hosts.get_mut(&host(1)).unwrap().fresh = true;
    world.unenrolled.clear();
    let counts = |at| if at == 5 { LOST } else { gets(90, 910) };
    let (order, last) = runs(&mut gate, &mut world, Vec::new(), counts);
    assert_eq!((&order[..], last), (&[5, 2][..], HALTED));
}

#[test]
fn a_released_restart_that_the_gate_sheds_leaves_the_reading_to_the_next() {
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    let canary = step(&mut gate, &mut world, commands).admitted[0];
    lands(&gate, &mut world, &canary, QUIET);
    let first = step(&mut gate, &mut world, Vec::new()).admitted[0];
    step(&mut gate, &mut world, Vec::new());
    lands(&gate, &mut world, &first, QUIET);
    world.unenrolled.push(first.shard.0);
    let abandon = Command::Abandon { id: first.id };
    let ended = step(&mut gate, &mut world, vec![abandon]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!(gate.handover().abandoned().len(), 1);
    world.unenrolled.clear();
    world.inputs.operator = true;
    step(&mut gate, &mut world, Vec::new());
    world.inputs.operator = false;
    let command = handoff(&world, 5, 7);
    let moved = step(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 5)]);
    world.complete(&moved.admitted[0]);
    answers(&mut world, 5, LOST);
    let (order, last) = runs(&mut gate, &mut world, Vec::new(), |_| LOST);
    assert_eq!((&order[..], last), (&[2][..], HALTED));
    assert_eq!(gate.handover().abandoned(), []);
}

#[test]
fn a_resume_of_the_halt_counts_the_release_as_read() {
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    let (order, last) = runs(&mut gate, &mut world, commands, |_| LOST);
    assert_eq!((&order[..], last), (&[1][..], HALTED));
    let resumed = vec![resumption()];
    let (order, last) = runs(&mut gate, &mut world, resumed, |_| LOST);
    assert_eq!((&order[..], last), (&[5, 2][..], DONE));
}

#[test]
fn a_loss_read_under_another_halt_halts_the_tick_of_its_resume_ahead_of_every_admission() {
    for (behind, halt, next) in [
        (SOUND, None, vec![(1, 5)]),
        (LOST, Some(Reason::HitsLost), vec![]),
    ] {
        let (mut gate, mut world, commands) = wave();
        all_answer(&mut world, SOUND);
        let canary = step(&mut gate, &mut world, commands).admitted[0];
        lands(&gate, &mut world, &canary, behind);
        world.entry(1).retention = damaged();
        let read = step(&mut gate, &mut world, Vec::new());
        assert_eq!(of(&read), (State::Halted, Some(Reason::LoadDamage)));
        world.entry(1).retention = kept();
        let resumed = step(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(resumed.decisions, [Decision::Accepted]);
        assert_eq!(gate.halt(), halt);
        assert_eq!(admitted_pairs(&resumed), next);
        let again = step(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(again.decisions, [Decision::Accepted]);
        assert_eq!(gate.halt(), None);
    }
}

#[test]
fn a_rollback_takes_no_reading_and_a_later_start_takes_its_own() {
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    let (_, last) = runs(&mut gate, &mut world, commands, |_| LOST);
    assert_eq!(last, HALTED);
    let same = step(&mut gate, &mut world, vec![rollback(A, release(1, NEW))]);
    assert_eq!(same.decisions, [Decision::Accepted]);
    assert_eq!(of(&same), HALTED, "an install of the same release");
    all_answer(&mut world, SOUND);
    let back = vec![rollback(A, release(2, OLD))];
    let (order, last) = runs(&mut gate, &mut world, back, |_| LOST);
    assert_eq!((&order[..], last), (&[1, 5, 2][..], DONE));
    all_answer(&mut world, SOUND);
    let again = vec![start(A, release(3, NEW))];
    let (order, last) = runs(&mut gate, &mut world, again, |_| LOST);
    assert_eq!((&order[..], last), (&[1, 5][..], HALTED));
}

const FIX: [u8; 32] = [0x2F; 32];

fn listed(id: u64, target: [u8; 32]) -> Release {
    let mut release = release(id, target);
    release.formats.push((FIX, FormatSet::current()));
    release
}

fn goes_back(gate: &mut Gate, world: &mut World, id: u64, left: impl Fn(u32) -> Counts) {
    let back = vec![rollback(A, listed(id, OLD))];
    let (order, last) = runs(gate, world, back, left);
    assert_eq!((&order[..], last), (&[1, 5, 2][..], DONE));
}

#[test]
fn behind_a_rollback_the_shards_of_the_release_it_left_are_passed_over_once() {
    let left = |at| if at == 1 { LOST } else { SOUND };
    for (handed, third) in [(false, SOUND), (true, SOUND), (false, LOST)] {
        let (mut gate, mut world, commands) = wave();
        all_answer(&mut world, SOUND);
        let (order, last) = runs(&mut gate, &mut world, commands, |_| LOST);
        assert_eq!((&order[..], last), (&[1][..], HALTED));
        goes_back(&mut gate, &mut world, 2, left);
        if handed {
            gate = successor(&gate, &world);
        }
        let fix = vec![start(A, listed(3, FIX))];
        let (order, last) = runs(&mut gate, &mut world, fix, |_| LOST);
        assert_eq!((&order[..], last), (&[1, 5][..], HALTED), "handed {handed}");
        goes_back(
            &mut gate,
            &mut world,
            4,
            |at| if at == 2 { SOUND } else { LOST },
        );
        let whole_host = vec![start(A, listed(5, NEW))];
        let (order, last) = runs(&mut gate, &mut world, whole_host, |_| third);
        let read = if third == LOST { HALTED } else { DONE };
        assert_eq!((&order[..], last), (&[1, 5, 2][..], read), "host 1 whole");
        if third == LOST {
            continue;
        }
        let next = vec![start(A, listed(6, FIX))];
        let (order, last) = runs(&mut gate, &mut world, next, |_| LOST);
        assert_eq!((&order[..], last), (&[1][..], HALTED), "read again");
    }
}

#[test]
fn behind_a_rollback_from_a_release_that_was_read_as_kept_its_canary_is_read() {
    let rows = [
        (SOUND, 1, &[1][..], HALTED),
        (SOUND, 2, &[1][..], HALTED),
        (QUIET, 1, &[1, 5, 2][..], UNREAD),
    ];
    for (behind, rollbacks, reached, wanted) in rows {
        let (mut gate, mut world, commands) = wave();
        all_answer(&mut world, SOUND);
        let (order, last) = runs(&mut gate, &mut world, commands, |_| behind);
        let read = if behind == SOUND { DONE } else { UNREAD };
        assert_eq!((&order[..], last), (&[1, 5, 2][..], read));
        for id in 10..10 + rollbacks {
            goes_back(&mut gate, &mut world, id, |_| SOUND);
        }
        let next = vec![start(A, listed(3, FIX))];
        let (order, last) = runs(&mut gate, &mut world, next, |_| LOST);
        assert_eq!((&order[..], last), (reached, wanted), "{rollbacks} back");
    }
}

#[test]
fn done_says_hits_unread_until_the_release_is_read() {
    for (behind, wanted) in [(SOUND, DONE), (LOST, HALTED)] {
        let (mut gate, mut world, commands) = wave();
        all_answer(&mut world, SOUND);
        let (_, last) = runs(&mut gate, &mut world, commands, |_| QUIET);
        assert_eq!(last, UNREAD);
        assert_eq!(of(&step(&mut gate, &mut world, Vec::new())), UNREAD);
        answers(&mut world, 2, behind);
        assert_eq!(of(&step(&mut gate, &mut world, Vec::new())), wanted);
    }
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    runs(&mut gate, &mut world, commands, |_| QUIET);
    let second = vec![start(B, release(1, NEW))];
    let (order, last) = runs(&mut gate, &mut world, second, |_| QUIET);
    assert_eq!((&order[..], last), (&[3, 4][..], UNREAD));
    answers(&mut world, 4, LOST);
    let behind = step(&mut gate, &mut world, Vec::new());
    assert_eq!(of(&behind), UNREAD, "behind the last color");
}

fn over_the_log(gate: &Gate, world: &World) -> Gate {
    let mut next = Gate::new(bounds());
    next.rebuild(gate.logged(), [], None, world.now_us).unwrap();
    next
}

#[test]
fn of_two_restarts_that_can_be_read_in_one_tick_the_first_admitted_is_read() {
    for (first, second, halt) in [(SOUND, LOST, None), (LOST, SOUND, Some(Reason::HitsLost))] {
        let (mut gate, mut world, mut commands) = wave();
        all_answer(&mut world, SOUND);
        for _ in 0..2 {
            let restart = step(&mut gate, &mut world, std::mem::take(&mut commands)).admitted[0];
            lands(&gate, &mut world, &restart, QUIET);
        }
        step(&mut gate, &mut world, Vec::new());
        answers(&mut world, 1, first);
        answers(&mut world, 5, second);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt);
    }
}

#[test]
fn the_counts_and_the_reading_go_with_the_record() {
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    let canary = step(&mut gate, &mut world, commands).admitted[0];
    let mut gate = successor(&gate, &world);
    let renewed = vec![renewal(A, release(1, NEW), 1)];
    step(&mut gate, &mut world, renewed);
    lands(&gate, &mut world, &canary, LOST);
    let (order, last) = runs(&mut gate, &mut world, Vec::new(), |_| LOST);
    assert_eq!((order, last), (vec![], HALTED));

    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    restarted(&mut gate, &mut world, commands, 1);
    let standing = gate.unreleased().next().copied().unwrap();
    let mut gate = successor(&gate, &world);
    starts_again(&mut world, 1, Some(crate::failover::report::Ended::Rerun));
    let renewed = vec![renewal(A, release(1, NEW), 1)];
    step(&mut gate, &mut world, renewed);
    lands(&gate, &mut world, &standing, LOST);
    let (order, last) = runs(&mut gate, &mut world, Vec::new(), |_| LOST);
    assert_eq!((order, last), (vec![2], DONE));
}

#[test]
fn a_gate_over_a_log_reads_no_release_toward_a_target_that_the_log_names() {
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    restarted(&mut gate, &mut world, commands, 1);
    let standing = gate.unreleased().next().copied().unwrap();
    assert_eq!(gate.logged(), [standing]);
    let mut gate = over_the_log(&gate, &world);
    step(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    lands(&gate, &mut world, &standing, LOST);
    let mut gate = successor(&gate, &world);
    let renewed = vec![renewal(A, release(1, NEW), 1)];
    let (order, last) = runs(&mut gate, &mut world, renewed, |_| LOST);
    assert_eq!((&order[..], last), (&[1, 2][..], UNREAD));
    all_answer(&mut world, SOUND);
    let other = vec![start(A, release(3, OLD))];
    let (order, last) = runs(&mut gate, &mut world, other, |_| LOST);
    assert_eq!((&order[..], last), (&[1][..], HALTED));
}

#[test]
fn a_gate_opened_behind_hits_lost_over_the_controller_s_log_reads_nothing_of_the_release() {
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    let canary = step(&mut gate, &mut world, commands).admitted[0];
    lands(&gate, &mut world, &canary, LOST);
    assert_eq!(of(&step(&mut gate, &mut world, Vec::new())), HALTED);
    assert_eq!(gate.logged(), [], "the canary is verified");
    let mut gate = Gate::new(bounds());
    gate.presume(Order::of(RUN_S, 0));
    gate.rebuild([canary], [], None, world.now_us).unwrap();
    step(&mut gate, &mut world, Vec::new());
    let resumed = step(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    let again = vec![start(A, release(1, NEW))];
    let (order, last) = runs(&mut gate, &mut world, again, |_| LOST);
    assert_eq!((&order[..], last), (&[5, 2][..], UNREAD));
}

#[test]
fn a_release_toward_a_target_that_an_owner_was_restarted_toward_reads_one_that_was_not() {
    for handed in [false, true] {
        let (mut gate, mut world, commands) = wave();
        all_answer(&mut world, QUIET);
        for commands in [commands, Vec::new()] {
            let restart = step(&mut gate, &mut world, commands).admitted[0];
            lands(&gate, &mut world, &restart, LOST);
        }
        answers(&mut world, 2, SOUND);
        world.inputs.operator = true;
        step(&mut gate, &mut world, Vec::new());
        world.inputs.operator = false;
        assert_eq!(gate.unreleased().count(), 0);
        if handed {
            gate = successor(&gate, &world);
        }
        let batch = vec![start(A, release(2, NEW))];
        let (order, last) = runs(&mut gate, &mut world, batch, |_| LOST);
        assert_eq!(
            (&order[..], last),
            (&[1, 5, 2][..], HALTED),
            "handed {handed}"
        );
    }
}

#[test]
fn a_retry_is_read_against_the_counts_that_its_parent_was_admitted_over() {
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    let first = step(&mut gate, &mut world, commands).admitted[0];
    resumed_in_place(&mut world, &first, first.id);
    step(&mut gate, &mut world, Vec::new());
    answers(&mut world, 1, gets(900, 9_100));
    world.later(100);
    let retry = step(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, first.shard));
    lands(&gate, &mut world, &retry, LOST);
    let read = step(&mut gate, &mut world, Vec::new());
    assert_eq!(of(&read), HALTED);
}

#[test]
fn a_tick_refused_at_the_bound_of_the_kept_baselines_takes_the_reading_and_halts() {
    let (mut gate, mut world, extra) = super::complete::crowded();
    let canary = gate.unreleased().next().copied().unwrap();
    world.later(20);
    lands(&gate, &mut world, &canary, QUIET);
    step(&mut gate, &mut world, Vec::new());
    world.omitted = extra;
    let held = step(&mut gate, &mut world, Vec::new());
    assert_eq!(of(&held), (State::Held, Some(Reason::Inventory)));
    answers(&mut world, 1, LOST);
    assert_eq!(of(&step(&mut gate, &mut world, Vec::new())), HALTED);
}

#[test]
fn a_shard_restarted_toward_the_target_is_passed_over_at_the_host_that_took_it() {
    let (mut gate, mut world, commands) = wave();
    all_answer(&mut world, SOUND);
    let (_, last) = runs(&mut gate, &mut world, commands, |_| QUIET);
    assert_eq!(last, UNREAD);
    let command = handoff(&world, 1, 7);
    let moved = step(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 1)]);
    world.complete(&moved.admitted[0]);
    answers(&mut world, 1, LOST);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.standby = Some(host(1));
    assert_eq!(record.owner, host(3));
    step(&mut gate, &mut world, Vec::new());
    let second = vec![start(B, release(1, NEW))];
    let (order, last) = runs(&mut gate, &mut world, second, |_| LOST);
    assert_eq!((&order[..], last), (&[1, 3][..], HALTED));
}
