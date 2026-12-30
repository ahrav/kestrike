//! These tests check record parts, their order, and fill boundaries between parts when the record exceeds half of `JOIN` and the `ebs` volume uses shorter read buffers than write buffers.

use super::*;
use crate::storage::owner_fixture::{held_units, write_holds};

const PART: u32 = 65_536;
const LARGE: usize = 253_888;
/// The record of `LARGE` bytes fills 63 units, so a cut of 65,536 bytes leaves 15 units to its fourth part.
const LAST: u32 = 15 * IO_UNIT as u32;

/// For the `ebs` row, `parted` pairs `part`-byte read buffers with `JOIN`-byte write buffers.
fn parted(
    part: u32,
) -> (
    Storage<TestPlatform>,
    super::super::device::BufferArena<TestPlatform>,
) {
    parted_at(JOIN, part)
}

/// [`parted`] at a join and write buffers of `join` bytes.
fn parted_at(
    join: u32,
    part: u32,
) -> (
    Storage<TestPlatform>,
    super::super::device::BufferArena<TestPlatform>,
) {
    let mut config = StorageConfig {
        body_cap: LARGE,
        ..wide_config(8, 512)
    };
    config.volume.write_join = join;
    (wide_from(4, &config), pools_of(72, part, (6, join)))
}

/// An arena of `packets` buffers for the bodies' fragments and `writes` receive-write buffers of the join's length.
fn pools(packets: u32, part: u32, writes: u32) -> super::super::device::BufferArena<TestPlatform> {
    pools_of(packets, part, (writes, JOIN))
}

fn pools_of(
    packets: u32,
    part: u32,
    writes: (u32, u32),
) -> super::super::device::BufferArena<TestPlatform> {
    super::super::volume_fixture::pools_on(
        TestPlatform::heap(4096),
        (packets, part),
        writes,
        super::super::volume_fixture::maintenance_len(),
    )
}

/// A body whose second part stands at the device on a volume bound to four open writes, so three are free: fewer than the parts of a record.
struct Standing<'s, 'a> {
    fill: WritableFill<'s, 'a, TestPlatform>,
    _body: Arrivals<'a>,
    part: super::super::device::CommandToken,
}

impl<'s, 'a> Standing<'s, 'a> {
    fn on(
        storage: &'s Storage<TestPlatform>,
        buffers: &'a super::super::device::BufferArena<TestPlatform>,
        dev: &mut Device<'s, 'a>,
    ) -> Self {
        dev.volume.bound_open_writes(4);
        assert!(!dev.volume.presses_parts(), "premise: four writes are free");
        let mut fill = reserve(storage, &key(9), 0, LARGE).unwrap();
        let mut body = Arrivals::of(dev, buffers, &fill, &bytes(LARGE, 90));
        body.arrive(dev, &mut fill, 16);
        let part = *write_tokens(&dev.control).last().expect("a part left");
        dev.control.hold(part);
        assert!(dev.volume.presses_parts(), "premise: three writes are free");
        dev.control.clear_capture();
        Self {
            fill,
            _body: body,
            part,
        }
    }

    /// The part's command ends, and its fill with it.
    fn end(self, dev: &mut Device<'s, 'a>) {
        dev.control.release(self.part);
        settle(&mut dev.volume, &dev.control);
        self.fill.abort();
    }
}

/// The parts of the record of `LARGE` bytes at device byte `at`, in the order they leave.
fn parts_of(at: u64) -> [(u64, u32); 4] {
    [(1, PART), (2, PART), (3, LAST), (0, PART)].map(|(n, len)| (at + n * u64::from(PART), len))
}

/// The fragments of one body in arrival order. The packets stay with the case, which asks whether a device holds them.
struct Arrivals<'a> {
    packets: Vec<super::super::device::Buffer<'a>>,
    pieces: std::vec::IntoIter<(super::super::device::NicHold<'a>, u32)>,
    fragments: Vec<(u64, u32)>,
    next: usize,
}

