//! The create step and CALL-ROTATION's kept call spend the tick's budgets on steps that send, and the create step
//! counts the provider's answers for its backoff (CREATE-AFTER-ISSUE in `zone_loop::replace`).

use crate::failover::attachments::InstanceId;
use crate::failover::loss::{CreateError, Phase, Provider, Receipt, Request, SettleError};
use crate::failover::reconcile::{ReconcileError, StandbyGate};
use crate::failover::records::{Layout, LayoutRefusal, VolumeId, VolumeState, prefix_floor};
use crate::failover::zone_loop::actuate::{Reason, Verdict, backoff_us, records};
use crate::failover::zone_loop::evidence::loss_run;
use crate::failover::zone_loop::plan::{Survey, complete_loss, unissuable};
use crate::failover::zone_loop::replace::Replaced;
use crate::net::ownership::ShardGeneration;
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;

use super::actuate::{Cell, reconciler_client, shard};
use super::config::config_of;
use super::directory::instance;
use super::observe::{S, error, in_use};
use super::replace::{
    fail_next_write_to, issued_at, lost_zone, next_settling_read, open_with, peer, receipt,
    record_of,
};
use super::turns::{recorded_third, replace_of, sent, two_attaches_requesting};
use super::world::UNITS;

/// Sets the tick's call budget of the cell and of its loop to one.
fn one_call_a_tick(cell: &mut Cell) {
    let bounds = cell.bounds.clone().with_calls(1);
    cell.zone.bounds = bounds.clone();
    cell.bounds = bounds;
}

/// Makes a write to `key` commit with its reply lost: the next one, or the one after it where `second` holds.
fn lose_a_reply(cell: &Cell, key: Key, second: bool) {
    let (hook, store) = (cell.hook.clone(), cell.store().clone());
    let lose: Box<dyn FnOnce()> = Box::new(move || store.schedule(Arm::Timeout { commit: true }));
    if !second {
        *hook.borrow_mut() = Some((key, lose));
        return;
    }
    let install = move || *hook.borrow_mut() = Some((key, lose));
    *cell.after.borrow_mut() = Some((key, Box::new(install)));
}

/// The first `wanted` creates of at most `ticks` ticks, each with the cell's clock after its tick, its reply and its
/// verdict. `before` runs ahead of each tick.
fn create_times(
    cell: &mut Cell,
    ticks: usize,
    wanted: usize,
    mut before: impl FnMut(&mut Cell),
) -> Vec<(u64, Result<(), CreateError>, Verdict)> {
    let mut sent = Vec::new();
    for _ in 0..ticks {
        before(cell);
        let (_, outcomes) = cell.tick();
        for outcome in outcomes {
            if let Some(Replaced::Created(result)) = outcome.replaced {
                sent.push((cell.now_us, result, outcome.verdict));
            }
        }
        if sent.len() == wanted {
            break;
        }
    }
    sent
}

/// `second` is attempt 2's open receipt at `raised_us`, after attempt 1's failure counts toward the backoff.
/// `ZoneLoop::create` passes `failures.saturating_sub(1)` to `backoff_us`. Counts 0 and 1 give attempt 2 the same
/// wait; attempt 3's longer wait distinguishes count 2 from count 1.
fn second_failure_doubles_the_wait(cell: &mut Cell, raised_us: u64, second: &Receipt) {
    let tick_us = 10 * S;
    let provider = &mut cell.fixture.world.provider;
    provider.volume_units = None;
    provider.failed.push(second.token());
    let sent = create_times(cell, 80, 2, |_| {});
    assert_eq!(sent.len(), 2, "{sent:?}");
    let failed = (Err(CreateError::Failed), Verdict::Wait(Reason::Settling));
    assert_eq!((sent[0].1, sent[0].2), failed);
    let config = cell.bounds.config();
    let (base, max) = (config.create_backoff_us, config.create_backoff_max_us);
    assert!(backoff_us(base, max, 1) >= backoff_us(base, max, 0) + tick_us);
    let gaps = [sent[0].0 - raised_us, sent[1].0 - sent[0].0];
    for (gap, failures) in gaps.into_iter().zip(0u32..) {
        let wait = backoff_us(base, max, failures);
        assert!(
            (wait..wait + tick_us).contains(&gap),
            "{failures}: {gap}, {sent:?}"
        );
    }
}

