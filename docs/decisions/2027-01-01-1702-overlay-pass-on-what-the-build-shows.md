# 2027-01-01. `start-form-overlays` reads a pass as compiled only on what the build shows

A pass of a row of `bash scripts/tool.sh start-form-overlays` reads as
compiled where its build ends well, names no error and shows four things,
and where its control build then bears it out. Three of the four stand in
the messages Cargo printed, and the fourth in the record, the dependency
file the compiler writes beside a unit's `.rmeta` file under the same name
without `lib`, ending `.d`:

- the one closing line of the build, `"reason":"build-finished"`, as the
  last message and with `"success":true`;
- one artifact line of the row's own unit: `"reason":"compiler-artifact"`,
  with `target.src_path` the library root of the row's package inside the
  start tree and `profile.test` true;
- on that line, the debug assertions the pass asked for, as
  `profile.debug_assertions`;
- in the record beside the `.rmeta` file that line names, in this order:
  that the file's name is an absolute path below the row's target
  directory, `target` inside its start tree; that the second pass's name
  is another than the first pass's; that the record holds a rule whose
  output is that file; the exchanged file at its path inside the start
  tree; that each entry of the row's list of files read by no build of its
  start form is a laid source file of the row and stands once; and each
  laid source file, which the record names where the list does not state
  it and does not name where the list does.

A build that ends well and lacks one of the four gives the row
`no verdict`, in words that name what is missing, and the run then ends at
exit 3, but where another row's error in a laid file gives 1. The tool
gains no status and no exit. The line of a row that compiles
gains two counts behind its start commit: how many of the row's laid
source files the build read, and how many the row states as unread. The
laid source files are one set for both passes: the tool lists them once,
behind the lay and ahead of the first build, so a build that takes a laid
file away or makes a source file there does not change what its own
evidence is held against. A laid file that one mode alone reads, by a
`mod` line under `cfg(debug_assertions)`, gets `no verdict` whether the
row's list states it or not, and no laid file of either row
stands so. An error in a laid file, an error
outside the laid files, a build at its limit, messages that do not read
and a stop of the build that is not confirmed give the lines and exits
they gave, ahead of the four. `shown` of
`crates/kestrike-tools/src/tools/start_form_overlays/check.rs` holds the
rule, over `unit` and `sources` of `messages.rs` beside it. A row of the
table holds the library root of its package, `crates/kestrike/src/lib.rs`
for both rows: the tool compares that path and not the package's name,
which stands on an artifact line inside an id whose form is Cargo's. The
record is read by `ruled` of `crates/kestrike-tools/src/orderings/built.rs`,
the reader the orderings check has for such a file, and opened as that
check opens it, through `open_regular` of `ownership.rs`: a regular file
alone, with no wait at a pipe, and up to the bound of `built.rs`.

The record is tied to its pass by two names. The `.rmeta`
file that the artifact line names stands below the target directory that
the tool gives each Cargo start of the row, and the record holds an output
rule for that very file: one build of the cases' package under Cargo
1.99.0 wrote the line's name and the rule's output as the same absolute
path, with a blank of a file's name escaped and a blank of an output's
name left as it is. And the second pass's file is another than the first
pass's: Cargo names a unit's files by a hash that holds the unit's
profile, and the tool holds the two passes to two names, so a record at
the second pass's name is the second pass's own. The tool compares no
date. The
row's target directory is made new for the row, so the first pass is the
one earlier build there.

## The control build

The four leave two things open, and a control build for each pass closes
both. The artifact line states the debug assertions of the unit's
profile, and a flag of the operator's Cargo configuration, as
`build.rustflags` with `-C debug-assertions=yes`, sets the compiler's own
behind the profile's. On a host whose checkout holds a target table with
`rustflags`, that table stands in the place of `build.rustflags`, so the
operator's flag reaches the compiler by a target table or by the
environment; the control build speaks for each of them, since it looks at
what the compiler ran and not at where the flag stood. And the record says that the compiler read the
exchanged file, which a source can take in as text, by `include_str!`.