impl<'a> Arrivals<'a> {
    fn of(
        dev: &Device<'_, 'a>,
        buffers: &'a super::super::device::BufferArena<TestPlatform>,
        fill: &WritableFill<'_, 'a, TestPlatform>,
        payload: &[u8],
    ) -> Self {
        let first = fill.lends(&dev.volume).expect("the record lends");
        let (packets, pieces) = frames(buffers, payload, first, AROUND);
        let fragments = (cut(payload.len(), first).iter().zip(&pieces))
            .map(|(range, (_, checksum))| (range.start as u64, *checksum))
            .collect();
        Self {
            packets,
            pieces: pieces.into_iter(),
            fragments,
            next: 0,
        }
    }

    /// Lends the next fragment and leaves its check to [`check`](Self::check).
    fn lend<'s>(
        &mut self,
        dev: &mut Device<'s, 'a>,
        fill: &mut WritableFill<'s, 'a, TestPlatform>,
    ) -> Result<(), ReceiveError> {
        let (piece, checksum) = self.pieces.next().expect("a fragment is left");
        let lent = fill.lend(&mut dev.volume, piece, checksum, &mut ample_io());
        self.next += 1;
        lent.map_err(|(_, refusal)| refusal)
    }

    /// Counts the newest fragment as checked and calls the fill once more, as a PUT does at a fragment's verdict.
    fn check<'s>(
        &self,
        dev: &mut Device<'s, 'a>,
        fill: &mut WritableFill<'s, 'a, TestPlatform>,
    ) -> Result<usize, ReceiveError> {
        let (place, checksum) = self.fragments[self.next - 1];
        assert!(fill.verified(place, checksum), "the fragment at {place}");
        fill.receive(&mut dev.volume, &[], &mut ample_io())
    }

    /// Lends and checks fragments until `count` arrived.
    fn arrive<'s>(
        &mut self,
        dev: &mut Device<'s, 'a>,
        fill: &mut WritableFill<'s, 'a, TestPlatform>,
        count: usize,
    ) {
        while self.next < count {
            assert_eq!(self.lend(dev, fill), Ok(()), "fragment {}", self.next);
            assert_eq!(self.check(dev, fill), Ok(0), "fragment {}", self.next);
        }
    }

    /// Drops the fragments that never arrived.
    fn end(&mut self) {
        self.pieces.by_ref().for_each(drop);
    }

    fn held(&self) -> usize {
        (self.packets.iter())
            .filter(|packet| packet.device_held())
            .count()
    }
}

fn start_of(storage: &Storage<TestPlatform>, fill: &WritableFill<'_, '_, TestPlatform>) -> u64 {
    super::super::volume_fixture::device_byte(storage, locator_of(storage, fill)) as u64
}

/// The record's 32 fragments fill eight windows of a part each, so the second part's fragments are in with the 16th and the fourth part's with the 32nd. Each row is worked by hand from that count.
#[test]
fn a_large_record_s_part_leaves_with_its_own_last_fragment_checked_and_the_header_s_part_leaves_last()
 {
    type Leaves = &'static [(usize, &'static [(u64, u32)])];
    let four: Leaves = &[
        (16, &[(1, PART)]),
        (24, &[(2, PART)]),
        (32, &[(3, LAST), (0, PART)]),
    ];
    let two: Leaves = &[(32, &[(1, 31 * 4096), (0, 131_072)])];
    let one: Leaves = &[(32, &[(0, 63 * 4096)])];
    for (part, leaves) in [(PART, four), (131_072, two), (JOIN, one)] {
        for ahead in [false, true] {
            let what = format!("a cut of {part}, ahead {ahead}");
            let (storage, buffers) = parted(part);
            let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
            dev.volume.lend_ahead(ahead);
            let (k, payload) = (key(1), bytes(LARGE, 81));
            let mut fill = reserve(&storage, &k, 0, LARGE).unwrap();
            let mut body = Arrivals::of(&dev, &buffers, &fill, &payload);
            assert_eq!(body.packets.len(), 32, "premise: the body's fragments");
            let at = start_of(&storage, &fill);
            dev.control.clear_capture();
            let mut sent = Vec::new();
            for count in 1..=32 {
                let owed = leaves.iter().find(|(behind, _)| *behind == count);
                let owed = owed.map_or(&[][..], |(_, commands)| commands);
                let owed: Vec<_> = (owed.iter())
                    .map(|&(index, len)| (at + index * u64::from(part), len))
                    .collect();
                assert_eq!(body.lend(&mut dev, &mut fill), Ok(()), "{what}: {count}");
                if ahead {
                    sent.extend(owed.clone());
                }
                assert_eq!(
                    write_ranges(&dev.control),
                    sent,
                    "{what}: fragment {count} arrived and its check has not ended"
                );
                assert!(candidates(&storage, &k).is_empty(), "{what}");
                assert_eq!(body.check(&mut dev, &mut fill), Ok(0), "{what}: {count}");
                if !ahead {
                    sent.extend(owed);
                }
                assert_eq!(
                    write_ranges(&dev.control),
                    sent,
                    "{what}: fragment {count} is checked"
                );
            }
            let commands: usize = leaves.iter().map(|(_, commands)| commands.len()).sum();
            assert_eq!(sent.len(), commands, "{what}");
            settle(&mut dev.volume, &dev.control);
            assert_eq!(
                (
                    dev.volume.report().write_lists,
                    body.held(),
                    fill.is_ready(&dev.volume)
                ),
                (commands as u64, 0, true),
                "{what}: each part is a list, and each terminal returned its fragments"
            );
            assert_eq!(
                first_difference(&storage, &dev, &fill, k, &payload),
                None,
                "{what}"
            );
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            assert!(dev.read(&lease) == payload, "{what}");
            drop((lease, body));
            retire_all(&storage, &[k]);
        }
    }
}

