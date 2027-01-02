use super::shape::{Follows, KindFacts, ShapeHeld};
use super::sim::{Mode, SCRIPT, SimConfig, SimDisk, StatusForm, media, sim_attached, sim_over};
use super::{
    AttachShape, DeviceGeometry, DriverGrant, HostGrant, PUTS_MAX, ReportShare, ShapeMember,
    ShapeRefusal, Shaped,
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

const NVME: AttachShape = AttachShape {
    write_join: 131_072,
    ..below(131_072)
};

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
    let mut joined = by_grant;
    joined[0] = AttachShape {
        write_join: 262_144,
        ..EBS
    };
    for (kind, shapes) in [
        (Some(DeviceKind::Ebs), joined),
        (Some(DeviceKind::Hdd), joined),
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
        let write_join = if kind == DeviceKind::Nvme { 0 } else { 262_144 };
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
        free_slots: None,
        owners: 1,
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

#[test]
fn the_rule_gives_the_rows_of_an_io2_and_a_gp3_volume_that_are_worked_by_hand() {
    for operations in [64_000, 256_000] {
        let shaped = ebs(192, &host(Some(operations), None)).expect("an io2 volume");
        assert_eq!(
            row(&shaped),
            [192, 128, 61, 0, 128, 32],
            "{operations} operations a second end 2,880 commands or more in the 45 ms that half of 100 ms \
             leaves beside a Report's 5 ms, and 384 or more in the 6 ms of the need, so the queue of 192 is \
             the table: 189 slots beside the metadata command and the two reservation commands, of which \
             the writes keep 189 / 4 = 47; the 256 read buffers back 128 GETs of one command each, under \
             the 142 the writes leave; 61 slots are left, 32 PUTs take 32 of the 96 write buffers and the \
             writes all 61"
        );
        assert_eq!((shaped.read_buffers, shaped.write_buffers), (256, 96));
        assert_eq!(shaped.shape.read_ops, 128);
        assert_eq!(
            (shaped.shape.buffer_bytes, shaped.shape.metadata_commands),
            (262_144, 1)
        );
    }
    let gp3 = ebs(192, &host(Some(3_000), Some(125 * MIB))).expect("a gp3 volume");
    assert_eq!(
        row(&gp3),
        [18, 10, 5, 3, 10, 5],
        "131,072,000 / 262,144 = 500 commands a second end 22 in the 45 ms, and 3,000 operations end 18 in \
         the 6 ms: 15 slots, 5 for the writes, 10 for the reads, 5 PUTs; 3,000 x 262,144 / 131,072,000 = 6 \
         commands a buffer, so four, three of them ahead"
    );
    assert_eq!((gp3.read_buffers, gp3.read_buffer_bytes), (1_024, 65_536));
    let by_operations = ebs(192, &host(Some(3_000), None)).expect("its operations alone");
    let whole = Shaped {
        shape: AttachShape {
            read_ahead: 0,
            ..gp3.shape
        },
        read_buffers: 256,
        read_buffer_bytes: 262_144,
        open_writes: 5,
        ..gp3
    };
    assert_eq!(
        by_operations, whole,
        "3,000 operations alone end the same 18 in the 6 ms, and 135 in the 45 ms, and read a buffer in \
         one command"
    );
    let by_bytes = ebs(192, &host(None, Some(125 * MIB))).expect("its bytes alone");
    assert_eq!(
        row(&by_bytes),
        [16, 8, 5, 0, 8, 5],
        "bytes alone state no operations, so the need counts the 500 commands a second, 3 in the 6 ms, \
         and the table is the 16 of the ebs shape"
    );
}

/// The test compares the requested row with the rows derived from driver grants. Each extent spans two
/// 131,072-byte commands, and each large GET reads one command ahead. A driver queue of 192 adds 96 slots to the
/// 96-slot row, raising the read-command budget from 72 to 168.
#[test]
fn the_rows_of_nvme_and_hdd_enter_the_rule_as_data_and_keep_their_shape_until_they_follow() {
    let unstated = host(None, None);
    let by = |kind, queue: u32| {
        let (facts, driver) = (following(kind), driver(queue, 262_144, None));
        AttachShape::derive_by(Some(&facts), Some(kind), &driver, CHUNK, &unstated)
    };
    let nvme = |queue| by(DeviceKind::Nvme, queue).expect("an nvme drive that follows");
    assert_eq!(
        row(&nvme(192)),
        [192, 168, 23, 1, 168, 23],
        "the row's 96 leave 95 slots beside the metadata command, 23 for the writes and 72 for the reads, \
         with 23 PUTs; the 96 commands beyond the row's are read commands, with a GET for each of the 168"
    );
    assert_eq!(
        row(&nvme(896)),
        [536, 512, 23, 1, 512, 23],
        "800 commands beyond the row's 96: the 512 read buffers hold 512 GETs of one command, so the \
         table is 512 + 1 + 23"
    );
    assert_eq!(
        (nvme(192).get_bytes, nvme(896).get_bytes),
        (Some(7_300_000), Some(7_300_000))
    );
    assert_eq!(nvme(896).shape.buffer_bytes, 131_072);
    let hdd = by(DeviceKind::Hdd, 192).expect("a rotating disk that follows");
    assert_eq!(
        row(&hdd),
        [73, 8, 64, 0, 8, 32],
        "8 reads at the device with a GET for each; of the 183 slots left the writes take the 64 write \
         buffers that 32 PUTs leave of 96, so the table is 8 + 1 + 64"
    );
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

/// The result of an `ebs` volume at each queue a driver keeps and at no stated rate, member for member and
/// worked by hand, over a volume that keeps 96 slots free and one that keeps 64.
///
/// At 256,000 and at 32,000 operations a second the table is the queue. A queue of 192 leaves 189 slots
/// beside the metadata command and the two reservation commands. The writes keep 189 / 4 = 47 of them, the 256
/// read buffers back 128 GETs of one command each, and 61 slots are left. With 96 slots free the 96 write
/// buffers back 48 PUTs and leave 48 buffers, so the writes take 48 of the 61 and the table is
/// 128 + 3 + 48 = 179. With 95 free the PUTs are 47, the writes take the 49 buffers left and the table is 180.
/// With 64 free, and for a grant that states none, the PUTs are 32, the writes take all 61 and the table is
/// 192. Queues of 64, 48 and 25 leave 15, 11 and 5 slots for the writes, a PUT for each, whatever slots are
/// free. At 16,000 operations a second the table holds the 96 commands of 6 ms: 93 slots, 23 kept, 70 reads
/// and 23 writes, a PUT for each, at 96 free slots as at 64. Each of these results funds four times the
/// storage's least maintenance work. With no rate stated the result is the `ebs` shape with its counts and the
/// least work at every count of free slots.
///
/// The small PUTs take a place for each two free slots past the 64 spare ones and past those the large PUTs
/// take, up to 256 PUTs in all: none beside 48 PUTs at 96 and 97 free slots and beside 47 at 95, 2 at 100,
/// the 208 that 48 leave of 256 at 2,048, and 16 at 96 free slots beside 23 PUTs or fewer.
///
/// A ceiling that stayed at 32 gives the first row a table of 192. A rule that read no free slots gives the
/// row of 64 free slots 48 PUTs. A row whose maintenance factor held with no rate stated gives the last rows
/// 4. Small PUTs counted from the spare slots alone give the first row 16 beside its 48 PUTs, 64 PUTs over 96
/// free slots.
#[test]
fn an_ebs_volume_s_result_at_each_queue_and_at_no_rate_holds_48_puts_over_96_free_slots_and_32_over_64()
 {
    let over = |free_slots, operations| HostGrant {
        free_slots,
        ..host(operations, None)
    };
    let of = |[table, reads, writes, puts, small_puts]: [u32; 5]| Shaped {
        shape: AttachShape {
            read_ops: reads,
            read_commands: reads,
            read_ahead: 0,
            buffer_bytes: 262_144,
            table_depth: table as u16,
            metadata_commands: 1,
            write_join: 262_144,
        },
        write_commands: writes,
        read_buffers: 256,
        read_buffer_bytes: 262_144,
        write_buffers: 96,
        gets: reads,
        get_bytes: None,
        puts,
        small_puts,
        open_writes: puts,
        maintain: 4,
    };
    let rows = [
        (256_000, 192, Some(96), [179, 128, 48, 48, 0]),
        (256_000, 192, Some(97), [179, 128, 48, 48, 0]),
        (256_000, 192, Some(100), [179, 128, 48, 48, 2]),
        (256_000, 192, Some(2_048), [179, 128, 48, 48, 208]),
        (256_000, 192, Some(95), [180, 128, 49, 47, 0]),
        (256_000, 192, Some(64), [192, 128, 61, 32, 0]),
        (256_000, 192, None, [192, 128, 61, 32, 0]),
        (32_000, 192, Some(96), [179, 128, 48, 48, 0]),
        (32_000, 192, Some(64), [192, 128, 61, 32, 0]),
        (16_000, 192, Some(2_048), [96, 70, 23, 23, 233]),
        (16_000, 192, Some(96), [96, 70, 23, 23, 16]),
        (16_000, 192, Some(64), [96, 70, 23, 23, 0]),
        (256_000, 64, Some(96), [64, 46, 15, 15, 16]),
        (256_000, 64, Some(64), [64, 46, 15, 15, 0]),
        (256_000, 48, Some(96), [48, 34, 11, 11, 16]),
        (256_000, 48, Some(64), [48, 34, 11, 11, 0]),
        (256_000, 25, Some(96), [25, 17, 5, 5, 16]),
        (256_000, 25, Some(64), [25, 17, 5, 5, 0]),
    ];
    for (operations, queue, free_slots, row) in rows {
        let derived = ebs(queue, &over(free_slots, Some(operations)));
        assert_eq!(
            derived,
            Ok(of(row)),
            "{operations} operations over {queue} with {free_slots:?} free"
        );
    }
    let unstated = |small_puts| Shaped {
        shape: AttachShape {
            write_join: 262_144,
            ..EBS
        },
        write_commands: 5,
        read_buffers: 64,
        read_buffer_bytes: 262_144,
        write_buffers: 8,
        gets: 8,
        get_bytes: None,
        puts: 4,
        small_puts,
        open_writes: 13,
        maintain: 4,
    };
    let rows = [
        (192, Some(96), 16),
        (192, Some(64), 0),
        (64, Some(96), 16),
        (25, Some(64), 0),
        (25, None, 0),
    ];
    for (queue, free_slots, small_puts) in rows {
        let derived = ebs(queue, &over(free_slots, None));
        assert_eq!(
            derived,
            Ok(unstated(small_puts)),
            "{queue} with {free_slots:?} free"
        );
    }
}

/// The rows of `nvme` and of `hdd` stand member for member at every count of free slots from the 64 of a
/// layout up, beside the small PUTs of `hdd`. A local drive asks 96 commands: 95 slots beside the metadata
/// command, 95 / 4 = 23 for the writes and 72 for the reads; its 36 MiB back 288 read buffers of 131,072 bytes
/// and three of them a GET, so 72 GETs; its 8 MiB back 64 write buffers, 32 PUTs, of which the 23 write slots
/// hold 23; the open writes are the 23 write slots and the metadata slot; it funds four times the storage's
/// least maintenance work; and its row holds one class of PUTs. A rotating disk asks 48 commands: 47 slots
/// beside the metadata command, 8 for the reads its row holds at the device, a GET for each, and 39 left; its
/// 16 MiB back 64 read buffers and its 24 MiB 96 write buffers, of which the 32 PUTs of its row take 32, so the
/// writes take all 39; the open writes are the 32 PUTs' commands; it funds six times the storage's least.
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
            write_join: 131_072,
        },
        write_commands: 23,
        read_buffers: 288,
        read_buffer_bytes: 131_072,
        write_buffers: 64,
        gets: 72,
        get_bytes: Some(7_300_000),
        puts: 23,
        small_puts: 0,
        open_writes: 24,
        maintain: 4,
    };
    let hdd = |small_puts| Shaped {
        shape: AttachShape {
            table_depth: 48,
            write_join: 262_144,
            ..EBS
        },
        write_commands: 39,
        read_buffers: 64,
        read_buffer_bytes: 262_144,
        write_buffers: 96,
        gets: 8,
        get_bytes: None,
        puts: 32,
        small_puts,
        open_writes: 29,
        maintain: 6,
    };
    assert_eq!(HostGrant::UNSTATED.free_slots, None);
    let all = AttachShape::facts(DeviceKind::Hdd)
        .puts_all
        .expect("two classes");
    let rows = [
        (None, 0),
        (Some(64), 0),
        (Some(95), 15),
        (Some(96), 16),
        (Some(1_024), all - 32),
    ];
    for (free_slots, small_puts) in rows {
        for (kind, row) in [(DeviceKind::Nvme, nvme), (DeviceKind::Hdd, hdd(small_puts))] {
            let host = HostGrant {
                free_slots,
                ..HostGrant::planned(kind)
            };
            let queue = AttachShape::facts(kind).queue;
            let derived =
                AttachShape::derive(Some(kind), &driver(queue, 262_144, None), CHUNK, &host);
            assert_eq!(derived, Ok(row), "{kind} with {free_slots:?} free");
        }
    }
}

