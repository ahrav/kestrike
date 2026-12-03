//! During a sealed cold bootstrap, the initial slot probes are exempt. Each other root-area read charges its bytes to the recovery I/O share before submission (SHARE-BEFORE-ISSUE in `recovery::io_share`). Each `poll_storage` call makes zero heap allocations.

use super::super::device::sim::{Media, media};
use super::super::device::{BlockWrite, RefusalReason, SubmitRefusal};
use super::super::recovery::io_share::IGNORE;
use super::super::recovery::{HostShare, MetadataOutcome, Slot};
use super::super::volume_fixture::{MEDIA, OneBlock};
use super::RecoveryReport;
use super::bootstrap_tests::{arena, attach, over, read_starts};
use super::sealed_older_root_tests::{ADMITTED, older_root, pieces};
use super::sealed_sim_tests::{CANDIDATES, ROUNDS, constructed_as, planted, refusals, wide_root};
use super::volume_tests::storage as plain;

/// One piece of a sealed root-area read, in bytes.
const PIECE: u64 = 4096;

/// The share's one report window spans the whole attach and its bucket holds every charge, so the report's peak is
/// the sum of the attach's charges.
const AMPLE: HostShare = HostShare {
    bytes: 1 << 40,
    interval: 1 << 20,
    owners: 1,
};

/// Records one cold attach until its bootstrap leaves `Bootstrapping` or polling reaches `ROUNDS` ticks.
struct Polled {
    outcome: MetadataOutcome,
    /// The poll clock's tick and the device start of each read, in submit order.
    reads: Vec<(u64, u64)>,
    report: RecoveryReport,
    refused: u64,
    /// The most heap allocations one `poll_storage` call made.
    allocations: usize,
}

impl Polled {
    fn starts(&self) -> Vec<u64> {
        self.reads.iter().map(|&(_, start)| start).collect()
    }
}

/// Attaches cold over `store` under `share` and polls at ticks 1, 2 and so on; the device completes every command it
/// holds before each poll.
fn polled(store: &Media, share: HostShare) -> Polled {
    polled_refusing(store, share, None)
}

fn polled_refusing(store: &Media, share: HostShare, refuse_after: Option<usize>) -> Polled {
    let mut storage = plain(2);
    storage.recovery.io = share;
    let buffers = arena();
    let (disk, control) = over(store);
    let mut volume = attach(&storage, &buffers, disk);
    let mut out = Vec::with_capacity(16);
    let (mut reads, mut allocations, mut refusing) = (Vec::new(), 0, false);
    for now in 1..=ROUNDS as u64 {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        if refuse_after.is_some_and(|count| count == reads.len() && !refusing) {
            control.refuse_next(SubmitRefusal {
                reason: RefusalReason::QueueFull,
                code: None,
            });
            refusing = true;
        }
        control.tick(64);
        let before = crate::instrument::allocations();
        let _ = volume.poll_storage(now, &mut out);
        allocations = allocations.max(crate::instrument::allocations() - before);
        out.clear();
        reads.extend(read_starts(&control).into_iter().map(|start| (now, start)));
        control.clear_capture();
    }
    Polled {
        outcome: volume.metadata_outcome(),
        reads,
        report: volume.recovery_report(),
        refused: volume.report().metadata_refused,
        allocations,
    }
}

fn valid_pair(write: BlockWrite) -> Media {
    let store = media(MEDIA);
    constructed_as(write, &store, Slot::A, |_| {}, false);
    constructed_as(write, &store, Slot::B, |_| {}, false);
    store
}

