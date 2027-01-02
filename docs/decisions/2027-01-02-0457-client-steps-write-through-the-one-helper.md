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
  other refusal of `stop` is one line and status 1 (`refused`). A
  `stop` whose end record meets its rule ends at 0 and writes no line.
- A request word that read no reply, or whose reply standard output
  refused, ends through `refused`: its line says why no reply was read
  or names the refused write, and is not the reply.
- `check requests` hands over why no status was read and, behind it,
  the line of a `RESULT` that standard output refused, and ends at the
  status of that write alone, as `check` does.

The lines of one end go out together. `complained` joins them into one
buffer, and the writer hands that buffer to the stream in one write. A
pipe takes a buffer of at most `PIPE_BUF` bytes, 4,096 on Linux, whole
or not at all. So the line of a refused state directory never stands
alone on a pipe that had room for it and not for the line on the words
behind it; that line alone is the text of a `stop` whose words ended
at 0. A longer buffer, and a stream that is no pipe, can still take a
part, and the cut can then fall inside the first line.

No diagnostic of these steps goes out on the thread that called
`run_client` while a helper thread has it. Two kinds of line do go out
on that thread: a reply and a `RESULT` line, on standard output, and
the error lines of an end that no helper has. No helper has them where
the error stream cannot be duplicated or the helper thread cannot
start, as at an account's limit of threads. The step then writes the
buffer itself (`unhelped`): it blocks the three signals on the calling
thread and leaves them blocked, asks the error stream once, for at
most the same two seconds, whether it takes a byte, and makes one
write where it does. That write takes at most `PIPE_BUF` bytes, since
a pipe that reads ready takes so much whole and a longer write would
wait on its reader for the rest. Where the buffer is longer, whole
lines go from its front until the rest fits. The last line of an end
says how it ended: the line on the words of a `stop`, whose `--state:`
line alone is the text of a `stop` whose words ended at 0, and the
reason of a start that is refused at its locks, behind the lines of
its sweep. Where the last line alone is longer than `PIPE_BUF` bytes,
the write takes its first `PIPE_BUF` less one bytes and a line feed as
its last byte: a line that is short at its end says more than none. A
stream that is not ready in that time gets no line, and the step ends
at its status. Without this arm such an end dropped its line on a
stream that would have taken it, where the step wrote it before this
decision.

The function `failed` is gone. `complain` is compiled for the crate's
cases alone, where `complained` calls it on the calling thread, so a
case's listener hears each line where it is written.

The invariant: a step's exit status is decided by its work and by its
line on standard output, and no line on the error stream changes it.
The roads on which a write can still withhold it stand below, each as
not held.
`stop` calls the writer behind the return of its words alone, so the
helper, and the block of the arm without one, come behind them. `stop`
changes neither the calling thread's mask nor a disposition ahead of
its words. What the words get is what `std::process::Command` gives a
program it starts: that thread's mask, each ignored signal still
ignored, and SIGPIPE at its default action, whatever `stop` was
started with. No exit status moves, and the two seconds stay.

Reason: a `stop` that had run its words, a request word that had
found no service and a `check requests` that had written its `RESULT`
stood at the write of their line for good where the error stream took
no byte. A caller that waited for the status, a service manager among
them, waited with them.

What it costs: a line of these steps is NOT KEPT. Delivery is not
promised and not tried again. The step's wait ends at two seconds and
the writer does not: a helper that is still inside its write goes on
until that write returns or the process exits, and a caller that runs
on keeps that helper, its duplicate of the stream and its buffer. So
nothing, a part or the whole of the lines of one end can be seen on
the error stream, also later than the step's status. Until this
decision the step waited on the stream for as long as its reader took,
so a reader that is slow and not stuck can lose a line that it got
before. Nobody reads from a missing line, or from a late one, whether
the stop ran: the unit's state and the exit status say it. The lines
are dropped where the helper cannot block the three signals, and where
the calling thread of the arm without a helper cannot. The status is
the same in each case. Two things follow from the writer's mask. A
`stop` whose error stream is a file at the process's size limit ends
at its status and not by SIGXFSZ. And a line of one of these steps
that runs as a background job goes to its terminal under the
terminal's `TOSTOP`, where the job used to be stopped.