/// REPORT-SERVICE: for a 100 ms deadline, the bound reserves 5 ms of the 50 ms half-deadline for the Report
/// and caps the table at the commands the volume completes in 45 ms.
#[test]
fn a_report_keeps_5_ms_of_half_its_deadline_so_1_000_commands_a_second_hold_45_commands() {
    let by_commands = |commands: u64| ebs(192, &host(Some(64_000), Some(commands * 262_144)));
    let slow = by_commands(1_000).expect("1,000 commands a second");
    assert_eq!(
        row(&slow),
        [45, 32, 10, 3, 32, 10],
        "bytes of 1,000 commands a second end 45 in the 45 ms: 42 slots beside the metadata command and \
         the two reservation commands, 10 for the writes and 32 for the reads, a GET and a PUT for each; \
         the 64,000 operations stated beside them end 384 in the 6 ms of the need, above the queue, and \
         are 64 for each buffer of the bytes, so a read holds three commands ahead; a \
         bound with the constant left out gives 50"
    );
    assert_eq!(
        slow.open_writes, 11,
        "10 PUTs of four commands each ask 40, and the 10 write slots and the metadata slot are 11"
    );
    let io2 = Shaped {
        shape: AttachShape {
            read_ops: 128,
            read_commands: 128,
            read_ahead: 0,
            buffer_bytes: 262_144,
            table_depth: 192,
            metadata_commands: 1,
            write_join: 262_144,
        },
        write_commands: 61,
        read_buffers: 256,
        read_buffer_bytes: 262_144,
        write_buffers: 96,
        gets: 128,
        get_bytes: None,
        puts: 32,
        small_puts: 0,
        open_writes: 32,
        maintain: 4,
    };
    for operations in [64_000, 256_000] {
        assert_eq!(
            ebs(192, &host(Some(operations), None)),
            Ok(io2),
            "{operations} operations a second end 2,880 commands or more in the 45 ms, above the queue"
        );
    }
    let edge = ebs(192, &host(Some(356), None)).expect("the least rate");
    assert_eq!(
        row(&edge),
        [16, 8, 5, 0, 8, 5],
        "356 operations a second end 16.02 commands in the 45 ms, the 16 of the ebs shape"
    );
    assert_eq!(
        ebs(192, &host(Some(355), None)),
        Err(ShapeRefusal::ReportBound {
            bound: 15,
            today: 16
        }),
        "355 operations a second end 15.975; a bound with the constant left out admits them with 17"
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
    let rows = |commands| by_commands(commands).map(|shaped| row(&shaped));
    assert_eq!(
        rows(4_267),
        Ok([192, 128, 61, 3, 128, 32]),
        "4,267 commands a second end 192.015 in the 45 ms, the driver's queue; the 64,000 operations are \
         15 for each buffer of the bytes, so a read holds three commands ahead"
    );
    assert_eq!(
        rows(4_266),
        Ok([191, 128, 60, 3, 128, 32]),
        "4,266 commands a second end 191.97: of 191 commands 188 stand beside the three, the writes keep \
         47, the 128 GETs take 128 and the writes the 60 left"
    );
    let gp3 = ebs(192, &host(Some(4_000), Some(125 << 20))).expect("the bytes of a gp3 volume");
    assert_eq!(
        row(&gp3),
        [22, 14, 5, 3, 14, 5],
        "131,072,000 bytes a second are 500 commands, 22 in the 45 ms, under the 24 that 4,000 operations \
         end in the 6 ms of the need; eight operations for each buffer of the bytes read it in four \
         commands"
    );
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
                "{operations} operations a second under {deadline_us} microseconds, which leave the \
                 table no time"
            );
        }
    }
    assert_eq!(
        under(10_002, 16_000_000),
        Ok([16, 8, 5, 0, 8, 5]),
        "under 10,002 microseconds the table has 1, in which 16,000,000 operations a second end 16 \
         commands"
    );
}