/// The share exempts the probes of slot A's first block and of slot B at byte 4096. Every other read of a sealed cold
/// bootstrap charges its 4096 bytes: the three slot B candidates ahead of a RESET or of the unformatted end, and,
/// under a slot A that records 16,384 bytes, its three later pieces and the read of that layout's slot B. An atomic
/// area reads its two slots and charges zero bytes.
#[test]
fn a_sealed_cold_bootstrap_charges_each_read_past_its_two_slot_probes_to_the_recovery_io_share() {
    let scan = [&[0, PIECE][..], &CANDIDATES[..]].concat();
    let wide = wide_root(16_384, false, Slot::A);
    let wide_reads = vec![0, PIECE, 2 * PIECE, 3 * PIECE, 16_384];
    {
        let _facts = OneBlock::hold(BlockWrite::Sealed);
        let reset = polled(&valid_pair(BlockWrite::Sealed), AMPLE);
        assert_eq!(
            (reset.outcome, reset.starts()),
            (MetadataOutcome::Open, scan.clone())
        );
        assert_eq!(
            reset.report.io_peak_bytes,
            CANDIDATES.len() as u64 * PIECE,
            "a RESET's three candidate reads"
        );

        let blank = polled(&media(MEDIA), AMPLE);
        assert_eq!(
            (blank.outcome, blank.starts()),
            (MetadataOutcome::Unformatted, scan)
        );
        assert_eq!(
            blank.report.io_peak_bytes,
            CANDIDATES.len() as u64 * PIECE,
            "the unformatted end's three candidate reads"
        );

        let longer = polled(&planted(0, &wide), AMPLE);
        assert_eq!(
            (longer.outcome, longer.starts()),
            (MetadataOutcome::FormatMismatch, wide_reads)
        );
        assert_eq!(
            longer.report.io_peak_bytes,
            4 * PIECE,
            "slot A's three later pieces and the longer layout's slot B"
        );
    }
    let atomic = polled(&valid_pair(BlockWrite::Atomic), AMPLE);
    assert_eq!(
        (atomic.outcome, atomic.starts()),
        (MetadataOutcome::Open, vec![0, PIECE])
    );
    assert_eq!(
        atomic.report.io_peak_bytes, 0,
        "the share exempts the two slot probes"
    );
}

/// The share holds two pieces per ten ticks, and its bucket holds one piece of bulk room beside the suffix reserve.
/// The two slot probes reach the device within one drain span of each other. Each candidate read reaches it at least
/// five ticks, one piece's drain, after the candidate before it, and the RESET then opens the volume. With the share
/// ignored the spacing fails.
#[test]
fn a_sealed_cold_bootstrap_above_the_recovery_io_share_defers_its_candidate_reads() {
    const INTERVAL: u64 = 10;
    const DRAIN: u64 = INTERVAL / 2;
    let tight = HostShare {
        bytes: 2 * PIECE,
        interval: INTERVAL,
        owners: 1,
    };
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let run = || -> Result<(), String> {
        let paced = polled(&valid_pair(BlockWrite::Sealed), tight);
        let scan = [&[0, PIECE][..], &CANDIDATES[..]].concat();
        if (paced.outcome, paced.starts()) != (MetadataOutcome::Open, scan) {
            return Err(format!("{:?} after {:?}", paced.outcome, paced.reads));
        }
        let ticks: Vec<u64> = paced.reads.iter().map(|&(tick, _)| tick).collect();
        if ticks[1] - ticks[0] >= DRAIN {
            return Err(format!("slot B's probe waited: {ticks:?}"));
        }
        for pair in ticks[2..].windows(2) {
            if pair[1] - pair[0] < DRAIN {
                return Err(format!(
                    "a candidate read {} ticks after the read before it: {ticks:?}",
                    pair[1] - pair[0]
                ));
            }
        }
        if paced.report.io_peak_bytes > 2 * PIECE || paced.report.io_saturated_windows == 0 {
            return Err(format!("{:?}", paced.report));
        }
        Ok(())
    };
    assert_eq!(run(), Ok(()));
    IGNORE.with(|plant| plant.set(true));
    let ignored = run();
    IGNORE.with(|plant| plant.set(false));
    assert!(
        ignored
            .as_ref()
            .is_err_and(|error| error.contains("ticks after the read before it")),
        "control: an ignored share issues a candidate read before the bucket drained: {ignored:?}"
    );
}

