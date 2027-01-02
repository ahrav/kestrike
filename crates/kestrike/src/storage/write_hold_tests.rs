use super::FillReserveError;
use super::budget::WorkBudget;
use super::device::sim::{Fault, QuiesceMode, Unwind};
use super::device::{DeviceStatus, IO_UNIT, RefusalReason, SubmitRefusal};
use super::extent::{HOLD_LIMIT, hold_unit_limit};
use super::owner::Storage;
use super::owner_fixture::{fill_holds, held_units, largest_charge, write_holds, write_tokens};
use super::publish_tests::key;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::volume_fixture::{BUFFER, Device, ample_io, arena_with, settle, step};
use super::writable_tests::{bytes, reserve, wide_config, wide_from, wide_over};
use crate::failover::evidence::RESERVATION_CONFLICT;

#[derive(Debug, Clone, Copy)]
enum End {
    Fault(Fault),
    Written,
    Quiesced,
    Unwound,
}

const EIO: DeviceStatus = DeviceStatus::Kernel(-5);

/// `REFUSED` models a permanent `InvalidRange` refusal for the submitted command.
const REFUSED: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::InvalidRange,
    code: None,
};

fn free_units(storage: &Storage<TestPlatform>) -> u64 {
    let ledger = (storage.pool_report()).and_then(|report| report.ledger);
    (ledger.expect("a live storage").raw.free / IO_UNIT) as u64
}

fn ended_fill<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
    body: usize,
    end: End,
) -> ((u64, u64), usize) {
    let mut fill = reserve(storage, &key(n), 0, body).expect("premise: the reservation");
    let (start, len) = held_units(storage, fill.id());
    let slot = fill.id().slot_index();
    let cursor = dev.control.logged();
    let payload = bytes(body, u64::from(n));
    if let End::Unwound = end {
        dev.control.unwind_next(Some(Unwind::Submit));
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            fill.receive(&mut dev.volume, &payload, &mut ample_io())
        }))
        .is_err();
        dev.control.unwind_next(None);
        assert!(unwound, "premise: the first submit unwound");
    } else {
        assert_eq!(
            fill.receive(&mut dev.volume, &payload, &mut ample_io()),
            Ok(body),
            "premise: the fill takes its whole payload"
        );
        let first = super::owner_fixture::writes_logged_from(&dev.control, cursor)[0];
        match end {
            End::Fault(fault) => dev.control.fault(first, fault),
            End::Quiesced => dev.control.hold(first),
            End::Written | End::Unwound => {}
        }
    }
    if let End::Quiesced = end {
        let mut out = Vec::with_capacity(16);
        for _ in 0..64 {
            if fill.progress(&dev.volume).outstanding_commands == 1 {
                break;
            }
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
        }
        assert_eq!(
            fill.progress(&dev.volume).outstanding_commands,
            1,
            "premise: the held command alone is outstanding"
        );
    } else {
        settle(&mut dev.volume, &dev.control);
    }
    fill.abort();
    if matches!(end, End::Quiesced | End::Unwound) {
        dev.control.set_quiesce(QuiesceMode::Reset);
        let _ = dev.volume.close();
        settle(&mut dev.volume, &dev.control);
    }
    let reclaimed = storage
        .service(&mut WorkBudget::new(1 << 12))
        .expect("premise: service runs")
        .reclaimed_bytes;
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).expect("a slot").0,
        SlotState::Free,
        "premise: service returned the slot of the {end:?} fill"
    );
    super::attempt_tests::service(storage);
    ((start, u64::from(len)), reclaimed)
}

fn taken_units(storage: &Storage<TestPlatform>, (start, len): (u64, u64)) -> u64 {
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.lock().expect("the pool gate");
    let free = (access.tables().extents()).free_in(start, len as u32);
    access.release();
    len - u64::from(free.count_ones())
}

fn kept_and_stopped(storage: &Storage<TestPlatform>, kept: &[(u64, u64)], case: &str) {
    let report = storage.pool_report().expect("a live storage");
    let units = kept.iter().map(|extent| extent.1).sum();
    assert_eq!(
        (report.holds_refused, report.kept_units),
        (kept.len() as u64, units),
        "{case}: the pool counts each kept extent and its units"
    );
    let taken = kept.iter().map(|&extent| taken_units(storage, extent));
    assert_eq!(taken.sum::<u64>(), units, "{case}: {kept:?} stay taken");
    assert_eq!(
        reserve(storage, &key(250), 0, 1).err(),
        Some(FillReserveError::WritesFailed),
        "{case}: the smallest fill is refused with {} units free",
        free_units(storage)
    );
}

#[test]
fn each_write_terminal_holds_or_returns_its_fill_s_extent() {
    let deposed = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
    for (name, end, held) in [
        ("device", End::Fault(Fault::Status(EIO)), true),
        ("short", End::Fault(Fault::Short { units: 1 }), true),
        ("deposed", End::Fault(Fault::Status(deposed)), false),
        ("written", End::Written, false),
        ("quiesced", End::Quiesced, false),
        ("unwound", End::Unwound, false),
    ] {
        let storage = wide_over(2, 8, 256);
        let buffers = arena_with(4, 9);
        let mut dev = Device::new(&storage, &buffers);
        let free = free_units(&storage);
        let body = 2 * super::volume_fixture::BUFFER as usize + 1000;
        let (extent, reclaimed) = ended_fill(&storage, &mut dev, 1, body, end);
        let holds = write_holds(&storage);
        if held {
            assert_eq!(holds, (vec![extent], extent.1), "{name}");
            assert_eq!(free_units(&storage), free - extent.1, "{name}");
            assert_eq!(reclaimed, 0, "{name}: a held extent frees no byte");
        } else {
            assert_eq!(holds, (Vec::new(), 0), "{name}");
            assert_eq!(free_units(&storage), free, "{name}");
            assert_eq!(reclaimed, extent.1 as usize * IO_UNIT, "{name}");
        }
        assert_eq!(holds_refused(&storage), 0, "{name}: no hold was refused");
        let mut holdings = super::conservation::Holdings::default();
        storage.holdings_into(&mut holdings);
        assert_eq!(holdings.judge(&[]), Ok(()), "{name}");
    }
}