/// The second part's write fails while the third part's stands at the device. The fill ends, and its slot stays until the third part's terminal. The hold set of this small volume refuses a range of 63 units, so the pool then keeps the whole record's units and refuses later fills.
#[test]
fn a_failed_second_part_ends_the_fill_and_the_whole_record_s_units_are_kept_behind_every_terminal()
{
    let (storage, buffers) = parted(PART);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let (k, payload) = (key(1), bytes(LARGE, 82));
    let mut fill = reserve(&storage, &k, 0, LARGE).unwrap();
    let (_, units) = held_units(&storage, fill.id());
    assert_eq!(units, 63, "premise: the record's units");
    let slot = fill.id().slot_index();
    let mut body = Arrivals::of(&dev, &buffers, &fill, &payload);
    let before = write_tokens(&dev.control).len();
    body.arrive(&mut dev, &mut fill, 24);
    let sent = write_tokens(&dev.control)[before..].to_vec();
    assert_eq!(sent.len(), 2, "premise: two parts are at the device");
    dev.control.hold(sent[1]);
    dev.control
        .fault(sent[0], Fault::Status(DeviceStatus::Kernel(-5)));
    let mut out = Vec::with_capacity(16);
    for _ in 0..8 {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    let progress = fill.progress(&dev.volume);
    assert_eq!(
        (progress.failed, progress.outstanding_commands),
        (true, 1),
        "the second part failed and the third stands"
    );
    fill.abort();
    let freed = |storage: &Storage<TestPlatform>| {
        let ran = storage.service(&mut WorkBudget::new(1 << 12));
        assert!(ran.is_ok(), "premise: service runs");
        service(storage);
        storage.slot_state(SlotIndex(slot)).expect("a slot").0 == SlotState::Free
    };
    let kept = |storage: &Storage<TestPlatform>| {
        let report = storage.pool_report().expect("a live storage");
        (report.holds_refused, report.kept_units)
    };
    assert_eq!(
        (freed(&storage), kept(&storage)),
        (false, (0, 0)),
        "with a part at the device the fill's slot and its units stay"
    );
    dev.control.release(sent[1]);
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        (freed(&storage), kept(&storage), write_holds(&storage)),
        (true, (1, 63), (vec![], 0)),
        "behind the last terminal the record's 63 units are kept, the ones of the part that landed included"
    );
    assert_eq!(
        write_tokens(&dev.control).len(),
        before + 2,
        "the header's part never left"
    );
    assert!(candidates(&storage, &k).is_empty());
    body.end();
    assert_eq!(body.held(), 0, "every fragment returned");
    assert_eq!(
        reserve(&storage, &key(2), 0, 1).err(),
        Some(super::super::FillReserveError::WritesFailed),
        "no later fill is placed"
    );
}

