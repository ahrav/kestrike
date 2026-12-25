use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::loss::{CreateError, ListedLayout, Provider, SettleError};
use crate::failover::planned::REQUEST_LEN;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{EventKind, Host, Layout, LayoutRefusal, VolumeId};
use crate::failover::report::VolumeEntry;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::sources::{
    AttachReply, Attacher, Delivery, DetachReply, LoopClock, RequestSink, Witness,
};
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;

use super::actuate::{After, Cell, Faults, Hook, Loop, plant_volume, shard};
use super::directory::instance;
use super::observe::volume;
use super::takeover_fence::{
    FRESH_US, TICKS, alarmed, attachments, fenced_cell, free_host, listed, nominated_tick,
    nomination, run,
};
use super::takeover_set::attach;
use super::world::DetachFault;

fn row(host: Host) -> String {
    instance(host.get()).as_str().to_owned()
}

fn list(cell: &mut Cell, host: Host) {
    attachments(cell).push(row(host));
}

fn unlist(cell: &mut Cell, host: Host) {
    attachments(cell).retain(|id| *id != row(host));
}

fn nominating(cell: &Cell, standby: Host) -> impl Fn(u64) -> Vec<VolumeEntry> + use<> {
    let entry = nomination(cell, FRESH_US);
    move |number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    }
}

struct Set {
    cell: Cell,
    owner: Host,
    third: Host,
    standby: Host,
}

impl Set {
    fn ended(paired: bool) -> Self {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        cell.drops = false;
        if !paired {
            cell.unenrolled.push(third.get());
            plant_volume(&cell, 1, |held| {
                held.pairs.retain(|pair| pair.host != third)
            });
        }
        let lingers = vec![DetachFault::Lingers; 16 * TICKS];
        cell.fixture.world.faults.detach.extend(lingers);
        let ended = |cell: &Cell| [owner, third].map(|host| cell.volume(1).ended(host));
        run(&mut cell, Some(standby), TICKS, |cell| {
            ended(cell) == [true; 2]
        });
        assert_eq!(ended(&cell), [true; 2], "no End within {TICKS} ticks");
        Self {
            cell,
            owner,
            third,
            standby,
        }
    }

    fn due(paired: bool, owner_first: bool) -> (Self, Host, Host) {
        let mut set = Self::ended(paired);
        let (first, last) = match owner_first {
            true => (set.owner, set.third),
            false => (set.third, set.owner),
        };
        let standby = Some(set.standby);
        unlist(&mut set.cell, first);
        run(&mut set.cell, standby, TICKS, |cell| {
            cell.volume(1).fenced(first)
        });
        assert!(set.cell.volume(1).fenced(first), "{first:?} takes no fence");
        unlist(&mut set.cell, last);
        let seq = set.cell.volume(1).latest_entry(last).unwrap().0;
        let kept = |cell: &Cell| (cell.zone.clean).contains_key(&(shard(1), volume(1), seq));
        let seen = run(&mut set.cell, standby, TICKS, kept);
        assert!(kept(&set.cell), "no kept listing of {last:?}");
        let at = seen.last().unwrap().0 + set.cell.bounds.config().detach_settle_us;
        while set.cell.now_us < at {
            nominated_tick(&mut set.cell, set.standby, FRESH_US);
        }
        assert!(!set.cell.volume(1).fenced(last), "{last:?} is fenced early");
        (set, first, last)
    }

    fn complete(&self) -> bool {
        self.cell.volume(1).fenced_beside(self.standby).is_ok()
    }

    fn holds(&self, row: &str) {
        holds(&self.cell, [self.owner, self.third], self.standby, row);
    }

    fn tick(&mut self) -> Vec<Outcome> {
        nominated_tick(&mut self.cell, self.standby, FRESH_US).1
    }

    fn completes(&mut self, row: &str) {
        for host in [self.owner, self.third] {
            unlist(&mut self.cell, host);
        }
        let standby = self.standby;
        run(&mut self.cell, Some(standby), TICKS, |cell| {
            cell.volume(1).fenced_beside(standby).is_ok()
        });
        assert!(self.complete(), "{row}: no fence behind the listing");
        self.cell.clean();
    }
}

