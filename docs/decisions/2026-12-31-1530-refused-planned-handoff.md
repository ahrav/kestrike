# 2026-12-31. A planned handoff's transfer takes two scripted faults, and one host serves behind each by the shard record alone

This adds to
[the entry on the planned handoff of the host pair](2026-12-31-1310-planned-handoff-on-the-host-pair.md).
The exercise `planned-handoff-refused` gets its commands: `handoff` takes
the word `transfer-refused` or `transfer-unknown`, `handoff_resolve` names
the owner, the two starts run behind it, and `handoff_stop` ends both hosts.

- The fault is armed on the store lane's thread, at one more read of that
  thread's test hook in `crates/kestrike/src/host/lane.rs`, right ahead of
  the transfer's store write. Reason: the next store write of that thread
  is then the transfer's own. A fault armed on the command's thread never
  reaches it, and one armed sooner takes another write.
- The faults are those of the soak store's test client, so
  `crates/kestrike/src/soak/mod.rs` opens that test module to the crate.
  Reason: a second faulting store would double it.
- `resolve` takes no word of the fault. Reason: the exercise asks what the
  record says, and an answer that follows the word would hide a record that
  says otherwise.
- The start of the host that does not own has to be refused with the code
  of its wait, and then exits 0. Reason: a cell cuts a cycle at a step that
  does not exit 0, and that refusal is what the exercise shows.
- The pair that the first host's owner enrolls for the second host states
  that host's storage limits, read off a storage of the same sizing.
  Reason: the product's standby states them in its enrollment, and an owner
  compares them with its own ahead of a transfer.

Limits: the cases run over the simulated pair, and no device ran. No
refusal and no timeout of a production store is produced. The two starts
run over two copies of one store, so nothing shows a race of the two for
one store.
