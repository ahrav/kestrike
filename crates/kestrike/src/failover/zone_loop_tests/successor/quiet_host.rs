//! Cases of QUIET-HOST and REPORTS-WHOLE: a named standby whose host sends no report beside an instance that the
//! listing shows running with its status checks passing, and beside an owner that reads live.

use super::*;
use crate::failover::records::ShardRecord;
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::observe::Reports;
use crate::storage::store::Key;

const SECOND: u64 = super::super::observe::S;
const UNKNOWN: (ShardState, Option<Blocker>) =
    (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));

/// Shard 1's standby is named and waits, and its host has sent its last report: the cell, that standby and the
/// loop time of the survey that accepted the report.
fn quieted(hosts: u64) -> (Cell, Host, u64) {
    let mut cell = designated(hosts);
    for _ in 0..3 {
        tick(&mut cell);
    }
    let standby = cell.shard(1).standby.unwrap();
    let last_us = cell.now_us - 10 * SECOND;
    cell.silent.push(standby.get());
    (cell, standby, last_us)
}

/// Ticks until a survey plans a reservation, `ticks` times at most: that survey's loop time and the host.
fn reserved(cell: &mut Cell, ticks: usize) -> Option<(u64, Host)> {
    for _ in 0..ticks {
        let at_us = cell.now_us;
        let (survey, ..) = tick(cell);
        let steps = kinds(&survey);
        if let Some(&(_, host)) = steps.iter().find(|(kind, _)| *kind == "reserve") {
            return Some((at_us, host));
        }
    }
    None
}

fn reports_of(cell: &Cell, survey: &Survey) -> Reports {
    Reports::of(survey.observation(), cell.bounds.fresh_us())
}

/// REPORTS-WHOLE over the zone double of twelve hosts: whole while every host reports, whole beside the one host
/// that falls silent, in doubt on the survey of one unanswered read, in doubt beside a second silent host, whole
/// again once that host reads lost by its ended instance, and in doubt under an outage of every read. A predicate
/// that asked the reads' answers alone would read the second silent host whole, and one that counted every
/// silent host would read a lost host as a doubt.
#[test]
fn the_report_source_reads_whole_beside_one_silent_host_and_in_doubt_under_a_partial_and_a_full_outage()
 {
    let mut cell = designated(12);
    let record = cell.shard(1);
    let standby = record.standby.unwrap();
    let apart = |other: &Host| *other != record.owner && *other != standby;
    let others: Vec<Host> = (1..=12).map(host).filter(apart).collect();
    let (survey, ..) = tick(&mut cell);
    assert_eq!(reports_of(&cell, &survey), Reports::Whole);
    cell.silent.push(standby.get());
    let mut read = Reports::Whole;
    for _ in 0..5 {
        let (survey, ..) = tick(&mut cell);
        read = reports_of(&cell, &survey);
    }
    assert_eq!(read, Reports::Beside(standby), "one host's silence");
    assert!(read.whole_beside(standby) && !read.whole_beside(others[0]));
    cell.fixture.world.faults.reports.insert(others[0]);
    let (survey, ..) = tick(&mut cell);
    assert_eq!(
        reports_of(&cell, &survey),
        Reports::Doubted,
        "an unanswered read"
    );
    cell.fixture.world.faults.reports.clear();
    let (survey, ..) = tick(&mut cell);
    assert_eq!(reports_of(&cell, &survey), Reports::Beside(standby));
    cell.silent.push(others[1].get());
    for _ in 0..5 {
        let (survey, ..) = tick(&mut cell);
        read = reports_of(&cell, &survey);
    }
    assert_eq!(read, Reports::Doubted, "a second silent host");
    assert!(!read.whole_beside(standby));
    cell.lose(others[1].get());
    let mut lost = false;
    for _ in 0..60 {
        let (survey, ..) = tick(&mut cell);
        read = reports_of(&cell, &survey);
        lost = verdict_of(&survey, others[1]) == HostEvidence::Lost;
        if lost {
            break;
        }
    }
    assert!(lost, "the ended instance reads lost");
    assert_eq!(read, Reports::Beside(standby), "a lost host is no doubt");
    let every = (1..=12).map(host);
    cell.fixture.world.faults.reports.extend(every);
    let (survey, ..) = tick(&mut cell);
    assert_eq!(
        reports_of(&cell, &survey),
        Reports::Doubted,
        "a full outage"
    );
}

/// The deadline. The standby's host sends its last report and its instance stays healthy. The row reads
/// `Protected` inside the fresh window, then `StandbyUnknown`, and the first survey more than the bound behind
/// that report reserves another host; the record, the attach and the designation follow, and the silent host
/// keeps its attach. A rule that waits for a report of the silent host to cross the bound reserves nothing.
#[test]
fn a_standby_on_a_silent_host_beside_a_healthy_instance_is_succeeded_at_the_bound_on_the_loop_s_clock()
 {
    let (mut cell, quiet, last_us) = quieted(6);
    let record = cell.shard(1);
    let bound_us = cell.bounds.standby_silent_us();
    let mut rows = Vec::new();
    let (at_us, successor) = loop {
        let at_us = cell.now_us;
        let (survey, named, slot) = tick(&mut cell);
        let steps = kinds(&survey);
        if let [("reserve", to)] = steps[..] {
            assert_eq!((named, slot), (Some(quiet), Some(to)));
            assert_eq!(state_of(survey.plan(), 1).1, NAMES_SILENT);
            break (at_us, to);
        }
        assert_eq!((steps, named, slot), (vec![], Some(quiet), Some(quiet)));
        rows.push(state_of(survey.plan(), 1));
        assert!(rows.len() < 30, "no reservation: {rows:?}");
    };
    let behind_us = at_us - last_us;
    assert!(
        behind_us > bound_us && behind_us - 10 * SECOND <= bound_us,
        "{behind_us}"
    );
    assert!(successor != quiet && successor != record.owner);
    assert_eq!(
        (rows.first(), rows.last()),
        (Some(&PROTECTED), Some(&UNKNOWN))
    );
    let mut steps = Vec::new();
    for _ in 0..3 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(slot, Some(successor));
        steps.push((kinds(&survey), named));
    }
    assert_eq!(
        steps,
        [
            (vec![("record", successor)], Some(quiet)),
            (vec![("attach", successor)], Some(quiet)),
            (vec![("designate", successor)], Some(successor)),
        ]
    );
    for at in 0..20 {
        let (survey, named, _) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!((kinds(&survey), named), (vec![], Some(successor)));
    }
    let volume = cell.volume(1);
    assert!(volume.enrolled(quiet).is_some(), "the rule ends no attach");
    assert_eq!(volume.live_hosts().count(), 3);
}

