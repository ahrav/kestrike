//! The hosted client: the library a service links to reach the endpoints
//! of one slot, an owner and its standbys, and the steps of the program
//! `kestrike-client` over it.
//!
//! The library is this module's public surface. [`start`] takes a
//! [`Config`] and gives a [`Runtime`], the one owner of the polling thread
//! that brings the dataplane up, turns the request driver and releases in
//! order at [`Runtime::stop`]. A [`Handle`] submits gets, puts and
//! invalidates from any thread and reads one [`Completion`] for each.
//! `docs/agents/hosted-client.md` states what a service may rely on, and
//! the modules `config`, `handle`, `lock`, `runtime` and `worded` own the
//! library's invariants.
//!
//! The program is the module's second part: one start of a hosted
//! client's dataplane through [`start`]'s own path, held until the service
//! manager's stop, the request words it serves while it is up, and the
//! records a host exercise reads to show that a
//! stop and a failed start leave every hugepage free.
//!
//! Invariants of the program's steps, owned by this module:
//!
//! - WORDS: every input is a word of the command line. The one variable the
//!   program reads is the service manager's notify socket, which its `main`
//!   hands to [`run_client`]. The state directory and the mappings file are
//!   absolute paths that read no entry of a proc file system, so the unit
//!   and the steps run beside it name the same files: a path through
//!   `/proc/self` is absolute and names another directory to each
//!   process. Both directories are private: only root and the step's user,
//!   the effective user of the thread that runs the step,
//!   own and can write the state directory, the mappings' directory and
//!   every directory above them, the rule `kestrike-bind` holds its own
//!   directory to, so no other user can plant a lock, a mappings file or a
//!   record. An owner that reads as the kernel's overflow user ID is one
//!   an unmapped user may be, and is trusted for no directory and no file,
//!   root and the step's user included: a step that takes `--state` reads that ID once,
//!   holds its directories, its records and the mappings file to the one
//!   rule, and is refused where it cannot read it. Each such step opens the
//!   state directory once and reaches its
//!   records through that descriptor. The key file's path is a word of the
//!   same kind: absolute, in a directory held to the directories' rule,
//!   and read by the owner's loader of principal keys under that loader's
//!   own file rules, ahead of both locks, so a start whose key file is
//!   refused, as one that holds another principal's line or a second line,
//!   ends at 1 with no lock taken, no record removed and no count read.
//!   The refusal names a principal, a line or the rule of the file that
//!   refused it and holds no key text, and no
//!   line, record or reply of the program holds any. The word `format-set`
//!   takes no `--state`: it reads no such ID and opens no directory.
//! - COUNTS: a start reads the free hugepages of each page size ahead of
//!   its first stage (first), with everything it acquired still held
//!   (second: behind the start's return for a start that came up, on its
//!   starter's thread; on the polling thread behind the port's stop, the
//!   release's first step that stops the network function, for every
//!   other start that got behind the caller's attach, and for a start that
//!   came up where a turn's unwind began its release ahead of that read of
//!   its starter's, and at no place on that thread
//!   where that stop is not shown: the read asks the allocator, and ahead
//!   of that stop a refused allocation would end the process with the
//!   function in reach of memory), between the
//!   bring-up's finish and the arena's release (view: behind the view's
//!   drop, where the start made a view, and ahead of the arena's unmap,
//!   with every release step run but that one), and behind the
//!   release (third: behind the stop's return, or the failed start's). The
//!   starter's thread reads the first count, the second of a start that
//!   came up and the third. The polling thread of the start's runtime,
//!   which runs the stages, reads the count behind the arena's and the
//!   environment's stage, the second behind the port's stop, and the
//!   count ahead of the arena's release. The
//!   starter is inside the start's call or the stop's whenever the polling
//!   thread reads, so the reads stand in one order.
//!   A start refused ahead of the caller's attach holds no
//!   device and asks for no second count; a start refused at its arena's
//!   stage or ahead of it, and one whose release holds at the environment's
//!   finish or ahead of it, makes no reading ahead of the arena's release,
//!   and neither does one whose environment's stage refused at or behind
//!   its native initialization's call, whose network function is asked to
//!   show itself stopped behind the arena's release: the reading lists a
//!   directory, and an allocation that failed ahead of that asking would
//!   end the process with nothing asked;
//!   a start the hosted
//!   configuration's checks refuse calls no stage and reads its first and
//!   third count alone. The counts are the host's: they
//!   are evidence of this start only while no other user of hugepages
//!   takes, returns or reserves a page between the first read and the
//!   check, and only on a host whose pools hold and allow no surplus page
//!   (`surplus_hugepages` and `nr_overcommit_hugepages` of 0 for each page
//!   size the start uses, and an `nr_hugepages` that does not change in
//!   that time), since a surplus page leaves the free count where it was.
//!   The arena maps its hugepages first, so the arena count (free pages after `Stage::Arena`) minus the environment count (free pages after `Stage::Environment`) is the drop across the environment's stage, which the rule takes for the environment's share: the most the environment can keep to the process's exit, and no measurement of the pages that stay.
//!   The arena's stage maps the validated configuration's backing and populates every page of it, in pages of the words' size, so the first count less the arena count is the backing pages for that size and nothing for every other size; the end record holds the size as `page` and the pages as `backing`.
//!   One count stands between the view's drop and the arena's release: it shows the pages still out with every release step run but the arena's unmap, so a deficit that `check` reports behind the exit can be told to the arena's unmap, or to the stages ahead of it together: that reading less the second count, where the start asked for one, is what the release steps ahead of the unmap returned, and the third count less that reading is what came back from the unmap on.
//!   That reading is one observation and no bound: no status, no verdict and no `check` reads it, an unread or unasked reading changes none, and the rule still cannot tell a page the environment keeps from another stage's page within that share.
//!   The environment retains its pages until process exit, so the third count is measured while those pages are still allocated.
//!   The level equals the first count minus the environment's share.
//!   After process exit, `check` compares the host's count with the first count.
//!   The end record holds the environment's share as `share` and the first count less the third count as `stayed`, the pages still allocated after the release.
//!   It holds the reading ahead of the arena's release between `second` and `third`, as `view` for a start that made a view and as `noview` for one that made none, and `view` as `unasked` for a start whose release made no such reading; a record of this format that holds neither key, as a program that makes no such reading writes it, reads as unasked.
//! - STATUS: `serve` ends at 0 only where it reported ready, the release ran to its end, the arena count is the first count less the arena's backing pages, the third count is at or above the level and the second count is lower than the level.
//!   The backing pages are an equality and no bound: an arena's stage that takes no page of the words' size, another number of them or a page of another size fails the start, and so does a host on which a page of the arena comes from the pool's surplus, which leaves the free count where it was, or on which another process's takes and returns of pages of that size across the arena's stage leave a net change between the two reads; changes that cancel out between those reads pass unseen.
//!   For each page size, the first count bounds the arena count and the third count, and the arena count bounds the environment count and the second count, which is read with the arena still mapped; a count above its bound is a failed read and ends the start at 1.
//!   `start-fail` exits with status 0 only if startup fails at the stations stage, release completes, the arena count is the first count less the arena's backing pages, the second count is below the level, and the third count is at or above the level.
//!   `stop` requires the end record to name `serve` and match the ready record's run and first two counts.
//!   `stop` runs its words for every command line it takes and ends at 0
//!   only where they ended at 0, a whole ready record stood ahead of them
//!   and no end record did, and the end record behind them reads a
//!   `serve` that ended so, of the run that ready record named: a stop
//!   that finds no run to bind its end record to ends at 1. A ready
//!   record is whole where it holds the word `serve`, a run, both counts
//!   and `start_us`, and ends with the time of the bring-up's last stage,
//!   `us.Burst`. `check`
//!   prints `ok` true only where it held the state directory's lock,
//!   which a start keeps until its process exits, for its two reads, the
//!   host's count, read
//!   behind the end record, equals the recorded first count and the end
//!   record reads a release that ran to its end behind a start that met
//!   its own rule with the host's count as its third. `check` tries the
//!   lock once and answers at once, so its `check:running` names any
//!   holder: a start that has not exited, a concurrent `check`, another
//!   program that locks the directory, or, for a state directory `kestrike-bind`
//!   wrote, that tool's bind or release. A monitor runs one `check` at a time for one state
//!   directory. `check` renders its line under the lock and gives the
//!   lock back ahead of the line's write, so a monitor that takes none of
//!   the line holds no lock and no start beside it. The line goes out
//!   through a duplicate of standard output that `check` takes ahead of the
//!   lock, as a start takes its own: `check` ends at 1 where that
//!   duplicate, the line's write or its flush fails, as a write does on a
//!   descriptor open for reading alone, and at 0 once the line went out
//!   whole.
//! - RECORDS: a start holds the lock of its mappings' directory and the
//!   lock of its state directory, one lock where the two are one directory,
//!   and under them removes the state directory's `end` and `ready`
//!   records, in that order and durably, and behind them the socket
//!   `requests` an earlier start listened at, ahead of its first count, so a
//!   record a later step reads is that start's and a removal cut short
//!   leaves no end record alone; a start refused by a lock another holder
//!   has, or that it cannot take, leaves the records as they are. An entry
//!   `requests` that is no socket is not the start's own: the start refuses
//!   it under its locks, ahead of the removal, and leaves it and the records
//!   as they are. So it is with the socket's staging name, `requests.new`:
//!   what an earlier start left of its bind there goes, and any other entry
//!   under that name refuses the start, unchanged. Ahead of these checks,
//!   of the removal and of its sweep of the records' staging names, which
//!   removes a whole or empty file at `ready.tmp` or `end.tmp`, a start
//!   reads the state directory's end record under its locks, as `check`
//!   and `stop` read it. A whole end record whose release held is the
//!   durable word of an unresolved stop. A start that parked behind its
//!   attempt at that record prints no `END` line, and the one notice it
//!   attempts names no run and no stage, so the record is the one word
//!   such a start leaves that names the run and the stage. A start that
//!   reads such a record is refused with one line that names the record's
//!   run and the stage, and the `end` record, the `ready` record and
//!   their staged files stand as they are. So no start removes an end
//!   record that its read takes as whole and that names a held release,
//!   and such a record stands until a person removes it. The locks the
//!   refused start took ahead of the read can have made the lock file or
//!   set its mode, and their acquisition swept the bind's staging names,
//!   as for every start. A start whose read of the end record fails for
//!   another cause than the entry's absence, as it does over a symbolic
//!   link under that name, cannot tell whether that record names a held
//!   release. It is refused as well, under its locks and ahead of the
//!   sweep and the removal, with one line that holds the read's error,
//!   and both records and their staged files stand: a start begins there
//!   once the record reads or is gone.
//!   No other reading refuses: an end record that
//!   reads as none, no end record, a whole one whose release ran to its
//!   end and a `ready` record with no end record go on to the sweep and
//!   the removal. The read is of the published record alone, so a start
//!   still sweeps a whole staged end record, whatever its `held` reads.
//!   A start
//!   waits up to `LOCK_WAIT` for the state directory's lock, which a
//!   `check` beside it holds for one read, and is refused where another
//!   holder makes a try fail with `WouldBlock` and `LOCK_WAIT` has elapsed
//!   since the first try began; a mappings' directory
//!   that is another directory has a lock no `check` and no `stop` takes,
//!   and a start that finds it held is refused at once. Both
//!   records of one start hold its `run`, a value no other start has. A
//!   record is written through the crate's record writer: staged, synced
//!   and renamed, so the state directory holds `ready`, `end`, their
//!   staging names `ready.tmp` and `end.tmp`, and the lock's `bind.lock`.
//!   A reader takes only a record the writer can have made: a regular file
//!   that root or the step's user owns and no other user can write,
//!   each key once, each count as the writer spells it, each pair ended
//!   by the writer's line feed, the last among them, and a verdict
//!   that agrees with the record's own facts, its page size and backing
//!   pages among them, and no backing of zero pages, which no valid
//!   configuration gives, or of more bytes than the largest extent the
//!   arena's validator takes. An end record's verdict is
//!   its last pair, so a record cut at a pair's end holds none, and one
//!   cut inside a pair, its last line feed alone included, does not end
//!   as the writer ends it: each reads as no
//!   record. An end record that holds neither key of the reading ahead of
//!   the arena's release is taken: a writer of this format that makes no
//!   such reading leaves it, and it reads as unasked; one that holds both
//!   keys is none. No step judges the stages' times, which are for the record's
//!   reader. The mappings file is held to the same rule of owner and
//!   mode, on the descriptor its bytes are read from, and the inventory
//!   it decodes to is held to a client's: it records the client's network
//!   interface and no storage controller, so a start refuses an owner's
//!   inventory ahead of its first count. The program holds both
//!   locks to its process's exit. It gives its start's runtime the
//!   mappings it read under them and, with them, the lock of their
//!   directory, which is the polling thread's from there on: the owner
//!   lock stays on one thread at a time. The starter keeps a share of that
//!   lock, so the process holds it whatever the polling thread gives
//!   back, and a handle of its own of the state directory for its
//!   records. The names of the bring-up's stages and release
//!   stages are part of the format: `failed`, `held` and the `us.` keys
//!   spell them. `failed` also spells the three stages the hosted start
//!   adds around the bring-up's own, `Thread`, `Memory` and `Driver`, and
//!   reads `unstarted` for a start that reached no stage, one the hosted
//!   configuration's checks refused among them; an arena the words give no
//!   valid configuration reads the arena's stage. A served start that
//!   came up and whose service of the request words then failed reads
//!   `Service` there beside `ready=true`: ready is a fact of the start's
//!   history, and the verdict is held to both. `start_us` runs from
//!   behind the first count to the end of the bring-up's last stage, and so
//!   holds the configuration's checks, the table's allocation, the
//!   polling thread's start, the function's claim and the mark's read and
//!   lay, with the lay's two syncs, ahead of the first stage; no `us.` key
//!   holds them.
//! - MARK: a start is refused in a boot in which an earlier start left a
//!   network function in reach of memory. The record is the mark of the
//!   boot, the entry `cell-unstopped` of the mappings' directory, which
//!   holds a boot's ID and which the owner lock's three methods read, lay
//!   and lift (`crate::bind`'s `BootMarkRefusal` names each refusal). It
//!   stands in the mappings' directory, so it binds every start that
//!   names that directory, whatever state directory the start names. A
//!   start reads it in its admission, under both locks and ahead of the
//!   sweep of staged records, the removal of the earlier run's records,
//!   the guard and the first count. The read of the state directory's
//!   end record stands ahead of it and removes nothing, so a start that
//!   either read refuses has removed no record and no mark. A mark that
//!   holds the running boot's ID refuses the start,
//!   and so do a mark that holds no boot's ID and any mark on a host
//!   whose boot ID is malformed or does not read: the start ends at 1
//!   with a line that names the reboot, removes no record, reads no
//!   count, calls no stage, keeps the mark and gives both locks back. A
//!   mark that holds the well-formed ID of another boot is stale, and
//!   the admission removes it. An entry that a removal of the mark left
//!   at a process's name, `cell-unstopped.<pid>.aside`, is judged as the
//!   mark is: it refuses the start the same way unless it is stale, and
//!   a stale one stays where it stands. A listing of the mappings'
//!   directory that fails behind the lock refuses the start as well, by
//!   a line that names the listing and no reboot, and so does an entry
//!   at the mark's name or at a process's name that is no regular file,
//!   does not read or is not held by the directory's mount (it stands on
//!   another mount, the kernel gives no mount ID for it, or its mount
//!   does not read), by a line that names the entry's read and no
//!   reboot. No word of the
//!   program lifts a mark of the running boot: the reboot is the
//!   operator's act. The start's
//!   polling thread reads the mark again and lays the start's own ahead
//!   of the arena's stage, on every host, whatever `--no-iommu` reads,
//!   and lifts it only behind a release that ran to its end with no
//!   network function in reach, as the runtime's THE BOOT IS MARKED
//!   AHEAD OF THE ARENA states. A start that cannot lay its mark ends
//!   unstarted, at 1. A park, an end by a signal, a held release and an
//!   unwind each leave the mark. A lift that fails can leave it too, at
//!   its name or at the name its removal took the entry aside to: the
//!   start then ends at 1 with a line that names the reboot, behind an
//!   end record that reads the release as it ran and holds no word of
//!   the mark, so `stop` and `check` answer from that record as they do
//!   behind a lifted mark.
//! - SIGNAL: a start holds SIGTERM through `Serving` from ahead of its
//!   first count until its end line is written or its wait for that line
//!   has ended, on its starter's thread, so the service manager's
//!   stop ends the starter's service of its request words, behind the step
//!   under way, the starter stops its runtime, and the
//!   one release path runs on the runtime's polling thread. The guard stands
//!   behind the locks: a stop that arrives ahead of it, and behind the
//!   start's own set of SIGTERM's action, ends the process by
//!   the signal, with no count read and no record written, and the kernel
//!   gives back a lock the process held; a stop inside the wait for the
//!   state directory's lock finds the records as the start found them.
//!   A start sets SIGTERM to its default action and opens it ahead of its
//!   first lock and behind the parse of its words, so from there on this
//!   holds whatever disposition and mask of SIGTERM the process was
//!   started with. Two stops ahead of the guard are lost, and end nothing.
//!   One reaches a start that was launched with SIGTERM ignored while it
//!   still parses its words, ahead of that set: the kernel discards it.
//!   The other reaches a start that is the first process of its PID
//!   namespace: the kernel sends that process no signal whose action is
//!   the default, so no stop ahead of the guard ends it. Each such start
//!   goes on to its guard, and a stop behind the guard reaches its
//!   handler. The action is the process's: a start
//!   sets it only under the claim its guard later holds, so a second
//!   start in a process where a start's guard stands is refused at once,
//!   ahead of the change and of every lock, and takes no live start's
//!   handler away.
//!   The polling thread of the start's runtime holds the port, runs the
//!   stages and the release, and writes one record alone: the
//!   end record of a start that is contained where it did not come up,
//!   named below. It writes no line but the lines of its park. The
//!   starter's thread publishes every other record, and the release and the end
//!   record's publication stand inside a bound that no reader of the
//!   start's two output streams can extend: each wait of the starter on a
//!   stream is bounded, and so is the one wait on the error stream that a
//!   refused environment stage, or else the release's finish, makes for
//!   the native libraries' queued lines: at most `SAID`, where the polling
//!   thread polls no port.
//!   Between its first stage and its end record's
//!   publication a start writes no line on the error stream, the kept
//!   log of a start asked to contain apart, which is named below, and
//!   the park's line of the starter of a start that is contained where it
//!   did not come up, which that starter can attempt ahead of the
//!   record's first step; its one
//!   line on the output stream there, the ready line of a `serve`, goes
//!   out with its flush on a helper thread that the start waits on for at
//!   most `TOLD`. A line that did not go out whole in that time, by the
//!   clock of the helper thread that wrote it, leaves
//!   ready unreported: the start tells the service manager nothing, waits
//!   for no stop and stops its runtime. A line that went out in that time
//!   and whose result the starter's wait did not take leaves ready
//!   unreported the same way. The notify behind a line that went out
//!   waits at most `TOLD` too, so the two waits keep the starter from
//!   its service of the request words, or from the stop of its runtime, for at most twice
//!   `TOLD` behind the ready record's publication. Behind the end
//!   record's publication the start's lines for the error stream and its
//!   end line go out on one helper thread, which the start waits on for at
//!   most `SAID`. If the wait expires while the helper is writing, the
//!   helper continues: it can still write all or part of a line if its
//!   reader accepts it before process exit. The start keeps its status in
//!   either case, and the wait holds the process and its locks for at most
//!   `SAID`. The
//!   environment's native log of its initialization goes out there too,
//!   ahead of the start's own lines: the start has its environment stage
//!   keep that log in place of the stage's echo of it, so that it stands
//!   with the start's own lines, behind the end record. A start whose supervisor is asked to
//!   contain publishes no end record and none of the lines behind it. Its
//!   supervisor writes that log itself ahead of its park, through a
//!   handle of the error stream of its own: line by line on a helper
//!   thread that the asking thread waits on for at most `SAID`, and the
//!   park follows whatever the write did. The supervisor makes that
//!   helper where it is built, ahead of every stage of the start, and
//!   nothing is allocated between the request to contain and the park,
//!   on the asking thread or on the helper: a refused allocation ends a
//!   Rust process, and the park is there to keep this one and the memory
//!   its device may still reach. So a contained start's log goes
//!   out whole, cut or not at all inside that bound, and the park, the
//!   missing end record and the held locks are the same in each case. The
//!   helper begins no line past the bound; the one line it was inside at
//!   the bound can go out behind the park's notice, or between two parts
//!   of that notice, where the stream takes
//!   it later. The
//!   log goes out once: the stages and the supervisor share its one slot,
//!   and the one that takes it first writes it.
//!   The runtime reports containment before the supervisor parks. The start or the stop
//!   returns contained, with no release, and the starter answers a loaded
//!   stop with the contained reply and parks for good in place of ending,
//!   with the process's memory and its locks; a starter whose unwind
//!   drops its runtime behind the containment is parked by that drop, with no reply. A start that ends at or
//!   behind its environment's native initialization with no stop of its
//!   port proven, a served start's stop and a refused start alike, has
//!   its function shown stopped on its polling thread: its bus mastering
//!   cleared and read back where the start is shown to control the
//!   function, and read, with nothing written, where it is not, and
//!   behind either no request of the function's own pending. A start
//!   that its registration or its port's attach refuses, or whose
//!   environment a refused page hold left live and not ready, is asked for
//!   that inside its release, ahead of everything the release gives
//!   back, and behind it for the function's reset through the port that
//!   holds it, read back: where either is not shown, and so where no port
//!   of its environment holds the function, whatever its register reads,
//!   its release is held
//!   at the port's
//!   stop; every other end is
//!   asked where the bring-up's call returns or unwinds. Where
//!   that is not shown, a start that came up makes its attempt at its
//!   end record, as a start that returns writes it, and
//!   then parks its starter for good in place of ending, whether or not
//!   the publication succeeded; a start whose bring-up's call unwound
//!   parks its starter with no attempt at that record; and a start that
//!   did not come up is contained, with its polling thread parked behind
//!   its own attempt at the end record. That attempt asks the allocator
//!   for nothing, since a refused allocation ends the process and the
//!   device may still reach memory the process hands back at its exit.
//!   Whatever the record asks of the allocator it asks ahead of the
//!   start's first stage, and so ahead of the environment's probe: room
//!   for one record and a descriptor of the state directory. From the
//!   probe on the start takes nothing for it, and the polling thread
//!   writes the record into that room from the counts its observer
//!   holds, the stage that refused, the stage its release is held at and
//!   the stages' times, and publishes it by the record writer's form
//!   that copies no name ([`set_aside`]). THE CONTAINMENT'S NOTICE IS NO
//!   LINE: the notice is the runtime's word to the thread that waits on
//!   the start, and no operator sees it. The polling thread gives it
//!   ahead of the record's first step, so the starter has its answer
//!   and attempts the line of its own park whatever a step of the record
//!   does, and the polling thread attempts its park's line only behind
//!   the record's last step. So the starter's line in a journal shows
//!   neither a record published nor one missing: it can stand ahead of
//!   the record's first step, while the polling thread waits in a step,
//!   and behind the record's rename. What an attempt at the record leaves has
//!   four parts, where no other actor changes the state directory's
//!   entries meanwhile. Confirmed is a record that a look showed under
//!   its name and whose directory's sync answered.
//!   Visible is a whole record under the record's name from its rename
//!   on, also where a later step failed, and the admission of a later
//!   start reads it. Durable is only what the directory's sync answered
//!   for: a record that is visible and not confirmed need not outlast a
//!   crash of the host. A step that failed ahead of the rename leaves the
//!   record's name as it stood, and can leave the staging file, which
//!   the write unlinks, in one attempt, where a look shows that the
//!   staging name links it. And the custody is the same in each: the thread parks,
//!   and the process stays with its memory, its locks and the mark of
//!   the boot. A start whose state directory gave no second descriptor
//!   ahead of its stages attempts no record. The record
//!   names `failed` and `held` as a start that returns names them, reads
//!   `ready=false`, `third=unread` and `ok=false`, and is the one word
//!   such a start leaves that names its run and its stages. A contained
//!   start writes none
//!   of the lines behind the record, and keeps its memory and its
//!   locks, so a `check` beside it reads `check:running`. These bounds
//!   cover the lines this module writes for a start under its guard. A
//!   log line of a native library is no line of this module: it goes to
//!   the environment's destination for those lines, which takes it
//!   without a wait and writes it on a thread of its own, so no thread of
//!   a start waits on the error stream's reader for it beyond the one
//!   bounded wait named above. A start
//!   ignores SIGXFSZ from ahead of its streams and locks, so a write of a
//!   line or a record that meets the process's file size limit fails as
//!   a write and ends no start by a signal. The helper threads write
//!   five kinds of line: for a guarded start, the ready line and the last
//!   lines; the retained native log for a start with requested
//!   containment; usage output for refused words; and the diagnostic of a
//!   start whose hard core limit stays at zero. Each helper
//!   blocks SIGXFSZ, SIGPIPE and SIGTTOU on itself ahead of
//!   its first write and for its life, whatever dispositions the
//!   process has: such a line to a pipe whose reader closed fails as a
//!   write, and such a line of a background job goes to its terminal
//!   under the terminal's `TOSTOP`, because the writing helper blocks SIGTTOU.
//!   A helper that could not block the three writes nothing, and its
//!   line counts as one that did not go out: for the ready line, a ready
//!   that went unreported. The polling thread of a start blocks the same
//!   three on itself as the first act of its body (`spawn` of
//!   `hosted/runtime.rs`) and for its life, so what that thread writes to
//!   the process's streams stops or ends no thread of the process either:
//!   the native log of the port driver's reset, in a recovery of the port
//!   in place, and a line a native library writes on it. A polling thread
//!   that could not block the three runs nothing, and its start is
//!   refused at its `Thread` stage. A `check`, and a step whose
//!   words are refused, block SIGXFSZ on the calling thread ahead of what
//!   they write and leave it blocked, so the line of a `check` and the
//!   usage of refused words fail as a write at that limit too, and the
//!   step ends at 1 or at 2. The usage of refused words is a best effort
//!   as a start's last lines are: a helper thread, which blocks the three
//!   signals on itself ahead of its write as those lines' helper does,
//!   writes it through a duplicate of the error
//!   stream, and the step waits on it for at most `SAID`. If the wait
//!   expires while that helper is writing, the helper continues: it can
//!   still write all or part of the usage if its reader accepts it before
//!   process exit. The step keeps its exit status in either case, as it
//!   does where the helper could not block the three and wrote nothing. A `format-set` ignores
//!   SIGXFSZ ahead of its set and leaves it ignored, so a set at that
//!   limit fails as a write and the step ends at 2. A `stop` that runs keeps the disposition and
//!   the mask it was started with, which its words inherit.
//!   `complained` sends pre-guard start refusals and `check` reasons to a helper thread. The step waits at most `SAID` for the helper.
//!   In test builds, `complained` calls `complain` on the calling thread for each line, including usage.
//!   Like usage output, the zero-limit diagnostic is best effort. A helper
//!   thread writes the diagnostic through a duplicate of the error stream
//!   before the start uses its streams and locks. The start waits for the
//!   helper for at most `SAID` and then goes on.
//!
//! A start is a hosted client's start: `serve` and `start-fail` call the
//! runtime's start over the native stages and hold its [`Runtime`], a
//! served start ends in [`Runtime::stop`], and the program has no other
//! way to start. The start's clients are the words' own, `Start::hosted`:
//! one for each owner the `--peer` words name, the shard's owner alone or
//! that owner and its standby, each under the `--endpoint` word given for
//! its peer, in one slot that lists them in the words' order, so the
//! slot's requests follow the shard's route from one owner to the other
//! with no new start. The principal is a word, the key
//! comes from the words' key file through the owner's loader of principal
//! keys, with the principal as that loader's one peer, and the key's epoch
//! is the loader's, each one value for every owner; the program holds no
//! key, no principal and no epoch of
//! its own. Its rig over the process's native stages lends the clients'
//! driver the port's transport, so the driver of a served start attempts a
//! session with each owner by itself, at the start and again inside the
//! session policy's backoff while that owner does not answer, and the start
//! serves the request words of the `words` module, on its
//! starter's thread, from behind its ready line until the service
//! manager's stop or the word `loaded-stop`: each is a line over a socket
//! of the state directory, and each but `status`, which reads back the
//! facts the steps left, a call of the runtime's public handle. A
//! `start-fail` takes the same words, reads the same key file and builds
//! the same clients, and fails at its stations ahead of any session, so it
//! sends nothing and listens on no socket. Asked to contain,
//! the start's supervisor writes the environment's kept native log on the
//! error stream, inside the bound SIGNAL gives that write, and then parks
//! the asking thread, the polling thread or
//! a watchdog's own, with the process's memory held. The runtime tells the
//! containment ahead of that park, so the starter's start or stop returns
//! contained, and the starter then parks for good, with no end record;
//! a start that came up and ended with no stop of its port proven and
//! whose network
//! function was not shown stopped, its bus mastering off and no request
//! of its own pending, parks its starter
//! the same way, behind its attempt at its end record, whether or not
//! that attempt published the record; one whose polling thread unwound
//! inside its bring-up parks its starter with no attempt at that record;
//! and one that did not come up is contained as above, by its polling
//! thread, which attempts the start's end record behind the
//! containment's notice to the starter and ahead of its own park, with
//! nothing asked of the allocator.
//! The cases run the same steps over scripted stages, built on the polling
//! thread, whose rig lends a transport no datagram crosses, and a scripted
//! count reader.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::fs::File;
use std::io::Write;
use std::net::Ipv4Addr;
use std::os::fd::AsFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::{JoinHandle, Thread};
use std::time::{Duration, Instant};

