//! END-SETTLED through the loop: the takeover fence's end of an owner's attachment over a listing that shows
//! neither the owner's instance nor the standby's goes out behind two such listings whose reads stand
//! `detach_settle_us` or more apart, and each event that the rule names starts the pair again.
//!
//! Each case runs a cell whose standby nominates while the volume's listing omits the standby's own instance.
//! The provider's listing can answer from an old state, so a case scripts a survey's listing apart from the
//! attachments the zone double holds.

use crate::failover::records::Host;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::evidence::ListedVolumeState;
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::sources::ListedVolume;

use super::actuate::Cell;
use super::directory::instance;
use super::takeover_fence::{FRESH_US, TICKS, fenced_cell, listed, nominated_tick, plant_shard};

const TICK_US: u64 = 10_000_000;
const SETTLE_US: u64 = 300_000_000;
const SETTLING: Option<Verdict> = Some(Verdict::Wait(Reason::Settling));
const ADVANCED: Option<Verdict> = Some(Verdict::Advance);

/// The zone's volume listing with the active volume's row changed by `change`, read `Available` where it then
/// shows no attachment, as the provider lists a volume that nobody holds, and `InUse` where it shows one.
fn listing_with(cell: &Cell, change: impl FnOnce(&mut Vec<String>)) -> Vec<ListedVolume> {
    let active = cell.shard(1).active;
    let mut rows = cell.fixture.world.volumes.clone();
    let row = rows.iter_mut().find(|row| row.volume == active).unwrap();
    change(&mut row.attachments);
    row.condition.state = match row.attachments.is_empty() {
        true => ListedVolumeState::Available,
        false => ListedVolumeState::InUse,
    };
    rows
}

/// A listing of the zone's volumes that shows nobody on the active volume.
fn nobody(cell: &Cell) -> Vec<ListedVolume> {
    listing_with(cell, Vec::clear)
}

fn leave(cell: &mut Cell, host: Host) {
    let active = cell.shard(1).active;
    cell.fixture.world.detach(active, instance(host.get()));
}

fn end_of(outcomes: &[Outcome], owner: Host) -> Option<Verdict> {
    let end =
        |of: &&Outcome| matches!(of.step, Step::End { host, fenced: true, .. } if host == owner);
    outcomes.iter().find(end).map(|of| of.verdict)
}

/// One round under the standby's nomination, with its outcomes. Where the round gives `rows`, the provider
/// answers its survey and its attachment listings of the active volume from that state. An attach of the standby
/// that lands in the round is taken back behind it, so no listing shows the standby.
fn outcomes_over(cell: &mut Cell, standby: Host, rows: Option<Vec<ListedVolume>>) -> Vec<Outcome> {
    let active = cell.shard(1).active;
    let faults = &mut cell.fixture.world.faults;
    let row = rows.iter().flatten().find(|row| row.volume == active);
    if let Some(ids) = row.map(|row| row.attachments.clone()) {
        faults.answers.insert(active, vec![Ok(ids); 4].into());
    }
    faults.surveys.extend(rows);
    let (_, outcomes) = nominated_tick(cell, standby, FRESH_US);
    cell.fixture.world.faults.answers.remove(&active);
    leave(cell, standby);
    outcomes
}

/// The verdict of the owner's fenced end in one round of [`outcomes_over`].
fn round_over(cell: &mut Cell, standby: Host, rows: Option<Vec<ListedVolume>>) -> Option<Verdict> {
    let owner = cell.shard(1).owner;
    end_of(&outcomes_over(cell, standby, rows), owner)
}

/// A cell whose owner is silent and attached and whose standby's own attachment is gone, with the owner, the
/// standby and the sequence number of the owner's live entry. Its rounds have run under the nomination over
/// the zone double's listing, which shows the owner, and planned no end.
fn attached_owner() -> (Cell, Host, Host, u32) {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.silent.push(owner.get());
    leave(&mut cell, standby);
    let seq = cell.volume(1).live(owner).unwrap();
    for _ in 0..6 {
        assert_eq!(round_over(&mut cell, standby, None), None, "a planned end");
    }
    (cell, owner, standby, seq)
}

/// One round whose listings show nobody, with the round's time and the verdict of the owner's fenced end.
fn shows_nobody(cell: &mut Cell, standby: Host) -> (u64, Option<Verdict>) {
    let (at, rows) = (cell.now_us, nobody(cell));
    (at, round_over(cell, standby, Some(rows)))
}

