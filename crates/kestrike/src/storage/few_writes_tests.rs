//! The FEW-OPEN tests check how the simulated volume splits a large body write based on how many other writes remain open.

use super::device::sim::{Captured, Fault, SimControl};
use super::device::{
    Buffer, BufferArena, CommandToken, DeviceStatus, IO_UNIT, Operation, PoolKind, RefusalReason,
    SubmitRefusal,
};
use super::lookup_tests::lookup;
use super::publish_tests::{BATCH_MAX, PAGE, budget, index_config, key, storage_config};
use super::record::Crc32c;
use super::test_platform::TestPlatform;
use super::volume_fixture::{
    Device, ample_io, attach_shaped, attach_sized, device_byte, extent, maintenance_len, pools_on,
    read_back, record_bytes, settle, step,
};
use super::writable_tests::{bytes, locator_of, reserve};
use super::{
    ClientWrites, EXTENT_PAYLOAD, FULL_FROM_US, FULL_MOST_US, FULL_STEP_US, FillPublishError,
    LookupError, ReadStatus, ReceiveError, Storage, StorageConfig, WritableFill,
};
use crate::index::IndexConfig;

const LEN: usize = 241_011;
const FRAGMENT: usize = 8_192;
const DEPTH: u16 = 192;
const SLOTS: usize = 64;

/// `EIGHT` lists the expected `(extent offset, length)` pairs in submission order for a `LEN`-byte body.
const EIGHT: [(u64, u32); 8] = [
    (32_768, 32_768),
    (65_536, 32_768),
    (98_304, 32_768),
    (131_072, 32_768),
    (163_840, 32_768),
    (196_608, 32_768),
    (229_376, 12_288),
    (0, 32_768),
];
const FOUR: [(u64, u32); 4] = [
    (65_536, 65_536),
    (131_072, 65_536),
    (196_608, 45_056),
    (0, 65_536),
];

/// The commands ahead that a read holds on a volume whose rates afford eight, and on one whose rates afford four.
const FAST: u8 = 7;
const SLOW: u8 = 3;

fn storage_of(read_ahead: u8) -> Storage<TestPlatform> {
    storage_over(read_ahead, 720)
}

fn storage_joining(read_ahead: u8, write_join: u32) -> Storage<TestPlatform> {
    storage_shaped(read_ahead, 720, write_join)
}

fn storage_over(read_ahead: u8, units: usize) -> Storage<TestPlatform> {
    storage_shaped(read_ahead, units, 262_144)
}

fn storage_shaped(read_ahead: u8, units: usize, write_join: u32) -> Storage<TestPlatform> {
    storage_admitting(EXTENT_PAYLOAD as usize, read_ahead, units, write_join)
}

fn storage_admitting(
    body_cap: usize,
    read_ahead: u8,
    units: usize,
    write_join: u32,
) -> Storage<TestPlatform> {
    let mut volume = super::test_volume(units * IO_UNIT, SLOTS);
    (volume.read_ops, volume.read_commands) = (8, 8);
    volume.read_ahead = read_ahead;
    (volume.write_join, volume.hold_full) = (write_join, true);
    volume.alloc_search_words = super::extent::work_bound(units as u64, SLOTS, 64);
    let config = StorageConfig {
        engine_budget: 1 << 27,
        lease_limit: 2 * SLOTS,
        body_cap,
        metadata_cap: Some(0),
        volume,
        ..storage_config(SLOTS)
    };
    let index = IndexConfig {
        fills: &[SLOTS],
        batch_max: BATCH_MAX,
        ..index_config(&[SLOTS], (1, 1), 1)
    };
    let storage = super::publish_tests::storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn arena() -> BufferArena<TestPlatform> {
    arena_of(384)
}

fn arena_of(packets: u32) -> BufferArena<TestPlatform> {
    arena_reading(packets, 65_536)
}

fn arena_reading(packets: u32, buffer: u32) -> BufferArena<TestPlatform> {
    pools_on(
        TestPlatform::heap(4096),
        (packets, buffer),
        (SLOTS as u32 + 33, 262_144),
        maintenance_len(),
    )
}

fn device<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
) -> Device<'s, 'a> {
    let (mut volume, control) = attach_shaped(storage, arena, DEPTH, 262_144).expect("attaches");
    volume.lend_ahead(true);
    Device { volume, control }
}

struct Body<'s, 'a> {
    name: u8,
    fill: WritableFill<'s, 'a, TestPlatform>,
    payload: Vec<u8>,
    taken: usize,
    /// `Some` for a body whose fragments the volume takes as device references, with the packets that hold them.
    packets: Option<(&'a BufferArena<TestPlatform>, Vec<Buffer<'a>>)>,
}

type Sent = (CommandToken, (u64, u32));
/// The open body that ends first, the writes that then stand open, and the form of the next body.
type Step<'r> = (Option<usize>, u32, &'r [(u64, u32)]);

impl<'s, 'a> Body<'s, 'a> {
    fn new(storage: &'s Storage<TestPlatform>, name: u8, len: usize) -> Self {
        Self {
            name,
            fill: reserve(storage, &key(name), 0, len).expect("the storage admits the body"),
            payload: bytes(len, u64::from(name)),
            taken: 0,
            packets: None,
        }
    }

    fn lent(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        name: u8,
    ) -> Self {
        Self {
            packets: Some((arena, Vec::new())),
            ..Self::new(storage, name, LEN)
        }
    }

    fn whole(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        dev: &mut Device<'s, 'a>,
        name: u8,
    ) -> Self {
        let mut body = Self::lent(storage, arena, name);
        body.offer(dev, LEN);
        body
    }

    fn offer(&mut self, dev: &mut Device<'s, 'a>, to: usize) {
        let taken = self.try_offer(dev, to);
        assert_eq!(taken, Ok(()), "body {}", self.name);
    }

