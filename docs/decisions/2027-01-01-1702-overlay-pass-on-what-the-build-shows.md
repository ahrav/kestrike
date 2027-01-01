# 2027-01-01. `start-form-overlays` reads a pass as compiled only on what the build shows

A pass of a row of `bash scripts/tool.sh start-form-overlays` reads as
compiled where its build ends well, names no error and shows four things.
Three stand in the messages Cargo printed, and the fourth in the record,
the dependency file the compiler writes beside a unit's `.rmeta` file
under the same name without `lib`, ending `.d`:

- the closing line of a build that succeeded, `"reason":"build-finished"`
  with `"success":true`;
- one artifact line of the row's own unit: `"reason":"compiler-artifact"`,
  with `target.src_path` the library root of the row's package inside the
  start tree and `profile.test` true;
- on that line, the debug assertions the pass asked for, as
  `profile.debug_assertions`;
- in the record beside the `.rmeta` file that line names, the exchanged
  file at its path inside the start tree, and each other laid source file
  of the row but those the row states as read by no build of its start
  form, of which the record may name none.

A build that ends well and lacks one of the four gives the row
`no verdict`, in words that name what is missing, at the tool's exit 3.
The tool gains no status and no exit. The line of a row that compiles
gains two counts behind its start commit: how many of the row's laid
source files the build read, and how many the row states as unread. An error in a laid file, an error
outside the laid files, a build at its limit, messages that do not read
and a stop of the build that is not confirmed give the lines and exits
they gave, ahead of the four. `shown` of
`crates/kestrike-tools/src/tools/start_form_overlays/check.rs` holds the
rule, over `unit` and `sources` of `messages.rs` beside it. A row of the
table holds the library root of its package, `crates/kestrike/src/lib.rs`
for both rows: the tool compares that path and not the package's name,
which stands on an artifact line inside an id whose form is Cargo's. The
record is read by `ruled` of `crates/kestrike-tools/src/orderings/built.rs`,
the reader the orderings check has for such a file.

This changes one sentence of the entry of 2026-12-29 in
[Decisions](../DECISIONS.md) that opens "One check compiles every overlay
of the tree over its start commit". That entry says of a configured
`build.target` that "where it names another platform than the host's own,
or no platform, the row gets no verdict ahead of its build, since such a
build compiles neither overlay and would pass". The refusal stands where
it stood, ahead of the build, and names its cause. Its ground changes:
such a build would no longer pass. A build that compiles no unit prints no
artifact line of the row's unit, and one whose target compiles none of the
overlay's module writes a record that does not name the exchanged file, so
each would end with no verdict.

Reason: the arm that read a pass asked for a good exit and no error, and
two builds met it without compiling what the row states.

- The tool states the debug assertions of a pass on Cargo's command line,
  as `--config profile.test.debug-assertions=`. A profile setting of the
  operator's Cargo configuration for the package itself stands above that
  value. Under such a setting the second pass compiled the unit with the
  assertions on, so a laid line that names an item compiled under debug
  assertions alone passed both passes, where the measured release build
  fails on it. Cargo's artifact line states the assertions that were in
  force, by whatever road they came.
- A build reads a laid module only where the start tree's line for it is
  compiled. With that line behind a condition that is false for the
  build's target, the compiler reads no file of the module and the build
  ends well.

Two limits stand, and the tool's module comment and guide state them. The
record says that the compiler read a file, and not by which road: a source
that takes a file in as text, by `include_str!`, names it there as a
module's file is named, so a laid file that is taken in as text alone
meets the record's rule and is shown as read, not as compiled. Three laid
files are known to be named that way alone: the cell's `binding_start.rs`
under its own name, its `binding/kinds.rs`, and `cell_form.start.rs` of
the row `io2`. The tool holds no list of them. In the row `cell`,
`binding_tests.rs` and `arrival_tests.rs` also take the exchanged file
`binding.rs` in that way, so its name in the record does not show by
itself that the module was compiled; both stand in the same overlay, so
the record shows that the overlay was.

And a laid file that no `mod` line of the start tree names and no source
takes in is read by nobody: it cannot break the build, and the build shows
nothing about it. A row states each such file by name, in `unread` of the
table, and the tool holds that list in both directions. A laid source file
off the list that the record does not name gives the row no verdict, and
so does a file on the list that the record names, so the list ends with
its ground. The row `io2` states none. The row `cell` states fifteen, the
files below `cell/binding/` of the modules that `binding.rs` of `HEAD`
declares and of the modules below those, but for `binding/kinds.rs`: the
start form that lies at `binding.rs` in the start tree holds no `mod`
line. A source file that a later change adds below a laid directory, with
its `mod` line in a file that a start form is exchanged for, gives its row
no verdict by that file's name until the row states it. That stop is
wanted: the list was made from what the check found, and a file joins it
only with the `mod` line that is its ground.

The cases of `tools::start_form_overlays::tests`: the stand-in for Cargo
answers a check with the good answer of a build, the closing line, the
artifact line for the pass that was asked and a record under the target
directory that names each laid source file, and each case that asks for a
row that compiles uses it. One
case gives the row each answer that ends well and lacks one of the four,
thirteen answers, and requires `no verdict` with that one's words; a
record that names each laid source file behind `./` or by its whole path
passes there. Two cases build a package
of their own with the Cargo that runs them, named by the variable `CARGO`:
under a Cargo home that sets the debug assertions for the package, a laid
line that calls an item compiled under debug assertions alone gets no
verdict by the assertions the artifact line states, and is an error of the
second pass without that setting; and a module whose line stands behind a
condition false on the host gets no verdict by its record, and compiles
with the condition true, where the row states the start form under its
own name as the one laid file that no build reads. Over the arm as it stood, each of the three cases
fails with `compiles over` where it requires `no verdict`, one run on an
aarch64 Linux host under Cargo 1.99.0.

Limits of this entry: the four were read on the messages and records of
that Cargo alone. No run shows the line of a real row that compiles: at
the commit this entry was written over, both rows end in their first pass
with an error in a laid file, ahead of the four. The row `cell` names an
unresolved import of `crate::net` in `cell/ahead.rs` first, and the row
`io2` an unresolved import of `crate::bind` in `io2/measure_tests.rs`. The
good road is shown by the two cases of the running Cargo, and the form of
the kernel crate's artifact line and the place of its record by one build
of that unit in the tree of that commit itself. The fifteen files of the
row `cell` were read from the record that the compiler left behind the
first pass that failed, and from the `mod` lines of `binding.rs` and of
its start form. One case holds the second direction of the list: over a
row that states a file which the record names, it requires `no verdict`,
and it fails with `compiles over` on a tool that takes the list as given.
The twins of the running Cargo that compile hold the edge just outside the
rule, a file on the list that the record does not name and that passes.
Three answers of the stand-in hold the tool to one artifact line of the
unit, to stated debug assertions and to the `.rmeta` file the line names:
a tool that judges the first of two lines, one that takes a line with no
stated assertions for the ones it asked for, and one that makes a record's
name from another file of the line each fail the case of the answers. No
case of its own holds the first direction of the list for a laid source
file other than the exchanged one: a tool that counted such a file as
read, off the list and not named by the record, would fail no case that
stands.
