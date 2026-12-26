use super::*;
use crate::storage::store_tests::record;

fn lost(record: &ShardRecord) -> (VolumeId, Health) {
    (record.active, Health::Lost)
}

fn next_of(record: &ShardRecord) -> Request {
    Request {
        namespace: record.namespace,
        shard: record.shard,
        generation: ShardGeneration::new(record.generation.get() + 1).unwrap(),
    }
}

/// An impaired volume is retained at any AZ count. Loss evidence about a volume a flip already displaced retains the
/// shard, so a restarted reconciler holding that evidence never provisions a second replacement. A permanent loss
/// alone in its AZ provisions the next generation; a loss beside another impaired or lost volume holds for that
/// replacement, and a loss at the last generation holds with none.
#[test]
fn only_an_isolated_permanent_loss_provisions_and_correlated_impairment_holds() {
    let held = record();
    for others in [0, 1, 4] {
        for health in [Health::Available, Health::Impaired] {
            assert_eq!(
                decide(&held, (held.active, health), others),
                Decision::Retain
            );
        }
        let displaced = VolumeId::new("vol-0f").unwrap();
        assert_eq!(
            decide(&held, (displaced, Health::Lost), others),
            Decision::Retain
        );
    }
    assert_eq!(
        decide(&held, lost(&held), 0),
        Decision::Provision(next_of(&held))
    );
    assert_eq!(
        decide(&held, lost(&held), 1),
        Decision::Hold(Some(next_of(&held)))
    );
    let at = |g: u32| ShardRecord {
        generation: ShardGeneration::new(u64::from(g)).unwrap(),
        ..held
    };
    let before_last = at(u32::MAX - 2);
    assert_eq!(
        decide(&before_last, lost(&before_last), 0),
        Decision::Provision(next_of(&before_last))
    );
    for last in [at(u32::MAX - 1), at(u32::MAX)] {
        assert_eq!(decide(&last, lost(&last), 0), Decision::Hold(None));
    }
}

pub(crate) fn receipt() -> Receipt {
    Receipt {
        request: next_of(&record()),
        layout: crate::failover::sim::layout(),
        attempt: 1,
        phase: Phase::Open,
        held: false,
        released: false,
        fence: None,
        judged: None,
        cause: crate::failover::loss::Cause::Loss,
    }
}

fn created(volume: &str) -> Phase {
    Phase::Created(VolumeId::new(volume).unwrap())
}

/// The token binds one create attempt of one replacement: each other namespace, shard, generation or attempt yields
/// another token, each 59 ASCII bytes, and the phase and the release leave it, so a retry after a lost response
/// repeats the request the provider deduplicates.
#[test]
fn the_provisioning_token_is_specific_to_its_generation_and_attempt() {
    let base = receipt();
    let request = base.request;
    assert_eq!(
        base.token(),
        "73696d756c617465642d73746f726531-00000007-00000004-00000001",
        "the namespace `simulated-store1`, shard 7, generation 4 and attempt 1 in lowercase hex"
    );
    for (phase, held) in [
        (Phase::Open, true),
        (Phase::Issued, false),
        (created("vol-0c"), false),
    ] {
        let same = Receipt {
            phase,
            held,
            released: !held,
            ..base.clone()
        };
        assert_eq!(same.token(), base.token());
    }
    let others = [
        Receipt {
            attempt: 2,
            ..base.clone()
        },
        Receipt {
            request: Request {
                generation: ShardGeneration::new(request.generation.get() + 1).unwrap(),
                ..request
            },
            ..base.clone()
        },
        Receipt {
            request: Request {
                shard: Shard::new(request.shard.get() + 1).unwrap(),
                ..request
            },
            ..base.clone()
        },
        Receipt {
            request: Request {
                namespace: Namespace::new([0x7e; 16]).unwrap(),
                ..request
            },
            ..base.clone()
        },
    ];
    for other in &others {
        assert_ne!(other.token(), base.token(), "{other:?}");
    }
    for token in others.iter().chain([&base]).map(Receipt::token) {
        assert_eq!(token.len(), 59);
        assert!(token.is_ascii());
    }
}