/// Between two parts the key is invalidated, the volume closes, or the storage closes. The next part does not leave, and the header's part with it.
#[test]
fn an_invalidate_or_a_close_between_two_parts_sends_no_later_part_and_the_key_reads_a_miss() {
    for refusal in [ReceiveError::Revoked, ReceiveError::Closed] {
        for ahead in [false, true] {
            let what = format!("{refusal:?}, ahead {ahead}");
            let (storage, buffers) = parted(PART);
            let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
            dev.volume.lend_ahead(ahead);
            let (k, payload) = (key(1), bytes(LARGE, 83));
            let mut fill = reserve(&storage, &k, 0, LARGE).unwrap();
            let at = start_of(&storage, &fill);
            let mut body = Arrivals::of(&dev, &buffers, &fill, &payload);
            dev.control.clear_capture();
            // The third part lacks its last fragment.
            body.arrive(&mut dev, &mut fill, 23);
            let first = [(at + u64::from(PART), PART)];
            assert_eq!(write_ranges(&dev.control), first, "premise: {what}");
            if refusal == ReceiveError::Revoked {
                assert_eq!(invalidate(&storage, &k).unwrap().revoked, Some(1));
            } else {
                storage.close();
            }
            assert_eq!(body.lend(&mut dev, &mut fill), Err(refusal), "{what}");
            assert_eq!(
                fill.receive(&mut dev.volume, &[], &mut ample_io()),
                Err(refusal),
                "{what}"
            );
            settle(&mut dev.volume, &dev.control);
            assert_eq!(write_ranges(&dev.control), first, "{what}: no later part");
            fill.abort();
            body.end();
            let mut out = Vec::with_capacity(16);
            let _ = dev.volume.poll_storage(0, &mut out);
            assert_eq!(body.held(), 0, "{what}: every fragment returned");
            if refusal == ReceiveError::Revoked {
                assert!(candidates(&storage, &k).is_empty(), "{what}");
            }
        }
    }
}

/// Two parts stand at the device when the volume stops. Their fragments stay held to the proven stop, and the fill does not publish.
#[test]
fn a_stop_with_two_parts_out_holds_their_fragments_to_the_proven_stop_and_publishes_nothing() {
    let (storage, buffers) = parted(PART);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let (k, payload) = (key(1), bytes(LARGE, 84));
    let mut fill = reserve(&storage, &k, 0, LARGE).unwrap();
    let mut body = Arrivals::of(&dev, &buffers, &fill, &payload);
    let before = write_tokens(&dev.control).len();
    let free = |buffers: &super::super::device::BufferArena<TestPlatform>| {
        buffers
            .report(super::super::device::PoolKind::ReceiveWrite)
            .free
    };
    body.arrive(&mut dev, &mut fill, 24);
    let sent = write_tokens(&dev.control)[before..].to_vec();
    assert_eq!(sent.len(), 2, "premise: two parts are at the device");
    sent.iter().for_each(|&token| dev.control.hold(token));
    assert_eq!(
        free(&buffers),
        3,
        "premise: the header's buffer and one a part"
    );
    dev.control.set_quiesce(QuiesceMode::Unproven);
    let _ = dev.volume.close();
    assert_eq!(body.lend(&mut dev, &mut fill), Err(ReceiveError::Closed));
    body.end();
    let mut out = Vec::with_capacity(16);
    let _ = dev.volume.poll_storage(0, &mut out);
    assert_eq!(
        (body.held(), free(&buffers)),
        (24, 3),
        "ahead of the proven stop the device may still read each fragment of the two parts"
    );
    dev.control.set_quiesce(QuiesceMode::Reset);
    let _ = dev.volume.close();
    settle(&mut dev.volume, &dev.control);
    assert!(fill.progress(&dev.volume).failed);
    assert_eq!(
        body.held(),
        8,
        "the header's part, which never left, keeps its eight"
    );
    let published = fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
    assert!(published.is_err() && candidates(&storage, &k).is_empty());
    assert_eq!(write_tokens(&dev.control).len(), before + 2);
}