use kept_threads::{Kept, forget_payload};

use super::bringup::{self, DataplaneConfig, KeptLog, Native, ReleaseReport, ReleaseStage, Stages};
use super::dataplane::DataplaneError;
use super::dma::DmaPolicy;
use super::env::{Environment, Reservation};
use super::watchdog::Supervisor;
use super::write_signals_blocked;
use crate::bind::{
    Alias, BootMarkRefusal, HeldDirectory, Host, LOCK_NAME, MAPPINGS_NAME, Mappings, MappingsError,
    Misplaced, OtherDirectory, OwnerLock, Trusted,
};
use crate::host::config::FileError;
use crate::host::keys::{KeysError, PrincipalKeys};
use crate::net::driver::INVALIDATED_INBOX;
use crate::net::serving::Serving;
use crate::net::{
    CONFIRM_REPEATS, Caps, ClientConfig, FetchConfig, GET_WINDOW, KeyError, UploadConfig,
};
use crate::storage::device::connect::{file_size_signal_blocked, hold_once};
use crate::storage::{
    BufferConfig, HugepageSize, LinuxPlatform, NodeMask, Platform, PoolKind, PoolSpec,
};

pub mod boundary;
mod config;
#[cfg(all(test, not(loom)))]
mod config_tests;
mod contained;
mod handle;
#[cfg(all(test, not(loom)))]
mod handle_tests;
#[cfg(all(test, not(loom)))]
mod hardware_tests;
mod lock;
#[cfg(all(test, not(loom)))]
mod lock_tests;
pub(super) mod runtime;
#[cfg(all(test, not(loom)))]
mod runtime_tests;
mod set_aside;
#[cfg(all(test, not(loom)))]
mod set_aside_tests;
pub(crate) mod trust;
mod worded;
#[cfg(all(test, not(loom)))]
mod worded_tests;
mod words;
#[cfg(test)]
pub(crate) use words::ACCEPTS;

pub use config::{
    Config, ConfigError, Controller, Dataplane, KeyFunction, PrincipalKey, Slot, Supervision,
};
pub use handle::{
    Completion, Counters, Handle, Lent, Outcome, PeerRow, Refusal, Refused, Rekeyed, Submitted,
    Taken, Ticket,
};
pub use runtime::{
    Failure, OUTSTANDING_PERIOD_US, PORT_READ_INTERVAL_US, Runtime, Stage, StageRefusal,
    StartError, StopReport, start,
};
use runtime::{Observer, Rig, Wire};
use set_aside::SetAside;
#[cfg(test)]
pub(crate) use trust::{UNFOLLOWED, WALKED};
use trust::{client_record, elsewhere, held_by, owned, pinned, private, trust, two_mounts};

/// The usage line of every refused command line.
pub(crate) const USAGE: &str = "usage: kestrike-client serve|start-fail --state <dir> --mappings <bind dir>/mappings --peer <IPv4>:<port> [--peer <IPv4>:<port>] --shard <number> --principal <n> --endpoint <n> [--endpoint <n>] --key-file <file> --slots <n> --idle-sleep-us <n> --pool <kind>:<count>x<bytes>... --page 2M|1G --node <n> --reserve <buffers> --descriptors <count> --batch <datagrams> --port <UDP port> --hugepage-dir <dir> --engine-bytes <bytes> --recovery-ms <n> --teardown-ms <n> --no-iommu allowed|refused\n       kestrike-client stop --state <dir> -- <words>\n       kestrike-client check --state <dir>\n       kestrike-client fill|get|miss --state <dir> --seed <n> --limit-ms <n>\n       kestrike-client put --state <dir> --seed <n> --cycle <n> --place <n> --limit-ms <n>\n       kestrike-client concurrent-gets --state <dir> --seed <n> --threads <n> --gets <n> --limit-ms <n>\n       kestrike-client loaded-stop --state <dir> --seed <n> --gets <n> --limit-ms <n>\n       kestrike-client status --state <dir>\n       kestrike-client check requests --state <dir> --seed <n> --cycle <n> --threads <n> --gets <n> [--arm control|restart|takeover]\n       kestrike-client --version\n       kestrike-client format-set\n       --state and --mappings take absolute paths that read no entry of a proc file system, and --key-file an absolute path in a directory that reads none; <bind dir> is the directory kestrike-bind wrote; <file> holds the one line <principal>=<64 hexadecimal digits>; <kind> is packet-receive, packet-header, read-response, receive-write, maintenance or reservation; --endpoint is given once for each --peer, twice at the most, each for the --peer of the same place; --slots caps each client's requests in flight and declares no slot of the driver's table, which --shard alone names; --batch takes at most 65535, and --recovery-ms and --teardown-ms each 1000 to 86400000; a number is decimal digits with no sign and no leading zero, and 0 for zero; --threads takes 1 to 8, --gets of concurrent-gets and of check requests no fewer than --threads, --gets of loaded-stop 1 to 7 and, with its put, no more than the session's slot cap, and --place 0 to 154; --arm names the owner change the checked run went through, and a check requests without it is a control's; --version or -V ahead of -- prints the build's revision and formats, and a word behind -- belongs to the stop's command";

/// The refusal of a first word that names no step.
const STEPS: &str = "the first word is serve, stop, start-fail, check, fill, put, get, miss, concurrent-gets, status, loaded-stop or format-set";
/// The kernel's directory of hugepage pools, one entry for each page size.
const HUGEPAGES: &str = "/sys/kernel/mm/hugepages";
/// The kernel's source of a fresh identity at each read.
const RUN: &str = "/proc/sys/kernel/random/uuid";
/// One read of [`RUN`] gives 37 bytes: 32 hexadecimal digits, four hyphens
/// and one line feed.
const RUN_BYTES: u64 = 37;
/// The record a `serve` publishes when it reports ready.
const READY: &str = "ready";
/// The record a start publishes behind its release.
const END: &str = "end";
/// The record format both records open with.
const FORMAT: &str = "1";
/// The bytes a record holds at most.
const RECORD_BYTES: u64 = 1 << 16;
const RECORDS: [crate::bind::Family<'static>; 2] = [
    crate::bind::Family {
        names: &|name| name == READY.as_bytes(),
        bound: RECORD_BYTES,
        whole: &|_, file| {
            Ok(staged_pairs(file)?.is_some_and(|(pairs, last)| served(&pairs, &last).is_some()))
        },
    },
    crate::bind::Family {
        names: &|name| name == END.as_bytes(),
        bound: RECORD_BYTES,
        whole: &|_, file| {
            Ok(staged_pairs(file)?.is_some_and(|(pairs, last)| End::of(&pairs, &last).is_ok()))
        },
    },
];

pub(crate) fn state_record(name: &[u8]) -> bool {
    RECORDS.iter().any(|family| (family.names)(name))
}

fn staged_pairs(
    file: &std::fs::File,
) -> std::io::Result<Option<(BTreeMap<String, String>, String)>> {
    let bytes = Mappings::read_opened(file, RECORD_BYTES, |_| true)?;
    Ok(String::from_utf8(bytes)
        .ok()
        .and_then(|text| Record::pairs(&text).ok()))
}
/// How long a served start waits between two looks for a request word's
/// connection, each behind a read of the stop request.
const TURN: Duration = Duration::from_millis(50);
/// How long the ready datagram waits on a notify socket that takes none,
/// how long a served start waits on an output stream that does not
/// take its ready line whole, how long a line of the request words'
/// channel has to leave whole, and how long a connection has, from its
/// accept, to send its frame whole.
const TOLD: Duration = Duration::from_secs(2);
/// How long a start waits, behind its end record's publication, on the
/// streams that take its last lines, how long a step whose words are
/// refused waits on the error stream that takes its usage, and how long a
/// `check` and a start refused ahead of its guard wait on the error stream
/// that takes their lines: the time the
/// environment gives the native libraries' last lines as well, and one
/// value for all of them. For a start
/// asked to contain it is both bounds of the write of the kept native log
/// ahead of the park ([`Logged::write_log`]): how long the asking thread
/// waits on that write, and the point past which the write begins no
/// further line; a line begun inside it can still go out later.
const SAID: Duration = super::log::LAST_LINES;
/// The program's name, which opens each of its lines on the error stream.
const PROGRAM: &str = "kestrike-client";
/// How long a start waits for the state directory's lock while another
/// holder has it. A `check` holds that lock for the read of one record and
/// one count, so a start that begins beside one finds the lock free well
/// inside this bound.
const LOCK_WAIT: Duration = Duration::from_secs(2);
/// How long a waiting start pauses between two tries of that lock.
const LOCK_TURN: Duration = Duration::from_millis(10);
/// The record value of an arena's backing where the words give the arena no
/// valid configuration.
const UNBACKED: &str = "none";
/// The retry time of the program's client for its uploads, with the
/// resends of an upload's frame, and its retry time for the handshake,
/// each time in microseconds.
pub(crate) const UPLOAD_RETRY_US: u64 = FetchConfig::DEFAULT_RETRY_US;
pub(crate) const UPLOAD_ATTEMPTS: u32 = 20;
const BOOTSTRAP_RETRY_US: u64 = 5_000;
/// The bootstrap resends of the program's client: the engine's CONFIRM
/// repeats and two more, so an opening sends a fresh HELLO behind them.
const BOOTSTRAP_ATTEMPTS: u32 = CONFIRM_REPEATS + 2;
/// The session policy of the program's client, in microseconds: the
/// backoff ceiling at four of the client's opening times, its bootstrap
/// resends and one more each [`BOOTSTRAP_RETRY_US`] apart.
const BACKOFF_CEILING_US: u64 = 4 * (BOOTSTRAP_ATTEMPTS as u64 + 1) * BOOTSTRAP_RETRY_US;
pub(crate) const SILENCE_FLOOR_US: u64 = 150_000;

/// The words a start takes.
pub(crate) const START_WORDS: [&str; 21] = [
    "--state",
    "--mappings",
    "--peer",
    "--shard",
    "--principal",
    "--endpoint",
    "--key-file",
    "--slots",
    "--idle-sleep-us",
    "--pool",
    "--page",
    "--node",
    "--reserve",
    "--descriptors",
    "--batch",
    "--port",
    "--hugepage-dir",
    "--engine-bytes",
    "--recovery-ms",
    "--teardown-ms",
    "--no-iommu",
];

/// `KINDS` maps `--pool` names to `PoolKind` values.
const KINDS: [(&str, PoolKind); 6] = [
    ("read-response", PoolKind::ReadResponse),
    ("receive-write", PoolKind::ReceiveWrite),
    ("maintenance", PoolKind::Maintenance),
    ("packet-receive", PoolKind::PacketReceive),
    ("packet-header", PoolKind::PacketHeader),
    ("reservation", PoolKind::Reservation),
];

/// Which start a step is, by its first word, which its end record holds too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Serve,
    /// A start one of whose peers has no recorded next hop.
    StartFail,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Self::Serve => "serve",
            Self::StartFail => "start-fail",
        }
    }

    fn of(word: &str) -> Option<Self> {
        [Self::Serve, Self::StartFail]
            .into_iter()
            .find(|kind| kind.word() == word)
    }
}

/// One step of the program, by its first word.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a process parses one step and moves it once"
)]
pub(crate) enum Step {
    Start(Kind, Start),
    /// The service manager's stop of the unit, as `program` with
    /// `arguments`, for the client `state` addresses.
    Stop {
        state: PathBuf,
        program: OsString,
        arguments: Vec<OsString>,
    },
    Check {
        state: PathBuf,
    },
    /// A request word: `line`, the step and its words, goes to the service
    /// that listens in `state`, and the step exits by the reply.
    Ask {
        state: PathBuf,
        ask: words::Ask,
        line: String,
    },
    /// `check requests`: the facts of the service that listens in `state`,
    /// held to what `seed` and `cycle` give and, for the owners of its last
    /// two puts, to the owner change `arm` names.
    CheckRequests {
        state: PathBuf,
        seed: u32,
        cycle: u32,
        threads: u32,
        gets: u32,
        arm: words::Arm,
    },
    /// The word `format-set`: the format set the program's build declares, which names no client and reads
    /// no state directory.
    FormatSet,
}

/// What a start's words give: the client's state directory, the mappings
/// file, the owners its one slot lists, each by a peer and an endpoint
/// identifier, the shard that slot declares, the client's identity, every
/// field of the dataplane's
/// configuration and the engine budget's limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Start {
    pub state: PathBuf,
    /// The `mappings` file of the directory `kestrike-bind` wrote.
    pub mappings: PathBuf,
    /// The owners the client's one slot lists, each by its address and its
    /// base port, in the order of the `--peer` words: the shard's owner
    /// alone, or that owner and its standby. The slot's requests are
    /// offered to the first one first, and the shard's route says which of
    /// the two serves.
    pub peers: Vec<(Ipv4Addr, u16)>,
    /// The shard number the client's one slot declares. The words' grammar
    /// takes any number; the configuration's checks refuse zero, which is no
    /// shard number.
    pub shard: u32,
    /// The principal the client authenticates as at every owner, and the
    /// one peer the key file's loader is given.
    pub principal: u32,
    /// Each owner endpoint's identifier, which every tag's domain of the
    /// session with that owner names, in the order of the `--endpoint`
    /// words: the first is the first peer's. The words' reader takes one or
    /// two, and the configuration's checks refuse another count than the
    /// peers'.
    pub endpoints: Vec<u32>,
    /// The file that holds the principal's one line, in the owner's key-file
    /// form.
    pub key_file: PathBuf,
    /// The request-slot cap of the client at each owner, met against that
    /// owner's at bootstrap.
    pub slots: u32,
    /// The polling thread's idle sleep, in microseconds; zero is the
    /// product's value.
    pub idle_sleep_us: u64,
    pub pools: Vec<PoolSpec>,
    pub page: HugepageSize,
    pub nodes: NodeMask,
    pub reserve: u32,
    pub descriptors: u32,
    pub batch: usize,
    pub port: u16,
    pub hugepage_dir: PathBuf,
    /// The bytes the start may charge. The configuration's checks hold the
    /// whole of what the start charges against it ahead of every stage, by
    /// the hosted configuration's own sum: a budget short of any part is
    /// refused as the configuration's, naming the first part past it, with
    /// no stage called and no release to run, and the end record's `failed`
    /// reads `unstarted`. The first charge is the entries of the start's
    /// completion table, each its buffer, its record and its waiter, which
    /// those checks debit. Behind it come the arena's page-rounded
    /// hugepage backing and its pool records, then the heap state
    /// the pools, the wire, the station table and the burst retain, and
    /// behind the stages the polling side's storage, the routes and the
    /// driver, once, and for each owner the program's own client there: its
    /// release board, its source slots, its request table and the engine
    /// client's own tables.
    /// Each stage keeps its own charge behind the check. It
    /// bounds neither DPDK's own hugepage use nor uncharged allocations.
    pub budget: usize,
    pub recovery: Duration,
    pub teardown: Duration,
    pub dma: DmaPolicy,
}

