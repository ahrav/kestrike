# 2027-01-01. The owner's store session keeps its watermark log under `owner-watermark`, and the soak receipt reserves that name

The store session of a lab owner keeps its watermark log in the state
directory's root under the name `owner-watermark`, with its staging entry
`owner-watermark.tmp` and the entry a conversion displaces it to,
`owner-watermark.displaced` (`OWNER_LOG_NAME` and `owner_log_entry` of
`crates/kestrike/src/bind/authority.rs`, which `WATERMARK_NAME` and
`log_entry` of `crates/kestrike/src/host/owner_store.rs` take). It kept
the log under `watermark`.

What follows the name, by the one rule of its three forms:

- A reset removes the owner's log and its two entries, and no file named
  `watermark` (`local_record` of `crates/kestrike/src/soak/store.rs`).
- The admission of a configuration's places refuses a configuration or a
  key file at one of the three names, and admits one at `watermark`
  (`entry` of `crates/kestrike/src/host/provision.rs`).
- The soak receipt's admission reserves the three names in a locked state
  directory and beside a lock file, as it reserves the authority record:
  a receipt there ends `KESTRIKE_SOAK_RECEIPT names the <name> record`
  ahead of any write (`reserved` of `crates/kestrike/src/soak/receipt.rs`).
  A default build so turns down a soak receipt named at the owner's log,
  its staging entry or its displaced entry in its own locked state
  directory, or beside a lock file, where it took one before.
- A directory that holds an owner's log is no soak store's directory to
  that admission: an ordinary receipt beside a standing owner log is
  taken. The soak store's mark stays the store's own log, `watermark`.

Reason: the reconciler keeps its watermark log under `watermark` in its
state directory (`WATERMARK` of `crates/kestrike-reconciler/src/state.rs`),
and the soak store keeps its own under that name in its store directory.
A reset removes the owner's log by its name alone, so a log named
`watermark` had a plain reset remove a reconciler's file of that name. The
soak receipt's admission took a directory that holds `watermark` for a
soak store's, which was the one thing that turned a receipt at the owner's
log down; behind the new name the admission reserves the log by name.

A state directory that an earlier build of this change wrote holds a file
`watermark` that no reset of this build removes: its next `reset` records
the log under the new name, and the file stays until its operator removes
it.

This replaces the log's name in the entry of 2026-12-31 that opens "An
owner alone on its drive keeps its records in the table that two hosts
read".