/// CREATE-AFTER-ISSUE at `writes_per_tick = 1` and `replacements_inflight_max = 1`: on the first survey that admits
/// both losses, the provider refuses shard 1's open receipt, whose step raises the refusal with no write spent and
/// takes no unit, so shard 2's create takes the tick's one write and the zone's one unit. The loop keeps the refusal
/// for shard 1's request and attempt, and shard 1's receipt stays open.
#[test]
fn an_open_receipt_the_provider_refuses_alarms_with_no_write_and_leaves_the_write_to_the_next_create()
 {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 1;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2)];
    let held = cell.bounds.config().replacement;
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    assert_eq!(wide.check_created(), Ok(()));
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    let refused = open_with(&mut cell, &before[0], wide, true);
    let admitted = open_with(&mut cell, &before[1], held, true);
    for record in &before {
        cell.fixture.world.volume(record.active, error());
    }
    let needed = loss_run(cell.bounds.config().loss_ticks);
    let admits = |survey: &Survey, number: u32| {
        let view = survey.observation().zone.as_ref().unwrap();
        records(view, shard(number)).is_some_and(|held| complete_loss(&held.judgement, needed))
    };
    let mut first = None;
    for _ in 0..40 {
        let survey = cell.survey();
        let both = [admits(&survey, 1), admits(&survey, 2)];
        assert_eq!(both[0], both[1], "one survey admits both losses");
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        if both[0] {
            first = Some(outcomes);
            break;
        }
    }
    let outcomes = first.expect("a survey admits both losses");
    let clause = LayoutRefusal::TooWide {
        units: wide.units,
        max: held.units,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    assert_eq!(
        replace_of(&outcomes, 1).map(|step| step.verdict),
        Some(alarm)
    );
    let second = replace_of(&outcomes, 2).expect("shard 2's step holds the zone's unit");
    assert_eq!(
        (second.verdict, second.replaced),
        (Verdict::Advance, Some(Replaced::Created(Ok(()))))
    );
    let made = &cell.fixture.world.provider.created;
    let tokens: Vec<&str> = made.iter().map(|(token, _)| token.as_str()).collect();
    assert_eq!(tokens, [admitted.token()]);
    assert_eq!(receipt(&cell, 1), Some(refused.clone()));
    let kept = (refused.request, refused.attempt, clause);
    assert_eq!(cell.zone.unissued.get(&shard(1)), Some(&kept));
}

/// While shard 1's issued receipt holds the zone's one unit, the loop's actuation keeps the provider's refusal of
/// shard 2's open receipt, whose loss the surveys admitted before the receipt was written, so the next survey gives
/// shard 2 its step with no unit and the step raises the refusal.
/// After the provider admits the layout, shard 2 reports `LayoutRefusal::TooWide` for one more tick, then its
/// receipt waits for the unit shard 1 holds.
#[test]
fn an_open_receipt_the_provider_refuses_alarms_while_another_receipt_holds_every_unit() {
    let (mut cell, lost) = lost_zone();
    assert_eq!(cell.bounds.config().replacements_inflight_max, 1);
    let other = cell.shard(2);
    let held = cell.bounds.config().replacement;
    let first = issued_at(&mut cell, &lost, held, false);
    cell.fixture.world.volume(lost.active, in_use());
    cell.fixture.world.volume(other.active, error());
    let needed = loss_run(cell.bounds.config().loss_ticks);
    let admitted = |survey: &Survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        records(view, shard(2)).is_some_and(|held| complete_loss(&held.judgement, needed))
    };
    let mut ready = false;
    for _ in 0..40 {
        let (survey, outcomes) = cell.tick();
        assert_eq!(
            replace_of(&outcomes, 2),
            None,
            "shard 1's receipt holds the unit"
        );
        ready = admitted(&survey);
        if ready {
            break;
        }
    }
    assert!(ready, "a survey admits shard 2's loss");
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    let opened = open_with(&mut cell, &other, wide, true);
    let clause = LayoutRefusal::TooWide {
        units: wide.units,
        max: held.units,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let verdicts: Vec<_> = (0..2)
        .map(|_| replace_of(&cell.tick().1, 2).map(|step| step.verdict))
        .collect();
    assert_eq!(verdicts, [None, Some(alarm)]);
    assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Issued);
    cell.fixture.world.provider.volume_units = None;
    let verdicts: Vec<_> = (0..3)
        .map(|_| replace_of(&cell.tick().1, 2).map(|step| step.verdict))
        .collect();
    assert_eq!(verdicts, [Some(alarm), None, None]);
    assert_eq!(cell.zone.unissued.get(&shard(2)), None);
    assert_eq!(receipt(&cell, 2), Some(opened.clone()));
    let layouts = &cell.fixture.world.provider.layouts;
    assert!(layouts.iter().all(|(token, _)| *token != opened.token()));
    let latched = peer(&cell).latch(&StandbyGate::qualified(), first.request);
    assert!(latched.unwrap().value().held);
    let sent = create_times(&mut cell, 10, 1, |_| {});
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!((sent[0].1, sent[0].2), (Ok(()), Verdict::Advance));
    let made = &cell.fixture.world.provider.created;
    let tokens: Vec<&str> = made.iter().map(|(token, _)| token.as_str()).collect();
    assert_eq!(tokens, [opened.token()]);
}

