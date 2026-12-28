use super::*;

/// What each tick reads for the first standby record of a slot that the plan parks under BIND-STATED.
const STATED: [Verdict; 1] = [Verdict::Alarm(Reason::RowMismatch)];

const MISMATCHED: Option<(Verdict, Option<Reclaim>)> =
    Some((Verdict::Alarm(Reason::RowMismatch), None));

fn seen_at(at: u64, outcomes: Vec<Outcome>) -> Vec<(u64, Outcome)> {
    outcomes.into_iter().map(|outcome| (at, outcome)).collect()
}

#[test]
fn one_survey_refuses_an_end_and_a_first_record_by_a_fresh_report_and_runs_both_under_none() {
    let (mut cell, entry, end) = refused_end(Refused::Contradicted, 8);
    let Step::End {
        host: candidate, ..
    } = end
    else {
        unreachable!()
    };
    let (own, stray) = (instance(candidate.get()), instance(99));
    cell.tick();
    let fresh = slot(&cell, 1).unwrap().host;
    assert_ne!(fresh, candidate);
    cell.fixture.world.detach(volume(1), own);
    cell.fixture.stated.insert(candidate.get(), own);
    let before = cell.volume(1);
    for _ in 0..3 {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        assert!(parked(&survey, 1), "{:?}", survey.plan().shards);
        assert_eq!(survey.plan().refused, []);
        let record = Step::RecordAttach {
            shard: shard(1),
            host: fresh,
            target: Target::of(&cell.shard(1)),
        };
        assert_eq!(survey.plan().mismatched, [end, record]);
        assert_eq!(survey.plan().parked, []);
        assert_eq!(recorded(&outcomes, 1), STATED);
        assert_eq!(named(&seen_at(at, outcomes), at, end), MISMATCHED);
    }
    assert_eq!(cell.volume(1), before);
    assert_eq!(detaches(&cell), []);

    cell.fixture.stated.remove(&candidate.get());
    let at = cell.now_us;
    let (survey, outcomes) = cell.tick();
    let steps = &survey.plan().steps;
    let recording = |step: &Step| matches!(step, Step::RecordAttach { host, .. } if *host == fresh);
    let record = steps.iter().position(recording);
    let ending = steps.iter().position(|step| *step == end);
    assert!(record.is_some() && record < ending, "{steps:?}");
    assert_eq!(survey.plan().mismatched, []);
    assert_eq!(recorded(&outcomes, 1), [Verdict::Advance]);
    let ended = Some((Verdict::Advance, Some(Reclaim::Ended)));
    assert_eq!(named(&seen_at(at, outcomes), at, end), ended);
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    assert_eq!(
        (event.kind, event.instance),
        (EventKind::Ended, Some(stray))
    );
}

#[test]
fn the_owner_s_fresh_report_refuses_the_two_wrong_facts_that_the_listing_cannot_contradict() {
    for owner_bound in [false, true] {
        let mut config = config_of(8);
        config.attach_stuck_us = 120 * S;
        let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
        let first = cell.shard(1).owner;
        let peer = (1..=6).rev().map(host).find(|host| *host != first).unwrap();
        let attached = instance(first.get());
        plant_volume(&cell, 1, |held| {
            held.push(EventKind::Attach, peer, ERA).unwrap();
        });
        cell.drain(peer);
        let stray = run_stray(&mut cell);
        name(&mut cell, first, stray);
        name(&mut cell, peer, attached);
        if owner_bound {
            rebind(&cell, first, Some(stray));
        }
        cell.fixture.stated.insert(first.get(), attached);
        let before = cell.volume(1);
        let end = Step::End {
            shard: shard(1),
            host: peer,
            fenced: false,
        };
        let mut alarms = 0;
        for _ in 0..40 {
            let at = cell.now_us;
            let (survey, outcomes) = cell.tick();
            assert!(!survey.plan().steps.contains(&end), "{owner_bound} {at}");
            let parked = recorded(&outcomes, 1);
            assert!(parked.is_empty() || parked == STATED, "{owner_bound} {at}");
            let refused = named(&seen_at(at, outcomes), at, end);
            assert!(
                refused.is_none() || refused == MISMATCHED,
                "{owner_bound} {at} {refused:?}"
            );
            alarms += usize::from(refused.is_some());
        }
        assert!(alarms > 0, "{owner_bound}");
        assert_eq!(cell.volume(1), before, "{owner_bound}");
        assert_eq!(detaches(&cell), [], "{owner_bound}");
        assert_eq!(cell.listed(1), [attached.as_str().to_owned()]);
        assert_eq!(cell.shard(1).standby, None, "{owner_bound}");
    }
}

