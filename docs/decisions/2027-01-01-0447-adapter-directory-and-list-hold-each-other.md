# 2027-01-01. The adapter's directory and the workload list of `io2-served` hold each other by their paths, with a floor

The case `the_adapter_s_directory_and_the_list_name_the_same_measuring_files` of
`crates/kestrike-tools/tests/listed_inputs.rs` holds the directory of the hosted adapter,
`crates/kestrike/benches/end_to_end/`, and the rows below that directory under `inputs` of
`verification/measurement/targets/workload-io2-served.json` to each other, below one top: the one
that the system resolves from the tools crate's path. It passes only where the directory,
the list and the manifest below that top agree. It reads the list through the workload reader and
compares paths. It reads no record of a build and holds no row's digest against its file; the tool
`workload-inputs` does the second. The case takes its lines from one function, `adapter_refusals`,
the joined function, which walks the adapter's directory once and gives the lines of the
comparison and, behind them, those of the floor.

## What the case holds

- Each regular file under the directory, at any depth, that is no test file has a row, and each
  row below the directory names a regular file that stands there and is no test file. Reason: the
  program that a measuring run of the kind runs, `kestrike-end-to-end`, is built from the
  directory's files, and the list pins the files that a figure of the kind is computed through. A
  walk of the three tool directories alone passes a measuring file that is added here with no row,
  a comparison of two counts passes a file that takes the place of another, and a row whose file
  is gone pins nothing.
- An entry under the directory that is neither a regular file nor a directory is refused by its
  own name and is held to none of the comparison's three rules, the two of the point above and
  the third rule below. The floor is none of the three: a link that the manifest names as the
  root gets the floor's line as well, as a root that is no regular file. The cases plant a
  symbolic link with a row onto a regular file with a row, a second link with a row onto a file
  with none, a link with no row, one under a test file's name, one to a directory and one whose
  target does not stand, and a Unix socket under a test file's name with no row. A case of its
  own plants a FIFO with no writer under a test file's name with no row. An open of such a FIFO
  has no end, so that case asks the comparison in a child process, which it starts under a bound
  of 60 seconds, and passes on the line that the child prints behind its own assertion; a child
  that ends quietly is no pass. The child is the started process that takes the token which the
  case put at the top of its tree; a process that finds no token of its parent's in the
  directory that its variable names runs the whole case on a tree of its own. The three lines
  that make the FIFO are copied from the function
  `fifo` of `crates/kestrike-tools/tests/measure/mod.rs`, which is private to the cases of the
  measuring tools.
  The case reads an entry's kind as the directory gives it and does not walk a linked
  directory. The comparison gives such an entry its refusal and asks its reader for no such
  entry. The comparison takes the reader of a listed file's text as an argument and takes a
  file's text from it alone: the checkout's case hands it the plain read of a file, and the
  link's case a reader that holds the texts of its two regular files with a row itself, opens
  nothing, notes each path that it is asked for and ends the case where it is asked for another
  path. Across the calls of the link's case the notes are those two files and no link,
  whichever file a link names. The link's case also watches the file that its second link with
  a row names, `fixture/plan`, by an inotify watch across the comparison's calls: it counts no
  open of that file, then reads the file itself and counts one. Reason: a row that names a link
  would pass as the file that the
  link names, and the tool `workload-inputs` refuses such a row, so the case and the tool
  agree; a helper that admits a listed link where its target has a row as well would pass the
  first link; an entry of another kind under a test file's name would pass with no row; a read
  of a link through the reader that is made and thrown away changes no line, and the note
  names it for each link; a read of a listed link that a helper makes by itself and throws away
  changes no line and no note, and the watch counts it for the one file; and a reader that
  opens nothing is held by no entry whose open does not end.
