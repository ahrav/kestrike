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
- in the record beside the `.rmeta` file that line names, in this order:
  that the file's name is an absolute path below the row's target
  directory, `target` inside its start tree; that the record holds a rule
  whose output is that file; the exchanged file at its path inside the
  start tree; that each entry of the row's list of files read by no build
  of its start form is a laid source file of the row and stands once; and
  each laid source file, which the record names where the list does not
  state it and does not name where the list does.

A build that ends well and lacks one of the four gives the row
`no verdict`, in words that name what is missing, at the tool's exit 3.
The tool gains no status and no exit. The line of a row that compiles
gains two counts behind its start commit: how many of the row's laid
source files the build read, and how many the row states as unread. The
laid source files are one set for both passes: the tool lists them once,
behind the lay and ahead of the first build, so a build that takes a laid
file away or makes a source file there does not change what its own
evidence is held against. An error in a laid file, an error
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

The record is tied to its pass by two names and one premise. The `.rmeta`
file that the artifact line names stands below the target directory that
the tool gives each Cargo start of the row, and the record holds an output
rule for that very file: one build of the cases' package under Cargo
1.99.0 wrote the line's name and the rule's output as the same absolute
path, with a blank of a file's name escaped and a blank of an output's
name left as it is. The premise is Cargo's: it names a unit's files by a
hash that holds the unit's profile, so the pass with the debug assertions
on and the pass with them off name two files, and a record at the second
pass's name is the second pass's own. The tool compares no date. The
row's target directory is made new for the row, so the first pass is the
one earlier build there.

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
  fails on it. Cargo's artifact line states the debug assertions of the
  unit's profile, and the third of the four compares that value and no
  more: it does not measure the mode the compiler ran in, and a compiler
  flag in a Cargo configuration that the tool accepts can ask for debug
  assertions apart from the profile.
- A build compiles a laid module only where the start tree's line for it
  is compiled. With that line behind a condition that is false for the
  build's target, the compiler takes no file of the module as a module's
  file and the build ends well; it still reads one that a source outside
  the module takes in as text.

Three limits stand. The tool's module comment and guide state the first
two, and the guide and `messages.rs` the third. The
record says that the compiler read a file, and not by which road: a source
that takes a file in as text, by `include_str!`, names it there as a
module's file is named, so a laid file that is taken in as text alone
meets the record's rule and is shown as read, not as compiled. Three laid
files are known to be named that way alone: the cell's `binding_start.rs`
under its own name, its `binding/kinds.rs`, and `cell_form.start.rs` of
the row `io2`. The tool holds no list of them. Each row's exchanged file
is taken in that way as well: `binding.rs` by `binding_tests.rs` and
`arrival_tests.rs` of the cell, and `cell_form.rs` by `measure_tests.rs`
and `pass_tests.rs` of `io2`. So the exchanged file's name in the record
shows that the compiler read it, and does not show that it was compiled
as a module.

And a laid source file that the compiler reads in no build of the start
form stands in no record: it cannot break the build, and the build shows
nothing about it. A row states each such file by name, in `unread` of the
table, and the tool holds that list as a set of the row's laid source
files. An entry that names no laid source file or that stands twice, a
laid source file off the list that the record does not name, and a file
on the list that the record names each give the row no verdict, so the
list ends with its ground. The row `io2` states none. The row `cell` states fifteen, the
files below `cell/binding/` of the modules that `binding.rs` of `HEAD`
declares and of the modules below those, but for `binding/kinds.rs`: the
start form that lies at `binding.rs` in the start tree holds no `mod`
line. A source file that a later change adds below a laid directory, with
its `mod` line in a file that a start form is exchanged for, gives its row
no verdict by that file's name until the row states it. That stop is
wanted: the list was made from what the check found, and a file joins it
only with the `mod` line that is its ground.

Names are compared as text. The tool brings each path that a message, an
artifact line's library root or a record names to one form, with no read
of the disk, and that limit holds in both directions: a name that reaches
a laid file through a link is not known as that file, and a name whose
`link/..` cancels in the text can read as a laid file that the file system
does not reach.

The cases of `tools::start_form_overlays::tests`: the stand-in for Cargo
answers a check with the good answer of a build, the closing line, the
artifact line for the pass that was asked and a record under the target
directory that names each laid source file, and each case that asks for a
row that compiles uses it. It names the two passes' files apart, writes a
blank of a record's file name escaped and prints an artifact line's paths
as JSON strings, as Cargo and the compiler do. One
case gives the row each answer that ends well and lacks one of the four,
nineteen answers, and requires `no verdict` with that one's words; two
answers pass there, a record that names each laid source file behind `./`
or by its whole path, but for one that stands plain, and an artifact line
of another unit beside the row's own. Two cases build a package
of their own with a real Cargo: the directory of the program that the
variable `CARGO` names stands ahead on their search path, and the tool
starts `cargo` by name. Under a Cargo home that sets the debug assertions for the package, a laid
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
good road is shown by one row of the cases that a real Cargo builds, the
module whose condition is true, and the form of
the kernel crate's artifact line and the place of its record by one build
of that unit in the tree of that commit itself. The fifteen files of the
row `cell` were read from the record that the compiler left behind the
first pass that failed, and from the `mod` lines of `binding.rs` and of
its start form. One case holds the second direction of the list: over a
row that states a file which the record names, it requires `no verdict`,
and it fails with `compiles over` on a tool that takes the list as given.
The one row of those cases that compiles holds the edge just outside the
rule, a file on the list that the record does not name and that passes.
Three answers of the stand-in hold the tool to one artifact line of the
unit, to stated debug assertions and to the `.rmeta` file the line names:
a tool that judges the first of two lines, one that takes a line with no
stated assertions for the ones it asked for, and one that makes a record's
name from another file of the line each fail the case of the answers. One
answer holds the first direction of the list for a laid source file other
than the exchanged one: a record that leaves that one file out gets no
verdict by the file's name, and a tool that counts such a file as read,
off the list and not named by the record, fails the case of the answers.