#[derive(Debug, Clone, Copy)]
enum Again {
    Surveyed,
    Listed,
    Behind,
}

#[test]
fn no_write_completes_the_set_while_the_newest_listing_shows_a_fenced_host() {
    for paired in [true, false] {
        for owner_first in [true, false] {
            for again in [Again::Surveyed, Again::Listed, Again::Behind] {
                let name = format!("paired {paired}, owner first {owner_first}, {again:?}");
                let (mut set, first, last) = Set::due(paired, owner_first);
                if matches!(again, Again::Surveyed) {
                    list(&mut set.cell, first);
                }
                let survey = set.cell.survey_of(nominating(&set.cell, set.standby));
                let releases =
                    |step: &Step| matches!(step, Step::ReleaseAttach { host, .. } if *host == last);
                assert!(survey.plan().steps.iter().any(releases), "{name}");
                if matches!(again, Again::Behind) {
                    let rows = attachments(&mut set.cell).clone();
                    let answers = &mut set.cell.fixture.world.faults.answers;
                    answers.entry(volume(1)).or_default().push_back(Ok(rows));
                }
                if !matches!(again, Again::Surveyed) {
                    list(&mut set.cell, first);
                }
                set.cell.actuate(&survey);
                set.cell.after_actuate();
                set.holds(&name);
                for _ in 0..4 {
                    set.tick();
                    set.holds(&name);
                }
                set.completes(&name);
            }
        }
    }
}

#[test]
fn a_gone_write_beside_a_live_owner_lands_while_a_stray_instance_is_listed() {
    let (mut cell, owner) = fenced_cell();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    list(&mut cell, crate::failover::sim::host(9));
    cell.drain(third);
    let gone = |cell: &Cell| {
        let held = cell.volume(1);
        held.latest_entry(third).map(|(_, entry)| entry.kind) == Some(EventKind::Gone)
    };
    cell.run_until(TICKS, gone);
    assert!(gone(&cell), "no release within {TICKS} ticks");
    assert!(cell.volume(1).live(owner).is_some());
    cell.clean();
}

struct PeerCalls(Rc<RefCell<Cell>>);

impl ControlPlane for PeerCalls {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.0.borrow_mut().fixture.world.attachments(volume)
    }
}

impl Attacher for PeerCalls {
    fn attach(&mut self, _: VolumeId, _: InstanceId) -> AttachReply {
        unreachable!("the peer's plan holds no attach")
    }

    fn detach(&mut self, witness: Witness<'_>) -> DetachReply {
        Attacher::detach(&mut self.0.borrow_mut().fixture.world, witness)
    }
}

impl Provider for PeerCalls {
    fn create(&mut self, _: &str, _: Layout) -> Result<VolumeId, CreateError> {
        unreachable!("the peer's plan holds no replacement")
    }

    fn admits(&self, _: &Layout) -> Result<(), LayoutRefusal> {
        unreachable!("the peer's plan holds no replacement")
    }

    fn settle(&mut self, _: &str, _: Layout) -> Result<Option<VolumeId>, SettleError> {
        unreachable!("the peer's plan holds no replacement")
    }

    fn read_volume(&mut self, _: VolumeId) -> Result<ListedLayout, Unlisted> {
        unreachable!("the peer's plan holds no replacement")
    }
}

impl RequestSink for PeerCalls {
    fn deliver(&mut self, _: Host, _: &[u8; REQUEST_LEN]) -> Delivery {
        unreachable!("the peer's loop holds no deploy gate")
    }
}

impl LoopClock for PeerCalls {
    fn read_us(&mut self) -> Option<u64> {
        self.0.borrow_mut().fixture.world.read_us()
    }
}

struct Both {
    cell: Rc<RefCell<Cell>>,
    peer: Loop,
    hook: Hook,
    after: After,
    set: [Host; 2],
    standby: Host,
}

