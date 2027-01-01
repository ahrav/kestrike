# 2027-01-01. The manifest check refuses a role that declares `kill` over a case its table of kill parks names in no row

`check_role` of `crates/kestrike-tools/src/hardware_lane/manifest.rs`
refuses a role that declares `kill` where no row of the table
`KILL_PARKS` of that file names the role's one case. The refusal names
the profile, the role and the case and says what a row needs. It is the
last check of a role, behind the checks of the role's case, so a role
that an earlier check refuses keeps that check's sentence.

The invariant: at a kill point the lane kills only a case whose every
park behind a stop that is not shown writes the notice the lane reads.

Reason: at a role's kill point the lane reads the case's output for a
custody notice, a line that ends with the words of `NOTICE_END` of
`crates/kestrike-tools/src/hardware_run/supervise.rs`. It kills where
both streams gave their text and neither holds one, and withholds the
kill otherwise. A park through
`hold` or `hold_once` of
`crates/kestrike/src/storage/device/spdk/connect.rs` writes the notice.
A park through neither writes none, and at some of those the process
holds memory that a device may still write. The rule that a role
declares `kill` only over a case whose every such park goes through one
of the two stood in the doc of `NOTICE_END` and in the row of
`hardware_run/supervise.rs` under "Rules held twice" of
`docs/agents/tools.md`, and no check held it: the manifest check asked a
role with `kill` for a readiness line and one case, and the registry
check held the case to its class. A later role with `kill` over a case
that can reach a park with no notice would have passed every check and
been killed at its kill point with nothing contained.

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

Every wait for good of that case's process behind a stop that is not
shown is the park of its runner through `hold`. The lines are those of
the tree this decision was written on.

- `crates/kestrike/src/net/host_pair_tests.rs`, lines 448 to 490: the
  case builds its stage and starts through `served` (line 474) with the
  supervisor `Arc::new(Unexpected)` (line 473). Lines 507 to 540:
  `disable` and `stage_stop` return an error behind the patience and
  park nothing.
- `crates/kestrike/src/net/ena_hardware_tests.rs`: `served` (line 834)
  calls `served_under` (line 863), which calls `stopped_or_held` (line
  1052). Lines 1123 to 1129: where the stop of the stage's device or of
  the network function is not shown, the thread parks through `hold`,
  which line 145 imports from the park's module. Lines 283 to 289:
  `contain` of `Unexpected` panics. Lines 255 to 261: the runner's
  supervisor records the request and asks `Unexpected`. A port that asks
  the supervisor on the case's thread therefore unwinds into the runner,
  and a watchdog's worker that asks ends with the panic and parks
  nothing. Either way the start's end comes to the runner's reading of
  the stops, which parks through `hold` where a stop is not shown.
- `crates/kestrike/src/storage/device/spdk/connect.rs`, lines 850 to
  852 (`hold`), 910 to 937 (`parked`) and 947 to 972 (`noticed`, which
  writes the notice). The case attaches its driver through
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
table and reads the two files of the cache crate as source text, with
comments and literals blanked, in the form of the cases that hold rows
of "Rules held twice". The function of the case starts once, through
`served`, and builds one supervisor, `Unexpected`. `served` reaches
`stopped_or_held` through `served_under`. That runner parks on three
arms, each through `hold`, which its file imports from the park's
module, and calls no `park` and no `sleep`. `contain` of `Unexpected`
panics. The row's sentence names each of those items. The case fails
for a row it has no reading for, so a second row cannot land without a
reading of its own.

The case holds the runner, the supervisor and the park's name; a park
added in a function that the case's body or the runner calls passes it
and stays the editor's to find.

The cases of the tools crate's library run at each landing, so a change
of the cache crate's two files that breaks the reading fails there. A
later change of the runner's body meets the case: it reads the body
again and brings the row's sentence and the case to it.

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
the check before and is refused now, at every reader of a manifest, a
role's run, a sweep, the judge, the fault controller's entry, the hit
gate's check and the readiness check among them. The committed manifest
passes as before.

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
- A digest of each function the read stood on, recorded in the row. The
  one reader of the tree that takes an item's digest is the links
  check's, which enrolls a model under `tla/` or `quint/` alone and is
  private to its module, and a second reader beside it would be a second
  mechanism for one job. It would also make each edit of the runner,
  which many cases share, wait on a change of the tools crate.
- A row for tests alone, so that a fixture's kill role may run a fixture
  case. None is built: the two fixtures above need none.
