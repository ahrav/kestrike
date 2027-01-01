# 2026-12-31. A refusal of the reconciler's configuration prints no number of the file: another format reads `a format other than 2`, and the two window refusals state their relation without its values

Three lines of `kestrike-reconciler` change, and each new line holds no
number that the configuration file gave or that was summed from it
(NO-FILE-VALUE in `crates/kestrike-reconciler/src/config.rs`):

- A file of another format than 1 and 2 read
  `configuration file: format N, expected 2`, with the file's own number.
  It reads `configuration file: a format other than 2`. A file of format 1
  keeps its sentence byte for byte,
  `` configuration file: format 1, expected 2, which states no `replacement` ``:
  the way back of an upgrade goes by it.
- A window that reaches its settle time read
  `WindowSettle { window: N, detach_settle_us: N }` and repeated both
  numbers in its requirement. It reads
  ``zone configuration refused: WindowSettle: `owner.window` times 1226000 must be below `detach_settle_us` times 774000: raise `detach_settle_us`, or lower each owner's window and `owner.window` with it``.
  The two factors are the build's clock-rate bound and no value of the
  file.
- A window too short read
  ``Bounds(WindowTooShort { window: N, needed_above: N }): `owner` refused: WindowTooShort { window: N, needed_above: N }``.
  It reads
  `` zone configuration refused: Bounds(WindowTooShort): `owner.window` must be above the larger of `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` plus `owner.clock_error` ``,
  the relation that `Bounds::new` of
  `crates/kestrike/src/failover/bounds.rs` checks. The line ends there and
  names no field to change: the bound is summed from three other fields of
  `owner`, the check reads the configuration file's copy of the four and
  no owner's file, and it cannot tell which value is the wrong one.

The name of the check is written by `kind` of the reconciler's
`config.rs`, which names every variant of `ConfigRefusal`, so a new
variant does not compile until it is placed. The requirement stays where
it stood, in the `Display` of `ConfigRefusal`
(`crates/kestrike/src/failover/zone_loop/config.rs`), and the two window
arms there print no value. The typed refusal is unchanged: `WindowSettle`
and `BoundsError::WindowTooShort` keep their fields, so a caller that
reads the refusal's fields, or prints it with `{:?}`, still has the
values. `ZoneConfig::validate`, its order of checks, every exit status
and every other line stay byte for byte.

The reconciler is the one reader of that `Display`.
`git grep -l ConfigRefusal -- '*.rs'` lists 4 files: the type's module and
its cases, and `config.rs` of the reconciler with its cases.
`ZoneConfig::validate` alone returns the type, and outside the cases its
callers are the reconciler's loader and a fixture of `kestrike-aws` that
unwraps the result.

Reason: the service's start and the commands `check`, `install`, `init`,
`run`, `verdict`, `sealed` and `report` print a refused configuration's
line on standard error, and under the unit that line goes to the
journal. The entry of 2026-12-24 in
[Decisions](../DECISIONS.md) that opens "The reconciler's loaders print
no value of an input file" took the parser's quoted values out of that
line. A number stayed in three places: the `format` of a file that may
be no configuration at all, and the window with its bound or its settle
time. A path that names the wrong file made the first print a number of
that file.

This adds to that entry and keeps its rule on an unknown field, whose
printable name stays in the line since a repair goes by it. It keeps the
entry of 2026-12-26 that opens "A refused zone value is printed with its
name first and its requirement behind it": the name is now the names of
the variants alone. It keeps the refusal of a file of format 1, which the
entry of 2026-12-26 that opens "A lost volume's replacement takes the
layout the directory states for its shard" brought with format 2.

Limits. The rule covers the parse, the format and the zone values, and
nothing else of a line. A line still takes from the file an unknown
field's printable name, the `state` path in the line of an input that
stands in the state directory, the paths of the directory file and of
the status key file, and both zone numbers in the line on a directory
file of another zone. The line on a directory file of another format
prints that file's own format number, as `format N, expected 2 or 3`
(`DirectoryError::Format` in
`crates/kestrike-reconciler/src/directory.rs`), and the line on a status
document of another format prints that document's, as `is of format N`
(the `Format` arm of `Unbased::cause` in
`crates/kestrike-reconciler/src/base.rs`, which that error's `Display`
writes); both are lines on another file than the configuration file, and
this change leaves them as they are.
So the opening words of a line do not show that
the rest of it holds nothing of the file. A line that an earlier build
wrote into a journal holds the numbers as before. One of those lines,
an earlier build's `format N, expected M` with the file's own number N,
stood in a list of
[step 3 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service):
the fixed texts that go as they stand. That list no longer names the
line, because it holds a number of the file, and the step names it as a
line that holds the file's number. The step states no capture rule for
such a line.
