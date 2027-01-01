# 2026-12-28. An ended preempt holds its key to the Report by itself and asks an `EndedRecords` about the engine's own records alone.

`EndedPreempt::target` (`crates/kestrike/src/storage/device/reservation.rs`)
reads that no registrant under the key holds and that some registrant carries
it, and asks the trait whether the records give the key to an attach that is
not ended and whether they tie each registrant under it to an ended one.
`VolumeRecord` implements it (`crates/kestrike/src/failover/poll.rs`) by the
calls the target test made itself, in their order, and the refusals keep
their order. Reason: the reservation module named `VolumeRecord`, so the
device layer could not stand without the failover records, and a second
engine is to share that layer; the trait has one implementation until it
does. Declined: a predicate of the engine's in the target test's place, which
can pass a key that no registrant carries. The trait is a compile-time bound:
no dispatch at run time and no allocation.
