//! The two client cases of an exercise of the supervised lab owner on a host pair: `fill` writes a set of
//! keys through the owner and `check` reads them back and prints one `RESULT` line. Both are ignored by
//! default and run on the client host as the module's other client cases do, as root with the client's
//! ENI bound by `kestrike-bind`; each drives the client through the module's helpers, which are generic
//! over the transport, and the plain cases below run the same code over the module's simulated owner.
//! The module also holds the exercise's two cases of the owner host, which its last section states.
//!
//! The owner is the lab owner's process under its supervisor, no case of this module. Its configuration
//! names what the cases take from the module's constants: the endpoint of [`client_config`], the owner's
//! port [`OWNER_PORT`] and, for the client, the port [`CLIENT_PORT`]. The client's principal and its key
//! are the carried key file's line at the client's index, so the configuration's `put` line names that
//! principal for `fill`.
//!
//! ```text
//! env KESTRIKE_MAPPINGS=FILE KESTRIKE_PEER=OWNER-ADDRESS KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_BYTES=N KESTRIKE_EXERCISE_GENERATION=N \
//!     [KESTRIKE_EXERCISE_FIRST_KEY=N] [KESTRIKE_EXERCISE_PASSES=N] [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::fill --nocapture
//! env KESTRIKE_MAPPINGS=FILE KESTRIKE_PEER=OWNER-ADDRESS KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_BYTES=N KESTRIKE_EXERCISE_GENERATION=N \
//!     KESTRIKE_OPEN_LINE=FILE [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::check --nocapture
//! ```
//!
//! - `KESTRIKE_MAPPINGS`, `KESTRIKE_PEER` and `KESTRIKE_CLIENT` are read as the module's other client
//!   cases read them.
//! - `KESTRIKE_PRINCIPAL_KEYS` is the owner's principal key file as the owner's `init` wrote it, carried
//!   to the client: an absolute path in a directory that only root or the caller can write, a regular
//!   file of mode 0600 or narrower and of 64 KiB at the most. It holds one line a client in peer order.
//! - `KESTRIKE_EXERCISE_KEYS` is the count of keys, from 1; `KESTRIKE_EXERCISE_FIRST_KEY` is the number
//!   of the first, 0 where unset. A key's number is at most 255, [`KEY_MAX`]: a first key and a count
//!   that pass it are refused ahead of the first PUT. The count is held to 255 as a key's number is, so
//!   `check`, which reads from key 0, reads the keys 0 to 254 at the most.
//! - `KESTRIKE_EXERCISE_BYTES` is an object's length, from 9, the length of an object's head
//!   ([`HEAD_LEN`]), to the module's body cap. `fill` and `check` each refuse a shorter one by the word's
//!   name, ahead of the bring-up.
//! - `KESTRIKE_EXERCISE_GENERATION` is the generation of the objects, a whole number of 64 bits: it is
//!   the version each PUT carries, and an object's bytes are its key's number and its generation, as the
//!   object's head, and bytes derived from the two behind it, so `check` holds no record of a fill. The
//!   head tells two keys, and two generations of one key, apart at every length the words admit. A GET
//!   names a key and no version:
//!   `check` holds the generation of what it reads by the object's bytes alone and sees nothing of the
//!   version a PUT carried.
//! - `KESTRIKE_EXERCISE_PASSES` is the count of `fill`'s passes, a whole number of 32 bits from 1, 1
//!   where unset. Each pass PUTs the same keys at the next generation: the generation of the input plus
//!   the number of the pass, wrapping at 64 bits.
//! - `check` reads the keys from 0 at the stated generation, in one pass, and follows neither of the two
//!   words that `fill` alone takes: it refuses a `KESTRIKE_EXERCISE_FIRST_KEY` other than 0 and a
//!   `KESTRIKE_EXERCISE_PASSES` other than 1, each by its name, ahead of its bring-up. It compares no
//!   two ranges of keys: a fill from another first key can write keys that a check from 0 reads, and
//!   whoever orders the two keeps their keys apart. A load that a
//!   signal or an unpublished PUT ends stops inside a pass, so the generation its keys stand at does
//!   not follow from its words; its closing line names the last PUT that ended published, or the
//!   generation that was tried and the outcome's word for one that did not. A fill of several passes
//!   that ran to the end of its count is checked at its last pass's
//!   generation, given to `check` as its own.
//! - `KESTRIKE_OPEN_LINE` is the carried copy of the serving owner's open file, `open` of its state
//!   directory: the newest open line and its line feed, a regular file of 4,097 bytes at the most.
//!
//! `fill` ends in one of three ways, each behind the close of its session and the stop of its port, with
//! one closing line that says in words whether the port's DMA stop was proven; an end without that proof
//! fails the case. Under the lane's supervisor, which panics where a stop is lost, such a stop ends in
//! that panic with no closing line, so the line's words for a stop that is not proven are reached only
//! where the stop returns its error. The line is written behind the runner's return: where neither the
//! body's stop nor the runner's own is shown, the runner holds the process, and no closing line is
//! written. At the first PUT that does not end `Published` it fails, with that
//! PUT's key, the generation that was tried and the outcome's word in the line: a PUT that ended
//! `Unknown`, or with no outcome inside the patience, may or may not have published, so the line names
//! no generation that the key stands at. At the end of its passes it waits the owner's capture ceiling
//! ([`CAPTURE_CEILING_NS`]) behind the last PUT and passes; the wait lets a capture pass fall due and
//! proves no checkpoint. And at `SIGTERM` it stops itself: the case installs the serving module's
//! handler, which stores the signal's number, the request flag and the process's stop words, each a
//! store on an atomic, and does nothing else; a `fill` process reads the flag and the signal's name
//! alone. The load reads the flag right ahead of each PUT, behind the object's
//! bytes: behind a reading that shows the signal it starts no further PUT, so a signal that comes
//! behind that reading meets one more PUT. The load lets the PUT in flight end
//! inside the case's patience and ends the wait it keeps behind its last pass, which reads the flag
//! between slices of at most 100 ms ([`SLICE_US`]); it passes with a line that names the signal, the last
//! pass and the load's last PUT. The handler's path stands behind every timed part: no figure is taken
//! between the signal and the exit.
//!
//! These are the ends of a load whose session opened. Where none opens, the client's initialization
//! refused or no session inside the patience, the case takes its transport
//! back, stops its port and fails with the closing line of a fill that opened no session, which names
//! the cause of a refused initialization; `check` ends there with `check:session` and writes the same
//! words, behind its port's stop as its other lines. The words of
//! the load, the client's index, the key file, the mappings file and the owner's address are read ahead
//! of the bring-up: one that is refused fails the case as the
//! module's other client cases fail theirs, with no port to stop. `check` reads the open file there as
//! well, and fails there where `KESTRIKE_OPEN_LINE` is unset. A file that is refused, or that holds no
//! open line, fails nothing at that place: the case brings its port up, opens no session, stops the
//! port and writes its `RESULT` line with `ok` false and `check:open-line`, behind that stop as its
//! other lines. The key file and the open file are
//! read there as regular files of a bounded length, opened without a wait: a path that is a FIFO, a
//! directory or a device is refused, so no case waits on such a path with its port up. Behind the
//! bring-up a client case reads no file, and a body that unwinds ends the case behind the runner's own
//! stop of the port's function, which holds the process where that stop is not shown.
//!
//! The handler stands in the case's own frame, from the case's first act until its runner has returned
//! or unwound: across the bring-up, the body, the port's stop and the runner's release, and across the
//! runner's fallback stop behind a body that unwound. A `SIGTERM` during
//! the bring-up or the opening of the session ends the load ahead of its first PUT, behind the same close
//! and stop, and a `SIGTERM` anywhere in that span, a second one among them, sets the flag and ends
//! nothing by itself. `check` runs its runner in the same frame, under the same handler, from its
//! bring-up until the runner has returned or unwound. It reads no flag: a `SIGTERM` during `check` sets
//! the flag and ends nothing, and the case's one pass ends by its own bounds, behind its port's stop.
//! Under its port a client case's own code writes nothing to its standard streams, since a write
//! that no reader takes would wait with the port up: `fill` keeps the count of its passes that published
//! whole, the close report and the closing line, `check` the close report and the `RESULT` line, and
//! each writes them behind its runner's return, a failed case among them. What `fill` keeps is the same
//! for every count of passes, a load that no run ends among them: it holds no line for a pass. `fill`
//! fails there too, so a failed fill has run the
//! runner's release. Two writes stand under the port all the same, neither of them the case's own code.
//! The runner writes its startup report to standard error, once, behind the bring-up and ahead of the
//! body: `check_report` of `net/ena_hardware_tests.rs`, the first act of the callback that
//! `served_under` gives the bring-up. And a panic under the port, as that of a body's `unwrap` or of
//! the assertion on a GET with no outcome inside the patience, writes its message through the panic
//! hook ahead of the unwind, with the runner's fallback stop behind it. Where the reader of standard
//! error has stopped taking, each of the two waits with the port up: the first ahead of every reading
//! of the flag, so a `SIGTERM` ends nothing until the reader takes again, and the second ahead of the
//! fallback stop. The cases install no panic hook of their own, which would reach every case of the
//! test executable. A `SIGKILL`, as every other end that the handler does not serve, is a kill of a
//! process that holds a card's queues: the card can go on writing into memory that was the process's and
//! can send such memory to the other host. So `fill` and `check` each run on a host that carries no
//! other measured owner,
//! no other job and no process whose memory matters, and no counted run is taken on that host behind such
//! an end of either ahead of a reboot of the host by a platform reset; a kexec is none. A process of
//! either case whose port's
//! stop has not returned inside the case's patience is
//! ended by no signal either: the plan of its run names a stop of the run there, the host is held, and
//! its restoration is that reboot, by the request of the hold-device runbook's step M1 for a program
//! that holds no named files, as a hosted client (`docs/runbooks/failover/RB-hold-device.md`). Neither
//! sentence asks that reboot of a host that reads an IOMMU that contains the function: there the end of
//! the process takes the function's reach away. The mark of the boot stands on such a host all the
//! same. The runner's start lays the mark in the state directory of the mappings file whatever IOMMU
//! its host reads, where an owner lays it only on a host that reads none that contains its devices,
//! and lifts it behind a release that shows the port's stop; a process that ended otherwise, by a kill
//! or held, leaves it. Under a mark of the running boot the next start over that directory is refused,
//! as are the directory's binds and releases, and no case's start proves a client's function quiet: the
//! way past the mark is a boot of the host, behind which the next start removes the mark as a stale
//! one.
//!
//! Each PUT of a fill asks for the module's time to live, [`PUT_TTL_MS`], six hours of the owner's clock,
//! and the owner keeps the object's end in whole seconds, rounded down. `check` cannot tell a key that
//! ended its life from one that was lost: either reads as a miss, `check:miss` behind a fresh open and no
//! fault behind a warm or a cold one.
//!
//! `check` reads keys 0 to the count less one at the generation it is given and prints
//! `RESULT {...}` on standard output, one JSON object of six members and no other:
//!
//! - `ok`: true where the session is active and either the line reads `opened fresh`, its tenure is the
//!   first of its shard generation, at activated epoch 2, and every key read with exact bytes, or the
//!   line reads `opened warm` or `opened cold` at a later tenure and every key read with exact bytes or
//!   as a miss. A value that the case did not read never makes it true. The case is given no generation
//!   of the seed, so it does not tell a first tenure behind a flip from the seed's own.
//! - `open`: `warm`, `cold` (also for `opened fresh`) or `refused`, from the carried line; `null` where
//!   the line does not read.
//! - `reason_code`: the line's own words for an accepted open (`opened warm`), the first word of the
//!   refusal for a refused one, and `check:<fact>` for a rule of the checker that failed:
//!   `check:open-line` (the line does not read, or its tenure is not the session's), `check:session`
//!   (no session opened), `check:fresh-later-tenure`, `check:first-tenure-not-fresh`, `check:miss` (a
//!   key missed behind a fresh open), `check:bytes` (a key read whole with another body, one of another
//!   length among them) and `check:read` (a read that ended otherwise, that of an object that carries
//!   metadata among them: the read states a metadata cap of 0).
//! - `first_hit_ms`: the milliseconds from the case's start to the first key that read with exact
//!   bytes; `null` where none did. It is the client's own time, with its bring-up and the opening of its
//!   session, and no time of the owner's restart: the cell's records give a recovery's first hit this
//!   name, and this figure is none.
//! - `format_version` and `refill_s`: `null`. The case reads neither: the line and the session carry no
//!   format version, and the case refills nothing.
//!
//! The line is for the exercise's own reader, which takes the object behind the tag as JSON. It is no
//! input of the cell's gated check: that reader (`resulted` of the gated hardware cases) refuses an
//! object whose `format_version` is no whole number.
//!
//! The session's READY carries caps, a shard and a tenure and names no volume, and no input names one, so
//! the case holds the carried line to the session by its tenure alone. The value of `ok` fails no case:
//! `check` passes where it printed its line and its port's stop was proven. The line is written behind
//! that stop and behind the runner's return, also where the stop was not proven or the runner unwound
//! behind the body, at its release of the dataplane; either fails the case behind the line, so its
//! reader takes it together with the case's own end. The line is written only where the runner comes
//! back: where neither the body's stop nor the runner's own is shown, the runner holds the process, and
//! no line is written. A read whose request gives no outcome, and one whose request does not retire,
//! each fail the case inside the module's patience: in neither is a `RESULT` line printed, which a
//! reader takes as no result.
//!
//! # The owner side
//!
//! Two further ignored cases run on the owner host, as root: the cases of the hardware lane's profiles
//! `owner-supervised` and `owner-supervised-sigkill`. Each drives the lab build of the owner program by
//! its words and binds the volume inside itself, so it is given no mappings file. The volume is one whose
//! data may be lost, and `scripts/bind-holders.sh` showed no process that holds it right ahead of the
//! case's start. In the first case one probe runs between that scan and the bind: the `start` of the
//! program that `KESTRIKE_OWNER_DEFAULT_BINARY` names, which as a default build binds nothing and ends
//! at status 2. Each case runs on a host that carries no other measured owner, no client of another
//! run, no other job and no process whose memory matters. An owner lays the mark of the boot where its
//! configuration sets `no_iommu` and its host reads no IOMMU that contains its devices. Behind a kill of
//! an owner that laid it the mark
//! of the boot and the pool's files are left, and that host is restored as the profiles' texts state: by
//! the owner's next start under the mark, which proves its devices quiet and lifts the mark, or, where
//! that start is refused, by what the hold-device runbook asks. No time and no rate taken on that host
//! between a case's end and that restoration is counted.
//!
//! - `KESTRIKE_OWNER_BINARY` is the path of the lab build of the owner program, which the workspace
//!   lane's step `lab-owner` makes on the host. It names the program that issues the words. The process
//!   that serves is the executable of the unit's `ExecStart`, which must be the same build; the case
//!   does not compare the two.
//! - `KESTRIKE_OWNER_CONFIG` is the owner's configuration, the file its supervisor's unit reads.
//! - `KESTRIKE_OWNER_BIND` is the bind command: its program by an absolute path and its words, one space
//!   between two.
//! - `KESTRIKE_OWNER_STATE` is the owner's state directory, where the bind writes its mappings file. Each
//!   case requires that file absent ahead of its `start` and present behind it, so a directory that the
//!   bind never wrote gives no witness of a release. Ahead of its first act on the host each case loads
//!   the file of `KESTRIKE_OWNER_CONFIG` with the owner's loader and requires its state directory, which
//!   the owner program's words and the serving child use, to be this word: a configuration that does
//!   not load and one over another directory fail the case by the words' names, with nothing run. The
//!   bind's directory is held to the same word by the two readings of the mappings file, so the three
//!   words name one directory. No plain case holds the two readings: they are of the bound
//!   host alone.
//! - `KESTRIKE_OWNER_DEFAULT_BINARY`, for the first case alone, is a default build of the owner program.
//! - `KESTRIKE_SERVE_SECONDS` is the time from the readiness line to the stop, 600 where unset; a value
//!   that is set and is no whole number, one that is no text among them, is refused by name. It is a
//!   word of a run by hand: neither profile declares it, and the lane hands a case no `KESTRIKE_` word
//!   that its profile does not declare, so a lane's run serves the 600 seconds. In the second case the
//!   wait of `supervised-restart` can move the stop past that time.
//!
//! The first case runs the default build's `start`, which ends at status 2 with nothing on standard
//! output (`observe: default-build status 2 ...`). The build prints its refusal on standard error, which
//! the case does not compare, and the probe hands it the bind program with none of its words, so the
//! probe does not show that a default build binds nothing. The case then runs the lab build's `start`
//! with the bind command, prints that word's report of a bind at status 0 as
//! `observe: bind status=0 line=...` and its readiness line, `owner supervised and serving`, serves its
//! time, runs `stop`, and releases the binding with the bind program's `--release --state-dir` and
//! `--volume`, which names the volume of the readiness line: the tool holds the directory's record to
//! that volume ahead of every device lock and refuses a record of another. Once the
//! tool has ended at status 0 with `released` as its one verdict and the mappings file is gone it prints
//! `observe: release status 0 ...`. A refused bind, a release that left its record and a release whose
//! verdict is another or stands beside another, as where the tool found nothing to release, print no
//! such line. The second case runs no default build; half its time behind its readiness line it runs
//! `kill` and `supervised-restart` and prints the kill's note and the restart's line as `observe:`
//! lines: of each command's output the one line that opens with the command's word, both behind its
//! reading that each names the volume and the incarnation of the readiness line. Witnesses of another
//! child's kill are printed by no run.
//!
//! Both cases run under a configuration that sets `no_iommu` as under any other. An owner lays the mark
//! of the boot ahead of its bring-up where that key is set and its host reads no IOMMU that contains its
//! devices, and lifts it behind a stop that it proved; a killed owner lifts none. Where the killed owner
//! had laid the mark, the supervisor's next start behind the second case's
//! kill runs under that mark: it proves its devices quiet, lifts the mark
//! and ends with status 10, and the start behind it serves. The restart's line can then name a successor
//! two incarnations behind the killed one, with that successor's start and service as its times, so the
//! time from the kill to the service holds the start that proved. Where the killed owner had laid no
//! mark, under a configuration without the key or on a host whose IOMMU contains its devices, the
//! supervisor's next child serves. The case holds the line to the killed
//! child alone and to no number of the successor. Where the start under the mark is refused, it ends
//! with status 10 as well and leaves the mark; the supervisor starts the next child behind it, and while
//! each is refused `supervised-restart` waits, up to the lane's deadline of the case. The hold-device
//! runbook (`docs/runbooks/failover/RB-hold-device.md`) then restores the host. No recorded run has
//! shown a restart under the mark.
//!
//! No run of either case on a host is recorded. The owner's first start over a fresh volume makes the
//! volume's two first records, the volume's and the shard's (`first_records` of the owner program's
//! `run/start.rs`), behind the admission of its assignment and ahead of its store client's open. So a
//! child of the unit can reach `Serving` over a volume that no earlier run seeded, and the second case
//! its kill; over records of its own volume, host and reach a start goes on from them. `init` writes
//! neither the volume's record nor the shard's, `reset` seeds nothing, and the cases call neither:
//! they require only that no mappings file stands ahead of their `start`. A start also finishes a
//! creation that was cut behind the volume's record. Two kinds of store give no serving child. Over a
//! shard's record of another volume, host or reach, and over a volume's record that no first start
//! left where the shard's is absent, the start is refused ahead of any write. Beside a shard's record
//! that stands with no record of its volume, as a soak's store leaves it and as the loss of the
//! volume's record does, the start makes none, so a child that comes as far as its read of the two
//! ends there, `rerun` at status 3. Each such child ends short, and the supervisor starts the next
//! behind it. `start` waits for a serving child only while its unit stays active and ends short where the
//! unit reads `inactive` or `failed`; behind such children the unit stays active, so the wait has no
//! end of its own. The cases give `start` and
//! `supervised-restart` no bound of their own: the lane's deadline bounds a case, and a run by hand has
//! none.
//!
//! The first case waits its serve time behind one reading of readiness and reads no service in between:
//! an owner that ended behind its readiness line still gives a `stop` at status 0 and the case's last
//! witness. The second reads a service once more, through `supervised-restart`, which ends at 0 only
//! where a child behind the killed one reached `Serving`; it can end ahead of its `stop` at three
//! readings behind its serve time's half: the status of `kill`, the status of `supervised-restart`, and
//! the child that the kill's note and the restart's line name.
//!
//! A case that ends short restores nothing, and what restores the host follows from the stage the case
//! reached. A case that ended ahead of its `start`, on a mappings file that stood there or at a probe of
//! the default build that ended with status 2 and nothing on its standard output, bound nothing: no unit
//! is stopped and nothing is released for it, and such a file
//! is an earlier run's. One end ahead of the `start` is otherwise: the probe hands its program the words
//! `start --config FILE --` and the bind program, so a program that did start there, which another
//! status of the probe or a line on its standard output shows, may have bound; that end is restored as
//! one from the `start` on. From its `start` on the volume can be bound and the unit started:
//! `kestrike-owner stop --config` stops the unit, and
//! `kestrike-bind --release --state-dir` of the state directory restores the devices its mappings file
//! records. Where the transcript holds a readiness line, that release names the line's volume as well,
//! `--volume V`, as the case's own does, so that it restores a record of that volume and no other.
//! Under a mark of the running boot that release is refused, and with the unit stopped no
//! supervisor starts an owner: a start of the supervisor's unit,
//! `systemctl start kestrike-owner@<i>.service` for the configuration `<i>.conf`, makes the owner's next
//! start under the mark, which lifts it where its proofs pass, and the unit's stop and the release
//! follow it; where that start is refused the hold-device runbook restores
//! the host. From the second case's readiness line on, the kill is taken as sent: the case prints its
//! kill's line only behind a restart that ended at 0, so a transcript that ends at the readiness line
//! does not show that no kill was sent. From that line on the host first awaits the deployment owner's
//! containment and is restored as behind a kill. What a failure behind the kill leaves follows from its
//! place. One ahead of the `stop`, at the status of `kill` or of `supervised-restart` or at the child
//! that their lines name, has stopped nothing and released nothing. One at the `stop` has run it: the
//! unit stands as that `stop` left it, and nothing is released. One at the release has stopped the unit
//! and run the release, and the case's message names what the release gave: another status, another
//! verdict or a second one, or a mappings file that still stands; the record and the devices stand as
//! that release left them. The lane's gate reads the deployment
//! owner's abrupt-death evidence for a
//! profile that runs, and a run by hand of the second case reads none, so whoever starts it holds that
//! evidence first.
//!
//! # The owner side: one kill inside a written minute
//!
//! A third owner-side case has its body here, `killed_in_its_minute`, and the plain cases of this
//! module run that body over stand-ins. Its ignored entry stands with its profile's row of the
//! manifest or not at all, and this tree holds neither: the selector refuses an ignore attribute with
//! no registry row, and the lane's registry refuses a row that no profile names. The body starts the
//! owner as the two cases above do, by the parts
//! of their body, and sends one signal by one run of `kill`, inside a minute that its order wrote
//! down ahead of the run. It releases nothing: the volume stays bound, and the host is for its
//! provider to stop. It takes the four words `KESTRIKE_OWNER_BINARY`, `KESTRIKE_OWNER_CONFIG`,
//! `KESTRIKE_OWNER_BIND` and `KESTRIKE_OWNER_STATE` as above, and five more. Each of the five is
//! required and is refused by its name, ahead of every act on the host, where it is unset, no text
//! or of another form:
//!
//! - `KESTRIKE_OWNER_KILL_MINUTE_US` is the minute, `A..B`: two readings of the owner host's boot
//!   clock in microseconds, A below B and B at most 60,000,000 behind A. The case reads the boot
//!   clock that `kestrike-owner kill` prints in its note (`BootClock` of the kernel crate), which
//!   counts a suspend.
//! - `KESTRIKE_OWNER_KILL_BOOT` is the ID of the boot whose clock gave A and B, as the kernel prints
//!   it in `/proc/sys/kernel/random/boot_id`. The case reads the running boot's ID as the bind tree
//!   does, ahead of its `start` and again at its last look: in another boot the same two numbers name
//!   another minute.
//! - `KESTRIKE_OWNER_KILL_HOLD` is the absolute path of the hold's file, by which the run's holder
//!   stops the signal. Whatever stands there is a hold, and so is a path that does not read for
//!   another reason than that nothing stands there.
//! - `KESTRIKE_OWNER_KILL_READY` is the absolute path of the ready file, by which the run's holder
//!   says that the client side is ready. The file is absent ahead of the case's `start`, so one that
//!   stands at the last look came inside this run. It holds one line and its line feed,
//!   `ready volume=V incarnation=N reader_pid=P reader_start_us=T first_answer_us=T`: the volume and
//!   the incarnation of the child that the reader's first answer came from, the reader's process ID,
//!   and the reader's start and its first answer as readings of the boot clock of the reader's host,
//!   the first answer not ahead of the start.
//! - `KESTRIKE_OWNER_KILL_END` is `stop` or `serve`, the case's end behind the restart's line.
//!
//! `KESTRIKE_OWNER_RESTART_SECONDS` is the bound of `supervised-restart`, 300 where unset, and
//! `KESTRIKE_SERVE_SECONDS` the time from the readiness line to the `stop`, as above; each is a word
//! of a run by hand, as above. For this case an order may put one program
//! in the bind command's place, with its words: a program that runs the bind runbook's steps, starts
//! the binder, looks behind the bind in the shell that bound, runs `init`, and ends at 0 only where
//! each of them answered as wanted, so that the unit is else never asked for. It prints the binder's
//! own line that opens with `bound `. The case takes the bind's witness from `start` as the two cases
//! above do and adds no judgment of its own.
//!
//! THE RULE of the case: it sends at most one signal, and only where every one of these held at its
//! last look, and that look lies inside the written minute: the running boot is the minute's, the
//! child that it looked at is the serving child of its own start, the client side is ready, and no
//! hold stands. In every other state it runs no `kill`, says which one failed, and ends as no pass.
//!
//! Behind its readiness line the case waits for A. Where the clock reads A or later at the readiness
//! line, gives no reading, or reads behind B at the end of the wait, the case ends there. The last
//! look has this order. The boot: the running boot's ID is the word's. The child: one run of
//! `status` shows the record's newest start as the volume and the incarnation of the readiness line
//! in the phase `Serving`, with no end of that child; the case keeps that child by its volume, its
//! incarnation, its process ID and the time of its `start` line. The ready file names that volume
//! and that incarnation. Last the hold: nothing stands at its path. Behind the child, the ready file
//! and the hold the case reads the clock, which must lie inside A..B, and prints one line with that
//! reading (`observe: the child of the look ...`, `observe: the client side is ready ...`,
//! `observe: no hold stands ...`). Then it runs `kill` once. Whatever that run gives, the case runs
//! it no second time. It holds the run to status 0 and to one note, the note to the child of the
//! look by those four values, and both readings of the note, `before_us` and `after_us`, to A..B,
//! prints the note (`observe: kill ...`), and reads the hold once more: a hold that stands behind
//! the send is no pass. A note of another child is no pass, and the line says that another child was
//! signalled. The case then runs `supervised-restart` inside its bound and ends the word's process,
//! its own helper and no child of the supervisor, where the bound passes: the product's wait has no
//! end over a successor that ended for good. It holds the restart's line to the child of the
//! readiness line as the second case does and prints it. Under `stop` it serves the rest of its time,
//! runs `stop`, holds it to status 0 and to the line `stop unit=kestrike-owner@<i>.service
//! state=inactive` of the configuration `<i>.conf`, and prints that line. Under `serve` it runs no
//! `stop` and waits for nothing: the owner is a unit of the host and serves on. Its last line opens
//! with `observe: the volume stays bound` under both ends and says which end it was; under `serve`
//! it says that no stop was made.
//!
//! A case that ends short runs no word more: no `stop`, as the two cases above run none behind a
//! failure, no release and no second `kill`. A case that a signal ends prints neither its last line
//! nor the harness's `ok`. A second run of the case over the same state directory ends ahead of its
//! `start`: at the ready file of the first run, or, where that file is gone, at the mappings file,
//! which stands since the case releases nothing.
//!
//! What the case does NOT KEEP, and only sees behind the act or not at all:
//!
//! - Between the last look and the word's own read of the record the child can end, and `kill` then
//!   signals the record's next child. The case sees it behind the act, by the note. Between the
//!   look at the hold and the signal a hold can come; the case sees it where it stands at the word's
//!   return. Only a `kill` of the product that takes the child it may signal and the last instant in
//!   which it may, and that reads the hold inside its own act, closes the two.
//! - The reader that the ready file names can be gone by the last look. The client side runs on
//!   another host, and the case reads no process of it: the client's own record shows it.
//! - A second run of the case over another configuration and state directory on the same host is
//!   ended by no line of either run, since no line of either sees the other. The case leans on its
//!   order there: the order of a run names one host, one unit and one state directory and says that
//!   the host carries no other owner, as for the two cases above.