/// The receipt codec decodes exactly its encodings, and a volume field appears exactly in the created phase and in a
/// hold latched over it; a released hold and a generation of `2^32 - 1` refuse. Its successor rule keeps the namespace and shard, never lowers the generation, and within a
/// generation keeps the layout and a release and never lowers the attempt or replaces a volume recorded for the
/// attempt; a raised attempt reopens the receipt, a hold may latch over any unheld phase, and a receipt leaves a hold
/// only in the write that marks it released, which no other write makes.
/// Within an attempt, the phase advances from open to issued to created, and a hold and its release keep the phase.
#[test]
fn the_receipt_codec_and_successor_rule() {
    let base = receipt();
    let made = Receipt {
        phase: created("vol-0c"),
        ..base.clone()
    };
    let volume = VolumeId::new("vol-0c").unwrap();
    for phase in [Phase::Open, Phase::Issued, created("vol-0c")] {
        for (held, released) in [(false, false), (true, false), (false, true), (true, true)] {
            let value = Receipt {
                phase,
                held,
                released,
                ..base.clone()
            };
            let decoded = match (held, released) {
                (true, true) => Err(CodecError::Flag),
                _ => Ok(value.clone()),
            };
            assert_eq!(Receipt::decode(&value.encode()), decoded, "{value:?}");
            assert_eq!(value.encode().len(), RECEIPT_LEN);
        }
    }
    let last = Receipt {
        request: Request {
            generation: ShardGeneration::new(u64::from(u32::MAX)).unwrap(),
            ..base.request
        },
        ..base.clone()
    };
    assert_eq!(Receipt::decode(&last.encode()), Err(CodecError::Field));
    let patched = |value: &Receipt, at: usize, with: &[u8]| {
        let mut bytes = value.encode();
        bytes[at..at + with.len()].copy_from_slice(with);
        Receipt::decode(&bytes)
    };
    let bytes = made.encode();
    assert_eq!(
        Receipt::decode(&bytes[..bytes.len() - 1]),
        Err(CodecError::Length)
    );
    assert_eq!(patched(&made, 0, b"RPLX"), Err(CodecError::Magic));
    assert_eq!(patched(&made, 4, &[0, 2]), Err(CodecError::Version));
    for (name, at, with) in [
        ("zero namespace", 6, &[0u8; 16][..]),
        ("zero shard", 22, &[0; 4][..]),
        ("zero generation", 26, &[0; 4][..]),
        ("zero attempt", 30, &[0; 4][..]),
    ] {
        assert_eq!(patched(&made, at, with), Err(CodecError::Field), "{name}");
    }
    assert_eq!(patched(&made, 54, &[3]), Err(CodecError::Flag));
    assert_eq!(patched(&made, 55, &[2]), Err(CodecError::Flag));
    assert_eq!(patched(&made, 56, &[2]), Err(CodecError::Flag));
    let field = &bytes[57..];
    for open in [
        base.clone(),
        Receipt {
            phase: Phase::Issued,
            ..base.clone()
        },
    ] {
        assert_eq!(patched(&open, 57, field), Err(CodecError::Flag), "{open:?}");
    }
    assert_eq!(patched(&made, 57, &[0]), Err(CodecError::Field));
    assert_eq!(patched(&made, 57, &[0; VOLUME]), Err(CodecError::Field));

    let raised = Receipt {
        attempt: 2,
        ..base.clone()
    };
    let later = Receipt {
        request: Request {
            generation: ShardGeneration::new(base.request.generation.get() + 1).unwrap(),
            ..base.request
        },
        ..base.clone()
    };
    let issued = Receipt {
        phase: Phase::Issued,
        ..base.clone()
    };
    let hold = |receipt: &Receipt| Receipt {
        held: true,
        ..receipt.clone()
    };
    let release = |receipt: &Receipt| Receipt {
        released: true,
        ..receipt.clone()
    };
    let (held, held_issued, held_made) = (hold(&base), hold(&issued), hold(&made));
    let (released, released_issued, released_made) =
        (release(&base), release(&issued), release(&made));
    assert_eq!(held_made.phase.volume(), Some(volume));
    for (next, prior) in [
        (&issued, &base),
        (&made, &issued),
        (&made, &base),
        (&raised, &made),
        (&raised, &issued),
        (&later, &raised),
        (&later, &issued),
        (&held, &base),
        (&released, &held),
        (&held_issued, &issued),
        (&released_issued, &held_issued),
        (&held_made, &made),
        (&released_made, &held_made),
        (&later, &held),
    ] {
        assert_eq!(next.succeeds(prior), Ok(()), "{next:?} after {prior:?}");
    }
    let moved = Receipt {
        phase: created("vol-0d"),
        ..base.clone()
    };
    for (next, prior) in [
        (&base, &raised),
        (&base, &later),
        (&moved, &made),
        (&base, &made),
        (&issued, &made),
        (&base, &issued),
        (&released, &held_issued),
        (&base, &released),
        (&base, &held),
        (&raised, &held),
        (&made, &held_made),
        (&held, &held_made),
        (&released, &base),
    ] {
        assert_eq!(
            next.succeeds(prior),
            Err(SuccessorRule::State),
            "{next:?} after {prior:?}"
        );
    }
    let relaid = Receipt {
        layout: Layout {
            units: base.layout.units + 1,
            ..base.layout
        },
        ..base.clone()
    };
    assert_eq!(relaid.succeeds(&base), Err(SuccessorRule::Layout));
    let other = Receipt {
        request: Request {
            shard: Shard::new(base.request.shard.get() + 1).unwrap(),
            ..base.request
        },
        ..base.clone()
    };
    assert_eq!(other.succeeds(&base), Err(SuccessorRule::Identity));
}

/// The fixed bytes test `Receipt::encode` and `Receipt::decode` independently against the stored layout of format 1
/// and of format 2. A round trip passes if `Receipt::encode` and `Receipt::decode` agree on the same incorrect
/// layout.
#[test]
fn a_receipt_encodes_its_stored_bytes() {
    const NAMESPACE: [u8; 16] = [
        0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x7b, 0x7c, 0x7d, 0x7e,
        0x7f,
    ];
    let held = Receipt {
        request: Request {
            namespace: Namespace::new(NAMESPACE).unwrap(),
            shard: Shard::new(0x0102_0304).unwrap(),
            generation: ShardGeneration::new(0x1112_1314).unwrap(),
        },
        layout: Layout {
            units: 0x3132_3334_3536_3738,
            slots: 0x4142_4344,
            slot_units: 0x5152_5354,
            entries: 0x6162_6364,
        },
        attempt: 0x2122_2324,
        phase: created("vol-0123456789abcdef0"),
        held: true,
        released: false,
        fence: None,
        judged: None,
        cause: Cause::Loss,
    };
    let stored = |format: u8, held: u8, released: u8| {
        [
            &b"RPLC"[..],
            &[0, format],
            &NAMESPACE,
            &[0x01, 0x02, 0x03, 0x04],
            &[0x11, 0x12, 0x13, 0x14],
            &[0x21, 0x22, 0x23, 0x24],
            &[0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38],
            &[0x41, 0x42, 0x43, 0x44],
            &[0x51, 0x52, 0x53, 0x54],
            &[0x61, 0x62, 0x63, 0x64],
            &[2, held, released],
            &[21],
            b"vol-0123456789abcdef0",
        ]
        .concat()
    };
    assert_eq!(stored(1, 1, 0).len(), RECEIPT_LEN);
    assert_eq!(held.encode(), stored(1, 1, 0));
    assert_eq!(Receipt::decode(&stored(1, 1, 0)), Ok(held.clone()));
    let released = Receipt {
        held: false,
        released: true,
        ..held.clone()
    };
    assert_eq!(released.encode(), stored(1, 0, 1));
    assert_eq!(Receipt::decode(&stored(1, 0, 1)), Ok(released));

    let marked = Receipt {
        fence: Some(FenceMark {
            volume: VolumeId::new("vol-0fedcba9876543210").unwrap(),
            streak: 0x8182_8384,
            origin_us: 0x9192_9394_9596_9798,
        }),
        ..held
    };
    let stored_marked = [
        &stored(2, 1, 0)[..],
        &[21],
        b"vol-0fedcba9876543210",
        &[0x81, 0x82, 0x83, 0x84],
        &[0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98],
    ]
    .concat();
    assert_eq!(stored_marked.len(), RECEIPT_FENCE_LEN);
    assert_eq!(marked.encode(), stored_marked);
    assert_eq!(Receipt::decode(&stored_marked), Ok(marked));
}