#[test]
fn the_first_failed_fill_past_either_cap_keeps_its_extent_and_stops_fills() {
    for (units, cap, apart) in [(2048, 64, true), (64, 4, false)] {
        let mut config = wide_config(8, units);
        config.volume = crate::storage::test_volume(units * IO_UNIT, 80);
        let storage = wide_from(2, &config);
        let buffers = arena_with(4, 9);
        let (volume, control) =
            super::volume_fixture::attach_sized(&storage, &buffers, 8, BUFFER, 16 << 20)
                .expect("premise: the device holds the volume");
        let mut dev = Device { volume, control };
        let mut free = free_units(&storage);
        let mut between = Vec::new();
        let mut extents: Vec<(u64, u64)> = Vec::new();
        for n in 1..=cap + 1 {
            extents.push(ended_fill(&storage, &mut dev, n, 100, End::Fault(Fault::Status(EIO))).0);
            if apart && n <= cap {
                let spacer = storage.reserve(Some(0), Some(100), &mut WorkBudget::new(1 << 12));
                between.push(spacer.expect("premise: the spacer"));
                free -= 1;
            }
        }
        assert!(
            extents.iter().all(|extent| extent.1 == 1),
            "premise: each fill takes one unit"
        );
        let (held, kept) = extents.split_at(usize::from(cap));
        let held = match apart {
            true => held.to_vec(),
            false => vec![(0, u64::from(cap))],
        };
        assert_eq!(
            write_holds(&storage),
            (held, u64::from(cap)),
            "{units}: the first {cap} failed fills hold their extents"
        );
        assert_eq!(free_units(&storage), free - u64::from(cap) - 1, "{units}");
        kept_and_stopped(&storage, kept, &format!("{units} units"));
        let mut holdings = super::conservation::Holdings::default();
        storage.holdings_into(&mut holdings);
        assert_eq!(holdings.judge(&[]), Ok(()), "{units}");
    }
}

#[test]
fn no_later_fill_takes_a_failed_fill_s_extent_whether_the_hold_set_has_room_or_none() {
    let body = 2 * super::volume_fixture::BUFFER as usize + 1000;
    for full in [false, true] {
        let storage = wide_over(2, 8, 256);
        let buffers = arena_with(4, 9);
        let mut dev = Device::new(&storage, &buffers);
        if full {
            fill_holds(&storage, HOLD_LIMIT);
        }
        let (failed, _) = ended_fill(&storage, &mut dev, 1, body, End::Fault(Fault::Status(EIO)));
        if full {
            kept_and_stopped(&storage, &[failed], "a full hold set");
            continue;
        }
        let next = reserve(&storage, &key(2), 0, body).expect("premise: the reservation");
        let (start, len) = held_units(&storage, next.id());
        assert!(
            start >= failed.0 + failed.1 || start + u64::from(len) <= failed.0,
            "the next fill of the failed fill's size shares no unit with {failed:?}: {start} {len}"
        );
        next.abort();
    }
}

fn freed_for_the_next_fill(
    storage: &Storage<TestPlatform>,
    (free, body): (u64, usize),
    extents: &[(u64, u64)],
    case: &str,
) {
    let mut budget = WorkBudget::new(1 << 12);
    let _ = storage.service(&mut budget).expect("service runs");
    super::attempt_tests::service(storage);
    assert_eq!(write_holds(storage), (Vec::new(), 0), "{case}");
    assert_eq!(free_units(storage), free, "{case}");
    let mut next = Vec::new();
    for (n, extent) in extents.iter().enumerate() {
        let fill = reserve(storage, &key(8 + n as u8), 0, body).expect("premise: the reservation");
        let (start, len) = held_units(storage, fill.id());
        assert_eq!(
            (start, u64::from(len)),
            *extent,
            "{case}: the next fill of the failed fill's size takes its extent"
        );
        next.push(fill);
    }
    for fill in next {
        fill.abort();
    }
}

