use super::shape::{Follows, KindFacts};
use super::sim::{Mode, SCRIPT, SimConfig, SimDisk, StatusForm, media, sim_attached, sim_over};
use super::{
    AttachShape, DriverGrant, HostGrant, PUTS_MAX, ReportShare, ShapeMember, ShapeRefusal, Shaped,
};
use crate::bind::DeviceKind;
use crate::storage::seeded::SplitMix64;
use crate::storage::volume_fixture::{MEDIA, facts};

const CHUNK: u32 = 8192;

const EBS: AttachShape = AttachShape {
    read_ops: 8,
    read_commands: 8,
    read_ahead: 0,
    buffer_bytes: 262_144,
    table_depth: 16,
    metadata_commands: 1,
    write_join: 0,
};

const NVME: AttachShape = below(131_072);

const fn below(buffer_bytes: u32) -> AttachShape {
    AttachShape {
        read_ops: 8,
        read_commands: 16,
        read_ahead: 1,
        buffer_bytes,
        table_depth: 24,
        metadata_commands: 1,
        write_join: 0,
    }
}

fn device(kind: Option<DeviceKind>, max_transfer: u32) -> SimDisk {
    let config = SimConfig {
        seed: 7,
        capacity: MEDIA,
        queue_depth: 24,
        max_transfer,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    match kind {
        Some(kind) => {
            let mut stated = facts(max_transfer);
            stated.kind = kind;
            sim_attached(config, media(MEDIA), stated).0
        }
        None => sim_over(config, media(MEDIA)).0,
    }
}

#[test]
fn each_kind_is_granted_its_own_shape_where_the_transfer_holds_its_buffer_and_the_grants_below_it()
{
    let grants = [262_144, 258_048, 131_072, 126_976, 32_768, 16_384];
    let by_grant = [
        EBS,
        below(131_072),
        below(131_072),
        below(65_536),
        below(32_768),
        below(16_384),
    ];
    let mut hdd = by_grant;
    hdd[0] = AttachShape {
        write_join: 262_144,
        ..EBS
    };
    for (kind, shapes) in [
        (Some(DeviceKind::Ebs), by_grant),
        (Some(DeviceKind::Hdd), hdd),
        (
            Some(DeviceKind::Nvme),
            [
                NVME,
                NVME,
                NVME,
                below(65_536),
                below(32_768),
                below(16_384),
            ],
        ),
        (None, by_grant),
    ] {
        for (granted, shape) in grants.into_iter().zip(shapes) {
            assert_eq!(
                AttachShape::granted(&device(kind, granted), CHUNK),
                Ok(shape),
                "{kind:?} at {granted}"
            );
        }
    }
}

#[test]
fn a_record_chunk_longer_than_the_nvme_buffer_is_refused_or_takes_the_262_144_byte_shape_of_its_kind()
 {
    let chunk = 262_144;
    let refusal = ShapeRefusal::HeaderFit {
        granted: 131_072,
        chunk,
    };
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd, DeviceKind::Nvme] {
        let at = |granted| AttachShape::granted(&device(Some(kind), granted), chunk);
        assert_eq!(at(131_072), Err(refusal), "{kind:?}");
        let write_join = if kind == DeviceKind::Hdd { 262_144 } else { 0 };
        let shape = AttachShape { write_join, ..EBS };
        assert_eq!(at(262_144), Ok(shape), "{kind:?}");
    }
    let nvme = device(Some(DeviceKind::Nvme), 262_144);
    let at = |chunk| AttachShape::granted(&nvme, chunk).map(|shape| shape.buffer_bytes);
    assert_eq!((at(131_072), at(131_073)), (Ok(131_072), Ok(262_144)));
}

#[test]
fn a_grant_below_the_record_chunk_is_refused_on_every_kind() {
    let refusal = ShapeRefusal::HeaderFit {
        granted: 4096,
        chunk: CHUNK,
    };
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd, DeviceKind::Nvme] {
        let granted = AttachShape::granted(&device(Some(kind), 4096), CHUNK);
        assert_eq!(granted, Err(refusal), "{kind:?}");
    }
}

const MIB: u64 = 1 << 20;

/// A device with Reports: two reservation commands and a Report deadline of 100 ms.
const REPORT: Option<ReportShare> = Some(ReportShare {
    commands: 2,
    deadline_us: 100_000,
});

/// 64 MiB of read buffers and 24 MiB of write buffers for an owner of two clients, over a volume of the stated
/// operations and bytes a second that keeps 64 object slots free.
fn host(operations: Option<u64>, bytes: Option<u64>) -> HostGrant {
    HostGrant {
        read_bytes: 64 * MIB,
        write_bytes: 24 * MIB,
        operations,
        bytes,
        clients: 2,
        extents: 1,
        open_writes: None,
        free_slots: 64,
    }
}

fn driver(queue: u32, transfer: u32, report: Option<ReportShare>) -> DriverGrant {
    DriverGrant {
        queue,
        transfer,
        report,
    }
}

/// The table, the read commands, the write commands, the read-ahead, the GETs and the PUTs of a result.
fn row(shaped: &Shaped) -> [u32; 6] {
    let shape = shaped.shape;
    [
        u32::from(shape.table_depth),
        shape.read_commands,
        shaped.write_commands,
        u32::from(shape.read_ahead),
        shaped.gets,
        shaped.puts,
    ]
}

/// The row of `kind` as it stands once the kind follows its grants.
fn following(kind: DeviceKind) -> KindFacts {
    KindFacts {
        follows: Follows::Always,
        ..AttachShape::facts(kind)
    }
}

