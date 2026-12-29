//! A first format or cold RESET writes its roots only if the region's first unit fails verification for the starting session, even when a survey read succeeds with incorrect bytes.

use super::*;

const FIRST_RUN: (Operation, u64, u32) = (Operation::Read, SMALL_AT, 16_384);

#[derive(Debug, PartialEq, Eq)]
struct Ended {
    outcome: MetadataOutcome,
    closed: bool,
    writes: Vec<(u64, u32)>,
    survey_reads: usize,
    /// `taken` holds when a reader of the start's session accepts the region's first unit as its block of LSN 0.
    taken: bool,
    zeroed: bool,
    read_errors: u64,
}

fn started(store: &Media, write: BlockWrite, formats: bool, misread: Option<Fault>) -> Ended {
    let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
    let (disk, control) = device(store, 16_384);
    let mut volume = attach(&storage, &arena, disk, SMALL);
    let (shard, own) = (volume.tenure().shard(), volume.tenure().get());
    put(store, 15, &block(write, shard, own));
    let (mut seen, mut misreads) = (0, 0);
    for _ in 0..256 {
        let waits = volume.metadata_outcome() == MetadataOutcome::Unformatted;
        if formats && waits && !storage.is_closed() {
            volume
                .format_from(fixture_format)
                .expect("two invalid roots");
        }
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
        for (token, command) in accepted(&control).split_off(seen) {
            if command == FIRST_RUN && misreads == 0 {
                if let Some(fault) = misread {
                    control.fault(token, fault);
                }
                misreads += 1;
            }
            seen += 1;
        }
        control.tick(64);
        if storage.is_closed() || volume.metadata_outcome() == MetadataOutcome::Open {
            break;
        }
    }
    let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
    assert_eq!(misreads, 1, "premise: the survey sent its first command");
    let named = Block {
        shard,
        session: own,
        lsn: 0,
    };
    let unit = unit_of(store, 15);
    let surveys = |&(start, _): &(u64, u32)| start >= SMALL_AT;
    Ended {
        outcome: volume.metadata_outcome(),
        closed: storage.is_closed(),
        writes: written(&control),
        survey_reads: read(&control).into_iter().filter(surveys).count(),
        taken: delta::verifies(Crc32c::detect(), write, named, own, &unit),
        zeroed: unit.iter().all(|&byte| byte == 0),
        read_errors: volume.report().read_errors,
    }
}

#[test]
fn a_survey_read_that_reports_success_over_other_bytes_lets_no_reset_go_on_over_a_block_its_own_reader_takes()
 {
    let _burnt = [next_session(), next_session()];
    let other_run = Fault::MisdirectedRead {
        source: SMALL_AT + 16_384,
    };
    let reads = [None, Some(Fault::CorruptSuccess), Some(other_run)];
    let forms = [BlockWrite::Atomic, BlockWrite::Sealed];
    let mut red = Vec::new();
    for (write, formats) in forms.into_iter().flat_map(|w| [(w, true), (w, false)]) {
        for misread in reads {
            let case = format!("{write:?}, a first format {formats}, the first read {misread:?}");
            let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
            let store = used_media(1 << 22);
            if !formats {
                assert_eq!(opened(&store).0, 1, "{case}: the first format");
            }
            let roots = generations(&store);
            let ended = started(&store, write, formats, misread);
            let wrote_roots = ended.writes.iter().any(|&(at, _)| at < SMALL_AT);
            if wrote_roots && ended.taken {
                red.push(format!(
                    "{case}: the start wrote its roots over a region that still holds a block a reader of its session takes for its own: {ended:?}"
                ));
                continue;
            }
            let expected = Ended {
                outcome: MetadataOutcome::Bootstrapping,
                closed: true,
                writes: vec![(15 * UNIT, 4_096)],
                survey_reads: if misread.is_some() { 21 } else { 14 },
                taken: false,
                zeroed: true,
                read_errors: u64::from(misread.is_some()),
            };
            if ended != expected || generations(&store) != roots {
                red.push(format!("{case}: {ended:?}"));
            }
        }
    }
    assert!(red.is_empty(), "{} of 12 rows: {red:#?}", red.len());
}