use std::io::Write as _;

use serde_json::{Value, json};

use super::super::client::ClientError;
use super::super::geometry::FragmentGeometry;
use super::*;
use crate::exact_child;
use crate::host::incarnation::OPEN;
use crate::host::keys::{EPOCH, PrincipalKeys};
use crate::host::plan::CAPTURE_CEILING_NS;
use crate::storage::CacheVersion;

/// The greatest number of a key: a key is [`key`] of its number, one byte.
const KEY_MAX: u32 = 255;
/// The length of an object's head, and so the least length of an object: the key's number in one byte
/// and the generation in eight.
const HEAD_LEN: usize = 9;
/// The activated epoch of the first tenure of a shard generation: twice the attempt counter, which that
/// tenure's one bump takes from 0 to 1. No input gives the seed's generation, so the first tenure behind a
/// flip reads as the seed's own does.
const FIRST_EPOCH: u32 = 2;
/// The wait of `fill` behind its last PUT, in microseconds: the owner's capture ceiling.
const SETTLE_US: u64 = CAPTURE_CEILING_NS / 1_000;
/// The longest a load idles between two readings of a request inside the wait behind its last pass, in
/// microseconds.
const SLICE_US: u64 = 100_000;

/// What a load writes and a check reads: the keys by their numbers, an object's length, the generation
/// and, for a load, the count of its passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Load {
    first: u32,
    keys: u32,
    bytes: usize,
    generation: u64,
    passes: u32,
}

impl Load {
    /// The load that the words of `word` name, a variable's value by its name, as the module's text
    /// states them.
    ///
    /// # Errors
    ///
    /// The refusal's line: a word that is absent where the text requires it or is no number of its range,
    /// and a first key and a count of keys that pass [`KEY_MAX`].
    fn of(word: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let number = |name: &str, absent: Option<u64>, (least, most): (u64, u64)| {
            let Some(text) = word(name) else {
                return absent.ok_or_else(|| format!("{name} is not set"));
            };
            match text.parse::<u64>() {
                Ok(number) if number < least => Err(format!("{name}={number} is below {least}")),
                Ok(number) if number <= most => Ok(number),
                _ => Err(format!("{name}={text} is no whole number up to {most}")),
            }
        };
        let greatest = u64::from(KEY_MAX);
        let keys = number("KESTRIKE_EXERCISE_KEYS", None, (1, greatest))?;
        let first = number("KESTRIKE_EXERCISE_FIRST_KEY", Some(0), (0, greatest))?;
        let last = first + keys - 1;
        if last > greatest {
            return Err(format!(
                "the keys {first} to {last} pass the greatest key number, {KEY_MAX}"
            ));
        }
        let bytes = number(
            "KESTRIKE_EXERCISE_BYTES",
            None,
            (HEAD_LEN as u64, BODY_CAP as u64),
        )?;
        let generation = number("KESTRIKE_EXERCISE_GENERATION", None, (0, u64::MAX))?;
        let most = u64::from(u32::MAX);
        let passes = number("KESTRIKE_EXERCISE_PASSES", Some(1), (1, most))?;
        Ok(Self {
            first: first as u32,
            keys: keys as u32,
            bytes: bytes as usize,
            generation,
            passes: passes as u32,
        })
    }

    /// The numbers of the load's keys in their order.
    fn numbers(&self) -> impl Iterator<Item = u8> {
        (self.first..self.first + self.keys).map(|n| n as u8)
    }
}

/// The value of the variable `name` of the process's environment, as text. A value that is no text is
/// given with the replacement character in the place of what does not read: no number holds one, so such
/// a word is refused where it is read as a number, and never read as unset.
pub(super) fn word(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
}

/// The whole number that the word `name` holds as `word` gives it, or `unset` where it is not set.
///
/// # Errors
///
/// The refusal's line, by the word's name, for a value that is set and is no whole number of 64 bits.
/// A value that is no text is one: `word` gives it with a character that no number holds, so it is
/// refused and never read as unset.
pub(super) fn counted(
    word: &dyn Fn(&str) -> Option<String>,
    name: &str,
    unset: u64,
) -> Result<u64, String> {
    match word(name) {
        None => Ok(unset),
        Some(text) => text
            .parse()
            .map_err(|_| format!("{name}={text} is no whole number")),
    }
}

/// The load of the process's environment, or a panic with the refusal's line.
fn stated() -> Load {
    Load::of(&word).unwrap_or_else(|refused| panic!("{refused}; see the module docs"))
}

/// The bytes of the object of key `n` at `generation`, `bytes` long, the same in every process: a head of
/// [`HEAD_LEN`] bytes, the key's number and then the generation with its most significant byte first,
/// and behind it the module's payload over a seed that keeps every bit of the generation beside the
/// key's number. The head tells two keys, and two generations of one key, apart at every length from
/// [`HEAD_LEN`], which the words hold an object's length to. The seeded payload alone does not: at one
/// byte it is the same for key 0 at the generations 164 and 165, and a check of the later over bytes of
/// the earlier would read them as exact. A shorter length cuts the head.
fn object(n: u8, generation: u64, bytes: usize) -> Vec<u8> {
    let seed = generation.rotate_left(8) ^ u64::from(n);
    let mut object = vec![n];
    object.extend_from_slice(&generation.to_be_bytes());
    object.extend(payload(bytes.saturating_sub(HEAD_LEN), seed));
    object.truncate(bytes);
    object
}

/// Fragment `index` of `body` under a first fragment of `first` bytes, the length the owner grants with
/// its READY, or `None` behind the last: the first fragment holds up to `first` bytes and each later one
/// up to a whole fragment, by the crate's own cut. An owner that grants a first fragment shorter than a
/// whole one refuses a first fragment of another length.
fn piece(body: &[u8], first: u32, index: u32) -> Option<&[u8]> {
    let total = body.len() as u64;
    if u64::from(index) >= FragmentGeometry::cut_fragments(first, total) {
        return None;
    }
    let range = FragmentGeometry::cut_fragment(first, index, total);
    Some(&body[range.start as usize..range.end as usize])
}

/// Supplies the fragments of `body` from fragment `next` on, cut under a first fragment of `first`
/// bytes, the length the owner granted: each goes to `supply` with its index, until the object's last
/// fragment or a refusal for want of a slot or of readiness, which a later turn cures. Gives the index
/// of the first fragment that is not supplied.
///
/// # Errors
///
/// The fragment's index and the refusal's word, for every other refusal of `supply`.
fn supplied(
    body: &[u8],
    first: u32,
    mut next: u32,
    mut supply: impl FnMut(u32, &[u8]) -> Result<usize, SupplyRefused>,
) -> Result<u32, String> {
    while let Some(piece) = piece(body, first, next) {
        match supply(next, piece) {
            Ok(_) => next += 1,
            Err(SupplyRefused::Slots | SupplyRefused::NotReady) => break,
            Err(refused) => return Err(format!("fragment {next}: {refused:?}")),
        }
    }
    Ok(next)
}

/// What a PUT gives that ended with `outcome` with `sent` of its object's `count` fragments supplied.
///
/// # Errors
///
/// The outcome's words, where the PUT did not end `Published`; and both counts where it ended
/// `Published` with another count of fragments supplied than the object has, which is no PUT of the
/// object.
fn put_result(outcome: UploadOutcome, sent: u32, count: u64) -> Result<(), String> {
    if outcome != UploadOutcome::Published {
        return Err(format!("{outcome:?}"));
    }
    if u64::from(sent) != count {
        return Err(format!(
            "Published with {sent} of {count} fragments supplied"
        ));
    }
    Ok(())
}

/// One PUT of `body`, with no metadata, under `key` at `version`, to its end and through its retire.
/// The object is cut by the first fragment's length that the owner grants.
///
/// # Errors
///
/// The refusal's words for a PUT that was refused or supplied no further, and behind its end as
/// [`put_result`].
fn put<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    (key, version): ([u8; 32], CacheVersion),
    body: &[u8],
    wait_us: u64,
) -> Result<(), String> {
    let id = client
        .put(key, version, pump.now_us(), wait_us)
        .map_err(|refused| format!("{refused:?}"))?;
    let begun = pump.now_us();
    while let Err(refused) = client.prepare(id, 0, body.len() as u32, PUT_TTL_MS) {
        if let Some(outcome) = client.put_outcome(id) {
            return Err(format!("{outcome:?}"));
        }
        if !matches!(refused, PrepareRefused::Phase) {
            return Err(format!("{refused:?}"));
        }
        if pump.now_us() - begun >= PATIENCE_US {
            return Err("no authority inside the patience".to_owned());
        }
        pump.turn(client);
    }
    // The count under a whole first fragment stands until the owner grants the first fragment's length.
    let mut count = FragmentGeometry::fragments(body.len() as u64);
    let mut next = 0;
    let outcome = loop {
        if let Some(outcome) = client.put_outcome(id) {
            break outcome;
        }
        if pump.now_us() - begun >= PATIENCE_US {
            return Err(format!(
                "no outcome inside the patience, {next} of {count} fragments supplied"
            ));
        }
        if let Some(first) = client.put_first(id) {
            count = FragmentGeometry::cut_fragments(first, body.len() as u64);
            next = supplied(body, first, next, |index, piece| {
                client.supply(id, index, piece)
            })?;
        }
        pump.turn(client);
    };
    put_result(outcome, next, count)?;
    retire_put(client, id, pump);
    Ok(())
}

/// How a load that failed no PUT ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// Every pass was written, and the wait behind the last pass was kept.
    Written,
    /// A stop was asked for, and no PUT was started behind the reading of the request that showed it.
    /// `last` is the pass, the key and
    /// the generation of the load's last PUT, which ended published: the one in flight at the request, or
    /// the one that started behind the last reading that showed none, or
    /// the last pass's last where the request ended the wait behind it; `None` where the request stood
    /// ahead of the first PUT.
    Asked { last: Option<(u32, u8, u64)> },
}

/// Writes `load` through `client`: each pass PUTs each key at the pass's generation, and `passed` is told
/// each pass that ended, with the pump's clock at its end. Behind the last pass it waits `settle_us`,
/// idle in slices of at most [`SLICE_US`]. `asked` is read right ahead of each PUT, behind the object's
/// bytes, ahead of that wait and behind each of its slices. Behind a reading that is true the load
/// starts no further PUT, and a request ends a
/// wait the load keeps: the load's last PUT is then the one that started behind the last reading that
/// was false or, for a request
/// inside the wait, the last pass's last.
///
/// # Errors
///
/// At the first PUT that did not end `Published`, with no further PUT and no wait: that PUT's key, its
/// generation and its outcome on one line.
fn loaded<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    load: &Load,
    (wait_us, settle_us): (u64, u64),
    asked: impl Fn() -> bool,
    mut passed: impl FnMut(u32, u64),
) -> Result<Ended, String> {
    let mut last = None;
    for pass in 0..load.passes {
        let generation = load.generation.wrapping_add(u64::from(pass));
        for n in load.numbers() {
            let body = object(n, generation, load.bytes);
            let named = (key(n), CacheVersion(generation));
            // The flag is read behind the object's bytes and right ahead of the PUT: no PUT starts behind
            // a reading that shows the request.
            if asked() {
                return Ok(Ended::Asked { last });
            }
            put(client, pump, named, &body, wait_us)
                .map_err(|outcome| format!("fill: key {n} generation {generation}: {outcome}"))?;
            last = Some((pass, n, generation));
        }
        passed(pass, pump.now_us());
    }
    let mut left_us = settle_us;
    while !asked() {
        if left_us == 0 {
            return Ok(Ended::Written);
        }
        let slice_us = left_us.min(SLICE_US);
        pump.idle(slice_us);
        left_us -= slice_us;
    }
    Ok(Ended::Asked { last })
}

/// The closing line of a fill, and whether its case passes: how the load ended, with the signal `signal`
/// named where a stop was asked for, and in words whether the port's DMA stop was proven, as `stopped`
/// says. A load that failed a PUT or opened no session, and a stop that was not proven, do not pass.
fn closed(
    ended: &Result<Ended, String>,
    signal: &str,
    stopped: Result<(), String>,
) -> (String, bool) {
    let load = match ended {
        Ok(Ended::Written) => "fill: every pass published".to_owned(),
        Ok(Ended::Asked { last: None }) => {
            format!("fill: ended by {signal} ahead of its first PUT")
        }
        Ok(Ended::Asked {
            last: Some((pass, n, generation)),
        }) => format!(
            "fill: ended by {signal} with pass {pass} its last and key {n} at generation {generation} \
             its last PUT"
        ),
        Err(line) => line.clone(),
    };
    match stopped {
        Ok(()) => (
            format!("{load}; the port's DMA stop is proven"),
            ended.is_ok(),
        ),
        Err(unproven) => (
            format!("{load}; the port's DMA stop is not proven: {unproven}"),
            false,
        ),
    }
}

/// The end of a fill whose session opened: closes the session, hands the transport to `stop`, which stops
/// the port and says whether its DMA stop was proven, and gives the close report's line, which it does
/// not write, with the closing line and whether the case passes ([`closed`]).
fn finished<'m, D: Datagrams<'m>>(
    client: Client<'m, D>,
    now_us: u64,
    ended: &Result<Ended, String>,
    signal: &str,
    stop: impl FnOnce(D) -> Result<(), String>,
) -> (String, (String, bool)) {
    let (report, transport) = client.close(now_us);
    let stopped = stop(transport);
    (format!("close {report:?}"), closed(ended, signal, stopped))
}

/// What a read of one key gave: its exact bytes, a miss, or the words of another end.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Read {
    Exact,
    Miss,
    OtherBytes,
    Other(String),
}

/// Reads key `n` of `load` once, retried until a request slot frees, and holds a complete read to the
/// object's bytes. The GET states a metadata cap of 0: `fill` PUTs with no metadata, so a complete read is
/// an object's body alone, and an object that carries metadata ends otherwise than complete.
fn read<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    load: &Load,
    n: u8,
    wait_us: u64,
) -> Read {
    let begun = pump.now_us();
    let fetched = loop {
        if pump.now_us() - begun >= PATIENCE_US {
            return Read::Other("no request slot inside the patience".to_owned());
        }
        match client.get(key(n), 0, BODY_CAP as u32, pump.now_us(), wait_us) {
            Ok(id) => break fetch(client, id, pump),
            Err(_) => pump.turn(client),
        }
    };
    match fetched.outcome {
        Outcome::Complete if fetched.bytes == object(n, load.generation, load.bytes) => Read::Exact,
        Outcome::Complete => Read::OtherBytes,
        Outcome::Missing => Read::Miss,
        outcome => Read::Other(format!("{outcome:?}")),
    }
}

/// How an accepted open reads in an open line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opened {
    Fresh,
    Warm,
    Cold,
}

impl Opened {
    /// The line's own words for the open, as the owner's open reason prints them.
    fn words(self) -> &'static str {
        match self {
            Self::Fresh => "opened fresh",
            Self::Warm => "opened warm",
            Self::Cold => "opened cold",
        }
    }

    /// The word of the result's `open`: a fresh open loads nothing, as a cold one does.
    fn open(self) -> &'static str {
        match self {
            Self::Warm => "warm",
            Self::Fresh | Self::Cold => "cold",
        }
    }
}

/// An open line as `check` reads it: an accepted open with the `(g, a)` of its tenure, or a refused one
/// with the first word of its cause, the refusal's code.
#[derive(Debug, Clone, PartialEq, Eq)]
enum OpenLine {
    Accepted(Opened, (u64, u32)),
    Refused(String),
}

impl OpenLine {
    /// The line of `bytes`, the whole of a carried open file. The bytes are read as text first, and a
    /// file that is text is the line it reads as. A file that is no text is read with the replacement
    /// character for each run of bytes that is no character, and is a line only where it then reads as a
    /// refused open: the owner's supervisor cuts an open line at a count of bytes, so a cut can fall
    /// inside a character of a refusal's cause, and the refused open still reads with its code. An
    /// accepted open in a file that is no text is no line, so a volume with such bytes is not taken.
    fn of(bytes: &[u8]) -> Option<Self> {
        match std::str::from_utf8(bytes) {
            Ok(text) => Self::read(text),
            Err(_) => Self::read(&String::from_utf8_lossy(bytes))
                .filter(|line| matches!(line, Self::Refused(_))),
        }
    }

    /// The line of `text`, the whole of a carried open file: one line of the owner's form and its line
    /// feed. `None` for an empty file, as a reset leaves it, and for every other text. The volume and
    /// the incarnation are held to the types the owner prints them from: a volume that is no canonical
    /// volume name and an incarnation of 0 are identities that no owner prints, and such a line is none.
    fn read(text: &str) -> Option<Self> {
        let line = text
            .strip_suffix('\n')
            .filter(|line| !line.contains('\n'))?;
        let mut words = line.strip_prefix(OPEN)?.splitn(3, ' ');
        let volume = words.next()?.strip_prefix("volume=")?;
        crate::failover::records::VolumeId::new(volume)?;
        let incarnation = words.next()?.strip_prefix("incarnation=")?;
        crate::host::link::Incarnation::new(incarnation.parse::<u64>().ok()?)?;
        let rest = words.next()?;
        if let Some(cause) = rest.strip_prefix("refused ") {
            let code = cause.split(' ').next().filter(|code| !code.is_empty())?;
            return Some(Self::Refused(code.to_owned()));
        }
        let opened = [Opened::Fresh, Opened::Warm, Opened::Cold]
            .into_iter()
            .find(|opened| rest.starts_with(opened.words()))?;
        let tenure = rest[opened.words().len()..].strip_prefix(" tenure=")?;
        let (g, a) = tenure.split_once('.')?;
        let digits =
            |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        if !(digits(g) && digits(a)) {
            return None;
        }
        Some(Self::Accepted(opened, (g.parse().ok()?, a.parse().ok()?)))
    }
}

/// What `check` found: the members of its result that it read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Checked {
    ok: bool,
    open: Option<&'static str>,
    reason_code: String,
    first_hit_us: Option<u64>,
}

impl Checked {
    /// The result of a rule of the checker that failed on `fact`.
    fn failed(open: Option<&'static str>, fact: &str, first_hit_us: Option<u64>) -> Self {
        Self {
            ok: false,
            open,
            reason_code: format!("check:{fact}"),
            first_hit_us,
        }
    }
}

/// The accepted open of `line` with its tenure, which the session and the reads judge.
///
/// # Errors
///
/// The result that the line alone decides: `check:open-line` for a line that does not read, and the
/// refusal's code for a refused open. Neither opens a session.
fn accepted(line: Option<&OpenLine>) -> Result<(Opened, (u64, u32)), Checked> {
    match line {
        None => Err(Checked::failed(None, "open-line", None)),
        Some(OpenLine::Refused(code)) => Err(Checked {
            ok: false,
            open: Some("refused"),
            reason_code: code.clone(),
            first_hit_us: None,
        }),
        Some(OpenLine::Accepted(opened, tenure)) => Ok((*opened, *tenure)),
    }
}

/// The result for the accepted open `opened` at the line's `tenure`, against the `(g, a)` of the active
/// session, `None` where none is active, and the read of each of `keys` in order: `read` gives a key's
/// read and the microseconds since the case's start at its end, and is asked for no key behind the first
/// that fails a rule. The words of a read that ended otherwise go to `kept`, which the case writes behind
/// its port's stop.
fn judged(
    (opened, tenure): (Opened, (u64, u32)),
    session: Option<(u64, u32)>,
    kept: &mut Vec<String>,
    keys: impl Iterator<Item = u8>,
    mut read: impl FnMut(u8) -> (Read, u64),
) -> Checked {
    let open = Some(opened.open());
    let first = tenure.1 == FIRST_EPOCH;
    let fact = match (session, opened, first) {
        (None, ..) => Some("session"),
        (Some(session), ..) if session != tenure => Some("open-line"),
        (_, Opened::Fresh, false) => Some("fresh-later-tenure"),
        (_, Opened::Warm | Opened::Cold, true) => Some("first-tenure-not-fresh"),
        _ => None,
    };
    if let Some(fact) = fact {
        return Checked::failed(open, fact, None);
    }
    let mut first_hit_us = None;
    for n in keys {
        let fact = match read(n) {
            (Read::Exact, at_us) => {
                first_hit_us.get_or_insert(at_us);
                continue;
            }
            (Read::Miss, _) if opened != Opened::Fresh => continue,
            (Read::Miss, _) => "miss",
            (Read::OtherBytes, _) => "bytes",
            (Read::Other(ended), _) => {
                kept.push(format!("check: key {n}: {ended}"));
                "read"
            }
        };
        return Checked::failed(open, fact, first_hit_us);
    }
    Checked {
        ok: true,
        open,
        reason_code: opened.words().to_owned(),
        first_hit_us,
    }
}