/// `Reconciler::create_replacement` over an issued receipt whose layout the provider refuses settles the token by
/// its read, records the volume the read returns in the receipt and returns the layout refusal, so no caller takes
/// that volume as created. `Reconciler::create_attempt` over the same receipt returns the volume record, which the
/// zone loop judges by the volume's listing.
#[test]
fn create_replacement_refuses_a_settled_volume_of_a_layout_the_provider_refuses() {
    for direct in [true, false] {
        let (mut cell, lost) = lost_zone();
        let held = cell.bounds.config().replacement;
        let issued = issued_at(&mut cell, &lost, held, false);
        cell.fixture.world.provider.volume_units = Some(held.units + 1);
        let made = VolumeId::new("vol-0c9").unwrap();
        (cell.fixture.world.provider.created).push((issued.token(), made));
        let gate = StandbyGate::qualified();
        let mut reconciler = peer(&cell);
        let world = &mut cell.fixture.world;
        let admitted = (issued.request, issued.attempt);
        let created = match direct {
            true => reconciler.create_replacement(&gate, shard(1), 0, world),
            false => reconciler.create_attempt(&gate, admitted, 0, world),
        };
        let clause = LayoutRefusal::TooWide {
            units: held.units,
            max: held.units - 1,
        };
        let answer = created.map(|record| record.value().volume);
        let expected = match direct {
            true => Err(ReconcileError::Layout(clause)),
            false => Ok(made),
        };
        assert_eq!(answer, expected, "direct {direct}");
        let recorded = Receipt {
            phase: Phase::Created(made),
            ..issued.clone()
        };
        assert_eq!(receipt(&cell, 1), Some(recorded), "direct {direct}");
        assert_eq!(record_of(&cell, made).state, VolumeState::Provisioning);
        let provider = &cell.fixture.world.provider;
        assert_eq!((provider.calls, provider.reads), (0, 1), "direct {direct}");
    }
}

/// The backoff counts a raise that commits with its reply lost. Attempts 1 and 2 fail at the provider, and the
/// write that raises attempt 2 commits while its reply is lost, so attempt 3's create follows attempt 2's by the
/// wait after two failures, twice `create_backoff_us`.
#[test]
fn a_raise_that_commits_with_its_reply_lost_doubles_the_next_create_s_backoff() {
    let tick_us = 10 * S;
    let (mut cell, _) = lost_zone();
    let mut armed = false;
    let sent = create_times(&mut cell, 200, 3, |cell| {
        if let Some(held) = receipt(cell, 1) {
            let failed = &mut cell.fixture.world.provider.failed;
            if held.attempt <= 2 && !failed.contains(&held.token()) {
                failed.push(held.token());
            }
            if held.attempt == 2 && !armed {
                armed = true;
                lose_a_reply(cell, Key::Replacement(shard(1)), true);
            }
        }
    });
    assert_eq!(sent.len(), 3, "{sent:?}");
    let failed = Err(CreateError::Failed);
    assert_eq!(
        (sent[0].1, sent[0].2),
        (failed, Verdict::Wait(Reason::Settling))
    );
    assert_eq!(
        (sent[1].1, sent[1].2),
        (failed, Verdict::Wait(Reason::Unknown))
    );
    assert!(
        cell.hook.borrow().is_none(),
        "the raise write lost its reply"
    );
    assert_eq!(receipt(&cell, 1).unwrap().attempt, 3);
    let config = cell.bounds.config();
    let (base, max) = (config.create_backoff_us, config.create_backoff_max_us);
    for (pair, failures) in sent.windows(2).zip(0u32..) {
        let wait = backoff_us(base, max, failures);
        let gap = pair[1].0 - pair[0].0;
        assert!(
            (wait..wait + tick_us).contains(&gap),
            "{failures}: {gap}, {sent:?}"
        );
    }
    assert_eq!(backoff_us(base, max, 1), 2 * base);
}