impl Start {
    /// The pages of the words' size that the arena's stage maps: the
    /// validated configuration's backing length over the page's bytes, which
    /// divide it. `None` for words that give the arena no valid
    /// configuration, which the bring-up refuses ahead of every stage.
    pub(crate) fn backing(&self) -> Option<u64> {
        let arena = self.config().arena.validate().ok()?;
        u64::try_from(arena.backing_len() / arena.hugepage().bytes()).ok()
    }

    /// The dataplane's configuration. The receive ring's bound is the count
    /// of the packet receive pool, zero where the words name none.
    pub(crate) fn config(&self) -> DataplaneConfig<'_> {
        let receive = |pool: &&PoolSpec| pool.kind == PoolKind::PacketReceive;
        DataplaneConfig {
            arena: BufferConfig {
                hugepage: self.page,
                nodes: self.nodes,
                pools: &self.pools,
            },
            receive: self.pools.iter().find(receive).map_or(0, |pool| pool.count),
            reserve: self.reserve,
            descriptors: self.descriptors,
            batch: self.batch,
            port: self.port,
            hugepage_dir: &self.hugepage_dir,
            dma: self.dma,
            recovery: self.recovery,
            teardown: self.teardown,
            peers: &self.peers,
        }
    }

    /// The hosted client's configuration of these words under `credential`,
    /// the key file's key and its epoch: the words' principal for the
    /// runtime, one client for each of the words' endpoint identifiers, in
    /// their order, each under its identifier, the words' principal and the
    /// words' slots and alike in every other value, one slot that lists
    /// those clients from 0 under the
    /// words' shard number, and the program's own values for what the words
    /// do not give. The words' peers stand in their own order, so client
    /// `i` speaks to peer `i`; words whose peers and identifiers differ in
    /// count are the configuration's checks' to refuse.
    /// The program's values are a window of [`GET_WINDOW`] fragments with as many fetch
    /// boxes for each slot, the engine's two defaults by name for the fetch
    /// ladder, the program's retry times, a batch of the dataplane's, held
    /// under the words' reserve, above which the engine's client refuses a
    /// batch whatever the device's ring, and under the request driver's
    /// bound, a table of [`words::ENTRIES`] entries, or of the words' slots
    /// where they are more,
    /// whose caps hold the largest object of the request words' fill set,
    /// and the program's own session policy. The words' budget is the limit
    /// of the start's one budget.
    pub(crate) fn hosted(&self, credential: &Credential) -> Config {
        let batch = u32::try_from(self.batch).unwrap_or(u32::MAX);
        let client = |&endpoint: &u32| ClientConfig {
            endpoint,
            principal: self.principal,
            caps: Caps {
                slots: self.slots,
                window: GET_WINDOW,
            },
            fetch: FetchConfig {
                retry_us: FetchConfig::DEFAULT_RETRY_US,
                attempts: FetchConfig::DEFAULT_ATTEMPTS,
                window: GET_WINDOW,
                boxes: self.slots.saturating_mul(GET_WINDOW),
            },
            upload: UploadConfig {
                retry_us: UPLOAD_RETRY_US,
                attempts: UPLOAD_ATTEMPTS,
            },
            bootstrap_retry_us: BOOTSTRAP_RETRY_US,
            bootstrap_attempts: BOOTSTRAP_ATTEMPTS,
            batch: batch.min(self.reserve).min(INVALIDATED_INBOX),
        };
        Config {
            dataplane: Dataplane {
                pools: self.pools.clone(),
                page: self.page,
                nodes: self.nodes,
                reserve: self.reserve,
                descriptors: self.descriptors,
                batch: self.batch,
                port: self.port,
                hugepage_dir: self.hugepage_dir.clone(),
                dma: self.dma,
                recovery: self.recovery,
                teardown: self.teardown,
                peers: self.peers.clone(),
                engine_bytes: self.budget,
            },
            mappings: self.mappings.clone(),
            principal: self.principal,
            key: credential.key.clone(),
            key_epoch: credential.epoch,
            clients: self.endpoints.iter().map(client).collect(),
            slots: vec![Slot {
                shard: self.shard,
                endpoints: (0..).take(self.endpoints.len()).collect(),
            }],
            // The closed set's one member: the program has no word for it.
            key_function: KeyFunction::KeyNumber,
            entries: words::ENTRIES.max(self.slots),
            metadata_cap: words::METADATA,
            body_cap: words::BODY_CAP,
            idle_sleep_us: self.idle_sleep_us,
            backoff_ceiling_us: BACKOFF_CEILING_US,
            silence_floor_us: SILENCE_FLOOR_US,
            // The program has no word for a controller, and its rig names the parking supervisor.
            supervisor: Supervision::Parking,
        }
    }
}

/// The client's credential: the key of the words' principal and the key's
/// epoch, as the key file's loader gave them.
pub(crate) struct Credential {
    pub(crate) key: PrincipalKey,
    pub(crate) epoch: u32,
}

/// The credential of `words`: the key file's directory is held to the
/// rule of the program's directories, and the file is read by the owner's
/// own loader of principal keys with the words' principal as its one peer
/// and no PUT grant, so the file holds that principal's line and no other.
/// The key's epoch is the loader's. The credential is built from the
/// loader's view by the configuration's one constructor.
///
/// # Errors
///
/// Why the words give no credential, as a line for the error stream. The
/// loader's refusal names a principal, a line or the rule of the file
/// that refused it, and holds no key text.
pub(crate) fn credential(words: &Start) -> Result<Credential, String> {
    let refused = |refused: &dyn Display| format!("--key-file: {refused}");
    let directory = words.key_file.parent();
    let directory = directory.ok_or_else(|| refused(&"the path names no directory"))?;
    let admitted = private(directory, trust()?).map_err(|error| refused(&error))?;
    let principals = [words.principal];
    let keys = match (admitted.held, HeldDirectory::split(&words.key_file)) {
        (Ok(held), Ok((_, name))) => PrincipalKeys::load_in(&held, name, &principals, &[]),
        (Err(_), _) => Err(KeysError::File(FileError::Open)),
        (Ok(_), Err(_)) => Err(KeysError::File(FileError::Kind)),
    };
    let keys = keys.map_err(|error| match &error {
        KeysError::Ring(KeyError::Unknown { principal }) => refused(&format_args!(
            "{error:?}: the file holds a line of principal {principal}, and --principal names {}",
            words.principal
        )),
        _ => refused(&format_args!("{error:?}")),
    })?;
    keys.with_view(|view| {
        let key = view.entries.first();
        let key = key.and_then(|entry| <[u8; 32]>::try_from(entry.key).ok());
        let key = key.ok_or_else(|| refused(&"the loader's view holds no key"))?;
        Ok(Credential {
            key: PrincipalKey::from_bytes(key),
            epoch: view.epoch,
        })
    })
}

/// The words behind a step's name: each option with its value, in order,
/// and the words behind `--`.
struct Words {
    options: Vec<(String, OsString)>,
    rest: Option<Vec<OsString>>,
}

impl Words {
    /// Reads `args` as options of `known` names, each with one value, up to an optional `--`.
    fn read(mut args: impl Iterator<Item = OsString>, known: &[&str]) -> Result<Self, String> {
        let mut options = Vec::new();
        while let Some(name) = args.next() {
            if name == "--" {
                let rest = Some(args.collect());
                return Ok(Self { options, rest });
            }
            let name = name.into_string().map_err(|_| "a word is not UTF-8")?;
            if !known.contains(&name.as_str()) {
                return Err(format!("{name} is no word of this step"));
            }
            let value = args.next().ok_or_else(|| format!("{name} takes a value"))?;
            options.push((name, value));
        }
        let rest = None;
        Ok(Self { options, rest })
    }

    fn all<'w>(&'w self, name: &'w str) -> impl Iterator<Item = &'w OsString> {
        let named = move |(option, _): &&(String, OsString)| option == name;
        self.options.iter().filter(named).map(|(_, value)| value)
    }

    /// The one value of `name`.
    fn one<'w>(&'w self, name: &'w str) -> Result<&'w OsString, String> {
        let mut values = self.all(name);
        match (values.next(), values.next()) {
            (Some(value), None) => Ok(value),
            (None, _) => Err(format!("{name} is required")),
            (Some(_), Some(_)) => Err(format!("{name} is given once")),
        }
    }

    /// The one value of `name` as an absolute path.
    fn path(&self, name: &str) -> Result<PathBuf, String> {
        let path = PathBuf::from(self.one(name)?);
        if !path.is_absolute() {
            return Err(format!("{name} takes an absolute path, not {path:?}"));
        }
        Ok(path)
    }

    /// The one value of `name`, read by `read`.
    fn parsed<T>(&self, name: &str, read: impl Fn(&str) -> Option<T>) -> Result<T, String> {
        Self::value(name, self.one(name)?, read)
    }

    /// Every value of `name`, each read by `read`; at least one.
    fn each<T>(&self, name: &str, read: impl Fn(&str) -> Option<T>) -> Result<Vec<T>, String> {
        let values = self.all(name).map(|value| Self::value(name, value, &read));
        let values = values.collect::<Result<Vec<T>, String>>()?;
        if values.is_empty() {
            return Err(format!("{name} is required"));
        }
        Ok(values)
    }

    /// `value` of the word `name`, read by `read`, or the refusal that names both.
    fn value<T>(name: &str, value: &OsStr, read: impl Fn(&str) -> Option<T>) -> Result<T, String> {
        let read = value.to_str().and_then(read);
        read.ok_or_else(|| format!("{name} does not take {value:?}"))
    }
}

/// `number` parses `0` or a sequence of ASCII digits starting with `1` through `9`.
fn number<T: std::str::FromStr>(text: &str) -> Option<T> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let canonical = digits && (text == "0" || !text.starts_with('0'));
    canonical.then(|| text.parse().ok()).flatten()
}

/// `deadline` accepts millisecond values from one second through one day, inclusive.
const DEADLINE_MS: std::ops::RangeInclusive<u64> = 1_000..=86_400_000;

fn deadline(text: &str) -> Option<Duration> {
    let millis = number(text).filter(|millis| DEADLINE_MS.contains(millis))?;
    Some(Duration::from_millis(millis))
}

/// A pool as `<kind>:<count>x<bytes>`.
fn pool(word: &str) -> Option<PoolSpec> {
    let (kind, size) = word.split_once(':')?;
    let (count, buffer_len) = size.split_once('x')?;
    let (_, kind) = KINDS.iter().find(|(name, _)| *name == kind)?;
    Some(PoolSpec {
        kind: *kind,
        count: number(count)?,
        buffer_len: number(buffer_len)?,
    })
}

/// A peer as `<IPv4>:<port>`.
fn peer(word: &str) -> Option<(Ipv4Addr, u16)> {
    let (address, port) = word.split_once(':')?;
    Some((address.parse().ok()?, number(port)?))
}

/// The step a command line names.
///
/// # Errors
///
/// The first word that is no step, missing, repeated, unknown to its step
/// or outside its grammar, as a sentence for the program's error stream.
pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Step, String> {
    let mut args = args.into_iter();
    let step = args.next().ok_or("the first word names the step")?;
    let step = step.to_str().unwrap_or_default();
    if let Some(kind) = Kind::of(step) {
        let words = Words::read(args, &START_WORDS)?;
        if words.rest.is_some() {
            return Err(format!("{step} takes no words behind --"));
        }
        let mappings = words.path("--mappings")?;
        if !crate::soak::names_mappings(&mappings) {
            return Err(
                "--mappings names the `mappings` file of kestrike-bind's directory".to_owned(),
            );
        }
        // A WATCHED DEADLINE IS POSITIVE: the two deadline words are read by the rule the hosted configuration's validation holds their fields to, so a zero is a value its word does not take and is refused here, ahead of every effect of a start.
        let deadline = |text: &str| {
            let ranged = deadline(text);
            ranged.filter(|deadline| config::watchable(*deadline))
        };
        let start = Start {
            state: words.path("--state")?,
            mappings,
            peers: words.each("--peer", peer)?,
            shard: words.parsed("--shard", number)?,
            principal: words.parsed("--principal", number)?,
            // One identifier for each owner, and an owner and its standby at the most, so a third is refused here. A count of identifiers other than the peers' is the configuration's to refuse, ahead of every stage.
            endpoints: match words.each("--endpoint", number)? {
                endpoints if endpoints.len() <= 2 => endpoints,
                _ => {
                    let sentence = "--endpoint is given once for each --peer, twice at the most";
                    return Err(sentence.to_owned());
                }
            },
            key_file: words.path("--key-file")?,
            slots: words.parsed("--slots", number)?,
            idle_sleep_us: words.parsed("--idle-sleep-us", number)?,
            pools: words.each("--pool", pool)?,
            page: words.parsed("--page", |size| match size {
                "2M" => Some(HugepageSize::TwoMiB),
                "1G" => Some(HugepageSize::OneGiB),
                _ => None,
            })?,
            nodes: words.parsed("--node", |node| NodeMask::from_nodes(&[number(node)?]))?,
            reserve: words.parsed("--reserve", number)?,
            descriptors: words.parsed("--descriptors", number)?,
            // One burst carries at most what the port takes in one call.
            batch: words.parsed("--batch", |batch| number::<u16>(batch).map(usize::from))?,
            port: words.parsed("--port", number)?,
            hugepage_dir: PathBuf::from(words.one("--hugepage-dir")?),
            budget: words.parsed("--engine-bytes", number)?,
            recovery: words.parsed("--recovery-ms", deadline)?,
            teardown: words.parsed("--teardown-ms", deadline)?,
            dma: words
                .parsed("--no-iommu", |posture| match posture {
                    "allowed" => Some(true),
                    "refused" => Some(false),
                    _ => None,
                })
                .map(|allow_no_iommu| DmaPolicy { allow_no_iommu })?,
        };
        return Ok(Step::Start(kind, start));
    }
    if let Some(known) = words::Ask::known(step) {
        let words = Words::read(args, &[&["--state"], known].concat())?;
        // ONE LINE EACH WAY: the request's line is the step and its own words, as given.
        let own = words.options.iter().filter(|(name, _)| name != "--state");
        let own = own.map(|(name, value)| format!(" {name} {}", value.to_string_lossy()));
        return Ok(Step::Ask {
            state: words.path("--state")?,
            ask: words::Ask::read(step, &words)?,
            line: format!("{step}{}", own.collect::<String>()),
        });
    }
    let mut args = args.peekable();
    if step == "check" && args.next_if(|word| word == "requests").is_some() {
        let known = [
            "--state",
            "--seed",
            "--cycle",
            "--threads",
            "--gets",
            "--arm",
        ];
        let words = Words::read(args, &known)?;
        if words.rest.is_some() {
            return Err("check takes no words behind --".to_owned());
        }
        let (state, seed) = (words.path("--state")?, words.parsed("--seed", number)?);
        let cycle = words.parsed("--cycle", number)?;
        // The check takes the threaded step's two counts by that step's own reader, so it checks no shape the step refuses.
        let (threads, gets) = words::shape(&words)?;
        // The word can be left out: a check that names no arm is a control's.
        let arm = match words.all("--arm").next() {
            Some(_) => words.parsed("--arm", words::Arm::of)?,
            None => words::Arm::Control,
        };
        return Ok(Step::CheckRequests {
            state,
            seed,
            cycle,
            threads,
            gets,
            arm,
        });
    }
    let words = match step {
        "format-set" => {
            return match args.next() {
                None => Ok(Step::FormatSet),
                Some(_) => Err("format-set takes no words".to_owned()),
            };
        }
        "stop" | "check" => Words::read(args, &["--state"])?,
        _ => return Err(STEPS.to_owned()),
    };
    let state = words.path("--state")?;
    match (step, words.rest) {
        ("stop", Some(rest)) => {
            let mut rest = rest.into_iter();
            let program = rest.next();
            let program = program.ok_or("stop takes the service manager's stop behind --")?;
            let arguments = rest.collect();
            Ok(Step::Stop {
                state,
                program,
                arguments,
            })
        }
        ("stop", None) => Err("stop takes the service manager's stop behind --".to_owned()),
        ("check", None) => Ok(Step::Check { state }),
        ("check", Some(_)) => Err("check takes no words behind --".to_owned()),
        _ => Err(STEPS.to_owned()),
    }
}

/// The free hugepages of each page size, by the size in kB.
pub(crate) type Free = BTreeMap<u64, u64>;

/// [`COUNT_BYTES`] allows 20 decimal digits for a `u64` count plus one line feed.
const COUNT_BYTES: u64 = 21;

/// `root` names the kernel's hugepage pool directory.
/// `free_hugepages` returns `None` unless `root` opens as a directory on sysfs and every entry is a pool directory `hugepages-<size>kB` whose count file `free_hugepages` parses as a count.
/// `free_hugepages` returns `None` if any count file exceeds [`COUNT_BYTES`].
/// It returns `None` as well where a pool or a count is a symbolic link, and where one stands on another mount than the directory above it or the two mounts cannot be compared, as on a kernel that reports no mount ID.
/// A directory that holds no entry has no mount to compare and gives an empty map.
pub(crate) fn free_hugepages(root: &Path) -> Option<Free> {
    let pools = HeldDirectory::open(root).ok()?;
    if pools.file_system_type().ok()? != libc::SYSFS_MAGIC {
        return None;
    }
    let mut free = Free::new();
    for name in pools.names().ok()? {
        let size = name.to_str()?.strip_prefix("hugepages-")?;
        let size = number(size.strip_suffix("kB")?)?;
        let pool = pools.placed(&name).ok()?;
        let pool = HeldDirectory::duplicate(pool.as_fd()).ok()?;
        let count = pool.regular_placed(OsStr::new("free_hugepages"), false);
        let count = Host::bounded(count.ok()?, COUNT_BYTES)?;
        free.insert(size, number(count.trim())?);
    }
    Some(free)
}

fn above(count: &Free, bound: &Free) -> bool {
    let more = |(size, pages): (&u64, &u64)| bound.get(size).is_some_and(|bound| pages > bound);
    count.iter().any(more)
}

/// Whether `second` is lower than `first`: the same page sizes, none with
/// more free pages and one with fewer.
fn lower(second: &Free, first: &Free) -> bool {
    second.keys().eq(first.keys()) && !above(second, first) && second != first
}

/// What each page size of `count` holds above `taken`, size by size; `None` where the two name other page
/// sizes or a size holds fewer pages than were taken. It asks the allocator for nothing.
fn lessened<'c>(count: &'c Free, taken: &'c Free) -> Option<impl Iterator<Item = (u64, u64)> + 'c> {
    let pages = move || count.iter().zip(taken.values());
    let whole = count.keys().eq(taken.keys()) && pages().all(|((_, pages), taken)| pages >= taken);
    whole.then(move || pages().map(|((size, pages), taken)| (*size, pages - taken)))
}

fn less(count: &Free, taken: &Free) -> Option<Free> {
    lessened(count, taken).map(Iterator::collect)
}

/// Writes `sizes` as one record value: `<size>kB:<pages>` for each page size, joined by commas.
fn sized(
    f: &mut std::fmt::Formatter<'_>,
    sizes: impl Iterator<Item = (u64, u64)>,
) -> std::fmt::Result {
    for (at, (size, pages)) in sizes.enumerate() {
        let comma = if at == 0 { "" } else { "," };
        write!(f, "{comma}{size}kB:{pages}")?;
    }
    Ok(())
}

/// A count as one record value: `<size>kB:<pages>` for each page size,
/// joined by commas, or `unread`. An end record writes `unasked` for a
/// count its start never asked for. Writing it asks the allocator for
/// nothing.
struct Counted<'c>(Option<&'c Free>);

impl Display for Counted<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(free) => sized(f, free.iter().map(|(size, pages)| (*size, *pages))),
            None => f.write_str("unread"),
        }
    }
}

/// [`Counted`] as an owned value.
fn counted(free: Option<&Free>) -> String {
    Counted(free).to_string()
}

/// The count a record value holds: `Some(None)` for `unread`, and `None`
/// for a value [`counted`] does not write, such as a page size given twice,
/// an empty pair or a number spelled another way.
fn count_of(value: &str) -> Option<Option<Free>> {
    if value == "unread" {
        return Some(None);
    }
    let size = |pair: &str| {
        let (size, count) = pair.split_once("kB:")?;
        Some((number(size)?, number(count)?))
    };
    let pairs = value.split(',').filter(|pair| !pair.is_empty());
    let free: Free = pairs.map(size).collect::<Option<_>>()?;
    (counted(Some(&free)) == value).then_some(Some(free))
}

/// What `count` holds above `taken` as one record value, by [`lessened`]:
/// `unread` where either count is unread or the two give no difference.
/// Writing it asks the allocator for nothing.
struct Remainder<'c>(Option<&'c Free>, Option<&'c Free>);

impl Display for Remainder<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rest = self.0.zip(self.1);
        match rest.and_then(|(count, taken)| lessened(count, taken)) {
            Some(rest) => sized(f, rest),
            None => Counted(None).fmt(f),
        }
    }
}

/// `page`'s size in kB, the key a count holds that size's pool under.
fn kilobytes(page: HugepageSize) -> u64 {
    match page {
        HugepageSize::TwoMiB => 2048,
        HugepageSize::OneGiB => 1_048_576,
    }
}

/// The page size a record value `<size>kB` holds; `None` for a size the
/// words cannot name and for one spelled another way.
fn page_of(value: &str) -> Option<HugepageSize> {
    let sizes = [HugepageSize::TwoMiB, HugepageSize::OneGiB];
    let spelled = |page: &HugepageSize| format!("{}kB", kilobytes(*page)) == value;
    sizes.into_iter().find(spelled)
}

/// The backing a record value holds for an arena of `page`'s size:
/// `Some(None)` for [`UNBACKED`], and `None` for a count of pages spelled
/// another way than the writer's, for a count of zero, which no valid
/// configuration backs an arena with, and for a count whose pages of that
/// size pass `isize::MAX` bytes, the largest extent the arena's validator
/// takes for a backing (`BufferConfigError::BackingTooLarge`). The pools'
/// own counts and lengths bound a configuration's backing below that
/// extent, and this reads none of them.
fn backing_of(value: &str, page: HugepageSize) -> Option<Option<u64>> {
    if value == UNBACKED {
        return Some(None);
    }
    let pages = number::<u64>(value).filter(|pages| *pages != 0 && pages.to_string() == value)?;
    let bytes = usize::try_from(pages).ok()?.checked_mul(page.bytes())?;
    isize::try_from(bytes).is_ok().then_some(Some(pages))
}

