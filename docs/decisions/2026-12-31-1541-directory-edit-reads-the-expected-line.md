# 2026-12-31. The directory edit reads the `expected` line of a refused command line

Behind a count of exactly 1 for `expected`, the directory edit of
`docs/runbooks/failover/README.md` has the operator print the program's
first line in `$refusal` where that line opens with
`kestrike-reconciler: expected `, and read it. The print takes the form
that steps 1 and 2 of `RB-control-plane.md` use for a capture: the first
line that opens with the program's name, then one search held to the
line's start and to that whole opening. Where that prints nothing, the
counted line stands behind the program's first line, and the capture
takes the rule of the withheld diagnostic.
With any other count no line of the file is printed. The first form of
this decision had the rest of `$refusal` removed unread there, as
before it; that disposition is superseded by the paragraphs below on a
record that no line feed ends and on the counts held together: a count
above 1, two counts above 0 and an exit that a case does not name keep
the capture unread, and no file is removed. This extends the
entry of 2026-12-26 in `docs/DECISIONS.md` that opens "The directory
edit of `docs/runbooks/failover/README.md` counts, beside the lines of
`check` and `install` that open with `kestrike-reconciler: candidate`";
no word of that entry changes, and exit 2 with all three counts at 0
keeps the rule of the withheld diagnostic. The decision was made in
place of the repository's owner, with the change that makes a refused
command line of `check` or `install` name the first word it refuses.

Reason. The executable judges its command line ahead of every read of a
file (`parse` in `crates/kestrike-reconciler/src/cli.rs`), so a line that
opens with `expected` holds no text of a file. From this build on such a
line of `check` or `install` is built from the usage's own words, the
flag's name and its place, and copies no word of the command line; an
earlier build's line is one fixed sentence for the whole command. The
line now says which word to correct. Unread, it left the operator to
find the slip by eye against the usage, under the directory lock and a
deadline.

No line that this build prints for a refused file opens so: behind the
program's name each such line opens with the path of the configuration
as the command line gives it, or with `candidate`, `file`,
`report file`, `state directory` or `the state directory`; `init` and
`run` print two more behind the state directory's lock, for an input
that stands inside that directory, which open with `configuration file:`
and `configuration field`, and `run` prints a tick's line behind
`tick <n>:`. A case of
the crate (`each_word_that_loads_the_files_states_the_rule_a_slip_failed_in_one_line`
in `crates/kestrike-reconciler/tests/refusal_words.rs`) holds every
refusal of a file that it plants, through each of the five words that
load the files, to another opening; it plants no input inside the state
directory and runs no tick.

Limit. The count tells a refused command line from a refused file by the
line's opening alone. A `{config}` written as a relative path whose
first word is `expected` prints a line with that opening, with the path
and the loader's fixed text for a relative path behind it; the procedure
writes `{config}` as an absolute path. A build before the loader held an
unknown member's name to no control character could print a name with a
line's end in it, and so a line with this opening behind its first line,
with a text of the file in it. Such a line counts 1 and is not the
program's first line: the operator's command prints nothing for it, and
the capture is withheld.

The one `candidate` line. The branch of the same procedure for a count
of exactly 1 for `candidate` had the operator read `$refusal` whole, as
it stood before this change. It now reads by the same form: the
program's first line in the capture where that line opens with
`kestrike-reconciler: candidate `, and where the command prints nothing
the capture takes the rule of the withheld diagnostic. In both branches
the file is removed only behind a line read,
never ahead of the branch that keeps it. One procedure cannot read one
of its two lines by the first line and the other whole.

A record that no line feed ends. The program does not retry a failed
write of a line, so a capture can end in the middle of its first
record. The line of an exit 9 ends in the name of the copy that
`install` made where it reports one, and the line of an exit 10, as the
line on a refused standard output, ends in the former file's digest or
in `no file stood there before`. A name or a digest cut short can be
that of another kept copy, which the edit's cleanup would then remove.
So each of the four commands passes on only the records of the capture
that a line feed ends (`head -n` with the capture's count of line
feeds) and takes the program's first of those. A record cut short shows
nothing: the capture is kept unread, no file that it names is removed,
and the edit's files are kept. The exit status and the counts are held
together ahead of any print and any removal: a case holds only where
its own count is 1, every other count is 0 and the exit is one the case
names.

The `unknown command` line. Its case decided from the count alone and
had the capture removed unread. A configuration's refusal whose later
line opens with those words counted 1 as well, and the diagnostic was
then removed where it should be kept. The case now holds only behind
exit 2, beside two other counts of 0, and where the program's first
whole record opens with `unknown command`, which the operator's command
counts and does not print, since that line copies the refused word. A
count above 1, two counts above 0 and a count of 1 that the command
does not confirm are kept unread, and behind them no file is removed.
