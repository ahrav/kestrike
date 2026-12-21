//! The soak's run on a scripted namespace whose largest transfer is 131,072 bytes, with the driver's limits derived
//! by `scripted_split_over`.

use super::*;
use crate::storage::device::scripted_split_over;

#[test]
fn a_namespace_that_grants_131072_bytes_passes_the_shape_and_attaches_once_its_runs_are_reserved() {
    crate::exact_child::run(
        "soak::bound_tests::outside_split_tests::a_namespace_that_grants_131072_bytes_passes_the_shape_and_attaches_once_its_runs_are_reserved",
        Duration::from_secs(120),
        || {
            const ADDRESS: &str = "scripted:soak-split-run";
            let (env, arena) = (Environment::detached(), serving_arena());
            let (mut storage, log) = logged_soak_storage();
            let mut registration = registration_tests::registered(&env, &arena);
            let grant = (SPDK.queue_depth, QUEUE_ENTRIES, 131_072);
            let mut disk = scripted_split_over(ADDRESS, &mut registration, 1 << 22, grant);
            serve(&mut disk);
            assert_eq!(shape_admitted(&storage, &arena, &disk), Ok(()));
            let seen = watch(&mut disk, ADDRESS, &log);
            let outcome = driven(&mut storage, &arena, registration, disk)
                .expect("the controller stopped, so the run hands its outcome back");
            assert_eq!(
                outcome,
                Ok(Some(SoakFailure::NeverServing)),
                "the soak ran its workload and closed its volume"
            );
            assert!(
                scripted_device_commanded(),
                "the run attached its volume, whose gate's Register reached the device"
            );
            assert_drained_after_the_proven_stop(ADDRESS, &seen, &storage, &log);
        },
    );
}