/// [`judged`] over `client`'s session and its reads of `load`'s keys.
fn checked<'m, D: Datagrams<'m>>(
    accepted: (Opened, (u64, u32)),
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    load: &Load,
    wait_us: u64,
    kept: &mut Vec<String>,
) -> Checked {
    let session = client.observe().active.map(|active| {
        let tenure = active.tenure;
        (tenure.generation.get(), tenure.epoch.get())
    });
    judged(accepted, session, kept, load.numbers(), |n| {
        let read = read(client, pump, load, n, wait_us);
        (read, pump.now_us())
    })
}

/// The result object of `checked`: the six members and no other. `format_version` and `refill_s` are
/// `null`, the form of a value that was not read, as is a first hit that no read gave and the `open` of a
/// line that did not read.
fn result(checked: &Checked) -> Value {
    json!({
        "ok": checked.ok,
        "open": checked.open,
        "reason_code": checked.reason_code,
        "format_version": null,
        "first_hit_ms": checked.first_hit_us.map(|us| us / 1_000),
        "refill_s": null,
    })
}

/// Writes the `RESULT` line of `checked` to `out` in one call and flushes it. A line feed stands ahead of
/// the tag, so the tag opens a line behind the words the test harness left on the stream.
fn printed(out: &mut impl std::io::Write, checked: &Checked) -> std::io::Result<()> {
    out.write_all(format!("\nRESULT {}\n", result(checked)).as_bytes())?;
    out.flush()
}

/// The most bytes of a carried key file that a case reads.
const KEYS_BYTES: u64 = 64 << 10;
/// The most bytes of a carried open file that `check` reads: an open line of 4,096 bytes and its line
/// feed.
const OPEN_BYTES: u64 = 4_097;

/// The principal and the key of the client at `index`, from the carried key file that
/// `KESTRIKE_PRINCIPAL_KEYS` names. The case first reads the file's text for the principal of each line,
/// as a regular file of [`KEYS_BYTES`] at the most, opened without a wait: a path that is a FIFO, a
/// directory or a device, or a longer file, is refused. The owner's loader then takes the file, under
/// its rules for a key file's place and mode, with
/// those principals as its peers: the loader's rules stand behind the case's own read. A client case
/// calls this ahead of its bring-up, so a refused key file ends the case with no port brought up.
fn carried(index: usize) -> (u32, [u8; crate::net::KEY_LEN]) {
    let path = std::env::var_os("KESTRIKE_PRINCIPAL_KEYS")
        .expect("set KESTRIKE_PRINCIPAL_KEYS; see the module docs");
    let path = std::path::Path::new(&path);
    let text = crate::bind::Host::bytes_of(path, KEYS_BYTES);
    let text = text.and_then(|bytes| String::from_utf8(bytes).ok());
    let text =
        text.expect("the carried key file reads: a regular file of text, 64 KiB at the most");
    let principals: Vec<u32> = (text.lines())
        .map(|line| {
            line.split_once('=')
                .and_then(|(principal, _)| principal.parse().ok())
        })
        .collect::<Option<_>>()
        .expect("each line of the carried key file opens with its principal");
    let keys = PrincipalKeys::load(path, &principals, &[])
        .unwrap_or_else(|refused| panic!("the carried key file is refused: {refused:?}"));
    keys.with_view(|view| {
        let entry =
            (view.entries.get(index)).expect("the carried key file holds the client's line");
        let key = entry.key.try_into().expect("a key of the ring's length");
        (entry.principal, key)
    })
}

/// The open line of the carried open file at `path`, read as a regular file of [`OPEN_BYTES`] at the
/// most, opened without a wait; `None` for a path that is no such file, a FIFO among them, for a longer
/// file and for one that holds no line ([`OpenLine::of`]). `check` calls this ahead of its bring-up.
fn open_line_at(path: &std::path::Path) -> Option<OpenLine> {
    let bytes = crate::bind::Host::bytes_of(path, OPEN_BYTES)?;
    OpenLine::of(&bytes)
}

/// A client of the lab owner with an active session, for the principal and the key `who` that the
/// carried key file named; or the transport back where no session opened, with the cause of a refused
/// initialization.
fn carried_client<'m, D: Datagrams<'m>>(
    (principal, key): (u32, [u8; crate::net::KEY_LEN]),
    view: &'m PacketPool<'m>,
    releases: &'m Releases,
    sources: Box<[SourceSlot<'m>]>,
    transport: D,
    pump: &mut impl Pump<'m, D>,
) -> Result<Client<'m, D>, (Box<D>, Option<ClientError>)> {
    let config = ClientConfig {
        principal,
        ..client_config(0)
    };
    let entry = KeyEntry {
        principal,
        key: &key,
    };
    client_as(
        (config, entry, EPOCH),
        view,
        releases,
        sources,
        transport,
        pump,
    )
}

/// What a client case's line says of a session that did not open: with `cause`, that the client's
/// initialization was refused and why; with none, that no session opened, which is one that did not
/// open inside the patience.
fn unopened(cause: Option<ClientError>) -> String {
    match cause {
        Some(cause) => {
            format!("no session opened: the client's initialization was refused: {cause:?}")
        }
        None => "no session opened".to_owned(),
    }
}

/// Writes the keys of the module's text through the lab owner (the module's text states the inputs, the
/// three ends of a load whose session opened, the end of a fill that opened none, and the wait).
#[test]
#[ignore = "needs a cell: root, the client host's dataplane ENI bound by kestrike-bind and named by KESTRIKE_MAPPINGS, KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS and the KESTRIKE_EXERCISE_* values of the module's text"]
fn fill() {
    let (mut kept, mut closing) = (Vec::new(), None);
    let ran = under_the_handler(|| {
        let load = stated();
        let who = carried(client_index());
        let (mappings, lock) = mappings();
        eprintln!("fill: {load:?}");
        let owner = [(peer(), OWNER_PORT)];
        served_alone(&mappings, lock, (CLIENT_PORT, &owner), |dataplane| {
            let (port, ended) = fill_the_keys(dataplane, &load, who, &mut kept);
            closing = Some(ended);
            port
        });
    });
    // Behind the runner's return or its unwind no port of this case is up, and the signal's earlier
    // action is back: the case writes what its body kept, once, and fails behind the runner's release.
    for line in kept.iter().chain(closing.iter().map(|(line, _)| line)) {
        eprintln!("{line}");
    }
    if let Err(unwound) = ran {
        std::panic::resume_unwind(unwound);
    }
    let (_, passed) = closing.expect("the body's closing line");
    assert!(
        passed,
        "the fill did not pass: its closing line stands above"
    );
}

/// Runs `run`, a client case's work with its runner, under the load's handler of `SIGTERM`, and gives
/// what `run` returned or the panic it unwound with. `fill` and `check` both run their runner here. The
/// handler is installed ahead of `run` and stands
/// in this frame until `run` has returned or unwound, so it stands through the runner's own stop of the
/// port, its fallback stop behind a body that unwound among them: a guard that the body held would be
/// dropped by that unwind, ahead of the fallback stop, and a `SIGTERM` there would end a process whose
/// port is not shown stopped. Behind the call the signal's earlier action is back.
fn under_the_handler<T>(run: impl FnOnce() -> T) -> std::thread::Result<T> {
    let handler = Serving::installed_on(libc::SIGTERM).expect("SIGTERM accepts the handler");
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    drop(handler);
    ran
}

/// The body of `fill` over the bound port. It writes nothing to a standard stream: one line with the
/// count of the passes that published whole and the close report go to `kept`, in that order, so what
/// it keeps does not grow with the load's passes. It hands back the port behind its stop, whether or not
/// that stop was proven, with the closing line and whether the case passes; the runner stops a port that
/// is not stopped once more and holds where that stop is not shown.
fn fill_the_keys<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    load: &Load,
    who: (u32, [u8; crate::net::KEY_LEN]),
    kept: &mut Vec<String>,
) -> (EnaPort<'e>, (String, bool)) {
    let Dataplane {
        transport: burst,
        view,
        arena,
        ..
    } = dataplane;
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(4, &mut budget).unwrap();
    let sources = super::super::memory::sources(arena, SOURCES, &mut budget).unwrap();
    let mut pump = Wall::new();
    let mut stopped = None;
    let mut stop = |burst: Burst<'_, EnaPort<'e>>| {
        let port = stopped.insert(burst.into_port());
        port.stop_once().map_err(|unproven| format!("{unproven:?}"))
    };
    let closing = match carried_client(who, view, &releases, sources, burst, &mut pump) {
        Ok(mut client) => {
            // A pass counts once its last key ended published: `loaded` tells a pass at its end.
            let mut whole = 0u32;
            let ended = loaded(
                &mut client,
                &mut pump,
                load,
                (WAIT_US, SETTLE_US),
                Serving::requested,
                |_, _| whole += 1,
            );
            let (report, closing) = finished(client, pump.now_us(), &ended, Serving::asked(), stop);
            kept.push(format!("fill: passes published whole: {whole}"));
            kept.push(report);
            closing
        }
        // No session opened: the transport comes back, and the port is stopped as at a load's end. The
        // line names the cause of a refused initialization, and the case writes it behind that stop.
        Err((burst, cause)) => {
            let none = Err(format!("fill: {}", unopened(cause)));
            closed(&none, Serving::asked(), stop(*burst))
        }
    };
    (stopped.expect("the port, behind its stop"), closing)
}

/// Reads the keys of the module's text back through the lab owner and prints the `RESULT` line (the
/// module's text states the inputs and the line's members).
#[test]
#[ignore = "needs a cell: root, the client host's dataplane ENI bound by kestrike-bind and named by KESTRIKE_MAPPINGS, KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS, its open file named by KESTRIKE_OPEN_LINE and the KESTRIKE_EXERCISE_* values of the module's text"]
fn check() {
    let started = Instant::now();
    let load = read_load(&word).unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    let who = carried(client_index());
    let file = std::env::var_os("KESTRIKE_OPEN_LINE")
        .expect("set KESTRIKE_OPEN_LINE; see the module docs");
    let line = open_line_at(std::path::Path::new(&file));
    let (mappings, lock) = mappings();
    eprintln!("check: {load:?}");
    let owner = [(peer(), OWNER_PORT)];
    let (mut kept, mut found, mut stopped) = (Vec::new(), None, None);
    // The handler stands across the runner as in `fill`; `check` reads no flag, so a `SIGTERM` ends
    // nothing and the one pass ends by its own bounds, behind the port's stop.
    let ran = under_the_handler(|| {
        served_alone(&mappings, lock, (CLIENT_PORT, &owner), |dataplane| {
            let carried = (who, line.as_ref());
            let kept = (&mut kept, &mut found);
            let (port, proven) = check_the_keys(dataplane, &load, started, carried, kept);
            stopped = Some(proven);
            port
        });
    });
    // Behind the runner's return or its unwind no port of this case is up, and the signal's earlier
    // action is back: the close report and the
    // `RESULT` line are written now, whether or not the port's stop was proven, ahead of the case's
    // failure for a stop that was not. What the body found stands here ahead of the port's stop, so
    // the line is written behind a stop that unwound as well.
    for line in &kept {
        eprintln!("{line}");
    }
    if let Some(found) = &found {
        printed(&mut std::io::stdout(), found).expect("standard output takes the RESULT line");
    }
    if let Err(unwound) = ran {
        std::panic::resume_unwind(unwound);
    }
    let stopped = stopped.expect("the body's result");
    stopped.expect("the port's DMA stop is proven");
}

/// The load `check` reads, from the words `word` gives: the keys from 0 at the stated generation, in one
/// pass. `check` follows neither of the two words that only `fill` takes, and a value of either that
/// would move a fill's load is refused by the word's name, ahead of the other words: a check that passed
/// such a word over would read from key 0 at the stated generation whatever a fill of those words
/// wrote, and a miss is no fault behind a warm or a cold open.
///
/// # Errors
///
/// The line of a first key that is set and is not 0, then of a count of passes that is set and is not 1;
/// behind them as [`Load::of`]. Each of the two words is read once: the load is built from the values
/// that were checked, so a word whose answer changed behind its check moves no load.
fn read_load(word: &dyn Fn(&str) -> Option<String>) -> Result<Load, String> {
    let fills = [
        ("KESTRIKE_EXERCISE_FIRST_KEY", 0, "the keys from 0"),
        ("KESTRIKE_EXERCISE_PASSES", 1, "one pass"),
    ];
    for (name, only, reads) in fills {
        let moved = word(name).filter(|text| text.parse::<u64>() != Ok(only));
        if let Some(text) = moved {
            return Err(format!(
                "{name}={text} is not {only}: `check` reads {reads}"
            ));
        }
    }
    // Each of the two is unset or at the value it has unset: the load takes them as unset.
    let checked = |name: &str| fills.iter().any(|(fill, ..)| *fill == name);
    Load::of(&|name| (!checked(name)).then(|| word(name)).flatten())
}

/// The body of `check` over the bound port. Its clock counts from `started`, the case's start, so the
/// first hit's time holds the bring-up that ran ahead of the body. `carried` is what the case read ahead
/// of its bring-up: the client's principal and key, and the open line. It writes nothing to a standard
/// stream: the close report goes to `kept` and the result to `result`, the case's own, ahead of the
/// port's stop ([`kept_ahead`]). It hands back the port behind its stop with what that stop gave, which
/// the case reads behind its runner.
fn check_the_keys<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    load: &Load,
    started: Instant,
    (who, line): ((u32, [u8; crate::net::KEY_LEN]), Option<&OpenLine>),
    (kept, result): (&mut Vec<String>, &mut Option<Checked>),
) -> (EnaPort<'e>, Result<(), String>) {
    let Dataplane {
        transport: burst,
        view,
        ..
    } = dataplane;
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 24)).unwrap();
    let mut pump = Wall {
        start: started,
        corpus: Corpus::new(),
    };
    let (found, burst) = match accepted(line) {
        Err(found) => (found, burst),
        Ok(open) => match carried_client(who, view, &releases, Box::default(), burst, &mut pump) {
            Ok(mut client) => {
                let found = checked(open, &mut client, &mut pump, load, WAIT_US, kept);
                let (report, burst) = client.close(pump.now_us());
                kept.push(format!("close {report:?}"));
                (found, burst)
            }
            Err((burst, cause)) => {
                kept.push(format!("check: {}", unopened(cause)));
                (
                    Checked::failed(Some(open.0.open()), "session", None),
                    *burst,
                )
            }
        },
    };
    kept_ahead(result, found, || {
        let mut port = burst.into_port();
        let stopped = port.stop_once().map_err(|unproven| format!("{unproven:?}"));
        (port, stopped)
    })
}

/// Keeps `found`, what `check` found, in `result` and then runs `stop`, the stop of the case's port. The
/// result stands in its caller's place ahead of the stop, so a stop that unwinds leaves it there, and
/// the case writes its `RESULT` line behind that unwind.
fn kept_ahead<T>(result: &mut Option<Checked>, found: Checked, stop: impl FnOnce() -> T) -> T {
    *result = Some(found);
    stop()
}

/// Runs `body` over the module's simulated owner with the client at `peer` of its two peers, of which
/// the second alone holds PUT permission, and the pump that turns client and owner, and closes the
/// client's session behind it.
fn over_the_simulated_owner(
    peer: usize,
    body: impl for<'m> FnOnce(&mut Client<'m, LinkEnd<'m>>, &mut Simulated<'_, '_, '_, '_, '_>),
) {
    simulated(peer, |mut client, pump| {
        body(&mut client, pump);
        drop(client.close(pump.now_us()));
    });
}

/// Runs `body` with a client of the module's simulated owner, at `peer` of its two peers, whose session
/// is open, and the pump that turns client and owner. The client is the body's to close.
fn simulated(
    peer: usize,
    body: impl for<'m> FnOnce(Client<'m, LinkEnd<'m>>, &mut Simulated<'_, '_, '_, '_, '_>),
) {
    simulated_over(peer, &[], body);
}

/// [`simulated`] over an owner whose volume holds `objects` ahead of its start: each a key, the count of
/// its first bytes that are metadata, and its bytes.
fn simulated_over(
    peer: usize,
    objects: &[([u8; 32], usize, &[u8])],
    body: impl for<'m> FnOnce(Client<'m, LinkEnd<'m>>, &mut Simulated<'_, '_, '_, '_, '_>),
) {
    let storage = heap_storage_with_metadata_on(SIM_PAYLOAD, BODY_CAP, PUT_METADATA);
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let sourced = arena_on(TestPlatform::heap(4096), SOURCES, 1);
    let (receive, client_pool) = (pool(), pool());
    let mut budget = EngineBudget::new(1 << 20);
    let releases = Releases::new(4, &mut budget).unwrap();
    let faults = [Faults::default(); 2];
    let first = network(64, 8400, SESSION, faults);
    let second = network(64, 8400, SESSION + 1, faults);
    let ends = vec![first.1, second.1];
    let (mut owner, control) = start(&storage, &buffers, &receive, objects, ends);
    let sources = super::super::memory::sources(&sourced, SOURCES, &mut budget).unwrap();
    let (end, net) = [(first.0, first.2), (second.0, second.2)]
        .into_iter()
        .nth(peer)
        .expect("one of the owner's two peers");
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net,
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let client = client(peer, &client_pool, &releases, sources, end, &mut pump)
        .map_err(|_| "no session")
        .expect("the session opened");
    body(client, &mut pump);
}

/// The simulated wait a plain case gives a load behind its last PUT, far above the time its PUTs take.
const SIM_SETTLE_US: u64 = 2_000_000;

/// A client whose initialization is refused, here for a batch of 0, hands its transport back with the
/// cause, as one whose session did not open hands its transport back with none: a client case then
/// stops its port, and its line names the cause. A client that unwrapped the refusal would panic there
/// with the port up, and one that dropped the cause would leave the line of a session that did not
/// open inside the patience.
#[test]
fn a_refused_initialization_hands_its_transport_back_with_its_cause() {
    let pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (end, _owner, _net) = network(64, 8400, SESSION, [Faults::default(); 2]);
    let config = ClientConfig {
        batch: 0,
        ..client_config(1)
    };
    let who = (config, entries()[1], 1);
    let refused = client_as(who, &pool, &releases, Box::default(), end, &mut Wall::new());
    let cause = refused.err().expect("a batch of 0 is refused").1;
    assert_eq!(cause, Some(ClientError::Batch));
    let line = "no session opened: the client's initialization was refused: Batch";
    assert_eq!(unopened(cause), line);
    assert_eq!(unopened(None), "no session opened");
}

/// The wrapper of the module's standing cases drops no cause. Where the initialization of its client is
/// refused, here for a receive pool whose control reserve is one buffer, it panics and names the cause,
/// as the unwrap in its place did. A wrapper that handed the transport back there would read to its
/// callers as a session that did not open, and a case that takes that for an owner's stop would pass.
#[test]
#[should_panic(expected = "the client's initialization was refused: Pool")]
fn the_standing_cases_client_panics_on_a_refused_initialization_and_names_its_cause() {
    let small = super::super::packet::test_pool(32, 1).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (end, _owner, _net) = network(64, 8400, SESSION, [Faults::default(); 2]);
    let _ = client(1, &small, &releases, Box::default(), end, &mut Wall::new());
}

/// A read states a metadata cap of 0. The owner's volume holds key 9 with the bytes of the load's own
/// object, of which the first one is metadata, the least an object can carry: the read fails as too
/// large, which is what a cap under an object's metadata gives, and no other end of a read passes the
/// row. A read under a cap of one byte, the least above 0, would be complete and, the bytes being the
/// object's, exact, so a check would pass over an object that no `fill` wrote, since `fill` PUTs with
/// no metadata.
#[test]
fn a_read_of_an_object_that_carries_metadata_is_not_complete() {
    let load = load_of(9, 1);
    let bytes = object(9, load.generation, load.bytes);
    simulated_over(1, &[(key(9), 1, &bytes)], |mut client, pump| {
        let read = read(&mut client, pump, &load, 9, SIM_WAIT_US);
        assert_eq!(read, Read::Other("Failed(TooLarge)".to_owned()));
        drop(client.close(pump.now_us()));
    });
}

/// An object is cut by the first fragment's length that the owner grants ([`piece`]). Under a first
/// fragment of 100 bytes an object of 20,000 bytes has four fragments, of 100 bytes, twice 8,192 and the
/// 3,516 left, and joined they are the object; under a whole first fragment it has three. A cut at
/// whole fragments alone gives a first fragment of 8,192 bytes under the shorter grant, which an owner
/// that granted 100 refuses. The simulated owner grants a whole first fragment for every object, so no
/// plain case shows a PUT under a shorter one.
#[test]
fn an_object_is_cut_by_the_first_fragment_the_owner_grants() {
    let body = object(3, 7, 20_000);
    let whole = body.as_slice();
    let pieces = |first: u32| (0..).map_while(move |index| piece(whole, first, index));
    let lengths = |first: u32| pieces(first).map(<[u8]>::len).collect::<Vec<_>>();
    assert_eq!(lengths(100), [100, 8_192, 8_192, 3_516]);
    assert_eq!(lengths(8_192), [8_192, 8_192, 3_616]);
    assert_eq!(pieces(100).collect::<Vec<_>>().concat(), body);
}

/// The supply loop of a PUT cuts by the grant ([`supplied`]). Under a grant of 100 bytes an object of
/// 20,000 bytes goes out in four calls, of 100, 8,192, 8,192 and 3,516 bytes at the indices 0 to 3, and
/// the loop gives 4 as the next index. A loop that handed the cut a whole fragment in the grant's place
/// would make three calls, of 8,192, 8,192 and 3,616 bytes, and an owner that granted 100 bytes refuses
/// the first of them.
#[test]
fn a_put_supplies_its_fragments_by_the_granted_length() {
    let body = object(3, 7, 20_000);
    let mut calls = Vec::new();
    let next = supplied(&body, 100, 0, |index, piece| {
        calls.push((index, piece.len()));
        Ok(piece.len())
    });
    assert_eq!(calls, [(0, 100), (1, 8_192), (2, 8_192), (3, 3_516)]);
    assert_eq!(next, Ok(4));
}

/// `Published` is a PUT of the object only with every fragment supplied ([`put_result`]): behind 2 of 3
/// fragments it is the error that names both counts. A result that took the outcome alone would pass a
/// PUT of a part of the object.
#[test]
fn a_put_published_with_a_fragment_unsupplied_is_an_error_that_names_both_counts() {
    assert_eq!(
        put_result(UploadOutcome::Published, 2, 3),
        Err("Published with 2 of 3 fragments supplied".to_owned())
    );
}

/// The carried open file is read as a regular file of a bounded length, opened without a wait. A file
/// that holds an accepted line reads as that line, and a refused line that fills the bound to its last
/// byte, 4,096 bytes and their line feed, reads with its code. The same line one byte longer, 4,098
/// bytes, reads as no line, where a read with no bound or with a longer one would take it. The two
/// lengths are written here as numbers: lengths taken from the reader's own bound would move with it.
/// A FIFO with no writer at the path reads as no line, at once: a plain open of it waits for a writer,
/// which under `check` would be a wait with the case's port up. The case's files stand in a directory
/// of its own making, which one exclusive `mkdir` gives it, and it removes that one alone.
#[test]
fn the_open_file_is_read_as_a_bounded_regular_file_without_a_wait() {
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "exercise-open", 0o700);
    let file = dir.join("open");
    std::fs::write(&file, line_of("opened warm", (5, 4))).unwrap();
    let warm = OpenLine::Accepted(Opened::Warm, (5, 4));
    assert_eq!(open_line_at(&file), Some(warm));
    let mut refused = b"open volume=vol-0a incarnation=3 refused restart::Check::Held ".to_vec();
    refused.resize(4_096, b'x');
    refused.push(b'\n');
    std::fs::write(&file, &refused).unwrap();
    let held = OpenLine::Refused("restart::Check::Held".to_owned());
    assert_eq!(open_line_at(&file), Some(held));
    refused.insert(4_096, b'x');
    assert_eq!(refused.len(), 4_098);
    std::fs::write(&file, &refused).unwrap();
    assert_eq!(open_line_at(&file), None, "one byte past the bound");
    let fifo = dir.join("fifo");
    crate::bind::fixture::make_fifo(&fifo);
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = told.send(open_line_at(&fifo));
    });
    let read = heard.recv_timeout(Duration::from_secs(5));
    assert_eq!(read, Ok(None), "a FIFO with no writer");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// An accepted open line of the form the owner writes, for a session at `(g, a)`.
fn line_of(words: &str, (g, a): (u64, u32)) -> String {
    format!("open volume=vol-0123456789abcdef0 incarnation=3 {words} tenure={g}.{a}\n")
}

/// The result of `check` over `client` for the carried file `text`.
fn found<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    pump: &mut Simulated<'_, '_, '_, '_, '_>,
    load: &Load,
    text: &str,
) -> Checked {
    match accepted(OpenLine::read(text).as_ref()) {
        Ok(open) => checked(open, client, pump, load, SIM_WAIT_US, &mut Vec::new()),
        Err(found) => found,
    }
}

/// The `(g, a)` of `client`'s active session.
fn session_of<'m>(client: &Client<'m, LinkEnd<'m>>) -> (u64, u32) {
    let tenure = client.observe().active.expect("an active session").tenure;
    (tenure.generation.get(), tenure.epoch.get())
}