/// A small record joins between the parts of a large one. Its run leaves ahead of the part that comes behind it, and while the turn has no command for the run the part waits behind it.
#[test]
fn a_small_record_s_run_leaves_ahead_of_the_next_part_of_a_large_one() {
    let (storage, buffers) = parted(PART);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let (small, payload) = (bytes(1_000, 85), bytes(LARGE, 86));
    let mut large = reserve(&storage, &key(1), 0, LARGE).unwrap();
    let mut body = Arrivals::of(&dev, &buffers, &large, &payload);
    let at = start_of(&storage, &large);
    dev.control.clear_capture();
    let mut owed = Vec::new();
    let mut joined = Vec::new();
    for (n, (count, index, len)) in [(16, 1, PART), (24, 2, PART)].into_iter().enumerate() {
        body.arrive(&mut dev, &mut large, count - 1);
        let k = key(n as u8 + 2);
        let mut fill = reserve(&storage, &k, 0, small.len()).unwrap();
        assert_eq!(
            fill.receive(&mut dev.volume, &small, &mut ample_io()),
            Ok(small.len())
        );
        assert_eq!(dev.volume.waiting_runs(), 1, "premise: an open run");
        dev.volume.begin_write_turn(0, 0);
        assert_eq!(body.lend(&mut dev, &mut large), Ok(()));
        assert_eq!(
            body.check(&mut dev, &mut large),
            Err(ReceiveError::TableFull),
            "the part waits behind the small record's run"
        );
        assert_eq!(write_ranges(&dev.control), owed);
        dev.volume.begin_write_turn(2, 0);
        assert_eq!(large.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
        owed.push((start_of(&storage, &fill), IO_UNIT as u32));
        owed.push((at + index * u64::from(PART), len));
        assert_eq!(write_ranges(&dev.control), owed);
        joined.push((k, fill));
        settle(&mut dev.volume, &dev.control);
    }
    body.arrive(&mut dev, &mut large, 32);
    settle(&mut dev.volume, &dev.control);
    assert!(large.is_ready(&dev.volume));
    assert!(joined.iter().all(|(_, fill)| fill.is_ready(&dev.volume)));
    joined.into_iter().for_each(|(_, fill)| fill.abort());
    large.abort();
}

/// A record at half the join leaves copied in one joined command at every cut, and one unit more leaves in parts.
#[test]
fn a_record_at_half_the_join_keeps_its_joined_command_beside_a_cut() {
    let (storage, buffers) = parted(PART);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 8));
    let at_half = (1..=JOIN as usize / 2)
        .rev()
        .find(|&len| units_of(len) == 32)
        .expect("a payload whose record fills 32 units");
    for (n, (len, spans)) in [
        (at_half, &[(0, 32)][..]),
        (at_half + 1, &[(16, 16), (32, 1), (0, 16)][..]),
        (241_664, &[(16, 16), (32, 16), (48, 12), (0, 16)][..]),
    ]
    .into_iter()
    .enumerate()
    {
        let (k, payload) = (key(n as u8 + 1), bytes(len, 87 + n as u64));
        let mut fill = reserve(&storage, &k, 0, len).unwrap();
        let at = start_of(&storage, &fill);
        dev.control.clear_capture();
        match fill.lends(&dev.volume) {
            Some(_) => {
                let mut body = Arrivals::of(&dev, &buffers, &fill, &payload);
                let fragments = body.packets.len();
                body.arrive(&mut dev, &mut fill, fragments);
                settle(&mut dev.volume, &dev.control);
            }
            None => {
                assert_eq!(
                    fill.receive(&mut dev.volume, &payload, &mut ample_io()),
                    Ok(len)
                );
                dev.volume.flush_writes();
                settle(&mut dev.volume, &dev.control);
            }
        }
        let units = |unit: u64| unit * IO_UNIT as u64;
        let owed: Vec<_> = (spans.iter())
            .map(|&(unit, count)| (at + units(unit), units(count) as u32))
            .collect();
        assert_eq!(write_ranges(&dev.control), owed, "{len} bytes");
        assert_eq!(first_difference(&storage, &dev, &fill, k, &payload), None);
        let lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        assert!(dev.read(&lease) == payload, "{len} bytes");
        drop(lease);
        retire_all(&storage, &[k]);
    }
}

