# 2026-12-30. The suite command runs the test target `tools` in three shares

The tool `suite-with-selection` runs the test target `tools`
of the tools crate as three shares by test, so the suite runs as
five streams side by side. This changes the table of the entry
of 2026-12-17 in [Decisions](../DECISIONS.md) that opens "The
tool `suite-with-selection` runs the workspace suite as streams
side by side behind one build step", whose three streams were
`tools`, `library` and `others`: the row `tools` becomes the
rows `tools-0`, `tools-1` and `tools-2`, each `cargo test -p
kestrike-tools --test tools` with the tests of one share behind
`-- --exact`. They stand ahead of the caller's words, so no word
of the caller's takes one of them as its value. The rest of that
entry stands. The rule that places a test and the join that judges
the shares as one whole run are those of [the entry of this date on
`--shares`](2026-12-30-1940-selection-judge-joins-shares.md), and
the tool gives its judge the word `--shares tools=3`, as that word's
first caller.

The names come from one further call, `cargo test -p kestrike-tools
--test tools -- --list` with the caller's words ahead of `--`, between
the build step and the streams. That listing plans the calls alone:
the two judged listings stay behind the run, and the judge places the
tests again from the first of them. Where the further call ends above
0, its text goes to standard error, no stream starts and its status
is the suite's. Where it ends 0 and the selector cannot read its text,
or the text does not hold the target, the tool ends 1 with no stream,
no judge's report and no closing line. A share with no test starts
no call, and the judge refuses the run.

Reason: that program was the stream that ended last in the measured
run of three streams, so it bounded that run. The count is an
estimate from it: an even third of the program's libtest time is
below the library target's and below that of the stream `others`,
so with shares of that size `others` ends last, and a fourth share
would shorten nothing there.

What differs for a caller. Up to five test programs run at once,
and `RUST_TEST_THREADS` holds for each. The output holds a section
for each share, in the table's order, and a share's own summary line
counts the tests of the other two as filtered out. A filter behind
`--` narrows no share, since libtest runs the tests that any of its
filters names; where it is a test's whole name, each share runs
that test and the judge refuses the run. A `--skip` word behind
`--` leaves out only the test whose whole name it is, so a run whose
`--skip` word left out tests of this program alone, which the judge
refused, now runs whole and can be credited. A filter ahead of `--`
narrows the listings and the shares, and the judge refuses that run as
before. Cargo's `-q` and `-v` end the run at the further call, where
the judge refused it behind the streams. The report of a run that
the join refuses holds the listings' counts and none of the run's. A
share's names stand on one command line, and the kernel bounds the
words and the environment of a start together. The names take under
a tenth of that bound under a stack limit of 8 MiB. Past it a start
is refused: exit 1 where it is the tool's own start of Cargo, and a
status of Cargo's above 0 where it is a later one.

The same change corrects two readings of the selection judge. Under
`--shares` the join refuses a line anywhere in the run's text that
opens as a `Running` line and names no target, as one whose source
holds a blank. It counted such a line among the programs of the target
above it, so one ahead of the first share passed. The reader of outcome
records takes a program's name from a header as it did before
`--shares`, so a run without the word is judged as before.