#[test]
fn a_mismatch_from_an_earlier_boot_refuses_a_true_row_until_the_host_s_next_report() {
    let (mut cell, candidate, entry, sighted_us) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let own = instance(candidate.get());
    let earlier = run_stray(&mut cell);
    cell.fixture.stated.insert(candidate.get(), earlier);
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let before = cell.volume(1);
    let mut refusals = 0;
    while cell.now_us - sighted_us < stuck_us + 30 * S {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        assert!(!survey.plan().steps.contains(&end), "{at}");
        let due = at - sighted_us >= stuck_us;
        let refused = named(&seen_at(at, outcomes), at, end);
        assert_eq!(refused, MISMATCHED.filter(|_| due), "{at}");
        refusals += usize::from(due);
    }
    assert_eq!(refusals, 3);
    assert_eq!(cell.volume(1), before);

    cell.fixture.reboot(candidate.get());
    cell.fixture.stated.insert(candidate.get(), own);
    let at = cell.now_us;
    let (survey, outcomes) = cell.tick();
    assert!(survey.plan().steps.contains(&end));
    let ended = Some((Verdict::Advance, Some(Reclaim::Ended)));
    assert_eq!(named(&seen_at(at, outcomes), at, end), ended);
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Ended, Some(own)));
}

#[test]
fn a_host_whose_report_is_older_than_the_fresh_window_is_judged_by_the_listing_alone() {
    let (mut cell, candidate, entry, sighted_us) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let fresh_us = cell.bounds.fresh_us();
    assert_eq!(fresh_us, 30 * S);
    let own = instance(candidate.get());
    let earlier = run_stray(&mut cell);
    cell.fixture.stated.insert(candidate.get(), earlier);
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    while cell.now_us - sighted_us < stuck_us {
        cell.tick();
    }
    let sealed_us = cell.now_us;
    let (_, outcomes) = cell.tick();
    assert_eq!(
        named(&seen_at(sealed_us, outcomes), sealed_us, end),
        MISMATCHED
    );
    cell.silent.push(candidate.get());
    let (mut refusals, mut ended) = (Vec::new(), None);
    for _ in 0..8 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        match named(&seen_at(at, outcomes), at, end) {
            refused if refused == MISMATCHED => refusals.push(at - sealed_us),
            other => {
                ended = Some((at - sealed_us, other));
                break;
            }
        }
    }
    assert_eq!(refusals, [10 * S, 20 * S, 30 * S]);
    let advanced = Some((Verdict::Advance, Some(Reclaim::Ended)));
    assert_eq!(ended, Some((40 * S, advanced)));
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Ended, Some(own)));
}

fn stated_by(survey: &Survey, host: Host) -> Option<InstanceId> {
    let view = survey.observation().zone.as_ref().unwrap();
    let mut hosts = view.hosts.iter();
    hosts.find(|view| view.entry.host == host).unwrap().stated
}

#[test]
fn a_report_states_its_instance_from_its_receipt_for_one_fresh_window_of_answered_reads() {
    let mut cell = Cell::new(6, 1);
    let host = cell.shard(1).owner;
    let own = instance(host.get());
    cell.fixture.stated.insert(host.get(), own);
    assert_eq!(cell.bounds.fresh_us(), 30 * S);
    let next = |cell: &mut Cell| stated_by(&cell.tick().0, host);
    assert_eq!(next(&mut cell), Some(own));
    cell.silent.push(host.get());
    let later: Vec<_> = (0..4).map(|_| next(&mut cell)).collect();
    assert_eq!(later, [Some(own), Some(own), Some(own), None]);

    cell.restart();
    let stored: Vec<_> = (0..5).map(|_| next(&mut cell)).collect();
    assert_eq!(stored, [Some(own), Some(own), Some(own), Some(own), None]);

    cell.silent.clear();
    assert_eq!(next(&mut cell), Some(own));
    cell.fixture.world.faults.reports.insert(host);
    let unread: Vec<_> = (0..6).map(|_| next(&mut cell)).collect();
    assert_eq!(unread, [Some(own); 6]);
    cell.fixture.world.faults.reports.clear();
    cell.silent.push(host.get());
    let behind: Vec<_> = (0..5).map(|_| next(&mut cell)).collect();
    assert_eq!(behind, [Some(own), Some(own), Some(own), Some(own), None]);
    cell.fixture.world.faults.reports.insert(host);
    assert_eq!(next(&mut cell), None);
}

#[test]
fn the_owner_s_statement_holds_the_two_wrong_facts_while_its_report_reads_fail() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    let first = cell.shard(1).owner;
    let peer = (1..=6).rev().map(host).find(|host| *host != first).unwrap();
    let attached = instance(first.get());
    plant_volume(&cell, 1, |held| {
        held.push(EventKind::Attach, peer, ERA).unwrap();
    });
    cell.drain(peer);
    let stray = run_stray(&mut cell);
    name(&mut cell, first, stray);
    name(&mut cell, peer, attached);
    cell.fixture.stated.insert(first.get(), attached);
    let before = cell.volume(1);
    let end = Step::End {
        shard: shard(1),
        host: peer,
        fenced: false,
    };
    for _ in 0..3 {
        cell.tick();
    }
    cell.fixture.world.faults.reports.insert(first);
    let mut alarms = 0;
    for _ in 0..30 {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        assert_eq!(stated_by(&survey, first), Some(attached), "{at}");
        assert!(!survey.plan().steps.contains(&end), "{at}");
        let parked = recorded(&outcomes, 1);
        assert!(parked.is_empty() || parked == STATED, "{at}");
        let refused = named(&seen_at(at, outcomes), at, end);
        assert!(refused.is_none() || refused == MISMATCHED, "{at}");
        alarms += usize::from(refused.is_some());
    }
    assert!(alarms > 10, "{alarms}");
    assert_eq!(cell.volume(1), before);
    assert_eq!(detaches(&cell), []);
}

