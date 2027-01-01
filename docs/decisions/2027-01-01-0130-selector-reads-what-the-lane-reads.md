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

**A list counts only where Bash keeps it at its close.** The check looks
ahead for the parenthesis that closes a list, on the list's line or a
later one, and judges what stands behind it on that line. Nothing,
assignments of text alone, a redirection by `<`, `>` or `>>` of a file
that is text alone, a `;`, and `&&` or `||` with a command behind it keep
the list. A single `&` or `|`, a command's word and text glued to the
parenthesis give it away, and so does a single `&` that ends a list of
commands behind `&&` or `||`. A line that ends in `&&`, `||` or `|` gives it
away as well, since the next line goes on with that list of commands and can
end it with a `&`. Each path of a list given away is one that no
command explains, on each of its lines, and a list that the script leaves
open is refused by its variable's name. An expansion in the list changes
nothing of this judgment; an element that holds one and every element
behind it earn no credit, as before. An element with more than the
parenthesis glued behind it, as in `NAME);`, earns none either: Bash keeps
it, and the check refuses its path by name.

No line of a list ahead of the one that closes it is read as a command,
whether Bash keeps the list or gives it away. Its words are elements: of
`TSAN_FILTERS+=(`, `cargo test ... -- --exact NAME` and `) true` on three
lines Bash runs `true` alone.

Three limits stand, and each gives a credit that Bash does not bear out. No
line of the lane script gives a test's name in one of these forms.

- A list with a line ahead of its close that leaves a quote or a backslash
  open declares nothing, so a `cargo test` line inside it is read as a
  command.
- So is such a line inside a list of a variable outside `DECLARED`.
- Of `NAME) && {` with the closing brace and a `&` on a later line the check
  keeps the list, since the line ends in no operator. Bash leaves the array
  as it was.

This replaces two sentences of that entry. One says that a list "runs to
the first word whose one mark is a closing parenthesis at its end, on that
line or a later one, with assignments alone behind it on its line". The
other opens "A list with text alone glued behind its closing parenthesis".
Reason: each line of a list was credited as it was read, ahead of the
close, and a close with one more mark than its parenthesis ended the list
ahead of itself with the credit given. Bash 5.2 keeps nothing of
`TSAN_FILTERS+=(NAME index::)&`, and nothing of a list whose last line is
`) true`. Forms that Bash keeps and that the check refuses stand in the
comment of `keeps`: their author sees the refusal, and nobody sees a
credit given wrongly. A list with a line ahead of its close that leaves a
quote or a backslash open, or that holds a `#` of which the check cannot
tell a comment from text, declares nothing.

**An array stands in a documentation step only as a proven Cargo command.**
The same decision on a documentation path takes any `"${NAME[@]}"` as the
command of the lane's `step` form, and names as its third limit an array
that holds a `--` behind its `cargo test`. `holds_cargo` closes that limit.
The script assigns the array once, comments left out, by a list that ends in
`cargo`, in `cargo "+$NAME"` or in another such array. Ahead of that end
stand an `env` and its operands alone: options `-u NAME`, quoted variables
and assignments. An array that another one ends in can open with such
operands where the outer list holds the `env`, as the lane's `lab_cargo`
does. Without an `env` Bash takes an expanded `FLAG=on` for the command's
name. Then each word behind the array is Cargo's own, and `--doc` is its
option. The lane's `lab_rustdoc` has this form through two arrays more.
Reason: Bash hands the path of
`step a deadline 1m "${build[@]}" test --skip --doc PATH` to a test
executable where `build` holds `cargo test -p kestrike --lib --`. One limit
stands: the check reads no variable's value, a quoted variable among `env`'s
operands included, and sees no command that fills an array
otherwise, as `read -a`.

**A value joined to an option that takes none ends the command's credit.**
Cargo refuses `--tests=NAME`, and the test executable refuses
`--exact=NAME`. Either runs no test, and the check read the first as the
option alone and passed over the second. It now takes such a word only for
an option that takes a value: those of `JOINED` for Cargo and those of
`VALUED` for the test executable.

**A `#` directly behind a backquote can open a comment.** The decision of
2026-12-31 that
[refuses what it cannot place](2026-12-31-1600-selector-refuses-what-it-cannot-place.md)
reads a command and its names ahead of the first `#` that Bash can take for
a comment's start. A backquote opens a command of its own, so the `#`
directly behind it is such a one. Bash runs nothing of
``x=`# cargo test ... NAME``, and the name answered for its keeper there. A
comment behind the parenthesis that opens a declared list gives no credit
either, by the judgment of a list at its close.
