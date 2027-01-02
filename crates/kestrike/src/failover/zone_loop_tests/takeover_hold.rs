//! A takeover's fence under the operator hold of the directory.
//!
//! HOLDS of `zone_loop::plan` withholds `RecordAttach`, `Attach` and each reservation that needs a new attach. The
//! fence of a takeover (the owner's end, the detach of its instance, its mark and the gone mark) asks no hold, and
//! neither does the naming of a standby whose pair is enrolled. Each case plays one takeover from the standby's
//! enrollment to the old owner's return, in a zone of the owner and the standby alone: the old owner is then the
//! one host a new standby can be, and one silent host of two is no zone host hold.
//!
//! A round is one survey, its actuation and the hosts' acts behind it (`Cell::after_actuate`). The rounds of a
//! fence count from the first round whose survey holds the standby's nomination.

use std::cell::RefCell;

use crate::failover::evidence::Pair;
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::records::{EventKind, Host};
use crate::failover::restart::tests::Stored;
use crate::failover::retire::Target;
use crate::failover::standbys::{Need, Population};
use crate::failover::takeover::Check;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::{Plan, Step};
use crate::failover::zone_loop::sources::AttachReply;
use crate::failover::zone_loop::status::{EnrollPhase, ShardState};

use super::actuate::{Cell, census_of, reconciler_client, shard, take_over};
use super::config::bounds;
use super::directory::instance;
use super::observe::ZONE;
use super::successor::hold_zone;
use super::survey::state_of;
use super::takeover_detach::{Table, local_of, take_over as succeed};
use super::takeover_fence::{FRESH_US, advanced_end, marked, nominated_tick, requested};
use super::world::Event;

const TICKS: usize = 400;

/// Where the case lays the operator hold on the directory that the next survey reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Laid {
    Never,
    /// Behind the standby's pair and ahead of its naming.
    Enrolled,
    /// Behind the naming and ahead of the owner's silence.
    Named,
    /// Behind the owner's end and ahead of the detach.
    Ended,
    /// Behind the detach and ahead of the mark.
    Detached,
    /// Behind the mark and ahead of the takeover and the gone mark.
    Marked,
}

/// The step of the fence behind which a new service takes the loop's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Anew {
    Never,
    Ended,
    Marked,
}

/// The round in which each step of the fence advanced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rounds {
    end: usize,
    detach: usize,
    mark: usize,
    gone: usize,
}

/// `detach_settle_us` in rounds.
fn settle(cell: &Cell) -> usize {
    let config = cell.bounds.config();
    (config.detach_settle_us / config.tick_us) as usize
}

/// The rounds of a new loop's warm-up, which plans no step: the longer of two report periods and
/// `attach_settle_us` behind its first survey.
fn warm_up(cell: &Cell) -> usize {
    let config = cell.bounds.config();
    let settled = (2 * config.report_period_us).max(config.attach_settle_us);
    (settled / config.tick_us) as usize
}

/// The rounds that the fence's steps take in a loop that runs from the enrollment on, by RELEASE-SETTLED of
/// `zone_loop::reclaim`; HOLDS names none of these steps, so the hold moves none. The end goes out in the round
/// that reads the nomination, and the detach in the next, which reads the ended entry. The detach request returns
/// at the survey behind it. The release keeps its first clean listing a settle time behind that return, that
/// listing takes the next survey's time, and the mark follows a settle time behind that time. The round behind the
/// mark reads the takeover, and the new owner drops the ended pair at its end. The next round keeps the gone mark's
/// first listing, which takes the time of the round behind it, and the gone mark follows a settle time behind that.
fn fence(settle: usize) -> Rounds {
    let detach = 1;
    let mark = detach + 2 + 2 * settle;
    Rounds {
        end: 0,
        detach,
        mark,
        gone: mark + 3 + settle,
    }
}

struct History {
    cell: Cell,
    /// The owner that the takeover deposes.
    owner: Host,
    /// The outcomes of each round of the standby's enrollment.
    enrolling: Vec<Vec<Outcome>>,
    /// Whether the plan of the round that named the standby read the operator hold.
    named_held: bool,
    rounds: Rounds,
}

/// A zone of two hosts whose volume hangs on shard 1's owner alone.
fn alone() -> (Cell, Host) {
    let mut cell = Cell::with(2, 1, true, bounds());
    cell.fixture.waiting = true;
    let owner = cell.shard(1).owner;
    (cell, owner)
}