/// A cell whose lost owner and whose standby have both left the volume, with the owner and the standby.
fn left_by_both() -> (Cell, Host, Host) {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.lose(owner.get());
    leave(&mut cell, owner);
    leave(&mut cell, standby);
    (cell, owner, standby)
}

/// The rounds of a volume that both hosts have left, from the first that plans the owner's end to the one whose
/// end advances: each round's time and its end's verdict. `before` runs ahead of each round with the count of
/// those rounds so far and gives the survey's listing, where the round scripts one, and whether the standby's
/// report nominates. An attach of the standby that lands in a round is taken back behind it.
fn rounds(
    cell: &mut Cell,
    standby: Host,
    mut before: impl FnMut(&mut Cell, usize) -> (Option<Vec<ListedVolume>>, bool),
) -> Vec<(u64, Option<Verdict>)> {
    let owner = cell.shard(1).owner;
    let mut seen = Vec::new();
    for _ in 0..TICKS {
        let at = cell.now_us;
        let (rows, nominates) = before(cell, seen.len());
        let ended = match nominates {
            true => round_over(cell, standby, rows),
            false => {
                let ended = end_of(&cell.tick().1, owner);
                leave(cell, standby);
                ended
            }
        };
        if ended.is_some() || !seen.is_empty() {
            seen.push((at, ended));
        }
        if ended == ADVANCED {
            return seen;
        }
    }
    panic!("no end within {TICKS} rounds: {seen:?}");
}

/// The standby reports the owner's silence, the standby's own attachment is gone and the owner is attached. One
/// listing that wrongly shows nobody ends nothing: the step keeps it and waits `Settling`, and the owner's entry
/// stays live. Fails where the end goes out on one listing that omits the owner's instance.
#[test]
fn one_listing_that_shows_neither_host_keeps_an_attached_owner_s_entry_live() {
    let (mut cell, owner, standby, seq) = attached_owner();
    let (_, ended) = shows_nobody(&mut cell, standby);
    let live = cell.volume(1).live(owner);
    assert_eq!((live, ended), (Some(seq), SETTLING));
    assert!(listed(&cell, owner), "the owner is attached");
    for _ in 0..3 {
        assert_eq!(round_over(&mut cell, standby, None), None, "a planned end");
    }
    assert_eq!(cell.volume(1).live(owner), Some(seq));
    cell.clean();
}

/// A volume that both hosts have left: every listing shows nobody. The first round that plans the end keeps its
/// listing and waits `Settling`; the next survey dates that listing, and the end goes out in the first round whose
/// survey's time is one settle time or more behind that date, so one tick and one settle time behind the first.
/// Fails where the end goes out on the first listing, and where two listings nearer than that end the entry.
#[test]
fn two_listings_a_settle_time_apart_that_show_neither_host_end_the_owner_s_attachment() {
    let (mut cell, owner, standby) = left_by_both();
    let seen = rounds(&mut cell, standby, |_, _| (None, true));
    let (first, _) = seen[0];
    let waits = &seen[..seen.len() - 1];
    assert!(
        waits.iter().all(|(_, ended)| *ended == SETTLING),
        "{seen:?}"
    );
    assert_eq!(seen.last(), Some(&(first + TICK_US + SETTLE_US, ADVANCED)));
    assert_eq!(cell.volume(1).live(owner), None);
    cell.clean();
}

/// The first listing shows nobody and each listing of the settle time behind it shows the attached owner. A
/// listing one settle time behind the first's date that shows nobody again is then a first listing, and the
/// owner's entry stays live. Fails where a listing that shows the owner's instance leaves the first one kept.
#[test]
fn a_listing_that_shows_the_owner_between_two_that_show_nobody_keeps_the_owner_s_entry_live() {
    let (mut cell, owner, standby, seq) = attached_owner();
    let (first, _) = shows_nobody(&mut cell, standby);
    while cell.now_us < first + TICK_US + SETTLE_US {
        round_over(&mut cell, standby, None);
    }
    let (_, ended) = shows_nobody(&mut cell, standby);
    let live = cell.volume(1).live(owner);
    assert_eq!((live, ended), (Some(seq), SETTLING));
    assert!(listed(&cell, owner), "the owner is attached");
    cell.clean();
}

