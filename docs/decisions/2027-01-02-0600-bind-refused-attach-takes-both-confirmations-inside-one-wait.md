# 2027-01-02. The bind runbook's release behind a refused attach takes both confirmations inside one wait, in the words the runbook had for them

Step 4 of `docs/runbooks/failover/RB-bind-volume.md` makes its one release
only where the owner's operator's confirmation of both facts is in hand by one
`{bind_wait}` behind the refusal's print. A confirmation that comes later
makes no release. The runbook's revision is 193.

This corrects the third condition of the entry of 2026-12-27 in
[Decisions](../DECISIONS.md) that opens "Step 4 of
`docs/runbooks/failover/RB-bind-volume.md` routes every refusal". The same
entry's later sentence reads "The confirmation, the account and the vouch are
asked at entry and come inside the step's one clock, which runs from the print
of the refusal with `{bind_wait}` as its unit;". Its first half stands whole,
for all three: the confirmation, the account and the vouch are asked at entry.
Of its second half one thing is replaced: the two confirmations come by one
`{bind_wait}` behind the refusal's print, and the account and the vouch come
inside the step's one clock, as the entry says. Every other condition of that
entry stands as written.

## What comes back

Until the merge `1c68f6c15189001e7233c432fc75b741764fe214` of 2026-12-27 the
route of a refused attach stood in one item of step 3's Deviation, the item
that opens "Behind a bind that printed `bound`, an owner's attach that refuses
with `ExtendedReportUnsupported`". It made the release on three words, which
stand in step 4 again:

- **The time.** "where the two are not confirmed within `{bind_wait}`: run no
  release". Step 4 counts that wait from the refusal's print, as step 3's
  Deviation counts each confirmation it waits for, and on the clock of the
  operator who binds: the time held to the wait is the time at which the
  confirmation came to that operator, which step 4's Evidence keeps, and not
  the time at which the owner's operator gave it.
- **The first fact.** "that the refused attach returned through a path that
  detached the controller, as that wrapper's return of the refusal to its
  caller shows".
- **The second fact.** "that the owner's process then ended normally, by its
  own exit".

## What the merge had changed

The merge made the route a step of its own, step 4, and added conditions to
the release: a second read of the owner's lines, a read of the owner's
processes, the owner's operator's account of the binding, step 3's verified
result and the vouch for the directory. Each of them is stricter than the
item was, and each stays. Three changes were weaker than the item:

- The confirmation took the bound of the step's clock, twice `{bind_wait}`
  behind the refusal's print, beside the account and the vouch. A
  confirmation that came between one wait and two made a release that the
  item forbade.
- The first fact read "by a path that detached the controller or ahead of any
  connect". A confirmation of a refusal ahead of any connect made a release
  that the item forbade.
- The second fact read "ended by its own exit", without "normally".

Reason: a runbook is what an operator does, and a later text that allows a
state that the earlier one forbade loosens the procedure with no decision
behind it. The entry of 2026-12-27 states no reason for a longer wait or for
a refusal ahead of any connect.

No release that the runbook orders is lost with "or ahead of any connect".
The attach raises `ExtendedReportUnsupported` behind its connect, where it
reads the controller's attributes (`SpdkDisk::configure` in
`crates/kestrike/src/storage/device/spdk/disk.rs`). The item on
`SpdkAttachError::Geometry` sends a release to step 4 only where the attach
read another size from the namespace than the bind recorded, which is behind
a connect too, and makes none where the record's own geometry refused ahead
of the connect.

## What stays

Every other bound of step 4: the requests for the confirmation, the account
and the vouch at entry, the first read at entry, the second read of the lines
and the read of the processes at one `{bind_wait}` and not before, all three
reads complete by twice `{bind_wait}`, the account and the vouch by twice
`{bind_wait}`, and the release's own wait. The confirmation's added words
"with no owner process of the shard running on `{bind_host}`" stay. The
account keeps its sentence on each attach of an invocation, which names a
refusal ahead of any connect: the account is not one of the two facts.

The item on `SpdkAttachError::Geometry` in step 3's Deviation said that the
confirmation, the account and the vouch come "inside its clock's bound". It
names the bound that step 4's Timeout gives each of them.

Limits:

- The bound of time is a word of the runbook. No program's clock holds an
  operator to it, and no run on a host stands behind it: the runbook's
  section "What has been run" records no run of step 4.
- The word rows of
  `crates/kestrike-tools/tests/readiness_words/tables/volume-requirement.json`
  hold step 4's Action, Expected invariant, Timeout, Deviation and Evidence
  whole, the item on `SpdkAttachError::Geometry` whole, and of this file the
  title, the paragraphs above "What comes back" and that section. They hold
  the words in those places and nothing of what an operator does with them,
  and a later passage of this file or of the runbook that said otherwise in
  another place is held by no row.
