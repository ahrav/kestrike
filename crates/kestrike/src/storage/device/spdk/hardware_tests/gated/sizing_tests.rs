use super::super::cell::owner::{Opened, Shape};
use super::super::cell::sim::Sim;
use super::instants::{Given, Rate};
use super::owner::endpoint;
use super::owner_tests::{Doubled, Run, shape, tenured_by};
use super::sizing::{self, Pattern, Ruled, Wide};
use crate::bind::DeviceKind;
use crate::bind::authority_tests::owner_setup;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{AttachShape, PoolKind, ReservationLimits, ShapeRefusal, Shaped};

/// A volume stated at 16,000 operations and 1,000 MiB a second.
const RATED: Rate = Rate {
    operations: 16_000,
    bytes: 1_048_576_000,
};

fn gated_limits() -> ReservationLimits {
    super::owner::limits().unwrap()
}

fn members(shape: &Shape) -> [u32; 7] {
    let values = shape.values();
    [
        values.read_ops,
        values.read_commands,
        u32::from(values.read_ahead),
        values.buffer_bytes,
        u32::from(values.table_depth),
        values.metadata_commands,
        values.write_join,
    ]
}

fn rated(rate: Rate) -> Given {
    Given {
        rate: Some(rate),
        ..Given::default()
    }
}

/// The figures are worked by hand from the rule's text. The gated limits hold 2 reservation commands and a
/// Report deadline of 1 s. At 16,000 operations and 1,000 MiB a second the volume completes 4,000 commands of
/// 262,144 bytes a second, the lesser of 16,000 and 1,048,576,000 / 262,144, so the Report bound is 2,000
/// commands and the driver's queue of 192 is the table. The host's 64 MiB of response buffers are 256 and its
/// 24 MiB of receive-write buffers 96. An object is one command, so a read holds none ahead and 256 buffers
/// back 128 GETs. Of the 189 slots beside the metadata command and the 2 reservation commands a quarter, 47,
/// stays from the reads, so the reads take 128 and leave 61; the PUTs are 32, the least of 32, half the 96
/// write buffers and 61; the writes take the 61, under the 64 buffers the PUTs leave. The table is
/// 128 + 1 + 2 + 61 = 192. The PUTs write one command each, so 32 writes stand open, and the table reads full
/// at 128 + 32 = 160 pending commands.
///
/// At 300 operations a second the bound is 150: 147 slots beside the three, 36 kept from the reads, 111 reads
/// and GETs, 32 PUTs, 36 writes, a table of 150 that reads full at 143. At 20 operations a second the bound of
/// 10 stands under the kind's table of 16, and the rule refuses the rate.
#[test]
fn the_rule_s_result_at_the_gated_limits_is_worked_by_hand_at_three_rates() {
    let full = sizing::ruled(RATED, gated_limits()).unwrap();
    let expected = Shaped {
        shape: AttachShape {
            read_ops: 128,
            read_commands: 128,
            read_ahead: 0,
            buffer_bytes: 262_144,
            table_depth: 192,
            metadata_commands: 1,
            write_join: 0,
        },
        write_commands: 61,
        read_buffers: 256,
        write_buffers: 96,
        gets: 128,
        puts: 32,
        open_writes: 32,
        maintain: 1,
    };
    assert_eq!(full, expected);
    let ruled = Ruled {
        shaped: full,
        load: 0,
    };
    assert_eq!(ruled.full(), 160);

    let slow = Rate {
        operations: 300,
        ..RATED
    };
    let lower = sizing::ruled(slow, gated_limits()).unwrap();
    assert_eq!(
        (
            lower.shape.table_depth,
            lower.shape.read_commands,
            lower.gets,
            lower.puts,
            lower.write_commands,
            lower.open_writes
        ),
        (150, 111, 111, 32, 36, 32)
    );
    let ruled = Ruled {
        shaped: lower,
        load: 0,
    };
    assert_eq!(ruled.full(), 143);

    let refused = Rate {
        operations: 20,
        ..RATED
    };
    let refusal = format!(
        "{:?}",
        ShapeRefusal::ReportBound {
            bound: 10,
            today: 16
        }
    );
    let why = sizing::ruled(refused, gated_limits()).unwrap_err();
    assert!(why.contains(&refusal), "{why}");
    assert!(
        why.starts_with("KESTRIKE_CELL_VOLUME_IOPS, KESTRIKE_CELL_VOLUME_BYTES_PER_SEC: "),
        "{why}"
    );
}

