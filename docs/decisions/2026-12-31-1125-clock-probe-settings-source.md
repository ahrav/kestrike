# 2026-12-31. Read the clock probe's settings from each owner's executable

An operator runs `kestrike-inspect clock-probe` with six values of a
serving owner's clock reader: the two paths, the scale, the read
attempts, the suspend-bracket limit and the maximum uncertainty. No
command printed them, and a probe run with a slipped value reported
all the same.

Three roads were open: an operator file that holds the six values, a
line of the soak's word alone, or a read from each executable that
constructs an owner's reader. We took the third, which includes the
second. The source is each owner's own executable, which the launch
record binds by its digest. `kestrike-soak clock-reading` prints the
six on its first line. The lab owner prints the same line for the
readers that a start from its configuration constructs, as
`kestrike-owner clock-settings --config FILE`. Each start constructs
its reader from the value that its line prints, so the line and the
start cannot differ.

We added no operator file. The six are constants of each build, and
the lab owner's configuration decides only whether a start constructs
a reader of a segment at all. A file would restate the constants, and
a stale file would repeat a slip instead of showing it.

The probe keeps its words and gains no configuration, as the entry of
2026-12-20 on the word `clock-probe` in [Decisions](../DECISIONS.md)
rules, and it does not judge its own settings. Each owner's line names
the six under the names of the probe's words, in the text of the
probe's first line, so a slip shows as a difference between two texts.
The failover README states that comparison as a command, under
"Reading the clock probe" in `docs/runbooks/failover/README.md`.

Three rulings go with it.

Each word prints the device number and the inode number of the two
files its reader holds open. The numbers stand for that run's reader
alone. They show which two objects the paths named for that user, in
that process's mount view, at that minute. They do not show what a
later start opens: a start constructs readers of its own, and on
AArch64 a reader opens its paths again ahead of each admission of a
writer.

The probe opens its two inputs by the function an owner's reader opens
them by. It refused a pipe at an input's path with exit status 2 and
admitted every other kind of file. It now reads a pipe, a directory
and every other kind that the reader does not admit as unopened, takes
one reading and exits 1, since an owner's reader leaves such an input
absent and no wait changes it.

RB-activation names 110 ms as the least bound of the probe's wait: the
100 ms that the daemon's loop sleeps between two publications and one
10 ms pause of the probe. Both figures are constants of the code. No
host with the daemon was at hand to read its period, so a change names
a bound above that sum.