fn ebs(queue: u32, host: &HostGrant) -> Result<Shaped, ShapeRefusal> {
    let driver = driver(queue, 262_144, REPORT);
    AttachShape::derive(Some(DeviceKind::Ebs), &driver, CHUNK, host)
}

/// Each row is worked by hand from the rule's text. Half of 100 ms less the 5 ms of a Report's own service is
/// 45 ms. An io2 volume of 16,000 operations a second ends 720 commands in it and one of 256,000 ends 11,520,
/// so the queue of 192 binds both: 189 slots beside the
/// metadata command and the two reservation commands, of which the writes keep 189 / 4 = 47; the 256 read buffers
/// back 128 GETs of one command each, under the 142 the writes leave; 61 slots are left, 32 PUTs take 32 of the
/// 96 write buffers and the writes all 61. A gp3 volume of 3,000 operations and 125 MiB a second ends
/// 131,072,000 / 262,144 = 500 commands a second, 22 in the 45 ms: 19 slots, 5 for the writes, 14 for
/// the reads, 5 PUTs. By its operations alone the same volume would hold 135: 132 slots, 33 for the writes and
/// 99 for the reads.
#[test]
fn the_rule_gives_the_rows_of_an_io2_and_a_gp3_volume_that_are_worked_by_hand() {
    for operations in [16_000, 256_000] {
        let shaped = ebs(192, &host(Some(operations), None)).expect("an io2 volume");
        assert_eq!(row(&shaped), [192, 128, 61, 0, 128, 32], "{operations}");
        assert_eq!((shaped.read_buffers, shaped.write_buffers), (256, 96));
        assert_eq!(shaped.shape.read_ops, 128);
        assert_eq!(
            (shaped.shape.buffer_bytes, shaped.shape.metadata_commands),
            (262_144, 1)
        );
    }
    let gp3 = ebs(192, &host(Some(3_000), Some(125 * MIB))).expect("a gp3 volume");
    assert_eq!(row(&gp3), [22, 14, 5, 0, 14, 5]);
    let by_operations = ebs(192, &host(Some(3_000), None)).expect("its operations alone");
    assert_eq!(row(&by_operations), [135, 99, 33, 0, 99, 32]);
    let by_bytes = ebs(192, &host(None, Some(125 * MIB))).expect("its bytes alone");
    assert_eq!(by_bytes, gp3);
}

/// What the rule gives `nvme` and `hdd` once their rows follow their grants, each worked by hand, beside what it
/// gives them while they do not. A local drive has no Reports, so its queue is its table. With commands of
/// 131,072 bytes an extent has two, so a read holds one ahead and three of the 512 read buffers back a GET: 170.
/// A queue of 192 leaves 191 slots beside the metadata command, 47 for the writes and 144 for the reads, a GET
/// for each. A queue of 896, a qpair of 1,024 entries less its headroom of 128, leaves 895: the 170 GETs hold
/// 340 read commands, and of the 555 left the writes take the 160 write buffers that 32 PUTs leave of 192, so
/// the table is 340 + 1 + 160 = 501. A rotating disk's row holds 8 reads at the device: under a queue of 192 the
/// disk takes 8 GETs of one command each, and of the 183 slots left the writes take the 64 write buffers that 32
/// PUTs leave of 96, so the table is 8 + 1 + 64 = 73.
#[test]
fn the_rows_of_nvme_and_hdd_enter_the_rule_as_data_and_keep_their_shape_until_they_follow() {
    let unstated = host(None, None);
    let by = |kind, queue: u32| {
        let (facts, driver) = (following(kind), driver(queue, 262_144, None));
        AttachShape::derive_by(Some(&facts), Some(kind), &driver, CHUNK, &unstated)
    };
    let nvme = |queue| by(DeviceKind::Nvme, queue).expect("an nvme drive that follows");
    assert_eq!(row(&nvme(192)), [192, 144, 47, 1, 144, 32]);
    assert_eq!(row(&nvme(896)), [501, 340, 160, 1, 170, 32]);
    assert_eq!(nvme(896).shape.buffer_bytes, 131_072);
    let hdd = by(DeviceKind::Hdd, 192).expect("a rotating disk that follows");
    assert_eq!(row(&hdd), [73, 8, 64, 0, 8, 32]);
    let joined = AttachShape {
        write_join: 262_144,
        ..EBS
    };
    let own = |kind, queue: u32, host: &HostGrant| {
        AttachShape::derive(Some(kind), &driver(queue, 262_144, None), CHUNK, host)
    };
    for queue in [192, 896] {
        let followed = own(DeviceKind::Nvme, queue, &unstated).map(|shaped| row(&shaped));
        assert_eq!(
            followed,
            Ok(row(&nvme(queue))),
            "the row of nvme follows a grant of bytes at {queue}"
        );
        let kept = own(DeviceKind::Nvme, queue, &HostGrant::UNSTATED);
        assert_eq!(
            kept.map(|shaped| shaped.shape),
            Ok(NVME),
            "a start that grants no bytes keeps the nvme shape at {queue}"
        );
        let kept = own(DeviceKind::Hdd, queue, &HostGrant::UNSTATED);
        assert_eq!(
            kept.map(|shaped| shaped.shape),
            Ok(joined),
            "a start that grants no bytes keeps the hdd shape at {queue}"
        );
    }
    let asked = AttachShape::facts(DeviceKind::Nvme).queue;
    assert_eq!(asked, 96, "the commands of one queue pair of 128 entries");
    let asked = own(DeviceKind::Nvme, asked, &unstated).expect("the row's own queue");
    assert_eq!(
        row(&asked),
        [96, 72, 23, 1, 72, 23],
        "95 slots beside the metadata command: 95 / 4 = 23 for the writes, 72 for the reads with a GET \
         for each, and a PUT for each of the 23 writes"
    );
    assert_eq!(
        (asked.open_writes, asked.maintain),
        (24, 4),
        "the 23 write slots and the metadata slot, under the 46 commands of 23 PUTs; four times the \
         storage's least work a turn"
    );
}