/// The backoff counts a confirming empty settling read whose raise commits with its reply lost. Attempt 1 stands
/// issued at a layout the provider refuses, and its second empty read raises it while the reply of that write is
/// lost. The provider then admits the layout and fails attempt 2's create, so attempt 3's create follows attempt
/// 2's by the wait after two failures.
#[test]
fn a_confirming_empty_read_whose_raise_loses_its_reply_counts_for_the_next_backoff() {
    let (mut cell, lost) = lost_zone();
    let held = cell.bounds.config().replacement;
    let issued = issued_at(&mut cell, &lost, held, false);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let waits = (Verdict::Wait(Reason::Settling), Ok(None));
    assert_eq!(next_settling_read(&mut cell), waits);
    lose_a_reply(&cell, Key::Replacement(shard(1)), false);
    let unknown = (Verdict::Wait(Reason::Unknown), Ok(None));
    assert_eq!(next_settling_read(&mut cell), unknown);
    assert!(
        cell.hook.borrow().is_none(),
        "the raise write lost its reply"
    );
    let raised_us = cell.now_us;
    let reopened = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..issued
    };
    assert_eq!(receipt(&cell, 1), Some(reopened.clone()));
    second_failure_doubles_the_wait(&mut cell, raised_us, &reopened);
}

/// CALL-ROTATION at one call a tick keeps no call for an open receipt whose layout the provider refuses, from the
/// first tick that plans its step over an admitted loss: the loop opens the receipt itself under the configured
/// layout, which the provider refuses. One of the fixture's two attach steps sends its request on each tick, the
/// step raises the refusal on the tick after the receipt's start, and the provider gets no create.
#[test]
fn an_open_receipt_the_provider_refuses_keeps_no_call_from_the_attach_steps() {
    let (mut cell, before, _) = two_attaches_requesting();
    let held = cell.bounds.config().replacement;
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    cell.fixture.world.volume(before.active, error());
    one_call_a_tick(&mut cell);
    let clause = LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let (mut decided, mut alarms) = (None, Vec::new());
    for tick in 1..=40 {
        let (_, outcomes) = cell.tick();
        assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 1, "tick {tick}");
        let step = replace_of(&outcomes, 3);
        if step.is_some_and(|step| matches!(step.replaced, Some(Replaced::Decided(_)))) {
            decided = Some(tick);
        }
        if step.map(|step| step.verdict) == Some(alarm) {
            alarms.push(tick);
        }
        if alarms.len() == 2 {
            break;
        }
    }
    let decided = decided.expect("the loop opens shard 3's receipt");
    assert_eq!(alarms, [decided + 1, decided + 2]);
    assert_eq!(cell.fixture.world.provider.calls, 0);
    let opened = receipt(&cell, 3).unwrap();
    assert_eq!((opened.layout, opened.phase), (held, Phase::Open));
}