/// A full and a partial outage of the reports each move no standby. The standby's host is silent throughout.
/// For 200 s the source leaves every read unanswered, leaves the reads of two other hosts unanswered, or
/// answers two other hosts with nothing new. No survey of those 200 s plans a step, and the reservation comes
/// more than the bound behind the last such survey. A rule that read the standby's own silence alone would
/// reserve at the bound, inside the outage of the other hosts.
#[test]
fn a_full_and_a_partial_outage_of_the_reports_move_no_standby_and_the_bound_counts_behind_them() {
    for outage in ["every read", "two reads", "two silent hosts"] {
        let (mut cell, quiet, _) = quieted(12);
        let record = cell.shard(1);
        let bound_us = cell.bounds.standby_silent_us();
        let apart = |other: &Host| *other != record.owner && *other != quiet;
        let others: Vec<Host> = (1..=12).map(host).filter(apart).collect();
        match outage {
            "every read" => {
                let every = (1..=12).map(host);
                cell.fixture.world.faults.reports.extend(every);
            }
            "two reads" => (cell.fixture.world.faults.reports).extend([others[0], others[1]]),
            _ => cell.silent.extend([others[0].get(), others[1].get()]),
        }
        for at in 0..20 {
            let (survey, named, slot) = tick(&mut cell);
            let read = (kinds(&survey), named, slot);
            let stands = (vec![], Some(quiet), Some(quiet));
            assert_eq!(read, stands, "{outage}: tick {at}");
        }
        let ended_us = cell.now_us - 10 * SECOND;
        cell.fixture.world.faults.reports.clear();
        cell.silent.retain(|&silent| silent == quiet.get());
        let reserved = reserved(&mut cell, 14);
        let (at_us, successor) = reserved.expect("a reservation behind the outage");
        assert!(at_us - ended_us > bound_us, "{outage}: {at_us} {ended_us}");
        assert!(successor != quiet && successor != record.owner, "{outage}");
    }
}

/// The return ahead of the reservation. The host is silent for 50 s and reports again: no survey plans a step
/// and the row reads `Protected`. A second silence takes the whole bound from its own last report. A clock
/// that an accepted report did not end would reserve inside the second silence's bound.
#[test]
fn a_report_ahead_of_the_reservation_ends_the_silence_and_a_second_silence_takes_its_own_bound() {
    let (mut cell, quiet, _) = quieted(6);
    let bound_us = cell.bounds.standby_silent_us();
    for at in 0..5 {
        let (survey, named, slot) = tick(&mut cell);
        let read = (kinds(&survey), named, slot);
        assert_eq!(read, (vec![], Some(quiet), Some(quiet)), "tick {at}");
    }
    cell.silent.clear();
    for at in 0..6 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(quiet), Some(quiet))
        );
    }
    let last_us = cell.now_us - 10 * SECOND;
    cell.silent.push(quiet.get());
    let (at_us, _) = reserved(&mut cell, 14).expect("a reservation behind the second silence");
    let behind_us = at_us - last_us;
    assert!(
        behind_us > bound_us && behind_us - 10 * SECOND <= bound_us,
        "{behind_us}"
    );
}

/// The return between the reservation and the designation: the reserved host's enrollment goes on to its
/// designation, so no reservation stands with no designation behind it, and the standby keeps the role until
/// then. The return behind the designation: the host that lost the role takes none back, the plan holds no step
/// for it, and the takeover's own check refuses it the record.
#[test]
fn a_host_that_returns_behind_the_reservation_or_the_designation_takes_no_role_back() {
    let (mut cell, quiet, _) = quieted(6);
    let (_, successor) = reserved(&mut cell, 14).expect("a reservation at the bound");
    assert_eq!(cell.shard(1).standby, Some(quiet));
    cell.silent.clear();
    let mut designated = false;
    for at in 0..8 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(slot, Some(successor), "tick {at}");
        designated = kinds(&survey).contains(&("designate", successor));
        if designated {
            assert_eq!(named, Some(successor));
            break;
        }
        assert_eq!(named, Some(quiet), "tick {at}");
    }
    assert!(designated, "the reservation reaches its designation");
    for at in 0..20 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        let read = (kinds(&survey), named, slot);
        assert_eq!(
            read,
            (vec![], Some(successor), Some(successor)),
            "tick {at}"
        );
    }
    let record = cell.shard(1);
    let taken = crate::failover::flip::taken_over(&record, Target::of(&record), quiet);
    assert!(taken.is_err(), "{taken:?}");
    assert!(cell.volume(1).enrolled(quiet).is_some());
}

/// A silent standby that wakes in the middle of a takeover. The census entry has moved to the reserved host and
/// the record still names the silent standby when the owner is lost. The standby wakes and its takeover commits
/// by the record's exact-version write; the reserved host's entry stands at the earlier target, and the loop
/// names a standby for the new tenure. A designation that the moved entry authorized over the takeover's write
/// would leave two hosts in the owner's place.
#[test]
fn a_silent_standby_that_wakes_takes_the_shard_over_behind_the_moved_entry() {
    let (mut cell, quiet, _) = quieted(12);
    let before = cell.shard(1);
    let (_, successor) = reserved(&mut cell, 14).expect("a reservation at the bound");
    assert_eq!(cell.shard(1).standby, Some(quiet));
    cell.lose(before.owner.get());
    cell.silent.retain(|&silent| silent != quiet.get());
    let mut client = super::super::actuate::owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    let target = Target::of(read.value());
    client.take_over(&read, target, quiet).unwrap();
    let taken = cell.shard(1);
    assert_eq!((taken.owner, taken.standby), (quiet, None));
    let moved = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
    let moved = moved.map(|slot| (slot.host, slot.target));
    assert_eq!(moved, Some((successor, target)));
    cell.run_until(40, Cell::designated);
    let next = cell.shard(1);
    assert_eq!(next.owner, quiet);
    let named = next.standby.unwrap();
    assert!(named != quiet && named != before.owner, "{named:?}");
}