/// The device refuses the command at submission, so service returns the aborted fill's extent to the free set.
/// At `write_join` 0, the device refuses the fill's first command or accepts the first and refuses the second.
/// At 16,384 the device refuses one run of two fills, and the refusal fails both fills.
#[test]
fn a_refused_submit_fails_the_fill_and_frees_its_extent_for_the_next_fill() {
    let body = 2 * BUFFER as usize + 1000;
    for accepted in [0, 1] {
        let case = format!("a write refused behind {accepted} accepted");
        let storage = wide_over(2, 8, 256);
        let buffers = arena_with(4, 9);
        let mut dev = Device::new(&storage, &buffers);
        let free = free_units(&storage);
        let mut fill = reserve(&storage, &key(1), 0, body).expect("premise: the reservation");
        let (start, len) = held_units(&storage, fill.id());
        let payload = bytes(body, 1);
        let mut taken = 0;
        while write_tokens(&dev.control).len() < accepted {
            let piece = &payload[taken..taken + 1024];
            taken += (fill.receive(&mut dev.volume, piece, &mut ample_io())).expect("premise");
        }
        dev.control.refuse_next(REFUSED);
        let rest = fill.receive(&mut dev.volume, &payload[taken..], &mut ample_io());
        assert!(
            rest.is_ok() && fill.submit_refused() && !fill.is_ready(&dev.volume),
            "{case}: premise: the device refused the fill's next command: {rest:?}"
        );
        assert_eq!(
            write_tokens(&dev.control).len(),
            accepted,
            "{case}: premise"
        );
        settle(&mut dev.volume, &dev.control);
        fill.abort();
        let extents = [(start, u64::from(len))];
        freed_for_the_next_fill(&storage, (free, body), &extents, &case);
    }
    let mut config = wide_config(8, 256);
    config.volume.write_join = 16_384;
    let storage = wide_from(2, &config);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let free = free_units(&storage);
    let mut fills = Vec::new();
    for n in 1..=2 {
        let mut fill = reserve(&storage, &key(n), 0, 100).expect("premise: the reservation");
        let (start, len) = held_units(&storage, fill.id());
        let taken = fill.receive(&mut dev.volume, &bytes(100, u64::from(n)), &mut ample_io());
        assert_eq!(taken, Ok(100), "premise: fill {n} joins the run");
        fills.push((fill, (start, u64::from(len))));
    }
    let refused = dev.volume.report().writes_refused;
    dev.control.refuse_next(REFUSED);
    settle(&mut dev.volume, &dev.control);
    assert_eq!(
        (
            write_tokens(&dev.control).len(),
            dev.volume.report().writes_refused - refused
        ),
        (0, 1),
        "premise: the device refused the one command of both fills and wrote nothing"
    );
    let mut extents = Vec::new();
    for (fill, extent) in fills {
        assert!(
            fill.flush_refusal(&dev.volume).is_some() && fill.terminal_failed(&dev.volume),
            "premise: the refused run failed the fill and set its set's failure flag"
        );
        fill.abort();
        extents.push(extent);
    }
    freed_for_the_next_fill(
        &storage,
        (free, 100),
        &extents,
        "a refused run of two fills",
    );
}

/// One payload write leaves in three parts, and the first posts an error. The device takes the third part or refuses
/// it, and either way bytes of the first can still land, so the fill's place is held and the next fill lies elsewhere.
#[test]
fn a_fill_whose_first_part_posts_an_error_keeps_its_place_also_where_a_later_part_was_refused() {
    let body = 2 * IO_UNIT + 100;
    for refused in [false, true] {
        let storage = wide_over(2, 8, 256);
        let buffers = arena_with(4, 9);
        let mut dev = Device::new(&storage, &buffers);
        dev.control.set_part(IO_UNIT as u32);
        if refused {
            let full = SubmitRefusal {
                reason: RefusalReason::QueueFull,
                code: None,
            };
            dev.control.refuse_part(2, full);
        }
        let mut fill = reserve(&storage, &key(1), 0, body).expect("premise: the reservation");
        let (start, len) = held_units(&storage, fill.id());
        assert_eq!(len, 3, "premise: the fill takes three units");
        let taken = fill.receive(&mut dev.volume, &bytes(body, 1), &mut ample_io());
        assert_eq!(taken, Ok(body), "premise: the fill takes its whole payload");
        let parts = dev.control.long_parts();
        let counts: Vec<_> = parts.iter().map(Vec::len).collect();
        assert_eq!(
            counts,
            [if refused { 2 } else { 3 }],
            "premise: one write, and the parts of it that the device took"
        );
        dev.control.fault(parts[0][0], Fault::Status(EIO));
        settle(&mut dev.volume, &dev.control);
        fill.abort();
        let _ = storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
        assert_eq!(
            write_holds(&storage),
            (vec![(start, 3)], 3),
            "refused {refused}: the place of the failed fill"
        );
        let next = reserve(&storage, &key(2), 0, body).expect("premise: room for the next fill");
        let (next_start, next_len) = held_units(&storage, next.id());
        assert!(
            next_start + u64::from(next_len) <= start || start + 3 <= next_start,
            "refused {refused}: the next fill takes ({next_start}, {next_len}) of ({start}, 3)"
        );
        next.abort();
    }
}

#[test]
fn a_hold_that_would_take_the_largest_record_s_room_above_the_clean_reserve_keeps_its_extent() {
    let units = 256;
    let mut config = wide_config(8, units);
    let largest = largest_charge(&config);
    config.volume.reserve_units = units as u64 - largest;
    let storage = wide_from(2, &config);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let free = free_units(&storage);
    assert_eq!(
        free,
        config.volume.reserve_units + largest,
        "premise: the empty volume holds the clean reserve and the largest record and no unit more"
    );
    let (extent, _) = ended_fill(&storage, &mut dev, 1, 100, End::Fault(Fault::Status(EIO)));
    assert!(
        extent.1 <= hold_unit_limit(units as u64),
        "premise: the caps admit the failed fill's extent"
    );
    assert_eq!(write_holds(&storage), (Vec::new(), 0));
    assert_eq!(free_units(&storage), free - extent.1);
    kept_and_stopped(&storage, &[extent], "the free floor");
}