/// Three queues give three tables under one rate that binds none of them: 64 commands leave 61 slots, 15 for
/// the writes and 46 for the reads; 896 leave 893, of which the 128 backed GETs take 128 and the writes the 64
/// write buffers that 32 PUTs leave of 96, so the table is 128 + 3 + 64 = 195. A constant raised to any one
/// table gives that table at each queue.
#[test]
fn driver_queues_of_64_192_and_896_commands_give_three_tables() {
    let io2 = host(Some(256_000), None);
    let rows = [64, 192, 896].map(|queue| row(&ebs(queue, &io2).expect("an io2 volume")));
    assert_eq!(
        rows,
        [
            [64, 46, 15, 0, 46, 15],
            [192, 128, 61, 0, 128, 32],
            [195, 128, 64, 0, 128, 32],
        ]
    );
}

/// The result of an `ebs` volume of 256,000 operations a second at each queue a driver keeps and at no stated
/// rate, member for member and worked by hand, over a volume that keeps 96 slots free and one that keeps 64.
///
/// A queue of 192 leaves 189 slots beside the metadata command and the two reservation commands. The writes
/// keep 189 / 4 = 47 of them, the 256 read buffers back 128 GETs of one command each, and 61 slots are left.
/// With 96 slots free the 96 write buffers back 48 PUTs and leave 48 buffers, so the writes take 48 of the 61
/// and the table is 128 + 3 + 48 = 179. With 95 free the PUTs are 47, the writes take the 49 buffers left and
/// the table is 180. With 64 free the PUTs are 32, the writes take all 61 and the table is 192. Queues of 64,
/// 48 and 25 leave 15, 11 and 5 slots for the writes, a PUT for each, whatever slots are free. Each of these
/// results funds four times the storage's least maintenance work. With no rate stated the result is the
/// `ebs` shape with its counts and the least work at every count of free slots.
///
/// A ceiling that stayed at 32 gives the first row a table of 192. A rule that read no free slots gives the
/// third row 48 PUTs. A row whose maintenance factor held with no rate stated gives the last row 4.
#[test]
fn an_ebs_volume_s_result_at_each_queue_and_at_no_rate_holds_48_puts_over_96_free_slots_and_32_over_64()
 {
    let over = |free_slots, operations| HostGrant {
        free_slots,
        ..host(operations, None)
    };
    let of = |[table, reads, writes, puts]: [u32; 4]| Shaped {
        shape: AttachShape {
            read_ops: reads,
            read_commands: reads,
            read_ahead: 0,
            buffer_bytes: 262_144,
            table_depth: table as u16,
            metadata_commands: 1,
            write_join: 0,
        },
        write_commands: writes,
        read_buffers: 256,
        write_buffers: 96,
        gets: reads,
        puts,
        open_writes: puts,
        maintain: 4,
    };
    let rows = [
        (192, 96, [179, 128, 48, 48]),
        (192, 97, [179, 128, 48, 48]),
        (192, 2_048, [179, 128, 48, 48]),
        (192, 95, [180, 128, 49, 47]),
        (192, 64, [192, 128, 61, 32]),
        (64, 96, [64, 46, 15, 15]),
        (64, 64, [64, 46, 15, 15]),
        (48, 96, [48, 34, 11, 11]),
        (48, 64, [48, 34, 11, 11]),
        (25, 96, [25, 17, 5, 5]),
        (25, 64, [25, 17, 5, 5]),
    ];
    for (queue, free_slots, row) in rows {
        let derived = ebs(queue, &over(free_slots, Some(256_000)));
        assert_eq!(derived, Ok(of(row)), "{queue} with {free_slots} free");
    }
    let unstated = Shaped {
        shape: EBS,
        write_commands: 5,
        read_buffers: 64,
        write_buffers: 8,
        gets: 8,
        puts: 4,
        open_writes: 13,
        maintain: 1,
    };
    for (queue, free_slots) in [(192, 96), (192, 64), (64, 96), (25, 64)] {
        let derived = ebs(queue, &over(free_slots, None));
        assert_eq!(derived, Ok(unstated), "{queue} with {free_slots} free");
    }
}