/// A load of `keys` keys of 20,000 bytes, three fragments, from key `first` at generation 7 in one pass.
fn load_of(first: u32, keys: u32) -> Load {
    Load {
        first,
        keys,
        bytes: 20_000,
        generation: 7,
        passes: 1,
    }
}

/// The words of the open line of the simulated owner's one tenure, the first behind its seed.
const SIM_WORDS: &str = "opened fresh";
/// The `(g, a)` that a session of the simulated owner carries.
const SIM_TENURE: (u64, u32) = (1, FIRST_EPOCH);

/// A fill of three keys, then a fill of two keys from a first key above them, over the simulated owner.
/// Behind each, `check` over the first three keys gives `ok` with the line's own words, the open's word
/// and a first hit behind the load's wait. The second fill writes at another generation than the first,
/// so one that wrote at the first's numbers would leave other bytes there and fail the second check.
/// Behind both, keys 3 and 4 read with exact bytes at the second fill's generation and key 5, which no
/// fill wrote, reads as a miss, so a check over those three keys ends as a miss behind a fresh open,
/// behind its first hit; a check of four keys at the first fill's generation fails on the fourth as
/// other bytes, behind its first hit. The first load idles its wait behind its last PUT: the pump's
/// clock moves by the wait and more. A line at another epoch than the session's fails as no line of the
/// session, with no key read.
#[test]
fn a_fill_from_a_first_key_above_the_filled_keys_leaves_every_filled_key_as_the_check_reads_it() {
    over_the_simulated_owner(1, |client, pump| {
        assert_eq!(session_of(client), SIM_TENURE);
        let line = line_of(SIM_WORDS, SIM_TENURE);
        let filled = load_of(0, 3);
        let began = pump.now_us();
        let waits = (SIM_WAIT_US, SIM_SETTLE_US);
        assert_eq!(
            loaded(client, pump, &filled, waits, || false, |_, _| ()),
            Ok(Ended::Written)
        );
        assert!(
            pump.now_us() - began >= SIM_SETTLE_US,
            "the wait behind the last PUT"
        );
        let first = found(client, pump, &filled, &line);
        let hit = first.first_hit_us.expect("a first hit");
        assert!(
            began + SIM_SETTLE_US <= hit && hit <= pump.now_us(),
            "{hit}"
        );
        let passed = Checked {
            ok: true,
            open: Some("cold"),
            reason_code: SIM_WORDS.to_owned(),
            first_hit_us: Some(hit),
        };
        assert_eq!(first, passed);
        let above = Load {
            generation: 9,
            ..load_of(3, 2)
        };
        assert_eq!(
            loaded(client, pump, &above, (SIM_WAIT_US, 0), || false, |_, _| ()),
            Ok(Ended::Written)
        );
        let again = found(client, pump, &filled, &line);
        assert_eq!((again.ok, again.reason_code.as_str()), (true, SIM_WORDS));
        let other = found(client, pump, &filled, &line_of("opened warm", (1, 4)));
        assert_eq!(other, Checked::failed(Some("warm"), "open-line", None));
        let five = Load {
            generation: 9,
            ..load_of(3, 3)
        };
        let reads: Vec<Read> = (five.numbers())
            .map(|n| read(client, pump, &five, n, SIM_WAIT_US))
            .collect();
        assert_eq!(reads, [Read::Exact, Read::Exact, Read::Miss]);
        let missed = found(client, pump, &five, &line);
        assert_eq!(
            (
                missed.ok,
                missed.reason_code.as_str(),
                missed.first_hit_us.is_some()
            ),
            (false, "check:miss", true)
        );
        let past = found(client, pump, &load_of(0, 4), &line);
        assert_eq!(
            (
                past.ok,
                past.reason_code.as_str(),
                past.first_hit_us.is_some()
            ),
            (false, "check:bytes", true)
        );
    });
}

/// Two passes over two keys end with both at the second generation: a check at the first pass's
/// generation reads other bytes, and one at the next reads exact bytes. `passed` is told each pass in
/// order, and the load's one wait stands behind the last pass: the clock moves by less than the wait up
/// to the second pass's end, by the wait and more behind it, and by less than two waits in all, so a load
/// that waited behind each pass, or ahead of its last pass's PUTs, fails here. A load whose generation is
/// the greatest of 64 bits wraps to generation 0 in its second pass.
/// An object's bytes differ by its key's number and by its generation, so an owner that answered one
/// key with another's object, or with another pass's, would give no exact read; and a check at a
/// generation 2^56 above the one the keys stand at reads other bytes, where a seed that dropped the
/// generation's top bits would read them as exact. Key 0 at generation 7 and key 1 at generation
/// 7 + 2^56 differ as well: the seed lays the key's number over the generation's top byte, so the two
/// share their seed, and bytes of the seed alone would be one body for both. The seeded payload alone does not tell two generations
/// apart at every length: its one byte is the same for key 0 at the generations 164 and 165. So an
/// object carries a head of its key's number and its generation, and at the least length, the head's
/// own, two generations and two keys still differ: a check at generation 165 over key 0 as a fill at
/// generation 164 left it reads other bytes, where an object with no generation in its head would read
/// as exact and the check would pass. The nine bytes of the head are held as written: the key's number
/// and then the eight bytes of the generation, the most significant first, so two generations of one
/// key that differ in their second byte alone give two heads that differ in that byte alone. A head
/// that held one byte of the generation would give the two the same nine bytes.
#[test]
fn two_passes_end_at_the_second_generation() {
    assert_eq!(
        object(3, 0x0102_0304_0506_0708, 9),
        [3, 1, 2, 3, 4, 5, 6, 7, 8]
    );
    assert_eq!(
        object(3, 0x0112_0304_0506_0708, 9),
        [3, 1, 0x12, 3, 4, 5, 6, 7, 8]
    );
    let of = |n, generation| object(n, generation, 64);
    assert_ne!(of(0, 7), of(1, 7), "an object holds its key's number");
    assert_ne!(of(0, 7), of(0, 8), "an object holds its generation");
    assert_ne!(
        of(0, 7),
        of(1, 7 + (1 << 56)),
        "the key's number and the generation's top byte stand apart"
    );
    let seeded = |generation: u64| payload(1, generation.rotate_left(8));
    assert_eq!(seeded(164), seeded(165), "the payload's one byte alone");
    let least = |n, generation| object(n, generation, HEAD_LEN);
    assert_ne!(least(0, 164), least(0, 165), "the head's generation");
    assert_ne!(least(0, 164), least(1, 164), "the head's key");
    over_the_simulated_owner(1, |client, pump| {
        let line = line_of(SIM_WORDS, SIM_TENURE);
        let twice = Load {
            passes: 2,
            ..load_of(0, 2)
        };
        let (began, mut passes) = (pump.now_us(), Vec::new());
        let waits = (SIM_WAIT_US, SIM_SETTLE_US);
        let ended = loaded(
            client,
            pump,
            &twice,
            waits,
            || false,
            |pass, at_us| passes.push((pass, at_us)),
        );
        let ended_us = pump.now_us();
        let [(0, _), (1, last_us)] = passes[..] else {
            panic!("two passes in their order: {passes:?}");
        };
        assert_eq!(ended, Ok(Ended::Written));
        assert!(
            last_us - began < SIM_SETTLE_US,
            "no wait ahead of the last pass's end"
        );
        assert!(
            ended_us - last_us >= SIM_SETTLE_US,
            "the wait behind the last pass"
        );
        assert!(ended_us - began < 2 * SIM_SETTLE_US, "one wait");
        let second = Load {
            generation: 8,
            ..load_of(0, 2)
        };
        let at_second = found(client, pump, &second, &line);
        assert_eq!(
            (at_second.ok, at_second.reason_code.as_str()),
            (true, SIM_WORDS)
        );
        let at_first = found(client, pump, &load_of(0, 2), &line);
        assert_eq!(
            (at_first.ok, at_first.reason_code.as_str()),
            (false, "check:bytes")
        );
        let far = Load {
            generation: 8 + (1 << 56),
            ..load_of(0, 2)
        };
        let at_far = found(client, pump, &far, &line);
        assert_eq!(
            (at_far.ok, at_far.reason_code.as_str()),
            (false, "check:bytes")
        );
        let wrapped = Load {
            generation: u64::MAX,
            passes: 2,
            ..load_of(4, 1)
        };
        assert_eq!(
            loaded(
                client,
                pump,
                &wrapped,
                (SIM_WAIT_US, 0),
                || false,
                |_, _| ()
            ),
            Ok(Ended::Written)
        );
        let zero = Load {
            generation: 0,
            ..load_of(4, 1)
        };
        assert_eq!(read(client, pump, &zero, 4, SIM_WAIT_US), Read::Exact);
        // Key 0 at the least length and generation 164: a check at that generation passes, and one at
        // generation 165 reads other bytes.
        let short = Load {
            bytes: HEAD_LEN,
            generation: 164,
            ..load_of(0, 1)
        };
        assert_eq!(
            loaded(client, pump, &short, (SIM_WAIT_US, 0), || false, |_, _| ()),
            Ok(Ended::Written)
        );
        let at_its_own = found(client, pump, &short, &line);
        assert_eq!(
            (at_its_own.ok, at_its_own.reason_code.as_str()),
            (true, SIM_WORDS)
        );
        let later = Load {
            generation: 165,
            ..short
        };
        let stale = found(client, pump, &later, &line);
        assert_eq!(
            (stale.ok, stale.reason_code.as_str()),
            (false, "check:bytes")
        );
    });
}

/// A load ends at its first PUT that is not published. The client is the owner's first peer, which holds
/// no PUT permission: the load of three passes over keys 2 and 3 ends with the first PUT's key, generation
/// and outcome on one line, tells no pass and does not wait: the pump's clock stays below the wait. Key 3
/// then reads as a miss. That read is what a further PUT fails: a PUT of this peer stores nothing either
/// way, but a PUT that failed stays unretired in one of the client's two request slots, so behind a second
/// one the read finds no slot and ends otherwise than as a miss. The owner's second peer holds the
/// permission, and a load of objects at the module's body cap, which the owner's storage cannot hold,
/// ends the same way on the outcome the owner gives behind its grant, with the same read behind it.
#[test]
fn a_load_ends_at_its_first_put_that_is_not_published_with_that_put_on_one_line() {
    over_the_simulated_owner(0, |client, pump| {
        let load = Load {
            passes: 3,
            ..load_of(2, 2)
        };
        let (began, mut passes) = (pump.now_us(), Vec::new());
        let waits = (SIM_WAIT_US, SIM_SETTLE_US);
        let ended = loaded(
            client,
            pump,
            &load,
            waits,
            || false,
            |pass, _| passes.push(pass),
        );
        let line = "fill: key 2 generation 7: Failed(PermissionDenied)";
        assert_eq!((ended, passes.len()), (Err(line.to_owned()), 0));
        assert!(
            pump.now_us() - began < SIM_SETTLE_US,
            "no wait behind a PUT that failed"
        );
        assert_eq!(read(client, pump, &load, 3, SIM_WAIT_US), Read::Miss);
    });
    over_the_simulated_owner(1, |client, pump| {
        let load = Load {
            bytes: BODY_CAP,
            ..load_of(20, 2)
        };
        let ended = loaded(client, pump, &load, (SIM_WAIT_US, 0), || false, |_, _| ());
        let line = "fill: key 20 generation 7: Failed(TooLarge)";
        assert_eq!(ended, Err(line.to_owned()));
        assert_eq!(read(client, pump, &load, 21, SIM_WAIT_US), Read::Miss);
    });
}

/// A load that is asked to stop starts no further PUT and keeps no wait. Over a load of three passes of
/// two keys, a request that reads true from its fourth reading on ends the load behind three PUTs, with
/// the third, key 0 of the second pass, named as its last; the load told one pass as ended, the first,
/// which is the count `fill` keeps: a load that told a pass at its first PUT would count two. The test
/// owner answered three PUTs and no
/// more, and the pump's clock stays below the wait. A request that stands ahead of the first PUT ends the
/// load with none named and none made. A request ends a wait the load keeps: over one pass of two keys,
/// whose third reading stands ahead of the wait, a request that reads true from the fifth reading on,
/// inside the wait, ends the load as asked with the pass's second PUT named as its last, and the pump's
/// clock has moved behind the pass's end, by less than the wait; a request that reads true at the third
/// reading ends the load the same way with the clock where the pass's end left it. A wait that read no
/// request would end the first of these as written, and a wait that idled ahead of its first reading
/// would move the second's clock. The closing line says how the load ended and, in words, whether
/// the port's DMA stop was proven: a stop that was not proven fails the case whatever the load did, and a
/// load that failed a PUT, or a fill whose session did not open, fails it behind a proven stop. A load
/// that was written whole fails behind a stop that was not proven as well.
#[test]
fn a_load_that_is_asked_to_stop_starts_no_further_put_and_its_closing_line_names_its_last() {
    let third = Ok(Ended::Asked {
        last: Some((1, 0, 8)),
    });
    // A request that reads true from its `nth` reading on.
    let from = |nth: u32| {
        let readings = std::cell::Cell::new(0);
        move || {
            readings.set(readings.get() + 1);
            readings.get() >= nth
        }
    };
    over_the_simulated_owner(1, |client, pump| {
        let load = Load {
            passes: 3,
            ..load_of(0, 2)
        };
        let began = pump.now_us();
        let waits = (SIM_WAIT_US, SIM_SETTLE_US);
        let mut whole = 0;
        let ended = loaded(client, pump, &load, waits, from(4), |_, _| whole += 1);
        assert_eq!(ended, third);
        assert_eq!(whole, 1, "the passes that published whole");
        assert_eq!(pump.owner.answered(), 3);
        assert!(
            pump.now_us() - began < SIM_SETTLE_US,
            "no wait behind a request"
        );
        let ahead = loaded(client, pump, &load, waits, || true, |_, _| ());
        assert_eq!(ahead, Ok(Ended::Asked { last: None }));
        assert_eq!(pump.owner.answered(), 3);
        for (first, nth, waited) in [(2, 5, true), (4, 3, false)] {
            let mut pass_us = 0;
            let once = load_of(first, 2);
            let ended = loaded(client, pump, &once, waits, from(nth), |_, at_us| {
                pass_us = at_us;
            });
            let last = Some((0, first as u8 + 1, 7));
            assert_eq!(ended, Ok(Ended::Asked { last }), "from reading {nth}");
            let moved_us = pump.now_us() - pass_us;
            assert_eq!(moved_us > 0, waited, "{moved_us} from reading {nth}");
            assert!(moved_us < SIM_SETTLE_US, "{moved_us} from reading {nth}");
        }
    });
    let refused = "fill: key 2 generation 7: Failed(PermissionDenied)";
    let rows = [
        (
            Ok(Ended::Written),
            Ok(()),
            "fill: every pass published; the port's DMA stop is proven",
            true,
        ),
        (
            Ok(Ended::Written),
            Err("Timeout".to_owned()),
            "fill: every pass published; the port's DMA stop is not proven: Timeout",
            false,
        ),
        (
            third.clone(),
            Ok(()),
            "fill: ended by SIGTERM with pass 1 its last and key 0 at generation 8 its last PUT; \
             the port's DMA stop is proven",
            true,
        ),
        (
            Ok(Ended::Asked { last: None }),
            Ok(()),
            "fill: ended by SIGTERM ahead of its first PUT; the port's DMA stop is proven",
            true,
        ),
        (
            third,
            Err("Timeout".to_owned()),
            "fill: ended by SIGTERM with pass 1 its last and key 0 at generation 8 its last PUT; \
             the port's DMA stop is not proven: Timeout",
            false,
        ),
        (
            Err(refused.to_owned()),
            Ok(()),
            "fill: key 2 generation 7: Failed(PermissionDenied); the port's DMA stop is proven",
            false,
        ),
        (
            Err("fill: no session opened".to_owned()),
            Ok(()),
            "fill: no session opened; the port's DMA stop is proven",
            false,
        ),
    ];
    for (ended, stopped, line, passes) in rows {
        assert_eq!(
            closed(&ended, "SIGTERM", stopped),
            (line.to_owned(), passes)
        );
    }
}

/// The words of a load: the defaults of the two words that only `fill` takes, each word's range, and the
/// one bound of a key's number, which a first key and a count of keys pass together. An object's length
/// is held from 9, the length of its head: a shorter one is refused by the word's name for `fill` and
/// for `check` alike, since both read the words through one function. `check` follows
/// neither of the two words of `fill` and refuses each by its name where it would move a fill's load:
/// given both, it names the first key; given the passes alone, it names them; and given each at the
/// value it has where unset, its load is the keys from 0 in one pass. A check that passed the two words
/// over would answer the first two as it answers the third, and read from key 0 in one pass whatever a
/// fill of those words wrote. `check` reads each of the two words once: where the first key reads 0 at its check and 7 at
/// a later reading, the load is the keys from 0, where a check that built its load from a second
/// reading would read from key 7.
#[test]
fn the_words_of_a_load_are_held_to_their_ranges_and_to_the_greatest_key_number() {
    let of = |words: &[(&str, &str)]| {
        Load::of(&|name| {
            let word = words.iter().find(|(word, _)| *word == name);
            word.map(|(_, value)| (*value).to_owned())
        })
    };
    let (keys, bytes, generation) = (
        "KESTRIKE_EXERCISE_KEYS",
        "KESTRIKE_EXERCISE_BYTES",
        "KESTRIKE_EXERCISE_GENERATION",
    );
    let (first, passes) = ("KESTRIKE_EXERCISE_FIRST_KEY", "KESTRIKE_EXERCISE_PASSES");
    let stated = [
        (keys, "3"),
        (bytes, "100"),
        (generation, "18446744073709551615"),
    ];
    let load = Load {
        first: 0,
        keys: 3,
        bytes: 100,
        generation: u64::MAX,
        passes: 1,
    };
    assert_eq!(of(&stated), Ok(load));
    let with = |word: &'static str, value: &'static str| {
        let mut words: Vec<_> = stated
            .iter()
            .copied()
            .filter(|(name, _)| *name != word)
            .collect();
        words.push((word, value));
        of(&words)
    };
    let last = Load { first: 253, ..load };
    assert_eq!(with(first, "253"), Ok(last));
    let most = Load {
        passes: u32::MAX,
        ..load
    };
    assert_eq!(with(passes, "4294967295"), Ok(most));
    let least = Load { bytes: 9, ..load };
    assert_eq!(with(bytes, "9"), Ok(least));
    let moved = [
        (keys, "3"),
        (bytes, "100"),
        (generation, "18446744073709551615"),
        (first, "7"),
        (passes, "3"),
    ];
    let filling = Load {
        first: 7,
        passes: 3,
        ..load
    };
    assert_eq!(of(&moved), Ok(filling));
    let read = |words: &[(&str, &str)]| {
        read_load(&|name| {
            let word = stated.iter().chain(words).find(|(word, _)| *word == name);
            word.map(|(_, value)| (*value).to_owned())
        })
    };
    assert_eq!(
        read(&[(first, "7"), (passes, "3")]),
        Err("KESTRIKE_EXERCISE_FIRST_KEY=7 is not 0: `check` reads the keys from 0".to_owned())
    );
    assert_eq!(
        read(&[(passes, "3")]),
        Err("KESTRIKE_EXERCISE_PASSES=3 is not 1: `check` reads one pass".to_owned())
    );
    assert_eq!(read(&[(first, "0"), (passes, "1")]), Ok(load));
    // A first key that reads 0 at its first reading and 7 at each later one: the load is from key 0.
    let readings = std::cell::Cell::new(0);
    let turning = |name: &str| {
        if name == first {
            readings.set(readings.get() + 1);
            let value = if readings.get() == 1 { "0" } else { "7" };
            return Some(value.to_owned());
        }
        let word = stated.iter().find(|(word, _)| *word == name);
        word.map(|(_, value)| (*value).to_owned())
    };
    assert_eq!(read_load(&turning), Ok(load));
    assert_eq!(readings.get(), 1, "the first key is read once");
    let refused: [(&str, &str, &str); 9] = [
        (
            first,
            "254",
            "the keys 254 to 256 pass the greatest key number, 255",
        ),
        (
            first,
            "256",
            "KESTRIKE_EXERCISE_FIRST_KEY=256 is no whole number up to 255",
        ),
        (
            keys,
            "256",
            "KESTRIKE_EXERCISE_KEYS=256 is no whole number up to 255",
        ),
        (keys, "0", "KESTRIKE_EXERCISE_KEYS=0 is below 1"),
        (bytes, "8", "KESTRIKE_EXERCISE_BYTES=8 is below 9"),
        (
            bytes,
            "524289",
            "KESTRIKE_EXERCISE_BYTES=524289 is no whole number up to 524288",
        ),
        (
            generation,
            "-1",
            "KESTRIKE_EXERCISE_GENERATION=-1 is no whole number up to 18446744073709551615",
        ),
        (
            passes,
            "4294967296",
            "KESTRIKE_EXERCISE_PASSES=4294967296 is no whole number up to 4294967295",
        ),
        (passes, "0", "KESTRIKE_EXERCISE_PASSES=0 is below 1"),
    ];
    for (word, value, line) in refused {
        assert_eq!(with(word, value), Err(line.to_owned()), "{word}={value}");
    }
    assert_eq!(
        of(&stated[1..]),
        Err("KESTRIKE_EXERCISE_KEYS is not set".to_owned())
    );
    assert_eq!(
        of(&stated[..2]),
        Err("KESTRIKE_EXERCISE_GENERATION is not set".to_owned())
    );
}

/// The carried file reads as one open line of the owner's form with its line feed, and as nothing else:
/// the three accepted opens with the `(g, a)` of their tenure, and a refused open with its cause's first
/// word. An empty file, as a reset leaves it, a line without its line feed, two lines, a line of another
/// tag, a missing volume, an incarnation or a tenure that is no number, and words behind the tenure each
/// read as no line. So do a volume that is no volume name and an incarnation of 0, identities that no
/// owner prints: a reader that held neither to the owner's types would read an accepted warm open at
/// (5, 4) from each. The three accepted words are the ones the owner's open reason prints. A refused open
/// whose cause was cut inside a character reads with its code, and a tenure with such bytes reads as no
/// line. An accepted open whose volume holds a byte that is no text reads as no line either, and gives
/// `check:open-line`: a reader that took every file with the replacement character would accept it, and
/// behind a warm open with every key a miss the check would pass.
#[test]
fn the_carried_file_reads_as_one_open_line_of_the_owner_s_form_or_as_none() {
    use crate::storage::OpenReason;
    let open = "open volume=vol-0123456789abcdef0 incarnation=3";
    let read = |rest: &str| OpenLine::read(&format!("{open} {rest}"));
    let accepted = |opened, tenure| Some(OpenLine::Accepted(opened, tenure));
    assert_eq!(
        read("opened fresh tenure=3.2\n"),
        accepted(Opened::Fresh, (3, 2))
    );
    assert_eq!(
        read("opened warm tenure=5.4\n"),
        accepted(Opened::Warm, (5, 4))
    );
    let greatest = "opened cold tenure=18446744073709551615.4294967294\n";
    assert_eq!(
        read(greatest),
        accepted(Opened::Cold, (u64::MAX, u32::MAX - 1))
    );
    let refused = "refused restart::Check::Held the owner lock stands\n";
    let code = "restart::Check::Held".to_owned();
    assert_eq!(read(refused), Some(OpenLine::Refused(code.clone())));
    assert_eq!(
        read("refused restart::Check::Held\n"),
        Some(OpenLine::Refused(code))
    );
    let words = [Opened::Fresh, Opened::Warm, Opened::Cold].map(Opened::words);
    let printed = [
        OpenReason::OpenedFresh,
        OpenReason::OpenedWarm,
        OpenReason::OpenedCold,
    ];
    assert_eq!(
        words.map(str::to_owned),
        printed.map(|reason| reason.to_string())
    );
    for rest in [
        "opened warm tenure=5.4",
        "opened warm tenure=5.4\nopen volume=vol-0a incarnation=4 opened warm tenure=5.6\n",
        "opened warm tenure=5.4 \n",
        "opened warm tenure=5.\n",
        "opened warm tenure=.4\n",
        "opened warm tenure=+5.4\n",
        "opened warm tenure=5.4294967296\n",
        "opened warmly tenure=5.4\n",
        "opened hot tenure=5.4\n",
        "opened warm\n",
        "refused \n",
        "refused\n",
        "\n",
    ] {
        assert_eq!(read(rest), None, "{rest:?}");
    }
    for text in [
        "",
        "\n",
        "open volume= incarnation=3 opened warm tenure=5.4\n",
        "open volume=owner-1 incarnation=3 opened warm tenure=5.4\n",
        "open volume=vol-0a incarnation=0 opened warm tenure=5.4\n",
        "open volume=vol-0a incarnation=x opened warm tenure=5.4\n",
        "open incarnation=3 volume=vol-0a opened warm tenure=5.4\n",
        "status volume=vol-0a incarnation=3 at_us=5 phase=Serving\n",
    ] {
        assert_eq!(OpenLine::read(text), None, "{text:?}");
    }
    let cut =
        b"open volume=vol-0a incarnation=3 refused restart::Check::Held the lock of \xe2\x82\n";
    let code = "restart::Check::Held".to_owned();
    assert_eq!(OpenLine::of(cut), Some(OpenLine::Refused(code)));
    let unread = b"open volume=vol-0a incarnation=3 opened warm tenure=5.\xe2\x82\n";
    assert_eq!(OpenLine::of(unread), None);
    let damaged = b"open volume=vol-\xff incarnation=3 opened warm tenure=5.4\n";
    assert_eq!(OpenLine::of(damaged), None);
    assert_eq!(
        self::accepted(OpenLine::of(damaged).as_ref()),
        Err(Checked::failed(None, "open-line", None))
    );
}