/// Each tick of a sealed cold bootstrap makes zero heap allocations through the scan ahead of a RESET, the scan ahead
/// of the unformatted end and the longer read of slot A, whose state the volume holds. Each tick of an atomic area's
/// bootstrap makes zero as well.
#[test]
fn each_tick_of_a_sealed_cold_bootstrap_makes_zero_heap_allocations() {
    let wide = wide_root(16_384, false, Slot::A);
    {
        let _facts = OneBlock::hold(BlockWrite::Sealed);
        for (name, store, outcome) in [
            (
                "a RESET",
                valid_pair(BlockWrite::Sealed),
                MetadataOutcome::Open,
            ),
            (
                "the unformatted end",
                media(MEDIA),
                MetadataOutcome::Unformatted,
            ),
            (
                "a longer slot A",
                planted(0, &wide),
                MetadataOutcome::FormatMismatch,
            ),
        ] {
            let sealed = polled(&store, AMPLE);
            assert_eq!(sealed.outcome, outcome, "{name}");
            assert_eq!(sealed.allocations, 0, "{name}: a tick allocated");
        }
    }
    let atomic = polled(&valid_pair(BlockWrite::Atomic), AMPLE);
    assert_eq!(atomic.outcome, MetadataOutcome::Open);
    assert_eq!(atomic.allocations, 0, "an atomic area: a tick allocated");
}

fn lay(store: &Media, at: u64, block: &[u8]) {
    store.borrow_mut()[at as usize..at as usize + block.len()].copy_from_slice(block);
}

#[test]
fn a_sealed_cold_bootstrap_charges_every_piece_of_a_slot_b_above_the_cap_to_the_recovery_io_share()
{
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let at = u64::from(ADMITTED);
    let (slot_a, slot_b) = (pieces(ADMITTED, 0), pieces(ADMITTED, at));
    assert_eq!((slot_a.len(), slot_b.len()), (64, 64));

    let mut torn_a = older_root(ADMITTED, true, Slot::A);
    torn_a[20_000] ^= 1;
    let store = planted(0, &torn_a);
    lay(&store, at, &older_root(ADMITTED, true, Slot::B));
    let torn = polled(&store, AMPLE);
    let reads = [&slot_a[..], &[PIECE], &CANDIDATES[..], &slot_b[..]].concat();
    assert_eq!(
        (torn.outcome, torn.starts()),
        (refusals(true, Slot::B), reads)
    );
    let charged = (slot_a.len() - 1) + CANDIDATES.len() + slot_b.len();
    assert_eq!(charged, 130);
    assert_eq!(
        torn.report.io_peak_bytes,
        charged as u64 * PIECE,
        "behind a torn slot A: its 63 later pieces, the three candidates and slot B's 64 pieces"
    );

    let store = planted(0, &older_root(ADMITTED, true, Slot::A));
    lay(&store, at, &older_root(ADMITTED, true, Slot::B));
    let whole = polled(&store, AMPLE);
    assert_eq!(
        (whole.outcome, whole.starts()),
        (refusals(true, Slot::A), [&slot_a[..], &slot_b[..]].concat())
    );
    let charged = (slot_a.len() - 1) + slot_b.len();
    assert_eq!(charged, 127);
    assert_eq!(
        whole.report.io_peak_bytes,
        charged as u64 * PIECE,
        "behind a verified slot A: its 63 later pieces and slot B's 64 pieces"
    );
}