    /// Offers the body's bytes up to `to` and stops at the first lent fragment that the volume refuses, which stays the
    /// body's next one.
    fn try_offer(&mut self, dev: &mut Device<'s, 'a>, to: usize) -> Result<(), ReceiveError> {
        while self.taken < to.min(self.payload.len()) {
            let step = match (&self.packets, self.taken) {
                (Some(_), 0) => self.fill.lends(&dev.volume).expect("a large body lends"),
                _ => FRAGMENT,
            };
            let range = self.taken..(self.taken + step).min(self.payload.len());
            let fragment = &self.payload[range.clone()];
            if let Some((arena, packets)) = &mut self.packets {
                let mut packet = arena.acquire(PoolKind::ReadResponse).expect("a packet");
                let at = IO_UNIT..IO_UNIT + fragment.len();
                packet.bytes_mut()[at.clone()].copy_from_slice(fragment);
                let piece = packet.source(at).expect("a range").hold().expect("a hold");
                let checksum = Crc32c::detect().checksum(fragment);
                let taken = (self.fill).lend(&mut dev.volume, piece, checksum, &mut ample_io());
                taken.map_err(|(_, refusal)| refusal)?;
                assert!(self.fill.verified(range.start as u64, checksum));
                packets.push(packet);
            } else {
                let taken = (self.fill).receive(&mut dev.volume, fragment, &mut ample_io());
                assert_eq!(taken, Ok(fragment.len()), "body {}", self.name);
            }
            self.taken = range.end;
        }
        Ok(())
    }

    fn sent(&self, storage: &Storage<TestPlatform>, control: &SimControl) -> Vec<Sent> {
        let locator = locator_of(storage, &self.fill);
        let start = device_byte(storage, locator) as u64;
        let within = start..start + u64::from(locator.len_units()) * IO_UNIT as u64;
        let capture = control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        let own = |event: &Captured| match event {
            Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } if within.contains(&device.start()) => {
                Some((*token, (device.start() - start, device.byte_len())))
            }
            _ => None,
        };
        capture.events.iter().filter_map(own).collect()
    }

    fn spans(&self, storage: &Storage<TestPlatform>, control: &SimControl) -> Vec<(u64, u32)> {
        let sent = self.sent(storage, control);
        sent.iter().map(|&(_, span)| span).collect()
    }

    fn stands_whole(&self, storage: &Storage<TestPlatform>, dev: &Device<'_, '_>) -> bool {
        let (key, id) = (key(self.name), self.fill.id());
        let session = dev.volume.session();
        let built = record_bytes(storage, key, id, session, &[], &self.payload);
        extent(storage, &dev.control, locator_of(storage, &self.fill)) == built
    }
}

fn small_writes_open<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    names: std::ops::Range<u8>,
) -> Vec<Body<'s, 'a>> {
    let before = super::volume_fixture::writes(&dev.control);
    let count = names.len();
    let mut open = Vec::new();
    for name in names {
        let mut body = Body::new(storage, name, 4_000);
        body.offer(dev, 4_000);
        dev.volume.flush_writes();
        open.push(body);
    }
    let sent = super::volume_fixture::writes(&dev.control) - before;
    assert_eq!(sent, count, "premise: each small body is one open command");
    open
}

fn is_missing(storage: &Storage<TestPlatform>, name: u8) -> bool {
    let mut reader = storage.register().expect("a reader's place");
    matches!(
        lookup(&mut reader, &key(name), 4),
        Err(LookupError::Missing)
    )
}

/// Owner turns from `from_us` to `to_us`, no two further apart than the most that one turn counts.
fn turns(dev: &mut Device<'_, '_>, from_us: u64, to_us: u64) {
    for now in (from_us..to_us).step_by(FULL_STEP_US as usize) {
        dev.volume.begin_write_turn(64, now);
    }
    dev.volume.begin_write_turn(64, to_us);
}

fn stepped(dev: &mut Device<'_, '_>) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..4 {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
}

const BROKEN: Fault = Fault::Status(DeviceStatus::Kernel(-5));

#[test]
fn a_failed_part_of_a_body_in_eight_ends_its_fill_as_a_failed_write_ends_one_in_four() {
    for (ahead, form) in [(FAST, &EIGHT[..]), (SLOW, &FOUR[..])] {
        for failing in 0..form.len() {
            let row = format!("part {failing} of {}", form.len());
            let (storage, arena) = (storage_of(ahead), arena());
            let mut dev = device(&storage, &arena);
            let idle = dev.volume.write_room();
            let body = Body::whole(&storage, &arena, &mut dev, 1);
            let sent = body.sent(&storage, &dev.control);
            assert_eq!(body.spans(&storage, &dev.control), form, "{row}: premise");
            for (at, &(token, _)) in sent.iter().enumerate() {
                match at == failing {
                    true => dev.control.fault(token, BROKEN),
                    false => dev.control.hold(token),
                }
            }
            stepped(&mut dev);
            let progress = body.fill.progress(&dev.volume);
            assert_eq!(
                (progress.failed, progress.outstanding_commands),
                (true, form.len() as u32 - 1),
                "{row}: the failed part fails the fill while the others stand open"
            );
            assert!(!body.fill.is_ready(&dev.volume), "{row}");
            for (at, &(token, _)) in sent.iter().enumerate() {
                if at != failing {
                    dev.control.release(token);
                }
            }
            settle(&mut dev.volume, &dev.control);
            let progress = body.fill.progress(&dev.volume);
            let written = 59 - form[failing].1 / IO_UNIT as u32;
            assert_eq!(
                (
                    progress.failed,
                    progress.outstanding_commands,
                    progress.completed_units,
                    body.fill.terminal_failed(&dev.volume),
                    body.fill.is_ready(&dev.volume),
                    dev.volume.write_room(),
                ),
                (true, 0, written, true, false, idle),
                "{row}: every other part completes its units, and the fill stays failed"
            );
            assert_eq!(
                body.spans(&storage, &dev.control),
                form,
                "{row}: no part goes out a second time"
            );
            let refused = (body.fill).publish(&mut dev.volume, u64::MAX, 4, &mut budget());
            assert_eq!(refused.err(), Some(FillPublishError::Incomplete), "{row}");
            assert!(
                is_missing(&storage, 1),
                "{row}: a failed body is not published"
            );
            let next = Body::whole(&storage, &arena, &mut dev, 2);
            settle(&mut dev.volume, &dev.control);
            assert_eq!(
                next.spans(&storage, &dev.control),
                form,
                "{row}: the next body finds no write open"
            );
            assert!(next.stands_whole(&storage, &dev), "{row}");
        }
    }
}