fn latest(cell: &Cell, host: Host) -> Option<EventKind> {
    let held = cell.volume(1);
    held.latest_entry(host).map(|(_, entry)| entry.kind)
}

/// Behind the takeover the old owner's entry reads ended or gone, and no plan names the old owner standby.
fn outside(cell: &Cell, plan: &Plan, owner: Host, round: usize) {
    let entry = latest(cell, owner);
    let closed = matches!(entry, Some(EventKind::Ended | EventKind::Gone));
    assert!(closed, "round {round}: {entry:?}");
    let names = |step: &Step| matches!(*step, Step::Designate { host, .. } if host == owner);
    let steps = &plan.steps;
    assert!(!steps.iter().any(names), "round {round}: {steps:?}");
}

/// The rounds in which the loop enrolls the standby by its own steps, up to the round that names it. Returns each
/// round's outcomes and whether the naming round's plan read the operator hold.
fn enroll(cell: &mut Cell, laid: Laid) -> (Vec<Vec<Outcome>>, bool) {
    let owner = cell.shard(1).owner;
    let mut seen = Vec::new();
    for _ in 0..TICKS {
        let held = cell.volume(1);
        let paired = held
            .live_hosts()
            .any(|host| host != owner && held.enrolled(host).is_some());
        if laid == Laid::Enrolled && paired {
            hold_zone(cell, true);
        }
        let (survey, outcomes) = cell.tick();
        seen.push(outcomes);
        if cell.shard(1).standby.is_some() {
            return (seen, survey.plan().holds.operator);
        }
    }
    panic!("no standby within {TICKS} rounds");
}

/// One takeover. The loop enrolls the standby, the owner falls silent, the standby nominates and the loop fences
/// the owner. `succeeds` is asked once ahead of the fence and once behind each of its rounds whether the standby
/// has taken over. The rounds then go on to the gone mark, and the old owner's reports come back behind it.
fn history(laid: Laid, anew: Anew, mut succeeds: impl FnMut(&Cell, Host) -> bool) -> History {
    let (mut cell, owner) = alone();
    let (enrolling, named_held) = enroll(&mut cell, laid);
    let standby = cell.shard(1).standby.unwrap();
    assert!(
        !succeeds(&cell, owner),
        "a takeover ahead of the owner's fence"
    );
    if laid == Laid::Named {
        hold_zone(&mut cell, true);
    }
    cell.silent.push(owner.get());
    let (mut end, mut detach, mut mark) = (None, None, None);
    for at in 0..TICKS {
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        if end.is_none() && outcomes.iter().any(advanced_end(owner)) {
            end = Some(at);
            if laid == Laid::Ended {
                hold_zone(&mut cell, true);
            }
            if anew == Anew::Ended {
                cell.restart();
            }
        }
        if detach.is_none() && outcomes.iter().any(requested(owner)) {
            detach = Some(at);
            if laid == Laid::Detached {
                hold_zone(&mut cell, true);
            }
        }
        if mark.is_none() && marked(&cell.volume(1), owner) {
            mark = Some(at);
            if laid == Laid::Marked {
                hold_zone(&mut cell, true);
            }
            if anew == Anew::Marked {
                cell.restart();
            }
        }
        if succeeds(&cell, owner) {
            break;
        }
    }
    let mark = mark.expect("the owner's mark");
    let record = cell.shard(1);
    assert_eq!((record.owner, record.standby), (standby, None));
    let mut gone = None;
    for at in mark + 1..mark + 1 + TICKS {
        let (survey, _) = cell.tick();
        outside(&cell, survey.plan(), owner, at);
        if latest(&cell, owner) == Some(EventKind::Gone) {
            gone = Some(at);
            break;
        }
    }
    cell.silent.retain(|&number| number != owner.get());
    let rounds = Rounds {
        end: end.expect("the owner's end"),
        detach: detach.expect("the detach of the owner's instance"),
        mark,
        gone: gone.expect("the gone mark"),
    };
    History {
        cell,
        owner,
        enrolling,
        named_held,
        rounds,
    }
}

/// The standby's takeover write behind the owner's mark, as the fence's own cases make it.
fn behind_the_mark(cell: &Cell, owner: Host) -> bool {
    let taken = marked(&cell.volume(1), owner);
    if taken {
        take_over(cell, 1);
    }
    taken
}

