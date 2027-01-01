# 2027-01-01. The zone's directory file has a format 4, which names two decisions by their digests: one to start a deploy wave and one to roll it back

A file of format 4 may hold two optional fields, `start_decision` and
`rollback_decision`. Each is the SHA-256 of a decision's bytes, as 64
lowercase hexadecimal digits. `Directory::deciding` of
`crates/kestrike/src/failover/zone_loop/directory.rs` gives both to the
checked directory, and `read` of
`crates/kestrike-reconciler/src/directory.rs` reads them. This build reads
formats 2 to 4.

**No deployment rule consumes either digest.** The deploy phase, its gate and
every other check of a wave stand as they were. A named digest starts and
permits no wave, and an absent one refuses none. The field is no check of a
wave until a change of the gate makes it one.

Reason for the directory file: the loop reads it again at each tick, its
`version` has to rise with each change, and `check` and the `admitted` line
print each change. So a digest that an edit drops is gone from the loop's
directory at the tick that admits the edit.

Reason for a digest, and for neither a key nor a signature:

- The file already holds the key that seals a restart request to each listed
  host. Who writes the file can send such a request with no gate at all, and a
  signature over a decision would not stop that.
- A key that authenticates a decision has to stand with the loop that checks
  it, so a reader of it could make a decision. It would need a rotation as
  well. A digest is public: its reader gains nothing, and nothing rotates.
- A signature needs a dependency that the cache crate does not have, and
  someone who keeps the private key.

Reason for two fields and not one: a start can be taken back while the way back
stays. With one digest for both, an edit that drops the start would drop the
rollback in the moment that needs it.

Reason for a new format and not two optional fields of format 3: an earlier
build refuses the file under either. Under a new format its line names the
format it expects, where an unknown field gives it a line and a column, and
`--version` says ahead of an edit or a rollback whether a build reads the file.
The line reads `family=directory reads=2-4`. This is the rule of the entry of
2026-12-26 in [Decisions](../DECISIONS.md) that opens "The reconciler's
directory file has a format 3", and its order holds here: every loop of the
zone runs a build that reads format 4 ahead of the first edit that writes it,
and a rollback first writes a format that the earlier build reads, without the
two fields, where the file does not stand in one already. The switch of
executables then waits for one reading under the edit's lock: the `format` of
the very file that the loop admitted lies in the range that the earlier
executable prints. Where the unit is stopped and no loop admits the file, the
earlier executable's own `verdict` loads it under that lock ahead of each start
that an operator makes ([Deployment](../agents/reconciler.md#deployment)).

What a caller sees:

- Either field under format 2 or 3 is refused by its name, with the format to
  raise to, and the status document names the check `Decision`. A text value of
  another form is refused by its field's name alone, under the check `Value`. A
  number, `null` or another value that is no text is refused by the shape of
  the JSON, under the check `Syntax`: the line gives the value's line and column
  and names no field. An error that names no field has no repair by taking a
  field out: step 3 of RB-control-plane keeps a stopped unit stopped and
  escalates. A unit that still runs keeps the restore of that runbook, under
  `--prior` with the copy of the content that its loop admitted. No refusal
  prints the value.
- The refusal of another format reads `format N, expected 2 to 4`. It read
  `expected 2 or 3`.
- `Directory::repeats` compares both digests, so an edit of one takes a higher
  `version`. `Directory::succeeds` asks nothing of them: a later version may
  name, drop or replace either.
- A change prints `named`, `dropped` or `replaced` behind the field's name, with
  the digests. The listing of a first file and of a candidate under
  `--uncompared` prints each named digest with the words `not compared`.

Limits:

- Who can write the file can name a digest that belongs to no decision. No
  program compares it with a file.
- The lines print the value as it stands, so a key that somebody writes into one
  of the fields by mistake reaches the journal.
- A repair under `--uncompared` holds the two fields to nothing, as it does
  `disks`. It does not read the digits of a decision that the failing file
  holds, so a text of the wrong form leaves that file's version, hosts and
  shards held. A file that no reader decodes, as one that repeats the field or
  holds a number there, gives none of them, and the approver's check alone holds
  the candidate to it. A digest that such a repair drops shows by its absence from the
  listing.