#[test]
fn a_body_goes_in_eight_beside_at_most_sixteen_other_writes_and_in_four_beside_seventeen() {
    for (others, form) in [
        (0, &EIGHT[..]),
        (15, &EIGHT),
        (16, &EIGHT),
        (17, &FOUR),
        (40, &FOUR),
    ] {
        let (storage, arena) = (storage_of(FAST), arena());
        let mut dev = device(&storage, &arena);
        let open = small_writes_open(&storage, &mut dev, 2..others + 2);
        let body = Body::whole(&storage, &arena, &mut dev, 1);
        assert_eq!(body.spans(&storage, &dev.control), form, "beside {others}");
        assert!(!body.fill.is_ready(&dev.volume), "beside {others}");
        settle(&mut dev.volume, &dev.control);
        assert!(body.fill.is_ready(&dev.volume), "beside {others}");
        assert!(body.stands_whole(&storage, &dev), "beside {others}");
        drop(open);
    }
}

#[test]
fn a_body_in_eight_is_ready_behind_its_last_part_alone_in_whatever_order_the_parts_end() {
    let orders: [[usize; 8]; 3] = [
        [0, 1, 2, 3, 4, 5, 6, 7],
        [7, 6, 5, 4, 3, 2, 1, 0],
        [7, 0, 6, 1, 5, 2, 4, 3],
    ];
    for order in orders {
        let (storage, arena) = (storage_of(FAST), arena());
        let mut dev = device(&storage, &arena);
        let body = Body::whole(&storage, &arena, &mut dev, 1);
        let sent = body.sent(&storage, &dev.control);
        assert_eq!(sent.len(), 8, "premise");
        for &(token, _) in &sent {
            dev.control.hold(token);
        }
        for (ended, at) in order.into_iter().enumerate() {
            stepped(&mut dev);
            let outstanding = body.fill.progress(&dev.volume).outstanding_commands;
            assert_eq!(
                (outstanding, body.fill.is_ready(&dev.volume)),
                (8 - ended as u32, false),
                "{order:?}: {ended} parts ended"
            );
            dev.control.release(sent[at].0);
        }
        stepped(&mut dev);
        assert!(body.fill.is_ready(&dev.volume), "{order:?}");
        assert!(body.stands_whole(&storage, &dev), "{order:?}");
    }
}

#[test]
fn a_run_of_bodies_that_crosses_the_edge_up_and_down_gives_each_body_one_form() {
    let (storage, arena) = (storage_of(FAST), arena());
    let mut dev = device(&storage, &arena);
    let mut open: Vec<Body<'_, '_>> = Vec::new();
    let steps: [Step<'_>; 7] = [
        (None, 0, &EIGHT),
        (None, 8, &EIGHT),
        (None, 16, &EIGHT),
        (None, 24, &FOUR),
        (Some(0), 20, &FOUR),
        (Some(1), 16, &EIGHT),
        (Some(2), 16, &EIGHT),
    ];
    for (name, (ends, others, form)) in (1..).zip(steps) {
        if let Some(at) = ends {
            end_all(&storage, &mut dev, &open[at]);
            assert!(open[at].fill.is_ready(&dev.volume), "body {name}: premise");
        }
        let standing: usize = (open.iter())
            .map(|body| body.fill.progress(&dev.volume).outstanding_commands as usize)
            .sum();
        assert_eq!(standing, others as usize, "body {name}: premise");
        let body = Body::whole(&storage, &arena, &mut dev, name);
        assert_eq!(body.spans(&storage, &dev.control), form, "body {name}");
        for (token, _) in body.sent(&storage, &dev.control) {
            dev.control.hold(token);
        }
        open.push(body);
    }
    for body in &open {
        end_all(&storage, &mut dev, body);
        assert!(body.stands_whole(&storage, &dev), "body {}", body.name);
    }
}

fn end_all(storage: &Storage<TestPlatform>, dev: &mut Device<'_, '_>, body: &Body<'_, '_>) {
    let held: Vec<_> = dev
        .control
        .held()
        .iter()
        .map(|command| command.token)
        .collect();
    for (token, _) in body.sent(storage, &dev.control) {
        if held.contains(&token) {
            dev.control.release(token);
        }
    }
    stepped(dev);
}

#[test]
fn of_four_bodies_that_arrive_together_on_an_empty_volume_three_go_in_eight_and_the_last_in_four() {
    let (storage, arena) = (storage_of(FAST), arena());
    let mut dev = device(&storage, &arena);
    let mut bodies: Vec<_> = (1..5)
        .map(|name| Body::lent(&storage, &arena, name))
        .collect();
    for to in (FRAGMENT..LEN + FRAGMENT).step_by(FRAGMENT) {
        for body in &mut bodies {
            body.offer(&mut dev, to);
        }
        if to == 40_960 {
            assert_eq!(
                super::volume_fixture::writes(&dev.control),
                0,
                "premise: each body has read the count, and none has a command out"
            );
        }
    }
    let forms: Vec<_> = (bodies.iter())
        .map(|body| body.spans(&storage, &dev.control))
        .collect();
    assert_eq!(
        forms,
        [&EIGHT[..], &EIGHT, &EIGHT, &FOUR],
        "the bodies find 0, 8, 16 and 24 parts of the others open or owed"
    );
    settle(&mut dev.volume, &dev.control);
    for body in &bodies {
        assert!(body.stands_whole(&storage, &dev), "body {}", body.name);
    }
}