/// Another writer's census reservation of `host` at the record's target.
fn reserve(cell: &Cell, host: Host) {
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let report = crate::failover::standbys::tests::roomy(host);
    let population = Population { cap: 8 };
    let zone = bounds();
    let target = crate::storage::store_tests::target_now(cell.store(), shard(1));
    let slot = other.reserve(
        &gate,
        &population,
        zone.bounds(),
        ZONE,
        shard(1),
        target,
        &report,
        |_| None,
        |_, _, _| false,
    );
    assert_eq!(slot.unwrap().host(), host);
}

/// The attach and detach calls in the provider double's log from `from` on that name `host`'s instance.
fn calls(cell: &Cell, from: usize, host: Host) -> Vec<Event> {
    let events = cell.fixture.world.events();
    let own = |event: &&Event| matches!(**event, Event::Attach(_, at) | Event::Detach(_, at) if at == instance(host.get()));
    events[from..].iter().filter(own).copied().collect()
}

/// One round's outcomes as `(round, step, verdict)`.
fn lines(round: usize, outcomes: &[Outcome]) -> Vec<(usize, Step, Verdict)> {
    let line = |outcome: &Outcome| (round, outcome.step, outcome.verdict);
    outcomes.iter().map(line).collect()
}

/// The four enrollment steps of shard 1 for `host` at the record's target.
fn enrollment(cell: &Cell, host: Host) -> [Step; 4] {
    let (shard, target) = (shard(1), Target::of(&cell.shard(1)));
    [
        Step::Reserve {
            shard,
            host,
            target,
        },
        Step::RecordAttach {
            shard,
            host,
            target,
        },
        Step::Attach {
            shard,
            host,
            target,
        },
        Step::Designate {
            shard,
            host,
            target,
        },
    ]
}

/// `rounds` rounds under the hold from the old owner's first report behind the gone mark. The plan judges the old
/// owner the one candidate and the hold stops its start: no step reserves it, records an entry for it, asks an
/// attach of it or names it, and the census holds no slot.
fn unreserved(cell: &mut Cell, owner: Host, rounds: usize) {
    let (need, phase, host) = (Need::Standby, EnrollPhase::Unreserved, owner);
    for round in 0..rounds {
        let (survey, outcomes) = cell.tick();
        let plan = survey.plan();
        assert!(plan.holds.operator, "round {round}");
        assert_eq!(
            state_of(plan, 1),
            (ShardState::Enrolling { need, phase, host }, None),
            "round {round}"
        );
        assert_eq!(plan.steps, [], "round {round}");
        assert_eq!(outcomes, [], "round {round}");
        outside(cell, plan, owner, round);
    }
    let slot = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
    assert!(slot.is_none(), "a reservation under the hold: {slot:?}");
}

/// The end of a takeover under the hold. For twenty settle times the old owner stays unreserved. Another writer's
/// reservation then gives it the census slot, and for two settle times more the hold withholds the slot's attach
/// record and attach request. From its return on the old owner's entry stays gone, the record names no standby, and
/// the provider double's log holds no call for its instance.
fn kept_out(cell: &mut Cell, owner: Host) {
    let settle = settle(cell);
    let from = cell.fixture.world.events().len();
    unreserved(cell, owner, 20 * settle);
    reserve(cell, owner);
    let (need, phase, host) = (Need::Standby, EnrollPhase::Reserved, owner);
    for round in 0..2 * settle {
        let (survey, outcomes) = cell.tick();
        let plan = survey.plan();
        assert!(plan.holds.operator, "round {round}");
        assert_eq!(
            state_of(plan, 1),
            (ShardState::Enrolling { need, phase, host }, None),
            "round {round}"
        );
        assert_eq!(plan.steps, [], "round {round}");
        assert_eq!(outcomes, [], "round {round}");
        outside(cell, plan, owner, round);
    }
    assert_eq!(latest(cell, owner), Some(EventKind::Gone));
    assert_eq!(cell.shard(1).standby, None);
    assert_eq!(calls(cell, from, owner), []);
    cell.clean();
}

/// The whole road under the hold. The hold is laid behind the standby's naming and ahead of the owner's silence,
/// and the end, the detach, the mark and the gone mark go out in the rounds of the twin with no hold, which are the
/// rounds RELEASE-SETTLED gives. The old owner's reports then hold no serving machine, and it gets no place.
#[test]
fn a_takeover_under_the_operator_hold_fences_in_the_twin_s_rounds_and_keeps_the_old_owner_out() {
    let twin = history(Laid::Never, Anew::Never, behind_the_mark);
    let mut held = history(Laid::Named, Anew::Never, behind_the_mark);
    assert_eq!(held.rounds, fence(settle(&held.cell)));
    assert_eq!(held.rounds, twin.rounds);
    assert_eq!(held.enrolling, twin.enrolling);
    let owner = held.owner;
    kept_out(&mut held.cell, owner);
}

