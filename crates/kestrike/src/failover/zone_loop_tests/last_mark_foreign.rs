//! Shard 2 closes the last host that shard 1's takeover fence waits for, on a volume whose record names shard 1 and
//! that both shard records name active.

use super::super::actuate::{plant_shard as plant_shard_at, reconciler_client};
use super::super::first_binding::slot;
use super::super::observe::ZONE;
use super::super::world::Event;
use super::*;
use crate::failover::records::ERA;
use crate::failover::standbys::Census;
use crate::failover::standbys::tests::rehosted;

const LATER: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shown {
    Nothing,
    MarkedInSurvey,
    MarkedInStep,
    MarkedInLast,
    StrayInSurvey,
}

struct Crossed {
    cell: Cell,
    marked: Host,
    standby: Host,
    last: Host,
}

impl Crossed {
    fn due() -> Self {
        let mut cell = Cell::with(6, LATER, true, super::super::config::bounds());
        cell.fixture.waiting = true;
        cell.run_until(80, |cell| {
            let named = cell.shard(1).standby;
            let enrolled = named.and_then(|named| cell.volume(1).enrolled(named));
            enrolled.is_some() && slot(cell, LATER).is_some()
        });
        let named = cell.shard(1);
        let (marked, standby) = (named.owner, named.standby.unwrap());
        let last = free_host(&cell, &[cell.shard(LATER).owner]);
        let mut census = reconciler_client(cell.store());
        let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
        let moved = rehosted(read.value(), shard(LATER), last).unwrap();
        census.replace(&read, moved).unwrap();
        cell.drops = false;
        cell.fixture.owners_serve = false;
        plant_volume(&cell, 1, |held| {
            let entry = held.events.iter_mut().rfind(|entry| entry.host == marked);
            entry.unwrap().kind = EventKind::Ended;
            held.push(EventKind::Detach, marked, ERA).unwrap();
            held.push(EventKind::Attach, last, ERA).unwrap();
            let entry = held.events.last_mut().unwrap();
            (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(last.get())));
            held.shard = Some(shard(1));
        });
        plant_shard_at(&cell, LATER, |record| {
            (record.active, record.owner) = (volume(1), standby);
            record.standby = None;
        });
        unlist(&mut cell, marked);
        let mut crossed = Self {
            cell,
            marked,
            standby,
            last,
        };
        assert!(crossed.cell.volume(1).live(standby).is_some());
        let seq = crossed.cell.volume(1).latest_entry(last).unwrap().0;
        let kept = (shard(LATER), volume(1), seq);
        crossed.until(|cell| cell.zone.clean.contains_key(&kept));
        let config = crossed.cell.bounds.config();
        let due = crossed.cell.now_us + config.detach_settle_us;
        while crossed.cell.now_us < due {
            crossed.tick();
        }
        assert!(!crossed.complete(), "a write ahead of the settle time");
        crossed
    }

    fn complete(&self) -> bool {
        self.cell.volume(1).fenced_beside(self.standby).is_ok()
    }

    /// `surveyed` leaves shard 2's release the one step of the plan that can close `last`.
    fn surveyed(&mut self) -> Survey {
        let entries = nominating(&self.cell, self.standby);
        let mut survey = self.cell.survey_of(entries);
        let own = releases(self.last);
        (survey.edit().plan.steps).retain(|step| *step != own);
        survey
    }

    fn tick(&mut self) -> (u64, Verdict) {
        let survey = self.surveyed();
        let (at, outcomes) = self.actuated(&survey);
        (at, self.released(&outcomes))
    }

    fn actuated(&mut self, survey: &Survey) -> (u64, Vec<Outcome>) {
        let at = self.cell.now_us;
        let outcomes = self.cell.actuate(survey);
        self.cell.after_actuate();
        (at, outcomes)
    }

    fn released(&self, outcomes: &[Outcome]) -> Verdict {
        let own = Step::ReleaseAttach {
            shard: shard(LATER),
            host: self.last,
        };
        let ran = outcomes.iter().find(|of| of.step == own);
        ran.unwrap_or_else(|| panic!("no release: {outcomes:?}"))
            .verdict
    }

    fn until(&mut self, done: impl Fn(&Cell) -> bool) -> Vec<(u64, Verdict)> {
        let mut seen = Vec::new();
        for _ in 0..TICKS {
            seen.push(self.tick());
            if done(&self.cell) {
                return seen;
            }
        }
        panic!("no end within {TICKS} ticks: {seen:?}");
    }

    fn sights(&mut self, shown: Shown) -> (u64, Vec<Outcome>) {
        let stray = crate::failover::sim::host(9);
        match shown {
            Shown::MarkedInSurvey => list(&mut self.cell, self.marked),
            Shown::StrayInSurvey => list(&mut self.cell, stray),
            Shown::Nothing | Shown::MarkedInStep | Shown::MarkedInLast => {}
        }
        let survey = self.surveyed();
        match shown {
            Shown::MarkedInStep => list(&mut self.cell, self.marked),
            Shown::MarkedInLast => {
                let clean = attachments(&mut self.cell).clone();
                let mut rows = clean.clone();
                rows.push(row(self.marked));
                let answers = &mut self.cell.fixture.world.faults.answers;
                answers.insert(volume(1), [Ok(clean), Ok(rows)].into());
            }
            Shown::Nothing | Shown::MarkedInSurvey | Shown::StrayInSurvey => {}
        }
        let ran = self.actuated(&survey);
        for host in [self.marked, stray] {
            unlist(&mut self.cell, host);
        }
        ran
    }
}