/// The owner's loss inside the bound and ahead of the designation stays with a person: no survey behind the
/// loss reserves or designates, the silent standby stays named, and the row reads `StandbyUnknown` with
/// `LossUnconfirmed`. A rule that took the hand of a lost owner would move the role while a takeover of the
/// named standby may still be under way.
#[test]
fn an_owner_lost_inside_the_bound_or_ahead_of_the_designation_moves_no_role() {
    for reserved_first in [false, true] {
        let (mut cell, quiet, _) = quieted(12);
        let owner = cell.shard(1).owner;
        let slot = match reserved_first {
            true => {
                reserved(&mut cell, 14)
                    .expect("a reservation at the bound")
                    .1
            }
            false => {
                for _ in 0..3 {
                    tick(&mut cell);
                }
                quiet
            }
        };
        cell.lose(owner.get());
        let mut row = PROTECTED;
        for at in 0..30 {
            let (survey, named, held) = tick(&mut cell);
            let steps = kinds(&survey);
            let moves = |step: &(&str, Host)| step.0 == "reserve" || step.0 == "designate";
            assert!(
                !steps.iter().any(moves),
                "{reserved_first}: {at}: {steps:?}"
            );
            assert_eq!((named, held), (Some(quiet), Some(slot)), "tick {at}");
            row = state_of(survey.plan(), 1);
        }
        assert_eq!(row, UNKNOWN, "reserved first {reserved_first}");
    }
}

/// The owner's loss behind the designation: the successor is the named standby, takes the shard over and gets a
/// standby of its own, and the silent host is named in no role.
#[test]
fn an_owner_lost_behind_the_designation_is_taken_over_by_the_successor() {
    let (mut cell, quiet, _) = quieted(12);
    let owner = cell.shard(1).owner;
    let (_, successor) = reserved(&mut cell, 14).expect("a reservation at the bound");
    cell.run_until(8, |cell| cell.shard(1).standby == Some(successor));
    cell.lose(owner.get());
    for _ in 0..3 {
        tick(&mut cell);
    }
    assert_eq!(take_over(&cell, 1), successor);
    cell.run_until(40, Cell::designated);
    let taken = cell.shard(1);
    assert_eq!(taken.owner, successor);
    let named = taken.standby.unwrap();
    assert!(named != quiet && named != owner, "{named:?}");
}

/// A restart of the loop inside the silence: the new loop counts the whole bound from its own first survey. A
/// clock carried in the host's reports would reserve on the new loop's first plan.
#[test]
fn a_new_loop_waits_the_whole_bound_from_its_first_survey() {
    let (mut cell, quiet, _) = quieted(6);
    let bound_us = cell.bounds.standby_silent_us();
    for _ in 0..8 {
        tick(&mut cell);
    }
    cell.restart();
    let restarted_us = cell.now_us;
    let (at_us, successor) = reserved(&mut cell, 20).expect("a reservation of the new loop");
    assert!(at_us - restarted_us > bound_us, "{at_us} {restarted_us}");
    assert!(successor != quiet);
    assert_eq!(cell.shard(1).standby, Some(quiet));
}

/// No free attach. The volume holds the owner's attach, that of an earlier standby whose process is stopped, and
/// the named standby's, whose host falls silent. In a zone of three hosts no host can take the role: the row
/// names the silent standby from the bound on, no survey plans a step and every attach stays. In a zone of nine
/// the capacity end ends the earlier standby's attach by its recorded step, a waiting host takes the role, and
/// the silent host keeps its attach. A rule that took the silent host's own attach back would end the attach of
/// a host that may still run its standby.
#[test]
fn a_full_volume_keeps_the_blocker_visible_and_the_silent_host_s_attach() {
    for hosts in [3, 9] {
        let (mut cell, first, second) = succeeding(hosts);
        cell.run_until(10, |cell| cell.shard(1).standby == Some(second));
        let owner = cell.shard(1).owner;
        let live = |cell: &Cell| cell.volume(1).live_hosts().collect::<Vec<_>>();
        assert_eq!(live(&cell), [owner, first, second], "{hosts}");
        for _ in 0..3 {
            tick(&mut cell);
        }
        let last_us = cell.now_us - 10 * SECOND;
        let bound_us = cell.bounds.standby_silent_us();
        cell.silent.push(second.get());
        let silenced = (ShardState::StandbySilent, NAMES_SILENT);
        let mut ended = None;
        let mut rows = Vec::new();
        for at in 0..40 {
            let at_us = cell.now_us;
            let (survey, named, _) = tick(&mut cell);
            let steps = kinds(&survey);
            rows.push(state_of(survey.plan(), 1));
            if hosts == 3 {
                assert_eq!((steps, named), (vec![], Some(second)), "tick {at}");
                continue;
            }
            if steps.is_empty() {
                assert_eq!(named, Some(second), "tick {at}");
                continue;
            }
            assert_eq!(steps, [("end", first)], "tick {at}");
            assert_eq!(rows[at].1, NAMES_SILENT, "tick {at}");
            ended = Some(at_us);
            break;
        }
        if hosts == 3 {
            assert_eq!(rows[39], silenced, "{:?}", &rows[..12]);
            assert!(!rows[..9].contains(&silenced), "{:?}", &rows[..12]);
            assert_eq!(live(&cell), [owner, first, second]);
            continue;
        }
        let ended_us = ended.expect("the capacity end behind the bound");
        assert!(ended_us - last_us > bound_us, "{ended_us} {last_us}");
        let succeeded = |cell: &Cell| {
            let named = cell.shard(1).standby;
            named.is_some_and(|named| named != first && named != second)
        };
        cell.run_until(8, succeeded);
        let third = cell.shard(1).standby.unwrap();
        assert_eq!(live(&cell), [owner, second, third]);
        assert!(cell.volume(1).enrolled(second).is_some());
    }
}

