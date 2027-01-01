# 2027-01-01. Memory the allocator refuses between the native initialization's return and the environment stage's return costs lines of the native log and nothing else; what stands behind that return is left to its own work

A start's native initialization turns the bus mastering of its network
function on, so from that initialization's return the start ends by a
road that asks the function to show itself stopped, or parks. An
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
initialization's result returns as it was.

What a refusal costs, place by place:

- On a start's road `capture` returns the one line `LOST` in the place
  of a log whose copy was refused. It sets that line aside ahead of
  the native call, so the refusal is told with no allocation behind the
  probe, and `probed` reads a log that holds it as it reads an empty
  one: it shows nothing, and the failure counts as probed. A port's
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
  or the line of a lost one, goes back alone and the held lines follow
  it in the kept log: held text ahead of it, with a line feed or with
  none, would read as a log that shows no call of a driver, and a
  probed start would be classed as one that failed ahead of the bus.
  A refused growth while the held lines are taken keeps the whole
  lines taken ahead of it.
- `KeptLog::keep` drops an unfinished last line where the growth for
  its line feed is refused, so each line of a kept log still ends with
  its line feed.
- The destination's queue refuses a line whose copy the allocator
  refuses, as it refuses a line that finds it full, and the queue
  counts it with its dropped lines. The count line is formed in the
  frame of the write, so it meets no refusal of its own. This holds
  for every line a native library logs through the destination, in
  the window and outside it.

What stays as it is: the order of a kept log, the initialization's
results and their reading by `EnvError::probed`, and the last words of
an initialization that failed ahead of the bus (`last_words`), which
are copied as any text is, since that failure touched no device.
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
ahead of the initialization, or a form that needs none. That is the
work `allocation-free-road-to-the-asking`, and until it lands a
refused allocation behind the environment stage's return can still end
a start whose function is in reach.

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

Limits. The cases refuse allocations of the test allocator in a child
process, over scripted steps whose initialization writes under the
real capture; no case runs the native libraries under a refusal, and
what they allocate inside their own calls is theirs. The cases' window
ends where the environment's stage returns, as the change's does. A
refusal is told by `LOST`, and by the destination's count of dropped
lines once a later line or the wait for the queue carries it out:
lines lost at any other place leave no word of their own.