This replaces one sentence of the entry of 2026-12-27 in
`docs/DECISIONS.md` that opens "One helper writes the error lines of a
`kestrike-client check`": "`stop`, the request words and `check
requests` are not yet written this way." The rest of that entry
stands, and it holds for these steps as well. It replaces, for the
lines on the error stream alone, a part of two older entries of that
page, each of which names this file: the entry of 2026-12-25 that
opens "The helper thread that writes a line of a `kestrike-client`
start", which counts the lines of a request word and of `check
requests` among the writers that leave SIGTTOU as their caller left
it, and the entry of 2026-12-26 that opens "Two more writers of a line
write with SIGTTOU ignored", which places the lines of `check`, of a
request word and of `check requests` on the thread that called
`run_client` with SIGXFSZ alone blocked. Both stand for the lines on
standard output.

Not held, each as it stood before this decision but for the last two,
which the one write and the arm without a helper bring:

- Words of a `stop` that write on the error stream themselves wait
  there for as long as its reader takes. `stop` places no bound on
  their run, so such a `stop` gives no status over a stream that takes
  no byte.
- A line on standard output has no bound. A request word's reply and
  the `RESULT` line of `check requests` go out on the calling thread,
  as the `RESULT` line of `check` does, so a step whose standard
  output takes no byte waits there, and so does one whose two streams
  are one pipe that takes none.
- The cause that a `--version` answer writes on the error stream goes
  out on the calling thread with no bound.
- A line on standard output still stops a background job under its
  terminal's `TOSTOP`: it is written with SIGXFSZ alone blocked.
- The bound holds for a stream whose waiting write the kernel can end.
  A write that the kernel does not let go, as on a frozen file system,
  keeps the process from its exit behind the two seconds.
- A stream that refuses a write at once, as a full pipe in
  non-blocking mode does, gets no two seconds of patience and no
  second try: its lines are lost at once.
- `format-set` writes the line of a set it could not print through
  another writer, which waits for at most thirty seconds.
- The report of a panic is written by the default hook on the thread
  that panics, with no bound.
- A `stop` whose words ran and could not be waited for, as under a
  child signal that its caller set ignored, reads "the stop's words
  did not run": the arm of `stop` in `hosted.rs` that takes the error
  of `Command::status` has one text for a start that failed and for a
  wait that failed. Whether the stop ran is read from the unit's state.
- The words behind "the stop's words did not run:" are the system's,
  as the standard library hands them on. At an account's limit of
  processes the kernel refuses the start of the words with "Resource
  temporarily unavailable", and a C library can hand that on as
  "Operation not permitted": a run of this change read that under
  glibc 2.34. The line then names a wrong cause, and the sentence
  ahead of those words holds.
- Two lines of one end whose buffer passes `PIPE_BUF` bytes, as under
  a state directory with a path of that length, go into a pipe in
  parts on the helper's road, where the kernel keeps the front. Over a
  pipe with one page free, a `--state:` line near that length goes in
  and the line on the words behind it does not, or the cut falls
  inside the first line, which went in whole or not at all while each
  line had a write of its own. The other order of the two lines would
  change what an operator reads on `main`.
- The arm without a helper asks the stream once and then writes, and a
  stream that read ready is no promise for that write. A pipe that
  reads ready has a page free and takes the arm's write, of at most
  `PIPE_BUF` bytes, whole, unless another writer of that pipe fills
  the page between the poll and the write; then the write waits on the
  pipe's reader with no bound. A regular file always reads ready, so
  the write there takes as long as its file system does. Lines that
  pass `PIPE_BUF` bytes together lose their front there: a `stop` its
  `--state:` line, a refused start lines of its sweep, and refused
  words the line that names the word ahead of the usage. The arm
  leaves the three signals blocked on the calling thread, so a caller
  that runs on writes under that mask, and a program it starts later
  gets it.

The cases, of `crates/kestrike/tests/client_cli.rs`, run the built
program: the three steps over a pipe that takes no byte, `check
requests` there with one line and with two; a `stop` over a file at
the size limit; the two lines of a `stop` over a pipe with room for
the first alone; a `stop` at its account's limit of processes, which
has no helper, over a stream that is read, over a full pipe and, with
two lines that pass `PIPE_BUF` bytes, over a pipe with one page free;
a request word there whose one line passes `PIPE_BUF` bytes, over the
same pipe; and the three signals, read inside the words of a `stop`
from two starts.
The elapsed times of these cases are their own readings around the
child: a discriminator that hangs on the machine's schedule, and no
proof of a bound. No case runs a step as a background job of a
terminal, holds a reader that takes a line late, has an error stream
that cannot be duplicated, or has a helper of one of these steps that
cannot block the three.

Rejected:

- One wait for each line. A `stop` with two lines would wait twice the
  bound, and the bound would no longer be the step's.
- One write for each line. The first of two lines can then stand alone
  on a pipe, and it reads as another end.
- A second writer, or a function of their own for these ends. The one
  helper and the two functions that end a refused start at 1 already
  do the job, and a reader learns one rule.
- To drop the lines where no helper can start. That loses a line on a
  stream that takes it, where the step wrote it before.
- A write on the calling thread with no poll ahead. It waits for good
  on a pipe that takes no byte.
- A write on the calling thread of the whole buffer, whatever its
  length. Past `PIPE_BUF` bytes a pipe with one page free takes a part
  and the write waits for the rest.
- A cut that keeps the front of the buffer. The `--state:` line of a
  `stop` then stands alone, which reads as a `stop` whose words ended
  at 0, and a refused start loses its reason.
- The line on the words of a `stop` ahead of its `--state:` line. It
  changes what an operator reads on `main`.
- No write at all where the last line alone passes `PIPE_BUF` bytes.
  A line that is short at its end says more than none.