#[test]
fn a_sealed_cold_bootstrap_above_the_recovery_io_share_defers_each_piece_of_a_whole_slot_b_fold() {
    const DRAIN: u64 = TIGHT.interval / 2;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let run = || -> Result<(), String> {
        let paced = polled(&whole_pair(), TIGHT);
        let reads = [pieces(UNIT, 0), pieces(UNIT, u64::from(UNIT))].concat();
        if (paced.outcome, paced.starts()) != (MetadataOutcome::FormatMismatch, reads) {
            return Err(format!("{:?} after {:?}", paced.outcome, paced.reads));
        }
        let early: Vec<String> = (paced.reads[1..].windows(2))
            .filter_map(|pair| {
                let (gap, start) = (pair[1].0 - pair[0].0, pair[1].1);
                // The gap before slot B's first piece measures the A-to-B transition; gaps between successive slot B
                // pieces measure spacing within B.
                let piece = match (pair[0].1 >= u64::from(UNIT), start >= u64::from(UNIT)) {
                    (true, _) => "a slot B piece",
                    (false, true) => "slot B's first piece",
                    (false, false) => "a slot A piece",
                };
                (gap < DRAIN).then(|| {
                    format!("{piece} at byte {start} came {gap} ticks after the read before it")
                })
            })
            .collect();
        if !early.is_empty() {
            return Err(format!("{}: {:?}", early.join("; "), paced.reads));
        }
        if paced.report.io_peak_bytes > 2 * PIECE || paced.report.io_saturated_windows == 0 {
            return Err(format!("{:?}", paced.report));
        }
        Ok(())
    };
    assert_eq!(run(), Ok(()));
    IGNORE.with(|plant| plant.set(true));
    let ignored = run();
    IGNORE.with(|plant| plant.set(false));
    assert!(
        ignored
            .as_ref()
            .is_err_and(|error| error.contains("a slot B piece")),
        "control: an ignored share issues a slot B piece before the bucket drained: {ignored:?}"
    );
}

#[test]
fn a_candidate_read_the_device_refuses_at_its_submit_returns_its_charge_to_the_recovery_io_share() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let scan = [&[0, PIECE][..], &CANDIDATES[..]].concat();
    let refused = polled_refusing(&valid_pair(BlockWrite::Sealed), AMPLE, Some(2));
    assert_eq!(
        (refused.outcome, refused.starts(), refused.refused),
        (MetadataOutcome::Open, scan, 1),
        "one queue-full refusal ahead of the first candidate's submit"
    );
    assert_eq!(
        refused.report.io_peak_bytes,
        CANDIDATES.len() as u64 * PIECE,
        "the refused submit's charge was returned: three candidate reads, 12,288 bytes"
    );
}

/// Under `TIGHT`, one piece of pacing charge drains in five ticks.
const TIGHT: HostShare = HostShare {
    bytes: 2 * PIECE,
    interval: 10,
    owners: 1,
};

/// In `refused`, the device refuses the first submission of read `nth`. The retry reaches the device one poll after
/// `clean`'s read `nth`, and each later read keeps `clean`'s gap to the read before it.
fn paced_as(refused: &Polled, clean: &Polled, nth: usize) -> Result<(), String> {
    let gaps = |run: &Polled| -> Vec<u64> {
        (run.reads[nth..].windows(2))
            .map(|pair| pair[1].0 - pair[0].0)
            .collect()
    };
    if refused.reads[nth].0 != clean.reads[nth].0 + 1 || gaps(refused) != gaps(clean) {
        return Err(format!("{:?} against {:?}", refused.reads, clean.reads));
    }
    Ok(())
}

/// A refused candidate's charge returns to the pacing bucket: its retry reaches the device at the next poll.
#[test]
fn a_candidate_read_the_device_refuses_at_its_submit_returns_its_charge_to_the_pacing_bucket() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let scan = [&[0, PIECE][..], &CANDIDATES[..]].concat();
    let clean = polled(&valid_pair(BlockWrite::Sealed), TIGHT);
    let refused = polled_refusing(&valid_pair(BlockWrite::Sealed), TIGHT, Some(2));
    assert_eq!(
        (clean.outcome, clean.starts(), clean.refused),
        (MetadataOutcome::Open, scan.clone(), 0)
    );
    assert_eq!(
        (refused.outcome, refused.starts(), refused.refused),
        (MetadataOutcome::Open, scan, 1),
        "one queue-full refusal ahead of the first candidate's submit"
    );
    assert!(
        refused.report.io_peak_bytes <= 2 * PIECE,
        "{:?}",
        refused.report
    );
    assert_eq!(paced_as(&refused, &clean, 2), Ok(()));
}