#[test]
fn a_host_s_first_report_refuses_the_end_that_is_due_on_the_tick_that_reads_it() {
    let (mut cell, candidate, entry, sighted_us) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let earlier = run_stray(&mut cell);
    cell.fixture.stated.insert(candidate.get(), earlier);
    cell.silent.push(candidate.get());
    cell.fixture.world.reports.remove(&candidate);
    cell.restart();
    let restarted = cell.now_us;
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    while cell.now_us - restarted < stuck_us {
        let (survey, _) = cell.tick();
        assert_eq!(stated_by(&survey, candidate), None);
    }
    assert!(cell.now_us - sighted_us >= stuck_us);
    cell.silent.clear();
    let at = cell.now_us;
    let (survey, outcomes) = cell.tick();
    assert_eq!(stated_by(&survey, candidate), Some(earlier));
    assert_eq!(named(&seen_at(at, outcomes), at, end), MISMATCHED);
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Attach, None));
}

#[test]
fn a_candidate_whose_own_row_a_statement_contradicts_takes_no_reservation() {
    let chosen = {
        let mut control = Cell::new(6, 1);
        control.run_until(40, |cell| slot(cell, 1).is_some());
        slot(&control, 1).unwrap().host
    };
    let mut cell = Cell::new(6, 1);
    let stray = run_stray(&mut cell);
    cell.fixture.stated.insert(chosen.get(), stray);
    cell.run_until(80, |cell| cell.shard(1).standby.is_some());
    let named = cell.shard(1).standby;
    assert!(named.is_some_and(|named| named != chosen), "{named:?}");
    assert!(cell.volume(1).latest(chosen).is_none());
}

#[test]
fn no_capacity_end_serves_a_first_record_that_a_statement_refuses() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let (first, standby) = (cell.shard(1).owner, cell.shard(1).standby.unwrap());
    let third = attach_third(&mut cell);
    rebind(&cell, first, None);
    let stray = run_stray(&mut cell);
    cell.fixture.stated.insert(first.get(), stray);
    cell.lose(standby.get());
    let ending =
        |outcome: &Outcome| matches!(outcome.step, Step::End { host, .. } if host == third);
    for _ in 0..60 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        assert!(!outcomes.iter().any(ending), "{at}");
    }
    assert!(cell.volume(1).live(third).is_some());

    cell.fixture
        .stated
        .insert(first.get(), instance(first.get()));
    let seen = run(&mut cell, 100, |cell| cell.volume(1).live(third).is_none());
    assert_eq!(kinds(&reclaims_of(&seen, third))[0], Reclaim::Ended);
}

#[test]
fn a_capacity_end_that_a_statement_refuses_is_named_row_mismatch_and_stops_no_release_of_its_shard()
{
    let scene = |contradicted: bool| {
        let mut cell = Cell::new(6, 1);
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        let standby = cell.shard(1).standby.unwrap();
        let third = attach_third(&mut cell);
        rebind(&cell, third, None);
        cell.fixture.world.detach(volume(1), instance(third.get()));
        if contradicted {
            cell.fixture.stated.insert(third.get(), instance(99));
        }
        cell.lose(standby.get());
        (cell, third)
    };
    let ended = |cell: &Cell, third: Host| cell.volume(1).live(third).is_none();
    let (mut cell, third) = scene(false);
    let seen = run(&mut cell, 100, |cell| ended(cell, third));
    assert_eq!(kinds(&reclaims_of(&seen, third))[0], Reclaim::Ended);
    let (mut cell, third) = scene(true);
    let end = Step::End {
        shard: shard(1),
        host: third,
        fenced: false,
    };
    let held = |survey: &Survey| survey.plan().mismatched.contains(&end);
    let mut line = None;
    for _ in 0..100 {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let steps = &survey.plan().steps;
        assert!(!steps.contains(&end), "{at}: {steps:?}");
        line = held(&survey).then(|| named(&seen_at(at, outcomes), at, end));
        if line.is_some() {
            break;
        }
    }
    assert_eq!(line, Some(MISMATCHED));
    let taken = hosts_of(&cell.volume(1));
    let reserved = slot(&cell, 1).map(|slot| slot.host);
    let free = |host: &Host| !taken.contains(host) && Some(*host) != reserved;
    let spare = (1..=6).rev().map(host).find(free).unwrap();
    let fourth = plant_entry_of(&cell, EventKind::Ended, spare);
    let release = Step::ReleaseAttach {
        shard: shard(1),
        host: fourth,
    };
    let (before, at) = (cell.volume(1), cell.now_us);
    let (survey, outcomes) = cell.tick();
    let seen = seen_at(at, outcomes);
    let steps = &survey.plan().steps;
    assert!(held(&survey) && !steps.contains(&end), "{steps:?}");
    assert_eq!(named(&seen, at, end), MISMATCHED);
    let settling = Some((Verdict::Wait(Reason::Settling), None));
    assert_eq!(named(&seen, at, release), settling);
    assert_eq!(cell.volume(1), before);
    cell.fixture
        .stated
        .insert(third.get(), instance(third.get()));
    let seen = run(&mut cell, 100, |cell| ended(cell, third));
    assert_eq!(kinds(&reclaims_of(&seen, third))[0], Reclaim::Ended);
}

