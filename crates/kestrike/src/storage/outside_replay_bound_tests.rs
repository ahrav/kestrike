use super::*;
use crate::storage::geometry::EXTENT_LIMIT;
use crate::storage::recovery::checkpoint::Work;
use crate::storage::recovery::delta_replay::bytes as replay_bytes;

/// `WIDEST` selects a suffix of INSERTs that each hold `EXTENT_LIMIT` extents; kinds 0 to 2 are those of `dense_levels`.
const WIDEST: u64 = 3;

const SLOT: usize = 41 * 64 * 2;

fn levels(kind: u64, limits: &mut LoadLimits) -> Vec<Vec<Record>> {
    if kind != WIDEST {
        return dense_levels(kind, SLOT, limits);
    }
    let stride = EXTENT_LIMIT + 1;
    let records: Vec<Record> = (1..=96u64)
        .map(|serial| {
            let mut made = suffix_entry(serial as usize, SLOT, 5, 0, limits);
            let start = limits.payload_end + serial * stride;
            let extent = |at| ExtentLocator::new(start + at, 1).unwrap().bits();
            made.extents = (0..EXTENT_LIMIT).map(extent).collect();
            Record::Insert(made)
        })
        .collect();
    limits.payload_end += 98 * stride;
    vec![records]
}

#[derive(Debug)]
struct Replayed {
    blocks: u64,
    /// `peak` is the peak increase in live bytes above the pre-read baseline through replay completion.
    peak: usize,
    /// `held` counts the entries of the finished load.
    held: usize,
}

fn replayed(kind: u64, shards: usize) -> Replayed {
    let entries = entries(SLOT);
    let mut limits = load_limits(SLOT);
    limits.slot_count = 8 * SLOT + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let levels = levels(kind, &mut limits);
    let (layout, ck, ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
    let blocks = ancestry[0].end;
    let delta = (layout.units - crate::storage::recovery::delta::blocks(&layout)) * IO_UNIT as u64;
    let mut reader = SlotReader::new(
        Crc32c::detect(),
        &layout,
        shard(),
        (ck, 0, &ancestry),
        SUFFIX_READER,
        (limits, &EngineBudget::unlimited()),
        routing(shards),
    )
    .unwrap();
    let read = |range: DeviceRange| {
        let start = range.start() as usize;
        bytes[start..start + range.byte_len() as usize].to_vec()
    };
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    let (mut landed, mut slot_read) = (0, None);
    while let Some(range) = reader.next_read() {
        if range.start() < delta {
            slot_read = Some(range);
            break;
        }
        assert!(
            reader.completed(range, read(range)).is_none(),
            "a suffix read"
        );
        landed += u64::from(range.byte_len()) / IO_UNIT as u64;
    }
    assert_eq!(landed, blocks, "kind {kind}");
    let job = reader.decode().work().expect("the replay job");
    assert!(matches!(job, Work::Replay(_)), "kind {kind}");
    reader.decode().landed(run(job));
    let peak = crate::instrument::peak_bytes().wrapping_sub(live);
    let range = slot_read.expect("a slot read behind the suffix reads");
    let window = reader.completed(range, read(range)).expect("a window job");
    reader.decode().landed(run(window));
    drive(&mut reader, &bytes, |_| 0);
    let slot = reader.finish().unwrap();
    assert_eq!((slot.verdict, slot.damage), (Ok(()), None), "kind {kind}");
    assert!(slot.suffix.installable(), "kind {kind}: {:?}", slot.suffix);
    let held = slot.shards.iter().flatten().map(Chunk::len).sum();
    Replayed { blocks, peak, held }
}

#[test]
fn the_replay_of_a_dense_suffix_peaks_within_its_bound() {
    let inserts = [2 * SLOT, 0, 2 * SLOT, 96];
    for (kind, shards) in (0..=WIDEST).flat_map(|kind| [(kind, 4), (kind, 64)]) {
        let read = replayed(kind, shards);
        let bound = replay_bytes(read.blocks).unwrap();
        let what = format!("kind {kind}, {shards} shards, a bound of {bound}: {read:?}");
        assert_eq!(read.held, SLOT + inserts[kind as usize], "{what}");
        assert!(read.blocks as usize * IO_UNIT < read.peak, "{what}");
        assert!(read.peak <= bound, "{what}");
    }
}

#[test]
fn outside_probe_prints_the_replay_peak_of_each_dense_suffix() {
    for (kind, shards) in (0..=WIDEST).flat_map(|kind| [(kind, 4), (kind, 64)]) {
        let read = replayed(kind, shards);
        let bound = replay_bytes(read.blocks).unwrap();
        println!(
            "kind {kind} shards {shards} blocks {} peak {} bound {bound} held {}",
            read.blocks, read.peak, read.held
        );
    }
}