impl Both {
    fn due(paired: bool) -> Self {
        let Set {
            mut cell,
            owner,
            third,
            standby,
        } = Set::ended(paired);
        unlist(&mut cell, owner);
        unlist(&mut cell, third);
        let (faults, hook, after) = (Faults::default(), Hook::default(), After::default());
        let peer = Cell::open(&cell.fixture, &faults, &hook, &after, &cell.bounds);
        for faults in [&faults, &cell.faults] {
            faults.borrow_mut().unwritten.push(Key::Volume(volume(1)));
        }
        let mut both = Self {
            cell: Rc::new(RefCell::new(cell)),
            peer,
            hook,
            after,
            set: [owner, third],
            standby,
        };
        let until =
            both.cell.borrow().now_us + 4 * both.cell.borrow().bounds.config().detach_settle_us;
        while both.cell.borrow().now_us < until {
            both.round();
        }
        let held = both.cell.borrow().volume(1);
        let kept = both
            .set
            .map(|host| (shard(1), volume(1), held.latest_entry(host).unwrap().0));
        for zone in [&both.peer, &both.cell.borrow().zone] {
            assert!(
                kept.iter().all(|entry| zone.clean.contains_key(entry)),
                "no kept listing"
            );
        }
        assert!(
            both.set.iter().all(|&host| !held.fenced(host)),
            "an early fence"
        );
        for faults in [&faults, &both.cell.borrow().faults] {
            faults.borrow_mut().unwritten.clear();
        }
        both
    }

    fn peer_survey(&mut self) -> Survey {
        let mut cell = self.cell.borrow_mut();
        let cell = &mut *cell;
        let entries = nominating(cell, self.standby);
        for number in 1..=cell.fixture.hosts {
            if !cell.silent.contains(&number) {
                cell.fixture.publish(number, &entries(number));
            }
        }
        let directory = Ok(cell.fixture.directory());
        self.peer
            .survey(directory, &mut cell.fixture.world, cell.now_us)
    }

    fn peer_actuate(&mut self, survey: &Survey) {
        let now_us = self.cell.borrow().now_us;
        let mut calls = PeerCalls(self.cell.clone());
        let gate = StandbyGate::qualified();
        self.peer
            .actuate(&gate, survey, now_us, &mut calls)
            .unwrap();
    }

    fn round(&mut self) {
        let survey = self.peer_survey();
        self.peer_actuate(&survey);
        nominated_tick(&mut self.cell.borrow_mut(), self.standby, FRESH_US);
    }

    fn holds(&self, row: &str) {
        holds(&self.cell.borrow(), self.set, self.standby, row);
    }
}

fn holds(cell: &Cell, set: [Host; 2], standby: Host, row: &str) {
    let shown = set.map(|host| listed(cell, host));
    let complete = cell.volume(1).fenced_beside(standby).is_ok();
    assert!(
        !(complete && shown.contains(&true)),
        "{row}: the set is complete while the listing shows owner {}, third {}",
        shown[0],
        shown[1]
    );
}

#[derive(Debug, Clone, Copy)]
enum Around {
    Surveyed,
    Listed,
    Whole,
}

type Then = Box<dyn FnOnce()>;

fn park(both: &Both, at: usize, ahead: Then, behind: Then) {
    let key = Key::Volume(volume(1));
    let after = both.after.clone();
    let parked: Then = Box::new(move || {
        ahead();
        *after.borrow_mut() = Some((key, behind));
    });
    match at {
        0 => *both.hook.borrow_mut() = Some((key, parked)),
        _ => {
            let hook = both.hook.clone();
            let next: Then = Box::new(move || *hook.borrow_mut() = Some((key, parked)));
            *both.after.borrow_mut() = Some((key, next));
        }
    }
}