#[derive(Debug, Clone, Copy)]
enum Refusal {
    Tag,
    Schema,
    Sequence,
}

/// The host's held report states an instance other than its row's, and from one tick on its report source
/// answers with bytes the reader refuses: reports sealed under another key, a report of an older schema, and an
/// earlier report of the boot. Each refused read ages the statement as an answered read does, so the row is
/// refused for one fresh window and judged by the listing alone behind it. An implementation that counts the
/// accepted and repeated reads alone keeps the statement, and the refusal, for as long as the refused bytes stand.
#[test]
fn a_statement_ages_while_the_reader_refuses_the_host_s_newer_reports() {
    let aged = |refused: Refusal| {
        let (mut cell, candidate, entry, sighted_us) =
            unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
        let stuck_us = cell.bounds.config().attach_stuck_us;
        assert_eq!(cell.bounds.fresh_us(), 30 * S);
        let earlier = run_stray(&mut cell);
        cell.fixture.stated.insert(candidate.get(), earlier);
        let end = Step::End {
            shard: shard(1),
            host: candidate,
            fenced: false,
        };
        cell.tick();
        let replayed = cell.fixture.world.reports[&candidate].clone();
        while cell.now_us - sighted_us < stuck_us {
            cell.tick();
        }
        let sealed_us = cell.now_us;
        let (survey, outcomes) = cell.tick();
        assert_eq!(stated_by(&survey, candidate), Some(earlier), "{refused:?}");
        let sealed = named(&seen_at(sealed_us, outcomes), sealed_us, end);
        assert_eq!(sealed, MISMATCHED, "{refused:?}");
        match refused {
            Refusal::Tag => cell.fixture.rekey(candidate.get(), &[0x5a; 32]),
            Refusal::Schema => {
                cell.silent.push(candidate.get());
                let mut older = cell.fixture.sealed(candidate.get(), &[]);
                let schema = crate::failover::report::SCHEMA - 1;
                older[4..6].copy_from_slice(&schema.to_be_bytes());
                cell.fixture.world.reports.insert(candidate, older);
            }
            Refusal::Sequence => {
                cell.silent.push(candidate.get());
                cell.fixture.world.reports.insert(candidate, replayed);
            }
        }
        let (mut stated, mut ended) = (Vec::new(), None);
        for _ in 0..8 {
            let at = cell.now_us;
            let (survey, outcomes) = cell.tick();
            assert!(survey.observation().dropped >= 1, "{refused:?} {at}");
            stated.push(stated_by(&survey, candidate) == Some(earlier));
            let read = named(&seen_at(at, outcomes), at, end);
            if read != MISMATCHED {
                ended = Some(((at - sealed_us) / S, read));
                break;
            }
        }
        let event = *cell.volume(1).event(entry.1).unwrap();
        let bound = event.instance == Some(instance(candidate.get()));
        (stated, ended, event.kind, bound)
    };
    let advanced = (Verdict::Advance, Some(Reclaim::Ended));
    let window = (
        vec![true, true, true, false],
        Some((40, Some(advanced))),
        EventKind::Ended,
        true,
    );
    let read = [Refusal::Tag, Refusal::Schema, Refusal::Sequence].map(aged);
    assert_eq!(read, [window.clone(), window.clone(), window]);
}

/// The volume holds `MAX_ATTACHED` live attaches, the owner's entry binds none, and the owner runs on another
/// instance than its row names: the listing shows that instance, which no entry and no row accounts for, and
/// the owner's report states it. The first record of a new standby is refused by the listing and, behind it, by
/// the statement, so the plan ends no healthy attach to make room for it. A plan that holds the end only for a
/// record the statement refuses first ends the third host's attach here, and the record is then refused.
#[test]
fn no_capacity_end_serves_a_first_record_that_the_listing_refuses_ahead_of_the_statement() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let (first, standby) = (cell.shard(1).owner, cell.shard(1).standby.unwrap());
    let third = attach_third(&mut cell);
    rebind(&cell, first, None);
    let stray = run_stray(&mut cell);
    cell.fixture.world.attach(volume(1), stray);
    cell.fixture.stated.insert(first.get(), stray);
    cell.lose(standby.get());
    let ending =
        |outcome: &Outcome| matches!(outcome.step, Step::End { host, .. } if host == third);
    let mut ends = Vec::new();
    for listed in [true, false] {
        if !listed {
            cell.fixture.world.detach(volume(1), stray);
        }
        for _ in 0..60 {
            let at = cell.now_us;
            let (_, outcomes) = cell.tick();
            ends.extend(outcomes.iter().any(ending).then_some((listed, at)));
        }
    }
    assert_eq!(ends, []);
    assert!(cell.volume(1).live(third).is_some());

    cell.fixture
        .stated
        .insert(first.get(), instance(first.get()));
    let seen = run(&mut cell, 100, |cell| cell.volume(1).live(third).is_none());
    assert_eq!(kinds(&reclaims_of(&seen, third))[0], Reclaim::Ended);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stating {
    Nothing,
    ItsRow,
    Another,
}