/// The key a record holds a stage's time under: `us.` and the stage's name.
struct TimeOf(bringup::Stage);

impl Display for TimeOf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "us.{:?}", self.0)
    }
}

/// One state record: `key=value` pairs whose values hold no space, so the
/// record's line on standard output and its file hold the same pairs.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Record(Vec<(String, String)>);

impl Record {
    pub(crate) fn with(mut self, key: impl Into<String>, value: impl Display) -> Self {
        self.0.push((key.into(), value.to_string()));
        self
    }

    /// The record with each stage's time in microseconds, in the start's order.
    fn timed(mut self, times: &[(bringup::Stage, u64)]) -> Self {
        for (stage, took) in times {
            self = self.with(TimeOf(*stage).to_string(), took);
        }
        self
    }

    /// The record as one line: `tag`, then every pair.
    pub(crate) fn line(&self, tag: &str) -> String {
        let pairs = self.0.iter().map(|(key, value)| format!(" {key}={value}"));
        format!("{tag}{}", pairs.collect::<String>())
    }

    /// The record as its file holds it: each pair as one line, `key=value`.
    fn text(&self) -> String {
        let pairs = self.0.iter().map(|(key, value)| format!("{key}={value}\n"));
        pairs.collect()
    }

    /// Publishes the record as `state`'s entry `name` through the crate's
    /// record writer.
    ///
    /// # Errors
    ///
    /// Why the record could not be published, as a line for the error
    /// stream, which the caller writes where SIGNAL lets it.
    /// `publish` returns `Err` before calling `Mappings::write_bytes_in` if the encoded record exceeds [`RECORD_BYTES`].
    pub(crate) fn publish(&self, state: &HeldDirectory, name: &str) -> Result<(), String> {
        let bytes = self.text();
        if bytes.len() as u64 > RECORD_BYTES {
            return Err(format!(
                "the {name} record: its pairs hold {} bytes, above the {RECORD_BYTES} a record holds at most",
                bytes.len()
            ));
        }
        Mappings::write_bytes_in(state, OsStr::new(name), bytes.as_bytes())
            .map_err(|error| format!("the {name} record: {error}"))
    }

    /// `read` returns the pairs of `state`'s record `name` and the key of its last pair.
    ///
    /// # Errors
    ///
    /// `read` returns [`Unread::Absent`] for a missing entry.
    /// `read` returns [`Unread::Failed`] with the read's error where the read fails for another cause than the entry's absence.
    /// `read` returns [`Unread::Unmade`] with the reason for a non-regular file, an owner or mode violation, a size above [`RECORD_BYTES`], a size that changed under the read, invalid UTF-8, or a [`pairs`](Self::pairs) error.
    /// On an owner or mode violation, `read` reports the evaluated owner and mode and returns before reading file contents.
    fn read(
        state: &HeldDirectory,
        name: &str,
        trusted: Trusted,
    ) -> Result<(BTreeMap<String, String>, String), Unread> {
        let unmade = |why: String| Unread::Unmade(format!("the {name} record {why}"));
        let mut ruled = None;
        let admitted = |entry: &std::fs::Metadata| {
            let admits = owned(entry, trusted);
            ruled = Some((admits, entry.len(), held_by(entry)));
            admits
        };
        let bytes = Mappings::read_bytes_in(state, OsStr::new(name), RECORD_BYTES, admitted);
        let bytes = bytes.map_err(|error| Self::unread(name, &error, ruled))?;
        let text = String::from_utf8(bytes);
        let text = text.map_err(|_| unmade("holds bytes that are no UTF-8".to_owned()))?;
        Self::pairs(&text).map_err(unmade)
    }

    pub(crate) fn unread(
        name: &str,
        error: &std::io::Error,
        ruled: Option<(bool, u64, String)>,
    ) -> Unread {
        let unmade = |why: String| Unread::Unmade(format!("the {name} record {why}"));
        let failed = |cause: &dyn std::fmt::Display| {
            Unread::Failed(format!("the {name} record could not be read: {cause}"))
        };
        match (error.kind(), ruled) {
            (std::io::ErrorKind::NotFound, None) => Unread::Absent,
            (std::io::ErrorKind::InvalidData, None) => match Misplaced::of(error) {
                Some(cause) => failed(cause),
                None => unmade("is no regular file".to_owned()),
            },
            (std::io::ErrorKind::InvalidData, Some((false, _, held_by))) => unmade(format!(
                "is to be a file that root or this user owns and no other user can write: {held_by}"
            )),
            (std::io::ErrorKind::InvalidData, Some((true, len, _))) if len > RECORD_BYTES => {
                unmade(format!(
                    "holds {len} bytes, above the {RECORD_BYTES} a record holds at most"
                ))
            }
            (std::io::ErrorKind::InvalidData, Some((true, len, _))) => unmade(format!(
                "held {len} bytes when it was opened, and the read took another count"
            )),
            _ => failed(error),
        }
    }

    /// `pairs` returns the pairs of a record's `text` and the key of its last pair.
    fn pairs(text: &str) -> Result<(BTreeMap<String, String>, String), String> {
        if text.is_empty() {
            return Err("is empty".to_owned());
        }
        let mut pairs = BTreeMap::new();
        let mut last = "";
        // RECORDS: the writer ends each pair, the last among them, with one line feed, and the lines are taken as it wrote them.
        let lines = text
            .strip_suffix('\n')
            .ok_or("does not end with a line feed: it is cut inside its last pair")?;
        for line in lines.split('\n') {
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("holds the line {}, which is no pair", shown(line)))?;
            if pairs.insert(key.to_owned(), value.to_owned()).is_some() {
                return Err(format!("gives {} twice", shown(key)));
            }
            last = key;
        }
        match pairs.get("format").map(String::as_str) {
            Some(FORMAT) => Ok((pairs, last.to_owned())),
            Some(other) => Err(format!(
                "is of the format {}, where this program reads {FORMAT}",
                shown(other)
            )),
            None => Err("holds no format".to_owned()),
        }
    }
}

/// `Unread` distinguishes a missing state-directory entry, an entry whose read failed and a record that `read` rejects.
#[derive(Debug)]
pub(crate) enum Unread {
    /// The named entry is missing from the state directory.
    Absent,
    /// The read of the named entry failed for another cause than the entry's absence, so what the entry holds is unknown. The string states the read's error.
    Failed(String),
    /// The string states why `read` rejects the entry.
    Unmade(String),
}

/// `SHOWN` bounds the characters of a record's text in one quotation.
const SHOWN: usize = 48;

/// `shown` returns the first [`SHOWN`] characters of `text`, quoted and escaped, and appends `...` where `text` holds more.
fn shown(text: &str) -> String {
    let (head, rest) = clipped(text, SHOWN);
    format!("{head:?}{rest}")
}

const LINE: usize = 1024;

fn clipped(text: &str, bound: usize) -> (&str, &'static str) {
    match text.char_indices().nth(bound) {
        Some((end, _)) => (&text[..end], "..."),
        None => (text, ""),
    }
}

fn bounded(line: String) -> String {
    match clipped(&line, LINE) {
        (_, "") => line,
        (head, rest) => format!("{head}{rest}"),
    }
}

fn kernel_run(run: &str) -> bool {
    let spelled = |(at, byte): (usize, u8)| match at {
        8 | 13 | 18 | 23 => byte == b'-',
        _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
    };
    run.len() == 36 && run.bytes().enumerate().all(spelled)
}

/// A `serve` ready record identifies its start by run and both counts.
struct Up {
    run: String,
    /// `None` where the record holds `unread`.
    first: Option<Free>,
    /// `None` where the record holds `unread`.
    second: Option<Free>,
}

/// `served_start` returns the run and both counts when the ready record has `word=serve`, a valid run, valid counts, canonical `start_us`, and a final `us.Burst` pair. The writer emits `us.Burst` last, so a prefix ending at an earlier pair yields `None`.
fn served_start(state: &HeldDirectory, trusted: Trusted) -> Option<Up> {
    let (pairs, last) = Record::read(state, READY, trusted).ok()?;
    served(&pairs, &last)
}

#[cfg(test)]
pub(crate) fn served_run(state: &HeldDirectory, trusted: Trusted) -> Option<String> {
    served_start(state, trusted).map(|up| up.run)
}

fn served(pairs: &BTreeMap<String, String>, last: &str) -> Option<Up> {
    let text = |key: &str| pairs.get(key).map(String::as_str);
    let served = text("word")? == Kind::Serve.word();
    let run = text("run").filter(|run| kernel_run(run))?;
    let (first, second) = (count_of(text("first")?)?, count_of(text("second")?)?);
    let took = text("start_us")?;
    let timed = number::<u128>(took).is_some_and(|micros| micros.to_string() == took);
    // RECORDS: a `serve` publishes its ready record behind the bring-up's last stage, so that stage's time is the record's last pair.
    let whole = last == TimeOf(bringup::Stage::Burst).to_string();
    let run = run.to_owned();
    (served && timed && whole).then_some(Up { run, first, second })
}

/// The end record distinguishes an unrequested count (`unasked`) from a requested but unread count (`unread`).
/// Writing it asks the allocator for nothing.
struct AskedCount<'c>(Option<Option<&'c Free>>);

impl Display for AskedCount<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(count) => Counted(count).fmt(f),
            None => f.write_str("unasked"),
        }
    }
}

/// [`AskedCount`] as an owned value.
fn asked(count: &Option<Option<Free>>) -> String {
    AskedCount(count.as_ref().map(Option::as_ref)).to_string()
}

/// The environment's share as one record value: what the count behind the
/// arena's stage holds above the count behind the environment's, and
/// `unasked` for a start that read no count behind the environment's
/// stage. Writing it asks the allocator for nothing.
struct Share<'c> {
    arena: Option<Option<&'c Free>>,
    environment: Option<Option<&'c Free>>,
}

impl Display for Share<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.environment {
            Some(environment) => Remainder(self.arena.flatten(), environment).fmt(f),
            None => f.write_str("unasked"),
        }
    }
}

/// What an end record holds, borrowed from where it stands: the facts of
/// an [`End`], or those of a start that is contained where it did not come
/// up, whose counts stand with its observer.
struct Pairs<'e> {
    kind: Kind,
    run: &'e str,
    ready: bool,
    failed: &'e dyn Display,
    held: &'e dyn Display,
    page: HugepageSize,
    backing: Option<u64>,
    first: Option<&'e Free>,
    arena: Option<Option<&'e Free>>,
    environment: Option<Option<&'e Free>>,
    second: Option<Option<&'e Free>>,
    view: Option<(bool, Option<&'e Free>)>,
    third: Option<&'e Free>,
    ok: bool,
}

impl Pairs<'_> {
    /// ONE FORMAT: each pair of the record, in the record's order, given to
    /// `pair` as its key and its value, with `times` as the time of each
    /// stage that completed. Every end record is written through this one
    /// list, the starter's as owned pairs and a contained start's into room
    /// set aside. The call asks the allocator for nothing: each key and each
    /// value writes itself.
    ///
    /// # Errors
    ///
    /// The first error of `pair`, with no further pair given.
    fn each<E>(
        &self,
        times: &[(bringup::Stage, u64)],
        mut pair: impl FnMut(&dyn Display, &dyn Display) -> Result<(), E>,
    ) -> Result<(), E> {
        pair(&"format", &FORMAT)?;
        pair(&"word", &self.kind.word())?;
        pair(&"run", &self.run)?;
        pair(&"ready", &self.ready)?;
        pair(&"failed", self.failed)?;
        pair(&"held", self.held)?;
        pair(&"page", &format_args!("{}kB", kilobytes(self.page)))?;
        match self.backing {
            Some(pages) => pair(&"backing", &pages)?,
            None => pair(&"backing", &UNBACKED)?,
        }
        pair(&"first", &Counted(self.first))?;
        pair(&"arena", &AskedCount(self.arena))?;
        pair(&"environment", &AskedCount(self.environment))?;
        let (arena, environment) = (self.arena, self.environment);
        pair(&"share", &Share { arena, environment })?;
        pair(&"second", &AskedCount(self.second))?;
        // COUNTS: the key tells a start that made a view from one that made none, and a start whose release made no reading writes `view` as unasked.
        match self.view {
            Some((false, count)) => pair(&"noview", &Counted(count))?,
            Some((true, count)) => pair(&"view", &Counted(count))?,
            None => pair(&"view", &AskedCount(None))?,
        }
        pair(&"third", &Counted(self.third))?;
        pair(&"stayed", &Remainder(self.first, self.third))?;
        for (stage, took) in times {
            pair(&TimeOf(*stage), took)?;
        }
        // RECORDS: the verdict is the last pair.
        pair(&"ok", &self.ok)
    }
}

/// How one start ended, as its end record holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct End {
    kind: Kind,
    /// The start's identity, which its ready record holds too.
    run: String,
    /// Whether the start reached its body and reported ready.
    ready: bool,
    /// The acquisition stage that refused, `none` for a start that came up
    /// and `unstarted` for one that reached no stage; [`SERVICE`] for a
    /// served start that came up and whose service failed behind ready.
    failed: String,
    /// The release stage that held, `none` for a release that ran to its end.
    held: String,
    /// The page size the start's words name.
    page: HugepageSize,
    /// The pages of that size the validated configuration backs the arena
    /// with; `None` for words that give the arena no valid configuration.
    backing: Option<u64>,
    first: Option<Free>,
    /// `None` marks a start that ended before the arena count was read; `Some(None)` marks an unreadable arena count.
    arena: Option<Option<Free>>,
    /// `None` marks a start that ended before the environment count was read; `Some(None)` marks an unreadable environment count.
    environment: Option<Option<Free>>,
    /// `None` for a start that asked for no second count; `Some(None)` for
    /// one whose second count was unreadable.
    second: Option<Option<Free>>,
    /// The count read between the finish and the arena's release, beside
    /// whether the start made a view, which the record's key tells: `view`
    /// or `noview`. The count is `None` where it was unreadable, and the
    /// whole is `None` for a start whose release made no such reading. No
    /// verdict reads it.
    view: Option<(bool, Option<Free>)>,
    third: Option<Free>,
}

impl End {
    /// STATUS for the start's own word: the first fact of the rule that
    /// fails, and `None` for a start that met it. A served start reported
    /// ready with no stage refused and its service did not fail, a failed start failed at its stations;
    /// `unmet` reports a held release before checking the counts.
    /// The arena count equals the first count less the arena's backing pages, of the words' page size alone.
    /// The level equals the first count minus the environment's share.
    /// The environment retains its pages until process exit, so the third count is measured while those pages are still allocated.
    /// The third count must be at or above the level and the second count lower than the level.
    /// After process exit, `check` compares the host's count with the first count.
    fn unmet(&self) -> Option<&'static str> {
        self.unmet_with(self.third.as_ref())
    }

    fn unmet_with(&self, third: Option<&Free>) -> Option<&'static str> {
        let came_up = self.failed == "none";
        let at_stations = self.failed == format!("{:?}", bringup::Stage::Stations);
        match self.kind {
            Kind::Serve if !self.ready => return Some("ready went unreported"),
            // READY is a fact of the start's history, so a service that failed behind it is no ready that went unreported.
            Kind::Serve if self.failed == SERVICE => {
                return Some("the service failed behind ready");
            }
            Kind::Serve if !came_up => return Some("a served start names a stage that refused"),
            Kind::StartFail if self.ready || !at_stations => {
                return Some("the start did not fail at its stations");
            }
            Kind::Serve | Kind::StartFail => {}
        }
        if self.held != "none" {
            return Some("the release held");
        }
        let (
            Some(first),
            Some(Some(arena)),
            Some(Some(environment)),
            Some(Some(second)),
            Some(third),
        ) = (
            &self.first,
            &self.arena,
            &self.environment,
            &self.second,
            third,
        )
        else {
            return Some("a count is unread");
        };
        let sizes = |count: &Free| count.keys().eq(first.keys());
        if ![arena, environment, second, third].into_iter().all(sizes) {
            return Some("the counts name other page sizes");
        }
        // The first count bounds both the arena count and the third count; the arena count bounds the environment count.
        // The sizes are the first count's, so the difference is `None` only where the arena count is above the first.
        let Some(taken) = less(first, arena) else {
            return Some("the count behind the arena's stage is above the first");
        };
        // COUNTS: the arena's stage maps its backing and nothing else, in pages of the words' size, so the free pages of that size fall by the backing pages across it and no other size's count moves. An equality on the net change between the two reads: a surplus page, a page of another size and another user's net take or return each fail it.
        let size = kilobytes(self.page);
        if self.backing.is_none() || taken.get(&size) != self.backing.as_ref() {
            return Some(
                "the count behind the arena's stage is not the first less the arena's backing pages",
            );
        }
        if taken
            .iter()
            .any(|(other, pages)| *other != size && *pages != 0)
        {
            return Some(
                "the count behind the arena's stage differs from the first in a page size the words do not name",
            );
        }
        // When `share` is `Some`, its value is at most `arena`, and `arena` is at most `first`, so `less(first, &share)` returns `Some`.
        let share = less(arena, environment);
        let Some(level) = share.and_then(|share| less(first, &share)) else {
            return Some("the count behind the environment's stage is above the count ahead of it");
        };
        if above(third, first) {
            return Some("the third count is above the first");
        }
        if above(&level, third) {
            return Some("the third count is lower than the first less the environment's share");
        }
        if !lower(second, &level) {
            return Some(
                "the second count is not lower than the first less the environment's share",
            );
        }
        // The arena stays mapped from its stage to the release, so its pages are out at the second count too.
        above(second, arena)
            .then_some("the second count is above the count behind the arena's stage")
    }

    fn ok(&self) -> bool {
        self.unmet().is_none()
    }

    fn share(&self) -> String {
        let arena = self.arena.as_ref().map(Option::as_ref);
        let environment = self.environment.as_ref().map(Option::as_ref);
        Share { arena, environment }.to_string()
    }

    fn stayed(&self) -> String {
        Remainder(self.first.as_ref(), self.third.as_ref()).to_string()
    }

    /// The record's facts, borrowed from this value, with `ok` as its verdict.
    fn pairs(&self, ok: bool) -> Pairs<'_> {
        let view = self.view.as_ref();
        Pairs {
            kind: self.kind,
            run: &self.run,
            ready: self.ready,
            failed: &self.failed,
            held: &self.held,
            page: self.page,
            backing: self.backing,
            first: self.first.as_ref(),
            arena: self.arena.as_ref().map(Option::as_ref),
            environment: self.environment.as_ref().map(Option::as_ref),
            second: self.second.as_ref().map(Option::as_ref),
            view: view.map(|(view, count)| (*view, count.as_ref())),
            third: self.third.as_ref(),
            ok,
        }
    }

    /// The record as owned pairs, by the one list of an end record's pairs ([`Pairs::each`]).
    fn record(&self, times: &[(bringup::Stage, u64)]) -> Record {
        let mut record = Record::default();
        let pairs = self.pairs(self.ok());
        let Ok(()) = pairs.each(times, |key, value| {
            record.0.push((key.to_string(), value.to_string()));
            Ok::<(), std::convert::Infallible>(())
        });
        record
    }

    /// The end record of `state`, held to `trusted`'s rule of owner, where
    /// it is whole and its verdict agrees
    /// with its facts: a record that names a start as ok whose own counts,
    /// backing pages, release or stage say otherwise, or the reverse, is
    /// none the writer made, and neither is one whose last pair is not its
    /// verdict, that names no run or that holds no page size or no backing.
    fn read(state: &HeldDirectory, trusted: Trusted) -> Result<Self, Unread> {
        let (pairs, last) = Record::read(state, END, trusted)?;
        Self::of(&pairs, &last).map_err(|why| Unread::Unmade(format!("the {END} record {why}")))
    }

    fn of(pairs: &BTreeMap<String, String>, last: &str) -> Result<Self, String> {
        let text = |key: &str| {
            let value = pairs.get(key).map(String::as_str);
            value.ok_or_else(|| match key {
                "ok" => format!("holds no verdict: its last pair is {}", shown(last)),
                _ => format!("holds no {key}"),
            })
        };
        let spelled = |key: &str, value: &str| {
            let value = shown(value);
            format!("holds {key}={value}, a value the writer does not write")
        };
        let count = |key: &str| {
            let value = text(key)?;
            count_of(value).ok_or_else(|| spelled(key, value))
        };
        let asked = |key: &str| match text(key)? {
            "unasked" => Ok(None),
            value => count_of(value).map(Some).ok_or_else(|| spelled(key, value)),
        };
        let flag = |key: &str| {
            let value = text(key)?;
            value.parse::<bool>().map_err(|_| spelled(key, value))
        };
        // RECORDS: the writer writes the reading under one of its two keys. A record of this format may hold neither, as a program that makes no such reading writes it, and reads as a start that made none.
        let viewed = || match (pairs.contains_key("view"), pairs.contains_key("noview")) {
            (true, true) => {
                Err("holds view and noview, where the writer writes one of the two".to_owned())
            }
            (true, false) => Ok(asked("view")?.map(|count| (true, count))),
            (false, true) => Ok(Some((false, count("noview")?))),
            (false, false) => Ok(None),
        };
        let (size, word, run) = (text("page")?, text("word")?, text("run")?);
        let page = page_of(size).ok_or_else(|| spelled("page", size))?;
        if run.is_empty() {
            return Err("names no run".to_owned());
        }
        if !kernel_run(run) {
            return Err(spelled("run", run));
        }
        let backing = text("backing")?;
        let end = Self {
            kind: Kind::of(word).ok_or_else(|| spelled("word", word))?,
            run: run.to_owned(),
            ready: flag("ready")?,
            failed: text("failed")?.to_owned(),
            held: text("held")?.to_owned(),
            page,
            backing: backing_of(backing, page).ok_or_else(|| spelled("backing", backing))?,
            first: count("first")?,
            arena: asked("arena")?,
            environment: asked("environment")?,
            second: asked("second")?,
            view: viewed()?,
            third: count("third")?,
        };
        let ok = flag("ok")?;
        for (key, derived) in [("share", end.share()), ("stayed", end.stayed())] {
            let value = text(key)?;
            if value != derived {
                let value = shown(value);
                return Err(format!(
                    "holds {key}={value}, where its counts give {derived}"
                ));
            }
        }
        if last != "ok" {
            let last = shown(last);
            return Err(format!(
                "ends with the pair {last}, where the writer puts `ok` last"
            ));
        }
        match end.unmet() {
            Some(unmet) if ok => Err(format!(
                "holds ok=true, where its other pairs give: {unmet}"
            )),
            None if !ok => {
                Err("holds ok=false, where its other pairs meet the start's rule".to_owned())
            }
            _ => Ok(end),
        }
    }
}