/// The twin with no hold: the old owner is reserved in the first round that reads its report, which is the first
/// behind the gone mark. Its attach record waits `Settling` while a detach may still reach its instance: the survey
/// behind the gone mark reads the closed entry, the next one dates it, and the record follows `tick_us` and a
/// settle time behind that date, a settle time and three rounds behind the gone mark. The attach request and the
/// naming take the two rounds behind it. A loop that waits a round longer or shorter fails the comparison.
#[test]
fn the_twin_under_no_hold_records_the_old_owner_a_settle_time_and_three_rounds_behind_the_gone_mark()
 {
    let mut twin = history(Laid::Never, Anew::Never, behind_the_mark);
    let (settle, owner) = (settle(&twin.cell), twin.owner);
    assert_eq!(twin.rounds, fence(settle));
    let cell = &mut twin.cell;
    let [reserve, record, attach, designate] = enrollment(cell, owner);
    let from = cell.fixture.world.events().len();
    let (mut seen, mut replies) = (Vec::new(), Vec::new());
    for round in 1..=settle + 8 {
        let (survey, outcomes) = cell.tick();
        assert!(!survey.plan().holds.operator, "round {round}");
        seen.extend(lines(round, &outcomes));
        replies.extend(outcomes.iter().filter_map(|outcome| outcome.reply));
    }
    let settling = Verdict::Wait(Reason::Settling);
    let mut expected = vec![(1, reserve, Verdict::Advance)];
    expected.extend((2..settle + 3).map(|round| (round, record, settling)));
    expected.extend([
        (settle + 3, record, Verdict::Advance),
        (settle + 4, attach, Verdict::Advance),
        (settle + 5, designate, Verdict::Advance),
    ]);
    assert_eq!(seen, expected);
    assert_eq!(replies, [AttachReply::Accepted]);
    let call = Event::Attach(cell.shard(1).active, instance(owner.get()));
    assert_eq!(calls(cell, from, owner), [call]);
    assert_eq!(cell.shard(1).standby, Some(owner));
    assert_eq!(latest(cell, owner), Some(EventKind::Attach));
    cell.clean();
}

/// The hold laid between two steps moves no round of the enrollment's naming or of the fence, and the history ends
/// as the whole road under the hold does.
fn laid_between(laid: Laid) -> History {
    let twin = history(Laid::Never, Anew::Never, behind_the_mark);
    let mut held = history(laid, Anew::Never, behind_the_mark);
    assert_eq!(held.rounds, fence(settle(&held.cell)), "{laid:?}");
    assert_eq!(held.rounds, twin.rounds, "{laid:?}");
    assert_eq!(held.enrolling, twin.enrolling, "{laid:?}");
    let owner = held.owner;
    kept_out(&mut held.cell, owner);
    held
}

#[test]
fn the_hold_laid_behind_the_standby_s_pair_leaves_its_naming_and_the_fence_their_rounds() {
    let held = laid_between(Laid::Enrolled);
    assert!(held.named_held, "the naming round's plan read no hold");
}

#[test]
fn the_hold_laid_behind_the_owner_s_end_leaves_the_detach_the_mark_and_the_gone_mark_their_rounds()
{
    laid_between(Laid::Ended);
}

#[test]
fn the_hold_laid_behind_the_detach_leaves_the_mark_and_the_gone_mark_their_rounds() {
    laid_between(Laid::Detached);
}

#[test]
fn the_hold_laid_behind_the_mark_leaves_the_takeover_and_the_gone_mark_their_rounds() {
    laid_between(Laid::Marked);
}

