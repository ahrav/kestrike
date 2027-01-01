# 2027-01-01. Memory the allocator refuses between the native initialization's return and the environment stage's return ends no start that may have probed a device: it costs lines of the native log, and the initialization's result returns as it came; what stands behind that return is left to its own work

A start's native initialization turns the bus mastering of its network
function on, so from that initialization's return a hosted start ends
by a road that asks the function to show itself stopped, or parks. The
owner program's start keeps custody by its own rule, stated below, and
makes no such asking behind a failed initialization. An
allocation that fails ends the process at once, which is neither. From
the initialization's return to the return of the environment's stage,
every allocation of the start itself served the native log:
`capture`'s copy of the log, the held lines under a hold of the native
log (`held`, `Held::init`), the append of the report to the log its
caller keeps and the text a failed initialization's log is read for
(`Environment::initialize_files`, `probed`), all in
`crates/kestrike/src/native/env.rs`, the last line feed of a kept
log (`KeptLog::keep`, `crates/kestrike/src/native/bringup.rs`), and,
for a start that keeps no log and echoes it, the copy the native log's
destination makes of each line with the count line of dropped lines
(`Handoff::offer`, `crates/kestrike/src/native/handoff.rs`;
`Queue::counted`, `crates/kestrike/src/native/log.rs`). Each
now asks its growth of the allocator (`grown`) or needs none, and the
initialization's result returns as it was. That holds on the paths
that may have probed a device: a start whose initialization
succeeded, and one that failed with a log that shows the probe of an
allowed device or shows nothing. One allocation of the stretch stays
as it was, the text of an error ahead of the bus: the last words of an
initialization whose log shows lines and no call of a driver for an
allowed device (`last_words`). That failure touched no device, so a
refusal there ends a process with nothing in reach.

What a refusal costs, place by place:

- On a start's road `capture` returns the one line `LOST` in the place
  of a log whose copy was refused. It sets that line aside ahead of
  the native call, so the refusal is told with no allocation behind the
  probe, and `probed` reads a log that holds it as it reads an empty
  one: it shows nothing, and the failure counts as probed. A process
  whose capture stream failed to open copies no log, so its capture
  sets no line aside and asks the allocator for nothing. A port's
  re-initialization has its function's bus mastering back on ahead of
  the driver's call, so it sets nothing aside: it takes its log
  through `capture_copy`, which allocates nothing ahead of the call,
  and reads the line as borrowed text where the copy was refused
  (`revive_driver`, `crates/kestrike/src/native/ena.rs`).
- A failed initialization's log goes to its keeper itself, with no
  copy where the kept log holds nothing yet. An environment keeps its
  log, so its keeper gets a copy where the allocator grants one and
  nothing where it does not.
- Under a hold, the held lines stand ahead of the initialization's log
  where the allocator grants the two one string, and are dropped where
  it does not: the initialization's own log is the one a reader looks
  for the bus's calls in. A log that shows nothing, an empty capture
  or the line of a lost one, goes back alone, and the held lines
  follow it in the kept log. Held lines ahead of an empty capture
  would read as a log with no call of a driver in it, and held text
  that ends inside a line would take the line of a lost log onto its
  last line, where its reader does not find it: either way a probed
  start would be classed as one that failed ahead of the bus. Held
  text that ends with its line feed would not hide the line; the rule
  is one for every held text.
- A refused growth while the held lines are taken keeps the bytes
  taken ahead of it up to their last line feed. Those lines reach the
  log where they are text, which moves them with no copy, or where the
  allocator grants their text with U+FFFD for each invalid sequence,
  and where it grants their place behind what the log holds; a refusal
  of either loses them as well. No memory is set aside to save them:
  the price of a refusal is log text. The count of the lines the
  hold's buffer refused stands on a line of its own, whatever the log
  ends with.
- `KeptLog::keep` drops an unfinished last line where the growth for
  its line feed is refused, so each line of a kept log still ends with
  its line feed.
- The destination's queue refuses a line whose copy the allocator
  refuses, as it refuses a line that finds it full, and the queue
  counts it with its dropped lines. The count line is formed in the
  frame of the write, so it meets no refusal of its own, and it is
  offered with the next line the queue is given or by the wait for
  the queue. It is printed where the queue takes that entry, whose
  copy the allocator can refuse as well, and the destination's write
  of it succeeds; a wait that ends at its bound with the entry still
  refused leaves the count unprinted. This holds for every line a
  native library logs through the destination, in the window and
  outside it.

What a refusal can still do, beside the loss of lines:

- A start whose capture was lost is handled as probed. A log that
  shows nothing cannot tell a failure ahead of the bus from one
  behind it. A hosted start's end then asks the function to show
  itself stopped, and parks where that cannot be shown, also where the
  library in fact failed ahead of the bus. The owner program's start
  has no environment behind a failed initialization to stop a port of,
  and its program reads the release and no register: where the run
  holds its hugepage files it leaves, with the files and the mark of
  the boot kept and no live process, and where it holds none it parks.
  Neither weakens its custody. A report lost ahead of the bus also
  takes the owner's line on its free pages with it, which is formed
  for a failure the log shows as one ahead of the bus.