/// A start's reader of the host's free hugepages, which its two threads
/// share. COUNTS says which thread reads which count: the starter is
/// inside the start's call or the stop's whenever the polling thread
/// reads, so the reads stand in one order.
pub(crate) type Counts = Arc<Mutex<dyn FnMut() -> Option<Free> + Send>>;

/// A value the start's two threads share, as it stands. A thread that
/// unwound while it held the value changed nothing a reader misreads.
fn shared<T: ?Sized>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One read of `counts`.
fn count(counts: &Counts) -> Option<Free> {
    (shared(counts))()
}

/// What a start's polling thread saw and left for its starter.
#[derive(Default)]
struct Seen {
    /// `Some(None)` marks an unreadable arena count.
    arena: Option<Option<Free>>,
    /// `Some(None)` marks an unreadable environment count.
    environment: Option<Option<Free>>,
    /// The second count once asked for; an unreadable count reads `Some(None)`.
    second: Option<Option<Free>>,
    /// The count read between the finish and the arena's release, once read, beside whether the start had made a view; an unreadable count reads `None` beside it.
    view: Option<(bool, Option<Free>)>,
    /// The time from behind the first count to the end of the last stage that completed.
    took: Option<Duration>,
    /// The environment's native log, where the stages kept it and the release has run or holds.
    native: Option<String>,
    /// Why the polling thread could not lift the start's mark of the boot, where its lift failed.
    unlifted: Option<String>,
}

/// COUNTS: the second count, read at the first call, by whichever thread asks first, and kept with the start's other counts. The call copies nothing: a caller that wants the count reads it where it is kept.
fn second_count(seen: &Mutex<Seen>, counts: &Counts) {
    let mut seen = shared(seen);
    if seen.second.is_none() {
        seen.second = Some(count(counts));
    }
}

/// The program's observer of its start, on the polling thread. It reads
/// the start's clock behind each acquisition stage, the count behind the
/// arena's and the environment's stage, the second count where it is
/// told that the release begins, which the runtime tells every start
/// behind its port's stop, for a start whose starter read
/// none, and one count
/// between the finish and the arena's release, for a start whose release
/// got that far. That last count shows what is still out with every
/// release stage run but the arena's unmap; it is one observation, and no
/// verdict reads it. Where the start is contained with its network
/// function in reach and did not come up, it publishes the end record
/// the start set aside, behind the containment's word to the starter and
/// ahead of the thread's park.
struct Probe {
    /// The starter's clock read behind its first count.
    began: Instant,
    counts: Counts,
    seen: Arc<Mutex<Seen>>,
    /// The end record the start publishes where it is contained with its network function in reach, set aside ahead of its first stage; `None` for a start whose state directory gave no second descriptor, which then publishes no record on that road.
    aside: Option<SetAside>,
}

impl Observer for Probe {
    /// The arena maps its hugepages first, so the drop in free pages from `Stage::Arena` to `Stage::Environment` measures the environment's share.
    fn completed(&mut self, stage: bringup::Stage) {
        let mut seen = shared(&self.seen);
        seen.took = Some(self.began.elapsed());
        let read = match stage {
            bringup::Stage::Arena => &mut seen.arena,
            bringup::Stage::Environment => &mut seen.environment,
            _ => return,
        };
        *read = Some(count(&self.counts));
    }

    /// Where the runtime tells that the release begins, the port's stop has run and the release has given nothing else back: everything else the start acquired is still held.
    fn release_begins(&mut self) {
        second_count(&self.seen, &self.counts);
    }

    /// COUNTS: one read ahead of the arena's unmap, behind the view's drop where the start made a view, kept with whether it made one. No teardown watchdog stands by then, and SIGNAL holds: the read writes no line.
    fn ahead_of_arena_release(&mut self, view: bool) {
        let read = count(&self.counts);
        shared(&self.seen).view = Some((view, read));
    }

    fn released(&mut self, native_log: Option<String>) {
        shared(&self.seen).native = native_log;
    }

    fn unlifted(&mut self, refused: &BootMarkRefusal) {
        shared(&self.seen).unlifted = Some(refused.to_string());
    }

    /// RECORDS: the end record of a start that did not come up and is contained with its network function in reach, attempted here, on the polling thread, behind the containment's notice to the starter and ahead of that thread's park, from what the start set aside. Nothing is asked of the allocator ([`SetAside`]). The thread goes on to its park and the process stays whatever the attempt answers: it answers for a record that is confirmed, and a record can stand under its name, or a staging file beside it, where it answers no.
    fn contained(
        &mut self,
        failed: Stage,
        held: Option<ReleaseStage>,
        times: &[(bringup::Stage, u64)],
    ) {
        if let Some(aside) = &mut self.aside {
            let _published = aside.publish(&self.seen, failed, held, times);
        }
    }
}

/// The park of a start asked to contain, and the public start's
/// supervisor. Asked to contain, by the port behind an unproven stop, by a
/// recovery of the transport or by the teardown watchdog, it parks the
/// asking thread for good: the process keeps its memory held and publishes
/// no end record. It writes none of the environment's native log: the
/// program's supervisor, [`Logged`], writes that log ahead of this park,
/// and the public start, which watches nothing, writes none of it.
/// The runtime
/// tells the containment to every caller ahead of this park.
struct Parked;

impl Supervisor for Parked {
    fn contain(&self) {
        hold_once(HELD_CONTAINED);
    }
}

/// The program's supervisor: [`Parked`] behind the environment's kept
/// native log. It shares the slot the start's stages keep that log in and
/// gives a handle of its own of the error stream to the helper of its
/// log, a thread it makes where it is built, ahead of every stage of the
/// start and so ahead of the port's attach. Asked to contain, it
/// sets SIGINT, SIGHUP and SIGQUIT ignored, as the park does, so that none
/// of them ends the process inside the write's bound; it then has the
/// helper write the log ([`write_log`](Self::write_log)) and parks the
/// asking thread, whatever the write did. So the drivers' probe report of
/// a start that publishes no end record reaches the unit's journal as a
/// best effort. The start's mark of the boot was laid ahead of its arena
/// and stands through both.
///
/// Nothing is allocated behind the request to contain, on the asking
/// thread or on the helper: the helper, its name, its stream and what the
/// two threads share are made ahead, the request is a change of a value
/// under a lock and a wake of the helper, the log is taken out of its
/// slot whole and written from itself, and the asking thread waits by a
/// timed park. A refused allocation ends a Rust process, and this path
/// leads to the park that keeps the process and the memory its device may
/// still reach. This guards against no kill of the process and not against
/// the kernel's own memory killer.
pub(crate) struct Logged {
    /// What this supervisor and the helper of its log share.
    hand: Arc<Hand>,
    /// The helper of the log, from its start to this supervisor's drop;
    /// `None` where its thread could not start, and the log is then not
    /// written.
    helper: Option<JoinHandle<()>>,
}

/// What the program's supervisor and the helper of its log share: the one
/// request the helper waits for, and whether the helper has answered it.
#[derive(Default)]
struct Hand {
    /// The request, made once, by the first containment or by the
    /// supervisor's drop. The lock is held for a read or a change of the
    /// request alone, never across a write or a wait.
    asked: Mutex<Asked>,
    /// Set by the helper where it stands at its wait, with its thread's
    /// start behind it: the supervisor is built only behind this, so what
    /// a thread's start allocates is allocated ahead of every request.
    ready: AtomicBool,
    /// Set by the helper once it has let its stream go behind a request
    /// to write: from then on the helper stands outside every write and
    /// every flush, and a join of it waits for its exit alone.
    written: AtomicBool,
}

/// What the helper of a supervisor's log was asked.
#[derive(Default)]
enum Asked {
    /// Nothing yet: the helper waits, parked.
    #[default]
    Nothing,
    /// To write the kept log, beginning no line past `until`, and to wake
    /// `asker` where the write has ended.
    Write { until: Instant, asker: Thread },
    /// To end with no line written: the start finished with no
    /// containment.
    End,
}

impl Logged {
    /// The supervisor over `kept`, the slot the start's stages fill, and
    /// `err`, a handle of the error stream no other writer of the start
    /// holds. The helper of the log starts here and takes both with it,
    /// and this returns once the helper stands at its wait: a thread's
    /// start allocates on the new thread, and none of that may fall
    /// behind a request to contain. Where the helper's thread cannot
    /// start, the supervisor parks with no line
    /// written, and `err` is dropped here.
    pub(crate) fn over(kept: KeptLog, err: Stream) -> Self {
        let hand = Arc::new(Hand::default());
        let helper = {
            let (hand, maker) = (Arc::clone(&hand), std::thread::current());
            let helper = std::thread::Builder::new().name(format!("{PROGRAM}-log"));
            helper.spawn(move || write_when_asked(&hand, &kept, err, &maker))
        };
        let helper = helper.ok();
        while helper.is_some() && !hand.ready.load(Ordering::Acquire) {
            std::thread::park();
        }
        Self { hand, helper }
    }

    /// SIGNAL: the write ahead of the park, a function of its own beside
    /// it. It asks the helper of the log, which stands ready since the
    /// supervisor was built, to take the kept log out of the slot and
    /// write it line by line through the supervisor's handle of the error
    /// stream, and the asking thread waits on the helper for at most
    /// [`SAID`], by a timed park: a stream that takes no byte, a write
    /// the stream refuses and a helper that is not there each leave the
    /// log cut or unwritten and keep the asking thread from its park no
    /// longer than that. The request and the wait allocate nothing
    /// ([`Logged`]). A line the stream refuses ends the write: the helper
    /// begins no line behind it, since the stream can have taken a part
    /// of the refused line, which the next line would then follow on the
    /// same line. Each line is written and flushed ahead of the next, so
    /// a stream that buffers holds one line at the most where the write
    /// ends. The bound cuts the log as well, and it is one deadline for
    /// both threads, read once where the write is asked: the helper
    /// begins no
    /// line past it, by its own clock. A helper still inside a line's
    /// write or its flush at the bound is left running, with its handle kept and never
    /// joined inside its write, so that one line can go out behind the
    /// park's notice where the stream takes it later, or between two
    /// parts of that notice, which the park writes through the process's
    /// standard error and not in one write; no line follows
    /// it.
    ///
    /// The log goes out once. The slot's lock gives it to one taker, the
    /// helper or the stages' own take behind a release, so a containment
    /// behind a start's last lines finds no log and writes nothing. The
    /// helper takes one request: a second containment asks nothing, waits
    /// for nothing and parks. The write holds
    /// no lock across a write of a line or across the wait, takes no
    /// stream of the start's last lines and joins no helper of theirs. It
    /// reads no record.
    pub(crate) fn write_log(&self) {
        let Some(helper) = &self.helper else {
            return;
        };
        let Some(until) = Instant::now().checked_add(SAID) else {
            return;
        };
        {
            let mut asked = shared(&self.hand.asked);
            if !matches!(*asked, Asked::Nothing) {
                return;
            }
            let asker = std::thread::current();
            *asked = Asked::Write { until, asker };
        }
        helper.thread().unpark();
        while !self.hand.written.load(Ordering::Acquire) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::park_timeout(left);
        }
    }
}

/// The helper of a supervisor's log, on a thread of its own from the
/// supervisor's making on. It blocks SIGXFSZ, SIGPIPE and SIGTTOU on
/// itself, as each helper of a start's lines does ([`within`]), tells
/// `maker`, the thread that builds its supervisor, that it stands ready,
/// and waits,
/// parked, for the one request `hand` gives it. Asked to end, it returns
/// with no line written. Asked to write, it takes the kept log out of
/// `kept` and writes it through `err` as [`Logged::write_log`] states,
/// lets `err` go, marks the write ended and wakes the asking thread; a
/// helper that could not block the three signals writes no line and does
/// the rest. It allocates nothing behind the request: the log leaves its
/// slot whole, and each line is written from the log itself.
fn write_when_asked(hand: &Hand, kept: &KeptLog, mut err: Stream, maker: &Thread) {
    let blocked = write_signals_blocked();
    hand.ready.store(true, Ordering::Release);
    maker.unpark();
    let (until, asker) = loop {
        match &*shared(&hand.asked) {
            Asked::Nothing => {}
            Asked::Write { until, asker } => break (*until, asker.clone()),
            Asked::End => return,
        }
        std::thread::park();
    };
    if blocked && let Some(log) = kept.take() {
        // Each line is a part of the kept log with its line feed: the slot's fill gives the environment's last line its feed, and a noted line brings its own, so no line is copied here.
        for line in log.split_inclusive('\n') {
            if Instant::now() > until {
                break;
            }
            if (err.write_all(line.as_bytes()).and_then(|()| err.flush())).is_err() {
                break;
            }
        }
    }
    // The stream goes ahead of the mark: a stream whose drop writes, as one that buffers does, keeps the mark unset while it does.
    drop(err);
    hand.written.store(true, Ordering::Release);
    asker.unpark();
}

impl Drop for Logged {
    /// Ends the helper of the log and joins it where it stands outside
    /// every write: a start that finished with no containment asks the
    /// helper to end, and a helper that has marked its write ended is at
    /// its return. A helper that was asked to write and has not marked
    /// the write ended can stand inside a line's write for good, so its
    /// handle goes to [`HELPERS`], undropped and unjoined, as the handle
    /// of a lines' helper that passed its bound stays there.
    fn drop(&mut self) {
        let Some(helper) = self.helper.take() else {
            return;
        };
        let unasked = {
            let mut asked = shared(&self.hand.asked);
            let unasked = matches!(*asked, Asked::Nothing);
            if unasked {
                *asked = Asked::End;
            }
            unasked
        };
        if unasked || self.hand.written.load(Ordering::Acquire) {
            helper.thread().unpark();
            forget_payload(helper.join());
        } else {
            HELPERS.keep([helper]);
        }
    }
}

impl Supervisor for Logged {
    fn contain(&self) {
        // The park ignores the terminal's signals where it begins; the write stands ahead of it for up to its bound, so they are ignored from here.
        crate::net::serving::ignore_terminal_signals();
        self.write_log();
        Parked.contain();
    }
}

/// Writes `line` on the error stream. A case's line goes through the print
/// family, which the test harness captures with the case's own output, and
/// first to the case's listener where it set one. A start under its guard
/// writes no line this way: SIGNAL gives its lines to a helper thread, as
/// it gives the usage of refused words.
/// [`complained`] sends pre-guard start refusals and `check` reasons to a helper thread.
/// In test builds, [`complained`] calls `complain` for each line on the calling thread.
fn complain(line: impl Display) {
    #[cfg(test)]
    {
        let line = line.to_string();
        HEARD.with_borrow_mut(|heard| heard.iter_mut().for_each(|hear| hear(&line)));
        eprintln!("{PROGRAM}: {line}");
    }
    #[cfg(not(test))]
    {
        let line = format!("{PROGRAM}: {line}\n");
        let _ = std::io::stderr().lock().write_all(line.as_bytes());
    }
}

/// A case's listener on the error stream: it gets each line where the line
/// is written, so the case reads what stood at that moment.
#[cfg(test)]
pub(crate) type Listener = Box<dyn FnMut(&str)>;

/// A case's witness of the mappings file's rule: it gets the metadata the
/// rule judges, where the rule judges it.
#[cfg(test)]
pub(crate) type Witness = Box<dyn FnMut(&std::fs::Metadata)>;

#[cfg(test)]
thread_local! {
    /// The listener of the case whose steps this thread runs.
    pub(crate) static HEARD: std::cell::RefCell<Option<Listener>> =
        const { std::cell::RefCell::new(None) };
    /// The witness of the case whose steps this thread runs.
    pub(crate) static JUDGED: std::cell::RefCell<Option<Witness>> =
        const { std::cell::RefCell::new(None) };
    /// Whether the next thread the calling thread starts that blocks the
    /// write signals as its first act finds that block refused, a start's
    /// polling thread ([`runtime::spawn`]) or a lines' helper ([`within`]),
    /// whichever the calling thread starts first: the seam through which a
    /// case has such a thread that cannot set its mask.
    pub(crate) static UNBLOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// What a case runs once on the calling thread at that thread's next
    /// step of a handoff of [`within`]: on a helper's thread ahead of its
    /// send, where the helper's job set it, and on a waiting thread behind
    /// the end of its wait and ahead of the drop of its end of the channel.
    /// The seam through which a case puts a send between those two.
    pub(crate) static HANDOFF: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs what a case set for the calling thread's next step of a handoff.
#[cfg(test)]
fn handoff_step() {
    if let Some(step) = HANDOFF.take() {
        step();
    }
}

/// A step that ended otherwise than STATUS asks: its reason on the error stream, and status 1.
fn failed(reason: impl Display) -> u8 {
    complain(reason);
    1
}

/// `complained` waits at most [`SAID`] for a helper to write diagnostics to standard error. Test builds call [`complain`] on the calling thread.
/// `complained` drops the lines if standard error duplication fails, the helper thread fails to start, or the helper fails to block SIGXFSZ, SIGPIPE and SIGTTOU.
fn complained(lines: Vec<String>) {
    #[cfg(test)]
    lines.iter().for_each(complain);
    #[cfg(not(test))]
    if !lines.is_empty()
        && let Ok(err) = std::io::stderr().as_fd().try_clone_to_owned()
    {
        let _ = within(SAID, move || {
            let mut err = File::from(err);
            for line in lines {
                let _ = err.write_all(format!("{PROGRAM}: {line}\n").as_bytes());
            }
        });
    }
}

/// One output stream of a start, as a handle the start owns. A helper
/// thread writes each line to it whole, so no write of a start under its
/// guard takes a lock of the process's standard streams.
pub(crate) type Stream = Box<dyn Write + Send>;

/// The two output streams of one start: `out` takes its `READY` and `END`
/// lines and `err` the lines that say why it ended otherwise than at 0.
pub(crate) struct Streams {
    pub(crate) out: Stream,
    pub(crate) err: Stream,
    pub(crate) swept: Stream,
}

impl Streams {
    /// Duplicates of the process's standard output and standard error that
    /// the start owns. Neither buffers: a line written to one is on its
    /// descriptor when the write returns.
    ///
    /// # Errors
    ///
    /// The error of a descriptor that could not be duplicated.
    fn standard() -> std::io::Result<Self> {
        let out = std::io::stdout().as_fd().try_clone_to_owned()?;
        let err = std::io::stderr().as_fd().try_clone_to_owned()?;
        let swept = err.try_clone()?;
        Ok(Self {
            out: Box::new(File::from(out)),
            err: Box::new(File::from(err)),
            swept: Box::new(File::from(swept)),
        })
    }

    /// A further duplicate of the process's standard error, which the
    /// start's supervisor owns: a containment writes through it and takes
    /// no stream of the start's own lines.
    ///
    /// # Errors
    ///
    /// The error of a descriptor that could not be duplicated.
    fn contained() -> std::io::Result<Stream> {
        let err = std::io::stderr().as_fd().try_clone_to_owned()?;
        Ok(Box::new(File::from(err)))
    }
}

/// The handles of the lines' helpers, each kept from its thread's start. A
/// later call of [`within`] joins a handle here once its thread has
/// finished, which waits for that thread's exit alone, and no handle here
/// is dropped: no helper is detached while it may be exiting, and none is
/// joined while it stands inside a write or a flush. A process that exits
/// with the handle of an ended helper still here has detached nothing and
/// joined nothing inside a write: that is the state this list keeps,
/// though a thread sanitizer names such a thread leaked. The drop of a
/// program's supervisor hands the helper of its log here as well, where
/// that helper was asked to write and has not marked its write ended
/// ([`Logged`]).
pub(crate) static HELPERS: Kept<()> = Kept::new();

/// The step of the lines' helper: runs `job` and sends what it returned on
/// `done` only where the job returned no later than `until` by the clock
/// of the thread that ran it, read once `job` has returned. What a job
/// returned past `until` is dropped here and nothing is sent. A value the
/// send gives back, as it does once the waiting thread's end of the
/// channel is dropped, is dropped here as well: on the thread that ran
/// the job.
pub(crate) fn answered<T>(until: Instant, job: impl FnOnce() -> T, done: &mpsc::SyncSender<T>) {
    let returned = job();
    if Instant::now() <= until {
        #[cfg(test)]
        handoff_step();
        // The waiting thread may have gone on: its end of the channel is dropped then, and the send gives the value back to this thread.
        let _ = done.send(returned);
    }
}

/// Runs `job` on a helper thread and waits for what it returns, with one
/// deadline for both threads: `bound` from where this is entered, so the
/// helper thread's start counts against it. The helper sends what its job
/// returned only where the job returned by that deadline on the helper's
/// own clock ([`answered`]), and this thread waits for what is left of
/// the bound where its wait begins. So a result counts only where the job
/// returned inside `bound` by the clock of the thread that ran it,
/// however late this thread comes to take it.
///
/// The helper blocks SIGXFSZ, SIGPIPE and SIGTTOU on itself ahead of the
/// job and for its life ([`write_signals_blocked`]): a write of the job
/// that one of the three would answer fails as a write, or goes to the
/// terminal, whatever the process's dispositions are, and stops or ends
/// no thread of the process. A helper that could not block them runs no
/// job and drops it.
///
/// The channel between the two threads has no buffered place: the
/// helper's send returns once this thread has taken the value, and gives
/// the value back to the helper once this thread's end of the channel is
/// dropped. So this thread drops what a job returned only where its wait
/// took it, and the helper drops it in every other ending, as it drops
/// the job and what the job captured.
///
/// The helper's handle goes to [`HELPERS`] at its start and is never
/// dropped. A job that has not returned by the deadline is left running
/// and is not joined while it runs: it keeps what it was given, and the
/// process's exit ends it. `None` for such a job, for one that returned
/// past the deadline, for one whose result this thread's wait did not
/// take, for one that unwound and for one whose helper could not block
/// the three signals. `None` as well where the helper thread could not
/// start and for a `bound` past the clock's range: no helper thread has
/// the job then, so it is not run, and it is dropped here, on the calling
/// thread, with what it captured.
pub(crate) fn within<T: Send + 'static>(
    bound: Duration,
    job: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let until = Instant::now().checked_add(bound)?;
    // No place is buffered, so a send succeeds only where this thread takes the value.
    let (done, returned) = mpsc::sync_channel(0);
    let blocked = write_signals_blocked;
    #[cfg(test)]
    let blocked = {
        let refused = UNBLOCKED.take();
        move || !refused && blocked()
    };
    // The helpers of earlier calls that have finished are joined: each join waits for its thread's exit alone.
    HELPERS.join_finished(forget_payload);
    let helper = std::thread::Builder::new().name(format!("{PROGRAM}-lines"));
    let helper = helper.spawn(move || {
        // SIGNAL: the job runs with the three write signals blocked on this thread, or not at all.
        if blocked() {
            answered(until, job, &done);
        }
    });
    // The handle is kept from the thread's start, whatever the thread has done by now.
    HELPERS.keep([helper.ok()?]);
    let left = until.saturating_duration_since(Instant::now());
    let taken = returned.recv_timeout(left).ok();
    #[cfg(test)]
    handoff_step();
    taken
}