/// The owner's entry binds no instance and its row names the instance that the listing shows. A gone entry of
/// another host binds that instance, so BIND-LISTED reads it as that host's and refuses the first standby
/// record, while the owner's row holds the detach of the relisted instance. The owner's own fresh report
/// decides. Where it states the row's instance, the record goes out and binds the owner's entry. Where it
/// states another instance, the detach of the gone entry's instance goes out. Where it states nothing, both
/// refusals stand and each tick names the parked record with `Alarm(Binding)`. A loop that reads no statement
/// here writes nothing, requests nothing and names nothing in all three.
#[test]
fn the_owner_s_statement_decides_a_relisted_instance_that_its_row_and_a_gone_entry_both_name() {
    let decided = |states: Stating| {
        let mut cell = Cell::new(6, 1);
        let owner = cell.shard(1).owner;
        let own = instance(owner.get());
        let stray = run_stray(&mut cell);
        let earlier = (1..=6).map(host).find(|host| *host != owner).unwrap();
        rebind(&cell, owner, None);
        plant_volume(&cell, 1, |held| {
            let seq = held.push(EventKind::Attach, earlier, ERA).unwrap();
            let entry = held.events.iter_mut().find(|event| event.seq == seq);
            let entry = entry.unwrap();
            (entry.kind, entry.instance) = (EventKind::Gone, Some(own));
        });
        match states {
            Stating::Nothing => {}
            Stating::ItsRow => drop(cell.fixture.stated.insert(owner.get(), own)),
            Stating::Another => drop(cell.fixture.stated.insert(owner.get(), stray)),
        }
        let mut alarms = BTreeSet::new();
        let mut recorded = false;
        for _ in 0..60 {
            let (_, outcomes) = cell.tick();
            for outcome in outcomes {
                let Step::RecordAttach { shard: of, .. } = outcome.step else {
                    continue;
                };
                assert_eq!(of, shard(1));
                match outcome.verdict {
                    Verdict::Advance => recorded = true,
                    Verdict::Alarm(Reason::Binding) => drop(alarms.insert("Binding")),
                    Verdict::Alarm(Reason::RowMismatch) => drop(alarms.insert("RowMismatch")),
                    other => panic!("{states:?}: {other:?}"),
                }
            }
        }
        let held = cell.volume(1);
        let bound = held.event(held.live(owner).unwrap()).unwrap().instance;
        let detached = detaches(&cell).contains(&own);
        let named = cell.shard(1).standby.is_some();
        (recorded, bound, detached, named, alarms)
    };
    let alarms = |named: &[&'static str]| named.iter().copied().collect::<BTreeSet<_>>();
    let own = instance(Cell::new(6, 1).shard(1).owner.get());
    let read = [Stating::Nothing, Stating::ItsRow, Stating::Another].map(decided);
    let held = [
        (false, None, false, false, alarms(&["Binding"])),
        (true, Some(own), false, true, alarms(&[])),
        (false, None, true, false, alarms(&["RowMismatch"])),
    ];
    assert_eq!(read, held);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Holding {
    Exchanged,
    Alone,
    Unrecorded,
}

/// DETACH-RELISTED beside a statement of the instance. The owner's entry binds no instance, its row names a
/// stray instance and its fresh report states the instance that the listing shows and that a gone entry of
/// another host binds. In the first form a third live host's row names that instance and its report states the
/// stray one; the second form has no third host. The loop sends no detach of the instance over sixty ticks in
/// either. In the third form a host with no entry in the record states the instance, which holds nothing, and
/// the detach goes out. A loop whose relisted guard reads rows alone, or passes over each contradicted row,
/// detaches the owner's attachment in the first two forms.
#[test]
fn a_live_host_s_statement_of_a_relisted_instance_holds_its_detach_over_sixty_ticks() {
    let detached = |form: Holding| {
        let mut cell = Cell::new(6, 1);
        let owner = cell.shard(1).owner;
        let own = instance(owner.get());
        let stray = run_stray(&mut cell);
        let mut others = (1..=6).map(host).filter(|host| *host != owner);
        let [earlier, third, unrecorded] = [(); 3].map(|()| others.next().unwrap());
        rebind(&cell, owner, None);
        plant_volume(&cell, 1, |held| {
            let seq = held.push(EventKind::Attach, earlier, ERA).unwrap();
            let entry = held.events.iter_mut().find(|event| event.seq == seq);
            let entry = entry.unwrap();
            (entry.kind, entry.instance) = (EventKind::Gone, Some(own));
            if form == Holding::Exchanged {
                held.push(EventKind::Attach, third, ERA).unwrap();
            }
        });
        name(&mut cell, owner, stray);
        let stated = &mut cell.fixture.stated;
        match form {
            Holding::Exchanged => {
                stated.insert(owner.get(), own);
                stated.insert(third.get(), stray);
                name(&mut cell, third, own);
            }
            Holding::Alone => drop(stated.insert(owner.get(), own)),
            Holding::Unrecorded => drop(stated.insert(unrecorded.get(), own)),
        }
        for _ in 0..60 {
            cell.tick();
        }
        assert!(cell.volume(1).latest(unrecorded).is_none(), "{form:?}");
        detaches(&cell).contains(&own)
    };
    let forms = [Holding::Exchanged, Holding::Alone, Holding::Unrecorded];
    assert_eq!(forms.map(detached), [false, false, true]);
}

/// BIND-STATED at a reserved slot. A host holds the shard's census slot and has no attach entry when its first
/// report states another instance than its row. The plan keeps the slot, records no attach for the host and
/// names the cause: each survey holds the slot's `RecordAttach` in `Plan::mismatched` with no blocker on the
/// shard's row, and each tick reads `Alarm(RowMismatch)` on it. Once the report states the row's instance, the
/// record goes out and the shard names the host. A plan that reads the refused host as one that takes no new
/// attach shows `NoEligibleHost` on the row and `RowMismatch` on no line.
#[test]
fn a_reserved_host_whose_first_report_contradicts_its_row_reads_row_mismatch_on_its_first_record() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| slot(cell, 1).is_some());
    let candidate = slot(&cell, 1).unwrap().host;
    assert!(cell.volume(1).latest(candidate).is_none());
    let stray = run_stray(&mut cell);
    cell.fixture.stated.insert(candidate.get(), stray);
    let before = cell.volume(1);
    for _ in 0..30 {
        let (survey, outcomes) = cell.tick();
        let unopened = Some(Blocker::NoEligibleHost);
        assert!(
            parked_under(&survey, 1, unopened),
            "{:?}",
            survey.plan().shards
        );
        let record = Step::RecordAttach {
            shard: shard(1),
            host: candidate,
            target: Target::of(&cell.shard(1)),
        };
        assert_eq!(survey.plan().mismatched, [record]);
        assert_eq!(survey.plan().parked, []);
        assert_eq!(recorded(&outcomes, 1), STATED);
    }
    assert_eq!(cell.volume(1), before);
    assert_eq!(slot(&cell, 1).map(|slot| slot.host), Some(candidate));

    let own = instance(candidate.get());
    cell.fixture.stated.insert(candidate.get(), own);
    cell.run_until(80, |cell| cell.shard(1).standby.is_some());
    assert_eq!(cell.shard(1).standby, Some(candidate));
}

