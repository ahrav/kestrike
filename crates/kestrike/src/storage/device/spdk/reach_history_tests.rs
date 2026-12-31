use std::collections::BTreeMap;
use std::thread::LocalKey;

use super::*;
use crate::failover::flip::plant::{BREAK, Break};
use crate::host::cause::Cause;
use crate::storage::warm_sim::{REPLAY_PLANT, ReplayPlant, block_unit};
use crate::storage::{IDENTITY_UNREAD, LoadCause, LoadRefusal};

struct Armed<T: 'static>(&'static LocalKey<Cell<Option<T>>>);

impl<T> Armed<T> {
    fn with(cell: &'static LocalKey<Cell<Option<T>>>, plant: T) -> Self {
        cell.set(Some(plant));
        Self(cell)
    }
}

impl<T> Drop for Armed<T> {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

struct Disk {
    row: usize,
    kind: DeviceKind,
    lands: &'static [fn(u64) -> bool],
    damages: std::ops::Range<u64>,
}

const SECTORS: u64 = 8;

const NVME: Disk = Disk {
    row: 1,
    kind: DeviceKind::Nvme,
    lands: &[|_| false, |lba| lba % SECTORS < 4, |_| true],
    damages: 4..SECTORS,
};

const HDD: Disk = Disk {
    row: 3,
    kind: DeviceKind::Hdd,
    lands: &[|_| false, |_| true],
    damages: 0..SECTORS,
};

type Versions = BTreeMap<u8, u8>;

fn expected(published: &mut Versions, steps: &[Step]) -> Vec<Option<Vec<u8>>> {
    let mut answers = Vec::new();
    for step in steps {
        match *step {
            Step::Publishes(n, fill) => drop(published.insert(n, fill)),
            Step::Covers(n) => drop(published.remove(&n)),
            Step::Gets(n) => answers.push(published.get(&n).map(|fill| content(n, *fill))),
            Step::Captures | Step::Cuts => {}
            other => panic!("no history here takes {other:?}"),
        }
    }
    answers
}

fn answered(ran: &Ran) -> Vec<Option<Vec<u8>>> {
    let bytes = |(outcome, bytes): &(Outcome, Vec<u8>)| {
        (*outcome == Outcome::Complete || !bytes.is_empty()).then(|| bytes.clone())
    };
    ran.fetched.iter().map(bytes).collect()
}

fn stored(n: u8, fill: u8) -> u64 {
    let sought = content(n, fill);
    SCRIPT.with_borrow(|script| {
        let holds = |bytes: &Vec<u8>| bytes.windows(sought.len()).any(|at| at == sought);
        let mut found = script.media.iter().filter(|(_, bytes)| holds(bytes));
        let (lba, _) = found.next().expect("premise: the disk holds the record");
        assert!(
            found.next().is_none(),
            "premise: one record holds the bytes"
        );
        lba / SECTORS * SECTORS
    })
}

fn exchange(one: u64, other: u64) {
    SCRIPT.with_borrow_mut(|script| {
        for at in 0..SECTORS {
            let held = [one + at, other + at].map(|lba| script.media.remove(&lba));
            for (lba, bytes) in [other + at, one + at].into_iter().zip(held) {
                bytes.map(|bytes| script.media.insert(lba, bytes));
            }
        }
    });
}

fn each_hit_is_the_version_last_published(disk: Disk, bdf: &str) {
    let device = Device::blank((disk.row, disk.kind), bdf, Attaches::AtTheConnect);
    let mut published = Versions::new();
    let mut serves = |tenure: &str, warm: bool, steps: &'static [Step]| {
        let (ran, _) = device.start(steps);
        assert_eq!(
            ran.exit,
            Exit::Stopped,
            "{:?} {tenure}: {:?}",
            disk.kind,
            ran.open
        );
        assert_eq!(
            matches!(ran.open, Opening::Warm(..)),
            warm,
            "{:?} {tenure}",
            disk.kind
        );
        let answers = answered(&ran);
        assert_eq!(
            answers,
            expected(&mut published, steps),
            "{:?} {tenure}: a GET answers other bytes than those of its key's last published version",
            disk.kind
        );
        answers.iter().flatten().count()
    };
    let first = serves(
        "in the first tenure",
        false,
        &[
            Step::Publishes(9, 0x91),
            Step::Publishes(11, 0xb1),
            Step::Publishes(12, 0xc1),
            Step::Publishes(14, 0xe1),
            Step::Gets(9),
            Step::Gets(12),
            Step::Captures,
            Step::Publishes(9, 0x92),
            Step::Covers(12),
            Step::Gets(9),
            Step::Gets(12),
        ],
    );
    let second = serves(
        "behind the restart",
        true,
        &[
            Step::Gets(9),
            Step::Gets(11),
            Step::Gets(12),
            Step::Gets(14),
            Step::Publishes(10, 0xa1),
            Step::Gets(10),
        ],
    );
    assert_eq!(
        (first, second),
        (3, 4),
        "{:?}: the hits compared",
        disk.kind
    );
    exchange(stored(9, 0x92), stored(10, 0xa1));
    let changed = stored(14, 0xe1);
    SCRIPT.with_borrow_mut(|script| {
        let at = changed..changed + SECTORS;
        for bytes in script.media.range_mut(at).map(|(_, bytes)| bytes) {
            bytes
                .iter_mut()
                .filter(|byte| **byte == 0xe1)
                .for_each(|byte| *byte = 0xe3);
        }
    });
    let read = &[
        Step::Gets(9),
        Step::Gets(10),
        Step::Gets(14),
        Step::Gets(11),
    ];
    let (ran, _) = device.start(read);
    assert_eq!(
        answered(&ran),
        [None, None, None, Some(content(11, 0xb1))],
        "{:?}: a GET answers bytes of a record that another key's or changed bytes replaced: {:?}",
        disk.kind,
        ran.open
    );
}