/// A doubt behind the reservation pauses the successor. The successor is reserved, attached and enrolled, and
/// its report holds its wait entry. On the tick that would designate it one bystander's read goes unanswered, on
/// the next the silent standby's alone, on the third every host's. No survey of the three writes the census or
/// designates, and the designation comes more than the bound behind the first whole survey. A plan that reads
/// an unknown standby as displaced beside a live owner alone designates in the middle of the outage.
#[test]
fn a_doubt_behind_the_reservation_pauses_the_successor_until_the_bound_has_run_once_more() {
    let (mut cell, quiet, _) = quieted(12);
    let record = cell.shard(1);
    let bound_us = cell.bounds.standby_silent_us();
    let (_, successor) = reserved(&mut cell, 14).expect("a reservation at the bound");
    for _ in 0..2 {
        tick(&mut cell);
    }
    assert!(cell.volume(1).enrolled(successor).is_some());
    let apart = |other: &Host| ![record.owner, quiet, successor].contains(other);
    let bystander = (1..=12).map(host).find(apart).unwrap();
    let every: Vec<Host> = (1..=12).map(host).collect();
    let census = census_of(cell.store());
    for (at, unanswered) in [vec![bystander], vec![quiet], every]
        .into_iter()
        .enumerate()
    {
        cell.fixture.world.faults.reports.clear();
        cell.fixture.world.faults.reports.extend(unanswered);
        let (survey, named, slot) = tick(&mut cell);
        let steps = kinds(&survey);
        assert!(!steps.contains(&("designate", successor)), "tick {at}");
        assert_eq!((named, slot), (Some(quiet), Some(successor)), "tick {at}");
        assert_eq!(census_of(cell.store()), census, "tick {at}: a census write");
    }
    let doubted_us = cell.now_us - 10 * SECOND;
    cell.fixture.world.faults.reports.clear();
    let mut designated = None;
    for at in 0..16 {
        let at_us = cell.now_us;
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(slot, Some(successor), "tick {at}");
        if kinds(&survey).contains(&("designate", successor)) {
            assert_eq!(named, Some(successor));
            designated = Some(at_us);
            break;
        }
        assert_eq!(named, Some(quiet), "tick {at}");
    }
    let designated_us = designated.expect("the designation behind the doubt");
    let whole_us = doubted_us + 10 * SECOND;
    assert!(
        designated_us - whole_us > bound_us,
        "{designated_us} {whole_us}"
    );
}

/// REPORTS-WHOLE reads a reply that says nothing new about its host as a doubt. Beside one silent host, a
/// bystander whose last report is still fresh answers bytes that the reader refuses, and then answers that it
/// holds no report: each survey reads in doubt. A bystander that answers its last accepted bytes again is the
/// silence itself, and the survey reads whole beside the silent host. A predicate that asks only whether each
/// read answered reads all three whole.
#[test]
fn a_refused_reply_and_a_missing_report_of_a_host_the_loop_holds_put_the_source_in_doubt() {
    let mut cell = designated(12);
    let record = cell.shard(1);
    let standby = record.standby.unwrap();
    let apart = |other: &Host| *other != record.owner && *other != standby;
    let bystander = (1..=12).map(host).find(apart).unwrap();
    cell.silent.push(standby.get());
    let mut read = Reports::Whole;
    for _ in 0..5 {
        let (survey, ..) = tick(&mut cell);
        read = reports_of(&cell, &survey);
    }
    assert_eq!(read, Reports::Beside(standby));
    cell.silent.push(bystander.get());
    let (survey, ..) = tick(&mut cell);
    let repeated = reports_of(&cell, &survey);
    assert_eq!(repeated, Reports::Beside(standby), "the last bytes again");
    cell.fixture.world.reports.insert(bystander, vec![0x5a; 64]);
    let (survey, ..) = tick(&mut cell);
    assert_eq!(
        reports_of(&cell, &survey),
        Reports::Doubted,
        "refused bytes"
    );
    cell.fixture.world.reports.remove(&bystander);
    let (survey, ..) = tick(&mut cell);
    assert_eq!(reports_of(&cell, &survey), Reports::Doubted, "no report");
    cell.silent.retain(|&silent| silent == standby.get());
    let (survey, ..) = tick(&mut cell);
    assert_eq!(reports_of(&cell, &survey), Reports::Beside(standby));
}

/// An owner that a fence already cut off is no live owner for the rule. The owner's attach entry stands ended
/// while its host reports, and the named standby's host is silent. No survey reserves, records, attaches or
/// designates, and the standby's takeover commits on the record. A rule that reads the owner's verdict alone
/// reserves another host and takes the role from the one host that may finish.
#[test]
fn an_owner_whose_attach_stands_ended_is_no_live_owner_and_the_standby_s_takeover_commits() {
    use crate::failover::records::EventKind;
    let (mut cell, quiet, _) = quieted(6);
    let owner = cell.shard(1).owner;
    super::super::actuate::plant_volume(&cell, 1, |volume| {
        let attach = volume.events.iter_mut().rfind(|event| event.host == owner);
        attach.unwrap().kind = EventKind::Ended;
    });
    for at in 0..30 {
        let (survey, named, slot) = tick(&mut cell);
        let steps = kinds(&survey);
        let moves =
            |step: &(&str, Host)| matches!(step.0, "reserve" | "record" | "attach" | "designate");
        assert!(!steps.iter().any(moves), "tick {at}: {steps:?}");
        assert_eq!((named, slot), (Some(quiet), Some(quiet)), "tick {at}");
    }
    let mut client = super::super::actuate::owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    let target = Target::of(read.value());
    client.take_over(&read, target, quiet).unwrap();
    let taken = cell.shard(1);
    assert_eq!((taken.owner, taken.standby), (quiet, None));
}

/// A pause of the loop's own is charged to no host. The successor is reserved, and from the next survey one
/// bystander's read goes unanswered for longer than the slot's clock (`attach_stuck_us`). No survey of the
/// outage plans a step or writes the census, and behind it the host that was reserved is the one designated.
/// A slot clock that runs through the pause fails the reserved host, and the plan then reserves another.
#[test]
fn a_doubt_longer_than_the_slot_s_clock_keeps_the_reserved_host() {
    doubt_keeps_the_reserved_host("an unanswered read");
}

#[test]
fn a_doubt_behind_an_attach_answered_unknown_keeps_the_reserved_host_s_attach() {
    doubt_keeps_the_reserved_host("an unanswered read behind an attach answered unknown");
}

#[test]
fn unread_directories_for_longer_than_the_slot_s_clock_keep_the_reserved_host() {
    doubt_keeps_the_reserved_host("an unread directory");
}

#[test]
fn unread_records_for_longer_than_the_slot_s_clock_keep_the_reserved_host() {
    doubt_keeps_the_reserved_host("an unread record");
}