#[test]
fn a_body_that_ends_with_parts_unsent_owes_none_of_them() {
    let (storage, arena) = (storage_of(FAST), arena());
    let mut dev = device(&storage, &arena);
    let mut begun: Vec<_> = (1..4)
        .map(|name| Body::lent(&storage, &arena, name))
        .collect();
    for body in &mut begun {
        body.offer(&mut dev, 40_960);
    }
    let behind = Body::whole(&storage, &arena, &mut dev, 4);
    assert_eq!(
        behind.spans(&storage, &dev.control),
        FOUR,
        "premise: three bodies owe 24 parts"
    );
    settle(&mut dev.volume, &dev.control);
    for body in begun {
        body.fill.abort();
    }
    // Sixteen others are the most beside which a body goes in eight, so one part owed yet would leave this one in four.
    let open = small_writes_open(&storage, &mut dev, 6..22);
    let next = Body::whole(&storage, &arena, &mut dev, 5);
    assert_eq!(next.spans(&storage, &dev.control), EIGHT);
    settle(&mut dev.volume, &dev.control);
    assert!(next.stands_whole(&storage, &dev));
    drop(open);
}

/// The parts that a body in eight has still to send count as open while the body goes on. Three bodies take 40,960
/// bytes each in one owner turn, are given eight parts each and stop with none sent. A body that arrives 999
/// microseconds of owner turns later finds their 24 parts owed and goes in four. One that arrives 1,000 microseconds
/// later, or a second later, finds three bodies that sent nothing for that time, passes them over and goes in eight.
/// The three then go on: each leaves in the eight parts that it was given, and all four stand whole.
#[test]
fn bodies_that_stopped_arriving_leave_the_next_body_its_eight_parts() {
    for (stopped_us, form) in [(999, &FOUR[..]), (1_000, &EIGHT), (1_000_000, &EIGHT)] {
        let row = format!("behind {stopped_us} microseconds");
        let (storage, arena) = (storage_of(FAST), arena());
        let mut dev = device(&storage, &arena);
        dev.volume.begin_write_turn(64, 0);
        let mut stopped: Vec<_> = (1..4)
            .map(|name| Body::lent(&storage, &arena, name))
            .collect();
        for body in &mut stopped {
            body.offer(&mut dev, 40_960);
        }
        turns(&mut dev, 0, stopped_us);
        assert_eq!(
            super::volume_fixture::writes(&dev.control),
            0,
            "{row}: premise: no body has sent a part"
        );
        let behind = Body::whole(&storage, &arena, &mut dev, 4);
        assert_eq!(behind.spans(&storage, &dev.control), form, "{row}");
        for body in &mut stopped {
            body.offer(&mut dev, LEN);
            let spans = body.spans(&storage, &dev.control);
            assert_eq!(spans, EIGHT, "{row}: body {}", body.name);
        }
        settle(&mut dev.volume, &dev.control);
        for body in stopped.iter().chain([&behind]) {
            assert!(
                body.stands_whole(&storage, &dev),
                "{row}: body {}",
                body.name
            );
        }
    }
}

/// A body that was passed over counts again from the count that finds it to have sent a part. Sixteen others are the
/// most beside which a body goes in eight, and sixteen writes stand open throughout. One body takes 40,960 bytes and
/// stops for 1,000 microseconds of owner turns: the body that arrives then goes in eight only where the eight parts of
/// the stopped one are passed over. The stopped body then sends its first part and owes seven, which leave the next
/// body in four. Behind 1,000 microseconds more with no further part, a body goes in eight again.
#[test]
fn a_body_that_was_passed_over_counts_again_once_it_sends_a_part() {
    let (storage, arena) = (storage_of(FAST), arena());
    let mut dev = device(&storage, &arena);
    let open = small_writes_open(&storage, &mut dev, 10..26);
    for small in &open {
        for (token, _) in small.sent(&storage, &dev.control) {
            dev.control.hold(token);
        }
    }
    dev.volume.begin_write_turn(64, 0);
    let mut slow = Body::lent(&storage, &arena, 1);
    slow.offer(&mut dev, 40_960);
    let steps = [
        (1_000, 0, &EIGHT[..]),
        (1_500, 1, &FOUR),
        (2_500, 1, &EIGHT),
    ];
    let mut bodies = Vec::new();
    let mut from_us = 0;
    for (name, (now_us, sent, form)) in (2..).zip(steps) {
        let row = format!("at {now_us} microseconds, behind {sent} parts of the slow body");
        turns(&mut dev, from_us, now_us);
        from_us = now_us;
        if sent > 0 {
            slow.offer(&mut dev, 73_728);
        }
        assert_eq!(
            slow.spans(&storage, &dev.control),
            EIGHT[..sent],
            "{row}: premise"
        );
        stepped(&mut dev);
        let body = Body::whole(&storage, &arena, &mut dev, name);
        assert_eq!(body.spans(&storage, &dev.control), form, "{row}");
        stepped(&mut dev);
        assert!(body.fill.is_ready(&dev.volume), "{row}: premise");
        bodies.push(body);
    }
    for small in &open {
        end_all(&storage, &mut dev, small);
    }
    slow.offer(&mut dev, LEN);
    assert_eq!(slow.spans(&storage, &dev.control), EIGHT);
    settle(&mut dev.volume, &dev.control);
    for body in bodies.iter().chain([&slow]) {
        assert!(body.stands_whole(&storage, &dev), "body {}", body.name);
    }
}

