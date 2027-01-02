//! END-SETTLED through the loop: the takeover fence's end of an owner's attachment over a listing that shows
//! neither the owner's instance nor the standby's goes out behind two such listings whose reads stand
//! `detach_settle_us` or more apart, and each event that the rule names starts the pair again.
//!
//! Each case runs a cell whose standby nominates while the volume's listing omits the standby's own instance.
//! The provider's listing can answer from an old state, so a case scripts a survey's listing apart from the
//! attachments the zone double holds.

use crate::failover::attachments::InstanceId;
use crate::failover::records::{EventKind, Host};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::evidence::ListedVolumeState;
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::sources::ListedVolume;
use crate::storage::store::Key;

use super::actuate::{Cell, plant_volume};
use super::directory::instance;
use super::takeover_fence::{
    FRESH_US, TICKS, fenced_cell, free_host, held_of, listed, nominated_tick, nomination,
    plans_end, plant_shard,
};
use super::world::AttachFault;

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
    let (first, primed) = shows_nobody(&mut cell, standby);
    assert_eq!(primed, SETTLING, "the first listing's round");
    assert!(keeps_first(&cell, seq), "a first listing kept");
    while cell.now_us < first + TICK_US + SETTLE_US {
        round_over(&mut cell, standby, None);
    }
    assert!(!keeps_first(&cell, seq), "a listing kept past the sighting");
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
        let seq = cell.volume(1).live(owner).unwrap();
        let shown = instance(owner.get()).as_str().to_owned();
        let seen = rounds(&mut cell, standby, |cell, round| {
            if round == AT {
                assert!(keeps_first(cell, seq), "{event}: a first listing kept");
            }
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
        let mut rounds = 0;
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
                rounds = round + 1;
                break;
            }
        }
        let ran = ran.expect("a round that runs the end");
        match unread_every {
            None => {
                assert_eq!((ended, alarmed), (Some(ran + TICK_US + SETTLE_US), None));
                assert!(ran + TICK_US + SETTLE_US < start + fence_us, "ran at {ran}");
            }
            Some(every) => {
                assert_eq!((ended, alarmed), (None, Some(start + fence_us)));
                let live = cell.volume(1).live(owner);
                assert!(live.is_some());
                // The alarm is no single tick's: it stands at each later tick while the end is awaited, the
                // pair keeps starting and the entry stays live.
                for round in rounds..rounds + 2 * every {
                    let rows = (round % every == 0).then(|| cell.fixture.world.omitting(active));
                    let outcomes = outcomes_over(&mut cell, standby, rows);
                    let fence = |of: &Outcome| {
                        matches!(of.step, Step::End { host, .. } if host == owner)
                            && of.verdict == Verdict::Alarm(Reason::Fence)
                    };
                    assert!(outcomes.iter().any(fence), "round {round}: {outcomes:?}");
                    assert_ne!(end_of(&outcomes, owner), ADVANCED, "round {round}");
                    assert_eq!(cell.volume(1).live(owner), live, "round {round}");
                }
            }
        }
    }
}

/// Whether the loop keeps a first listing of the fenced end of the owner's entry `seq` on the active volume.
fn keeps_first(cell: &Cell, seq: u32) -> bool {
    let record = cell.shard(1);
    let key = (record.shard, record.active, seq);
    cell.zone.clean.contains_key(&key)
}

/// One round of a case, with the verdict of the owner's fenced end.
type Round = fn(&mut Cell, Host) -> Option<Verdict>;

/// One round under the standby's nomination over the zone double's own listings.
fn plain(cell: &mut Cell, standby: Host) -> Option<Verdict> {
    round_over(cell, standby, None)
}

/// One round under the standby's nomination with the standby's attach step taken out of the survey's plan. Over
/// a record whose owner's live entry binds no instance that step alarms `Binding` and stops the shard's later
/// steps, the end among them, so a case that asks the end step of such an entry runs its rounds without it. No
/// attach of the standby is asked in such a round, so none lands.
fn without_attach(cell: &mut Cell, standby: Host) -> Option<Verdict> {
    let owner = cell.shard(1).owner;
    let entry = nomination(cell, FRESH_US);
    let mut survey = cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    let steps = &mut survey.edit().plan.steps;
    steps.retain(|step| !matches!(step, Step::Attach { .. }));
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    end_of(&outcomes, owner)
}