#[test]
fn a_table_holds_6_ms_of_the_stated_operations_and_no_fewer_than_the_16_of_the_ebs_shape() {
    let by = |operations, bytes| ebs(192, &host(operations, bytes)).map(|shaped| row(&shaped));
    let full = [192, 128, 61, 0, 128, 32];
    let today = [16, 8, 5, 0, 8, 5];
    let rows = [
        (
            256_000,
            full,
            "1,536 commands in the 6 ms, above the queue of 192",
        ),
        (32_000, full, "192 commands in the 6 ms, the queue"),
        (
            31_999,
            [191, 128, 60, 0, 128, 32],
            "191.994 commands, rounded down: 188 slots, 47 kept, 128 reads, 60 writes",
        ),
        (
            30_000,
            [180, 128, 49, 0, 128, 32],
            "180 commands: 177 slots, 44 kept, 128 reads, 49 writes",
        ),
        (
            16_000,
            [96, 70, 23, 0, 70, 23],
            "96 commands: 93 slots, 23 kept, 70 reads with a GET for each, 23 writes with a PUT for \
             each; a depth by the Report's bound alone gives the 192 of the queue, under a bound of 720",
        ),
        (
            3_000,
            [18, 10, 5, 0, 10, 5],
            "18 commands: 15 slots, 5 kept, 10 reads",
        ),
        (
            2_834,
            [17, 9, 5, 0, 9, 5],
            "17.004 commands, rounded down: 14 slots, 5 kept, 9 reads",
        ),
        (2_833, today, "16.998 commands, rounded down to 16"),
        (2_667, today, "16.002 commands, rounded down to 16"),
        (
            2_666,
            today,
            "15.996 commands round down to 15, under the 16 of the ebs shape, which the table keeps",
        ),
        (
            1_000,
            today,
            "6 commands, under the 16 of the ebs shape, which the table keeps; a need with that floor \
             left out gives a table of 6, which the rule refuses by its table depth",
        ),
        (
            356,
            today,
            "2 commands, under the 16 of the ebs shape, which the bound of 16.02 admits",
        ),
    ];
    for (operations, held, worked) in rows {
        assert_eq!(
            by(Some(operations), None),
            Ok(held),
            "{operations} operations a second: {worked}"
        );
    }
    let joined = AttachShape {
        write_join: 262_144,
        ..EBS
    };
    for operations in [2_833, 1_000, 356] {
        let shaped = ebs(192, &host(Some(operations), None)).expect("the ebs shape");
        assert_eq!(
            (shaped.shape, shaped.write_commands, shaped.open_writes),
            (joined, 5, 5),
            "{operations} operations a second keep the ebs shape member for member"
        );
    }
    assert_eq!(
        by(Some(355), None),
        Err(ShapeRefusal::ReportBound {
            bound: 15,
            today: 16
        }),
        "the floor raises no bound: 355 operations a second end 15.975 commands in the 45 ms"
    );
    let io2 = ebs(192, &host(Some(16_000), None)).expect("16,000 operations a second");
    assert_eq!(
        (io2.open_writes, io2.read_buffers, io2.write_buffers),
        (23, 256, 96),
        "23 PUTs of one command each hold 23 writes open, and the buffers follow the byte grants"
    );
    let placed = |free| {
        let host = HostGrant {
            free_slots: Some(free),
            ..host(Some(16_000), None)
        };
        ebs(192, &host).map(|shaped| (row(&shaped), shaped.open_writes, shaped.small_puts))
    };
    assert_eq!(
        placed(1_000),
        Ok(([96, 70, 23, 0, 70, 23], 23, 233)),
        "the small PUTs take the places that 23 PUTs leave of 256, 233, under the 468 that 1,000 free \
         slots hold beside the 64 of 32 PUTs; the table, the reads and the open writes stay the need's"
    );
    assert_eq!(
        placed(100),
        Ok(([96, 70, 23, 0, 70, 23], 23, 18)),
        "100 free slots hold 18 small places beside those 64"
    );
    assert_eq!(
        by(Some(3_000), Some(131_072_000)),
        Ok([18, 10, 5, 3, 10, 5]),
        "the bytes end 500 commands a second, 22 in the 45 ms, and the need of 3,000 operations is 18; \
         six operations for each buffer of the bytes read it in four commands"
    );
    assert_eq!(
        by(Some(4_000), Some(131_072_000)),
        Ok([22, 14, 5, 3, 14, 5]),
        "the need of 4,000 operations is 24 and the bound 22; a need taken from the lesser rate, 500 \
         commands a second, gives 3 and so the 16 of the ebs shape"
    );
    assert_eq!(
        by(Some(64_000), Some(4_194_304_000)),
        Ok([192, 128, 61, 3, 128, 32]),
        "the bytes end 16,000 commands a second, 720 in the 45 ms, and the need of 64,000 operations \
         is 384; a need taken from the lesser rate gives 96; four operations for each buffer of the \
         bytes read it in four commands, in the table of whole buffers"
    );
    assert_eq!(
        by(None, Some(4_194_304_000)),
        Ok([96, 70, 23, 0, 70, 23]),
        "bytes alone state no operations, so their 16,000 commands a second stand in: 96; a rule with \
         no need where no operations are stated gives the 192 of the queue"
    );
    assert_eq!(by(None, Some(32_000 * 262_144)), Ok(full));
    assert_eq!(
        by(None, Some(32_000 * 262_144 - 1)),
        Ok([191, 128, 60, 0, 128, 32]),
        "31,999 commands a second by the bytes alone"
    );
    let unreported = driver(192, 262_144, None);
    let rated = host(Some(16_000), None);
    let local = AttachShape::derive(Some(DeviceKind::Ebs), &unreported, CHUNK, &rated);
    assert_eq!(
        local.map(|shaped| row(&shaped)),
        Ok([192, 128, 63, 0, 128, 32]),
        "a device with no Reports takes no need: 191 slots beside the metadata command, 47 kept, 128 \
         reads, and of the 63 left the writes take all, under the 64 write buffers that 32 PUTs leave"
    );
}