/// Under `DEEP`, the bucket's bulk room holds three pieces and drains half a piece each tick.
const DEEP: HostShare = HostShare {
    bytes: 128 * PIECE,
    interval: 256,
    owners: 1,
};

const BRIM: HostShare = HostShare {
    bytes: 554_577,
    interval: 244,
    owners: 1,
};

/// A sealed cold bootstrap reads a root that records this unit in four pieces of `PIECE` bytes.
const UNIT: u32 = 16_384;

fn whole_pair() -> Media {
    let store = planted(0, &wide_root(UNIT, false, Slot::A));
    lay(&store, u64::from(UNIT), &wide_root(UNIT, false, Slot::B));
    store
}

/// `continuation_refused` returns the clean run, the run with one queue-full refusal of slot B's second piece, and the
/// refused read's index.
fn continuation_refused(share: HostShare) -> (Polled, Polled, usize) {
    let reads = [pieces(UNIT, 0), pieces(UNIT, u64::from(UNIT))].concat();
    let nth = pieces(UNIT, 0).len() + 1;
    assert_eq!(reads[nth], 20_480);
    let clean = polled(&whole_pair(), share);
    let refused = polled_refusing(&whole_pair(), share, Some(nth));
    assert_eq!(
        (clean.outcome, clean.starts(), clean.refused),
        (MetadataOutcome::FormatMismatch, reads.clone(), 0),
        "{share:?}"
    );
    assert_eq!(
        (refused.outcome, refused.starts(), refused.refused),
        (MetadataOutcome::FormatMismatch, reads, 1),
        "{share:?}: one queue-full refusal of slot B's second piece"
    );
    (clean, refused, nth)
}

/// Under `AMPLE`, retrying slot B's second piece preserves the seven-piece `io_peak_bytes` peak.
#[test]
fn a_continuation_piece_the_device_refuses_at_its_submit_returns_its_charge_to_the_recovery_io_share()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (clean, refused, _) = continuation_refused(AMPLE);
    assert_eq!(
        (refused.report.io_peak_bytes, clean.report.io_peak_bytes),
        (7 * PIECE, 7 * PIECE),
        "slot A's three later pieces and slot B's four, each charged once"
    );
}

/// When the device refuses slot B's second piece, the pacing bucket refunds only that piece's charge.
#[test]
fn a_continuation_piece_the_device_refuses_at_its_submit_returns_its_charge_to_the_pacing_bucket() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (clean, refused, nth) = continuation_refused(TIGHT);
    assert_eq!(paced_as(&refused, &clean, nth), Ok(()));
    assert!(
        refused.report.io_peak_bytes <= 2 * PIECE,
        "{:?}",
        refused.report
    );
    let (_, deep, _) = continuation_refused(DEEP);
    let ticks: Vec<u64> = deep.reads.iter().map(|&(tick, _)| tick).collect();
    assert_eq!(
        ticks,
        [1, 2, 3, 4, 5, 7, 8, 10],
        "the bucket holds three pieces at the refusal at tick 6 and two behind its refund, so the retry fits at \
         tick 7, slot B's third piece at tick 8 and its fourth at tick 10"
    );
    let (_, brim, _) = continuation_refused(BRIM);
    let ticks: Vec<u64> = brim.reads.iter().map(|&(tick, _)| tick).collect();
    assert_eq!(
        ticks,
        [1, 2, 3, 4, 5, 7, 8, 10],
        "behind the refund, slot B's fourth piece misses the bulk room by one byte-tick at tick 9 and fits at tick 10"
    );
}
