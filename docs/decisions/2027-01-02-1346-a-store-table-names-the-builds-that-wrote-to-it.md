# 2027-01-02. A program that may write to the store table leaves an entry of its own build there first, and the list of those entries says of itself where it begins

A store table names the builds that wrote to it by items of its own. An
entry is the item `build#<zone>#<kind>#<digest>`: the zone's number, the kind
of the program and the SHA-256 of its executable. Its value is text:
`build-entry=1`, the kind, the zone, the source revision the build recorded
or `unrecorded`, and the format set the build declares, as `format-set`
prints it (`crates/kestrike/src/failover/rollout/builds.rs`). An entry is
created where the table holds none under its key and is never written over.
It holds no time, no host name and no path.

One function puts an entry (`stand` of
`crates/kestrike-reconciler/src/builds.rs`): one create conditioned on the
key's absence and, where that put committed or met its condition, one
strongly consistent read of the key. It returns only where that read gave the
bytes it was to put. Every other end of the put, a put with no answer among
them, ends the caller with a line that names the entry, and the caller has
written nothing else. A program that writes to the table calls it between the
table's opening and its first other write.

On this tree the zone's reconciler service writes nothing to the table, so
its `run` puts no entry and its role keeps `dynamodb:DescribeTable` and
`dynamodb:GetItem` alone. `run` reads its own entry once at its opening and
says in one line whether it stands, is absent, holds other bytes or was not
read, and goes on in each case. The word `kestrike-reconciler builds-enter`
puts the entry of the executable it is started from.

The list says nothing of the builds from before it. The item `build#origin`
says that its table held no record of a shard, a volume or a standby when it
was made, and names the TableId of the table it was made in.
`kestrike-reconciler builds-origin` makes it, once: it reads every page of
the table's keys first and makes nothing where a page is not read or holds a
key that is no `build#` key. `kestrike-reconciler builds-capture` prints a
capture of the table's entries, and `kestrike-record builds` reads a capture
with no store client and prints the list with a verdict. The verdict reads
`whole` only where the capture is one reading of the table from its first
page to its last, every entry decodes, and the origin stands and names the
capture's TableId; without the origin, or with another table's, it reads
`not whole from the start`. `whole` says that the table was read whole, and
never that every writer is named; the verdict's own line says so.

The store client gains one call for this, `kestrike_aws::Table::keys`, one
page of a strongly consistent `Scan` that projects the key alone. It is no
call of `Exchange`, so the store client of the kernel crate and the zone's
loop cannot send it, and no key of an entry stands in `store::Key`.

Reason: two runbooks stop where the list of the builds whose reconciler ran
against the store cannot be read, and no code wrote that list. A list that a
person keeps misses what the person forgets; the program that writes to the
table cannot forget itself. The entry is put by a word and not by `run`
because a `run` that wrote would make untrue the guide's sentences that the
service writes no store record and sends five actions, and would widen the
service's role.

Limits, each of which the list does not show:

- a program that writes to the table and calls no `stand`: the owner's
  program, the binder, a test build, a program from outside this repository,
  a reconciler build from before this decision, and a start for which nobody
  ran `builds-enter`;
- an entry that was removed, and an origin that was put past
  `builds-origin`: the table keeps no mark of either;
- an item that another program puts between the last page `builds-origin`
  read and its create;
- a build whose entry was put behind a capture's last page or while its
  pages were read;
- a start through another program that loads the executable, whose entry
  states that program's digest.

The runbooks [RB-wave](../runbooks/failover/RB-wave.md) and
[RB-rollback](../runbooks/failover/RB-rollback.md) stay as they are: their
step 1 keeps its mark on the record that holds the two lists, and this
decision lifts no mark.
