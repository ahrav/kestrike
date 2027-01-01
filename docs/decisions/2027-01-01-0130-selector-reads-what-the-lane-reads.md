# 2027-01-01. The selector reads a lane line as Bash hands it on, and a declaration as its lane reads it

`bash scripts/tool.sh select-tests check` takes each test path of
`scripts/rust-lane.sh` with the command that runs it. `script_names` of
`crates/kestrike-tools/src/selector/check.rs` is the reader. Each part
below is one change of it, and quotes the words that it replaces in the
entry of 2026-12-21 under "Tests" in [Decisions](../DECISIONS.md) that
opens "`bash scripts/tool.sh select-tests check` judges each path". That
entry stays as written.

**A path is read from the word that Bash hands on.** The check searches
the text of each word of a line, with its quotes and backslashes taken
off, where it searched the line as written. So `'host'::exit_tests::`,
`ho"st"::exit_tests::` and `h\ost::exit_tests::` are judged as
`host::exit_tests::` is, and the element `storage::'credit_model::'` of
`TSAN_FILTERS` is that filter and no longer the shorter `storage::`. The
entry says that the reader "reads each line of the lane script up to its
comment"; it still does, word by word. Reason: the test executable gets
the word without its quotes. A split name was found by no rule, or read
as a name that no lane runs.

The rule is one for every word of every line, also ahead of a command's
`--` and on a line of no command, where a path is refused as one that no
command explains. An expansion glued to a quote can hide a path in the
word's text, as in `$X'host::exit_tests::'`. In a word that holds a `$` or
a backquote the check therefore searches the bytes as written as well, and
counts each name once. It follows no expansion, so it does not see a path
that `{host,storage}::`, a variable or an escape in `$'...'` spells. The
decision of 2026-12-31 on a
[documentation path](2026-12-31-1159-documentation-path-by-the-step-form.md)
says that the check "sees no path that Bash builds by an expansion or out
of quoted parts"; the half on quoted parts holds no longer. A path that the
two forms of a documentation case hold stays unread, by the line as
written.

**A declared path answers only as its whole element.** A row of the table
`DECLARED` gives its command to a path that is the whole text of its
element: of a list's element, or of the one word behind `=`. An entry of
`LITMUS_TESTS` keeps its rule, the text ahead of its first space. Any
other path of a declaration is one that no command explains. This narrows
"Each row gives its names the package and the targets of the command that
runs them" for every row, as the decision of 2026-12-31 on a
[litmus entry](2026-12-31-1658-litmus-entry-first-field.md) did for one.
Reason: Bash hands on `storage::churn_tests-old` whole. The check took the
path at its front for the module's filter, and the module's keeper read as
placed by a filter that opens no test of it.

**A declaration counts only where its lane reads it.** Each row of
`DECLARED` names its lane. The check refuses three declarations, each by
its variable's name, and takes each of their paths as one that no command
explains:

- one behind the line that dispatches the lane, which is the first line
  whose first two words are the lane's name closed with `)` and that name,
  as `tsan) tsan ;;`;
- each one of a lane for which the script holds no such line;
- an assignment with `=` behind an earlier declaration of the same name.

This replaces "Every such assignment is read wherever it stands: the reader
follows no order of the script's lines." Reason: a line behind the dispatch
changes nothing that the lane has read, and a second `=` drops the value
ahead of it. Either gave a keeper the witness of a run that no lane makes.
Two widths were open, one assignment of a plain value and no declaration
behind the dispatch. The check takes the second, and with it the refusal of
a second `=`, for a list as well. An addition with `+=` ahead of the
dispatch keeps its credit. An arm of the script's `case` that is worded
otherwise is refused with every declaration of its lane, so its editor
changes the check in the same change. The check sees no function and no
compound command around a declaration, and no value that `unset`,
`declare`, `local` or `read` changes.