/// While commands wait for the volume, two bodies whose fragments come by turns each leave in four parts with no part of the other between. Parts that left as their own fragments ended would leave by turns, and the volume then charges each as an operation.
#[test]
fn two_bodies_whose_fragments_come_by_turns_each_leave_side_by_side_while_commands_wait() {
    for ahead in [false, true] {
        let (storage, _) = parted(PART);
        let buffers = pools(104, PART, 12);
        let mut dev = Device::granting(&storage, &buffers, (JOIN, 16));
        dev.volume.lend_ahead(ahead);
        let standing = Standing::on(&storage, &buffers, &mut dev);
        let payload = bytes(LARGE, 88);
        let mut bodies: Vec<_> = (1..=2)
            .map(|n| {
                let fill = reserve(&storage, &key(n), 0, LARGE).unwrap();
                let body = Arrivals::of(&dev, &buffers, &fill, &payload);
                (start_of(&storage, &fill), fill, body)
            })
            .collect();
        for count in 1..=31 {
            for (_, fill, body) in &mut bodies {
                body.arrive(&mut dev, fill, count);
            }
        }
        for (_, fill, body) in &mut bodies {
            assert_eq!(body.lend(&mut dev, fill), Ok(()), "ahead {ahead}");
            let short = body.check(&mut dev, fill);
            assert_eq!(short, Err(ReceiveError::TableFull), "ahead {ahead}");
        }
        assert_eq!(write_ranges(&dev.control), [], "ahead {ahead}");
        standing.end(&mut dev);
        for (_, fill, _) in &mut bodies {
            assert_eq!(fill.receive(&mut dev.volume, &[], &mut ample_io()), Ok(0));
            settle(&mut dev.volume, &dev.control);
        }
        let owed: Vec<_> = bodies.iter().flat_map(|(at, ..)| parts_of(*at)).collect();
        assert_eq!(write_ranges(&dev.control), owed, "ahead {ahead}");
        for (_, fill, _) in bodies {
            assert!(fill.is_ready(&dev.volume), "ahead {ahead}");
            fill.abort();
        }
    }
}

/// A part that waited leaves with the next one that fills while the volume has room, ahead of it, and does not wait for the body's end.
#[test]
fn a_part_that_waited_leaves_ahead_of_the_next_one_once_no_command_waits() {
    let (storage, _) = parted(PART);
    let buffers = pools(72, PART, 8);
    let mut dev = Device::granting(&storage, &buffers, (JOIN, 16));
    let standing = Standing::on(&storage, &buffers, &mut dev);
    let mut fill = reserve(&storage, &key(1), 0, LARGE).unwrap();
    let mut body = Arrivals::of(&dev, &buffers, &fill, &bytes(LARGE, 91));
    let owed = parts_of(start_of(&storage, &fill));
    body.arrive(&mut dev, &mut fill, 16);
    assert_eq!(write_ranges(&dev.control), []);
    standing.end(&mut dev);
    body.arrive(&mut dev, &mut fill, 24);
    assert_eq!(write_ranges(&dev.control), owed[..2]);
    settle(&mut dev.volume, &dev.control);
    body.arrive(&mut dev, &mut fill, 32);
    assert_eq!(write_ranges(&dev.control), owed);
    settle(&mut dev.volume, &dev.control);
    assert!(fill.is_ready(&dev.volume));
    fill.abort();
}

