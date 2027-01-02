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
- The fault's record is written at a second read of that hook, behind the
  transfer's return, and only where the fault is gone then. Reason: a
  record of the arming would also stand behind a transfer that the store's
  client refused by itself.
- The faults are those of the soak store's test client. Reason: a second
  faulting store would double it.
- `resolve` takes no word of the fault. Reason: the exercise asks what the
  record says, and an answer that follows the word would hide a record that
  says otherwise.
- `resolve` holds the copy to the list of files in the first host's record.
  Reason: a copy that was taken between the designation and the drain names
  the first host as well, and the second host would wait over a store that
  the first one never left.
- The start of the host that does not own has to be refused with the code
  of its wait, and then exits 0. Reason: a cell cuts a cycle at a step that
  does not exit 0, and that refusal is what the exercise shows.
- `handoff_stop` puts its rule for that host behind the cell's own reading
  of the start history, by one more `cfg(test)` read in the cell's
  `units.rs`. Reason: the cell's exit 1 has other causes, which a rule over
  the exit alone would forgive.
- The records are trusted as the cell wrote them under its locks. One that
  was altered or taken away by hand is found only where a check names it.
  Reason: the caller moves the files that the guide names and no others.
- The pair that the first host's owner enrolls for the second host states
  that host's storage limits, read off a storage of the same sizing.
  Reason: the product's standby states them in its enrollment, and an owner
  compares them with its own ahead of a transfer.

Limits: the cases run over the simulated pair, and no device ran. No
refusal and no timeout of a production store is produced. The two starts
run over two copies of one store, so nothing shows a race of the two for
one store.