#[test]
fn a_reserved_host_under_a_contradicting_report_loses_its_slot_at_the_stuck_bound() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| slot(cell, 1).is_some());
    let candidate = slot(&cell, 1).unwrap().host;
    let stray = run_stray(&mut cell);
    cell.fixture.stated.insert(candidate.get(), stray);
    let bound = cell.now_us + cell.bounds.config().attach_stuck_us;
    while cell.now_us < bound {
        cell.tick();
        let held = slot(&cell, 1).map(|slot| slot.host);
        assert_eq!(held, Some(candidate), "at {}", cell.now_us);
    }
    let moved = |cell: &Cell| slot(cell, 1).is_some_and(|slot| slot.host != candidate);
    cell.run_until(3, moved);
    assert!(moved(&cell), "the slot stays on the refused host");
    let fresh = slot(&cell, 1).map(|slot| slot.host);
    cell.run_until(20, |cell| cell.shard(1).standby.is_some());
    assert_eq!(cell.shard(1).standby, fresh);
    assert!(cell.volume(1).latest(candidate).is_none());
}

/// The scene of the `Alone` form above: the owner's entry binds no instance, its row names a stray instance and
/// its report states the instance that the listing shows and that the gone entry of `earlier` binds.
fn stated_alone(kind: EventKind) -> (Cell, Host, Host, InstanceId, InstanceId) {
    let mut cell = Cell::new(6, 1);
    let owner = cell.shard(1).owner;
    let own = instance(owner.get());
    let stray = run_stray(&mut cell);
    let earlier = (1..=6).map(host).find(|host| *host != owner).unwrap();
    rebind(&cell, owner, None);
    plant_volume(&cell, 1, |held| {
        let seq = held.push(EventKind::Attach, earlier, ERA).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == seq);
        let entry = entry.unwrap();
        (entry.kind, entry.instance) = (kind, Some(own));
    });
    name(&mut cell, owner, stray);
    cell.fixture.stated.insert(owner.get(), own);
    (cell, owner, earlier, own, stray)
}