/// One row of [`judged`]'s table: the open and its tenure, the session's `(g, a)`, the reads the keys give
/// in order with their times, and the result with the count of keys read.
type Judged<'r> = (
    (Opened, (u64, u32)),
    Option<(u64, u32)>,
    &'r [(Read, u64)],
    (bool, &'static str, &'static str, Option<u64>, usize),
);

/// The rules of `check` over stated lines, sessions and reads. `ok` is true for a fresh open at the first
/// tenure of its shard generation, activated epoch 2, whose every key read exact, and for a warm or a
/// cold open at a later tenure whose every key read exact or as a miss; the first hit is the first exact
/// read's time. A fresh open at a later tenure, a first tenure that did not open fresh, a line of another
/// tenure than the session's and no session each fail with no key read. A miss behind a fresh open, other
/// bytes and a read that ended otherwise fail at that key, with no key read behind it. A line that does
/// not read and a refused open are decided by the line alone.
#[test]
fn check_gives_ok_for_the_two_admitted_opens_alone_and_names_the_rule_that_failed() {
    let (first, later) = ((3, FIRST_EPOCH), (3, 4));
    let other = Read::Other("Failed(Cancelled)".to_owned());
    let exact = |at_us| (Read::Exact, at_us);
    let hits = [exact(40), exact(50)];
    let behind_a_miss = [(Read::Miss, 30), exact(70)];
    let misses = [(Read::Miss, 30), (Read::Miss, 35)];
    let missed = [exact(40), (Read::Miss, 45), exact(50)];
    let changed = [exact(40), (Read::OtherBytes, 45), exact(50)];
    let ended = [(other, 20), exact(50)];
    let rows: [Judged<'_>; 12] = [
        (
            (Opened::Fresh, first),
            Some(first),
            &hits,
            (true, "cold", "opened fresh", Some(40), 2),
        ),
        (
            (Opened::Warm, later),
            Some(later),
            &behind_a_miss,
            (true, "warm", "opened warm", Some(70), 2),
        ),
        (
            (Opened::Cold, later),
            Some(later),
            &misses,
            (true, "cold", "opened cold", None, 2),
        ),
        (
            (Opened::Fresh, later),
            Some(later),
            &hits,
            (false, "cold", "check:fresh-later-tenure", None, 0),
        ),
        (
            (Opened::Warm, first),
            Some(first),
            &hits,
            (false, "warm", "check:first-tenure-not-fresh", None, 0),
        ),
        (
            (Opened::Cold, first),
            Some(first),
            &hits,
            (false, "cold", "check:first-tenure-not-fresh", None, 0),
        ),
        (
            (Opened::Warm, later),
            Some((3, 6)),
            &hits,
            (false, "warm", "check:open-line", None, 0),
        ),
        (
            (Opened::Warm, later),
            Some((4, 4)),
            &hits,
            (false, "warm", "check:open-line", None, 0),
        ),
        (
            (Opened::Warm, later),
            None,
            &hits,
            (false, "warm", "check:session", None, 0),
        ),
        (
            (Opened::Fresh, first),
            Some(first),
            &missed,
            (false, "cold", "check:miss", Some(40), 2),
        ),
        (
            (Opened::Warm, later),
            Some(later),
            &changed,
            (false, "warm", "check:bytes", Some(40), 2),
        ),
        (
            (Opened::Cold, later),
            Some(later),
            &ended,
            (false, "cold", "check:read", None, 1),
        ),
    ];
    for (open, session, reads, (ok, word, reason, first_hit_us, asked)) in rows {
        let mut read = 0;
        let found = judged(open, session, &mut Vec::new(), 0..reads.len() as u8, |n| {
            read += 1;
            reads[usize::from(n)].clone()
        });
        let expected = Checked {
            ok,
            open: Some(word),
            reason_code: reason.to_owned(),
            first_hit_us,
        };
        assert_eq!((found, read), (expected, asked), "{open:?} {session:?}");
    }
    let unread = Checked {
        ok: false,
        open: None,
        reason_code: "check:open-line".to_owned(),
        first_hit_us: None,
    };
    assert_eq!(accepted(None), Err(unread));
    let refused = OpenLine::Refused("restart::Check::Held".to_owned());
    let decided = Checked {
        ok: false,
        open: Some("refused"),
        reason_code: "restart::Check::Held".to_owned(),
        first_hit_us: None,
    };
    assert_eq!(accepted(Some(&refused)), Err(decided));
}

/// The `RESULT` line is written in one call with a line feed ahead of its tag, and holds the six members
/// and no other, by name: `null` stands for the format version, for the refill, for a first hit that no
/// read gave and for the `open` of a line that did not read. A result that passed is written with `ok`
/// true, its open and its first hit: an encoder that wrote `false` whatever the result held would pass
/// every other row. A writer that refuses the line is an error.
#[test]
fn the_result_line_holds_the_six_members_alone_and_null_for_each_value_that_was_not_read() {
    let refused = Checked {
        ok: false,
        open: Some("refused"),
        reason_code: "restart::Check::Held".to_owned(),
        first_hit_us: None,
    };
    let mut out = Vec::new();
    printed(&mut out, &refused).expect("a writer that takes the line");
    let line = concat!(
        "\nRESULT {\"first_hit_ms\":null,\"format_version\":null,\"ok\":false,\"open\":\"refused\",",
        "\"reason_code\":\"restart::Check::Held\",\"refill_s\":null}\n",
    );
    assert_eq!(String::from_utf8(out).expect("text"), line);
    let passed = Checked {
        ok: true,
        open: Some("warm"),
        reason_code: "opened warm".to_owned(),
        first_hit_us: Some(2_000),
    };
    let mut out = Vec::new();
    printed(&mut out, &passed).expect("a writer that takes the line");
    let line = concat!(
        "\nRESULT {\"first_hit_ms\":2,\"format_version\":null,\"ok\":true,\"open\":\"warm\",",
        "\"reason_code\":\"opened warm\",\"refill_s\":null}\n",
    );
    assert_eq!(String::from_utf8(out).expect("text"), line);
    let unread = result(&Checked::failed(None, "open-line", None));
    let members = unread.as_object().expect("an object");
    let names: Vec<&str> = members.keys().map(String::as_str).collect();
    let six = [
        "first_hit_ms",
        "format_version",
        "ok",
        "open",
        "reason_code",
        "refill_s",
    ];
    assert_eq!(names, six);
    assert_eq!(unread["ok"], false);
    assert_eq!(unread["open"], Value::Null);
    assert_eq!(unread["reason_code"], "check:open-line");
    let hit = Checked {
        first_hit_us: Some(1_999),
        ..refused.clone()
    };
    assert_eq!(result(&hit)["first_hit_ms"], 1);
    let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
    let mut full = full.expect("the full device");
    assert!(printed(&mut full, &refused).is_err());
}

/// What `check` found stands in the case's own place ahead of the stop of its port ([`kept_ahead`]): a
/// stop that unwinds leaves the result there, and the case writes its `RESULT` line behind the unwind.
/// A body that handed the result back beside the stopped port would lose it to that unwind, and the
/// case would end with no line.
#[test]
fn what_check_found_stands_ahead_of_a_stop_that_unwinds() {
    let found = Checked::failed(Some("warm"), "miss", Some(7));
    let mut result = None;
    let unwinds = std::panic::AssertUnwindSafe(|| {
        kept_ahead::<()>(&mut result, found.clone(), || {
            std::panic::resume_unwind(Box::new("the stop"))
        });
    });
    assert!(std::panic::catch_unwind(unwinds).is_err());
    assert_eq!(result, Some(found));
}

/// The case whose child runs a load that no run ends.
const TERM_CASE: &str =
    "net::host_pair_tests::exercise::a_load_that_no_run_ends_stops_itself_on_sigterm_and_ends_at_0";

/// A load with a count of passes that no run reaches, over the simulated owner, in a process that runs
/// this case alone and installs the load's handler as `fill` does. The process says when its first pass
/// has ended, inside the sixty seconds the case gives its start, its session and that pass; the case
/// then sends it `SIGTERM` through its descriptor, and inside ten seconds the process ends at status 0
/// behind four reports in their order: the first pass, the stop of its port, for which a stand-in
/// stands, the closing line, which names the signal, the last pass and the last PUT and says that the
/// port's stop was proven, and the test owner's reading behind the session's close: no request is live,
/// and it answered one PUT a pass up to the line's last pass and none more. A load that started a
/// further PUT behind a reading of the flag that showed the signal would leave the owner one answer
/// ahead of the closing line, and an end
/// that skipped the stop of its port would leave that report out. The process installs the handler
/// through the frame that `fill` uses, so the handler stands through the stand-in's stop.
#[test]
fn a_load_that_no_run_ends_stops_itself_on_sigterm_and_ends_at_0() {
    if exact_child::is_child(TERM_CASE) {
        exact_child::child_only();
        let ran = under_the_handler(|| {
            simulated(1, |mut client, pump| {
                let endless = Load {
                    passes: u32::MAX,
                    ..load_of(0, 1)
                };
                let waits = (SIM_WAIT_US, 0);
                let ended = loaded(
                    &mut client,
                    pump,
                    &endless,
                    waits,
                    Serving::requested,
                    |pass, _| {
                        if pass == 0 {
                            exact_child::report("the first pass has ended");
                        }
                    },
                );
                let stop = |_| {
                    exact_child::report("the port stopped");
                    Ok(())
                };
                let (_, (line, passed)) =
                    finished(client, pump.now_us(), &ended, Serving::asked(), stop);
                exact_child::report(&line);
                assert!(passed, "{line}");
                pump.idle(SIM_WAIT_US);
                let (census, answered) = (pump.owner.census(), pump.owner.answered());
                let live = census.active + census.draining;
                exact_child::report(&format!(
                    "the owner answered {answered} PUTs and holds {live} requests"
                ));
            });
        });
        if let Err(unwound) = ran {
            std::panic::resume_unwind(unwound);
        }
        return;
    }
    let (started, ended) = (Duration::from_secs(60), Duration::from_secs(10));
    let mut child = exact_child::ExactChild::spawn(TERM_CASE, &[]).expect("the child starts");
    let said = child.next_report(Instant::now() + started);
    assert_eq!(said.as_deref(), Some("the first pass has ended"));
    child
        .terminate()
        .expect("the signal through the child's descriptor");
    let outcome = child.finish(Instant::now() + ended);
    let exact_child::Outcome::Completed { reports } = &outcome else {
        panic!("the process ended at status 0: {outcome:?}");
    };
    let [first, stopped, line, owner] = &reports[..] else {
        panic!("four reports: {reports:?}");
    };
    assert_eq!(
        (first.as_str(), stopped.as_str()),
        ("the first pass has ended", "the port stopped")
    );
    let named = line
        .strip_prefix("fill: ended by SIGTERM with pass ")
        .and_then(|rest| rest.strip_suffix(" its last PUT; the port's DMA stop is proven"))
        .and_then(|rest| rest.split_once(" its last and key 0 at generation "))
        .and_then(|(pass, generation)| {
            Some((pass.parse::<u64>().ok()?, generation.parse::<u64>().ok()?))
        });
    let Some((pass, generation)) = named else {
        panic!("the closing line: {line}");
    };
    assert_eq!(generation, 7 + pass, "{line}");
    let read = format!("the owner answered {} PUTs and holds 0 requests", pass + 1);
    assert_eq!(owner, &read);
}

/// The case whose child reads three words that are no text.
const WORDS_CASE: &str =
    "net::host_pair_tests::exercise::a_word_that_is_set_and_is_no_text_is_refused_by_its_name";

/// A word that is set and is no text is refused by its name, and never read as unset. A process that
/// runs this case alone is given the load's count of keys, the serve time of the owner-side cases and
/// the client's index each as the one byte 0xff, and reads them through the cases' own readers: the
/// load's, the owner-side cases' reader of the serve time ([`serve_seconds`]) and the module's reader of
/// the client's index. The load is refused at its count of keys, and the two readers each panic with
/// the refusal by the word's name, which the child catches and reports. A reader
/// that took a value that is no text as unset would say that the count is not set, and would give the
/// serve time and the index their values where unset, 600 seconds and client 0.
#[test]
fn a_word_that_is_set_and_is_no_text_is_refused_by_its_name() {
    use std::os::unix::ffi::OsStrExt;

    if exact_child::is_child(WORDS_CASE) {
        exact_child::child_only();
        exact_child::report(&format!("{:?}", Load::of(&word).err()));
        // What a reader gave: the number it read, or the message of the panic it refused with.
        let said = |read: std::thread::Result<u64>| match read {
            Ok(number) => format!("read {number}"),
            Err(refused) => refused
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default(),
        };
        exact_child::report(&said(std::panic::catch_unwind(serve_seconds)));
        exact_child::report(&said(std::panic::catch_unwind(|| client_index() as u64)));
        return;
    }
    let damaged = std::ffi::OsStr::from_bytes(b"\xff");
    let words = [
        ("KESTRIKE_EXERCISE_KEYS", damaged),
        ("KESTRIKE_SERVE_SECONDS", damaged),
        ("KESTRIKE_CLIENT", damaged),
    ];
    let child = exact_child::ExactChild::spawn(WORDS_CASE, &words).expect("the child starts");
    let outcome = child.finish(Instant::now() + Duration::from_secs(60));
    let exact_child::Outcome::Completed { reports } = &outcome else {
        panic!("the process ended at status 0: {outcome:?}");
    };
    let refused = [
        "Some(\"KESTRIKE_EXERCISE_KEYS=\u{fffd} is no whole number up to 255\")",
        "KESTRIKE_SERVE_SECONDS=\u{fffd} is no whole number; see the module docs",
        "KESTRIKE_CLIENT=\u{fffd} is no whole number; see the module docs",
    ];
    assert_eq!(reports[..], refused.map(str::to_owned));
}

/// The case whose child lets its body unwind under the load's handler.
const UNWIND_CASE: &str = "net::host_pair_tests::exercise::the_handler_stands_through_a_fallback_stop_behind_a_body_that_unwound";

/// The handler of the process's `SIGTERM` action, as the kernel holds it.
fn sigterm_action() -> libc::sighandler_t {
    // SAFETY: a zeroed `sigaction` is a valid out-parameter, and a null new action reads the disposition
    // and changes nothing.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        let read = libc::sigaction(libc::SIGTERM, std::ptr::null(), &mut action);
        assert_eq!(read, 0);
        action.sa_sigaction
    }
}

/// The frame of `fill` and of `check` holds the load's handler across its runner
/// ([`under_the_handler`]). In a process that runs this case alone, a stand-in for the runner calls a
/// body that unwinds, catches the unwind as the runner does, raises a `SIGTERM` where the runner makes
/// its fallback stop, and lets the unwind go on. The signal raised there is taken by the load's flag,
/// which read unset ahead of it, and the process goes on; behind the frame the action that the process
/// had is back, and the frame gives the body's panic. A frame that let its guard go ahead of its runner,
/// as a body that held the guard does when it unwinds, would leave the earlier action inside the
/// fallback stop, where a `SIGTERM` ends a process whose port is not shown stopped. The flag holds the
/// frame to its own handler: an action that only differs from the one ahead, as that of a frame that
/// ignored the signal for its span, sets no flag.
#[test]
fn the_handler_stands_through_a_fallback_stop_behind_a_body_that_unwound() {
    if exact_child::is_child(UNWIND_CASE) {
        exact_child::child_only();
        let before = sigterm_action();
        let mut inside = None;
        let ran = under_the_handler(|| {
            let body: std::thread::Result<()> =
                std::panic::catch_unwind(|| panic!("the body unwinds"));
            let ahead = Serving::requested();
            // SAFETY: `raise` sends the calling thread one signal and touches no memory of the process.
            // Under the frame's handler the signal sets the load's flag and ends nothing.
            let raised = unsafe { libc::raise(libc::SIGTERM) } == 0;
            inside = Some(raised && !ahead && Serving::requested());
            if let Err(unwound) = body {
                std::panic::resume_unwind(unwound);
            }
        });
        let held = inside == Some(true);
        let back = sigterm_action() == before;
        exact_child::report(&format!("unwound={} held={held} back={back}", ran.is_err()));
        return;
    }
    let child = exact_child::ExactChild::spawn(UNWIND_CASE, &[]).expect("the child starts");
    let outcome = child.finish(Instant::now() + Duration::from_secs(60));
    let exact_child::Outcome::Completed { reports } = &outcome else {
        panic!("the process ended at status 0: {outcome:?}");
    };
    assert_eq!(reports[..], ["unwound=true held=true back=true".to_owned()]);
}

/// One run of the program at `program` with `words`, to its end: its exit status and its standard
/// output. What it wrote to standard error goes to the case's own.
fn ran(program: &str, words: &[&str]) -> (Option<i32>, String) {
    let mut command = std::process::Command::new(program);
    let output = crate::bind::fixture::output_quiet(command.args(words));
    let output = output.unwrap_or_else(|error| panic!("{program} starts: {error}"));
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    (output.status.code(), out)
}

/// The report of `start` on a bind command that ended at status 0, the first line of `out`, the word's
/// standard output; `None` where the bind's status reads otherwise or the line is not the first.
fn bound(out: &str) -> Option<&str> {
    (out.lines().next()).filter(|line| line.starts_with("bind status=0 line="))
}

/// The one line of `out`, a command's standard output, that opens with `word` and a space; `None` where
/// no line of it does, or more than one.
fn opening_with<'o>(out: &'o str, word: &str) -> Option<&'o str> {
    let opens = |line: &&str| (line.strip_prefix(word)).is_some_and(|rest| rest.starts_with(' '));
    let mut lines = out.lines().filter(opens);
    let line = lines.next()?;
    lines.next().is_none().then_some(line)
}

/// The kill's two witnesses where they name the child that the readiness line named: the kill's note
/// and the restart's line, each without its line feed. `serving`, the line
/// `start volume=V incarnation=N ...`, gives the volume and the incarnation. The note is the one line of
/// `note`, the standard output of `kill`, that opens with the word `kill`, and the restart's line the
/// one line of `restart`, that of `supervised-restart`, that opens with that word. Each of the two lines
/// holds the volume as the word `volume=V` and the incarnation beside it, as the word `incarnation=N` in
/// the note and `killed=N` in the restart's line, each whole: an incarnation counts inside one volume,
/// so a line of another volume with that number names another child, whatever a further line of the
/// output holds.
fn one_child<'o>(serving: &str, note: &'o str, restart: &'o str) -> Option<(&'o str, &'o str)> {
    let holds = |line: &str, word: &str| line.split(' ').any(|held| held == word);
    let named = |key: &str| (serving.split_whitespace()).find_map(|word| word.strip_prefix(key));
    let (volume, incarnation) = (named("volume=")?, named("incarnation=")?);
    let volume = format!("volume={volume}");
    let (note, restart) = (
        opening_with(note, "kill")?,
        opening_with(restart, "supervised-restart")?,
    );
    let one = holds(note, &volume)
        && holds(note, &format!("incarnation={incarnation}"))
        && holds(restart, &volume)
        && holds(restart, &format!("killed={incarnation}"));
    one.then_some((note, restart))
}

/// Whether `out`, the standard output of the bind tool's release, holds one verdict and that verdict is
/// `released`. A line of the owner lock is no verdict, and every other line of the output is read as
/// one. The tool ends at status 0 with another verdict as well: for a function that left
/// the host, whose record it removes, for a record of an earlier boot, which it clears, and where the
/// directory holds no record. None of those is a release of the devices that `start` bound, and an
/// output that holds one of them beside `released` does not say which of the two the tool did.
fn released(out: &str) -> bool {
    let mut verdicts =
        (out.lines()).filter(|line| !line.starts_with("kestrike-bind: owner lock: "));
    verdicts.next() == Some("released") && verdicts.next().is_none()
}

/// The words of the bind tool's release of the state directory `state`: `--release --state-dir` with the
/// directory, and `--volume` with the volume that `serving` names, the readiness line
/// `start volume=V ...`, so that the tool holds the directory's record to that volume. `None` for a line
/// that names no volume.
fn release_words<'w>(state: &'w str, serving: &'w str) -> Option<Vec<&'w str>> {
    let volume = (serving.split(' ')).find_map(|word| word.strip_prefix("volume="))?;
    Some(vec!["--release", "--state-dir", state, "--volume", volume])
}