const FILLED: &[Step] = &[
    Step::Publishes(9, 0x91),
    Step::Publishes(11, 0xb1),
    Step::Captures,
    Step::Publishes(9, 0x92),
];

fn opens_warm_behind_each_landing(disk: Disk, bdf: &str, plant: Option<ReplayPlant>) {
    for (at, lands) in disk.lands.iter().enumerate() {
        let device = Device::blank((disk.row, disk.kind), bdf, Attaches::AtTheConnect);
        let mut published = Versions::new();
        let arm = format!("{:?}, landing {at}", disk.kind);
        device.lands.set(*lands);
        let (filled, _) = device.start(FILLED);
        assert_eq!(filled.exit, Exit::Stopped, "{arm}: {:?}", filled.open);
        expected(&mut published, FILLED);
        let cut: &[Step] = &[
            Step::Gets(9),
            Step::Gets(11),
            Step::Publishes(10, 0xa1),
            Step::Covers(11),
            Step::Publishes(13, 0xd1),
            Step::Cuts,
        ];
        let (restarted, _) = device.start(cut);
        let waited = device.cut.take().expect("premise: the power was cut");
        let record = shard_now(&device.store);
        let suffix = record.ancestry.as_slice()[1];
        let block = u64::from(block_unit(suffix.certified)) * SECTORS;
        assert_eq!(
            waited,
            [(block, SECTORS as u32)],
            "{arm}: premise: the cut meets the block of the last insert alone"
        );
        assert!(
            matches!(restarted.open, Opening::Warm(..)),
            "{arm}: {:?}",
            restarted.open
        );
        assert_eq!(
            answered(&restarted),
            expected(&mut published, cut),
            "{arm}: the start behind the stop loses a published object"
        );
        if !(block..block + SECTORS).all(lands) {
            published.remove(&13);
        }
        let read = &[
            Step::Gets(9),
            Step::Gets(10),
            Step::Gets(11),
            Step::Gets(13),
        ];
        let armed = plant.map(|plant| Armed::with(&REPLAY_PLANT, plant));
        let (behind, _) = device.start(read);
        drop(armed);
        assert!(
            matches!(behind.open, Opening::Warm(..)),
            "{arm}: the start behind the cut opens warm: {:?}",
            behind.open
        );
        assert_eq!(
            answered(&behind),
            expected(&mut published, read),
            "{arm}: the start behind the cut loses an object whose insert was durable"
        );
        assert_eq!(behind.exit, Exit::Stopped, "{arm}");
    }
}

