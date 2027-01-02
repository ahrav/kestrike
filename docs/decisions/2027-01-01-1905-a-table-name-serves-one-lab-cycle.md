# 2027-01-01. A table's name serves one lab cycle of the owner whose store is the table, and the seed says no to a table that a cycle used

A lab owner of one volume keeps its records in the table that its
configuration names. A table's name serves one lab cycle of that cell.
The next cycle takes a name that no cycle used, in the `table` line of
the configuration of both hosts. No text prescribes the emptying of a
table's records, and none prescribes a wait in its place. The lab cycle
of the table's owner is: every process of the cell seen stopped, the
volume wiped and detached and attached anew, a table's name in the
configuration that no cycle used, `reset --config FILE fresh` on the
one host that is to own the shard and `reset --config FILE` on the
other.

Nothing in the program shows a table's name as new: it is the act of
whoever starts the cycle. A table that holds no record of the volume
reads to a seed the same whether a cycle used its name or none did.

What the program holds is the seed's own first state (`seeded` of
`crates/kestrike/src/host/owner_store.rs`). A seed whose create finds
the shard's record above its first version or above `E = 0` ends with a
no (USED-TABLE): it names the version and the `E` it read, says that a
new cycle takes a table that no cycle used, and says which writes the
seed made. The repeat of a seed over its own first state, the first
version at `E = 0`, returns the ordinary line as before.

Under a shard's record at its first version and `E = 0` the seed also
holds two kinds of item beside it to that first state (FIRST-STATE): the
volume's record holds no enrollment of the seed's host, and each
coverage page that the shard's record declares stands. The seed reads
every declared page at every seed, makes no page in an absent one's
place and repairs nothing: it says no.

The shard's record itself is held to the one a seed creates. The create
answers with a record that stands where the fields it states match the
seed's, and reads no other field. So a record at its first version and
`E = 0` that holds a spare, a checkpoint, a cut, an ancestry, a standby,
a label or a binding is the mark of a cycle that used the table: the
seed says no, names each such field and writes nothing further.

Reason: an exact-version write is held to the version alone (the
condition `ver = :expect` that `put` of
`crates/kestrike-aws/src/dynamo.rs` writes), and no record
names its cycle. Over records made anew in a table that a cycle used, a
write of that cycle that had no answer commits once the new record
reaches the version it expects; the case
`a_write_of_a_former_cycle_commits_on_records_made_anew_at_the_version_it_expects`
of `crates/kestrike/src/host/owner_store_tests.rs` holds that. The row
STORE-CONTRACT of `docs/storage-assumptions.md` asks that the item of a
shard's record and of each of its coverage pages is never deleted and
never made again while the shard is in service, so that one version of
one item names one state. Keys of each cycle's own were not taken: they
would change keys, conditions and lines of the store's client that
production builds share.

This narrows two entries of this directory. The entry of 2026-12-31 that
opens "`reset --config FILE fresh` seeds a fresh volume's records in the
table" said that the table's records of a volume are the cell's to
empty; the entry of 2026-12-31 that opens "An owner alone on its drive
keeps its records in the table that two hosts read" named the emptying
of the table's records as part of one owner's cycle. Both now name the
table's new name.