/// The hold lifted behind the takeover leaves nothing behind. Under it the old owner stays unreserved while the
/// wait of its attach record runs out, a settle time and three rounds behind the gone mark. The first round that
/// reads the directory with no hold reserves it, and the attach record, the attach request and the naming take the
/// three rounds behind that one.
#[test]
fn the_hold_lifted_behind_the_takeover_reserves_the_old_owner_in_the_next_round() {
    let mut held = history(Laid::Named, Anew::Never, behind_the_mark);
    let (settle, owner) = (settle(&held.cell), held.owner);
    assert_eq!(held.rounds, fence(settle));
    let cell = &mut held.cell;
    let from = cell.fixture.world.events().len();
    unreserved(cell, owner, settle + 5);
    hold_zone(cell, false);
    let mut seen = Vec::new();
    for round in 1..=6 {
        let (survey, outcomes) = cell.tick();
        assert!(!survey.plan().holds.operator, "round {round}");
        seen.extend(lines(round, &outcomes));
    }
    let steps = enrollment(cell, owner).into_iter().enumerate();
    let expected: Vec<(usize, Step, Verdict)> = steps
        .map(|(at, step)| (at + 1, step, Verdict::Advance))
        .collect();
    assert_eq!(seen, expected);
    let call = Event::Attach(cell.shard(1).active, instance(owner.get()));
    assert_eq!(calls(cell, from, owner), [call]);
    assert_eq!(cell.shard(1).standby, Some(owner));
    cell.clean();
}

/// The named standby's takeover as `Takeover::run` makes it over the cell's store and listing, with the owner the
/// holder of the volume's reservation table. Step 1 refuses `Unfenced`, with no write, until the loop's mark stands.
struct Successor {
    seat: Option<(RefCell<Table>, Stored, Pair)>,
    refused: Vec<Check>,
}

impl Successor {
    fn asked(&mut self, cell: &Cell, owner: Host) -> bool {
        let record = cell.shard(1);
        let standby = record.standby.expect("a named standby");
        let seat = self.seat.get_or_insert_with(|| {
            let held = cell.volume(1);
            let own = held.enrolled(standby).expect("the standby's pair");
            let registrant = crate::failover::fresh::tests::registrant;
            let holder = held.enrolled(owner).expect("the owner's pair");
            let entries = vec![registrant(holder, 1, true), registrant(own, 2, false)];
            let table = RefCell::new(Table { entries, rtype: 2 });
            (table, local_of(standby, record.active, own), own)
        });
        match succeed(cell, &seat.0, (standby, seat.2), &seat.1) {
            Ok(_) => true,
            Err(refused) => {
                self.refused.push(refused.check);
                false
            }
        }
    }
}

/// The standby comes by the loop itself, and the case writes into no record. The volume hangs on the owner alone;
/// behind the loop's warm-up its reservation, its attach record and its attach request take one round each, and it
/// names the standby in the round that reads the pair of the standby's own enrollment. Then the hold, the silence
/// and the fence: the standby's takeover is refused `Unfenced` at each ask ahead of the mark's round and lands
/// behind it, the new owner drops the ended pair, and the gone mark follows as on the whole road. In every round
/// behind the takeover the old owner's entry reads ended or gone and no plan names it standby, and it stays
/// unreserved for twenty settle times behind its return.
#[test]
fn a_standby_the_loop_enrolled_takes_over_by_the_takeover_s_own_step_under_the_hold() {
    let mut successor = Successor {
        seat: None,
        refused: Vec::new(),
    };
    let asked = |cell: &Cell, owner: Host| successor.asked(cell, owner);
    let mut held = history(Laid::Named, Anew::Never, asked);
    let (settle, warm) = (settle(&held.cell), warm_up(&held.cell));
    let (owner, standby) = (held.owner, held.cell.shard(1).owner);
    let step = |outcomes: &Vec<Outcome>| match outcomes[..] {
        [outcome] if outcome.verdict == Verdict::Advance => Some(outcome.step),
        _ => None,
    };
    let steps: Vec<Option<Step>> = held.enrolling.iter().map(step).collect();
    assert_eq!(steps[..warm], vec![None; warm], "{:?}", held.enrolling);
    let hosts = match steps[warm..] {
        [
            Some(Step::Reserve { host: reserved, .. }),
            Some(Step::RecordAttach { host: recorded, .. }),
            Some(Step::Attach { host: attached, .. }),
            Some(Step::Designate { host: named, .. }),
        ] => Some([reserved, recorded, attached, named]),
        _ => None,
    };
    assert_eq!(hosts, Some([standby; 4]), "{:?}", held.enrolling);
    let fence = fence(settle);
    assert_eq!(held.rounds, fence);
    assert_eq!(successor.refused, vec![Check::Unfenced; 1 + fence.mark]);
    let from = held.cell.fixture.world.events().len();
    unreserved(&mut held.cell, owner, 20 * settle);
    assert_eq!(calls(&held.cell, from, owner), []);
    assert_eq!(latest(&held.cell, owner), Some(EventKind::Gone));
    held.cell.clean();
}

