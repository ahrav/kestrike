//! A warm open reaches `Readiness::Live` when `Labeled::Committed` names the format ID in the sealed checkpoint's roots. A different committed ID, `Pending`, or `Unlabeled` yields `MetadataOutcome::OtherDevice` with zero restored entries and zero writes.

use std::cell::RefCell;
use std::rc::Rc;

use crate::bind::DeviceKind;
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
};
use crate::storage::device::identify_fixture::{INSTANCE_MODEL, NVME_CD01, facts as captured};
use crate::storage::device::{
    AttachFacts, BlockWrite, DeviceAcceptance, LossReading, LossState, Mechanism, SupplyVerdict,
};
use crate::storage::recovery::{FormatId, Labeled};
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::{BUFFER, OneBlock, facts};
use crate::storage::warm_sim::{
    TenureA, attach_successor, object_key, shard_store, storage, tenure_a_with, tick,
};
use crate::storage::{MetadataOutcome, Readiness, ServingAuthority};

use super::bootstrap_tests::writes;
use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};

const CD01: (u16, u16) = (0x1d0f, 0xcd01);

const OTHER: FormatId = FormatId([0x5c; 16]);

const ALL_FOUR: [SupplyVerdict; 4] = [
    SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache),
    SupplyVerdict::Accepted(Mechanism::Sealed),
    SupplyVerdict::Accepted(Mechanism::SingleReach),
    SupplyVerdict::Accepted(Mechanism::LabelAtOpen),
];

fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

fn accepted_over(facts: AttachFacts) -> (AttachFacts, DeviceAcceptance) {
    DeviceAcceptance::form_over(
        DeviceKind::Nvme,
        "0000:00:1f.0".to_owned(),
        INSTANCE_MODEL.to_owned(),
        CD01,
        facts,
        true,
    )
}

#[derive(Debug)]
struct Opened {
    outcome: MetadataOutcome,
    format: Option<FormatId>,
    live: bool,
    resident: usize,
    writes: usize,
    media_kept: bool,
}

fn opened(a: &TenureA, label: Labeled) -> Opened {
    let media = Rc::new(RefCell::new(a.media.borrow().clone()));
    let records = shard_store(a.named, false);
    let _held = OneBlock::hold(BlockWrite::Sealed);
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut volume, control, _) =
        attach_successor(&storage, &buffers, &media, authority.labeled(label), own);
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            break;
        }
        tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    let format = volume.format_id();
    let live = outcome == MetadataOutcome::Open
        && match crate::storage::store_tests::replay_fixture(&mut volume) {
            Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
            began => began == Ok(Readiness::Live),
        };
    let resident = {
        let pool = storage.live_pool().expect("the pool");
        let mut access = pool.lock().expect("the pool gate");
        let resident = access.tables().state.ledger.resident;
        access.release();
        resident
    };
    Opened {
        outcome,
        format,
        live,
        resident,
        writes: writes(&control).len(),
        media_kept: *media.borrow() == *a.media.borrow(),
    }
}

#[test]
fn a_single_reach_kind_attaches_with_all_four_supplies_accepted_and_opens_warm_under_a_committed_label_after_a_report_basis_takeover()
 {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    let (returned, record) = accepted_over(captured(NVME_CD01));
    assert_eq!(record.verdicts(), ALL_FOUR, "{record}");
    assert!(record.accepted() && !record.unsupplied(), "{record}");
    assert_eq!(
        *record.loss().reading(),
        LossReading::LabelAtOpen {
            state: LossState::Instance
        }
    );
    assert_eq!(returned.block_write, BlockWrite::Sealed);
    let simulated = {
        let _held = OneBlock::hold(BlockWrite::Sealed);
        let mut simulated = facts(BUFFER);
        simulated.block_write = BlockWrite::Atomic;
        simulated
    };
    let (judged, over_simulated) = accepted_over(simulated);
    assert_eq!(
        over_simulated.verdicts(),
        ALL_FOUR,
        "the simulated disk's facts take the captured device's verdicts: {over_simulated}"
    );
    assert_eq!(judged.block_write, BlockWrite::Sealed);
    let a = {
        let _held = OneBlock::hold(BlockWrite::Sealed);
        tenure_a_with(4, content)
    };
    let shared = opened(&a, Labeled::Shared);
    assert!(
        shared.live,
        "premise: the sealed checkpoint loads warm: {shared:?}"
    );
    // A root block holds its encoding version, little-endian, in the two bytes behind its eight-byte magic.
    const VERSION_AT: usize = 8;
    let versions = [0, 4096].map(|slot| {
        let version = a.media.borrow()[slot + VERSION_AT..][..2].try_into();
        (slot, u32::from(u16::from_le_bytes(version.unwrap())))
    });
    let range = crate::failover::rollout::FormatSet::current();
    let range = range.versions(crate::failover::rollout::Family::RecoveryBlock);
    for (slot, version) in versions {
        assert_eq!(
            version,
            u32::from(crate::storage::RECOVERY_SEALED_VERSION),
            "the root at byte {slot} of the sealed area records the sealed version"
        );
        assert!(
            (range.reads.0..=range.reads.1).contains(&version),
            "the recovery block's read range {:#x}..={:#x} holds the recovered root version {version:#x}",
            range.reads.0,
            range.reads.1
        );
    }
    let own = shared.format.expect("the roots' format ID");
    let committed = opened(&a, Labeled::Committed(own));
    assert_eq!(committed.outcome, MetadataOutcome::Open, "{committed:?}");
    assert!(committed.live, "{committed:?}");
    assert!(
        committed.resident > 0,
        "the open restored the saved entries"
    );
    assert_eq!(committed.resident, shared.resident);
    assert_eq!(committed.writes, 0, "a warm open writes nothing");
    assert!(committed.media_kept);
    for label in [
        Labeled::Committed(OTHER),
        Labeled::Pending(own),
        Labeled::Unlabeled,
    ] {
        let refused = opened(&a, label);
        assert_eq!(
            refused.outcome,
            MetadataOutcome::OtherDevice,
            "{label:?}: {refused:?}"
        );
        assert_eq!(
            (refused.live, refused.resident, refused.writes),
            (false, 0, 0),
            "{label:?}"
        );
        assert!(refused.media_kept, "{label:?}");
    }
}