/// A zero attempt alone refuses `Field` and a held byte of 2 alone refuses `Flag`. The attempt lies before the held
/// flag in the layout, so a receipt with both refuses `Field`, the refusal of its first failing field.
#[test]
fn a_receipt_with_a_zero_attempt_and_a_bad_held_flag_refuses_the_attempt_first() {
    // The attempt's four bytes follow the magic, the version, the namespace, the shard and the generation.
    const ATTEMPT_AT: usize = 4 + 2 + 16 + 4 + 4;
    // The held flag's byte follows the attempt, the layout and the phase byte.
    const HELD_AT: usize = ATTEMPT_AT + 4 + 20 + 1;
    let valid = receipt().encode();
    assert_eq!(valid.len(), RECEIPT_LEN);
    assert!(
        Receipt::decode(&valid).is_ok(),
        "control: the receipt decodes"
    );
    assert_eq!(valid[ATTEMPT_AT..ATTEMPT_AT + 4], 1u32.to_be_bytes());
    assert_eq!(valid[HELD_AT], 0);

    let mut zero_attempt = valid.clone();
    zero_attempt[ATTEMPT_AT..ATTEMPT_AT + 4].fill(0);
    assert_eq!(
        Receipt::decode(&zero_attempt).err(),
        Some(CodecError::Field),
        "control: a zero attempt alone"
    );
    let mut bad_held = valid.clone();
    bad_held[HELD_AT] = 2;
    assert_eq!(
        Receipt::decode(&bad_held).err(),
        Some(CodecError::Flag),
        "control: a held byte of 2 alone"
    );

    let mut both = zero_attempt;
    both[HELD_AT] = 2;
    assert_eq!(
        Receipt::decode(&both).err(),
        Some(CodecError::Field),
        "the attempt precedes the held flag in the layout"
    );
}

/// The single-fault controls produce distinct error kinds, so the double-fault result identifies which field
/// `Receipt::decode` checks first.
#[test]
fn a_receipt_with_a_bad_phase_byte_and_a_bad_volume_field_refuses_the_phase_first() {
    // The phase byte follows the magic, the version, the namespace, the shard, the generation, the attempt and the
    // layout.
    const PHASE_AT: usize = 4 + 2 + 16 + 4 + 4 + 4 + 20;
    // The volume field follows the phase byte and the held and released flags. Its first byte is the length of the
    // volume name, and the shortest volume name is longer than one byte.
    const VOLUME_AT: usize = PHASE_AT + 1 + 1 + 1;
    let valid = receipt().encode();
    assert_eq!(valid.len(), VOLUME_AT + VOLUME);
    assert!(
        Receipt::decode(&valid).is_ok(),
        "control: the receipt decodes"
    );
    assert_eq!(valid[PHASE_AT], 0);
    assert_eq!(valid[VOLUME_AT..], [0; VOLUME]);

    let mut bad_phase = valid.clone();
    bad_phase[PHASE_AT] = 3;
    assert_eq!(
        Receipt::decode(&bad_phase).err(),
        Some(CodecError::Flag),
        "control: a phase byte of 3 alone"
    );
    let mut bad_volume = valid.clone();
    bad_volume[VOLUME_AT] = 1;
    assert_eq!(
        Receipt::decode(&bad_volume).err(),
        Some(CodecError::Field),
        "control: a volume field whose length byte is 1 alone"
    );

    let mut both = bad_phase;
    both[VOLUME_AT] = 1;
    assert_eq!(
        Receipt::decode(&both).err(),
        Some(CodecError::Flag),
        "the phase byte precedes the volume field in the layout"
    );
}

/// The held-with-released check reads the held and released flags, which lie before the volume field. A volume
/// field that holds no volume name refuses `Field`, and so does a zero volume field under the created phase. A
/// receipt with held and released both set beside either one refuses `Flag`, the refusal of the flags.
#[test]
fn a_held_and_released_receipt_with_a_bad_volume_field_refuses_the_flags_first() {
    // The phase byte follows the magic, the version, the namespace, the shard, the generation, the attempt and the
    // layout. The held flag, the released flag and the volume field follow it in that order.
    const PHASE_AT: usize = 4 + 2 + 16 + 4 + 4 + 4 + 20;
    const HELD_AT: usize = PHASE_AT + 1;
    const RELEASED_AT: usize = HELD_AT + 1;
    const VOLUME_AT: usize = RELEASED_AT + 1;
    let valid = receipt().encode();
    assert_eq!(valid.len(), VOLUME_AT + VOLUME);
    assert!(
        Receipt::decode(&valid).is_ok(),
        "control: the receipt decodes"
    );
    assert_eq!(valid[PHASE_AT..VOLUME_AT], [0; 3]);
    assert_eq!(valid[VOLUME_AT..], [0; VOLUME]);

    let mut both_flags = valid.clone();
    both_flags[HELD_AT] = 1;
    both_flags[RELEASED_AT] = 1;
    assert_eq!(
        Receipt::decode(&both_flags).err(),
        Some(CodecError::Flag),
        "control: held and released both set alone"
    );
    // A volume field whose length byte is 1 holds no volume name.
    let mut bad_volume = valid.clone();
    bad_volume[VOLUME_AT] = 1;
    assert_eq!(
        Receipt::decode(&bad_volume).err(),
        Some(CodecError::Field),
        "control: a volume field whose length byte is 1 alone"
    );
    let mut no_volume = valid.clone();
    no_volume[PHASE_AT] = 2;
    assert_eq!(
        Receipt::decode(&no_volume).err(),
        Some(CodecError::Field),
        "control: the created phase over a zero volume field alone"
    );

    let mut flags_and_volume = both_flags.clone();
    flags_and_volume[VOLUME_AT] = 1;
    assert_eq!(
        Receipt::decode(&flags_and_volume).err(),
        Some(CodecError::Flag),
        "the released flag precedes the volume field in the layout"
    );
    let mut flags_and_phase = both_flags;
    flags_and_phase[PHASE_AT] = 2;
    assert_eq!(
        Receipt::decode(&flags_and_phase).err(),
        Some(CodecError::Flag),
        "the phase byte is checked against the volume field, which follows the released flag"
    );
}

/// A record of `Instance` or `Attached` reach retains for every health of its active volume at any count of other
/// impaired or lost volumes, while the `Shared` record provisions on its own loss.
#[test]
fn a_single_reach_record_retains_for_every_evidence() {
    use crate::failover::records::Reach;
    for reach in [Reach::Instance, Reach::Attached] {
        let held = ShardRecord {
            spare: None,
            reach,
            ..record()
        };
        for health in [Health::Available, Health::Impaired, Health::Lost] {
            for others in [0, 1, 4] {
                let decided = decide(&held, (held.active, health), others);
                assert_eq!(decided, Decision::Retain, "{reach:?} {health:?} {others}");
            }
        }
    }
    let shared = record();
    assert_eq!(
        decide(&shared, lost(&shared), 0),
        Decision::Provision(next_of(&shared))
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    ProvisionsOnStopping,
    ComparesInstanceAlone,
    KeepsCheckpoint,
    ChangesPages,
    KeepsLabel,
    Unconditional,
    SkipsSeal,
    ExitIgnoresFence,
    ExitIgnoresReplacement,
    SealsEveryFlip,
}

thread_local! {
    static PLANTED: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn planted(plant: Plant) -> bool {
    PLANTED.with(std::cell::Cell::get) == Some(plant)
}

pub(crate) fn with_plant<T>(plant: Plant, f: impl FnOnce() -> T) -> T {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            PLANTED.with(|cell| cell.set(None));
        }
    }
    PLANTED.with(|cell| cell.set(Some(plant)));
    let _clear = Clear;
    f()
}

