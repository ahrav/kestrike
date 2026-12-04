One workspace crate, `kept-threads`, holds the list of
thread handles that are kept and joined once their threads have finished
(`Kept<T>`), the worker sets on top of it (`Workers`), and what their
tests share behind the feature `test-support`: the count of detached
threads, the hold of a thread start, and the supervisor of a case that
runs alone in a child process under a deadline. The five lists
(`net::unjoined`, the worker sets' orphans, and the late threads of
`sim-host`, `campaign-monitor` and `campaign-supervisor`) and the four
copies of the detach counter stand on it. Reason: five copies of one loop
and four of one file had begun to differ, and no test showed that no
handle drops on every interleaving; one implementation is modelled once,
by the Loom kernel `kept_model`. A join gives each thread's result to its
caller, so each list keeps what it did with a panic's payload: two forget
it and three drop it. Each list's bound stays at its site: the drain at
256 handles in `net::unjoined`, the sixteen unfinished orphans in the
worker sets. `Workers` left `kestrike-aws` because the kernel compiles
it against stand-ins for a handle's `is_finished` and a channel's close,
which Loom 0.7.2 lacks, and the stand-ins stay private only where the set
and the list are one crate. The Loom lane takes a module's crate from the
inventory's `target`. The cost: `blotter` has a path dependency inside
the workspace; a test executable that links the feature defines
`pthread_detach` and `pthread_create`; and the kernel's verdict rests on
the stand-ins' account of a thread's end and a channel's close, and
reaches no thread that panics.