/// The rows of `nvme` and of `hdd` stand member for member at every count of free slots from the 64 of a
/// layout up. A local drive asks 96 commands: 95 slots beside the metadata command, 95 / 4 = 23 for the
/// writes and 72 for the reads; its 32 MiB back 256 read buffers of 131,072 bytes and three of them a GET, so
/// 72 GETs; its 8 MiB back 64 write buffers, 32 PUTs, of which the 23 write slots hold 23; the open writes are
/// the 23 write slots and the metadata slot; and it funds four times the storage's least maintenance work. A
/// rotating disk asks 48 commands: 47 slots beside the metadata command, 8 for the reads its row holds at the
/// device, a GET for each, and 39 left; its 16 MiB back 64 read buffers and its 24 MiB 96 write buffers, of
/// which the 32 PUTs of its row take 32, so the writes take all 39; the open writes are the 32 PUTs' commands;
/// and it funds the storage's least.
///
/// A rule that held every kind to `PUTS_MAX` gives the rotating disk 39 PUTs from 78 free slots on: half the
/// free slots and half the write buffers pass the 39 slots its reads leave.
#[test]
fn the_rows_of_nvme_and_hdd_stand_member_for_member_at_every_count_of_free_slots() {
    let nvme = Shaped {
        shape: AttachShape {
            read_ops: 72,
            read_commands: 72,
            read_ahead: 1,
            buffer_bytes: 131_072,
            table_depth: 96,
            metadata_commands: 1,
            write_join: 0,
        },
        write_commands: 23,
        read_buffers: 256,
        write_buffers: 64,
        gets: 72,
        puts: 23,
        open_writes: 24,
        maintain: 4,
    };
    let hdd = Shaped {
        shape: AttachShape {
            table_depth: 48,
            write_join: 262_144,
            ..EBS
        },
        write_commands: 39,
        read_buffers: 64,
        write_buffers: 96,
        gets: 8,
        puts: 32,
        open_writes: 32,
        maintain: 1,
    };
    assert_eq!(HostGrant::UNSTATED.free_slots, 64);
    for free_slots in [64, 95, 96, 1_024] {
        for (kind, row) in [(DeviceKind::Nvme, nvme), (DeviceKind::Hdd, hdd)] {
            let host = HostGrant {
                free_slots,
                ..HostGrant::planned(kind)
            };
            let queue = AttachShape::facts(kind).queue;
            let derived =
                AttachShape::derive(Some(kind), &driver(queue, 262_144, None), CHUNK, &host);
            assert_eq!(derived, Ok(row), "{kind} with {free_slots} free");
        }
    }
}

/// A volume of 100 operations a second ends 5 commands in half of 100 ms, under the 16 of the `ebs` shape: the
/// rule refuses with both numbers and raises nothing to 16. The other grants are refused by the first member
/// they hold under that shape's.
/// REPORT-SERVICE: the bound leaves a Report 5 ms of half its deadline, so the table holds the commands the
/// volume ends in the rest, each figure worked by hand under a deadline of 100 ms. A volume of 1,000
/// operations a second ends 45 commands in 45 ms: 42 slots beside the metadata command and the two reservation
/// commands, 10 for the writes and 32 for the reads, a GET and a PUT for each. Volumes of 16,000 and of 256,000
/// operations end 720 and 11,520, above the queue of 192, and keep their result member for member. The least
/// rate that holds the 16 commands of the `ebs` shape is 356 operations a second, which end 16.02 commands in
/// the 45 ms; 355 end 15.975 and are refused with both numbers. The bound stands beside the driver's queue of
/// 192 at 4,267 operations a second, which end 192.015 commands, and under it at 4,266, which end 191.97: of
/// 191 commands 188 stand beside the three, the writes keep 47, the 128 GETs take 128 and the writes the 60
/// left. The bytes bind a gp3 volume: 131,072,000 bytes a second are 500 commands, 22 in the 45 ms, under the
/// 135 of its 3,000 operations. A deadline of 10 ms or less leaves the table no time, so the bound is 0 at
/// every rate and the rule refuses by `ReportBound`; under 10,002 microseconds the table has 1, in which
/// 16,000,000 operations a second end 16 commands.
///
/// A bound with the constant left out gives 1,000 operations 50 commands and admits 355 with 17.
#[test]
fn a_report_keeps_5_ms_of_half_its_deadline_so_1_000_operations_a_second_hold_45_commands() {
    let slow = ebs(192, &host(Some(1_000), None)).expect("1,000 operations a second");
    assert_eq!(row(&slow), [45, 32, 10, 0, 32, 10]);
    assert_eq!(slow.open_writes, 10);
    let io2 = Shaped {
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
        maintain: 4,
    };
    for operations in [16_000, 256_000] {
        assert_eq!(
            ebs(192, &host(Some(operations), None)),
            Ok(io2),
            "{operations}"
        );
    }
    let edge = ebs(192, &host(Some(356), None)).expect("the least rate");
    assert_eq!(row(&edge), [16, 8, 5, 0, 8, 5]);
    assert_eq!(
        ebs(192, &host(Some(355), None)),
        Err(ShapeRefusal::ReportBound {
            bound: 15,
            today: 16
        })
    );
    // The bytes bind the same way: 356 commands of 262,144 bytes a second are 93,323,264 bytes.
    let by_bytes = |bytes| ebs(192, &host(None, Some(bytes))).map(|shaped| row(&shaped));
    assert_eq!(by_bytes(356 * 262_144), Ok([16, 8, 5, 0, 8, 5]));
    assert_eq!(
        by_bytes(356 * 262_144 - 1),
        Err(ShapeRefusal::ReportBound {
            bound: 15,
            today: 16
        })
    );
    let by_operations =
        |operations| ebs(192, &host(Some(operations), None)).map(|shaped| row(&shaped));
    assert_eq!(by_operations(4_267), Ok([192, 128, 61, 0, 128, 32]));
    assert_eq!(by_operations(4_266), Ok([191, 128, 60, 0, 128, 32]));
    let gp3 = ebs(192, &host(Some(3_000), Some(125 << 20))).expect("a gp3 volume");
    assert_eq!(row(&gp3), [22, 14, 5, 0, 14, 5]);
    let under = |deadline_us, operations| {
        let report = ReportShare {
            commands: 2,
            deadline_us,
        };
        let driver = driver(192, 262_144, Some(report));
        let host = host(Some(operations), None);
        AttachShape::derive(Some(DeviceKind::Ebs), &driver, CHUNK, &host).map(|shaped| row(&shaped))
    };
    for deadline_us in [10_000, 9_999, 100, 0] {
        for operations in [16_000, u64::MAX] {
            assert_eq!(
                under(deadline_us, operations),
                Err(ShapeRefusal::ReportBound {
                    bound: 0,
                    today: 16
                }),
                "{operations} operations a second under {deadline_us} microseconds"
            );
        }
    }
    assert_eq!(under(10_002, 16_000_000), Ok([16, 8, 5, 0, 8, 5]));
}