Behind a pass whose build ended well and showed the four, and ahead of
any word that the pass counts, the tool holds the exchanged file to the
bytes that the lay wrote, since a build that wrote the file compiled
other bytes than the laid ones, and appends one marker of two items to
the exchanged file, in the start tree alone: a `compile_error!` under
`cfg(debug_assertions)` and another under `cfg(not(debug_assertions))`,
each with a fixed text of its own, one naming `on` and one `off`. It runs
the pass's own command again, word for word, in the same environment and
directory, under the same supervisor and limit, and reads its messages by
the same reader. The pass counts only where that build fails and its
messages hold the marker's text of the mode that the pass asked for, as an
error of the row's own unit, by the library root that the message states
as its target's, whose place is the exchanged file at that item's line, do not
hold the other text, and end as the messages of one build that failed
end, with its one closing line as the last message: messages that are cut
behind the marker's error count for nothing. Then the exchanged file takes the bytes back that the
lay wrote, and the tool reads and compares them ahead of any further
build. A control build that ends well gives the row `no verdict`: the
exchanged file was read and not compiled. One that holds the other mode's
text gives `no verdict`: the pass asked for the one mode and the compiler
ran in the other. One that fails without either text gives `no verdict`
with its first error's line. Each cause names the pass. A signal, the
limit and a stop that is not confirmed end the row in a control build as
they do in a pass. `controlled` of `check.rs` holds the rule.

The control build was chosen over a list of flags to turn down. A list
names the ways that are known today to give the compiler another mode
than the profile states, a flag in one of the configuration's tables, in
the environment or in a wrapper, and passes each way it does not name. The
control build asks the compiler itself, under whatever configuration the
pass ran with, and it answers the second question as well, which no list
of flags reaches. The control build speaks for a flag that no profile
states. For a setting that a profile states, as one for the package
itself, the artifact line speaks: it states the other mode, and the row
gets `no verdict` by that line, ahead of the control build. It costs one
more start of Cargo for each pass that
showed the four, two for a row that compiles: each fails in the row's own
unit, at the marker, with every other unit fresh from the pass.

## What this changes, and why

This changes one sentence of the entry of 2026-12-29 in
[Decisions](../DECISIONS.md) that opens "One check compiles every overlay
of the tree over its start commit". That entry says of a configured
`build.target` that "where it names another platform than the host's own,
or no platform, the row gets no verdict ahead of its build, since such a
build compiles neither overlay and would pass". The stop that the sentence
orders stands, and so does its place, ahead of the build. What changes is
the sentence's end: a build that compiles neither overlay no longer
passes. That such a build compiles neither the sentence only argued, and
the record of each pass and its control build now show it.

Reason: the arm that read a pass asked for a good exit and no error, and
builds met it without compiling what the row states.

- The tool states the debug assertions of a pass on Cargo's command line,
  as `--config profile.test.debug-assertions=`. A profile setting of the
  operator's Cargo configuration for the package itself stands above that
  value. Under such a setting the second pass compiled the unit with the
  assertions on, so a laid line that names an item compiled under debug
  assertions alone passed both passes. Cargo's artifact line states the
  debug assertions of the
  unit's profile, and the third of the four compares that value. A flag
  that no profile states leaves that line as the pass asked, and the
  control build gives such a pass no verdict.
- A build compiles a laid module only where the start tree's line for it
  is compiled. With that line behind a condition that is false for the
  build's target, the compiler takes no file of the module as a module's
  file and the build ends well.
- A source that takes the exchanged file in as text names it in the
  record, and a build that reads it so compiles no line of it.

Two limits stand, and the tool's module comment and guide state both. Of
a laid source file other than the exchanged one the record says that the
compiler read it, by a `mod` line or as text: a source that takes a file
in by `include_str!` names it there as a module's file is named. Three
laid files are known to be named that way alone: the cell's
`binding_start.rs` under its own name, its `binding/kinds.rs`, and
`cell_form.start.rs` of the row `io2`. The tool holds no list of them.
The control build shows the compile of the exchanged file alone.

And a laid source file that the compiler reads in no build of the start
form stands in no record: the build shows
nothing about it. A row states each such file by name, in `unread` of the
table, and the tool holds that list as a set of the row's laid source
files. An entry that names no laid source file or that stands twice, a
laid source file off the list that the record does not name, and a file
on the list that the record names each give the row no verdict. The row
`io2` states none. The row `cell` states fifteen, the
files below `cell/binding/` of the modules that `binding.rs` of `HEAD`
declares and of the modules below those, but for `binding/kinds.rs`: the
start form that lies at `binding.rs` in the start tree holds no `mod`
line.

A name of the record counts for a laid file where its text names that
file and the file system reaches the file by it: a name whose `..` stands
behind a link, and that reads as a laid file by its text alone, names
none. The place of an error keeps the rule it had: the compiler's name in
its one form, with no read of the disk.

## The cases