#[test]
fn a_gone_write_of_another_shard_than_the_volume_names_waits_for_a_clean_last_listing() {
    let each = [
        (Shown::MarkedInSurvey, Verdict::Wait(Reason::Moved)),
        (Shown::MarkedInStep, Verdict::Wait(Reason::Moved)),
        (Shown::MarkedInLast, Verdict::Wait(Reason::Moved)),
        (Shown::StrayInSurvey, Verdict::Alarm(Reason::Foreign)),
    ];
    for (shown, refusal) in each {
        let mut crossed = Crossed::due();
        let config = crossed.cell.bounds.config();
        let settled = config.tick_us + config.detach_settle_us;
        let (from, outcomes) = crossed.sights(shown);
        assert!(!crossed.complete(), "{shown:?}: the last write went out");
        assert_eq!(crossed.released(&outcomes), refusal, "{shown:?}");
        let fence = alarmed(crossed.marked, Reason::Fence);
        let named = |of: &&Outcome| of.step.shard() == shard(1) && fence(of);
        let alarms = usize::from(shown != Shown::StrayInSurvey);
        assert_eq!(outcomes.iter().filter(named).count(), alarms, "{shown:?}");
        let last = crossed.last;
        let mut seen = crossed.until(|cell| cell.volume(1).fenced(last));
        let landed = seen.pop().unwrap();
        assert_eq!(landed, (from + settled, Verdict::Advance), "{shown:?}");
        let settles = |(_, verdict): &(u64, Verdict)| *verdict == Verdict::Wait(Reason::Settling);
        assert!(seen.iter().all(settles), "{shown:?}: {seen:?}");
        assert!(crossed.complete(), "{shown:?}");
        crossed.cell.clean();
    }
}

#[test]
fn a_gone_write_of_another_shard_than_the_volume_names_lands_behind_its_last_listing_when_due() {
    let mut crossed = Crossed::due();
    let before = crossed.cell.fixture.world.events().len();
    let (_, outcomes) = crossed.sights(Shown::Nothing);
    assert_eq!(crossed.released(&outcomes), Verdict::Advance);
    assert!(crossed.complete());
    let events = crossed.cell.fixture.world.events().split_off(before);
    let key = Key::Volume(volume(1));
    let wrote = events.iter().position(|event| *event == Event::Write(key));
    let ahead = &events[..wrote.expect("the gone write")];
    let last = [Event::Read(key), Event::Attachments(volume(1))].map(|wanted| {
        let at = ahead.iter().rposition(|event| *event == wanted);
        at.unwrap_or_else(|| panic!("no {wanted:?}: {ahead:?}"))
    });
    assert!(last[0] < last[1], "{ahead:?}");
    crossed.cell.clean();
}

