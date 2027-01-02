//! Every command that a warm start sends its device, from the connect to the first hit, held to a sequence worked
//! out from the layout and the start's order, for a whole device of each kind under each length of a volume's name.
//!
//! The plan of the device and the name gives the driver its queue pairs, its depth and its slice. The start is the
//! product's [`incarnate`](crate::host::incarnate) behind a first start that formatted the device, filled one key
//! and named a checkpoint.

use super::super::super::connect::{connect_fresh, connect_restart};
use super::super::super::connect_tests::script_holder;
use super::*;
use crate::bind::NvmeBinding;
use crate::failover::records::Layout;
use crate::host::plan::Plan;
use crate::host::plan::tests::{cpus, shared_by};
use crate::storage::gate_fixture;
use crate::storage::test_platform::TestPlatform;

const FILLS: &[Step] = &[Step::Fills(9), Step::Names];
const HITS: &[Step] = &[Step::Gets(9)];

/// A command as the driver handed it to the native layer: the opcode, the first block, the count of blocks and the
/// place of its queue pair among the owner's. A reservation command names no block.
type Sent = (&'static str, u64, u32, usize);

fn sent() -> Vec<Sent> {
    // The scripted layer hands an attach its queue pairs as the handles from this address on.
    let first = std::ptr::NonNull::<spdk_sys::spdk_nvme_qpair>::dangling();
    SCRIPT.with_borrow(|script| {
        let mut reserved = script.reservation_calls.iter();
        let sent = script.submits.iter().map(|sent| {
            let opcode = match (sent.count, sent.write) {
                (0, _) => match reserved.next().expect("a reservation command").0 {
                    Call::Register => "register",
                    Call::Acquire => "acquire",
                    _ => "report",
                },
                (_, true) => "write",
                (_, false) => "read",
            };
            (
                opcode,
                sent.lba,
                sent.count,
                sent.qpair - first.addr().get(),
            )
        });
        sent.collect()
    })
}

/// The driver's configuration in the plan of a whole device, mapped as `setup` records it but for its `name`.
fn planned(setup: &Setup, name: &str) -> SpdkConfig {
    let entry = NvmeBinding {
        volume: name.to_owned(),
        ..setup.lock.mappings().unwrap().nvme.unwrap()
    };
    let plan = Plan::starting(&shared_by(1), cpus(), Some(&entry));
    plan.expect("the whole device plans").spdk()
}

/// One start of an owner that reserves its `ebs` volume. The device's Report names the pair of the setup's local
/// record as the holder.
fn reserving(
    setup: &Setup,
    store: &Shared,
    config: SpdkConfig,
    (number, steps): (u32, &'static [Step]),
) -> Ran {
    let env = Environment::detached();
    let heap = TestPlatform::heap(4096);
    let arena = pools_maintained(heap, (16, BUFFER), (9, BUFFER), (1, 16384), 2);
    let native = Native {
        registration: RefCell::new(Some(registration_tests::registered(&env, &arena))),
        lands: |_| false,
        cut: &Cut::default(),
    };
    let connect = || {
        ready_reads(64);
        let own = setup.lock.local().expect("the local record");
        script_holder(own.pair());
        let mut registration = native.registration.borrow_mut();
        let registration = registration.as_mut().expect("ahead of the stop");
        let (host, lock, limits) = (setup.host(), &setup.lock, gate_fixture::limits());
        match number {
            1 => connect_fresh::<Scripted>(host, lock, &Placement, registration, config, limits),
            _ => connect_restart::<Scripted>(host, lock, registration, config, own, limits),
        }
    };
    let mut local = owner_records(setup);
    let run = crate::host::link::tests::run(number);
    let device = (connect, None, &arena);
    started_as(
        run,
        store,
        &mut local,
        device,
        Drive::Serves(steps),
        &native,
    )
}

/// The commands of the second start of `start`, up to the hit of the key that the first one filled.
fn behind(at: &str, store: &Shared, start: impl Fn(u32, &'static [Step]) -> Ran) -> Vec<Sent> {
    let first = start(1, FILLS);
    assert!(
        matches!(first.open, Opening::Fresh(..)),
        "{at}: {:?}",
        first.open
    );
    let record = shard_now(store);
    let named = record.checkpoint.map(|named| (named.slot, named.units));
    let suffix = record.ancestry.as_slice();
    let blocks: Vec<_> = (suffix.iter())
        .map(|suffix| (suffix.start, suffix.end))
        .collect();
    assert_eq!(
        (named, &blocks[..]),
        (Some((0, 1)), &[(0, 7)][..]),
        "{at}: premise: one unit of slot 0 is named, and the first record's block and six more are reserved"
    );
    SCRIPT.with_borrow_mut(|script| {
        script.submits.clear();
        script.reservation_calls.clear();
    });
    let warm = start(2, HITS);
    assert!(
        matches!(warm.open, Opening::Warm(..)),
        "{at}: {:?}",
        warm.open
    );
    assert_eq!(warm.fetched, [hit(9)], "{at}");
    sent()
}

fn warm_start(kind: (usize, DeviceKind), bdf: &str, name: &str) -> Vec<Sent> {
    let at = format!("{} {name}", kind.1);
    if kind.1 != DeviceKind::Ebs {
        let mut device = Device::blank(kind, bdf, Attaches::AtTheConnect);
        device.config = planned(&device.setup, name);
        return behind(&at, &device.store, |_, steps| device.start(steps).0);
    }
    let setup = recorded_owner_attach(kind.0, bdf);
    SCRIPT.with_borrow_mut(|script| script.medium = true);
    let config = planned(&setup, name);
    let store = stored(fresh_tests::shard_record(0));
    behind(&at, &store, |number, steps| {
        reserving(&setup, &store, config, (number, steps))
    })
}

/// Worked by hand in blocks of 512 bytes, 8 to a unit. The root area, the activation record and three slots of
/// three units leave the delta region units 18 to 39 and the payload the units from 40 on.
///
/// - Root slot A lies at block 0 and slot B one root block behind it: 4 KiB on `nvme`, 16 KiB on `ebs` and `hdd`.
/// - The suffix comes ahead of the slot. Its seven blocks from unit 18 are cut at each 16 KiB of the device, and
///   each read goes twice.
/// - The checkpoint named ahead of the fill holds no entry, so its slot 0 is read for the one unit 9.
/// - The hit reads the first payload unit: whole on `nvme`, and to the record's last block on the other kinds.
///
/// The case's arena has one maintenance buffer, so each read of the start follows the end of the one ahead, and with
/// no command out each takes the owner's first queue pair. On `ebs` a Report, the preempting Acquire and a second
/// Report stand ahead of the first read. Every later Report renews the serving window by the clock.
#[test]
fn a_warm_start_of_a_whole_device_sends_the_hand_worked_commands_on_each_kind_and_length_of_name() {
    let hand_worked = Layout {
        units: 40,
        slots: 3,
        slot_units: 3,
        entries: 82,
    };
    assert_eq!(
        layout(),
        hand_worked,
        "premise: the prefix of the cases' storage"
    );
    let names: Vec<_> = (1..=17)
        .map(|digits| format!("vol-{}", &"0123456789abcdef0"[..digits]))
        .collect();
    let kinds = [
        ((0, DeviceKind::Ebs), 32, 1),
        ((1, DeviceKind::Nvme), 8, 8),
        ((3, DeviceKind::Hdd), 32, 1),
    ];
    for (kind, root, record) in kinds {
        let reads = [
            (0, root),
            (u64::from(root), root),
            (144, 16),
            (160, 32),
            (192, 8),
            (72, 8),
            (144, 16),
            (160, 32),
            (192, 8),
            (320, record),
        ];
        let reads = reads.map(|(first, count)| ("read", first, count, 0));
        let fence: &[Sent] = match kind.1 {
            DeviceKind::Ebs => &[
                ("report", 0, 0, 0),
                ("acquire", 0, 0, 0),
                ("report", 0, 0, 0),
            ],
            _ => &[],
        };
        for (at, name) in names.iter().enumerate() {
            let sent = warm_start(kind, &format!("0000:6c:{at:02x}.{}", kind.0), name);
            let (ahead, behind) = sent.split_at(fence.len().min(sent.len()));
            assert_eq!(ahead, fence, "{} {name}", kind.1);
            let renews = |sent: &&Sent| !fence.is_empty() && sent.0 == "report";
            let started: Vec<Sent> = behind
                .iter()
                .filter(|sent| !renews(sent))
                .copied()
                .collect();
            assert_eq!(started, reads, "{} {name}", kind.1);
        }
    }
}