/// A service that starts anew behind the owner's end reads the hold in its first directory. Its first survey is the
/// round behind the end, its warm-up plans no step, and the detach goes out in the first round behind the warm-up;
/// the mark and the gone mark keep their distances from it.
#[test]
fn a_service_that_starts_anew_behind_the_owner_s_end_finishes_the_takeover_under_the_hold() {
    let mut held = history(Laid::Named, Anew::Ended, behind_the_mark);
    let (settle, warm) = (settle(&held.cell), warm_up(&held.cell));
    let detach = 1 + warm;
    let mark = detach + 2 + 2 * settle;
    let gone = mark + 3 + settle;
    let expected = Rounds {
        end: 0,
        detach,
        mark,
        gone,
    };
    assert_eq!(held.rounds, expected);
    let owner = held.owner;
    kept_out(&mut held.cell, owner);
}

/// A service that starts anew behind the owner's mark reads the hold in its first directory. It holds no request
/// time for the ended entry, so by RELEASE-SETTLED `tick_us` behind its first survey serves as the return: the
/// release keeps its first listing a settle time behind that, the listing takes the next survey's time, and the
/// gone mark follows a settle time behind that time.
#[test]
fn a_service_that_starts_anew_behind_the_owner_s_mark_finishes_the_takeover_under_the_hold() {
    let mut held = history(Laid::Named, Anew::Marked, behind_the_mark);
    let settle = settle(&held.cell);
    let fence = fence(settle);
    let gone = fence.mark + 3 + 2 * settle;
    assert_eq!(held.rounds, Rounds { gone, ..fence });
    let owner = held.owner;
    kept_out(&mut held.cell, owner);
}

/// A named standby whose instance leaves the volume's listing gets its attach request again under no hold, spaced
/// `attach_settle_us` behind the request of its enrollment (ATTACH-SETTLE), which went out two rounds ahead of the
/// first nominated round; the owner's end follows the round that lists the standby again. Under the hold the
/// request is withheld as every `Attach` is: for a settle time the shard reads `Recorded`, the owner's entry stays
/// live and no step goes out. The first round behind the hold's lift sends the request, and the end follows it.
#[test]
fn a_named_standby_that_leaves_the_listing_under_the_hold_is_attached_again_only_behind_its_lift() {
    for held in [false, true] {
        let (mut cell, owner) = alone();
        enroll(&mut cell, Laid::Never);
        let standby = cell.shard(1).standby.unwrap();
        let config = cell.bounds.config();
        let spaced = (config.attach_settle_us / config.tick_us) as usize;
        let attach = enrollment(&cell, standby)[2];
        let (shard, host, fenced) = (shard(1), owner, true);
        let end = Step::End {
            shard,
            host,
            fenced,
        };
        if held {
            hold_zone(&mut cell, true);
        }
        cell.silent.push(owner.get());
        let own = instance(standby.get()).as_str().to_owned();
        let listed = |cell: &Cell| cell.listed(1).contains(&own);
        super::takeover_fence::attachments(&mut cell).retain(|id| *id != own);
        let (need, phase, host) = (Need::Standby, EnrollPhase::Recorded, standby);
        for round in 0..usize::from(held) * settle(&cell) {
            let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            let plan = survey.plan();
            assert!(plan.holds.operator, "round {round}");
            assert_eq!(
                state_of(plan, 1),
                (ShardState::Enrolling { need, phase, host }, None),
                "round {round}"
            );
            assert_eq!(plan.steps, [], "round {round}");
            assert_eq!(outcomes, [], "round {round}");
            assert!(!listed(&cell), "round {round}");
            assert_eq!(latest(&cell, owner), Some(EventKind::Attach));
        }
        let again = match held {
            true => {
                hold_zone(&mut cell, false);
                0
            }
            false => spaced - 2,
        };
        let mut seen = Vec::new();
        for round in 0..=again + 1 {
            let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            seen.extend(lines(round, &outcomes));
        }
        let settling = Verdict::Wait(Reason::Settling);
        let mut expected: Vec<_> = (0..again).map(|round| (round, attach, settling)).collect();
        expected.extend([
            (again, attach, Verdict::Advance),
            (again + 1, end, Verdict::Advance),
        ]);
        assert_eq!(seen, expected, "held {held}");
        assert!(listed(&cell), "held {held}");
        assert_eq!(latest(&cell, owner), Some(EventKind::Ended), "held {held}");
        cell.clean();
    }
}