/// A volume of 100 operations a second ends 4 commands in the 45 ms that half of 100 ms leaves beside a
/// Report's own 5 ms, under the 16 of the `ebs` shape: the rule refuses with both numbers and raises nothing
/// to 16. The other grants are refused by the first member they hold under that shape's.
#[test]
fn a_bound_and_a_grant_under_the_ebs_shape_are_each_refused_by_name_with_both_numbers() {
    assert_eq!(
        ebs(192, &host(Some(100), None)),
        Err(ShapeRefusal::ReportBound {
            bound: 4,
            today: 16
        })
    );
    assert_eq!(
        row(&ebs(192, &host(Some(356), None)).expect("16 commands")),
        [16, 8, 5, 0, 8, 5]
    );
    let io2 = host(Some(16_000), None);
    let below = |member, derived, today| {
        Err(ShapeRefusal::BelowToday {
            member,
            derived,
            today,
        })
    };
    assert_eq!(ebs(15, &io2), below(ShapeMember::TableDepth, 15, 16));
    let reads = HostGrant {
        read_bytes: 63 * 262_144,
        ..io2
    };
    assert_eq!(ebs(192, &reads), below(ShapeMember::ReadBuffers, 63, 64));
    let writes = HostGrant {
        write_bytes: 7 * 262_144,
        ..io2
    };
    assert_eq!(ebs(192, &writes), below(ShapeMember::WriteBuffers, 7, 8));
    // Eight write buffers back four PUTs and four write commands, one under the shape's five.
    let least = HostGrant {
        write_bytes: 8 * 262_144,
        ..io2
    };
    assert_eq!(ebs(192, &least), below(ShapeMember::WriteCommands, 4, 5));
    // 187 clients keep 187 of the 189 slots for their writes and leave the reads two.
    let crowded = HostGrant {
        clients: 187,
        ..io2
    };
    assert_eq!(ebs(192, &crowded), below(ShapeMember::ReadOps, 2, 8));
}

#[test]
fn with_no_rate_stated_each_kind_keeps_its_shape_and_its_counts_where_its_row_does_not_follow() {
    let grants = [262_144, 258_048, 131_072, 126_976, 32_768, 16_384];
    let hosts = [HostGrant::UNSTATED, host(None, None)];
    let mut followed = 0;
    for kind in [
        Some(DeviceKind::Ebs),
        Some(DeviceKind::Hdd),
        Some(DeviceKind::Nvme),
        None,
    ] {
        for (transfer, report) in grants
            .into_iter()
            .flat_map(|grant| [(grant, REPORT), (grant, None)])
        {
            let shape = AttachShape::granted(&device(kind, transfer), CHUNK).expect("a shape");
            let reserved = report.map_or(0, |report| report.commands);
            for (queue, host) in [1, 16, 192, 896]
                .into_iter()
                .flat_map(|queue| hosts.map(|host| (queue, host)))
            {
                let row_follows = match kind {
                    Some(DeviceKind::Nvme) => true,
                    Some(DeviceKind::Hdd) => transfer >= 262_144,
                    Some(DeviceKind::Ebs) | None => false,
                };
                if row_follows && report.is_none() && host != HostGrant::UNSTATED {
                    followed += 1;
                    continue;
                }
                let derived =
                    AttachShape::derive(kind, &driver(queue, transfer, report), CHUNK, &host);
                let write_commands =
                    u32::from(shape.table_depth) - shape.read_commands - 1 - reserved;
                // The `ebs` kind alone lends its idle read slots but one to its writes.
                let lent = match kind {
                    Some(DeviceKind::Ebs) => shape.read_commands - 1,
                    _ => 0,
                };
                let today = Shaped {
                    shape,
                    write_commands,
                    read_buffers: 64,
                    write_buffers: 8,
                    gets: 8,
                    puts: 4,
                    open_writes: write_commands + 1 + lent,
                    maintain: match kind {
                        Some(DeviceKind::Nvme) => 4,
                        Some(DeviceKind::Ebs | DeviceKind::Hdd) | None => 1,
                    },
                };
                assert_eq!(derived, Ok(today), "{kind:?} at {transfer} and {queue}");
            }
        }
    }
    assert_eq!(
        followed,
        6 * 4 + 4,
        "a row follows a grant of bytes on a device with no Reports: that of nvme at six transfers and four \
         queues, that of hdd at the one transfer that holds its join"
    );
    let unstated = ebs(192, &HostGrant::UNSTATED).expect("the ebs shape");
    assert_eq!((unstated.shape, unstated.write_commands), (EBS, 5));
    assert_eq!(unstated.shape, AttachShape::EBS);
    // Five write slots, the metadata slot and seven of the eight read slots: the 13 the lending gives today.
    assert_eq!(unstated.open_writes, 13);
}