#[test]
fn an_ebs_plan_of_172_856_operations_a_second_or_more_holds_a_write_command_for_each_slot_its_reads_leave()
 {
    let of = |operations, free| {
        let stated = HostGrant::stated(DeviceKind::Ebs, Some(operations), Some(4_194_304_000));
        let host = HostGrant {
            clients: 2,
            free_slots: Some(free),
            ..stated
        };
        let shaped = ebs(192, &host).expect("the rate plans");
        let counts = (shaped.puts, shaped.open_writes, shaped.write_buffers);
        (
            [
                u32::from(shaped.shape.table_depth),
                shaped.gets,
                shaped.write_commands,
            ],
            counts,
        )
    };
    let standing = ([179, 128, 48], (48, 49, 96));
    let raised = ([192, 128, 61], (48, 62, 109));
    for (operations, held) in [
        (64_000, standing),
        (128_000, standing),
        (172_855, standing),
        (172_856, raised),
        (200_000, raised),
        (256_000, raised),
    ] {
        assert_eq!(of(operations, 96), held, "{operations} operations a second");
    }
    assert_eq!(
        of(256_000, 64),
        ([192, 128, 61], (32, 62, 109)),
        "the 32 PUTs of 64 free slots leave the writes the same 61"
    );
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
    let io2 = host(Some(64_000), None);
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
                    read_buffer_bytes: shape.buffer_bytes,
                    write_buffers: 8,
                    gets: 8,
                    get_bytes: None,
                    puts: 4,
                    small_puts: 0,
                    open_writes: write_commands + 1 + lent,
                    maintain: match kind {
                        Some(DeviceKind::Nvme | DeviceKind::Ebs) => 4,
                        Some(DeviceKind::Hdd) => 6,
                        None => 1,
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
    let joined = AttachShape {
        write_join: 262_144,
        ..EBS
    };
    assert_eq!((unstated.shape, unstated.write_commands), (joined, 5));
    assert_eq!(
        unstated.shape,
        AttachShape {
            write_join: 262_144,
            ..AttachShape::EBS
        }
    );
    // Five write slots, the metadata slot and seven of the eight read slots: the 13 the lending gives today.
    assert_eq!(unstated.open_writes, 13);
}

/// The open writes of a result, lent read slots counted, each worked by hand. A PUT of one extent writes one
/// command of 262,144 bytes, so the io2 row's 32 PUTs hold 32 writes open of the 189 its lending would give
/// them. The gp3 row states both rates and writes a large object in four commands, so its 5 PUTs ask 20 and hold
/// the 5 write slots and the metadata slot, and at 256,000 operations 32 PUTs ask 128 and hold 61 and one. Neither
/// holds a read slot. A caller's bound of 20 holds 20 and changes no other member.
/// With no rate stated the `ebs` shape keeps the 13 its lending gives, a bound of 6 holds 6 and one of 46
/// leaves 13. A bound of zero is refused, since a PUT needs one write. A local drive writes an extent in two
/// commands of 131,072 bytes and keeps its read slots.
#[test]
fn the_open_writes_are_the_puts_commands_under_what_the_lending_gives_and_the_caller_s_bound() {
    let open = |host: &HostGrant| ebs(192, host).map(|shaped| shaped.open_writes);
    let io2 = host(Some(64_000), None);
    assert_eq!(open(&io2), Ok(32));
    assert_eq!(open(&host(Some(4_000), Some(125 * MIB))), Ok(6));
    assert_eq!(open(&host(Some(256_000), Some(4_000 * MIB))), Ok(62));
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
    assert_eq!(
        (local(192), local(896)),
        (Ok(24), Ok(24)),
        "the 23 PUTs of the row's 96 commands would hold 46 writes, of which the lending gives 23 + 1 on \
         either queue"
    );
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
            ..host(Some(64_000), None)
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
            free_slots: (stream.below(4) > 0).then(|| stream.below(300) as u32),
            owners: 1,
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

/// SHAPE-FOLLOWS-GRANT at the serving gate's comparison ([`AttachShape::admit_derived`]), over each kind's row on a
/// device that sends no Report, seven counts of free slots and every queue shorter than the row's: the result the
/// start attaches with holds each count that the plan's storage, index, arena and endpoint were built for at or
/// under the asked one, with the asked buffers. The counts are the read operations, the read commands, the table,
/// the write commands, the GETs, the large and the small PUTs, the open writes, the maintenance buffers and the
/// maintenance work.
///
/// A gate that returns the rule's result under the driver's queue as it stands fails each of the
/// pairs this case counts, where that result's small PUTs pass the asked ones.
#[test]
fn under_every_shorter_queue_the_gate_s_result_holds_no_count_above_the_one_it_asked() {
    let gate = |kind: DeviceKind, free_slots: Option<u32>, queue: u32| {
        let host = HostGrant {
            operations: (kind == DeviceKind::Ebs).then_some(64_000),
            clients: 2,
            free_slots,
            ..HostGrant::planned(kind)
        };
        let row = DriverGrant::expected(kind, None);
        let asked = AttachShape::derive(Some(kind), &row, CHUNK, &host).expect("the row's shape");
        let shape = asked.shape;
        let held = ShapeHeld {
            read_ops: shape.read_ops,
            read_commands: shape.read_commands,
            read_ahead: shape.read_ahead,
            read_buffer: shape.buffer_bytes,
            receive_buffer: shape.buffer_bytes,
            metadata_commands: shape.metadata_commands,
            write_join: shape.write_join,
            chunk: CHUNK,
        };
        let geometry = DeviceGeometry {
            capacity: MEDIA,
            max_transfer: row.transfer,
            block_size: 4096,
            queue_depth: queue,
        };
        let granted = (geometry, None);
        let kept = AttachShape::admit_derived(&held, granted, Some(kind), shape.table_depth, &host);
        let alone =
            AttachShape::derive(Some(kind), &driver(queue, row.transfer, None), CHUNK, &host);
        (asked, kept, alone)
    };
    let all = AttachShape::facts(DeviceKind::Hdd)
        .puts_all
        .expect("two classes");
    let (asked, kept, alone) = gate(DeviceKind::Hdd, Some(2_048), 24);
    let (kept, alone) = (kept.expect("24 commands"), alone.expect("24 commands"));
    assert_eq!((asked.puts, asked.small_puts), (32, all - 32));
    assert_eq!((alone.puts, alone.small_puts), (15, all - 15));
    assert_eq!((kept.puts, kept.small_puts), (15, all - 32));
    let (mut lowered, mut refused, mut passed) = (0_u32, 0_u32, 0_u32);
    for kind in [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd] {
        let stated = [64, 66, 100, 512, 2_048, 4_096].map(Some);
        for free_slots in [None].into_iter().chain(stated) {
            for queue in 1..AttachShape::facts(kind).queue {
                let (asked, kept, alone) = gate(kind, free_slots, queue);
                let Ok(kept) = kept else {
                    refused += 1;
                    continue;
                };
                lowered += 1;
                passed += u32::from(alone.is_ok_and(|alone| alone.small_puts > asked.small_puts));
                let (above, below) = (asked.shape, kept.shape);
                assert_eq!(
                    (below.buffer_bytes, kept.read_buffers, kept.write_buffers),
                    (above.buffer_bytes, asked.read_buffers, asked.write_buffers),
                    "{kind} {free_slots:?} {queue}"
                );
                let counts = [
                    (below.read_ops, above.read_ops),
                    (below.read_commands, above.read_commands),
                    (u32::from(below.table_depth), u32::from(above.table_depth)),
                    (kept.write_commands, asked.write_commands),
                    (kept.gets, asked.gets),
                    (kept.puts, asked.puts),
                    (kept.small_puts, asked.small_puts),
                    (kept.open_writes, asked.open_writes),
                    (kept.maintenance_buffers(), asked.maintenance_buffers()),
                    (kept.maintain, asked.maintain),
                ];
                assert!(
                    counts.iter().all(|(lower, upper)| lower <= upper),
                    "{kind} {free_slots:?} {queue}: {kept:?} under {asked:?}"
                );
            }
        }
    }
    assert!(
        lowered > 1_000 && refused > 100 && passed > 100,
        "{lowered} results, {refused} refusals, {passed} results whose rule alone passes the asked small PUTs"
    );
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
    let (mut derived, mut refused, mut bounded) = (0_u32, 0_u32, 0_u32);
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
            free_slots: (stream.below(4) > 0).then(|| stream.below(300) as u32),
            owners: 1 + stream.below(5) as u16,
        };
        let today =
            AttachShape::derive(Some(kind), &driver, CHUNK, &HostGrant::UNSTATED).expect("today");
        let result =
            AttachShape::derive_by(Some(&following(kind)), Some(kind), &driver, CHUNK, &host);
        let stated = host.operations.is_some() || host.bytes.is_some();
        let most = host.open_writes.unwrap_or(u32::MAX);
        let unjoined = kind != DeviceKind::Nvme && transfer < 262_144;
        let shaped = match result {
            Ok(shaped) if unjoined || (report.is_some() && !stated) => {
                let held = Shaped {
                    open_writes: today.open_writes.min(most),
                    small_puts: shaped.small_puts,
                    ..today
                };
                assert_eq!(shaped, held, "{driver:?} {host:?}");
                let rate = host.commands_a_second(shaped.shape.buffer_bytes);
                if let Some((report, rate)) = report.zip(rate) {
                    let ends = report.deadline_us.saturating_sub(10_000) * rate / 2_000_000;
                    assert!(
                        u64::from(shaped.shape.table_depth) <= ends,
                        "{driver:?} {host:?}: the volume ends {ends} commands ahead of a Report's deadline"
                    );
                    bounded += 1;
                }
                let free = host.free_slots.unwrap_or(0);
                assert!(
                    (shaped.puts + shaped.small_puts) * 2 <= free.max(HostGrant::SPARE_SLOTS),
                    "{driver:?} {host:?}"
                );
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
        let by_bytes = shaped.get_bytes.is_some();
        assert_eq!(by_bytes, kind == DeviceKind::Nvme, "{context}");
        // The commands of the largest object the host admits, worked from the stated rates alone.
        let cut = match (kind, host.operations, host.bytes) {
            (DeviceKind::Ebs, Some(operations), Some(bytes)) => {
                let most = if operations >= 172_856 { 8 } else { 4 };
                let afforded = u128::from(operations) * 262_144 / u128::from(bytes);
                [8, 4, 2]
                    .into_iter()
                    .find(|cut| *cut <= most && u128::from(*cut) <= afforded)
            }
            _ => None,
        };
        let cut = cut.unwrap_or(1);
        let commands = (262_144 / shape.buffer_bytes) * host.extents.max(1) * cut;
        assert_eq!(
            u32::from(shape.read_ahead),
            (commands - 1).min(7),
            "{context}"
        );
        let held = crate::net::buffers_a_read(shape.read_ahead, commands);
        if let Some(bytes) = shaped.get_bytes {
            assert_eq!(bytes, 7_300_000 / u64::from(host.owners), "{context}");
            assert_eq!(shaped.gets, shape.read_commands, "{context}");
        } else {
            assert!(shaped.gets * held <= shaped.read_buffers, "{context}");
            assert!(shaped.gets <= shape.read_commands, "{context}");
        }
        assert_eq!(
            crate::net::gets_backed(shape.read_ops, shaped.read_buffers, held, by_bytes),
            shaped.gets,
            "{context}"
        );
        assert!(
            shape.read_commands <= shaped.gets * (1 + u32::from(shape.read_ahead)),
            "{context}"
        );
        assert!(
            shaped.puts <= PUTS_MAX.min(shaped.write_commands),
            "{context}"
        );
        let free = host.free_slots.unwrap_or(HostGrant::SPARE_SLOTS);
        assert!(shaped.puts * 2 <= free, "{context}");
        assert!(
            (shaped.puts + shaped.small_puts) * 2 <= free.max(HostGrant::SPARE_SLOTS),
            "{context}"
        );
        assert!(
            shaped.write_commands + shaped.puts <= shaped.write_buffers,
            "{context}"
        );
        let part = u64::from(shaped.read_buffer_bytes);
        assert!(
            u64::from(shaped.read_buffers) * part <= host.read_bytes,
            "{context}"
        );
        let parts = shape.buffer_bytes / shaped.read_buffer_bytes;
        assert_eq!(
            (parts * shaped.read_buffer_bytes, part % u64::from(CHUNK)),
            (shape.buffer_bytes, 0),
            "{context}"
        );
        assert!(parts == 1 || kind == DeviceKind::Ebs, "{context}");
        match (kind, host.operations, host.bytes) {
            (DeviceKind::Ebs, Some(operations), Some(bytes)) => {
                let (afforded, stated) = (u128::from(operations) * u128::from(part), bytes);
                assert!(parts == 1 || u128::from(stated) <= afforded, "{context}");
                assert!(parts == 4 || afforded < 2 * u128::from(stated), "{context}");
            }
            _ => assert_eq!(parts, 1, "{context}"),
        }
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
        // Several commands a large object take the slots of the write and metadata shares, and no read slot.
        let shares = shaped.write_commands + shape.metadata_commands;
        let put = put.max(put.saturating_mul(parts).min(shares));
        assert!(
            (1..=lending.min(most).min(put)).contains(&shaped.open_writes),
            "{context}"
        );
        let floor = today.shape;
        let (join, reads) = match (kind, floor.buffer_bytes) {
            (DeviceKind::Hdd, 262_144) => (262_144, 8),
            (DeviceKind::Ebs, 262_144) => (262_144, u32::MAX),
            (DeviceKind::Nvme, 131_072) => (131_072, u32::MAX),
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
        derived > 10_000 && refused > 8_000 && bounded > 10_000,
        "{derived} derived, {refused} refused and {bounded} that keep today's table under a Report"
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
        read_buffer_bytes: 262_144,
        write_buffers: 96,
        gets: 8,
        get_bytes: None,
        puts: 32,
        small_puts: 0,
        open_writes: 29,
        maintain: 6,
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
            (writes, writes.min(32), writes.min(29)),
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
            read_buffer_bytes: transfer,
            write_buffers: 8,
            gets: 8,
            get_bytes: None,
            puts: 4,
            small_puts: 0,
            open_writes: 8,
            maintain: 6,
        };
        let lower = hdd(&driver(48, transfer, None), &host(None, None));
        assert_eq!(lower, Ok(unjoined), "{transfer}");
    }
    let reported = Shaped {
        shape: joined,
        write_commands: 5,
        read_buffers: 64,
        read_buffer_bytes: 262_144,
        write_buffers: 8,
        gets: 8,
        get_bytes: None,
        puts: 4,
        small_puts: 0,
        open_writes: 6,
        maintain: 6,
    };
    let under_reports = hdd(&driver(48, 262_144, REPORT), &host(None, None));
    assert_eq!(under_reports, Ok(reported));
}

#[test]
fn a_drive_of_two_queue_pairs_holds_168_gets_and_divides_7_300_000_bytes_among_its_owners() {
    let asked = DriverGrant::expected(DeviceKind::Nvme, None);
    assert_eq!(asked.queue, 192, "two queue pairs of 96 commands");
    let planned = HostGrant::planned(DeviceKind::Nvme);
    assert_eq!(
        planned.read_bytes / 131_072,
        288,
        "a buffer for each of 168 GETs and two more for each of the 55 records of more than one command \
         that 7,300,000 bytes hold are 278"
    );
    let gets = |host: HostGrant, driver: &DriverGrant| {
        AttachShape::derive(Some(DeviceKind::Nvme), driver, CHUNK, &host)
            .map(|shaped| (row(&shaped), shaped.get_bytes))
    };
    let shares = [
        (0, 7_300_000),
        (1, 7_300_000),
        (2, 3_650_000),
        (3, 2_433_333),
        (5, 1_460_000),
    ];
    for (owners, bytes) in shares {
        let host = HostGrant { owners, ..planned };
        assert_eq!(
            gets(host, &asked),
            Ok(([192, 168, 23, 1, 168, 23], Some(bytes))),
            "{owners} owners: the 96 commands of the second queue pair are read commands beside the 72, \
             with a GET for each, and the bytes are divided"
        );
    }
    let fewer = HostGrant {
        read_bytes: 20 * MIB,
        ..planned
    };
    assert_eq!(
        gets(fewer, &asked),
        Ok(([184, 160, 23, 1, 160, 23], Some(7_300_000))),
        "160 buffers hold 160 GETs"
    );
    let pair = driver(96, 131_072, None);
    assert_eq!(
        gets(planned, &pair),
        Ok(([96, 72, 23, 1, 72, 23], Some(7_300_000))),
        "one queue pair: the table of 96 with its 72 GETs, under the byte limit"
    );
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        let report = (kind == DeviceKind::Ebs).then_some(REPORT).flatten();
        let driver = DriverGrant::expected(kind, report);
        let of = |owners| {
            let host = HostGrant {
                owners,
                ..host(Some(16_000), None)
            };
            AttachShape::derive(Some(kind), &driver, CHUNK, &host)
        };
        let alone = of(1).expect("the kind's row under a stated rate");
        assert_eq!(alone.get_bytes, None, "{kind}");
        assert_eq!(
            of(3),
            Ok(alone),
            "{kind}: the owners of a drive move no count"
        );
    }
    let ebs = DriverGrant::expected(DeviceKind::Ebs, REPORT);
    assert_eq!(
        (
            ebs.queue,
            DriverGrant::expected(DeviceKind::Hdd, None).queue
        ),
        (192, 48),
        "the rows of ebs and hdd ask their own queues"
    );
}

/// Each row is worked by hand: the operations stated for each 262,144 bytes of the stated bytes, rounded down to
/// 1, 2 or 4, with the table of whole buffers beside it. From 172,856 operations on a read holds seven commands ahead
/// over the same buffers. A volume of 16,000 operations at 500,000,000 bytes a second and one of 64,000 at
/// 1,000,000,000 afford eight and keep four. A rule that counted the GETs from the shorter buffers
/// gives the row of 64,000 operations 142 reads and 47 writes, a rule that rounded 3 up gives 48,000 operations
/// four commands, and a rule that read one rate gives the last two rows four.
#[test]
fn two_stated_rates_read_a_buffer_in_the_commands_their_operations_afford_up_to_four() {
    const IO2: u64 = 16_000 * 262_144;
    let full = |ahead| [192, 128, 61, ahead, 128, 32];
    let rows = [
        (
            Some(16_000),
            Some(4_000_000_000),
            [96, 70, 23, 0, 70, 23],
            1,
        ),
        (Some(15_625), Some(IO2), [93, 68, 22, 0, 68, 22], 1),
        (Some(16_000), Some(IO2), [96, 70, 23, 0, 70, 23], 1),
        (Some(31_999), Some(IO2), [191, 128, 60, 0, 128, 32], 1),
        (Some(32_000), Some(IO2), full(1), 2),
        (Some(48_000), Some(IO2), full(1), 2),
        (Some(63_999), Some(IO2), full(1), 2),
        (Some(64_000), Some(IO2), full(3), 4),
        (
            Some(64_000),
            Some(1_000_000_000),
            [171, 126, 42, 3, 126, 32],
            4,
        ),
        (Some(16_000), Some(500_000_000), [85, 62, 20, 3, 62, 20], 4),
        (Some(172_855), Some(4_000_000_000), full(3), 4),
        (Some(172_856), Some(4_000_000_000), full(7), 4),
        (Some(256_000), Some(4_000_000_000), full(7), 4),
        (Some(256_000), None, full(0), 1),
        (None, Some(64_000 * 65_536), [96, 70, 23, 0, 70, 23], 1),
    ];
    for (operations, bytes, held, parts) in rows {
        let shaped = ebs(192, &host(operations, bytes)).expect("the rates plan");
        assert_eq!(
            (row(&shaped), shaped.read_buffers, shaped.read_buffer_bytes),
            (held, 256 * parts, 262_144 / parts),
            "{operations:?} operations and {bytes:?} bytes a second"
        );
        let few = AttachShape::facts(DeviceKind::Ebs)
            .few_cut(
                shaped.shape.read_ahead,
                shaped.shape.buffer_bytes,
                shaped.read_buffer_bytes,
            )
            .map(|few| (few.others, few.parts));
        let owed = (operations >= Some(172_856) && bytes.is_some()).then_some((16, 8));
        assert_eq!(
            few, owed,
            "{operations:?} operations and {bytes:?} bytes a second"
        );
    }
    let two = HostGrant {
        extents: 2,
        ..host(Some(64_000), Some(4_194_304_000))
    };
    let two = ebs(192, &two).expect("the rates plan two extents");
    assert_eq!(
        (two.shape.read_ahead, two.read_buffer_bytes),
        (7, 65_536),
        "two extents of four commands read as many ahead as one of eight"
    );
    let short = AttachShape::facts(DeviceKind::Ebs).few_cut(7, 131_072, 65_536);
    assert_eq!(
        short, None,
        "eight commands of 131,072 bytes hold 16,384 each"
    );
    // A part in eight of 262,144 bytes holds 32,768: the write part that the read buffers give holds one.
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        for (part, holds) in [
            (8_192, false),
            (16_384, false),
            (32_768, true),
            (65_536, true),
            (262_144, true),
        ] {
            let few = AttachShape::facts(kind).few_cut(7, 262_144, part);
            assert_eq!(
                few.is_some(),
                holds,
                "{kind:?}, a write part of {part} bytes"
            );
        }
    }
}