/// What one of the two owner-side cases does beside the start, the serve time, the stop and the release.
#[derive(Clone, Copy)]
enum Beside {
    /// Ahead of the start, it runs the default build that this word of the environment names, which
    /// must refuse.
    Refusal(&'static str),
    /// Half its serve time behind the readiness line, it kills the serving child and reads the restart.
    Kill,
}

/// The serve time of an owner-side case in seconds, from `KESTRIKE_SERVE_SECONDS`: 600 where unset.
///
/// # Panics
///
/// With the refusal's line, by the word's name, where the value is set and is no whole number, one that
/// is no text among them.
fn serve_seconds() -> u64 {
    counted(&word, "KESTRIKE_SERVE_SECONDS", 600)
        .unwrap_or_else(|refused| panic!("{refused}; see the module docs"))
}

/// Holds the state word of an owner-side case to its configuration: the file at `config` loads under the
/// owner's loader, and the state directory it names, which the owner program's words and the serving
/// child use, is `state`.
///
/// # Errors
///
/// The refusal's line, by the word's name: `KESTRIKE_OWNER_CONFIG` with the loader's refusal for a file
/// that does not load, and `KESTRIKE_OWNER_STATE` with both directories for a configuration over
/// another one.
fn one_directory(config: &std::path::Path, state: &std::path::Path) -> Result<(), String> {
    let loaded = crate::host::config::Config::load(config).map_err(|refused| {
        let config = config.display();
        format!("KESTRIKE_OWNER_CONFIG={config} does not load: {refused:?}")
    })?;
    if loaded.state != state {
        let (state, named) = (state.display(), loaded.state.display());
        return Err(format!(
            "KESTRIKE_OWNER_STATE={state} is not the state directory of KESTRIKE_OWNER_CONFIG, {named}"
        ));
    }
    Ok(())
}

/// Whether nothing stands at `path`: the read of the entry's own metadata, which follows no link at
/// the name, ends as `NotFound`. Every other answer is an entry that stands: an entry of any kind, a
/// link to nothing among them, and each other error of the read.
fn nothing_at(path: &std::path::Path) -> bool {
    matches!(path.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

/// The four words of an owner-side case that name its programs and its directory: the lab build, the
/// configuration, the bind command and the state directory.
struct Owner {
    binary: String,
    config: String,
    bind: String,
    state: String,
}

impl Owner {
    /// The four words as `word` gives them, with the state word held to the configuration
    /// ([`one_directory`]), ahead of every act on the host.
    ///
    /// # Panics
    ///
    /// As `word` does for a word it does not give, and with the refusal's line of [`one_directory`].
    fn of(word: &dyn Fn(&str) -> String) -> Self {
        let (binary, config) = (word("KESTRIKE_OWNER_BINARY"), word("KESTRIKE_OWNER_CONFIG"));
        let (bind, state) = (word("KESTRIKE_OWNER_BIND"), word("KESTRIKE_OWNER_STATE"));
        // Ahead of every act on the host: the configuration loads, and its state directory is the stated one.
        one_directory(std::path::Path::new(&config), std::path::Path::new(&state))
            .unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
        Self {
            binary,
            config,
            bind,
            state,
        }
    }

    /// The bind command: its program and its words.
    fn bind(&self) -> Vec<&str> {
        self.bind.split(' ').collect()
    }

    /// The mappings file of the state directory.
    fn mappings(&self) -> std::path::PathBuf {
        std::path::Path::new(&self.state).join(crate::bind::MAPPINGS_NAME)
    }

    /// The lab build's `start` with the bind command, to the readiness line, which it returns: the
    /// line `start volume=V incarnation=N ...` of the word's standard output. It prints the bind's
    /// witness ([`bound`]) and the readiness line.
    ///
    /// # Panics
    ///
    /// Where a mappings file stands ahead of the word, where the word ends at another status than 0,
    /// where no mappings file stands behind it, and where its output holds no witness of the bind or
    /// no readiness line.
    fn start(&self) -> String {
        // The stated directory is the bind's own where its mappings file is absent ahead of `start` and
        // stands behind it; the file's absence behind a release is then a change that the case saw.
        assert!(
            nothing_at(&self.mappings()),
            "a mappings file stands ahead of `start`"
        );
        let start = [
            &["start", "--config", &self.config, "--"][..],
            &self.bind()[..],
        ]
        .concat();
        let (status, out) = ran(&self.binary, &start);
        assert_eq!(status, Some(0), "start: {out}");
        assert!(
            self.mappings().symlink_metadata().is_ok(),
            "the bind wrote no mappings file in the stated directory"
        );
        eprintln!(
            "observe: {}",
            bound(&out).expect("start printed the bind's status 0")
        );
        let serving = out.lines().find(|line| line.starts_with("start volume="));
        let serving = serving.expect("start printed the child that serves");
        eprintln!("owner supervised and serving: {serving}");
        serving.to_owned()
    }

    /// One run of `stop`: its exit status and its standard output.
    fn stop(&self) -> (Option<i32>, String) {
        ran(&self.binary, &["stop", "--config", &self.config])
    }
}

/// The owner side of an exercise on the owner host, as the module's text states it for the two cases:
/// the lab build's `start`, the serve time, the unit's stop and the release of the binding, with the act
/// that `beside` names.
fn supervised(beside: Beside) {
    let (refusing, kill) = match beside {
        Beside::Refusal(word) => (Some(word), false),
        Beside::Kill => (None, true),
    };
    let seconds = serve_seconds();
    let word = |name: &str| {
        std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the module docs"))
    };
    let owner = Owner::of(&word);
    let (binary, config) = (&owner.binary, &owner.config);
    let serve = Duration::from_secs(seconds);
    let bind = owner.bind();
    if let Some(refusing) = refusing {
        let refusing = word(refusing);
        let (status, out) = ran(&refusing, &["start", "--config", config, "--", bind[0]]);
        assert_eq!(
            (status, out.as_str()),
            (Some(2), ""),
            "the default build refuses"
        );
        eprintln!("observe: default-build status 2 and nothing on standard output");
    }
    let serving = owner.start();
    let serving = serving.as_str();
    let since = Instant::now();
    if kill {
        std::thread::sleep(serve / 2);
        let (status, note) = ran(binary, &["kill", "--config", config]);
        assert_eq!(status, Some(0), "kill: {note}");
        let (status, restart) = ran(binary, &["supervised-restart", "--config", config]);
        assert_eq!(
            status,
            Some(0),
            "supervised-restart: {restart}; the kill's note: {note}"
        );
        // A signal was sent: a failure here releases nothing, and the host is restored as the profile's
        // text says.
        let Some((note, restart)) = one_child(serving, &note, &restart) else {
            panic!(
                "the kill's note and the restart's line name the child of the readiness line: {note}{restart}"
            );
        };
        eprintln!("observe: {note}");
        eprintln!("observe: {restart}");
    }
    std::thread::sleep(serve.saturating_sub(since.elapsed()));
    let (status, out) = owner.stop();
    assert_eq!(status, Some(0), "stop: {out}");
    // The release names the volume of the readiness line, so the bind tool holds its record to it.
    let release =
        release_words(&owner.state, serving).expect("the readiness line names its volume");
    let (status, out) = ran(bind[0], &release);
    assert_eq!(status, Some(0), "the release: {out}");
    assert!(released(&out), "the release's verdict: {out}");
    assert!(
        nothing_at(&owner.mappings()),
        "the release left the mappings file"
    );
    eprintln!("observe: release status 0 with the verdict released and no mappings file");
}

/// The owner side of the profile `owner-supervised` (the module's text states the inputs and the lines).
#[test]
#[ignore = "needs the owner host of a lab pair: root, the supervisor's unit installed, the owner's volume and ENI unbound once scripts/bind-holders.sh showed no process holds the volume, and the KESTRIKE_OWNER_* values of the module's text"]
fn the_supervised_owner_serves_its_time_and_releases_its_volume() {
    supervised(Beside::Refusal("KESTRIKE_OWNER_DEFAULT_BINARY"));
}

/// The owner side of the profile `owner-supervised-sigkill` (the module's text states the inputs and the
/// lines).
#[test]
#[ignore = "needs the owner host of a lab pair: root, the supervisor's unit installed, the owner's volume and ENI unbound once scripts/bind-holders.sh showed no process holds the volume, the KESTRIKE_OWNER_* values of the module's text and the deployment owner's abrupt-death evidence"]
fn the_supervised_owner_restarts_behind_a_kill_and_releases_its_volume() {
    supervised(Beside::Kill);
}

/// The word of the third owner-side case that holds its minute.
const MINUTE: &str = "KESTRIKE_OWNER_KILL_MINUTE_US";
/// The word that holds the ID of the boot whose clock the minute was read from.
const BOOT: &str = "KESTRIKE_OWNER_KILL_BOOT";
/// The word that holds the path of the hold's file.
const HOLD: &str = "KESTRIKE_OWNER_KILL_HOLD";
/// The word that holds the path of the ready file.
const READY: &str = "KESTRIKE_OWNER_KILL_READY";
/// The word that says how the case ends behind the restart's line: `stop` or `serve`.
const END: &str = "KESTRIKE_OWNER_KILL_END";
/// The word that holds the bound of `supervised-restart` in seconds.
const RESTART: &str = "KESTRIKE_OWNER_RESTART_SECONDS";
/// The longest minute, in microseconds of the boot clock.
const MINUTE_US: u64 = 60_000_000;
/// The bytes a ready file holds at the most.
const READY_BYTES: u64 = 512;

/// How the third owner-side case ends behind the restart's line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// It serves the rest of its time and stops the unit.
    Stop,
    /// It ends at once and leaves the unit running.
    Serve,
}

/// The words of the third owner-side case beside the four of [`Owner`].
#[derive(Debug, PartialEq, Eq)]
struct Minute {
    /// The minute's first instant, a reading of the owner host's boot clock in microseconds.
    first_us: u64,
    /// The minute's last instant, a reading of the same clock.
    last_us: u64,
    /// The ID of the boot whose clock gave the two readings.
    boot: String,
    hold: std::path::PathBuf,
    ready: std::path::PathBuf,
    end: End,
    /// The bound of `supervised-restart`.
    restart: Duration,
    /// The time from the readiness line to the stop.
    serve: Duration,
}

impl Minute {
    /// The words as `word` gives them. The minute is `A..B`, two whole numbers with A below B and B at
    /// most [`MINUTE_US`] behind A; the boot's ID is a text of one line; each path is absolute; the end
    /// is `stop` or `serve`. The bound of `supervised-restart` is 300 seconds and the serve time 600
    /// where its word is unset.
    ///
    /// # Errors
    ///
    /// The refusal's line, by the word's name, for a required word that is not set and for a value
    /// of another form. A value that is no text is one: `word` gives it with a character that no
    /// number, no ID, no path of the case and neither end holds.
    fn of(word: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let set = |name: &str| word(name).ok_or_else(|| format!("{name} is not set"));
        let text = |name: &str, value: &str| match value.contains('\u{fffd}') {
            true => Err(format!("{name}={value} is no text")),
            false => Ok(()),
        };
        let minute = set(MINUTE)?;
        let readings = minute.split_once("..").and_then(|(first, last)| {
            let (first, last): (u64, u64) = (first.parse().ok()?, last.parse().ok()?);
            (first < last && last - first <= MINUTE_US).then_some((first, last))
        });
        let (first_us, last_us) = readings.ok_or_else(|| {
            format!(
                "{MINUTE}={minute} is no minute A..B of two readings of the boot clock in microseconds, \
                 A below B and B at most {MINUTE_US} behind A"
            )
        })?;
        let boot = set(BOOT)?;
        text(BOOT, &boot)?;
        if boot.is_empty() || boot.contains(char::is_whitespace) {
            return Err(format!("{BOOT}={boot} is no ID of a boot"));
        }
        let path = |name: &str| {
            let value = set(name)?;
            text(name, &value)?;
            match value.starts_with('/') {
                true => Ok(std::path::PathBuf::from(value)),
                false => Err(format!("{name}={value} is no absolute path")),
            }
        };
        let (hold, ready) = (path(HOLD)?, path(READY)?);
        let end = match set(END)?.as_str() {
            "stop" => End::Stop,
            "serve" => End::Serve,
            other => return Err(format!("{END}={other} is neither `stop` nor `serve`")),
        };
        let restart = Duration::from_secs(counted(word, RESTART, 300)?);
        let serve = Duration::from_secs(counted(word, "KESTRIKE_SERVE_SECONDS", 600)?);
        Ok(Self {
            first_us,
            last_us,
            boot,
            hold,
            ready,
            end,
            restart,
            serve,
        })
    }
}

/// What the third owner-side case reads of its host beside its files and its programs' output.
struct Reads<'r> {
    /// A word of the environment, as [`word`] gives it.
    word: &'r dyn Fn(&str) -> Option<String>,
    /// The ID of the host's running boot, and `None` where it does not read.
    boot: &'r dyn Fn() -> Option<String>,
    /// The host's boot clock in microseconds, the clock whose readings `kestrike-owner kill` prints in
    /// its note, and `None` where it gives no reading.
    now: &'r dyn Fn() -> Option<u64>,
    /// A wait of the given length.
    pause: &'r dyn Fn(Duration),
}

impl Reads<'_> {
    /// Holds the running boot to the one whose clock the minute was read from.
    fn same_boot(&self, minute: &Minute) -> Result<(), String> {
        match (self.boot)() {
            Some(boot) if boot == minute.boot => Ok(()),
            Some(boot) => Err(format!(
                "the boot: {BOOT}={} is not the ID of the running boot, {boot}",
                minute.boot
            )),
            None => Err("the boot: the ID of the running boot does not read".to_owned()),
        }
    }

    /// A reading of the boot clock that lies inside the minute.
    fn inside(&self, minute: &Minute) -> Result<u64, String> {
        let (first, last) = (minute.first_us, minute.last_us);
        match (self.now)() {
            Some(at_us) if (first..=last).contains(&at_us) => Ok(at_us),
            Some(at_us) => Err(format!(
                "the minute: the boot clock reads {at_us}, outside the minute {first}..{last}"
            )),
            None => Err("the minute: the boot clock gave no reading".to_owned()),
        }
    }

    /// Waits for the minute's first instant, from the readiness line.
    ///
    /// # Errors
    ///
    /// Where that instant has passed at the readiness line, where the clock gives no reading, and
    /// where the reading that ends the wait lies behind the minute.
    fn awaited(&self, minute: &Minute) -> Result<(), String> {
        let unread = || "the minute: the boot clock gave no reading".to_owned();
        let (first, last) = (minute.first_us, minute.last_us);
        let mut at_us = (self.now)().ok_or_else(unread)?;
        if at_us >= first {
            return Err(format!(
                "the minute: the boot clock reads {at_us} at the readiness line, and the first instant \
                 of the minute {first}..{last} has passed"
            ));
        }
        while at_us < first {
            (self.pause)(Duration::from_micros((first - at_us).min(SLICE_US)));
            at_us = (self.now)().ok_or_else(unread)?;
        }
        self.inside(minute).map(|_| ())
    }
}

/// The values of the words of `line` behind its first word: `Some` where the line is `opens`, then
/// one word for each key of `keys` in their order, each the key and its value, and no word more, with
/// one space between two words.
fn values<'l, const N: usize>(line: &'l str, opens: &str, keys: [&str; N]) -> Option<[&'l str; N]> {
    let mut words = line.split(' ');
    if words.next()? != opens {
        return None;
    }
    let mut values = [""; N];
    for (value, key) in values.iter_mut().zip(keys) {
        *value = words.next()?.strip_prefix(key)?;
    }
    words.next().is_none().then_some(values)
}

/// A child of the supervisor's record as a word of the owner program names it: by its volume, its
/// incarnation, its process ID and the time of its `start` line in the record, each as the word
/// prints it. `status` prints that time as `at_us` and the note of `kill` as `start_us`.
#[derive(Debug, PartialEq, Eq)]
struct Child {
    volume: String,
    incarnation: String,
    pid: String,
    start_us: String,
}

/// The child that `shown`, the standard output of `status`, names as the record's newest, where it
/// is the serving child of the readiness line `serving`: the first line of `shown` is
/// `start volume=V incarnation=N at_us=T pid=P phase=Serving` with the volume and the incarnation of
/// the readiness line, and the second is `no end` or the end of another child.
///
/// # Errors
///
/// What `shown` holds in the place of such a child: no `start` line of that form, another child,
/// another phase, the end of this child, or a second line that is neither form.
fn serving_child(serving: &str, shown: &str) -> Result<Child, String> {
    let mut lines = shown.lines();
    let first = lines.next().unwrap_or_default();
    let keys = ["volume=", "incarnation=", "at_us=", "pid=", "phase="];
    let Some([volume, incarnation, start_us, pid, phase]) = values(first, "start", keys) else {
        return Err(format!("`status` shows no start of a child: {first}"));
    };
    let named = |key: &str| (serving.split_whitespace()).find_map(|word| word.strip_prefix(key));
    if (named("volume="), named("incarnation=")) != (Some(volume), Some(incarnation)) {
        return Err(format!(
            "the record's newest child is not the child of the readiness line: {first}"
        ));
    }
    if phase != "Serving" {
        return Err(format!(
            "the child of the readiness line does not serve: {first}"
        ));
    }
    let end = lines.next().unwrap_or_default();
    let holds = |word: String| end.split(' ').any(|held| held == word);
    let ended = holds(format!("volume={volume}")) && holds(format!("incarnation={incarnation}"));
    match end {
        "no end" => {}
        _ if end.starts_with("end ") && !ended => {}
        _ => {
            return Err(format!(
                "the child of the readiness line has ended, or `status` shows no end that reads: {end}"
            ));
        }
    }
    let text = str::to_owned;
    Ok(Child {
        volume: text(volume),
        incarnation: text(incarnation),
        pid: text(pid),
        start_us: text(start_us),
    })
}

/// The ready file's one line, where the file at `path` says that the client side is ready for
/// `child`: a regular file of [`READY_BYTES`] at the most, read without a wait, that holds the one line
/// `ready volume=V incarnation=N reader_pid=P reader_start_us=T first_answer_us=T` and its line feed,
/// with the volume and the incarnation of `child`, a process ID above 0 and two whole numbers of
/// which the first answer is not the smaller. The reader's two times are readings of the boot clock of
/// the reader's host, so the case compares them with each other alone.
///
/// # Errors
///
/// What stands in the place of such a file.
fn ready_line(path: &std::path::Path, child: &Child) -> Result<String, String> {
    let shown = path.display();
    let bytes = crate::bind::Host::bytes_of(path, READY_BYTES);
    let bytes = bytes
        .ok_or_else(|| format!("{shown} is no regular file of {READY_BYTES} bytes at the most"))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{shown} holds no text"))?;
    let line = text.strip_suffix('\n').filter(|line| !line.contains('\n'));
    let line = line.ok_or_else(|| format!("{shown} holds no one line with its line feed"))?;
    let keys = [
        "volume=",
        "incarnation=",
        "reader_pid=",
        "reader_start_us=",
        "first_answer_us=",
    ];
    let Some([volume, incarnation, pid, start_us, answer_us]) = values(line, "ready", keys) else {
        return Err(format!("{shown} holds no ready line: {line}"));
    };
    if (volume, incarnation) != (child.volume.as_str(), child.incarnation.as_str()) {
        return Err(format!(
            "{shown} names another child than volume={} incarnation={}: {line}",
            child.volume, child.incarnation
        ));
    }
    let reader = pid.parse::<u32>().ok().filter(|pid| *pid > 0);
    let times = (start_us.parse::<u64>().ok()).zip(answer_us.parse::<u64>().ok());
    match reader.zip(times.filter(|(start_us, answer_us)| start_us <= answer_us)) {
        Some(_) => Ok(line.to_owned()),
        None => Err(format!(
            "{shown} names no reader with a first answer behind its start: {line}"
        )),
    }
}

/// THE LAST LOOK of the third owner-side case, in this order: the boot, the child, the ready file and
/// last the hold. The running boot is the minute's ([`Reads::same_boot`]); the record's newest child is
/// the serving child of the readiness line ([`serving_child`]), by one run of `status`; the ready file
/// names that child ([`ready_line`]); and nothing stands at the hold's path ([`nothing_at`]), where
/// every answer but that one is a hold. Behind each of the last three the boot clock is read and must
/// lie inside the minute, and the look prints one line with that reading.
///
/// # Errors
///
/// The condition that failed, by its name: the boot, the child, the client side, a hold, the minute.
fn last_look(
    reads: &Reads<'_>,
    minute: &Minute,
    owner: &Owner,
    serving: &str,
) -> Result<Child, String> {
    reads.same_boot(minute)?;
    let (status, shown) = ran(&owner.binary, &["status", "--config", &owner.config]);
    if status != Some(0) {
        return Err(format!("the child: `status` ended at {status:?}: {shown}"));
    }
    let child = serving_child(serving, &shown).map_err(|other| format!("the child: {other}"))?;
    let at_us = reads.inside(minute)?;
    let Child {
        volume,
        incarnation,
        pid,
        start_us,
    } = &child;
    eprintln!(
        "observe: the child of the look volume={volume} incarnation={incarnation} pid={pid} \
         start_us={start_us} serves at clock_us={at_us}"
    );
    let line = ready_line(&minute.ready, &child)
        .map_err(|other| format!("the client side is not ready: {other}"))?;
    let at_us = reads.inside(minute)?;
    eprintln!("observe: the client side is ready at clock_us={at_us}: {line}");
    let hold = minute.hold.display();
    if !nothing_at(&minute.hold) {
        return Err(format!("a hold stands: {hold}"));
    }
    let at_us = reads.inside(minute)?;
    eprintln!("observe: no hold stands at {hold} at clock_us={at_us}");
    Ok(child)
}

/// The note of the one run of `kill`, where that run signalled `child` inside the minute: the run
/// ended at status 0, its standard output `out` holds one line that opens with `kill`, that line is
/// `kill volume=V incarnation=N pid=P start_us=T before_us=T after_us=T` with the four values of
/// `child`, and both readings around the signal lie inside the minute. The product prints 0 for a
/// first reading that its clock refused, which lies in no minute.
///
/// # Errors
///
/// What the run gave in the place of such a note. Every one of them stands behind the one run of
/// the word, and the line says whether a signal went out: by the statuses of the owner program's
/// table, none at status 1, and one at status 5 and behind every note.
fn signalled(
    minute: &Minute,
    child: &Child,
    (status, out): (Option<i32>, &str),
) -> Result<String, String> {
    let once = "the word is run no second time";
    match status {
        Some(0) => {}
        Some(1) => {
            return Err(format!(
                "`kill` ended at status 1, at which it sent no signal; {once}: {out}"
            ));
        }
        other => {
            return Err(format!(
                "`kill` ended at {other:?}, and its signal is taken as sent; {once}: {out}"
            ));
        }
    }
    let Some(note) = opening_with(out, "kill") else {
        return Err(format!(
            "no note stands: `kill` ended at status 0 without its one line; {once}: {out}"
        ));
    };
    let keys = [
        "volume=",
        "incarnation=",
        "pid=",
        "start_us=",
        "before_us=",
        "after_us=",
    ];
    let Some([volume, incarnation, pid, start_us, before_us, after_us]) =
        values(note, "kill", keys)
    else {
        return Err(format!(
            "no note stands: the line of `kill` is no note; {once}: {note}"
        ));
    };
    let text = str::to_owned;
    let noted = Child {
        volume: text(volume),
        incarnation: text(incarnation),
        pid: text(pid),
        start_us: text(start_us),
    };
    if noted != *child {
        return Err(format!(
            "another child was signalled than the look read, {child:?}; {once}: {note}"
        ));
    }
    let (first, last) = (minute.first_us, minute.last_us);
    let inside =
        |reading: &str| (reading.parse::<u64>()).is_ok_and(|at_us| (first..=last).contains(&at_us));
    if !(inside(before_us) && inside(after_us)) {
        return Err(format!(
            "the signal's readings lie outside the minute {first}..{last}; {once}: {note}"
        ));
    }
    Ok(note.to_owned())
}

/// One run of the program at `program` with `words`, as [`ran`] makes it, that is given `bound` to
/// end: its exit status and its standard output, or `None` for a run that has not ended at the bound.
/// Behind the bound the case ends the program's process, its own child, by the standard library's
/// kill, awaits that end, and drops what the run printed. Both of the run's pipes are drained from its
/// start, so a program that fills one does not wait on the case.
fn ran_within(program: &str, words: &[&str], bound: Duration) -> Option<(Option<i32>, String)> {
    use std::io::Read;
    use std::process::Stdio;

    let mut command = std::process::Command::new(program);
    command.args(words).stdin(Stdio::null());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let quiet = crate::bind::fixture::spawn_quiet();
    let spawned = command.spawn();
    drop(quiet);
    let mut child = spawned.unwrap_or_else(|error| panic!("{program} starts: {error}"));
    let drained = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.map(|mut pipe| pipe.read_to_end(&mut bytes));
            bytes
        })
    };
    let out = drained(child.stdout.take().map(|pipe| Box::new(pipe) as _));
    let err = drained(child.stderr.take().map(|pipe| Box::new(pipe) as _));
    let end = Instant::now() + bound;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) | Err(_) => {
                let _ = child.kill().and_then(|()| child.wait());
                return None;
            }
        }
    };
    let read = |drained: std::thread::JoinHandle<Vec<u8>>| {
        String::from_utf8_lossy(&drained.join().unwrap_or_default()).into_owned()
    };
    eprint!("{}", read(err));
    Some((status.code(), read(out)))
}

/// The last line of the third owner-side case under the end `serve`.
const SERVES_ON: &str = "observe: the volume stays bound: the owner serves on, no stop was made and nothing is released";
/// The last line of the third owner-side case under the end `stop`.
const STOPPED: &str = "observe: the volume stays bound: the unit is stopped, nothing is released, and the host is for its provider to stop";

