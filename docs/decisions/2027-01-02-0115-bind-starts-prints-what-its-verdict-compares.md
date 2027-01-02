# 2027-01-02. `kestrike-inspect bind-starts` prints the span, the window and the time as its verdict compares them

`Series::report` of `crates/kestrike/src/bind/starts.rs` writes the four
lines that `kestrike-inspect bind-starts --ran <seconds> [--span <seconds>]`
prints: the series, the longest span with no start, the window with the
time the command ran, and the `span:` line, which says where the span
stands against the window and twice the window (`Series::span`).

**What an operator reads.** The span, the window and the time print in
milliseconds with no digit dropped: the whole milliseconds and, where the
value holds a part of a millisecond, a point and that part to its last
digit that is not 0, six digits at most. A value of whole milliseconds
prints the bytes it printed before, with no point. The printed window is
the printed time over `WINDOWS`, cut to a whole nanosecond. The series'
length in the first line stays in whole milliseconds. The comparison, the
exit status and the sampling are as they were.

Reason: the verdict compares the span with the window as whole durations,
which count nanoseconds. The earlier print cut the span, the window and
the time to whole milliseconds, so a span and a window that printed as one
number could stand beside `span: below the window`, and a reader could not
check the `span:` line from the two numbers above it. The report now
holds the numbers that decide its last line. The series' length is
compared with nothing, so it keeps its form.

Effect on a reader of the output: a program that reads the digits ahead of
` ms` as a whole number meets a point in a value that holds a part of a
millisecond. `--ran` takes at most three decimals of a second, so the time
prints whole through the command. The window holds a part of a
millisecond wherever that time, in milliseconds, is no multiple of
`WINDOWS`, and a span holds one wherever the clock's readings give it
one.

**The runbook's runs are runs of the earlier print.** The evidence entry
of `docs/runbooks/failover/RB-bind-volume.md` on the series of starts and
its rule lists runs of the word with their spans and their window in whole
milliseconds. Those numbers are what the earlier print gives: each is the
value cut to a whole millisecond, and the runbook says so beside them.
This entry makes none of those runs again. A run of the present build
prints a part of a millisecond wherever the span or the window holds one,
so its lines can differ in form from the lines listed there.

Limits: this entry rests on no run of the word on a host. The cases of
`bind::starts_tests` hold the span's line, the window's line and a report
on each side of the window's bound to values worked by hand.