/// A volume keeps 32 places for the bodies that owe parts, and a stopped body keeps its place while it is passed
/// over. Each of 32 bodies takes 40,960 bytes 1,000 microseconds of owner turns behind the one before it, is given
/// eight parts beside no part that counts, and stops. The body behind them finds no place free, takes the place of
/// one that stopped and goes in eight: a volume that kept every place for a stopped body would leave it in four.
/// Each stopped body then goes on in its eight parts.
#[test]
fn a_body_that_finds_each_place_held_by_a_stopped_one_takes_a_place_and_goes_in_eight() {
    let (storage, arena) = (storage_over(FAST, 2_048), arena_of(1_088));
    let attached = attach_sized(&storage, &arena, DEPTH, 262_144, 16 << 20);
    let (mut volume, control) = attached.expect("attaches");
    volume.lend_ahead(true);
    let mut dev = Device { volume, control };
    let mut stopped = Vec::new();
    for name in 1..=32 {
        dev.volume.begin_write_turn(64, u64::from(name) * 1_000);
        let mut body = Body::lent(&storage, &arena, name);
        body.offer(&mut dev, 40_960);
        stopped.push(body);
    }
    dev.volume.begin_write_turn(64, 33_000);
    let next = Body::whole(&storage, &arena, &mut dev, 33);
    assert_eq!(next.spans(&storage, &dev.control), EIGHT);
    settle(&mut dev.volume, &dev.control);
    assert!(next.stands_whole(&storage, &dev));
    for body in &mut stopped {
        dev.control.clear_capture();
        body.offer(&mut dev, LEN);
        let spans = body.spans(&storage, &dev.control);
        assert_eq!(spans, EIGHT, "body {}", body.name);
        settle(&mut dev.volume, &dev.control);
        assert!(body.stands_whole(&storage, &dev), "body {}", body.name);
    }
}

/// The parts that a passed-over body sends later each wait for a place, as the parts of a body in four do. Of twelve
/// places a stopped body was given eight. The body behind the wait takes eight, and its writes stand open. The
/// stopped body goes on: four of its parts take the four free places, and its fifth is refused until a write ends.
/// Behind the ends it leaves in the eight parts that it was given, and both bodies stand whole.
#[test]
fn the_late_parts_of_a_body_that_was_passed_over_each_wait_for_a_place() {
    let (storage, arena) = (storage_of(FAST), arena());
    let mut dev = device(&storage, &arena);
    dev.volume.bound_open_writes(12);
    dev.volume.begin_write_turn(64, 0);
    let mut late = Body::lent(&storage, &arena, 1);
    late.offer(&mut dev, 40_960);
    turns(&mut dev, 0, 1_000);
    let ahead = Body::whole(&storage, &arena, &mut dev, 2);
    assert_eq!(ahead.spans(&storage, &dev.control), EIGHT, "premise");
    for (token, _) in ahead.sent(&storage, &dev.control) {
        dev.control.hold(token);
    }
    assert_eq!(dev.volume.write_room(), 4, "premise");
    assert_eq!(
        late.try_offer(&mut dev, LEN),
        Err(ReceiveError::TableFull),
        "the fifth part finds no place"
    );
    assert_eq!(late.spans(&storage, &dev.control), EIGHT[..4]);
    end_all(&storage, &mut dev, &ahead);
    late.offer(&mut dev, LEN);
    assert_eq!(late.spans(&storage, &dev.control), EIGHT);
    settle(&mut dev.volume, &dev.control);
    for body in [&late, &ahead] {
        assert!(body.stands_whole(&storage, &dev), "body {}", body.name);
    }
}

#[test]
fn a_body_whose_eight_parts_find_too_few_free_places_goes_in_four_at_once() {
    for (places, form) in [(12, &EIGHT[..]), (11, &FOUR[..])] {
        let (storage, arena) = (storage_of(FAST), arena());
        let mut dev = device(&storage, &arena);
        dev.volume.bound_open_writes(places);
        let open = small_writes_open(&storage, &mut dev, 2..6);
        assert_eq!(dev.volume.write_room(), places - 4, "premise");
        let body = Body::whole(&storage, &arena, &mut dev, 1);
        assert_eq!(body.spans(&storage, &dev.control), form, "{places} places");
        settle(&mut dev.volume, &dev.control);
        assert!(body.stands_whole(&storage, &dev), "{places} places");
        drop(open);
    }
}

/// A command of a body that does not join is no longer than a read buffer, and a part in eight holds 32,768 bytes. A volume
/// with shorter read buffers takes no body in eight: each command begins where the one before it ends, from the first on.
#[test]
fn a_volume_of_read_buffers_under_a_part_in_eight_reads_each_body_back_as_it_was_sent() {
    // A read buffer, the join, a body, its units, and the other writes that stand open: beside 17 no body goes in eight.
    let rows = [
        (8_192, 0, 20_000, 5, 0),
        (16_384, 0, 20_000, 5, 0),
        (16_384, 0, 40_000, 10, 0),
        (16_384, 0, 40_000, 10, 17),
        (16_384, 262_144, LEN, 59, 17),
    ];
    for (buffer, join, len, units, others) in rows {
        let row =
            format!("read buffers of {buffer} bytes, a join of {join}, {len} beside {others}");
        let (storage, arena) = (storage_joining(FAST, join), arena_reading(384, buffer));
        let mut dev = device(&storage, &arena);
        let open = small_writes_open(&storage, &mut dev, 2..others + 2);
        let mut body = match len == LEN {
            true => Body::lent(&storage, &arena, 1),
            false => Body::new(&storage, 1, len),
        };
        let extent = locator_of(&storage, &body.fill).len_units();
        assert_eq!(extent, units, "{row}: premise");
        body.offer(&mut dev, len);
        settle(&mut dev.volume, &dev.control);
        assert!(body.fill.is_ready(&dev.volume), "{row}");
        let mut spans = body.spans(&storage, &dev.control);
        spans.sort_unstable();
        let end = units * IO_UNIT as u32;
        let cut: Vec<_> = (0..end)
            .step_by(buffer as usize)
            .map(|at| (u64::from(at), buffer.min(end - at)))
            .collect();
        assert_eq!(spans, cut, "{row}");
        let lease = (body.fill)
            .publish(&mut dev.volume, u64::MAX, 4, &mut budget())
            .expect("a ready body is published");
        let read = read_back(&mut dev.volume, &dev.control, &lease);
        assert_eq!(read.status, ReadStatus::Complete, "{row}");
        assert!(read.bytes == body.payload, "{row}: the bytes read back");
        drop(open);
    }
}