/// The exercise hands the rule the host's two byte grants as its own figures. The product's start plan holds
/// the same two: for one configuration of one client that states `RATED`, the plan's grant and its result of
/// the rule are the exercise's under that configuration's limits, member for member. A plan that came to
/// grant other bytes would differ in the grant and in the buffer counts.
#[test]
fn the_exercise_s_grant_and_result_are_the_start_plan_s_for_one_configuration_of_the_same_rate() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::bounds::Bounds;
    use crate::host::config::{Client, Config, RESERVATION_COMMANDS};
    use crate::host::duties::Periods;
    use std::net::{Ipv4Addr, SocketAddrV4};
    use std::path::PathBuf;

    let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 100_000, 200_000).unwrap();
    let bounds = Bounds::new(8, 3, 10_000_000, 100_000, 90_000, 1_000).unwrap();
    let periods = Periods::new(&bounds, 50_000, 1_000_000, (5_000, 6_000)).unwrap();
    let config = Config {
        state: PathBuf::from("/"),
        keys: PathBuf::from("/"),
        endpoint: 0,
        port: 4000,
        clients: vec![Client {
            principal: 0,
            address: SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 2), 4100),
        }],
        put: Vec::new(),
        hugepages: PathBuf::from("/dev/hugepages"),
        no_iommu: false,
        limits,
        bounds,
        clock_error_us: 1_000,
        periods,
        volume_bytes: 1 << 30,
        keys_max: 1024,
        object_bytes: 253_888,
        volume_iops: Some(RATED.operations),
        volume_bytes_per_sec: Some(RATED.bytes),
        attachment: InstanceId::new("i-00000000000000000").unwrap(),
    };
    let plan = crate::host::plan::Plan::of(&config, crate::storage::CpuSet::empty(), None)
        .unwrap_or_else(|refused| panic!("the configuration plans: {}", refused.refusal));
    assert_eq!(plan.grant(), sizing::granted(RATED));
    assert_eq!(plan.shaped(), sizing::ruled(RATED, limits).unwrap());
}

