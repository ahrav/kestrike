# 2027-01-01. The manifest check refuses a role that declares `kill` over a case its table of kill parks names in no row

`check_role` of `crates/kestrike-tools/src/hardware_lane/manifest.rs`
refuses a role that declares `kill` where no row of the table
`KILL_PARKS` of that file names the role's one case. The refusal names
the profile, the role and the case and says what a row needs. It is the
last check of a role, behind the checks of the role's case, so a role
that an earlier check refuses keeps that check's sentence.

The invariant: a role that declares `kill` passes the manifest check
only where its one case has the exact name of a row of `KILL_PARKS`, and
a row stands on a person's read of that case's source, of what its
process parks through behind a stop that is not shown. Admission proves
no notice that reached the case's output and nothing of the memory a
device may write.

Reason: at a role's kill point the lane reads the case's output once for
a custody notice, a line that ends with the words of `NOTICE_END` of
`crates/kestrike-tools/src/hardware_run/supervise.rs`. Where both
streams gave their text and neither holds one, the role passes that
read, and the lane withholds the kill otherwise. A role that passes the
read is not yet killed: `Lane::kill` of
`crates/kestrike-tools/src/hardware_run/kill.rs` sends SIGKILL only
behind the kill marker's write, with no lane signal recorded and to a
group with a live member. A park through `hold` or `hold_once` of
`crates/kestrike/src/storage/device/spdk/connect.rs` attempts the notice
on standard error and parks whatever becomes of the attempt: a thread
that could not block the write signals opens no stream, and a write that
the stream refused is dropped. A park through neither writes no such
line, and at some of those the process holds memory that a device may
still write. The rule that a role declares `kill` only over a case whose
every park behind a stop that is not shown goes through one of the two
stood in the doc of `NOTICE_END` and in the row of
`hardware_run/supervise.rs` under "Rules held twice" of
`docs/agents/tools.md`, and no check held it: the manifest check asked a
role with `kill` for a readiness line and one case, and the registry
check held the case to its class. A later role with `kill` over a case
that can reach a park with no notice would have passed every check, and
the lane's read at its kill point would have found no notice to withhold
the kill for.

## The table's form

`KILL_PARKS` is a constant of the manifest check's file, an array of
pairs of texts, the form the tools crate gives its other tables of
names. A row holds the case's full name and one sentence, from a read of
the case's source, of what the case's process parks through behind a
stop that is not shown. The check compares a case's name with the rows'
names and reads no sentence.

The table lives in the tools crate and the manifest holds no new member:
`scripts/hardware-profiles.json` stands on a frozen list and is an input
of a measurement, and it does not change.

The table holds one row, the case of the committed manifest's one role
with `kill`: `owner-a` of the profile `host-pair-two-owners-sigkill`
runs `net::host_pair_tests::the_owner_serves_the_volume`. No committed
role changes what it does.

## The read behind the row

Behind a start that ended, where the runner read the stop of the stage's
device or of the network function as not shown, the case's process
parks in its runner through `hold`. The read is of the sources of the
checkout that holds the manifest and the table, and the lines are those
of the tree this decision was written on. The hosted lane uses one
checkout for both, the manifest's check and the build of the case. A
`run` by hand builds the package `kestrike` that Cargo resolves from the
working directory; where that is another root than the manifest's, the
read says nothing of the case that runs.

- `crates/kestrike/src/net/host_pair_tests.rs`, lines 448 to 490: the
  case builds its stage and starts through `served` (line 474) with the
  supervisor `Arc::new(Unexpected)` (line 473). Lines 507 to 540:
  `disable` polls the controller's quiesce and returns an error once a
  quiesce that answers pending has outlasted the patience, `stage_stop`
  returns that error, and neither parks. The patience bounds the polls
  and not one call of the quiesce: an answer of stopped that comes late
  is a success, and a call that does not return reaches neither the
  patience nor the runner's `hold`.
- `crates/kestrike/src/net/ena_hardware_tests.rs`: `served` (line 834)
  calls `served_under` (line 863), which calls `stopped_or_held` (line
  1052). Lines 1123 to 1129: where the stop of the stage's device or of
  the network function is not shown, the thread parks through `hold`,
  which line 145 imports from the park's module. Lines 283 to 289:
  `contain` of `Unexpected` panics. Lines 255 to 261: the runner's
  supervisor records the request and asks `Unexpected`. A port that asks
  the supervisor on the case's thread therefore unwinds into the runner,
  and a watchdog's worker that asks ends with the panic and parks
  nothing. Either way a start that ends comes to the runner's reading of
  the stops, and where that reading returns with a stop not shown the
  thread parks through `hold`.
