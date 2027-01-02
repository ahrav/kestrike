# 2026-12-31. An owner alone on its drive keeps its records in the table that two hosts read, and several owners of one drive keep the file store

A lab build of `kestrike-owner` whose configuration names one owner opens
the DynamoDB table that the configuration names, in `run`, in `retire`,
in `abandon` and in `reset --config FILE fresh`: the AWS client with the
host role's credentials, the table by `Table::open`, the kernel crate's
`Dynamo` over it (`table.rs` of the owner program), and the store
session's client under a file-backed watermark log, `owner-watermark`, in the
state directory. The one function that opens the session is the kernel
crate's (`opened`, in `crates/kestrike/src/host/owner_store.rs`), generic
over the store and compiled for tests and under the lab cfg. A lab build
reaches it through its door `lab_store`, which is compiled under the lab
cfg alone and listed in the source rule.

The four keys that the table needs, `table`, `region`, `host` with the
own `host.<n>` line, and `store_request_deadline_us`, are keys of every
owner's file. `kestrike-bind --owner-file` and `kestrike-inspect plan
--config` load an owner's file in a default build and turn down a file
without them, and a file of several owners states them though its run
opens no table. Reason: the loader has one form of the file for every
word that reads it. A loader that asked the keys by the word, or by the
count of owners, would take a file for one word that the next refuses.

A configuration of several owners of one drive keeps the file store, as
the change that brought that form made it. Its `run` takes the road of
the ranges (`run/ranges.rs` of the owner program), which opens the one
file store at the root of the drive's state directory under the root's
owner lock (`RangesStore::open` in `crates/kestrike/src/soak/store.rs`),
writes each range's first records there and gives each owner a client of
it. Such a run opens no table and no store session, and a reset of such a
root records no watermark log. The key `owners` selects the form, and
each form has one store: no key selects a store.

Reason for the table: a takeover needs conditional writes that two hosts
see, and the tree holds one such store. The file store's compare is
conditional only while one process writes the files, so it does not stay
as a second backend of the owner that a second host can take over.

Reason for the file store under several owners: that form runs its owners
in one process on one host. A configuration names several owners only
over a local NVMe drive (`AttachShape::owners_most`), which one host
reaches, the store's files stand in that host's state directory, and the
process writes them under the root's owner lock. No second host reads
them and no takeover of a range by another host goes through them, so the
file store's compare holds for that form. Moving the form to the table is
a change of its own.

What leaves with this change: the lab constructor of the one owner's
file-store client (`lab_client` of `crates/kestrike/src/soak/store.rs`),
its export from the lab door and its rows of the source rule. What stays:
the file store itself, for the soak and for the ranges, and the reset's
emptying of the file store's directory of a state directory. Under
several owners that directory is the cycle's store; under one owner the
emptying clears a directory that an earlier build or the soak wrote.

The least time of a store call that the key `store_call_us` states, which
held the file store to a table's pace, is given to the session's client
and to the seed's session, which makes a cycle's first records,
as it is to the ranges' store, so a file that states it keeps what it
states. The session turns away a mapping of every reach but `Shared`,
ahead of its log and of the store, and asks no device acceptance: an
owner over the table fences by reservations. The owner program's one
open of the table takes the mapping that its word read beside the
configuration and looks at the mapping's reach first (`opened` in
`table.rs` of the owner program), so a mapping of a single reach sends
the table no request, and no word opens the table without handing in its
mapping.

`retire` and `abandon` open the table and no other store. Neither word
reaches the file store of several owners, and a word that retires or
abandons a range's volume there is not part of this change.

This narrows two entries of [Decisions](../DECISIONS.md) and replaces
none, and the session keeps the words of two further entries, which
stand as they are.

- The entry of 2026-12-26 that opens "The device table accepts the kind
  `nvme` in every build, and no shipped build serves it" says that
  `soak::policy::admitted` refuses a mapping whose reach is not `Shared`
  "in the bound soak and in the lab owner's store client (`lab_client`)".
  The entry stands. The lab owner has no such client, and its store
  session keeps the entry's words: it refuses a mapping whose reach is
  not `Shared`, by the reach alone, also on a thread that selected a
  single-reach kind (MAPPING-BEFORE-STORE in
  `crates/kestrike/src/host/owner_store.rs`).
- The entry of 2026-12-26 that opens "`kestrike-soak` opens an instance's
  NVMe disk in every build, by a rule of the soak's own" says "The lab
  owner's store client (`lab_client`) refuses every reach but `Shared` in
  words of its own, since a lab owner fences by reservations." The entry
  stands. That client is gone, and the session refuses every reach but
  `Shared` in words of its own, for the entry's reason. The soak's own
  exceptions stay the soak's.
- The entry of 2026-12-29 that opens "A lab build of `kestrike-owner`
  answers `retire` and `abandon`" says "The words open the file store as
  `run` does, so the records and the client's log stand in the one state
  directory that the configuration names, and that directory's owner lock
  holds two such commands, or a command and an owner, apart". 2027-01-02:
  the entry keeps its words. Not kept for one owner, whose records stand
  in the table: "that directory's owner lock holds two such commands, or
  a command and an owner, apart". The words open the table, as the run of
  one owner does: the records stand in the table and the client's
  watermark log in the state directory, so a `retire` can commit a change
  that a second host reads without this host's lock. The lock holds two
  such commands, or a command and an owner, apart on one host alone. The
  words now read the host's instance, as
  `run` reads it, and hold the locked mappings to it ahead of the
  table's open, so a state directory copied from another host opens no
  session on the table; they hold the mappings to no boot, since they
  open no device; and a host whose instance or boot does not read ends
  the word with status 1.
- The entry of 2026-12-29 that opens "The key `clock` of an owner's
  configuration names the clock that a lab owner reads, `segment` or
  `fixture`" says of a change of that word over a kept volume "the wipe
  of the volume and the `reset` are the rule for it". 2027-01-02: the
  entry keeps its words, and a change of the clock always takes the wipe
  and the `reset`. Not kept for an owner over the table, as the whole of
  the rule: "the wipe of the volume and the `reset` are the rule for
  it". There the reset of the cycle is complete only on a table that no
  cycle used, with the seed behind the local `reset`: a
  `reset` removes no record of the table, so behind a wipe and a `reset`
  alone a shard that has served is refused at its next start. For several
  owners of one drive the two acts stand, since the `reset` empties their
  file store.
