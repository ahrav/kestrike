use crate::storage::owner_fixture::sequence_storage_with_metadata;
use crate::storage::{SPAN_FIT, SPAN_FUND, SPAN_LOG};

use super::frame::Kind;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS};
use super::put_tests::{request, scene_over, three_extents};

const METADATA: usize = 2 * 253_952;

/// `placed` queues both `PutPrepare` frames before polling, sets `lookup_work` to `1 + extent_bound`, and returns `(object, first_unit, unit_count)` for each placement pass in log order.
fn placed(fit: u8, fund: bool) -> Vec<(u64, u64, u64)> {
    let storage = sequence_storage_with_metadata(METADATA);
    let steps = 1 + storage.pool_report().unwrap().extent_bound;
    let config = OwnerConfig {
        lookup_work: steps,
        ..OWNER
    };
    let mut passes = Vec::new();
    scene_over(storage, config, &PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let serials = [scene.begin(0, at, 10), scene.begin(1, at, 11)];
        SPAN_FIT.with(|setting| setting.set(fit));
        SPAN_FUND.with(|setting| setting.set(fund));
        SPAN_LOG.with(|log| std::mem::take(&mut *log.borrow_mut()));
        for (peer, serial) in serials.into_iter().enumerate() {
            let name = 10 + peer as u8;
            let header = scene.frame(peer, Kind::PutPrepare, at, name, three_extents(serial));
            scene.inject(peer, &header);
        }
        scene.polls(12);
        for peer in 0..2 {
            let kinds: Vec<_> = (scene.replies(peer).iter())
                .map(|reply| reply.kind)
                .collect();
            assert_eq!(kinds, [Kind::PutReady], "peer {peer}");
        }
        passes = SPAN_LOG.with(|log| std::mem::take(&mut log.borrow_mut().placed));
    });
    SPAN_FIT.with(|setting| setting.set(0));
    SPAN_FUND.with(|setting| setting.set(false));
    passes
}

/// With `SPAN_FIT = 0` and `SPAN_FUND = false`, the PUTs alternate one extent per turn across six contiguous placement passes. With `SPAN_FIT = 4` and `SPAN_FUND = true`, each PUT places all three extents in one pass.
#[test]
fn outside_probe_two_placing_puts_interleave_their_extents() {
    let present = placed(0, false);
    let owners: Vec<u64> = present.iter().map(|pass| pass.0).collect();
    assert_eq!(present.len(), 6, "{present:?}");
    assert_ne!(owners[0], owners[1], "{present:?}");
    assert_eq!(owners, [owners[0], owners[1]].repeat(3), "{present:?}");
    for pair in present.windows(2) {
        assert_eq!(pair[1].1, pair[0].1 + pair[0].2, "{present:?}");
    }
    let funded = placed(4, true);
    assert_eq!(funded.len(), 2, "{funded:?}");
    assert_ne!(funded[0].0, funded[1].0, "{funded:?}");
    assert_eq!(funded[0].2, funded[1].2, "{funded:?}");
    let units: u64 = present.iter().map(|pass| pass.2).sum();
    assert_eq!(funded[0].2 + funded[1].2, units, "{present:?} {funded:?}");
    println!("PUTTURNS present={present:?} funded={funded:?}");
}