#[test]
fn a_volume_whose_rates_afford_four_and_a_body_that_joins_a_run_keep_their_commands_beside_no_other_write()
 {
    let (storage, slow) = (storage_of(SLOW), arena());
    let mut dev = device(&storage, &slow);
    let body = Body::whole(&storage, &slow, &mut dev, 1);
    assert_eq!(body.spans(&storage, &dev.control), FOUR);
    settle(&mut dev.volume, &dev.control);
    let (fast, buffers) = (storage_of(FAST), arena());
    let mut dev = device(&fast, &buffers);
    for (name, len, command) in [(2, 130_000, 131_072), (3, LEN, 241_664)] {
        let mut joins = Body::new(&fast, name, len);
        joins.offer(&mut dev, len);
        dev.volume.flush_writes();
        assert_eq!(
            joins.spans(&fast, &dev.control),
            [(0, command)],
            "a copied body of {len} bytes joins one run"
        );
        settle(&mut dev.volume, &dev.control);
        assert!(joins.stands_whole(&fast, &dev), "{len} bytes");
    }
}

/// A body's place comes free once its writes have ended, while its fill still stands unpublished.
#[test]
fn thirty_four_bodies_that_all_stand_unpublished_each_go_in_eight() {
    let (storage, arena) = (storage_over(FAST, 2_048), arena_of(1_088));
    let attached = attach_sized(&storage, &arena, DEPTH, 262_144, 16 << 20);
    let (mut volume, control) = attached.expect("attaches");
    volume.lend_ahead(true);
    let mut dev = Device { volume, control };
    let mut standing = Vec::new();
    for name in 1..=34 {
        dev.control.clear_capture();
        let body = Body::whole(&storage, &arena, &mut dev, name);
        assert_eq!(body.spans(&storage, &dev.control), EIGHT, "body {name}");
        settle(&mut dev.volume, &dev.control);
        assert!(body.stands_whole(&storage, &dev), "body {name}");
        standing.push(body);
    }
}

const ONE: [(u64, u32); 1] = [(0, 241_664)];

/// A read holds the commands of the largest object that its host admits beyond the first. Two extents of four commands each
/// hold seven, as one extent of eight does, on a volume whose rates afford four: each body of one extent leaves in four,
/// beside no other write and on a volume that has stood full.
#[test]
fn a_volume_that_admits_two_extents_and_affords_each_four_commands_takes_a_body_in_four() {
    for full in [false, true] {
        let two = EXTENT_PAYLOAD as usize + 1_000;
        let (storage, arena) = (storage_admitting(two, FAST, 720, 262_144), arena());
        let mut dev = device(&storage, &arena);
        dev.volume.bound_open_writes(52);
        let open = small_writes_open(&storage, &mut dev, if full { 2..50 } else { 2..2 });
        turns(&mut dev, 0, FULL_FROM_US);
        let body = Body::whole(&storage, &arena, &mut dev, 1);
        assert_eq!(body.spans(&storage, &dev.control), FOUR, "full: {full}");
        settle(&mut dev.volume, &dev.control);
        assert!(body.stands_whole(&storage, &dev), "full: {full}");
        drop(open);
    }
}