/// CALL-ROTATION at one call a tick keeps no call for an issued receipt whose layout `Layout::check_floor`
/// refuses: its step raises the refusal with no provider call, and one of the fixture's two attach steps sends its
/// request on the tick.
#[test]
fn an_issued_receipt_below_the_floor_keeps_no_call_from_the_attach_steps() {
    let (mut cell, before, _) = two_attaches_requesting();
    let held = cell.bounds.config().replacement;
    let (slots, entries) = (u64::from(held.slots), u64::from(held.entries));
    let below = Layout {
        units: prefix_floor(slots, entries).unwrap() - 1,
        ..held
    };
    let clause = below.check_floor().unwrap_err();
    issued_at(&mut cell, &before, below, true);
    cell.fixture.world.provider.volume_units = Some(UNITS);
    assert_eq!(cell.fixture.world.provider.admits(&below), Err(clause));
    one_call_a_tick(&mut cell);
    let (_, outcomes) = cell.tick();
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    assert_eq!(
        replace_of(&outcomes, 3).map(|step| step.verdict),
        Some(alarm)
    );
    assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 1);
    let provider = &cell.fixture.world.provider;
    assert_eq!((provider.calls, provider.reads), (0, 0));
}

/// The attachments the created replacement's listing row shows in the case below: none, a foreign one, or the
/// attaching instance twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Missing,
    Foreign,
    Duplicate,
}

/// CALL-ROTATION at one call a tick keeps a created receipt's call only where its listing row omits the attaching
/// instance. A row that shows a foreign attachment or the instance twice retires the replacement by a write, and
/// one of the fixture's two attach steps sends its request on the tick; over the row that omits the instance the
/// replacement's step keeps the call for its own attach request.
#[test]
fn a_created_receipt_whose_row_shows_another_attachment_keeps_no_call_from_the_attach_steps() {
    for row in [Row::Missing, Row::Foreign, Row::Duplicate] {
        let (mut cell, before, _) = two_attaches_requesting();
        cell.fixture.world.volume(before.active, error());
        let layout = cell.bounds.config().replacement;
        open_with(&mut cell, &before, layout, true);
        let replacement = recorded_third(&mut cell);
        let own = instance(record_of(&cell, replacement).events[0].host.get());
        let listed = match row {
            Row::Missing => Vec::new(),
            Row::Foreign => vec![InstanceId::new("i-0000beef").unwrap()],
            Row::Duplicate => vec![own, own],
        };
        for id in listed {
            cell.fixture.world.attach(replacement, id);
        }
        one_call_a_tick(&mut cell);
        let requests = cell.attach_calls().len();
        let (_, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 3).unwrap();
        let attaches = sent(&outcomes, 1) + sent(&outcomes, 2);
        assert_eq!(cell.attach_calls().len(), requests + 1, "{row:?}");
        if row == Row::Missing {
            assert!(
                matches!(step.replaced, Some(Replaced::Requested(_))),
                "{step:?}"
            );
            assert_eq!(cell.attach_calls().last(), Some(&(replacement, own)));
            assert_eq!(attaches, 0, "{row:?}");
            continue;
        }
        let rejected = (Verdict::Alarm(Reason::Foreign), Some(Replaced::Rejected));
        assert_eq!((step.verdict, step.replaced), rejected, "{row:?}");
        assert_eq!(attaches, 1, "{row:?}");
        assert_eq!(
            record_of(&cell, replacement).state,
            VolumeState::Retired,
            "{row:?}"
        );
    }
}

/// `plan::unissuable` over each receipt phase, each class of layout and each kept refusal: an open receipt meets
/// `Layout::check_created`, then the kept refusal of its own request and attempt; an issued receipt meets
/// `Layout::check_floor` alone; a created receipt meets neither.
#[test]
fn unissuable_answers_by_the_receipt_s_phase_its_layout_and_its_own_kept_refusal() {
    let held = crate::failover::sim::layout();
    let base = crate::failover::loss::tests::receipt();
    let (slots, entries) = (u64::from(held.slots), u64::from(held.entries));
    let floor = prefix_floor(slots, entries).unwrap();
    let bare = Layout {
        units: floor,
        ..held
    };
    let below = Layout {
        units: floor - 1,
        ..held
    };
    let (created, floored) = (
        bare.check_created().unwrap_err(),
        below.check_floor().unwrap_err(),
    );
    assert_eq!((held.check_created(), bare.check_floor()), (Ok(()), Ok(())));
    let refusal = LayoutRefusal::TooWide {
        units: held.units,
        max: 0,
    };
    let made = VolumeId::new("vol-0c9").unwrap();
    let generation = ShardGeneration::new(base.request.generation.get() + 1).unwrap();
    let later = Request {
        generation,
        ..base.request
    };
    for phase in [Phase::Open, Phase::Issued, Phase::Created(made)] {
        for (layout, class) in [(held, 0), (bare, 1), (below, 2)] {
            let kept_for = [
                None,
                Some((base.request, base.attempt)),
                Some((base.request, base.attempt + 1)),
                Some((later, base.attempt)),
            ];
            for attempt in kept_for {
                let receipt = Receipt {
                    layout,
                    phase,
                    ..base.clone()
                };
                let kept = attempt.map(|(request, attempt)| (request, attempt, refusal));
                let own = attempt == Some((base.request, base.attempt));
                let expected = match (phase, class) {
                    (Phase::Open, 0) => own.then_some(refusal),
                    (Phase::Open, 1) => Some(created),
                    (Phase::Open | Phase::Issued, 2) => Some(floored),
                    _ => None,
                };
                let answer = unissuable(&receipt, kept.as_ref());
                assert_eq!(answer, expected, "{phase:?} {class} {attempt:?}");
            }
        }
    }
}

