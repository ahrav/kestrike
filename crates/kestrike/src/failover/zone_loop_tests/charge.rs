//! The tests require the planner and `Reconciler::reserve` to credit the same standby entries within a tick. A census
//! entry charges its host one attachment until that host's report lists the entry's shard in the standby role on the
//! active volume of the shard record the survey read, or until the loop reads the host's gauge as counting its
//! enrolled attach of that volume (GAUGE-COUNTS in `zone_loop::credit`).

use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{ShardRecord, VolumeId};
use crate::failover::report::tests::bare;
use crate::failover::report::{Gauge, RecordedRole, VolumeEntry};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::standbys::{Entry, Refusal};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::directory::Color;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::net::ownership::ShardGeneration;
use crate::storage::store::{Key, Outcome as Written, Store, Write};

use super::actuate::{census_of, shard, stored};
use super::observe::{Fixture, S, START, ZONE, volume};
use super::survey::{designate_attached, roomy_fixture, state_of};

fn fixture() -> Fixture {
    let mut fixture = roomy_fixture(3, 2);
    fixture.headroom.attachments = Gauge::known(1, 2);
    let listing = fixture.listing.as_mut().unwrap();
    for entry in &mut listing.hosts {
        entry.placement.color = Color(u16::from(entry.host == host(1)));
    }
    fixture
}

fn standby(number: u32, volume: VolumeId) -> VolumeEntry {
    VolumeEntry {
        shard: shard(number),
        ..bare(volume.as_str(), RecordedRole::Standby)
    }
}

fn old() -> VolumeId {
    VolumeId::new("vol-0f").unwrap()
}

fn survey(fixture: &mut Fixture, now_us: u64, listed: &[VolumeEntry]) -> Survey {
    for number in 1..=fixture.hosts {
        let entries = if number == 1 { listed } else { &[] };
        fixture.publish(number, entries);
    }
    let directory = Ok(fixture.directory());
    (fixture.zone).survey(directory, &mut fixture.world, now_us)
}

fn warmed(fixture: &mut Fixture, listed: &[VolumeEntry]) -> Survey {
    for tick in 0..12 {
        survey(fixture, START + tick * 10 * S, listed);
    }
    let surveyed = survey(fixture, START + 120 * S, listed);
    assert!(!surveyed.plan().holds.warm_up);
    surveyed
}

fn reserves(survey: &Survey) -> Vec<u32> {
    let reserve = |step: &Step| match *step {
        Step::Reserve {
            shard, host: held, ..
        } if held == host(1) => Some(shard.get()),
        _ => None,
    };
    survey.plan().steps.iter().filter_map(reserve).collect()
}

fn actuated(fixture: &mut Fixture, survey: &Survey) -> Vec<(u32, Verdict)> {
    let gate = StandbyGate::qualified();
    let outcomes = (fixture.zone).actuate(&gate, survey, START + 120 * S, &mut fixture.world);
    let reserved = |outcome: &Outcome| match outcome.step {
        Step::Reserve { shard, .. } => Some((shard.get(), outcome.verdict)),
        _ => None,
    };
    outcomes.unwrap().iter().filter_map(reserved).collect()
}

fn commit(fixture: &Fixture, key: Key, value: Vec<u8>) {
    let mut store = fixture.store.clone();
    let held = store.0.borrow().current(&key).map(|item| item.version);
    let write = match held {
        Some(expect) => Write::Exact { expect, value },
        None => Write::Create(value),
    };
    assert!(matches!(store.write(&key, &write), Written::Committed(_)));
}

fn written_by_another(fixture: &Fixture, number: u32, entry: Entry) {
    let census = crate::failover::standbys::tests::listing(ZONE, shard(number), entry);
    let value = crate::failover::records::Record::encode(&census);
    commit(fixture, Key::Standbys(ZONE), value);
}

fn entry_of(fixture: &Fixture, number: u32, raised: u64) -> Entry {
    let record: ShardRecord = stored(&fixture.store, Key::Shard(shard(number)));
    let mut target = Target::of(&record);
    target.generation = ShardGeneration::new(target.generation.get() + raised).unwrap();
    Entry {
        target,
        host: host(1),
    }
}

fn headroom() -> Verdict {
    Verdict::Wait(Reason::Population(Refusal::Headroom))
}

#[test]
fn two_reservations_on_one_tick_credit_a_standby_entry_only_on_the_active_volume() {
    for (listed, expected) in [(volume(1), vec![1, 2]), (old(), vec![1])] {
        let case = format!("{listed:?}");
        let mut fixture = fixture();
        let survey = warmed(&mut fixture, &[standby(1, listed)]);
        assert_eq!(reserves(&survey), expected, "{case}");
        if expected.len() == 1 {
            let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
            assert_eq!(state_of(survey.plan(), 2), refused, "{case}");
        }
        let verdicts = actuated(&mut fixture, &survey);
        let advanced: Vec<_> = expected.iter().map(|&n| (n, Verdict::Advance)).collect();
        assert_eq!(verdicts, advanced, "{case}");
        let census = census_of(&fixture.store).unwrap();
        assert_eq!(census.len(), expected.len(), "{case}");
    }
}