fn doubt_keeps_the_reserved_host(doubt: &str) {
    use super::super::world::AttachFault;
    let (mut cell, quiet, _) = quieted(12);
    let record = cell.shard(1);
    let (_, successor) = reserved(&mut cell, 14).expect("a reservation at the bound");
    if doubt == "an unanswered read behind an attach answered unknown" {
        let unknown = AttachFault::Unknown { attached: false };
        cell.fixture.world.faults.attach.push_back(unknown);
        let mut asked = false;
        for _ in 0..3 {
            let (survey, ..) = tick(&mut cell);
            asked = kinds(&survey).contains(&("attach", successor));
            if asked {
                break;
            }
        }
        assert!(asked, "the attach request of the reserved host");
        assert!(cell.fixture.world.faults.attach.is_empty());
        assert!(cell.volume(1).enrolled(successor).is_none());
    }
    let apart = |other: &Host| ![record.owner, quiet, successor].contains(other);
    let bystander = (1..=12).map(host).find(apart).unwrap();
    cell.fixture.world.faults.reports.insert(bystander);
    let census = census_of(cell.store());
    let (survey, named, slot) = tick(&mut cell);
    let read = (kinds(&survey), named, slot);
    assert_eq!(read, (vec![], Some(quiet), Some(successor)), "{doubt}");
    assert_eq!(census_of(cell.store()), census, "{doubt}: a census write");
    let stuck_us = cell.bounds.config().attach_stuck_us;
    for at in 0..stuck_us / (10 * SECOND) + 5 {
        let survey = match doubt {
            "an unread directory" => unlisted_round(&mut cell),
            "an unread record" => unread_round(&mut cell),
            _ => tick(&mut cell).0,
        };
        let slot = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
        let read = (
            kinds(&survey),
            cell.shard(1).standby,
            slot.map(|slot| slot.host),
        );
        let stands = (vec![], Some(quiet), Some(successor));
        assert_eq!(read, stands, "{doubt}: tick {at}");
        assert_eq!(census_of(cell.store()), census, "{doubt}: tick {at}");
    }
    cell.fixture.world.faults.reports.clear();
    let ticks = match doubt {
        "an unanswered read" => 20,
        _ => 40,
    };
    let mut designated = false;
    for at in 0..ticks {
        let (_, named, slot) = tick(&mut cell);
        assert_eq!(slot, Some(successor), "{doubt}: tick {at}");
        designated = named == Some(successor);
        if designated {
            break;
        }
        assert_eq!(named, Some(quiet), "{doubt}: tick {at}");
    }
    assert!(designated, "{doubt}: the reserved host is designated");
}

/// A reservation behind a proven silence leaves its unit to another shard inside a doubt, under a row that
/// the plan reads ahead of the standby. The zone admits one enrollment at a time, the volume of shard 1 reads
/// impaired, one bystander's read goes unanswered, and the process of shard 2's standby stops. Each survey
/// reads shard 1's slot with no unit, and shard 2 takes its reservation. In the second history the reserved
/// host holds an enrolled pair and publishes its first wait on the first of those surveys. A unit that
/// follows the standing clocks, which stand only for a host with no enrolled pair, keeps shard 2 waiting.
#[test]
fn a_paused_reservation_under_an_impaired_volume_leaves_its_enrollment_unit_to_another_shard() {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    for paired in [false, true] {
        let mut config = config_of(2);
        config.enroll_inflight_max = 1;
        let mut cell = Cell::with(12, 2, true, config.validate().unwrap());
        cell.fixture.waiting = true;
        cell.run_until(80, Cell::designated);
        for _ in 0..3 {
            tick(&mut cell);
        }
        let (first, second) = (cell.shard(1), cell.shard(2));
        let (quiet, other) = (first.standby.unwrap(), second.standby.unwrap());
        let named = [first.owner, quiet, second.owner, other];
        assert!(quiet != second.owner && quiet != other, "{named:?}");
        cell.silent.push(quiet.get());
        let (_, successor) = reserved(&mut cell, 14).expect("a reservation at the bound");
        if paired {
            cell.fixture.stopped.insert((successor.get(), 1));
            cell.run_until(20, |cell| cell.volume(1).enrolled(successor).is_some());
            assert!(cell.volume(1).enrolled(successor).is_some());
            assert_eq!(cell.shard(1).standby, Some(quiet));
            cell.fixture.stopped.remove(&(successor.get(), 1));
        }
        let apart = |other: &Host| !named.contains(other) && *other != successor;
        let bystander = (1..=12).map(host).find(apart).unwrap();
        cell.fixture.world.faults.reports.insert(bystander);
        let impaired =
            super::super::observe::condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
        cell.fixture.world.volume(first.active, impaired);
        cell.fixture.stopped.insert((other.get(), 2));
        let mut rows = Vec::new();
        let mut reserved_at = None;
        for at in 0..30 {
            let (survey, ..) = tick(&mut cell);
            rows.push(state_of(survey.plan(), 1).0);
            let unit = survey.plan().shards[0].unit;
            assert_eq!(unit, Unit::Absent, "paired {paired}, tick {at}: {rows:?}");
            let reserves =
                |step: &Step| matches!(step, Step::Reserve { shard: of, .. } if *of == shard(2));
            if survey.plan().steps.iter().any(reserves) {
                reserved_at = Some(at);
                break;
            }
        }
        let impaired = rows.last() == Some(&ShardState::VolumeImpaired);
        assert!(impaired, "paired {paired}: {rows:?}");
        let reserved = reserved_at.is_some();
        assert!(reserved, "paired {paired}: shard 2's reservation: {rows:?}");
        let slot = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
        assert_eq!(slot.map(|slot| slot.host), Some(successor));
    }
}