/// Runs rounds until the first whose fenced end of the owner runs, and returns that round's time. The end
/// waits `Settling` there and the loop keeps its first listing of the entry `seq`.
fn first_listing(cell: &mut Cell, standby: Host, seq: u32, round: Round) -> u64 {
    for _ in 0..TICKS {
        let at = cell.now_us;
        let ended = round(cell, standby);
        if ended.is_some() {
            assert_eq!(ended, SETTLING, "the first round that runs the end");
            assert!(keeps_first(cell, seq), "a first listing kept");
            return at;
        }
    }
    panic!("no end within {TICKS} rounds");
}

/// Runs rounds until the owner's fenced end advances, and returns that round's time. No round before it ends
/// the owner's entry `seq`.
fn until_ended(cell: &mut Cell, standby: Host, seq: u32, round: Round) -> u64 {
    let owner = cell.shard(1).owner;
    for _ in 0..TICKS {
        let at = cell.now_us;
        if round(cell, standby) == ADVANCED {
            return at;
        }
        assert_eq!(cell.volume(1).live(owner), Some(seq), "at {at}");
    }
    panic!("no end within {TICKS} rounds");
}

/// A survey at the cell's time under `standby`'s nomination whose actuation is thrown away, and one tick.
fn discarded_survey(cell: &mut Cell, standby: Host) {
    let entry = nomination(cell, FRESH_US);
    let _ = cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    cell.now_us += TICK_US;
}

/// The pair speaks of one standby. The loop keeps a first listing under the named standby. Another host is
/// named in its place and nominates at one survey, whose actuation is thrown away, and the first standby is
/// named again with no end between. The survey that read the other standby dropped the listing: the first
/// standby's next round keeps a first listing anew, and the end goes out one tick and one settle time behind
/// that round and no earlier. Fails where a survey asks the nomination of whichever standby its record names
/// and keeps a listing that stands under another: the old listing's date then ends the owner's attach.
#[test]
fn a_standby_named_again_behind_another_finds_no_first_listing() {
    let (mut cell, owner, standby) = left_by_both();
    let seq = cell.volume(1).live(owner).unwrap();
    first_listing(&mut cell, standby, seq, plain);
    for _ in 0..12 {
        assert_eq!(plain(&mut cell, standby), SETTLING);
    }
    assert!(
        keeps_first(&cell, seq),
        "the first listing, twelve rounds on"
    );
    let other = free_host(&cell, &[]);
    plant_shard(&cell, |record| record.standby = Some(other));
    discarded_survey(&mut cell, other);
    assert!(
        !keeps_first(&cell, seq),
        "a listing kept under the first standby"
    );
    plant_shard(&cell, |record| record.standby = Some(standby));
    let again = cell.now_us;
    let ended = until_ended(&mut cell, standby, seq, plain);
    assert_eq!(ended, again + TICK_US + SETTLE_US);
    assert_eq!(cell.volume(1).live(owner), None);
}

/// An instance ID that the cell's directory gives no host.
fn stranger() -> InstanceId {
    InstanceId::new("i-0123456789abcdef0").unwrap()
}

/// Rewrites the owner's live entry `seq` to bind `bound`, as a writer outside the loop does.
fn rebind(cell: &Cell, seq: u32, bound: Option<InstanceId>) {
    plant_volume(cell, 1, |held| {
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = bound;
    });
}

