//! The create step and CALL-ROTATION's kept call spend the tick's budgets on steps that send, and the create step
//! counts the provider's answers for its backoff (CREATE-AFTER-ISSUE in `zone_loop::replace`).

use crate::failover::attachments::InstanceId;
use crate::failover::loss::{CreateError, Phase, Provider};
use crate::failover::reconcile::{ReconcileError, StandbyGate};
use crate::failover::records::{Layout, LayoutRefusal, VolumeId, VolumeState, prefix_floor};
use crate::failover::zone_loop::actuate::{Reason, Verdict, backoff_us, records};
use crate::failover::zone_loop::evidence::loss_run;
use crate::failover::zone_loop::plan::{Survey, complete_loss};
use crate::failover::zone_loop::replace::Replaced;
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;

use super::actuate::{Cell, shard};
use super::config::config_of;
use super::observe::{S, error};
use super::replace::{issued_at, lost_zone, open_with, peer, receipt, record_of};
use super::turns::{recorded_third, replace_of, sent, two_attaches_requesting};
use super::world::UNITS;

/// Sets the tick's call budget of the cell and of its loop to one.
fn one_call_a_tick(cell: &mut Cell) {
    let bounds = cell.bounds.clone().with_calls(1);
    cell.zone.bounds = bounds.clone();
    cell.bounds = bounds;
}

/// Makes the second write to `key` from this call on commit with its reply lost.
fn lose_the_reply_of_the_second_write(cell: &Cell, key: Key) {
    let (hook, store) = (cell.hook.clone(), cell.store().clone());
    let lose: Box<dyn FnOnce()> = Box::new(move || store.schedule(Arm::Timeout { commit: true }));
    let install = move || *hook.borrow_mut() = Some((key, lose));
    *cell.after.borrow_mut() = Some((key, Box::new(install)));
}

/// CREATE-AFTER-ISSUE at `writes_per_tick = 1`: on the first survey that admits both losses, the provider refuses
/// shard 1's open receipt, whose step raises the refusal with no write spent, so shard 2's create takes the tick's
/// one write. The loop keeps the refusal for shard 1's request and attempt, and shard 1's receipt stays open.
#[test]
fn an_open_receipt_the_provider_refuses_alarms_with_no_write_and_leaves_the_write_to_the_next_create()
 {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 2;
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
    let second = replace_of(&outcomes, 2).unwrap();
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
        assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Created(made));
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
    let mut sent = Vec::new();
    let mut armed = false;
    for _ in 0..200 {
        if let Some(held) = receipt(&cell, 1) {
            let failed = &mut cell.fixture.world.provider.failed;
            if held.attempt <= 2 && !failed.contains(&held.token()) {
                failed.push(held.token());
            }
            if held.attempt == 2 && !armed {
                armed = true;
                lose_the_reply_of_the_second_write(&cell, Key::Replacement(shard(1)));
            }
        }
        let (_, outcomes) = cell.tick();
        for outcome in outcomes {
            if let Some(Replaced::Created(result)) = outcome.replaced {
                sent.push((cell.now_us, result, outcome.verdict));
            }
        }
        if sent.len() == 3 {
            break;
        }
    }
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

/// CALL-ROTATION at one call a tick keeps no call for a created receipt whose listing row shows a foreign
/// attachment: its step retires the replacement by a write with no control-plane call, and one of the fixture's
/// two attach steps sends its request on the tick.
#[test]
fn a_created_receipt_whose_row_shows_a_foreign_attachment_keeps_no_call_from_the_attach_steps() {
    let (mut cell, before, _) = two_attaches_requesting();
    cell.fixture.world.volume(before.active, error());
    let layout = cell.bounds.config().replacement;
    open_with(&mut cell, &before, layout, true);
    let replacement = recorded_third(&mut cell);
    let foreign = InstanceId::new("i-0000beef").unwrap();
    cell.fixture.world.attach(replacement, foreign);
    one_call_a_tick(&mut cell);
    let requests = cell.attach_calls().len();
    let (_, outcomes) = cell.tick();
    let step = replace_of(&outcomes, 3).unwrap();
    assert_eq!(
        (step.verdict, step.replaced),
        (Verdict::Alarm(Reason::Foreign), Some(Replaced::Rejected))
    );
    assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 1);
    assert_eq!(cell.attach_calls().len(), requests + 1);
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
}
