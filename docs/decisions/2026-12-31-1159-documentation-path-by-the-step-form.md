# 2026-12-31. The selector knows a documentation path by the lane's `step` form

`bash scripts/tool.sh select-tests check` leaves a path of `host` or of
`storage` in `scripts/rust-lane.sh` unread as a documentation case's name on
a line of either of two forms alone. Text after the check's comment cutoff
stays unread. Outside a recognized declaration, so does a path that fills the
word directly after `--skip`, when that option follows `--` in a Cargo test
command the check reads. Every other path is read and judged by its command,
as the entry of 2026-12-21 says.

- The lane's step: `step`, a name, `deadline` and a limit; `cargo`,
  `cargo "+$NAME"` or `"${NAME[@]}"`, where NAME is one or more ASCII letters,
  digits and `_`; `test`; any plain words; `--doc`; and words to the line's
  end, the path in one of them. Every other word is plain: letters, digits and
  `_:-.=/+,@`. No word ahead of `--doc` is `--` or `--doc`. The form does not
  ask which option takes the path: where `--doc` is Cargo's own option, Cargo
  hands no word of the command to the package's unit and integration test
  targets.
- A literal entry of a list: one quoted text of a Rust file's path with a
  character of a Rust identifier ahead of its `.rs`, ` - `, the path, a colon
  and a count in digits, on its line alone, or with the list's name and `=(`
  glued ahead of it, `)` glued behind it, or both. It holds no character that
  the reader marks as an expansion, a bare `$` in double quotes among them. An
  entry whose file name holds the quotation mark that encloses it is refused.

`documented` of `crates/kestrike-tools/src/selector/check.rs` holds both forms
and matches them against the words that the reader of a lane line already
splits. A line with the text `--lib` in its code has neither form, as before.
Each path that the check read before is read now.

This replaces two sentences of the entry of 2026-12-21 in
[Decisions](../DECISIONS.md) that opens "`bash scripts/tool.sh select-tests
check` judges each path": the one that opens "For a filter, the first word
`--doc` or `--`" and the one that opens "A quoted text of the counted form".
The two forms are read ahead of the check's table and by one line's text
alone, as that entry says of the readings they replace.

Reason: the reading of 2026-12-21 asked what the text ahead of `--doc` must
hold, and a line could always put one more word, option or expansion there.
Seven lines passed the check while Bash handed a path of `host` to another
command than a documentation run. One more condition would have closed one
line; a form of the whole line leaves the three limits below. The form runs
to the line's end since Bash hands a path on behind the step as well: in
`step extra deadline 1m cargo test -p kestrike --doc host::exit_tests::; TSAN_FILTERS[3]=$_`
the path becomes an entry of `TSAN_FILTERS`, the list of the ThreadSanitizer
run's filters.

A decision panel ruled in the owner's place that the selector knows the shape
of the lane's step. The cost: a documentation step of the kernel package that
writes out such a path as its filter in another form, for example with no
deadline, is refused until its writer extends the form in `documented` in the
same change. That is the safe side: the author of a refused line sees it, and
nobody sees a line that passes wrongly.

The check reads the script as it is written. It sees no path that Bash builds
by an expansion or out of quoted parts, as the two filters of
`{host,storage}::`, on a documentation step or on any other line.

On a line that has shown the reader the text `=~`, a `$(` or a backquote inside
double quotes, or a quote that opens as `$'`, no `#` starts a comment for the
reader to the line's end, and a path of a real comment there is read as well
(`shell_code` of the same file). Bash takes such a `#` as text in a pattern, in
a command's own quotes and behind an escaped quote, and the reader follows none
of the three, so it cut such a line ahead of a path that Bash hands to a test
executable.

Three limits stand:

- `documented` sees nothing that passes between two lines through a variable,
  an array or a function: neither what another line puts into one, nor what a
  later line takes from this one, as by `$_` on the line behind a step.
- It reads a command continued over two physical lines as two lines, and so a
  list, a quote or a here-document that an earlier line opens.
- It leaves the path of a line of the step's form unread behind an array that
  holds a `--` behind its `cargo test`, where the word `--doc` is no option of
  Cargo's.