#[test]
fn a_kept_refusal_the_provider_withdraws_lets_the_receipt_create_under_its_own_token() {
    let (mut cell, lost) = lost_zone();
    let held = cell.bounds.config().replacement;
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    let refused = open_with(&mut cell, &lost, wide, true);
    let clause = LayoutRefusal::TooWide {
        units: wide.units,
        max: held.units,
    };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(clause)));
    let alarmed =
        (0..40).any(|_| replace_of(&cell.tick().1, 1).map(|step| step.verdict) == Some(alarm));
    assert!(alarmed, "the survey admits the loss");
    cell.fixture.world.provider.volume_units = None;
    let (_, outcomes) = cell.tick();
    assert_eq!(
        replace_of(&outcomes, 1).map(|step| step.verdict),
        Some(alarm)
    );
    assert_eq!(cell.zone.unissued.get(&shard(1)), None);
    let sent = create_times(&mut cell, 10, 1, |_| {});
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!((sent[0].1, sent[0].2), (Ok(()), Verdict::Advance));
    let made = &cell.fixture.world.provider.created;
    let tokens: Vec<&str> = made.iter().map(|(token, _)| token.as_str()).collect();
    assert_eq!(tokens, [refused.token()]);
    let now = receipt(&cell, 1).unwrap();
    assert_eq!(
        (now.request, now.attempt),
        (refused.request, refused.attempt)
    );
}

#[test]
fn a_rejection_read_on_a_tick_whose_budgets_are_spent_retires_the_replacement_on_the_next_tick() {
    for row in [Row::Foreign, Row::Duplicate] {
        let (mut cell, before, _) = two_attaches_requesting();
        cell.fixture.world.volume(before.active, error());
        let layout = cell.bounds.config().replacement;
        open_with(&mut cell, &before, layout, true);
        let replacement = recorded_third(&mut cell);
        let own = instance(record_of(&cell, replacement).events[0].host.get());
        let listed = match row {
            Row::Foreign => vec![InstanceId::new("i-0000beef").unwrap()],
            Row::Duplicate | Row::Missing => vec![own, own],
        };
        for &id in &listed {
            cell.fixture.world.attach(replacement, id);
        }
        let bounds = cell.bounds.clone();
        let spent = bounds.clone().with_calls(1).with_writes(0);
        (cell.bounds, cell.zone.bounds) = (spent.clone(), spent);
        let state = record_of(&cell, replacement).state;
        let shard_before = cell.shard(3);
        let (_, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 3).unwrap();
        let waits = (Verdict::Wait(Reason::Budget), None);
        assert_eq!((step.verdict, step.replaced), waits, "{row:?}");
        assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 1, "{row:?}");
        assert_eq!(record_of(&cell, replacement).state, state, "{row:?}");
        for &id in &listed {
            cell.fixture.world.detach(replacement, id);
        }
        (cell.bounds, cell.zone.bounds) = (bounds.clone(), bounds);
        let (_, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 3).unwrap();
        let rejected = (Verdict::Alarm(Reason::Foreign), Some(Replaced::Rejected));
        assert_eq!((step.verdict, step.replaced), rejected, "{row:?}");
        let retired = record_of(&cell, replacement).state;
        assert_eq!(retired, VolumeState::Retired, "{row:?}");
        assert_eq!(cell.shard(3).spare, None, "{row:?}");
        let shard_after = cell.shard(3);
        let kept = (shard_after.generation, shard_after.active);
        assert_eq!(
            kept,
            (shard_before.generation, shard_before.active),
            "{row:?}"
        );
    }
}

