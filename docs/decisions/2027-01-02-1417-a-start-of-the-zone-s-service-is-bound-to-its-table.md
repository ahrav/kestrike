# 2027-01-02. A start of the zone's service can be bound to its table, its account, its region and its directory version

The configuration file of `kestrike-reconciler` takes one optional member,
`bound`, and a start whose file states it ends at exit 2 where it reads
another table or an older directory file than the member states. This file
replaces no entry.

**The member.** An object of five parts, each required: `table_id`,
`table_account`, `table_region`, `directory_version` and
`directory_sha256`. The names stand in no other object of the file.
`docs/agents/reconciler.md`, under "The member `bound`", states each
part's form, where a start holds it, each line of an end, and where a
person reads each value.

**What a start holds, and where.**

- The three table parts, to the reply of the `DescribeTable` that opens the
  table: its `TableId`, and the account and the region of its `TableArn`.
  The hold stands in `run::serve`, directly behind that call and ahead of
  the store client's open over the watermark. A start sends no further
  call for it.
- The two directory parts, to the directory file: at the load, for every
  word that loads a service, and in the loop of `run` at each read until
  the run has admitted a directory. A file below the stated version ends
  the start, a file of the stated version ends it under another digest,
  and a file above it passes.

**Reason.** A start is given a zone, a region, a table's name and a
directory file, and each value can be well formed and of another zone.
The start printed the `TableId` it read and compared it with nothing, and
took its first directory as it stood. So a table of the same name in
another account, a table made again or restored under its name, a table of
another region and an older directory file each passed, and a service that
plans printed a plan by them. A service that carries plans out would act
by them.

**What was decided beside it.**

- The order of a start ahead of the table's open stays as it was: the
  state directory's lock, the hold of the input files outside it, the
  sweep of the watermark's staging entry and the look at the watermark all
  stand ahead of `DescribeTable`. So the landed rule that a refused state
  directory ends a run before any store request stays whole, and the sweep,
  which goes by the state directory alone, stands ahead of the three table
  parts. The other order, the table's open ahead of the sweep, would have
  taken that rule back for two of its refusals.
- The end is exit 2, the status of a wrong configuration, which the
  shipped unit does not start again. The unit file does not change.
- The line on the account says that the two accounts differ and prints
  neither number.
- A file with no member starts as before and prints one line that it is
  bound to no table and no directory version. A start that held the member
  prints one line with the `TableId`, the region and the stated version in
  that line's place: a person who has to show that a start was bound reads
  it there, since the absence of the other line shows nothing.
- `Table::open` of `crates/kestrike-aws` reads the reply's `TableArn` and
  refuses no reply for it. The holder that needs the account and the
  region refuses a reply that named none.

**What stays open.** A person writes the five values, so the member shows
that a start read what the file states and nothing more. An older
directory file at or above the stated version passes, and so does a
higher version that does not follow from the stated one: the member holds
one version's digest and no listing, so the succession rule has nothing
to compare. The member states no zone name and no state directory, and it
does not show that no second loop runs over the same table. An owner's
start names no table, region or account; the member binds the zone's
service alone.

**Older builds.** A build from before the member refuses a file that
states it, as an unknown field, at exit 2. A host that goes back to such
a build takes the file without the member.