/// Shard 2's live owner is shard 1's standby, so only shard 1's record shows that the fence awaits that host.
#[test]
fn a_gone_write_of_another_shard_waits_while_its_last_listing_omits_the_named_shard_s_standby() {
    let mut crossed = Crossed::due();
    let clean = attachments(&mut crossed.cell).clone();
    assert_eq!(clean, [row(crossed.standby)]);
    let survey = crossed.surveyed();
    let answers = &mut crossed.cell.fixture.world.faults.answers;
    answers.insert(volume(1), [Ok(clean), Ok(Vec::new())].into());
    let (from, outcomes) = crossed.actuated(&survey);
    let left = &crossed.cell.fixture.world.faults.answers[&volume(1)];
    assert!(left.is_empty(), "no last listing: {outcomes:?}");
    assert!(
        !crossed.complete(),
        "complete while the standby is detached"
    );
    assert_eq!(crossed.released(&outcomes), Verdict::Wait(Reason::Moved));
    let tick_us = crossed.cell.bounds.config().tick_us;
    assert_eq!(crossed.tick(), (from + tick_us, Verdict::Advance));
    assert!(crossed.complete());
    crossed.cell.clean();
}

impl Crossed {
    /// Parks shard 2's gone write of `last`, which completes shard 1's fence, and ends the run behind it.
    fn parks_and_restarts(&mut self) {
        self.cell.fault_next(Arm::Hold);
        self.tick();
        let store = self.cell.store().0.borrow();
        let parked: Vec<_> = store.parked().iter().collect();
        let [(Key::Volume(at), Write::Exact { value, .. })] = parked[..] else {
            panic!("{parked:?}");
        };
        let next = VolumeRecord::decode(value).unwrap();
        let completes = (*at, next.fenced_beside(self.standby));
        assert_eq!(completes, (volume(1), Ok(())), "the parked write");
        drop(store);
        self.cell.restart();
    }
}

/// The new run's directory omits shard 1, so shard 2's read is the only one of the volume. The takeover of shard 1's
/// standby then waits whether or not its own listing answers: where it does not, the record's marks alone decide.
#[test]
fn a_start_that_reads_a_volume_for_another_shard_than_its_record_names_writes_back_over_its_last_write()
 {
    use crate::failover::zone_loop::tests::replace::list_shard_1;
    let mut crossed = Crossed::due();
    crossed.parks_and_restarts();
    let (hosts, shards) = (crossed.cell.fixture.hosts, crossed.cell.fixture.shards);
    crossed.cell.fixture.listing = Some(super::super::directory::listing(hosts, shards));
    list_shard_1(&mut crossed.cell, false);
    list(&mut crossed.cell, crossed.marked);
    let from = volume_commits(&crossed.cell);
    let survey = crossed.surveyed();
    let (started_us, _) = crossed.actuated(&survey);
    assert_eq!(volume_commits(&crossed.cell), from + 1, "one write-back");
    assert_eq!(crossed.cell.store().release(), LOST);
    assert!(!crossed.complete(), "the write in flight landed");
    let takeover = super::takeover::Drive::of(&crossed.cell, (crossed.marked, crossed.standby));
    for answers in [true, false] {
        crossed.cell.fixture.world.faults.attachments = !answers;
        takeover.waits(&crossed.cell, &format!("the listing answers {answers}"));
    }
    crossed.cell.fixture.world.faults.attachments = false;

    list_shard_1(&mut crossed.cell, true);
    unlist(&mut crossed.cell, crossed.marked);
    let config = crossed.cell.bounds.config();
    let due_us = started_us + 2 * (config.tick_us + config.detach_settle_us);
    while !crossed.complete() {
        let survey = crossed.surveyed();
        let (at, _) = crossed.actuated(&survey);
        assert_eq!(crossed.complete(), at == due_us, "at {at}, due {due_us}");
    }
    crossed.cell.clean();
}