/// Of 52 places, one in thirteen is four. A volume whose rates afford eight counts as full with so many free or fewer, and
/// one whose rates afford four keeps its commands.
#[test]
fn a_body_goes_in_one_command_beside_at_most_one_free_place_in_thirteen() {
    type Row<'r> = (u8, &'r [(u64, u32)]);
    let fast: [Row<'_>; 3] = [(5, &FOUR), (4, &ONE), (1, &ONE)];
    let slow: [Row<'_>; 2] = [(5, &FOUR), (4, &FOUR)];
    for (ahead, rows) in [(FAST, &fast[..]), (SLOW, &slow)] {
        for &(free, form) in rows {
            let row = format!("{free} of 52 places free, a read of {} commands", ahead + 1);
            let (storage, arena) = (storage_of(ahead), arena());
            let mut dev = device(&storage, &arena);
            dev.volume.bound_open_writes(52);
            let open = small_writes_open(&storage, &mut dev, 2..54 - free);
            assert_eq!(dev.volume.write_room(), u32::from(free), "{row}: premise");
            turns(&mut dev, 0, FULL_FROM_US);
            let body = Body::whole(&storage, &arena, &mut dev, 1);
            assert_eq!(body.spans(&storage, &dev.control), form, "{row}");
            assert!(!body.fill.is_ready(&dev.volume), "{row}");
            settle(&mut dev.volume, &dev.control);
            assert!(body.fill.is_ready(&dev.volume), "{row}");
            assert!(body.stands_whole(&storage, &dev), "{row}");
            drop(open);
        }
    }
}

/// A burst takes the places for a moment, and the volume ends one long command later than four short ones. So a body goes
/// in one only from a score of 16,000. A full turn adds its time four times, up to 64,000, and any other takes it once, down
/// to 0, so at one part in five the score keeps its place where neither end cuts a turn short. A spell is a time and whether
/// its turns begin full; one of no time is a pause of the owner behind which one turn begins.
#[test]
fn a_body_goes_in_one_command_only_where_the_places_have_stood_full_for_a_time() {
    const EDGE: (Option<u64>, bool) = (Some(4_000), true);
    const LONG: (Option<u64>, bool) = (Some(100_000), true);
    type Row<'r> = (&'r str, usize, &'r [(Option<u64>, bool)], &'r [(u64, u32)]);
    let rows: [Row<'_>; 14] = [
        ("one turn", 1, &[], &FOUR),
        ("under the edge", 1, &[(Some(3_999), true)], &FOUR),
        ("at the edge", 1, &[EDGE], &ONE),
        ("a break at the edge", 1, &[EDGE, (Some(1), false)], &FOUR),
        (
            "a break made good",
            1,
            &[EDGE, (Some(4_000), false), (Some(1_000), true)],
            &ONE,
        ),
        (
            "a break not made good",
            1,
            &[EDGE, (Some(4_000), false), (Some(999), true)],
            &FOUR,
        ),
        (
            "no debt of an idle time",
            1,
            &[(Some(100_000), false), EDGE],
            &ONE,
        ),
        (
            "a break within the most",
            1,
            &[LONG, (Some(48_000), false)],
            &ONE,
        ),
        (
            "a break past the most",
            1,
            &[LONG, (Some(48_001), false)],
            &FOUR,
        ),
        (
            "full one part in four",
            100,
            &[(Some(750), false), (Some(250), true)],
            &ONE,
        ),
        (
            "full one part in five",
            100,
            &[(Some(800), false), (Some(200), true)],
            &FOUR,
        ),
        ("a turn behind a pause", 1, &[(None, true)], &FOUR),
        (
            "full behind a pause",
            1,
            &[(None, true), (Some(3_000), true)],
            &ONE,
        ),
        (
            "not for long behind a pause",
            1,
            &[(None, true), (Some(2_999), true)],
            &FOUR,
        ),
    ];
    for (row, times, spells, form) in rows {
        let (storage, arena) = (storage_of(FAST), arena());
        let mut dev = device(&storage, &arena);
        dev.volume.bound_open_writes(52);
        let open = small_writes_open(&storage, &mut dev, 2..50);
        let mut now = 1_000_000;
        dev.volume.begin_write_turn(64, now);
        for &(spell, full) in std::iter::repeat_n(spells, times).flatten() {
            let (places, free) = if full { (52, 4) } else { (53, 5) };
            dev.volume.bound_open_writes(places);
            assert_eq!(dev.volume.write_room(), free, "{row}: premise");
            match spell {
                Some(spell) => turns(&mut dev, now, now + spell),
                None => dev.volume.begin_write_turn(64, now + 1_000_000),
            }
            now += spell.unwrap_or(1_000_000);
        }
        dev.volume.bound_open_writes(52);
        let body = Body::whole(&storage, &arena, &mut dev, 1);
        assert_eq!(body.spans(&storage, &dev.control), form, "{row}");
        settle(&mut dev.volume, &dev.control);
        assert!(body.stands_whole(&storage, &dev), "{row}");
        drop(open);
    }
}

/// The parts that a body in eight has still to send count as open. Of 52 places its eight leave four or five free beside
/// 40 or 39 open writes, where 12 or 13 read as free. The owing body is given its form ahead of the volume's first owner
/// turn, so it has no time from which a count would pass it over.
#[test]
fn a_body_goes_in_one_command_where_the_parts_that_another_owes_fill_the_volume() {
    for (others, form) in [(39_u8, &FOUR[..]), (40, &ONE)] {
        let row = format!("beside {others} open writes and eight owed parts");
        let (storage, arena) = (storage_of(FAST), arena());
        let mut dev = device(&storage, &arena);
        dev.volume.bound_open_writes(52);
        let mut owing = Body::lent(&storage, &arena, 1);
        owing.offer(&mut dev, 40_960);
        let open = small_writes_open(&storage, &mut dev, 3..51);
        for body in &open {
            for (token, _) in body.sent(&storage, &dev.control) {
                dev.control.hold(token);
            }
        }
        turns(&mut dev, 0, FULL_FROM_US);
        for small in &open[usize::from(others)..] {
            end_all(&storage, &mut dev, small);
        }
        assert_eq!(
            dev.volume.write_room(),
            52 - u32::from(others),
            "{row}: premise"
        );
        let body = Body::whole(&storage, &arena, &mut dev, 2);
        assert_eq!(body.spans(&storage, &dev.control), form, "{row}");
        owing.offer(&mut dev, LEN);
        assert_eq!(owing.spans(&storage, &dev.control), EIGHT, "{row}: premise");
        for small in &open[..usize::from(others)] {
            end_all(&storage, &mut dev, small);
        }
        settle(&mut dev.volume, &dev.control);
        for body in [&owing, &body] {
            assert!(
                body.stands_whole(&storage, &dev),
                "{row}: body {}",
                body.name
            );
        }
        drop(open);
    }
}

/// A body that arrives with every place taken waits for one place and leaves whole at the first that comes free.
#[test]
fn a_body_that_finds_no_free_place_leaves_whole_at_the_first_one() {
    let (storage, arena) = (storage_of(FAST), arena());
    let mut dev = device(&storage, &arena);
    dev.volume.bound_open_writes(52);
    let open = small_writes_open(&storage, &mut dev, 2..53);
    for body in &open {
        for (token, _) in body.sent(&storage, &dev.control) {
            dev.control.hold(token);
        }
    }
    dev.volume.bound_open_writes(51);
    assert_eq!(dev.volume.write_room(), 0, "premise");
    turns(&mut dev, 0, FULL_FROM_US);
    let mut body = Body::whole(&storage, &arena, &mut dev, 1);
    assert_eq!(body.spans(&storage, &dev.control), [], "no place is free");
    end_all(&storage, &mut dev, &open[0]);
    let taken = (body.fill).receive(&mut dev.volume, &[], &mut ample_io());
    assert_eq!(taken, Ok(0));
    assert_eq!(body.spans(&storage, &dev.control), ONE);
    for small in &open[1..] {
        end_all(&storage, &mut dev, small);
    }
    settle(&mut dev.volume, &dev.control);
    assert!(body.fill.is_ready(&dev.volume));
    assert!(body.stands_whole(&storage, &dev));
}

