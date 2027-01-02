use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::loss::{CreateError, ListedLayout, Provider, SettleError};
use crate::failover::planned::REQUEST_LEN;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{
    EventKind, Host, Layout, LayoutRefusal, Record, VolumeId, VolumeRecord,
};
use crate::failover::report::VolumeEntry;
use crate::failover::sim::on_threads;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::sources::{
    AttachReply, Attacher, Delivery, DetachReply, RequestSink, Unreachable, Witness,
};
use crate::storage::store::sim::Arm;
use crate::storage::store::{Key, Outcome as Written, Refusal, Tracked, Write};

use super::actuate::{After, Cell, Faults, Hook, Loop, plant_volume, shard};
use super::directory::instance;
use super::observe::volume;
use super::takeover_fence::{
    FRESH_US, TICKS, alarmed, attachments, detach_calls, fenced_cell, first_at, free_host, listed,
    nominated_tick, nomination, plant_shard, run,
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
        Self::ended(paired).last_due(owner_first)
    }

    fn both_due(paired: bool) -> Self {
        Self::ended(paired).both_kept()
    }

    fn both_kept(mut self) -> Self {
        let hosts = [self.owner, self.third];
        for host in hosts {
            unlist(&mut self.cell, host);
        }
        for _ in 0..TICKS {
            if hosts.iter().all(|&host| self.kept_ids(host).is_some()) {
                break;
            }
            self.tick();
        }
        let bounds = self.cell.bounds.clone();
        let due = self.cell.now_us + bounds.config().detach_settle_us;
        let spent = bounds.clone().spent();
        (self.cell.bounds, self.cell.zone.bounds) = (spent.clone(), spent);
        while self.cell.now_us < due {
            self.tick();
        }
        (self.cell.bounds, self.cell.zone.bounds) = (bounds.clone(), bounds);
        let kept = hosts.map(|host| self.kept_ids(host).is_some());
        assert_eq!(kept, [true; 2], "both hosts are due");
        self
    }

    fn order(&self, owner_first: bool) -> (Host, Host) {
        match owner_first {
            true => (self.owner, self.third),
            false => (self.third, self.owner),
        }
    }

    fn kept_ids(&self, host: Host) -> Option<&[String]> {
        let seq = self.cell.volume(1).latest_entry(host).unwrap().0;
        let kept = (self.cell.zone.clean).get(&(shard(1), volume(1), seq));
        kept.map(|kept| kept.ids())
    }

    fn kept_shown(&self, host: Host) -> usize {
        let seq = self.cell.volume(1).latest_entry(host).unwrap().0;
        let kept = (self.cell.zone.clean).get(&(shard(1), volume(1), seq));
        kept.map_or(0, |kept| kept.shown())
    }

    fn keeps(&mut self, last: Host) -> u64 {
        unlist(&mut self.cell, last);
        let standby = Some(self.standby);
        let seq = self.cell.volume(1).latest_entry(last).unwrap().0;
        let kept = |cell: &Cell| (cell.zone.clean).contains_key(&(shard(1), volume(1), seq));
        let seen = run(&mut self.cell, standby, TICKS, kept);
        assert!(kept(&self.cell), "no kept listing of {last:?}");
        seen.last().unwrap().0
    }

    fn last_due(mut self, owner_first: bool) -> (Self, Host, Host) {
        let (first, last) = self.order(owner_first);
        let standby = Some(self.standby);
        unlist(&mut self.cell, first);
        run(&mut self.cell, standby, TICKS, |cell| {
            cell.volume(1).fenced(first)
        });
        assert!(
            self.cell.volume(1).fenced(first),
            "{first:?} takes no fence"
        );
        let kept = self.keeps(last);
        let config = self.cell.bounds.config();
        let at = kept + config.tick_us + config.detach_settle_us;
        while self.cell.now_us < at {
            self.tick();
        }
        assert!(
            !self.cell.volume(1).fenced(last),
            "{last:?} is fenced early"
        );
        (self, first, last)
    }

    fn withheld(paired: bool, owner_first: bool) -> (Self, Host, Host) {
        let mut set = Self::ended(paired);
        let (first, last) = set.order(owner_first);
        set.keeps(last);
        unlist(&mut set.cell, first);
        for _ in 0..TICKS {
            if set.cell.volume(1).fenced(first) {
                break;
            }
            let mut survey = set.cell.survey_of(nominating(&set.cell, set.standby));
            (survey.edit().plan.steps).retain(|step| *step != releases(last));
            set.cell.actuate(&survey);
            set.cell.after_actuate();
        }
        let fenced = [first, last].map(|host| set.cell.volume(1).fenced(host));
        assert_eq!(fenced, [true, false], "{first:?} is fenced alone");
        let ids = set.kept_ids(last).expect("the first listing stands");
        assert!(ids.contains(&row(first)), "{first:?} is attached in it");
        (set, first, last)
    }

    fn parks_last(&mut self, name: &str) {
        self.cell.fault_next(Arm::Hold);
        self.tick();
        let store = self.cell.store().0.borrow();
        let parked: Vec<_> = store.parked().iter().collect();
        let [(Key::Volume(at), Write::Exact { value, .. })] = parked[..] else {
            panic!("{name}: {parked:?}");
        };
        let next = VolumeRecord::decode(value).unwrap();
        assert_eq!(
            (*at, next.fenced_beside(self.standby)),
            (volume(1), Ok(())),
            "{name}: the parked write is not the last one"
        );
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
        both.peer.doubts.volumes.clear();
        both.cell.borrow_mut().zone.doubts.volumes.clear();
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
        for (owner_first, at) in [(true, 0), (false, 0)] {
            for around in each {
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

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shown {
    Fenced,
    Closing,
    Unnamed,
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Beside {
    Clear,
    Restarted,
    Discarded(Key),
    ReceiptUnread { restarts: bool },
    SpareUnread,
    NoDirectory,
    BarrierUnwritten,
}

#[test]
fn a_last_write_in_flight_loses_at_the_next_actuation_whatever_the_listing_and_the_reads_give() {
    let shown = [
        Shown::Fenced,
        Shown::Closing,
        Shown::Unnamed,
        Shown::Nothing,
    ];
    let beside = [
        Beside::Clear,
        Beside::Restarted,
        Beside::Discarded(Key::Replacement(shard(1))),
        Beside::Discarded(Key::Shard(shard(1))),
        Beside::ReceiptUnread { restarts: false },
        Beside::ReceiptUnread { restarts: true },
        Beside::SpareUnread,
        Beside::NoDirectory,
        Beside::BarrierUnwritten,
    ];
    on_threads(4, |at| {
        let (paired, owner_first) = (at < 2, at % 2 == 0);
        for shown in shown {
            for beside in beside {
                let name =
                    format!("paired {paired}, owner first {owner_first}, {shown:?}, {beside:?}");
                in_flight(paired, owner_first, (shown, beside), &name);
            }
        }
    });
}

fn in_flight(paired: bool, owner_first: bool, (shown, beside): (Shown, Beside), name: &str) {
    let key = Key::Volume(volume(1));
    let (mut set, first, last) = Set::due(paired, owner_first);
    let before = set.cell.volume(1);
    set.parks_last(name);
    assert_eq!(set.cell.volume(1), before, "{name}: the write landed");
    let listed = match shown {
        Shown::Fenced => Some(first),
        Shown::Closing => Some(last),
        Shown::Unnamed => Some(crate::failover::sim::host(9)),
        Shown::Nothing => None,
    };
    if let Some(listed) = listed {
        list(&mut set.cell, listed);
    }
    match beside {
        Beside::Clear | Beside::NoDirectory => {}
        Beside::Restarted => set.cell.restart(),
        Beside::Discarded(unread) => {
            set.cell.restart();
            drop(set.cell.survey_of(nominating(&set.cell, set.standby)));
            set.cell.after_actuate();
            set.cell.faults.borrow_mut().unread = Some(unread);
        }
        Beside::ReceiptUnread { restarts } => {
            if restarts {
                set.cell.restart();
            }
            set.cell.faults.borrow_mut().unread = Some(Key::Replacement(shard(1)));
        }
        Beside::SpareUnread => {
            set.cell.restart();
            plant_shard(&set.cell, |record| {
                record.spare = Some((volume(9), set.standby))
            });
            set.cell.faults.borrow_mut().unread = Some(Key::Volume(volume(9)));
        }
        Beside::BarrierUnwritten => {
            set.cell.faults.borrow_mut().unwritten.push(key);
            set.tick();
            set.cell.faults.borrow_mut().unwritten.clear();
            set.cell.fixture.world.faults.volumes = true;
        }
    }
    let from = volume_commits(&set.cell);
    if beside == Beside::NoDirectory {
        let (cell, unread) = (&mut set.cell, Err(Unreachable));
        let survey = (cell.zone).survey(unread, &mut cell.fixture.world, cell.now_us);
        assert!(survey.observation().zone.is_err(), "{name}");
        cell.actuate(&survey);
        cell.after_actuate();
    } else {
        set.tick();
    }
    assert!(volume_commits(&set.cell) > from, "{name}: no write-back");
    let ahead = set.cell.volume(1);
    assert_eq!(set.cell.store().release(), LOST, "{name}");
    assert_eq!(
        set.cell.volume(1),
        ahead,
        "{name}: the write in flight landed"
    );
    if shown != Shown::Unnamed {
        set.holds(name);
    }
    assert!(shown == Shown::Nothing || !set.complete(), "{name}");
    set.cell.faults.borrow_mut().unread = None;
    set.cell.fixture.world.faults.volumes = false;
    if beside == Beside::SpareUnread {
        plant_shard(&set.cell, |record| record.spare = None);
    }
    attachments(&mut set.cell).retain(|id| *id != row(crate::failover::sim::host(9)));
    set.completes(name);
}

fn volume_commits(cell: &Cell) -> usize {
    let key = Key::Volume(volume(1));
    cell.store().0.borrow().commit_count(&key)
}

const LOST: [Written; 1] = [Written::NotCommitted(Refusal::Condition)];

const ORDERS: [(bool, bool); 4] = [(true, true), (true, false), (false, true), (false, false)];

#[test]
fn a_start_whose_surveys_read_no_records_of_the_shard_writes_back_at_the_first_one_that_does() {
    for unread in [Key::Shard(shard(1)), Key::Volume(volume(1))] {
        for (paired, owner_first) in ORDERS {
            let name = format!("{unread:?}, paired {paired}, owner first {owner_first}");
            let (mut set, first, _) = Set::due(paired, owner_first);
            set.parks_last(&name);
            set.cell.restart();
            set.cell.faults.borrow_mut().unread = Some(unread);
            let from = volume_commits(&set.cell);
            for _ in 0..3 {
                set.tick();
            }
            assert_eq!(volume_commits(&set.cell), from, "{name}: a blind write");
            set.cell.faults.borrow_mut().unread = None;
            list(&mut set.cell, first);
            set.tick();
            assert!(volume_commits(&set.cell) > from, "{name}: no write-back");
            assert_eq!(set.cell.store().release(), LOST, "{name}");
            assert!(!set.complete(), "{name}: the write in flight landed");
            set.completes(&name);
        }
    }
}

#[test]
fn a_fence_pays_one_write_back_for_an_unknown_reply_and_one_behind_a_start_and_no_other() {
    for (row, restarts, extra) in [("a clean fence", false, 0), ("a start inside it", true, 1)] {
        let mut set = Set::ended(true);
        for host in [set.owner, set.third] {
            unlist(&mut set.cell, host);
        }
        if restarts {
            set.cell.restart();
        }
        let from = volume_commits(&set.cell);
        set.completes(row);
        assert_eq!(volume_commits(&set.cell) - from, 2 + extra, "{row}");
    }
    let (mut set, _, last) = Set::due(true, true);
    let from = volume_commits(&set.cell);
    set.cell.fault_next(Arm::Timeout { commit: false });
    set.tick();
    assert_eq!(volume_commits(&set.cell), from, "the reply is unknown");
    set.tick();
    assert!(set.cell.volume(1).fenced(last));
    assert_eq!(
        volume_commits(&set.cell) - from,
        2,
        "the write-back and the mark"
    );
    for _ in 0..3 {
        set.tick();
    }
    assert_eq!(
        volume_commits(&set.cell) - from,
        2,
        "the doubt is settled once"
    );
}

#[test]
fn a_peer_s_last_write_parked_behind_a_clean_listing_completes_the_set_and_the_next_actuation_pages()
 {
    for paired in [true, false] {
        for around in [Around::Surveyed, Around::Listed, Around::Whole] {
            let name = format!("paired {paired}, {around:?}");
            let mut both = Both::due(paired);
            let ([owner, _], standby) = (both.set, both.standby);
            let theirs = both.peer_survey();
            let mine: Rc<RefCell<Option<Survey>>> = Rc::default();
            let (cell, kept) = (both.cell.clone(), mine.clone());
            let ahead: Then = Box::new(move || {
                let mut cell = cell.borrow_mut();
                if !matches!(around, Around::Listed) {
                    list(&mut cell, owner);
                }
                let entries = nominating(&cell, standby);
                let survey = cell.survey_of(entries);
                match around {
                    Around::Whole => drop(cell.actuate(&survey)),
                    _ => *kept.borrow_mut() = Some(survey),
                }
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
            if let Some(survey) = mine.borrow_mut().take() {
                cell.actuate(&survey);
            }
            cell.after_actuate();
            let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            let paged = outcomes.iter().any(alarmed(owner, Reason::Fence));
            assert!(paged, "{name}: {outcomes:?}");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Holds {
    Budget,
    Discarded,
    ReceiptUnread,
    Writer,
}

#[test]
fn a_relisting_that_one_survey_or_one_writer_alone_sees_starts_the_kept_listing_again() {
    let each = [
        Holds::Budget,
        Holds::Discarded,
        Holds::ReceiptUnread,
        Holds::Writer,
    ];
    for paired in [true, false] {
        for owner_first in [true, false] {
            for (attached, stray, holds) in [(false, false), (false, true), (true, false)]
                .into_iter()
                .flat_map(|(attached, stray)| each.map(|holds| (attached, stray, holds)))
                .filter(|(attached, _, holds)| !(*attached && *holds == Holds::Writer))
            {
                let name = format!(
                    "paired {paired}, owner first {owner_first}, attached in the first listing \
                     {attached}, a stray {stray}, {holds:?}"
                );
                let (mut set, first, last) = match attached {
                    true => Set::withheld(paired, owner_first),
                    false => Set::due(paired, owner_first),
                };
                let shown = if stray {
                    crate::failover::sim::host(9)
                } else {
                    first
                };
                let bounds = set.cell.bounds.clone();
                let clean = attachments(&mut set.cell).clone();
                if holds != Holds::Writer {
                    list(&mut set.cell, shown);
                }
                match holds {
                    Holds::Budget => {
                        let spent = bounds.clone().spent();
                        (set.cell.bounds, set.cell.zone.bounds) = (spent.clone(), spent);
                    }
                    Holds::ReceiptUnread => {
                        set.cell.faults.borrow_mut().unread = Some(Key::Replacement(shard(1)));
                    }
                    Holds::Writer => {
                        let mut rows = clean.clone();
                        rows.push(row(shown));
                        let answers = &mut set.cell.fixture.world.faults.answers;
                        answers.insert(volume(1), [Ok(clean), Ok(rows)].into());
                    }
                    Holds::Discarded => {}
                }
                if holds == Holds::Discarded {
                    drop(set.cell.survey_of(nominating(&set.cell, set.standby)));
                    set.cell.after_actuate();
                } else {
                    set.tick();
                }
                if holds == Holds::Writer {
                    let left = &set.cell.fixture.world.faults.answers[&volume(1)];
                    assert!(left.is_empty(), "{name}: the writer took no listing");
                }
                assert!(!set.cell.volume(1).fenced(last), "{name}: the write landed");
                (set.cell.bounds, set.cell.zone.bounds) = (bounds.clone(), bounds.clone());
                set.cell.faults.borrow_mut().unread = None;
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

/// A stray instance in a complete listing holds the write, so the first listing stands while the strays come and go.
#[test]
fn a_kept_listing_holds_the_instances_of_the_last_settle_time_alone() {
    let (mut set, _, last) = Set::due(true, true);
    let config = set.cell.bounds.config();
    let recent = usize::try_from((config.detach_settle_us + config.tick_us) / config.tick_us);
    let recent = recent.unwrap() + 1;
    let strays = 4 * recent as u64;
    let own = attachments(&mut set.cell).clone();
    for number in 0..strays {
        let mut rows = own.clone();
        rows.push(row(crate::failover::sim::host(100 + number)));
        *attachments(&mut set.cell) = rows;
        set.tick();
        assert!(!set.cell.volume(1).fenced(last), "stray {number}");
        let kept = set.kept_shown(last);
        assert!(kept <= recent + 1, "stray {number}: {kept} instances");
    }
    *attachments(&mut set.cell) = own;
    set.completes("the strays are gone");
}

#[test]
fn a_tick_with_no_records_beside_the_standby_s_own_instance_alone_delays_no_last_write() {
    for known in [true, false] {
        for (paired, owner_first) in ORDERS {
            let name = format!("known {known}, paired {paired}, owner first {owner_first}");
            let set = Set::ended(paired);
            let standby = set.standby;
            if !known {
                plant_volume(&set.cell, 1, |held| {
                    let entry = held.events.iter_mut().rfind(|entry| entry.host == standby);
                    entry.unwrap().instance = None;
                });
            }
            let (mut set, _, last) = set.last_due(owner_first);
            assert_eq!(*attachments(&mut set.cell), [row(standby)], "{name}");
            assert!(set.kept_ids(last).is_some(), "{name}: no first listing");
            set.cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
            set.tick();
            assert!(!set.complete(), "{name}: a write on a tick with no records");
            set.cell.faults.borrow_mut().unread = None;
            set.tick();
            assert!(set.complete(), "{name}: the last write waits");
            set.cell.clean();
        }
    }
}

fn releases(host: Host) -> Step {
    Step::ReleaseAttach {
        shard: shard(1),
        host,
    }
}

fn release_verdicts(seen: &[(u64, Vec<Outcome>)], last: Host, from: u64) -> Vec<Verdict> {
    let behind = seen.iter().filter(|(at, _)| *at >= from);
    let rows = behind.flat_map(|(_, outcomes)| outcomes);
    let rows = rows.filter(|of| of.step == releases(last));
    rows.map(|of| of.verdict).collect()
}

#[test]
fn a_stray_instance_in_one_writer_s_last_listing_starts_the_other_host_s_kept_listing_again() {
    for paired in [true, false] {
        let mut set = Set::both_due(paired);
        let (hosts, standby) = ([set.owner, set.third], set.standby);
        let settle = set.cell.bounds.config().detach_settle_us;
        let clean = attachments(&mut set.cell).clone();
        let mut rows = clean.clone();
        rows.push(row(crate::failover::sim::host(9)));
        let answers = &mut set.cell.fixture.world.faults.answers;
        answers.insert(volume(1), [Ok(clean), Ok(rows)].into());
        let from = set.cell.now_us;
        set.tick();
        let left = &set.cell.fixture.world.faults.answers[&volume(1)];
        assert!(left.is_empty(), "paired {paired}: no last listing");
        let fenced = |cell: &Cell| hosts.map(|host| cell.volume(1).fenced(host));
        assert_eq!(fenced(&set.cell), [false; 2], "paired {paired}");
        let seen = run(&mut set.cell, Some(standby), TICKS, |cell| {
            fenced(cell).contains(&true)
        });
        let at = seen.last().unwrap().0;
        assert!(
            at >= from + settle,
            "paired {paired}: a write at {at}, the stray instance at {from}"
        );
        set.completes(&format!("paired {paired}"));
    }
}

#[test]
fn a_start_writes_nothing_back_over_a_record_that_it_may_not_write_and_settles_its_own_write_there()
{
    let _narrow = crate::storage::store_tests::narrow_writer();
    use super::wide_record::{NARROW_END, chain_ending_at};
    use crate::failover::records::Reach;
    type Plant = fn(&Cell);
    let plants: [(&str, Plant); 5] = [
        ("a record it may write", |_| {}),
        ("instance reach", |cell| {
            plant_shard(cell, |record| {
                (record.reach, record.standby) = (Reach::Instance, None)
            })
        }),
        ("attached reach", |cell| {
            plant_shard(cell, |record| {
                (record.reach, record.standby) = (Reach::Attached, None)
            })
        }),
        ("a format past the writer", |cell| {
            chain_ending_at(cell, NARROW_END + 9)
        }),
        ("a volume of another shard", |cell| {
            plant_volume(cell, 1, |held| held.shard = Some(shard(2)))
        }),
    ];
    for (at, (row, plant)) in plants.into_iter().enumerate() {
        for own in [false, true] {
            let (mut set, ..) = Set::due(true, true);
            if own {
                set.cell.fault_next(Arm::Hold);
                set.tick();
            } else {
                set.cell.restart();
            }
            let (record, held) = (set.cell.shard(1), set.cell.volume(1));
            plant(&set.cell);
            let from = volume_commits(&set.cell);
            let mut survey = set.cell.survey_of(nominating(&set.cell, set.standby));
            let zone = survey.observation().zone.as_ref().unwrap();
            assert!(matches!(zone.shards[0].records, Ok(Some(_))), "{row}");
            survey.edit().plan.steps.clear();
            set.cell.actuate(&survey);
            let written = volume_commits(&set.cell) - from;
            assert_eq!(written, usize::from(own || at == 0), "{row}, own {own}");
            if own || !["instance reach", "a volume of another shard"].contains(&row) {
                continue;
            }
            plant_shard(&set.cell, |planted| *planted = record);
            plant_volume(&set.cell, 1, |planted| *planted = held);
            let from = volume_commits(&set.cell);
            for _ in 0..2 {
                let mut survey = set.cell.survey_of(nominating(&set.cell, set.standby));
                survey.edit().plan.steps.clear();
                set.cell.actuate(&survey);
                let written = volume_commits(&set.cell) - from;
                assert_eq!(written, 1, "{row}: once the record may be written");
            }
        }
    }
}

#[test]
fn a_last_write_that_the_store_refuses_or_leaves_unknown_on_every_tick_alarms_fence_at_the_bound() {
    use super::actuate::plant_stored;
    let key = Key::Volume(volume(1));
    for refused in [true, false] {
        for (paired, owner_first) in ORDERS {
            let name = format!("refused {refused}, paired {paired}, owner first {owner_first}");
            let mut set = Set::ended(paired);
            let (_, last) = set.order(owner_first);
            let seen = run(&mut set.cell, Some(set.standby), TICKS, |cell| {
                detach_calls(cell, last) > 0
            });
            let asked = seen.last().unwrap().0;
            let mut set = set.both_kept();
            let bounds = set.cell.bounds.clone();
            let tick_us = bounds.config().tick_us;
            let due = asked + tick_us + bounds.fence_us();
            if !refused {
                set.cell.faults.borrow_mut().unwritten.push(key);
            }
            let mut seen = Vec::new();
            while set.cell.now_us <= due + 3 * tick_us {
                if refused {
                    let store = set.cell.store().clone();
                    let moves: Then = Box::new(move || plant_stored(&store, volume(1), |_| {}));
                    *set.cell.hook.borrow_mut() = Some((key, moves));
                }
                let at = set.cell.now_us;
                let entries = nominating(&set.cell, set.standby);
                let mut survey = set.cell.survey_of(entries);
                (survey.edit().plan.steps).retain(|step| *step == releases(last));
                seen.push((at, set.cell.actuate(&survey)));
                set.cell.after_actuate();
                assert!(set.cell.hook.borrow().is_none(), "{name}: no write at {at}");
                assert!(!set.cell.volume(1).fenced(last), "{name} at {at}");
            }
            set.cell.faults.borrow_mut().unwritten.clear();
            let alarm = first_at(&seen, alarmed(last, Reason::Fence));
            assert_eq!(alarm, Some(due), "{name}: asked for at {asked}");
            let behind = release_verdicts(&seen, last, due);
            let verdicts = release_verdicts(&seen, last, 0);
            let ahead = &verdicts[..verdicts.len() - behind.len()];
            let wait = Verdict::Wait(match refused {
                true => Reason::Moved,
                false => Reason::Unknown,
            });
            assert!(
                ahead.len() > 2 && ahead.iter().all(|verdict| *verdict == wait),
                "{name}: {ahead:?}"
            );
            let bounded = |verdict: &Verdict| *verdict == Verdict::Alarm(Reason::Fence);
            assert!(
                behind.len() > 2 && behind.iter().all(bounded),
                "{name}: {behind:?}"
            );
            set.completes(&name);
        }
    }
}

#[test]
fn a_marked_host_that_stays_listed_holds_the_other_s_release_to_the_fence_s_bound() {
    for paired in [true, false] {
        for owner_first in [true, false] {
            let name = format!("paired {paired}, owner first {owner_first}");
            let (mut set, first, last) = Set::due(paired, owner_first);
            let bounds = set.cell.bounds.clone();
            let (from, tick_us) = (set.cell.now_us, bounds.config().tick_us);
            list(&mut set.cell, first);
            let mut seen = Vec::new();
            while set.cell.now_us <= from + bounds.fence_us() + 3 * tick_us {
                let at = set.cell.now_us;
                seen.push((at, set.tick()));
                set.holds(&name);
            }
            let alarm = first_at(&seen, alarmed(last, Reason::Fence));
            let alarm = alarm.unwrap_or_else(|| panic!("{name}: no alarm of {last:?}"));
            assert!(
                alarm <= from + bounds.fence_us(),
                "{name}: the alarm at {alarm}"
            );
            let behind = release_verdicts(&seen, last, alarm);
            let gone = set.cell.volume(1).marked(first).is_none();
            let bounded = |verdict: &Verdict| match verdict {
                Verdict::Alarm(Reason::Fence) => true,
                Verdict::Alarm(Reason::Foreign) => gone,
                _ => false,
            };
            assert!(
                behind.len() > 2 && behind.iter().all(bounded),
                "{name}: {behind:?}"
            );
            set.completes(&name);
        }
    }
}

#[test]
fn a_host_that_comes_and_goes_costs_no_write_and_alarms_fence_for_the_host_still_owed() {
    for paired in [true, false] {
        for owner_first in [true, false] {
            let name = format!("paired {paired}, owner first {owner_first}");
            let (mut set, first, last) = Set::due(paired, owner_first);
            let (fence_us, tick_us) =
                (set.cell.bounds.fence_us(), set.cell.bounds.config().tick_us);
            let (from, before) = (set.cell.now_us, volume_commits(&set.cell));
            let (mut sightings, mut seen) = (0, Vec::new());
            while set.cell.now_us <= from + fence_us + 2 * tick_us {
                match sightings * 2 == seen.len() {
                    true => {
                        list(&mut set.cell, first);
                        sightings += 1;
                    }
                    false => unlist(&mut set.cell, first),
                }
                let at = set.cell.now_us;
                seen.push((at, set.tick()));
                set.holds(&name);
            }
            assert!(!set.cell.volume(1).fenced(last), "{name}");
            assert!(
                sightings > 2 && volume_commits(&set.cell) == before,
                "{name}"
            );
            let alarm = first_at(&seen, alarmed(last, Reason::Fence));
            let alarm = alarm.unwrap_or_else(|| panic!("{name}: no alarm of {last:?}"));
            assert!(
                alarm <= from + fence_us,
                "{name}: the alarm at {alarm}, from {from}"
            );
            set.completes(&name);
        }
    }
}

#[test]
fn a_last_listing_that_fails_on_every_tick_keeps_the_fence_open_and_alarms_fence() {
    for paired in [true, false] {
        for owner_first in [true, false] {
            let name = format!("paired {paired}, owner first {owner_first}");
            let (mut set, _, last) = Set::due(paired, owner_first);
            let (from, fence_us) = (set.cell.now_us, set.cell.bounds.fence_us());
            let tick_us = set.cell.bounds.config().tick_us;
            let (mut seen, mut asked) = (Vec::new(), 0);
            while set.cell.now_us <= from + fence_us + 2 * tick_us {
                let rows = attachments(&mut set.cell).clone();
                let answers = &mut set.cell.fixture.world.faults.answers;
                let answers = answers.entry(volume(1)).or_default();
                answers.clear();
                answers.extend([Ok(rows), Err(Unlisted)]);
                let at = set.cell.now_us;
                seen.push((at, set.tick()));
                let left = &set.cell.fixture.world.faults.answers[&volume(1)];
                asked += usize::from(left.is_empty());
                assert!(!set.cell.volume(1).fenced(last), "{name} at {at}");
            }
            assert!(asked > 1, "{name}: the writer asked {asked} times");
            let alarm = first_at(&seen, alarmed(last, Reason::Fence));
            let alarm = alarm.unwrap_or_else(|| panic!("{name}: no alarm of {last:?}"));
            assert!(
                alarm <= from + fence_us,
                "{name}: the alarm at {alarm}, from {from}"
            );
            let behind = release_verdicts(&seen, last, alarm);
            let bounded = |verdict: &Verdict| *verdict == Verdict::Alarm(Reason::Fence);
            assert!(behind.iter().all(bounded), "{name}: {behind:?}");
            set.cell.fixture.world.faults.answers.clear();
            set.completes(&name);
        }
    }
}

#[test]
fn a_last_write_lands_on_a_tick_with_no_call_left_since_its_listing_spends_none() {
    for paired in [true, false] {
        let (mut set, _, last) = Set::due(paired, true);
        let calls = set.cell.bounds.clone().uncalled();
        (set.cell.bounds, set.cell.zone.bounds) = (calls.clone(), calls);
        set.tick();
        assert!(set.cell.volume(1).fenced(last), "paired {paired}");
    }
}

#[test]
fn a_marked_host_alarms_fence_on_each_tick_that_sights_it_whatever_the_plan_holds() {
    for unreadable in [false, true] {
        for owner_first in [true, false] {
            let name = format!("unreadable {unreadable}, owner first {owner_first}");
            let (mut set, first, last) = Set::due(true, owner_first);
            assert!(set.cell.volume(1).marked(first).is_some(), "{name}");
            let mut rows = attachments(&mut set.cell).clone();
            rows.push(row(first));
            if unreadable {
                rows.push("unreadable".to_owned());
                *attachments(&mut set.cell) = rows;
            } else {
                let answers = &mut set.cell.fixture.world.faults.answers;
                answers.entry(volume(1)).or_default().push_back(Ok(rows));
            }
            let (survey, outcomes) = nominated_tick(&mut set.cell, set.standby, FRESH_US);
            let detaches =
                |step: &Step| matches!(step, Step::Detach { host, .. } if *host == first);
            assert!(!survey.plan().steps.iter().any(detaches), "{name}");
            let alarms = outcomes
                .iter()
                .filter(|of| alarmed(first, Reason::Fence)(of));
            assert_eq!(alarms.count(), 1, "{name}: {outcomes:?}");
            assert!(!set.cell.volume(1).fenced(last), "{name}");
            attachments(&mut set.cell).retain(|id| id != "unreadable");
            set.completes(&name);
        }
    }
}

#[test]
fn a_first_listing_that_lists_ahead_of_its_survey_s_shard_read_is_the_step_s_own() {
    let mut set = Set::ended(true);
    let (last, standby) = (set.third, set.standby);
    unlist(&mut set.cell, last);
    let own = attachments(&mut set.cell).clone();
    let seq = set.cell.volume(1).latest_entry(last).unwrap().0;
    let entry = (shard(1), volume(1), seq);
    let mut marked = own.clone();
    marked.reverse();
    assert_ne!(own, marked, "two orders of the same rows");
    for _ in 0..TICKS {
        if set.cell.zone.clean.contains_key(&entry) {
            break;
        }
        let answers = &mut set.cell.fixture.world.faults.answers;
        let answers = answers.entry(volume(1)).or_default();
        answers.clear();
        answers.extend(vec![Ok(marked.clone()); 4]);
        nominated_tick(&mut set.cell, standby, FRESH_US);
    }
    assert_eq!(set.cell.zone.clean[&entry].ids(), &marked[..]);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Moves {
    Nothing,
    Owner,
    Active,
}

#[test]
fn a_gone_write_asks_the_last_listing_of_the_owner_that_the_shard_record_names_behind_its_volume_read()
 {
    use super::actuate::{plant_stored, stored};
    use super::takeover_fence::plant_shard_of;
    use crate::failover::records::ERA;
    use crate::storage::store::Store;
    for moves in [Moves::Nothing, Moves::Owner, Moves::Active] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        cell.drops = false;
        plant_volume(&cell, 1, |held| {
            held.pairs.retain(|pair| pair.host != third);
            let entry = held.events.iter_mut().rfind(|entry| entry.host == third);
            entry.unwrap().kind = EventKind::Ended;
        });
        unlist(&mut cell, third);
        let seq = cell.volume(1).latest_entry(third).unwrap().0;
        let kept = (shard(1), volume(1), seq);
        cell.run_until(TICKS, |cell| cell.zone.clean.contains_key(&kept));
        let config = cell.bounds.config();
        let settled = cell.now_us + config.detach_settle_us;
        while cell.now_us < settled {
            cell.tick();
        }
        assert!(!cell.volume(1).fenced(third), "{moves:?}: an early release");
        let survey = cell.survey();
        let mut record = cell.shard(1);
        if moves == Moves::Active {
            record.active = volume(9);
            let mut other = cell.volume(1);
            other.volume = record.active;
            let key = Key::Volume(other.volume);
            let write = Write::Create(other.encoded(&key).unwrap());
            let written = cell.store().clone().write(&key, &write);
            assert!(matches!(written, Written::Committed(_)), "{written:?}");
        } else {
            (record.owner, record.standby) = (standby, Some(owner));
            record.attempts += 1;
        }
        if moves != Moves::Nothing {
            let store = cell.store().clone();
            let moved = move || {
                plant_stored(&store, volume(1), |held| {
                    let entry = held.events.iter_mut().rfind(|entry| entry.host == standby);
                    entry.unwrap().kind = EventKind::Ended;
                    held.push(EventKind::Detach, standby, ERA).unwrap();
                });
                plant_shard_of(&store, record);
            };
            let (faults, key) = (cell.faults.clone(), Key::Volume(volume(1)));
            let behind_the_witness: Then =
                Box::new(move || faults.borrow_mut().before = Some((key, Box::new(moved))));
            cell.faults.borrow_mut().before = Some((key, behind_the_witness));
        }
        cell.actuate(&survey);
        assert!(cell.faults.borrow().before.is_none(), "{moves:?}");
        let held: VolumeRecord = stored(cell.store(), Key::Volume(volume(1)));
        let lands = moves == Moves::Nothing;
        assert_eq!(held.fenced(third), lands, "{moves:?}: {held:?}");
        if moves == Moves::Owner {
            assert!(listed(&cell, standby) && held.fenced(standby));
            assert!(held.fenced_beside(owner).is_err());
        }
    }
}

#[path = "last_mark_takeover.rs"]
mod takeover;

#[path = "last_mark_seen.rs"]
mod seen;

#[path = "last_mark_foreign.rs"]
mod foreign;
