# 2027-01-02. `stop`, the request words and `check requests` of `kestrike-client` write their error lines through the one helper, and each waits on it once for at most two seconds

Every line that a `stop`, a request word or a `check requests` writes
on the error stream goes to `complained` of
`crates/kestrike/src/native/hosted.rs`, the writer that a `check`,
refused words and a start refused ahead of its guard use: a helper
thread writes the lines through a duplicate of the error stream, with
SIGXFSZ, SIGPIPE and SIGTTOU blocked on itself, and the step waits on
it for at most two seconds (`SAID`). Each end of a step hands over all
of its lines in one call, so one wait covers the end:

- `stop` keeps the line of a refused state directory until its words
  have returned. It hands that line over ahead of the line on the
  words (`refused_behind`), or alone where the words ended at 0. Each
  other end of `stop` is one line and status 1 (`refused`).
- A request word that read no reply, or whose reply standard output
  refused, ends through `refused`.
- `check requests` hands over why no status was read and, behind it,
  the line of a `RESULT` that standard output refused, and ends at the
  status of that write alone, as `check` does.

No line of these steps goes out on the thread that called
`run_client`. The function `failed` is gone. `complain` is compiled
for the crate's cases alone, where `complained` calls it on the
calling thread, so a case's listener hears each line where it is
written.

The invariant: a step's exit status is decided by its work and by its
line on standard output, and no line on the error stream changes it
or withholds it. `stop` calls the writer behind the return of its
words alone, so the helper starts behind them, and the words inherit
the mask and the dispositions that `stop` was started with.

Reason: a `stop` that had run its words, a request word that had
found no service and a `check requests` that had written its `RESULT`
stood at the write of their line for good where the error stream took
no byte. A caller that waited for the status, a service manager among
them, waited with them.

What it costs: a line that the error stream does not take within the
two seconds is dropped where the step used to wait for it, so a
reader that is slow and not stuck can lose a line it got before. A
helper that is still inside its write goes on until the process
exits, so such a line can still go out, whole or in part. Where the
error stream cannot be duplicated, or the helper cannot start or
cannot block the three signals, the lines are dropped. The status is
the same in each case. Two things follow from the helper's mask. A
`stop` whose error stream is a file at the process's size limit ends
at its status and not by SIGXFSZ. And a line of one of these steps
that runs as a background job goes to its terminal under the
terminal's `TOSTOP`, where the job used to be stopped.

This replaces one sentence of the entry of 2026-12-27 in
`docs/DECISIONS.md` that opens "One helper writes the error lines of a
`kestrike-client check`": "`stop`, the request words and `check
requests` are not yet written this way." The rest of that entry
stands, and it holds for these steps as well.

Not shown: the lines these steps write on standard output, a request
word's reply and the `RESULT` line of `check requests`, go out on the
calling thread with no bound, as the `RESULT` line of `check` does. A
step whose standard output takes no byte still waits there. `stop`
places no bound on the run of its words. The cases hold the three
steps over a pipe that takes no byte and a `stop` over a file at the
size limit; no case runs one as a background job of a terminal.

Rejected:

- One wait for each line. A `stop` with two lines would wait twice the
  bound, and the bound would no longer be the step's.
- A second writer, or a function of their own for these ends. The one
  helper and the two functions that end a refused start at 1 already
  do the job, and a reader learns one rule.