#[test]
fn create_replacement_answers_a_recorded_volume_by_the_provider_s_configuration_at_the_call() {
    let (mut cell, lost) = lost_zone();
    let held = cell.bounds.config().replacement;
    let issued = issued_at(&mut cell, &lost, held, false);
    let made = VolumeId::new("vol-0c9").unwrap();
    (cell.fixture.world.provider.created).push((issued.token(), made));
    let gate = StandbyGate::qualified();
    let mut reconciler = peer(&cell);
    let clause = LayoutRefusal::TooWide {
        units: held.units,
        max: held.units - 1,
    };
    let refused = Err(ReconcileError::Layout(clause));
    let mut answers = Vec::new();
    for units in [Some(held.units + 1), None, Some(held.units + 1)] {
        let world = &mut cell.fixture.world;
        world.provider.volume_units = units;
        let created = reconciler.create_replacement(&gate, shard(1), 0, world);
        answers.push(created.map(|record| record.value().volume));
    }
    assert_eq!(answers, [refused, Ok(made), refused]);
    let recorded = Receipt {
        phase: Phase::Created(made),
        ..issued
    };
    assert_eq!(receipt(&cell, 1), Some(recorded));
    let provider = &cell.fixture.world.provider;
    assert_eq!((provider.calls, provider.reads), (0, 1));
}

#[test]
fn an_unconfirmed_empty_read_adds_no_failure_to_the_next_attempt_s_backoff() {
    let tick_us = 10 * S;
    let (mut cell, lost) = lost_zone();
    let held = cell.bounds.config().replacement;
    let issued = issued_at(&mut cell, &lost, held, false);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let waits = (Verdict::Wait(Reason::Settling), Ok(None));
    assert_eq!(next_settling_read(&mut cell), waits);
    let second = Receipt {
        attempt: 2,
        ..issued.clone()
    };
    let reopened = Receipt {
        phase: Phase::Open,
        ..second.clone()
    };
    let mut client = reconciler_client(cell.store());
    let read = client.read::<Receipt>(Key::Replacement(shard(1))).unwrap();
    let open = client.replace(&read, reopened).unwrap();
    client.replace(&open, second.clone()).unwrap();
    assert_eq!(next_settling_read(&mut cell), waits);
    assert_eq!(receipt(&cell, 1), Some(second.clone()));
    assert_eq!(next_settling_read(&mut cell), waits);
    let raised_us = cell.now_us;
    let third = Receipt {
        attempt: 3,
        phase: Phase::Open,
        ..second
    };
    assert_eq!(receipt(&cell, 1), Some(third));
    cell.fixture.world.provider.volume_units = None;
    let sent = create_times(&mut cell, 80, 1, |_| {});
    assert_eq!(sent.len(), 1, "{sent:?}");
    let config = cell.bounds.config();
    let (base, max) = (config.create_backoff_us, config.create_backoff_max_us);
    assert!(backoff_us(base, max, 1) >= backoff_us(base, max, 0) + tick_us);
    let (wait, gap) = (backoff_us(base, max, 0), sent[0].0 - raised_us);
    assert!((wait..wait + tick_us).contains(&gap), "{gap}, {sent:?}");
}

