//! `Soak::close` releases the held leases before read-back so the lookup can acquire a lease.

use std::num::NonZeroU8;
use std::time::{Duration, Instant};

use super::*;
use crate::storage::owner_fixture::{
    Device, SimDisk, TestPlatform, arena_on, heap_storage_limited_on,
};

const PATIENCE: Duration = Duration::from_secs(2);

const CONFIG: SoakConfig = SoakConfig {
    seed: 0x5EED,
    keys: NonZeroU8::new(8).unwrap(),
    body_cap: 100,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    patience: PATIENCE,
};

#[test]
fn the_close_reads_back_a_key_whose_lease_rights_the_soak_s_own_held_leases_use_up() {
    let storage = heap_storage_limited_on(512 << 10, 64 << 10, 8, 2);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let Device { volume, control } = Device::new(&storage, &arena);
    let reader = storage.register().unwrap();
    let mut soak: Soak<'_, '_, TestPlatform, SimDisk, Vec<u8>> =
        Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control);
    soak.fill(0).unwrap();
    for _ in 0..2_000 {
        if soak.unsettled() == 0 {
            break;
        }
        soak.poll();
    }
    assert!(
        soak.is_published(0) && soak.witnesses().served,
        "premise: key 0 is published"
    );
    soak.acquire(0).unwrap();
    soak.acquire(0).unwrap();
    let refused = soak.reader.lookup(&key(0), TRIES, &mut budget()).err();
    assert_eq!(
        (soak.leases.len(), refused, soak.failure()),
        (2, Some(LookupError::LeaseLimit), None),
        "premise: the soak's two held leases use up the storage's lease limit of 2, so a further lookup of the \
         key is refused"
    );
    let began = Instant::now();
    let ended = soak.close();
    let closed = began.elapsed();
    let line = String::from_utf8(ended.receipt).unwrap();
    assert_eq!(
        (ended.failure, ended.replaced),
        (None, None),
        "the read-back reads key 0 once the close has released the held leases: {line}"
    );
    assert!(matches!(ended.closed, Closed::Drained(_)), "{line}");
    assert!(
        closed < PATIENCE,
        "the read-back waits out no patience: {closed:?}"
    );
}