pub(crate) mod single_reach {
    use super::*;
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::{Execution, LabelState, Reach};
    use crate::failover::zone_loop::evidence::VolumeJudgement;
    use crate::failover::zone_loop::observe::ShardRecords;
    use crate::storage::{FormatId, MetadataOutcome};

    pub(crate) fn binding() -> TenureBinding {
        TenureBinding {
            instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
            execution: Execution::new(*b"incarn-7"),
        }
    }

    pub(crate) fn committed() -> Label {
        Label {
            state: LabelState::Committed,
            id: FormatId([0x5a; 16]),
        }
    }

    pub(crate) fn single(reach: Reach) -> ShardRecord {
        ShardRecord {
            reach,
            spare: None,
            standby: None,
            attempts: 2,
            label: Some(committed()),
            binding: Some(binding()),
            ..record()
        }
    }

    fn judged(health: Health, others: usize, streak: u32) -> VolumeJudgement {
        VolumeJudgement {
            health: Some(health),
            others,
            complete: true,
            streak,
            confirmed: false,
        }
    }

    fn opened(record: &ShardRecord) -> Evidence {
        Evidence::opened(
            MetadataOutcome::BlankDevice,
            record.label,
            Target::of(record),
        )
        .unwrap()
    }

    fn ended(state: InstanceState) -> Evidence {
        Evidence::instance(binding(), state)
    }

    pub(crate) fn observed(record: &ShardRecord, judgement: VolumeJudgement) -> ShardRecords {
        ShardRecords {
            record: *record,
            active: crate::failover::records::VolumeRecord {
                volume: record.active,
                ..crate::failover::fresh::tests::volume_record()
            },
            spare: None,
            receipt: None,
            replacement: None,
            page_zero: None,
            entries: Vec::new(),
            held: false,
            unsent: false,
            judgement,
        }
    }

    pub(crate) fn lost_alone(record: &ShardRecord) -> Evidence {
        lost(record, 0)
    }

    fn lost(record: &ShardRecord, others: usize) -> Evidence {
        Evidence::volume(&observed(record, judged(Health::Lost, others, 2)), 2, 0).unwrap()
    }

    type Row = (&'static str, ShardRecord, Evidence, bool);

    fn rows() -> Vec<Row> {
        let instance = single(Reach::Instance);
        let attached = single(Reach::Attached);
        let shared = ShardRecord {
            reach: Reach::Shared,
            ..instance
        };
        let pending = ShardRecord {
            label: Some(Label {
                state: LabelState::Pending,
                ..committed()
            }),
            ..instance
        };
        let unlabeled = ShardRecord {
            label: None,
            ..instance
        };
        let unbound = ShardRecord {
            binding: None,
            ..instance
        };
        let restarted = TenureBinding {
            execution: Execution::new(*b"incarn-8"),
            ..binding()
        };
        let other = TenureBinding {
            instance: InstanceId::new("i-0fedcba9876543210").unwrap(),
            ..binding()
        };
        let later = ShardRecord {
            attempts: 3,
            ..instance
        };
        let mut rows: Vec<Row> = vec![
            (
                "blank device on instance",
                instance,
                opened(&instance),
                true,
            ),
            (
                "blank device on attached",
                attached,
                opened(&attached),
                true,
            ),
            (
                "other device on instance",
                instance,
                Evidence::opened(
                    MetadataOutcome::OtherDevice,
                    instance.label,
                    Target::of(&instance),
                )
                .unwrap(),
                true,
            ),
            (
                "stopped instance",
                instance,
                ended(InstanceState::Stopped),
                true,
            ),
            (
                "terminated instance",
                instance,
                ended(InstanceState::Terminated),
                true,
            ),
            ("lost volume alone", attached, lost(&attached, 0), true),
            (
                "shared open outcome retains",
                shared,
                opened(&shared),
                false,
            ),
            (
                "shared ended instance retains",
                shared,
                ended(InstanceState::Terminated),
                false,
            ),
            (
                "shared lost volume retains",
                shared,
                lost(&shared, 0),
                false,
            ),
            ("pending label retains", pending, opened(&pending), false),
            ("no label retains", unlabeled, opened(&unlabeled), false),
            ("another tenure retains", later, opened(&instance), false),
            (
                "ended instance on attached retains",
                attached,
                ended(InstanceState::Stopped),
                false,
            ),
            (
                "another incarnation retains",
                instance,
                Evidence::instance(restarted, InstanceState::Stopped),
                false,
            ),
            (
                "another instance retains",
                instance,
                Evidence::instance(other, InstanceState::Terminated),
                false,
            ),
            (
                "no binding retains",
                unbound,
                ended(InstanceState::Stopped),
                false,
            ),
            (
                "another committed label retains",
                instance,
                Evidence::opened(
                    MetadataOutcome::BlankDevice,
                    Some(Label {
                        id: FormatId([0x33; 16]),
                        ..committed()
                    }),
                    Target::of(&instance),
                )
                .unwrap(),
                false,
            ),
            (
                "another owner retains",
                instance,
                Evidence::opened(
                    MetadataOutcome::BlankDevice,
                    instance.label,
                    Target {
                        owner: crate::failover::records::Host::new(99).unwrap(),
                        ..Target::of(&instance)
                    },
                )
                .unwrap(),
                false,
            ),
            (
                "another volume's loss retains",
                attached,
                lost_alone(&ShardRecord {
                    active: VolumeId::new("vol-0f").unwrap(),
                    ..attached
                }),
                false,
            ),
            (
                "a lost volume judged beside an earlier attempt retains",
                attached,
                lost_alone(&ShardRecord {
                    attempts: attached.attempts - 1,
                    ..attached
                }),
                false,
            ),
            (
                "a lost volume judged beside another owner retains",
                attached,
                lost_alone(&ShardRecord {
                    owner: crate::failover::records::Host::new(99).unwrap(),
                    ..attached
                }),
                false,
            ),
            (
                "lost volume on instance retains",
                instance,
                lost(&instance, 0),
                false,
            ),
            (
                "lost volume beside another retains",
                attached,
                lost(&attached, 1),
                false,
            ),
        ];
        for (name, state) in [
            ("stopping retains", InstanceState::Stopping),
            ("shutting-down retains", InstanceState::ShuttingDown),
            ("running retains", InstanceState::Running),
            ("pending instance retains", InstanceState::Pending),
        ] {
            rows.push((name, instance, ended(state), false));
        }
        rows
    }

    fn table() -> Result<(), &'static str> {
        for (name, record, evidence, provisions) in rows() {
            let expected = match provisions {
                true => Decision::Provision(next_of(&record)),
                false => Decision::Retain,
            };
            if single_reach(&record, &evidence) != expected {
                return Err(name);
            }
        }
        Ok(())
    }