/// Writes `line`, which ends with its line feed, to the stream `slot`
/// holds and flushes it, on a helper thread that the caller waits on for
/// at most `bound`, with SIGXFSZ, SIGPIPE and SIGTTOU blocked on that
/// thread ([`within`]). The stream is back in `slot` where [`within`]
/// gave a result: the write and the flush returned inside `bound` by the
/// helper thread's clock, and the caller's wait took what they returned,
/// an error included. Otherwise `slot` stays empty and the stream does
/// not come back. The helper thread drops it then: once its write or its
/// flush has returned or unwound, a result the caller's wait did not take
/// included, and with nothing written where the helper could not block
/// the three signals. Only where no helper thread started does the
/// calling thread drop it, at once and with nothing written.
///
/// # Errors
///
/// The error of a write or a flush the stream refused, `WriteZero` for a
/// write that took zero bytes while bytes of the line remained, and `TimedOut` where [`within`]
/// gave no result or `slot` held no stream. `TimedOut` does not show that
/// the line is missing from the stream: a line can go out whole in time
/// and its result still miss the caller's wait.
/// After a short write, `write_all` retries with the remaining bytes.
/// A stream that takes part of the line and then blocks past `bound` gives `TimedOut`.
pub(crate) fn printed(
    slot: &mut Option<Stream>,
    line: String,
    bound: Duration,
) -> std::io::Result<()> {
    let late = || {
        let late = "no helper thread wrote the whole line in time";
        std::io::Error::new(std::io::ErrorKind::TimedOut, late)
    };
    let stream = slot.take().ok_or_else(late)?;
    let job = move || {
        let mut stream = stream;
        let written = stream
            .write_all(line.as_bytes())
            .and_then(|()| stream.flush());
        (stream, written)
    };
    let (stream, written) = within(bound, job).ok_or_else(late)?;
    *slot = Some(stream);
    written
}

/// [`complained`] waits at most [`SAID`] to write `reason` to standard error. `refused` returns status 1 regardless of the write outcome.
fn refused(reason: impl Display) -> u8 {
    complained(vec![reason.to_string()]);
    1
}

/// [`refused`] for a start whose locks' acquisition swept staging names: `swept`, the sweep's lines, go out ahead of `reason` in the one wait of [`complained`].
fn refused_behind(swept: Vec<String>, reason: impl Display) -> u8 {
    complained(swept.into_iter().chain([reason.to_string()]).collect());
    1
}

/// What one start is given beside its stages: its kind, its words, the
/// credential their key file gave, the identity both its records hold, the
/// state directory it holds open and the mappings read under their lock.
#[derive(Clone, Copy)]
pub(crate) struct Given<'a> {
    pub(crate) kind: Kind,
    pub(crate) words: &'a Start,
    pub(crate) credential: &'a Credential,
    pub(crate) run: &'a str,
    pub(crate) state: &'a HeldDirectory,
    pub(crate) mappings: &'a Mappings,
}

/// What a start's polling thread builds for itself, on that thread: its
/// placement, the bring-up's stages, the arena's platform, the supervisor
/// and the transport its driver is lent. A case adds what it runs between
/// two turns and what it reads where the body ends.
pub(crate) struct Bench<S, P> {
    /// What holding the thread to a CPU the native environment can name
    /// answered, ahead of the stages: [`runtime::placed`]'s answer for the
    /// native bench, and `Ok` for a bench that places no thread. A refusal
    /// ends the start at the thread's stage, with no stage called.
    pub(crate) placed: Result<(), StartError>,
    pub(crate) stages: S,
    pub(crate) platform: P,
    pub(crate) supervisor: Arc<dyn Supervisor>,
    pub(crate) wire: Wire,
    #[cfg(test)]
    pub(crate) between: Box<dyn FnMut(u64)>,
    #[cfg(test)]
    pub(crate) crossed: Box<dyn FnMut(super::burst::BurstReport, Option<runtime::Tally>)>,
}

/// What one start showed: its end record, whether the start ended by its
/// rule for 0 (that record is published and reads `ok`, and no lift of the
/// start's mark of the boot failed), the start's lines
/// for the error stream, in
/// the order its caller writes them, and the environment's native log
/// where the stages kept it.
pub(crate) struct Ran {
    pub(crate) end: Record,
    pub(crate) ok: bool,
    pub(crate) unsaid: Vec<String>,
    pub(crate) native: Option<String>,
}

/// The notice of a client that parks behind a containment: its supervisor's park of the thread that asked, its starter's park on its straight line behind a start or a stop that returned on the containment's notice, and the park of a thread that drops a [`Runtime`] on a report with no release. Each park writes this one line, the first of the two park lines the bind runbook reads, so a containment adds no line for an operator to learn.
pub(crate) const HELD_CONTAINED: &str =
    "a stop of the client's dataplane stayed unproven or passed its deadline";

/// The value an end record's `failed` holds for a served start that came up and whose service then failed.
const SERVICE: &str = "Service";

/// Why the body of a served start returned otherwise than behind its stop, with the reason's line for the error stream.
pub(crate) enum Unserved {
    /// Ready went unreported: the end record reads `ready=false`.
    Unready(String),
    /// The service failed behind a ready that was reported: the end record keeps `ready=true` and its `failed` reads [`SERVICE`].
    Failed(String),
}

/// The word an end record's `failed` holds for a stage that refused: a
/// stage of the bring-up by its own name, and `Thread`, `Memory` or
/// `Driver` for a stage the hosted start adds around the bring-up's.
struct FailedAt(Stage);

impl Display for FailedAt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Stage::Dataplane(stage) => write!(f, "{stage:?}"),
            stage => write!(f, "{stage:?}"),
        }
    }
}

/// The word an end record's `held` holds: the stage the release is held
/// at, by its name, and `none` for a release that ran to its end.
struct HeldAt(Option<ReleaseStage>);

impl Display for HeldAt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(stage) => write!(f, "{stage:?}"),
            None => f.write_str("none"),
        }
    }
}

/// The value an end record's `failed` holds for a start `refused`: the
/// stage that refused, by [`FailedAt`], and `unstarted` for
/// a start that reached no stage. A start that returned on a containment's
/// notice publishes no end record by its starter, so no record holds the
/// word this gives it.
fn failed_at(refused: &StartError) -> String {
    match refused {
        // An invalid arena belongs to the arena's stage, though it is refused ahead of that stage's call, as the bring-up itself names it.
        StartError::Config(ConfigError::Arena(_)) => format!("{:?}", bringup::Stage::Arena),
        StartError::Config(_) | StartError::Started => "unstarted".to_owned(),
        StartError::Contained { .. } => "contained".to_owned(),
        StartError::Stage(refusal) => match (&refusal.stage, &refusal.cause) {
            // A refusal of the bring-up that belongs to none of its stages, an unreadable core, a value its own check refuses or a DMA policy that admits no address mode, reached no stage.
            (Stage::Thread, Failure::Dataplane(_)) => "unstarted".to_owned(),
            (stage, _) => FailedAt(*stage).to_string(),
        },
    }
}

fn no_shard(words: &Start, refused: &StartError) -> Option<String> {
    let slots = matches!(refused, StartError::Config(ConfigError::Slots));
    (slots && words.shard == 0).then(|| "--shard 0 is no shard number: ".to_owned())
}

fn stale(words: &Start, refused: &StartError) -> Option<String> {
    let StartError::Config(ConfigError::Mappings(said)) = refused else {
        return None;
    };
    let file = &words.mappings;
    // The hosted start words its refusal of another instance's or another boot's file, and this reads those words.
    let told = |tag: &'static str| {
        let words = runtime::unheld(&DataplaneError::Inventory(tag));
        *said == format!("{file:?}: {words}")
    };
    if told("instance") {
        let written = MappingsError::Instance;
        return Some(format!(
            "the mappings: {file:?}: {written}; `kestrike-bind` writes this file when it binds this host's network device: "
        ));
    }
    if told("boot") {
        let (differs, clears) = (MappingsError::Boot, runtime::CLEARS_NOTHING);
        return Some(format!("the mappings: {file:?}: {differs}; {clears}: "));
    }
    told("host").then(|| {
        format!(
            "the host: its instance and boot identities could not be read as `kestrike-bind` reads them: the board asset tag's file or the boot ID's is unreadable or stands under a mount, or the mount table is unreadable or fails its check; the mappings {file:?} were held against no identity: "
        )
    })
}

fn unmapped(words: &Start, refused: &bringup::StartError<Infallible>) -> Option<String> {
    let bringup::StartError::Arena(failure) = refused else {
        return None;
    };
    let arena = words.config().arena.validate().ok()?;
    Some(format!("the arena: {}: ", failure.refusal(&arena)))
}

/// One start of a hosted client over the stages `bench` builds on the
/// start's polling thread: COUNTS around the start and its stop, then the
/// end record. The client is the words' own, [`Start::hosted`] under the
/// key file's credential, and its driver is lent the transport `bench`
/// names, the port's for the process's native stages. `lock` is the lock of
/// the mappings' directory, which the start's rig takes: the polling thread
/// holds it from there on and reads, lays and lifts the mark of the boot
/// under it (MARK). `reserve` gives the start's reservation of the process's
/// one environment, which the runtime's start takes on the calling thread
/// ahead of what it builds. `at_ready` gets the
/// ready record of a `serve` that came up, once it is published, and a
/// handle to the runtime's requests, on the calling thread, and returns
/// when the stop was asked for; its error says why ready went unreported,
/// or why the service failed behind it. Either way the
/// calling thread then stops the runtime, whose polling thread runs the
/// one release path. SIGNAL: this writes no line on the error stream.
/// What the start has to say, an unpublished ready record and an
/// unreported ready among it, is kept and returned behind the end
/// record's publication, so a reader that takes no more of that stream
/// delays no release and no record.
///
/// A start that came up and that the runtime reads as leaving its network
/// function in reach does not return: no stop of a
/// port is proven, and the function was not shown stopped where the start
/// ended, its bus mastering off and no request of its own pending, so the
/// device may
/// still reach memory the process hands back at its exit. The attempt at
/// the end record comes first, with `failed` and `held` as a start that
/// returns has them, and the calling thread then parks for good whether or not
/// that attempt published the record, as the supervisor parks a thread
/// asked to contain, so the process keeps that memory and its locks. An
/// unwind of the calling thread behind such a start parks it as well,
/// with no attempt at the end record: a panic of a count, or of
/// `at_ready`, or a panic of the runtime's polling thread inside its
/// bring-up, which the runtime's start or stop resumes on this thread
/// behind the arming of the hold.
///
/// A START THAT DID NOT COME UP AND WHOSE FUNCTION IS IN REACH HAS ITS END
/// RECORD PUBLISHED BY ITS POLLING THREAD: that thread tells the
/// containment, publishes the record the start set aside and parks
/// there, and this call answers `None`, as for every contained
/// start. That is a start whose initialization failed over a function
/// that is not shown stopped, and one refused at its registration, at its
/// port's attach or at its stations whose release is held with no stop of
/// the port proven. This thread's own attempt at the record would ask the
/// allocator, for the refusal, for the record's pairs and for its
/// writer's names, with the function in reach, where a refused allocation
/// ends the process over a device that can still write memory. So this
/// call sets the record aside ahead of the runtime's start, as far as it
/// stands, with room for the whole of it and a descriptor of the state
/// directory ([`SetAside`]), and the start's observer publishes it from
/// there with nothing asked of the allocator. Whatever that attempt
/// answers, such a start leaves for its reader the
/// park's line and the mark of the boot, and its record where the
/// record's rename was made.
///
/// Where the bring-up's call returns, every other start returns: one
/// that did not enter its environment's native initialization, one whose
/// port's stop is proven, and one whose function was shown stopped: its
/// bus mastering off, by a clear that read back or by a read where the
/// start wrote nothing, and no request of its own pending behind that. A
/// supervisor asked to contain, by the port or by the
/// teardown watchdog at its deadline, may hold the polling thread for
/// good; the runtime tells the containment first, so the start or the
/// stop returns contained, with no release. A turn of the serving loop
/// that unwinds contains the runtime as well, with no supervisor asked,
/// and the stop returns contained the same way. Such a start reaches neither
/// this rule nor its end record: the answer is `None`, which tells its
/// caller to park in place of ending, and an unwind of this thread
/// behind the containment parks it here. Its return parks it here as
/// well, with no unwind and no attempt at the end record, where the
/// polling thread had armed this thread's hold by then: behind a turn's
/// unwind that thread goes on to its release, and it arms the hold where
/// the function then reads in reach. Where a
/// start that returns held its release it
/// ends with the hold: the record names the held stage and reads no
/// release that ran to its end.
pub(crate) fn started<P: Platform, S: Stages<P>>(
    given: Given<'_>,
    lock: OwnerLock,
    reserve: impl FnOnce() -> Option<Reservation<'static>>,
    bench: impl FnOnce() -> Bench<S, P> + Send + 'static,
    counts: &Counts,
    at_ready: impl FnOnce(&Record, &Handle) -> Result<(), Unserved>,
) -> Option<Ran> {
    let Given {
        kind,
        words,
        credential,
        run,
        state,
        mappings,
    } = given;
    let first = count(counts);
    let began = Instant::now();
    let seen = Arc::new(Mutex::new(Seen::default()));
    // RECORDS: the end record of a start that is contained where it did not come up is set aside here, ahead of every stage, as far as it stands: what the start is and its first count. Such a start names no stage yet, is not ready and reads no third count.
    let unended = End {
        kind,
        run: run.to_owned(),
        ready: false,
        failed: String::new(),
        held: String::new(),
        page: words.page,
        backing: words.backing(),
        first: first.clone(),
        arena: None,
        environment: None,
        second: None,
        view: None,
        third: None,
    };
    let probe = Probe {
        began,
        counts: Arc::clone(counts),
        seen: Arc::clone(&seen),
        aside: SetAside::over(state, unended),
    };
    // RECORDS: the rig gets the mappings read under the lock of their directory and that lock, which the starter gave up for it.
    let mappings = mappings.clone();
    // THE HOLD OUTLIVES AN UNWIND: this thread pays the hold of a start that came up, or whose bring-up unwound, and that ends with its network function in reach, and its half of that hold stands ahead of the runtime's start, so it drops behind the runtime on every way out of this call, an unwind among them. A stop of the runtime, and its drop in an unwind, that join the polling thread return behind the arming of the hold. On a containment's notice neither joins. The stop returns with no release, this call returns there with nothing that can unwind between, and this thread pays the contained hold in [`guarded`] on its straight line. The runtime's drop in an unwind parks this thread itself. Behind a stop or a drop that joined a polling thread that returned, the release returned and the function was read: where it reads in reach the half parks this thread, and where it reads stopped the process is free to end, on an unwind as on the straight line. The join of a polling thread that unwound outside a turn gives that thread's panic and no release, which the stop resumes on this thread and the drop leaves with the thread. Only the release is missing there: that thread read the function as well, behind its caught unwind, and armed the half where the function was not shown stopped, so the half parks this thread there too. A port that was still started ran its stop in its own drop as that thread's frames went: it cleared the function's bus mastering and read the clear back, or, where that stop stayed unproven, asked the supervisor, whose containment this thread then meets as above. A port that the release had stopped runs no stop there.
    let (owed, pays) = runtime::starter_hold();
    let rig = move |_: &Config| {
        let bench = bench();
        bench.placed?;
        Ok(Rig {
            stages: bench.stages,
            platform: bench.platform,
            supervisor: bench.supervisor,
            mappings,
            guard: Some(lock),
            wire: bench.wire,
            observer: Box::new(probe),
            hold: Some(owed),
            #[cfg(test)]
            between: bench.between,
            #[cfg(test)]
            crossed: bench.crossed,
        })
    };
    let mut unserved = None;
    let config = words.hosted(credential);
    let (ready, refused, release, times) = match runtime::start_over(config, reserve, rig) {
        Ok(runtime) => {
            // COUNTS: a start that came up reads its second count here, behind the start's return. Its polling thread reads it first only behind the port's stop of a release that a turn's unwind began ahead of this read.
            second_count(&seen, counts);
            let second = asked(&shared(&seen).second);
            let times = runtime.stages().to_vec();
            let ready = kind == Kind::Serve && {
                let took = shared(&seen).took.unwrap_or_else(|| began.elapsed());
                let record = Record::default()
                    .with("format", FORMAT)
                    .with("word", kind.word())
                    .with("run", run)
                    .with("first", counted(first.as_ref()))
                    .with("second", second)
                    .with("start_us", took.as_micros())
                    .timed(&times);
                let ended = record
                    .publish(state, READY)
                    .map_err(Unserved::Unready)
                    .and_then(|()| at_ready(&record, &runtime.handle()));
                // READY is a fact of the start's history: a service that failed behind it leaves it reported.
                let ready = !matches!(ended, Err(Unserved::Unready(_)));
                unserved = ended.err();
                ready
            };
            // The stop returns behind the release, which its polling thread runs, or on a containment's notice, with no release.
            (ready, None, runtime.stop().release, times)
        }
        Err(refused) => {
            let (release, times) = match &refused {
                StartError::Stage(refusal) => {
                    (Some(refusal.release.clone()), refusal.times.clone())
                }
                // A start refused ahead of every stage acquired nothing.
                StartError::Config(_) | StartError::Started => {
                    (Some(Ok(ReleaseReport::default())), Vec::new())
                }
                // A contained start returned on the containment's notice: no release is known to have run.
                StartError::Contained { .. } => (None, Vec::new()),
            };
            (false, Some(refused), release, times)
        }
    };
    // RECORDS: a start or a stop that returned on a containment's notice, with no release, reads no third count and publishes no end record and none of the lines behind it on this thread, as a start whose supervisor held its starter published none. Where the notice is of a start that did not come up and whose function is in reach, the polling thread publishes the record the start set aside, behind that notice and by itself.
    let release = release?;
    let third = count(counts);
    let held = HeldAt(release.as_ref().err().map(|held| held.stage));
    let seen = std::mem::take(&mut *shared(&seen));
    // A start that came up names no stage that refused; one whose service then failed names the service.
    let unrefused = if matches!(unserved, Some(Unserved::Failed(_))) {
        SERVICE
    } else {
        "none"
    };
    let end = End {
        kind,
        run: run.to_owned(),
        ready,
        failed: refused.as_ref().map_or(unrefused.to_owned(), failed_at),
        held: held.to_string(),
        page: words.page,
        backing: words.backing(),
        first,
        arena: seen.arena,
        environment: seen.environment,
        second: seen.second,
        view: seen.view,
        third,
    };
    let record = end.record(&times);
    let published = record.publish(state, END);
    // RECORDS: the attempt at the end record comes first, so the exercise reads the start's and the release's results where that attempt published the record. Where the runtime read the start's network function as in reach, the process then stays alive behind that attempt, whether or not it published the record, as under containment: the device may still reach memory of the environment's, and an exit would hand that memory back. The reading is the runtime's own, made on the polling thread where the bring-up's call returned. For a start that came up the polling thread armed this thread's half of the hold there, and the half parks the thread where it drops. A start that did not come up and whose function is in reach does not reach this place: its polling thread told the containment, published the record the start set aside and parked, and the call returned `None` above, with no attempt at the record on this thread (A START THAT DID NOT COME UP AND WHOSE FUNCTION IS IN REACH HAS ITS END RECORD PUBLISHED BY ITS POLLING THREAD).
    drop(pays);
    let line = |(Unserved::Unready(line) | Unserved::Failed(line))| line;
    let mut unsaid: Vec<String> = unserved.into_iter().map(line).collect();
    unsaid.extend(published.as_ref().err().cloned());
    match &refused {
        // The bring-up's own error, as it reads.
        Some(StartError::Stage(refusal)) => match &refusal.cause {
            Failure::Dataplane(error) => {
                let short = unmapped(words, error).unwrap_or_default();
                unsaid.push(format!("the start failed: {short}{error:?}"));
            }
            cause => unsaid.push(format!(
                "the start failed at {:?}: {cause:?}",
                refusal.stage
            )),
        },
        Some(error) => {
            let named = stale(words, error).or_else(|| no_shard(words, error));
            let named = named.unwrap_or_default();
            unsaid.push(format!("the start failed: {named}{error:?}"));
        }
        None => {}
    }
    if let Err(held) = &release {
        unsaid.push(format!("the release held: {held:?}"));
    }
    if let Some(unmet) = end.unmet() {
        unsaid.push(format!("the start ended otherwise than at 0: {unmet}"));
    }
    // MARK: a lift that failed can leave the mark, and the start ends at 1 whatever its record reads.
    if let Some(refused) = &seen.unlifted {
        unsaid.push(format!(
            "the mark of the boot was not lifted from the mappings' directory: {refused}; reboot the host before the next start"
        ));
    }
    Some(Ran {
        end: record,
        ok: published.is_ok() && end.ok() && seen.unlifted.is_none(),
        unsaid,
        native: seen.native,
    })
}