The cases of `tools::start_form_overlays::tests`: the stand-in for Cargo
answers a check with the good answer of a build, the closing line, the
artifact line for the pass that was asked and a record under the target
directory that names each laid source file. It names the two passes'
files apart, writes a
blank of a record's file name escaped and prints an artifact line's paths
as JSON strings. It answers a control build as a compiler answers the
marked file: by the error of the `compile_error!` item under the attribute
of the mode that was asked for, with the text and the line that it reads
from the file. One
case gives the row
twenty-six answers and requires `no verdict` for each, behind its count of
Cargo starts; two
answers pass there, a record that names each laid source file behind `./`
or by its whole path, but for one that stands plain, and two lines beside
the row's own, the artifact line of another unit with an output and a
record of its own and a line that states a target's name alone. One case
holds the control build: the marker that the tool appends, the bytes that
each pass builds, and twelve answers of a pass or of its control build
that give `no
verdict`. One holds a record that is a pipe, in a second process of the
test executable, and a record above the bound; one a name of the record
whose `..` stands behind a link; one a signal that is recorded while a
control build runs; one the marker's error under another unit's library
root; and one the listing, which a signal ends
while its Git waits. Four cases build a package
of their own with a real Cargo: the directory of the program that the
variable `CARGO` names, or of the Cargo that built the cases where the run
names none, stands ahead on their search path, and the tool
starts `cargo` by name. Under a setting of the debug assertions for the
package, stated on and off in the Cargo configuration of each row's own
start tree, a laid
line that calls an item compiled under debug assertions alone gets no
verdict by the assertions the artifact line states, and is an error of the
first pass with that setting off. Under a flag of the start tree's
configuration that turns the debug assertions on behind the profile's,
stated as `rustflags` of the table `target.'cfg(all())'` so that it holds
on each host, the
second pass gets no verdict by its control build. An exchanged file that a
source takes in as text alone, with an error of type in it, gets no
verdict by its control build. And a module whose line stands behind a
condition false on the host gets no verdict by its record, and compiles
with the condition true, where the row states the start form under its
own name as the one laid file that no build reads.

## Limits of this entry

The four were read on the messages and records of that Cargo alone, and
the control build on the same Cargo. No run shows the line of a real row
that compiles, or a control build of a real row: at the commits this entry
was written over, both rows end in their first pass with an error in a
laid file, ahead of the four and of the control build. The row `cell`
names an unresolved import of `crate::net` in `cell/ahead.rs` first, and
the row `io2` an unresolved import of `crate::bind` in
`io2/measure_tests.rs`. The
good road is shown by one row of the cases that a real Cargo builds, the
module whose condition is true, with the control build of each of its
passes, and the form of
the kernel crate's artifact line and the place of its record by one build
of that unit in the tree of the first of those commits.

The control build shows the compile at the marker's place, the end of the
exchanged file, in the mode that `cfg(debug_assertions)` reads, and for
the exchanged file alone. It does not show that each line of that file is
compiled: an item of it that stands under a condition of its own is
compiled or left out as that condition reads. It takes the marker's error
from the row's own unit alone, by the library root that a message states
as its target's: a message names a target by name, kind and root and by
no profile, so the tool tells the row's library from every other
package's unit and not the library from its test form, and the build that
it starts compiles the library in its test form alone. A writer that puts
the laid bytes back into the exchanged file ahead of the tool's
comparison is not told: the tool reads the file at its own steps. A Cargo that takes the
marked file for fresh starts no compiler, ends well and gives the row no
verdict.

One case holds the second direction of the list: over a
row that states a file which the record names, it requires `no verdict`,
and it fails with `compiles over` on a tool that takes the list as given.
The one row of the real-Cargo cases that compiles holds the edge just
outside the
rule, a file on the list that the record does not name and that passes.
Answers of the stand-in hold the tool to one artifact line of the
unit, to stated debug assertions and to the `.rmeta` file the line names:
a tool that judges the first of two lines, one that takes a line with no
stated assertions for the ones it asked for, and one that makes a record's
name from another file of the line each fail the case of the answers. One
answer holds the first direction of the list for a laid source file other
than the exchanged one: a record that leaves that one file out gets no
verdict by the file's name, and a tool that counts such a file as read,
off the list and not named by the record, fails the case of the answers.
Wrong forms were each run once against the case that turns it away,
and each fails it: a listing that waits for its Git with no look at the
record of signals, the tool with no control build under the two cases of
a flag and of a file read as text, a read of the record as it stands, a
compare of a record's name by its text, a reader that takes the first
closing line, a control build over a file that the pass's build wrote,
a control build that counts on messages that are cut, one that counts the
marker's error of another unit, and six more forms of the control build:
one that leaves the marker in the file, one that passes over a failed
write back, one that takes the marker's text at any place, one that does
not look for the other mode's text, and two that go on behind the limit
and behind a stop that is not confirmed.