/// LISTED-STANDBY beside a doubt: a reservation that the attach bound of an unlisted standby gave goes on. The
/// zone admits one enrollment at a time. Shard 1's standby is on a silent host beside a healthy instance, a
/// second host is silent too, so the source stays in doubt, and the volume's listing omits the standby's
/// instance: the slot's clock fails the standby and the plan reserves another host. The process of shard 2's
/// standby stops then, and the reserved host's first four attach requests are answered unknown and do not
/// land. Each request goes out again inside the doubt, the reserved host is designated inside it, and shard 2
/// asks for the one unit and takes no reservation until then. A pause that stands the request's clock sends no second request for as long as the
/// doubt lasts, and one that takes the slot's unit starts shard 2's enrollment beside the one under way.
/// In a second history the standby's instance stands in the volume's listing again behind the reserved host's
/// first request, which was answered unknown, and the doubt goes on for longer than the stuck bound. The
/// plan's predicate of LISTED-STANDBY no longer holds, so the request's clock stands and no survey ends the
/// attach; behind the proof the request goes out again and the reserved host is designated. A pause that
/// reads the failure of the slot's clock, which outlives that listing, ends the attach at the stuck bound.
#[test]
fn a_reservation_at_the_attach_bound_of_an_unlisted_standby_keeps_its_requests_and_its_unit_in_a_doubt()
 {
    use super::super::directory::instance;
    use super::super::world::AttachFault;
    use crate::failover::zone_loop::status::Limit;
    for restored in [false, true] {
        let mut config = config_of(2);
        config.enroll_inflight_max = 1;
        let mut cell = Cell::with(12, 2, true, config.validate().unwrap());
        cell.fixture.waiting = true;
        cell.run_until(80, Cell::designated);
        for _ in 0..3 {
            tick(&mut cell);
        }
        let (first, second) = (cell.shard(1), cell.shard(2));
        let (quiet, other) = (first.standby.unwrap(), second.standby.unwrap());
        let named = [first.owner, quiet, second.owner, other];
        assert!(quiet != second.owner && quiet != other, "{named:?}");
        let bystander = (1..=12).map(host).find(|host| !named.contains(host));
        let bystander = bystander.unwrap();
        cell.silent.extend([quiet.get(), bystander.get()]);
        let mut unknown = false;
        for _ in 0..6 {
            let (survey, ..) = tick(&mut cell);
            unknown = verdict_of(&survey, quiet) == HostEvidence::Unknown;
        }
        assert!(unknown, "the silent host reads unknown");
        (cell.fixture.world).detach(first.active, instance(quiet.get()));
        let stuck_us = cell.bounds.config().attach_stuck_us;
        let ticks = (stuck_us / (10 * SECOND)) as usize + 20;
        let reserved = reserved(&mut cell, ticks);
        let (_, successor) = reserved.expect("a reservation at the attach bound");
        assert!(![first.owner, quiet, bystander].contains(&successor));
        let unknown = AttachFault::Unknown { attached: false };
        let to = (first.active, instance(successor.get()));
        let sent = |cell: &Cell| {
            cell.attach_calls()
                .iter()
                .filter(|call| **call == to)
                .count()
        };
        if restored {
            cell.fixture.world.faults.attach.push_back(unknown);
            cell.run_until(6, |cell| sent(cell) == 1);
            assert!(cell.volume(1).enrolled(successor).is_none());
            (cell.fixture.world).attach(first.active, instance(quiet.get()));
            for at in 0..stuck_us / (10 * SECOND) + 5 {
                let (survey, named, slot) = tick(&mut cell);
                assert_eq!((named, slot), (Some(quiet), Some(successor)), "tick {at}");
                assert_eq!(reports_of(&cell, &survey), Reports::Doubted, "tick {at}");
                let ends = kinds(&survey).contains(&("end", successor));
                assert!(
                    !ends,
                    "tick {at}: the reserved host's attach ends in the doubt"
                );
            }
            assert!(cell.volume(1).live(successor).is_some());
            let before = sent(&cell);
            cell.silent.retain(|silent| *silent != bystander.get());
            cell.run_until(60, |cell| cell.shard(1).standby == Some(successor));
            assert!(sent(&cell) > before, "a request behind the proof");
            continue;
        }
        cell.fixture.stopped.insert((other.get(), 2));
        cell.fixture.world.faults.attach.extend([unknown; 4]);
        let (mut limited, mut designated) = (Vec::new(), false);
        for at in 0..24 {
            let (survey, named, slot) = tick(&mut cell);
            assert_eq!(slot, Some(successor), "tick {at}");
            assert_eq!(reports_of(&cell, &survey), Reports::Doubted, "tick {at}");
            designated = named == Some(successor);
            if designated {
                break;
            }
            let reserves =
                |step: &Step| matches!(step, Step::Reserve { shard: of, .. } if *of == shard(2));
            let starts = survey.plan().steps.iter().any(reserves);
            assert!(!starts, "tick {at}: shard 2 starts beside the enrollment");
            limited.push(survey.plan().shards[1].limit);
        }
        assert!(sent(&cell) >= 5, "the attach requests inside the doubt");
        assert!(
            designated,
            "the reserved host is designated inside the doubt"
        );
        let waited = limited.contains(&Some(Limit::EnrollInflightMax));
        assert!(
            waited,
            "shard 2 waits for the enrollment's unit: {limited:?}"
        );
    }
}

/// A paused reservation holds no unit on a survey that reads its record, whatever the survey reads of the two
/// hosts. The reservation stands behind a proven silence, the volume reads impaired, and from then on no
/// instance listing is read, so each survey reads the owner and the standby's host unknown and keeps the run.
/// The row reads `VolumeImpaired` with no unit on each of those surveys. A unit that asks the two hosts'
/// verdicts again, in place of the survey's one decision, reads the slot as held while its clocks stand.
#[test]
fn a_paused_reservation_under_an_impaired_volume_holds_no_unit_while_no_instance_listing_is_read() {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let (mut cell, quiet, _) = quieted(12);
    let active = cell.shard(1).active;
    let (_, successor) = reserved(&mut cell, 14).expect("a reservation at the bound");
    let impaired =
        super::super::observe::condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    cell.fixture.world.volume(active, impaired);
    cell.fixture.world.faults.instances = true;
    for at in 0..6 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!((named, slot), (Some(quiet), Some(successor)), "tick {at}");
        let row = &survey.plan().shards[0];
        let read = (row.state, row.unit);
        assert_eq!(
            read,
            (ShardState::VolumeImpaired, Unit::Absent),
            "tick {at}"
        );
    }
}