#[test]
fn a_hold_that_would_split_the_largest_record_s_room_keeps_its_extent() {
    let charge = largest_charge(&wide_config(8, 256)) as usize;
    let units = 2 * charge - 1;
    let config = wide_config(8, units);
    assert!(
        config.volume.maintenance.is_none(),
        "premise: the storage has no watermark"
    );
    for split in [true, false] {
        let storage = wide_from(2, &config);
        let buffers = arena_with(4, 9);
        let mut dev = Device::new(&storage, &buffers);
        let before = (split.then(|| charge - 1)).map(|len| {
            let body = (len - 1) * IO_UNIT + 100;
            let fill = reserve(&storage, &key(7), 0, body).expect("premise: the reservation");
            assert_eq!(held_units(&storage, fill.id()), (0, len as u32), "premise");
            fill
        });
        let (extent, _) = ended_fill(&storage, &mut dev, 1, 100, End::Fault(Fault::Status(EIO)));
        let start = if split { charge as u64 - 1 } else { 0 };
        assert_eq!(
            extent,
            (start, 1),
            "premise: the failed fill's unit leaves gaps of {start} and {} units",
            units as u64 - start - 1
        );
        assert!(
            hold_unit_limit(units as u64) >= 1
                && units as u64 > config.volume.reserve_units + charge as u64,
            "premise: the caps and the free term admit the hold"
        );
        if let Some(fill) = before {
            fill.abort();
        }
        let held = if split { Vec::new() } else { vec![extent] };
        assert_eq!(write_holds(&storage).0, held, "split {split}");
        if split {
            kept_and_stopped(&storage, &[extent], "the placeable floor");
            continue;
        }
        let fit = reserve(&storage, &key(2), 64, 3 * BUFFER as usize);
        assert!(
            fit.is_ok(),
            "split {split}: the largest record still reserves: {:?}",
            fit.err()
        );
    }
}

#[test]
fn a_failed_run_holds_every_member_s_extent_in_one_entry() {
    use super::volume_fixture::{DEPTH, OfKind, attach_sized, maintenance_len, pools_on};
    for (members, last_first, best_fit) in [
        (64usize, false, false),
        (65, false, false),
        (65, true, false),
        (70, false, false),
        (64, false, true),
        (65, false, true),
    ] {
        let case = format!(
            "a run of {members} members, the last served first: {last_first}, best fit: {best_fit}"
        );
        let units = 2048;
        let join = (members * IO_UNIT) as u32;
        let buffer = join.next_power_of_two();
        let mut config = wide_config(8, units);
        config.volume = crate::storage::test_volume(units * IO_UNIT, members + 3);
        config.volume.write_join = join;
        config.volume.best_fit = best_fit;
        config.lease_limit = 2 * (members + 3);
        let (limits, fill_records) = ([members + 3], [members + 1]);
        let index = crate::index::IndexConfig {
            fills: &fill_records,
            ..super::publish_tests::index_config(&limits, (1, 1), 1)
        };
        let platform = TestPlatform::heap(super::publish_tests::PAGE);
        let storage = super::publish_tests::storage_from(&config, &index, platform);
        storage.platform.ticks(&[Some(1)]);
        let buffers = pools_on(
            TestPlatform::heap(4096),
            (4, BUFFER),
            (members as u32 + 3, buffer),
            maintenance_len(),
        );
        let _hdd = OfKind::hold(|facts| facts.kind = crate::bind::DeviceKind::Hdd);
        let (volume, control) = attach_sized(&storage, &buffers, DEPTH, buffer, 16 << 20)
            .expect("premise: the device holds the volume and admits the join");
        let mut dev = Device { volume, control };
        assert!(
            hold_unit_limit(units as u64) > members as u64,
            "premise: the unit cap admits every member's unit"
        );
        let free = free_units(&storage);
        let mut fills = Vec::new();
        for n in 1..=members {
            let mut fill =
                reserve(&storage, &key(n as u8), 0, 100).expect("premise: the reservation");
            assert_eq!(
                held_units(&storage, fill.id()),
                (n as u64 - 1, 1),
                "{case}: premise: the fills take adjoining units"
            );
            let taken = fill.receive(&mut dev.volume, &bytes(100, n as u64), &mut ample_io());
            assert_eq!(taken, Ok(100), "{case}: premise: fill {n} joins the run");
            fills.push(fill);
        }
        let mut out = Vec::with_capacity(16);
        step(&mut dev.volume, &dev.control, &mut out);
        let tokens = write_tokens(&dev.control);
        assert_eq!(
            tokens.len(),
            1,
            "{case}: premise: one command carries every member"
        );
        dev.control.fault(tokens[0], Fault::Status(EIO));
        settle(&mut dev.volume, &dev.control);
        if last_first {
            let last = fills.pop().expect("premise: the run holds a last member");
            let slot = last.id().slot_index();
            last.abort();
            let _ = storage.service(&mut WorkBudget::new(1 << 12));
            super::attempt_tests::service(&storage);
            assert_eq!(
                storage.slot_state(SlotIndex(slot)).expect("a slot").0,
                SlotState::Free,
                "{case}: premise: service returned the last member's slot ahead of the others"
            );
            let probe = reserve(&storage, &key(201), 0, 100).expect("premise: the reservation");
            assert_ne!(
                held_units(&storage, probe.id()),
                (64, 1),
                "{case}: a reservation takes no unit of the last member's extent"
            );
            assert_eq!(
                write_holds(&storage),
                (vec![(64, 1)], 1),
                "{case}: the hold set holds the last member's extent"
            );
            probe.abort();
        }
        let report = dev.volume.report();
        assert_eq!(
            (
                report.writes_submitted,
                report.write_members,
                report.writes_done,
                report.writes_failed
            ),
            (1, members as u64, 0, 1),
            "{case}: one command of every member failed and none was written"
        );
        for fill in fills {
            assert!(
                fill.terminal_failed(&dev.volume) && !fill.is_ready(&dev.volume),
                "{case}: the failed command fails every member's fill and acknowledges none"
            );
            fill.abort();
        }
        for _ in 0..members {
            let _ = storage.service(&mut WorkBudget::new(1 << 12));
            super::attempt_tests::service(&storage);
        }
        assert_eq!(
            write_holds(&storage),
            (vec![(0, members as u64)], members as u64),
            "{case}: the hold set holds every member's extent in one entry"
        );
        assert_eq!(free_units(&storage), free - members as u64, "{case}");
        let mut next = reserve(&storage, &key(200), 0, 100).expect("premise: the reservation");
        let taken = held_units(&storage, next.id());
        assert_eq!(
            taken,
            (members as u64, 1),
            "{case}: the next fill takes the first unit behind the held run"
        );
        assert_eq!(
            next.receive(&mut dev.volume, &bytes(100, 200), &mut ample_io()),
            Ok(100)
        );
        settle(&mut dev.volume, &dev.control);
        assert!(
            next.is_ready(&dev.volume),
            "{case}: the device acknowledges the next fill's write"
        );
        next.abort();
    }
}

