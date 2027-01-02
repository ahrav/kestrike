use super::super::takeover_detach::{Table, local_of, take_over};
use super::*;
use crate::failover::fresh::tests::registrant;
use crate::failover::restart::tests::Stored;
use crate::failover::takeover::Check;

pub(super) struct Drive {
    table: RefCell<Table>,
    local: Stored,
    standby: Host,
    pair: crate::failover::evidence::Pair,
}

impl Drive {
    pub(super) fn of(cell: &Cell, (owner, standby): (Host, Host)) -> Self {
        let held = cell.volume(1);
        let mut recorded = held.pairs.iter();
        let holder = recorded.find(|pair| pair.host == owner).unwrap().pair;
        let pair = held.enrolled(standby).unwrap();
        let entries = vec![registrant(holder, 1, true), registrant(pair, 2, false)];
        Self {
            table: RefCell::new(Table { entries, rtype: 2 }),
            local: local_of(standby, volume(1), pair),
            standby,
            pair,
        }
    }

    fn refuses(&self, cell: &Cell, row: &str) {
        assert!(
            cell.volume(1).fenced_beside(self.standby).is_ok(),
            "{row}: the marks refuse, not the listing"
        );
        self.waits(cell, row);
    }

    pub(super) fn waits(&self, cell: &Cell, row: &str) {
        let before = (cell.shard(1), cell.volume(1));
        let refused = take_over(cell, &self.table, (self.standby, self.pair), &self.local);
        let refused = refused.expect_err(row);
        assert_eq!(
            (refused.check, refused.recovery),
            (Check::Unfenced, None),
            "{row}"
        );
        assert_eq!((cell.shard(1), cell.volume(1)), before, "{row}: a write");
    }

    fn starts(&self, cell: &Cell, row: &str) {
        let taken = take_over(cell, &self.table, (self.standby, self.pair), &self.local);
        taken.expect(row);
        assert_eq!(cell.shard(1).owner, self.standby, "{row}");
    }
}

fn absent(cell: &mut Cell, host: Host) {
    let bound = instance(host.get());
    cell.fixture.world.detach(volume(1), bound);
}