/// A reserved host that the directory lists retired is judged inside a doubt, its attach's end too. The
/// reserved host's recorded attach binds no instance, so the attach step refuses it and the plan ends it by
/// its sighting alone. One bystander's read goes unanswered from then on. Where the directory lists the
/// reserved host retired, the plan ends its attach inside the doubt; where the host stays active, no survey
/// of the doubt ends it. A pause that stands the sighting of a retired host's attach leaves that attach live
/// for as long as the doubt lasts.
/// Two more histories leave the shard's record unread for longer than the stuck bound, inside the doubt. In
/// the first, one survey reads the active reserved host lost by its stopped instance, and the host runs and
/// reports again from the first unread survey: its attach stays live once the record is read again. In the
/// second, the directory lists the reserved host retired from the first unread survey: no survey of the
/// unread record plans its end, and the first surveys that read the record again do. A run that keeps the
/// last verdict of the slot's host ends the first attach and keeps the second for another stuck bound.
#[test]
fn a_retired_slot_host_s_attach_is_ended_inside_a_doubt_and_an_active_one_s_is_kept() {
    use crate::failover::zone_loop::actuate::{Reason, Verdict};
    use crate::failover::zone_loop::directory::DirectoryState;
    use crate::failover::zone_loop::evidence::InstanceState;
    let mut ends_at = None;
    for (retired, stray) in [(false, false), (true, false), (true, true)] {
        let (mut cell, quiet, _) = quieted(12);
        let record = cell.shard(1);
        let (_, successor) = reserved(&mut cell, 14).expect("a reservation at the bound");
        let (survey, ..) = tick(&mut cell);
        assert_eq!(kinds(&survey), [("record", successor)]);
        super::super::reclaim::rebind(&cell, successor, None);
        let apart = |other: &Host| ![record.owner, quiet, successor].contains(other);
        let bystander = (1..=12).map(host).find(apart).unwrap();
        cell.fixture.world.faults.reports.insert(bystander);
        if retired {
            cell.list(successor, DirectoryState::Retired);
        }
        let stranger = crate::failover::sim::instance(40);
        if stray {
            cell.fixture.world.attach(record.active, stranger);
        }
        let end = Step::End {
            shard: shard(1),
            host: successor,
            fenced: false,
        };
        let alarm = Verdict::Alarm(Reason::Binding);
        let stuck_us = cell.bounds.config().attach_stuck_us;
        let (mut ended, mut refused) = (None, Vec::new());
        for at in 0..stuck_us / (10 * SECOND) + 10 {
            let (survey, outcomes) = cell.tick();
            assert_eq!(reports_of(&cell, &survey), Reports::Doubted, "tick {at}");
            let mut ends = outcomes.iter().filter(|outcome| outcome.step == end);
            if ends.any(|outcome| (outcome.verdict, outcome.reclaim) == (alarm, None)) {
                refused.push(at);
            }
            if kinds(&survey).contains(&("end", successor)) {
                ended = Some(at);
                break;
            }
        }
        let told = format!("retired {retired}, stray {stray}");
        assert_eq!(ended.is_some(), retired && !stray, "{told}");
        let live = |cell: &Cell| cell.volume(1).live(successor).is_some();
        assert_eq!(live(&cell), !retired || stray, "{told}");
        if !stray {
            assert!(refused.is_empty(), "{told}: {refused:?}");
            ends_at = ended.or(ends_at);
            continue;
        }
        let first = ends_at.expect("the second history ends the attach");
        let every: Vec<u64> = (first..stuck_us / (10 * SECOND) + 10).collect();
        assert_eq!(refused, every, "{told}: the tick that ends the attach");
        cell.fixture.world.detach(record.active, stranger);
        let mut ended = false;
        for _ in 0..3 {
            let (survey, ..) = tick(&mut cell);
            ended |= kinds(&survey).contains(&("end", successor));
        }
        assert!(ended && !live(&cell), "{told}: behind the repaired listing");
    }
    for unread in ["a retirement", "a loss that ends"] {
        let (mut cell, quiet, _) = quieted(12);
        let record = cell.shard(1);
        let (_, successor) = reserved(&mut cell, 14).expect("a reservation at the bound");
        let (survey, ..) = tick(&mut cell);
        assert_eq!(kinds(&survey), [("record", successor)]);
        super::super::reclaim::rebind(&cell, successor, None);
        let apart = |other: &Host| ![record.owner, quiet, successor].contains(other);
        let bystander = (1..=12).map(host).find(apart).unwrap();
        cell.fixture.world.faults.reports.insert(bystander);
        let ends = |survey: &Survey| kinds(survey).contains(&("end", successor));
        let state = |cell: &mut Cell, state: InstanceState| {
            let mut rows = cell.fixture.world.instances.iter_mut();
            let of = super::super::directory::instance(successor.get());
            rows.find(|row| row.instance == of).unwrap().state = state;
        };
        if unread == "a loss that ends" {
            state(&mut cell, InstanceState::Stopped);
            cell.silent.push(successor.get());
            let mut lost = false;
            for at in 0..60 {
                let (survey, ..) = tick(&mut cell);
                assert!(!ends(&survey), "{unread}: tick {at}");
                lost = verdict_of(&survey, successor) == HostEvidence::Lost;
                if lost {
                    break;
                }
            }
            assert!(lost, "{unread}: the reserved host reads lost");
            state(&mut cell, InstanceState::Running);
            cell.silent.retain(|silent| *silent != successor.get());
        } else {
            tick(&mut cell);
            cell.list(successor, DirectoryState::Retired);
        }
        let stuck_us = cell.bounds.config().attach_stuck_us;
        let mut last = None;
        for at in 0..stuck_us / (10 * SECOND) + 3 {
            let survey = unread_round(&mut cell);
            assert!(!ends(&survey), "{unread}: unread tick {at}");
            last = Some(verdict_of(&survey, successor));
        }
        let read = match unread {
            "a loss that ends" => HostEvidence::Live,
            _ => HostEvidence::Lost,
        };
        assert_eq!(last, Some(read), "{unread}");
        let mut ended = false;
        for _ in 0..3 {
            let (survey, ..) = tick(&mut cell);
            ended |= ends(&survey);
        }
        assert_eq!(ended, unread == "a retirement", "{unread}");
        let live = cell.volume(1).live(successor).is_some();
        assert_eq!(live, unread == "a loss that ends", "{unread}");
    }
}