fn opens_cold_behind_a_failed_check(disk: Disk, bdf: &str) {
    let device = Device::blank((disk.row, disk.kind), bdf, Attaches::AtTheConnect);
    let store = &device.store;
    let (filled, _) = device.start(FILLED);
    assert_eq!(filled.exit, Exit::Stopped, "{:?}", filled.open);
    let (restarted, _) = device.start(&[Step::Gets(9), Step::Publishes(10, 0xa1), Step::Cuts]);
    assert!(device.cut.take().is_some(), "premise: the power was cut");
    assert!(
        matches!(restarted.open, Opening::Warm(..)),
        "{:?}",
        restarted.open
    );
    let record = shard_now(store);
    let suffix = record.ancestry.as_slice()[0];
    assert!(suffix.certified > record.cut, "premise: {record:?}");
    let unit = u64::from(block_unit(suffix.certified - 1)) * SECTORS;
    SCRIPT.with_borrow_mut(|script| {
        for at in disk.damages.clone() {
            let held = script.media.remove(&(unit + at));
            assert!(held.is_some(), "premise: sector {at} was written");
        }
    });
    let (refused, _) = device.start(&[Step::Gets(9)]);
    let stale = OpenReason::Caused(LoadRefusal::StaleWrite, LoadCause::Saved);
    assert_eq!(
        (&refused.open, answered(&refused)),
        (&Opening::Refused(Cause::Open(stale)), vec![]),
        "{:?}: premise: the saved state does not verify",
        disk.kind
    );
    assert!(
        !refused.exit.parks(),
        "{:?}: the refused start waits for an operator: {:?}",
        disk.kind,
        refused.exit
    );
    let steps = &[
        Step::Gets(9),
        Step::Gets(10),
        Step::Gets(11),
        Step::Publishes(9, 0x93),
        Step::Gets(9),
        Step::Captures,
    ];
    let (cold, _) = device.start(steps);
    assert!(
        matches!(cold.open, Opening::Cold(..)),
        "{:?}: the start behind the refused one opens cold: {:?}",
        disk.kind,
        cold.open
    );
    assert_eq!(
        answered(&cold),
        expected(&mut Versions::new(), steps),
        "{:?}: the cold start serves what it published and nothing saved",
        disk.kind
    );
    assert_eq!(cold.exit, Exit::Stopped, "{:?}", disk.kind);
}

#[test]
fn an_nvme_hit_answers_no_bytes_but_those_of_the_version_last_published_for_its_key() {
    each_hit_is_the_version_last_published(NVME, "0000:6b:01.0");
}

#[test]
fn an_hdd_hit_answers_no_bytes_but_those_of_the_version_last_published_for_its_key() {
    each_hit_is_the_version_last_published(HDD, "0000:6b:01.1");
}

#[test]
fn an_nvme_disk_behind_a_power_cut_opens_warm_with_every_durable_object_and_no_operator() {
    opens_warm_behind_each_landing(NVME, "0000:6b:01.2", None);
}

#[test]
fn an_hdd_disk_behind_a_power_cut_opens_warm_with_every_durable_object_and_no_operator() {
    opens_warm_behind_each_landing(HDD, "0000:6b:01.3", None);
}

#[test]
fn an_nvme_disk_whose_saved_state_fails_its_check_behind_a_power_cut_opens_cold_with_no_operator() {
    opens_cold_behind_a_failed_check(NVME, "0000:6b:01.4");
}

#[test]
fn an_hdd_disk_whose_saved_state_fails_its_check_behind_a_power_cut_opens_cold_with_no_operator() {
    opens_cold_behind_a_failed_check(HDD, "0000:6b:01.5");
}

#[test]
#[should_panic(
    expected = "hdd: a GET answers bytes of a record that another key's or changed bytes replaced"
)]
fn negative_control_a_read_that_compares_no_identity_answers_another_key_s_bytes() {
    let _armed = Armed::with(&IDENTITY_UNREAD, (0, |expected, found| *expected = *found));
    each_hit_is_the_version_last_published(HDD, "0000:6b:01.6");
}

#[test]
#[should_panic(expected = "the start behind the cut loses an object whose insert was durable")]
fn negative_control_a_replay_that_drops_each_insert_loses_durable_objects_behind_the_cut() {
    opens_warm_behind_each_landing(NVME, "0000:6b:01.7", Some(ReplayPlant::DropInserts));
}

#[test]
#[should_panic(expected = "the start behind the refused one opens cold: Warm(")]
fn negative_control_a_fallback_that_keeps_the_checkpoint_opens_warm_from_failed_state() {
    let _armed = Armed::with(&BREAK, Break::KeepsCheckpoint);
    opens_cold_behind_a_failed_check(HDD, "0000:6b:02.0");
}