/// A run that ends where a copied body begins has room for a part of it alone, and the rest would be a second command. The
/// body goes in one behind that run, and its client's count stands at the one place that a body in one command takes.
#[test]
fn a_copied_body_chosen_for_one_command_joins_no_run_ahead_of_it() {
    let (storage, arena) = (storage_of(FAST), arena());
    let mut dev = device(&storage, &arena);
    dev.volume.bound_open_writes(52);
    let open = small_writes_open(&storage, &mut dev, 3..54);
    for body in &open {
        for (token, _) in body.sent(&storage, &dev.control) {
            dev.control.hold(token);
        }
    }
    turns(&mut dev, 0, FULL_FROM_US);
    let mut ahead = Body::new(&storage, 2, 32_000);
    let mut body = Body::new(&storage, 1, LEN);
    let [first, second] = [&ahead, &body].map(|body| locator_of(&storage, &body.fill));
    assert_eq!(
        device_byte(&storage, first) + 32_768,
        device_byte(&storage, second),
        "premise: the body begins where the run ends"
    );
    ahead.offer(&mut dev, 32_000);
    assert_eq!(
        ahead.spans(&storage, &dev.control),
        [],
        "premise: the run waits"
    );
    dev.volume.count_clients(ClientWrites::new(1, 1));
    dev.volume.tag_client(0, 0);
    body.offer(&mut dev, 40_960);
    assert!(body.fill.tag_writes(&mut dev.volume, 0));
    body.offer(&mut dev, LEN);
    end_all(&storage, &mut dev, &open[0]);
    let taken = (body.fill).receive(&mut dev.volume, &[], &mut ample_io());
    assert_eq!(taken, Ok(0));
    assert_eq!(body.spans(&storage, &dev.control), ONE);
    assert_eq!(
        dev.volume.writes_of(0),
        1,
        "one place of its client's share"
    );
    assert_eq!(ahead.spans(&storage, &dev.control), [(0, 32_768)]);
    for small in &open[1..] {
        end_all(&storage, &mut dev, small);
    }
    settle(&mut dev.volume, &dev.control);
    for body in [&ahead, &body] {
        assert!(body.stands_whole(&storage, &dev), "body {}", body.name);
    }
}

/// The count is read as the body's second 32,768 bytes begin. Places that come free or go behind that change nothing, and
/// no more do the turns that begin so for a time.
#[test]
fn a_body_keeps_the_form_that_it_read_while_the_free_places_change_behind_it() {
    for (free, ends, form) in [(4, 40, &ONE[..]), (5, 0, &FOUR)] {
        let row = format!("{free} free, {ends} ends behind the reading");
        let (storage, arena) = (storage_of(FAST), arena());
        let mut dev = device(&storage, &arena);
        dev.volume.bound_open_writes(52);
        let mut open = small_writes_open(&storage, &mut dev, 2..54 - free);
        for body in &open {
            for (token, _) in body.sent(&storage, &dev.control) {
                dev.control.hold(token);
            }
        }
        turns(&mut dev, 0, FULL_FROM_US);
        let mut body = Body::lent(&storage, &arena, 1);
        body.offer(&mut dev, 40_960);
        for small in &open[..ends] {
            end_all(&storage, &mut dev, small);
        }
        if ends == 0 {
            open.extend(small_writes_open(&storage, &mut dev, 54 - free..55 - free));
        }
        let now = u32::from(free) + ends as u32 - u32::from(ends == 0);
        assert_eq!(dev.volume.write_room(), now, "{row}: premise");
        turns(&mut dev, FULL_FROM_US, FULL_FROM_US + 2 * FULL_MOST_US);
        body.offer(&mut dev, LEN);
        assert_eq!(body.spans(&storage, &dev.control), form, "{row}");
        for small in &open {
            end_all(&storage, &mut dev, small);
        }
        settle(&mut dev.volume, &dev.control);
        assert!(body.stands_whole(&storage, &dev), "{row}");
    }
}

#[test]
fn a_body_in_one_command_that_the_drive_breaks_ends_its_fill_as_failed() {
    let (storage, arena) = (storage_of(FAST), arena());
    let mut dev = device(&storage, &arena);
    dev.volume.bound_open_writes(52);
    let open = small_writes_open(&storage, &mut dev, 2..53);
    turns(&mut dev, 0, FULL_FROM_US);
    let body = Body::whole(&storage, &arena, &mut dev, 1);
    let sent = body.sent(&storage, &dev.control);
    assert_eq!(body.spans(&storage, &dev.control), ONE, "premise");
    dev.control.fault(sent[0].0, BROKEN);
    settle(&mut dev.volume, &dev.control);
    let progress = body.fill.progress(&dev.volume);
    assert_eq!(
        (
            progress.failed,
            progress.outstanding_commands,
            progress.completed_units
        ),
        (true, 0, 0)
    );
    assert!(!body.fill.is_ready(&dev.volume));
    let refused = (body.fill).publish(&mut dev.volume, u64::MAX, 4, &mut budget());
    assert_eq!(refused.err(), Some(FillPublishError::Incomplete));
    assert!(is_missing(&storage, 1), "a failed body is not published");
    drop(open);
}