/// The third end of an owner's loss behind the reservation. No survey moves a role while the silent standby
/// reads unknown. Once that standby's instance ends and its host reads lost, the shard has a fresh need: the
/// plan designates the reserved host on its slot, and that host takes the shard over. A plan that kept the
/// reserved host waiting for a live owner behind both losses would leave the shard with no owner.
/// Where the reserved host is lost with the standby, the plan reserves another host for the fresh need, and
/// that host takes the shard over. A reading that follows the first reserved host alone misses that recovery.
#[test]
fn a_silent_standby_that_reads_lost_behind_the_lost_owner_leaves_the_shard_to_the_reserved_host() {
    for both in [false, true] {
        let (mut cell, quiet, _) = quieted(12);
        let owner = cell.shard(1).owner;
        let (_, successor) = reserved(&mut cell, 14).expect("a reservation at the bound");
        cell.lose(owner.get());
        for at in 0..10 {
            let (_, named, slot) = tick(&mut cell);
            assert_eq!((named, slot), (Some(quiet), Some(successor)), "tick {at}");
        }
        cell.lose(quiet.get());
        if both {
            cell.lose(successor.get());
        }
        let gone = |host: Host| host == quiet || (both && host == successor);
        cell.run_until(90, |cell| {
            cell.shard(1).standby.is_some_and(|named| !gone(named))
        });
        let taker = take_over(&cell, 1);
        assert_eq!(taker == successor, !both, "both {both}");
        assert_eq!(cell.shard(1).owner, taker);
    }
}

/// What a retired host's read still counts for. Beside one silent host, a retired host that publishes nothing
/// leaves the source whole. One unanswered read of that host puts the source in doubt, and so does its first
/// reply of bytes older than the report the loop holds of it, which the loop counts as a read that told it
/// nothing; the same bytes on the next survey leave the source whole. A reading that left every read of a
/// retired host out would read the source whole under an outage that reaches that host's key alone.
#[test]
fn an_unanswered_read_of_a_retired_host_and_its_first_reply_of_older_bytes_put_the_source_in_doubt()
{
    use crate::failover::zone_loop::directory::DirectoryState;
    let (mut cell, quiet, _) = quieted(12);
    let record = cell.shard(1);
    let apart = |other: &Host| *other != record.owner && *other != quiet;
    let retired = (1..=12).map(host).find(apart).unwrap();
    let older = cell.fixture.world.reports.get(&retired).cloned();
    let older = older.expect("a report of the host");
    let mut read = Reports::Whole;
    for _ in 0..5 {
        let (survey, ..) = tick(&mut cell);
        read = reports_of(&cell, &survey);
    }
    assert_eq!(read, Reports::Beside(quiet));
    cell.list(retired, DirectoryState::Retired);
    cell.silent.push(retired.get());
    let (survey, ..) = tick(&mut cell);
    let silent = reports_of(&cell, &survey);
    assert_eq!(silent, Reports::Beside(quiet), "a retired host is silent");
    cell.fixture.world.faults.reports.insert(retired);
    let (survey, ..) = tick(&mut cell);
    let unanswered = reports_of(&cell, &survey);
    assert_eq!(unanswered, Reports::Doubted, "an unanswered read");
    cell.fixture.world.faults.reports.clear();
    let (survey, ..) = tick(&mut cell);
    assert_eq!(reports_of(&cell, &survey), Reports::Beside(quiet));
    cell.fixture.world.reports.insert(retired, older);
    let (survey, ..) = tick(&mut cell);
    let first = reports_of(&cell, &survey);
    assert_eq!(first, Reports::Doubted, "the first reply of older bytes");
    let (survey, ..) = tick(&mut cell);
    let again = reports_of(&cell, &survey);
    assert_eq!(again, Reports::Beside(quiet), "the same bytes again");
}

#[test]
fn a_retired_host_s_unheard_missing_or_refused_report_leaves_the_source_whole() {
    use crate::failover::zone_loop::directory::DirectoryState;
    let (mut cell, quiet, _) = quieted(12);
    let record = cell.shard(1);
    let apart = |other: &Host| *other != record.owner && *other != quiet;
    let retired = (1..=12).map(host).find(apart).unwrap();
    cell.list(retired, DirectoryState::Retired);
    cell.silent.push(retired.get());
    let mut read = Reports::Whole;
    for _ in 0..5 {
        let (survey, ..) = tick(&mut cell);
        read = reports_of(&cell, &survey);
    }
    assert_eq!(read, Reports::Beside(quiet), "a retired host is silent");
    cell.fixture.world.faults.instances = true;
    let (survey, ..) = tick(&mut cell);
    let unlisted = reports_of(&cell, &survey);
    assert_eq!(
        unlisted,
        Reports::Beside(quiet),
        "a failed instance listing"
    );
    cell.fixture.world.faults.instances = false;
    let last = cell.fixture.world.reports.remove(&retired);
    assert!(last.is_some());
    let (survey, ..) = tick(&mut cell);
    let absent = reports_of(&cell, &survey);
    assert_eq!(absent, Reports::Beside(quiet), "the report is missing");
    cell.fixture.world.reports.insert(retired, vec![0x5a; 64]);
    let (survey, ..) = tick(&mut cell);
    let refused = reports_of(&cell, &survey);
    assert_eq!(refused, Reports::Beside(quiet), "refused bytes");
    let reserved = reserved(&mut cell, 14);
    let (_, successor) = reserved.expect("a reservation beside the refused bytes");
    assert!(successor != quiet && successor != retired);
}

#[test]
fn a_standby_whose_host_fell_silent_behind_unhealthy_reports_reads_standby_silent() {
    let mut cell = designated(2);
    let standby = cell.shard(1).standby.unwrap();
    cell.fixture.health.extend([(standby.get(), UNHEALTHY)]);
    let unhealthy = (ShardState::StandbyUnhealthy, NAMES_SILENT);
    let mut row = PROTECTED;
    for _ in 0..5 {
        let (survey, ..) = tick(&mut cell);
        row = state_of(survey.plan(), 1);
    }
    assert_eq!(row, unhealthy);
    cell.silent.push(standby.get());
    let mut rows = Vec::new();
    for _ in 0..30 {
        let (survey, ..) = tick(&mut cell);
        rows.push(state_of(survey.plan(), 1));
    }
    let unknown_at = rows.iter().position(|row| *row == UNKNOWN);
    let unknown_at = unknown_at.expect("the silent host reads unknown");
    assert!(!rows[unknown_at..].contains(&unhealthy), "{rows:?}");
    assert_eq!(rows[29], (ShardState::StandbySilent, NAMES_SILENT));
}
