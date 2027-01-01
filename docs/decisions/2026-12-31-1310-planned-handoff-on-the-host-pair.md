# 2026-12-31. The gated owner hands its shard to a second host by the cache's own transfer, and its own process plays the zone's part

The measurement cell gets the commands of the exercise `planned-handoff`:
`handoff_start`, `handoff`, `handoff_successor` and `handoff_check` of
`storage::device::spdk::hardware_tests::gated::commands`. The section "The
planned handoff's cases" of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/guide.md`
states a cycle.

- The first host's owner records the second host's attach, enrolls it,
  reserves its slot and designates it, behind its first Publish and on the
  store that it holds open. Reason: a volume record that names the second
  host ahead of the first start is refused, since a fresh acquisition wants
  exactly one attach there, and no other process can open the store of a
  serving owner.
- That owner delivers the sealed request to its own inbox. Reason: no
  production command sends one.
- `handoff` reads the ledger's last row under the ledger's lock and keeps
  the lock until it has published the record of the handoff for the second
  time. The line that it prints comes behind the lock. Reason: a row
  between the boundary and the withdrawal would be judged as lost or as
  kept by chance.
- From the first Publish until the planned exit begins its drain no
  elective checkpoint pass starts. The transfer's own pass follows.
  Reason: a transfer whose capture finds no free slot resumes in place.
- A tenure that ends by its own committed transfer closes clean with no
  stop request. Every other end with no drain stays a failed one. Reason: a
  cell cuts a cycle at a stop whose owner's end record states a failure.
- The check has its own rule and takes nothing of the takeover's boundary.
  A key whose last row is a fill hits with its exact bytes and every other
  key misses. Reason: a former that ended by itself leaves no pending act
  to excuse.
- `handoff` states the store that the owner left, file by file, and the
  check holds the second host's start to that list. Reason: the first
  tenure of every cycle has the same session, so a session tells no copy of
  an earlier cycle.

Each seam in the gated owner is one read of a thread-local that is empty
unless `handoff_owner` filled it.

Limits: the cases run over the simulated pair, and no device ran. A cycle
says nothing of a production command, a production store, a zone loop or a
deployed composition.
