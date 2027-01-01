# 2027-01-01. The adapter's directory and the workload list of `io2-served` hold each other by their paths, with a floor

The case `the_adapter_s_directory_and_the_list_name_the_same_measuring_files` of
`crates/kestrike-tools/tests/listed_inputs.rs` holds the directory of the hosted adapter,
`crates/kestrike/benches/end_to_end/`, and the rows below that directory under `inputs` of
`verification/measurement/targets/workload-io2-served.json` to each other, in the checkout it runs
in. It reads the list through the workload reader and compares paths. It compares no row's digest
with its file; the tool `workload-inputs` does that.

## What the case holds

- Each regular file under the directory, at any depth, that is no test file has a row, and each
  row below the directory names a regular file that stands there and is no test file. Reason: the
  program that a measuring run of the kind runs, `kestrike-end-to-end`, is built from the
  directory's files, and the list pins the files that a figure of the kind is computed through. A
  walk of the three tool directories alone passes a measuring file that is added here with no row,
  a comparison of two counts passes a file that takes the place of another, and a row whose file
  is gone pins nothing.
- An entry under the directory that is neither a regular file nor a directory, a symbolic link
  among them, is refused by its own name, with a row or without one and whatever that name is. The
  case opens nothing through such an entry, and it does not walk a linked directory: it reads an
  entry's kind as the directory gives it. Reason: a row that names a link would pass as the file
  that the link names, and the tool `workload-inputs` refuses such a row, so the case and the tool
  agree.
- The floor: the file that `crates/kestrike/Cargo.toml` names as the root of the end-to-end
  program, by the `path` of its `bin` table named `kestrike-end-to-end`, is a regular file under
  the directory and has a row. Reason: a directory with no measuring file and a list with no row
  below it name the same files, and the workload reader takes a list with no input, so the
  comparison alone passes a tree that has lost the adapter. The root is read from the manifest
  because the build takes it from there; a name written into the case could differ from it.

## What counts as a test file

A file whose name ends in `_tests.rs`, at any depth below the directory, and a file under the
directory's own `fixture/`. A test file needs no row, and a row that names one is refused. Reason:
the list keeps those files out, as
[the entry on the list's 70 files](2026-12-31-0555-io2-served-workload-list.md) has it: the
`_tests.rs` files are modules of a test build alone, and the files under `fixture/` are read by the
cases. A file under a `fixture/` of a directory below, a file whose name opens with `fixture` and a
file in a directory whose name ends in `_tests` are no test files: a rule that looked for either
text anywhere in a path would pass a measuring file with no row for the place it stands in.

## The third rule

No line of a file with a row holds the text `fixture`, and none holds the text `_tests` unless the
line directly ahead of it is `#[cfg(test)]`. Reason: a test file needs no row, so a listed file
that reads a fixture, or that declares a test file as a module of every build, would bring a file
with no row into the program.

The rule reads each line as text and reads no token. Reason: the adapter's files name the cache
library, which the list leaves out, so the token scan that holds the three tool directories is
not turned on them, and a search of text errs toward a refusal. It turns down a comment that names
a fixture or a test file as well. It does not find a path that a file puts together from parts, or
a declaration that a macro writes, so a pass does not show that no listed file reaches a test
file.

A module of a test file under `cfg(all(test, ..))` is turned down, as it is under
`cfg(any(test, ..))` and under an attribute that stands further up than the line directly ahead.
Reason: a rule that reads text cannot tell a predicate that requires `test` from one that holds
without it, so it takes one form, the line `#[cfg(test)]`, which each of the six test modules of
the directory's `mod.rs` has.

## Where the rule differs from the one on the three tool directories

The entry of 2026-12-28 under "What is committed" in [Decisions](../DECISIONS.md) that opens "The
case `the_three_measuring_tools_name_std_their_own_directory_and_listed_files_alone`" holds the
three tool directories of the kind to the same list, by another rule. That entry stands as it is.
The two differ in seven places:

- Direction. That case holds each file of a tool directory to the list and holds no row to a
  directory. This case holds the directory and the list both ways.
- Depth. That case reads a tool directory's own entries and refuses one whose name does not end in
  `.rs`, a directory among them. This case reads every depth.
- Test files. There a test file is an entry of the directory whose name ends in `_tests.rs`. Here
  it is such a name at any depth, or a file under `fixture/`.
- What is read of a file. There the token reader judges each name that reaches other code. Here
  the case reads two texts a line and nothing that a file names.
- The `cfg` of a test module. There the words of the attribute are read, and `cfg(test)` and
  `cfg(all(test, ..))` with `test` its first predicate pass. Here the line `#[cfg(test)]` directly
  ahead passes alone.
- The kind of an entry. That case reads no kind and opens a `.rs` entry by its name, through a
  link as well. This case refuses an entry that is neither a regular file nor a directory.
- The floor. There each directory holds a `mod.rs`. Here the root is the file that the manifest
  names, and it has a row.

## Limits

The case holds the directory of the tree to the list of the tree and nothing more. It takes a row
as one below the directory where the row's path opens with the directory's path and a `/`, as
written, and reads no other spelling: the tool `workload-inputs` refuses a row whose path holds an
empty part, `.` or `..`. It evaluates no `cfg` and builds nothing, so it does not show which files
the program's build reads; `bash scripts/tool.sh end-to-end-inputs check` reads the compiler's
record of that build. It takes the root from a `bin` table that states its `path`, and fails on a
manifest that names the program in no such table. No measuring run was made for this entry.

The cases of that file that plant a tree hold each rule to a wrong form:
`a_link_below_the_adapter_s_directory_is_refused_by_its_own_name_and_its_target_is_not_read` the
walk that takes every entry that is no directory as a file,
`a_directory_and_a_list_that_are_both_empty_are_refused_by_the_root_that_the_manifest_names` the
comparison with no floor, and
`a_row_below_a_sibling_directory_is_left_alone_and_a_row_that_a_standing_name_opens_is_refused` a
matcher that takes the directory's name with no `/` behind it, or a standing file's name for each
name that it opens.