/// A tenure under a stated rate takes each count from the rule's result. The figures are those of the first
/// case: an arena of 256 response buffers, 96 receive-write buffers and 16 maintenance buffers of 262,144
/// bytes; an endpoint of 32 PUTs beside 128 read-backed slots, a table of 160; a storage of 128 read
/// operations over 128 read commands; and a storage poll of 192 submits and 192 terminals, the table's depth.
/// The simulated tenure of that shape opens fresh and, behind its clean stop, warm, at a table of 192 slots.
#[test]
fn a_tenure_under_a_stated_rate_takes_its_storage_its_arena_and_its_endpoint_from_the_rule() {
    let roomy = Shape {
        bytes: 1 << 28,
        ..shape()
    };
    let (ruled_shape, ruled) = sizing::ruled_as(roomy.clone(), &rated(RATED)).unwrap();
    let ruled = ruled.expect("a stated rate is ruled");
    assert_eq!(
        members(&ruled_shape),
        [128, 128, 0, 262_144, 192, 1, 0],
        "the record states the rule's attach shape"
    );
    let rest = Shape {
        record: None,
        ..ruled_shape.clone()
    };
    assert_eq!(rest, roomy, "the record alone changes");
    let wide = Wide {
        shape: &ruled_shape,
        width: ruled.shaped.puts,
        ruled: Some(ruled),
    };
    let pools = sizing::pools(&wide).unwrap();
    let pool = |kind| {
        let spec = pools.pool(kind);
        (spec.count, spec.buffer_len)
    };
    assert_eq!(
        [
            pool(PoolKind::ReadResponse),
            pool(PoolKind::ReceiveWrite),
            pool(PoolKind::Maintenance)
        ],
        [(256, 262_144), (96, 262_144), (16, 262_144)]
    );
    let arena = sizing::arena(&wide, TestPlatform::heap(4096)).unwrap();
    let config = endpoint(&wide, &arena);
    assert_eq!(
        (
            (config.put.puts, config.put.peer_puts),
            (config.get_reserve, config.peer_get_reserve),
            (config.request_slots, config.peer_requests),
            (config.caps.slots, config.serve.slots),
        ),
        ((32, 32), (128, 128), (160, 160), (160, 160))
    );
    // The rule's table is polled whole, and a shape with no result of the rule keeps the rig's bursts of 8.
    let rig_tick = super::super::TICK;
    let polled = super::owner::ticked(rig_tick, &wide);
    assert_eq!((polled.submit_burst, polled.terminal_burst), (192, 192));
    let unruled = Wide {
        ruled: None,
        ..wide
    };
    let kept = super::owner::ticked(rig_tick, &unruled);
    assert_eq!((kept.submit_burst, kept.terminal_burst), (8, 8));
    let pattern = Pattern {
        fills: 24,
        invalidations: 8,
    };
    let sized = sizing::sized(&wide, pattern, &super::owner::BOUNDS).unwrap();
    let storage = sizing::storage(&wide, pattern, &sized.layout).unwrap();
    assert_eq!(
        (
            storage.read_ops,
            storage.read_commands,
            storage.read_ahead,
            storage.metadata_commands,
            storage.fill_records
        ),
        (128, 128, 0, 1, 32)
    );

    let setup = owner_setup();
    let mut rig = Sim::shaped(&arena, &ruled_shape);
    let mut doubled = Doubled::new();
    for (ordinal, opened) in [(1, Opened::Cold), (2, Opened::Warm)] {
        let run = Run {
            shape: ruled_shape.clone(),
            width: Some(wide.width),
            ruled: wide.ruled,
            pattern,
            ..Run::of(ordinal)
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
        assert_eq!(tenured.open, opened, "start {ordinal}: {tenured:?}");
        assert_eq!(tenured.ended, None, "start {ordinal}: {tenured:?}");
    }
}

/// With the rate's words unset a start hands its unit no word of the rate or of the load, and each kind's
/// tenure runs under its kind's own shape and pools, with no result of the rule. The figures are written out
/// from the kinds' rows: a volume of shared reach keeps the exercise's own shape, whose default is 2 read
/// operations over 4 read commands, buffers of 16,384 bytes and a table of 8, with 8 response buffers and 16
/// receive-write buffers; `nvme` takes the record of its device's transfer, a table of 24 with 20 and 40
/// buffers; `hdd` takes the record of a table of 16 with 12 and 24 buffers.
#[test]
fn with_no_rate_stated_each_kind_s_tenure_keeps_its_words_its_shape_and_its_pools() {
    let unset = Given::default();
    assert!(
        unset.passed().is_empty(),
        "a start hands its unit no word: {:?}",
        unset.passed()
    );
    let serial = Shape {
        concurrency: 1,
        ..shape()
    };
    // A kind, the seven members of its shape, and its response and receive-write buffers.
    type Row = (Option<DeviceKind>, [u32; 7], (u32, u32));
    let rows: [Row; 3] = [
        (None, [2, 4, 0, 16_384, 8, 1, 0], (8, 16)),
        (
            Some(DeviceKind::Nvme),
            [8, 16, 1, 131_072, 24, 1, 0],
            (20, 40),
        ),
        (
            Some(DeviceKind::Hdd),
            [8, 8, 0, 262_144, 16, 1, 0],
            (12, 24),
        ),
    ];
    for (kind, shape_of_kind, (response, receive)) in rows {
        let _labelled = kind.map(crate::storage::device::assume_label);
        assert_eq!(sizing::selected(), kind);
        let (kept, ruled) = sizing::ruled_as(serial.clone(), &unset).unwrap();
        assert_eq!(ruled, None, "{kind:?}");
        assert_eq!(kept, sizing::kinded(serial.clone()).unwrap(), "{kind:?}");
        assert_eq!(members(&kept), shape_of_kind, "{kind:?}");
        let wide = Wide {
            shape: &kept,
            width: 8,
            ruled,
        };
        let pools = sizing::pools(&wide).unwrap();
        assert_eq!(
            (
                pools.pool(PoolKind::ReadResponse).count,
                pools.pool(PoolKind::ReceiveWrite).count
            ),
            (response, receive),
            "{kind:?}"
        );
        assert_eq!(sizing::put_cap(&wide), 8, "{kind:?}");
    }
    // A rate beside a kind one host reaches is refused by name, ahead of any sizing.
    let _labelled = crate::storage::device::assume_label(DeviceKind::Nvme);
    let why = sizing::ruled_as(serial, &rated(RATED)).unwrap_err();
    assert!(why.starts_with("KESTRIKE_CELL_VOLUME_IOPS: "), "{why}");
}

/// The loads of the guide's two device runs size. The workload is that of
/// `verification/measurement/targets/workload-ebs.json`: four classes, the largest of 241,011 bytes beside 48
/// of metadata, on a volume of 64 GiB. A cycle of 54 keys holds 108 keys of the shape and, at the mean of its
/// pattern, 72 fills and 36 invalidations. The slots for retired objects are twice the 60 units of the largest
/// class, 120, and one more for each refill, so the pool holds 108 + 32 + 120 + refills + 1 slots: 773 at the
/// kill's 512 refills and 4,096, the capture's bound, at the takeover's 3,835. One refill more is refused by
/// that bound.
#[test]
fn the_loads_of_the_guide_s_two_runs_size_over_the_ebs_workload_at_54_keys() {
    use super::super::cell::ops::Class;
    let class = |body: usize, metadata: usize| Class { metadata, body };
    let ebs = Shape {
        bytes: 64 << 30,
        keys: 108,
        classes: vec![
            class(8192, 48),
            class(15_743, 48),
            class(241_011, 48),
            class(8076, 0),
        ],
        concurrency: 1,
        record: None,
        cpus: None,
    };
    let rate = Rate {
        operations: 4000,
        bytes: 1_048_576_000,
    };
    let sized_at = |load: u64| {
        let words = Given {
            load,
            ..rated(rate)
        };
        let (ruled_shape, ruled) = sizing::ruled_as(ebs.clone(), &words).unwrap();
        let ruled = ruled.expect("a stated rate is ruled");
        assert_eq!(ruled.full(), 160, "a volume of 4,000 commands a second");
        let wide = Wide {
            shape: &ruled_shape,
            width: ruled.shaped.puts,
            ruled: Some(ruled),
        };
        let pattern = Pattern {
            fills: 72 + load,
            invalidations: 36,
        };
        let sized = sizing::sized(&wide, pattern, &super::owner::BOUNDS)?;
        sizing::storage(&wide, pattern, &sized.layout).map(|_| sized.layout.entries)
    };
    assert_eq!(sized_at(512), Ok(773));
    assert_eq!(sized_at(3835), Ok(4096));
    let past = sized_at(3836).unwrap_err();
    assert!(past.contains("the capture's slot bound of 4096"), "{past}");
}
