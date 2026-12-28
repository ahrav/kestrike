use super::*;

#[derive(Debug)]
struct Formatted {
    outcome: MetadataOutcome,
    closed: bool,
    zeroed: Vec<(u64, u32)>,
    roots: Vec<(u64, u32)>,
    surveyed: usize,
    stands: bool,
    taken: bool,
}

impl Formatted {
    fn left_for_a_reader(&self) -> bool {
        self.outcome == MetadataOutcome::Open && self.stands && self.taken
    }
}

fn started(store: &Media, earlier: Option<BlockWrite>, misread: Option<Fault>) -> Formatted {
    let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
    let (disk, control) = device(store, 16_384);
    let mut volume = attach(&storage, &arena, disk, SMALL);
    let (shard, own) = (volume.tenure().shard(), volume.tenure().get());
    let placed = earlier.map(|form| {
        let unit = block(form, shard, own);
        put(store, 15, &unit);
        (form, unit)
    });
    let (mut seen, mut hit, mut asked, mut sent) = (0, false, false, Vec::new());
    for _ in 0..256 {
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
        for (token, command) in accepted(&control).split_off(seen) {
            let first = command == (Operation::Read, SMALL_AT, 16_384);
            if let Some(fault) = misread
                && first
                && !hit
            {
                control.fault(token, fault);
                hit = true;
            }
            if command.0 == Operation::Write {
                sent.push((command.1, command.2));
            }
            seen += 1;
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
        if volume.metadata_outcome() == MetadataOutcome::Unformatted && !asked {
            volume
                .format_from(fixture_format)
                .expect("two invalid roots");
            asked = true;
            continue;
        }
        let ended = volume.storage().is_closed();
        if ended || volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
    }
    assert_eq!(
        hit,
        misread.is_some(),
        "premise: the plant met the survey's first read"
    );
    let reads = commands(&control)
        .into_iter()
        .filter(|command| command.0 == Operation::Read && command.1 >= SMALL_AT);
    let at_rest = unit_of(store, 15);
    let (stands, taken) = placed.map_or((false, false), |(form, unit)| {
        let named = Block {
            shard,
            session: own,
            lsn: 0,
        };
        let taken = delta::verifies(Crc32c::detect(), form, named, own, &at_rest[..]);
        (at_rest == unit[..], taken)
    });
    Formatted {
        outcome: volume.metadata_outcome(),
        closed: storage.is_closed(),
        zeroed: (sent.iter().copied())
            .filter(|&(at, _)| at >= SMALL_AT)
            .collect(),
        roots: (sent.iter().copied())
            .filter(|&(at, _)| at < SMALL_AT)
            .collect(),
        surveyed: reads.count(),
        stands,
        taken,
    }
}

fn over_an_earlier_block(form: BlockWrite, reset: bool, misread: Option<Fault>) -> Formatted {
    let _facts = (form == BlockWrite::Sealed).then(|| OneBlock::hold(form));
    let store = used_media(1 << 22);
    if reset {
        let first = started(&store, None, None);
        assert_eq!(
            (first.outcome, &first.roots[..]),
            (MetadataOutcome::Open, &ROOTS[..]),
            "premise: the first format opens the volume"
        );
    }
    started(&store, Some(form), misread)
}

#[test]
fn a_survey_read_that_reports_success_over_other_bytes_lets_no_reset_go_on_over_a_block_its_own_reader_takes()
 {
    let other = SMALL_AT + 5 * 16_384;
    let mut left = Vec::new();
    for form in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for reset in [false, true] {
            let clean = over_an_earlier_block(form, reset, None);
            assert_eq!(
                (
                    clean.outcome,
                    clean.closed,
                    &clean.zeroed[..],
                    &clean.roots[..],
                    clean.stands
                ),
                (
                    MetadataOutcome::Bootstrapping,
                    true,
                    &[(15 * UNIT, 4096)][..],
                    &[][..],
                    false
                ),
                "premise: read right, the survey zeroes the earlier block and the start ends ahead of its roots"
            );
            for fault in [
                Fault::CorruptSuccess,
                Fault::MisdirectedRead { source: other },
            ] {
                let seen = over_an_earlier_block(form, reset, Some(fault));
                if seen.left_for_a_reader() {
                    left.push(format!("{form:?} reset={reset} {fault:?}"));
                }
            }
        }
    }
    assert!(
        left.is_empty(),
        "the start wrote its roots over a region that still holds a block a reader of its session takes for \
         its own, in {} of 8 rows: {left:?}",
        left.len()
    );
}