#[test]
fn no_write_completes_the_set_beside_a_peer_parked_at_each_of_its_writes() {
    for paired in [true, false] {
        let each = [Around::Surveyed, Around::Listed, Around::Whole];
        let orders = [
            (true, 0, &each[..]),
            (false, 0, &each[..]),
            (true, 1, &each[2..]),
        ];
        for (owner_first, at, arounds) in orders {
            for &around in arounds {
                let name =
                    format!("paired {paired}, owner first {owner_first}, write {at}, {around:?}");
                let mut both = Both::due(paired);
                let [owner, third] = both.set;
                let first = if owner_first { owner } else { third };
                if !owner_first {
                    let seq = both.cell.borrow().volume(1).latest_entry(owner).unwrap().0;
                    both.peer.clean.remove(&(shard(1), volume(1), seq));
                }
                let theirs = both.peer_survey();
                let mine: Rc<RefCell<Option<Survey>>> = Rc::default();
                let (cell, kept, standby) = (both.cell.clone(), mine.clone(), both.standby);
                let ahead: Then = Box::new(move || {
                    let mut cell = cell.borrow_mut();
                    if !matches!(around, Around::Listed) {
                        list(&mut cell, first);
                    }
                    let entries = nominating(&cell, standby);
                    let survey = cell.survey_of(entries);
                    match around {
                        Around::Whole => drop(cell.actuate(&survey)),
                        _ => *kept.borrow_mut() = Some(survey),
                    }
                });
                let (cell, kept, set) = (both.cell.clone(), mine.clone(), both.set);
                let row = name.clone();
                let behind: Then = Box::new(move || {
                    let mut cell = cell.borrow_mut();
                    if matches!(around, Around::Listed) {
                        list(&mut cell, first);
                    }
                    if let Some(survey) = kept.borrow_mut().take() {
                        holds(&cell, set, standby, &row);
                        cell.actuate(&survey);
                    }
                    holds(&cell, set, standby, &row);
                });
                park(&both, at, ahead, behind);
                both.peer_actuate(&theirs);
                let parked = both.hook.borrow().is_none() && both.after.borrow().is_none();
                assert!(parked, "{name}: the peer reached no write {at}");
                both.holds(&name);
                both.cell.borrow_mut().after_actuate();
                for _ in 0..3 {
                    both.round();
                    both.holds(&name);
                }
                unlist(&mut both.cell.borrow_mut(), first);
                for _ in 0..TICKS {
                    if both.cell.borrow().volume(1).fenced_beside(standby).is_ok() {
                        break;
                    }
                    both.round();
                }
                let held = both.cell.borrow().volume(1);
                assert_eq!(held.fenced_beside(standby), Ok(()), "{name}");
                both.cell.borrow().clean();
            }
        }
    }
}

#[test]
fn a_last_write_in_flight_loses_once_a_host_of_the_set_lists_again() {
    for paired in [true, false] {
        for (owner_first, own) in [(true, false), (true, true), (false, false), (false, true)] {
            for restarts in [false, true] {
                if own && restarts {
                    continue;
                }
                let name = format!(
                    "paired {paired}, owner first {owner_first}, its own host {own}, restarts {restarts}"
                );
                let (mut set, first, last) = Set::due(paired, owner_first);
                let before = set.cell.volume(1);
                set.cell.fault_next(Arm::Hold);
                let outcomes = set.tick();
                let unknown = |of: &Outcome| {
                    matches!(of.step, Step::ReleaseAttach { host, .. } if host == last)
                        && of.verdict == Verdict::Wait(Reason::Unknown)
                };
                assert!(outcomes.iter().any(unknown), "{name}: {outcomes:?}");
                assert_eq!(set.cell.volume(1), before, "{name}: the write landed");
                list(&mut set.cell, if own { last } else { first });
                if restarts {
                    set.cell.restart();
                }
                set.tick();
                let landed = set.cell.store().release();
                assert_eq!(landed.len(), 1, "{name}");
                set.holds(&name);
                assert_eq!(
                    set.cell.volume(1),
                    before,
                    "{name}: the write in flight landed"
                );
                set.completes(&name);
            }
        }
    }
}