/// Three bodies ask twelve buffers where six are free, their fragments by turns. A body that finds none sends the parts it holds, so buffers return at their terminals. Bodies that kept their parts would each wait for a buffer that another holds, and none would end.
#[test]
fn three_bodies_over_half_their_buffers_each_end_while_commands_wait() {
    for ahead in [false, true] {
        let (storage, _) = parted(PART);
        let buffers = pools(136, PART, 8);
        let mut dev = Device::granting(&storage, &buffers, (JOIN, 16));
        dev.volume.lend_ahead(ahead);
        let standing = Standing::on(&storage, &buffers, &mut dev);
        let payload = bytes(LARGE, 89);
        let mut bodies: Vec<_> = (1..=3)
            .map(|n| {
                let fill = reserve(&storage, &key(n), 0, LARGE).unwrap();
                let body = Arrivals::of(&dev, &buffers, &fill, &payload);
                (fill, body, None)
            })
            .collect();
        let mut waits = 0;
        for _ in 0..200 {
            for (fill, body, held) in &mut bodies {
                let Some((piece, checksum)) = held.take().or_else(|| body.pieces.next()) else {
                    let _ = fill.receive(&mut dev.volume, &[], &mut ample_io());
                    continue;
                };
                match fill.lend(&mut dev.volume, piece, checksum, &mut ample_io()) {
                    Ok(()) => {
                        body.next += 1;
                        let _ = body.check(&mut dev, fill);
                    }
                    Err((piece, refusal)) => {
                        assert_eq!(refusal, ReceiveError::PoolExhausted);
                        waits += 1;
                        *held = Some((piece, checksum));
                    }
                }
            }
            let mut out = Vec::with_capacity(16);
            step(&mut dev.volume, &dev.control, &mut out);
        }
        assert!(waits > 0, "premise: a body found no buffer");
        for (fill, body, _) in bodies {
            assert_eq!(body.next, 32, "ahead {ahead}: {waits} waits");
            assert!(fill.is_ready(&dev.volume), "ahead {ahead}");
            fill.abort();
        }
        standing.end(&mut dev);
    }
}

#[test]
fn each_read_command_ends_where_a_write_command_of_its_record_does_at_every_buffer_and_transfer() {
    let _nvme = super::super::failed_read_leaves_tests::held(crate::bind::DeviceKind::Nvme);
    const KIB: u32 = 1_024;
    const RECORD: u32 = 80 * KIB;
    const BODY: usize = RECORD as usize - 152;
    let spans = |cut: u32| -> Vec<(u64, u32)> {
        (0..RECORD)
            .step_by(cut as usize)
            .map(|at| (u64::from(at), cut.min(RECORD - at)))
            .collect()
    };
    for (read, receive, transfer, (write_cut, read_cut)) in [
        (16, 32, 32, (16, 16)),
        (32, 32, 20, (16, 16)),
        (64, 32, 48, (32, 32)),
        (64, 32, 64, (32, 64)),
        (32, 32, 32, (32, 32)),
    ] {
        for lent in [false, true] {
            let what = format!("{read} {receive} {transfer} KiB, lent {lent}");
            let mut config = StorageConfig {
                body_cap: BODY,
                ..wide_config(8, 512)
            };
            config.volume.write_join = 16 * KIB;
            let storage = wide_from(3, &config);
            let buffers = super::super::volume_fixture::pools_on(
                TestPlatform::heap(4096),
                (24, read * KIB),
                (6, receive * KIB),
                super::super::volume_fixture::maintenance_len(),
            );
            let mut dev = Device::granting(&storage, &buffers, (transfer * KIB, 8));
            let (k, payload) = (key(1), bytes(BODY, 88));
            let mut fill = reserve(&storage, &k, 0, BODY).unwrap();
            let at = start_of(&storage, &fill);
            dev.control.clear_capture();
            let packets = match lent {
                true => lend_frames(&mut dev, &buffers, &mut fill, &payload, AROUND),
                false => {
                    dev.fill(&mut fill, &payload);
                    Vec::new()
                }
            };
            settle(&mut dev.volume, &dev.control);
            let in_record = |ranges: Vec<(u64, u32)>| -> Vec<(u64, u32)> {
                let mut ranges: Vec<_> = (ranges.iter())
                    .map(|&(start, len)| (start - at, len))
                    .collect();
                ranges.sort_unstable();
                ranges
            };
            let writes = in_record(write_ranges(&dev.control));
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .unwrap();
            dev.control.clear_capture();
            assert!(dev.read(&lease) == payload, "{what}");
            let reads = in_record(ranges_of(&dev.control, Operation::Read));
            assert_eq!(writes, spans(write_cut * KIB), "{what}: the writes");
            assert_eq!(reads, spans(read_cut * KIB), "{what}: the reads");
            drop((lease, packets));
            retire_all(&storage, &[k]);
        }
    }
}

