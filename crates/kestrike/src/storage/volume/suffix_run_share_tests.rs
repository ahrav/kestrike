//! On EBS, the volume submits a staged checkpoint unit only when the recovery share has room for both the unit and one
//! full journal command.

use super::super::super::super::recovery::delta::UNIT_LEN;
use super::super::super::super::recovery::{HostShare, IoClass};
use super::super::super::super::volume_fixture::{BUFFER, LONG_WRITE, pools_maintained};
use super::*;

fn poll(dev: &mut Device<'_, '_>, at: u64) {
    dev.control.tick(64);
    let _ = (dev.volume).poll_storage(at, &mut Vec::with_capacity(16));
}

fn leave_room(dev: &mut Device<'_, '_>, blocks: u64) {
    let (share, _) = dev.volume.recovery_io();
    let block = UNIT_LEN as u64;
    assert!(share.holds(0, blocks * block, IoClass::Suffix), "premise");
    while share.holds(0, (blocks + 1) * block, IoClass::Suffix) {
        assert!(share.admit(0, block, IoClass::Suffix));
    }
}

fn seal(storage: &Storage<TestPlatform>, blocks: usize) {
    for slot in 0..blocks {
        sealed_removal(storage, slot);
    }
}

#[test]
fn a_unit_whose_submit_the_write_room_refused_leaves_the_journal_s_next_commands_their_whole_room()
{
    const RUN: usize = 16;
    let _region = super::super::sim_tests::regioned(64);
    let a_block_a_tick = HostShare {
        bytes: 4_000 * UNIT_LEN as u64,
        interval: 4_000,
        owners: 1,
    };
    let storage = super::super::sim_tests::storage_shared(1, a_block_a_tick);
    let buffers = pools_maintained(
        TestPlatform::heap(4096),
        (4, BUFFER),
        (9, BUFFER),
        (2, (RUN * UNIT_LEN) as u32),
        0,
    );
    LONG_WRITE.set((RUN * UNIT_LEN) as u32);
    let (mut dev, possible, mut stage, first) = three_sealed_blocks(&storage, &buffers);
    LONG_WRITE.set(0);
    settle(&storage, &mut dev.volume, &dev.control);
    let first = first + 3;
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 40,
        uncertified: 64,
        rest_ns: 0,
        ..SUFFIX_LIMITS
    };
    let own = Suffix {
        session: predecessor_session().get(),
        start: first,
        certified: first,
        end: first + 40,
    };
    let mut log = SuffixLog::default();
    let identity = (Crc32c::detect(), shard());
    assert!(log.open(identity, (limits, &layout()), own, first));
    storage.with_suffix(|current| *current = log).unwrap();
    let ahead = delta_commands(&dev.control).len();
    let parts = |dev: &Device<'_, '_>| -> Vec<u32> {
        let sent = delta_commands(&dev.control).split_off(ahead);
        sent.into_iter().map(|(_, blocks)| blocks).collect()
    };

    seal(&storage, 1);
    let held = first_write(&mut dev, first).expect("the command of one block");
    dev.control.hold(held);
    seal(&storage, 2 * RUN);
    leave_room(&mut dev, 1 + 1 + RUN as u64);
    assert!(dev.volume.unit_share_holds(1), "premise: the unit is due");
    dev.volume
        .stage_unit_write(&possible, &mut stage, 0)
        .expect("the staged unit");
    dev.volume.write_held = 1 << 20;
    poll(&mut dev, 0);
    dev.volume.write_held = 0;
    assert_eq!(parts(&dev), [1], "premise: the write room refuses the unit");

    dev.control.release(held);
    let second = (0..8).find_map(|_| {
        poll(&mut dev, 0);
        dev.control.long_parts().pop()
    });
    let second = second.expect("the second command");
    second.iter().for_each(|part| dev.control.hold(*part));
    poll(&mut dev, 0);
    assert_eq!(parts(&dev), [1, 4, 4, 4, 4]);
    second.iter().for_each(|part| dev.control.release(*part));
    for _ in 0..6 {
        poll(&mut dev, 14);
    }
    assert_eq!(
        parts(&dev),
        [1, 4, 4, 4, 4, 4, 4, 4, 4],
        "a command of 16 blocks goes as four parts: the share drained 14 blocks since the second command and held \
         two behind it"
    );
    let written = (0..16).find_map(|_| {
        poll(&mut dev, 1_000);
        dev.volume.take_unit()
    });
    assert!(
        matches!(written, Some(UnitDone::Written { count: 1, .. })),
        "the unit goes once the share holds its room: {written:?}"
    );
}