/// DETACH-RELISTED behind the fresh window. The owner states the listed instance once and its reports then
/// stop. Its statement leaves the survey's fresh statements after the window, and the loop still sends no detach
/// of the instance over sixty ticks: each tick names the held `Detach` of the gone entry's host with
/// `Alarm(Binding)`. The hold ends with the owner's next report that states another instance, and with the
/// owner's retirement in the directory; the detach goes out behind each. A loop whose hold reads the fresh
/// statements alone detaches the owner's attachment four ticks after its last report.
#[test]
fn a_host_s_last_statement_holds_a_detach_behind_its_fresh_window_until_another_or_its_retirement()
{
    let held_through_silence = |kind: EventKind| {
        let (mut cell, owner, earlier, own, stray) = stated_alone(kind);
        for _ in 0..3 {
            cell.tick();
        }
        cell.silent.push(owner.get());
        let detach = Step::Detach {
            shard: shard(1),
            host: earlier,
        };
        for _ in 0..60 {
            let (survey, outcomes) = cell.tick();
            assert_eq!(survey.plan().refused, [detach]);
            let lines = outcomes.iter().filter(|outcome| outcome.step == detach);
            let read: Vec<Verdict> = lines.map(|outcome| outcome.verdict).collect();
            assert_eq!(read, [Verdict::Alarm(Reason::Binding)]);
        }
        assert_eq!(stated_by(&cell.survey(), owner), None);
        assert!(!detaches(&cell).contains(&own));
        (cell, owner, own, stray)
    };
    for kind in [EventKind::Gone, EventKind::Ended] {
        let (mut cell, owner, own, stray) = held_through_silence(kind);
        cell.silent.clear();
        cell.fixture.stated.insert(owner.get(), stray);
        cell.run_until(40, |cell| detaches(cell).contains(&own));
        assert!(
            detaches(&cell).contains(&own),
            "{kind:?}: another statement"
        );

        let (mut cell, owner, own, _) = held_through_silence(kind);
        let retired = crate::failover::zone_loop::directory::DirectoryState::Retired;
        cell.list(owner, retired);
        cell.run_until(40, |cell| detaches(cell).contains(&own));
        assert!(detaches(&cell).contains(&own), "{kind:?}: the retirement");
    }
}

/// BIND-STATED at the standby's attach request. A slot's host has its attach entry, bound to its row's instance,
/// and no attach request yet when its report comes to state another instance. Each tick reads
/// `Alarm(RowMismatch)` on the host's `Attach` step and sends no attach request for the row's instance. Once the
/// report states the row's instance, the request goes out and the shard names the host. A step that takes the
/// bound row with no statement sends the request under the contradicting report.
#[test]
fn a_recorded_standby_whose_report_contradicts_its_row_takes_no_attach_request() {
    let mut cell = Cell::new(6, 1);
    let recorded = |cell: &Cell| {
        let host = slot(cell, 1).map(|slot| slot.host);
        host.filter(|&host| cell.volume(1).live(host).is_some())
    };
    cell.run_until(40, |cell| recorded(cell).is_some());
    let candidate = recorded(&cell).expect("a recorded slot host");
    let own = instance(candidate.get());
    let requested = |cell: &Cell| cell.attach_calls().iter().any(|(_, at)| *at == own);
    assert!(!requested(&cell));
    let stray = run_stray(&mut cell);
    cell.fixture.stated.insert(candidate.get(), stray);
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        let attach = |outcome: &&Outcome| matches!(outcome.step, Step::Attach { host, .. } if host == candidate);
        let read: Vec<Verdict> = (outcomes.iter().filter(attach))
            .map(|outcome| outcome.verdict)
            .collect();
        assert_eq!(read, STATED);
    }
    assert!(!requested(&cell));
    cell.fixture.stated.insert(candidate.get(), own);
    cell.run_until(80, |cell| cell.shard(1).standby.is_some());
    assert!(requested(&cell));
    assert_eq!(cell.shard(1).standby, Some(candidate));
}