/// The pair speaks of one instance. The owner's live entry binds no instance, so its end would bind the one
/// that the directory lists for the owner, and the loop keeps a first listing for that instance. A writer
/// with another lookup then binds the entry to another instance, which attaches and is listed for longer than
/// one settle time, and leaves. The first listing that shows nobody again is a first listing: the end waits
/// `Settling` and goes out one tick and one settle time behind it, with the instance that the entry binds.
/// Fails where the reuse of a kept listing compares no instance: the listing kept for the directory's
/// instance then ends the owner's attach on one listing, behind a sighting of the instance it binds.
#[test]
fn a_first_binding_of_the_owner_s_entry_to_another_instance_starts_the_pair_again() {
    let (mut cell, owner, standby) = left_by_both();
    let seq = cell.volume(1).live(owner).unwrap();
    rebind(&cell, seq, None);
    let first = first_listing(&mut cell, standby, seq, without_attach);
    let other = stranger();
    let active = cell.shard(1).active;
    rebind(&cell, seq, Some(other));
    cell.fixture.world.attach(active, other);
    while cell.now_us <= first + 2 * TICK_US + SETTLE_US {
        let ended = without_attach(&mut cell, standby);
        assert_ne!(ended, ADVANCED, "an end beside the listed instance");
        assert_eq!(cell.volume(1).live(owner), Some(seq));
    }
    assert!(
        !keeps_first(&cell, seq),
        "a listing kept for another instance"
    );
    cell.fixture.world.detach(active, other);
    let again = cell.now_us;
    let ended = without_attach(&mut cell, standby);
    assert_eq!((ended, cell.volume(1).live(owner)), (SETTLING, Some(seq)));
    let ended = until_ended(&mut cell, standby, seq, without_attach);
    assert_eq!(ended, again + TICK_US + SETTLE_US);
    let held = cell.volume(1);
    let entry = held.event(seq).unwrap();
    assert_eq!(
        (entry.kind, entry.instance),
        (EventKind::Ended, Some(other))
    );
}

/// END-SETTLED for an entry that binds no instance, through the loop: the owner's live entry binds none, both
/// hosts have left the volume, and no attach of the standby is asked in any round. The first listing that
/// shows nobody ends nothing: the step waits `Settling`, the entry stays live and unbound, and the store holds
/// no further commit of the volume's record, in that round and in each one up to the end. The end goes out one
/// tick and one settle time behind the first and binds the instance that the directory lists for the owner.
/// Fails where the loop says of a first listing that it is the later of two for the entry that takes its
/// instance by the lookup.
#[test]
fn an_unbound_owner_s_end_waits_on_its_first_listing_and_binds_its_instance_behind_the_second() {
    let (mut cell, owner, standby) = left_by_both();
    let seq = cell.volume(1).live(owner).unwrap();
    rebind(&cell, seq, None);
    let key = Key::Volume(cell.shard(1).active);
    let commits = |cell: &Cell| cell.store().0.borrow().commit_count(&key);
    let before = (cell.volume(1), commits(&cell));
    let first = first_listing(&mut cell, standby, seq, without_attach);
    let mut ended = None;
    for _ in 0..TICKS {
        assert!(!listed(&cell, standby), "the standby is attached");
        let after = (cell.volume(1), commits(&cell));
        assert_eq!(after, before, "a write of the record ahead of the end");
        let at = cell.now_us;
        if without_attach(&mut cell, standby) == ADVANCED {
            ended = Some(at);
            break;
        }
    }
    assert_eq!(ended, Some(first + TICK_US + SETTLE_US));
    let held = cell.volume(1);
    let entry = held.event(seq).unwrap();
    let own = instance(owner.get());
    assert_eq!((entry.kind, entry.instance), (EventKind::Ended, Some(own)));
    assert_eq!(commits(&cell), before.1 + 1, "one commit of the end");
}

/// The waiting path reads the clock ahead of its keep, as the write does ahead of its write. The standby's
/// nomination has less than one tick of its budget left at the survey, the listing shows neither host, and
/// the clock passes that budget, or the tick's end, behind the reading at the step's entry. The step waits
/// `Moved`, or `Overrun`, and keeps no first listing. Fails where the step keeps its first listing and waits
/// `Settling` by the entry's reading alone: a later nomination of the same target then finds the listing of
/// one that had run out.
#[test]
fn a_nomination_that_runs_out_inside_the_tick_keeps_no_first_listing() {
    let silent_us = super::config::bounds().silent_us();
    let tick_us = super::config::bounds().config().tick_us;
    for (past_us, wanted) in [(1, Reason::Moved), (tick_us, Reason::Overrun)] {
        let (mut cell, owner, standby) = left_by_both();
        let seq = cell.volume(1).live(owner).unwrap();
        let age_us = silent_us - tick_us / 2;
        let mut waited = None;
        for _ in 0..TICKS {
            let entry = nomination(&cell, Some(age_us));
            let survey = cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            let planned = plans_end(&survey, owner);
            if planned {
                let budget_us = silent_us - held_of(&survey, standby) - age_us;
                assert!(budget_us + 1 < tick_us, "{budget_us}");
                cell.stall_us = Some(match past_us {
                    past_us if past_us < tick_us => budget_us + past_us,
                    past_us => past_us,
                });
            }
            let outcomes = cell.actuate(&survey);
            cell.after_actuate();
            leave(&mut cell, standby);
            if planned {
                waited = end_of(&outcomes, owner);
                break;
            }
        }
        assert_eq!(waited, Some(Verdict::Wait(wanted)), "{past_us}");
        assert!(!keeps_first(&cell, seq), "{past_us}: a first listing kept");
        assert_eq!(cell.volume(1).live(owner), Some(seq), "{past_us}");
    }
}

