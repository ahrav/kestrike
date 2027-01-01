# 2027-01-01. The adapter's directory and the workload list of `io2-served` hold each other by their paths, with a floor

The case `the_adapter_s_directory_and_the_list_name_the_same_measuring_files` of
`crates/kestrike-tools/tests/listed_inputs.rs` holds the directory of the hosted adapter,
`crates/kestrike/benches/end_to_end/`, and the rows below that directory under `inputs` of
`verification/measurement/targets/workload-io2-served.json` to each other, in the checkout it runs
in. It reads the list through the workload reader and compares paths. It compares no row's digest
with its file; the tool `workload-inputs` does that. The case takes its lines from one function,
`adapter_refusals`, which gives the lines of the comparison and, behind them, those of the floor.

## What the case holds

- Each regular file under the directory, at any depth, that is no test file has a row, and each
  row below the directory names a regular file that stands there and is no test file. Reason: the
  program that a measuring run of the kind runs, `kestrike-end-to-end`, is built from the
  directory's files, and the list pins the files that a figure of the kind is computed through. A
  walk of the three tool directories alone passes a measuring file that is added here with no row,
  a comparison of two counts passes a file that takes the place of another, and a row whose file
  is gone pins nothing.
- An entry under the directory that is neither a regular file nor a directory is refused by its
  own name and is held to no other rule. The cases plant a symbolic link with a row, one with no
  row, one under a test file's name, one to a directory and one whose target does not stand, and
  a socket under a test file's name with no row. The case reads an entry's kind as the directory
  gives it and does not walk a linked directory. It opens nothing through such an entry: the
  link's case watches the file that its listed link names, a file with no row of its own, for
  opens across the two calls of the helper that it makes on its links, counts none, and then
  counts its own one read of the file. Reason: a row that names a link would pass as the file
  that the link names, and the tool `workload-inputs` refuses such a row, so the case and the
  tool agree; an entry of another kind under a test file's name would pass with no row; and a
  read through a link that is made and thrown away changes no line.
- The floor: the file that `crates/kestrike/Cargo.toml` names as the root of the end-to-end
  program, by the `path` of its `bin` table named `kestrike-end-to-end`, is a regular file under
  the directory and has a row. The table is taken by its name, ahead of another `bin` table or
  behind one, and no other table's file stands in for the root. Reason: a directory with no
  measuring file and a list with no row below it name the same files, and the workload reader
  takes a list with no input, so the comparison alone passes a tree that has lost the adapter.
  The root is read from the manifest because the build takes it from there; a name written into
  the case could differ from it.
- The checkout's case calls `adapter_refusals` and neither the comparison nor the floor by
  itself, and a planted tree of test files alone is held to the floor's two lines through that
  function. Reason: a case that joins the two by itself can lose the floor with no case failing.

## What counts as a test file

A file whose name ends in `_tests.rs`, at any depth below the directory, and a file under the
directory's own `fixture/`. Either rule alone makes a test file. A test file needs no row, and a
row that names one is refused. Reason: the list keeps those files out, as
[the entry on the list's 70 files](2026-12-31-0555-io2-served-workload-list.md) has it: the
`_tests.rs` files are modules of a test build alone, and the files under `fixture/` are read by the
cases. A `fixture/` of a directory below, a name that opens with `fixture` and a directory whose
name ends in `_tests` make no file a test file: a rule that looked for either text anywhere in a
path would pass a measuring file with no row for the place it stands in. A file in one of those
places is a test file where its own name ends in `_tests.rs`, by the first rule.

## The third rule

No line of a file with a row holds the text `fixture`, and none holds the text `_tests` unless the
line directly ahead of it is `#[cfg(test)]`. Reason: a test file needs no row, so a listed file
that reads a fixture, or that declares a test file as a module of every build, would bring a file
with no row into the program.

The rule reads each line as text. It reads no token and parses no predicate: a line that holds
`_tests` passes where the line directly ahead, without the blanks at its ends, is the text
`#[cfg(test)]`. Reason: the adapter's files name the cache library, which the list leaves out, so
the token scan that holds the three tool directories is not turned on them, and a search of text
errs toward a refusal. It turns down a comment that names a fixture or a test file as well. It
does not find a path that a file puts together from parts, or a declaration that a macro writes,
so a pass does not show that no listed file reaches a test file.

A module of a test file under `#[cfg(all(test, unix))]` is turned down, as it is under
`#[cfg(any(test, unix))]` and under a `#[cfg(test)]` that stands one line further up, behind
another attribute. Reason: a rule that reads text cannot tell a predicate that requires `test`
from one that holds without it, so it takes one form, the line `#[cfg(test)]`. Each line of the
checkout's listed files that holds `_tests` stands directly behind that line, or the checkout's
case fails.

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
- What is read of a file. There the token scan judges, of the names that reach other code, each
  `use`, each path written with `::`, each module's declaration, each `extern crate`, the word
  `super` in a root and the names of the three loading macros, and code that a text reaches by
  none of these passes it. Here the case reads two texts a line and nothing that a file names.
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
empty part, `.` or `..`. The floor holds the root in one spelling as well: it joins the `path` of
the manifest's table, as written, to the cache crate's directory and looks that text up among the
standing paths and the rows. It normalizes neither side, so a `path` that opens with `./` names no
standing path and no row, and the floor refuses it. The case evaluates no `cfg` and builds
nothing, so it does not show which files the program's build reads;
`bash scripts/tool.sh end-to-end-inputs check` reads the compiler's record of that build. It
takes the root from a `bin` table that states its `path`, and its read ends in a panic on a
manifest that names the program in no such table. The count of opens is an inotify watch of one
file, the one that the listed link of the link's case names, over the two calls that stand ahead
of the socket, and is built on 64-bit Linux for x86-64 and aarch64: on a host that gives no watch
the case says so and holds the lines alone, and an open of another file is not counted. No
measuring run was made for this entry.

The cases of that file that plant a tree hold each rule to a wrong form:

- `a_link_below_the_adapter_s_directory_is_refused_by_its_own_name_and_its_target_is_not_read`
  the walk that takes every entry that is no directory as a file, the walk that turns links
  alone away, and the helper that reads a listed path and throws the text away;
- `a_directory_and_a_list_that_are_both_empty_are_refused_by_the_root_that_the_manifest_names`
  the comparison with no floor, in the two helpers and in the function that the checkout's case
  calls;
- `the_floor_asks_for_the_named_root_where_another_bin_table_s_file_stands_with_a_row`
  the floor that takes any measuring file with a row, and the floor that takes the manifest's
  last `bin` table;
- `the_floor_reads_the_root_as_the_manifest_spells_it_and_asks_for_a_regular_file` the floor
  that normalizes one side of its comparison alone, and the floor that takes any entry at the
  root's path;
- `a_manifest_with_no_bin_table_of_the_program_s_name_and_a_path_ends_the_floor_s_read` the read
  that takes another table's file, or none, for the root;
- `a_row_below_a_sibling_directory_is_left_alone_and_a_row_that_a_standing_name_opens_is_refused`
  a matcher that takes the directory's name with no `/` behind it, or a standing file's name for
  each row that it opens;
- `a_standing_file_whose_name_a_row_s_name_opens_is_refused_as_a_file_that_the_list_lacks` a
  matcher that takes a row's name for each standing file that it opens;
- `a_module_of_a_test_file_under_cfg_all_test_is_refused_in_a_listed_file` the third
  rule with the tool directories' reading of `cfg(all(test, ..))`, with a look further up than
  one line, or with a read of code alone.
