use super::*;
use crate::storage::recovery::checkpoint::Work;
use crate::storage::recovery::delta_replay::bytes as replay_bytes;

/// `replayed` returns the dense suffix's block count and the peak increase in live bytes above the pre-read baseline through replay completion.
fn replayed(kind: u64, shards: usize) -> (u64, usize) {
    let count = 41 * 64 * 2;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let levels = dense_levels(kind, count, &limits);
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
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    let mut landed = 0;
    while let Some(range) = reader.next_read() {
        if range.start() < delta {
            break;
        }
        let start = range.start() as usize;
        let read = bytes[start..start + range.byte_len() as usize].to_vec();
        assert!(reader.completed(range, read).is_none(), "a suffix read");
        landed += u64::from(range.byte_len()) / IO_UNIT as u64;
    }
    assert_eq!(landed, blocks, "kind {kind}");
    let job = reader.decode().work().expect("the replay job");
    assert!(matches!(job, Work::Replay(_)), "kind {kind}");
    reader.decode().landed(run(job));
    (blocks, crate::instrument::peak_bytes().wrapping_sub(live))
}

#[test]
fn the_replay_of_a_dense_suffix_peaks_within_its_bound() {
    for (kind, shards) in (0..3).flat_map(|kind| [(kind, 4), (kind, 64)]) {
        let (blocks, peak) = replayed(kind, shards);
        let bound = replay_bytes(blocks).unwrap();
        assert!(
            blocks as usize * IO_UNIT < peak && peak <= bound,
            "kind {kind}, {shards} shards: {blocks} blocks peak at {peak} under a bound of {bound}"
        );
    }
}

#[test]
fn outside_probe_prints_the_replay_peak_of_each_dense_suffix() {
    for (kind, shards) in (0..3).flat_map(|kind| [(kind, 4), (kind, 64)]) {
        let (blocks, peak) = replayed(kind, shards);
        let bound = replay_bytes(blocks).unwrap();
        println!("kind {kind} shards {shards} blocks {blocks} peak {peak} bound {bound}");
    }
}
