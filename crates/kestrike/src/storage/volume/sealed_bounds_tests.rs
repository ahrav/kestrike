//! During a sealed cold bootstrap, the initial slot probes are exempt. Each other root-area read charges its bytes to the recovery I/O share before submission (SHARE-BEFORE-ISSUE in `recovery::io_share`). Each `poll_storage` call makes zero heap allocations.

use super::super::device::sim::{Media, media};
use super::super::device::{BlockWrite, RefusalReason, SubmitRefusal};
use super::super::recovery::io_share::IGNORE;
use super::super::recovery::{HostShare, Labeled, MetadataOutcome, ROOT_AREA, Slot};
use super::super::volume_fixture::{MEDIA, OneBlock, Unit, maintenance_len, unit};
use super::RecoveryReport;
use super::bootstrap_tests::{
    FORMAT, arena, arena_maintaining, attach_with, over, read_starts, storage_at,
};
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
    polled_with(store, share, Labeled::Shared, None)
}

fn polled_under(store: &Media, share: HostShare, label: Labeled) -> Polled {
    polled_with(store, share, label, None)
}

fn polled_refusing(
    store: &Media,
    share: HostShare,
    label: Labeled,
    refusal: (usize, RefusalReason),
) -> Polled {
    polled_with(store, share, label, Some(refusal))
}