/// Tells the service manager's notify socket `socket` that the unit is
/// ready. The socket is an absolute path, or `@` and the name of a socket
/// of the abstract namespace, as the service manager gives it. The
/// datagram waits at most [`TOLD`] on a socket whose queue is full, so the
/// thread that holds the transport comes back to its stop. A send that a
/// signal interrupts goes again within that wait, so a stop that lands
/// inside it leaves ready reported.
/// `notified` reports readiness only if the socket accepts the datagram before the deadline.
/// `notified` returns `WouldBlock` if the queue stays full until the deadline.
///
/// # Errors
///
/// `InvalidInput` for any other name, and the send's error, `WouldBlock`
/// for a socket that took no datagram in time.
pub(crate) fn notified(socket: &OsStr) -> std::io::Result<()> {
    let datagram = UnixDatagram::unbound()?;
    let began = Instant::now();
    loop {
        // A signal that lands inside the send, the stop's among them, interrupts it: the send goes again for what is left of the wait.
        let left = TOLD.saturating_sub(began.elapsed());
        let left = Some(left).filter(|left| !left.is_zero());
        datagram.set_write_timeout(Some(left.ok_or(std::io::ErrorKind::WouldBlock)?))?;
        let sent = match socket.as_bytes().split_first() {
            Some((b'@', name)) if !name.is_empty() => {
                let address = SocketAddr::from_abstract_name(name)?;
                datagram.send_to_addr(b"READY=1", &address)
            }
            Some((b'/', _)) => datagram.send_to(b"READY=1", Path::new(socket)),
            _ => return Err(std::io::ErrorKind::InvalidInput.into()),
        };
        match sent {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            sent => return sent.map(drop),
        }
    }
}

/// RECORDS' locks of one start: the lock of the mappings' directory and,
/// where the state directory is another, its own.
pub(crate) type Locks = (OwnerLock, Option<OwnerLock>);

/// What a guarded start is given beside its stages: its kind, its words,
/// the credential their key file gave, the identity both its records hold,
/// the mappings read under their lock, and RECORDS' locks.
pub(crate) struct Locked<'a> {
    pub(crate) kind: Kind,
    pub(crate) words: &'a Start,
    pub(crate) credential: &'a Credential,
    pub(crate) run: &'a str,
    pub(crate) mappings: &'a Mappings,
    pub(crate) locks: Locks,
    pub(crate) swept: Vec<String>,
}

/// The error of a ready that went unreported for the reason `error`.
fn unready(error: impl std::fmt::Display) -> Unserved {
    Unserved::Unready(format!("ready went unreported: {error}"))
}

/// A start under SIGNAL: the guard, the start, and for a `serve` that came
/// up the socket of its request words, the ready line, the service
/// manager's notify, the service of those words until its stop, and a
/// loaded stop's reply. Writes the start's lines for the error stream and then the end
/// record's line, under the guard, and returns the step's status.
///
/// The thread that runs this is the start's starter. The polling thread
/// of the start's runtime holds the port and writes no line; the starter
/// writes none itself while that thread holds the port. The ready line
/// and its flush run on a helper thread, which the starter waits on for
/// at most [`TOLD`]; only the starter tells the service manager, and only
/// behind a line that went out whole in that time. A line that did not, a
/// line whose result the starter's wait did not take, and a socket
/// of the request words that could not be bound ahead of it, each is the error of
/// a ready that went unreported: no notify, no service and no wait for a stop, the
/// runtime stopped and an end record that reads `ready=false`. A service
/// whose listener fails behind a ready that was reported ends the start
/// the same way, by the one stop and the one release, with an end record
/// that keeps `ready=true`, names the service as what failed and reads
/// `ok=false`, so the start ends at 1 over a release that held nothing. The ready
/// record published ahead of the line is no proof that the line went
/// out. The last lines run on one helper thread
/// behind the end record's publication, as a best effort the starter
/// waits on for at most [`SAID`]: a stream the ready line's helper did
/// not give back gets no end line, a helper that has not returned is left
/// running with its handle kept ([`HELPERS`]) and is not joined, and a
/// line no reader took changes no status. Each helper writes with
/// SIGXFSZ, SIGPIPE and SIGTTOU blocked on itself, and one that could not
/// block them writes nothing: its line counts as one that did not go
/// out. The
/// environment's native log, which the polling thread's stages kept for
/// this, goes out first among them, line by line.
///
/// The guard is the last thing that can refuse a start ahead of its first
/// count. A start it refuses gives its locks back as this returns. Behind
/// the guard the locks stay with the process to its exit, whatever ends
/// the start: behind a held release the port keeps its device.
pub(crate) fn guarded<P: Platform, S: Stages<P>>(
    locked: Locked<'_>,
    reserve: impl FnOnce() -> Option<Reservation<'static>>,
    bench: impl FnOnce() -> Bench<S, P> + Send + 'static,
    counts: &Counts,
    notify: Option<&OsStr>,
    streams: Streams,
) -> u8 {
    let Locked {
        kind,
        words,
        credential,
        run,
        mappings,
        locks: (lock, own),
        swept,
    } = locked;
    // RECORDS: the lock of the mappings' directory goes to the start's polling thread, the one thread that holds it from here on. A share of that lock stays with the starter, so the process keeps the lock to its exit whatever the polling thread gives back, and so does a handle of its own of the state directory, whose records the starter writes. Both are taken ahead of the guard, so the guard stays the last thing that can refuse the start ahead of its first count.
    let kept = lock.share().and_then(|share| {
        let state = own.as_ref().map_or(lock.directory(), OwnerLock::directory);
        Ok((share, state.try_clone()?))
    });
    let (share, state) = match kept {
        Ok(kept) => kept,
        Err(error) => {
            // The refused start's locks are given back ahead of its line.
            drop((lock, own));
            return refused_behind(swept, format_args!("the start's locks: {error}"));
        }
    };
    let _serving = match Serving::try_installed() {
        Ok(serving) => serving,
        Err(error) => {
            // The refused start's locks are given back ahead of its line.
            drop((lock, own, share));
            return refused_behind(swept, format_args!("the stop signals: {error}"));
        }
    };
    let _kept = std::mem::ManuallyDrop::new((share, own));
    let given = Given {
        kind,
        words,
        credential,
        run,
        state: &state,
        mappings,
    };
    let Streams {
        out,
        err,
        swept: reports,
    } = streams;
    // The output stream, and `None` behind a ready line whose helper did not give it back.
    let mut out = Some(out);
    if !swept.is_empty() {
        let lines: String = (swept.iter())
            .map(|line| format!("{PROGRAM}: {line}\n"))
            .collect();
        let _ = printed(&mut Some(reports), lines, SAID);
    }
    // The requests of a loaded stop, with the connection that awaits their reply.
    let mut loaded = None;
    let held = given.state;
    let at_ready = |ready: &Record, handle: &Handle| {
        // The socket stands ahead of the ready line, so a word that follows the line finds its service. It is bound through the state directory this start holds, the one its records stand in.
        let listener = words::listening(held)
            .map_err(|error| unready(format_args!("the requests' socket: {error}")))?;
        let line = format!("{}\n", ready.line("READY"));
        printed(&mut out, line, TOLD)
            .and_then(|()| notify.map_or(Ok(()), notified))
            .map_err(unready)?;
        // The start serves its requests until the service manager's stop or a loaded stop, or until its listener fails.
        match words::served(&listener, handle, Serving::requested) {
            words::Served::Stopped => Ok(()),
            words::Served::Loaded(requests, asker) => {
                loaded = Some((requests, asker));
                Ok(())
            }
            words::Served::Failed(error) => Err(Unserved::Failed(format!(
                "the service failed behind ready: the requests' socket: {error}"
            ))),
        }
    };
    // NOTHING IS ALLOCATED BEHIND THE NOTICE: the contained reply of a loaded stop is formed here, ahead of the start and so of its stop. Behind a containment's notice this thread stands between that notice and its park, where a refused allocation would end the process the park is there to keep, so it writes bytes it already holds.
    let contained = format!("{}\n", words::contained());
    let ran = started(given, lock, reserve, bench, counts, at_ready);
    // A CONTAINED START STAYS ALIVE: a start or a stop that returned on a containment's notice left its polling thread, or the watchdog's thread that thread waits on, held with what the start acquired, and no release is known to have run. The process is ended only once the host or the device is contained from outside, so this thread answers a loaded stop with the contained reply and then parks for good, with the process's memory and its locks, and writes no end record and none of the lines behind it.
    let Some(Ran {
        end,
        ok,
        unsaid,
        native,
    }) = ran
    else {
        if let Some((_, asker)) = loaded {
            let _ = words::sent(&asker, contained.as_bytes());
        }
        hold_once(HELD_CONTAINED)
    };
    // A LOADED STOP REPLIES BEHIND THE END RECORD: the release ran and the record is published, or `ok` is false; the reply's write is bounded. A contained runtime's reply is the contained one, whatever the record reads.
    if let Some((loaded, asker)) = loaded {
        let _ = words::told(&asker, &loaded.reply(&end, ok));
    }
    // The status is the rule's; the lines repeat the record and its reasons for the unit's journal. SIGNAL: the environment's native log goes out with them, where the stages kept it off the error stream while the start held its port and its locks.
    let last = format!("{}\n", end.line("END"));
    let _ = within(SAID, move || {
        let mut err = err;
        for line in native.iter().flat_map(|log| log.lines()) {
            let _ = err.write_all(format!("{line}\n").as_bytes());
        }
        for line in unsaid {
            let _ = err.write_all(format!("{PROGRAM}: {line}\n").as_bytes());
        }
        let _ = err.flush();
        if let Some(mut out) = out {
            let _ = out.write_all(last.as_bytes()).and_then(|()| out.flush());
        }
    });
    u8::from(!ok)
}

/// The state directory `state` names, admitted as [`private`], with the
/// rule of trust it was admitted by. The step uses the descriptor checked
/// by [`private`] to reach every record.
fn held(state: &Path) -> Result<(HeldDirectory, Trusted), String> {
    let trusted = trust()?;
    let admitted = private(state, trusted)?;
    let held = admitted.held.map_err(|error| error.to_string())?;
    Ok((held, trusted))
}

/// Takes the lock of `held`, the directory the step's walk judged at
/// `directory`, which a refusal names as `what`. Where
/// another holder has it, the lock is tried again every [`LOCK_TURN`] until
/// it is free or `wait` has passed. Each try comes back at once, and a
/// wait of zero is one try.
/// After `WouldBlock`, `taken` schedules a retry if time remains. A sleep
/// overrun can delay a retry past the end of `wait`, and that retry takes
/// a lock that is free by then.
///
/// # Errors
///
/// `taken` returns the line of another holder when a try fails with
/// `WouldBlock` and `wait` has elapsed since the first try began. For
/// acquisition errors other than `WouldBlock`, `taken` returns the lock's
/// line immediately.
fn taken(
    held: &HeldDirectory,
    directory: &Path,
    what: &str,
    wait: Duration,
) -> Result<OwnerLock, String> {
    let began = Instant::now();
    loop {
        let waited = match OwnerLock::acquire_held(held, directory) {
            Ok(lock) => return Ok(lock),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => began.elapsed(),
            Err(error) => return Err(format!("{what}: {}", unlocked(directory, &error))),
        };
        let Some(left) = wait.checked_sub(waited).filter(|left| !left.is_zero()) else {
            return Err(format!("another holder has the lock of {what}"));
        };
        std::thread::sleep(left.min(LOCK_TURN));
    }
}

fn unlocked(directory: &Path, error: &std::io::Error) -> String {
    match OtherDirectory::of(error) {
        Some(other) => elsewhere(directory, other),
        None => format!("taking the lock `{LOCK_NAME}`: {error}"),
    }
}

/// `what` labels `directory` in both sweep diagnostics and refusal messages.
fn swept(
    report: &[crate::bind::KeptStaging],
    what: &str,
    directory: &Path,
    lines: &mut Vec<String>,
) {
    for line in report {
        let line = line.located(directory, crate::bind::KEPT_ACT);
        lines.push(format!("{what}: {line}"));
    }
}

/// Sets SIGTERM to its default action and opens it on the calling thread,
/// which a start does ahead of its first lock: a process started with
/// SIGTERM ignored would lose a stop that arrives ahead of the guard, and
/// one started with it blocked would keep that stop pending past its
/// locks and the removal of the records. A stop that reached a start
/// launched with SIGTERM ignored ahead of this call is lost all the same,
/// and the default action ends no process that is the first of its PID
/// namespace. The action is the process's, so
/// it is set only under the claim a start's guard holds, taken here and
/// given back as this returns: a start in a process where another start's
/// guard stands is refused ahead of the change, and that guard's handler
/// stays the signal's action.
///
/// # Errors
///
/// The refusal of a claim while a guard of the process, or another claim,
/// holds SIGTERM, with nothing changed, and the error of a disposition or
/// a mask the kernel refused.
fn stoppable() -> std::io::Result<()> {
    let _claim = Serving::claimed()?;
    // SAFETY: `SIG_DFL` selects the kernel's default action, and the call changes the disposition of SIGTERM alone.
    if unsafe { libc::signal(libc::SIGTERM, libc::SIG_DFL) } == libc::SIG_ERR {
        return Err(std::io::Error::last_os_error());
    }
    let term = crate::net::serving::only(libc::SIGTERM);
    // SAFETY: `term` is an initialized set, and a null old mask is valid.
    match unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const term, std::ptr::null_mut()) }
    {
        0 => Ok(()),
        refused => Err(std::io::Error::from_raw_os_error(refused)),
    }
}