    #[test]
    fn the_single_reach_rule_provisions_only_its_three_evidence_forms() {
        assert_eq!(table(), Ok(()));
    }

    #[test]
    fn negative_control_a_rule_that_provisions_on_stopping() {
        assert_eq!(
            with_plant(Plant::ProvisionsOnStopping, table),
            Err("stopping retains")
        );
    }

    #[test]
    fn negative_control_a_rule_that_compares_the_instance_alone() {
        assert_eq!(
            with_plant(Plant::ComparesInstanceAlone, table),
            Err("another incarnation retains")
        );
    }

    #[test]
    fn each_form_holds_at_the_last_generation() {
        let last = |record: ShardRecord| ShardRecord {
            generation: ShardGeneration::new(u64::from(u32::MAX - 1)).unwrap(),
            ..record
        };
        let instance = last(single(Reach::Instance));
        let attached = last(single(Reach::Attached));
        for (record, evidence) in [
            (instance, opened(&instance)),
            (instance, ended(InstanceState::Terminated)),
            (attached, lost(&attached, 0)),
        ] {
            assert_eq!(single_reach(&record, &evidence), Decision::Hold(None));
        }
    }

    #[test]
    fn a_lost_volume_is_evidence_only_after_a_complete_loss_run_with_no_shard_unread() {
        let held = single(Reach::Attached);
        let made =
            |judgement, ticks, unread| Evidence::volume(&observed(&held, judgement), ticks, unread);
        let complete = judged(Health::Lost, 0, 3);
        assert!(made(complete, 3, 0).is_some());
        let incomplete = VolumeJudgement {
            complete: false,
            ..complete
        };
        assert!(made(incomplete, 3, 0).is_none());
        assert!(made(complete, 3, 1).is_none());
        assert!(made(judged(Health::Lost, 0, 0), 3, 0).is_none());
        assert!(made(judged(Health::Impaired, 0, 3), 3, 0).is_none());
        assert!(
            made(judged(Health::Lost, 0, 1), 0, 0).is_none(),
            "a run below the floor of two views is no evidence"
        );
        assert!(
            made(judged(Health::Lost, 0, 4), 5, 0).is_none(),
            "a run one view short of a configured run above the floor is no evidence"
        );
        assert!(made(judged(Health::Lost, 0, 5), 5, 0).is_some());
    }

    #[test]
    fn an_open_outcome_is_evidence_only_as_other_device_or_blank_device() {
        use crate::storage::{GateRefusal, GateStep, LoadRefusal, Slot};
        let loss = |outcome| match outcome {
            MetadataOutcome::OtherDevice | MetadataOutcome::BlankDevice => true,
            MetadataOutcome::Bootstrapping
            | MetadataOutcome::Unformatted
            | MetadataOutcome::Open
            | MetadataOutcome::SlotUnreadable { .. }
            | MetadataOutcome::Unsupported { .. }
            | MetadataOutcome::FormatMismatch
            | MetadataOutcome::TiedRoots
            | MetadataOutcome::StaleSession
            | MetadataOutcome::Unfenced(_)
            | MetadataOutcome::EntropyUnavailable
            | MetadataOutcome::MetadataFailed
            | MetadataOutcome::Collided
            | MetadataOutcome::ForeignFormat { .. }
            | MetadataOutcome::Unloadable(_) => false,
        };
        let (slot, version) = (Slot::A, 9);
        let outcomes = [
            MetadataOutcome::Bootstrapping,
            MetadataOutcome::Unformatted,
            MetadataOutcome::Open,
            MetadataOutcome::SlotUnreadable { slot },
            MetadataOutcome::Unsupported { slot, version },
            MetadataOutcome::FormatMismatch,
            MetadataOutcome::TiedRoots,
            MetadataOutcome::StaleSession,
            MetadataOutcome::Unfenced(GateRefusal::AuthorityLost),
            MetadataOutcome::Unfenced(GateRefusal::CommandFailed(GateStep::Report)),
            MetadataOutcome::EntropyUnavailable,
            MetadataOutcome::MetadataFailed,
            MetadataOutcome::Collided,
            MetadataOutcome::ForeignFormat { slot, version },
            MetadataOutcome::Unloadable(LoadRefusal::Memory),
            MetadataOutcome::Unloadable(LoadRefusal::OtherEncoding),
            MetadataOutcome::OtherDevice,
            MetadataOutcome::BlankDevice,
        ];
        let instance = single(Reach::Instance);
        let mut evidence = 0;
        for outcome in outcomes {
            let made = Evidence::opened(outcome, instance.label, Target::of(&instance));
            assert_eq!(made.is_some(), loss(outcome), "{outcome:?}");
            evidence += usize::from(made.is_some());
        }
        assert_eq!(evidence, 2);
    }
}