#[test]
fn a_hold_that_would_take_the_placeable_units_below_the_watermark_keeps_its_extent() {
    let charge = largest_charge(&wide_config(8, 256)) as usize;
    let units = 256 / charge * charge;
    let mut config = wide_config(8, units);
    config.volume.maintenance = Some(super::VolumeWatermarks {
        low_units: units as u64,
        min_free_slots: 1,
        retired_units: charge as u64,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    });
    let storage = wide_from(2, &config);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let empty = storage.domain_report().expect("a watched storage");
    assert_eq!(
        (empty.placeable_units, empty.low_units),
        (units as u64, units as u64),
        "premise: the watermark is the empty volume's placeable units, so any hold takes them below it"
    );
    let (extent, _) = ended_fill(&storage, &mut dev, 1, 100, End::Fault(Fault::Status(EIO)));
    assert!(
        extent.1 <= hold_unit_limit(units as u64),
        "premise: the caps admit the failed fill's extent"
    );
    assert_eq!(write_holds(&storage), (Vec::new(), 0));
    kept_and_stopped(&storage, &[extent], "the watermark's floor");
}

#[test]
fn failed_fills_of_one_extent_record_no_range_and_each_is_held_on_its_mark() {
    use super::failed_writes::FAILED_WRITE_LIMIT;
    let body = 2 * BUFFER as usize + 1000;
    let fills = FAILED_WRITE_LIMIT / 3 + 2;
    assert!(
        3 * (fills - 1) >= FAILED_WRITE_LIMIT,
        "premise: the fills ahead of the last fail as many commands as the table holds ranges"
    );
    let units = 4096;
    let mut config = wide_config(8, units);
    config.volume = crate::storage::test_volume(units * IO_UNIT, fills + 1);
    config.lease_limit = 2 * (fills + 1);
    let (limits, fill_records) = ([fills + 1], [fills + 1]);
    let index = crate::index::IndexConfig {
        fills: &fill_records,
        ..super::publish_tests::index_config(&limits, (1, 1), 1)
    };
    let platform = TestPlatform::heap(super::publish_tests::PAGE);
    let storage = super::publish_tests::storage_from(&config, &index, platform);
    storage.platform.ticks(&[Some(1)]);
    let buffers = arena_with(4, fills as u32 + 2);
    let (volume, control) =
        super::volume_fixture::attach_sized(&storage, &buffers, 8, BUFFER, 32 << 20)
            .expect("premise: the device holds the volume");
    let mut dev = Device { volume, control };
    let free = free_units(&storage);
    let mut extents = Vec::new();
    for n in 1..=fills as u8 {
        let mut fill = reserve(&storage, &key(n), 0, body).expect("premise: the reservation");
        let (start, len) = held_units(&storage, fill.id());
        let cursor = dev.control.logged();
        assert_eq!(
            fill.receive(&mut dev.volume, &bytes(body, u64::from(n)), &mut ample_io()),
            Ok(body),
            "premise: fill {n} takes its whole payload"
        );
        let commands = super::owner_fixture::writes_logged_from(&dev.control, cursor);
        assert_eq!(commands.len(), 3, "premise: fill {n} writes three commands");
        for command in commands {
            dev.control.fault(command, Fault::Status(EIO));
        }
        settle(&mut dev.volume, &dev.control);
        assert!(
            fill.terminal_failed(&dev.volume),
            "premise: the device failed fill {n}"
        );
        fill.abort();
        extents.push((start, u64::from(len)));
    }
    let pool = storage.live_pool().expect("a live storage");
    for &(start, len) in &extents {
        let extent = super::extent::ExtentLocator::new(start, len as u32).expect("a locator");
        assert!(
            !pool.failed_writes.take(extent),
            "a failed command of a fill of one extent records no range: {extent:?}"
        );
    }
    for _ in 0..fills {
        let _ = storage.service(&mut WorkBudget::new(1 << 12));
        super::attempt_tests::service(&storage);
    }
    let total: u64 = extents.iter().map(|extent| extent.1).sum();
    assert!(
        fills < HOLD_LIMIT && total <= hold_unit_limit(units as u64),
        "premise: both caps admit every fill's extent"
    );
    let (mut holds, held) = write_holds(&storage);
    holds.sort_unstable();
    assert_eq!(
        (holds, held),
        (vec![(extents[0].0, total)], total),
        "the hold set holds the extents of the failed fills, which adjoin, as one run"
    );
    assert_eq!(free_units(&storage), free - total);
    let mut holdings = super::conservation::Holdings::default();
    storage.holdings_into(&mut holdings);
    assert_eq!(holdings.judge(&[]), Ok(()));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bound {
    /// `ahead` counts the failed one-unit fills that precede the fill under test.
    Entries {
        ahead: u8,
    },
    FreeFloor,
    PlaceableFloor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Late {
    Whole,
    FirstSector,
    BehindFirstSector,
    OverNeighbour,
}

const SECTOR: usize = 512;

fn config_under(bound: Bound) -> super::StorageConfig {
    let charge = largest_charge(&wide_config(8, 256)) as usize;
    match bound {
        Bound::Entries { .. } => wide_config(8, 2048),
        Bound::FreeFloor => {
            let mut config = wide_config(8, 256);
            config.volume.reserve_units = 256 - charge as u64;
            config
        }
        Bound::PlaceableFloor => wide_config(8, 2 * charge - 1),
    }
}

fn holds_refused(storage: &Storage<TestPlatform>) -> u64 {
    storage.pool_report().expect("a live storage").holds_refused
}

#[test]
fn late_bytes_of_a_failed_fill_land_on_a_place_that_no_object_holds() {
    use super::device::sim::Attempt;
    use super::publish_tests::{TRIES, budget};
    use super::volume::ReadStatus;
    use super::volume_fixture::{attach_sized, read_back};
    const FAILED: u8 = 65;
    const BODY: usize = 3000;
    let full = Bound::Entries { ahead: 64 };
    let rows = [
        (Bound::Entries { ahead: 63 }, Late::Whole, false),
        (full, Late::Whole, false),
        (full, Late::Whole, true),
        (Bound::FreeFloor, Late::Whole, false),
        (Bound::FreeFloor, Late::Whole, true),
        (Bound::FreeFloor, Late::FirstSector, false),
        (Bound::FreeFloor, Late::BehindFirstSector, false),
        (Bound::FreeFloor, Late::OverNeighbour, false),
        (Bound::PlaceableFloor, Late::Whole, false),
        (Bound::PlaceableFloor, Late::FirstSector, false),
        (Bound::PlaceableFloor, Late::BehindFirstSector, false),
        (Bound::PlaceableFloor, Late::OverNeighbour, false),
    ];
    for (bound, late, same_key) in rows {
        let case = format!("{bound:?}, {late:?}, same key {same_key}");
        let config = config_under(bound);
        let storage = wide_from(3, &config);
        let buffers = arena_with(4, 9);
        let (volume, control) = attach_sized(&storage, &buffers, 8, BUFFER, 16 << 20)
            .expect("premise: the device holds the volume");
        let mut dev = Device { volume, control };
        let len = match bound {
            Bound::PlaceableFloor => largest_charge(&config) as usize - 1,
            Bound::Entries { .. } | Bound::FreeFloor => 1,
        };
        let near = bytes((len - 1) * IO_UNIT + 100, 7);
        let mut fill = reserve(&storage, &key(7), 0, near.len()).expect("premise: the reservation");
        assert_eq!(
            held_units(&storage, fill.id()),
            (0, len as u32),
            "{case}: premise"
        );
        dev.fill(&mut fill, &near);
        let near_lease = fill
            .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .expect("premise: the object ahead is published");
        if let Bound::Entries { ahead } = bound {
            fill_holds(&storage, usize::from(ahead));
        }
        let held = write_holds(&storage).1;
        let units = if late == Late::OverNeighbour { 2 } else { 1 };
        dev.control.record_attempts();
        let end = End::Fault(Fault::LandedStatus(EIO));
        let (failed, _) = ended_fill(
            &storage,
            &mut dev,
            FAILED,
            (units - 1) * IO_UNIT + BODY,
            end,
        );
        let [stale] = &dev.control.attempts()[..] else {
            panic!("{case}: premise: the failed command alone moved bytes");
        };
        assert_eq!(
            (failed.1, stale.bytes.len()),
            (units as u64, units * IO_UNIT),
            "{case}: premise: one command wrote every unit of the failed fill's extent"
        );
        let recorded = bound == Bound::Entries { ahead: 63 };
        assert_eq!(
            write_holds(&storage).1,
            held + u64::from(recorded),
            "{case}: the held units behind the failed fill"
        );
        let mut objects = vec![(near_lease, near)];
        let next = key(if same_key { FAILED } else { 99 });
        if recorded {
            let payload = bytes(BODY, 1_000);
            let mut fill = reserve(&storage, &next, 0, BODY).expect("premise: the reservation");
            dev.fill(&mut fill, &payload);
            let lease = fill
                .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                .expect("premise: the object is published");
            objects.push((lease, payload));
        } else {
            kept_and_stopped(&storage, &[failed], &case);
            assert_eq!(
                reserve(&storage, &next, 0, BODY).err(),
                Some(FillReserveError::WritesFailed),
                "{case}"
            );
        }
        assert_eq!(
            taken_units(&storage, failed),
            failed.1,
            "{case}: the failed fill's place stays taken"
        );
        for (lease, _) in &objects {
            let (start, len) = held_units(&storage, lease.id());
            assert!(
                start + u64::from(len) <= failed.0 || failed.0 + failed.1 <= start,
                "{case}: no object holds a unit of the failed fill's place {failed:?}"
            );
        }
        let (start, bytes) = match late {
            Late::Whole | Late::OverNeighbour => (stale.start, &stale.bytes[..]),
            Late::FirstSector => (stale.start, &stale.bytes[..SECTOR]),
            Late::BehindFirstSector => (stale.start + SECTOR as u64, &stale.bytes[SECTOR..]),
        };
        assert!(!dev.control.stopped(), "{case}: the device was not stopped");
        dev.control.land_attempt(&Attempt {
            start,
            bytes: bytes.to_vec(),
        });
        for (at, (lease, payload)) in objects.iter().enumerate() {
            let read = read_back(&mut dev.volume, &dev.control, lease);
            assert_eq!(
                (read.status, &read.bytes),
                (ReadStatus::Complete, payload),
                "{case}: object {at} reads whole behind the late bytes"
            );
        }
    }
}

#[test]
fn failures_that_end_together_past_a_full_hold_set_keep_every_extent() {
    const FILLS: usize = 6;
    let storage = wide_over(FILLS + 2, FILLS + 2, 256);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    fill_holds(&storage, HOLD_LIMIT);
    let free = free_units(&storage);
    let (mut fills, mut extents) = (Vec::new(), Vec::new());
    for n in 1..=FILLS as u8 {
        let cursor = dev.control.logged();
        let mut fill = reserve(&storage, &key(n), 0, 100).expect("premise: the reservation");
        let (start, len) = held_units(&storage, fill.id());
        let taken = fill.receive(&mut dev.volume, &bytes(100, u64::from(n)), &mut ample_io());
        assert_eq!(taken, Ok(100), "premise: fill {n} submits its one write");
        let writes = super::owner_fixture::writes_logged_from(&dev.control, cursor);
        assert_eq!(writes.len(), 1, "premise: fill {n} writes one command");
        dev.control.hold(writes[0]);
        if usize::from(n) < FILLS {
            dev.control.fault(writes[0], Fault::Status(EIO));
        }
        fills.push((fill, writes[0]));
        extents.push((start, u64::from(len)));
    }
    let written = extents.pop().expect("six fills");
    let mut open = Vec::new();
    for (at, (fill, token)) in fills.into_iter().enumerate() {
        if at % 2 == 0 {
            fill.abort();
        } else {
            open.push(fill);
        }
        let _ = storage.service(&mut WorkBudget::new(1 << 12));
        assert_eq!(storage.kept_units(), 0, "premise: write {at} is out");
        dev.control.release(token);
    }
    settle(&mut dev.volume, &dev.control);
    for fill in open {
        fill.abort();
    }
    for _ in 0..FILLS {
        let _ = storage.service(&mut WorkBudget::new(1 << 12));
        super::attempt_tests::service(&storage);
    }
    kept_and_stopped(&storage, &extents, "five failures together");
    assert_eq!(
        (taken_units(&storage, written), free_units(&storage)),
        (0, free - extents.len() as u64),
        "the extent of the one write that succeeded is free again, and no other"
    );
}

#[test]
fn a_stopped_pool_serves_its_objects_removes_one_and_evicts_none_for_headroom() {
    use super::hit_tests::published;
    use super::lookup::LookupError;
    use super::lookup_tests::lookup;
    use super::maintain_tests::{maintain, watermarks};
    let largest = largest_charge(&wide_config(8, 256));
    let units = 3 * largest as usize;
    let mut config = wide_config(8, units);
    config.volume.maintenance = Some(watermarks(2 * largest, 1));
    let storage = wide_from(4, &config);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let older = bytes(300, 1);
    let kept = published(&storage, &mut dev, &key(1), 0, &older);
    let removed = published(&storage, &mut dev, &key(2), 0, &bytes(300, 2));
    let body = 3 * BUFFER as usize;
    let (failed, _) = ended_fill(&storage, &mut dev, 3, body, End::Fault(Fault::Status(EIO)));
    assert!(failed.1 > hold_unit_limit(units as u64), "premise");
    kept_and_stopped(&storage, &[failed], "a stopped pool");
    let read = storage.domain_report().expect("a watched storage");
    assert!(
        read.members == 2 && read.free_units < read.low_units,
        "premise: {read:?}"
    );
    assert_eq!(
        reserve(&storage, &key(1), 0, 300).err(),
        Some(FillReserveError::WritesFailed),
        "a replacement is refused"
    );
    let (older_id, replaced) = (kept.id(), removed.id());
    drop((kept, removed));
    super::attempt_tests::invalidate(&storage, &key(2)).expect("an INVALIDATE is taken");
    for _ in 0..16 {
        let report = maintain(&storage);
        assert_eq!(report.evicted, 0, "{report:?}");
        settle(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        storage.slot_state(replaced.slot()).expect("a slot").0,
        SlotState::Free,
        "service returns the removed object's slot"
    );
    let mut reader = storage.register().expect("a registration");
    assert_eq!(
        lookup(&mut reader, &key(2), 3).err(),
        Some(LookupError::Missing)
    );
    let found = lookup(&mut reader, &key(1), 3).expect("the older object stays");
    assert_eq!(found.id(), older_id);
    assert_eq!(dev.read(&found), older, "the older object reads whole");
    kept_and_stopped(&storage, &[failed], "behind the removal");
}

#[test]
fn an_error_of_the_hold_set_keeps_the_extent_and_stops_fills() {
    use super::extent::{ExtentLocator, HeldPhase};
    let storage = wide_over(4, 8, 256);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let beside = [2, 4].map(|n| reserve(&storage, &key(n), 0, 100).expect("premise: a fill"));
    let mut fill = reserve(&storage, &key(1), 0, 100).expect("premise: the reservation");
    let (start, len) = held_units(&storage, fill.id());
    let taken = fill.receive(&mut dev.volume, &bytes(100, 1), &mut ample_io());
    assert_eq!(taken, Ok(100), "premise: the fill submits its one write");
    dev.control
        .fault(write_tokens(&dev.control)[0], Fault::Status(EIO));
    settle(&mut dev.volume, &dev.control);
    {
        let pool = storage.live_pool().expect("a live storage");
        let mut access = pool.lock().expect("the pool gate");
        let locator = ExtentLocator::new(start, len).expect("a locator");
        (access.tables().extents())
            .release(locator, HeldPhase::Reserved, 0)
            .expect("premise: the extent is held");
        access.release();
    }
    fill.abort();
    let served = storage
        .service(&mut WorkBudget::new(1 << 12))
        .expect("service runs");
    assert_eq!((served.serviced, served.reclaimed_bytes), (1, 0));
    assert_eq!(write_holds(&storage), (Vec::new(), 0));
    super::attempt_tests::service(&storage);
    assert_eq!(storage.kept_units(), u64::from(len));
    assert_eq!(
        reserve(&storage, &key(3), 0, 1).err(),
        Some(FillReserveError::WritesFailed)
    );
    beside.into_iter().for_each(|fill| fill.abort());
    let raw = (storage.pool_report())
        .and_then(|report| report.ledger)
        .expect("a live storage")
        .raw;
    assert_eq!(
        (raw.reserved, raw.resident, raw.retired),
        (0, 0, 0),
        "no phase holds a byte of the kept extent"
    );
}

#[test]
fn a_failed_command_of_four_one_page_fills_keeps_each_page_and_its_late_bytes_reach_no_object() {
    use super::device::sim::Attempt;
    use super::publish_tests::{TRIES, budget};
    use super::volume::ReadStatus;
    use super::volume_fixture::read_back;
    const PAGES: u8 = 4;
    let _nvme = super::failed_read_leaves_tests::held(crate::bind::DeviceKind::Nvme);
    let mut config = wide_config(12, 256);
    (config.volume.write_join, config.volume.best_fit) = (BUFFER, true);
    let storage = wide_from(7, &config);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    dev.control.record_attempts();
    let mut fills = Vec::new();
    for n in 1..=PAGES {
        let mut fill = reserve(&storage, &key(n), 0, 1_000).expect("premise: the reservation");
        let taken = fill.receive(
            &mut dev.volume,
            &bytes(1_000, u64::from(n)),
            &mut ample_io(),
        );
        assert_eq!(taken, Ok(1_000), "premise: fill {n} joins the run");
        fills.push(fill);
    }
    let places: Vec<(u64, u64)> = (fills.iter())
        .map(|fill| held_units(&storage, fill.id()))
        .map(|(start, len)| (start, u64::from(len)))
        .collect();
    dev.volume.flush_writes();
    let [command] = write_tokens(&dev.control)[..] else {
        panic!("premise: one command carries the four pages");
    };
    dev.control.fault(command, Fault::LandedStatus(EIO));
    settle(&mut dev.volume, &dev.control);
    for (fill, n) in fills.into_iter().zip(1..) {
        assert!(fill.progress(&dev.volume).failed, "fill {n}");
        assert!(fill.terminal_failed(&dev.volume), "fill {n}");
        fill.abort();
    }
    let served = storage.service(&mut WorkBudget::new(1 << 12));
    assert_eq!(served.expect("service runs").reclaimed_bytes, 0);
    super::attempt_tests::service(&storage);
    let run = (places[0].0, u64::from(PAGES));
    assert_eq!(write_holds(&storage), (vec![run], u64::from(PAGES)));

    let payload = bytes(1_000, 99);
    let mut fill = reserve(&storage, &key(1), 0, payload.len()).expect("a fill behind the failure");
    dev.fill(&mut fill, &payload);
    let lease = fill
        .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
        .expect("the object is published");
    let (start, _) = held_units(&storage, lease.id());
    assert!(places.iter().all(|place| place.0 != start), "{places:?}");
    let [stale, _] = &dev.control.attempts()[..] else {
        panic!("premise: the failed command and the last fill moved bytes");
    };
    assert_eq!(stale.bytes.len(), usize::from(PAGES) * IO_UNIT);
    dev.control.land_attempt(&Attempt {
        start: stale.start,
        bytes: stale.bytes.clone(),
    });
    let read = read_back(&mut dev.volume, &dev.control, &lease);
    assert_eq!((read.status, read.bytes), (ReadStatus::Complete, payload));
}
