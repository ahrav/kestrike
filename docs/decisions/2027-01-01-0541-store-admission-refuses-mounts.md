# 2027-01-01. The cell's store admission refuses a mounted record, a mounted marker and every entry at a marker's staging name, and a draw refuses a mounted retirement marker

This file replaces one clause of the entry of 2026-12-20 in
[Decisions](../DECISIONS.md) that opens "The cell's `check` takes its caller's
publisher of the check report", in that entry's part on the zeroing. Where this
file and that entry differ, this file holds. Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`, and each function
named here stands in `cell/owner.rs`.

**The clause it replaces.** The entry said of the cleanup's admissions,
`removal_admitted`, that "an entry that passes them and cannot be unlinked or
renamed, a regular file that is a mount point among them, fails the cleanup
behind the owner file's retirement and the device's writes, which it does not
undo". The admissions now refuse such a file, so that sentence would be false.
The change that adds this file words the entry's sentence anew for what the
admissions refuse.

**What is refused, and in which words.**

- A record of a store that is a mount point, as the opened entry shows it:
  `soak-store's record <name> is a mount point` (`listed`). A record whose
  mount state does not read is refused as `soak-store` with the error's kind,
  and a listed record that is absent at its open as `soak-store NotFound`.
- The retirement marker where it is a mount point:
  `the retirement marker is a mount point` (`store_admitted`).
- The keep marker where it is a mount point: a refusal of the kept store that
  ends `the keep marker is a mount point` (`kept_admitted`).
- Every entry at a marker's staging name, a regular file among them, also an
  empty one: `soak-store.retiring.tmp, the retirement marker's staging name, holds an entry`,
  and the same form for `soak-store.keeping.tmp` and the keep marker
  (`staging_admitted`). The admission's own words open with the file's name.
  Where the kept store's admission refuses, the kept store's refusal,
  `the kept soak-store is refused, and it and the soak-store stand as they were`,
  stands ahead of them (`kept_admitted`).
- A draw's read of the retirement marker refuses a marker that is a mount
  point, in the store admission's words and ahead of the marker's line
  (`condemned_at_draw_by`). The draw changes no entry and makes no store.

A zeroing, a store's removal, the retry of a marked store, a keep and a
recovery run the store admission, and so refuse a mounted record, a mounted
retirement marker and every entry at that marker's staging name. A keep, the
kept store's removal and a recovery read the keep marker and its staging name
as well. Each refuses where its admission runs: a recovery beside neither a
kept entry nor a keep marker, and a keep beside no live entry, end ahead of
the admission and change nothing. A zeroing runs its admissions ahead of its
first gate reading, so it refuses with no gate reading, no record step and no
driver.

**The file a killed writer leaves.** A marker's writer links the file it wrote
at the staging name and then renames it over the marker. A writer that is
killed between the two leaves the marker's whole file at the staging name.
Every later command whose admission runs and reads that name refuses the file
and changes no entry, and no command that runs this admission removes it. The
gated step `wipe` removes it with every other entry of the state directory
but its three lock files, and is the remedy inside a gated cycle. Where a
state directory must not be wiped, the hand that runs the cell's commands
removes that one file once no command of the cell holds the owner lock.
`gated/guide.md` names the two files beside the owner's custody records.

Reason: the admission read a record's type, owner and mode, and no mount. A
regular file bound over a record or a marker passed it, and the zeroing then
failed at its cleanup, at the unlink or the rename of the mount point, behind
the owner file's retirement and the device's writes. A file bound over the
retirement marker also covers the line that a removal published, so a draw
that read the bound file's line could open a store whose removal was
published. The record writer refuses a publish of a marker over an entry at
its staging name, so a file with bytes there failed the same cleanup. The
writer removes an empty file there where it judges the file the empty stage of
a cut publish, by the file's type, user, links, length and lock. The admission
holds no copy of that judgment, and no flow of the cell leaves an empty file
there: the writer links a file that it has written and synced, and neither
marker is published empty. So the admission refuses the empty file as well,
and a hand looks at it.

**What this does not give.**

- The mount reader reads the entry that the admission opened. A mount made
  through another mount of the state directory's file system does not show
  there, and the entry's unlink still fails.
- An entry that changes behind its admission, or a step that the file system
  fails, still fails the cleanup behind the writes, which it does not undo.
- A reader of a marker's line that runs behind the store admission of the same
  call takes no second mount reading: `other_unmarked`, `resumed`,
  `recover_store_by` and the test build's `keep_store_with`. `retire_marked`
  reads the line first and acts only behind the store admission. The test
  build's `condemned` reads the line for a case's assertion, and no act follows
  it.
- The admission holds no judgment of a marker's abandoned stage, so a killed
  writer's whole file stops each command above whose admission runs and reads
  that name, until the gated step `wipe` or a hand removes the file.