/// A read buffer holds whole chunks and the first command's windows: 8,192 bytes at a chunk of 4,096 and one
/// chunk at a longer one. A rule that cut every buffer in four gives the chunks of 131,072 and 262,144 bytes a
/// buffer of half and of a quarter of a chunk.
#[test]
fn a_read_buffer_shorter_than_the_attach_shape_s_holds_whole_chunks_of_the_record() {
    let host = host(Some(256_000), Some(4_000_000_000));
    let driver = driver(192, 262_144, REPORT);
    for (chunk, part, ahead) in [
        (4_096, 65_536, 7),
        (8_192, 65_536, 7),
        (65_536, 65_536, 3),
        (131_072, 131_072, 1),
        (262_144, 262_144, 0),
    ] {
        let shaped = AttachShape::derive(Some(DeviceKind::Ebs), &driver, chunk, &host);
        let shaped = shaped.expect("the rates plan");
        assert_eq!(
            (shaped.read_buffer_bytes, shaped.shape.read_ahead),
            (part, ahead),
            "a chunk of {chunk} bytes"
        );
    }
}

/// The gate compares an arena's read buffers with the length of the derived read commands and its receive
/// buffers with the attach shape's. A gate that held both pools to the attach shape's length admits the arena of
/// whole buffers on the volume of 256,000 operations, whose reads would then leave in one command each.
#[test]
fn the_gate_holds_an_arena_s_read_buffers_to_the_length_the_stated_rates_give_a_read_command() {
    let row = DriverGrant::expected(DeviceKind::Ebs, None);
    let geometry = DeviceGeometry {
        capacity: MEDIA,
        max_transfer: row.transfer,
        block_size: 4096,
        queue_depth: row.queue,
    };
    for (operations, part, other) in [(256_000, 65_536, 262_144), (16_000, 262_144, 65_536)] {
        let host = host(Some(operations), Some(4_000_000_000));
        let asked = AttachShape::derive(Some(DeviceKind::Ebs), &row, CHUNK, &host);
        let asked = asked.expect("the rates plan");
        let shape = asked.shape;
        let gate = |read_buffer| {
            let held = ShapeHeld {
                read_ops: shape.read_ops,
                read_commands: shape.read_commands,
                read_ahead: shape.read_ahead,
                read_buffer,
                receive_buffer: shape.buffer_bytes,
                metadata_commands: shape.metadata_commands,
                write_join: shape.write_join,
                chunk: CHUNK,
            };
            let granted = (geometry, None);
            AttachShape::admit_derived(
                &held,
                granted,
                Some(DeviceKind::Ebs),
                shape.table_depth,
                &host,
            )
        };
        assert_eq!(gate(part), Ok(asked), "{operations} operations a second");
        assert_eq!(
            gate(other),
            Err(ShapeRefusal::Departs {
                member: ShapeMember::ReadBuffer,
                held: other,
                shape: part,
            }),
            "{operations} operations a second"
        );
    }
}