/// DETACH-AFTER-DROP at the detach step's own read. A survey plans the `Detach` of an ended entry while a host
/// with no entry in the record states the entry's instance, which holds nothing. With the record as surveyed,
/// the step sends the detach. Where the stating host's live attach is recorded behind the survey, the step's
/// own read of the record meets the hold: it waits `Moved` and sends no detach. A step that asks its witness
/// with no statement sends the detach in both.
#[test]
fn a_planned_detach_meets_the_statement_of_a_host_that_went_live_behind_its_survey() {
    let actuated = |kind: EventKind, live_behind: bool| {
        let mut cell = Cell::new(6, 1);
        let owner = cell.shard(1).owner;
        let own = instance(owner.get());
        let stray = run_stray(&mut cell);
        let mut others = (1..=6).map(host).filter(|host| *host != owner);
        let [earlier, stating] = [(); 2].map(|()| others.next().unwrap());
        rebind(&cell, owner, None);
        plant_volume(&cell, 1, |held| {
            let seq = held.push(EventKind::Attach, earlier, ERA).unwrap();
            let entry = held.events.iter_mut().find(|event| event.seq == seq);
            let entry = entry.unwrap();
            (entry.kind, entry.instance) = (kind, Some(own));
        });
        name(&mut cell, owner, stray);
        cell.fixture.stated.insert(stating.get(), own);
        assert_eq!(stated_by(&cell.survey(), stating), Some(own));
        cell.silent.push(stating.get());
        for _ in 0..4 {
            cell.now_us += 10 * S;
            cell.survey();
        }
        assert_eq!(stated_by(&cell.survey(), stating), None);
        let detach = Step::Detach {
            shard: shard(1),
            host: earlier,
        };
        let survey = cell.planned(|step| *step == detach);
        if live_behind {
            plant_volume(&cell, 1, |held| {
                held.push(EventKind::Attach, stating, ERA).unwrap();
            });
        }
        let outcomes = cell.actuate(&survey);
        let mut steps = outcomes.iter().filter(|outcome| outcome.step == detach);
        let verdict = steps.next().map(|outcome| outcome.verdict);
        (verdict, detaches(&cell).contains(&own))
    };
    for kind in [EventKind::Ended, EventKind::Gone] {
        let sent = (Some(Verdict::Advance), true);
        assert_eq!(actuated(kind, false), sent, "{kind:?}");
        let moved = Some(Verdict::Wait(Reason::Moved));
        assert_eq!(actuated(kind, true), (moved, false), "{kind:?}");
    }
}

/// BIND-STATED at the standby's attach request, past the stuck bound. A recorded slot host's report contradicts
/// its row from the tick behind its record on, so the entry takes no request. It ages as an entry that waits
/// for none: every tick short of `attach_stuck_us` keeps the entry live on its slot, and the tick at that bound
/// ends the entry and reserves the slot for another host, which the shard then names its standby. No attach
/// request goes out for the row's instance. The same holds where every read of the host's report source fails
/// behind the statement. A loop that reads the entry as waiting for its first request keeps the entry, the slot
/// and its unit past the bound.
#[test]
fn a_recorded_standby_under_a_contradicting_report_ends_at_the_stuck_bound_and_its_slot_moves() {
    for failing in [false, true] {
        let mut cell = Cell::new(6, 1);
        let recorded = |cell: &Cell| {
            let host = slot(cell, 1).map(|slot| slot.host);
            host.filter(|&host| cell.volume(1).live(host).is_some())
        };
        cell.run_until(40, |cell| recorded(cell).is_some());
        let candidate = recorded(&cell).expect("a recorded slot host");
        let own = instance(candidate.get());
        let stray = run_stray(&mut cell);
        cell.fixture.stated.insert(candidate.get(), stray);
        let bound = cell.now_us + cell.bounds.config().attach_stuck_us;
        cell.tick();
        if failing {
            cell.fixture.world.faults.reports.insert(candidate);
        }
        while cell.now_us < bound {
            cell.tick();
            assert_eq!(
                recorded(&cell),
                Some(candidate),
                "{failing}: at {}",
                cell.now_us
            );
        }
        cell.tick();
        assert!(cell.volume(1).live(candidate).is_none(), "{failing}");
        let moved = slot(&cell, 1).map(|slot| slot.host);
        assert!(
            moved.is_some_and(|host| host != candidate),
            "{failing}: {moved:?}"
        );
        cell.run_until(20, |cell| cell.shard(1).standby.is_some());
        assert_eq!(cell.shard(1).standby, moved, "{failing}");
        let requested = cell.attach_calls().iter().any(|(_, at)| *at == own);
        assert!(!requested, "{failing}");
    }
}

/// DETACH-AFTER-DROP beside a statement, the gone mark. The owner states the instance that an ended entry of
/// another host binds, which holds that entry's detach. The instance then leaves the listing. The gone mark
/// removes no attachment: behind two settled listings that omit the instance the loop writes it under the
/// standing statement, and sends no detach of the instance. A loop that holds the mark with the detach leaves
/// the entry ended, with no step and no line, for as long as the statement stands.
#[test]
fn an_ended_entry_whose_instance_left_the_listing_takes_its_gone_mark_under_a_statement_of_it() {
    let (mut cell, _, earlier, own, _) = stated_alone(EventKind::Ended);
    for _ in 0..3 {
        cell.tick();
    }
    assert!(!detaches(&cell).contains(&own));
    cell.fixture.world.detach(volume(1), own);
    let gone = |cell: &Cell| {
        let held = cell.volume(1);
        held.latest_entry(earlier).map(|(_, event)| event.kind) == Some(EventKind::Gone)
    };
    cell.run_until(80, gone);
    assert!(gone(&cell));
    assert!(!detaches(&cell).contains(&own));
}