/// The open writes of a result, lent read slots counted, each worked by hand. A PUT of one extent writes one
/// command of 262,144 bytes, so the io2 row's 32 PUTs hold 32 writes open of the 189 its lending would give
/// them, and the gp3 row's 5 PUTs hold 5 of 22. A caller's bound of 20 holds 20 and changes no other member.
/// With no rate stated the `ebs` shape keeps the 13 its lending gives, a bound of 6 holds 6 and one of 46
/// leaves 13. A bound of zero is refused, since a PUT needs one write. A local drive writes an extent in two
/// commands of 131,072 bytes and keeps its read slots: its 32 PUTs would hold 64 writes, of which the lending
/// gives 47 + 1 on a queue of 192 and 64 of 160 + 1 on one of 896.
#[test]
fn the_open_writes_are_the_puts_commands_under_what_the_lending_gives_and_the_caller_s_bound() {
    let open = |host: &HostGrant| ebs(192, host).map(|shaped| shaped.open_writes);
    let io2 = host(Some(16_000), None);
    assert_eq!(open(&io2), Ok(32));
    assert_eq!(open(&host(Some(3_000), Some(125 * MIB))), Ok(5));
    let capped = |host: HostGrant, most| HostGrant {
        open_writes: Some(most),
        ..host
    };
    let held = ebs(192, &capped(io2, 20)).expect("a bound of 20");
    let free = ebs(192, &io2).expect("no bound");
    assert_eq!(
        held,
        Shaped {
            open_writes: 20,
            ..free
        }
    );
    assert_eq!(open(&capped(io2, 46)), Ok(32));
    assert_eq!(open(&capped(HostGrant::UNSTATED, 6)), Ok(6));
    assert_eq!(open(&capped(HostGrant::UNSTATED, 46)), Ok(13));
    for host in [io2, HostGrant::UNSTATED] {
        assert_eq!(
            open(&capped(host, 0)),
            Err(ShapeRefusal::BelowToday {
                member: ShapeMember::OpenWrites,
                derived: 0,
                today: 1,
            })
        );
    }
    let local = |queue| {
        let (facts, driver) = (following(DeviceKind::Nvme), driver(queue, 262_144, None));
        let derived = AttachShape::derive_by(
            Some(&facts),
            Some(DeviceKind::Nvme),
            &driver,
            CHUNK,
            &host(None, None),
        );
        derived.map(|shaped| shaped.open_writes)
    };
    assert_eq!((local(192), local(896)), (Ok(48), Ok(64)));
}

/// The maintenance buffers of a shape, each worked by hand: a buffer for each of the 16 reads a warm load keeps
/// outstanding at the most, or for each slot of a table of fewer, and no fewer than the metadata commands. The
/// `ebs` shape's table of 16 gives 16, the 24 commands of a local drive 16, a table of 192 gives 16, tables of
/// 8 and of 4 give 8 and 4, and 20 metadata commands give 20. The buffer's length does not enter: a shape of
/// 16,384-byte buffers and one of 262,144 hold the same count.
#[test]
fn a_shape_s_maintenance_buffers_are_the_warm_reads_its_table_holds_and_its_metadata_commands() {
    let of = |table_depth, metadata_commands, buffer_bytes| {
        let shape = AttachShape {
            table_depth,
            metadata_commands,
            buffer_bytes,
            ..EBS
        };
        shape.maintenance()
    };
    assert_eq!((EBS.maintenance(), NVME.maintenance()), (16, 16));
    let counts = [192, 24, 16, 8, 4].map(|depth| of(depth, 1, 262_144));
    assert_eq!(counts, [16, 16, 16, 8, 4]);
    assert_eq!((of(16, 20, 262_144), of(4, 6, 262_144)), (20, 6));
    assert_eq!(of(8, 1, 16_384), of(8, 1, 262_144));
}

/// The read-ahead follows the extents of the largest object the host admits. An object of one extent of
/// 262,144 bytes is one command on `ebs`, so a read holds none ahead and two buffers back a GET: 128 GETs of
/// 256 buffers. An object of eight extents is eight commands, so a read holds seven ahead, nine buffers back a
/// GET, and the 256 buffers back 28 GETs that hold 142 of the 189 slots the table leaves, the 47 others the
/// writes'. Thirty-two extents hold the same seven, the most a read holds ahead.
#[test]
fn the_read_ahead_follows_the_extents_of_the_largest_object_up_to_seven_commands() {
    let of = |extents| {
        let host = HostGrant {
            extents,
            ..host(Some(16_000), None)
        };
        let shaped = ebs(192, &host).expect("an io2 volume");
        (row(&shaped), shaped.shape.read_ops)
    };
    assert_eq!(of(1), ([192, 128, 61, 0, 128, 32], 128));
    assert_eq!(of(0), of(1), "no extent counts as one");
    assert_eq!(of(8), ([192, 142, 47, 7, 28, 32], 28));
    assert_eq!(of(32), of(8));
}

/// The counts go down alone under a smaller queue. Over seeded pairs of queues of one grant, each count of the
/// shape under the smaller queue stands at or under its count under the larger, and the buffers, the buffer
/// length and the read-ahead are the same. So a storage and an arena built for the larger hold the smaller.
#[test]
fn a_smaller_queue_lowers_the_counts_and_keeps_the_buffers_and_the_read_ahead() {
    let mut stream = SplitMix64::new(0x10E5_C0DE);
    let mut lowered = 0_u32;
    for _ in 0..100_000 {
        let kind = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd][stream.below(3) as usize];
        let report = (stream.below(2) == 0).then_some(ReportShare {
            commands: 2,
            deadline_us: 1 + stream.below(200_000),
        });
        let host = HostGrant {
            read_bytes: stream.below(256 * MIB),
            write_bytes: stream.below(64 * MIB),
            operations: Some(1 + stream.below(300_000)),
            bytes: None,
            clients: stream.below(8) as u16,
            extents: 1 + stream.below(3) as u32,
            open_writes: None,
            free_slots: stream.below(300) as u32,
        };
        let (large, small) = (stream.below(1_100) as u32, stream.below(1_100) as u32);
        let (large, small) = (large.max(small), large.min(small));
        let transfer = [262_144, 131_072][stream.below(2) as usize];
        let at = |queue| {
            let (facts, driver) = (following(kind), driver(queue, transfer, report));
            AttachShape::derive_by(Some(&facts), Some(kind), &driver, CHUNK, &host)
        };
        let (Ok(asked), Ok(kept)) = (at(large), at(small)) else {
            continue;
        };
        lowered += u32::from(kept != asked);
        let (above, below) = (asked.shape, kept.shape);
        let same = |shape: AttachShape| {
            (
                shape.buffer_bytes,
                shape.read_ahead,
                shape.metadata_commands,
            )
        };
        assert_eq!(same(below), same(above), "{small} under {large}: {host:?}");
        assert_eq!(
            (kept.read_buffers, kept.write_buffers),
            (asked.read_buffers, asked.write_buffers)
        );
        let counts = [
            (below.read_ops, above.read_ops),
            (below.read_commands, above.read_commands),
            (u32::from(below.table_depth), u32::from(above.table_depth)),
            (kept.write_commands, asked.write_commands),
            (kept.gets, asked.gets),
            (kept.puts, asked.puts),
            (kept.open_writes, asked.open_writes),
        ];
        assert!(
            counts.iter().all(|(lower, upper)| lower <= upper),
            "{kept:?} under {asked:?}"
        );
    }
    assert!(lowered > 10_000, "{lowered} pairs lowered a count");
}