#[test]
fn a_fence_marked_receipt_encodes_format_two_and_keeps_its_mark_for_its_attempt() {
    let base = Receipt {
        phase: created("vol-0c"),
        ..receipt()
    };
    let mark = FenceMark {
        volume: VolumeId::new("vol-a1").unwrap(),
        streak: 3,
        origin_us: 1_270_000_000,
    };
    let marked = Receipt {
        fence: Some(mark),
        ..base.clone()
    };
    let bytes = marked.encode();
    assert_eq!(bytes.len(), RECEIPT_FENCE_LEN);
    assert_eq!(bytes[4..6], RECEIPT_FENCE_VERSION.to_be_bytes());
    assert_eq!(bytes[6..RECEIPT_LEN], base.encode()[6..]);
    assert_eq!(Receipt::decode(&bytes), Ok(marked.clone()));
    for held in [true, false] {
        let value = Receipt {
            held,
            ..marked.clone()
        };
        assert_eq!(Receipt::decode(&value.encode()), Ok(value));
    }
    let patched = |at: usize, with: &[u8]| {
        let mut bytes = marked.encode();
        bytes[at..at + with.len()].copy_from_slice(with);
        Receipt::decode(&bytes)
    };
    assert_eq!(
        patched(4, &RECEIPT_VERSION.to_be_bytes()),
        Err(CodecError::Version)
    );
    let mut short = base.encode();
    short[4..6].copy_from_slice(&RECEIPT_FENCE_VERSION.to_be_bytes());
    assert_eq!(Receipt::decode(&short), Err(CodecError::Version));
    assert_eq!(
        Receipt::decode(&bytes[..bytes.len() - 1]),
        Err(CodecError::Length)
    );
    assert_eq!(patched(RECEIPT_LEN, &[0; VOLUME]), Err(CodecError::Field));
    let created = VolumeId::new("vol-0c").unwrap().field();
    assert_eq!(patched(RECEIPT_LEN, &created), Err(CodecError::Field));
    for phase in [Phase::Open, Phase::Issued] {
        let unmade = Receipt {
            phase,
            ..marked.clone()
        };
        assert_eq!(
            Receipt::decode(&unmade.encode()),
            Err(CodecError::Field),
            "{phase:?}"
        );
        assert_eq!(
            unmade.succeeds(&receipt()),
            Err(SuccessorRule::State),
            "{phase:?}"
        );
    }

    let latched = Receipt {
        held: true,
        ..marked.clone()
    };
    let raised = Receipt {
        attempt: 2,
        phase: Phase::Open,
        fence: None,
        ..base.clone()
    };
    let moved = Receipt {
        fence: Some(FenceMark {
            origin_us: mark.origin_us + 1,
            ..mark
        }),
        ..base.clone()
    };
    let named_created = Receipt {
        fence: Some(FenceMark {
            volume: VolumeId::new("vol-0c").unwrap(),
            ..mark
        }),
        ..base.clone()
    };
    for (next, prior) in [
        (&marked, &base),
        (&latched, &marked),
        (&raised, &marked),
        (&marked, &marked),
    ] {
        assert_eq!(next.succeeds(prior), Ok(()), "{next:?} after {prior:?}");
    }
    for (next, prior) in [(&base, &marked), (&moved, &marked), (&named_created, &base)] {
        assert_eq!(
            next.succeeds(prior),
            Err(SuccessorRule::State),
            "{next:?} after {prior:?}"
        );
    }
}

pub(crate) fn judged(owner: u64, attempts: u32, committed: bool) -> JudgedTenure {
    JudgedTenure {
        owner: Host::new(owner).unwrap(),
        attempts,
        committed,
    }
}

fn format_three(phase: u8, volume: &[u8; 22], attempts: [u8; 4], label: u8) -> Vec<u8> {
    let fields: [&[u8]; 15] = [
        b"RPLC",
        &[0, 3],
        &[0x5a; 16],
        &[0, 0, 0, 7],
        &[0, 0, 0, 4],
        &[0, 0, 0, 2],
        &[0, 0, 0, 0, 0, 1, 0, 2],
        &[0, 0, 0, 16],
        &[0, 0, 0, 3],
        &[0, 0, 1, 5],
        &[phase, 0, 1],
        volume,
        &[1, 2, 3, 4, 5, 6, 7, 8],
        &attempts,
        &[label],
    ];
    fields.concat()
}

const NO_VOLUME: [u8; 22] = [0; 22];
const MADE: [u8; 22] = *b"\x06vol-0c\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

#[test]
fn the_hand_written_bytes_of_a_format_three_receipt_decode_to_its_judged_tenure_and_encode_back() {
    let phases = [
        (0, &NO_VOLUME, Phase::Open),
        (1, &NO_VOLUME, Phase::Issued),
        (2, &MADE, created("vol-0c")),
    ];
    let tenures = [
        ([0, 0, 0, 0], 0, 0, false),
        ([0, 0, 1, 4], 1, 260, true),
        ([0x7f, 0xff, 0xff, 0xfe], 0, 2_147_483_646, false),
        ([0x7f, 0xff, 0xff, 0xfe], 1, 2_147_483_646, true),
    ];
    for (tag, volume, phase) in phases {
        for (attempts, label, count, committed) in tenures {
            let bytes = format_three(tag, volume, attempts, label);
            assert_eq!(bytes.len(), 92);
            let expected = Receipt {
                request: Request {
                    namespace: Namespace::new([0x5a; 16]).unwrap(),
                    shard: Shard::new(7).unwrap(),
                    generation: ShardGeneration::new(4).unwrap(),
                },
                layout: Layout {
                    units: 65_538,
                    slots: 16,
                    slot_units: 3,
                    entries: 261,
                },
                attempt: 2,
                phase,
                held: false,
                released: true,
                fence: None,
                judged: Some(judged(0x0102_0304_0506_0708, count, committed)),
                cause: Cause::Loss,
            };
            assert_eq!(Receipt::decode(&bytes).as_ref(), Ok(&expected));
            assert_eq!(expected.encode(), bytes, "{expected:?}");
        }
    }
}

#[test]
fn a_format_three_receipt_refuses_every_other_length_and_version_and_each_tenure_no_record_holds() {
    let bytes = format_three(2, &MADE, [0, 0, 0, 4], 1);
    assert!(Receipt::decode(&bytes).is_ok());
    for length in (0..=200).filter(|&length| length != 92) {
        let mut resized = bytes.clone();
        resized.resize(length, 0);
        let refusal = match length {
            79 | 113 | 129 => CodecError::Version,
            _ => CodecError::Length,
        };
        assert_eq!(Receipt::decode(&resized), Err(refusal), "{length} bytes");
    }
    let patched = |at: usize, with: &[u8]| {
        let mut bytes = bytes.clone();
        bytes[at..at + with.len()].copy_from_slice(with);
        Receipt::decode(&bytes).map(drop)
    };
    for version in [0, 1, 2, 4] {
        assert_eq!(patched(4, &[0, version]), Err(CodecError::Version));
    }
    for (name, at, with, refusal) in [
        ("owner 0", 79, &[0; 8][..], CodecError::Field),
        (
            "attempt 2^31 - 1",
            87,
            &[0x7f, 0xff, 0xff, 0xff],
            CodecError::Field,
        ),
        ("attempt 2^32 - 1", 87, &[0xff; 4], CodecError::Field),
        ("label 2", 91, &[2], CodecError::Flag),
        ("label 255", 91, &[255], CodecError::Flag),
    ] {
        assert_eq!(patched(at, with), Err(refusal), "{name}");
    }
}