- Ahead of its walk the case looks at each directory on the way from the tree's top down to the
  adapter's directory, that one among them, through no link. Where one of them is a link or no
  directory, or cannot be looked at, the function that the checkout's case calls refuses the
  tree by that path's own name, in one line, and reads nothing more: no entry, no file's text
  and no manifest, which stands below two of those paths. The line tells the two causes apart.
  A path that is a link or no directory, a plain file among them, gets one sentence. A path
  that the system does not let the case look at, one that does not stand among them, gets
  another, with the system's error behind the path's name. The top of the tree is the caller's
  and is not looked at. The case reads the
  workload list ahead of each of these looks: a list that does not read, or that the workload
  reader does not take, ends the case in a panic, ahead of the line on a link. Reason: a walk
  that opens the directory by its name follows a link
  at that place or above it, and holds the list to the files of another directory with nothing
  to tell of it; and
  a look that fails tells nothing of the tree, so it is no pass.
- The top of the checkout is the one that the system resolves from the tools crate's path and
  `../..`. Each case that reads the checkout takes the inputs that it uses below that one top.
  No case refuses a name of that path that is a link, `crates` or `crates/kestrike-tools` among
  them, by its name. Two things that a case of an earlier head held are therefore
  not held: that the top stays with the first checkout where `crates` is a link into another
  checkout, and that a `crates/kestrike-tools` that is a link is refused by its own name. Reason:
  each case that reads the checkout reads below one top. A top that stays with the first checkout
  under such a link
  gives the cases of the three tool directories the first checkout's list over the second's
  sources, and they pass a tree whose own list lacks a file of its tools.
- The floor: the file that `crates/kestrike/Cargo.toml` names as the root of the end-to-end
  program, by the `path` of its `bin` table named `kestrike-end-to-end`, is a regular file under
  the directory and has a row. The table is taken by its name, ahead of another `bin` table or
  behind one, and no other table's file stands in for the root. One `bin` table carries the
  name: where two carry it, the read of the manifest ends in its panic, which gives the count,
  and takes the root of neither. The cases on that panic compare its whole text: a text that
  holds the expected one and more, a count of 10 for 1 among them, is no pass. Reason: a
  directory with no measuring file and a list with no
  row below it name the same files, and the workload reader takes a list with no input, so the
  comparison alone passes a tree that has lost the adapter. The root is read from the manifest
  because the build takes it from there; a name written into the case could differ from it. A
  read that takes the first table of the name chooses between two roots where the manifest does
  not.
- The checkout's case calls the joined function, `adapter_refusals`, and neither
  the comparison nor the floor by itself. The joined function walks the directory once and hands
  the entries of the walk to both;
  neither of the two walks. A planted tree of test files alone is held to the floor's two lines
  through that function, and a planted tree with a list that is not empty to the comparison's
  line and, behind it, the floor's two. An empty directory under a list of one row outside it
  is held through it to the floor's two lines, and a root with its row beside a file with no
  row to the
  comparison's one line. Reason: a case that joins the two by itself can lose the floor with no
  case failing, and a joining function that is held under an empty list alone can lose the
  comparison, or ask the floor under no other list, with no case failing. One that is held where
  the comparison refuses or the list is empty, and nowhere else, can return once the comparison
  passes under a list of other rows. A root that stands under a test file's name with no row is
  held through the function to the floor's one line on the row: a join that hands the floor the
  standing files in the place of the list finds the root among them. A tree whose reader moves
  a directory of the way down aside, behind the walk, is held through it to the floor's two
  lines: a floor that walks by itself can read another tree than the comparison read, and one
  that takes a walk that failed for a floor that passed gives no line where it judged nothing.
  A second such tree, whose root stands under a test file's name with no row, is held through it
  to the floor's one line on the row: a floor that takes a walk that failed for an empty
  directory gives its line on the file as well.
  A root that the manifest names outside the directory, with a row, is held through the function
  to the floor's one line on the file: a join that skips the floor where the root has a row
  gives that tree no line.
  Five trees of the comparison's own cases are asked through the function as well: a file with
  no row at two depths, a row whose file is gone, a row of a test file, and a listed file with
  each of the third rule's two texts. Each stands beside a manifest that names the tree's listed
  `mod.rs` as the root and is held to the comparison's lines, whole. Reason: a join that hands the
  comparison only the rows that stand loses the line on a row whose file is gone; one that hands
  it the entries of the directory's own depth alone loses the lines on a file below; one that
  takes the rows of test files out of the list loses the lines on them; and one that asks its
  reader for a listed file and hands the comparison an empty text loses each line of the third
  rule.
  Three shapes more are asked through the function beside the comparison, in the cases that
  hold them, each beside a manifest that names a listed file of the tree as the root: a listed
  file that is not the root with the text `fixture` on its first line; a row for a file that
  does not stand where a standing file's name opens the row's, and a file with no row where a
  row's name opens the file's; and, at each of the three steps of the link's case, the links
  and the socket below the directory, with a row and without one. Reason: a join that hands the
  comparison the root's text and an empty one for each other file loses the first; a join that
  takes such a row out of the list, or such a file out of the entries, loses the second; and a
  join that hands the comparison the regular files alone gives a link with no row no line.