/// Over seeded grants of every kind's row, with and without Reports: a result's shares sum to its table, which
/// fits the queue and the Report bound; the writes hold a command for each client, as far as the write buffers
/// back one; the read buffers back each GET
/// with two buffers and one for each command ahead; each PUT has a write command and a write buffer beside the
/// commands' own; the PUTs stop at 48 and at one for each two free slots of the volume; the open writes stand
/// between one and the commands the PUTs write, under
/// what the kind's lending gives and the caller's own bound; and no member stands under the shape the kind is
/// granted today. A refusal names a bound or a member that is under that shape's.
#[test]
fn over_all_grants_the_shares_fit_the_table_and_the_buffers_and_no_member_falls_below_today() {
    let mut stream = SplitMix64::new(0x5EED_0F5A_4B1E);
    let (mut derived, mut refused) = (0_u32, 0_u32);
    for _ in 0..200_000 {
        let kind = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd][stream.below(3) as usize];
        let transfer = [262_144, 131_072, 65_536, 16_384][stream.below(4) as usize];
        let deadline_us = 1 + stream.below(2_000_000);
        let report = (stream.below(2) == 0).then_some(ReportShare {
            commands: 2 + stream.below(3) as u32,
            deadline_us,
        });
        let driver = driver(stream.below(1_100) as u32, transfer, report);
        let host = HostGrant {
            read_bytes: stream.below(256 * MIB),
            write_bytes: stream.below(64 * MIB),
            operations: (stream.below(4) > 0).then(|| 1 + stream.below(300_000)),
            bytes: (stream.below(4) == 0).then(|| 1 + stream.below(8_000 * MIB)),
            clients: stream.below(40) as u16,
            extents: stream.below(5) as u32,
            open_writes: (stream.below(4) == 0).then(|| stream.below(300) as u32),
            free_slots: stream.below(300) as u32,
        };
        let today =
            AttachShape::derive(Some(kind), &driver, CHUNK, &HostGrant::UNSTATED).expect("today");
        let result =
            AttachShape::derive_by(Some(&following(kind)), Some(kind), &driver, CHUNK, &host);
        let stated = host.operations.is_some() || host.bytes.is_some();
        let most = host.open_writes.unwrap_or(u32::MAX);
        let unjoined = kind == DeviceKind::Hdd && transfer < 262_144;
        let shaped = match result {
            Ok(shaped) if unjoined || (report.is_some() && !stated) => {
                let held = Shaped {
                    open_writes: today.open_writes.min(most),
                    ..today
                };
                assert_eq!(shaped, held, "{driver:?} {host:?}");
                continue;
            }
            Ok(shaped) => shaped,
            Err(ShapeRefusal::ReportBound {
                bound,
                today: floor,
            }) => {
                assert!(bound < floor && floor == u32::from(today.shape.table_depth));
                refused += 1;
                continue;
            }
            Err(ShapeRefusal::BelowToday {
                derived,
                today: floor,
                ..
            }) => {
                assert!(derived < floor, "{driver:?} {host:?}");
                refused += 1;
                continue;
            }
            Err(other) => panic!("{other:?} for {driver:?} {host:?}"),
        };
        derived += 1;
        let (shape, context) = (shaped.shape, format!("{shaped:?} of {driver:?} {host:?}"));
        let reserved = report.map_or(0, |report| report.commands);
        let table = u32::from(shape.table_depth);
        assert_eq!(
            shape.read_commands + shape.metadata_commands + reserved + shaped.write_commands,
            table,
            "{context}"
        );
        assert!(table <= driver.queue, "{context}");
        // The table's commands end in half the deadline less the 5,000 microseconds of a Report's own service.
        let ending = |report: ReportShare| u128::from(report.deadline_us.saturating_sub(10_000));
        if let (Some(report), Some(operations)) = (report, host.operations) {
            assert!(
                u128::from(table) * 2_000_000 <= ending(report) * u128::from(operations),
                "{context}"
            );
        }
        if let (Some(report), Some(bytes)) = (report, host.bytes) {
            let ended = ending(report) * u128::from(bytes);
            assert!(
                u128::from(table) * u128::from(shape.buffer_bytes) * 2_000_000 <= ended,
                "{context}"
            );
        }
        let backed = shaped.write_buffers - shaped.puts;
        assert!(
            shaped.write_commands >= u32::from(host.clients).min(backed).max(1),
            "{context}"
        );
        assert_eq!(shaped.gets, shape.read_ops, "{context}");
        assert!(
            shaped.gets * (2 + u32::from(shape.read_ahead)) <= shaped.read_buffers,
            "{context}"
        );
        assert_eq!(
            crate::net::read_backed(shape.read_ops, shaped.read_buffers, shape.read_ahead),
            shaped.gets
        );
        assert!(shaped.gets <= shape.read_commands, "{context}");
        assert!(
            shape.read_commands <= shaped.gets * (1 + u32::from(shape.read_ahead)),
            "{context}"
        );
        assert!(
            shaped.puts <= PUTS_MAX.min(shaped.write_commands),
            "{context}"
        );
        assert!(shaped.puts * 2 <= host.free_slots, "{context}");
        assert!(
            shaped.write_commands + shaped.puts <= shaped.write_buffers,
            "{context}"
        );
        assert!(u64::from(shaped.read_buffers) * u64::from(shape.buffer_bytes) <= host.read_bytes);
        assert!(
            u64::from(shaped.write_buffers) * u64::from(shape.buffer_bytes) <= host.write_bytes
        );
        let lent = match kind {
            DeviceKind::Ebs => shape.read_commands - 1,
            DeviceKind::Nvme | DeviceKind::Hdd => 0,
        };
        let lending = shaped.write_commands + shape.metadata_commands + lent;
        // An object writes the commands of one extent for each of its extents.
        let commands = (262_144 / shape.buffer_bytes) * host.extents.max(1);
        let put = shaped.puts.saturating_mul(commands);
        assert!(
            (1..=lending.min(most).min(put)).contains(&shaped.open_writes),
            "{context}"
        );
        let floor = today.shape;
        let (join, reads) = match (kind, floor.buffer_bytes) {
            (DeviceKind::Hdd, 262_144) => (262_144, 8),
            _ => (0, u32::MAX),
        };
        assert!(shape.read_commands <= reads, "{context}");
        if shape.write_join > 0 {
            assert!(
                shaped.write_commands + shape.metadata_commands > shaped.puts,
                "{context}"
            );
        }
        assert_eq!(
            (
                shape.buffer_bytes,
                shape.metadata_commands,
                shape.write_join
            ),
            (floor.buffer_bytes, 1, join)
        );
        let members = [
            (shape.read_ops, floor.read_ops),
            (shape.read_commands, floor.read_commands),
            (u32::from(shape.read_ahead), u32::from(floor.read_ahead)),
            (table, u32::from(floor.table_depth)),
            (shaped.write_commands, today.write_commands),
            (shaped.read_buffers, today.read_buffers),
            (shaped.write_buffers, today.write_buffers),
            (shaped.puts, today.puts),
        ];
        assert!(
            members.iter().all(|(derived, floor)| derived >= floor),
            "{context} under {today:?}"
        );
    }
    assert!(
        derived > 10_000 && refused > 10_000,
        "{derived} derived and {refused} refused"
    );
}