#[test]
fn a_host_that_stays_listed_costs_one_write_of_the_volume_record_for_each_sighting() {
    let commits = |cell: &Cell| {
        cell.store()
            .0
            .borrow()
            .commit_count(&Key::Volume(volume(1)))
    };
    let (mut set, first, _) = Set::due(true, true);
    let (mut from, mut written) = (commits(&set.cell), Vec::new());
    for shown in [true, false, true] {
        match shown {
            true => list(&mut set.cell, first),
            false => {
                unlist(&mut set.cell, first);
                let kept = &mut set.cell.zone.clean;
                kept.clear();
            }
        }
        for _ in 0..6 {
            set.tick();
            let now = commits(&set.cell);
            written.push(now - from);
            from = now;
            if !shown {
                break;
            }
        }
    }
    assert_eq!(written, [1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0]);
    set.completes("the last sighting");

    let mut set = Set::ended(true);
    for host in [set.owner, set.third] {
        unlist(&mut set.cell, host);
    }
    let from = commits(&set.cell);
    set.completes("a clean fence");
    assert_eq!(commits(&set.cell) - from, 2, "one mark a host");
}

#[test]
fn a_last_write_that_lands_ahead_of_the_barrier_completes_the_set_and_the_next_actuation_pages() {
    for paired in [true, false] {
        for around in [Around::Surveyed, Around::Listed] {
            let name = format!("paired {paired}, {around:?}");
            let mut both = Both::due(paired);
            let ([owner, _], standby) = (both.set, both.standby);
            let theirs = both.peer_survey();
            let mine: Rc<RefCell<Option<Survey>>> = Rc::default();
            let (cell, kept) = (both.cell.clone(), mine.clone());
            let ahead: Then = Box::new(move || {
                let mut cell = cell.borrow_mut();
                if matches!(around, Around::Surveyed) {
                    list(&mut cell, owner);
                }
                let entries = nominating(&cell, standby);
                *kept.borrow_mut() = Some(cell.survey_of(entries));
            });
            let cell = both.cell.clone();
            let behind: Then = Box::new(move || {
                if matches!(around, Around::Listed) {
                    list(&mut cell.borrow_mut(), owner);
                }
            });
            park(&both, 1, ahead, behind);
            both.peer_actuate(&theirs);
            let mut cell = both.cell.borrow_mut();
            let complete = cell.volume(1).fenced_beside(standby).is_ok();
            assert!(complete && listed(&cell, owner), "{name}");
            let survey = mine.borrow_mut().take().expect("the parked survey");
            cell.actuate(&survey);
            cell.after_actuate();
            let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            let paged = outcomes.iter().any(alarmed(owner, Reason::Fence));
            assert!(paged, "{name}: {outcomes:?}");
        }
    }
}

#[test]
fn a_relisting_on_a_tick_that_holds_the_release_back_starts_the_kept_listing_again() {
    for paired in [true, false] {
        for owner_first in [true, false] {
            for stray in [false, true] {
                let name = format!("paired {paired}, owner first {owner_first}, a stray {stray}");
                let (mut set, first, last) = Set::due(paired, owner_first);
                let shown = if stray {
                    crate::failover::sim::host(9)
                } else {
                    first
                };
                let bounds = set.cell.bounds.clone();
                list(&mut set.cell, shown);
                let spent = bounds.clone().spent();
                (set.cell.bounds, set.cell.zone.bounds) = (spent.clone(), spent);
                let outcomes = set.tick();
                let held = |of: &Outcome| {
                    matches!(of.step, Step::ReleaseAttach { host, .. } if host == last)
                        && of.verdict == Verdict::Wait(Reason::Budget)
                };
                assert!(outcomes.iter().any(held), "{name}: {outcomes:?}");
                (set.cell.bounds, set.cell.zone.bounds) = (bounds.clone(), bounds.clone());
                unlist(&mut set.cell, shown);
                let from = set.cell.now_us;
                let standby = set.standby;
                let seen = run(&mut set.cell, Some(standby), TICKS, |cell| {
                    cell.volume(1).fenced(last)
                });
                assert!(set.cell.volume(1).fenced(last), "{name}: no fence");
                let settle = bounds.config().detach_settle_us;
                let at = seen.last().unwrap().0;
                assert!(
                    at >= from + settle,
                    "{name}: the write at {at}, unlisted from {from}"
                );
                set.completes(&name);
            }
        }
    }
}