## What counts as a test file

A file whose name ends in `_tests.rs`, at any depth below the directory, and a file under the
directory's own `fixture/`. Either rule alone makes a test file. A test file needs no row of the
comparison, and a row that names one is refused. Reason: the list keeps those files out, as
[the entry on the list's 70 files](2026-12-31-0555-io2-served-workload-list.md) has it: the
`_tests.rs` files are modules of a test build alone, and the files under `fixture/` are read by the
cases. A `fixture/` of a directory below, a name that opens with `fixture` and a directory whose
name ends in `_tests` make no file a test file: a rule that looked for either text anywhere in a
path would pass a measuring file with no row for the place it stands in. A file in one of those
places is a test file where its own name ends in `_tests.rs`, by the first rule.

## The third rule

No line of a regular file below the directory that has a row and is no test file holds the text
`fixture`, and none holds the text `_tests` unless the line directly ahead of it, without the blanks
at its ends, is `#[cfg(test)]`, a gate line. The rule reads those files and no other file of the
list: not the file of a row outside the directory, not a test file with a row, and not an entry with
a row that is no regular file. Reason: a test file needs no row, so a listed file that reads a
fixture, or that declares a test file as a module of every build, would bring a file with no row
into the program.

The rule reads each line as text. It reads no token and parses no predicate. A gate line opens the
text `_tests` alone: a line that holds `fixture` is turned down directly behind it as well. Reason:
the adapter's files name the cache library, which the list leaves out, so the token scan that holds
the three tool directories is not turned on them. The rule does not find a path that a file puts
together from parts, or a declaration that a macro writes, so a pass does not show that no listed
file reaches a test file.

Each line that holds `_tests` in a file that the rule reads in the checkout stands directly behind a
gate line, or the checkout's case fails.

## Where the rule differs from the one on the three tool directories

The entry of 2026-12-28 under "What is committed" in [Decisions](../DECISIONS.md) that opens "The
case `the_three_measuring_tools_name_std_their_own_directory_and_listed_files_alone`" holds the
three tool directories of the kind to the same list, by another rule. That entry stands as it is.
The two differ in seven places:

- Direction. That case holds no row to a directory. This case holds the directory and the list both
  ways.
- Depth. That case reads a tool directory's own entries and refuses one whose name does not end in
  `.rs`, a directory among them. This case reads every depth.
- Test files. There a test file is an entry of the directory whose name ends in `_tests.rs`. Here
  it is such a name at any depth, or a file under `fixture/`.
- What is read of a file. There the token scan judges, of the names that reach other code, each
  `use`, each path written with `::`, each module's declaration, each `extern crate`, the word
  `super` in a root and the names of the three loading macros, and code that a text reaches by
  none of these passes it. Here the case searches each line for two texts, compares the line
  ahead with a third and reads nothing that a file names.
- The `cfg` of a test module. There the words of the attribute are read, and `cfg(test)` and
  `cfg(all(test, ..))` with `test` its first predicate pass. Here a gate line directly ahead passes
  alone.
- The kind of an entry. That case reads no kind and opens a `.rs` entry by its name, through a
  link as well. This case refuses an entry that is neither a regular file nor a directory.
- The floor. There each directory holds a `mod.rs`. Here the root is the file that the manifest
  names, and it has a row.

## Limits

The case passes only where the adapter's directory, the workload list and the manifest below one
top agree, and it takes each by its name below that top. Three things are assumed and not looked
at. The workload file and the manifest are regular files of that tree: where the name of one of
them is a link, the case reads through it with nothing to tell of it. The directories that hold
the workload file are that tree's own: the case looks at the way down to the adapter's directory,
and at no directory above the list. The tree stands still
while the case runs: an entry that is
replaced between the look at it and the read of it is not covered. An entry of the directory has a
name in UTF-8, and another name ends the case in a panic. The case reads no record of a build and
holds no row's digest against its file. It takes a row as one below the directory where the row's
path opens with
the directory's path and a `/`, as written, and reads no other spelling: the tool
`workload-inputs` refuses a row whose path holds an empty part, `.` or `..`. The floor holds the
root in one spelling as well: it joins the `path` of the manifest's table, as written, to the
cache crate's directory and looks that text up among the standing paths and the rows. A `path`
that opens with `./` therefore names no standing path, and no row in
the plain spelling: the floor refuses it for the file, and for the row as well unless a row is
written in the same dotted spelling, which the floor would find and the tool `workload-inputs`
refuses. The floor's case plants the dotted `path` beside a file and a row in the plain
spelling, and no case plants a row or an entry in a dotted one. The case evaluates no `cfg` and
builds nothing, so it does not show which files the
program's build reads; `bash scripts/tool.sh end-to-end-inputs check` reads the compiler's record
of that build. It takes the root from the one `bin` table of the program's name, which states its
`path`, and its read ends in a panic on a manifest that carries the name in no table, in more
than one, or in one that states no `path`.

The notes of the link's case are the paths that the comparison asks its reader for. The listing
of a directory and the floor's read of the manifest do not pass through the reader and are not
noted. The case watches the one file that one listed link names, `fixture/plan` behind
`watched.rs`: a count of 0 says nothing of another file, `page.rs` behind
`linked.rs` among them, and two opens with no other event between them can read as one event. A
host that gives no watch makes no count, which is no count of 0: such a run holds the
lines and the notes alone, and a helper that opens a listed link by a read of its own and throws
the text away passes it. The socket and the FIFO are refused on every target that compiles the
cases' file, which is compiled on Linux. A walk
that knows a link, a socket and a FIFO and no other entry that is neither a file nor a directory,
a device among them, is not held: no case plants such an entry.

The case of a link on the way down asks the joined function twice for each tree. A walk that
follows the link fails the first call, where the manifest parses, by its own answer. A function
that reads and parses the manifest ahead of the walk's answer ends the second call, where the
manifest does not parse, in the parser's panic. A function that reads the manifest's text ahead
of the walk's answer and parses it behind that answer passes both calls and is not held. The
case whose reader moves a directory aside holds the floor, in each of its two trees, to the
entries of the walk that was made ahead of the move. It counts no walks: a function that walks
twice ahead of its first
request to the reader passes it. The same case holds one error of the system, that of a path
that does not stand, in the English words that the C library gives it, `No such file or
directory (os error 2)`: no case
plants another error, a refused permission among them, and a C library with other words fails
it.

The cases of that file that plant a tree hold each rule to a wrong form:

- `a_link_below_the_adapter_s_directory_is_refused_by_its_own_name_and_no_reader_is_asked_for_it`
  the walk that takes every entry that is no directory as a file, the helper that admits a
  listed link where its target has a row as well, the walk that turns links alone away, the
  walk that takes a socket for a regular file, the helper that reads a listed link through
  its reader and throws the text away, and, where the host gives a watch, the helper that opens
  the file that the one watched link names, by a read of its own, and throws the text away;
  through the joined function, the join that hands the comparison the regular files alone;
- `a_fifo_with_no_writer_under_a_test_file_s_name_is_refused_by_its_own_name_in_a_bounded_child`
  the walk that knows a link and a socket and no other entry that is neither a file nor a
  directory, and, by its bound, the helper whose read of such an entry does not end;
- `a_link_on_the_way_down_to_the_adapter_s_directory_is_refused_by_its_own_name_and_not_followed`
  at its first call the walk that opens the adapter's directory by its name and follows a link
  there or above it, the helper that gives the link's line and then asks its reader for the
  root, and the walk
  that turns links alone away, over a plain file on the way down; at its second call the
  function that reads and parses the manifest ahead of the walk's answer;
- `the_joined_function_walks_once_and_names_a_place_that_does_not_stand_with_the_system_s_error`
  the floor that walks again behind the move and takes a look that fails for a floor that
  passed, or for an empty directory, where a second walk ahead of the reader's first request
  passes both trees, the walk
  that gives a place that does not stand the words of a link, and the function that reads and
  parses the manifest ahead of the walk's answer;
- `a_directory_and_a_list_that_are_both_empty_are_refused_by_the_root_that_the_manifest_names`
  the comparison with no floor, in the two helpers and in the joined function, and the join
  that skips the floor where the root has a row;
- `the_joined_function_gives_the_comparison_s_line_ahead_of_the_floor_s_two_lines` the function
  that gives the floor's lines alone, the function that asks the floor under an empty list
  alone, and the function that joins the two in the other order;
- `the_joined_function_asks_the_floor_under_a_list_of_another_row_and_is_silent_where_it_passes`
  the function that returns once the comparison passes under a list that is not empty, and the
  function that asks the floor under an empty list in the place of its own;
- `the_floor_asks_for_the_named_root_where_another_bin_table_s_file_stands_with_a_row`
  the floor that takes any measuring file with a row, and the floor that takes the manifest's
  last `bin` table;
- `the_floor_reads_the_root_as_the_manifest_spells_it_and_asks_for_a_regular_file` the floor
  that takes the dots out of the manifest's `path` for one of its two looks, among the standing
  paths and among the rows, or for both, where the file and its row stand in the plain
  spelling, and the floor that takes any entry at the
  root's path;
- `the_floor_asks_for_the_row_of_a_root_that_stands_as_a_regular_file` the floor that is content
  once it has found a regular root, and the join that hands the floor the standing files in the
  place of the list; the root stands under a test file's name, which the comparison leaves
  alone with no row;
- `a_manifest_with_no_bin_table_of_the_program_s_name_and_a_path_ends_the_floor_s_read` the read
  that takes another table's file, or none, for the root, and the read that counts the tables
  of the name that state a `path`;
- `a_manifest_with_no_bin_table_of_the_program_s_name_at_all_ends_the_floor_s_read` the read that
  takes a table where the program's name opens the table's name, the read that asks for a
  `path` where the named table stands and takes another table's file where no table carries the
  name, and the read that counts every `bin` table;
- `a_manifest_with_two_bin_tables_of_the_program_s_name_ends_the_floor_s_read` the read that
  takes the root from the first table of the name, and the read that counts the tables of the
  name that state a `path`;
- `a_manifest_with_two_bin_tables_of_the_program_s_name_and_two_good_paths_ends_the_floor_s_read`
  the read that turns away a table of the name with no `path` and otherwise takes the first
  table of the name, or the last;
- `a_row_below_a_sibling_directory_is_left_alone_and_a_row_that_a_standing_name_opens_is_refused`
  a matcher that takes the directory's name with no `/` behind it, or a standing file's name for
  each row that it opens; through the joined function, the join that takes such a row out of
  the comparison's list;
- `a_standing_file_whose_name_a_row_s_name_opens_is_refused_as_a_file_that_the_list_lacks` a
  matcher that takes a row's name for each standing file that it opens; through the joined
  function, the join that takes such a file out of the comparison's entries;
- `a_module_of_a_test_file_under_cfg_all_test_is_refused_in_a_listed_file` the third
  rule with the tool directories' reading of `cfg(all(test, ..))`, with a look further up than
  one line, or with a read of code alone;
- `the_gate_of_the_third_rule_is_the_whole_line_and_opens_the_text_tests_alone` the third rule
  whose gate opens the text `fixture` as well, whose gate is any line that holds the text
  `#[cfg(test)]`, or whose gate is compared with the blanks at its ends.