#[test]
fn the_row_of_hdd_gives_a_table_of_48_with_8_gets_39_writes_and_32_puts_where_the_transfer_holds_the_join()
 {
    let asked = DriverGrant::expected(DeviceKind::Hdd, None);
    assert_eq!((asked.queue, asked.transfer), (48, 262_144));
    let hdd = |driver: &DriverGrant, host: &HostGrant| {
        AttachShape::derive(Some(DeviceKind::Hdd), driver, CHUNK, host)
    };
    let joined = AttachShape {
        write_join: 262_144,
        ..EBS
    };
    let row = Shaped {
        shape: AttachShape {
            table_depth: 48,
            ..joined
        },
        write_commands: 39,
        read_buffers: 256,
        write_buffers: 96,
        gets: 8,
        puts: 32,
        open_writes: 32,
        maintain: 1,
    };
    for host in [host(None, None), host(Some(500), Some(500 * MIB))] {
        assert_eq!(hdd(&asked, &host), Ok(row), "{host:?}");
    }
    let planned = Shaped {
        read_buffers: 64,
        ..row
    };
    assert_eq!(
        hdd(&asked, &HostGrant::planned(DeviceKind::Hdd)),
        Ok(planned),
        "16 MiB of read buffers back the 8 GETs and stand at the 64 of the kind's shape"
    );
    let fewer = hdd(&driver(24, 262_144, None), &host(None, None)).expect("a queue of 24");
    assert_eq!(self::row(&fewer), [24, 8, 15, 0, 8, 15]);
    assert_eq!(fewer.shape.write_join, 262_144);
    for queue in 16..=48 {
        let lowered = hdd(&driver(queue, 262_144, None), &host(None, None)).expect("a queue");
        let writes = queue - 9;
        assert_eq!(
            (lowered.write_commands, lowered.puts, lowered.open_writes),
            (writes, writes.min(32), writes.min(32)),
            "{queue}"
        );
        assert!(
            lowered.write_commands + lowered.shape.metadata_commands > lowered.puts,
            "{queue}: a write or a metadata slot stands free beside a run of each other PUT"
        );
    }
    for transfer in [131_072, 65_536, 16_384] {
        let unjoined = Shaped {
            shape: below(transfer),
            write_commands: 7,
            read_buffers: 64,
            write_buffers: 8,
            gets: 8,
            puts: 4,
            open_writes: 8,
            maintain: 1,
        };
        let lower = hdd(&driver(48, transfer, None), &host(None, None));
        assert_eq!(lower, Ok(unjoined), "{transfer}");
    }
    let reported = Shaped {
        shape: joined,
        write_commands: 5,
        read_buffers: 64,
        write_buffers: 8,
        gets: 8,
        puts: 4,
        open_writes: 6,
        maintain: 1,
    };
    let under_reports = hdd(&driver(48, 262_144, REPORT), &host(None, None));
    assert_eq!(under_reports, Ok(reported));
}
