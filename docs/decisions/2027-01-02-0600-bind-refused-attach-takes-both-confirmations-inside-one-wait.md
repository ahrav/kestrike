# 2027-01-02. The bind runbook's release behind a refused attach takes both confirmations inside one wait, in the words the runbook had for them

Step 4 of `docs/runbooks/failover/RB-bind-volume.md` makes its one release
only where the owner's operator's confirmation of both facts is in hand by one
`{bind_wait}` behind the refusal's print. A confirmation that comes later
makes no release. The runbook's revision is 194.

This corrects the third condition of the entry of 2026-12-27 in
[Decisions](../DECISIONS.md) that opens "Step 4 of
`docs/runbooks/failover/RB-bind-volume.md` routes every refusal". The same
entry's later sentence "The confirmation, the account and the vouch are asked
at entry and come inside the step's one clock, which runs from the print of
the refusal with `{bind_wait}` as its unit;" holds for the account and the
vouch, and for the two confirmations the one `{bind_wait}` behind the
refusal's print stands in its place. Every other
condition of that entry stands as written, and so does the decision of
2027-01-01 on
[the hand-back and the vouch](2027-01-01-2229-bind-hand-back-holds-attachments-and-vouch-runs-from-bound.md).

## What comes back

Until the merge `1c68f6c15189001e7233c432fc75b741764fe214` of 2026-12-27 the
route of a refused attach stood in one item of step 3's Deviation, the item
that opens "Behind a bind that printed `bound`, an owner's attach that refuses
with `ExtendedReportUnsupported`". It made the release on three words, which
stand in step 4 again:

- **The time.** "where the two are not confirmed within `{bind_wait}`: run no
  release". Step 4 counts that wait from the refusal's print, as step 3's
  Deviation counts each confirmation it waits for.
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

Every other bound of step 4: the first read at entry, the second read of the
lines and the read of the processes at one `{bind_wait}` and not before, all
three complete by twice `{bind_wait}`, the account and the vouch by twice
`{bind_wait}`, and the release's own wait. The confirmation's added words
"with no owner process of the shard running on `{bind_host}`" stay. The
account keeps its sentence on each attach of an invocation, which names a
refusal ahead of any connect: the account is not one of the two facts.

The item on `SpdkAttachError::Geometry` in step 3's Deviation said that the
confirmation, the account and the vouch come "inside its clock's bound". It
names the bound that step 4's Timeout gives each of them.

## The attaches that have no release at step 4

Step 4's Action gains one sentence, where it names the vouch for the
directory. From step 3's read of the record through the release's return the
vouch allows no other write of the directory, "an entry of an owner or of a
soak run among them", and the refused attach lies behind that read. The
sentence names the one start that can have a release as the code stands, the
soak's device acceptance mode on a host with a guest IOMMU, and the four
that have none: a refused attach of an owner, of a process of several
owners, of a soak run and of a case of the hardware lane. It gives the
reason in one clause: each of those starts writes in the state directory
behind step 3's read or attaches outside the wrapper that holds custody. So
nobody waits for a vouch that cannot be given, and the escalation is the
road.

What each start writes in its state directory ahead of its attach:

| Start | Entry | Where the code makes it |
| --- | --- | --- |
| an owner that the unit `kestrike-owner@.service` started | a `start` line in the record `supervisor`, and an `end` line at the child's end | `Record::started` and `Record::ended` in `crates/kestrike/src/bind/supervise/record.rs`, called by the supervisor's shell |
| each `run` of the owner binary, for one owner or for several | `soak-store` with its first records at the first start, and a replaced `shard-<n>` at each later one | `first_records` and `lab_client` in `crates/kestrike-aws/src/bin/kestrike-owner/run/start.rs`, and `LabRangesStore::open` with `first_records` in `crates/kestrike-aws/src/bin/kestrike-owner/run/ranges.rs`, each ahead of the bring-up; `held_dir` and `LocalStore::read_settled` in `crates/kestrike/src/soak/store.rs` |
| each `kestrike-soak` run | the same entries of `soak-store` | `receipted_under` and `held_store` in `crates/kestrike/src/soak/bound.rs`, ahead of the attach; the run's bump of its session stands behind the attach |
| each of them on a host that runs with no IOMMU | the mark of the boot, `cell-unstopped` | `guarded` in `crates/kestrike/src/bind/mark_guard.rs` and `readied` in `crates/kestrike/src/host/several_start.rs` |

A read of a standing record replaces its file: a store value that has put no
slot of the record on the device writes a synced copy under the record's
name before it returns the record.

The soak's device acceptance mode opens no store and attaches through the
wrapper that holds custody (`attach_or_hold` in
`crates/kestrike/src/storage/device/spdk/connect.rs`), so on a host with a
guest IOMMU its start can leave the directory as step 3's read found it. On
a host with no IOMMU it lays the mark of the boot and lifts it, and has no
release either. A case of the hardware lane attaches outside the wrapper,
which step 4 already held as a veto. The owner binary's stage attaches
outside it as well, by the withheld attach
(`crates/kestrike/src/storage/device/spdk/withheld.rs`), so an owner's
refused attach has no release for two reasons, its entries and its path.

Weighed and not taken: an exception from the vouch for an entry that an owner
or a soak run makes behind step 3's read, and a vouch that starts at a later
read. Each would allow a release that the words forbid. The interval and its
one exception stand as the decision of 2027-01-01 left them.

Limits:

- The bound of time is a word of the runbook. No program's clock holds an
  operator to it.
- The table is a read of the source. No run on a device stands behind it,
  and the runbook's section "What has been run" records 0 runs of step 4.
- The sentence gives both reasons in one clause and does not say which of
  them holds for which start. The table above and the callers of
  `attach_or_hold` do.
- The word rows of
  `crates/kestrike-tools/tests/readiness_words/tables/volume-requirement.json`
  hold step 4's Action, Expected invariant, Timeout and Deviation whole. They
  hold the runbook's words and nothing of what an operator does with them.