fn polled_with(
    store: &Media,
    share: HostShare,
    label: Labeled,
    refusal: Option<(usize, RefusalReason)>,
) -> Polled {
    let mut storage = storage_at(unit());
    storage.recovery.io = share;
    let buffers = arena_maintaining(1, maintenance_len());
    let (disk, control) = over(store);
    let authority = crate::storage::ServingAuthority::fixture().labeled(label);
    let mut volume = attach_with(&storage, &buffers, disk, authority);
    let mut out = Vec::with_capacity(16);
    let (mut reads, mut allocations, mut refusing) = (Vec::new(), 0, false);
    for now in 1..=ROUNDS as u64 {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        if let Some((_, reason)) = refusal.filter(|&(count, _)| count == reads.len() && !refusing) {
            control.refuse_next(SubmitRefusal { reason, code: None });
            refusing = true;
        }
        control.tick(64);
        let before = crate::instrument::allocations();
        let _ = volume.poll_storage(now, &mut out);
        allocations = allocations.max(crate::instrument::allocations() - before);
        out.clear();
        let starts = read_starts(&control);
        reads.extend(starts[reads.len()..].iter().map(|&start| (now, start)));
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

const DRAIN: u64 = 5;

const TIGHT: HostShare = HostShare {
    bytes: 2 * PIECE,
    interval: 2 * DRAIN,
    owners: 1,
};

fn paced(store: &Media, label: Labeled, scan: &[u64]) -> Result<(), String> {
    let paced = polled_under(store, TIGHT, label);
    if (paced.outcome, &paced.starts()[..]) != (MetadataOutcome::Open, scan) {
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
}

fn ignoring(run: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    IGNORE.with(|plant| plant.set(true));
    let ignored = run();
    IGNORE.with(|plant| plant.set(false));
    ignored
}

/// The share holds two pieces per ten ticks, and its bucket holds one piece of bulk room beside the suffix reserve.
/// The two slot probes reach the device within one drain span of each other. Each candidate read reaches it at least
/// five ticks, one piece's drain, after the candidate before it, and the RESET then opens the volume. With the share
/// ignored the spacing fails.
#[test]
fn a_sealed_cold_bootstrap_above_the_recovery_io_share_defers_its_candidate_reads() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let scan = [&[0, PIECE][..], &CANDIDATES[..]].concat();
    let run = || paced(&valid_pair(BlockWrite::Sealed), Labeled::Shared, &scan);
    assert_eq!(run(), Ok(()));
    let ignored = ignoring(run);
    assert!(
        ignored
            .as_ref()
            .is_err_and(|error| error.contains("ticks after the read before it")),
        "control: an ignored share issues a candidate read before the bucket drained: {ignored:?}"
    );
}

fn root_area_blocks() -> Vec<u64> {
    (0..ROOT_AREA as u64 / PIECE).map(|n| n * PIECE).collect()
}

/// With `Labeled::Committed(FORMAT)` or `Labeled::Unlabeled`, an atomic cold bootstrap reads all eight 4096-byte
/// blocks in the root area. The recovery I/O share exempts the two slot probes and charges 4096 bytes for each
/// remaining read.
#[test]
fn a_labeled_atomic_cold_bootstrap_charges_each_read_past_its_two_slot_probes_to_the_recovery_io_share()
 {
    for (label, store, outcome) in [
        (
            Labeled::Committed(FORMAT),
            valid_pair(BlockWrite::Atomic),
            MetadataOutcome::Open,
        ),
        (
            Labeled::Unlabeled,
            media(MEDIA),
            MetadataOutcome::Unformatted,
        ),
    ] {
        let labeled = polled_under(&store, AMPLE, label);
        assert_eq!(
            (labeled.outcome, labeled.starts()),
            (outcome, root_area_blocks()),
            "{label:?}"
        );
        assert_eq!(
            labeled.report.io_peak_bytes,
            6 * PIECE,
            "{label:?}: the six reads behind the two slot probes"
        );
    }
}

#[test]
fn a_labeled_atomic_cold_bootstrap_at_a_12288_byte_unit_charges_its_third_block_s_whole_length() {
    const BLOCK: u64 = 12_288;
    let _unit = Unit::hold(BLOCK as u32);
    for (label, outcome) in [
        (Labeled::Unlabeled, MetadataOutcome::Unformatted),
        (Labeled::Pending(FORMAT), MetadataOutcome::Unformatted),
        (Labeled::Committed(FORMAT), MetadataOutcome::BlankDevice),
    ] {
        let labeled = polled_under(&media(MEDIA), AMPLE, label);
        assert_eq!(
            (labeled.outcome, labeled.starts()),
            (outcome, vec![0, BLOCK, 2 * BLOCK]),
            "{label:?}"
        );
        assert_eq!(
            labeled.report.io_peak_bytes, BLOCK,
            "{label:?}: the read at byte 24,576 charges its 12,288 bytes, of which 8,192 lie in the root area"
        );
    }
}

#[test]
fn an_atomic_scan_read_the_device_refuses_at_its_submit_returns_its_charge_to_the_recovery_io_share()
 {
    let label = Labeled::Committed(FORMAT);
    let store = valid_pair(BlockWrite::Atomic);
    let full = polled_refusing(&store, AMPLE, label, (2, RefusalReason::QueueFull));
    assert_eq!(
        (full.outcome, full.starts(), full.refused),
        (MetadataOutcome::Open, root_area_blocks(), 1),
        "one queue-full refusal ahead of the first scan read's submit"
    );
    assert_eq!(
        full.report.io_peak_bytes,
        6 * PIECE,
        "the refused submit's charge was returned: six scan reads, 24,576 bytes"
    );
    let gone = polled_refusing(&store, AMPLE, label, (2, RefusalReason::InvalidRange));
    assert_eq!(
        (gone.outcome, gone.starts(), gone.refused),
        (
            MetadataOutcome::SlotUnreadable { slot: Slot::B },
            vec![0, PIECE],
            1
        ),
        "a scan read refused for good at its submit ends the bootstrap"
    );
    assert_eq!(
        gone.report.io_peak_bytes, 0,
        "the refused submit's charge was returned"
    );
}

fn refused_read_reaches_the_next_poll(store: &Media, label: Labeled) {
    let paced = polled_under(store, TIGHT, label);
    let refused = polled_refusing(store, TIGHT, label, (2, RefusalReason::QueueFull));
    assert_eq!(
        (paced.outcome, refused.outcome, refused.refused),
        (MetadataOutcome::Open, MetadataOutcome::Open, 1)
    );
    assert_eq!(refused.starts(), paced.starts());
    let tick = |polled: &Polled, read: usize| polled.reads[read].0;
    assert_eq!(
        tick(&refused, 2),
        tick(&paced, 2) + 1,
        "the refused read reaches the device one poll behind its refusal, so the bucket holds no charge for it"
    );
    assert_eq!(
        tick(&refused, 3) - tick(&refused, 2),
        tick(&paced, 3) - tick(&paced, 2),
        "the next charged read keeps its spacing behind the read the device accepted"
    );
}

#[test]
fn an_atomic_scan_read_refused_queue_full_under_a_tight_share_reaches_the_device_at_the_next_poll()
{
    refused_read_reaches_the_next_poll(&valid_pair(BlockWrite::Atomic), Labeled::Committed(FORMAT));
}

#[test]
fn a_sealed_candidate_read_refused_queue_full_under_a_tight_share_reaches_the_device_at_the_next_poll()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    refused_read_reaches_the_next_poll(&valid_pair(BlockWrite::Sealed), Labeled::Shared);
}

/// The share drains one piece every five ticks. A labeled atomic cold bootstrap's two slot probes reach the device
/// less than five ticks apart. Each read of the root area's other six blocks reaches it at least five ticks after
/// the preceding read. Ignoring the share produces a gap shorter than five ticks between consecutive reads.
#[test]
fn a_labeled_atomic_cold_bootstrap_above_the_recovery_io_share_defers_its_reads_of_the_root_area() {
    let scan = root_area_blocks();
    let run = || {
        paced(
            &valid_pair(BlockWrite::Atomic),
            Labeled::Committed(FORMAT),
            &scan,
        )
    };
    assert_eq!(run(), Ok(()));
    let ignored = ignoring(run);
    assert!(
        ignored
            .as_ref()
            .is_err_and(|error| error.contains("ticks after the read before it")),
        "control: an ignored share issues a read of the root area before the bucket drained: {ignored:?}"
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

#[test]
fn each_tick_of_a_labeled_atomic_cold_bootstrap_makes_zero_heap_allocations_and_attach_charges_its_root_area()
 {
    for (label, store, outcome) in [
        (
            Labeled::Committed(FORMAT),
            valid_pair(BlockWrite::Atomic),
            MetadataOutcome::Open,
        ),
        (
            Labeled::Pending(FORMAT),
            valid_pair(BlockWrite::Atomic),
            MetadataOutcome::Open,
        ),
        (
            Labeled::Unlabeled,
            media(MEDIA),
            MetadataOutcome::Unformatted,
        ),
        (
            Labeled::Pending(FORMAT),
            media(MEDIA),
            MetadataOutcome::Unformatted,
        ),
    ] {
        let labeled = polled_under(&store, AMPLE, label);
        assert_eq!(labeled.outcome, outcome, "{label:?}");
        assert_eq!(
            labeled.starts().len(),
            8,
            "{label:?}: the scan read the root area"
        );
        assert_eq!(labeled.allocations, 0, "{label:?}: a tick allocated");
    }
    let storage = plain(2);
    let buffers = arena();
    let clock = crate::storage::portable::scripted::ScriptedClock::trusted();
    let charge = |disk: &_, label| {
        super::attach::Volume::attach_charge(
            &storage,
            &buffers,
            disk,
            &*clock,
            &crate::storage::ServingAuthority::fixture().labeled(label),
            super::super::volume_fixture::DEPTH,
            super::super::volume_fixture::TICK,
        )
        .expect("a charge")
    };
    let labels = [
        Labeled::Unlabeled,
        Labeled::Pending(FORMAT),
        Labeled::Committed(FORMAT),
    ];
    let copy = |label| {
        let storage = plain(2);
        let (disk, _control) = over(&media(MEDIA));
        let authority = crate::storage::ServingAuthority::fixture().labeled(label);
        let volume = attach_with(&storage, &buffers, disk, authority);
        volume.metadata.root_area.as_ref().map(|copy| copy.len())
    };
    let (disk, _control) = over(&media(MEDIA));
    let shared = charge(&disk, Labeled::Shared);
    assert_eq!(copy(Labeled::Shared), None, "the shared label");
    for label in labels {
        assert_eq!(charge(&disk, label), shared + ROOT_AREA, "{label:?}");
        assert_eq!(copy(label), Some(ROOT_AREA), "{label:?}");
    }
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (sealed, _control) = over(&media(MEDIA));
    for label in [Labeled::Shared].into_iter().chain(labels) {
        assert_eq!(
            charge(&sealed, label),
            shared,
            "{label:?}: a sealed area's attach charges the 4,096-byte atomic area's shared amount"
        );
        assert_eq!(
            copy(label),
            None,
            "{label:?}: a sealed area's attach holds no root-area copy"
        );
    }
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
    const INTERVAL: u64 = 10;
    const DRAIN: u64 = INTERVAL / 2;
    const UNIT: u32 = 16_384;
    let tight = HostShare {
        bytes: 2 * PIECE,
        interval: INTERVAL,
        owners: 1,
    };
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let run = || -> Result<(), String> {
        let store = planted(0, &wide_root(UNIT, false, Slot::A));
        lay(&store, u64::from(UNIT), &wide_root(UNIT, false, Slot::B));
        let paced = polled(&store, tight);
        let reads = [pieces(UNIT, 0), pieces(UNIT, u64::from(UNIT))].concat();
        if (paced.outcome, paced.starts()) != (MetadataOutcome::FormatMismatch, reads) {
            return Err(format!("{:?} after {:?}", paced.outcome, paced.reads));
        }
        let ticks: Vec<u64> = paced.reads.iter().map(|&(tick, _)| tick).collect();
        for (nth, pair) in ticks[1..].windows(2).enumerate() {
            if pair[1] - pair[0] < DRAIN {
                return Err(format!(
                    "charged read {} came {} ticks after the read before it: {ticks:?}",
                    nth + 1,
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
        "control: an ignored share issues a piece before the bucket drained: {ignored:?}"
    );
}

#[test]
fn a_candidate_read_the_device_refuses_at_its_submit_returns_its_charge_to_the_recovery_io_share() {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let scan = [&[0, PIECE][..], &CANDIDATES[..]].concat();
    let refused = polled_refusing(
        &valid_pair(BlockWrite::Sealed),
        AMPLE,
        Labeled::Shared,
        (2, RefusalReason::QueueFull),
    );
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