/// What stands ahead of a start over the process's native stages: the two
/// directories admitted as private, their locks, MARK and RECORDS under
/// the locks, the mappings, read from the entry pinned under their lock,
/// which is held to a local file system type, to the rule of owner and to
/// a client's inventory, and the start's identity. The state directory's
/// lock is tried again for up to `wait` by the rule of [`taken`]: a try
/// at or past the end of that time that finds another holder refuses the
/// start. No step here reads the mount table for
/// the proc rule: each directory, and the pinned entry, is judged by the
/// file system its own descriptor reads. `host` is the host whose boot ID
/// a standing mark is read against.
///
/// # Errors
///
/// Why the start cannot run, as a line for the error stream: among them
/// the line of a mark of the boot that refuses the start, which names the
/// reboot, the line of mappings that are no client's inventory, which
/// record a storage controller, as an owner's do, or no network interface, and the
/// line of a state directory whose whole end record names a held release
/// and the line of one whose end record's read failed for another cause
/// than the entry's absence, each of
/// which stands under the locks and ahead of the sweep and the removal and
/// leaves both records and their staged files as they are. The
/// locks the refused start took are given back as this returns, ahead of
/// that line.
pub(crate) fn admitted_on(
    host: &Host,
    words: &Start,
    wait: Duration,
    lines: &mut Vec<String>,
) -> Result<(Locks, Mappings, String), String> {
    let found = std::fs::metadata(&words.state);
    if found.as_ref().is_ok_and(|entry| !entry.is_dir()) {
        return Err(format!("--state names no directory: {:?}", words.state));
    }
    let trusted = trust()?;
    let state = private(&words.state, trusted).map_err(|refused| format!("--state: {refused}"))?;
    if let Err(error) = found {
        return Err(format!("--state: {:?}: {error}", words.state));
    }
    let directory = words.mappings.parent();
    let directory = directory.ok_or("--mappings names no directory")?;
    let bound = private(directory, trusted)
        .map_err(|refused| format!("the mappings' directory: {refused}"))?;
    let entry = bound.path.join(MAPPINGS_NAME);
    // RECORDS: a `check` holds the state directory's lock and a `stop` holds none, so only the state directory's lock is waited for. A mappings' directory that is another directory has a lock neither of them takes, and a holder of it, a binding or another client's start, refuses this start at once; where the two are one directory its lock is the state directory's.
    let state = state.held;
    let state = state.map_err(|error| format!("the state directory: {error}"))?;
    let bound = bound
        .held
        .and_then(|held| Ok((held.alias_of(&state)?, held)));
    let (alias, bound) = bound.map_err(|error| format!("the mappings' directory: {error}"))?;
    let one = match alias {
        Alias::Other => false,
        Alias::Same => true,
        Alias::Mounts(bound, state) => {
            return Err(two_mounts(&words.state, state, directory, bound));
        }
    };
    let patience = if one { wait } else { Duration::ZERO };
    let mut lock = taken(&bound, directory, "the mappings' directory", patience)?;
    swept(
        &lock.take_kept(),
        "the mappings' directory",
        directory,
        lines,
    );
    let mut own = match one {
        false => Some(taken(&state, &words.state, "the state directory", wait)?),
        true => {
            // `taken` checked the mappings' path. Sharing its lock requires `words.state` to reach the same directory.
            let reached = lock.is_at(&words.state);
            reached.map_err(|error| match OtherDirectory::of(&error) {
                Some(other) => format!("the state directory: {}", elsewhere(&words.state, other)),
                None => format!("the state directory: {error}"),
            })?;
            None
        }
    };
    if let Some(own) = &mut own {
        swept(&own.take_kept(), "the state directory", &words.state, lines);
    }
    let pin = pinned(&lock, &entry).map_err(|refused| format!("--mappings: {refused}"))?;
    let state = own.as_ref().map_or(lock.directory(), OwnerLock::directory);
    // RECORDS: a whole end record whose release held is the durable word of an unresolved stop. A start that parked behind its attempt at that record printed no `END` line, and the one notice it attempted names no run and no stage, so the record is the one word it left that names the run and the stage. The sweep and the removal below would take it with its staged file, so a start that reads one is refused here, under its locks, with both records and their staged files as they stand. A start whose read of the end record failed for another cause than the entry's absence cannot tell whether such a word stands there, so it is refused the same way and removes nothing. An end record that reads as none goes on to the removal.
    match End::read(state, trusted) {
        Ok(end) if end.held != "none" => {
            let (held, rest) = clipped(&end.held, SHOWN);
            return Err(format!(
                "the state directory: its end record names run={}, whose release held at {}{rest}: that stop is unresolved, and a start begins here only once that record is gone",
                end.run,
                held.escape_debug()
            ));
        }
        Err(Unread::Failed(why)) => {
            return Err(format!(
                "the state directory: {why}: this start removes nothing, and a start begins here only once that record reads or is gone"
            ));
        }
        Ok(_) | Err(Unread::Absent | Unread::Unmade(_)) => {}
    }
    // MARK: the mark of the boot is read here, under both locks and ahead of the sweep, the removal of the earlier run's records, the guard and the first count. The end record's read stands ahead of it and removes nothing, so a start that either read refuses has removed no record and no mark: only a start that neither refuses removes a stale mark. The host's boot ID is the one the bind stamps its record by, read only where no mount covers it. A refused start leaves the mark and the records as they stand.
    let boot = host.shown_instance_and_boot().map(|(_, boot)| boot);
    lock.admit_boot(boot.as_deref())
        .map_err(|refused| format!("the mappings' directory: {refused}"))?;
    let (removed, kept) = crate::bind::KeptStaging::parted(crate::bind::sweep(state, &RECORDS));
    swept(&removed, "the state directory", &words.state, lines);
    if !kept.is_empty() {
        let kept = crate::bind::KeptStaging::joined(&kept, &words.state, crate::bind::KEPT_ACT);
        return Err(format!("the state directory: {kept}"));
    }
    // RECORDS: the name of the requests' socket is the start's own only as a socket. An entry of another kind under it is not this program's, so the start refuses it here, ahead of the removal of the records, and leaves it and them as they stand.
    match state.link_metadata(OsStr::new(words::SOCKET)) {
        Ok(entry) if !entry.file_type().is_socket() => {
            let name = words::SOCKET;
            return Err(format!(
                "the state directory: its entry {name} is no socket"
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("the {} entry: {error}", words::SOCKET)),
    }
    // RECORDS: the socket's staging name is the start's own only as what an earlier start left of its bind. That goes here; any other entry under the name refuses the start, ahead of the removal of the records, with the entry and them as they stand.
    words::unstaged(state, trusted)?;
    // The end record goes first: a removal cut short between the two leaves a ready record alone, which no step reads as a start that ended. The socket of an earlier start's requests goes with them.
    for name in [END, READY, words::SOCKET] {
        Mappings::remove_in(state, OsStr::new(name))
            .map_err(|error| format!("the {name} record: {error}"))?;
    }
    // RECORDS: the mappings file chooses the devices, so it is held to the directories' rule of owner and mode, on the descriptor whose bytes are decoded: the rule judges the file the read opened, whatever file the entry names before or behind that open.
    let mut ruled = None;
    let admit = |entry: &std::fs::Metadata| {
        #[cfg(test)]
        JUDGED.with_borrow_mut(|judged| judged.iter_mut().for_each(|judged| judged(entry)));
        let admits = owned(entry, trusted);
        ruled = (!admits).then(|| held_by(entry));
        admits
    };
    let mappings = pin
        .map_err(MappingsError::Io)
        .and_then(|pin| OwnerLock::mappings_of(&pin, admit));
    let named = &words.mappings;
    if let Some(held_by) = ruled {
        return Err(format!(
            "the mappings file {named:?} is to be a regular file that root or this user owns and no other user can write: {held_by}"
        ));
    }
    let mappings = mappings.map_err(|error| format!("the mappings: {named:?}: {error}"))?;
    // A CLIENT'S INVENTORY: the role is held here, on the mappings this start decoded, ahead of the guard, the first count and every stage.
    client_record(&lock, &mappings)
        .map_err(|refused| format!("the mappings: {named:?}: {refused}"))?;
    let run = identity(Path::new(RUN))?;
    Ok(((lock, own), mappings, run))
}

/// `identity` accepts at most [`RUN_BYTES`] bytes from `source`. It judges
/// the trimmed text and returns the text as read, a line feed at its end
/// included.
///
/// # Errors
///
/// `identity` returns an error if `source` cannot be opened or read, or
/// if it exceeds [`RUN_BYTES`] bytes.
/// `identity` requires `source` to be a regular file. It returns an error
/// for a FIFO, a directory or a device node.
/// `identity` returns an error if reading `source` as UTF-8 fails, if its
/// trimmed text is empty, or if `kernel_run` rejects the trimmed text.
pub(crate) fn identity(source: &Path) -> Result<String, String> {
    let run = Host::regular(source).and_then(|source| Host::fitting(source, RUN_BYTES));
    let run = run.map_err(|error| format!("the start's identity: {error}"))?;
    let Some(run) = run else {
        return Err(format!(
            "the start's identity: its source holds more than {RUN_BYTES} bytes"
        ));
    };
    if run.trim().is_empty() {
        return Err("the start's identity: the kernel gave none".to_owned());
    }
    if !kernel_run(run.trim()) {
        let run = shown(run.trim());
        return Err(format!(
            "the start's identity: {run} is no identity as the kernel spells one"
        ));
    }
    Ok(run)
}

/// A start over the process's native stages: what [`admitted_on`] gives on the running host, with
/// `wait` as the bound of its wait for the state directory's lock, then
/// the guarded start over [`native_bench`] with `streams` as its
/// output and, beside them, the handle of the error stream its supervisor
/// writes the kept native log through where it is asked to contain. A
/// start refused ahead of its first count, the guard's refusal
/// included, gives its locks back ahead of its line on the error stream.
pub(crate) fn native(
    kind: Kind,
    words: &Start,
    wait: Duration,
    notify: Option<&OsStr>,
    counts: &Counts,
    (streams, contained): (Streams, Stream),
) -> u8 {
    let bench = move || native_bench(spdk_sys::RTE_MAX_LCORE, contained);
    let stages = (Environment::reserve, bench);
    native_on(
        &Host::system(),
        (kind, words),
        wait,
        stages,
        counts,
        notify,
        streams,
    )
}

/// [`native`] on `host`, the host of [`admitted_on`], over `stages`: the
/// start's reservation of the process's one environment and the bench its
/// polling thread builds, as [`guarded`] takes them.
pub(crate) fn native_on<P: Platform, S: Stages<P>>(
    host: &Host,
    (kind, words): (Kind, &Start),
    wait: Duration,
    (reserve, bench): (
        impl FnOnce() -> Option<Reservation<'static>>,
        impl FnOnce() -> Bench<S, P> + Send + 'static,
    ),
    counts: &Counts,
    notify: Option<&OsStr>,
    streams: Streams,
) -> u8 {
    // WORDS: the credential is read first, so a key file the loader refuses costs no lock, no record and no count.
    let credential = match credential(words) {
        Ok(credential) => credential,
        Err(reason) => return refused(reason),
    };
    let mut swept = Vec::new();
    let (locks, mappings, run) = match admitted_on(host, words, wait, &mut swept) {
        Ok(admitted) => admitted,
        Err(reason) => return refused_behind(swept, reason),
    };
    let locked = Locked {
        kind,
        words,
        credential: &credential,
        run: run.trim(),
        mappings: &mappings,
        locks,
        swept,
    };
    guarded(locked, reserve, bench, counts, notify, streams)
}

/// What the polling thread of a start over the process's native stages
/// builds for itself: its own placement on a CPU below `limit`, the native
/// environment's bound on a core's number, as the library's start places
/// its polling thread, then [`native_stages`], the running host's platform,
/// the supervisor that parks behind those stages' kept log, which it
/// writes through `contained`, its own handle of the error stream
/// ([`Logged`]), and the port's own transport for its driver. The
/// placement stands first, ahead of the
/// bring-up's read of the thread's CPU.
pub(crate) fn native_bench(limit: u32, contained: Stream) -> Bench<Native, LinuxPlatform> {
    let stages = native_stages();
    let supervisor = Arc::new(Logged::over(stages.kept_log(), contained));
    Bench {
        placed: runtime::placed(limit),
        stages,
        platform: LinuxPlatform,
        supervisor,
        wire: Wire::Port,
        #[cfg(test)]
        between: Box::new(|_| {}),
        #[cfg(test)]
        crossed: Box::new(|_, _| {}),
    }
}

/// SIGNAL: the stages [`native`] has its polling thread build, the process's
/// native calls in the form that keeps the environment's native log: their
/// environment stage puts that log aside, for the start's last lines or
/// for its supervisor's write ahead of a park, and
/// writes none of it to the error stream while the start holds its arena
/// and its locks.
pub(crate) fn native_stages() -> Native {
    Native::keeping_log()
}

/// `stop` runs `program` with `arguments` as the service manager's stop of the unit, whatever the state directory and its records read, so a unit that is still coming up gets its stop too.
/// Before running `program`, `stop` reads the run and both counts of a complete ready record with [`served_start`]. It treats the end record as absent only when the lookup reports a missing entry.
/// `stop` reads the end record by STATUS when `program` exits 0 and the pre-run checks found a complete ready record and a missing end entry. The end record must match the ready record on `run`, `first`, and `second`.
/// A stop that found no complete ready record before `program` has no start to bind the end record to and ends at 1.
/// `program` runs before every line `stop` writes on the error stream, so a reader that takes none of that stream delays no stop.
/// The state directory keeps one end record: a start that begins there between `program`'s return and the read of the end record removes it, and the stop of a start that met its rule then ends at 1.
fn stop(state: &Path, program: &OsStr, arguments: &[OsString]) -> u8 {
    let state = held(state);
    let before = state.as_ref().map(|(state, trusted)| {
        let up = served_start(state, *trusted);
        (state, *trusted, up, state.link_metadata(OsStr::new(END)))
    });
    let ran = Command::new(program).args(arguments).status();
    let before = match before {
        Ok(before) => Some(before),
        Err(refused) => {
            complain(format_args!("--state: {refused}"));
            None
        }
    };
    match ran {
        Ok(status) if status.success() => {}
        Ok(status) => return failed(format_args!("the stop's words ended at {status}")),
        Err(error) => return failed(format_args!("the stop's words did not run: {error}")),
    }
    let Some((state, trusted, up, stood)) = before else {
        return 1;
    };
    match stood {
        Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => {
            return failed("an end record stood ahead of the stop's words: no served start was up");
        }
        Err(error) => {
            return failed(format_args!(
                "the end record could not be looked up ahead of the stop's words: {error}"
            ));
        }
    }
    let Some(up) = up else {
        return failed(
            "no whole ready record stood ahead of the stop's words: the end record behind them is bound to no start",
        );
    };
    match End::read(state, trusted) {
        Ok(end) if end.run != up.run => failed(format_args!(
            "the end record is another start's than the one that was up: it names run={}, and the ready record named run={}",
            end.run, up.run
        )),
        // A start records the same `first` and `second` counts in its ready and end records.
        Ok(end) if end.first != up.first || end.second.as_ref() != Some(&up.second) => {
            failed(bounded(format!(
                "the ready and end records of run={} disagree on their counts: the end record holds first={} second={}, and the ready record held first={} second={}",
                up.run,
                counted(end.first.as_ref()),
                asked(&end.second),
                counted(up.first.as_ref()),
                counted(up.second.as_ref())
            )))
        }
        Ok(end) if end.kind == Kind::Serve && end.ok() => 0,
        Ok(end) => failed(bounded(format!(
            "the end record reads no stop that freed: {}: {}",
            end.unmet().unwrap_or("it is the record of a start-fail"),
            end.record(&[]).line("END").escape_debug()
        ))),
        Err(Unread::Absent) => failed("the state directory holds no whole end record: none stands"),
        Err(Unread::Failed(why) | Unread::Unmade(why)) => failed(bounded(format!(
            "the state directory holds no whole end record: {why}"
        ))),
    }
}

/// `check`'s `RESULT` line, with its line feed, from `state`'s end record
/// and the host's
/// count, which `counts` reads behind the record, so the count is one the
/// recorded start had ended ahead of. `ok` is true only where the state
/// directory was admitted, both were read, the host's count equals the
/// recorded first count, the record reads a release that ran to its end,
/// and the start met its own rule with the host's count as its third: the
/// pages the environment holds to the process's exit are back by then,
/// so a start whose own third count fell short of them can read `ok` true
/// here while its own status and record read otherwise. `reason_code`
/// names the first of these that fails.
/// The environment retains its pages until process exit, so the third count is measured while those pages are still allocated.
/// After process exit, `check` compares the host's count with the first count.
/// `state` is the state directory the step holds the lock of, with the
/// rule of trust it admitted the directory by, which the end record is
/// held to as well, or the
/// reason code of a step that could not: `check:state` for a directory it
/// could not admit or lock, and `check:running` where another holder has
/// the lock. A start holds the lock until its process exits; another
/// `check`, a `kestrike-bind` bind or release of a state directory that
/// `kestrike-bind` wrote, or another program that locks the directory can
/// hold it as well.
///
/// When `check` judges an end record, its diagnostic pairs the cause with the record's `run`, `word`, and `ok` values.
pub(crate) fn check(
    state: Result<(&HeldDirectory, Trusted), &'static str>,
    counts: &mut dyn FnMut() -> Option<Free>,
) -> (String, Option<String>) {
    let end = state.map(|(state, trusted)| {
        End::read(state, trusted).map_err(|unread| match unread {
            Unread::Failed(why) | Unread::Unmade(why) => why,
            Unread::Absent => unended(state, trusted),
        })
    });
    // `check` reads the host's hugepage count only while it holds the state directory's lock. A start can hold that lock until its process exits.
    let host = end.as_ref().ok().and_then(|_| counts());
    let (code, cause) = match (&end, &host) {
        (Err(refused), _) => (Some(*refused), None),
        (Ok(end), None) => {
            let read = end.as_ref().map_or_else(String::clone, judged);
            let cause =
                format!("the host's free hugepages under {HUGEPAGES} could not be read; {read}");
            (Some("check:count"), Some(cause))
        }
        (Ok(Err(unread)), _) => (Some("check:record"), Some(unread.clone())),
        (Ok(Ok(end)), Some(host)) => {
            let (code, cause) = compared(end, host);
            (code, Some(format!("{}: {cause}", judged(end))))
        }
    };
    let said = cause.map(|cause| bounded(format!("{}: {cause}", code.unwrap_or("check: ok"))));
    (result(code, None, None), said)
}

/// The `RESULT` line of a check, with its line feed: `ok` true where
/// `reason` is none, else false with `reason` as the code; `open` and
/// `first_hit_ms` as given, each null where it is none; and every other
/// key of the cell's result line null. `check` gives neither, and
/// `check requests` gives what the service's status states of them.
fn result(reason: Option<&str>, open: Option<&str>, first_hit_ms: Option<u64>) -> String {
    let ok = reason.is_none();
    let quoted = |text: Option<&str>| text.map_or("null".to_owned(), |text| format!("\"{text}\""));
    let (open, reason) = (quoted(open), quoted(reason));
    let first_hit_ms = first_hit_ms.map_or("null".to_owned(), |ms| ms.to_string());
    format!(
        "RESULT {{\"ok\": {ok}, \"open\": {open}, \"reason_code\": {reason}, \"format_version\": null, \"first_hit_ms\": {first_hit_ms}, \"refill_s\": null}}\n"
    )
}

fn compared(end: &End, host: &Free) -> (Option<&'static str>, String) {
    let counted_host = counted(Some(host));
    match &end.first {
        None => (
            Some("check:first"),
            "it holds first=unread, so the host's count has no first count to equal".to_owned(),
        ),
        Some(first) if first != host => (
            Some("check:unequal"),
            format!(
                "the host's count reads {counted_host}, and the record holds first={}",
                counted(Some(first))
            ),
        ),
        Some(_) if end.held != "none" => {
            let (held, rest) = clipped(&end.held, SHOWN);
            let held = held.escape_debug();
            (
                Some("check:release"),
                format!("the release held at {held}{rest}"),
            )
        }
        Some(_) => match end.unmet_with(Some(host)) {
            Some(unmet) => (
                Some("check:start"),
                format!("{unmet}, with the host's count, {counted_host}, as its third count"),
            ),
            None => (
                None,
                format!("the host's count, {counted_host}, equals its first count"),
            ),
        },
    }
}

fn judged(end: &End) -> String {
    let (run, word) = (&end.run, end.kind.word());
    match end.unmet() {
        None => format!("the end record names run={run} word={word} ok=true"),
        Some(unmet) => format!("the end record names run={run} word={word} ok=false ({unmet})"),
    }
}

fn unended(state: &HeldDirectory, trusted: Trusted) -> String {
    match Record::read(state, READY, trusted) {
        Err(Unread::Absent) => "no end record and no ready record stand".to_owned(),
        Err(Unread::Failed(why) | Unread::Unmade(why)) => {
            format!("no end record stands, and {why}")
        }
        Ok((pairs, last)) => match served(&pairs, &last) {
            Some(up) => format!(
                "no end record stands, and the ready record names run={}",
                up.run
            ),
            None => "no end record stands, and the ready record is none a `serve` published whole"
                .to_owned(),
        },
    }
}

/// `check` for the state directory `state` names: the line [`check`]
/// gives, rendered while the step holds the state directory's lock and
/// written to `out` once it has dropped the lock, so a reader that takes
/// none of the line holds no lock and no start beside it. The line stands
/// ahead of the refusal's line on the error stream. Returns the step's
/// status: 0 once `out` took the line whole and flushed, 1 where it did
/// not. `checked` waits at most [`SAID`] for the error stream to take its diagnostics ([`complained`]).
pub(crate) fn checked(
    state: &Path,
    counts: &mut dyn FnMut() -> Option<Free>,
    out: &mut dyn Write,
) -> u8 {
    // STATUS: a start keeps the state directory's lock until its process exits, so the lock in this step's hands puts the host's count behind that exit. The lock is tried once: the step answers at once, and a start beside it waits for the lock in its place.
    let mut report = Vec::new();
    let lock = trust()
        .and_then(|trusted| Ok((private(state, trusted)?, trusted)))
        .map_err(|refused| (refused, "check:state"))
        .and_then(|(admitted, trusted)| {
            let lock = admitted
                .held
                .and_then(|held| OwnerLock::acquire_held(&held, state));
            let mut lock = lock.map_err(|error| match error.kind() {
                std::io::ErrorKind::WouldBlock => (
                    "another holder has the lock, and this step cannot tell which: it can be a start that names this directory and has not exited, another check, a kestrike-bind bind or release where kestrike-bind wrote this directory, or another program that locks it"
                        .to_owned(),
                    "check:running",
                ),
                _ => (unlocked(state, &error), "check:state"),
            })?;
            report = lock.take_kept();
            Ok((lock, trusted))
        });
    let held = lock
        .as_ref()
        .map(|(lock, trusted)| (lock.directory(), *trusted));
    let (line, said) = check(held.map_err(|(_, code)| *code), counts);
    // RECORDS: the lock goes back here, ahead of the write, which can wait on its reader.
    let refused = lock.err();
    let written = out.write_all(line.as_bytes()).and_then(|()| out.flush());
    let mut lines = Vec::new();
    swept(&report, "--state", state, &mut lines);
    let refused =
        refused.map(|(refused, code)| format!("{code}: --state: {refused}; no record was read"));
    let unwritten = written.as_ref().err();
    let unwritten = unwritten.map(|error| format!("standard output: {error}"));
    // The standard-output write and flush determine the exit status, so the caller waits at most [`SAID`] for diagnostics.
    complained(
        lines
            .into_iter()
            .chain(refused)
            .chain(said)
            .chain(unwritten)
            .collect(),
    );
    u8::from(written.is_err())
}

/// Runs the step `args` name, with `notify` as the service manager's notify
/// socket, and returns the program's status: 0 by STATUS, 1 for a step that
/// could not run or ended otherwise, 2 for words the program refuses, whose
/// usage is a best effort the call waits on for at most `SAID`, and 2 for a
/// `format-set` that printed no set. A
/// `check`, a request word, a `check requests` and a call with refused
/// words leave SIGXFSZ blocked on the
/// calling thread.
/// `complained` sends pre-guard start refusals and `check` reasons to a helper thread. The call waits at most `SAID` for the helper.
/// A helper whose write the error stream has not taken by then keeps running behind the call's return, with its duplicate of that stream, until its write returns or the process exits.
/// In test builds, `complained` calls `complain` on the calling thread for each line, including usage.
/// The word `format-set` takes no lock and reads no state
/// directory: it prints the format set of the program's build and returns the
/// status of `rollout::print::word`, 0 or 2, which leaves SIGXFSZ ignored in
/// the process.
///
/// This is a process's entry point: a start that reaches the bring-up keeps
/// the locks of its two directories until the process exits, whatever the
/// status, so a caller that goes on running holds them. A start called
/// while another start of the process holds its SIGTERM guard ends at 1
/// ahead of its first lock and leaves that guard's handler in place.
pub fn run_client(args: impl IntoIterator<Item = OsString>, notify: Option<OsString>) -> u8 {
    let step = match parse(args) {
        Ok(step) => step,
        Err(error) => {
            // SIGNAL: the usage goes out on a helper thread that blocks SIGXFSZ, SIGPIPE and SIGTTOU on itself ahead of its write (`within`), behind the block of SIGXFSZ on this thread: a line that meets the file size limit, or a pipe whose reader closed, fails as a write, a line of a background job goes to its terminal, and the refused words end at 2. A thread whose mask the kernel did not change writes no line, and neither does a helper that could not block the three.
            // STATUS: the line is a best effort, as a start's last lines are. The helper writes it through a duplicate of the error stream, its handle goes to `HELPERS`, and this thread waits on it for at most `SAID`, so a stream whose reader takes no byte keeps the line and never the status.
            if file_size_signal_blocked() {
                complained(vec![format!("{error}\n{USAGE}")]);
            }
            return 2;
        }
    };
    match step {
        Step::Start(kind, words) => {
            // SIGNAL: a write at the process's file size limit comes back to the start as that write's error, so the start ends by its record and status. Set ahead of the streams and of every lock.
            if let Err(error) = crate::soak::limits_as_errors() {
                return refused(format_args!("the file size limit's signal: {error}"));
            }
            // SIGNAL: a stop ahead of the guard ends the process by the signal, whatever disposition and mask of SIGTERM the start was started with. Set ahead of the first lock.
            if let Err(error) = stoppable() {
                return refused(format_args!("SIGTERM: {error}"));
            }
            // CORE: a successful `setrlimit` call sets both `RLIMIT_CORE` limits to 1 byte.
            match crate::soak::core_bounded() {
                Ok(true) => {}
                // Startup waits at most `SAID` for the core-limit warning, even when the write to stderr blocks.
                Ok(false) => complained(vec![format!(
                    "the core limit: {}",
                    crate::soak::CORE_AT_ZERO
                )]),
                Err(error) => return refused(format_args!("the core limit: {error}")),
            }
            // SIGNAL: the start writes through duplicates of its own, taken here, ahead of every lock and stage.
            let streams =
                Streams::standard().and_then(|streams| Ok((streams, Streams::contained()?)));
            let streams = match streams {
                Ok(streams) => streams,
                Err(error) => return refused(format_args!("the output streams: {error}")),
            };
            let notify = notify.as_deref();
            let counts: Counts = Arc::new(Mutex::new(|| free_hugepages(Path::new(HUGEPAGES))));
            native(kind, &words, LOCK_WAIT, notify, &counts, streams)
        }
        Step::Stop {
            state,
            program,
            arguments,
        } => stop(&state, &program, &arguments),
        Step::Check { state } => {
            // SIGNAL: each writing thread must block SIGXFSZ before writing. After the calling thread blocks SIGXFSZ and duplicates standard output, only its `RESULT` write and flush determine the exit status. If the file size limit cuts the line short, the step exits with status 1. `complained` ignores errors writing the reasons and uses a helper thread outside test builds.
            if !file_size_signal_blocked() {
                return 1;
            }
            // STATUS: the line goes out through a duplicate of standard output, taken ahead of the lock. The process's own handle reports a write that fails with a bad descriptor, as on a descriptor open for reading alone, as done; a write through the duplicate returns its error.
            let out = std::io::stdout().as_fd().try_clone_to_owned();
            let mut counts = || free_hugepages(Path::new(HUGEPAGES));
            match out {
                Ok(out) => checked(&state, &mut counts, &mut File::from(out)),
                Err(error) => refused(format_args!("standard output: {error}")),
            }
        }
        Step::Ask { state, ask, line } => {
            // SIGNAL and STATUS, as for `check`: the step's line goes out with SIGXFSZ blocked on this thread, through a duplicate of standard output, so a write the descriptor refuses ends the step at 1.
            if !file_size_signal_blocked() {
                return 1;
            }
            let reply = admitted_state(&state)
                .and_then(|(held, trusted)| words::asked(&held, &state, trusted, &line, ask.wait()))
                .and_then(|reply| said(&format!("{reply}\n")).map(|()| reply));
            match reply {
                // A word exits by its reply: 0 where the step passed, which a first word of `ok`, whole, says.
                Ok(reply) => u8::from(words::passed(&reply).is_none()),
                Err(refused) => failed(refused),
            }
        }
        Step::CheckRequests {
            state,
            seed,
            cycle,
            threads,
            gets,
            arm,
        } => {
            // The check holds no lock: the service it reads is a start that is up. SIGNAL and STATUS, as for `check`.
            if !file_size_signal_blocked() {
                return 1;
            }
            let status = admitted_state(&state)
                .and_then(|(held, trusted)| words::asked(&held, &state, trusted, "status", TOLD));
            let told = status.as_deref().ok();
            let reason = words::check(told, seed, cycle, (threads, gets), arm);
            let (open, first_hit_ms) = words::opened(told, seed, arm);
            // The verdict's line goes out first; why no status was read follows on the error stream.
            let written = said(&result(reason, open, first_hit_ms));
            if let Err(unread) = status {
                complain(unread);
            }
            match written {
                Ok(()) => 0,
                Err(refused) => failed(refused),
            }
        }
        Step::FormatSet => crate::failover::rollout::print::word("kestrike-client"),
    }
}

/// Admits `state`, a request word's state directory, by the rule of the
/// program's directories, and returns the rule of owner it was admitted
/// by, which the word holds the socket to: the socket a word connects to
/// is an entry of a directory no other user can change, and itself one of
/// root's or of this user's. `admitted_state` returns an open handle to
/// the same directory it checked.
fn admitted_state(state: &Path) -> Result<(HeldDirectory, Trusted), String> {
    let admitted = trust().and_then(|trusted| Ok((private(state, trusted)?, trusted)));
    let (admitted, trusted) = admitted.map_err(|refused| format!("--state: {refused}"))?;
    let held = admitted
        .held
        .map_err(|error| format!("{state:?}: {error}"))?;
    Ok((held, trusted))
}

/// Writes `line`, which ends with its line feed, through a duplicate of
/// standard output. The process's own handle reports a write that fails
/// with a bad descriptor as written; the duplicate reports it as it fails.
fn said(line: &str) -> Result<(), String> {
    let out = std::io::stdout().as_fd().try_clone_to_owned();
    let written = out.and_then(|out| File::from(out).write_all(line.as_bytes()));
    written.map_err(|error| format!("standard output: {error}"))
}