#[test]
fn a_census_reread_after_another_reconciler_acted_credits_only_the_surveyed_active_volume() {
    let cases = [
        (volume(1), 0, true),
        (old(), 0, false),
        (volume(1), 1, false),
    ];
    for (listed, raised, admitted) in cases {
        let case = format!("{listed:?} raised {raised}");
        let mut fixture = fixture();
        let listed = [standby(1, listed)];
        for tick in 0..12 {
            survey(&mut fixture, START + tick * 10 * S, &listed);
        }
        // The planning survey is the loop's first reading of host 1's enrolled attach, so GAUGE-COUNTS credits
        // nothing yet and the report's entry alone decides.
        designate_attached(&fixture, 1, host(1));
        let survey = survey(&mut fixture, START + 120 * S, &listed);
        assert!(!survey.plan().holds.warm_up, "{case}");
        assert_eq!(reserves(&survey), [2], "{case}");
        let entry = entry_of(&fixture, 1, raised);
        written_by_another(&fixture, 1, entry);
        let verdicts = actuated(&mut fixture, &survey);
        let expected = if admitted {
            Verdict::Advance
        } else {
            headroom()
        };
        assert_eq!(verdicts, [(2, expected)], "{case}");
        let census = census_of(&fixture.store).unwrap();
        assert_eq!(census.slot(shard(1)), Some(entry), "{case}");
        assert_eq!(census.slot(shard(2)).is_some(), admitted, "{case}");
    }
}

#[test]
fn the_planner_and_reserve_credit_the_same_standby_entries_on_one_tick() {
    let cases = [
        (volume(1), false, true),
        (old(), false, false),
        (volume(1), true, false),
    ];
    for (listed, unread, admitted) in cases {
        let case = format!("{listed:?} unread {unread}");
        let mut fixture = fixture();
        let listed = [standby(1, listed)];
        for tick in 0..12 {
            survey(&mut fixture, START + tick * 10 * S, &listed);
        }
        // The planning survey is the loop's first reading of host 1's enrolled attach, so GAUGE-COUNTS credits
        // nothing yet and the report's entry alone decides.
        designate_attached(&fixture, 1, host(1));
        written_by_another(&fixture, 1, entry_of(&fixture, 1, 0));
        if unread {
            commit(&fixture, Key::Shard(shard(1)), vec![0xff; 8]);
        }
        let survey = survey(&mut fixture, START + 120 * S, &listed);
        assert!(!survey.plan().holds.warm_up, "{case}");
        let view = survey.observation().zone.as_ref().unwrap();
        assert_eq!(view.shards[0].records.is_err(), unread, "{case}");
        let expected: Vec<u32> = if admitted { vec![2] } else { Vec::new() };
        assert_eq!(reserves(&survey), expected, "{case}");
        if !admitted {
            let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
            assert_eq!(state_of(survey.plan(), 2), refused, "{case}");
        }
        let verdicts = actuated(&mut fixture, &survey);
        let advanced: Vec<_> = expected.iter().map(|&n| (n, Verdict::Advance)).collect();
        assert_eq!(verdicts, advanced, "{case}");
    }
}

/// Host 1 holds the census entry of shard 2, which its report lists in the standby role on shard 2's active volume,
/// and has one attachment slot free, which the plan reserves for shard 1. The survey then holds its shards in
/// descending order, an order `ZoneLoop::observe` never builds, and the Reserve step still credits the entry.
#[test]
fn the_planner_and_reserve_credit_the_same_standby_entries_under_any_shard_order() {
    let mut fixture = fixture();
    designate_attached(&fixture, 2, host(1));
    written_by_another(&fixture, 2, entry_of(&fixture, 2, 0));
    let mut survey = warmed(&mut fixture, &[standby(2, volume(2))]);
    assert_eq!(reserves(&survey), [1]);
    let view = survey.edit().observation.zone.as_mut().unwrap();
    view.shards.reverse();
    let descending: Vec<u32> = view.shards.iter().map(|held| held.shard.get()).collect();
    assert_eq!(descending, [2, 1]);
    assert_eq!(actuated(&mut fixture, &survey), [(1, Verdict::Advance)]);
}

const REFUSED: (ShardState, Option<Blocker>) = (ShardState::NoCandidate, Some(Blocker::Headroom));