#[test]
fn a_stored_judged_tenure_stays_through_its_generation_under_its_owner_at_no_lower_attempt() {
    let base = Receipt {
        phase: created("vol-0c"),
        ..receipt()
    };
    let with = |tenure| Receipt {
        judged: Some(tenure),
        ..base.clone()
    };
    let raised = |receipt: Receipt| Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..receipt
    };
    let later = |receipt: Receipt| Receipt {
        request: Request {
            generation: ShardGeneration::new(base.request.generation.get() + 1).unwrap(),
            ..base.request
        },
        ..receipt
    };
    let fenced = |receipt: Receipt| Receipt {
        fence: Some(FenceMark {
            volume: VolumeId::new("vol-a1").unwrap(),
            streak: 3,
            origin_us: 1,
        }),
        ..receipt
    };
    let stored = with(judged(11, 4, true));
    for (case, next, prior) in [
        ("a first tenure", &stored, &base),
        ("the same tenure", &stored, &stored),
        ("a higher attempt", &with(judged(11, 5, true)), &stored),
        ("another label", &with(judged(11, 4, false)), &stored),
        ("a raise that keeps it", &raised(stored.clone()), &stored),
        (
            "a raise at a higher attempt",
            &raised(with(judged(11, 5, false))),
            &stored,
        ),
        (
            "a later generation without one",
            &later(base.clone()),
            &stored,
        ),
        (
            "a later generation at another owner",
            &later(with(judged(12, 0, false))),
            &stored,
        ),
    ] {
        assert_eq!(next.succeeds(prior), Ok(()), "{case}");
    }
    for (case, next, prior) in [
        ("a lower attempt", &with(judged(11, 3, true)), &stored),
        ("another owner", &with(judged(12, 4, true)), &stored),
        (
            "another owner at a higher attempt",
            &with(judged(12, 5, true)),
            &stored,
        ),
        ("a dropped tenure", &base, &stored),
        ("a raise that drops it", &raised(base.clone()), &stored),
        (
            "a raise at a lower attempt",
            &raised(with(judged(11, 3, true))),
            &stored,
        ),
        ("a fence mark beside it", &fenced(stored.clone()), &stored),
        (
            "a tenure beside a stored fence mark",
            &fenced(stored.clone()),
            &fenced(base.clone()),
        ),
        (
            "both marks at a later generation",
            &later(fenced(stored.clone())),
            &base,
        ),
    ] {
        assert_eq!(next.succeeds(prior), Err(SuccessorRule::State), "{case}");
    }
}

fn exit(run: u32) -> Cause {
    Cause::OwnerLostUnfenced {
        owner: Host::new(11).unwrap(),
        attempts: 1,
        run,
    }
}

#[test]
fn only_a_lost_owner_of_an_unserved_shared_record_starts_the_exit() {
    use crate::storage::store_tests::{ending_at, instance_reach};
    let record = record();
    let next = next_of(&record);
    for owner in [
        HostEvidence::Live,
        HostEvidence::Conflict,
        HostEvidence::Unknown,
    ] {
        for hold in [false, true] {
            assert_eq!(
                unfenced(&record, owner, hold),
                Decision::Retain,
                "{owner:?}"
            );
        }
    }
    let lost = HostEvidence::Lost;
    assert_eq!(unfenced(&record, lost, false), Decision::Provision(next));
    assert_eq!(unfenced(&record, lost, true), Decision::Hold(Some(next)));
    let bumped = ShardRecord {
        attempts: 1,
        ..record
    };
    let served = [
        instance_reach(record),
        ending_at(record, 9),
        ShardRecord { cut: 1, ..record },
        ShardRecord {
            checkpoint: None,
            cut: 0,
            ..ending_at(bumped, 9)
        },
    ];
    for record in served {
        assert_eq!(
            unfenced(&record, lost, false),
            Decision::Retain,
            "{record:?}"
        );
    }
    let last = ShardRecord {
        generation: ShardGeneration::new(u64::from(u32::MAX) - 1).unwrap(),
        ..record
    };
    assert_eq!(unfenced(&last, lost, false), Decision::Hold(None));
    assert_eq!(
        decide(&record, (record.active, Health::Available), 0),
        Decision::Retain
    );
}

#[test]
fn a_receipt_of_the_exit_encodes_format_four_with_its_owner_attempts_and_run() {
    let base = Receipt {
        phase: created("vol-0c"),
        ..receipt()
    };
    let caused = Receipt {
        cause: exit(2),
        ..base.clone()
    };
    let bytes = caused.encode();
    assert_eq!(RECEIPT_CAUSE_LEN, RECEIPT_FENCE_LEN + 16);
    assert_eq!(bytes.len(), RECEIPT_CAUSE_LEN);
    assert_eq!(bytes[4..6], [0, 4]);
    assert_eq!(bytes[6..RECEIPT_LEN], base.encode()[6..]);
    assert!(
        bytes[RECEIPT_LEN..RECEIPT_FENCE_LEN]
            .iter()
            .all(|&b| b == 0)
    );
    let tail = [0, 0, 0, 0, 0, 0, 0, 11, 0, 0, 0, 1, 0, 0, 0, 2];
    assert_eq!(bytes[RECEIPT_FENCE_LEN..], tail);
    assert_eq!(Receipt::decode(&bytes), Ok(caused.clone()));
    let mark = FenceMark {
        volume: VolumeId::new("vol-a1").unwrap(),
        streak: 3,
        origin_us: 1_270_000_000,
    };
    let marked = Receipt {
        fence: Some(mark),
        ..base.clone()
    };
    let both = Receipt {
        cause: exit(2),
        ..marked.clone()
    };
    let encoded = both.encode();
    assert_eq!(encoded[6..RECEIPT_FENCE_LEN], marked.encode()[6..]);
    assert_eq!(encoded[RECEIPT_FENCE_LEN..], tail);
    assert_eq!(Receipt::decode(&encoded), Ok(both));
    let patched = |at: usize, with: &[u8]| {
        let mut bytes = caused.encode();
        bytes[at..at + with.len()].copy_from_slice(with);
        Receipt::decode(&bytes)
    };
    let refused = Err(CodecError::Field);
    assert_eq!(patched(RECEIPT_FENCE_LEN, &[0; 8]), refused);
    assert_eq!(patched(RECEIPT_FENCE_LEN + 12, &[0; 4]), refused);
    let past = (ATTEMPTS_MAX + 1).to_be_bytes();
    assert_eq!(patched(RECEIPT_FENCE_LEN + 8, &past), refused);
    assert_eq!(patched(RECEIPT_LEN + VOLUME, &[0, 0, 0, 1]), refused);
    assert_eq!(patched(4, &[0, 2]), Err(CodecError::Version));
    assert_eq!(
        Receipt::decode(&bytes[..bytes.len() - 1]),
        Err(CodecError::Length)
    );
}