- `crates/kestrike/src/storage/device/spdk/connect.rs`, lines 850 to
  852 (`hold`), 910 to 937 (`parked`) and 947 to 972 (`noticed`, which
  attempts the notice on the stream `parked` opens for it and drops a
  write the stream refuses). The case attaches its driver through
  `SpdkDisk::attach_without_authority`
  (`crates/kestrike/src/storage/device/spdk/disk.rs`, line 859) with no
  deadline, and the driver's drop (line 488) parks nothing.
- The case builds no supervisor of the containment channel, whose lost
  channel parks its caller with no line
  (`crates/kestrike/src/native/containment.rs`, line 196), and starts no
  hosted client.

## What holds the row

`the_row_of_a_kill_role_s_case_stands_on_a_reading_of_the_case_s_source`
of `crates/kestrike-tools/src/hardware_lane/manifest_tests.rs` walks the
table and reads two files of the cache crate as source text, with
comments and literals blanked, in the form of the cases that hold rows
of "Rules held twice". It reads them in the checkout the tools crate is
built from. It counts text. The function of the case holds `served(`
once and one line with `Arc::new(`, which builds `Unexpected`. `served`
holds `served_under(` once, and `served_under` holds `stopped_or_held(`
once. That runner holds `hold(` three times, each behind the arrow of an
arm, and no `park(` and no `sleep(`, and its file imports `hold` from
the park's module in one line. The `impl` of `Supervisor` for
`Unexpected` holds `panic!(` once. Of the row's sentence the case asks
five names between backquotes: `stopped_or_held`, the runner's file,
`hold`, `served` and `Unexpected`. The case fails for a row it has no
reading for, so a second row fails it until the case reads that row's
source.

The case holds those counts and lines and nothing below them: a park
under another name, or one added in a function that the case's body or
the runner calls, passes it and stays the editor's to find.

The case runs with the tools library's cases, in the full gate and in
the short one. A batch that is published first and changes the runner
under `crates/kestrike/src/net/` alone meets the case behind its
publication, in the full gate on the published tip: the quick check
ahead of it runs the tests of the tools crate's changed modules, and
such a batch changes none. A later change of the runner's body that
breaks a count fails the case, and whoever makes it reads the body again
and brings the row's sentence and the case to it.

## The two kinds this decision leaves

The table holds one kind of park, the one a committed role needs. Two
more kinds have no row and no condition:

- a wait that asks for the kill and must write no notice, which is safe
  only where an IOMMU bounds the device;
- a device holder outside the case's process group, whose lines the lane
  does not read.

No role with `kill` of the committed manifest has a case of either
kind. A case of either is refused as every case with no row is, which is
the safe side. The change that moves a profile with such a case adds its
kind of park to the check with the condition that makes the kill safe.
The profiles whose kill runs inside the case, outside the lane's kill
custody, are not moved and not changed.

## What a caller sees

A manifest that gives `kill` to a role over a case with no row passed
the check before and is refused now by each reader that holds the
manifest to `check_manifest`: the lane's `run`, `sweep`, `judge` and
`platform`, the fault controller's entry, `read_document` of the hit
gate and the readiness check's adapter. The selector's check reads the
manifest for the ids of its cases and its packages' cases, reads no
`kill` and refuses nothing for one. The committed manifest passes as
before.

Two fixtures of the tools crate meet the refusal. The base of
`crates/kestrike-tools/src/hardware_lane/copies.json` gave `kill` to a
role over a case named `k`; it now names the table's case, and each copy
keeps its recorded outcome. The recorded manifest of
`crates/kestrike-tools/src/hardware_lane/profile_recorded.json` gives
`kill` to a role over `t::killed`, which its recorded rows name, so it
stays as recorded: the case of `profile_tests.rs` that ran the check
over it holds that the check refuses it for that case alone and passes
its copy under the table's case.

Not shown: a row's sentence is a person's read of the case's source,
held as the section above states. Nothing was run on a device for this
decision, and no kill point was reached on a host.

Rejected:

- A member of the manifest that states how a case parks. The manifest is
  frozen and is an input of a measurement.
- A digest of each function the read stood on, recorded in the row. It
  would make each edit of the runner, which other cases share, wait on a
  change of the tools crate.
- A row for tests alone, so that a fixture's kill role may run a fixture
  case. None is built: the two fixtures above need none.