/// One survey at `now_us` over reports with an empty entry list, then its actuation: the shards the plan
/// reserves on host 1, shard 2's row and the reservation verdicts.
fn round(
    fixture: &mut Fixture,
    now_us: u64,
) -> (Vec<u32>, (ShardState, Option<Blocker>), Vec<Verdict>) {
    let survey = survey(fixture, now_us, &[]);
    let gate = StandbyGate::qualified();
    let outcomes = (fixture.zone).actuate(&gate, &survey, now_us, &mut fixture.world);
    let reserved = |outcome: &Outcome| matches!(outcome.step, Step::Reserve { .. });
    let verdicts = outcomes.unwrap().into_iter().filter(reserved);
    (
        reserves(&survey),
        state_of(survey.plan(), 2),
        verdicts.map(|outcome| outcome.verdict).collect(),
    )
}

/// GAUGE-COUNTS: host 1's gauge reads one of two slots used, by its attach of shard 1's volume, and its reports
/// hold an empty entry list. The loop first reads the attach live and enrolled at 120 s. Shard 1's census entry
/// is owed on the four surveys whose report it took less than 40 s behind that reading, the fresh window of 30 s
/// and one report period, and is credited from 160 s, where the plan and the reservation give host 1's free slot
/// to shard 2.
#[test]
fn a_held_standby_attach_with_no_report_entry_leaves_the_last_slot_free_for_a_second_role() {
    let mut fixture = fixture();
    for tick in 0..12 {
        survey(&mut fixture, START + tick * 10 * S, &[]);
    }
    designate_attached(&fixture, 1, host(1));
    written_by_another(&fixture, 1, entry_of(&fixture, 1, 0));
    for at in 12..16 {
        let owed = round(&mut fixture, START + at * 10 * S);
        assert_eq!(owed, (vec![], REFUSED, vec![]), "{at}0 s");
    }
    let credited = round(&mut fixture, START + 160 * S);
    assert_eq!(credited.0, [2]);
    assert_eq!(credited.2, [Verdict::Advance]);
    assert!(census_of(&fixture.store).unwrap().slot(shard(2)).is_some());
}

/// A census entry of host 1 whose attach the volume record does not show live and enrolled stays owed, however
/// long the loop has read it: with no attach entry, and with a live attach whose pair is not enrolled.
#[test]
fn a_reservation_whose_attach_is_not_live_and_enrolled_is_still_owed() {
    for enrolls in [None, Some(false)] {
        let mut fixture = fixture();
        for tick in 0..12 {
            survey(&mut fixture, START + tick * 10 * S, &[]);
        }
        if enrolls == Some(false) {
            super::survey::designate_unenrolled(&fixture, 1, host(1));
        }
        written_by_another(&fixture, 1, entry_of(&fixture, 1, 0));
        for at in 12..30 {
            let owed = round(&mut fixture, START + at * 10 * S);
            assert_eq!(owed, (vec![], REFUSED, vec![]), "{enrolls:?}: {at}0 s");
        }
    }
}

/// Host 1's limit is one attachment. Its reports read none used for 10 s behind the loop's first reading of its
/// enrolled attach of shard 1's volume, a gauge sampled ahead of the attachment, and one used from then on. The
/// entry is owed while the stale gauge stands, so shard 2 takes no reservation on host 1 at any tick.
#[test]
fn a_gauge_sampled_before_the_attach_became_live_admits_no_role_too_many() {
    let mut fixture = fixture();
    fixture.headroom.attachments = Gauge::known(0, 1);
    for tick in 0..12 {
        survey(&mut fixture, START + tick * 10 * S, &[]);
    }
    designate_attached(&fixture, 1, host(1));
    written_by_another(&fixture, 1, entry_of(&fixture, 1, 0));
    for at in 12..30 {
        if at == 14 {
            fixture.headroom.attachments = Gauge::known(1, 1);
        }
        let full = round(&mut fixture, START + at * 10 * S);
        assert_eq!(full, (vec![], REFUSED, vec![]), "{at}0 s");
    }
    assert_eq!(census_of(&fixture.store).unwrap().slot(shard(2)), None);
}

#[test]
fn the_control_that_credits_an_attach_under_a_gauge_of_any_age_admits_one_role_too_many() {
    use crate::failover::zone_loop::credit::GAUGE_UNORDERED;
    let mut fixture = fixture();
    fixture.headroom.attachments = Gauge::known(0, 1);
    for tick in 0..12 {
        survey(&mut fixture, START + tick * 10 * S, &[]);
    }
    designate_attached(&fixture, 1, host(1));
    written_by_another(&fixture, 1, entry_of(&fixture, 1, 0));
    GAUGE_UNORDERED.set(true);
    let planted = round(&mut fixture, START + 120 * S);
    GAUGE_UNORDERED.set(false);
    assert_eq!(
        (planted.0, planted.2),
        (vec![2], vec![Verdict::Advance]),
        "the planted credit under a gauge sampled ahead of the attach admits one role too many"
    );
}