/// The owner side of the third owner-side case, as the module's text states it: the words, the
/// lab build's `start`, the wait for the minute, THE LAST LOOK, the one run of `kill`, the restart
/// inside its bound, and the end that the end's word names, whose last line it prints and returns. It
/// releases nothing.
///
/// THE RULE: the case sends at most one signal, by one run of `kill`, and only where every condition
/// of the last look held and that look lies inside the written minute. In every other state it runs
/// no `kill`. `kill` is run at one place, in no loop, and nothing behind it runs it again.
///
/// # Errors
///
/// The line of the condition that failed, ahead of the send or behind it; the case then runs no word
/// more, no `stop` among them.
///
/// # Panics
///
/// As [`Owner::of`] and [`Owner::start`] do, ahead of the minute, and where a word does not start.
fn killed_in_its_minute(reads: &Reads<'_>) -> Result<&'static str, String> {
    let minute = Minute::of(reads.word)?;
    let set = |name: &str| {
        (reads.word)(name).unwrap_or_else(|| panic!("set {name}; see the module docs"))
    };
    let owner = Owner::of(&set);
    let (binary, config) = (&owner.binary, &owner.config);
    reads.same_boot(&minute)?;
    if !nothing_at(&minute.ready) {
        let ready = minute.ready.display();
        return Err(format!(
            "{READY}={ready} stands ahead of `start`: a ready file is of this run only where the run saw \
             it come"
        ));
    }
    let serving = owner.start();
    let since = Instant::now();
    reads.awaited(&minute)?;
    let child = last_look(reads, &minute, &owner, &serving)?;
    // THE ONE SIGNAL: the one run of `kill` of this case. Whatever it gives, no line below runs it again.
    let (status, out) = ran(binary, &["kill", "--config", config]);
    let note = signalled(&minute, &child, (status, &out))?;
    eprintln!("observe: {note}");
    if !nothing_at(&minute.hold) {
        let hold = minute.hold.display();
        return Err(format!(
            "a hold stands behind the send, which the last look did not see: {hold}"
        ));
    }
    let words = ["supervised-restart", "--config", config];
    let Some((status, restart)) = ran_within(binary, &words, minute.restart) else {
        let bound = minute.restart.as_secs();
        return Err(format!(
            "`supervised-restart` did not end inside the {bound} s of {RESTART}, and the case ended \
             its process"
        ));
    };
    if status != Some(0) {
        return Err(format!(
            "`supervised-restart` ended at {status:?}: {restart}; the kill's note: {note}"
        ));
    }
    let Some((_, restart)) = one_child(&serving, &out, &restart) else {
        return Err(format!(
            "the restart's line does not name the child of the readiness line: {restart}; the \
             kill's note: {note}"
        ));
    };
    eprintln!("observe: {restart}");
    if minute.end == End::Serve {
        eprintln!("{SERVES_ON}");
        return Ok(SERVES_ON);
    }
    (reads.pause)(minute.serve.saturating_sub(since.elapsed()));
    let (status, out) = owner.stop();
    let unit = std::path::Path::new(config).file_stem();
    let unit = unit.unwrap_or_default().to_string_lossy();
    let stopped = format!("stop unit=kestrike-owner@{unit}.service state=inactive");
    if (status, opening_with(&out, "stop")) != (Some(0), Some(stopped.as_str())) {
        return Err(format!(
            "`stop` ended at {status:?} and did not show the unit stopped as `{stopped}`: {out}"
        ));
    }
    eprintln!("observe: {stopped}");
    eprintln!("{STOPPED}");
    Ok(STOPPED)
}

/// The owner-side cases take the bind's witness from the first line of `start`'s standard output alone,
/// and only where the bind ended at status 0: a bind that ended otherwise, a line of the bind behind
/// another line and an empty output give no witness, so a refused bind leaves its profile uncredited.
#[test]
fn the_bind_s_witness_is_the_first_line_of_start_for_a_bind_that_ended_at_0() {
    let served = "bind status=0 line=bound Mappings { boot: 7 }\nstart volume=vol-0a incarnation=2 serving_us=1150\n";
    assert_eq!(
        bound(served),
        Some("bind status=0 line=bound Mappings { boot: 7 }")
    );
    for out in [
        "bind status=75 line=kestrike-bind: Lock(Kind(WouldBlock))\n",
        "bind status=signal:9 line=\n",
        "start volume=vol-0a incarnation=2 serving_us=1150\nbind status=0 line=bound\n",
        " bind status=0 line=bound\n",
        "",
    ] {
        assert_eq!(bound(out), None, "{out:?}");
    }
}

/// The second owner-side case prints the kill's note and the restart's line only where both name the
/// child of the readiness line, each by a whole word. A note of a later child, a restart's line of a
/// later child, an incarnation that only begins with the served one's digits, in the note or in the
/// restart's line, a restart's line with no kill, a note of another volume, a restart's line of another
/// volume, and a readiness line that names no incarnation give no witness: a reading that held the
/// incarnation alone would take a line of another volume's child of that number. A note, and a restart's
/// line, of another volume's child of that number gives none either where a second line of the same
/// output names the served volume: a reading that joined the words of every line would take the volume
/// from one line and the incarnation from the other. Two notes in one output give none.
#[test]
fn the_kill_s_witnesses_are_held_to_the_child_that_the_readiness_line_named() {
    let serving = "start volume=vol-0a incarnation=2 serving_us=1150";
    let note = "kill volume=vol-0a incarnation=2 pid=41 start_us=9 before_us=20 after_us=21\n";
    let restart = "supervised-restart volume=vol-0a killed=2 successor=3 signal_sent_us=20..21\n";
    let lines = (note.trim_end(), restart.trim_end());
    assert_eq!(one_child(serving, note, restart), Some(lines));
    let later = note.replace("incarnation=2", "incarnation=3");
    let longer = note.replace("incarnation=2", "incarnation=21");
    let other = restart.replace("killed=2", "killed=3");
    let beyond = restart.replace("killed=2", "killed=21");
    let unkilled = "supervised-restart volume=vol-0a serving=2\n";
    let elsewhere = note.replace("volume=vol-0a", "volume=vol-0b");
    let moved = restart.replace("volume=vol-0a", "volume=vol-0b");
    let beside = format!("{elsewhere}status volume=vol-0a at_us=22\n");
    let joined = format!("{moved}status volume=vol-0a at_us=22\n");
    let twice = format!("{note}{note}");
    for (serving, note, restart) in [
        (serving, beside.as_str(), restart),
        (serving, note, joined.as_str()),
        (serving, twice.as_str(), restart),
        (serving, later.as_str(), restart),
        (serving, longer.as_str(), restart),
        (serving, note, other.as_str()),
        (serving, note, beyond.as_str()),
        (serving, note, unkilled),
        (serving, elsewhere.as_str(), restart),
        (serving, note, moved.as_str()),
        ("start volume=vol-0a", note, restart),
    ] {
        assert_eq!(one_child(serving, note, restart), None, "{note}{restart}");
    }
}

/// The release names the volume of the readiness line ([`release_words`]): the line
/// `start volume=vol-0a incarnation=2 serving_us=1150` gives `--volume vol-0a` behind the state
/// directory's two words, and a line that names no volume gives no words. A release without `--volume`
/// would have the bind tool release whatever volume the directory's record names.
#[test]
fn the_release_names_the_volume_of_the_readiness_line() {
    let state = "/var/lib/kestrike/owner-1";
    let serving = "start volume=vol-0a incarnation=2 serving_us=1150";
    let words = ["--release", "--state-dir", state, "--volume", "vol-0a"];
    assert_eq!(release_words(state, serving), Some(words.to_vec()));
    let unnamed = "start incarnation=2 serving_us=1150";
    assert_eq!(release_words(state, unnamed), None);
}

/// The release's witness is the bind tool's verdict `released` on a line of its own. The tool's other
/// verdicts at status 0, a function that left the host, a record of an earlier boot, a directory with no
/// record, an empty output and a line that only holds the word give no witness: a case that took status
/// 0 alone would print the release's line for each of them. An output that holds `released` beside
/// another verdict, ahead of it or behind it, gives none: a reading that took any line `released` would
/// print the release's line for a tool that also found nothing to release.
#[test]
fn the_release_s_witness_is_the_bind_tool_s_verdict_released() {
    assert!(released("released\n"));
    assert!(released("kestrike-bind: owner lock: kept\nreleased\n"));
    for out in [
        "nothing to release: the state directory /var/lib/kestrike/owner holds no mappings record\n",
        "skipped the controller 0000:00:1f.0, whose PCI function has left the host, and removed the record\n",
        "cleared the record of the earlier boot 7\n",
        "released by its owner\n",
        "released\nnothing to release: the state directory /var/lib/kestrike/owner holds no mappings record\n",
        "nothing to release: the state directory /var/lib/kestrike/owner holds no mappings record\nreleased\n",
        "",
    ] {
        assert!(!released(out), "{out:?}");
    }
}

/// The owner-side cases hold their state word to the configuration ([`one_directory`]). A configuration
/// of the loader's own fixture, over `/var/lib/kestrike/owner-1`, passes with that directory as the word
/// and is refused by the state word's name with another one; a path that holds no file is refused by
/// the configuration's word, with the loader's refusal. A check that compared nothing would pass the
/// configuration over the other directory.
#[test]
fn the_state_word_is_held_to_the_directory_the_configuration_names() {
    use crate::host::config::tests::{Scratch, VALID};

    let scratch = Scratch::new("exercise-config");
    let config = scratch.file("owner.conf", VALID.as_bytes(), 0o600);
    let own = std::path::Path::new("/var/lib/kestrike/owner-1");
    assert_eq!(one_directory(&config, own), Ok(()));
    let other = one_directory(&config, std::path::Path::new("/var/lib/kestrike/owner-2"));
    let refused = "KESTRIKE_OWNER_STATE=/var/lib/kestrike/owner-2 is not the state directory of \
                   KESTRIKE_OWNER_CONFIG, /var/lib/kestrike/owner-1";
    assert_eq!(other, Err(refused.to_owned()));
    let absent = one_directory(&scratch.path("absent.conf"), own);
    let absent = absent.expect_err("a path with no file does not load");
    assert!(absent.starts_with("KESTRIKE_OWNER_CONFIG="), "{absent}");
    assert!(absent.ends_with(" does not load: File(Open)"), "{absent}");
}

/// Lays a stand-in for a program of an owner-side case at `path`: a shell text that writes `name` and
/// the run's words as one line to the file `log` and then runs the body that `bodies` gives for the
/// run's first word. A word that `bodies` does not name ends at status 0 with nothing printed.
fn stand_in(
    path: &std::path::Path,
    (name, log): (&str, &std::path::Path),
    bodies: &[(&str, &str)],
) {
    let arms: String = (bodies.iter())
        .map(|(word, body)| format!("{word})\n{body};;\n"))
        .collect();
    let log = log.display();
    let text = format!(
        "#!/bin/sh\nprintf '%s %s\\n' '{name}' \"$*\" >> '{log}'\ncase \"$1\" in\n{arms}esac\n"
    );
    crate::bind::fixture::executable_beside(path, &text, || {});
}

/// The two owner-side cases run their words in one order and print their lines in one order. Each runs
/// in a process of its own with a serve time of no seconds, over stand-ins that this case lays for the
/// lab build, the default build and the bind program, each of which logs its runs. The first case runs
/// the default build's `start` with the bind program alone, the lab build's `start` with the bind
/// command, `stop`, and the release with the state directory and the volume of the readiness line. The
/// second runs no default build, and `kill` and then `supervised-restart` between its `start` and its
/// `stop`. Each prints its `observe:` lines and its readiness line in the order of those acts and ends
/// with the mappings file gone. A case that stopped ahead of its restart's reading, that released ahead
/// of its stop or that ran a word twice would leave another log.
#[test]
fn the_two_owner_side_cases_run_their_words_and_print_their_lines_in_one_order() {
    use crate::host::config::tests::{Scratch, VALID, edited};

    let scratch = Scratch::new("exercise-owner-side");
    let at = |name: &str| scratch.path(name).display().to_string();
    let (state, log) = (at("state"), scratch.path("log"));
    std::fs::create_dir(&state).unwrap();
    let config = edited(VALID, "state", Some(&state));
    let config = scratch.file("owner.conf", config.as_bytes(), 0o600);
    let config = config.display().to_string();
    let mappings = format!("{state}/{}", crate::bind::MAPPINGS_NAME);
    let (owner, default, bind) = (at("owner"), at("default"), at("bind"));
    let bound = "bind status=0 line=bound Mappings { boot: 7 }";
    let serving = "start volume=vol-0a incarnation=2 serving_us=1150";
    let note = "kill volume=vol-0a incarnation=2 pid=41 start_us=9 before_us=20 after_us=21";
    let restart = "supervised-restart volume=vol-0a killed=2 successor=3 signal_sent_us=20..21";
    let started = format!(": > '{mappings}'\necho '{bound}'\necho '{serving}'");
    let (killed, restarted) = (format!("echo '{note}'"), format!("echo '{restart}'"));
    let owned = [
        ("start", started.as_str()),
        ("kill", killed.as_str()),
        ("supervised-restart", restarted.as_str()),
    ];
    stand_in(std::path::Path::new(&owner), ("owner", &log), &owned);
    let refuses = [("start", "exit 2")];
    stand_in(std::path::Path::new(&default), ("default", &log), &refuses);
    let release = format!("rm '{mappings}'\necho released");
    let releases = [("--release", release.as_str())];
    stand_in(std::path::Path::new(&bind), ("bind", &log), &releases);
    let command = format!("{bind} --state-dir {state}");
    let words = [
        ("KESTRIKE_OWNER_BINARY", owner.as_str()),
        ("KESTRIKE_OWNER_DEFAULT_BINARY", default.as_str()),
        ("KESTRIKE_OWNER_CONFIG", config.as_str()),
        ("KESTRIKE_OWNER_BIND", command.as_str()),
        ("KESTRIKE_OWNER_STATE", state.as_str()),
        ("KESTRIKE_SERVE_SECONDS", "0"),
    ];
    let words = words.map(|(name, value)| (name, std::ffi::OsStr::new(value)));
    let start = format!("owner start --config {config} -- {command}\n");
    let stop = format!(
        "owner stop --config {config}\nbind --release --state-dir {state} --volume vol-0a\n"
    );
    let probe = format!("default start --config {config} -- {bind}\n");
    let kill =
        format!("owner kill --config {config}\nowner supervised-restart --config {config}\n");
    let observed = |line: &str| format!("observe: {line}");
    let readiness = format!("owner supervised and serving: {serving}");
    let release = observed("release status 0 with the verdict released and no mappings file");
    let serves = (
        "net::host_pair_tests::exercise::the_supervised_owner_serves_its_time_and_releases_its_volume",
        format!("{probe}{start}{stop}"),
        vec![
            observed("default-build status 2 and nothing on standard output"),
            observed(bound),
            readiness.clone(),
            release.clone(),
        ],
    );
    let kills = (
        "net::host_pair_tests::exercise::the_supervised_owner_restarts_behind_a_kill_and_releases_its_volume",
        format!("{start}{kill}{stop}"),
        vec![
            observed(bound),
            readiness,
            observed(note),
            observed(restart),
            release,
        ],
    );
    for (case, ran, printed) in [serves, kills] {
        let _ = std::fs::remove_file(&log);
        let child = exact_child::ExactChild::spawn_under("/usr/bin/env", &[], case, &words);
        let child = child.expect("the child starts");
        let (outcome, said) = child.finish_observed(Instant::now() + Duration::from_secs(60));
        assert!(
            matches!(outcome, exact_child::Outcome::Completed { .. }),
            "{case}: {outcome:?}"
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap(), ran, "{case}");
        let lines = |line: &&String| {
            line.starts_with("observe: ") || line.starts_with("owner supervised and serving")
        };
        let said: Vec<&String> = said.iter().filter(lines).collect();
        assert_eq!(said, printed.iter().collect::<Vec<_>>(), "{case}");
        assert!(
            !std::path::Path::new(&mappings).exists(),
            "{case}: the mappings file stands"
        );
    }
}

/// The minute of the plain cases of the third owner-side case, and the boot whose clock it is of.
const PLAIN_MINUTE: (u64, u64) = (5_000_000, 5_400_000);
const PLAIN_BOOT: &str = "5d7c2f4e-0a1b-4c3d-8e9f-a0b1c2d3e4f5";
/// The child that the stand-in of a good run serves, as `status` shows it and as `kill` notes it.
const PLAIN_SHOWN: &str = "start volume=vol-0a incarnation=2 at_us=900 pid=41 phase=Serving";
const PLAIN_NOTE: &str =
    "kill volume=vol-0a incarnation=2 pid=41 start_us=900 before_us=5000100 after_us=5000200";
const PLAIN_RESTART: &str =
    "supervised-restart volume=vol-0a killed=2 successor=3 signal_sent_us=5000100..5000200";
const PLAIN_READY: &str =
    "ready volume=vol-0a incarnation=2 reader_pid=77 reader_start_us=40 first_answer_us=90";

/// The ground of one plain case of the third owner-side case: a scratch directory that holds a
/// configuration over its own state directory, and a stand-in for the owner program and one for the
/// bind program, which write each of their runs to one log.
struct Ground {
    scratch: crate::host::config::tests::Scratch,
    config: String,
}

impl Ground {
    fn new(prefix: &str) -> Self {
        use crate::host::config::tests::{Scratch, VALID, edited};

        let scratch = Scratch::new(prefix);
        let state = scratch.path("state");
        std::fs::create_dir(&state).unwrap();
        let config = edited(VALID, "state", Some(&state.display().to_string()));
        let config = scratch.file("owner.conf", config.as_bytes(), 0o600);
        let config = config.display().to_string();
        Self { scratch, config }
    }

    fn at(&self, name: &str) -> String {
        self.scratch.path(name).display().to_string()
    }

    /// Lays the two stand-ins. The owner program's answers each word as in a good run: `start` lays
    /// the mappings file and the ready file and prints the bind's witness and the readiness line,
    /// `status` shows the child that serves, `kill` prints its note, `supervised-restart` its line and
    /// `stop` the unit's stop. A word that `other` names runs that body in the place of the good run's.
    fn lay(&self, other: &[(&str, &str)]) {
        let (mappings, ready) = (self.at("state/mappings"), self.at("ready"));
        assert_eq!(crate::bind::MAPPINGS_NAME, "mappings");
        let started = format!(
            ": > '{mappings}'\necho '{PLAIN_READY}' > '{ready}'\necho 'bind status=0 line=bound'\n\
             echo 'start volume=vol-0a incarnation=2 serving_us=1150'"
        );
        let shown = format!("echo '{PLAIN_SHOWN}'\necho 'no end'");
        let (noted, restarted) = (
            format!("echo '{PLAIN_NOTE}'"),
            format!("echo '{PLAIN_RESTART}'"),
        );
        let good = [
            ("start", started.as_str()),
            ("status", shown.as_str()),
            ("kill", noted.as_str()),
            ("supervised-restart", restarted.as_str()),
            (
                "stop",
                "echo 'stop unit=kestrike-owner@owner.service state=inactive'",
            ),
        ];
        let bodies = good.map(|(word, body)| {
            let named = other.iter().find(|(named, _)| *named == word);
            (word, named.map_or(body, |(_, body)| *body))
        });
        let log = self.scratch.path("log");
        stand_in(&self.scratch.path("owner"), ("owner", &log), &bodies);
        stand_in(&self.scratch.path("bind"), ("bind", &log), &[]);
    }

    /// The words of a good run that ends as `end` names, with the restart's bound of two seconds and a
    /// serve time of none; a word that `other` names holds that value, or is unset for `None`.
    fn words(&self, end: &str, other: &[(&str, Option<&str>)]) -> Vec<(&'static str, String)> {
        let (first, last) = PLAIN_MINUTE;
        let good = [
            ("KESTRIKE_OWNER_BINARY", self.at("owner")),
            ("KESTRIKE_OWNER_CONFIG", self.config.clone()),
            ("KESTRIKE_OWNER_BIND", format!("{} a-word", self.at("bind"))),
            ("KESTRIKE_OWNER_STATE", self.at("state")),
            (MINUTE, format!("{first}..{last}")),
            (BOOT, PLAIN_BOOT.to_owned()),
            (HOLD, self.at("hold")),
            (READY, self.at("ready")),
            (END, end.to_owned()),
            (RESTART, "2".to_owned()),
            ("KESTRIKE_SERVE_SECONDS", "0".to_owned()),
        ];
        let stated = |(name, value): (&'static str, String)| match other
            .iter()
            .find(|(named, _)| *named == name)
        {
            Some((_, other)) => other.map(|other| (name, other.to_owned())),
            None => Some((name, value)),
        };
        good.into_iter().filter_map(stated).collect()
    }

    /// The runs that the stand-ins logged, each as the program's name and the run's first word.
    fn runs(&self) -> Vec<String> {
        let log = std::fs::read_to_string(self.scratch.path("log")).unwrap_or_default();
        let opened = |line: &str| line.split(' ').take(2).collect::<Vec<_>>().join(" ");
        log.lines().map(opened).collect()
    }
}

/// One run of the third owner-side case over `words`, under the boot `boot`, the boot clock `now`
/// and the wait `pause`.
fn minute_run(
    words: &[(&'static str, String)],
    boot: &dyn Fn() -> Option<String>,
    now: &dyn Fn() -> Option<u64>,
    pause: &dyn Fn(Duration),
) -> Result<&'static str, String> {
    let word = |name: &str| {
        let held = words.iter().find(|(named, _)| *named == name);
        held.map(|(_, value)| value.clone())
    };
    let reads = Reads {
        word: &word,
        boot,
        now,
        pause,
    };
    killed_in_its_minute(&reads)
}

/// A run as [`minute_run`] makes it under the minute's boot and a boot clock that reads one second
/// ahead of the minute at the readiness line and that each pause moves on by its length: the run's
/// result and its pauses.
fn plain_run(words: &[(&'static str, String)]) -> (Result<&'static str, String>, Vec<Duration>) {
    let at_us = std::cell::Cell::new(PLAIN_MINUTE.0 - 1_000_000);
    let pauses = std::cell::RefCell::new(Vec::new());
    let pause = |length: Duration| {
        pauses.borrow_mut().push(length);
        at_us.set(at_us.get() + u64::try_from(length.as_micros()).unwrap());
    };
    let boot = || Some(PLAIN_BOOT.to_owned());
    let result = minute_run(words, &boot, &|| Some(at_us.get()), &pause);
    (result, pauses.into_inner())
}

/// The runs of a good run of the third owner-side case to its `kill`, and those behind it.
const TO_THE_KILL: [&str; 3] = ["owner start", "owner status", "owner kill"];

/// A good run of the third owner-side case under the end `stop`: over a stand-in whose child serves,
/// with the ready file of that child, no hold, the minute's boot and a clock that comes to the minute
/// from ahead of it, the case runs `start` with the bind command, `status`, `kill` once,
/// `supervised-restart` and `stop`, each with the configuration, waits the rest of its serve time
/// ahead of the `stop`, and returns the last line of that end. It runs no bind program and removes
/// no mappings file: a case that released, as the two other owner-side cases do, would leave a run of
/// the bind program in the log and no mappings file.
#[test]
fn the_third_case_kills_once_inside_its_minute_and_stops_and_releases_nothing() {
    let ground = Ground::new("exercise-minute-stop");
    ground.lay(&[]);
    let words = ground.words("stop", &[("KESTRIKE_SERVE_SECONDS", Some("7"))]);
    let (result, pauses) = plain_run(&words);
    assert_eq!(result, Ok(STOPPED));
    let (config, bind) = (&ground.config, ground.at("bind"));
    let ran = format!(
        "owner start --config {config} -- {bind} a-word\nowner status --config {config}\n\
         owner kill --config {config}\nowner supervised-restart --config {config}\n\
         owner stop --config {config}\n"
    );
    let log = std::fs::read_to_string(ground.scratch.path("log")).unwrap();
    assert_eq!(log, ran);
    assert!(std::path::Path::new(&ground.at("state/mappings")).exists());
    // The wait for the minute is cut into slices, and the one pause behind it is the serve time's rest.
    let (rest, to_the_minute) = pauses.split_last().expect("the pause ahead of the stop");
    assert!(
        Duration::from_secs(6) < *rest && *rest <= Duration::from_secs(7),
        "{rest:?}"
    );
    assert_eq!(
        to_the_minute.iter().sum::<Duration>(),
        Duration::from_secs(1)
    );
    assert!(STOPPED.starts_with("observe: the volume stays bound: "));
}

/// Under the end `serve` the third owner-side case ends behind the restart's line: it runs no `stop`
/// and no bind program, waits for nothing behind its minute, though its serve time is the 600
/// seconds of an unset word, and its last line says that no stop was made. A case that ran the end of
/// `stop` under both words would log a `stop`, ask for a pause of the serve time and return the line
/// of a stopped unit, which a reader would take for a proven stop.
#[test]
fn under_serve_the_third_case_ends_behind_the_restart_s_line_and_stops_nothing() {
    let ground = Ground::new("exercise-minute-serve");
    ground.lay(&[]);
    let words = ground.words("serve", &[("KESTRIKE_SERVE_SECONDS", None)]);
    let (result, pauses) = plain_run(&words);
    assert_eq!(result, Ok(SERVES_ON));
    let ran = [&TO_THE_KILL[..], &["owner supervised-restart"]].concat();
    assert_eq!(ground.runs(), ran);
    assert_eq!(pauses.iter().sum::<Duration>(), Duration::from_secs(1));
    assert!(SERVES_ON.starts_with("observe: the volume stays bound: "));
    assert!(SERVES_ON.contains("no stop was made"));
    assert!(std::path::Path::new(&ground.at("state/mappings")).exists());
}

/// Each word of the third owner-side case is required and is refused by its name, ahead of every act
/// on the host: no program of the ground is run. The minute is refused where it is unset, one number,
/// no numbers, two equal readings, a first reading above the second, a minute longer than sixty
/// seconds, and a value that is no text; the boot's ID where it is unset, empty, two words or no
/// text; each path where it is unset, not absolute or no text; the end where it is unset or another
/// word than `stop` and `serve`; the restart's bound and the serve time where set to no whole number.
/// A minute of exactly sixty seconds is taken. A reader that took any two numbers for a minute would
/// start the owner under a minute of an hour.
#[test]
fn each_word_of_the_third_case_is_refused_by_its_name_with_nothing_run() {
    let ground = Ground::new("exercise-minute-words");
    ground.lay(&[]);
    let refused = [
        (MINUTE, None, "KESTRIKE_OWNER_KILL_MINUTE_US is not set"),
        (
            MINUTE,
            Some("5000000"),
            "KESTRIKE_OWNER_KILL_MINUTE_US=5000000 is no minute",
        ),
        (
            MINUTE,
            Some("a..b"),
            "KESTRIKE_OWNER_KILL_MINUTE_US=a..b is no minute",
        ),
        (
            MINUTE,
            Some("5..5"),
            "KESTRIKE_OWNER_KILL_MINUTE_US=5..5 is no minute",
        ),
        (
            MINUTE,
            Some("9..5"),
            "KESTRIKE_OWNER_KILL_MINUTE_US=9..5 is no minute",
        ),
        (
            MINUTE,
            Some("0..60000001"),
            "KESTRIKE_OWNER_KILL_MINUTE_US=0..60000001 is no minute",
        ),
        (
            MINUTE,
            Some("5..\u{fffd}"),
            "KESTRIKE_OWNER_KILL_MINUTE_US=5..\u{fffd} is no minute",
        ),
        (BOOT, None, "KESTRIKE_OWNER_KILL_BOOT is not set"),
        (
            BOOT,
            Some(""),
            "KESTRIKE_OWNER_KILL_BOOT= is no ID of a boot",
        ),
        (
            BOOT,
            Some("a b"),
            "KESTRIKE_OWNER_KILL_BOOT=a b is no ID of a boot",
        ),
        (
            BOOT,
            Some("\u{fffd}"),
            "KESTRIKE_OWNER_KILL_BOOT=\u{fffd} is no text",
        ),
        (HOLD, None, "KESTRIKE_OWNER_KILL_HOLD is not set"),
        (
            HOLD,
            Some("hold"),
            "KESTRIKE_OWNER_KILL_HOLD=hold is no absolute path",
        ),
        (
            HOLD,
            Some("/\u{fffd}"),
            "KESTRIKE_OWNER_KILL_HOLD=/\u{fffd} is no text",
        ),
        (READY, None, "KESTRIKE_OWNER_KILL_READY is not set"),
        (
            READY,
            Some("./ready"),
            "KESTRIKE_OWNER_KILL_READY=./ready is no absolute path",
        ),
        (
            READY,
            Some("/\u{fffd}"),
            "KESTRIKE_OWNER_KILL_READY=/\u{fffd} is no text",
        ),
        (END, None, "KESTRIKE_OWNER_KILL_END is not set"),
        (
            END,
            Some("halt"),
            "KESTRIKE_OWNER_KILL_END=halt is neither `stop` nor `serve`",
        ),
        (
            END,
            Some(""),
            "KESTRIKE_OWNER_KILL_END= is neither `stop` nor `serve`",
        ),
        (
            RESTART,
            Some("soon"),
            "KESTRIKE_OWNER_RESTART_SECONDS=soon is no whole number",
        ),
        (
            "KESTRIKE_SERVE_SECONDS",
            Some("\u{fffd}"),
            "KESTRIKE_SERVE_SECONDS=\u{fffd} is no whole number",
        ),
    ];
    for (name, value, opens) in refused {
        let (result, _) = plain_run(&ground.words("stop", &[(name, value)]));
        let line = result.expect_err(opens);
        assert!(line.starts_with(opens), "{line}");
        assert_eq!(ground.runs(), [""; 0], "{opens}");
    }
    let word = |name: &str| (name == MINUTE).then(|| "0..60000000".to_owned());
    let unset = Minute::of(&word).expect_err("the boot's word is not set");
    assert_eq!(unset, "KESTRIKE_OWNER_KILL_BOOT is not set");
}

/// The minute is a stretch of one boot's clock, and the third owner-side case sends only in the boot
/// that its word names. A running boot of another ID and one whose ID does not read refuse the case
/// ahead of its `start`, with no program run. A boot that reads as the word's ahead of the `start`
/// and as another at the last look ends the case with no `status` and no `kill` run. A case that
/// took the minute and asked no boot would send in the minute that the same two numbers name in the
/// host's next boot.
#[test]
fn a_boot_that_is_not_the_minute_s_sends_nothing() {
    let ground = Ground::new("exercise-minute-boot");
    ground.lay(&[]);
    let words = ground.words("stop", &[]);
    let clock = || Some(PLAIN_MINUTE.0);
    let other = || Some("0c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f".to_owned());
    let line = minute_run(&words, &other, &clock, &|_| {}).expect_err("another boot");
    assert!(
        line.starts_with("the boot: KESTRIKE_OWNER_KILL_BOOT="),
        "{line}"
    );
    let line = minute_run(&words, &|| None, &clock, &|_| {}).expect_err("no boot");
    assert_eq!(line, "the boot: the ID of the running boot does not read");
    assert_eq!(ground.runs(), [""; 0]);
    // The host started again between the readiness line and the last look.
    let looks = std::cell::Cell::new(0);
    let at_us = std::cell::Cell::new(PLAIN_MINUTE.0 - 1);
    let boot = || {
        looks.set(looks.get() + 1);
        if looks.get() == 1 {
            Some(PLAIN_BOOT.to_owned())
        } else {
            other()
        }
    };
    let pause = |_| at_us.set(PLAIN_MINUTE.0);
    let line = minute_run(&words, &boot, &|| Some(at_us.get()), &pause).expect_err("a later boot");
    assert!(
        line.starts_with("the boot: KESTRIKE_OWNER_KILL_BOOT="),
        "{line}"
    );
    assert_eq!(ground.runs(), ["owner start"]);
}

/// A ready file that stands ahead of the `start` is of an earlier run, and the third owner-side case
/// refuses it by its word's name with no program run. A case that did not look ahead of its `start`
/// would take that file, which names the volume and the incarnation of a readiness line, for the
/// readiness of this run's client side.
#[test]
fn a_ready_file_that_stands_ahead_of_the_start_refuses_the_third_case() {
    let ground = Ground::new("exercise-minute-early");
    ground.lay(&[]);
    std::fs::write(ground.at("ready"), format!("{PLAIN_READY}\n")).unwrap();
    let (result, _) = plain_run(&ground.words("stop", &[]));
    let line = result.expect_err("a ready file stands");
    assert!(line.starts_with("KESTRIKE_OWNER_KILL_READY="), "{line}");
    assert!(line.contains(" stands ahead of `start`"), "{line}");
    assert_eq!(ground.runs(), [""; 0]);
}

/// A second run of the third owner-side case on the host of a first one sends nothing, under either
/// end of the first. Behind a first run that ended, its ready file stands, and the second run is
/// refused by that word's name with no program run. Where an order took that file away, the mappings
/// file stands, since the case releases nothing, and the second run ends at the assertion ahead of
/// its `start`. The log holds the runs of the first run alone, its one `kill` among them.
#[test]
fn a_second_run_of_the_third_case_ends_ahead_of_its_start() {
    for end in ["stop", "serve"] {
        let ground = Ground::new("exercise-minute-twice");
        ground.lay(&[]);
        let words = ground.words(end, &[]);
        assert!(plain_run(&words).0.is_ok());
        let first = ground.runs();
        assert_eq!(first[..3], TO_THE_KILL);
        let line = plain_run(&words)
            .0
            .expect_err("the first run's ready file stands");
        assert!(line.starts_with("KESTRIKE_OWNER_KILL_READY="), "{line}");
        std::fs::remove_file(ground.at("ready")).unwrap();
        let again = std::panic::AssertUnwindSafe(|| plain_run(&words).0);
        let unwound = std::panic::catch_unwind(again).expect_err("the mappings file stands");
        let said = unwound.downcast_ref::<&str>().copied().unwrap_or_default();
        assert_eq!(said, "a mappings file stands ahead of `start`");
        assert_eq!(ground.runs(), first, "{end}");
    }
}

/// A case that comes to its minute late sends nothing: where the boot clock reads the minute's first
/// instant or a later one at the readiness line, the case ends behind its `start` with no `status` and
/// no `kill` run, and its line names the minute. A case that only waited for the first instant would
/// send at once, at an instant that its order did not write.
#[test]
fn a_third_case_that_comes_late_to_its_minute_sends_nothing() {
    let ground = Ground::new("exercise-minute-late");
    ground.lay(&[]);
    let words = ground.words("stop", &[]);
    let boot = || Some(PLAIN_BOOT.to_owned());
    for at_us in [PLAIN_MINUTE.0, PLAIN_MINUTE.0 + 1, PLAIN_MINUTE.1 + 1] {
        let line = minute_run(&words, &boot, &|| Some(at_us), &|_| {}).expect_err("late");
        let passed = format!(
            "the minute: the boot clock reads {at_us} at the readiness line, and the first instant"
        );
        assert!(line.starts_with(&passed), "{line}");
        std::fs::remove_file(ground.at("ready")).unwrap();
        std::fs::remove_file(ground.at("state/mappings")).unwrap();
    }
    assert_eq!(ground.runs(), ["owner start"; 3]);
}

/// The boot clock counts a suspend, so it can jump over the minute while the case waits for it. A
/// clock that reads behind the minute's last instant at the end of the wait, and one that gives no
/// reading at the readiness line or inside the wait, end the case with no `status` and no `kill`
/// run. A case that took a missing reading for an instant inside the minute would send under a clock
/// that it cannot read.
#[test]
fn a_clock_that_leaves_the_minute_inside_the_wait_sends_nothing() {
    let ground = Ground::new("exercise-minute-jump");
    ground.lay(&[]);
    let words = ground.words("stop", &[]);
    let boot = || Some(PLAIN_BOOT.to_owned());
    let (ahead, behind) = (Some(PLAIN_MINUTE.0 - 1), Some(PLAIN_MINUTE.1 + 1));
    let unread = "the minute: the boot clock gave no reading";
    let outside = "the minute: the boot clock reads 5400001, outside the minute 5000000..5400000";
    for (first, waited, said) in [
        (ahead, behind, outside),
        (None, None, unread),
        (ahead, None, unread),
    ] {
        let at_us = std::cell::Cell::new(first);
        let pause = |_| at_us.set(waited);
        let line = minute_run(&words, &boot, &|| at_us.get(), &pause).expect_err(said);
        assert_eq!(line, said);
        std::fs::remove_file(ground.at("ready")).unwrap();
        std::fs::remove_file(ground.at("state/mappings")).unwrap();
    }
    assert_eq!(ground.runs(), ["owner start"; 3]);
}

/// The last look ends inside the minute or the case sends nothing. The stand-in's `status` lays a
/// mark, and the clock reads behind the minute's last instant from that mark on, as under a suspend
/// inside the look or a look that runs long: the case ends behind its `status` with no `kill` run. A
/// case that read the clock ahead of its look and not behind it would send behind the minute.
#[test]
fn a_look_that_ends_behind_the_minute_sends_nothing() {
    let ground = Ground::new("exercise-minute-long-look");
    let mark = ground.at("looked");
    let shown = format!(": > '{mark}'\necho '{PLAIN_SHOWN}'\necho 'no end'");
    ground.lay(&[("status", &shown)]);
    let words = ground.words("stop", &[]);
    let at_us = std::cell::Cell::new(PLAIN_MINUTE.0 - 1);
    let now = || match std::path::Path::new(&mark).exists() {
        true => Some(PLAIN_MINUTE.1 + 1),
        false => Some(at_us.get()),
    };
    let boot = || Some(PLAIN_BOOT.to_owned());
    let pause = |_| at_us.set(PLAIN_MINUTE.0);
    let line = minute_run(&words, &boot, &now, &pause).expect_err("the look ends late");
    let outside = "the minute: the boot clock reads 5400001, outside the minute 5000000..5400000";
    assert_eq!(line, outside);
    assert_eq!(ground.runs(), ["owner start", "owner status"]);
}

/// The child of the last look is the serving child of the case's own start, or the case sends
/// nothing: it runs `status` once and no `kill`, and its line opens with `the child: `. That holds
/// for a `status` that ends at another status than 0, for a record with no start, for a newest child
/// of another incarnation or of another volume than the readiness line's, for that child in another
/// phase, for its end in the record, and for a second line of no form. The end of another child in
/// the record hinders nothing. A case that took the readiness line for its look would send behind the
/// end of the child that it had seen serve.
#[test]
fn a_look_that_does_not_read_the_serving_child_of_the_start_sends_nothing() {
    let later = PLAIN_SHOWN.replace("incarnation=2", "incarnation=3");
    let elsewhere = PLAIN_SHOWN.replace("volume=vol-0a", "volume=vol-0b");
    let parked = PLAIN_SHOWN.replace("phase=Serving", "phase=KeepsCustody");
    let unphased = PLAIN_SHOWN.replace("phase=Serving", "phase=none");
    let ended = "end volume=vol-0a incarnation=2 at_us=950 status=9 label=Ended withdrawal=none";
    let of_another = ended.replace("incarnation=2", "incarnation=1");
    let shows = |first: &str, second: &str| format!("echo '{first}'\necho '{second}'");
    let unserved = [
        "exit 1".to_owned(),
        "echo 'no start'\necho 'no end'".to_owned(),
        shows(&later, "no end"),
        shows(&elsewhere, "no end"),
        shows(&parked, "no end"),
        shows(&unphased, "no end"),
        shows(PLAIN_SHOWN, ended),
        shows(
            PLAIN_SHOWN,
            "line volume=vol-0a incarnation=2 at_us=950 text=late",
        ),
        format!("echo '{PLAIN_SHOWN}'"),
    ];
    for shown in unserved {
        let ground = Ground::new("exercise-minute-child");
        ground.lay(&[("status", &shown)]);
        let (result, _) = plain_run(&ground.words("stop", &[]));
        let line = result.expect_err(&shown);
        assert!(line.starts_with("the child: "), "{shown}: {line}");
        assert_eq!(ground.runs(), ["owner start", "owner status"], "{shown}");
    }
    let ground = Ground::new("exercise-minute-child");
    ground.lay(&[("status", &shows(PLAIN_SHOWN, &of_another))]);
    assert_eq!(plain_run(&ground.words("serve", &[])).0, Ok(SERVES_ON));
}

/// The ready file names the child of the look in its one line, or the case sends nothing: it runs
/// no `kill`, and its line opens with `the client side is not ready: `. That holds for no file, for a
/// directory at the path, for a file longer than its bound, for a line without its line feed, for two
/// lines, for a missing word, for two words in the other order, for another volume, for another
/// incarnation, for a reader with the process ID 0 and for a first answer ahead of the reader's
/// start. A case that took any file that stands would send for a client side that answered an
/// earlier child.
#[test]
fn a_ready_file_of_another_form_or_another_child_sends_nothing() {
    let long = format!("{PLAIN_READY}{}", " ".repeat(512));
    let unready = [
        ":".to_owned(),
        "mkdir \"$READY\"".to_owned(),
        format!("echo '{long}' > \"$READY\""),
        format!("printf '%s' '{PLAIN_READY}' > \"$READY\""),
        format!("printf '%s\\n%s\\n' '{PLAIN_READY}' '{PLAIN_READY}' > \"$READY\""),
        format!(
            "echo '{}' > \"$READY\"",
            PLAIN_READY.replace(" reader_pid=77", "")
        ),
        format!(
            "echo '{}' > \"$READY\"",
            PLAIN_READY.replace("volume=vol-0a incarnation=2", "incarnation=2 volume=vol-0a")
        ),
        format!(
            "echo '{}' > \"$READY\"",
            PLAIN_READY.replace("vol-0a", "vol-0b")
        ),
        format!(
            "echo '{}' > \"$READY\"",
            PLAIN_READY.replace("incarnation=2", "incarnation=1")
        ),
        format!(
            "echo '{}' > \"$READY\"",
            PLAIN_READY.replace("reader_pid=77", "reader_pid=0")
        ),
        format!(
            "echo '{}' > \"$READY\"",
            PLAIN_READY.replace("first_answer_us=90", "first_answer_us=39")
        ),
    ];
    for written in unready {
        let ground = Ground::new("exercise-minute-ready");
        let (mappings, ready) = (ground.at("state/mappings"), ground.at("ready"));
        let started = format!(
            ": > '{mappings}'\nREADY='{ready}'\n{written}\necho 'bind status=0 line=bound'\n\
             echo 'start volume=vol-0a incarnation=2 serving_us=1150'"
        );
        ground.lay(&[("start", &started)]);
        let (result, _) = plain_run(&ground.words("stop", &[]));
        let line = result.expect_err(&written);
        assert!(
            line.starts_with("the client side is not ready: "),
            "{written}: {line}"
        );
        assert_eq!(ground.runs(), ["owner start", "owner status"], "{written}");
    }
}

/// A hold stops the signal. Whatever stands at the hold's path at the last look is a hold: a file, a
/// directory and a link to nothing. So is a path that does not read for another reason than that
/// nothing stands there: one that names a file as a directory, and one whose name is longer than a
/// name may be. Under each the case runs `status` and no `kill`, and its line opens with
/// `a hold stands: `. A case that looked at no hold would send under each, and one that took every
/// error of the read for no hold would send under the last two.
#[test]
fn a_hold_and_a_hold_s_path_that_does_not_read_send_nothing() {
    let long = "n".repeat(300);
    let holds = [
        "a-file",
        "a-directory",
        "a-link",
        "a-file-as-a-directory/hold",
        long.as_str(),
    ];
    for name in holds {
        let ground = Ground::new("exercise-minute-hold");
        ground.lay(&[]);
        let named = ground.at(name);
        let hold = std::path::Path::new(&named);
        match name {
            "a-file" => std::fs::write(hold, "").unwrap(),
            "a-directory" => std::fs::create_dir(hold).unwrap(),
            "a-link" => std::os::unix::fs::symlink("nothing-here", hold).unwrap(),
            "a-file-as-a-directory/hold" => std::fs::write(hold.parent().unwrap(), "").unwrap(),
            _ => {}
        }
        let (result, _) = plain_run(&ground.words("stop", &[(HOLD, Some(&named))]));
        let line = result.expect_err("a hold");
        assert_eq!(line, format!("a hold stands: {named}"));
        assert_eq!(ground.runs(), ["owner start", "owner status"], "{name}");
    }
}

/// The hold is the last of the look. The stand-in's `status` lays the hold, as a holder does who
/// comes while the case looks at the child: the case reads it behind that look and runs no `kill`. A
/// case that looked at the hold ahead of the child and no more behind it would send under that
/// hold.
#[test]
fn a_hold_that_comes_inside_the_look_sends_nothing() {
    let ground = Ground::new("exercise-minute-hold-comes");
    let hold = ground.at("hold");
    let shown = format!(": > '{hold}'\necho '{PLAIN_SHOWN}'\necho 'no end'");
    ground.lay(&[("status", &shown)]);
    let (result, _) = plain_run(&ground.words("stop", &[]));
    assert_eq!(result, Err(format!("a hold stands: {hold}")));
    assert_eq!(ground.runs(), ["owner start", "owner status"]);
}

/// Each failure behind the one run of `kill` ends the third owner-side case at that run, under either
/// end: the stand-in's `kill` runs the body `killed`, the case's line opens with `opens`, and the
/// log holds one `kill` and no run behind it, no `stop` among them.
fn ends_at_its_one_kill(killed: &str, opens: &str) {
    for end in ["stop", "serve"] {
        let ground = Ground::new("exercise-minute-sent");
        ground.lay(&[("kill", killed)]);
        let words = ground.words(end, &[]);
        let line = plain_run(&words).0.expect_err(killed);
        assert!(line.starts_with(opens), "{end}: {killed}: {line}");
        assert_eq!(ground.runs(), TO_THE_KILL, "{end}: {killed}");
    }
}

/// `kill` is run once, whatever it gives. At status 1 the word sent no signal, and the case's line
/// says so; at status 5, at an end by a signal and at every other status its signal is taken as sent;
/// at status 0 with no line of a note, with two, or with a line of another form, no note stands. Under
/// each the case ends with that one run and with no `stop`. A case that ran the word again behind a
/// status 1 would signal whichever child the record then names as its newest.
#[test]
fn a_kill_that_gives_no_note_of_its_signal_is_run_no_second_time() {
    let short = PLAIN_NOTE.replace(" after_us=5000200", "");
    let twice = format!("echo '{PLAIN_NOTE}'\necho '{PLAIN_NOTE}'");
    let unsent =
        "`kill` ended at status 1, at which it sent no signal; the word is run no second time";
    ends_at_its_one_kill("exit 1", unsent);
    ends_at_its_one_kill(
        "exit 5",
        "`kill` ended at Some(5), and its signal is taken as sent",
    );
    ends_at_its_one_kill(
        "kill -9 $$",
        "`kill` ended at None, and its signal is taken as sent",
    );
    ends_at_its_one_kill(
        ":",
        "no note stands: `kill` ended at status 0 without its one line",
    );
    ends_at_its_one_kill(
        &twice,
        "no note stands: `kill` ended at status 0 without its one line",
    );
    ends_at_its_one_kill(
        &format!("echo '{short}'"),
        "no note stands: the line of `kill` is no note",
    );
}

/// The note is held to the child of the look by its volume, its incarnation, its process ID and the
/// time of its `start` line. A note of the next incarnation, as `kill` gives it where the child of
/// the look ended between that look and the word's own read of the record, a note of another volume,
/// and a note of the readiness line's volume and incarnation with another process ID or another
/// start each end the case as no pass, with the line that another child was signalled. A case that
/// held the note to the readiness line alone would pass the last two.
#[test]
fn a_note_of_another_child_than_the_look_s_is_no_pass() {
    let signalled = "another child was signalled than the look read, ";
    for (of, other) in [
        ("incarnation=2", "incarnation=3"),
        ("volume=vol-0a", "volume=vol-0b"),
        ("pid=41", "pid=42"),
        ("start_us=900", "start_us=901"),
    ] {
        ends_at_its_one_kill(
            &format!("echo '{}'", PLAIN_NOTE.replace(of, other)),
            signalled,
        );
    }
}

/// Both readings of the note lie inside the minute, or the run is no pass: a first reading of 0, which
/// the product prints where its clock refused the reading, a first reading ahead of the minute, a
/// second behind it, and a reading that is no number each end the case behind its one `kill`. A case
/// that held the second reading alone would pass a signal whose first reading is the product's
/// substitute.
#[test]
fn a_signal_whose_readings_lie_outside_the_minute_is_no_pass() {
    let outside = "the signal's readings lie outside the minute 5000000..5400000";
    for (of, other) in [
        ("before_us=5000100", "before_us=0"),
        ("before_us=5000100", "before_us=4999999"),
        ("after_us=5000200", "after_us=5400001"),
        ("after_us=5000200", "after_us=soon"),
    ] {
        ends_at_its_one_kill(
            &format!("echo '{}'", PLAIN_NOTE.replace(of, other)),
            outside,
        );
    }
}

/// The hold is read once more behind the return of `kill`. The stand-in's `kill` lays the hold, as a
/// holder does who comes between the case's last look and its send: the signal went out, and the case
/// ends as no pass with the line that a hold stands behind the send. A case with no second look would
/// pass a run whose holder had stopped the signal.
#[test]
fn a_hold_that_stands_behind_the_send_is_no_pass() {
    for end in ["stop", "serve"] {
        let ground = Ground::new("exercise-minute-hold-late");
        let killed = format!(": > '{}'\necho '{PLAIN_NOTE}'", ground.at("hold"));
        ground.lay(&[("kill", &killed)]);
        let line = plain_run(&ground.words(end, &[]))
            .0
            .expect_err("a hold behind the send");
        assert!(
            line.starts_with("a hold stands behind the send"),
            "{end}: {line}"
        );
        assert_eq!(ground.runs(), TO_THE_KILL, "{end}");
    }
}

/// The restart's wait has an end. A `supervised-restart` that has not ended inside the bound of its
/// word, as the product's wait over a successor that ended for good, is ended by the case, which
/// ends as no pass with the line of the bound; one that ends at another status than 0, and one
/// whose line names another killed child than the readiness line's, end it as no pass as well. Under
/// each the log holds the one `kill`, the one `supervised-restart` and no `stop`, under either end.
/// The stand-in of the first answers the restart's good line behind the bound: a case that gave the
/// word no bound would take that line and pass.
#[test]
fn a_restart_that_outlasts_its_bound_or_names_another_child_is_no_pass() {
    let late = format!("sleep 4\necho '{PLAIN_RESTART}'");
    let other = format!("echo '{}'", PLAIN_RESTART.replace("killed=2", "killed=3"));
    let unrestarted = [
        (
            late.as_str(),
            "`supervised-restart` did not end inside the 2 s of KESTRIKE_OWNER_RESTART_SECONDS",
        ),
        ("exit 1", "`supervised-restart` ended at Some(1)"),
        (
            other.as_str(),
            "the restart's line does not name the child of the readiness line",
        ),
    ];
    for (restarted, opens) in unrestarted {
        for end in ["stop", "serve"] {
            let ground = Ground::new("exercise-minute-restart");
            ground.lay(&[("supervised-restart", restarted)]);
            let began = Instant::now();
            let line = plain_run(&ground.words(end, &[])).0.expect_err(opens);
            assert!(line.starts_with(opens), "{end}: {line}");
            assert!(began.elapsed() < Duration::from_secs(4), "{end}: {opens}");
            let ran = [&TO_THE_KILL[..], &["owner supervised-restart"]].concat();
            assert_eq!(ground.runs(), ran, "{end}: {opens}");
        }
    }
}

/// Under the end `stop` the case holds `stop` to status 0 and to the line by which the product shows
/// the unit stopped, `stop unit=kestrike-owner@<i>.service state=inactive` for the configuration
/// `<i>.conf`. A `stop` that ends at another status, one that ends at 0 and prints nothing, and one
/// that shows another unit stopped each end the case as no pass. A case that took the status alone
/// would print the line of a stopped unit for a word that showed no stop.
#[test]
fn a_stop_without_its_line_is_no_pass() {
    let shown = "echo 'stop unit=kestrike-owner@other.service state=inactive'";
    for stopped in ["exit 4", ":", shown] {
        let ground = Ground::new("exercise-minute-unstopped");
        ground.lay(&[("stop", stopped)]);
        let line = plain_run(&ground.words("stop", &[])).0.expect_err(stopped);
        let opens = "`stop` ended at ";
        assert!(line.starts_with(opens), "{stopped}: {line}");
        let named = "`stop unit=kestrike-owner@owner.service state=inactive`";
        assert!(line.contains(named), "{stopped}: {line}");
    }
}