/// A whole and checked record that finds fewer commands than it has parts sends none of them, so an invalidation still refuses it with nothing of it on the volume, its header among it. Once the caller states that no call can bring more than two, it leaves in twos.
#[test]
fn a_whole_record_waits_for_a_command_for_each_part_or_for_as_many_as_one_call_can_bring() {
    for revoked in [true, false] {
        let (storage, _) = parted(PART);
        let buffers = pools(72, PART, 8);
        let mut dev = Device::granting(&storage, &buffers, (JOIN, 16));
        let standing = Standing::on(&storage, &buffers, &mut dev);
        let k = key(1);
        let mut fill = reserve(&storage, &k, 0, LARGE).unwrap();
        let mut body = Arrivals::of(&dev, &buffers, &fill, &bytes(LARGE, 92));
        let owed = parts_of(start_of(&storage, &fill));
        body.arrive(&mut dev, &mut fill, 31);
        standing.end(&mut dev);
        let commands = |commands| WorkBudget::with_io(0, commands, usize::MAX);
        let (piece, checksum) = body.pieces.next().expect("the last fragment");
        let lent = fill.lend(&mut dev.volume, piece, checksum, &mut commands(3));
        assert!(lent.is_ok());
        body.next += 1;
        let (place, checksum) = body.fragments[31];
        assert!(fill.verified(place, checksum));
        assert_eq!(fill.parts_due(&dev.volume), 4);
        assert_eq!(
            fill.receive(&mut dev.volume, &[], &mut commands(3)),
            Err(ReceiveError::TableFull)
        );
        assert_eq!(
            write_ranges(&dev.control),
            [],
            "three commands for four parts"
        );
        if revoked {
            assert!(invalidate(&storage, &k).unwrap().revoked.is_some());
            let refused = fill.receive(&mut dev.volume, &[], &mut commands(4));
            assert_eq!(refused, Err(ReceiveError::Revoked));
            assert_eq!(write_ranges(&dev.control), []);
            fill.abort();
            continue;
        }
        fill.bound_parts(2, false);
        let _ = fill.receive(&mut dev.volume, &[], &mut commands(2));
        assert_eq!(write_ranges(&dev.control), owed[..2]);
        settle(&mut dev.volume, &dev.control);
        assert_eq!(fill.receive(&mut dev.volume, &[], &mut commands(2)), Ok(0));
        assert_eq!(write_ranges(&dev.control), owed);
        settle(&mut dev.volume, &dev.control);
        assert!(fill.is_ready(&dev.volume));
        fill.abort();
    }
}

/// The record of 253,888 bytes is longer than the volume's longest command of 65,536 bytes and has 16 parts, more than a fill gathers. While commands wait for the volume each part leaves as it fills, and the header's part last.
#[test]
fn a_record_of_more_parts_than_a_fill_gathers_sends_each_as_it_fills_and_its_header_s_last() {
    for ahead in [false, true] {
        let (storage, buffers) = parted_at(PART, PART / 4);
        let mut dev = Device::granting(&storage, &buffers, (PART, 32));
        dev.volume.lend_ahead(ahead);
        let (k, payload) = (key(1), bytes(LARGE, 96));
        let mut fill = reserve(&storage, &k, 0, LARGE).unwrap();
        let mut body = Arrivals::of(&dev, &buffers, &fill, &payload);
        let at = start_of(&storage, &fill);
        dev.volume.bound_open_writes(3);
        assert!(dev.volume.presses_parts(), "premise: three writes are free");
        dev.control.clear_capture();
        while body.next < 32 {
            assert_eq!(body.lend(&mut dev, &mut fill), Ok(()), "{}", body.next);
            let _ = body.check(&mut dev, &mut fill);
            settle(&mut dev.volume, &dev.control);
        }
        let _ = fill.receive(&mut dev.volume, &[], &mut ample_io());
        settle(&mut dev.volume, &dev.control);
        let left: Vec<_> = (write_ranges(&dev.control).iter())
            .map(|&(start, _)| (start - at) / u64::from(PART / 4))
            .collect();
        let owed: Vec<u64> = (1..16).chain([0]).collect();
        assert_eq!(left, owed, "ahead {ahead}");
        assert!(fill.is_ready(&dev.volume), "ahead {ahead}");
        assert_eq!(first_difference(&storage, &dev, &fill, k, &payload), None);
        fill.abort();
    }
}