fn completed(set: &mut Set, row: &str) {
    let standby = set.standby;
    run(&mut set.cell, Some(standby), TICKS, |cell| {
        cell.volume(1).fenced_beside(standby).is_ok()
    });
    assert!(set.complete(), "{row}: no complete set");
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Order {
    ListedBehindTheLastMark,
    LandedAheadOfTheWriteBack { restarts: bool },
    SightedWhileTheShardIsUnread,
    StrayInOneWritersListing,
}

const ORDERS: [Order; 5] = [
    Order::ListedBehindTheLastMark,
    Order::LandedAheadOfTheWriteBack { restarts: false },
    Order::LandedAheadOfTheWriteBack { restarts: true },
    Order::SightedWhileTheShardIsUnread,
    Order::StrayInOneWritersListing,
];

#[test]
fn a_takeover_behind_each_order_that_lists_a_displaced_host_refuses_and_starts_once_it_is_gone() {
    let stray = crate::failover::sim::host(9);
    for order in ORDERS {
        for (paired, owner_first) in [(true, true), (true, false), (false, true), (false, false)] {
            let (mut set, first, last) = Set::due(paired, owner_first);
            let drive = Drive::of(&set.cell, (set.owner, set.standby));
            let name = format!("{order:?}, paired {paired}, owner first {owner_first}");
            match order {
                Order::ListedBehindTheLastMark => completed(&mut set, &name),
                Order::LandedAheadOfTheWriteBack { restarts } => {
                    set.cell.fault_next(Arm::Hold);
                    set.tick();
                    assert!(!set.complete(), "{name}: the write landed at once");
                    if restarts {
                        set.cell.restart();
                    }
                    assert_eq!(set.cell.store().release().len(), 1, "{name}");
                    assert!(set.complete(), "{name}: the write in flight lost");
                }
                Order::SightedWhileTheShardIsUnread => {
                    list(&mut set.cell, first);
                    set.cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
                    set.tick();
                    set.cell.faults.borrow_mut().unread = None;
                    unlist(&mut set.cell, first);
                    completed(&mut set, &name);
                }
                Order::StrayInOneWritersListing => {
                    let clean = attachments(&mut set.cell).clone();
                    let mut rows = clean.clone();
                    rows.push(row(stray));
                    let answers = &mut set.cell.fixture.world.faults.answers;
                    answers.insert(volume(1), [Ok(clean), Ok(rows)].into());
                    completed(&mut set, &name);
                    set.cell.fixture.world.faults.answers.clear();
                }
            }
            for host in [first, last, stray] {
                list(&mut set.cell, host);
                drive.refuses(&set.cell, &format!("{name}, {host:?} listed"));
                unlist(&mut set.cell, host);
            }
            drive.starts(&set.cell, &name);
            set.cell.clean();
        }
    }
}

#[test]
fn a_takeover_behind_a_peer_s_parked_last_write_refuses_and_starts_once_the_host_is_gone() {
    for paired in [true, false] {
        let mut both = Both::due(paired);
        let ([owner, _], standby) = (both.set, both.standby);
        let theirs = both.peer_survey();
        let cell = both.cell.clone();
        let behind: Then = Box::new(move || list(&mut cell.borrow_mut(), owner));
        park(&both, 1, Box::new(|| {}), behind);
        both.peer_actuate(&theirs);
        let mut cell = both.cell.borrow_mut();
        let name = format!("paired {paired}");
        assert!(listed(&cell, owner), "{name}");
        let drive = Drive::of(&cell, (owner, standby));
        drive.refuses(&cell, &name);
        unlist(&mut cell, owner);
        drive.starts(&cell, &name);
    }
}

#[test]
fn a_takeover_whose_own_instance_is_not_listed_refuses_and_starts_once_it_is() {
    let (mut set, ..) = Set::due(true, true);
    completed(&mut set, "the last mark");
    let drive = Drive::of(&set.cell, (set.owner, set.standby));
    absent(&mut set.cell, set.standby);
    drive.refuses(&set.cell, "the standby is not listed");
    set.cell
        .fixture
        .world
        .attach(volume(1), instance(set.standby.get()));
    drive.starts(&set.cell, "the standby is listed");
    set.cell.clean();
}

#[test]
fn a_standby_refused_behind_a_complete_fence_alarms_fence_at_the_bound_and_no_earlier() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Shows {
        AGoneHost,
        AStray,
        NoStandby,
        AHostToTheTakeoverAlone,
    }
    for shows in [
        Shows::AGoneHost,
        Shows::AStray,
        Shows::NoStandby,
        Shows::AHostToTheTakeoverAlone,
    ] {
        let (mut set, third, _) = Set::due(false, false);
        completed(&mut set, "the last mark");
        let config = set.cell.bounds.config();
        let (from, fence_us, tick_us) =
            (set.cell.now_us, set.cell.bounds.fence_us(), config.tick_us);
        let mut seen = Vec::new();
        while set.cell.now_us <= from + fence_us + 2 * tick_us {
            match shows {
                Shows::AGoneHost if !listed(&set.cell, third) => list(&mut set.cell, third),
                Shows::AStray if seen.is_empty() => {
                    list(&mut set.cell, crate::failover::sim::host(9));
                }
                Shows::NoStandby => absent(&mut set.cell, set.standby),
                _ => {}
            }
            seen.push((set.cell.now_us, set.tick()));
        }
        let alarm = first_at(&seen, |of| of.verdict == Verdict::Alarm(Reason::Fence));
        let alarm = alarm.unwrap_or_else(|| panic!("{shows:?}: no alarm"));
        assert!(
            (from + fence_us - tick_us..=from + fence_us).contains(&alarm),
            "{shows:?}: complete ahead of {from}, the alarm at {alarm}"
        );
    }
}