/// Attempt 3's backoff distinguishes three outcomes: one failure if the unread settling read cleared attempt 1's
/// count, two if attempt 1 counted once, and three if both of its confirming reads counted.
#[test]
fn an_unread_settling_read_between_two_confirming_reads_of_one_attempt_keeps_one_failure() {
    let (mut cell, lost) = lost_zone();
    let held = cell.bounds.config().replacement;
    let issued = issued_at(&mut cell, &lost, held, false);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let waits = (Verdict::Wait(Reason::Settling), Ok(None));
    assert_eq!(next_settling_read(&mut cell), waits);
    fail_next_write_to(&cell, Key::Replacement(shard(1)), None);
    let unknown = (Verdict::Wait(Reason::Unknown), Ok(None));
    assert_eq!(next_settling_read(&mut cell), unknown);
    assert!(cell.hook.borrow().is_none(), "the raise write ran");
    cell.faults.borrow_mut().at = None;
    assert_eq!(receipt(&cell, 1), Some(issued.clone()));
    cell.fixture.world.provider.unread = 1;
    let failed = ReconcileError::Settle(SettleError::Unread);
    let unread = (
        Verdict::Alarm(Reason::Step(failed)),
        Err(SettleError::Unread),
    );
    assert_eq!(next_settling_read(&mut cell), unread);
    assert_eq!(next_settling_read(&mut cell), waits);
    assert_eq!(receipt(&cell, 1), Some(issued.clone()));
    assert_eq!(next_settling_read(&mut cell), waits);
    let raised_us = cell.now_us;
    let reopened = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..issued
    };
    assert_eq!(receipt(&cell, 1), Some(reopened.clone()));
    second_failure_doubles_the_wait(&mut cell, raised_us, &reopened);
}

fn third_attempt_waits_one_failure(cell: &mut Cell) {
    let tick_us = 10 * S;
    let sent = create_times(cell, 200, 2, |cell| {
        if let Some(held) = receipt(cell, 1).filter(|held| held.attempt == 2) {
            let failed = &mut cell.fixture.world.provider.failed;
            if !failed.contains(&held.token()) {
                failed.push(held.token());
            }
        }
    });
    assert_eq!(sent.len(), 2, "{sent:?}");
    let failed = (Err(CreateError::Failed), Verdict::Wait(Reason::Settling));
    assert_eq!((sent[0].1, sent[0].2), failed);
    assert_eq!(receipt(cell, 1).unwrap().attempt, 3);
    let config = cell.bounds.config();
    let (base, max) = (config.create_backoff_us, config.create_backoff_max_us);
    assert!(backoff_us(base, max, 1) >= backoff_us(base, max, 0) + tick_us);
    let (wait, gap) = (backoff_us(base, max, 0), sent[1].0 - sent[0].0);
    assert!((wait..wait + tick_us).contains(&gap), "{gap}, {sent:?}");
}

#[test]
fn a_create_whose_reply_is_unknown_adds_no_failure_to_a_later_attempt_s_backoff() {
    let (mut cell, _) = lost_zone();
    cell.fixture.world.provider.lose = 1;
    let first = create_times(&mut cell, 80, 2, |_| {});
    let replies: Vec<_> = first.iter().map(|sent| (sent.1, sent.2)).collect();
    let unknown = (Err(CreateError::Unknown), Verdict::Wait(Reason::Unknown));
    assert_eq!(replies, [unknown, (Ok(()), Verdict::Advance)]);
    let made = receipt(&cell, 1).unwrap().phase.volume().unwrap();
    cell.fixture.world.volume(made, error());
    third_attempt_waits_one_failure(&mut cell);
}

#[test]
fn a_confirming_settling_read_that_errors_adds_no_failure_to_a_later_attempt_s_backoff() {
    let (mut cell, lost) = lost_zone();
    let held = cell.bounds.config().replacement;
    let issued = issued_at(&mut cell, &lost, held, false);
    cell.fixture.world.provider.volume_units = Some(held.units + 1);
    let waits = (Verdict::Wait(Reason::Settling), Ok(None));
    assert_eq!(next_settling_read(&mut cell), waits);
    cell.fixture.world.provider.unread = 1;
    let failed = ReconcileError::Settle(SettleError::Unread);
    let unread = (
        Verdict::Alarm(Reason::Step(failed)),
        Err(SettleError::Unread),
    );
    assert_eq!(next_settling_read(&mut cell), unread);
    let made = VolumeId::new("vol-0c9").unwrap();
    (cell.fixture.world.provider.created).push((issued.token(), made));
    let settled = (Verdict::Advance, Ok(Some(made)));
    assert_eq!(next_settling_read(&mut cell), settled);
    assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Created(made));
    cell.fixture.world.provider.volume_units = None;
    cell.fixture.world.volume(made, error());
    third_attempt_waits_one_failure(&mut cell);
}