/// Each event that starts the pair again, twelve rounds behind the first listing of a volume that both hosts
/// have left. A listing that shows the owner's instance, a listing that omits the volume's row, a row that is no
/// instance ID and a report of the standby that carries no nomination each leave their round with no end
/// planned, so the next round keeps the first listing anew; a raised attempt count is read by the round's own
/// end, which keeps it anew itself. The end then goes out one tick and one settle time behind that round and no
/// earlier. A loop that starts anew holds no listing and ends nothing sooner than that behind its start.
/// Fails where the listing kept ahead of the event still counts as the first.
#[test]
fn each_event_that_the_rule_names_starts_the_two_listings_again() {
    const AT: usize = 12;
    for event in ["owner", "unread", "row", "report", "attempt", "loop"] {
        let (mut cell, owner, standby) = left_by_both();
        let shown = instance(owner.get()).as_str().to_owned();
        let seen = rounds(&mut cell, standby, |cell, round| {
            let active = cell.shard(1).active;
            let rows = match event {
                _ if round != AT => None,
                "owner" => Some(listing_with(cell, |ids| ids.push(shown.clone()))),
                "unread" => Some(cell.fixture.world.omitting(active)),
                "row" => Some(listing_with(cell, |ids| ids.push(String::new()))),
                "attempt" => {
                    plant_shard(cell, |record| record.attempts += 1);
                    None
                }
                "loop" => {
                    cell.restart();
                    None
                }
                _ => None,
            };
            (rows, round != AT || event != "report")
        });
        let (first, _) = seen[0];
        let event_us = first + AT as u64 * TICK_US;
        let again_us = match event {
            "attempt" => event_us,
            _ => event_us + TICK_US,
        };
        let (ended_us, ended) = *seen.last().unwrap();
        assert_eq!(ended, ADVANCED, "{event}");
        match event {
            "loop" => assert!(ended_us >= again_us + SETTLE_US, "{event}: {seen:?}"),
            _ => assert_eq!(
                ended_us,
                again_us + TICK_US + SETTLE_US,
                "{event}: {seen:?}"
            ),
        }
        assert_eq!(cell.volume(1).live(owner), None, "{event}");
    }
}

/// The pair's wait beside the fence's bound, on the clock of the loop's own count: the end's wait starts at the
/// first survey that awaits it, here the first round, and alarms `Fence` once `fence_us`, three settle times, have
/// passed behind it (`ZoneLoop::overdue_steps`). On a volume that both hosts have left, the pair alone holds the
/// end for one tick and one settle time behind the round that first runs it: the end goes out ahead of the bound,
/// and no round alarms. Where a listing that omits the volume's row starts the pair again every twenty rounds,
/// the end never goes out, and the alarm stands on it from the round at the bound on.
#[test]
fn the_pair_alone_ends_ahead_of_the_fence_s_bound_and_a_pair_that_keeps_starting_alarms_at_it() {
    for unread_every in [None, Some(20)] {
        let (mut cell, owner, standby) = left_by_both();
        let (start, fence_us, active) = (cell.now_us, cell.bounds.fence_us(), cell.shard(1).active);
        assert_eq!(fence_us, 3 * SETTLE_US);
        let (mut ran, mut ended, mut alarmed) = (None, None, None);
        for round in 0..TICKS {
            let at = cell.now_us;
            let unread = unread_every.is_some_and(|every| round > 0 && round % every == 0);
            let rows = unread.then(|| cell.fixture.world.omitting(active));
            let outcomes = outcomes_over(&mut cell, standby, rows);
            let fence = |of: &Outcome| {
                matches!(of.step, Step::End { host, .. } if host == owner)
                    && of.verdict == Verdict::Alarm(Reason::Fence)
            };
            let verdict = end_of(&outcomes, owner);
            ran = ran.or(verdict.map(|_| at));
            alarmed = alarmed.or(outcomes.iter().any(fence).then_some(at));
            ended = (verdict == ADVANCED).then_some(at);
            if ended.is_some() || alarmed.is_some() {
                break;
            }
        }
        let ran = ran.expect("a round that runs the end");
        match unread_every {
            None => {
                assert_eq!((ended, alarmed), (Some(ran + TICK_US + SETTLE_US), None));
                assert!(ran + TICK_US + SETTLE_US < start + fence_us, "ran at {ran}");
            }
            Some(_) => {
                assert_eq!((ended, alarmed), (None, Some(start + fence_us)));
                assert!(cell.volume(1).live(owner).is_some());
            }
        }
    }
}