- The initialization's result returns as it came where no page hold
  was refused. Beside a refused page hold a lost copy selects nothing:
  a failed initialization then reads as the page's refusal, with its
  log lost or not, and one that returned 0 gives an environment that
  is live and not ready, which the bring-up stops ahead of its finish.
- A good start whose capture was lost holds the line of a lost log as
  its environment's log. Its port's attach reads the placement from
  that log, finds none, and is refused.
- An initialization that failed ahead of the bus has its last words
  collected as any text is, as said above: a refusal there ends the
  process, with no device in reach.

What stays as it is: the initialization's results and their reading
by `EnvError::probed`, the last words of an initialization that failed
ahead of the bus, and the order of a kept log but in one place: under
a hold, the line of a lost log stands ahead of the held lines, where
the initialization's own log stood behind them.
`RB-bind-volume.md` of `docs/runbooks/failover/` gets its sentence on
a kept log that holds less than the libraries wrote in a change of its
own, with its revision and the word table's rows; `docs/client-host.md`
states it with this change.

Reason for the window. Behind the environment stage's return a start
allocates on the way to its asking and to its port's attach: the
release's list of stages, the pin table on a host with no IOMMU, the
client program's hugepage count, the asking's own error text, and on
the good road the stages' times, the registration's vectors and the
port's claim. Those are state of the release, of the stop and of the
stages. Losing text cannot cure them: each needs its memory set aside
ahead of the initialization, or a form that needs none. That was the
work `allocation-free-road-to-the-asking`. The entry of the same day on
refused memory behind the environment's stage
(`2027-01-01-0306-refused-memory-behind-the-environment-stage.md`) is
its first part: it closes the roads of a hosted start that fails, to
its asking and from a refused asking to its park, and decides and
leaves the road of a start that goes on, on which a refused allocation
can still end a start whose function is in reach.

Rejected:

- An empty log for a refused copy. It would read as probed as well,
  since a capture that shows nothing goes back alone, but it tells the
  log's reader nothing: an empty log is also what a library that wrote
  no line leaves. The line says that a log was written and lost. A
  flag beside the log would carry the same word through the steps'
  signature and every double of them.
- Held text joined ahead of a capture that shows nothing, with the
  line of a lost log behind a line feed of its own. The feed is one
  more growth to be refused, and the empty capture of a stream that
  failed would still stand behind held text as a log with no call in
  it.
- A copy of a failed initialization's log for its keeper. The start
  that fails under short memory is the one whose log an operator
  reads, and a move needs no memory.
- Memory set aside for the whole log ahead of the initialization. The
  log's size is the libraries' to choose.
- Memory set aside for the held lines that a refused conversion or
  append loses. It would be a second buffer of the hold's size for
  text whose loss the unit already prices.

Limits. The cases refuse allocations of the test allocator, which
stands under the crate's own code, in a child process; what the native
libraries allocate inside their own calls is theirs, and no case
refuses it. The start's cases run over scripted steps whose
initialization writes under the real capture, and their window ends
where the environment's stage returns, as the change's does. The case
of a port's re-initialization runs the native driver's arm over a port
ID that names no port: the native layer refuses it at the head of its
call with one line of its log, so the case meets the capture warm,
behind its first use, and no call that reaches a device. A capture's
first use opens its stream and allocates for it with no leave of the
allocator; in a start that stands ahead of the native call, and so
ahead of the probe, and a port's re-initialization stands behind its
start's capture. No case refuses that first use. Three places that
this change left behind a port's re-initialization and under a hold
are closed by the entry of the same day named above: the replay of an
unfinished last line to a lent writer, which formed the line anew, now
takes the line's feed in the writer's one copy; the reading of the
placements, which listed them, is one walk of the log's lines; and the
take of the held lines under a standing hold, which ended at a short
take and so went on while a writer refilled the buffer, is one take
bounded by the bytes the buffer held at its entry. A capture that
shows nothing goes back with the
hold's buffer not emptied, so the lines of the steps behind the
initialization share its room with the lines held ahead of it: a line
that finds the buffer full is counted and not kept, with every
allocation granted, where the buffer was emptied at the
initialization's return before. The hold's rule of admission widens
that: once one line has not fit, the buffer admits no line until it is
emptied (`crates/spdk-sys/native/log.c`), so a later line that would
fit the room that is left is counted and not kept as well. One case
fills a hold to its bound
under an empty capture and reads the late line's count. For the
initialization's log a refusal is told in two ways only: by `LOST`,
and by the destination's
count of dropped lines where it is printed; lines of that log lost at
any other place leave no word of their own. A writer that a caller
lends tells it a third way. The owner program's handoffs for its own
lines and for a port's reset log give a refused copy back to their
caller as an error and count the line in their tally, and a run whose
lines were not written whole ends with the owner's status for that
where it would have ended stopped. A reset log's replay is an offer to
such a writer: a line that was offered is not by that a line at the
sink.