#[test]
fn the_hand_written_bytes_of_a_format_four_receipt_decode_to_its_cause_and_encode_back() {
    const OTHER: [u8; 22] = *b"\x06vol-0a\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
    let mark = FenceMark {
        volume: VolumeId::new("vol-0a").unwrap(),
        streak: 9,
        origin_us: 263,
    };
    let marks = [
        (&NO_VOLUME, [0; 4], [0; 8], None),
        (&OTHER, [0, 0, 0, 9], [0, 0, 0, 0, 0, 0, 1, 7], Some(mark)),
    ];
    for (volume, streak, origin, fence) in marks {
        let bytes = [
            &b"RPLC"[..],
            &[0, 4],
            &[0x5a; 16],
            &[0, 0, 0, 7],
            &[0, 0, 0, 4],
            &[0, 0, 0, 2],
            &[0, 0, 0, 0, 0, 1, 0, 2],
            &[0, 0, 0, 16],
            &[0, 0, 0, 3],
            &[0, 0, 1, 5],
            &[2, 0, 1],
            &MADE,
            volume,
            &streak,
            &origin,
            &[1, 2, 3, 4, 5, 6, 7, 8],
            &[0, 0, 1, 4],
            &[0, 0, 0, 2],
        ]
        .concat();
        assert_eq!(bytes.len(), 129);
        let expected = Receipt {
            request: Request {
                namespace: Namespace::new([0x5a; 16]).unwrap(),
                shard: Shard::new(7).unwrap(),
                generation: ShardGeneration::new(4).unwrap(),
            },
            layout: Layout {
                units: 65_538,
                slots: 16,
                slot_units: 3,
                entries: 261,
            },
            attempt: 2,
            phase: created("vol-0c"),
            held: false,
            released: true,
            fence,
            judged: None,
            cause: Cause::OwnerLostUnfenced {
                owner: Host::new(0x0102_0304_0506_0708).unwrap(),
                attempts: 260,
                run: 2,
            },
        };
        assert_eq!(Receipt::decode(&bytes).as_ref(), Ok(&expected));
        assert_eq!(expected.encode(), bytes, "{expected:?}");
    }
}

#[test]
fn a_receipt_of_the_exit_decodes_only_with_a_run_its_generation_allows() {
    let at = |generation: u64, run: u32| {
        let mut caused = receipt();
        caused.request.generation = ShardGeneration::new(generation).unwrap();
        caused.cause = exit(run);
        (Receipt::decode(&caused.encode()), caused)
    };
    for (generation, run) in [(3, 1), (4, 1), (4, 2)] {
        let (decoded, caused) = at(generation, run);
        assert_eq!(decoded, Ok(caused), "generation {generation}, run {run}");
    }
    for (generation, run) in [(2, 1), (3, 2), (4, 3), (4, u32::MAX)] {
        let refused = Err(CodecError::Field);
        assert_eq!(
            at(generation, run).0,
            refused,
            "generation {generation}, run {run}"
        );
    }
}

#[test]
fn a_receipt_of_the_exit_follows_the_replaced_generation_s_receipt_one_run_above_it() {
    let made = Receipt {
        phase: created("vol-0c"),
        ..receipt()
    };
    let after = |generation: u64, cause: Cause| Receipt {
        request: Request {
            generation: ShardGeneration::new(generation).unwrap(),
            ..made.request
        },
        cause,
        ..receipt()
    };
    let at = made.request.generation.get();
    let first = after(at + 1, exit(1));
    assert_eq!(first.succeeds(&made), Ok(()));
    assert_eq!(after(at + 1, Cause::Loss).succeeds(&made), Ok(()));
    let first_made = Receipt {
        phase: created("vol-0d"),
        ..first.clone()
    };
    assert_eq!(first_made.succeeds(&first), Ok(()));
    let state = Err(SuccessorRule::State);
    let second = after(at + 2, exit(2));
    assert_eq!(second.succeeds(&first_made), state);
    let held = Receipt {
        held: true,
        ..second
    };
    assert_eq!(held.succeeds(&first_made), Ok(()));
    let released = Receipt {
        released: true,
        ..first.clone()
    };
    assert_eq!(released.succeeds(&made), state);
    assert_eq!(after(at + 2, Cause::Loss).succeeds(&first_made), Ok(()));
    assert_eq!(after(at + 1, exit(2)).succeeds(&made), state);
    assert_eq!(after(at + 2, exit(1)).succeeds(&first_made), state);
    assert_eq!(after(at + 2, exit(3)).succeeds(&first_made), state);
    assert_eq!(after(at + 1, exit(1)).succeeds(&receipt()), state);
    assert_eq!(after(at + 2, exit(1)).succeeds(&made), state);
    let loss = Receipt {
        cause: Cause::Loss,
        ..first_made.clone()
    };
    assert_eq!(loss.succeeds(&first_made), state);
    assert_eq!(first_made.succeeds(&loss), state);
    let raised = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..first_made.clone()
    };
    assert_eq!(raised.succeeds(&first_made), Ok(()));
    let ended = Receipt {
        cause: Cause::Loss,
        ..raised.clone()
    };
    assert_eq!(ended.succeeds(&first_made), Ok(()));
    let release = |receipt: &Receipt| Receipt {
        released: true,
        ..receipt.clone()
    };
    let held = |receipt: &Receipt| Receipt {
        held: true,
        ..receipt.clone()
    };
    let released = release(&first_made);
    assert_eq!(released.succeeds(&held(&first_made)), Ok(()));
    assert_eq!(ended.succeeds(&released), Ok(()));
    assert_eq!(release(&raised).succeeds(&released), Ok(()));
    assert_eq!(release(&ended).succeeds(&released), state);
    assert_eq!(held(&ended).succeeds(&first_made), state);
    assert_eq!(ended.succeeds(&held(&first_made)), state);
    let issued = Receipt {
        phase: Phase::Issued,
        ..ended.clone()
    };
    assert_eq!(issued.succeeds(&first_made), state);
    assert_eq!(raised.succeeds(&ended), state);
}