/// A kept listing of an end holds the end's identity and its date. Ten rounds behind the first listing, each
/// listing shows one more instance that is not the owner's, so none of them starts the pair again. The loop
/// holds the one kept listing and none of those instances with it. Fails where the kept listing of an end
/// gathers each instance that a listing shows, as the kept listing of a release does for its mark.
#[test]
fn a_kept_listing_of_an_end_gathers_no_instance_that_a_later_listing_shows() {
    let (mut cell, owner, standby) = left_by_both();
    let seq = cell.volume(1).live(owner).unwrap();
    first_listing(&mut cell, standby, seq, plain);
    let record = cell.shard(1);
    let key = (record.shard, record.active, seq);
    for round in 0..10 {
        let shown = format!("i-{round:017x}");
        let rows = listing_with(&cell, |ids| ids.push(shown));
        round_over(&mut cell, standby, Some(rows));
        assert_eq!(cell.volume(1).live(owner), Some(seq));
    }
    let kept = cell.zone.clean.get(&key).expect("the first listing");
    assert_eq!(kept.sightings(), 0);
}

/// A survey drops a first listing whether or not its plan is carried out, and a survey that reads no records of
/// the shard judges by the standby's report alone. Twelve rounds behind the first listing one survey is taken
/// and its actuation thrown away. Where it reads the records and the standby's report carries no nomination,
/// the listing is dropped. Where it reads no records of the shard, it drops the listing for a report it read
/// that carries no nomination, and keeps it for a report that nominates and for a report it did not read. A
/// dropped listing is kept anew by the next round, and the end goes out one tick and one settle time behind
/// that round; a listing kept under a standing nomination ends the attach one tick and one settle time behind
/// its own round.
/// Fails where the listing is dropped at the end's step alone, and where a survey with no records of the shard
/// keeps a listing whose standby said at that survey that it nominates no longer.
#[test]
fn a_survey_whose_plan_is_not_carried_out_judges_a_first_listing_as_one_that_is() {
    use super::actuate::shard;
    let rows = [
        ("report", true, false, true, false),
        ("no records, report", false, false, true, false),
        ("no records, nomination", false, true, true, true),
        ("no records, no report", false, true, false, true),
    ];
    for (row, records, nominates, reported, kept) in rows {
        let (mut cell, owner, standby) = left_by_both();
        let seq = cell.volume(1).live(owner).unwrap();
        let first = first_listing(&mut cell, standby, seq, plain);
        for _ in 0..12 {
            assert_eq!(plain(&mut cell, standby), SETTLING, "{row}");
        }
        assert!(keeps_first(&cell, seq), "{row}: the first listing");
        if !records {
            cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
        }
        if !reported {
            cell.fixture.world.faults.reports.insert(standby);
        }
        match nominates {
            true => discarded_survey(&mut cell, standby),
            false => {
                let _ = cell.survey();
                cell.now_us += TICK_US;
            }
        }
        cell.faults.borrow_mut().unread = None;
        cell.fixture.world.faults.reports.clear();
        assert_eq!(keeps_first(&cell, seq), kept, "{row}");
        let again = cell.now_us;
        let ended = until_ended(&mut cell, standby, seq, plain);
        let wanted = match kept {
            true => first + TICK_US + SETTLE_US,
            false => again + TICK_US + SETTLE_US,
        };
        // Behind a report that one survey could not read, the next survey measures no gap between the
        // standby's reports and drops the listing by its own reading, so that row asks no time of the end.
        if reported {
            assert_eq!(ended, wanted, "{row}");
        }
    }
}
