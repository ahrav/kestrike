//! The two client cases of an exercise of the supervised lab owner on a host pair: `fill` writes a set of
//! keys through the owner and `check` reads them back and prints one `RESULT` line. Both are ignored by
//! default and run on the client host as the module's other client cases do, as root with the client's
//! ENI bound by `kestrike-bind`; each drives the client through the module's helpers, which are generic
//! over the transport, and the plain cases below run the same code over the module's simulated owner.
//! The module also holds the exercise's cases of the owner hosts, which its last section states, and
//! its section on the takeover states the cycle's step `successor` by its words.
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
//! env KESTRIKE_MAPPINGS=FILE KESTRIKE_PEER=OWNER-ADDRESS[,OWNER-ADDRESS] KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_BYTES=N KESTRIKE_EXERCISE_GENERATION=N \
//!     KESTRIKE_OPEN_LINE=FILE [KESTRIKE_CLIENT=N] \
//!     [KESTRIKE_FORMER_OPEN_LINE=FILE KESTRIKE_FORMER_REGISTRANT=FILE KESTRIKE_REGISTRANT=FILE \
//!      [KESTRIKE_FORMER_RECORD=FILE]] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::check --nocapture
//! ```
//!
//! - `KESTRIKE_MAPPINGS`, `KESTRIKE_PEER` and `KESTRIKE_CLIENT` are read as the module's other client
//!   cases read them. For `check`, `KESTRIKE_PEER` names one owner or the two owner hosts of a pair, with
//!   a comma between them. Given two, the case takes its port into a burst toward each owner in the order
//!   named and reads through the first whose session opens, the owner that serves; it holds the carried
//!   open line to that session's tenure, as it does for one owner.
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
//! - `KESTRIKE_FORMER_OPEN_LINE`, where set, makes the check a takeover's: it is the carried copy of the
//!   former owner's open file, whose line is that owner's last open. With it the case requires
//!   `KESTRIKE_FORMER_REGISTRANT` and `KESTRIKE_REGISTRANT`, the carried copies of the registrant files
//!   of the former owner and of the owner that serves, `registrant` of each state directory: the line an
//!   owner printed at its last accepted open, which names the pair of its local record by a digest.
//! - `KESTRIKE_FORMER_RECORD` is read for a takeover's check alone, and only where set: the former
//!   owner's supervisor record, `supervisor` of its state directory, as it was carried to the client. A
//!   run that ended the former owner's processes ahead of the takeover gives none, and the check then
//!   holds nothing of that owner's end.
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
//! Each PUT of a fill states the module's time to live, [`PUT_TTL_MS`], one hour, so an object ends its
//! life an hour of the owner's clock behind its PUT. `check` cannot tell a key that ended its life from
//! one that was lost: either reads as a miss, `check:miss` behind a fresh open and no fault behind a warm
//! or a cold one.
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
//! A takeover's check holds the rules above and five more, each over a carried file, ahead of its first
//! read and in this order: `check:former-open-line` (the former owner's file does not read as an accepted
//! open, or it and the serving owner's open file do not name one volume), `check:takeover-fresh` (the
//! serving owner's line reads `opened fresh`), `check:takeover-tenure`
//! (the line's tenure is not above the former owner's, by the generation and then by the activated
//! epoch), `check:one-pair` (the two registrant files do not read as two registrant lines whose `local=`
//! digests differ, or one of them names another volume or incarnation than the open file of its own
//! owner) and, where the former owner's record is given, `check:former-owner`, by three clauses over the
//! record's children as its reader gives them (`bind::supervise::runs`): the record holds no start
//! of the former open's volume and incarnation; or the newest child of that volume and incarnation has
//! no end of its own, or an end whose exit label is neither `deposed` nor `rerun`; or a child behind it
//! reached `Serving`. The end is that child's own: the end of a later child stands for none of the
//! former open's, and a later child that never served fails nothing. So a pass of a takeover's check is of one
//! run's files: a file of another volume or of another run fails the rule of its own file. Behind a takeover `ok` is true where
//! the line reads `opened warm` or `opened cold` at a tenure above the former owner's last and every key
//! read with exact bytes or as a miss. A file that does not read fails its rule: no value that the case
//! did not read makes `ok` true. The files are carried copies, held to their text alone: the case reads
//! no state directory, no device and no record of the store, so the two digests are what the two owners
//! printed and no reading of the device's registrants. Each carried file is read as the serving open file
//! is: as a regular file that is opened without a wait, so a path that names a FIFO, a directory or a
//! device does not read, and to a bound, above which the file is refused whole: 4,097 bytes for an open
//! file and for a registrant file, and 16 MiB for the record, the most of a record's end that the
//! record's own reader takes.
//!
//! Where the former owner's record is given, the case writes one line more behind the `RESULT` line, in
//! the same write: `WITHDRAWAL <label>`, the withdrawal label that the record's reader
//! (`bind::supervise::read`) returns, in the report's spelling, or `none`. It is the label ahead of the
//! record's newest end, whichever child that end is of: the reader gives no label by a child. The label decides nothing of `ok`: a former owner that stood down on
//! a Report or on a later shard record passes by the three clauses of `check:former-owner`. `Conflict`
//! and `PreemptAborted` are the labels of a former owner whose command the device refused or aborted.
//! The `RESULT` object keeps its six members.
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
//! no line is written. A read whose request gives no outcome inside the module's patience
//! fails the case, and one whose request does not retire holds it to its caller's deadline: in both no
//! `RESULT` line is printed, which a reader takes as no result.
//!
//! # The takeover
//!
//! A takeover's cycle runs over the two owner hosts of a lab pair. Both hold the volume's attachment from
//! the cycle's start; each has its own bound interface with the client as its peer, its own state
//! directory, configuration and unit, a lab build made on that host and one run of `init`, and the
//! client's interface has both owners as peers. The lower-numbered owner host is the cycle's owner: its
//! `reset --config FILE fresh` seeds the records. The other is the standby: its `reset --config FILE`
//! ran in the cycle's `start` and seeds nothing, and a takeover seeds nothing. No step lays a local
//! record on a host: the library's two writers alone write one, the fresh path's record step on the
//! owner's host and the standby's enrollment on the standby's, and no command, carry or provision copies
//! a state directory's local record from one host to the other.
//!
//! The cycle's step `successor` has three parts, in this order. The two cases of the profile
//! `owner-standby-takeover` run parts 1 and 2, as the module's last section states. Neither has run on a
//! host, and the words of part 1 have run under no service manager.
//!
//! 1. On the owner's host, as root, the hold and then the kill, with `<i>` the unit's instance as `start`
//!    and `stop` take it from the configuration's file name:
//!    `systemctl mask --runtime kestrike-owner@<i>.service`, behind which the service manager starts the
//!    unit no more, the restart its `Restart=` names among the starts it refuses; then
//!    `systemctl kill --signal=SIGKILL kestrike-owner@<i>.service`, which sends the signal to every
//!    process of the unit's control group, the supervisor and the owner it started. No process of the
//!    unit is asked to stop and none runs a stop. The part ends once
//!    `systemctl show --property=ActiveState --value kestrike-owner@<i>.service` prints `failed` or
//!    `inactive` and the unit's control group holds no process, in it or beneath it:
//!    `systemctl show --property=ControlGroup --value kestrike-owner@<i>.service` prints nothing, or
//!    a path `<g>` under which `/sys/fs/cgroup<g>` is gone or `cat /sys/fs/cgroup<g>/cgroup.events`
//!    prints the line `populated 0`. The group's `cgroup.procs` names its direct members alone and
//!    does not show it. The unit stays masked through the cycle's release and for the rest of the running
//!    boot: the mask is that boot's, the host's restoration is a boot, and no case unmasks the unit. On a
//!    host that is not booted behind the cycle,
//!    `systemctl unmask --runtime kestrike-owner@<i>.service` follows the release. The owner program's `kill` is not this
//!    part's word: it ends the owner's child alone and leaves the supervisor to start the next.
//! 2. On the standby's host: `kestrike-owner start --config FILE -- BIND-PROGRAM [WORD...]`, which ends
//!    at 0 on a child that waits at the phase `Standby` and prints `standby_us`; then
//!    `kestrike-owner nominate --config FILE`, which ends at 0 once the standby's record shows a child
//!    that serves. A nomination that writes the fence's mark takes 600 s at the least: it waits the two
//!    settle times of its fence whole, and no option, configuration member or environment value shortens
//!    one. A nomination that finds the former owner's mark standing follows one that stopped: it waits no
//!    settle time and writes no mark, and its cycle does not count.
//! 3. The router sets the serving host to the standby, and the client's `check` runs with both owners'
//!    addresses and the takeover's carried files.
//!
//! The kill of part 1 ends processes that hold their devices' queues, as the kill of the owner side's
//! second case does: the volume's controller and the host's card can go on writing into memory that was
//! theirs. So the owner's host carries no other measured owner, no client of another run, no other job
//! and no process whose memory matters, it is restored by a boot, and no time and no rate taken on it
//! between the kill and that boot is counted. Under a configuration with `no_iommu` the killed owner
//! lifts no mark of the boot, so a start of that host ahead of its boot is refused, and so is a release
//! of its binding: on a host that reads no IOMMU the owner's case ends with custody of its devices kept
//! to the host's boot, as the module's last section states, and that host starts no owner and makes no
//! bind before its next boot.
//!
//! The standby that waits holds no disk handle: ahead of its wait its `run` stops its controller to its
//! proven stop, and the controller stays attached under its device lock with no reservation command and
//! no read or write sent. It holds its port and, with `no_iommu`, the mark of the boot through the wait.
//! A takeover's write commits in that wait, its connect finds no handle, and the run ends as a rerun,
//! with status 3. The supervisor's next start, one backoff behind that end, runs the same-host restart
//! over the record that names the standby's host owner, and that restart's lineage arm preempts the
//! former owner's registration where the start's first report of the device shows that registration
//! holding the reservation; where the report shows no holder the start is refused and nothing serves.
//! So the open line that `check` holds is that start's, `opened warm` or
//! `opened cold` at a tenure above the former owner's, and between the takeover's write and that start's
//! preempt the former owner's registration still holds the device's reservation.
//!
//! Behind the witness `nominate` writes the takeover fence of the owner the shard's record names, through
//! the reconciler's own functions: the end of that owner's attach entry, once the witness expired, four
//! seconds behind the reading of the standby host's boot clock taken ahead of its write, and whether or
//! not the standby's owner took the witness file in what that write left of them, and then the
//! fence's mark, behind two listings stated from
//! the standby's configuration, the first 300 s behind the end's return and the second 300 s behind the
//! first's return. In the standby's wait that mark starts the takeover: a witness with no mark starts a takeover
//! that is refused with no write and no device command. So the mark that the lab command
//! wrote started the takeover, or the run cannot tell from its records which of the two the wait took
//! first; what the nomination did is the designation, the witness and the fence. A cycle counts only
//! where the former owner's processes are ended and its unit is held stopped ahead of `nominate` and
//! through the cycle's release, as part 1 does. No rule of `check` shows that: a counted cycle carries
//! no former record, since the record of an owner that was killed with its supervisor holds no end.
//! Where a record is carried, `check:former-owner` holds an owner that stood down under its supervisor,
//! and it shows nothing of a kill or of its time. A `nominate` that stops behind the end of the owner's attach entry,
//! or whose write ends unknown, ends the cycle. A mark that committed behind an unknown answer starts the
//! takeover all the same, so behind such a `nominate` the standby's supervisor can have started its next
//! child by itself, and nothing holds that start: the operator stops the standby's unit, discards the
//! cycle and resets the store ahead of the next cycle's first start of either
//! owner. The store's records are copied nowhere, no zone loop and no run that reads a control plane's
//! listing opens a store that held such a mark, and the volume holds a lab's own data and is wiped ahead
//! of any use outside the lab. With two settle times in each nomination, the ten cycles of an exercise
//! and its sibling run take 110 minutes at the least, and twenty runs of a takeover 200.
//!
//! The takeover's record is what the step's commands print and what its `check` is given and prints:
//!
//! - The premise line of `nominate`, on its standard error ahead of its first write
//!   (`nominate: the premise of this run: ...`): both owner hosts held the volume's attachment from the
//!   start; the loss was a loss of the owner's processes, not of an instance; the listing was configured;
//!   a lab command nominated; each owner's clock was the one its configuration named, the fixture where
//!   it names none. It is evidence for none of: a loss the control plane
//!   reports, a detector's nomination, a trusted clock, expiry across a takeover. The line states two
//!   limits of the lab pair beside it: the standby's attach record was written with no listing, for an
//!   attach that follows its record, while the standby's instance held the attachment from the start, so
//!   the record stands for an absence that did not hold; and what a waiting standby holds, that the open
//!   line of a takeover is its next start's, at a tenure above the former owner's, and the window between
//!   the takeover's write and that start's preempt, in which the former owner's registration holds the
//!   reservation and the supervisor's backoff and one start lie.
//! - The limit line of `nominate`, beside the premise line (`nominate: the limit of this run: ...`): the
//!   fence's mark is a lab command's; no detach was asked of a control plane; the former owner's instance
//!   kept its attachment; the listings behind the mark were stated and not read; what stood between the
//!   former owner and the volume was its end and the device's reservation, which was the former owner's
//!   own until the next start's preempt; no run under it is evidence for the fence, for a control plane's
//!   detach, or for FENCE-EXCLUSION or FENCE-RETENTION of docs/storage-assumptions.md.
//! - The line of `nominate` on what starts the takeover, beside the two
//!   (`nominate: what starts the takeover of this run: ...`): in the standby's wait the mark that the
//!   command writes starts the takeover, or a mark that it finds standing behind a nomination that
//!   stopped, and a witness with no mark starts one that is refused with no write and no device
//!   command, so a run cannot tell from its records which of the two that wait took first; what the
//!   nomination does is the designation, the witness and the fence.
//! - The report line of `nominate`,
//!   `nominate volume=V incarnation=N serving_us=T witness=G.H.E fence=F`, with `witness=none` where
//!   the call wrote no witness. Its last field says what this call did with the fence's mark:
//!   `written` where it wrote the mark, `standing` where it found the mark standing and wrote none,
//!   and `none` where it found the shard's record naming this host owner and wrote no mark.
//! - For each owner host that stands attached, its registrant file, `registrant` of its state directory:
//!   the line its owner printed at its last accepted open,
//!   `registrant volume=<id> incarnation=<n> local=<d> own=<d> holder=<d>`, with the digests of the pair
//!   in the host's local record, of its own pair as the device's Report listed it, and of the pair that
//!   Report named as the reservation's holder. `check` holds the two `local=` digests to differ
//!   (`check:one-pair`). A reader of the standby's file sees that its Report named the standby's pair as
//!   the holder where `holder=` equals `own=`, which the case does not compare.
//! - The two open files and the `RESULT` line of the takeover's `check`, with its `WITHDRAWAL` line where
//!   the former owner's record was carried.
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
//! - `KESTRIKE_OWNER_BINARY` is the path of a lab build of the owner program that the host made for
//!   itself: the command of the workspace lane's step `lab-owner`, run on the host with the host's
//!   instance named as the host that builds it (BUILT-HERE, `host/built_here.rs`) beside the step's
//!   flags and a setter's name. The build that the lane's own step makes names no host, and its `run`
//!   ends at status 2 on every host.
//!   The word names the program that issues the words. The process
//!   that serves is the executable of the unit's `ExecStart`, which must be the same build; the case
//!   does not compare the two.
//! - `KESTRIKE_OWNER_CONFIG` is the owner's configuration, the file its supervisor's unit reads.
//! - `KESTRIKE_OWNER_BIND` is the bind command: its program by an absolute path and its words, one space
//!   between two.
//! - `KESTRIKE_OWNER_AHEAD_OF_BIND`, unset by default, names a script of the caller's by a full path
//!   with no space. Where it is set, the case's `start` hands that script to the owner program in the
//!   bind program's place, with the whole bind command behind it as the script's arguments: `start
//!   --config FILE -- SCRIPT BIND-PROGRAM [WORD...]`. The script runs once, where `start` runs its bind
//!   command, and what it does ahead of the bind, behind it or in its place is the caller's: the case
//!   holds it to nothing but its end. Ahead of every act the case refuses, by the word's name, a value
//!   that is no full path or holds a space or a character that is no text; a value of no characters
//!   counts as unset, which is how a role's environment file states a declared word that names no
//!   script. Ahead of its `start` it holds the path to a regular file that it can read, a link refused,
//!   and prints `observe: ahead of the bind: <path> sha256=<digest>`. A script that ends above 0 ends
//!   `start` with the bind's status not 0: the case fails by the word's name with the script's status,
//!   makes no bind of its own and no second start, and reads nothing of what the script printed. What
//!   the script writes on its standard error goes to the case's own, so it reaches the lane's matcher
//!   of the readiness line, which reads by the phrase: the script is the caller's, and whoever names
//!   it orders the run. With
//!   the word unset the words of `start` are the ones they were, byte for byte. `KESTRIKE_OWNER_BIND`
//!   keeps naming the binder: the first case's probe of the default build and every release run the
//!   bind command's first word, never the script.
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
//!   that its profile does not declare, so a lane's run serves the 600 seconds. The second case serves
//!   from its readiness line to its minute, whatever this word holds, and half this
//!   time behind its restart.
//! - `KESTRIKE_HARDWARE_READY`, which the hardware lane sets for a case and a run by hand leaves unset,
//!   names a path at which nothing stands when the case starts: the file of the case's readiness
//!   lines. Where it is set, each of the four cases of the supervised owner and of the takeover makes
//!   that file, as a new regular file, ahead of the first program it starts, and writes each line that
//!   the hardware manifest gives its role as its readiness into it, whole and with its line feed, in
//!   the moment it prints that line to its stream: `owner supervised and serving` for the owner of the
//!   two supervised profiles, `owner killed and its unit held stopped` for the takeover's owner, and
//!   `standby supervised and waiting` for its standby. Every other line goes to the stream alone: the
//!   takeover owner's own `owner supervised and serving`, which is no readiness of its role, and each
//!   line of a started program that the case passes on. A file that is not made so, as over an entry
//!   that stands at the path, fails the case by the word's name ahead of that first program. Where the
//!   word is not set the case makes no file and prints as before.
//! - `KESTRIKE_KILL_MINUTE`, for the two cases that kill an owner, is the minute of the case's last
//!   look and of its request for the signal, in UTC
//!   and in one form, `2026-12-31T18:40Z`. Behind its readiness line the case serves and waits until
//!   that minute begins. Inside the minute it runs every check that stands ahead of a kill, in their
//!   order, and makes its one request for the signal. The minute bounds the case's last reading of the
//!   clock ahead of that request, and bounds no arrival: a request that the service manager or the
//!   scheduler carries out late puts the signal behind the minute, and nothing takes it back. The
//!   host's exclusive use through the kill rests on the lane's reservation and the case's marker,
//!   which stand until the case's end, and not on the minute. With the word unset, or holding no character, no kill form sends
//!   a signal: the case prints `kill skipped: no minute is given` and fails ahead of every act on the
//!   host, so a run of a kill form with no minute is a failed case by design. A minute that begins
//!   more than 2,100 s behind the case's start is refused by the word's name ahead of every act: the
//!   case's deadline holds no later one. A clock that does not read ends the case there as well, with
//!   `kill skipped: the clock does not read`. Where the minute's last
//!   second has passed ahead of every act, behind the read of the volume and ahead of the `start`,
//!   when the wait would start or at a later look of the wait,
//!   or the checks end in the minute's last 10 s or behind it, the case sends none, prints `kill
//!   skipped: the minute has
//!   passed` and fails; behind checks that ended so it first removes the marker they wrote, as it does
//!   where the clock behind the checks reads ahead of the minute, with a line of its own. The wait
//!   for the minute pauses 2,100 s in all at the most, and a clock that reads 0 or that reads behind
//!   its last reading ends it, each with a line of its own. The bound counts every pause, so a
//!   pause that ends short by the host's clock is paused on only as far as the bound leaves: a
//!   first pause of the whole 2,100 s that ends a second short is turned down. No host case
//!   reaches that corner, since the word counts its 2,100 s from a reading ahead of every act, and
//!   the bind and the start stand between that reading and the wait: the first pause is shorter
//!   than the bound by their seconds. A check that turns the kill down gives
//!   its line, and nothing follows it. Behind the acts that stand ahead of the signal's command the
//!   clock is read once more, directly ahead of that command: outside the minute, or in its last
//!   10 s, no signal is sent; the marker goes where those acts laid nothing, and stays, with the
//!   line saying so, where they laid a mask. A sample of the clock that did not read is no reading
//!   at any of these looks: behind the checks and directly ahead of the command it sends nothing,
//!   with a line of its own. The calls of the service manager ahead of that read
//!   have no deadline of their own. A value in
//!   any other form, and one that names a date or a time of day that the calendar does not hold, is
//!   refused by the word's name ahead of every act. The clock is the host's, read in whole seconds;
//!   the signal's row holds the second read right behind the signal's command. Where that second
//!   stands outside the minute, or did not read, the request was made and the cycle is not met: the
//!   case prints the row, with `unread` for a second that did not read,
//!   and takes that end. No case kills at half its serve time.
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
//! such line. The second case runs no default build; inside its minute it runs
//! `kill` with the child that its checks judged as the word's operands (`--child`, and the volume, the
//! incarnation, the process id and the start tick of that child's `start` line in the record), and behind
//! it `supervised-restart`, and prints the kill's note and the restart's line as `observe:`
//! lines: of each command's output the one line that opens with the command's word, both behind its
//! reading that each names the volume and the incarnation of the readiness line. Witnesses of another
//! child's kill are printed by no run.
//!
//! `start` ends at 0 on a child that serves and on one that waits as a standby. The owner-side cases
//! take their readiness from a `start` line that holds `serving_us=` alone: over a child that waits
//! they end ahead of their readiness line, and so ahead of every kill, since a kill of a waiting child
//! is no kill of an owner.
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
//! with status 10 as well and leaves the mark, and the supervisor would start the next child behind it,
//! under the same mark. The record alone does not tell the two ends at status 10 apart, and the mark
//! does. So between `kill` and `supervised-restart` the case follows the starts behind the kill in the
//! supervisor's record, and reads the mark of the running boot once, behind the `end` line of the first
//! child behind the killed one and never ahead of it, since a proof that passes removes the mark ahead
//! of its own end. A child serves only while its last status reads `Serving`, the record holds no
//! `end` line and no custody line of it, and its process runs. A child that serves is the successor
//! only as the record's last child and as a child of the killed one's volume, since an incarnation
//! counts inside one volume: one with a start behind it, and one of another volume, end the cycle
//! as not met. One that reached `Serving`, reads another phase and has no
//! end has left its service, and the cycle is not met. The case waits 480 s at the most for a child
//! that serves or an end: behind them the cycle is not met as well.
//!
//! - That child serves: the case goes on.
//! - It ends at status 10 and no mark stood in the state directory at the case's read, on a host whose
//!   IOMMU class lists no unit, as the case read it at its readiness line: the case takes that for a
//!   start that proved under the mark, which the read does not show, since other ends at status 10
//!   leave no mark and a later child can lay its mark ahead of the read. The child behind it decides. It
//!   serves, and the case goes on; it ends, behind a service or with none, and the cycle is not met.
//!   On a host whose class lists a unit or did not read, no owner lays a mark and no start proves
//!   under one: the cycle is not met, and the line states the class.
//! - It ends at status 10 and the mark of the running boot stands, or the mark did not read, which
//!   counts as a mark that stands: its proof was refused, or is not shown to have passed. The cycle is
//!   not met.
//! - It ends by any other end, behind a service or with none: the cycle is not met.
//!
//! Each outcome prints one line, `observe: restart: ...`, with the child's incarnation and its end.
//! Where the cycle is not met the case asks the unit's stop once, through `stop`, sends no signal of
//! its own, reads the record once more behind the stop, prints `observe: restart: the cycle is not
//! met: ...; the unit's stop was asked and ended at status N` and fails with that line. The service
//! manager's stop ends by `SIGKILL` a process that outlasts the unit's stop timeout of 150 s. The
//! case's marker of exclusive use stays, and the
//! hold-device runbook (`docs/runbooks/failover/RB-hold-device.md`) restores the host. What the case
//! cannot hold: the supervisor's backoff behind a child that did not serve is 2 s here, so a start can
//! begin ahead of the case's stop. The line then names it, `a start stands behind the start that was
//! turned down, incarnation=N`, from the record as it reads behind the stop: a child behind a refused
//! proof or behind another end, and a fourth child behind a proof that passed. No recorded run has
//! shown a restart under the mark.
//!
//! Every other reading behind the marker that does not show the cycle takes that same end, the unit's
//! stop asked once, the rows of what stands behind it and the failure, with a line of its own,
//! `observe: kill: the cycle is not met: ...` or `observe: restart: the cycle is not met: ...`. A
//! `kill` that ends above 0 may have sent a signal: the case prints `RUN signal unread` and takes
//! that end. So does a `supervised-restart` that ends above 0, a restart's line that does not name the
//! child of the readiness line, and, ahead of the case's own `stop`, a record whose newest child is
//! not the one that served behind the kill, holds that child's end, or shows that it left its service
//! or runs no more. A stop of the case's own that ends above 0 behind the kill, and a release that is
//! refused there, print that line with the rows and ask no second stop. In the owner's case of a
//! takeover a mask that ends above 0 sends no signal: where the unit's `LoadState` then reads, and
//! not as `masked`, and the read of the runtime mask's own entry, the unit's name under
//! `/run/systemd/system`, shows none, the case removes its marker, prints `kill skipped:` with what
//! it read and fails. The `LoadState` alone does not show it: the service manager reads a unit as
//! `masked` only behind the reload that follows the mask's link. Neither does such a mask behind
//! which the `LoadState` reads `masked` or does not read, or the entry stands or does not read,
//! a mask that ended at 0 over a unit whose `LoadState` does not read `masked`, nor a child that
//! the look behind the mask refuses: the case then keeps its marker, since a runtime mask that was
//! laid stands for the running boot, prints `kill skipped:` with what it read and fails. A kill of
//! the unit that ends above 0 prints `RUN signal unread` and takes the end of
//! a cycle that is not met, as do the four reads behind the signal: a state of the unit that does not
//! read, a unit that is not ended 60 s behind its kill, a record or a child that does not show the
//! kill, and a control group of the unit that holds a process or does not read.
//!
//! No run of either case on a host is recorded. The lab build answers each command line a case sends, and
//! the owner program's `reset --config FILE fresh` seeds a fresh volume's records in the table its
//! configuration names: the volume's record with the layout a start plans, and the shard's with the
//! configuration's own host as the owner. `init` writes neither record, and `reset` with no word behind
//! its file seeds nothing. The cases require only that no mappings file stands ahead of their `start`, and
//! call neither `init` nor `reset`, so they send no seed: the seed is a step of the cell ahead of them,
//! with the table, its key `pk` and the hosts' role for it. Its second place is the script that the
//! caller names ahead of the bind, which may run the binder, `init` and `reset --config FILE fresh`
//! inside the case's `start`, with the unit inactive: that is the script's to do, and the cases do
//! none of it. The look ahead of a kill form's `start` then reads what stood ahead of that reset, the
//! empty log and no local record, and the seed's marks stand in the log from the kill on. Over a table
//! that holds the volume's records a
//! child can reach `Serving`, and the second case its kill. Over a table with no record of the volume the
//! first child of the unit ends ahead of its plan, refused at status 2, the supervisor starts no child
//! behind a refusal, and `start`, which waits for a serving child only while its unit stays active, ends
//! short where the unit reads `inactive` or `failed`, as it reads behind that end. The cases give `start` and
//! `supervised-restart` no bound of their own: the lane's deadline bounds a case, and a run by hand has
//! none.
//!
//! The first case waits its serve time behind one reading of readiness and reads no service in between.
//! Ahead of its stop and its release it reads the supervisor's record once: `start` gives the newest
//! child that serves, whichever it is, and the supervisor follows each end but two with a next start,
//! so where the record does not read, or holds another child than the readiness line's or more than
//! one, the case prints `release skipped:` with what it read, stops nothing, releases nothing and
//! fails. So it does where that one child does not serve now, by the reading of a child that serves
//! which the follower of a restart makes: the child ended by itself, at status 0 as at another end,
//! keeps its custody, left its service or never reached it, or its process is not shown to run. The
//! stop of a unit whose child is gone ends at status 0 all the same, and the look behind it would
//! read an end at status 0 as the stop's. Behind its stop at status 0 it reads the record whole once
//! more, since the supervisor can
//! follow the child's end with a next start between that look and the stop: the record holds the
//! line's one child, ended at status 0, or the case prints `release skipped:` with what it read,
//! releases nothing and fails, with its unit stopped. An owner that ended between the two looks
//! with no start behind it gives a `stop` at status 0 still, and no witness of a release where its
//! end is another than the exit at status 0.
//! The second reads a service once more, through `supervised-restart`, which ends at 0 only
//! where a child behind the killed one reached `Serving`. From its minute on, each
//! reading that does not show the cycle asks the unit's stop and ends behind it: the status of `kill`,
//! a start behind the kill that is turned down, the status of `supervised-restart`, the child that the
//! kill's note and the restart's line name, and the child ahead of the case's own stop. Behind that
//! stop at status 0 the second case reads the record whole once more, as the first does: the child
//! that served behind the kill, which the look ahead of the stop judged, is the record's newest
//! still and ended at status 0. That child can end between the two looks, and the supervisor can
//! start a further one, which the stop then ends. Every other reading ends the cycle as not met
//! behind a stop that was asked: the case prints its line and the rows of what stands, asks no second
//! stop, releases nothing and keeps its marker.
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
//! place. One ahead of the case's own `stop`, at the status of `kill` or of `supervised-restart`, at
//! the child that their lines name or at a start behind the kill that was turned down or left its
//! service, has asked the unit's stop and released nothing: its line says how that stop ended, and
//! the rows what the record held behind it. One at the `stop` has run it: the
//! unit stands as that `stop` left it, and nothing is released. One at the look behind the `stop` has
//! stopped the unit and released nothing: its line names what the record held in the place of the
//! child that served behind the kill. One at the release has stopped the unit
//! and run the release, and the case's message names what the release gave: another status, another
//! verdict or a second one, or a mappings file that still stands; the record and the devices stand as
//! that release left them. The lane's gate reads the deployment
//! owner's abrupt-death evidence for a
//! profile that runs, and a run by hand of the second case reads none, so whoever starts it holds that
//! evidence first.
//!
//! Two more ignored cases run the step `successor` of a takeover's cycle, one on each owner host, as
//! root: the cases of the profile `owner-standby-takeover`, whose role `standby` starts once the role
//! `owner` printed its readiness line. Each takes `KESTRIKE_OWNER_BINARY`, `KESTRIKE_OWNER_CONFIG`,
//! `KESTRIKE_OWNER_BIND` and `KESTRIKE_OWNER_STATE` of its own host as the cases above do, and
//! `KESTRIKE_OWNER_AHEAD_OF_BIND` where it is set, reads its
//! times and holds its state word to its configuration ahead of its first act on the host as they do,
//! binds inside itself, releases with `--volume` of its own start's line, and prints the bind's and the
//! release's witness lines as they do: the release's behind the tool's one verdict `released`.
//!
//! - The owner's case runs `start`, prints `owner supervised and serving`, serves until the minute of
//!   its signal begins, masks its
//!   unit for the running boot and has the service manager send `SIGKILL` to the unit's control group,
//!   part 1 of the step. Ahead of the mask it reads the supervisor's record of its state directory: the
//!   record's newest child is the readiness line's, by its volume and its incarnation, and serves now:
//!   its last status reads `Serving`, it has no end and no custody line, and its process runs. Behind
//!   the mask's status 0 it
//!   reads the unit's `LoadState` and requires `masked`, since a mask that holds nothing down lets the
//!   manager start the unit again behind the kill, and it looks at the child once more. An act that
//!   does not hold behind a mask that ended at 0 sends no signal and keeps the case's marker, since
//!   the unit may stand masked for the boot; so does a mask that ended otherwise behind which the
//!   `LoadState` reads `masked` or does not read, or the entry of the runtime mask stands or does
//!   not read. It waits 60 s
//!   at the most for the unit to read `failed` or `inactive` and reads the record again: that child is
//!   still the newest, with an end by signal 9 or with no end and no process that runs. It reads the
//!   unit's control group as well, by the group's own `cgroup.events`: the group holds no process,
//!   in it or beneath it, only where that file reads `populated 0` or the group is gone, and every
//!   other reading is one that did not read. Only then it prints its readiness line,
//!   `owner killed and its unit held stopped: unit=U state=S`: a child that ended ahead of the kill,
//!   with the supervisor in its backoff or with a later child started, gives the same state of the unit
//!   and no such line, and a process that the signal did not end gives none either, since the line
//!   starts the standby's role: the cycle is then not met, by the child's words where the record's
//!   child has no end and its process runs, and by words that say so where the group holds a
//!   process.
//!   The record cannot show a child that ended unreaped: a child that had exited and
//!   stood unreaped at the kill has no `end` line, as a killed child has none where its supervisor ended
//!   with it. The case then holds the unit masked for
//!   `KESTRIKE_HOLD_SECONDS`, a word of a run by hand as the serve time is, which it read ahead of its
//!   start, and ends in one of two ways, which its last line names.
//!   Where the word is unset the hold is 2,820 s: the deadline and the grace of the standby's case in
//!   the profile and a start margin of 120 s. The hold counts from the readiness line and the standby's
//!   deadline from its own case's start, so no release of the owner's binding stands inside a standby's
//!   case that started inside that margin, and one that starts later can outlast the hold by what it
//!   started late. No case reads when the standby's case started: the lane's record holds the owner
//!   case's readiness event and the standby case's start, and whether that start stood inside the
//!   margin is read there. The read of the volume, the wait to the minute, the wait for the unit's
//!   state and that hold end inside the owner's own deadline where the minute begins no later than
//!   2,100 s behind the case's start. At the hold's end, ahead of either end, the case looks once
//!   more at what its readiness line said: the killed child is the newest child of the supervisor's
//!   record still, so no start stands behind it, the unit's `LoadState` reads `masked`, its
//!   `ActiveState` reads `failed` or `inactive`, and its control group holds no process. A child that
//!   started and ended inside the hold runs at neither end's own reads, and the record alone shows
//!   it. Where the look does not show all of it the unit is not shown held down: the cycle is not
//!   met, and the case asks the unit's stop once, prints its line and the rows, and fails with its
//!   marker kept. Behind a look that passed it runs no `stop`,
//!   since no process of the unit is left, and no unmask: the mask ends with the running boot.
//!   The two ends follow from two readings of the host: whether the host's IOMMU class
//!   lists no unit, as the bind tool reads it, read ahead of the kill, and whether the mark of the
//!   running boot stands in the
//!   state directory behind the hold, which a killed owner leaves where it laid one. Without that mark, and on every
//!   host that reads an IOMMU unit or whose class does not read, the case releases the binding and ends
//!   on `observe: release status 0 ...`, behind the tool's one verdict `released`: under the mark on
//!   such a host the release is refused and the case fails. Under the mark on a host that reads no
//!   IOMMU the bind tool refuses every release ahead of the host's boot, as it refuses a bind
//!   (`Binder::release_read`, whose first act under the owner lock is the read of the mark), and the
//!   case ends with custody of the owner's devices kept to that boot. It runs the release all the same
//!   and prints three lines of what it read, `observe: custody: ...`: the release ended at status 1
//!   with nothing on standard output, and its standard error holds the tool's refusal of a mark of the
//!   running boot once and, beside it, the owner lock's notes and that refusal's cause and remedy
//!   alone; the mappings file reads with the SHA-256 it had ahead of the release; and the unit reads
//!   `failed` or `inactive`, its control group holds no process by the same read, and no child of the
//!   supervisor's record runs. The tool takes the owner
//!   lock ahead of its read of the mark, so that refusal also shows that no process held the
//!   directory's lock. Its last line is
//!   `observe: release refused under the mark of the running boot B: custody of the owner's devices is
//!   kept to this host's boot, and the host gave no device back`. A run that ended so is no evidence
//!   that the former owner's host gave a device back. The host starts no owner and makes no bind before
//!   its next boot, which is the act of whoever started the run: no case and no lane boots a host.
//!   Behind that boot the mark reads as another boot's, and the record that the mappings file holds is
//!   an earlier boot's, which the bind tool's release clears where each device it names stands on its
//!   kernel driver.
//! - Ahead of its first bind each of the two cases reads the mark of the boot in its state directory
//!   beside the running boot's id. A mark of the running boot, one that names no boot and one beside a
//!   boot id that does not read fail the case with nothing bound; a mark of another boot prints
//!   `observe: boot B differs from the boot of the mark that stands, M`, and the owner's start removes
//!   it as a stale one.
//! - The standby's case runs `start`, which must name a child that waits (`standby_us`), prints
//!   `standby supervised and waiting`, runs `nominate` and prints its report line as
//!   `observe: nominate volume=...`, serves its time, runs `stop` and releases the binding. Around
//!   its stop it reads the supervisor's record twice: ahead of it the record's newest child is the
//!   one of the report line, its volume with its incarnation, and serves now, and behind the stop at
//!   status 0 that child is the newest
//!   still and ended at status 0. A child ahead of it is ordinary, as a waiting child leaves it that
//!   ended behind the takeover's write. The report line is read by its words, and it names the
//!   volume of the line of the child that waits, whose volume the release names. Where a look reads
//!   otherwise the case prints
//!   `release skipped:` with what the record held, or with the two lines, releases nothing and fails.
//!   The case counts a takeover only behind a report line that says `fence=written`, by which
//!   `nominate` says that this call wrote the fence's mark, and that names a witness other than
//!   `none`. Behind every other report, one with no such field among them, the standby serves all
//!   the same: the case makes its looks, its stop and its release as for a counted cycle, and then
//!   fails with one line, `takeover not counted:`, that holds what the report said. What
//!   `nominate` writes to standard error, its premise line, its limit line and its line on what starts
//!   the takeover among it, goes to the
//!   case's own.
//!
//! The owner's hold is a time and no reading of the standby: it covers the standby's case where that
//! case ends inside it. The kill is sent inside the case, outside the lane's kill custody, and what it
//! leaves on the owner's host is what the section on the takeover states. Neither case has run on a
//! host.
//!
//! # Exclusive use and retained state ahead of a kill
//!
//! The two cases that kill an owner, the second owner-side case and the owner's case of a takeover,
//! verify two things and reserve their host right ahead of the kill, in a fixed order: the reads of
//! exclusive use; the reads of retained state; the running boot's id; the marker's write, confirmed;
//! then the signal. In the takeover's case the mask stands with the signal, behind all four. A refusal
//! at one of the first three writes no marker, and no kill is sent with no boot id for its marker.
//! All of it stands inside the minute that the case is given: the case waits for the minute's first second,
//! runs these acts, reads the clock once more behind the marker's write, and makes the signal's acts
//! only where that reading stands inside the minute and ahead of its last 10 s. The minute bounds
//! that last look and the request behind it, and no arrival of the signal. In the owner's case of
//! a takeover a reading that fails ahead of these acts, of the supervisor's record or of its newest
//! child, ends the case with no row and no signal.
//! Ahead of them stands the configuration's count of owners: a process of several owners is killed in
//! no case, and where `owners` is above 1 the case prints `kill skipped: the configuration states <n>
//! owners: ...` and ends as behind every other skipped kill.
//!
//! The reads of exclusive use, in this order: the lane's
//! reservation of the host; the lane's custody directory; the instances of the owner's unit; the host's
//! processes; and the hugepage directory. The reservation is the exclusive lock of `fis.lock` in the
//! lane's custody directory, `/var/tmp/kestrike-hardware-custody`, which a sweep or a controller of the
//! lane takes ahead of a role and hands down to the case's process: the case holds a descriptor of that
//! file, and the descriptor's `fdinfo` shows the lock. A case that holds no such descriptor, a run by
//! hand, takes the lock itself and keeps it to its process's end, and is refused where another run
//! holds it. A case that holds a file named `fis.lock` of another directory is refused: a lane then runs
//! under another custody directory, where this case reads no marker. The custody directory holds no
//! marker beside the one of the case's own process group, and that one is the case's own only under a
//! reservation that the case inherited from the lane: it then reads as the lane's marker of that
//! group and of the running boot, and holds this process's id with this process's start tick among
//! the members that the lane recorded at its write. A case that took the reservation itself laid no
//! marker of its group, and a group's number comes again within one boot: it reads every marker of
//! the directory as another run's, the one under its own group's number among them. Under an
//! inherited reservation a marker that stands under that name and does not read refuses the kill as
//! a read that failed.
//! No instance of the owner's unit beside the
//! case's own reads another state than `inactive` or `failed`. No other process executes the case's
//! test executable, and outside the unit's control group, as the service manager states it, no
//! process executes a file of the owner
//! program's name, holds a node under `/dev/vfio` or holds a file of the hugepage directory that the
//! configuration names. The walk reads each process's own descriptor table and no task's, by the
//! paths of its descriptors against the directory's resolved path; a process whose executable or
//! descriptors did not read for another cause than its end, and a directory that does not resolve,
//! refuse the kill. That directory holds no held pages of another state directory. The check prints
//! one line, `observe: exclusive use: ...`.
//!
//! The reads of retained state show that the kill, and a next start that is refused behind it, alter
//! no state that is retained: each place they read holds this cycle's state alone. They are of the
//! owner's state directory, each file read as a bounded regular file with no wait. The supervisor's
//! record holds one child, the readiness line's: the cycle's reset emptied the record, and this child
//! is the cycle's first start. It serves now, as the takeover's read ahead of its mask holds a child:
//! its last status reads `Serving`, it has no end and no custody line, and its process runs. That
//! child's process holds the owner lock of the state directory, the
//! exclusive lock of its `bind.lock`, through one of its descriptors, by that descriptor's `fdinfo`: the
//! watermark log and the local record are written under that lock alone, so behind the child's lock
//! this child is their one writer. The open file names that child and reads `opened fresh` at tenure 1.2,
//! the first tenure of the seed's generation: the child loaded nothing that an earlier tenure or cycle
//! wrote, so the volume's cache state is this cycle's. The registrant file names that child, and its
//! `holder=` digest is its `own=` and its `local=` digest: the reservation's holder is the child's own
//! pair. No kill file stands whose note names a child of the record: a reset leaves the kill file, so
//! the note of an earlier cycle's kill names none of the emptied record's children and is passed, with
//! a clause of its own; a file that does not read as a note refuses. The file store's name links
//! nothing or is a real directory that is empty. The volume that the open
//! file and the registrant file name is the one that the case read as zeros whole ahead of its
//! `start`, and the device of that read is the one that the mappings record names, by its serial and
//! its capacity. A record that is longer than its reader's tail of 16 MiB is one that did not read,
//! and so is one whose bytes do not show every child they hold a line of: a whole `start` line that
//! reads as no child, or a line of a child that no `start` line ahead of it names, as the `end` line
//! of a child whose `start` line's write left no whole line. Every look that counts the record's
//! children takes them from one read of the record, from its first byte, through one descriptor.
//! So a kill is sent once in a
//! cycle, to the first owner over records that read as a seed's: generation 1, no attempt and a first
//! tenure at 1.2. The reads do not show which cycle made those records, and emptying the table ahead
//! of a cycle stays the cell's. Behind a warm or a cold open the
//! kill is skipped. The check prints one line, `observe: retained state: none: ...`, which names what
//! it does not show and what it did not read: that no other process held the owner lock between the
//! look ahead of the start and the child's own lock, where the bind tool of the case's own `start`
//! takes that lock and gives it back; and the store's table.
//!
//! Two reads of retained state stand ahead of the case's own `start`, with nothing bound. The first is
//! a look at the
//! state directory's watermark log and at its local records, which the reads at the kill cannot make,
//! since the serving child writes both. The log, read as a bounded regular file, decodes and holds the
//! reset's first record alone, the empty watermark, or that record raised by the seed alone: its one
//! mark is shard 1's at generation 1 with no attempt. The seed leaves no mark of a coverage page, as a
//! case over the store's double holds, so a log with one has been read under since the seed. A tenure
//! that opened under the log leaves an attempt in that mark, and a seed over a
//! table that kept a record which an earlier tenure used leaves that record's generation and attempt,
//! so the look ends there too. That is what the look shows of the store's table, by the case's own read: the
//! shard's record stood at generation 1 with no attempt when the seed's session ended. The volume's
//! record and the table's other records stay unread by the case. No entry of the directory opens with
//! `authority`, the name of the volume's local record and the stem of its refusal, unconfirmed and
//! staging entries. The look prints `observe: retained state ahead of the start: ...`. Where it does
//! not show both, the case prints `start skipped: the state directory is not shown to hold this
//! cycle's state alone: <why>` and fails ahead of its `start`. The first owner-side case and the
//! standby's case of a takeover make no such look.
//!
//! The second is a read of the whole volume, behind that look and ahead of the `start`, while the
//! device stands on its kernel driver and no owner runs: a kill is admitted only over a volume that
//! the case read as zeros whole. The case finds the device from the bind command's own words, the
//! volume behind `--volume` with `--kind` and `--serial` where they stand, by the bind tool's own
//! resolution, and holds it by the tool's own claim: the namespace's node, opened for reading alone
//! and exclusively, on the device number that sysfs names. It reads through a second open of that
//! same device past the page cache, in pieces of 4 MiB, and holds each piece to zeros. Under the
//! claim it resolves the volume once more and holds the two resolutions equal. Three figures
//! are held equal: the resolution's capacity, the end of the opened device, and the bytes read; a
//! capacity of 0 is no volume. The
//! read ends at a bound of 1,500 s, tested between pieces and once more behind the last. Behind the
//! read the minute's word is held to the clock once more. Where it shows the volume cleared whole, the case prints the row
//! `LOOK place volume this-cycle cleared-whole <id> <bytes> <seconds>`, with the volume's ID as the
//! bind command gives it, and `observe: volume cleared whole: ...`, which names the namespace and the
//! serial as well. Where the device is not found or not claimed, a figure differs, a byte is not zero
//! or the bound passes, it prints `LOOK place volume unread` and `start skipped: the volume is not
//! shown to be cleared whole: <why>`, with the place of the first byte that is not zero, and fails
//! ahead of its `start`. Both descriptors close ahead of the bind. The read changes nothing: a case
//! that ends at it has bound nothing. Over zeros both root slots decode as no root, so the cycle's
//! fresh open is a first format; the case tells no first format from a reset of a former format by
//! any line, and reads nothing of the volume behind its `start`. What only a host shows of this read:
//! the resolution under the real sysfs, the claim, the second resolution under it, and the direct read
//! of the device. The first
//! owner-side case and the standby's case read no volume.
//!
//! The case then writes the marker `kill-<unit>.json` into the custody directory, in the form of the
//! lane's own custody markers: one JSON object with the running boot's id, a null `pgid`, the profile,
//! the role and two texts. It makes the file itself, syncs it with its directory, reads it back, and
//! prints `observe: exclusive use reserved: <marker> boot=<id>`. Each sweep and controller of the lane
//! that runs under the lane's default custody directory
//! reads such a marker as a host that is held and starts no role beside it; behind the host's boot it
//! removes the marker as another boot's. The second owner-side case removes its marker behind a release
//! that gave its devices back, and prints `observe: exclusive use ended: <marker> removed`: its
//! successor's start made the proof under the mark where the killed owner had laid one. The owner's case
//! of a takeover keeps its marker at both of its ends, since no start makes a proof on that host in the
//! cycle and the host is restored by a boot, and prints
//! `observe: exclusive use kept to the host's boot: <marker>` where the marker reads as the line that
//! the case wrote; over any other marker it prints the marker's row and fails. Behind every failure
//! from the kill on the
//! marker stays.
//!
//! Where a read does not show exclusive use, the boot's id does not read or the marker's write is not
//! confirmed, the case prints `kill skipped: exclusive use of this host is not shown: <reason>`; where a
//! read of retained state refuses, `kill skipped: the kill could alter state that is retained: <what
//! the read found>`, or `kill skipped: the state the kill could alter is not shown to be this cycle's
//! alone: <what did not read>`. It masks nothing, sends no signal and fails with that line: the run is
//! no pass, and the host stands as a case that ends ahead of its kill leaves it, with its unit serving
//! and its binding held, but for one end: a marker whose write is not confirmed behind its create may
//! stand, whole or in part, its line says so, and the next kill form on the host turns down on it
//! until it is removed. A case that the look ahead of its `start` ended has bound nothing and started
//! no unit.
//!
//! The reads are of one instant. The reservation binds the lane's sweeps and controllers that run
//! under the lane's default custody directory: one that is given another directory, and a program that
//! takes no lock of the lane and reads no marker, is not excluded by it, and a process that starts behind
//! the walk of the process table is not read. The walk finds a holder of a VFIO node or of the
//! hugepage directory by a descriptor's path alone. The case names the child that its checks judged
//! to the owner program's `kill`, and the word sends its signal only where the record's newest child
//! with no end is that child: a child that ended between the check and that call, with a successor
//! that the supervisor started, leaves a kill that sent nothing and ends above 0, which the case
//! takes as every `kill` that ends above 0. The takeover's signal
//! reaches every process of the unit's control group. The walk of the process table reads which
//! processes stand in that group, to pass over them, and no look holds a process of the group to the
//! supervisor or to the record's child ahead of the signal. A program
//! that does not start, the service manager or the owner program, ends the case in a panic, which
//! leaves the marker, the mask and the unit as they stand. Which of a case's closures is the checks,
//! which the acts ahead of the signal's command and which that command stands in the two host cases
//! alone, as do the calls of the two looks around a stop, of the case with no signal and of the
//! standby's case of a takeover: the library's cases hold
//! the order over closures of their own, and no case that runs off a host holds the wiring. Nothing
//! of either check has run on a host.
//!
//! # The rows of a kill form
//!
//! Beside its lines each of the two cases that kill an owner prints rows for the one who orders a kill,
//! on its standard error: a tag, `LOOK` or `RUN`, and the row's fields, one tab between two, in the
//! order of their reads. A value whose read failed or was not made reads `unread`, and no row of a
//! look that the case makes is left
//! out for it. No row is a witness of a profile.
//!
//! - At the look ahead of the `start`: `LOOK place watermark-log` and `LOOK place local-record`, each
//!   `new`, `this-cycle`, `other` or `unread`: `new` for what the reset left alone, and `this-cycle`
//!   for the log that the seed raised. Behind them, `LOOK place volume`, by the read of the whole
//!   volume.
//! - At the look ahead of the signal, whichever way the two checks answer: `LOOK owners config <n>`,
//!   the configuration's count; `LOOK owners status`, 1 where the record's newest child serves now
//!   and 0 where it does not, one that left its service or runs no more among them, by the one
//!   observation that the check of retained state judged, and `unread`
//!   above one owner, since the record holds no status an owner;
//!   `LOOK host owner sole yes|no|unread`, the check of exclusive use, `no` where a read found another
//!   run or use and `unread` where a read failed; `LOOK host owner boot <id>`; `LOOK host owner iommu
//!   none|present|unread`, the host's read of its IOMMU class, made at the readiness line: the class
//!   is fixed for a boot; `LOOK volume id <id>`, the volume that
//!   the serving child's open file and registrant file both name, `unread` unless the check of
//!   retained state holds; `LOOK place state-directory`,
//!   `this-cycle` only where the check of retained state holds behind a look ahead of the start that
//!   held; `LOOK place volume`, the row of the read ahead of the `start` once more, `this-cycle
//!   cleared-whole` with the volume's ID, the bytes and the seconds only where that check holds and
//!   that read's volume is
//!   the one that the serving child's two files name, and `unread` otherwise; `LOOK place
//!   volume-roots`, `this-cycle` for the fresh open at tenure 1.2; `LOOK place
//!   custody-directory`, `this-cycle` where it holds the marker of this case's group alone; `LOOK place
//!   cell-directories unread`, since the case is given no directory of the cell; and `RUN boot owner
//!   <id>`. No row is of the store's table.
//! - Behind the signal's command at status 0: `RUN signal 9 <second>`, with the second of UTC that the
//!   host's clock read right behind the signal's command, as `2026-12-31T18:40:07Z`; a second outside
//!   the minute ends the cycle as not met, behind the row. Ahead of it, inside the
//!   minute and behind the rows of the look: `RUN check exclusive-use ok|failed|unread <second>` and
//!   `RUN check retained-state ok|failed|unread <second>`, each with the second at which the check's
//!   reads were made: `failed` where a read found what refuses the kill, `unread` where a read failed
//!   or was not made. No signal follows a row that is not `ok`. The acts ahead of a kill beside those
//!   two have no row of this form: the count of owners is the row `LOOK owners config`, the boot's id
//!   the row `RUN boot owner`, and the marker's write the line `observe: exclusive use reserved`.
//! - In the second owner-side case, as it reads the mark behind the end of the first child behind the
//!   killed one: `RUN mark 2 absent`, `stands` or `unread`. `absent` stands only behind the case's own
//!   read that found no mark; a mark that did not read counts as one that stands, and so does an
//!   aside name of the mark beside no mark, which a removal that was cut short leaves.
//! - At the case's end: `RUN start <n> <end>` for each child of the supervisor's record, `<n>` its
//!   place in the record from 1 and `<end>` its end as the record holds it, `signal=9` or `exit=10`.
//!   A child with no end reads `custody-kept` where the record holds a custody line of it; otherwise
//!   `serving` where its last status reads that phase, `left-serving` where
//!   it reached that phase and reads another, and `started` where it did not reach it,
//!   each only where its process runs; where it runs no more it reads `no-end`, as the takeover's
//!   killed owner does, whose supervisor was ended with it and wrote no `end` line. A record that did
//!   not read, one longer than its reader's tail among them, gives the one row `RUN start unread`;
//!   the rows print the children that the record's bytes name, also where a look that counts its
//!   children would take the record as one that did not read.
//!   Where the marker stays, `RUN marker kept <boot>` with the boot that the marker holds.
//! - At an end where the cycle is not met, behind the case's stop, the rows show four things of a start
//!   that began ahead of that stop. It is recorded: the `RUN start` rows. The unit is stopped: `RUN
//!   unit stopped` where it reads `inactive` or `failed`, `unread` where the read failed, and the
//!   state's own word otherwise. The host stays reserved: `RUN marker kept <boot>`. And the places
//!   that start could write are read again while no owner holds the lock: `RUN lock free|held|unread`,
//!   by a walk of the host's processes, `unread` where a process holds a descriptor of the lock's
//!   file whose `fdinfo` did not read; `RUN place watermark-log`, `this-cycle` where the log holds
//!   shard 1's mark at generation 1 and its coverage pages alone, with whatever attempts the cycle's
//!   own opens left; `RUN place local-record`, `this-cycle` where one stands, behind a look ahead of
//!   the start that showed none, and `new` where none does, its staging entry alone among them; and
//!   `RUN place state-directory`, `this-cycle` only where both read
//!   so, the record read and the lock is free, and `new` where one of the two reads `new` and neither
//!   holds another's.
//!
//! The standby's case of a takeover prints two rows at its start, by the reads of the owner's check on
//! its own host: `LOOK host standby sole yes|no|unread` and `LOOK host standby boot <id>`. The two rows
//! refuse nothing: the standby's case goes on whatever they read. It makes no
//! look ahead of the signal: the owner's case prints nothing of the standby's host, and a read of that
//! host ahead of the signal is the order's own.

use std::io::Write as _;

use serde_json::{Value, json};

use super::super::client::ClientError;
use super::super::geometry::FragmentGeometry;
use super::*;
use crate::exact_child;
use crate::host::incarnation::{OPEN, REGISTRANT};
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

/// What a takeover's `check` is given of the former owner, each file as it was carried to the client.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Former {
    /// The former owner's open line, `None` where its carried open file does not read as one.
    line: Option<OpenLine>,
    /// The volume and the incarnation that the carried open file of the former owner and that of the
    /// owner that serves name, `None` for a file that names none.
    opens: [Option<(String, u64)>; 2],
    /// The carried registrant files of the former owner and of the owner that serves, each as its bytes,
    /// `None` for a file that did not read.
    registrants: [Option<Vec<u8>>; 2],
    /// The former owner's carried supervisor record, empty for a file that did not read, and `None` where
    /// no input names one.
    record: Option<Vec<u8>>,
}

impl Former {
    /// The former owner's files as the environment names them: `None` where `KESTRIKE_FORMER_OPEN_LINE` is
    /// unset, which is a check of no takeover.
    fn stated() -> Option<Self> {
        Self::read(&|name| {
            let path = std::env::var_os(name)?;
            Some(Self::carried(name, std::path::Path::new(&path)))
        })
    }

    /// The bytes of the carried file at `path` that the input `name` names, read as a regular file that
    /// is opened without a wait: of [`RECORD_BYTES`] at the most for the former owner's record, and of
    /// [`OPEN_BYTES`] for an open file and for a registrant file. `None` for a path that is no such
    /// file, a FIFO among them, and for a longer file, which is refused whole.
    fn carried(name: &str, path: &std::path::Path) -> Option<Vec<u8>> {
        let bound = match name {
            "KESTRIKE_FORMER_RECORD" => RECORD_BYTES,
            _ => OPEN_BYTES,
        };
        crate::bind::Host::bytes_of(path, bound)
    }

    /// The former owner's files as `file` gives them by an input's name: `None` for an input that is
    /// unset, and `Some(None)` for one whose file did not read. `None` where `file` gives no
    /// `KESTRIKE_FORMER_OPEN_LINE`. A former open file that is named and did not read is a takeover's
    /// with no line, which fails its rule.
    fn read(file: &dyn Fn(&str) -> Option<Option<Vec<u8>>>) -> Option<Self> {
        let line = file("KESTRIKE_FORMER_OPEN_LINE")?;
        let registrant =
            |name| file(name).unwrap_or_else(|| panic!("set {name}; see the module docs"));
        let serving = file("KESTRIKE_OPEN_LINE").flatten();
        Some(Self {
            opens: [&line, &serving].map(|file| file.as_deref().and_then(opened_as)),
            line: line.as_deref().and_then(OpenLine::of),
            registrants: [
                registrant("KESTRIKE_FORMER_REGISTRANT"),
                registrant("KESTRIKE_REGISTRANT"),
            ],
            record: file("KESTRIKE_FORMER_RECORD").map(Option::unwrap_or_default),
        })
    }

    /// The fact of the first rule of a takeover's check that fails for the serving owner's open `opened`
    /// at `tenure`, in the order the module's text gives the rules; `None` where each holds.
    fn fact(&self, opened: Opened, tenure: (u64, u32)) -> Option<&'static str> {
        use crate::bind::supervise::EndLabel;
        use crate::failover::report::Ended as Exit;
        let Some(OpenLine::Accepted(_, former)) = self.line else {
            return Some("former-open-line");
        };
        let [Some(was), Some(is)] = &self.opens else {
            return Some("former-open-line");
        };
        if was.0 != is.0 {
            return Some("former-open-line");
        }
        if opened == Opened::Fresh {
            return Some("takeover-fresh");
        }
        if tenure <= former {
            return Some("takeover-tenure");
        }
        fn pair(file: &Option<Vec<u8>>) -> Option<(&str, u64, &str)> {
            registered(file.as_deref()?)
        }
        let of = |open: &(String, u64), (volume, incarnation, _): (&str, u64, &str)| {
            (volume, incarnation) == (open.0.as_str(), open.1)
        };
        match self.registrants.each_ref().map(pair) {
            [Some(former), Some(serving)]
                if former.2 != serving.2 && of(was, former) && of(is, serving) => {}
            _ => return Some("one-pair"),
        }
        let record = self.record.as_deref()?;
        let runs = crate::bind::supervise::runs(record);
        // The rule's three clauses, each with its own end.
        // 1. The record holds a run of the former open's volume and incarnation: the newest such run
        //    is the one the rule judges.
        let ran = |run: &crate::bind::supervise::Run| {
            run.start.volume.as_str() == was.0 && run.start.incarnation.get() == was.1
        };
        let Some(at) = runs.iter().rposition(ran) else {
            return Some("former-owner");
        };
        // 2. That run's own end is labeled `deposed` or `rerun`.
        let label = runs[at].end.as_ref().map(|end| &end.label);
        let stood_down = matches!(
            label,
            Some(EndLabel::Known(Some(Exit::Deposed | Exit::Rerun)))
        );
        if !stood_down {
            return Some("former-owner");
        }
        // 3. No run behind it reached `Serving`.
        let served = |run: &crate::bind::supervise::Run| run.serving_us.is_some();
        runs[at + 1..].iter().any(served).then_some("former-owner")
    }

    /// The line `check` prints behind its result where it was given the former owner's record: the
    /// withdrawal label that the record's reader returns for that owner, or `none`. `None` where no input
    /// names a record.
    fn withdrawal(&self) -> Option<String> {
        let reading = crate::bind::supervise::read(self.record.as_deref()?);
        let label = reading.withdrawal;
        Some(label.map_or_else(|| "none".to_owned(), |label| format!("{label:?}")))
    }
}

/// The volume and the incarnation of a line of an owner's, from its first two words behind its tag:
/// `volume=<id>`, a volume's name, and `incarnation=<n>`, decimal digits of a number that is not 0.
fn identity<'t>(words: &mut impl Iterator<Item = &'t str>) -> Option<(&'t str, u64)> {
    let volume = words.next()?.strip_prefix("volume=")?;
    crate::failover::records::VolumeId::new(volume)?;
    let incarnation = words.next()?.strip_prefix("incarnation=")?;
    let decimal = !incarnation.is_empty() && incarnation.bytes().all(|byte| byte.is_ascii_digit());
    let incarnation = incarnation
        .parse::<u64>()
        .ok()
        .filter(|&n| decimal && n != 0)?;
    Some((volume, incarnation))
}

/// The volume and the incarnation that `file`, the whole of a carried open file, names in its line's
/// first two words. `None` for a file that is no text or that opens with another line. What the line
/// holds behind them is [`OpenLine`]'s to read.
fn opened_as(file: &[u8]) -> Option<(String, u64)> {
    let text = std::str::from_utf8(file).ok()?;
    let mut words = text.strip_prefix(OPEN)?.split(' ');
    identity(&mut words).map(|(volume, incarnation)| (volume.to_owned(), incarnation))
}

/// The digest of the local record's pair in `file`, the whole of a carried registrant file: the `local=`
/// word of one registrant line of the owner's form and its line feed, 64 lowercase hexadecimal digits.
/// `None` for every other text.
fn local_pair(file: &[u8]) -> Option<&str> {
    registered(file).map(|(.., digest)| digest)
}

/// The volume, the incarnation and the digest of the local record's pair in `file`, the whole of a
/// carried registrant file: one registrant line of the owner's form and its line feed. Each word is held
/// to the form its writer prints: a volume's name, an incarnation in decimal digits that is not 0, the
/// `local=` digest in 64 lowercase hexadecimal digits, and `own=` and `holder=` each such a digest or
/// `none`. `None` for every other text.
fn registered(file: &[u8]) -> Option<(&str, u64, &str)> {
    let line = std::str::from_utf8(file).ok()?.strip_suffix('\n')?;
    let mut words = line.strip_prefix(REGISTRANT)?.split(' ');
    let (volume, incarnation) = identity(&mut words)?;
    let digest = words.next()?.strip_prefix("local=")?;
    let own = words.next()?.strip_prefix("own=")?;
    let holder = words.next()?.strip_prefix("holder=")?;
    if words.next().is_some() {
        return None;
    }
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    let digested = |word: &str| word.len() == 64 && word.bytes().all(hex);
    let stated = |word: &str| word == "none" || digested(word);
    (digested(digest) && stated(own) && stated(holder)).then_some((volume, incarnation, digest))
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
/// session, `None` where none is active, the former owner's files where the check is a takeover's, and the
/// read of each of `keys` in order: `read` gives a key's read and the microseconds since the case's start
/// at its end, and is asked for no key behind the first that fails a rule. The words of a read that ended
/// otherwise go to `kept`, which the case writes behind its port's stop.
fn judged(
    (opened, tenure): (Opened, (u64, u32)),
    session: Option<(u64, u32)>,
    former: Option<&Former>,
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
        _ => former.and_then(|former| former.fact(opened, tenure)),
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
    former: Option<&Former>,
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
    judged(accepted, session, former, kept, load.numbers(), |n| {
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
/// the tag, so the tag opens a line behind the words the test harness left on the stream. Where the check
/// was given the former owner's record, the same call writes the `WITHDRAWAL` line behind the result's,
/// with `withdrawal` as its one word.
fn printed(
    out: &mut impl std::io::Write,
    checked: &Checked,
    withdrawal: Option<&str>,
) -> std::io::Result<()> {
    let mut lines = format!("\nRESULT {}\n", result(checked));
    if let Some(label) = withdrawal {
        lines.push_str(&format!("\nWITHDRAWAL {label}\n"));
    }
    out.write_all(lines.as_bytes())?;
    out.flush()
}

/// The most bytes of a carried key file that a case reads.
const KEYS_BYTES: u64 = 64 << 10;
/// The most bytes of a carried open file that `check` reads: an open line of 4,096 bytes and its line
/// feed.
const OPEN_BYTES: u64 = 4_097;
/// The most bytes of a carried supervisor's record that a takeover's `check` reads, 16 MiB: the most of
/// a record's end that the record's own reader takes.
const RECORD_BYTES: u64 = 16 << 20;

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
    let owners: Vec<_> = (peers().into_iter())
        .map(|owner| (owner, OWNER_PORT))
        .collect();
    assert!(
        matches!(owners.len(), 1 | 2),
        "KESTRIKE_PEER names one owner, or the two owner hosts of a pair"
    );
    let former = Former::stated();
    let (mut kept, mut found, mut stopped) = (Vec::new(), None, None);
    // The handler stands across the runner as in `fill`; `check` reads no flag, so a `SIGTERM` ends
    // nothing and the one pass ends by its own bounds, behind the port's stop.
    let ran = under_the_handler(|| {
        served_alone(&mappings, lock, (CLIENT_PORT, &owners), |dataplane| {
            let carried = (who, line.as_ref(), former.as_ref());
            let cell = (&mappings, &owners[..]);
            let kept = (&mut kept, &mut found);
            let (port, proven) = check_the_keys(dataplane, cell, &load, started, carried, kept);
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
        let withdrawal = former.as_ref().and_then(Former::withdrawal);
        printed(&mut std::io::stdout(), found, withdrawal.as_deref())
            .expect("standard output takes the RESULT line");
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

/// Tries `attempt` toward each of `owners` in turn until one gives a result, handing each attempt what the
/// one ahead of it handed back: the walk of `check` over the owners it is given, whose attempt opens a
/// session toward one owner and whose handed state is the port between two sessions. Each attempt is
/// told beside its owner how many owners stand behind it, by its place in `owners` and not by its
/// address: the last attempt is the one told 0. Gives the first
/// result, `None` where no attempt gave one, and what the last attempt handed back.
fn walked<O: Copy, S, T>(
    owners: &[O],
    ahead: S,
    mut attempt: impl FnMut((O, usize), S) -> (Option<T>, S),
) -> (Option<T>, S) {
    let mut handed = ahead;
    for (at, owner) in owners.iter().enumerate() {
        let (found, back) = attempt((*owner, owners.len() - 1 - at), handed);
        handed = back;
        if found.is_some() {
            return (found, handed);
        }
    }
    (None, handed)
}

/// The body of `check` over the bound port. Its clock counts from `started`, the case's start, so the
/// first hit's time holds the bring-up that ran ahead of the body. Given one owner it opens its session
/// over the transport the bring-up built. Given two it takes the port into a burst of its own toward each
/// owner in turn, so a session's one peer is that owner, and reads through the first whose session opens.
/// `carried` is what the case read ahead of its bring-up: the client's principal and key, the open line
/// and, for a takeover's check, the former owner's files. It writes nothing to a standard
/// stream: the close report goes to `kept` and the result to `result`, the case's own, ahead of the
/// last session's hand-back to the port and of the port's stop ([`kept_ahead`]). It hands back the port
/// behind its stop with what that stop gave, which
/// the case reads behind its runner.
fn check_the_keys<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    (mappings, owners): (&Mappings, &[(Ipv4Addr, u16)]),
    load: &Load,
    started: Instant,
    (who, line, former): (
        (u32, [u8; crate::net::KEY_LEN]),
        Option<&OpenLine>,
        Option<&Former>,
    ),
    (kept, result): (&mut Vec<String>, &mut Option<Checked>),
) -> (EnaPort<'e>, Result<(), String>) {
    let Dataplane {
        transport,
        view,
        pools,
        registration,
        ..
    } = dataplane;
    let mut pump = Wall {
        start: started,
        corpus: Corpus::new(),
    };
    let (found, port) = match accepted(line) {
        // Each result stands in the case's place ahead of the hand-back to the port behind it, as ahead
        // of the port's stop: a hand-back that unwinds leaves it there.
        Err(found) => {
            let port = kept_ahead(result, found.clone(), || transport.into_port());
            (found, port)
        }
        Ok(open) => {
            let ahead = (Some(transport), None::<EnaPort<'e>>);
            let no_session = || Checked::failed(Some(open.0.open()), "session", None);
            let (found, (_, port)) = walked(owners, ahead, |(owner, left), (built, port)| {
                let (local, peer) = stations(mappings, CLIENT_PORT, &[owner])
                    .expect("the owner's station, as the bring-up read it");
                let burst = match built {
                    Some(burst) if owners.len() == 1 => burst,
                    built => {
                        let port = built.map(Burst::into_port).or(port);
                        let port = port.expect("the port, between two sessions");
                        over(port, (local, &peer), pools, registration)
                    }
                };
                let releases = Releases::new(4, &mut EngineBudget::new(1 << 24)).unwrap();
                match carried_client(who, view, &releases, Box::default(), burst, &mut pump) {
                    Ok(mut client) => {
                        let found =
                            checked(open, former, &mut client, &mut pump, load, WAIT_US, kept);
                        let (report, burst) = client.close(pump.now_us());
                        kept.push(format!("close {report:?}"));
                        let port = kept_ahead(result, found.clone(), || burst.into_port());
                        (Some(found), (None, Some(port)))
                    }
                    Err((mut burst, cause)) => {
                        kept.push(format!("check: {}", unopened(cause)));
                        if left > 0 {
                            // The reclaim stands ahead of a burst toward the pair's other owner.
                            burst.reclaim();
                        } else {
                            // No owner is left to try: the result stands ahead of the last hand-back.
                            *result = Some(no_session());
                        }
                        (None, (None, Some(burst.into_port())))
                    }
                }
            });
            (
                found.unwrap_or_else(no_session),
                port.expect("the port, behind the last session"),
            )
        }
    };
    kept_ahead(result, found, || {
        let mut port = port;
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

/// A takeover's `check` reads each carried file of the former owner as it reads the serving open file:
/// as a regular file, to the bound of its input, without a wait. A file of its bound's length reads
/// whole and one of a byte more is refused whole, for each of the five inputs: 4,097 bytes for the two
/// open files and the two registrant files and 16 MiB for the record, written here as numbers. A FIFO
/// with no writer at the path reads as no file, at once, under each input's name: a plain read of it
/// waits for a writer, which under `check` holds the case with no `RESULT` line, and a plain read takes
/// a file of any length whole. A path that names nothing reads as no file.
#[test]
fn a_takeover_s_carried_files_are_read_as_bounded_regular_files_without_a_wait() {
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "exercise-carried", 0o700);
    let file = dir.join("carried");
    let names = [
        ("KESTRIKE_FORMER_OPEN_LINE", 4_097),
        ("KESTRIKE_OPEN_LINE", 4_097),
        ("KESTRIKE_FORMER_REGISTRANT", 4_097),
        ("KESTRIKE_REGISTRANT", 4_097),
        ("KESTRIKE_FORMER_RECORD", 16_777_216),
    ];
    for (name, bound) in names {
        let sized = |bytes: u64| {
            let carried = std::fs::File::create(&file).unwrap();
            carried.set_len(bytes).unwrap();
        };
        sized(bound);
        let read = Former::carried(name, &file).map(|bytes| bytes.len());
        assert_eq!(read, usize::try_from(bound).ok(), "{name} at its bound");
        sized(bound + 1);
        let read = Former::carried(name, &file).map(|bytes| bytes.len());
        assert_eq!(read, None, "{name} one byte past its bound");
    }
    let fifo = dir.join("fifo");
    crate::bind::fixture::make_fifo(&fifo);
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = told.send(names.map(|(name, _)| Former::carried(name, &fifo)));
    });
    let read = heard.recv_timeout(Duration::from_secs(5));
    assert_eq!(read, Ok([const { None }; 5]), "a FIFO with no writer");
    let absent = dir.join("absent");
    assert_eq!(Former::carried("KESTRIKE_FORMER_RECORD", &absent), None);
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
        Ok(open) => checked(open, None, client, pump, load, SIM_WAIT_US, &mut Vec::new()),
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
        let found = judged(
            open,
            session,
            None,
            &mut Vec::new(),
            0..reads.len() as u8,
            |n| {
                read += 1;
                reads[usize::from(n)].clone()
            },
        );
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
    printed(&mut out, &refused, None).expect("a writer that takes the line");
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
    printed(&mut out, &passed, None).expect("a writer that takes the line");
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
    assert!(printed(&mut full, &refused, None).is_err());
}

/// A registrant line of the owner's form whose local record's pair has the digest of 64 digits `digit`.
fn registrant_of(digit: char) -> Option<Vec<u8>> {
    registrant_in("vol-0a", digit, 2)
}

/// The hexadecimal digit `steps` behind `digit` in the sixteen, which a fixture's `own=` and `holder=`
/// digests are made of.
fn digit_behind(digit: char, steps: u32) -> char {
    let value = digit.to_digit(16).expect("a hexadecimal digit");
    char::from_digit((value + steps) % 16, 16).expect("a digit of the sixteen")
}

/// A registrant line of the owner's form for `volume` at `incarnation`, whose local record's pair has the
/// digest of 64 digits `digit`. Its `own=` digest is of the digit four behind `digit` in the sixteen and
/// its `holder=` digest of the digit eight behind it: `a` gives `a`, `e` and `2`, and `b` gives `b`, `f`
/// and `3`. So a line's three digests differ, and the lines of `a` and of `b` share none.
fn registrant_in(volume: &str, digit: char, incarnation: u64) -> Option<Vec<u8>> {
    let digits = [digit, digit_behind(digit, 4), digit_behind(digit, 8)];
    registrant_with(volume, incarnation, digits.map(Some))
}

/// A registrant line of the owner's form for `volume` at `incarnation` whose `local=`, `own=` and `holder=`
/// words are, in that order, the digests of 64 digits `digests`, or `none`.
fn registrant_with(volume: &str, incarnation: u64, digests: [Option<char>; 3]) -> Option<Vec<u8>> {
    let [local, own, holder] = digests.map(|digit| match digit {
        Some(digit) => std::iter::repeat_n(digit, 64).collect(),
        None => "none".to_owned(),
    });
    let line = format!(
        "registrant volume={volume} incarnation={incarnation} local={local} own={own} holder={holder}\n"
    );
    Some(line.into_bytes())
}

/// The volume and the incarnation of a carried open file, as [`Former`] holds them.
fn opened_in(volume: &str, incarnation: u64) -> Option<(String, u64)> {
    Some((volume.to_owned(), incarnation))
}

/// The former owner's files of a takeover's check that holds each rule: its last open at tenure 3.4, of
/// the volume `vol-0a` at incarnation 7, and the serving owner's open of that volume at incarnation 2;
/// its registrant line and the serving owner's, each of its own open's volume and incarnation, with two
/// pairs; and no record.
fn former() -> Former {
    Former {
        line: Some(OpenLine::Accepted(Opened::Warm, (3, 4))),
        opens: [opened_in("vol-0a", 7), opened_in("vol-0a", 2)],
        registrants: [registrant_in("vol-0a", 'a', 7), registrant_of('b')],
        record: None,
    }
}

/// A former owner's record: one child that served, with `behind` as the lines behind its `Serving` status.
fn record_of(behind: &str) -> Option<Vec<u8>> {
    let head = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=/bin/owner run\n",
        "status volume=vol-0a incarnation=7 at_us=110 phase=Serving\n",
    );
    Some(format!("{head}{behind}").into_bytes())
}

/// One row of a takeover's table: its name, the serving owner's open with its tenure, the former owner's
/// files, and the rule that fails, `None` where each holds.
type Taken = (
    &'static str,
    (Opened, (u64, u32)),
    Former,
    Option<&'static str>,
);

/// The rules of a takeover's `check`, each over the former owner's files as stated: `ok` is true for a
/// warm or a cold open at a tenure above the former owner's last, with two registrant pairs, whose every
/// key read exact or as a miss, and, where the former owner's record is given, with that record's newest
/// end labeled `deposed` or `rerun` and no start behind it that served. Each row beside the first changes
/// one input and names the rule that then fails with no key read. A check that passed a fresh open, a
/// tenure at or below the former owner's, one pair on both hosts, or a former owner that never ended, ended
/// under another label or served again, fails its row; so does one that took an unread file for a pass.
/// The row of one pair shares the `local=` digest between the two files, whose `own=` and `holder=`
/// digests differ: a check that held either of those two apart in the place of `local=` passes it.
/// A tenure stands above another by its generation first: the row of a later generation at a lower epoch
/// than the former owner's, a serving 4.4 behind a former 3.8, two tenures an owner prints, passes, and
/// a check that compared the two members each by itself fails it.
/// A pass is of one run's files: the two open files name one volume, each registrant file names the
/// volume and the incarnation of its own owner's open file, and a carried record holds a start of the
/// former open's volume and incarnation. Each row that carries a file of another volume or of another
/// run fails the rule of that file, and a check that read no volume and no incarnation of its carried
/// files passes each of those rows.
/// Three comparisons of two numbers are held from both sides. A tenure at the former owner's generation
/// fails at the former owner's epoch and at a lower one, 3.3 under 3.4. The former registrant fails under
/// an incarnation below its open's and under one above it, 6 and 8 beside 7. And the record's one start,
/// of incarnation 7, is no start of a former open of incarnation 6 nor of one of incarnation 8. A check
/// that compared one of the three from one side alone passes the row of the other side.
/// Each rule of one registrant file is held in both places: a file that did not read, one of another run
/// than its open and one of another volume than its open fail `check:one-pair` as the former owner's
/// file and as the serving owner's. A check that held the former file to its open's run alone and the
/// serving file to its open's volume alone passes two of the six.
/// The record's rule judges the newest child of the former open by that child's own end, and fails
/// where a child behind it served: the last four rows. A rule that asked the record for some child of
/// the former open and then took the record's newest end, whichever child's, passes a former child
/// that was stopped, and one with no end, ahead of another child's `rerun`, passes a later child that
/// served and ended, and fails a later child that never served and ended under another label.
#[test]
fn a_takeover_s_check_holds_the_tenure_the_two_pairs_and_the_former_owner_s_end() {
    let above = (Opened::Warm, (3, 6));
    let end =
        |label: &str| format!("end volume=vol-0a incarnation=7 at_us=120 exit=3 label={label}\n");
    let later =
        "start volume=vol-0a incarnation=8 at_us=130 pid=42 started=9 command=/bin/owner run\n";
    let served_again =
        format!("{later}status volume=vol-0a incarnation=8 at_us=140 phase=Serving\n");
    let later_end =
        |label: &str| format!("end volume=vol-0a incarnation=8 at_us=150 exit=3 label={label}\n");
    let recorded = |behind: &str| Former {
        record: record_of(behind),
        ..former()
    };
    let rows: [Taken; 32] = [
        ("each rule holds", above, former(), None),
        ("a cold open", (Opened::Cold, (3, 6)), former(), None),
        (
            "a later generation at a lower epoch",
            (Opened::Warm, (4, 4)),
            Former {
                line: Some(OpenLine::Accepted(Opened::Warm, (3, 8))),
                ..former()
            },
            None,
        ),
        (
            "the next generation's first tenure, fresh",
            (Opened::Fresh, (4, FIRST_EPOCH)),
            former(),
            Some("check:takeover-fresh"),
        ),
        (
            "the former owner's tenure",
            (Opened::Warm, (3, 4)),
            former(),
            Some("check:takeover-tenure"),
        ),
        (
            "an earlier generation",
            (Opened::Warm, (2, 6)),
            former(),
            Some("check:takeover-tenure"),
        ),
        (
            "the former owner's generation at a lower epoch",
            (Opened::Warm, (3, 3)),
            former(),
            Some("check:takeover-tenure"),
        ),
        (
            "a former line that did not read",
            above,
            Former {
                line: None,
                ..former()
            },
            Some("check:former-open-line"),
        ),
        (
            "a former open that was refused",
            above,
            Former {
                line: Some(OpenLine::Refused("restart::Check::Held".to_owned())),
                ..former()
            },
            Some("check:former-open-line"),
        ),
        (
            "one pair on both hosts",
            above,
            Former {
                registrants: [
                    registrant_in("vol-0a", 'a', 7),
                    registrant_with("vol-0a", 2, [Some('a'), Some('f'), Some('3')]),
                ],
                ..former()
            },
            Some("check:one-pair"),
        ),
        (
            "a registrant file that did not read",
            above,
            Former {
                registrants: [registrant_in("vol-0a", 'a', 7), None],
                ..former()
            },
            Some("check:one-pair"),
        ),
        (
            "a former registrant file that did not read",
            above,
            Former {
                registrants: [None, registrant_of('b')],
                ..former()
            },
            Some("check:one-pair"),
        ),
        (
            "two opens that name two volumes",
            above,
            Former {
                opens: [opened_in("vol-0a", 7), opened_in("vol-0b", 2)],
                registrants: [
                    registrant_in("vol-0a", 'a', 7),
                    registrant_in("vol-0b", 'b', 2),
                ],
                ..former()
            },
            Some("check:former-open-line"),
        ),
        (
            "a former open file that names no volume",
            above,
            Former {
                opens: [None, opened_in("vol-0a", 2)],
                ..former()
            },
            Some("check:former-open-line"),
        ),
        (
            "a former registrant of another run than its open",
            above,
            Former {
                registrants: [registrant_in("vol-0a", 'a', 6), registrant_of('b')],
                ..former()
            },
            Some("check:one-pair"),
        ),
        (
            "a former registrant of a later run than its open",
            above,
            Former {
                registrants: [registrant_in("vol-0a", 'a', 8), registrant_of('b')],
                ..former()
            },
            Some("check:one-pair"),
        ),
        (
            "a serving registrant of another volume than its open",
            above,
            Former {
                registrants: [
                    registrant_in("vol-0a", 'a', 7),
                    registrant_in("vol-0b", 'b', 2),
                ],
                ..former()
            },
            Some("check:one-pair"),
        ),
        (
            "a serving registrant of another run than its open",
            above,
            Former {
                registrants: [
                    registrant_in("vol-0a", 'a', 7),
                    registrant_in("vol-0a", 'b', 3),
                ],
                ..former()
            },
            Some("check:one-pair"),
        ),
        (
            "a former registrant of another volume than its open",
            above,
            Former {
                registrants: [registrant_in("vol-0b", 'a', 7), registrant_of('b')],
                ..former()
            },
            Some("check:one-pair"),
        ),
        (
            "a record with no start of the former open's run",
            above,
            Former {
                opens: [opened_in("vol-0a", 6), opened_in("vol-0a", 2)],
                registrants: [registrant_in("vol-0a", 'a', 6), registrant_of('b')],
                ..recorded(&end("deposed"))
            },
            Some("check:former-owner"),
        ),
        (
            "a record whose one start is of an earlier run than the former open's",
            above,
            Former {
                opens: [opened_in("vol-0a", 8), opened_in("vol-0a", 2)],
                registrants: [registrant_in("vol-0a", 'a', 8), registrant_of('b')],
                ..recorded(&end("deposed"))
            },
            Some("check:former-owner"),
        ),
        (
            "a record of another volume",
            above,
            Former {
                record: record_of(&end("deposed")).map(|record| {
                    let text = String::from_utf8(record).expect("text");
                    text.replace("volume=vol-0a", "volume=vol-0b").into_bytes()
                }),
                ..former()
            },
            Some("check:former-owner"),
        ),
        (
            "an end labeled deposed",
            above,
            recorded(&end("deposed")),
            None,
        ),
        ("an end labeled rerun", above, recorded(&end("rerun")), None),
        ("no end", above, recorded(""), Some("check:former-owner")),
        (
            "an end labeled stopped",
            above,
            recorded(&end("stopped")),
            Some("check:former-owner"),
        ),
        (
            "a start behind the end that served",
            above,
            recorded(&format!("{}{served_again}", end("deposed"))),
            Some("check:former-owner"),
        ),
        (
            "a record that did not read",
            above,
            Former {
                record: Some(Vec::new()),
                ..former()
            },
            Some("check:former-owner"),
        ),
        (
            "a former child that was stopped, ahead of another child's rerun",
            above,
            recorded(&format!("{}{later}{}", end("stopped"), later_end("rerun"))),
            Some("check:former-owner"),
        ),
        (
            "a former child with no end, ahead of another child's rerun",
            above,
            recorded(&format!("{later}{}", later_end("rerun"))),
            Some("check:former-owner"),
        ),
        (
            "a later child that served and ended",
            above,
            recorded(&format!(
                "{}{served_again}{}",
                end("deposed"),
                later_end("rerun")
            )),
            Some("check:former-owner"),
        ),
        (
            "a later child that never served",
            above,
            recorded(&format!(
                "{}{later}{}",
                end("deposed"),
                later_end("refused")
            )),
            None,
        ),
    ];
    let reads = [(Read::Miss, 30), (Read::Exact, 70)];
    let mut wrong = Vec::new();
    for (row, open, former, failed) in rows {
        let mut read = 0;
        let found = judged(
            open,
            Some(open.1),
            Some(&former),
            &mut Vec::new(),
            0..2,
            |n| {
                read += 1;
                reads[usize::from(n)].clone()
            },
        );
        let expected = match failed {
            None => (true, open.0.words().to_owned(), Some(70), 2),
            Some(rule) => (false, rule.to_owned(), None, 0),
        };
        let found = (found.ok, found.reason_code, found.first_hit_us, read);
        if found != expected {
            wrong.push((row, found, expected));
        }
    }
    assert!(wrong.is_empty(), "(row, found, expected): {wrong:#?}");
    // The earlier rules stand ahead of a takeover's: other bytes fail at their key.
    let changed = [(Read::Exact, 40), (Read::OtherBytes, 45)];
    let found = judged(
        above,
        Some(above.1),
        Some(&former()),
        &mut Vec::new(),
        0..2,
        |n| changed[usize::from(n)].clone(),
    );
    assert_eq!((found.ok, &*found.reason_code), (false, "check:bytes"));
}

/// The former owner's files reach a takeover's `check` through one lookup of an input's name. With no
/// `KESTRIKE_FORMER_OPEN_LINE` the check is of no takeover. With that input named and its file unread,
/// the check is a takeover's with no former line: it ends at `check:former-open-line` with no key read. A
/// reader that took an unread former file for no takeover passes the check of a takeover whose files
/// were never carried.
/// A second lookup gives a former open line that reads and two registrant files that differ in their
/// incarnation and in each digest: the reader gives each open and each registrant in its own place, the
/// former owner's first, and the check passes over them. A reader that gave the two registrant files, or
/// the two opens, in each other's places fails the comparison and `check:one-pair`.
/// With `KESTRIKE_FORMER_RECORD` named and its file unread, the reader gives a record with no bytes,
/// which fails `check:former-owner`: a reader that took such a record for an input that is unset would
/// hold nothing of the former owner's end.
#[test]
fn an_unread_former_open_file_is_a_takeover_s_and_ends_at_its_rule_with_no_key_read() {
    let registrant = registrant_of('a');
    let unset = |_: &str| None;
    assert_eq!(Former::read(&unset), None);
    let serving = b"open volume=vol-0a incarnation=2 opened warm tenure=3.6\n".to_vec();
    let unread = |name: &str| match name {
        "KESTRIKE_FORMER_OPEN_LINE" => Some(None),
        "KESTRIKE_OPEN_LINE" => Some(Some(serving.clone())),
        "KESTRIKE_FORMER_REGISTRANT" | "KESTRIKE_REGISTRANT" => Some(registrant.clone()),
        _ => None,
    };
    let former = Former::read(&unread).expect("a takeover's files");
    assert_eq!((&former.line, &former.record), (&None, &None));
    assert_eq!(former.opens, [None, opened_in("vol-0a", 2)]);
    for other in [
        &b"registrant volume=vol-0a incarnation=2 local=0a\n"[..],
        b"open volume=0a incarnation=2 opened warm tenure=3.6\n",
        b"open volume=vol-0a incarnation=0 opened warm tenure=3.6\n",
        b"open volume=vol-0a\n",
        b"",
    ] {
        assert_eq!(
            opened_as(other),
            None,
            "{:?}",
            String::from_utf8_lossy(other)
        );
    }
    let above = (Opened::Warm, (3, 6));
    let found = judged(
        above,
        Some(above.1),
        Some(&former),
        &mut Vec::new(),
        0..2,
        |_| panic!("no key is read behind a former line that did not read"),
    );
    assert_eq!(
        (found.ok, &*found.reason_code),
        (false, "check:former-open-line")
    );
    // A second lookup, whose every file reads: the former owner's files stand in their own places, and
    // the check passes over them.
    let was = b"open volume=vol-0a incarnation=7 opened warm tenure=3.4\n".to_vec();
    let named = |record: Option<Option<Vec<u8>>>| {
        let (was, serving) = (was.clone(), serving.clone());
        move |name: &str| match name {
            "KESTRIKE_FORMER_OPEN_LINE" => Some(Some(was.clone())),
            "KESTRIKE_OPEN_LINE" => Some(Some(serving.clone())),
            "KESTRIKE_FORMER_REGISTRANT" => Some(registrant_in("vol-0a", 'a', 7)),
            "KESTRIKE_REGISTRANT" => Some(registrant_in("vol-0a", 'b', 2)),
            "KESTRIKE_FORMER_RECORD" => record.clone(),
            _ => None,
        }
    };
    let carried = Former::read(&named(None)).expect("a takeover's files");
    let placed = Former {
        line: Some(OpenLine::Accepted(Opened::Warm, (3, 4))),
        opens: [opened_in("vol-0a", 7), opened_in("vol-0a", 2)],
        registrants: [
            registrant_in("vol-0a", 'a', 7),
            registrant_in("vol-0a", 'b', 2),
        ],
        record: None,
    };
    assert_eq!(carried, placed);
    let reads = [(Read::Exact, 30), (Read::Exact, 70)];
    let judge = |former: &Former| {
        let found = judged(
            above,
            Some(above.1),
            Some(former),
            &mut Vec::new(),
            0..2,
            |n| reads[usize::from(n)].clone(),
        );
        (found.ok, found.reason_code)
    };
    assert_eq!(judge(&carried), (true, "opened warm".to_owned()));
    // The same lookup with the former owner's record named and unread: the record is a takeover's with no
    // bytes, which fails its rule.
    let unrecorded = Former::read(&named(Some(None))).expect("a takeover's files");
    let empty = Former {
        record: Some(Vec::new()),
        ..placed
    };
    assert_eq!(unrecorded, empty);
    assert_eq!(judge(&unrecorded), (false, "check:former-owner".to_owned()));
}

/// The walk of `check` over the owners it is given: the second owner is tried behind a first that opens
/// no session, with what the first attempt handed back; no owner is tried behind one that gave a result;
/// and where none gives one the walk ends with no result and the last hand-back. A walk that stopped at
/// the first owner, as a check of one owner does, fails the first row, and one that tried every owner
/// whatever the first gave fails the second. Each attempt is told how many owners stand behind it, 1
/// and then 0, by its place: over one owner named twice the second attempt is still the one told 0,
/// behind which `check` keeps its result and reclaims nothing. A walk that told an attempt its place by
/// its owner's address fails that row.
#[test]
fn a_check_tries_the_pair_s_second_owner_behind_a_first_that_opens_no_session() {
    let rows = [
        ("the second owner opens", 'b', (Some('b'), 2), "ab"),
        ("the first owner opens", 'a', (Some('a'), 1), "a"),
        ("no owner opens", 'c', (None, 2), "ab"),
    ];
    for (row, opens, ended, order) in rows {
        let (mut tried, mut behind) = (String::new(), Vec::new());
        let found = walked(&['a', 'b'], 0, |(owner, left), handed| {
            tried.push(owner);
            behind.push(left);
            ((owner == opens).then_some(owner), handed + 1)
        });
        assert_eq!((found, tried.as_str()), (ended, order), "{row}");
        assert_eq!(behind, [1, 0][..order.len()], "{row}");
    }
    let mut behind = Vec::new();
    let twice = walked(&['a', 'a'], (), |(_, left), ()| {
        behind.push(left);
        (None::<char>, ())
    });
    assert_eq!(
        (twice.0, behind),
        (None, vec![1, 0]),
        "one owner named twice"
    );
}

/// The digest of a registrant file is the `local=` word of its one line: a file with no line feed, a line
/// of another tag, a digest of another length or with an uppercase digit, and the word `none` give none.
/// The line's other four words are held to their writer's forms: `own=` and `holder=` each read as a
/// digest or as `none`, and a volume that is no volume's name, an incarnation of 0, one with a sign or
/// no digit, and an `own=` or a `holder=` of any other text give none. A reader that held the `local=`
/// digest alone takes each of those seven for a pair.
/// The fixture's three digests differ, of the digits `7`, `b` and `f`, and the line gives the `local=`
/// digest with both other words, with either one alone and with neither: a reader that gave the `own=` or
/// the `holder=` word in the place of `local=` gives another digest for the fixture's line.
#[test]
fn a_registrant_file_gives_the_digest_of_its_local_pair_or_none() {
    let line = registrant_of('7').expect("a line");
    let digest = "7".repeat(64);
    let (own, holder) = ("b".repeat(64), "f".repeat(64));
    assert_eq!(local_pair(&line), Some(&*digest));
    let text = String::from_utf8(line.clone()).expect("text");
    let listed = format!("own={own} holder={holder}");
    for other in [
        format!("own=none holder={holder}"),
        format!("own={own} holder=none"),
        "own=none holder=none".to_owned(),
    ] {
        let unlisted = text.replacen(&listed, &other, 1);
        assert_ne!(unlisted, text, "the fixture's line holds both words");
        assert_eq!(local_pair(unlisted.as_bytes()), Some(&*digest), "{other}");
    }
    let unread = [
        text.trim_end().to_owned(),
        text.replacen("registrant ", "open ", 1),
        text.replacen(&digest, &digest[1..], 1),
        text.replacen(&digest, &format!("A{}", &digest[1..]), 1),
        text.replacen(&digest, "none", 1),
        format!("{text}{text}"),
        String::new(),
        text.replacen("volume=vol-0a", "volume=0a", 1),
        text.replacen("incarnation=2", "incarnation=0", 1),
        text.replacen("incarnation=2", "incarnation=+2", 1),
        text.replacen("incarnation=2", "incarnation=", 1),
        text.replacen(&format!("own={own}"), "own=", 1),
        text.replacen(&format!("own={own}"), "own=some", 1),
        text.replacen(&format!("holder={holder}"), "holder=7", 1),
    ];
    for text in unread {
        assert_eq!(local_pair(text.as_bytes()), None, "{text:?}");
    }
}

/// Where `check` is given the former owner's record it prints, behind the `RESULT` line and in the same
/// write, one `WITHDRAWAL` line with the label of the last tenure that withdrew ahead of the record's
/// newest end, or `none`; the result keeps its six members. A check with no record prints the `RESULT`
/// line alone. A check that put the label into the result's object adds a seventh member, and one that
/// printed the label of a tenure behind the end names another word.
#[test]
fn the_withdrawal_s_line_stands_behind_the_result_s_and_the_result_keeps_its_six_members() {
    let withdrew = concat!(
        "status volume=vol-0a incarnation=7 at_us=115 phase=Withdrawn withdrawal=Conflict\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=3 label=deposed\n",
        "start volume=vol-0a incarnation=8 at_us=130 pid=42 started=9 command=/bin/owner run\n",
        "status volume=vol-0a incarnation=8 at_us=140 phase=Withdrawn withdrawal=PreemptAborted\n",
    );
    let labeled = Former {
        record: record_of(withdrew),
        ..former()
    };
    assert_eq!(labeled.withdrawal().as_deref(), Some("Conflict"));
    let unlabeled = Former {
        record: record_of("end volume=vol-0a incarnation=7 at_us=120 exit=3 label=rerun\n"),
        ..former()
    };
    assert_eq!(unlabeled.withdrawal().as_deref(), Some("none"));
    assert_eq!(former().withdrawal(), None);
    let passed = Checked {
        ok: true,
        open: Some("warm"),
        reason_code: "opened warm".to_owned(),
        first_hit_us: Some(70_000),
    };
    let result = concat!(
        "\nRESULT {\"first_hit_ms\":70,\"format_version\":null,\"ok\":true,\"open\":\"warm\",",
        "\"reason_code\":\"opened warm\",\"refill_s\":null}\n",
    );
    let mut out = Vec::new();
    printed(&mut out, &passed, Some("Conflict")).expect("a writer that takes the lines");
    let lines = format!("{result}\nWITHDRAWAL Conflict\n");
    assert_eq!(String::from_utf8(out).expect("text"), lines);
    let mut out = Vec::new();
    printed(&mut out, &passed, None).expect("a writer that takes the line");
    assert_eq!(String::from_utf8(out).expect("text"), result);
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
    let (status, out, _) = ran_both(program, words);
    (status, out)
}

/// [`ran`], with the command's standard error beside its standard output: the case's own standard error
/// takes it as well.
fn ran_both(program: &str, words: &[&str]) -> (Option<i32>, String, String) {
    let mut command = std::process::Command::new(program);
    let output = crate::bind::fixture::output_quiet(command.args(words));
    let output = output.unwrap_or_else(|error| panic!("{program} starts: {error}"));
    let errors = String::from_utf8_lossy(&output.stderr).into_owned();
    eprint!("{errors}");
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    (output.status.code(), out, errors)
}

/// The opening of the readiness line of an owner that its supervisor started and that serves, which
/// the hardware manifest names as the `ready` of the two supervised profiles' role.
const OWNER_SERVING: &str = "owner supervised and serving";

/// The opening of the readiness line of the standby's case of a takeover, which the hardware manifest
/// names as the `ready` of the role `standby`.
const STANDBY_WAITING: &str = "standby supervised and waiting";

/// The word by which the hardware lane names a case the file of its readiness lines: a path at
/// which nothing stands when the case starts. From the turn in which an entry stands there the lane
/// takes a role's readiness from a whole line of that file, and from no stream.
const READY_FILE: &str = "KESTRIKE_HARDWARE_READY";

/// Lays the file of a case's readiness lines where the lane names one ([`READY_FILE`], as `word`
/// gives it): a new regular file at that path, which the case makes ahead of the first program it
/// starts, so that no line of a started program stands where the lane reads a role's readiness.
/// The open makes the file and follows no entry that stands at the path. Gives the open file, to
/// which [`ready_said`] alone writes, and `None` where the word is not set: the case then prints its
/// readiness to its stream alone, as a case that the lane names no file does.
///
/// # Errors
///
/// The line of a file that is not made, by the word's name: an entry stands at the path, or the
/// path does not take a file.
fn ready_laid(word: &dyn Fn(&str) -> Option<String>) -> Result<Option<std::fs::File>, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let Some(path) = word(READY_FILE) else {
        return Ok(None);
    };
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create_new(true).mode(0o644);
    let laid = options.open(&path);
    let laid = laid.map_err(|error| {
        format!("{READY_FILE}={path}: the file of the readiness lines is not made: {error}")
    })?;
    Ok(Some(laid))
}

/// Says `line`, a line that the hardware manifest gives the case's role as its readiness: writes it
/// whole, with its line feed, by one write into the file that [`ready_laid`] laid, where the lane
/// named one, and prints it to the case's stream as a case prints each of its lines. Every other
/// line of a case, a line that a started program wrote and that the case passes on among them,
/// goes to the stream alone.
///
/// # Panics
///
/// Where the write into the file fails, ahead of the print: the lane reads that file alone, so a
/// role whose line the file lacks is not ready.
fn ready_said(laid: Option<&std::fs::File>, line: &str) {
    use std::io::Write;
    if let Some(mut laid) = laid {
        let written = laid.write_all(format!("{line}\n").as_bytes());
        written.unwrap_or_else(|error| panic!("the file of the readiness lines: {error}: {line}"));
    }
    eprintln!("{line}");
}

/// The line of a default build that refused.
const DEFAULT_REFUSED: &str = "observe: default-build status 2 and nothing on standard output";

/// The opening of the line of a bind that `start` reports at status 0.
const BOUND: &str = "observe: bind status=0 ";

/// The opening of the line of a kill's note, as the owner program's `kill` prints it.
const KILL_NOTED: &str = "observe: kill volume=";

/// The opening of the line of a restart behind a kill, as `supervised-restart` prints it.
const RESTARTED: &str = "observe: supervised-restart volume=";

/// The opening of the line of a nomination that ran to a child that serves, as `nominate` prints it.
const NOMINATED: &str = "observe: nominate volume=";

/// The line of a release that is witnessed ([`release_witnessed`]).
const RELEASED: &str = "observe: release status 0 with the verdict released and no mappings file";

/// The opening of the line of a release that the mark of the running boot refused ([`Kept::lines`]).
const RELEASE_REFUSED: &str = "observe: release refused under the mark of the running boot ";

/// The opening of the line of a check that shows exclusive use ([`Exclusive::shown`]).
const EXCLUSIVE: &str = "observe: exclusive use: ";

/// The opening of the line of a check that shows no state that is retained ([`Retained::shown`]).
const UNRETAINED: &str = "observe: retained state: none: ";

/// The opening of the line of a kill's reservation ([`reserved_ahead`]).
const RESERVED: &str = "observe: exclusive use reserved: ";

/// The opening of the line of a reservation that ended ([`exclusive_ended`]).
const RESERVATION_ENDED: &str = "observe: exclusive use ended: ";

/// The opening of the line of a reservation that stays to the host's boot ([`kept_lines`]).
const RESERVATION_KEPT: &str = "observe: exclusive use kept to the host's boot: ";

/// The openings of the three lines that the owner program's `nominate` writes on each run ahead of
/// its first write, which reach the standard error of the standby's case with the command's own and
/// which the hardware manifest names as witnesses of that case. The owner program's cases hold the
/// lines themselves.
const NOMINATE_STATED: [&str; 3] = [
    "kestrike-owner: nominate: the premise of this run: ",
    "kestrike-owner: nominate: the limit of this run: ",
    "kestrike-owner: nominate: what starts the takeover of this run: ",
];

/// The lines of one of this module's four hardware cases, named by its profile and its role, that a
/// matcher of the hardware manifest names for it, the role's `ready` or a witness of the case, each as
/// the code prints it, whole or by its opening. Every place that prints one takes it from its
/// constant, or takes a line of a program's output that it held to one of these ([`witnessed`]), and
/// the case that reads the manifest holds each matcher of a case to an opening of one of that case's
/// own lines ([`unprinted`]): a line that moved here, or a matcher that moved there, fails that
/// case, where it would start no role and credit no case on a host. No line for a case that the
/// module does not hold.
fn matched(profile: &str, role: &str) -> Vec<&'static str> {
    let kill = [BOUND, OWNER_SERVING, EXCLUSIVE, UNRETAINED, RESERVED];
    match (profile, role) {
        ("owner-supervised", "owner") => {
            vec![DEFAULT_REFUSED, BOUND, OWNER_SERVING, RELEASED]
        }
        ("owner-supervised-sigkill", "owner") => {
            let behind = [KILL_NOTED, RESTARTED, RELEASED, RESERVATION_ENDED];
            kill.into_iter().chain(behind).collect()
        }
        ("owner-standby-takeover", "owner") => {
            let behind = [OWNER_KILLED, RELEASED, RELEASE_REFUSED, RESERVATION_KEPT];
            kill.into_iter().chain(behind).collect()
        }
        ("owner-standby-takeover", "standby") => {
            let own = [BOUND, STANDBY_WAITING, NOMINATED, RELEASED];
            own.into_iter().chain(NOMINATE_STATED).collect()
        }
        _ => Vec::new(),
    }
}

/// The first of `witnesses`, the matchers of one case behind the test harness's own line, that the
/// case does not print: an empty matcher, which opens every line and so holds nothing, or one that
/// opens none of `own`, the case's own lines ([`matched`]). `None` where each matcher opens a line of
/// its case.
fn unprinted<'w>(witnesses: &[&'w str], own: &[&str]) -> Option<&'w str> {
    let printed = |witness: &str| own.iter().any(|line| line.starts_with(witness));
    let mut witnesses = witnesses.iter().copied();
    witnesses.find(|witness| witness.is_empty() || !printed(witness))
}

/// Whether `line`, a line of a program's standard output, opens as the witness `opening` names it
/// behind `observe: `, where a case prints it. A line that a case takes from an output is held to its
/// witness here, so the line it prints opens as the manifest's matcher does.
fn witnessed(opening: &str, line: &str) -> bool {
    let named = opening.strip_prefix("observe: ");
    named.is_some_and(|named| line.starts_with(named))
}

/// The report of `start` on a bind command that ended at status 0, the first line of `out`, the word's
/// standard output; `None` where the bind's status reads otherwise or the line is not the first.
fn bound(out: &str) -> Option<&str> {
    let line = out.lines().next().filter(|line| witnessed(BOUND, line));
    line.filter(|line| line.starts_with("bind status=0 line="))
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
    let witnesses = witnessed(KILL_NOTED, note) && witnessed(RESTARTED, restart);
    (one && witnesses).then_some((note, restart))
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
    /// Behind a last look inside its minute, it kills the serving child and reads the restart.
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

/// What the supervisor's record and the mark of the boot show of the starts behind the kill of the second
/// owner-side case ([`followed`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Followed {
    /// Nothing is decided: the case looks again.
    Pending,
    /// The first child behind the killed one ended at status 10 and the mark is not read: it is read
    /// now, behind that child's `end` line, once.
    Mark,
    /// A child behind the killed one serves: the case goes on, with this line and that child's
    /// incarnation.
    Serves(String, u64),
    /// The cycle is not met: the unit's stop is asked, with this line.
    Unmet(String),
}

/// Whether the child `run` serves now: the record holds no `end` line of it and no custody line, the
/// phase of its last status reads `Serving`, and its process runs, as `running` reads it. A child
/// that printed a custody line keeps its devices and serves nothing, whatever status follows it.
fn serves_now(
    run: &crate::bind::supervise::Run,
    running: &dyn Fn(&crate::bind::supervise::Run) -> bool,
) -> bool {
    let serving = run.phase == Some(crate::failover::report::Phase::Serving);
    run.end.is_none() && !run.custody && serving && running(run)
}

/// The phase that the child `run` reads behind a service that it left with no end: it reached
/// `Serving`, the phase of its last status is another, and the record holds no `end` line of it.
fn left_service(run: &crate::bind::supervise::Run) -> Option<crate::failover::report::Phase> {
    let other =
        |phase: &crate::failover::report::Phase| *phase != crate::failover::report::Phase::Serving;
    let left = run.end.is_none() && run.serving_us.is_some();
    run.phase.filter(|phase| left && other(phase))
}

/// Judges the starts behind the kill of the child that the readiness line `serving` names, from `runs`,
/// the children of the supervisor's record in its order, and `mark`, the one reading of the mark of the
/// running boot behind the `end` line of the first child behind the killed one: `Some(true)` where it
/// stands, `Some(false)` where the state directory holds no mark, `None` inside where the reading failed
/// or the mark is no mark of the running boot, and `None` outside while it is not made. `iommu` is the
/// host's read of its IOMMU class, as the look ahead of the signal read it, and `running` whether a
/// child's process runs. A child serves only while it serves now ([`serves_now`]): the record holds
/// no `end` line of it, its last status reads `Serving`, and its process runs. A successor that
/// serves is taken only as the record's last child and as a child of the killed one's volume: an
/// incarnation counts inside one volume, and a child that serves with a start behind it is one that
/// the record shows with no end where its supervisor started the next. A child that reached
/// `Serving`, reads another phase and has no `end` line left its service: the cycle is not met, at
/// the second child and at the third.
///
/// - The first child behind the killed one serves: the case goes on.
/// - It ended at status 10 and no mark stood at the read, on a host whose IOMMU class lists no unit:
///   the read holds that end and no mark, which a proof that passed and lifted the mark leaves. The child behind it decides: it serves, and the case goes on; it ended,
///   with or without a service, and the cycle is not met. On a host whose class lists a unit or did not
///   read, no owner lays a mark and no start proves under one: the cycle is not met, with the class.
/// - It ended at status 10 and the mark stands, or the mark did not read: its proof was refused, or is
///   not shown to have passed. The cycle is not met.
/// - It ended by any other end, behind a service or with none: the cycle is not met.
///
/// A start that stands behind a start that was turned down, which is a child behind the second or the
/// third of those and a fourth child behind the first one's proof, is named in the line: the
/// supervisor's backoff let it begin ahead of the case's stop. A record that holds no child of the
/// readiness line, a child behind one that has no `end` line, and a child of another volume behind
/// the killed one are no cycle either.
fn followed(
    runs: &[crate::bind::supervise::Run],
    serving: &str,
    mark: Option<Option<bool>>,
    iommu: Option<bool>,
    running: &dyn Fn(&crate::bind::supervise::Run) -> bool,
) -> Followed {
    use crate::bind::supervise::{Run, Waited};
    let named = |key: &str| (serving.split_whitespace()).find_map(|word| word.strip_prefix(key));
    let killed = |run: &Run| {
        named("volume=") == Some(run.start.volume.as_str())
            && named("incarnation=") == Some(run.start.incarnation.get().to_string().as_str())
    };
    let unmet = |what: String, behind: &[Run]| {
        let behind = behind.first().map(|run| {
            let number = run.start.incarnation.get();
            format!("; a start stands behind the start that was turned down, incarnation={number}")
        });
        let behind = behind.unwrap_or_default();
        Followed::Unmet(format!(
            "observe: restart: the cycle is not met: {what}{behind}"
        ))
    };
    let Some(at) = runs.iter().position(killed) else {
        let what = "the supervisor's record holds no child of the readiness line";
        return unmet(what.to_owned(), &[]);
    };
    let Some((second, rest)) = runs[at + 1..].split_first() else {
        return Followed::Pending;
    };
    let number = second.start.incarnation.get();
    let ended = |run: &Run| run.end.as_ref().map(|end| end.waited);
    let serves = |run: &Run| serves_now(run, running);
    let left = |run: &Run| {
        left_service(run)
            .map(|phase| format!("left its service with no end: its phase reads {phase:?}"))
    };
    // An incarnation counts inside one volume: a child behind the killed one is its successor only
    // on the victim's volume.
    let strange = |run: &Run| {
        let volume = run.start.volume.as_str();
        (named("volume=") != Some(volume)).then(|| {
            format!("is a child of another volume than the readiness line's, volume={volume}")
        })
    };
    let second_line = format!("the start behind the kill, incarnation={number}");
    if let Some(strange) = strange(second) {
        return unmet(format!("{second_line}, {strange}"), rest);
    }
    // A successor that serves is the record's last child: one with a start behind it has no end
    // line, and the look below names it so.
    if serves(second) && rest.is_empty() {
        let line = format!("observe: restart: {second_line}, serves");
        return Followed::Serves(line, number);
    }
    if let Some(left) = left(second) {
        return unmet(format!("{second_line}, {left}"), rest);
    }
    let proved = match (ended(second), mark) {
        (None, _) if rest.is_empty() => return Followed::Pending,
        (None, _) => {
            return unmet(
                format!("{second_line}, has no end line and a start stands behind it"),
                &[],
            );
        }
        (Some(end), _) if second.serving_us.is_some() => {
            return unmet(format!("{second_line}, served and ended at {end}"), rest);
        }
        (Some(Waited::Exit(10)), None) => return Followed::Mark,
        (Some(Waited::Exit(10)), Some(Some(false))) => match iommu {
            Some(false) => {
                format!("{second_line}, ended at exit=10 and no mark stood at the read")
            }
            class => {
                let class = ["unread", "present"][usize::from(class == Some(true))];
                let what = format!(
                    "ended at exit=10 and no mark stood at the read, on a host whose IOMMU class \
                     reads {class}: a proof under the mark is a host with no IOMMU's alone"
                );
                return unmet(format!("{second_line}, {what}"), rest);
            }
        },
        (Some(Waited::Exit(10)), Some(Some(true))) => {
            let what =
                "ended at exit=10 beside the mark of the running boot: its proof was refused";
            return unmet(format!("{second_line}, {what}"), rest);
        }
        (Some(Waited::Exit(10)), Some(None)) => {
            let what = "ended at exit=10 and the mark of the boot did not read: its proof is not \
                        shown to have passed";
            return unmet(format!("{second_line}, {what}"), rest);
        }
        (Some(other), _) => {
            return unmet(
                format!("{second_line}, ended at {other} with no service"),
                rest,
            );
        }
    };
    let Some((third, more)) = rest.split_first() else {
        return Followed::Pending;
    };
    let number = third.start.incarnation.get();
    let third_line = format!("the start behind it, incarnation={number}");
    if let Some(strange) = strange(third) {
        return unmet(format!("{proved}; {third_line}, {strange}"), more);
    }
    if serves(third) && more.is_empty() {
        let line = format!("observe: restart: {proved}; {third_line}, serves");
        return Followed::Serves(line, number);
    }
    if let Some(left) = left(third) {
        return unmet(format!("{proved}; {third_line}, {left}"), more);
    }
    match ended(third) {
        None if more.is_empty() => Followed::Pending,
        None => unmet(
            format!("{proved}; {third_line}, has no end line and a start stands behind it"),
            &[],
        ),
        Some(end) if third.serving_us.is_some() => unmet(
            format!("{proved}; {third_line}, served and ended at {end}"),
            more,
        ),
        Some(end) => unmet(
            format!("{proved}; {third_line}, ended at {end} with no service"),
            more,
        ),
    }
}

/// What a follower of the starts behind a kill reads of its host beside the supervisor's record.
struct Follower<'f> {
    /// The host's read of its IOMMU class, as the look ahead of the signal read it.
    iommu: Option<bool>,
    /// Whether the process of a child of the record runs.
    running: &'f dyn Fn(&crate::bind::supervise::Run) -> bool,
    /// The mark of the running boot as [`followed`] takes it.
    marked: &'f mut dyn FnMut() -> Option<bool>,
    /// Asks the unit's stop through the owner program's `stop` and gives its status.
    stop: &'f mut dyn FnMut() -> Option<i32>,
    /// The seconds since the follower began, on the host's clock.
    elapsed: &'f mut dyn FnMut() -> u64,
    /// Waits between two looks at the record.
    pause: &'f mut dyn FnMut(),
}

/// The most seconds that a kill form follows the starts behind its kill: behind them the cycle is not
/// met. With the most that the owner program's `stop` waits for its unit, 310 s, the bound stands
/// inside what the kill row's deadline leaves behind the minute, which the budget case holds.
const FOLLOW_SECONDS: u64 = 480;

/// Follows the starts behind the kill of the second owner-side case until [`followed`] decides, and gives
/// the lines of the run's record with the incarnation of the child that serves: `recorded` reads the
/// children of the supervisor's record, `None` where it did not read, and `host` gives the follower's
/// other reads and acts. The mark is read once, behind a record that holds the `end` line of the first
/// child behind the killed one. Where the cycle is not met it asks the stop once, sends no signal, and
/// reads the record once more behind the stop, so that a start which began ahead of the stop is named.
/// A wait that lasts [`FOLLOW_SECONDS`] with nothing decided is a cycle that is not met. Its line, and
/// the line of a record that did not read, stand as they are behind the stop: the stop itself gives
/// the awaited child an end, which is no cause of the cycle's end.
///
/// # Errors
///
/// The lines of a cycle that is not met, the last of them the line of its failure.
fn restart_followed(
    serving: &str,
    recorded: &mut dyn FnMut() -> Option<Vec<crate::bind::supervise::Run>>,
    host: Follower<'_>,
) -> Result<(Vec<String>, u64), Vec<String>> {
    let unread = || {
        let what = "the supervisor's record does not read";
        Followed::Unmet(format!("observe: restart: the cycle is not met: {what}"))
    };
    let judge = |runs: Vec<crate::bind::supervise::Run>, mark| {
        followed(&runs, serving, mark, host.iommu, host.running)
    };
    let mut mark = None;
    let mut lines = Vec::new();
    loop {
        let runs = recorded();
        let read = runs.is_some();
        // The line of the cycle's end, and whether it stands as it is behind the stop.
        let (line, kept) = match runs.map_or_else(unread, |runs| judge(runs, mark)) {
            Followed::Pending if (host.elapsed)() < FOLLOW_SECONDS => {
                (host.pause)();
                continue;
            }
            Followed::Pending => {
                let what = format!(
                    "the starts behind the kill gave no child that serves and no end inside \
                     {FOLLOW_SECONDS} s"
                );
                let line = format!("observe: restart: the cycle is not met: {what}");
                (line, true)
            }
            Followed::Mark => {
                let read = (host.marked)();
                let word = match read {
                    Some(false) => "absent",
                    Some(true) => "stands",
                    None => "unread",
                };
                lines.push(row("RUN", &["mark", "2", word]));
                mark = Some(read);
                continue;
            }
            Followed::Serves(line, incarnation) => {
                lines.push(line);
                return Ok((lines, incarnation));
            }
            Followed::Unmet(line) => (line, !read),
        };
        let status = (host.stop)();
        let line = match recorded().map(|runs| judge(runs, mark)) {
            Some(Followed::Unmet(behind)) if !kept => behind,
            _ => line,
        };
        lines.push(format!("{line}; {}", stop_asked(status)));
        return Err(lines);
    }
}

/// The child that `serving` names, a readiness line `start volume=V incarnation=N ...`: its volume
/// and its incarnation. `None` for a line that lacks one of the two or whose incarnation is no number.
fn line_child(serving: &str) -> Option<(&str, u64)> {
    let named = |key: &str| (serving.split_whitespace()).find_map(|word| word.strip_prefix(key));
    named("volume=").zip(named("incarnation=").and_then(|number| number.parse().ok()))
}

/// Holds `runs`, the children of the supervisor's record, to one child, the one of `child`, a
/// readiness line's volume and incarnation.
///
/// # Errors
///
/// The words of a record that holds another child than that one, or more than one, with the count.
fn sole_recorded(
    runs: &[crate::bind::supervise::Run],
    (volume, incarnation): (&str, u64),
) -> Result<(), String> {
    match runs {
        [only]
            if (only.start.volume.as_str(), only.start.incarnation.get())
                == (volume, incarnation) =>
        {
            Ok(())
        }
        runs => Err(format!(
            "the supervisor's record holds another child than the one of the readiness line, or more \
             than one ({})",
            runs.len()
        )),
    }
}

/// The one child of `runs`, the supervisor's record as it read, where the record holds the child
/// of `serving`, the readiness line, and no other, as a kill form's look holds it ahead of its kill
/// ([`Retained::shown`]). `start` gives the newest child that serves, whichever it is, and the
/// supervisor follows each end but two with a next start, so a record of more than one child is a
/// run whose first child ended, one that was turned down at its attach among them: no release
/// follows such a run as the release of the plain one.
///
/// # Errors
///
/// The line `release skipped: ...` with what the look found: a record that did not read, with the
/// read's error; a readiness line that names no child; and a record that holds another child than
/// the line's, or more than one.
fn sole_served(
    runs: std::io::Result<Vec<crate::bind::supervise::Run>>,
    serving: &str,
) -> Result<crate::bind::supervise::Run, String> {
    let skipped = |why: String| format!("release skipped: {why}");
    let mut runs =
        runs.map_err(|unread| skipped(format!("the supervisor's record does not read: {unread}")))?;
    let child = line_child(serving);
    let child = child.ok_or_else(|| skipped("the readiness line names no child".to_owned()))?;
    sole_recorded(&runs, child).map_err(skipped)?;
    // The record holds that one child, by the look above.
    Ok(runs.swap_remove(0))
}

/// The look of the form with no signal ahead of its stop and its release: the supervisor's record
/// holds the readiness line's child alone ([`sole_served`]), and that child serves now
/// ([`serves_now`], `running` being the read of whether its process runs). A sole child that parked,
/// that left its service or that ended by itself, at status 0 among its ends, is no child that the
/// case's stop ends: the stop of a unit whose child is gone ends at status 0 all the same, and the
/// look behind it reads such an end as the stop's.
///
/// # Errors
///
/// The line `release skipped: ...` with what the look found: each line of [`sole_served`], and what
/// the record holds of a child that does not serve now: its end, its custody line, the phase behind
/// its service, or a process that is not shown to run.
fn release_ahead(
    runs: std::io::Result<Vec<crate::bind::supervise::Run>>,
    serving: &str,
    running: &dyn Fn(&crate::bind::supervise::Run) -> bool,
) -> Result<(), String> {
    let only = sole_served(runs, serving)?;
    if serves_now(&only, running) {
        return Ok(());
    }
    let what = match (only.end.as_ref(), only.custody, left_service(&only)) {
        (Some(end), ..) => format!("ended at {} ahead of the case's stop", end.waited),
        (None, true, _) => {
            "keeps its custody and serves nothing ahead of the case's stop".to_owned()
        }
        (None, false, Some(phase)) => format!(
            "left its service with no end ahead of the case's stop: its phase reads {phase:?}"
        ),
        (None, false, None) => {
            "is not shown to serve and to run ahead of the case's stop".to_owned()
        }
    };
    Err(format!(
        "release skipped: the child of the readiness line {what}: {serving}"
    ))
}

/// The look of the form with no signal behind its stop at status 0 and ahead of its release:
/// `runs`, the supervisor's record read whole once more, holds one child, the one of `serving`,
/// the readiness line, and that child ended at status 0, as a child that the stop ended does.
/// Between the look ahead of the stop ([`release_ahead`]) and the stop the supervisor can follow
/// the child's end with a next start: a start behind the child is a second child of the record,
/// and a child that ended otherwise than at status 0 was not ended by the stop.
///
/// # Errors
///
/// The line `release skipped: ...` with what the look found: each line of [`sole_served`], and
/// the line's child with no end or with another end than the exit at status 0.
fn release_behind(
    runs: std::io::Result<Vec<crate::bind::supervise::Run>>,
    serving: &str,
) -> Result<(), String> {
    use crate::bind::supervise::Waited;
    let only = sole_served(runs, serving)?;
    match only.end.map(|end| end.waited) {
        Some(Waited::Exit(0)) => Ok(()),
        Some(other) => Err(format!(
            "release skipped: the child of the readiness line ended at {other} behind the case's \
             stop, and not at status 0: {serving}"
        )),
        None => Err(format!(
            "release skipped: the child of the readiness line has no end behind the case's stop: \
             {serving}"
        )),
    }
}

/// The look of a kill form behind its own stop at status 0 and ahead of its release: `runs`, the
/// supervisor's record read whole once more, holds the child `served`, a volume with an incarnation,
/// as its newest, the successor that the look ahead of the stop judged ([`still_served`]), and that
/// child ended at status 0, as a child that the stop ended does. Between that look and the stop the
/// successor can end and the supervisor can start a further child, which the stop then ends: the
/// unit's stop ends at status 0 all the same.
///
/// # Errors
///
/// What the record holds in that child's place, for the end of a cycle that is stopped and not met:
/// no reading, no child, a newer child or one of another volume, and that child with no end or with
/// another end than the exit at status 0.
fn served_to_stop(
    runs: std::io::Result<Vec<crate::bind::supervise::Run>>,
    served: (&str, u64),
) -> Result<(), String> {
    use crate::bind::supervise::Waited;
    let runs = runs.map_err(|unread| {
        format!("the supervisor's record does not read behind the case's stop: {unread}")
    })?;
    let newest = runs
        .last()
        .ok_or("the supervisor's record holds no child behind the case's stop")?;
    let held = (newest.start.volume.as_str(), newest.start.incarnation.get());
    let child = format!(
        "the child that served behind the kill, volume={} incarnation={}",
        served.0, served.1
    );
    match (held == served, newest.end.as_ref().map(|end| end.waited)) {
        (true, Some(Waited::Exit(0))) => Ok(()),
        (true, Some(other)) => Err(format!(
            "{child}, ended at {other} behind the case's stop, and not at status 0"
        )),
        (true, None) => Err(format!("{child}, has no end behind the case's stop")),
        (false, _) => Err(format!(
            "the newest child of the supervisor's record behind the case's stop, volume={} \
             incarnation={}, is not the one that served behind the kill, volume={} incarnation={}",
            held.0, held.1, served.0, served.1
        )),
    }
}

/// Whether `nominated`, the report line of `nominate`, says a takeover that counts: its word
/// `fence=written`, by which the call says that it wrote the fence's mark, and a word `witness=`
/// with another value than `none`. The call ends at 0 behind a mark that it found standing
/// (`fence=standing`), which follows a nomination that stopped, and behind a shard record that named
/// its host owner (`fence=none`) as well, and a call that wrote no witness says `witness=none`: the
/// standby then serves, and its run is no takeover that this cycle's nomination made. The line is
/// read by its words, each whole, wherever they stand in it.
///
/// # Errors
///
/// The one line of a takeover that does not count, with what the report said of the fence and of the
/// witness, a line that holds no such field among them, and the report whole.
fn takeover_counted(nominated: &str) -> Result<(), String> {
    let named = |key: &str| (nominated.split_whitespace()).find_map(|word| word.strip_prefix(key));
    let (fence, witness) = (named("fence="), named("witness="));
    let witnessed = witness.is_some_and(|witness| !witness.is_empty() && witness != "none");
    if fence == Some("written") && witnessed {
        return Ok(());
    }
    let said = |key: &str, value: Option<&str>| match value {
        Some(value) => format!("{key}{value}"),
        None => format!("no field {key}"),
    };
    Err(format!(
        "takeover not counted: the report of nominate says {} and {}, and a takeover counts only \
         behind fence=written and a witness other than none: {nominated}",
        said("fence=", fence),
        said("witness=", witness)
    ))
}

/// The look of the standby's case of a takeover around its stop: `runs`, the supervisor's record
/// read whole, holds the child of `nominated`, the report line of `nominate`, its volume with its
/// incarnation, as its newest. That line is read by its words, `volume=V` and `incarnation=N`
/// wherever they stand in it, so a field at its end changes nothing of the look. `waits` is the line
/// of the child that waited, as `start` printed it: the two lines name one volume, since the case's
/// release names the volume of the line that waits. Ahead
/// of the stop, with `stopped` unset, that child serves now ([`still_served`]); behind the stop at
/// status 0, with it set, it is the newest still and ended at status 0. A child ahead of the named
/// one is ordinary, as a waiting child leaves it that ended behind the takeover's write; a child
/// behind it, a child of that incarnation on another volume, or another end of it, is a run whose
/// named child did not serve to the case's stop.
///
/// # Errors
///
/// The line `release skipped: ...` with what the record held, or with the two lines where they name
/// two volumes.
fn served_through(
    runs: std::io::Result<Vec<crate::bind::supervise::Run>>,
    (waits, nominated): (&str, &str),
    stopped: bool,
    running: &dyn Fn(&crate::bind::supervise::Run) -> bool,
) -> Result<(), String> {
    use crate::bind::supervise::Waited;
    let skipped = |why: String| format!("release skipped: {why}");
    let runs =
        runs.map_err(|unread| skipped(format!("the supervisor's record does not read: {unread}")))?;
    let named = line_child(nominated);
    let served = named.ok_or_else(|| skipped(format!("no child is named: {nominated}")))?;
    if line_child(waits).map(|(volume, _)| volume) != Some(served.0) {
        return Err(skipped(format!(
            "nominate's line names another volume than the line of the child that waits, \
             {waits}: {nominated}"
        )));
    }
    if !stopped {
        return still_served(Some(&runs), served, running).map_err(skipped);
    }
    let held = |run: &&crate::bind::supervise::Run| {
        (run.start.volume.as_str(), run.start.incarnation.get()) == served
    };
    let newest = runs.last().filter(held);
    let what = match newest.map(|run| run.end.as_ref().map(|end| end.waited)) {
        Some(Some(Waited::Exit(0))) => return Ok(()),
        Some(Some(other)) => format!("ended at {other}, and not at status 0"),
        Some(None) => "has no end".to_owned(),
        None => "is not the record's newest".to_owned(),
    };
    Err(skipped(format!(
        "behind the case's stop the child of nominate's line {what}: {nominated}"
    )))
}

/// Holds the supervisor's record, as it reads ahead of a case's own stop, to the child that the
/// follower named: the record's newest child is the child `served`, a volume with an incarnation,
/// and serves now ([`serves_now`]), `running` being the read of whether a child's process runs. An
/// incarnation counts inside one volume, so a child of that number on another volume is another
/// child. A child that passes is one that the record and that read showed serving at this look, and
/// no more.
///
/// # Errors
///
/// What the record holds in that child's place: no reading, no child, a newer child or one of
/// another volume, that child's end, a custody line, a phase behind its service, or a process that
/// is not shown to run.
fn still_served(
    runs: Option<&[crate::bind::supervise::Run]>,
    served: (&str, u64),
    running: &dyn Fn(&crate::bind::supervise::Run) -> bool,
) -> Result<(), String> {
    let runs = runs.ok_or("the supervisor's record does not read ahead of the case's stop")?;
    let newest = runs
        .last()
        .ok_or("the supervisor's record holds no child")?;
    let held = (newest.start.volume.as_str(), newest.start.incarnation.get());
    let child = format!(
        "the child that served behind the kill, volume={} incarnation={}",
        served.0, served.1
    );
    match (held == served, newest.end.as_ref()) {
        (true, None) if serves_now(newest, running) => Ok(()),
        (true, None) if newest.custody => Err(format!(
            "{child}, keeps its custody and serves nothing ahead of the case's stop"
        )),
        (true, None) => Err(match left_service(newest) {
            Some(phase) => format!(
                "{child}, left its service with no end ahead of the case's stop: its phase reads \
                 {phase:?}"
            ),
            None => format!("{child}, is not shown to run ahead of the case's stop"),
        }),
        (true, Some(end)) => Err(format!(
            "{child}, ended at {} ahead of \
             the case's stop",
            end.waited
        )),
        (false, _) => Err(format!(
            "the newest child of the supervisor's record, volume={} incarnation={}, is not the \
             one that served behind the kill, volume={} incarnation={}",
            held.0, held.1, served.0, served.1
        )),
    }
}

/// The words of a cycle's end for the one stop that a case asked of its unit, with the status at
/// which the owner program's `stop` ended: the stop was asked, and the words say no more of the unit.
fn stop_asked(status: Option<i32>) -> String {
    match status {
        Some(status) => format!("the unit's stop was asked and ended at status {status}"),
        None => "the unit's stop was asked and ended with no status".to_owned(),
    }
}

/// The line of an end where the cycle is not met behind the kill's marker, outside the follower's own:
/// `phase` is `kill` or `restart`, `what` the reading that ended the cycle, and `stop` the status of
/// the one stop that the case asked of its unit.
fn unmet_line(phase: &str, what: &str, stop: Option<i32>) -> String {
    let asked = stop_asked(stop);
    format!("observe: {phase}: the cycle is not met: {what}; {asked}")
}

/// Ends a kill form whose cycle is not met behind its marker: asks the stop of the unit that reads
/// `config` once, through `binary`'s `stop`, sends no signal, prints the line of the end
/// ([`unmet_line`]) and the rows of what stands behind that stop ([`unmet_rows`]), and fails with the
/// line. The marker of exclusive use stays.
fn unmet_end(phase: &str, what: &str, binary: &str, config: &str, state: &std::path::Path) -> ! {
    let status = ran(binary, &["stop", "--config", config]).0;
    let line = unmet_line(phase, what, status);
    eprintln!("{line}");
    for row in unmet_rows(config, state) {
        eprintln!("{row}");
    }
    panic!("{line}");
}

/// Waits behind a takeover's kill until the service manager reads `unit` as `failed` or `inactive`,
/// and gives that state. `show` reads the unit's `ActiveState` and gives the status of its read,
/// `elapsed` the seconds since the signal, and `pause` waits between two reads.
///
/// # Errors
///
/// The words of a reading that does not show the unit's end, for the end of a cycle that is not met:
/// a read that failed, and a state that is neither of the two [`UNIT_STATE_SECONDS`] behind the
/// signal.
fn unit_ended(
    unit: &str,
    show: &mut dyn FnMut() -> (Option<i32>, String),
    elapsed: &mut dyn FnMut() -> u64,
    pause: &mut dyn FnMut(),
) -> Result<String, String> {
    loop {
        let (status, active) = show();
        let active = active.trim_end();
        if status != Some(0) {
            return Err(format!(
                "the state of {unit} does not read: systemctl ended at {status:?}: {active}"
            ));
        }
        if active == "failed" || active == "inactive" {
            return Ok(active.to_owned());
        }
        if elapsed() >= UNIT_STATE_SECONDS {
            return Err(format!(
                "{unit} reads {active} {UNIT_STATE_SECONDS} s behind its kill"
            ));
        }
        pause();
    }
}

/// Ends a kill form whose cycle is not met behind a stop that was asked or needs none: prints the
/// line of the end and the rows of what stands ([`unmet_rows`]), asks no stop, and fails with the
/// line. `phase` is `kill` or `restart` and `what` the reading that ended the cycle. The marker of
/// exclusive use stays.
fn unmet_stopped(phase: &str, what: &str, config: &str, state: &std::path::Path) -> ! {
    let line = format!("observe: {phase}: the cycle is not met: {what}");
    eprintln!("{line}");
    for row in unmet_rows(config, state) {
        eprintln!("{row}");
    }
    panic!("{line}");
}

/// The starts behind the kill of the second owner-side case on this host ([`restart_followed`]), whose
/// lines it prints, and the incarnation of the child that serves: the supervisor's record of `state`,
/// the mark of the boot in `state` beside the running boot's id, the host's IOMMU class `iommu` as the
/// look read it, and the stop through `binary`'s `stop` of the unit that reads `config`. A mark
/// counts as gone only where the state directory holds none; one that is no mark of the running boot,
/// and one beside a boot id that did not read, did not read.
///
/// # Panics
///
/// With the line of a cycle that is not met, printed first. The unit was asked to stop, no signal was
/// sent, and the marker of exclusive use stays.
fn restarted(
    binary: &str,
    config: &str,
    state: &std::path::Path,
    serving: &str,
    iommu: Option<bool>,
) -> u64 {
    let mut recorded = || recorded_whole(state).ok();
    let mut marked = || {
        let boot = crate::bind::Host::system().shown_instance_and_boot();
        let boot = boot.map(|(_, boot)| boot);
        mark_read(mark_in(state).as_deref(), boot.as_deref())
    };
    let mut stop = || ran(binary, &["stop", "--config", config]).0;
    let since = Instant::now();
    let mut elapsed = || since.elapsed().as_secs();
    let mut pause = || std::thread::sleep(Duration::from_millis(250));
    let host = Follower {
        iommu,
        running: &crate::bind::supervise::running,
        marked: &mut marked,
        stop: &mut stop,
        elapsed: &mut elapsed,
        pause: &mut pause,
    };
    match restart_followed(serving, &mut recorded, host) {
        Ok((lines, served)) => {
            for line in lines {
                eprintln!("{line}");
            }
            served
        }
        Err(lines) => {
            for line in &lines {
                eprintln!("{line}");
            }
            // What stands behind the stop: the record, the unit, the marker and the state directory.
            for row in unmet_rows(config, state) {
                eprintln!("{row}");
            }
            panic!("{}", lines.last().map_or("", String::as_str));
        }
    }
}

/// The rows of an end where the cycle is not met ([`Unmet::rows`]), read on this host behind the stop
/// of the unit that reads `config`: the supervisor's record of `state`, the unit's `ActiveState`, the
/// kill's marker, whether a process of the host holds the owner lock of `state`, and the state
/// directory's watermark log and listing.
fn unmet_rows(config: &str, state: &std::path::Path) -> Vec<String> {
    let unit = unit_of(config);
    let runs = recorded_rows(state);
    let show = |unit: &str| {
        ran(
            "systemctl",
            &["show", "--property=ActiveState", "--value", unit],
        )
    };
    let active = unit.as_deref().map(show);
    let active = active
        .as_ref()
        .and_then(|(status, out)| (*status == Some(0)).then(|| out.trim_end()));
    let marker =
        (unit.as_deref()).map(|unit| std::path::Path::new(CUSTODY_DIR).join(marker_name(unit)));
    let marker = marker.and_then(|marker| crate::bind::Host::bytes_of(&marker, OPEN_BYTES));
    let lock = std::fs::canonicalize(state.join(crate::bind::LOCK_NAME)).ok();
    let table = processes(std::path::Path::new("/proc")).ok();
    let theirs = |pid: u32, number: &str| {
        std::fs::read_to_string(format!("/proc/{pid}/fdinfo/{number}")).ok()
    };
    let held = (table.as_deref().zip(lock.as_deref()))
        .and_then(|(table, lock)| lock_held(table, lock, &theirs));
    let log = state.join(crate::host::owner_store::WATERMARK_NAME);
    let log = crate::bind::Host::bytes_of(&log, crate::storage::store::Watermark::FILE_MAX);
    let entries = listed(state);
    let read = Unmet {
        runs: runs.as_deref(),
        running: &crate::bind::supervise::running,
        unit: active,
        marker: marker.as_deref(),
        held,
        state: Ahead {
            log: log.as_deref(),
            entries: entries.as_deref().ok(),
        },
    };
    read.rows()
}

/// The bytes of the supervisor's record of `state`, from the record's first byte, by one read of one
/// held descriptor: the record's own open, with no link followed at its name, and one read of the
/// reader's `TAIL_BYTES` and one byte more at the most. A record that grows beside the read is read
/// as far as that one read took it, and no second open gives another part of it.
///
/// # Errors
///
/// The error of the open and of the read, and `InvalidData` for a record that is longer than
/// `TAIL_BYTES`: the reader reads no more of a record, so behind a longer one its first child is
/// not the record's first.
fn record_read(state: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use crate::bind::supervise::{RECORD_NAME, TAIL_BYTES};
    let record = crate::bind::HeldDirectory::regular_at(&state.join(RECORD_NAME), false)?;
    crate::bind::Host::bytes_within(record, TAIL_BYTES)?.ok_or_else(|| {
        let long = format!("the record is longer than the {TAIL_BYTES} bytes its reader reads");
        std::io::Error::new(std::io::ErrorKind::InvalidData, long)
    })
}

/// The children that `record` shows, the bytes of a supervisor's record from its first byte, for a
/// look that counts them or holds the record to one child: the strict read of the supervise module
/// (`every_run`), which gives children only where each whole `start` line reads as a child and
/// each other line names a child of a `start` line ahead of it. The reader's lenient read (`runs`)
/// gives the children it can name, so behind a first child whose `start` line is cut it gives a
/// second child as the record's one child.
///
/// # Errors
///
/// `InvalidData` for bytes that do not show every child they hold a line of: such a record did
/// not read, for each look.
fn children_shown(record: &[u8]) -> std::io::Result<Vec<crate::bind::supervise::Run>> {
    crate::bind::supervise::every_run(record).ok_or_else(|| {
        let cut = "the record does not show its children: a whole start line reads as no child, or \
                   a line names a child that no start line ahead of it names";
        std::io::Error::new(std::io::ErrorKind::InvalidData, cut)
    })
}

/// The children of the supervisor's record of `state` for a look that counts them: from one whole
/// read of the record ([`record_read`]), and only where those bytes show every child
/// ([`children_shown`]).
///
/// # Errors
///
/// Those of the two.
fn recorded_whole(state: &std::path::Path) -> std::io::Result<Vec<crate::bind::supervise::Run>> {
    children_shown(&record_read(state)?)
}

/// The children of the supervisor's record of `state` for the rows that only print, by the reader's
/// lenient read (`runs`) over the same one read ([`record_read`]): the children that the bytes name,
/// also where they do not show every child. `None` for a record that did not read.
fn recorded_rows(state: &std::path::Path) -> Option<Vec<crate::bind::supervise::Run>> {
    let record = record_read(state).ok()?;
    Some(crate::bind::supervise::runs(&record))
}

/// Prints the rows of the supervisor's record of `state` at a case's end ([`start_rows`]).
fn starts_printed(state: &str) {
    let runs = recorded_rows(std::path::Path::new(state));
    for row in start_rows(runs.as_deref(), &crate::bind::supervise::running) {
        eprintln!("{row}");
    }
}

/// The word that names a script of the caller's ahead of the bind.
const AHEAD_OF_BIND: &str = "KESTRIKE_OWNER_AHEAD_OF_BIND";

/// The script that the word [`AHEAD_OF_BIND`] names, as `word` gives it: `None` where the word is unset
/// or holds no character, as a role's environment file states a declared word that names no script.
///
/// # Errors
///
/// The refusal's line, by the word's name, for every other value than a full path with no space: a
/// relative path, and a value that holds white space or a character that is no text.
fn ahead_named(word: &dyn Fn(&str) -> Option<String>) -> Result<Option<String>, String> {
    let unfit = |letter: char| letter.is_whitespace() || letter == char::REPLACEMENT_CHARACTER;
    match word(AHEAD_OF_BIND) {
        None => Ok(None),
        Some(path) if path.is_empty() => Ok(None),
        Some(path) if path.starts_with('/') && !path.contains(unfit) => Ok(Some(path)),
        Some(path) => Err(format!(
            "{AHEAD_OF_BIND}={path} is no full path with no space"
        )),
    }
}

/// The words of a case's `start` for the configuration `config` and the bind command `bind`:
/// `start --config FILE --` and the bind command, with the script `ahead` between the two where one is
/// named, so that the owner program runs the script once in the bind program's place and the script
/// receives the bind command as its arguments. With no script the words are the ones a case sent ahead
/// of the word [`AHEAD_OF_BIND`].
fn start_words<'w>(config: &'w str, ahead: Option<&'w str>, bind: &[&'w str]) -> Vec<&'w str> {
    let head = ["start", "--config", config, "--"];
    (head.into_iter().chain(ahead))
        .chain(bind.iter().copied())
        .collect()
}

/// The line of a script ahead of the bind that is a regular file this case can read: its path and the
/// SHA-256 of its bytes, by the reader that follows no final link and opens no other kind of file.
///
/// # Errors
///
/// The refusal's line, by the word's name, for a path that names no such file.
fn ahead_shown(script: &str) -> Result<String, String> {
    let sum = crate::bind::supervise::file_sha256(std::path::Path::new(script));
    let sum = sum.ok_or_else(|| {
        format!("{AHEAD_OF_BIND}={script} is no regular file that this case can read")
    })?;
    let sum: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("observe: ahead of the bind: {script} sha256={sum}"))
}

/// The status at which the command that `start` ran in the bind's place ended, where `out`, the word's
/// standard output, reports another than 0 on its first line, `bind status=N ...`: `N` as the word
/// prints it. `None` for a status of 0 and for an output that opens with no such line. Nothing behind
/// the status is read.
fn ahead_ended(out: &str) -> Option<&str> {
    let ended = out.lines().next()?.strip_prefix("bind status=")?;
    let ended = ended.split(' ').next()?;
    (ended != "0").then_some(ended)
}

/// The words of a case's `start` ([`start_words`]), behind the check of the script ahead of the bind
/// where `ahead` names one, whose line it prints ([`ahead_shown`]).
///
/// # Panics
///
/// By the word's name where the script is no regular file that the case can read: nothing is run.
fn start_checked<'w>(config: &'w str, ahead: Option<&'w str>, bind: &[&'w str]) -> Vec<&'w str> {
    if let Some(script) = ahead {
        let line = ahead_shown(script);
        eprintln!(
            "{}",
            line.unwrap_or_else(|refused| panic!("{refused}; see the module docs"))
        );
    }
    start_words(config, ahead, bind)
}

/// Holds a `start` that named the script `ahead` to that script's end at 0, by `out`, the word's
/// standard output ([`ahead_ended`]).
///
/// # Panics
///
/// By the word's name, with the script's status, where it ended otherwise. The case made no bind of its
/// own, and makes no second start.
fn ahead_passed(ahead: Option<&str>, out: &str) {
    if let Some((script, ended)) = ahead.zip(ahead_ended(out)) {
        panic!(
            "{AHEAD_OF_BIND}: {script} ended at status {ended}: this case makes no bind of its own \
             behind it and no second start"
        );
    }
}

/// The word that names the minute of a kill's signal.
const KILL_MINUTE: &str = "KESTRIKE_KILL_MINUTE";

/// The days from 1 January 1970 to the day `day` of the month `month` of the year `year`, in the
/// calendar's own count of eras of 400 years from 1 March.
fn days_to(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let shifted = if month > 2 { month - 3 } else { month + 9 };
    let of_year = (153 * shifted + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The second `second` of UTC, counted from 1 January 1970, as a date and a time of day:
/// `2026-12-31T18:40:07Z`.
fn stamped(second: u64) -> String {
    let (days, rest) = (second / 86_400, second % 86_400);
    let shifted = days + 719_468;
    let (era, of_era) = (shifted / 146_097, shifted % 146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let (hour, minute) = (rest / 3_600, rest % 3_600 / 60);
    format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{:02}Z",
        rest % 60
    )
}

/// The first second of the minute of UTC that `text` names in its one form, `2026-12-31T18:40Z`,
/// counted from 1 January 1970; `None` for every other text and for a date or a time of day that the
/// calendar does not hold.
fn minute_of(text: &str) -> Option<u64> {
    let formed = |(byte, form): (u8, &u8)| match form {
        b'd' => byte.is_ascii_digit(),
        other => byte == *other,
    };
    let form = b"dddd-dd-ddTdd:ddZ";
    if text.len() != form.len() || !text.bytes().zip(form).all(formed) {
        return None;
    }
    let number = |digits: std::ops::Range<usize>| text[digits].parse::<i64>().ok();
    let days = days_to(number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute) = (number(11..13)?, number(14..16)?);
    let second = u64::try_from(days * 86_400 + hour * 3_600 + minute * 60).ok()?;
    // A date and a time of day that the calendar holds read back as themselves.
    let read_back = format!("{}:00Z", &text[..16]);
    (hour < 24 && minute < 60 && stamped(second) == read_back).then_some(second)
}

/// The most seconds behind a kill form's start at which its minute may begin: the
/// figure under which each kill row's deadline holds, as the row's text states it.
const MINUTE_AHEAD_SECONDS: u64 = 2_100;

/// The last seconds of a kill's minute in which no signal's acts begin: a signal whose acts began in
/// them could return behind the minute.
const MINUTE_MARGIN_SECONDS: u64 = 10;

/// The minute that a kill form is given for its last look and its request for the signal, as its
/// first second of UTC: the one that the word
/// [`KILL_MINUTE`] names, as `word` gives it, held to a minute whose last second `now`, the second of
/// UTC at the call, has not passed, and that begins no more than [`MINUTE_AHEAD_SECONDS`] behind it.
///
/// # Errors
///
/// The line of a kill that is skipped, `kill skipped: no minute is given`, where the word is unset or
/// holds no character, `kill skipped: the clock does not read`, where `now` is `None`, the sample of
/// a clock that did not read, and `kill skipped: the minute has passed`; the refusal's line, by the word's
/// name, for a value in any other form than the word's one and for a minute that begins later than
/// the case's deadline holds.
fn minute_named(word: &dyn Fn(&str) -> Option<String>, now: Option<u64>) -> Result<u64, String> {
    let text = word(KILL_MINUTE).filter(|text| !text.is_empty());
    let text = text.ok_or("kill skipped: no minute is given")?;
    let minute = minute_of(&text).ok_or_else(|| {
        format!("{KILL_MINUTE}={text} is no minute of UTC in the form 2026-12-31T18:40Z")
    })?;
    let now = now.ok_or("kill skipped: the clock does not read")?;
    if minute > now + MINUTE_AHEAD_SECONDS {
        return Err(format!(
            "{KILL_MINUTE}={text} begins more than {MINUTE_AHEAD_SECONDS} s behind the case's start"
        ));
    }
    match now > minute + 59 {
        true => Err("kill skipped: the minute has passed".to_owned()),
        false => Ok(minute),
    }
}

/// What the acts of a kill's signal gave.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sent {
    /// The signal's command ended at status 0.
    Signalled,
    /// The signal's command ended otherwise than at 0, with its words: a signal may have been sent.
    Unknown(String),
}

/// Why the acts ahead of a signal's command sent no signal.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Unready {
    /// A mask ended otherwise than at 0, the unit's `LoadState` then read, and not as `masked`, and
    /// the read of the runtime mask's own entry showed none: nothing is laid on the host. With the
    /// mask's words.
    Bare(String),
    /// An act did not hold behind a mask that may stand: one that ended at 0, or one that ended
    /// otherwise behind which the unit's `LoadState` reads `masked` or does not read, or the runtime
    /// mask's entry stands or does not read. With its words:
    /// the mask may stand for the
    /// running boot, so the host is not as a case that ends ahead of its kill leaves it.
    Masked(String),
}

/// What a kill form says of a mask that it laid and does not take back, and of its marker, which
/// stays beside such a mask.
const MASK_KEPT: &str = "the case takes no mask back, a runtime mask that was laid stands for the \
                         running boot, and the case's marker stays";

/// Why a kill gave no row of a signal that was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Unsent {
    /// No signal was sent: the line `kill skipped: ...` with its reason.
    Skipped(String),
    /// The signal's command ended otherwise than at 0, with its words: a signal may have been sent,
    /// and the cycle is not met.
    Unknown(String),
    /// The signal was sent and its command returned outside the minute, or at a second that did not
    /// read: the signal's row and the words of the end. The cycle is not met.
    Outside(String, String),
}

/// Makes a kill's one request for its signal behind a last reading of the clock that stands inside
/// the minute whose first second is `minute`, and gives the signal's row with the second of UTC read
/// right behind the request's return. The minute bounds the case's last look and its request, and
/// nothing here bounds the signal's arrival: a request that the service manager or the scheduler
/// carries out late puts the signal behind the minute, and nothing takes it back. The host's
/// exclusive use through the kill rests on the lane's reservation and the case's marker, which
/// stand until the case's end, and not on the minute. `now` reads the second of UTC, `None` where
/// the clock did not read, and `pause` waits
/// the seconds it is given. The wait ends where a reading of the clock stands inside the minute. It
/// pauses [`MINUTE_AHEAD_SECONDS`] in all at the most, the most that [`minute_named`] admits ahead of
/// a minute, and takes no reading behind the reading ahead of it. A sample of the clock that did not
/// read is no reading at any of the four looks: no signal's command follows one, and behind that
/// command a return whose second did not read is not shown inside the minute.
/// Inside the minute `checks` runs every check that stands ahead of a kill, in their order, and gives
/// the line of a kill that one of them turns down: nothing follows such a line. The minute is held at
/// one read of the clock behind them: only where it stands inside the minute, ahead of the minute's
/// last [`MINUTE_MARGIN_SECONDS`], `ahead` makes the acts that stand ahead of the signal's command,
/// and says whether it laid a mask. The clock is read once more behind those acts, directly ahead of
/// the command, and held to the same seconds: only then `signal` runs the command. The row's second
/// is read behind the signal's command: it is the time of that command's return, and no time of a
/// delivery.
///
/// # Errors
///
/// [`Unsent::Skipped`] with no signal sent, in each case below. With a line of the wait, and no check
/// run: `kill skipped: the minute has passed`, where the minute's last second has passed when the
/// wait would start or at a later look of it; the line of a clock that does not read; the line of a
/// clock that stepped back; and the line of a wait that would pass its bound. With the line that
/// `checks` gave, and nothing behind it: the marker is left to the checks, which write it last.
/// With `kill skipped: the minute has passed` where the checks end in the minute's last
/// [`MINUTE_MARGIN_SECONDS`] or behind them, and with a line of its own where the read behind the
/// checks stands ahead of the minute, as behind a clock that stepped back, or did not read: each
/// behind `unmark`, which ends the reservation that the checks made. With the words of
/// an act of `ahead` that did not hold: behind `unmark` where nothing was laid
/// ([`Unready::Bare`]), and with the marker kept where a mask may stand ([`Unready::Masked`]). With a
/// line of its own where the read directly ahead of the signal's command stands outside the seconds
/// in which a signal is sent, or did not read: behind `unmark` where `ahead` laid no mask, and with
/// the marker kept
/// and [`MASK_KEPT`] in the line where it laid one. [`Unsent::Unknown`] with the words
/// of a signal's command that ended otherwise than at 0: a signal may have been sent, and the
/// reservation stays. [`Unsent::Outside`] where the read behind a signal's command that ended at 0
/// stands outside the minute or did not read: the signal was sent, the reservation stays, and the
/// cycle does not count.
fn signal_in(
    minute: u64,
    now: &mut dyn FnMut() -> Option<u64>,
    pause: &mut dyn FnMut(u64),
    checks: &mut dyn FnMut() -> Result<(), String>,
    unmark: &mut dyn FnMut(),
    ahead: &mut dyn FnMut() -> Result<bool, Unready>,
    signal: &mut dyn FnMut() -> Sent,
) -> Result<String, Unsent> {
    let passed = || Unsent::Skipped("kill skipped: the minute has passed".to_owned());
    let dark = |look: &str| Unsent::Skipped(format!("kill skipped: the clock does not read{look}"));
    let (mut last, mut paused) = (0, 0);
    loop {
        let Some(at) = now() else {
            return Err(dark(""));
        };
        if at < last {
            return Err(Unsent::Skipped(format!(
                "kill skipped: the clock stepped back in the wait for the minute, from {} to {}",
                stamped(last),
                stamped(at)
            )));
        }
        if at > minute + 59 {
            return Err(passed());
        }
        if at >= minute {
            break;
        }
        paused += minute - at;
        if paused > MINUTE_AHEAD_SECONDS {
            return Err(Unsent::Skipped(format!(
                "kill skipped: the wait for the minute would pass its bound of \
                 {MINUTE_AHEAD_SECONDS} s"
            )));
        }
        last = at;
        pause(minute - at);
    }
    if let Err(line) = checks() {
        return Err(Unsent::Skipped(line));
    }
    let Some(at) = now() else {
        unmark();
        return Err(dark(" behind the checks"));
    };
    if at < minute {
        unmark();
        return Err(Unsent::Skipped(format!(
            "kill skipped: the clock reads {} behind the checks, ahead of the minute",
            stamped(at)
        )));
    }
    if at > minute + 59 - MINUTE_MARGIN_SECONDS {
        unmark();
        return Err(passed());
    }
    let laid = match ahead() {
        Ok(laid) => laid,
        Err(Unready::Bare(why)) => {
            unmark();
            return Err(Unsent::Skipped(format!("kill skipped: {why}")));
        }
        Err(Unready::Masked(why)) => return Err(Unsent::Skipped(format!("kill skipped: {why}"))),
    };
    // The last read ahead of the act that sends: the acts of `ahead` wait on the service manager with
    // no deadline of their own.
    let at = now();
    if !at.is_some_and(|at| (minute..=minute + 59 - MINUTE_MARGIN_SECONDS).contains(&at)) {
        let mut line = match at {
            Some(at) => format!(
                "kill skipped: the clock reads {} directly ahead of the signal's command, outside \
                 the seconds of its minute in which a signal is sent",
                stamped(at)
            ),
            None => "kill skipped: the clock does not read directly ahead of the signal's command"
                .to_owned(),
        };
        match laid {
            true => line.push_str(&format!("; {MASK_KEPT}")),
            false => unmark(),
        }
        return Err(Unsent::Skipped(line));
    }
    match signal() {
        Sent::Signalled => {
            let at = now();
            let second = at.map_or_else(|| "unread".to_owned(), stamped);
            let sent = row("RUN", &["signal", "9", &second]);
            match at {
                Some(at) if (minute..=minute + 59).contains(&at) => Ok(sent),
                Some(at) => Err(Unsent::Outside(
                    sent,
                    format!(
                        "the signal's command returned outside its minute, at {}",
                        stamped(at)
                    ),
                )),
                None => Err(Unsent::Outside(
                    sent,
                    "the clock does not read behind the signal's command, so its return is not \
                     shown inside its minute"
                        .to_owned(),
                )),
            }
        }
        Sent::Unknown(what) => Err(Unsent::Unknown(what)),
    }
}

/// The second of UTC, counted from 1 January 1970, by the host's clock: `None` where the clock did
/// not read. A sample that did not read is no reading at any look of a case: no second stands for it,
/// the first second of 1970 least of all, which a minute can hold.
fn utc_second() -> Option<u64> {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.ok().map(|since| since.as_secs())
}

/// The minute of a kill form's last look and request by the process's environment and the host's clock
/// ([`minute_named`]), read ahead of every act on the host and, by a kill form, once more behind its
/// read of the whole volume and ahead of its `start`.
///
/// # Panics
///
/// With the line of a kill that is skipped or of a refused value, printed first: no minute is given,
/// the minute has passed, or the word holds another form. Nothing was run, or nothing is bound.
fn minute_given() -> u64 {
    minute_named(&word, utc_second()).unwrap_or_else(|line| {
        eprintln!("{line}");
        panic!("{line}; see the module docs");
    })
}

/// Makes a kill form's request for its signal behind a last look at the host's clock that stands
/// inside its minute ([`signal_in`]), and
/// prints the signal's row. `checks` are the checks ahead of the kill, `ahead` the acts ahead of the
/// signal's command and `signal` that command; `binary`, the configuration `config` and the state
/// directory `state` name the unit whose
/// marker ends where no signal was sent and nothing was laid, and whose stop is asked where one may
/// have been.
///
/// # Panics
///
/// With the line `kill skipped: ...`, printed first: the wait for the minute turned its clock down,
/// the minute has passed, a check turned the kill down, the clock read behind the
/// checks stands ahead of it, an act ahead of the
/// signal's command did not hold, or the clock read directly ahead of that command stands outside the
/// seconds in which a signal is sent or did not read. No signal was sent. The host stands as a case that
/// ends ahead of its kill leaves it, but for a mask that the line names as kept and for a marker
/// that the line of its write names as left. Where the signal's command itself ended otherwise than at 0, a
/// signal may have been sent: behind the row `RUN signal unread`, with the end of a cycle that is not
/// met ([`unmet_end`]). Where that command ended at 0 and returned outside the minute, or at a second
/// that did not read, the signal was
/// sent: behind its row, with the same end.
fn signalled(
    minute: u64,
    (binary, config, state): (&str, &str, &std::path::Path),
    checks: &mut dyn FnMut() -> Result<(), String>,
    ahead: &mut dyn FnMut() -> Result<bool, Unready>,
    signal: &mut dyn FnMut() -> Sent,
) {
    let mut pause = |seconds: u64| std::thread::sleep(Duration::from_secs(seconds));
    let mut unmark = || exclusive_ended(config);
    let sent = signal_in(
        minute,
        &mut utc_second,
        &mut pause,
        checks,
        &mut unmark,
        ahead,
        signal,
    );
    match sent {
        Ok(row) => eprintln!("{row}"),
        Err(Unsent::Skipped(line)) => {
            eprintln!("{line}");
            panic!("{line}");
        }
        Err(Unsent::Unknown(what)) => {
            eprintln!("{}", row("RUN", &["signal", "unread"]));
            unmet_end("kill", &what, binary, config, state);
        }
        Err(Unsent::Outside(sent, what)) => {
            eprintln!("{sent}");
            unmet_end("kill", &what, binary, config, state);
        }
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
    // Ahead of every act: the word of a script ahead of the bind names a full path, or nothing.
    let ahead = ahead_named(&word);
    let ahead = ahead.unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    // A kill form is given its minute: with none, or behind it, it sends no signal.
    let minute = kill.then(minute_given);
    let word = |name: &str| {
        std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the module docs"))
    };
    let (binary, config) = (word("KESTRIKE_OWNER_BINARY"), word("KESTRIKE_OWNER_CONFIG"));
    let (bind, state) = (word("KESTRIKE_OWNER_BIND"), word("KESTRIKE_OWNER_STATE"));
    // Ahead of every act on the host: the configuration loads, and its state directory is the stated one.
    one_directory(std::path::Path::new(&config), std::path::Path::new(&state))
        .unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    // Ahead of the first program that the case starts: the file of its readiness lines, where the
    // lane names one.
    let laid = ready_laid(&self::word);
    let laid = laid.unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    let serve = Duration::from_secs(seconds);
    let bind: Vec<&str> = bind.split(' ').collect();
    let mappings = std::path::Path::new(&state).join(crate::bind::MAPPINGS_NAME);
    let absent = || matches!(mappings.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound);
    if let Some(refusing) = refusing {
        let refusing = word(refusing);
        let (status, out) = ran(&refusing, &["start", "--config", &config, "--", bind[0]]);
        assert_eq!(
            (status, out.as_str()),
            (Some(2), ""),
            "the default build refuses"
        );
        eprintln!("{DEFAULT_REFUSED}");
    }
    // The stated directory is the bind's own where its mappings file is absent ahead of `start` and
    // stands behind it; the file's absence behind the release is then a change that the case saw.
    assert!(absent(), "a mappings file stands ahead of `start`");
    // A kill form starts only over a state directory that holds this cycle's state alone and over a
    // volume that it read as zeros whole.
    let cleared = kill.then(|| {
        looked_ahead(std::path::Path::new(&state));
        volume_cleared(&bind)
    });
    // The read of the volume can outlast the minute: the word is held to the clock once more ahead
    // of the start, and a minute that has passed ends the case with nothing bound.
    let minute = minute.map(|_| minute_given());
    let start = start_checked(&config, ahead.as_deref(), &bind);
    let (status, out) = ran(&binary, &start);
    ahead_passed(ahead.as_deref(), &out);
    assert_eq!(status, Some(0), "start: {out}");
    assert!(
        mappings.symlink_metadata().is_ok(),
        "the bind wrote no mappings file in the stated directory"
    );
    eprintln!(
        "observe: {}",
        bound(&out).expect("start printed the bind's status 0")
    );
    let serving = serving(&out).expect("start printed the child that serves");
    // The role's readiness line, by the manifest.
    ready_said(laid.as_ref(), &format!("{OWNER_SERVING}: {serving}"));
    let since = Instant::now();
    let directory = std::path::Path::new(&state);
    // What is left of the serve time, and for a kill form the incarnation of the child that served
    // behind the kill, which the look ahead of the case's stop judged.
    let (rest, successor) = if let Some(minute) = minute {
        let cleared = cleared
            .as_ref()
            .expect("the kill form's read of its volume");
        let iommu = crate::bind::Host::system().guest_iommu();
        // The case serves until its minute begins. Inside the minute: exclusive use of the host and
        // the state the kill can alter, verified and reserved, and then the signal. A check that
        // turns the kill down sends none.
        let judged = std::cell::RefCell::new(None::<[String; 4]>);
        let mut checks = || {
            let profile = "owner-supervised-sigkill";
            let child = reserve_exclusive(profile, &binary, &config, serving, (cleared, iommu))?;
            judged.replace(Some(child));
            Ok(())
        };
        // The supervised form lays nothing ahead of its signal's command.
        let mut ahead = || Ok(false);
        let mut note = String::new();
        let mut signal = || {
            // The signal goes to the child that the checks judged: the word takes that child as its
            // operands and sends nothing where the record's newest child with no end is another.
            let child = judged.borrow();
            let [volume, incarnation, pid, tick] =
                child.as_ref().expect("the child that the checks judged");
            let words = [
                "kill",
                "--config",
                &config,
                "--child",
                volume,
                incarnation,
                pid,
                tick,
            ];
            let (status, text) = ran(&binary, &words);
            note = text;
            match status {
                Some(0) => Sent::Signalled,
                other => Sent::Unknown(format!(
                    "kill ended at {other:?}, and a signal may have been sent: {}",
                    note.trim_end()
                )),
            }
        };
        let unit = (binary.as_str(), config.as_str(), directory);
        signalled(minute, unit, &mut checks, &mut ahead, &mut signal);
        // The starts behind the kill, by the supervisor's record and the mark of the boot: a start
        // that is turned down stops the unit, and the case ends there with its marker kept.
        let served = restarted(&binary, &config, directory, serving, iommu);
        // From here on a reading that does not show the cycle takes the same end: the unit's stop,
        // the rows of what stands behind it, and the failure.
        let unmet = |what: &str| -> ! { unmet_end("restart", what, &binary, &config, directory) };
        let (status, restart) = ran(&binary, &["supervised-restart", "--config", &config]);
        if status != Some(0) {
            let restart = restart.trim_end();
            unmet(&format!(
                "supervised-restart ended at {status:?}: {restart}"
            ));
        }
        let Some((note, restart)) = one_child(serving, &note, &restart) else {
            unmet(
                "the kill's note and the restart's line do not name the child of the readiness line",
            );
        };
        eprintln!("observe: {note}");
        eprintln!("observe: {restart}");
        // Behind the restart the form serves half its serve time.
        std::thread::sleep(serve / 2);
        // Ahead of its own stop: the child that served behind the kill is still the record's newest
        // and serves now.
        let runs = recorded_whole(directory).ok();
        // The successor is a child of the killed one's volume, by the follower's own reading.
        let Some(served) = line_child(serving).map(|(volume, _)| (volume, served)) else {
            unmet("the readiness line names no child");
        };
        let still = still_served(runs.as_deref(), served, &crate::bind::supervise::running);
        if let Err(what) = still {
            unmet(&what);
        }
        (Duration::ZERO, Some(served))
    } else {
        (serve.saturating_sub(since.elapsed()), None)
    };
    std::thread::sleep(rest);
    if !kill {
        // The form with no signal stops and releases only behind a record that holds the readiness
        // line's child alone, which serves now.
        let runs = recorded_whole(directory);
        if let Err(line) = release_ahead(runs, serving, &crate::bind::supervise::running) {
            eprintln!("{line}");
            panic!("{line}");
        }
    }
    let (status, out) = ran(&binary, &["stop", "--config", &config]);
    if kill && status != Some(0) {
        // Behind a kill, a stop that failed ends the cycle with its rows and no second stop.
        let what = format!("the case's stop ended at {status:?}: {}", out.trim_end());
        unmet_stopped("restart", &what, &config, directory);
    }
    assert_eq!(status, Some(0), "stop: {out}");
    match successor {
        // Between the look ahead of the stop and the stop the successor can end and the supervisor
        // can start a further child, which the stop then ends: the record is read whole once more,
        // and the release follows only the successor that the look judged, ended at status 0, as
        // the record's newest child. Every other reading is a cycle that is stopped and not met.
        Some(served) => {
            if let Err(what) = served_to_stop(recorded_whole(directory), served) {
                unmet_stopped("restart", &what, &config, directory);
            }
        }
        // Between the look ahead of the stop and the stop the supervisor can start a successor: the
        // record is read whole once more, and the release follows only the readiness line's one
        // child, ended at status 0.
        None => {
            if let Err(line) = release_behind(recorded_whole(directory), serving) {
                eprintln!("{line}");
                panic!("{line}");
            }
        }
    }
    // The release names the volume of the readiness line, so the bind tool holds its record to it.
    let release = release_words(&state, serving).expect("the readiness line names its volume");
    let (status, out) = ran(bind[0], &release);
    match release_witnessed(status, &out, absent()) {
        Ok(witness) => eprintln!("{witness}"),
        Err(failed) if kill => unmet_stopped("restart", &failed, &config, directory),
        Err(failed) => panic!("{failed}"),
    }
    if kill {
        // The kill's reservation ends behind the release's verdict.
        exclusive_ended(&config);
        starts_printed(&state);
    }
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

/// The unit whose supervisor reads the configuration `config`, as the owner program's `start` and `stop`
/// name it: `kestrike-owner@<i>.service`, `<i>` being the stem of a file `<i>.conf` spelled in letters,
/// digits, `-`, `_` and `.`. `None` for every other path. The program holds the file to its directory;
/// this reading holds it to its name alone, behind a `start` of that program that ended at 0.
fn unit_of(config: &str) -> Option<String> {
    let file = std::path::Path::new(config);
    let conf = file.extension() == Some(std::ffi::OsStr::new("conf"));
    let instance = file.file_stem()?.to_str().filter(|_| conf)?;
    let spelled = |letter: char| letter.is_ascii_alphanumeric() || "-_.".contains(letter);
    (!instance.is_empty() && instance.chars().all(spelled))
        .then(|| format!("kestrike-owner@{instance}.service"))
}

/// The line of `out`, a `start`'s standard output, that names a child which serves: `start volume=V
/// incarnation=N serving_us=T`. `None` where `start` named a child that waits or printed no such line.
fn serving(out: &str) -> Option<&str> {
    let named = |line: &&str| line.starts_with("start volume=");
    let serves = |line: &&str| {
        line.split_whitespace()
            .any(|word| word.starts_with("serving_us="))
    };
    out.lines().find(named).filter(serves)
}

/// The line of `out`, a `start`'s standard output, that names a child which waits: `start volume=V
/// incarnation=N standby_us=T`. `None` where `start` named a child that serves or printed no such line.
fn waiting(out: &str) -> Option<&str> {
    let named = |line: &&str| line.starts_with("start volume=");
    let waits = |line: &&str| {
        line.split_whitespace()
            .any(|word| word.starts_with("standby_us="))
    };
    out.lines().find(named).filter(waits)
}

/// How long the owner's case of a takeover's cycle waits behind its kill for its unit to read `failed`
/// or `inactive`, in seconds.
const UNIT_STATE_SECONDS: u64 = 60;

/// How long behind the owner's readiness line the standby's case of a takeover's cycle may start and
/// still end, by its deadline and its grace, inside the owner's hold: two minutes.
const START_MARGIN_SECONDS: u64 = 120;

/// The owner's hold of a takeover's cycle where `KESTRIKE_HOLD_SECONDS` is unset, in seconds: the deadline
/// and the grace of the standby's case in the profile and [`START_MARGIN_SECONDS`], so the owner's
/// binding stands through a standby's case that starts inside that margin behind the owner's readiness
/// line. The hold counts from that line and the standby's deadline from its own case's start: a
/// standby's case that starts later than the margin can outlast the hold by what it started late.
const HOLD_SECONDS: u64 = 2_400 + 300 + START_MARGIN_SECONDS;

/// The owner's hold of a takeover's cycle in seconds, as `word` gives `KESTRIKE_HOLD_SECONDS`:
/// [`HOLD_SECONDS`] where the word is unset.
///
/// # Errors
///
/// The refusal's line, by the word's name, for a value that is set and is no whole number, a value that
/// is no text among them ([`counted`]).
fn hold_seconds(word: &dyn Fn(&str) -> Option<String>) -> Result<u64, String> {
    counted(word, "KESTRIKE_HOLD_SECONDS", HOLD_SECONDS)
}

/// The witness line of a takeover case's release, by the rule of the first owner-side cases: the bind
/// tool ended at 0, its standard output `out` holds the one verdict `released` ([`released`]), and the
/// mappings file is gone, which `absent` says. Status 0 and no mappings file alone are no release: the
/// tool ends so over a record it skipped or cleared as well.
///
/// # Errors
///
/// What did not hold, for the case's failure.
fn release_witnessed(status: Option<i32>, out: &str, absent: bool) -> Result<&'static str, String> {
    if status != Some(0) {
        return Err(format!("the release: {out}"));
    }
    if !released(out) {
        return Err(format!("the release's verdict: {out}"));
    }
    if !absent {
        return Err("the release left the mappings file".to_owned());
    }
    Ok(RELEASED)
}

/// The newest child of `runs`, the children of the supervisor's record in the record's order, held to the
/// child of `serving`, the readiness line of the owner's case of a takeover, around that case's kill.
/// Ahead of the hold and the kill, with `killed` unset, the newest child names the line's volume and
/// incarnation and serves now ([`serves_now`], `running` being the read of whether its process runs):
/// the kill then ends the child that the line named. Behind
/// the unit's end, with `killed` set, that child is still the newest, with an end by signal 9, or with
/// no end and a process that `running` does not read as one that runs: a child with no `end` line
/// whose process runs was not ended by the signal. A child that ended inside the serve time leaves
/// its end, or a later child as the newest
/// where the supervisor started one, and the unit reads `failed` behind its kill all the same. The record
/// shows nothing of a child that ended unreaped: a child that had exited and stood unreaped at the kill
/// has no `end` line, as a child that the kill ended has none where its supervisor ended with it.
///
/// # Errors
///
/// What the record holds in the place of that child, for the case's failure.
fn killed_child(
    runs: &[crate::bind::supervise::Run],
    serving: &str,
    killed: bool,
    running: &dyn Fn(&crate::bind::supervise::Run) -> bool,
) -> Result<(), String> {
    use crate::bind::supervise::Waited;
    let named = |key: &str| (serving.split_whitespace()).find_map(|word| word.strip_prefix(key));
    let Some(newest) = runs.last() else {
        return Err("the supervisor's record holds no child".to_owned());
    };
    let (volume, incarnation) = (newest.start.volume, newest.start.incarnation.get());
    let volume = volume.as_str();
    let own = named("volume=") == Some(volume)
        && named("incarnation=") == Some(incarnation.to_string().as_str());
    if !own {
        return Err(format!(
            "the newest child of the supervisor's record, volume={volume} incarnation={incarnation}, \
             is not the readiness line's: {serving}"
        ));
    }
    match (newest.end.as_ref().map(|end| end.waited), killed) {
        (None, true) if running(newest) => Err(format!(
            "the child of the readiness line has no end, and its process runs behind the kill: \
             {serving}"
        )),
        (None, true) | (Some(Waited::Signal(libc::SIGKILL)), true) => Ok(()),
        (None, false) if serves_now(newest, running) => Ok(()),
        (None, false) if newest.custody => Err(format!(
            "the child keeps its custody and serves nothing: {serving}"
        )),
        (None, false) if newest.serving_us.is_none() => Err(format!(
            "the record shows no service of the child: {serving}"
        )),
        (None, false) => Err(match left_service(newest) {
            Some(phase) => format!(
                "the child left its service with no end, its phase reads {phase:?}: {serving}"
            ),
            None => format!("the child is not shown to run: {serving}"),
        }),
        (Some(ended), false) => Err(format!(
            "the child of the readiness line ended ahead of the kill, {ended}: {serving}"
        )),
        (Some(ended), true) => Err(format!(
            "the child of the readiness line ended otherwise than by the kill, {ended}: {serving}"
        )),
    }
}

/// The opening of the readiness line of the owner's case of a takeover, which the hardware manifest
/// names as the `ready` of the role `owner` and as a witness of its case.
const OWNER_KILLED: &str = "owner killed and its unit held stopped";

/// The readiness line of the owner's case of a takeover, `owner killed and its unit held stopped:
/// unit=U state=S`, behind its kill: `state` is the state that the unit `unit` ended in, `child` what
/// the supervisor's record shows of the killed child ([`killed_child`] with `killed` set), and
/// `populated` whether the unit's control group holds a process, in it or beneath it
/// ([`group_populated`]). The line starts
/// the standby's role, so it is given only where the record shows the child gone and the group holds
/// no process: a unit can read `failed` beside a process that the signal did not end.
///
/// # Errors
///
/// The words of a cycle that is not met: what the record holds in the child's place, a control group
/// that did not read, or a group that holds a process.
fn held_stopped(
    unit: &str,
    state: &str,
    child: Result<(), String>,
    populated: Option<bool>,
) -> Result<String, String> {
    child?;
    match populated {
        Some(false) => Ok(format!("{OWNER_KILLED}: unit={unit} state={state}")),
        Some(true) => Err(format!(
            "the control group of {unit} holds a process behind the kill, in the group or in a \
             group beneath it"
        )),
        None => Err(format!(
            "the control group of {unit} does not read behind the kill"
        )),
    }
}

/// The look at the end of the hold of a takeover's owner, which the case makes ahead of either of
/// its ends: `child` is what the supervisor's record shows of the killed child ([`killed_child`]
/// with `killed` set), so that child is still the record's newest and no start stands behind it;
/// `load` and `active` are the unit's `LoadState` and `ActiveState` with the statuses of their
/// reads; and `populated` is whether the unit's control group holds a process
/// ([`group_populated`]). The mask stands where the `LoadState` reads `masked`, and the unit is
/// stopped where the `ActiveState` reads `failed` or `inactive` and the group holds no process.
/// A child that started and ended inside the hold runs at neither end's own reads: the kept end
/// counts the children that run at its look, and the released end reads no history.
///
/// # Errors
///
/// The words of a cycle that is not met, with the first of the four that does not hold.
fn held_through(
    unit: &str,
    child: Result<(), String>,
    ((loaded, load), (shown, active)): (Shown<'_>, Shown<'_>),
    populated: Option<bool>,
) -> Result<(), String> {
    child?;
    let (load, active) = (load.trim_end(), active.trim_end());
    if loaded != Some(0) || load != "masked" {
        return Err(format!(
            "the mask of {unit} is not shown to stand at the hold's end: its LoadState reads \
             {load:?} at status {loaded:?}"
        ));
    }
    if shown != Some(0) || !matches!(active, "failed" | "inactive") {
        return Err(format!(
            "{unit} is not shown stopped at the hold's end: its ActiveState reads {active:?} at \
             status {shown:?}"
        ));
    }
    match populated {
        Some(false) => Ok(()),
        Some(true) => Err(format!(
            "the control group of {unit} holds a process at the hold's end, in the group or in a \
             group beneath it"
        )),
        None => Err(format!(
            "the control group of {unit} does not read at the hold's end"
        )),
    }
}

/// What a command of the service manager gave: its exit status and its standard output, as [`ran`]
/// gives them.
type Managed = (Option<i32>, String);

/// What one read of a unit's property gave, as a look takes it: the status of the service manager's
/// `show` and the value it printed.
type Shown<'a> = (Option<i32>, &'a str);

/// The acts ahead of the signal's command of a takeover's owner, in their order. `manager` runs the
/// service manager
/// with the words it is given, and `look` holds the record's newest child to the readiness line's
/// child once more ([`killed_child`]). The runtime mask of `unit` stands ahead of the kill, so the
/// service manager starts no process of the unit behind it. A mask that ended at 0 is not taken for
/// one that holds: the unit's `LoadState` must read `masked`, since a mask that holds nothing down
/// lets the manager start the unit again behind the kill. Behind the mask the child is looked at
/// once more, since the checks approved it ahead of the mask. Gives `true`, for a mask that was
/// laid, where each act held: the kill of the unit's processes follows ([`takeover_kill`]).
/// The `LoadState` is read behind a mask that ended otherwise than at 0 as well: such a mask may
/// have laid its link ahead of its end, and its status alone does not say that nothing was laid.
/// Neither does the `LoadState` alone: the service manager reads a unit as `masked` only behind
/// the reload that follows the link, so a mask that laid its link and failed at that reload leaves
/// a unit that reads `loaded` beside a mask of the running boot. So behind such a mask `entry`
/// reads the runtime mask's own entry ([`mask_entry`]): `Some(false)` where none stands,
/// `Some(true)` where one does, and `None` where that did not read.
///
/// # Errors
///
/// [`Unready::Bare`] with the words of a mask that ended otherwise than at 0, where the unit's
/// `LoadState` then read, and not as `masked`, and the read of the mask's entry showed none.
/// [`Unready::Masked`] with the words of such a mask
/// behind which the `LoadState` reads `masked` or does not read, or the entry stands or does not
/// read, and with the words of an act behind
/// a mask that ended at 0: each says that the case takes no mask back ([`MASK_KEPT`]). No signal
/// follows either.
fn takeover_ahead(
    unit: &str,
    manager: &mut dyn FnMut(&[&str]) -> Managed,
    entry: &mut dyn FnMut() -> Option<bool>,
    look: &mut dyn FnMut() -> Result<(), String>,
) -> Result<bool, Unready> {
    let (status, out) = manager(&["mask", "--runtime", unit]);
    let (shown, load) = manager(&["show", "--property=LoadState", "--value", unit]);
    let load = load.trim_end();
    if status != Some(0) {
        let ended = format!("the mask of {unit} ended at {status:?}: {}", out.trim_end());
        let stands = entry();
        return Err(match (shown, stands) {
            (Some(0), Some(false)) if load != "masked" => Unready::Bare(ended),
            _ => {
                let stands = match stands {
                    Some(true) => "stands",
                    Some(false) => "is absent",
                    None => "does not read",
                };
                Unready::Masked(format!(
                    "{ended}, and the unit's LoadState reads {load:?} at status {shown:?} and the \
                     entry of its runtime mask {stands}; {MASK_KEPT}"
                ))
            }
        });
    }
    if shown != Some(0) || load != "masked" {
        return Err(Unready::Masked(format!(
            "the mask of {unit} is not shown to hold: its LoadState reads {load:?} at status \
             {shown:?}; {MASK_KEPT}"
        )));
    }
    look().map_err(|other| Unready::Masked(format!("{other}; {MASK_KEPT}")))?;
    Ok(true)
}

/// The directory in which the service manager keeps the runtime masks of the system's units: `mask
/// --runtime` lays a link at the unit's name there, which stands to the host's next boot.
const RUNTIME_UNITS: &str = "/run/systemd/system";

/// Whether an entry stands at the name of `unit` in `units`, the directory of the runtime masks, by
/// one read of that name with no link followed: `Some(true)` for an entry of any kind, which may be
/// a mask of the running boot, `Some(false)` where none stands, and `None` where the name did not
/// read.
fn mask_entry(units: &std::path::Path, unit: &str) -> Option<bool> {
    match units.join(unit).symlink_metadata() {
        Ok(_) => Some(true),
        Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// The signal's command of a takeover's owner: the service manager's kill of every process of
/// `unit`, by `SIGKILL`. A kill that ended otherwise than at 0 gives [`Sent::Unknown`]: a signal may
/// have been sent.
fn takeover_kill(unit: &str, manager: &mut dyn FnMut(&[&str]) -> Managed) -> Sent {
    let (status, out) = manager(&["kill", "--signal=SIGKILL", unit]);
    match status {
        Some(0) => Sent::Signalled,
        other => Sent::Unknown(format!(
            "the kill of {unit} ended at {other:?}, and a signal may have been sent: {}",
            out.trim_end()
        )),
    }
}

/// The most bytes of a state directory's mark of the boot that an owner-side case of a takeover reads: a
/// boot's id and one byte more, as the bind tool's admission reads it.
const MARK_BYTES: u64 = 37;

/// The bytes of the mark of the boot that stands in the state directory `state`, and `None` where the
/// mark's name links nothing and the directory holds no entry under a name that a removal sets the mark
/// aside to. An entry there that is no regular file, does not read or is longer than
/// [`MARK_BYTES`] reads as a mark of no bytes, which names no boot. So does an aside entry beside no
/// mark, which a removal that was cut short leaves and the owner's admission still refuses on, and a
/// directory that does not list: neither is a mark that is gone.
fn mark_in(state: &std::path::Path) -> Option<Vec<u8>> {
    let mark = state.join(crate::bind::BOOT_MARK_NAME);
    let absent = matches!(mark.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound);
    if !absent {
        return Some(crate::bind::Host::bytes_of(&mark, MARK_BYTES).unwrap_or_default());
    }
    let aside = |name: &String| {
        let rest = name.strip_prefix(crate::bind::BOOT_MARK_NAME);
        rest.is_some_and(|rest| rest.starts_with('.') && rest.ends_with(".aside"))
    };
    match listed(state) {
        Ok(names) if !names.iter().any(aside) => None,
        _ => Some(Vec::new()),
    }
}

/// The mark of the running boot as [`followed`] takes it, from the mark's bytes as [`mark_in`] gives
/// them, `held`, and the running boot's id, `boot`: `Some(false)` where no mark stands, `Some(true)`
/// where the mark of the running boot stands, and `None` where a mark stands that does not read as
/// that boot's or the boot's id did not read.
fn mark_read(held: Option<&[u8]>, boot: Option<&str>) -> Option<bool> {
    use crate::bind::MarkedBoot;
    let Some(held) = held else {
        return Some(false);
    };
    (MarkedBoot::of(held, boot?) == MarkedBoot::Current).then_some(true)
}

/// Holds the first bind of a takeover's case to a boot behind the one whose mark stands in its state
/// directory: `mark` is that mark's bytes, `None` where none stands, and `boot` the running boot's id as
/// the host shows it. An owner that ended with custody kept to its host's boot ([`End::Kept`]) left the
/// mark of that boot, and its host starts no owner and makes no bind before its next boot. Gives the
/// line of a boot id that differs, `None` where no mark stands.
///
/// # Errors
///
/// The refusal's line for a mark of the running boot, for one that names no boot, and for one beside a
/// boot id that did not read.
fn booted_behind(mark: Option<&[u8]>, boot: Option<&str>) -> Result<Option<String>, String> {
    use crate::bind::MarkedBoot;
    let Some(held) = mark else {
        return Ok(None);
    };
    match boot.map(|boot| (MarkedBoot::of(held, boot), boot)) {
        Some((MarkedBoot::Stale, boot)) => Ok(Some(format!(
            "observe: boot {boot} differs from the boot of the mark that stands, {}",
            String::from_utf8_lossy(held)
        ))),
        Some((MarkedBoot::Current, boot)) => Err(format!(
            "the mark of the running boot {boot} stands in KESTRIKE_OWNER_STATE: custody of this \
             directory's devices is kept to this boot, and the host starts no owner and makes no \
             bind before its next boot"
        )),
        other => Err(format!(
            "a mark stands in KESTRIKE_OWNER_STATE that does not read as the mark of another boot \
             than the running one: {other:?}"
        )),
    }
}

/// The two ends of the owner's case of a takeover, behind its hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// The release gives the host's devices back: the bind tool ends at 0 with the one verdict
    /// `released` and the mappings file is gone ([`release_witnessed`]).
    Released,
    /// Custody of the owner's devices is kept to the host's boot: the release is refused under the mark
    /// of the running boot, which the killed owner left, and the mappings file stands ([`Kept`]).
    Kept,
}

impl End {
    /// The end that the host's own reads admit. `iommu` is the host's read of its IOMMU class,
    /// `Some(false)` where it lists no IOMMU unit and `None` where it did not read, and `marked` whether
    /// the mark of the running boot stands in the owner's state directory behind the hold. Custody is
    /// kept to the boot only under that mark on a host that reads no IOMMU. On every other host, one
    /// whose IOMMU class did not read among them, the release is required: a mark of the running boot
    /// that stands there fails the case at that release.
    fn of(iommu: Option<bool>, marked: bool) -> Self {
        match (iommu, marked) {
            (Some(false), true) => Self::Kept,
            _ => Self::Released,
        }
    }
}

/// What the owner's case of a takeover read at the end [`End::Kept`], behind its release.
struct Kept<'r> {
    /// The release's status, its standard output and its standard error.
    release: (Option<i32>, &'r str, &'r str),
    /// The SHA-256 of the mappings file ahead of the release and behind it, `None` for a file that did
    /// not read as a regular file.
    sums: [Option<[u8; 32]>; 2],
    /// The owner's unit and the state the service manager reads of it behind the release.
    unit: (&'r str, &'r str),
    /// How many children of the supervisor's record run behind the release.
    running: usize,
    /// Whether the unit's control group holds a process behind the release, in it or beneath it
    /// ([`group_populated`]), `None` where that did not read.
    populated: Option<bool>,
    /// The running boot's id.
    boot: &'r str,
}

impl Kept<'_> {
    /// The four lines of the end: one for each of its three readings and the release's witness, which
    /// says that custody is kept to the host's boot. The release ended at status 1 with nothing on its
    /// standard output, and its standard error holds the bind tool's refusal of a mark of the running
    /// boot at the mark's own name, once, and beside it the owner lock's notes and that refusal's cause
    /// and remedy alone: the tool takes the owner lock ahead of its read of the mark, so a release
    /// beside a process that holds the directory ends at the lock's refusal, which is another error.
    /// The mappings file read as a regular file ahead of the release and behind it, with one SHA-256.
    /// The unit reads `failed` or `inactive`, its control group holds no process, and no child of the
    /// supervisor's record runs: the probe of a child reads every failure as a process that runs no
    /// more, so the control group is the read that a probe which failed cannot pass.
    ///
    /// # Errors
    ///
    /// What did not hold, for the case's failure: a host on which one of the three does not hold gave
    /// no witness of either end.
    fn lines(&self) -> Result<[String; 4], String> {
        use crate::bind::{BindError, BootMarkRefusal};
        let (status, out, errors) = self.release;
        let named = BindError::Marked(BootMarkRefusal::Current);
        let named = format!("kestrike-bind: {named}");
        let notes = ["owner lock: ", "cause: ", "remedy: "];
        let note = |line: &&str| {
            let own = line.strip_prefix("kestrike-bind: ");
            own.is_some_and(|own| notes.iter().any(|note| own.starts_with(note)))
        };
        let mut stated = errors.lines().filter(|line| !note(line));
        let refused = stated.next() == Some(named.as_str()) && stated.next().is_none();
        if !(status == Some(1) && out.is_empty() && refused) {
            return Err(format!(
                "the release under the mark of the running boot is not refused by that mark alone: \
                 status {status:?}: {out}{errors}"
            ));
        }
        let sum = match self.sums {
            [Some(ahead), Some(behind)] if ahead == behind => ahead,
            _ => {
                return Err(
                    "the refused release did not leave the mappings file as it stood".to_owned(),
                );
            }
        };
        let sum: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
        let ((unit, state), running, boot) = (self.unit, self.running, self.boot);
        let stopped = matches!(state, "failed" | "inactive") && self.populated == Some(false);
        if !(stopped && running == 0) {
            let group = match self.populated {
                Some(false) => "empty",
                Some(true) => "populated",
                None => "unread",
            };
            return Err(format!(
                "a process of the owner runs behind the refused release: {unit} reads {state}, its \
                 control group reads {group} and {running} of the supervisor's children run"
            ));
        }
        Ok([
            format!("observe: custody: the release ended at status 1 on the one refusal {named}"),
            format!(
                "observe: custody: the mappings file stands with the SHA-256 it had ahead of the release, {sum}"
            ),
            format!(
                "observe: custody: no process of the owner runs: unit={unit} state={state}, its control group holds no process and no child of the supervisor's record runs"
            ),
            format!(
                "{RELEASE_REFUSED}{boot}: custody of the \
                 owner's devices is kept to this host's boot, and the host gave no device back"
            ),
        ])
    }
}

/// Whether the control group of a unit holds a process, in the group or in a group beneath it, from
/// the service manager's answer to `show --property=ControlGroup`, `control` with its status, and
/// `text`, the read of a file. The group's own `cgroup.events` decides: its line `populated 0` is a
/// group that holds none, and `populated 1` one that holds a process. The group's `cgroup.procs`
/// names its direct members alone, so an empty list there stands beside a process of a group
/// beneath, which [`in_unit`] counts as the unit's. A unit with no control group and a group that
/// is gone hold none. `None` where the answer did not end at 0, where it names no path from the
/// tree's root, a name that does not open with `/`, where the file did not read for another cause
/// than its absence, where it holds no line `populated 0` or `populated 1`, and where it is absent
/// and the tree at `/sys/fs/cgroup` does not read as a unified hierarchy, by its
/// `cgroup.controllers`: on such a host every group's path is absent, and an absent path says
/// nothing of the group.
fn group_populated(
    (status, control): (Option<i32>, &str),
    text: &dyn Fn(&str) -> std::io::Result<String>,
) -> Option<bool> {
    let group = control.trim_end();
    if status != Some(0) {
        return None;
    }
    if group.is_empty() {
        return Some(false);
    }
    if !group.starts_with('/') {
        return None;
    }
    match text(&format!("/sys/fs/cgroup{group}/cgroup.events")) {
        Ok(events) => events.lines().find_map(|line| match line {
            "populated 0" => Some(false),
            "populated 1" => Some(true),
            _ => None,
        }),
        Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => {
            let unified = text("/sys/fs/cgroup/cgroup.controllers").ok();
            unified.map(|_| false)
        }
        Err(_) => None,
    }
}

/// The custody directory of the hardware lane, as the lane's own constant names it (`CUSTODY_DIR` of
/// the tools crate's `hardware_lane`, which a case of that crate holds equal to this one): the lane's
/// sweeps and controllers take their reservation of a host there and read its markers.
const CUSTODY_DIR: &str = "/var/tmp/kestrike-hardware-custody";

/// One process of the host's table, as the check of exclusive use reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Process {
    pid: u32,
    /// The file the process executes, `None` where its link did not read.
    exe: Option<std::path::PathBuf>,
    /// The text of its `cgroup` file, empty where the file did not read.
    cgroup: String,
    /// Its descriptors, each as its number and the file its link names.
    fds: Vec<(String, std::path::PathBuf)>,
    /// What of the process did not read for another cause than its end, `None` where each read: its
    /// executable's link, the listing of its descriptors, or the link of one of them, behind which the
    /// list is not whole.
    unread: Option<&'static str>,
}

/// The processes of the table at `proc`, in the order of their IDs, by one listing: a process that ended
/// inside the walk reads with what its entry still gave. An executable's link, a listing of descriptors
/// and a descriptor's link that fail as those of a process that ended fail, with `ENOENT` or `ESRCH`,
/// read as no executable and no descriptor; one that fails for another cause marks the process as not
/// read.
fn processes(proc: &std::path::Path) -> std::io::Result<Vec<Process>> {
    let gone = |error: &std::io::Error| {
        error.kind() == std::io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
    };
    let mut found = Vec::new();
    for entry in std::fs::read_dir(proc)? {
        let at = entry?.path();
        let name = at.file_name().and_then(std::ffi::OsStr::to_str);
        let Some(pid) = name.and_then(|name| name.parse().ok()) else {
            continue;
        };
        let mut unread = None;
        let exe = std::fs::read_link(at.join("exe"));
        if exe.as_ref().is_err_and(|error| !gone(error)) {
            unread = Some("its executable's link");
        }
        let linked = |fd: std::io::Result<std::fs::DirEntry>| {
            let fd = fd?;
            let number = fd.file_name().to_string_lossy().into_owned();
            Ok((number, std::fs::read_link(fd.path())?))
        };
        let mut fds = Vec::new();
        match std::fs::read_dir(at.join("fd")) {
            Ok(listing) => {
                for fd in listing.map(linked) {
                    match fd {
                        Ok(fd) => fds.push(fd),
                        Err(error) if gone(&error) => {}
                        Err(_) => unread = Some("the link of one of its descriptors"),
                    }
                }
            }
            Err(error) if gone(&error) => {}
            Err(_) => unread = Some("the listing of its descriptors"),
        }
        found.push(Process {
            pid,
            exe: exe.ok(),
            cgroup: std::fs::read_to_string(at.join("cgroup")).unwrap_or_default(),
            fds,
            unread,
        });
    }
    found.sort_by_key(|process| process.pid);
    Ok(found)
}

/// The text of an executable's link with the ending ` (deleted)` taken off, which the kernel sets behind
/// the path once the file was replaced or removed. A file whose own name ends so reads as the file
/// ahead of the ending: the look cannot tell the two apart, and counts the process.
fn linked(exe: &std::path::Path) -> &std::path::Path {
    use std::os::unix::ffi::OsStrExt;
    let text = exe.as_os_str().as_bytes();
    let text = text.strip_suffix(b" (deleted)").unwrap_or(text);
    std::path::Path::new(std::ffi::OsStr::from_bytes(text))
}

/// Whether `cgroup`, the text of a process's `cgroup` file, places the process in the control group
/// `group` or beneath it: the path of one of its lines is `group`, or opens with `group` and a `/`.
/// `group` is the unit's `ControlGroup` as the service manager states it. An empty one, as of a unit
/// that has no control group, holds no process.
fn in_unit(cgroup: &str, group: &str) -> bool {
    let paths = cgroup.lines().filter_map(|line| line.splitn(3, ':').nth(2));
    let beneath = |path: &str| {
        let rest = path.strip_prefix(group);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    !group.is_empty() && paths.into_iter().any(beneath)
}

/// The process group of the process whose `stat` record is `stat`: the record's fifth field, behind the
/// command's closing parenthesis.
fn group_of(stat: &str) -> Option<u32> {
    let behind = stat.rsplit_once(')')?.1;
    behind.split_whitespace().nth(2)?.parse().ok()
}

/// The clock tick since boot in which the process whose `stat` record is `stat` started: the
/// record's twenty-second field, which the lane's writer of a marker records for each member of a
/// group.
fn start_tick_of(stat: &str) -> Option<u64> {
    let behind = stat.rsplit_once(')')?.1;
    behind.split_whitespace().nth(19)?.parse().ok()
}

/// Whether `fdinfo`, the text of a descriptor's `fdinfo` entry, shows an exclusive `flock` held through
/// the descriptor's open file description.
fn flocked(fdinfo: &str) -> bool {
    let held = |line: &str| {
        let words: Vec<&str> = line.split_whitespace().collect();
        words.first() == Some(&"lock:") && words.contains(&"FLOCK") && words.contains(&"WRITE")
    };
    fdinfo.lines().any(held)
}

/// How a case holds the lane's reservation of its host through its kill.
#[derive(Debug)]
enum Reserved {
    /// Through a descriptor that the lane's sweep or controller handed down to the case's process.
    Inherited,
    /// By the case's own lock, which no run held: a run by hand. The file stays open to the process's
    /// end.
    Taken(std::fs::File),
}

/// Holds the case to the lane's reservation of its host, the exclusive `flock` of `fis.lock` in the
/// custody directory `custody`. `own` is the case's own process and `fdinfo` gives the `fdinfo` text of
/// one of its descriptors by its number. Where the process holds a descriptor of that file, the lock is
/// held through it: the lane that started the case reserved the host. Where it holds none, the case
/// takes the lock itself, as a run by hand.
///
/// # Errors
///
/// The reason for which exclusive use is not shown: the process holds a file named `fis.lock` that is
/// not this directory's, so a lane runs under another custody directory; it holds this directory's
/// file with no lock through it; another run holds the lock; or the process's own descriptors did
/// not read whole, behind which it is not shown to hold no descriptor of the lane's and takes no lock
/// as a run by hand.
fn reservation(
    custody: &std::path::Path,
    own: &Process,
    fdinfo: &dyn Fn(&str) -> Option<String>,
) -> Result<Reserved, String> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(what) = own.unread {
        return Err(format!("this process does not read: {what}"));
    }
    let lock = custody.join("fis.lock");
    let named = |(_, file): &&(String, std::path::PathBuf)| {
        file.file_name() == Some(std::ffi::OsStr::new("fis.lock"))
    };
    let mut held = None;
    for (number, file) in own.fds.iter().filter(named) {
        if *file != lock {
            return Err(format!(
                "this process holds {}, the reservation of another custody directory than {}",
                file.display(),
                custody.display()
            ));
        }
        held = Some(number);
    }
    if let Some(number) = held {
        return match fdinfo(number).map(|text| flocked(&text)) {
            Some(true) => Ok(Reserved::Inherited),
            Some(false) => Err(format!(
                "this process holds {} with no exclusive lock through it",
                lock.display()
            )),
            None => Err(format!(
                "the fdinfo of this process's descriptor of {} does not read",
                lock.display()
            )),
        };
    }
    let unusable = |error: std::io::Error| format!("{} does not read: {error}", lock.display());
    std::fs::create_dir_all(custody).map_err(unusable)?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).mode(0o644);
    let file = options.custom_flags(libc::O_NOFOLLOW).open(&lock);
    let file = file.map_err(unusable)?;
    match file.try_lock() {
        Ok(()) => Ok(Reserved::Taken(file)),
        Err(std::fs::TryLockError::WouldBlock) => Err(format!(
            "another run holds this host through {}",
            lock.display()
        )),
        Err(std::fs::TryLockError::Error(error)) => Err(unusable(error)),
    }
}

/// What the check of exclusive use read of its host, ahead of a kill.
#[derive(Clone, Copy)]
struct Exclusive<'x> {
    /// How the case holds the lane's reservation, or why it holds none ([`reservation`]).
    reserved: Result<&'x Reserved, &'x str>,
    /// The entries of the custody directory, and the case's own process group.
    markers: (&'x [String], Option<u32>),
    /// Whether the marker under the name of the case's own process group reads as the marker that
    /// the lane wrote for that group in the running boot, with this process among its members
    /// ([`group_marker`]): `Some(false)` where it reads otherwise and where none stands, and `None`
    /// where one stands and did not read, or the boot's id or this process's start tick did not
    /// read. It is the case's own only under a reservation that the case inherited from the lane
    /// ([`Exclusive::own_marker`]).
    mine: Option<bool>,
    /// The service manager's listing of the instances of the owner's unit, as
    /// `systemctl list-units --all --plain --no-legend` prints it, and the case's own unit.
    units: (&'x str, &'x str),
    /// The control group of the case's own unit, as the service manager states it (`ControlGroup`),
    /// empty where the unit has none.
    group: &'x str,
    /// The host's processes, the case's own ID, and the file name of the owner program.
    processes: (&'x [Process], u32, &'x std::ffi::OsStr),
    /// The hugepage directory as it resolves, its entries, and the name of the state directory's own
    /// directory in it. The check holds each process's descriptors to the directory by their paths.
    pool: (&'x std::path::Path, &'x [String], &'x str),
}

impl Exclusive<'_> {
    /// Whether the marker under the name of the case's own process group is the case's own: `None`
    /// where it stands and did not read. Only a case that the lane started holds a marker that the
    /// lane wrote for it, and such a case holds the lane's reservation through the lane's
    /// descriptor ([`Reserved::Inherited`]). A case that took the reservation itself, a run by
    /// hand, laid no marker of its group: a group's number comes again within one boot, so a
    /// marker under that number is an older run's, whatever it reads as, and so is every other
    /// marker of the directory.
    fn own_marker(&self) -> Option<bool> {
        match self.reserved {
            Ok(Reserved::Inherited) => self.mine,
            _ => Some(false),
        }
    }
    /// What the custody directory holds: [`Place::ThisCycle`] where it holds no marker beside the one
    /// of the case's own process group, which counts as the case's own only under a reservation
    /// that the case inherited and where it reads as the lane's marker of that group, of the running
    /// boot and of this process ([`Exclusive::own_marker`]); [`Place::Other`] where it holds
    /// another's, and
    /// [`Place::Unread`] where the reservation is not shown, behind which the directory is not
    /// listed, or the case's group did not read.
    fn custody(&self) -> Place {
        let (entries, group) = self.markers;
        let Some(group) = group.filter(|_| self.reserved.is_ok()) else {
            return Place::Unread;
        };
        let own = format!("{group}.json");
        let mine = match self.own_marker() {
            None if entries.contains(&own) => return Place::Unread,
            mine => mine == Some(true),
        };
        let foreign = |name: &String| name.ends_with(".json") && (*name != own || !mine);
        match entries.iter().any(foreign) {
            true => Place::Other,
            false => Place::ThisCycle,
        }
    }

    /// The line of a check that shows exclusive use of the host, by its reads in their order. The case
    /// holds the
    /// lane's reservation. The custody directory holds no marker beside the one of the case's own
    /// process group, and that one only where it is the case's own ([`Exclusive::own_marker`]): a
    /// case that took the reservation itself reads every marker as another run's. No instance of the owner's unit beside the case's own stands in another state
    /// than `inactive` or `failed`. No other process executes the case's test executable, and outside
    /// the unit's control group no process executes the owner program, holds a node under `/dev/vfio`
    /// or holds a file of the hugepage directory. That directory holds no held directory of another
    /// state directory.
    ///
    /// # Errors
    ///
    /// The first read that does not show it, with what it found: the kill is then skipped.
    fn shown(&self) -> Result<String, String> {
        let reserved = match self.reserved? {
            Reserved::Inherited => "held through the lane's descriptor",
            Reserved::Taken(_) => "taken by this case",
        };
        let (entries, group) = self.markers;
        let group = group.ok_or("this process's group does not read")?;
        let own = format!("{group}.json");
        let mine = match self.own_marker() {
            None if entries.contains(&own) => {
                return Err(format!(
                    "the marker {own} of this case's group does not read"
                ));
            }
            mine => mine == Some(true),
        };
        let foreign = |name: &&String| name.ends_with(".json") && (**name != own || !mine);
        if let Some(marker) = entries.iter().find(foreign) {
            return Err(format!(
                "the custody directory holds the marker {marker} of another run"
            ));
        }
        let (listing, unit) = self.units;
        let stands = |line: &&str| {
            let mut words = line.split_whitespace();
            let other = words.next().is_some_and(|named| named != unit);
            other && !matches!(words.nth(1), Some("inactive" | "failed"))
        };
        if let Some(line) = listing.lines().find(stands) {
            return Err(format!(
                "another instance of the owner's unit stands: {line}"
            ));
        }
        let (processes, pid, program) = self.processes;
        let (pool, pools, held) = self.pool;
        // A process that did not read is one that no read below can hold to be unrelated.
        let unread = |process: &&Process| process.unread.is_some();
        if let Some(process) = processes.iter().find(unread) {
            let what = process.unread.unwrap_or_default();
            return Err(format!("process {} does not read: {what}", process.pid));
        }
        let this = processes.iter().find(|process| process.pid == pid);
        let this = this.and_then(|process| process.exe.as_deref());
        let this = linked(this.ok_or("this process's executable does not read")?);
        for process in processes.iter().filter(|process| process.pid != pid) {
            let (other, exe) = (process.pid, process.exe.as_deref().map(linked));
            if exe == Some(this) {
                return Err(format!(
                    "process {other} executes this case's test executable"
                ));
            }
            if in_unit(&process.cgroup, self.group) {
                continue;
            }
            if exe.and_then(std::path::Path::file_name) == Some(program) {
                return Err(format!(
                    "process {other} executes the owner program outside {unit}"
                ));
            }
            let node = |(_, file): &&(String, std::path::PathBuf)| {
                file.starts_with("/dev/vfio") || file.starts_with(pool)
            };
            if let Some((_, file)) = process.fds.iter().find(node) {
                return Err(format!("process {other} holds {}", file.display()));
            }
        }
        let another = |name: &&String| name.starts_with("kestrike-held-") && **name != held;
        if let Some(name) = pools.iter().find(another) {
            return Err(format!(
                "the hugepage directory holds {name}, the held pages of another state directory"
            ));
        }
        Ok(format!(
            "{EXCLUSIVE}the lane's reservation {reserved}; no marker of \
             another run; no other instance of the owner's unit; no other process of this case's \
             executable, and outside {unit} none of the owner program and no holder of a VFIO node or \
             of the hugepage directory; no held pages of another state directory"
        ))
    }
}

/// What the check of retained state read of the owner's state directory, ahead of a kill.
#[derive(Clone, Copy)]
struct Retained<'r> {
    /// The readiness line of the child to be killed.
    serving: &'r str,
    /// The children of the supervisor's record, in the record's order, `None` for a record that did not
    /// read.
    runs: Option<&'r [crate::bind::supervise::Run]>,
    /// Whether the process of the record's newest child runs, by the one probe that the case made
    /// ahead of this check. The check judges this observation and the rows of the look print it
    /// ([`look_rows`]): neither asks the host again, so a row cannot say otherwise than the verdict
    /// under which the kill goes on.
    running: bool,
    /// Whether the process of the record's newest child holds the owner lock of the state directory
    /// ([`holds_lock`]), `None` where the table lists no such process, the lock's file has no path, or
    /// the process is not shown to hold none.
    lock: Option<bool>,
    /// The bytes of the state directory's open file and of its registrant file, `None` for one that did
    /// not read.
    files: [Option<&'r [u8]>; 2],
    /// The note of the state directory's kill file, `Some(None)` where no kill file stands and `None`
    /// where the file did not read as a note.
    kill: Option<Option<&'r crate::bind::supervise::Killed>>,
    /// How many entries the state directory's file store holds, 0 where its name links nothing, `None`
    /// where it did not list.
    stored: Option<usize>,
    /// The volume that the case read as zeros whole ahead of its `start` ([`Cleared`]), `None` where
    /// it made no such read.
    cleared: Option<&'r Cleared>,
    /// The serial and the capacity of the nvme entry of the state directory's mappings record, which
    /// the bind behind the case's start wrote; `None` where the record did not read or holds none.
    bound: Option<(&'r str, u64)>,
}

impl Retained<'_> {
    /// The volume that the open file and the registrant file of the serving child both name, `None`
    /// where one of the two did not read or the two name different volumes.
    fn volume(&self) -> Option<String> {
        let [open, registrant] = self.files;
        let (opened, _) = opened_as(open?)?;
        let (held, _, _) = registered(registrant?)?;
        (opened == held).then_some(opened)
    }

    /// What the open file shows of the volume's two root slots: [`Place::ThisCycle`] where it names the
    /// child of the readiness line and reads `opened fresh` at tenure 1.2, the open that reset both
    /// roots under this cycle's first tenure; [`Place::Other`] for every other open; and
    /// [`Place::Unread`] for a file that did not read.
    fn roots(&self) -> Place {
        let Some(open) = self.files[0] else {
            return Place::Unread;
        };
        let named = |key: &str| {
            let mut words = self.serving.split_whitespace();
            words.find_map(|word| word.strip_prefix(key))
        };
        let child = named("volume=").zip(named("incarnation="));
        let own = opened_as(open)
            .zip(child)
            .is_some_and(|((held, number), child)| {
                (held.as_str(), number.to_string().as_str()) == child
            });
        let first = OpenLine::Accepted(Opened::Fresh, (1, FIRST_EPOCH));
        match own && OpenLine::of(open) == Some(first) {
            true => Place::ThisCycle,
            false => Place::Other,
        }
    }

    /// The line of a check that shows the kill, and a next start that is refused behind it, to alter no
    /// state that is retained: each place the check reads holds this cycle's state alone. The
    /// supervisor's record holds one child, the readiness line's: the cycle's reset emptied the record,
    /// and this child is the cycle's first start. It serves now, as the takeover's read ahead of its
    /// mask holds a child ([`killed_child`]): its last status reads `Serving`, it has no end and its
    /// process runs. That child's process holds the owner lock of the
    /// state directory, under which alone the watermark log and the local record are written. The open
    /// file names that child and reads `opened fresh`
    /// at tenure 1.2, the first tenure of the seed's generation: the child loaded nothing that an
    /// earlier tenure wrote, so the volume's cache state is this cycle's. The registrant file names that
    /// child, and its holder is the child's own pair. No entry of a file store stands, and no kill file
    /// whose note names a child of the record: a reset leaves the kill file, so the note of an earlier
    /// cycle's kill stands over an emptied record, names none of its children and is passed, with a
    /// clause of its own in the line.
    /// The line names what the check does not show and what it did not read.
    ///
    /// # Errors
    ///
    /// The clause of the first read that does not show it, for the line of a skipped kill: that the kill
    /// could alter state that is retained, with what the read found, or that a place which did not read
    /// is not shown to be this cycle's alone.
    fn shown(&self) -> Result<String, String> {
        let altered =
            |found: String| format!("the kill could alter state that is retained: {found}");
        let unshown = |unread: &str| {
            format!(
                "the state the kill could alter is not shown to be this cycle's alone: {unread}"
            )
        };
        let (volume, incarnation): (&str, u64) =
            line_child(self.serving).ok_or_else(|| unshown("the readiness line names no child"))?;
        let own = |named: &str, number: u64| (named, number) == (volume, incarnation);
        let runs = self
            .runs
            .ok_or_else(|| unshown("the supervisor's record does not read"))?;
        sole_recorded(runs, (volume, incarnation)).map_err(altered)?;
        // That child serves now: one that left its service, ended or runs no more is no owner that a
        // kill of an owner is sent to.
        if let Err(other) = killed_child(runs, self.serving, false, &|_| self.running) {
            return Err(altered(other));
        }
        match self.lock {
            Some(true) => {}
            Some(false) => {
                return Err(altered(
                    "the record's one child does not hold the owner lock of the state directory"
                        .to_owned(),
                ));
            }
            None => return Err(unshown("the holder of the owner lock does not read")),
        }
        let [open, registrant] = self.files;
        let open = open.ok_or_else(|| unshown("the open file does not read"))?;
        let first = OpenLine::Accepted(Opened::Fresh, (1, FIRST_EPOCH));
        let opened = opened_as(open).filter(|(named, number)| own(named, *number));
        if opened.is_none() || OpenLine::of(open) != Some(first) {
            return Err(altered(format!(
                "the open of the child to be killed is not a fresh one at tenure 1.2: {}",
                String::from_utf8_lossy(open).trim_end()
            )));
        }
        let registrant = registrant.ok_or_else(|| unshown("the registrant file does not read"))?;
        let text = String::from_utf8_lossy(registrant);
        let word = |key: &str| {
            text.split_whitespace()
                .find_map(|word| word.strip_prefix(key))
        };
        let held = registered(registrant).filter(|(named, number, _)| own(named, *number));
        let holder = held.and(word("holder=")).filter(|holder| *holder != "none");
        // The holder is the child's own pair: the pair of its own record and of its local record.
        let own_pair = holder == word("own=") && holder == word("local=");
        if holder.is_none() || !own_pair {
            return Err(altered(format!(
                "the reservation's holder is not the own pair of the child to be killed: {}",
                text.trim_end()
            )));
        }
        let earlier = match self.kill {
            Some(None) => false,
            Some(Some(note)) if runs.iter().any(|run| note.names(run)) => {
                return Err(altered(
                    "the kill file's note names a child of the supervisor's record".to_owned(),
                ));
            }
            Some(Some(_)) => true,
            None => return Err(unshown("the kill file does not read as a note")),
        };
        let kill = match earlier {
            true => {
                "the kill file holds the note of an earlier cycle, which names no child of the record"
            }
            false => "no kill file stands",
        };
        match self.stored {
            Some(0) => {}
            Some(entries) => {
                return Err(altered(format!(
                    "the state directory's file store holds {entries} entries"
                )));
            }
            None => return Err(unshown("the file store's directory does not list")),
        }
        match (self.cleared, self.volume()) {
            (Some(read), Some(served)) if read.volume == served => {}
            (None, _) => return Err(unshown("the volume was not read ahead of the start")),
            (Some(read), served) => {
                let (read, served) = (&read.volume, served.as_deref().unwrap_or("none"));
                return Err(altered(format!(
                    "the volume that the case read as zeros whole, {read}, is not the one that \
                     the serving child's open file and registrant file name, {served}"
                )));
            }
        }
        // The device that the case read is the one that the bind bound, by its serial and capacity.
        match self.cleared.zip(self.bound) {
            Some((read, bound)) if (read.serial.as_str(), read.capacity) == bound => {}
            Some((read, (serial, capacity))) => {
                return Err(altered(format!(
                    "the device that the case read as zeros whole, serial={} of {} bytes, is not \
                     the one of the mappings record, serial={serial} of {capacity} bytes",
                    read.serial, read.capacity
                )));
            }
            None => return Err(unshown("the mappings record names no device that reads")),
        }
        Ok(format!(
            "{UNRETAINED}the supervisor's record holds the one child of the \
             readiness line, volume={volume} incarnation={incarnation}; its open is a fresh one at \
             tenure 1.2; the reservation's holder is its own pair; it holds the owner lock of the \
             state directory; {kill}; no file store stands; its volume is the one that the \
             case read as zeros whole ahead of its start, by its name and by the serial and the \
             capacity of the mappings record; not shown: that no other process \
             held that lock between the look ahead of the start and this child's own lock, where the \
             bind tool of the case's start takes it and gives it back; not read: the store's table"
        ))
    }
}

/// Whether the process `child` holds the exclusive lock of the file `lock` through one of its
/// descriptors: a descriptor of it names that file, and the descriptor's `fdinfo` text, which `fdinfo`
/// gives by the descriptor's number, shows the lock ([`flocked`]). `None` where no descriptor shows
/// the lock and the process is not shown to hold none: the `fdinfo` of a descriptor that names the
/// file did not read, or the process itself did not read whole.
fn holds_lock(
    child: &Process,
    lock: &std::path::Path,
    fdinfo: &dyn Fn(&str) -> Option<String>,
) -> Option<bool> {
    let named = |(_, file): &&(String, std::path::PathBuf)| file == lock;
    let mut unread = child.unread.is_some();
    for (number, _) in child.fds.iter().filter(named) {
        match fdinfo(number) {
            Some(text) if flocked(&text) => return Some(true),
            Some(_) => {}
            None => unread = true,
        }
    }
    (!unread).then_some(false)
}

/// Whether a process of `table`, the host's processes, holds the exclusive lock of the file `lock`
/// ([`holds_lock`]); `fdinfo` gives the `fdinfo` text of a process's descriptor by the process's ID and
/// the descriptor's number. `None` where no process shows the lock and one is not shown to hold none.
fn lock_held(
    table: &[Process],
    lock: &std::path::Path,
    fdinfo: &dyn Fn(u32, &str) -> Option<String>,
) -> Option<bool> {
    let holds = |process: &Process| {
        let theirs = |number: &str| fdinfo(process.pid, number);
        holds_lock(process, lock, &theirs)
    };
    let answers: Vec<Option<bool>> = table.iter().map(holds).collect();
    match answers.contains(&Some(true)) {
        true => Some(true),
        false => (!answers.contains(&None)).then_some(false),
    }
}

/// What a read found of one place that a kill can alter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// What the cycle's reset left, with nothing behind it.
    New,
    /// This cycle's state alone, behind its reset.
    ThisCycle,
    /// State of another origin, or state that the read cannot hold to this cycle.
    Other,
    /// The read failed or was not made.
    Unread,
}

impl Place {
    /// The word of a row for what the read found.
    fn word(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::ThisCycle => "this-cycle",
            Self::Other => "other",
            Self::Unread => "unread",
        }
    }
}

/// What the look ahead of a kill form's `start` read of the owner's state directory.
#[derive(Clone, Copy)]
struct Ahead<'a> {
    /// The bytes of the watermark log, `None` for a log that did not read as a bounded regular file.
    log: Option<&'a [u8]>,
    /// The names of the state directory's entries, `None` for a directory that did not list.
    entries: Option<&'a [String]>,
}

impl Ahead<'_> {
    /// What the watermark log holds: [`Place::New`] for the reset's first record alone, the empty
    /// watermark, as on a host that seeds nothing; [`Place::ThisCycle`] for that record raised by the
    /// seed alone, whose one mark is shard 1's at generation 1 with no attempt: the seed leaves no
    /// mark of a coverage page, so a log that holds one has been read under since the seed;
    /// [`Place::Other`] for every other log that decodes; and [`Place::Unread`] for one that did not
    /// read or does not decode. Where `opened`, behind the cycle's own opens, the shard's mark is held
    /// to generation 1 alone, with whatever attempts those opens left, and the marks of that shard's
    /// coverage pages stand beside it.
    fn log(&self, opened: bool) -> Place {
        use crate::storage::store::Watermark;
        let read = |bytes| {
            Some((
                Watermark::decode(bytes).ok()?,
                Watermark::listed(bytes).ok()?,
            ))
        };
        let Some((mark, marks)) = self.log.and_then(read) else {
            return Place::Unread;
        };
        if mark == Watermark::default() {
            return Place::New;
        }
        let shard = crate::net::ownership::Shard::new(1).expect("shard 1");
        let seeded = mark.shard_mark(shard).map(|(_, value)| value);
        let seeded = seeded.is_some_and(|(g, attempts)| g == 1 && (opened || attempts == 0));
        let own = |line: &String| {
            line.starts_with("shard 1: ") || (opened && line.starts_with("page 1#"))
        };
        match seeded && marks.iter().skip(1).all(own) {
            true => Place::ThisCycle,
            false => Place::Other,
        }
    }

    /// Whether a local record of the volume stands: [`Place::New`] where no entry of the state
    /// directory opens with the record's name, which its refusal, unconfirmed and staging entries open
    /// with as well; [`Place::Other`] where one does; [`Place::Unread`] for a directory that did not
    /// list.
    fn record(&self) -> Place {
        let local = |name: &String| name.starts_with(crate::bind::AUTHORITY_NAME);
        match self.entries {
            None => Place::Unread,
            Some(names) if names.iter().any(local) => Place::Other,
            Some(_) => Place::New,
        }
    }

    /// The look's two rows: what the watermark log holds and whether a local record stands.
    fn rows(&self) -> [String; 2] {
        [
            row("LOOK", &["place", "watermark-log", self.log(false).word()]),
            row("LOOK", &["place", "local-record", self.record().word()]),
        ]
    }

    /// The line of a look that shows the state directory to hold this cycle's state alone ahead of the
    /// cycle's first start: the log holds what the reset recorded, or that raised by the seed alone,
    /// and no local record stands.
    ///
    /// # Errors
    ///
    /// Why the look does not show it, for the line of a start that is skipped.
    fn shown(&self) -> Result<String, String> {
        let log = match self.log(false) {
            Place::New => "the watermark log holds the reset's first record alone",
            Place::ThisCycle => {
                "the watermark log holds, behind the reset's first record, the seed's one mark \
                 alone, of shard 1 at generation 1 with no attempt"
            }
            Place::Other => {
                return Err(
                    "the watermark log holds a mark beyond the reset's first record and the seed's"
                        .to_owned(),
                );
            }
            Place::Unread => {
                return Err(
                    "the watermark log does not read as a bounded regular file that decodes"
                        .to_owned(),
                );
            }
        };
        match self.record() {
            Place::New => Ok(format!(
                "observe: retained state ahead of the start: {log}; no local record stands"
            )),
            Place::Unread => Err("the state directory does not list".to_owned()),
            Place::ThisCycle | Place::Other => {
                Err("a local record stands ahead of the cycle's first start".to_owned())
            }
        }
    }
}

/// The look ahead of a kill form's `start` at the state directory `state` ([`Ahead::shown`]), whose two
/// rows and whose line
/// it prints: the watermark log read as a bounded regular file with no wait, and the directory's listing.
///
/// # Panics
///
/// With the line `start skipped: ...` and why the look does not show it, printed first. Its caller has
/// bound nothing and started no unit.
fn looked_ahead(state: &std::path::Path) {
    let log = state.join(crate::host::owner_store::WATERMARK_NAME);
    let log = crate::bind::Host::bytes_of(&log, crate::storage::store::Watermark::FILE_MAX);
    let entries = listed(state);
    let ahead = Ahead {
        log: log.as_deref(),
        entries: entries.as_deref().ok(),
    };
    for row in ahead.rows() {
        eprintln!("{row}");
    }
    match ahead.shown() {
        Ok(line) => eprintln!("{line}"),
        Err(why) => {
            let line = format!(
                "start skipped: the state directory is not shown to hold this cycle's state alone: {why}"
            );
            eprintln!("{line}");
            panic!("{line}");
        }
    }
}

/// One row of a kill form's look or of its run, as the one who orders a kill cuts it from the case's
/// standard error: the tag, `LOOK` or `RUN`, and the row's fields, one tab between two.
fn row(tag: &str, fields: &[&str]) -> String {
    format!("{tag}\t{}", fields.join("\t"))
}

/// The two rows of a host's own state at a look, for the role `side`, `owner` or `standby`: whether the
/// check of exclusive use showed the host to carry this run alone, and the running boot's id. `sole` is
/// the check's answer, `None` where a read ahead of it failed: `yes` for a check that showed it, `no`
/// for one whose read found another run or use, and `unread` for a read that failed, which the check's
/// reason states in the words `does not read`.
fn host_rows(side: &str, sole: Option<&Result<String, String>>, boot: Option<&str>) -> [String; 2] {
    let sole = match sole {
        Some(Ok(_)) => "yes",
        Some(Err(reason)) if !reason.contains("does not read") => "no",
        _ => "unread",
    };
    [
        row("LOOK", &["host", side, "sole", sole]),
        row("LOOK", &["host", side, "boot", boot.unwrap_or("unread")]),
    ]
}

/// The rows of the look ahead of a kill's signal on the owner's host, in their order, and the first row
/// of the run, the boot's id at the look. `owners` is the configuration's count of owners; `sole` and
/// `custody` are the check of exclusive use's answer and its reading of the custody directory; `retained`
/// is the check of retained state with its answer; `boot` is the running boot's id and `iommu` the
/// host's read of its IOMMU class. A value whose read failed or was not made is `None`, and its row
/// reads `unread`: no row is left out. The state directory reads `this-cycle` only where the check of
/// retained state holds, behind a look ahead of the start that held, which every caller has passed.
/// The volume's two rows stand only where the check of retained state holds, since that check alone
/// holds the child's two files to the child of the readiness line: `volume id` then reads the volume
/// that both files name, and the volume reads `this-cycle cleared-whole` with what the read ahead of
/// the start showed, `cleared`, where that read's volume is that one; else both read `unread`. The
/// fresh open
/// is the row `volume-roots`. No row is of the store's table. The status row is written from the
/// observation that the check of retained state judged ([`Retained::running`]), and the rows make
/// no probe of their own.
fn look_rows(
    owners: Option<u8>,
    (sole, custody): (Option<&Result<String, String>>, Place),
    retained: Option<(&Retained<'_>, &Result<String, String>)>,
    cleared: Option<&Cleared>,
    boot: Option<&str>,
    iommu: Option<bool>,
) -> Vec<String> {
    let unread = "unread";
    let config = owners.map(|owners| owners.to_string());
    // One process of one owner has one phase; the record holds no status an owner of several.
    let runs = retained.and_then(|(kept, _)| kept.runs.zip(Some(kept.running)));
    let status = runs.filter(|_| owners == Some(1)).map(|(runs, running)| {
        let serving = runs.last().is_some_and(|run| serves_now(run, &|_| running));
        ["0", "1"][usize::from(serving)]
    });
    let iommu = match iommu {
        Some(false) => "none",
        Some(true) => "present",
        None => unread,
    };
    let held = retained.filter(|(_, shown)| shown.is_ok());
    let volume = held.and_then(|(kept, _)| kept.volume());
    let cleared = cleared.filter(|read| volume.as_deref() == Some(read.volume.as_str()));
    let state = match retained {
        Some((_, Ok(_))) => Place::ThisCycle,
        Some((_, Err(clause))) if clause.starts_with("the kill could alter") => Place::Other,
        _ => Place::Unread,
    };
    let roots = retained.map_or(Place::Unread, |(kept, _)| kept.roots());
    let [alone, booted] = host_rows("owner", sole, boot);
    vec![
        row(
            "LOOK",
            &["owners", "config", config.as_deref().unwrap_or(unread)],
        ),
        row("LOOK", &["owners", "status", status.unwrap_or(unread)]),
        alone,
        booted,
        row("LOOK", &["host", "owner", "iommu", iommu]),
        row(
            "LOOK",
            &["volume", "id", volume.as_deref().unwrap_or(unread)],
        ),
        row("LOOK", &["place", "state-directory", state.word()]),
        volume_row(cleared),
        row("LOOK", &["place", "volume-roots", roots.word()]),
        row("LOOK", &["place", "custody-directory", custody.word()]),
        row("LOOK", &["place", "cell-directories", unread]),
        row("RUN", &["boot", "owner", boot.unwrap_or(unread)]),
    ]
}

/// The rows of the two checks ahead of a kill, each with the second of UTC at which its reads were
/// made, `seconds`, in the form of the signal's row, or `unread` for a sample of the clock that did
/// not read: `check exclusive-use` and `check retained-state`,
/// each `ok` for a check that holds, `failed` for one whose read found what refuses the kill, and
/// `unread` for one whose read failed or was not made, `None` among them. The check of exclusive use
/// states a read that failed in the words `does not read`, and the check of retained state states
/// what it found as state that the kill could alter. No signal follows a row that is not `ok`.
fn check_rows(
    exclusive: Option<&Result<String, String>>,
    retained: Option<&Result<String, String>>,
    seconds: [Option<u64>; 2],
) -> [String; 2] {
    let exclusive = match exclusive {
        Some(Ok(_)) => "ok",
        Some(Err(reason)) if !reason.contains("does not read") => "failed",
        _ => "unread",
    };
    let retained = match retained {
        Some(Ok(_)) => "ok",
        Some(Err(clause)) if clause.starts_with("the kill could alter") => "failed",
        _ => "unread",
    };
    let [first, second] = seconds.map(|second| second.map_or_else(|| "unread".to_owned(), stamped));
    [
        row("RUN", &["check", "exclusive-use", exclusive, &first]),
        row("RUN", &["check", "retained-state", retained, &second]),
    ]
}

/// The rows of the supervisor's record at a case's end, one a child in the record's order: `start`, the
/// child's place in the record from 1, and its end as the record holds it, `signal=9` or `exit=10`. A
/// child with no end reads `custody-kept` where the record holds a custody line of it, whatever status
/// follows that line; otherwise `serving` where its last status reads that phase, `left-serving` where it
/// reached that phase and reads another, and `started` where it did not reach it, each
/// only where its process runs, as `running` reads it; where it runs no more it reads `no-end`, as a
/// child whose supervisor was ended with it leaves the record. One row `start unread` for a record that
/// did not read.
fn start_rows(
    runs: Option<&[crate::bind::supervise::Run]>,
    running: &dyn Fn(&crate::bind::supervise::Run) -> bool,
) -> Vec<String> {
    let Some(runs) = runs else {
        return vec![row("RUN", &["start", "unread"])];
    };
    let ended = |(at, run): (usize, &crate::bind::supervise::Run)| {
        let end = match (&run.end, run.serving_us) {
            (Some(end), _) => end.waited.to_string(),
            (None, _) if !running(run) => "no-end".to_owned(),
            (None, _) if run.custody => "custody-kept".to_owned(),
            (None, Some(_)) if left_service(run).is_some() => "left-serving".to_owned(),
            (None, Some(_)) => "serving".to_owned(),
            (None, None) => "started".to_owned(),
        };
        row("RUN", &["start", &(at + 1).to_string(), &end])
    };
    runs.iter().enumerate().map(ended).collect()
}

/// The row of a kill's marker that stays behind the case's end: `marker kept` with the boot's id that
/// the marker's bytes `marker` hold, and `marker unread` for a marker that did not read or holds none.
fn marker_row(marker: Option<&[u8]>) -> String {
    let held = marker.and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
    match held.as_ref().and_then(|held| held["boot"].as_str()) {
        Some(boot) => row("RUN", &["marker", "kept", boot]),
        None => row("RUN", &["marker", "unread"]),
    }
}

/// What a case read behind its stop at an end where the cycle is not met, with a start that may have
/// begun ahead of that stop.
#[derive(Clone, Copy)]
struct Unmet<'u> {
    /// The children of the supervisor's record, `None` for a record that did not read.
    runs: Option<&'u [crate::bind::supervise::Run]>,
    /// Whether the process of a child of the record runs.
    running: &'u dyn Fn(&crate::bind::supervise::Run) -> bool,
    /// The unit's `ActiveState` as the service manager states it, `None` where the read failed.
    unit: Option<&'u str>,
    /// The bytes of the kill's marker, `None` where it did not read.
    marker: Option<&'u [u8]>,
    /// Whether a process of the host holds the owner lock of the state directory, `None` where the
    /// process table did not read or a process is not shown to hold none.
    held: Option<bool>,
    /// The state directory's watermark log and its listing, read again.
    state: Ahead<'u>,
}

impl Unmet<'_> {
    /// The rows of that end, which show four things of a start that began ahead of the stop. It is
    /// recorded: one row a child ([`start_rows`]). The unit is stopped: `unit stopped` where it reads
    /// `inactive` or `failed`, `unit unread` where the read failed, and the state's own word otherwise.
    /// The host stays reserved: the marker's row with its boot ([`marker_row`]). And the places that
    /// start could write, the state directory's, read again while no owner holds its lock: `lock free`,
    /// `held` or `unread`; the watermark log, `this-cycle` where it holds shard 1's mark at generation 1
    /// and its coverage pages alone, whatever attempts the cycle's own opens left; the local record,
    /// `this-cycle` where one stands, behind a look ahead of the start that showed none, and `new`
    /// where none does, the record's staging entry alone among them, which is no record; and the state
    /// directory, `this-cycle` only where both read so, the record read and the lock is free, and `new`
    /// where the log or the local record reads `new` and neither holds another's.
    fn rows(&self) -> Vec<String> {
        let unit = match self.unit {
            Some("inactive" | "failed") => "stopped",
            Some(state) => state,
            None => "unread",
        };
        let lock = match self.held {
            Some(false) => "free",
            Some(true) => "held",
            None => "unread",
        };
        let log = self.state.log(true);
        let staging = [crate::bind::AUTHORITY_NAME, ".tmp"].concat();
        let stands =
            |name: &String| name.starts_with(crate::bind::AUTHORITY_NAME) && *name != staging;
        let record = match self.state.entries {
            None => Place::Unread,
            Some(names) if names.iter().any(stands) => Place::ThisCycle,
            Some(_) => Place::New,
        };
        let unread = self.runs.is_none() || self.held.is_none();
        let state = match (log, record) {
            (Place::Unread, _) | (_, Place::Unread) => Place::Unread,
            _ if unread => Place::Unread,
            (Place::Other, _) => Place::Other,
            _ if self.held == Some(true) => Place::Other,
            (Place::ThisCycle, Place::ThisCycle) => Place::ThisCycle,
            _ => Place::New,
        };
        let mut rows = start_rows(self.runs, self.running);
        rows.extend([
            row("RUN", &["unit", unit]),
            marker_row(self.marker),
            row("RUN", &["lock", lock]),
            row("RUN", &["place", "watermark-log", log.word()]),
            row("RUN", &["place", "local-record", record.word()]),
            row("RUN", &["place", "state-directory", state.word()]),
        ]);
        rows
    }
}

/// The most seconds that a kill form's read of its whole volume takes: behind them the read ends, and
/// the volume reads `unread`.
const CLEARED_SECONDS: u64 = 1_500;

/// The bytes of one piece of that read.
const PIECE_BYTES: usize = 4 << 20;

/// The device that the bind command `bind` names, as the bind tool reads its own words: the volume
/// behind `--volume`, with the kind behind `--kind` and the serial behind `--serial` where they stand.
/// `None` where the words hold no `--volume`, hold one of the three twice or with no value behind it,
/// or name a kind that is none.
fn bind_device<'b>(bind: &[&'b str]) -> Option<crate::bind::DeviceRequest<'b>> {
    let value = |name: &str| {
        let mut places = bind.iter().enumerate().filter(|(_, word)| **word == name);
        let found = places.next().map(|(at, _)| bind.get(at + 1).copied());
        match (found, places.next()) {
            (None, _) => Some(None),
            (Some(Some(value)), None) => Some(Some(value)),
            _ => None,
        }
    };
    let volume = value("--volume")??;
    let kind = match value("--kind")? {
        Some(kind) => Some(crate::bind::DeviceKind::parse(kind)?),
        None => None,
    };
    let serial = value("--serial")?;
    Some(crate::bind::DeviceRequest::stated(kind, volume, serial))
}

/// Reads `source` to its end in pieces of the length of `piece`, holds every byte it reads to zero and
/// the count of those bytes to the device's size, and gives that count with the seconds the read took.
/// `end` is the end of the opened device and `capacity` the capacity that the device's resolution
/// gave: the two are held equal ahead of the read, and a size of 0 is no volume. `elapsed`
/// gives the seconds since the read began, and the read ends where they pass [`CLEARED_SECONDS`]. The
/// bound is tested between pieces and once more behind the last: no read of a piece is ended by it,
/// and a read whose last piece outran it is refused all the same.
///
/// # Errors
///
/// Why the source is not shown to hold its capacity in bytes of zeros: an end that is not the
/// capacity, a capacity of 0, the bound that was passed, a read that
/// failed, the place of the first byte that is not zero, or the byte at which the read ended where that
/// is not the size.
fn cleared(
    source: &mut dyn std::io::Read,
    piece: &mut [u8],
    (end, size): (u64, u64),
    elapsed: &mut dyn FnMut() -> u64,
) -> Result<(u64, u64), String> {
    if end != size {
        return Err(format!(
            "the device ends at byte {end} and its capacity reads {size}"
        ));
    }
    if size == 0 {
        return Err("the device holds no byte: a capacity of 0 is no volume".to_owned());
    }
    let zeros = vec![0_u8; piece.len()];
    let passed = |read: u64| {
        format!("the read passed its bound of {CLEARED_SECONDS} s at byte {read} of {size}")
    };
    let mut read = 0_u64;
    loop {
        if elapsed() > CLEARED_SECONDS {
            return Err(passed(read));
        }
        let got = match source.read(piece) {
            Ok(0) => break,
            Ok(got) => got,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("the read failed at byte {read}: {error}")),
        };
        if piece[..got] != zeros[..got] {
            let first = piece[..got].iter().position(|byte| *byte != 0);
            let at = read + first.map_or(0, |at| at as u64);
            return Err(format!("the byte at {at} is not zero"));
        }
        read += got as u64;
    }
    if read != size {
        return Err(format!("the read ended at byte {read} of {size}"));
    }
    let seconds = elapsed();
    if seconds > CLEARED_SECONDS {
        return Err(passed(read));
    }
    Ok((read, seconds))
}

/// What a kill form's read of its whole volume showed ahead of its `start`: the volume's ID in its
/// `vol-` form, as the bind command's word gives it, the bytes read as zeros, and the seconds; and the
/// device that was read, by the serial and the capacity that its resolution gave.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cleared {
    volume: String,
    bytes: u64,
    seconds: u64,
    serial: String,
    capacity: u64,
}

/// The row of the volume: `this-cycle cleared-whole` with the volume's ID, the bytes and the seconds
/// where the case read the whole volume as zeros, and `unread` with no word behind it otherwise.
fn volume_row(cleared: Option<&Cleared>) -> String {
    let Some(cleared) = cleared else {
        return row("LOOK", &["place", "volume", "unread"]);
    };
    let (bytes, seconds) = (cleared.bytes.to_string(), cleared.seconds.to_string());
    let read = [
        "this-cycle",
        "cleared-whole",
        &cleared.volume,
        &bytes,
        &seconds,
    ];
    row("LOOK", &[&["place", "volume"][..], &read[..]].concat())
}

/// Reads the whole volume that the bind command `bind` names, ahead of a kill form's `start`, and gives
/// what it showed with its line. The device is found by the bind tool's own resolution of the bind
/// command's volume, and held by the tool's own claim: the namespace's node, opened for reading alone
/// and exclusively, on the device number that sysfs names. Under the claim the volume is resolved once
/// more, and the two resolutions are held equal whole, so the device that is held is the one that was
/// found. The read goes through a second open of
/// that same device past the page cache, in pieces of [`PIECE_BYTES`]. Three figures are held equal:
/// the resolution's capacity, the end of the opened device, and the bytes read. Both descriptors close
/// with this call, ahead of the bind.
///
/// # Errors
///
/// Why the volume is not shown to be cleared whole: the bind command names no one volume, the
/// resolution or the claim refused, the device's end is not its capacity, or what [`cleared`] gives.
fn volume_read(bind: &[&str]) -> Result<(Cleared, String), String> {
    use std::io::Seek;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let request = bind_device(bind).ok_or("the bind command names no one volume")?;
    let volume = crate::bind::serial_of(request.volume).ok_or("the volume's ID is none")?;
    let volume = format!("vol-{}", &volume["vol".len()..]);
    let host = crate::bind::Host::system();
    let found = host.resolve(&request);
    let found = found.map_err(|refused| format!("the resolution of {volume}: {refused:?}"))?;
    let (namespace, serial) = (found.namespace.as_str(), found.serial.as_str());
    let claim = host.check_unused(namespace);
    let claim = claim.map_err(|refused| format!("the claim of {namespace}: {refused:?}"))?;
    if host.resolve(&request).ok().as_ref() != Some(&found) {
        return Err(format!(
            "the resolution of {volume} under the claim of {namespace} does not give the device \
             that was found"
        ));
    }
    let unopened = |error: std::io::Error| format!("the direct open of {namespace}: {error}");
    let mut options = std::fs::OpenOptions::new();
    options.read(true).custom_flags(libc::O_DIRECT);
    let mut device = options
        .open(format!("/proc/self/fd/{}", claim.as_raw_fd()))
        .map_err(unopened)?;
    let end = device.seek(std::io::SeekFrom::End(0)).map_err(unopened)?;
    device.rewind().map_err(unopened)?;
    // A buffer on the boundary of a page, inside a vector that is one page longer than a piece.
    let mut space = vec![0_u8; PIECE_BYTES + 4096];
    let at = space.as_ptr().align_offset(4096);
    let since = Instant::now();
    let piece = &mut space[at..at + PIECE_BYTES];
    let sizes = (end, found.capacity);
    let (bytes, seconds) = cleared(&mut device, piece, sizes, &mut || since.elapsed().as_secs())?;
    let line = format!(
        "observe: volume cleared whole: {volume} on {namespace} serial={serial}: {bytes} bytes read \
         as zeros in {seconds} s"
    );
    let cleared = Cleared {
        volume,
        bytes,
        seconds,
        serial: serial.to_owned(),
        capacity: found.capacity,
    };
    Ok((cleared, line))
}

/// The read of a kill form's whole volume ahead of its `start` ([`volume_read`]), whose row and line
/// it prints.
///
/// # Panics
///
/// With the line `start skipped: ...` and why the volume is not shown to be cleared whole, printed
/// behind the row `unread`. Its caller has bound nothing and started no unit.
fn volume_cleared(bind: &[&str]) -> Cleared {
    match volume_read(bind) {
        Ok((cleared, line)) => {
            eprintln!("{}", volume_row(Some(&cleared)));
            eprintln!("{line}");
            cleared
        }
        Err(why) => {
            eprintln!("{}", volume_row(None));
            let line = format!("start skipped: the volume is not shown to be cleared whole: {why}");
            eprintln!("{line}");
            panic!("{line}");
        }
    }
}

/// The name of the marker by which a kill form's case reserves its host beyond its own end: one a unit.
fn marker_name(unit: &str) -> String {
    format!("kill-{unit}.json")
}

/// The line of that marker, in the form the lane's own writer gives a custody marker: one JSON object
/// with its members in order and a line feed. Its `pgid` is null and it holds the running boot's id, so
/// each sweep and controller of the lane reads the host as held until the marker is removed, and removes
/// it as another boot's once the host has booted (`held_custody` of the tools crate).
fn marker_line(boot: &str, profile: &str, unit: &str) -> String {
    let text = |value: &str| serde_json::to_string(value).expect("a JSON string");
    let custody = format!("exclusive use of this host for the kill of {unit}");
    let release = "the host has booted";
    format!(
        "{{\"boot\": {}, \"custody\": {}, \"pgid\": null, \"profile\": {}, \"release\": {}, \"role\": \"owner\"}}\n",
        text(boot),
        text(&custody),
        text(profile),
        text(release)
    )
}

/// The bytes of the marker `name` of the custody directory `custody`, read as a bounded regular file
/// with no wait: `None` for a marker that does not read so, one that is absent among them.
fn marker_bytes(custody: &std::path::Path, name: &str) -> Option<Vec<u8>> {
    crate::bind::Host::bytes_of(&custody.join(name), OPEN_BYTES)
}

/// Whether `marker`, a marker's bytes, read as the marker that the lane wrote for the process group
/// `group` in the boot `boot` while the process `member` stood in it: one JSON object whose `pgid`
/// is the group, whose `boot` is that boot's id, and whose `members` hold the process's id with the
/// clock tick since boot that the process started in, as the lane's writer records each member of
/// the group at its write (`mark_custody` of the tools crate's `hardware_host`). A marker of the same
/// name that reads otherwise is another run's: a group's number comes again within one boot, and
/// the member holds the marker to this process.
fn group_marker(marker: &[u8], group: u32, boot: &str, (pid, tick): (u32, u64)) -> bool {
    let held = serde_json::from_slice::<Value>(marker).ok();
    held.is_some_and(|held| {
        held["pgid"].as_u64() == Some(u64::from(group))
            && held["boot"].as_str() == Some(boot)
            && held["members"][pid.to_string()].as_u64() == Some(tick)
    })
}

/// What a kill form says of a marker whose write was not confirmed behind its create.
const MARKER_LEFT: &str = "the marker may stand, whole or in part, and the next kill form on this host \
                           turns down on it until it is removed";

/// Writes the marker `name` with `line` in the custody directory `custody` and confirms the write: the
/// file is created by this call alone, synced with its directory, and read back as the line through
/// the bounded reader of a marker ([`marker_bytes`]).
///
/// # Errors
///
/// What failed. No signal follows a marker whose write is not confirmed. A create that failed made
/// no marker. Behind the create a write, a sync or the read back that fails leaves the marker where
/// it was created, whole or in part, and the words say so ([`MARKER_LEFT`]): the host then does not
/// stand as ahead of the kill, since the lane and the next kill form read that marker as another
/// run's.
fn marked(custody: &std::path::Path, name: &str, line: &str) -> Result<std::path::PathBuf, String> {
    marked_by(custody, name, line, &mut |file, bytes| {
        file.write_all(bytes)
    })
}

/// [`marked`], with `write` as the write of the marker's bytes into the file that the call created,
/// so that a case can fail that write.
fn marked_by(
    custody: &std::path::Path,
    name: &str,
    line: &str,
    write: &mut dyn FnMut(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
) -> Result<std::path::PathBuf, String> {
    let marker = custody.join(name);
    let failed = |error: std::io::Error| format!("the marker {}: {error}", marker.display());
    let left = |error: std::io::Error| format!("{}; {MARKER_LEFT}", failed(error));
    let mut file = std::fs::File::create_new(&marker).map_err(failed)?;
    write(&mut file, line.as_bytes()).map_err(left)?;
    file.sync_all().map_err(left)?;
    let directory = std::fs::File::open(custody).map_err(left)?;
    directory.sync_all().map_err(left)?;
    match marker_bytes(custody, name) {
        Some(read) if read == line.as_bytes() => Ok(marker),
        _ => Err(format!(
            "the marker {} does not read back; {MARKER_LEFT}",
            marker.display()
        )),
    }
}

/// The line of a kill that the check of exclusive use skipped, with its reason.
fn skipped(reason: &str) -> String {
    format!("kill skipped: exclusive use of this host is not shown: {reason}")
}

/// The acts ahead of a kill's signal, in their fixed order: the configuration's count of owners,
/// `owners`, since a process of several owners is killed in no case; the reads of exclusive use, whose
/// line or
/// refusal is `exclusive`; the reads of retained state, whose line or refusal is `retained`; the running
/// boot's id, `boot`, which the marker holds, so that no kill is sent with none; and then the marker's
/// write through `mark`, which is called only behind the three and is given that id. Gives the three
/// lines of the run's record: the two checks', and the reservation's with the marker's path and the
/// boot's id.
///
/// # Errors
///
/// The line of the skipped kill, with the reason of the first of the five that refused: a refusal at
/// one of the first four writes no marker. Its caller sends no signal behind an error.
fn reserved_ahead(
    owners: u8,
    exclusive: Result<String, String>,
    retained: Result<String, String>,
    boot: Option<&str>,
    mark: impl FnOnce(&str) -> Result<std::path::PathBuf, String>,
) -> Result<[String; 3], String> {
    if owners > 1 {
        return Err(format!(
            "kill skipped: the configuration states {owners} owners: a process of several owners \
             is killed in no case"
        ));
    }
    let exclusive = exclusive.map_err(|reason| skipped(&reason))?;
    let retained = retained.map_err(|clause| format!("kill skipped: {clause}"))?;
    let boot = boot.ok_or_else(|| skipped("the running boot's id does not read"))?;
    let marker = mark(boot).map_err(|unwritten| skipped(&unwritten))?;
    let marker = marker.display();
    let reserved = format!("{RESERVED}{marker} boot={boot}");
    Ok([exclusive, retained, reserved])
}

/// The names of the entries of `directory`, by one listing.
fn listed(directory: &std::path::Path) -> std::io::Result<Vec<String>> {
    let names = std::fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()));
    names.collect()
}

/// What the reads of exclusive use gave on this host, for the unit of one configuration ([`sole`]).
struct Sole {
    /// The configuration, as the owner's loader reads it.
    loaded: crate::host::config::Config,
    /// The host's processes, as the check's one walk read them.
    table: Vec<Process>,
    /// The check's line, or the reason for which exclusive use is not shown ([`Exclusive::shown`]).
    shown: Result<String, String>,
    /// What the custody directory holds ([`Exclusive::custody`]).
    custody: Place,
    /// The lane's reservation, where this case took it itself.
    taken: Option<std::fs::File>,
}

/// Makes the reads of exclusive use on this host for the owner program `binary` and the unit that reads
/// the configuration `config`, in the order of [`Exclusive::shown`], and gives the check's answer.
///
/// # Errors
///
/// The reason of a read that failed ahead of the check, which then was not made.
fn sole(binary: &str, config: &str) -> Result<Sole, String> {
    let unit = unit_of(config).ok_or("the configuration names no unit")?;
    let custody = std::path::Path::new(CUSTODY_DIR);
    let loaded = crate::host::config::Config::load(std::path::Path::new(config));
    let loaded = loaded.map_err(|refused| format!("{config}: {refused:?}"))?;
    let pid = std::process::id();
    let table = processes(std::path::Path::new("/proc"));
    let table = table.map_err(|error| format!("the process table: {error}"))?;
    let own = table.iter().find(|process| process.pid == pid);
    let own = own.ok_or("the process table does not list this process")?;
    let fdinfo = |number: &str| std::fs::read_to_string(format!("/proc/self/fdinfo/{number}")).ok();
    let reserved = reservation(custody, own, &fdinfo);
    // The reads behind a reservation that is not shown give way to its reason.
    let markers = match (&reserved, listed(custody)) {
        (Err(_), _) => Vec::new(),
        (Ok(_), Ok(names)) => names,
        (Ok(_), Err(error)) => return Err(format!("{CUSTODY_DIR}: {error}")),
    };
    let group = std::fs::read_to_string("/proc/self/stat").ok();
    let (status, units) = ran(
        "systemctl",
        &[
            "list-units",
            "--all",
            "--plain",
            "--no-legend",
            "kestrike-owner@*.service",
        ],
    );
    if status != Some(0) {
        return Err(format!(
            "the listing of the owner's units ended at {status:?}: {units}"
        ));
    }
    let show = ["show", "--property=ControlGroup", "--value", unit.as_str()];
    let (status, control) = ran("systemctl", &show);
    if status != Some(0) {
        return Err(format!(
            "the control group of {unit} does not read: systemctl ended at {status:?}: {control}"
        ));
    }
    // A holder of the pool is found by its descriptor's path, which the kernel gives resolved: the
    // hugepage directory is resolved once, so that one configured through a link matches its holders.
    let pool = std::fs::canonicalize(&loaded.hugepages).map_err(|error| {
        format!("the hugepage directory does not read: it does not resolve: {error}")
    })?;
    let pools = listed(&pool);
    let pools = pools.map_err(|error| format!("the hugepage directory: {error}"))?;
    let held = {
        use std::os::unix::fs::MetadataExt;
        let state = std::fs::metadata(&loaded.state);
        let state = state.map_err(|error| format!("the state directory: {error}"))?;
        format!("kestrike-held-{:x}-{:x}", state.dev(), state.ino())
    };
    let program = std::path::Path::new(binary).file_name();
    let program = program.ok_or("KESTRIKE_OWNER_BINARY names no file")?;
    let tick = group.as_deref().and_then(start_tick_of);
    let group = group.as_deref().and_then(group_of);
    let boot = crate::bind::Host::system().shown_instance_and_boot();
    // The marker under this group's name: none, one that reads as the lane's marker of this group,
    // boot and process or as another run's, or one that did not read, which no read holds to be
    // either.
    let mine = group.map_or(Some(false), |group| {
        let name = format!("{group}.json");
        if !markers.contains(&name) {
            return Some(false);
        }
        let held = marker_bytes(custody, &name)?;
        let (_, boot) = boot.as_ref()?;
        Some(group_marker(&held, group, boot, (pid, tick?)))
    });
    let check = Exclusive {
        reserved: reserved.as_ref().map_err(String::as_str),
        markers: (&markers, group),
        mine,
        units: (&units, &unit),
        group: control.trim_end(),
        processes: (&table, pid, program),
        pool: (&pool, &pools, &held),
    };
    let (shown, custody) = (check.shown(), check.custody());
    let taken = match reserved {
        Ok(Reserved::Taken(lock)) => Some(lock),
        _ => None,
    };
    Ok(Sole {
        loaded,
        table,
        shown,
        custody,
        taken,
    })
}

/// How many entries the file store of the state directory `state` holds: 0 where the store's name
/// links nothing, and the count of a real directory's entries. `None` for every other entry at that
/// name, a link among them, whatever it leads to, and for a directory that does not list.
fn stored_in(state: &std::path::Path) -> Option<usize> {
    let store = state.join(crate::soak::store::STORE_DIR);
    match store.symlink_metadata() {
        Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => Some(0),
        Ok(entry) if entry.file_type().is_dir() => {
            std::fs::read_dir(&store).ok().map(Iterator::count)
        }
        _ => None,
    }
}

/// Verifies and reserves exclusive use of this host right ahead of the kill of the owner whose unit reads
/// the configuration `config` and whose readiness line is `serving`, for the kill form of `profile`, in
/// this order ([`reserved_ahead`]): the reads of exclusive use ([`sole`], [`Exclusive::shown`]) and the
/// reads of retained state ([`Retained::shown`]), whose lines it prints; the running boot's id; then the
/// marker's write, confirmed ([`marked`]), whose line it prints. Ahead of those lines it prints the rows
/// of the look ([`look_rows`]), whichever way the checks answer. Its caller sends its signal only behind
/// this call's `Ok`, which gives the four words that name the child the check of retained state
/// judged (`Judged::words` of the supervise module): the record's one child, by its `start` line. A
/// signal's command that takes its child is given those words, so that it ends no other child.
/// The lane's reservation,
/// which the case holds or takes, stands to the end of the case's process; the marker stands until
/// [`exclusive_ended`] removes it, and behind every other end from the kill on it stays, to the host's
/// boot.
///
/// # Errors
///
/// The line `kill skipped: ...` with its reason, behind the rows, which it prints, where the
/// configuration states more
/// than one owner, where a read does not show exclusive
/// use ([`skipped`]), where a read shows state that is retained or does not show the state to be this
/// cycle's alone, where the boot's id does not read, or where the marker's write is not confirmed. Its
/// caller sends no signal behind such a line and prints it. The host stands as a case that ends ahead
/// of its kill leaves it, but for a marker that the line names as left ([`MARKER_LEFT`]).
fn reserve_exclusive(
    profile: &str,
    binary: &str,
    config: &str,
    serving: &str,
    (cleared, iommu): (&Cleared, Option<bool>),
) -> Result<[String; 4], String> {
    let boot = crate::bind::Host::system().shown_instance_and_boot();
    let boot = boot.map(|(_, boot)| boot);
    let sole = match sole(binary, config) {
        Ok(sole) => sole,
        Err(reason) => {
            // A read ahead of the checks failed: each row whose read was not made reads `unread`.
            for row in look_rows(
                None,
                (None, Place::Unread),
                None,
                None,
                boot.as_deref(),
                iommu,
            ) {
                eprintln!("{row}");
            }
            for row in check_rows(None, None, [utc_second(); 2]) {
                eprintln!("{row}");
            }
            return Err(skipped(&reason));
        }
    };
    let exclusive_at = utc_second();
    let unit = unit_of(config).expect("the unit that the reads of exclusive use named");
    let unit = unit.as_str();
    let custody = std::path::Path::new(CUSTODY_DIR);
    let (loaded, table) = (&sole.loaded, &sole.table);
    // The state directory's own files, each read as a bounded regular file with no wait.
    let state = loaded.state.as_path();
    let read = |name: &str| crate::bind::Host::bytes_of(&state.join(name), OPEN_BYTES);
    let files = [
        read(crate::bind::supervise::OPEN_NAME),
        read(crate::bind::supervise::REGISTRANT_NAME),
    ];
    let runs = recorded_whole(state).ok();
    // The owner lock's holder: the process of the record's newest child, by the walk's reading of its
    // descriptors and each one's `fdinfo` now.
    let lock = std::fs::canonicalize(state.join(crate::bind::LOCK_NAME)).ok();
    let newest = (runs.as_deref()).and_then(|runs| runs.last());
    let child = newest.and_then(|run| table.iter().find(|process| process.pid == run.start.pid));
    let lock = child.zip(lock.as_deref()).and_then(|(child, lock)| {
        let pid = child.pid;
        let theirs =
            |number: &str| std::fs::read_to_string(format!("/proc/{pid}/fdinfo/{number}")).ok();
        holds_lock(child, lock, &theirs)
    });
    let stored = stored_in(state);
    let note = crate::bind::supervise::killed(state).ok();
    // The device that the bind behind the start bound, as the mappings record states it.
    let bound = crate::bind::Mappings::ruled_at(state).ok();
    let bound = bound.as_ref().and_then(|mappings| mappings.nvme.as_ref());
    let bound = bound.map(|nvme| (nvme.serial.as_str(), nvme.capacity));
    let kept = Retained {
        serving,
        runs: runs.as_deref(),
        // The one probe of the newest child's process: the check judges it and the rows print it.
        running: newest.is_some_and(crate::bind::supervise::running),
        lock,
        files: files.each_ref().map(Option::as_deref),
        kill: note.as_ref().map(Option::as_ref),
        stored,
        cleared: Some(cleared),
        bound,
    };
    let mark = |boot: &str| {
        marked(
            custody,
            &marker_name(unit),
            &marker_line(boot, profile, unit),
        )
    };
    let retained = kept.shown();
    let retained_at = utc_second();
    let rows = look_rows(
        Some(loaded.owners),
        (Some(&sole.shown), sole.custody),
        Some((&kept, &retained)),
        Some(cleared),
        boot.as_deref(),
        iommu,
    );
    for row in rows {
        eprintln!("{row}");
    }
    // The two checks' own rows, each with the second at which its reads were made.
    let seconds = [exclusive_at, retained_at];
    for row in check_rows(Some(&sole.shown), Some(&retained), seconds) {
        eprintln!("{row}");
    }
    let lines = reserved_ahead(loaded.owners, sole.shown, retained, boot.as_deref(), mark)?;
    for line in lines {
        eprintln!("{line}");
    }
    // A lock that this case took stands to the end of its process.
    if let Some(lock) = sole.taken {
        std::mem::forget(lock);
    }
    // The check passed over the record's one child, which the probe read as one that runs: such a
    // child's `start` line holds its start tick.
    let judged = newest.and_then(crate::bind::supervise::Judged::of);
    let judged = judged.expect("a child that runs holds a start tick in its start line");
    Ok(judged.words())
}

/// Ends the reservation of [`reserve_exclusive`] behind a release that gave the host's devices back:
/// removes the marker of the unit that reads the configuration `config` and prints the line of its end.
///
/// # Panics
///
/// Where the marker is not removed: it then stands, and holds the host.
fn exclusive_ended(config: &str) {
    let unit = unit_of(config).expect("the unit that the reservation named");
    let marker = std::path::Path::new(CUSTODY_DIR).join(marker_name(&unit));
    let removed = std::fs::remove_file(&marker);
    removed.unwrap_or_else(|error| panic!("the marker {}: {error}", marker.display()));
    eprintln!("{RESERVATION_ENDED}{} removed", marker.display());
}

/// The lines of a kill's reservation that stays behind the case's end, to the host's boot: the witness
/// that the marker at `path` stands, and the marker's row with the boot it holds ([`marker_row`]).
/// `marker` is the marker's bytes as the bounded reader gave them, and `line` the marker's line of the
/// running boot ([`marker_line`]), `None` where that boot's id did not read. The witness is given only
/// where the marker reads as that line: the lane's next sweep behind the boot then removes it as
/// another boot's.
///
/// # Errors
///
/// The marker's row alone, for a marker that is absent, did not read or reads otherwise.
fn kept_lines(
    path: &std::path::Path,
    marker: Option<&[u8]>,
    line: Option<&str>,
) -> Result<[String; 2], String> {
    let held = marker_row(marker);
    match marker.zip(line) {
        Some((marker, line)) if marker == line.as_bytes() => {
            Ok([format!("{RESERVATION_KEPT}{}", path.display()), held])
        }
        _ => Err(held),
    }
}

/// Prints the lines of a kill's reservation that stays behind the case's end ([`kept_lines`]), for the
/// marker of the unit that reads the configuration `config` and the kill form of `profile`: the
/// marker is read first, through the bounded reader, and held to the line that this case wrote.
///
/// # Panics
///
/// With the marker's row, printed first, where the marker does not stand as this case wrote it.
fn exclusive_kept(config: &str, profile: &str) {
    let unit = unit_of(config).expect("the unit that the reservation named");
    let custody = std::path::Path::new(CUSTODY_DIR);
    let name = marker_name(&unit);
    let held = marker_bytes(custody, &name);
    let boot = crate::bind::Host::system().shown_instance_and_boot();
    let line = boot.map(|(_, boot)| marker_line(&boot, profile, &unit));
    match kept_lines(&custody.join(&name), held.as_deref(), line.as_deref()) {
        Ok(lines) => lines.iter().for_each(|line| eprintln!("{line}")),
        Err(held) => {
            eprintln!("{held}");
            panic!("the kill's marker does not stand as this case wrote it: {held}");
        }
    }
}

/// Which owner host of a takeover's cycle a case runs on.
#[derive(Clone, Copy)]
enum Side {
    /// The cycle's owner: it serves until its minute, its unit is held and its processes
    /// are killed, and behind
    /// its hold time it releases its volume.
    Owner,
    /// The standby: it waits, is nominated, serves its time, stops and releases its volume.
    Standby,
}

/// One owner host's part of the step `successor`, as the module's text states it for the two cases of
/// the profile `owner-standby-takeover`.
fn succeeded(side: Side) {
    // Ahead of every act on the host: the two times read as numbers, each refused by its word's name,
    // and the owner's hold for the owner's side alone.
    let serve = Duration::from_secs(serve_seconds());
    let hold = matches!(side, Side::Owner).then(|| {
        let hold = hold_seconds(&word);
        Duration::from_secs(hold.unwrap_or_else(|refused| panic!("{refused}; see the module docs")))
    });
    // The word of a script ahead of the bind names a full path, or nothing.
    let ahead = ahead_named(&word);
    let ahead = ahead.unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    // The owner's side is given its minute: with none, or behind it, it sends none.
    let minute = matches!(side, Side::Owner).then(minute_given);
    let word = |name: &str| {
        std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the module docs"))
    };
    let (binary, config) = (word("KESTRIKE_OWNER_BINARY"), word("KESTRIKE_OWNER_CONFIG"));
    let (bind, state) = (word("KESTRIKE_OWNER_BIND"), word("KESTRIKE_OWNER_STATE"));
    // The configuration loads, and its state directory is the stated one.
    one_directory(std::path::Path::new(&config), std::path::Path::new(&state))
        .unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    // Ahead of the first program that the case starts: the file of its readiness lines, where the
    // lane names one.
    let laid = ready_laid(&self::word);
    let laid = laid.unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    let bind: Vec<&str> = bind.split(' ').collect();
    let unit = unit_of(&config).unwrap_or_else(|| panic!("{config} names no unit"));
    let mappings = std::path::Path::new(&state).join(crate::bind::MAPPINGS_NAME);
    let absent = || matches!(mappings.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound);
    // Ahead of the first bind: a mark that stands in the state directory is of another boot than the
    // running one.
    let mark = || mark_in(std::path::Path::new(&state));
    let boot = || {
        let shown = crate::bind::Host::system().shown_instance_and_boot();
        shown.map(|(_, boot)| boot)
    };
    let differs = booted_behind(mark().as_deref(), boot().as_deref());
    if let Some(differs) =
        differs.unwrap_or_else(|refused| panic!("{refused}; see the module docs"))
    {
        eprintln!("{differs}");
    }
    assert!(absent(), "a mappings file stands ahead of `start`");
    let cleared = if matches!(side, Side::Owner) {
        // The owner's side is a kill form: it starts only over a state directory that holds this
        // cycle's state alone and over a volume that it read as zeros whole.
        looked_ahead(std::path::Path::new(&state));
        Some(volume_cleared(&bind))
    } else {
        // The standby's own rows of its host at its start, by the reads of the owner's check.
        let read = sole(&binary, &config);
        let shown = read.as_ref().ok().map(|sole| &sole.shown);
        for row in host_rows("standby", shown, boot().as_deref()) {
            eprintln!("{row}");
        }
        None
    };
    // The read of the volume can outlast the minute: the word is held to the clock once more ahead
    // of the start, and a minute that has passed ends the case with nothing bound.
    let minute = minute.map(|_| minute_given());
    let start = start_checked(&config, ahead.as_deref(), &bind);
    let (status, out) = ran(&binary, &start);
    ahead_passed(ahead.as_deref(), &out);
    assert_eq!(status, Some(0), "start: {out}");
    assert!(
        mappings.symlink_metadata().is_ok(),
        "the bind wrote no mappings file in the stated directory"
    );
    eprintln!(
        "observe: {}",
        bound(&out).expect("start printed the bind's status 0")
    );
    // The line of the role's own child, whose volume the release names, and for the standby the line of
    // a takeover that does not count, where the report of `nominate` says one.
    let (child, uncounted) = match side {
        Side::Owner => {
            let serving = serving(&out).expect("start printed the child that serves");
            // The manifest gives this role another line as its readiness, the one behind the kill:
            // this line goes to the stream alone.
            eprintln!("{OWNER_SERVING}: {serving}");
            let cleared = cleared.as_ref().expect("the owner's read of its volume");
            let iommu = crate::bind::Host::system().guest_iommu();
            // The owner serves until its minute begins. Inside the minute, ahead of the hold and the
            // kill: the child that the kill ends is the newest child of the supervisor's record, the
            // readiness line's, serves and has no end; then exclusive use of the host and the state
            // the kill can alter, verified and reserved. A check that turns the kill down masks
            // nothing and sends no signal.
            let mut checks = || {
                let runs = recorded_whole(std::path::Path::new(&state));
                let runs = runs.map_err(|unread| {
                    format!("kill skipped: the supervisor's record does not read: {unread}")
                })?;
                let running = &crate::bind::supervise::running;
                killed_child(&runs, serving, false, running)
                    .map_err(|other| format!("kill skipped: {other}"))?;
                let profile = "owner-standby-takeover";
                // The takeover's signal is the service manager's, to every process of the unit, and
                // names no child.
                reserve_exclusive(profile, &binary, &config, serving, (cleared, iommu)).map(drop)
            };
            // The hold stands ahead of the kill, so the service manager starts no process of the unit
            // behind it: the mask, the read that it holds and the child once more, and then, behind
            // one more read of the clock, the kill.
            let mut ahead = || {
                let mut manager = |words: &[&str]| ran("systemctl", words);
                let mut look = || {
                    let runs = recorded_whole(std::path::Path::new(&state));
                    let runs = runs.map_err(|unread| {
                        format!("the supervisor's record does not read behind the mask: {unread}")
                    })?;
                    killed_child(&runs, serving, false, &crate::bind::supervise::running)
                };
                let mut entry = || mask_entry(std::path::Path::new(RUNTIME_UNITS), &unit);
                takeover_ahead(&unit, &mut manager, &mut entry, &mut look)
            };
            let mut signal = || takeover_kill(&unit, &mut |words: &[&str]| ran("systemctl", words));
            let minute = minute.expect("the owner's minute, read ahead of the start");
            let owner = (
                binary.as_str(),
                config.as_str(),
                std::path::Path::new(&state),
            );
            signalled(minute, owner, &mut checks, &mut ahead, &mut signal);
            // Behind the signal a reading that does not show the cycle takes the end of a cycle that
            // is not met: the unit's stop asked once, the rows of what stands, and the failure.
            let directory = std::path::Path::new(&state);
            let unmet = |what: &str| -> ! { unmet_end("kill", what, &binary, &config, directory) };
            let show = ["show", "--property=ActiveState", "--value", unit.as_str()];
            let since = Instant::now();
            let ended = unit_ended(
                &unit,
                &mut || ran("systemctl", &show),
                &mut || since.elapsed().as_secs(),
                &mut || std::thread::sleep(Duration::from_millis(250)),
            );
            let ended = ended.unwrap_or_else(|what| unmet(&what));
            // Behind the unit's end that child is still the record's newest, with an end by the signal
            // or with no end and no process that runs, and the unit's control group holds no
            // process: a child that ended inside the serve time, and a process that the signal did
            // not end, give no readiness line.
            let runs = recorded_whole(directory).map_err(|unread| {
                format!("the supervisor's record does not read behind the kill: {unread}")
            });
            let child = runs.and_then(|runs| {
                killed_child(&runs, serving, true, &crate::bind::supervise::running)
            });
            let group = ["show", "--property=ControlGroup", "--value", unit.as_str()];
            let (shown, control) = ran("systemctl", &group);
            let populated =
                group_populated((shown, &control), &|path| std::fs::read_to_string(path));
            let ready = held_stopped(&unit, &ended, child, populated);
            // The role's readiness line, by the manifest.
            ready_said(laid.as_ref(), &ready.unwrap_or_else(|other| unmet(&other)));
            // The unit stays masked: the mask is the running boot's, and the release below is the
            // case's last act on the host.
            std::thread::sleep(hold.expect("the owner's hold, read ahead of the start"));
            // At the hold's end, ahead of either end of the case: the killed child is still the
            // record's newest, so no start stands behind it, the mask stands, and the unit is stopped
            // with no process in its control group. A child that started and ended inside the hold
            // runs at neither end's own reads. A reading that does not show it is a unit that is not
            // shown held down: the cycle is not met, with the unit's stop asked once.
            let runs = recorded_whole(directory).map_err(|unread| {
                format!("the supervisor's record does not read at the hold's end: {unread}")
            });
            let child = runs.and_then(|runs| {
                killed_child(&runs, serving, true, &crate::bind::supervise::running)
            });
            let load = ["show", "--property=LoadState", "--value", unit.as_str()];
            let (load, active) = (ran("systemctl", &load), ran("systemctl", &show));
            let (shown, control) = ran("systemctl", &group);
            let populated =
                group_populated((shown, &control), &|path| std::fs::read_to_string(path));
            let states = ((load.0, load.1.as_str()), (active.0, active.1.as_str()));
            if let Err(what) = held_through(&unit, child, states, populated) {
                unmet(&what);
            }
            // Which of its two ends the case takes, by the host's own reads behind the hold.
            let (mark, boot) = (mark(), boot());
            let marked = (mark.as_deref().zip(boot.as_deref())).is_some_and(|(held, boot)| {
                crate::bind::MarkedBoot::of(held, boot) == crate::bind::MarkedBoot::Current
            });
            if End::of(iommu, marked) == End::Kept {
                // Custody is kept to the host's boot: the release is refused, and the case ends on what
                // it read of that refusal, of the mappings file and of the owner's processes.
                let volume = (serving.split(' ')).find_map(|word| word.strip_prefix("volume="));
                let volume = volume.expect("the start's line names its volume");
                let sum = || crate::bind::supervise::file_sha256(&mappings);
                let ahead = sum();
                let release = ["--release", "--state-dir", &state, "--volume", volume];
                let (status, out, errors) = ran_both(bind[0], &release);
                // Behind the kill a reading that does not show this end is a cycle that is not met:
                // its line, the rows of what stands, and no stop of a unit that is held down.
                let unmet = |what: &str| -> ! { unmet_stopped("kill", what, &config, directory) };
                let (shown, active) = ran("systemctl", &show);
                if shown != Some(0) {
                    unmet(&format!("the state of {unit} does not read: {active}"));
                }
                let running =
                    |run: &&crate::bind::supervise::Run| crate::bind::supervise::running(run);
                let runs = recorded_whole(directory).unwrap_or_else(|unread| {
                    unmet(&format!("the supervisor's record does not read: {unread}"))
                });
                let group = ["show", "--property=ControlGroup", "--value", unit.as_str()];
                let (shown, control) = ran("systemctl", &group);
                let kept = Kept {
                    release: (status, &out, &errors),
                    sums: [ahead, sum()],
                    unit: (&unit, active.trim_end()),
                    running: runs.iter().filter(running).count(),
                    populated: group_populated((shown, &control), &|path| {
                        std::fs::read_to_string(path)
                    }),
                    boot: boot.as_deref().expect("the boot of the mark that was read"),
                };
                for line in kept.lines().unwrap_or_else(|failed| unmet(&failed)) {
                    eprintln!("{line}");
                }
                exclusive_kept(&config, "owner-standby-takeover");
                starts_printed(&state);
                return;
            }
            (serving, None)
        }
        Side::Standby => {
            let waits = waiting(&out).expect("start printed a child that waits");
            // The role's readiness line, by the manifest.
            ready_said(laid.as_ref(), &format!("{STANDBY_WAITING}: {waits}"));
            let (status, out) = ran(&binary, &["nominate", "--config", &config]);
            assert_eq!(status, Some(0), "nominate: {out}");
            let nominated = out.lines().find(|line| witnessed(NOMINATED, line));
            let nominated = nominated.expect("nominate printed the child that serves");
            eprintln!("observe: {nominated}");
            // A takeover counts only behind a report that says this call wrote the fence and names
            // a witness. Behind every other report the case stops and releases as for a counted
            // cycle, and then fails with what the report said.
            let uncounted = takeover_counted(nominated).err();
            std::thread::sleep(serve);
            // The release follows only a record whose newest child is the one of nominate's line,
            // serving ahead of the stop and ended at status 0 behind it.
            let directory = std::path::Path::new(&state);
            let look = |stopped: bool| {
                let runs = recorded_whole(directory);
                let running = &crate::bind::supervise::running;
                if let Err(line) = served_through(runs, (waits, nominated), stopped, running) {
                    eprintln!("{line}");
                    panic!("{line}");
                }
            };
            look(false);
            let (status, out) = ran(&binary, &["stop", "--config", &config]);
            assert_eq!(status, Some(0), "stop: {out}");
            look(true);
            (waits, uncounted)
        }
    };
    // The release names the volume of the role's start line, so the bind tool holds its record to it.
    let volume = (child.split(' ')).find_map(|word| word.strip_prefix("volume="));
    let volume = volume.expect("the start's line names its volume");
    let (status, out) = ran(
        bind[0],
        &["--release", "--state-dir", &state, "--volume", volume],
    );
    let witness = release_witnessed(status, &out, absent());
    match witness {
        Ok(witness) => eprintln!("{witness}"),
        // Behind the owner's kill a release that is not witnessed ends the cycle with its rows.
        Err(failed) if matches!(side, Side::Owner) => {
            unmet_stopped("kill", &failed, &config, std::path::Path::new(&state))
        }
        Err(failed) => panic!("{failed}"),
    }
    if matches!(side, Side::Owner) {
        // No start makes a proof on the killed owner's host in the cycle: the kill's reservation
        // stays to the host's boot behind a release that gave the devices back as well.
        exclusive_kept(&config, "owner-standby-takeover");
        starts_printed(&state);
    }
    if let Some(line) = uncounted {
        eprintln!("{line}");
        panic!("{line}");
    }
}

/// The owner's side of the profile `owner-standby-takeover` (the module's text states the inputs and the
/// lines).
#[test]
#[ignore = "needs the owner host of a lab pair of two owner hosts: root, the supervisor's unit installed, the owner's volume and ENI unbound once scripts/bind-holders.sh showed no process holds the volume, the KESTRIKE_OWNER_* values of the module's text and the deployment owner's abrupt-death evidence"]
fn the_owner_of_a_takeover_serves_is_killed_with_its_unit_held_and_releases_its_volume() {
    succeeded(Side::Owner);
}

/// The standby's side of the profile `owner-standby-takeover` (the module's text states the inputs and
/// the lines).
#[test]
#[ignore = "needs the standby host of a lab pair of two owner hosts: root, the supervisor's unit installed, the standby's volume and ENI unbound once scripts/bind-holders.sh showed no process holds the volume, the KESTRIKE_OWNER_* values of the module's text, and the pair's owner killed with its unit held stopped"]
fn the_standby_of_a_takeover_waits_is_nominated_serves_and_releases_its_volume() {
    succeeded(Side::Standby);
}

/// The takeover's cases name their unit by the configuration file's stem alone, and the standby's case
/// takes its readiness from a `start` line that names a child which waits: a line of a child that
/// serves, as the owner's `start` prints, is no such line. The owner-side cases take theirs from a line
/// that names a child which serves, and a line of a child that waits is no such line: `start` ends at 0
/// on both. A reading that took any `start` line for a
/// waiting child fails the second row, one that took any `start` line for a serving child, under which
/// a case would kill a child that waits, fails the row behind it, and one that named a unit for a file
/// that is no `<i>.conf` the last three of the first.
#[test]
fn a_takeover_s_cases_name_the_unit_of_a_conf_file_and_read_a_waiting_child_by_its_standby_time() {
    let unit = unit_of("/etc/kestrike-owner/lab-0.a_b.conf");
    assert_eq!(unit.as_deref(), Some("kestrike-owner@lab-0.a_b.service"));
    for file in [
        "/etc/kestrike-owner/lab",
        "/etc/kestrike-owner/.conf",
        "/etc/kestrike-owner/a b.conf",
    ] {
        assert_eq!(unit_of(file), None, "{file}");
    }
    let bind = "bind status=0 line=bound Mappings { boot: 7 }\n";
    let waits = format!("{bind}start volume=vol-0a incarnation=2 standby_us=1150\n");
    assert_eq!(
        waiting(&waits),
        Some("start volume=vol-0a incarnation=2 standby_us=1150")
    );
    let serves = format!("{bind}start volume=vol-0a incarnation=2 serving_us=1150\n");
    assert_eq!(waiting(&serves), None);
    assert_eq!(waiting(bind), None);
    assert_eq!(
        serving(&serves),
        Some("start volume=vol-0a incarnation=2 serving_us=1150")
    );
    assert_eq!((serving(&waits), serving(bind)), (None, None));
}

/// The owner's hold covers a standby's case that starts inside the start margin, and the two cases that
/// kill an owner fit their deadlines where the minute of their signal begins no later than 2,100 s
/// behind the case's start. The numbers are the manifest's, read from the cases' lines of
/// `scripts/hardware-profiles.json`: the standby's case may run its deadline of 2,400 s and its grace of
/// 300 s from its own start, which may stand [`START_MARGIN_SECONDS`] behind the owner's readiness line,
/// where the hold starts. The owner's case of a takeover has a deadline of 5,100 s: behind a minute
/// that begins 2,100 s behind its start it makes its request for the signal by the minute's last
/// second, waits up to
/// [`UNIT_STATE_SECONDS`] for its unit's state and holds, which leaves 61 s for its mask, its kill and
/// its release. The second owner-side case has a deadline of 3,300 s: behind such a minute it serves
/// half its serve time behind its restart, 300 s where its word is unset, which leaves 841 s for the
/// restart, its stop and its release. The read of the whole volume, whose bound is
/// [`CLEARED_SECONDS`], stands ahead of the minute and inside those 2,100 s. A hold of 2,700 s, which
/// a standby's case that started a second behind the readiness line could outlast, fails the first
/// comparison, and the takeover's deadline of 3,600 s, as it stood ahead of the read, the second.
#[test]
fn the_owner_s_hold_covers_a_standby_s_case_inside_the_start_margin_and_fits_its_own_deadline() {
    let manifest = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/hardware-profiles.json"
    );
    let manifest = std::fs::read_to_string(manifest).expect("the hardware manifest");
    let budget = |case: &str| {
        let line = manifest.lines().find(|line| line.contains(case));
        let line = line.unwrap_or_else(|| panic!("the manifest names {case}"));
        let seconds = |word: &str| {
            let behind = line.split_once(word).expect("the case's budget").1;
            let digits = behind.split(|letter: char| !letter.is_ascii_digit());
            digits.take(1).collect::<String>().parse::<u64>().unwrap()
        };
        (seconds("\"deadline\": "), seconds("\"grace\": "))
    };
    let standby =
        budget("the_standby_of_a_takeover_waits_is_nominated_serves_and_releases_its_volume");
    let owner = budget(
        "the_owner_of_a_takeover_serves_is_killed_with_its_unit_held_and_releases_its_volume",
    );
    let killed = budget("the_supervised_owner_restarts_behind_a_kill_and_releases_its_volume");
    assert_eq!(
        (standby, owner, killed),
        ((2_400, 300), (5_100, 300), (3_300, 300))
    );
    assert_eq!((START_MARGIN_SECONDS, UNIT_STATE_SECONDS), (120, 60));
    assert!(
        HOLD_SECONDS >= START_MARGIN_SECONDS + standby.0 + standby.1,
        "the hold covers a standby's case that starts inside the margin"
    );
    // The serve time where its word is unset, by the cases' own reader.
    let serve = 600;
    if std::env::var_os("KESTRIKE_SERVE_SECONDS").is_none() {
        assert_eq!(serve_seconds(), serve);
    }
    // The latest second behind a kill form's start at which its minute may begin, which the cases
    // refuse a later minute by, and the figures that each row's text states for it.
    let latest = MINUTE_AHEAD_SECONDS;
    let stated = |case: &str, ahead: &str| {
        let line = manifest.lines().find(|line| line.contains(case));
        let behind = line.and_then(|line| line.split_once(ahead));
        let behind = behind
            .unwrap_or_else(|| panic!("the row of {case} states {ahead}"))
            .1;
        let digits = behind.split(|letter: char| !letter.is_ascii_digit());
        digits.take(1).collect::<String>().parse::<u64>().unwrap()
    };
    let cases = [
        (
            "the_owner_of_a_takeover_serves_is_killed_with_its_unit_held_and_releases_its_volume",
            "the mask, the kill and the release ",
            owner.0 - (latest + 59 + UNIT_STATE_SECONDS + HOLD_SECONDS),
        ),
        (
            "the_supervised_owner_restarts_behind_a_kill_and_releases_its_volume",
            "the restart, the stop and the release ",
            killed.0 - (latest + 59 + serve / 2),
        ),
    ];
    for (case, kept, left) in cases {
        assert_eq!(
            stated(case, "the minute begins no later than "),
            latest,
            "{case}"
        );
        assert_eq!(stated(case, kept), left, "{case}");
    }
    assert!(
        CLEARED_SECONDS < latest,
        "the read of the volume ends ahead of the latest minute"
    );
    assert_eq!((cases[0].2, cases[1].2), (61, 841));
    // The follower's bound and the most that the owner program's `stop` waits, 1,240 looks of
    // 250 ms, stand inside what the supervised form keeps behind its minute.
    let stop = 1_240 / 4;
    assert!(
        FOLLOW_SECONDS + stop <= cases[1].2,
        "the follower's wait and the stop behind it end inside the deadline"
    );
    assert_eq!((FOLLOW_SECONDS, stop), (480, 310));
    // Each matcher of the manifest for this module's four hardware cases, a role's `ready` and each
    // witness of its case, opens a line that this case prints ([`matched`]). A case's first witness
    // is the test harness's own line, and three of the standby's are the owner program's, by their
    // openings as that program's cases hold them. A readiness line that moved in one of the two
    // places starts no role, and a witness that moved credits no case: neither shows before a run
    // on a host.
    let profiles: Value = serde_json::from_str(&manifest).expect("the manifest is JSON");
    let roles = [
        ("owner-supervised", "owner", OWNER_SERVING),
        ("owner-supervised-sigkill", "owner", OWNER_SERVING),
        ("owner-standby-takeover", "owner", OWNER_KILLED),
        ("owner-standby-takeover", "standby", STANDBY_WAITING),
    ];
    for (profile, role, ready) in roles {
        let stated = &profiles["profiles"][profile]["roles"][role];
        assert_eq!(stated["ready"].as_str(), Some(ready), "{profile}");
        let witnesses = stated["cases"][0]["witnesses"].as_array();
        let witnesses = witnesses.unwrap_or_else(|| panic!("the witnesses of {profile}"));
        assert!(witnesses.len() > 1, "{profile}");
        let witnesses = witnesses.iter().skip(1);
        let witnesses: Vec<&str> = (witnesses
            .map(|witness| witness.as_str())
            .collect::<Option<_>>())
        .expect("each witness is a text");
        let own = matched(profile, role);
        assert!(
            own.contains(&ready),
            "{profile}: the role's `ready` is a line of its case"
        );
        assert_eq!(
            unprinted(&witnesses, &own),
            None,
            "{profile} {role}: the case prints no line that opens as this witness"
        );
    }
    // A matcher is held to the lines of its own case, and an empty one to nothing: the owner's case
    // of a takeover prints no line of a reservation that ended, which the supervised kill's case
    // prints, and no line of `nominate`, which the standby's passes on. A check over the lines of
    // all four cases passes a witness of another case, and one by openings alone passes the empty
    // matcher, which every line opens.
    let owner = matched("owner-standby-takeover", "owner");
    assert_eq!(unprinted(&[BOUND, OWNER_KILLED], &owner), None);
    assert_eq!(
        unprinted(&[BOUND, RESERVATION_ENDED], &owner),
        Some(RESERVATION_ENDED)
    );
    assert_eq!(
        unprinted(&[NOMINATE_STATED[0]], &owner),
        Some(NOMINATE_STATED[0])
    );
    assert_eq!(unprinted(&[BOUND, ""], &owner), Some(""));
    assert!(matched("owner-supervised", "standby").is_empty());
}

/// The cases lay their readiness in the file that the lane names ([`ready_laid`], [`ready_said`]).
/// With the lane's word set, the file stands as a new, empty regular file from the call that a case
/// makes ahead of its first started program. Behind a readiness line it holds that line whole, with
/// its line feed, and a second readiness line stands behind the first. A line that a started program
/// wrote and that the case passes on to its stream stands in no file: a writer of every printed line
/// would give the lane, which takes a role's readiness from a whole line of that file, the line of a
/// program for the role's own. A path at which an entry stands, a file or a link to nothing among
/// them, is refused by the word's name, and nothing is made through the link. With the word unset
/// nothing is made, and a line goes to the stream alone. A writer that printed to the stream alone
/// leaves a file that holds no line, behind which the lane reads no role as ready. The order of the
/// two calls in a case, the file ahead of the first started program, stands in the ignored host
/// cases alone.
#[test]
fn a_case_lays_its_readiness_lines_in_the_file_that_the_lane_names() {
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "exercise-ready", 0o700);
    let text = |path: &std::path::Path| path.to_str().expect("a path of text").to_owned();
    let (path, link) = (dir.join("ready"), dir.join("link"));
    let named = |name: &str| (name == READY_FILE).then(|| text(&path));
    let laid = ready_laid(&named).expect("a new file");
    let laid = laid.expect("the lane's word is set");
    let entry = path.symlink_metadata().expect("the file that was laid");
    assert!(entry.is_file() && entry.len() == 0, "a new regular file");
    // A line of a started program, which the case passes on: it goes to the stream alone.
    let served = "bind status=0 line=owner supervised and serving: a line of the bind program\n";
    eprintln!("observe: {}", bound(served).expect("the bind's line"));
    let held = || std::fs::read_to_string(&path).expect("the file of the readiness lines");
    assert_eq!(held(), "", "a line that the case passes on");
    let first = format!("{OWNER_SERVING}: start volume=vol-0a incarnation=2 serving_us=1150");
    ready_said(Some(&laid), &first);
    assert_eq!(held(), format!("{first}\n"));
    let second = format!("{OWNER_KILLED}: unit=kestrike-owner@lab.service state=failed");
    ready_said(Some(&laid), &second);
    assert_eq!(held(), format!("{first}\n{second}\n"));
    // An entry stands at the path: the file, and a link to nothing.
    let refused = ready_laid(&named).expect_err("an entry stands at the path");
    let opening = format!(
        "{READY_FILE}={}: the file of the readiness lines is not made: ",
        path.display()
    );
    assert!(refused.starts_with(&opening), "{refused}");
    std::os::unix::fs::symlink(dir.join("absent"), &link).expect("a link to nothing");
    let linked = |name: &str| (name == READY_FILE).then(|| text(&link));
    assert!(ready_laid(&linked).is_err(), "a link at the path");
    assert!(!dir.join("absent").exists(), "a file made through a link");
    // The word is not set: nothing is made, and the line goes to the stream alone.
    let entries = || {
        let mut names = listed(&dir).expect("the directory's entries");
        names.sort();
        names
    };
    let before = entries();
    assert!(matches!(ready_laid(&|_| None), Ok(None)));
    ready_said(None, &first);
    assert_eq!(
        (entries(), held()),
        (before, format!("{first}\n{second}\n"))
    );
    std::fs::remove_dir_all(&dir).expect("the scratch directory's removal");
}

/// A takeover case's release gives its witness line where the bind tool ended at 0 with the one verdict
/// `released` and the mappings file is gone, and the line opens as the profile's witness does. A tool
/// that ended at 0 over a record it skipped, cleared or did not find leaves no mappings file either and
/// gives no witness, by the verdict; a status other than 0 and a mappings file that stands give none. A
/// case that took status 0 and the file's absence alone would print the release's line for the three
/// verdicts that released nothing.
#[test]
fn a_takeover_case_s_release_is_witnessed_by_status_0_the_verdict_released_and_no_mappings_file() {
    let witness = release_witnessed(Some(0), "kestrike-bind: owner lock: kept\nreleased\n", true);
    let line = witness.expect("a release");
    assert!(line.starts_with("observe: release status 0 "), "{line}");
    for out in [
        "nothing to release: the state directory /var/lib/kestrike/owner holds no mappings record\n",
        "skipped the controller 0000:00:1f.0, whose PCI function has left the host, and removed the record\n",
        "cleared the record of the earlier boot 7\n",
    ] {
        let unreleased = Err(format!("the release's verdict: {out}"));
        assert_eq!(release_witnessed(Some(0), out, true), unreleased);
    }
    let refused = Err("the release: released\n".to_owned());
    assert_eq!(release_witnessed(Some(1), "released\n", true), refused);
    assert_eq!(release_witnessed(None, "released\n", true), refused);
    let left = Err("the release left the mappings file".to_owned());
    assert_eq!(release_witnessed(Some(0), "released\n", false), left);
}

/// The owner's hold is read as a whole number by its word's name: 2,820 s where the word is unset, a
/// number as it stands, 0 among them, and a refusal by `KESTRIKE_HOLD_SECONDS` for a text that is no
/// number and for a value that is no text, which the word's reader gives with a character no number
/// holds. A reader that took a value that is no text for unset would hold the default behind it, and
/// one that parsed with no name would end a case behind its kill with no word of the cause.
#[test]
fn the_owner_s_hold_is_a_whole_number_refused_by_its_word_s_name() {
    use std::os::unix::ffi::OsStrExt;
    let held = |value: Option<&str>| {
        hold_seconds(&|name| {
            assert_eq!(name, "KESTRIKE_HOLD_SECONDS");
            value.map(str::to_owned)
        })
    };
    assert_eq!(held(None), Ok(2_820));
    assert_eq!((held(Some("0")), held(Some("45"))), (Ok(0), Ok(45)));
    let mistyped = Err("KESTRIKE_HOLD_SECONDS=45s is no whole number".to_owned());
    assert_eq!(held(Some("45s")), mistyped);
    let unread = std::ffi::OsStr::from_bytes(b"4\xff5").to_string_lossy();
    let refused = held(Some(&unread)).expect_err("a value that is no text");
    assert!(refused.starts_with("KESTRIKE_HOLD_SECONDS=4"), "{refused}");
}

/// The form with no signal stops and releases only behind a record of the supervisor that holds one
/// child, the readiness line's, which serves now ([`release_ahead`]). A record whose one child is of
/// another incarnation than the line's, and one that holds two children, as a supervisor leaves it
/// that followed its first child's end with a next start, each turn the release down with their line,
/// and so do a record with no child, a record that did
/// not read and a readiness line that names no child. A look that passed every record that reads
/// releases behind a run whose first child was turned down at its attach. The line's one child that
/// ended by itself ahead of the stop, at status 0 as at another end, that keeps its custody, that
/// left its service, that never served and whose process is not shown to run each turn the release
/// down with their line: the stop of a unit whose child is gone ends at status 0 all the same. A
/// look that held the record to the line's one child alone passes each, and behind the child that
/// ended at status 0 the look behind the stop passes too.
///
/// Behind the stop at status 0 the record is read whole once more ([`release_behind`]), since the
/// supervisor can follow the child's end with a next start between the first look and the stop.
/// The sound record holds the line's one child with its end at status 0. A wrong child, two
/// children of which the first ended ahead of the look, and a child that came between the look and
/// the stop, where the line's child ended and the supervisor's next child was the one that the stop
/// ended, each turn the release down, and so do the line's child with no end and with an end by a
/// signal. A case that looked ahead of its stop alone releases behind the child that came between.
#[test]
fn a_release_with_no_signal_follows_only_a_record_of_the_readiness_line_s_one_child() {
    let serving = "start volume=vol-0a incarnation=2 serving_us=1150";
    let start = |n: u64| {
        format!(
            "start volume=vol-0a incarnation={n} at_us=100 pid=41 started=9 command=/bin/owner run\n"
        )
    };
    let serves = "status volume=vol-0a incarnation=2 at_us=110 phase=Serving\n";
    let served = format!("{}{serves}", start(2));
    let runs = |record: &str| Ok(crate::bind::supervise::runs(record.as_bytes()));
    let look = |record: &str, serving: &str| release_ahead(runs(record), serving, &|_| true);
    assert_eq!(look(&served, serving), Ok(()));
    let other = |children: usize| {
        Err(format!(
            "release skipped: the supervisor's record holds another child than the one of the \
             readiness line, or more than one ({children})"
        ))
    };
    assert_eq!(look(&start(3), serving), other(1));
    let end = |n: u64, waited: &str| {
        format!("end volume=vol-0a incarnation={n} at_us=120 {waited} label=none\n")
    };
    let two = format!("{}{}{}", start(1), end(1, "exit=10"), start(2));
    assert_eq!(look(&two, serving), other(2));
    assert_eq!(look("", serving), other(0));
    let unread = std::io::Error::other("the record is longer than its reader's bound");
    let dark = "release skipped: the supervisor's record does not read: the record is longer than \
                its reader's bound";
    assert_eq!(
        release_ahead(Err(unread), serving, &|_| true),
        Err(dark.to_owned())
    );
    let unnamed = "release skipped: the readiness line names no child";
    assert_eq!(
        look(&served, "start volume=vol-0a serving_us=1150"),
        Err(unnamed.to_owned())
    );
    // The line's one child that does not serve now is no child that the case's stop ends.
    let gone = |what: &str| {
        Err(format!(
            "release skipped: the child of the readiness line {what}: {serving}"
        ))
    };
    for (waited, what) in [
        ("exit=0", "ended at exit=0 ahead of the case's stop"),
        ("exit=10", "ended at exit=10 ahead of the case's stop"),
        ("signal=9", "ended at signal=9 ahead of the case's stop"),
    ] {
        assert_eq!(
            look(&format!("{served}{}", end(2, waited)), serving),
            gone(what)
        );
    }
    let parked = format!("{served}line volume=vol-0a incarnation=2 at_us=130 text=custody kept\n");
    let kept = "keeps its custody and serves nothing ahead of the case's stop";
    assert_eq!(look(&parked, serving), gone(kept));
    let withdrew =
        format!("{served}status volume=vol-0a incarnation=2 at_us=115 phase=Withdrawn\n");
    let left = "left its service with no end ahead of the case's stop: its phase reads Withdrawn";
    assert_eq!(look(&withdrew, serving), gone(left));
    let unshown = "is not shown to serve and to run ahead of the case's stop";
    assert_eq!(look(&start(2), serving), gone(unshown));
    assert_eq!(
        release_ahead(runs(&served), serving, &|_| false),
        gone(unshown)
    );

    let behind = |record: &str| release_behind(runs(record), serving);
    let sound = format!("{served}{}", end(2, "exit=0"));
    assert_eq!(behind(&sound), Ok(()));
    let wrong = format!("{}{}", start(3), end(3, "exit=0"));
    assert_eq!(behind(&wrong), other(1));
    let two = format!("{two}{}", end(2, "exit=0"));
    assert_eq!(behind(&two), other(2));
    let between = format!(
        "{served}{}{}{}",
        end(2, "exit=3"),
        start(3),
        end(3, "exit=0")
    );
    assert_eq!(behind(&between), other(2));
    let open = format!(
        "release skipped: the child of the readiness line has no end behind the case's stop: \
         {serving}"
    );
    assert_eq!(behind(&served), Err(open));
    let killed = format!(
        "release skipped: the child of the readiness line ended at signal=9 behind the case's \
         stop, and not at status 0: {serving}"
    );
    let signalled = format!("{served}{}", end(2, "signal=9"));
    assert_eq!(behind(&signalled), Err(killed));
    let unread = std::io::Error::other("the record is longer than its reader's bound");
    assert_eq!(release_behind(Err(unread), serving), Err(dark.to_owned()));
}

/// The standby's case of a takeover releases only behind a record whose newest child is the one of
/// `nominate`'s line, its volume with its incarnation, serving ahead of the case's stop and ended at
/// status 0 behind it ([`served_through`]). A waiting child ahead of the named one is ordinary. A
/// later child behind it, the named child ended ahead of the stop, and behind the stop the named
/// child with no end or ended by a signal each turn the release down, as does a record that did not
/// read. A look that took the newest child whichever it is releases behind a successor of the named
/// child. A child of the line's incarnation on another volume is another child, at each look, and
/// the line of the child that waits names the volume of `nominate`'s line: a look that read the
/// incarnation alone passes a line for one volume over the child of another that serves and is then
/// stopped. The report is read by its words, so the field that the word adds at the line's end
/// changes no look.
///
/// A takeover counts only behind a report that says `fence=written` and names a witness
/// ([`takeover_counted`]). A report of a mark that stood, of a host that the shard's record named
/// owner, of no witness, and one with no such field each give the line of a takeover that does not
/// count. A case that took the first report line for a takeover counts each of them.
#[test]
fn a_standby_s_release_follows_only_a_record_whose_nominated_child_served_to_the_stop() {
    let waits = "start volume=vol-0a incarnation=1 standby_us=1100";
    let nominated =
        "nominate volume=vol-0a incarnation=2 serving_us=1150 witness=3.11.5 fence=written";
    let child_of = |volume: &str, n: u64, phase: &str| {
        format!(
            "start volume={volume} incarnation={n} at_us=100 pid=41 started=9 command=/bin/owner run\n\
             status volume={volume} incarnation={n} at_us=110 phase={phase}\n"
        )
    };
    let child = |n: u64, phase: &str| child_of("vol-0a", n, phase);
    let end_of = |volume: &str, n: u64, waited: &str| {
        format!("end volume={volume} incarnation={n} at_us=120 {waited} label=none\n")
    };
    let end = |n: u64, waited: &str| end_of("vol-0a", n, waited);
    let look = |record: &str, stopped: bool| {
        let runs = crate::bind::supervise::runs(record.as_bytes());
        served_through(Ok(runs), (waits, nominated), stopped, &|_| true)
    };
    let skipped = |why: &str| Err(format!("release skipped: {why}"));
    let behind = |what: &str| {
        skipped(&format!(
            "behind the case's stop the child of nominate's line {what}: {nominated}"
        ))
    };
    let waited = format!("{}{}", child(1, "Standby"), end(1, "exit=3"));
    let serves = format!("{waited}{}", child(2, "Serving"));
    assert_eq!(look(&serves, false), Ok(()));
    let stopped = format!("{serves}{}", end(2, "exit=0"));
    assert_eq!(look(&stopped, true), Ok(()));
    // The report is read by its words: with each other value of the field at its end, and with no
    // such field, the two looks read the same child.
    let unfenced = nominated.strip_suffix(" fence=written");
    let unfenced = unfenced.expect("the field at the report's end");
    for fence in [" fence=standing", " fence=none", ""] {
        let fenced = format!("{unfenced}{fence}");
        let runs = |record: &str| Ok(crate::bind::supervise::runs(record.as_bytes()));
        let ahead = served_through(runs(&serves), (waits, &fenced), false, &|_| true);
        let stopped = served_through(runs(&stopped), (waits, &fenced), true, &|_| true);
        assert_eq!((ahead, stopped), (Ok(()), Ok(())), "{fenced}");
    }
    let later = format!("{serves}{}{}", end(2, "exit=3"), child(3, "Serving"));
    let other = "the newest child of the supervisor's record, volume=vol-0a incarnation=3, is not \
                 the one that served behind the kill, volume=vol-0a incarnation=2";
    assert_eq!(look(&later, false), skipped(other));
    let later = format!("{later}{}", end(3, "exit=0"));
    assert_eq!(look(&later, true), behind("is not the record's newest"));
    let ended = "the child that served behind the kill, volume=vol-0a incarnation=2, ended at \
                 exit=3 ahead of the case's stop";
    let early = format!("{serves}{}", end(2, "exit=3"));
    assert_eq!(look(&early, false), skipped(ended));
    assert_eq!(look(&serves, true), behind("has no end"));
    let killed = format!("{serves}{}", end(2, "signal=9"));
    let signalled = behind("ended at signal=9, and not at status 0");
    assert_eq!(look(&killed, true), signalled);
    // The line's incarnation on another volume is another child, ahead of the stop and behind it.
    let elsewhere = format!("{waited}{}", child_of("vol-0b", 2, "Serving"));
    let strange = "the newest child of the supervisor's record, volume=vol-0b incarnation=2, is \
                   not the one that served behind the kill, volume=vol-0a incarnation=2";
    assert_eq!(look(&elsewhere, false), skipped(strange));
    let elsewhere = format!("{elsewhere}{}", end_of("vol-0b", 2, "exit=0"));
    assert_eq!(look(&elsewhere, true), behind("is not the record's newest"));
    // The line that waits and nominate's line name one volume.
    let apart = "start volume=vol-0b incarnation=1 standby_us=1100";
    let two = format!(
        "nominate's line names another volume than the line of the child that waits, {apart}: \
         {nominated}"
    );
    for (record, stopped) in [(&serves, false), (&stopped, true)] {
        let runs = crate::bind::supervise::runs(record.as_bytes());
        let looked = served_through(Ok(runs), (apart, nominated), stopped, &|_| true);
        assert_eq!(looked, skipped(&two));
    }
    let unread = || Err(std::io::Error::other("longer than the reader's bound"));
    let dark = "the supervisor's record does not read: longer than the reader's bound";
    for stopped in [false, true] {
        let looked = served_through(unread(), (waits, nominated), stopped, &|_| true);
        assert_eq!(looked, skipped(dark));
    }

    // A takeover counts only behind a report of a mark that this call wrote and of a witness.
    assert_eq!(takeover_counted(nominated), Ok(()));
    let uncounted = |report: &str, fence: &str, witness: &str| {
        let line = format!(
            "takeover not counted: the report of nominate says {fence} and {witness}, and a \
             takeover counts only behind fence=written and a witness other than none: {report}"
        );
        assert_eq!(takeover_counted(report), Err(line));
    };
    let witness = "witness=3.11.5";
    for fence in ["fence=standing", "fence=none", "fence=written2"] {
        uncounted(&format!("{unfenced} {fence}"), fence, witness);
    }
    uncounted(unfenced, "no field fence=", witness);
    let bare = "nominate volume=vol-0a incarnation=2 serving_us=1150 witness=none fence=written";
    uncounted(bare, "fence=written", "witness=none");
    let short = "nominate volume=vol-0a incarnation=2 serving_us=1150 fence=written";
    uncounted(short, "fence=written", "no field witness=");
}

/// The owner's case of a takeover prints its readiness line only where the supervisor's record holds the
/// kill to the child of its `serving` line ([`killed_child`]). Ahead of the kill the record's newest
/// child is that line's, served and has no end; behind the unit's end it is still the newest, with no
/// end or with an end by signal 9. Each other row names what the record holds in that child's place: a
/// served child that ended ahead of the kill, by an exit or by a signal, at either reading; a child that
/// another signal ended; a later incarnation as the newest, which a supervisor leaves that started the
/// next child behind such an end; a child that never served; a child of another volume under that
/// number; and a record with no child. A case that read the unit's state alone prints the line for
/// each of them: the unit reads `failed` behind the kill of a supervisor in its backoff as well.
///
/// At the hold's end, ahead of either end of the case, the same child is the record's newest still,
/// the unit's `LoadState` reads `masked`, its `ActiveState` reads `failed` or `inactive` and its
/// control group holds no process ([`held_through`]). A record with one more child, which started and
/// ended inside the hold, a unit that reads `loaded` or whose state did not read, a unit that reads
/// `active`, and a group that holds a process or did not read each give the words of a cycle that is
/// not met. An end that counted the children that run, as the kept one did, and an end that read no
/// record, as the released one did, each pass the child that came and went inside the hold.
#[test]
fn the_kill_of_a_takeover_is_held_to_the_newest_child_of_the_supervisor_s_record() {
    let serving = "start volume=vol-0a incarnation=2 serving_us=1150";
    let start = |n: u64| {
        format!(
            "start volume=vol-0a incarnation={n} at_us=100 pid=41 started=9 command=/bin/owner run\n"
        )
    };
    let serves = |n: u64| format!("status volume=vol-0a incarnation={n} at_us=110 phase=Serving\n");
    let end = |n: u64, waited: &str| {
        format!("end volume=vol-0a incarnation={n} at_us=120 {waited} label=none\n")
    };
    let read = |record: &str, killed: bool| {
        let runs = crate::bind::supervise::runs(record.as_bytes());
        killed_child(&runs, serving, killed, &|_| true)
    };
    let served = format!("{}{}", start(2), serves(2));
    let killed = format!("{served}{}", end(2, "signal=9"));
    assert_eq!(read(&served, false), Ok(()));
    // Behind the kill a child with no end whose process runs was not ended by the signal: a reading
    // that took every child with no end for a killed one passes it.
    let alive = format!(
        "the child of the readiness line has no end, and its process runs behind the kill: {serving}"
    );
    assert_eq!(read(&served, true), Err(alive));
    assert_eq!(read(&killed, true), Ok(()));
    // Ahead of the kill the child serves now: a child that left its service with no end, and one
    // whose process is not shown to run, are no child to kill. A reading that took the first
    // `Serving` status for service passes both.
    let withdrew = "status volume=vol-0a incarnation=2 at_us=115 phase=Withdrawn\n";
    let withdrawn = crate::bind::supervise::runs(format!("{served}{withdrew}").as_bytes());
    let left =
        format!("the child left its service with no end, its phase reads Withdrawn: {serving}");
    assert_eq!(
        killed_child(&withdrawn, serving, false, &|_| true),
        Err(left)
    );
    let runs = crate::bind::supervise::runs(served.as_bytes());
    let dead = format!("the child is not shown to run: {serving}");
    assert_eq!(killed_child(&runs, serving, false, &|_| false), Err(dead));
    assert_eq!(killed_child(&runs, serving, true, &|_| false), Ok(()));

    // The acts ahead of the signal's command of a takeover's owner, in their order
    // ([`takeover_ahead`]), and that command ([`takeover_kill`]), over a service manager that
    // answers `mask`, the `LoadState` and `kill` as the row states: the kill follows only behind a
    // mask that ended at 0, a unit that reads `masked` and a child that the record still shows
    // serving. A unit that reads `loaded` behind a mask's status 0 is not held down, as one that is
    // inactive with no process reads: no signal. A sender that took the mask's status for a mask
    // that holds, or that did not look at the child again, kills in those rows. Each act is held to
    // its whole words: a mask without `--runtime` outlives the boot, and a kill without
    // `--signal=SIGKILL` sends another signal.
    let unit = "kestrike-owner@lab.service";
    let taken =
        |answers: [(Option<i32>, &str); 3], entry: Option<bool>, child: Result<(), String>| {
            let done = std::cell::RefCell::new(Vec::new());
            let mut manager = |words: &[&str]| {
                done.borrow_mut().push(words[0].to_owned());
                let at = ["mask", "show", "kill"]
                    .iter()
                    .position(|word| *word == words[0]);
                let at = at.expect("a word of the signal's acts");
                let whole: [&[&str]; 3] = [
                    &["mask", "--runtime", unit],
                    &["show", "--property=LoadState", "--value", unit],
                    &["kill", "--signal=SIGKILL", unit],
                ];
                assert_eq!(words, whole[at]);
                let (status, out) = answers[at];
                (status, out.to_owned())
            };
            let mut stands = || {
                done.borrow_mut().push("entry".to_owned());
                entry
            };
            let mut look = || {
                done.borrow_mut().push("look".to_owned());
                child.clone()
            };
            let ahead = takeover_ahead(unit, &mut manager, &mut stands, &mut look);
            let sent = ahead.map(|laid| (laid, takeover_kill(unit, &mut manager)));
            (sent, done.into_inner().join(", "))
        };
    // The rows below read no entry of a runtime mask, or read none standing.
    let acts = |answers, child| taken(answers, Some(false), child);
    let (ok, masked) = ((Some(0), ""), (Some(0), "masked\n"));
    assert_eq!(
        acts([ok, masked, ok], Ok(())),
        (
            Ok((true, Sent::Signalled)),
            "mask, show, look, kill".to_owned()
        )
    );
    // Behind a mask that ended at 0 an act that does not hold leaves a mask that may stand: it is
    // told apart from a mask that was not laid, since the marker of the first stays, and its line
    // says so, written out here whole.
    let kept = "the case takes no mask back, a runtime mask that was laid stands for the running \
                boot, and the case's marker stays";
    let unheld = |load: &str, status: i32| {
        Err(Unready::Masked(format!(
            "the mask of {unit} is not shown to hold: its LoadState reads {load:?} at status \
             Some({status}); {kept}"
        )))
    };
    assert_eq!(
        acts([ok, (Some(0), "loaded\n"), ok], Ok(())),
        (unheld("loaded", 0), "mask, show".to_owned())
    );
    assert_eq!(
        acts([ok, (Some(1), ""), ok], Ok(())),
        (unheld("", 1), "mask, show".to_owned())
    );
    // A mask that ended otherwise than at 0 is read by the unit's `LoadState` as well, and by the
    // runtime mask's own entry: where the `LoadState` reads, and not as `masked`, and no entry
    // stands, nothing was laid; where it reads `masked`, or does not read, a
    // mask may stand, and the end is one under a mask. A sender that took such a mask's status for
    // nothing laid removes its marker beside a unit that is masked for the boot.
    let refused = "the mask of kestrike-owner@lab.service ended at Some(1): refused";
    assert_eq!(
        acts([(Some(1), "refused\n"), (Some(0), "loaded\n"), ok], Ok(())),
        (
            Err(Unready::Bare(refused.to_owned())),
            "mask, show, entry".to_owned()
        )
    );
    let laid = |load: &str, status: i32, entry: &str| {
        Err(Unready::Masked(format!(
            "{refused}, and the unit's LoadState reads {load:?} at status Some({status}) and the \
             entry of its runtime mask {entry}; {kept}"
        )))
    };
    assert_eq!(
        acts([(Some(1), "refused\n"), masked, ok], Ok(())),
        (
            laid("masked", 0, "is absent"),
            "mask, show, entry".to_owned()
        )
    );
    assert_eq!(
        acts([(Some(1), "refused\n"), (Some(1), ""), ok], Ok(())),
        (laid("", 1, "is absent"), "mask, show, entry".to_owned())
    );
    // The `LoadState` alone does not show that no mask stands: the service manager reads a unit as
    // `masked` only behind the reload that follows the mask's link, so a mask that laid its link and
    // failed at that reload leaves a unit that reads `loaded` beside a mask of the running boot.
    // So the marker's end behind a mask that failed over a unit that reads `loaded`, through the
    // sender of a kill form ([`signal_in`]): it is removed only where the read shows no entry of a
    // runtime mask. A sender that took the `LoadState` alone removes the marker beside a mask's
    // entry that stands.
    let unmarked = |entry: Option<bool>| {
        let removed = std::cell::Cell::new(false);
        let mut manager = |words: &[&str]| match words[0] {
            "mask" => (Some(1), "refused\n".to_owned()),
            _ => (Some(0), "loaded\n".to_owned()),
        };
        let mut ahead = || takeover_ahead(unit, &mut manager, &mut || entry, &mut || Ok(()));
        let minute = 1_798_761_600;
        let sent = signal_in(
            minute,
            &mut || Some(minute + 1),
            &mut |_| {},
            &mut || Ok(()),
            &mut || removed.set(true),
            &mut ahead,
            &mut || panic!("no signal's command follows a mask that failed"),
        );
        assert!(matches!(sent, Err(Unsent::Skipped(_))), "{sent:?}");
        removed.get()
    };
    assert_eq!(
        [Some(false), Some(true), None].map(unmarked),
        [true, false, false],
        "the marker is removed only where no entry of a runtime mask stands"
    );
    // Where the entry stands, or does not read, the end is one under a mask, and its line says what
    // the entry read.
    let loaded = [(Some(1), "refused\n"), (Some(0), "loaded\n"), ok];
    for (entry, word) in [(Some(true), "stands"), (None, "does not read")] {
        assert_eq!(
            taken(loaded, entry, Ok(())),
            (laid("loaded", 0, word), "mask, show, entry".to_owned())
        );
    }
    let gone =
        format!("the child of the readiness line ended ahead of the kill, exit=3: {serving}");
    assert_eq!(
        acts([ok, masked, ok], Err(gone.clone())),
        (
            Err(Unready::Masked(format!("{gone}; {kept}"))),
            "mask, show, look".to_owned()
        )
    );
    let unknown = "the kill of kestrike-owner@lab.service ended at Some(1), and a signal may have \
                   been sent: no";
    assert_eq!(
        acts([ok, masked, (Some(1), "no\n")], Ok(())),
        (
            Ok((true, Sent::Unknown(unknown.to_owned()))),
            "mask, show, look, kill".to_owned()
        )
    );

    // The readiness line behind the kill ([`held_stopped`]) is given only where the record shows
    // the child gone and the unit's control group holds no process. A line that rested on the
    // unit's state and the record alone starts the standby's role beside a process that the
    // signal did not end.
    let ready = "owner killed and its unit held stopped: unit=kestrike-owner@lab.service \
                 state=failed";
    assert_eq!(
        held_stopped(unit, "failed", Ok(()), Some(false)),
        Ok(ready.to_owned())
    );
    let stands = "the control group of kestrike-owner@lab.service holds a process behind the kill, \
                  in the group or in a group beneath it";
    assert_eq!(
        held_stopped(unit, "failed", Ok(()), Some(true)),
        Err(stands.to_owned())
    );
    let dark = "the control group of kestrike-owner@lab.service does not read behind the kill";
    assert_eq!(
        held_stopped(unit, "failed", Ok(()), None),
        Err(dark.to_owned())
    );
    assert_eq!(
        held_stopped(unit, "failed", Err(gone.clone()), Some(false)),
        Err(gone)
    );

    // At the hold's end, ahead of either end of the case ([`held_through`]): the killed child is
    // still the record's newest, the mask stands, and the unit is stopped with no process in its
    // group. A child that started and ended inside the hold runs at neither end's reads: an end
    // that counted the children that run, and one that read no record, each pass it.
    let (down, none) = ((Some(0), "failed\n"), Some(false));
    let gone = || read(&killed, true);
    assert_eq!(held_through(unit, gone(), (masked, down), none), Ok(()));
    let idle = (Some(0), "inactive\n");
    assert_eq!(held_through(unit, gone(), (masked, idle), none), Ok(()));
    let inside = format!("{killed}{}{}{}", start(3), serves(3), end(3, "exit=1"));
    let later = format!(
        "the newest child of the supervisor's record, volume=vol-0a incarnation=3, is not the \
         readiness line's: {serving}"
    );
    assert_eq!(
        held_through(unit, read(&inside, true), (masked, down), none),
        Err(later)
    );
    let bare = "the mask of kestrike-owner@lab.service is not shown to stand at the hold's end: \
                its LoadState reads \"loaded\" at status Some(0)";
    let loaded = (Some(0), "loaded\n");
    assert_eq!(
        held_through(unit, gone(), (loaded, down), none),
        Err(bare.to_owned())
    );
    let unmasked = "the mask of kestrike-owner@lab.service is not shown to stand at the hold's \
                    end: its LoadState reads \"\" at status Some(1)";
    assert_eq!(
        held_through(unit, gone(), ((Some(1), ""), down), none),
        Err(unmasked.to_owned())
    );
    let active = "kestrike-owner@lab.service is not shown stopped at the hold's end: its \
                  ActiveState reads \"active\" at status Some(0)";
    assert_eq!(
        held_through(unit, gone(), (masked, (Some(0), "active\n")), none),
        Err(active.to_owned())
    );
    let peopled = "the control group of kestrike-owner@lab.service holds a process at the hold's \
                   end, in the group or in a group beneath it";
    assert_eq!(
        held_through(unit, gone(), (masked, down), Some(true)),
        Err(peopled.to_owned())
    );
    let dark = "the control group of kestrike-owner@lab.service does not read at the hold's end";
    assert_eq!(
        held_through(unit, gone(), (masked, down), None),
        Err(dark.to_owned())
    );
    // An answer that is no path from the tree's root names no group: on a unified hierarchy the
    // file under such a name is absent, and a read that took that absence for a group that is gone
    // gives no process, behind which the readiness line follows.
    let unified = |path: &str| match path {
        "/sys/fs/cgroup/cgroup.controllers" => Ok("cpu memory\n".to_owned()),
        _ => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
    };
    assert_eq!(
        group_populated((Some(0), "system.slice/owner.service\n"), &unified),
        None
    );
    assert_eq!(
        group_populated((Some(0), "/system.slice/owner.service\n"), &unified),
        Some(false)
    );

    // Behind the kill the unit's end is waited for under a bound ([`unit_ended`]): a read that
    // failed, and a unit that reads neither `failed` nor `inactive` 60 s behind the signal, give
    // the words of a cycle that is not met. A wait that took a failed read for a state, or that
    // had no bound, gives other words or none.
    let ended = |states: &[(Option<i32>, &str)], seconds: &[u64]| {
        let (looks, ticks) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
        let mut show = || {
            looks.set(looks.get() + 1);
            let (status, text) = states[(looks.get() - 1_usize).min(states.len() - 1)];
            (status, text.to_owned())
        };
        let mut elapsed = || {
            ticks.set(ticks.get() + 1);
            seconds[(ticks.get() - 1_usize).min(seconds.len() - 1)]
        };
        unit_ended(unit, &mut show, &mut elapsed, &mut || {})
    };
    let (ok, down) = (Some(0), (Some(0), "failed\n"));
    assert_eq!(
        ended(&[(ok, "deactivating\n"), down], &[0]),
        Ok("failed".to_owned())
    );
    assert_eq!(
        ended(&[(ok, "inactive\n")], &[0]),
        Ok("inactive".to_owned())
    );
    let unread = "the state of kestrike-owner@lab.service does not read: systemctl ended at \
                  Some(1): no bus";
    assert_eq!(
        ended(&[(Some(1), "no bus\n")], &[0, 60]),
        Err(unread.to_owned())
    );
    let late = "kestrike-owner@lab.service reads active 60 s behind its kill";
    assert_eq!(ended(&[(ok, "active\n")], &[59, 60]), Err(late.to_owned()));
    let exited = format!("{served}{}", end(2, "exit=3"));
    let stopped = format!("{served}{}", end(2, "signal=15"));
    let restarted = format!("{exited}{}{}", start(3), serves(3));
    let elsewhere = served.replace("volume=vol-0a", "volume=vol-0b");
    let unserved = start(2);
    let ahead = "the child of the readiness line ended ahead of the kill, ";
    let otherwise = "the child of the readiness line ended otherwise than by the kill, ";
    let later = "the newest child of the supervisor's record, volume=vol-0a incarnation=3, is not ";
    let other = "the newest child of the supervisor's record, volume=vol-0b incarnation=2, is not ";
    let rows = [
        (exited.as_str(), false, format!("{ahead}exit=3: ")),
        (exited.as_str(), true, format!("{otherwise}exit=3: ")),
        (killed.as_str(), false, format!("{ahead}signal=9: ")),
        (stopped.as_str(), true, format!("{otherwise}signal=15: ")),
        (restarted.as_str(), false, later.to_owned()),
        (restarted.as_str(), true, later.to_owned()),
        (
            unserved.as_str(),
            false,
            "the record shows no service of the child: ".to_owned(),
        ),
        (elsewhere.as_str(), false, other.to_owned()),
        (elsewhere.as_str(), true, other.to_owned()),
        (
            "",
            false,
            "the supervisor's record holds no child".to_owned(),
        ),
        (
            "",
            true,
            "the supervisor's record holds no child".to_owned(),
        ),
    ];
    for (record, killed, opening) in rows {
        let refused = read(record, killed).expect_err(record);
        assert!(refused.starts_with(&opening), "{refused}: {record}");
    }
}

/// The check of exclusive use ahead of a kill, and its reservation.
///
/// The check's line stands on its reads in their order ([`Exclusive::shown`]), and each row beside the
/// first changes one reading and names the reason for which the kill is skipped: a boot id that did not
/// read, so no kill is sent with no boot for its marker; a reservation that is not shown; a marker of
/// another run in the custody directory, a kill's marker that an earlier case left among them, beside
/// the one of the case's own process group; another instance of the owner's unit in another state than
/// `inactive` or `failed`; another process of the case's test executable; and, outside the unit's control
/// group, a process of the owner program, a holder of a VFIO node and a holder of a file of the hugepage
/// directory; and the held pages of another state directory. A check that read the unit's own processes
/// for another run's, or no process at all, fails the rows of the unit's own owner and of the three
/// outside it.
///
/// The acts ahead of the signal stand in one order ([`reserved_ahead`]): behind a refused check no
/// marker is written and no signal follows; behind a marker whose write is not confirmed no signal
/// follows; behind both the two lines are given, and the signal is the caller's next act. The marker's
/// line is the kept one of `fixtures/kill-marker.json`, which the tools crate gives to the lane's own
/// reader of custody markers, and its write is confirmed only where this call made the file and read it
/// back ([`marked`]).
///
/// The reservation of the lane is read on this host's own kernel ([`reservation`]): with no descriptor of
/// the directory's `fis.lock` the case takes the lock, a second taker is refused, the lock reads as held
/// through this process's descriptor while it stands and as not held once it is unlocked, and a
/// descriptor of another directory's `fis.lock` is refused, since a lane then runs under another custody
/// directory. The process table is read by one walk ([`processes`]), here over a tree of three entries.
#[test]
fn a_kill_is_sent_only_behind_a_check_that_shows_exclusive_use_and_its_confirmed_marker() {
    use std::path::{Path, PathBuf};
    let boot = "6f2a9a1c-0000-4000-8000-000000000001";
    let unit = "kestrike-owner@lab.service";
    let inside = "0::/system.slice/system-kestrike\\x2downer.slice/kestrike-owner@lab.service\n";
    let outside = "0::/user.slice/user-0.slice/session-3.scope\n";
    let process = |pid, exe: &str, cgroup: &str, fd: Option<&str>| Process {
        pid,
        exe: Some(PathBuf::from(exe)),
        cgroup: cgroup.to_owned(),
        fds: fd
            .map(|fd| ("7".to_owned(), PathBuf::from(fd)))
            .into_iter()
            .collect(),
        unread: None,
    };
    let case = process(4_300, "/target/debug/deps/kestrike-0a", outside, None);
    let owner = process(
        51,
        "/usr/local/bin/kestrike-owner",
        inside,
        Some("/dev/vfio/noiommu-0"),
    );
    let supervisor = process(50, "/usr/local/bin/kestrike-owner", inside, None);
    let shell = process(9, "/usr/bin/bash", outside, Some("/dev/pts/0"));
    let alone = [
        shell.clone(),
        supervisor.clone(),
        owner.clone(),
        case.clone(),
    ];
    let names = |names: &[&str]| {
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>()
    };
    let markers = names(&["fis.lock", "4242.json"]);
    let pools = names(&["kestrike-held-fd01-2a", "map_0"]);
    let listing = "kestrike-owner@lab.service loaded active running Kestrike owner supervisor\n\
                   kestrike-owner@old.service loaded inactive dead Kestrike owner supervisor\n\
                   kestrike-owner@bad.service loaded failed failed Kestrike owner supervisor\n";
    let (inherited, program) = (Reserved::Inherited, std::ffi::OsStr::new("kestrike-owner"));
    let shown = Exclusive {
        reserved: Ok(&inherited),
        markers: (&markers, Some(4_242)),
        mine: Some(true),
        units: (listing, unit),
        group: "/system.slice/system-kestrike\\x2downer.slice/kestrike-owner@lab.service",
        processes: (&alone, 4_300, program),
        pool: (Path::new("/dev/hugepages"), &pools, "kestrike-held-fd01-2a"),
    };
    let line = shown.shown().expect("exclusive use");
    let opening = "observe: exclusive use: the lane's reservation held through ";
    assert!(line.starts_with(opening), "{line}");
    let beside = |other: Process| {
        let mut table = alone.to_vec();
        table.push(other);
        table
    };
    let twin = beside(process(
        4_301,
        "/target/debug/deps/kestrike-0a",
        outside,
        None,
    ));
    let stray = beside(process(60, "/root/kestrike-owner", outside, None));
    // A unit of the same name under a user's manager is no part of the case's own unit.
    let named = "0::/user.slice/user-0.slice/user@0.service/app.slice/kestrike-owner@lab.service\n";
    let namesake = beside(process(64, "/root/kestrike-owner", named, None));
    // The kernel ends an executable's link ` (deleted)` once its file was replaced or removed.
    let replaced = beside(process(65, "/root/kestrike-owner (deleted)", outside, None));
    let rebuilt = beside(process(
        4_302,
        "/target/debug/deps/kestrike-0a (deleted)",
        outside,
        None,
    ));
    let holder = beside(process(
        61,
        "/usr/bin/cat",
        outside,
        Some("/dev/vfio/noiommu-0"),
    ));
    let mapper = beside(process(
        62,
        "/usr/bin/cat",
        outside,
        Some("/dev/hugepages/map_0"),
    ));
    let unread = [shell, supervisor, owner];
    // A process whose executable or whose descriptors did not read, for another cause than its end.
    let dark = beside(Process {
        unread: Some("the listing of its descriptors"),
        ..process(63, "/usr/bin/cat", outside, None)
    });
    let kept = names(&["4242.json", "kill-kestrike-owner@lab.service.json"]);
    let sentinel = names(&["4242.json", "starting-17.json"]);
    let others = names(&["kestrike-held-fd01-2a", "kestrike-held-fd01-99"]);
    let active = format!("{listing}kestrike-owner@two.service loaded active running Kestrike\n");
    let starting =
        format!("{listing}kestrike-owner@two.service loaded activating start Kestrike\n");
    let held = "another run holds this host through /var/tmp/kestrike-hardware-custody/fis.lock";
    let rows = [
        (
            Exclusive {
                reserved: Err(held),
                ..shown
            },
            held,
        ),
        (
            Exclusive {
                markers: (&kept, Some(4_242)),
                ..shown
            },
            "the custody directory holds the marker kill-kestrike-owner@lab.service.json of another run",
        ),
        (
            Exclusive {
                markers: (&sentinel, Some(4_242)),
                ..shown
            },
            "the custody directory holds the marker starting-17.json of another run",
        ),
        (
            Exclusive {
                markers: (&markers, Some(17)),
                ..shown
            },
            "the custody directory holds the marker 4242.json of another run",
        ),
        (
            Exclusive {
                markers: (&markers, None),
                ..shown
            },
            "this process's group does not read",
        ),
        (
            Exclusive {
                mine: Some(false),
                ..shown
            },
            "the custody directory holds the marker 4242.json of another run",
        ),
        (
            Exclusive {
                units: (&active, unit),
                ..shown
            },
            "another instance of the owner's unit stands: kestrike-owner@two.service loaded active running Kestrike",
        ),
        (
            Exclusive {
                units: (&starting, unit),
                ..shown
            },
            "another instance of the owner's unit stands: kestrike-owner@two.service loaded activating start Kestrike",
        ),
        (
            Exclusive {
                processes: (&twin, 4_300, program),
                ..shown
            },
            "process 4301 executes this case's test executable",
        ),
        (
            Exclusive {
                processes: (&stray, 4_300, program),
                ..shown
            },
            "process 60 executes the owner program outside kestrike-owner@lab.service",
        ),
        (
            Exclusive {
                processes: (&namesake, 4_300, program),
                ..shown
            },
            "process 64 executes the owner program outside kestrike-owner@lab.service",
        ),
        (
            Exclusive {
                processes: (&replaced, 4_300, program),
                ..shown
            },
            "process 65 executes the owner program outside kestrike-owner@lab.service",
        ),
        (
            Exclusive {
                processes: (&rebuilt, 4_300, program),
                ..shown
            },
            "process 4302 executes this case's test executable",
        ),
        (
            Exclusive { group: "", ..shown },
            "process 50 executes the owner program outside kestrike-owner@lab.service",
        ),
        (
            Exclusive {
                processes: (&holder, 4_300, program),
                ..shown
            },
            "process 61 holds /dev/vfio/noiommu-0",
        ),
        (
            Exclusive {
                processes: (&mapper, 4_300, program),
                ..shown
            },
            "process 62 holds /dev/hugepages/map_0",
        ),
        (
            Exclusive {
                processes: (&unread, 4_300, program),
                ..shown
            },
            "this process's executable does not read",
        ),
        (
            Exclusive {
                processes: (&dark, 4_300, program),
                ..shown
            },
            "process 63 does not read: the listing of its descriptors",
        ),
        (
            Exclusive {
                pool: (
                    Path::new("/dev/hugepages"),
                    &others,
                    "kestrike-held-fd01-2a",
                ),
                ..shown
            },
            "the hugepage directory holds kestrike-held-fd01-99, the held pages of another state directory",
        ),
    ];
    for (read, reason) in rows {
        assert_eq!(read.shown(), Err(reason.to_owned()));
    }
    // What the custody directory holds, as the look's row states it.
    let holds = |markers| Exclusive { markers, ..shown }.custody();
    assert_eq!(holds((&markers, Some(4_242))), Place::ThisCycle);
    assert_eq!(holds((&kept, Some(4_242))), Place::Other);
    assert_eq!(holds((&markers, Some(17))), Place::Other);
    assert_eq!(holds((&markers, None)), Place::Unread);
    // The marker under the group's own name counts as the case's own only where it reads as that
    // group's marker of the running boot: one left under the same number by another boot, one of
    // no group and one cut short are another run's. A check that took the name alone passes each.
    let stale = Exclusive {
        mine: Some(false),
        ..shown
    };
    assert_eq!(stale.custody(), Place::Other);
    // One that stands and did not read, a marker longer than its reader's bound or no regular file,
    // is neither: the check refuses it as a read that failed, and the directory reads `unread`.
    let dark = Exclusive {
        mine: None,
        ..shown
    };
    let unread = "the marker 4242.json of this case's group does not read";
    assert_eq!(dark.shown(), Err(unread.to_owned()));
    assert_eq!(dark.custody(), Place::Unread);
    // Only under a reservation that the case inherited from the lane is a marker of its group its
    // own. A case that took the reservation itself, a run by hand, laid no such marker, and a
    // group's number comes again within one boot: the marker under its group's number, which reads
    // as that group's of the running boot, is an older run's, and the kill is skipped with the
    // custody directory read as another run's. A check that took the marker by what it reads shows
    // exclusive use over a host that is still marked. So is one that did not read; and with no
    // marker in the directory a run by hand shows exclusive use.
    let by_hand = Reserved::Taken(std::fs::File::open("/dev/null").expect("a file"));
    let another = "the custody directory holds the marker 4242.json of another run";
    for mine in [Some(true), Some(false), None] {
        let taken = Exclusive {
            reserved: Ok(&by_hand),
            mine,
            ..shown
        };
        assert_eq!(
            (taken.shown(), taken.custody()),
            (Err(another.to_owned()), Place::Other),
            "a reservation that the case took, over a marker of its group that reads {mine:?}"
        );
    }
    let unmarked = names(&["fis.lock"]);
    let bare = Exclusive {
        reserved: Ok(&by_hand),
        markers: (&unmarked, Some(4_242)),
        mine: Some(false),
        ..shown
    };
    let line = bare.shown().expect("a run by hand over no marker");
    let opening = "observe: exclusive use: the lane's reservation taken by this case";
    assert!(line.starts_with(opening), "{line}");
    assert_eq!(bare.custody(), Place::ThisCycle);
    // The lane's marker of a group names the group, the boot and each member of the group with its
    // start tick ([`group_marker`]): it is this case's only where it holds this process's id with
    // this process's start tick.
    let lane = |pgid: &str, boot: &str, members: &str| {
        format!("{{\"pgid\": {pgid}, \"members\": {members}, \"boot\": \"{boot}\"}}\n")
    };
    let other = "6f2a9a1c-0000-4000-8000-000000000002";
    let (own, member) = ("{\"4242\": 9000, \"4300\": 9001}", (4_300, 9_001));
    assert!(group_marker(
        lane("4242", boot, own).as_bytes(),
        4_242,
        boot,
        member
    ));
    for (marker, why) in [
        (lane("4242", other, own), "another boot"),
        (lane("17", boot, own), "another group"),
        (lane("null", boot, own), "no group"),
        (lane("4242", boot, own)[..12].to_owned(), "cut short"),
        (String::new(), "empty"),
        (
            lane("4242", boot, "{\"4300\": 9002}"),
            "this process's id at another start tick",
        ),
        (
            lane("4242", boot, "{\"4242\": 9000}"),
            "no member of this process's id",
        ),
        (
            lane("4242", boot, "{\"4300\": \"9001\"}"),
            "a start tick that is no number",
        ),
        (lane("4242", boot, "[4300, 9001]"), "members of no object"),
        (
            format!("{{\"pgid\": 4242, \"boot\": \"{boot}\"}}\n"),
            "no members",
        ),
    ] {
        assert!(
            !group_marker(marker.as_bytes(), 4_242, boot, member),
            "{why}"
        );
    }
    assert_eq!(
        start_tick_of(
            "4300 (kestrike (owner)) S 1 4242 4242 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 9001 2 3"
        ),
        Some(9_001)
    );
    assert_eq!(start_tick_of("4300 (owner) S 1 4242"), None);
    let unreserved = Exclusive {
        reserved: Err(held),
        ..shown
    };
    assert_eq!(unreserved.custody(), Place::Unread);
    assert_eq!(
        skipped("the running boot's id does not read"),
        "kill skipped: exclusive use of this host is not shown: the running boot's id does not read"
    );
    let group = shown.group;
    assert!(in_unit(inside, group) && !in_unit(outside, group));
    assert!(in_unit(&format!("3:pids:{group}/owner\n"), group));
    assert!(!in_unit(&format!("0::{group}.d\n"), group));
    assert!(!in_unit(named, group) && !in_unit(inside, ""));
    assert_eq!(
        group_of("4300 (kestrike (0a) x) S 4299 4242 4242 0 -1 4194560"),
        Some(4_242)
    );
    assert_eq!(group_of("4300 kestrike S"), None);

    // The acts ahead of the signal, in their order.
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "exercise-custody", 0o700);
    let dir = std::fs::canonicalize(&dir).expect("the scratch directory");
    let custody = dir.join("custody");
    std::fs::create_dir(&custody).unwrap();
    let marker = marker_line(boot, "owner-standby-takeover", unit);
    assert_eq!(marker, include_str!("fixtures/kill-marker.json"));
    let name = marker_name(unit);
    assert_eq!(name, "kill-kestrike-owner@lab.service.json");
    let kept = "observe: retained state: none: the record's one child".to_owned();
    type Line = Result<String, String>;
    let sent = |exclusive: Line, retained: Line, boot: Option<&str>, custody: &Path| {
        let mark = |boot: &str| {
            marked(
                custody,
                &name,
                &marker_line(boot, "owner-standby-takeover", unit),
            )
        };
        reserved_ahead(1, exclusive, retained, boot, mark).map(|lines| (lines, "signal"))
    };
    let written = custody.join(&name);
    // A process of several owners is killed in no case, whatever the checks show.
    let several = reserved_ahead(
        2,
        Ok(line.clone()),
        Ok(kept.clone()),
        Some(boot),
        |_: &str| -> Result<PathBuf, String> { panic!("no marker is written for several owners") },
    );
    let named = "kill skipped: the configuration states 2 owners: a process of several owners is \
                 killed in no case";
    assert_eq!(several, Err(named.to_owned()));
    let skip = "kill skipped: exclusive use of this host is not shown: ";
    let unshown = Err("process 60 executes the owner program outside the unit".to_owned());
    let altered = Err("the kill could alter state that is retained: a kill file stands".to_owned());
    let refusals = [
        (
            sent(unshown, Ok(kept.clone()), Some(boot), &custody),
            format!("{skip}process 60 executes the owner program outside the unit"),
        ),
        (
            sent(Ok(line.clone()), altered, Some(boot), &custody),
            "kill skipped: the kill could alter state that is retained: a kill file stands"
                .to_owned(),
        ),
        (
            sent(Ok(line.clone()), Ok(kept.clone()), None, &custody),
            format!("{skip}the running boot's id does not read"),
        ),
    ];
    for (refused, line) in refusals {
        assert_eq!(refused, Err(line));
        assert!(!written.exists(), "a refused check writes no marker");
    }
    let unwritten = sent(
        Ok(line.clone()),
        Ok(kept.clone()),
        Some(boot),
        &dir.join("absent"),
    );
    let unwritten = unwritten.expect_err("a marker whose write is not confirmed");
    assert!(
        unwritten.starts_with(&format!("{skip}the marker ")),
        "{unwritten}"
    );
    let reserved = format!(
        "observe: exclusive use reserved: {} boot={boot}",
        written.display()
    );
    assert_eq!(
        sent(Ok(line.clone()), Ok(kept.clone()), Some(boot), &custody),
        Ok(([line.clone(), kept.clone(), reserved], "signal"))
    );
    assert_eq!(std::fs::read_to_string(&written).unwrap(), marker);
    let again = sent(Ok(line), Ok(kept), Some(boot), &custody).expect_err("a marker that stood");
    assert!(again.starts_with(&format!("{skip}the marker ")), "{again}");
    // A marker whose write is not confirmed behind its create stays where it was created, whole or
    // in part, and its words say that the next kill form turns down on it: one longer than its
    // reader's bound is created and synced and does not read back. A create that failed made no
    // marker, and its words name the failure alone. Words that said of both that the host stands
    // as ahead of the kill leave the marker unnamed.
    let aside = dir.join("left");
    std::fs::create_dir(&aside).unwrap();
    let long = "x".repeat(usize::try_from(OPEN_BYTES).unwrap() + 1);
    let stays = marked(&aside, &name, &long).expect_err("a marker that does not read back");
    let left = "does not read back; the marker may stand, whole or in part, and the next kill form \
                on this host turns down on it until it is removed";
    assert!(stays.ends_with(left), "{stays}");
    assert!(aside.join(&name).exists(), "the marker stays");
    assert!(!unwritten.contains("may stand"), "{unwritten}");
    // A write that fails behind the create leaves the marker as the create made it, and its words
    // say the same of it ([`marked_by`]). Words that said of a failed write what they say of a
    // failed create leave the marker unnamed.
    let torn = dir.join("torn");
    std::fs::create_dir(&torn).unwrap();
    let mut fails = |_: &mut std::fs::File, _: &[u8]| -> std::io::Result<()> {
        Err(std::io::Error::other("the row's write fails"))
    };
    let unwrote = marked_by(&torn, &name, &marker, &mut fails);
    let named = format!(
        "the marker {}: the row's write fails; the marker may stand, whole or in part, and the next \
         kill form on this host turns down on it until it is removed",
        torn.join(&name).display()
    );
    assert_eq!(unwrote, Err(named));
    assert!(torn.join(&name).exists(), "the marker stays");
    // The reservation that stays to the host's boot is witnessed only by a marker that reads as the
    // line this case wrote ([`kept_lines`]), through the bounded reader. A marker that is gone, and
    // one of another boot, give their row and no witness. A case that printed the witness ahead of
    // its read passes both.
    let held = marker_bytes(&custody, &name);
    let witness = format!(
        "observe: exclusive use kept to the host's boot: {}",
        written.display()
    );
    let kept_row = |boot: &str| format!("RUN\tmarker\tkept\t{boot}");
    assert_eq!(
        kept_lines(&written, held.as_deref(), Some(&marker)),
        Ok([witness, kept_row(boot)])
    );
    let unread = Err("RUN\tmarker\tunread".to_owned());
    assert_eq!(kept_lines(&written, None, Some(&marker)), unread);
    assert_eq!(
        kept_lines(
            &written,
            marker_bytes(&custody, "absent.json").as_deref(),
            Some(&marker)
        ),
        unread
    );
    let rebooted = marker_line(other, "owner-standby-takeover", unit);
    assert_eq!(
        kept_lines(&written, held.as_deref(), Some(&rebooted)),
        Err(kept_row(boot))
    );
    assert_eq!(
        kept_lines(&written, held.as_deref(), None),
        Err(kept_row(boot))
    );

    // The lane's reservation, on this host's kernel.
    let pid = std::process::id();
    let own = || {
        let table = processes(Path::new("/proc")).expect("the process table");
        let own = table.into_iter().find(|process| process.pid == pid);
        own.expect("this process")
    };
    let fdinfo = |number: &str| std::fs::read_to_string(format!("/proc/self/fdinfo/{number}")).ok();
    let unheld = Process {
        fds: Vec::new(),
        ..own()
    };
    let taken = reservation(&custody, &unheld, &fdinfo).expect("a host that no run holds");
    let Reserved::Taken(lock) = taken else {
        panic!("a process with no descriptor of the lock takes it: {taken:?}");
    };
    let second = reservation(&custody, &unheld, &fdinfo).expect_err("a second taker");
    let file = custody.join("fis.lock");
    assert_eq!(
        second,
        format!("another run holds this host through {}", file.display())
    );
    let through = reservation(&custody, &own(), &fdinfo);
    assert!(matches!(through, Ok(Reserved::Inherited)), "{through:?}");
    lock.unlock().unwrap();
    let unlocked = reservation(&custody, &own(), &fdinfo).expect_err("a descriptor with no lock");
    let reason = format!(
        "this process holds {} with no exclusive lock through it",
        file.display()
    );
    assert_eq!(unlocked, reason);
    // A descriptor of the lane's lock whose `fdinfo` did not read is a read that failed: the host's
    // row reads `unread` for it, and `no` for a descriptor that shows no lock.
    let unread = reservation(&custody, &own(), &|_| None).expect_err("an fdinfo that did not read");
    let reason = format!(
        "the fdinfo of this process's descriptor of {} does not read",
        file.display()
    );
    assert_eq!(unread, reason);
    let sole = |reason: String| host_rows("owner", Some(&Err(reason)), None)[0].clone();
    assert_eq!(sole(unread), "LOOK\thost\towner\tsole\tunread");
    assert_eq!(sole(unlocked), "LOOK\thost\towner\tsole\tno");
    let elsewhere = dir.join("elsewhere");
    let other = reservation(&elsewhere, &own(), &fdinfo).expect_err("another directory's lock");
    let reason = format!(
        "this process holds {}, the reservation of another custody directory than {}",
        file.display(),
        elsewhere.display()
    );
    assert_eq!(other, reason);
    // A process whose own descriptors did not read whole takes no lock as a run by hand: it is not
    // shown to hold no descriptor of the lane's.
    let dark = Process {
        unread: Some("the listing of its descriptors"),
        ..unheld.clone()
    };
    let dark = reservation(&custody, &dark, &fdinfo).expect_err("a list that is not whole");
    assert_eq!(
        dark,
        "this process does not read: the listing of its descriptors"
    );
    drop(lock);

    // The walk of a process table. The entries of a process that ended read as no executable and no
    // descriptor. An executable that is no link, a descriptor that is no link and a listing that is
    // no directory fail for another cause than a process's end, and each marks its process.
    let table = dir.join("proc");
    for entry in ["41/fd", "77", "self", "sys", "81", "82", "83/fd"] {
        std::fs::create_dir_all(table.join(entry)).unwrap();
    }
    std::os::unix::fs::symlink("/usr/local/bin/kestrike-owner", table.join("41/exe")).unwrap();
    std::os::unix::fs::symlink("/dev/vfio/noiommu-0", table.join("41/fd/7")).unwrap();
    std::fs::write(table.join("41/cgroup"), inside).unwrap();
    std::fs::write(table.join("81/exe"), b"").unwrap();
    std::fs::write(table.join("82/fd"), b"").unwrap();
    std::fs::write(table.join("83/fd/3"), b"").unwrap();
    std::os::unix::fs::symlink("/dev/null", table.join("83/fd/4")).unwrap();
    let walked = processes(&table).expect("the walk");
    let ended = |pid, unread, fds| Process {
        pid,
        exe: None,
        cgroup: String::new(),
        fds,
        unread,
    };
    let listed = process(
        41,
        "/usr/local/bin/kestrike-owner",
        inside,
        Some("/dev/vfio/noiommu-0"),
    );
    let null = vec![("4".to_owned(), PathBuf::from("/dev/null"))];
    let marked = [
        ended(81, Some("its executable's link"), Vec::new()),
        ended(82, Some("the listing of its descriptors"), Vec::new()),
        ended(83, Some("the link of one of its descriptors"), null),
    ];
    let [first, second, third] = marked;
    assert_eq!(
        walked,
        [listed, ended(77, None, Vec::new()), first, second, third]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The check of retained state ahead of a kill ([`Retained::shown`]): the kill, and a next start that is
/// refused behind it, alter no state that is retained where each place the check reads holds this
/// cycle's state alone. The first row is the cycle's first owner behind the cycle's own seed: the
/// supervisor's record holds its one child, whose process holds the owner lock, its open file reads
/// `opened fresh` at tenure 1.2, its
/// registrant file names its own pair as the reservation's holder, and neither a kill file nor an entry
/// of a file store stands; the line names what the check does not show and what it did not read. Each
/// other row changes one
/// reading and gives the clause of a skipped kill: state that is retained, for a record with an earlier
/// child, with another child or with none, a child that does not hold the owner lock, an open that is
/// warm, cold, of a later generation's first
/// tenure, of another child, refused or absent from the file, a holder that is another pair or none, a
/// registrant of another child, a kill file, and a file store that holds entries; and state that is not
/// shown to be this cycle's alone, for each file, record or look that did not read, for a lock whose
/// holder did not read, and for a readiness
/// line that names no child. A check that held the open file to `opened fresh` alone admits the first
/// tenure behind a flip, one that took a file that did not read for an empty one admits a host
/// whose records it never saw, and one that took the lock's holder unread admits a log that another
/// process writes.
///
/// The lock's holder is read on this host's kernel ([`holds_lock`]): this process holds the exclusive
/// lock of a file through its descriptor, and holds it no longer behind the unlock; a shared lock and
/// a file of that name in another directory are no hold, and a descriptor whose `fdinfo` does not read
/// is neither a hold nor none.
#[test]
fn a_kill_is_sent_only_where_each_place_it_can_alter_holds_this_cycle_s_state_alone() {
    let serving = "start volume=vol-0a incarnation=2 serving_us=1150";
    let start = |n: u64| {
        format!(
            "start volume=vol-0a incarnation={n} at_us=100 pid=41 started=9 command=/bin/owner run\n"
        )
    };
    let served = |n: u64| {
        format!(
            "{}status volume=vol-0a incarnation={n} at_us=110 phase=Serving\n",
            start(n)
        )
    };
    let children = |record: &str| crate::bind::supervise::runs(record.as_bytes());
    let one = children(&served(2));
    let earlier = format!(
        "{}end volume=vol-0a incarnation=1 at_us=120 exit=0 label=stopped\n{}",
        served(1),
        served(2)
    );
    let (earlier, other, none) = (children(&earlier), children(&served(3)), children(""));
    // The record's one child behind a status that is not `Serving`, with no end.
    let withdrawn = format!(
        "{}status volume=vol-0a incarnation=2 at_us=130 phase=Withdrawn\n",
        served(2)
    );
    let withdrawn = children(&withdrawn);
    // The record's one child behind a custody line, with a `Serving` status that reached the record
    // behind it: it keeps its devices and serves nothing.
    let parked = format!(
        "{}line volume=vol-0a incarnation=2 at_us=105 text=custody kept\n{}",
        start(2),
        "status volume=vol-0a incarnation=2 at_us=110 phase=Serving\n"
    );
    let parked = children(&parked);
    let open = |words: &str| format!("open volume=vol-0a incarnation=2 {words}\n").into_bytes();
    let fresh = open("opened fresh tenure=1.2");
    let digest = |digit: &str| digit.repeat(64);
    let registrant = |own: &str, holder: &str| {
        let local = digest("a");
        format!("registrant volume=vol-0a incarnation=2 local={local} own={own} holder={holder}\n")
            .into_bytes()
    };
    let own = registrant(&digest("a"), &digest("a"));
    // The note of a kill of the record's one child, and the note that an earlier cycle's kill left:
    // the same volume and incarnation, of another process and another start.
    let noted = |pid, start_us| crate::bind::supervise::Killed {
        volume: crate::failover::records::VolumeId::new("vol-0a").expect("a volume's ID"),
        incarnation: crate::host::link::Incarnation::new(2).expect("an incarnation"),
        pid,
        start_us,
        before_us: 130,
        after_us: 131,
    };
    let (killed, left) = (noted(41, 100), noted(40, 90));
    // The volume that the case read ahead of its start, and the device of the mappings record.
    let zeroed = |volume: &str| Cleared {
        volume: volume.to_owned(),
        bytes: 137_438_953_472,
        seconds: 612,
        serial: "S4EWNX0R".to_owned(),
        capacity: 137_438_953_472,
    };
    let (read, strayed) = (zeroed("vol-0a"), zeroed("vol-0b"));
    let shown = Retained {
        serving,
        runs: Some(&one),
        running: true,
        lock: Some(true),
        files: [Some(&fresh), Some(&own)],
        kill: Some(None),
        stored: Some(0),
        cleared: Some(&read),
        bound: Some(("S4EWNX0R", 137_438_953_472)),
    };
    let line = shown.shown().expect("this cycle's state alone");
    let opening = "observe: retained state: none: the supervisor's record holds the one child of the \
                   readiness line, volume=vol-0a incarnation=2; its open is a fresh one at tenure 1.2; ";
    assert!(line.starts_with(opening), "{line}");
    let unread = "it holds the owner lock of the state directory; no kill file stands; no file store \
                  stands; its volume is the one that the case read as zeros whole ahead of its start, \
                  by its name and by the serial and the capacity of the mappings record; \
                  not shown: that no other process held that lock between the look ahead of \
                  the start and this child's own lock, where the bind tool of the case's start takes \
                  it and gives it back; not read: the store's table";
    assert!(line.ends_with(unread), "{line}");
    // A look counts the record's children only where its bytes show every child
    // ([`children_shown`]). The short start of a first child, its whole `end` line and a second
    // child that serves read as that second child alone by the reader's lenient read: a look that
    // took that read holds the record to one child and admits the kill of a second child as the
    // kill of a first one.
    let cut = "start volume=vol-0a incarnation=1 at_us=90 pid=40 sta\r\n";
    let ended = "end volume=vol-0a incarnation=1 at_us=95 exit=0 label=stopped\n";
    let short = format!("{cut}{ended}{}", served(2));
    assert_eq!(children(&short), one, "the lenient read");
    let looked = children_shown(short.as_bytes());
    let looked = looked.as_deref().ok();
    let sole = looked.map(|runs| sole_recorded(runs, ("vol-0a", 2)));
    let admitted = Retained {
        runs: looked,
        ..shown
    };
    let unshown = "the state the kill could alter is not shown to be this cycle's alone: the \
                   supervisor's record does not read";
    assert_eq!(
        (sole, admitted.shown()),
        (None, Err(unshown.to_owned())),
        "a record whose first child's start line is cut"
    );
    assert_eq!(children_shown(served(2).as_bytes()).ok(), Some(one.clone()));
    // A reset leaves the kill file: the note of an earlier cycle's kill passes, by its own clause.
    let second = Retained {
        kill: Some(Some(&left)),
        ..shown
    };
    let second = second
        .shown()
        .expect("a second cycle over one state directory");
    let clause = "; the kill file holds the note of an earlier cycle, which names no child of the \
                  record; no file store stands; ";
    assert!(second.contains(clause), "{second}");
    // A note names a child by its process and its start together: the note of the child's process
    // ID at another start, as a reused ID leaves it, and the note of another process at the child's
    // start are an earlier cycle's as well. A reading by one of the two alone refuses a cycle over
    // such a note.
    for (pid, start_us) in [(41, 90), (40, 100)] {
        let other = noted(pid, start_us);
        let passed = Retained {
            kill: Some(Some(&other)),
            ..shown
        };
        let passed = passed.shown().expect("a note that names no child");
        assert!(passed.contains(clause), "{pid} {start_us}: {passed}");
    }

    let altered = "the kill could alter state that is retained: ";
    let unshown = "the state the kill could alter is not shown to be this cycle's alone: ";
    let record = "the supervisor's record holds another child than the one of the readiness line, or \
                  more than one";
    let opened = "the open of the child to be killed is not a fresh one at tenure 1.2: ";
    let holder = "the reservation's holder is not the own pair of the child to be killed: ";
    let with_runs = |runs| Retained { runs, ..shown };
    let with_open = |file| Retained {
        files: [file, Some(&own)],
        ..shown
    };
    let with_registrant = |file| Retained {
        files: [Some(&fresh), file],
        ..shown
    };
    let (warm, cold) = (
        open("opened warm tenure=1.4"),
        open("opened cold tenure=1.4"),
    );
    let (flipped, refused) = (
        open("opened fresh tenure=2.2"),
        open("refused restart::Check::Held"),
    );
    let later = b"open volume=vol-0a incarnation=3 opened fresh tenure=1.2\n".to_vec();
    let elsewhere = b"open volume=vol-0b incarnation=2 opened fresh tenure=1.2\n".to_vec();
    let another = registrant(&digest("a"), &digest("b"));
    // A holder that is the file's `own=` pair and not its local record's pair.
    let foreign = registrant(&digest("b"), &digest("b"));
    let unheld = registrant(&digest("a"), "none");
    let unlisted = registrant("none", "none");
    let third = String::from_utf8(own.clone())
        .unwrap()
        .replace("incarnation=2", "incarnation=3");
    let rows = [
        (
            with_runs(None),
            format!("{unshown}the supervisor's record does not read"),
        ),
        (with_runs(Some(&earlier)), format!("{altered}{record} (2)")),
        (with_runs(Some(&other)), format!("{altered}{record} (1)")),
        (with_runs(Some(&none)), format!("{altered}{record} (0)")),
        (
            with_runs(Some(&parked)),
            format!("{altered}the child keeps its custody and serves nothing: {serving}"),
        ),
        (
            with_runs(Some(&withdrawn)),
            format!(
                "{altered}the child left its service with no end, its phase reads Withdrawn: {serving}"
            ),
        ),
        (
            Retained {
                running: false,
                ..shown
            },
            format!("{altered}the child is not shown to run: {serving}"),
        ),
        (
            Retained {
                lock: Some(false),
                ..shown
            },
            format!(
                "{altered}the record's one child does not hold the owner lock of the state directory"
            ),
        ),
        (
            Retained {
                lock: None,
                ..shown
            },
            format!("{unshown}the holder of the owner lock does not read"),
        ),
        (
            with_open(None),
            format!("{unshown}the open file does not read"),
        ),
        (
            with_open(Some(&warm)),
            format!("{altered}{opened}open volume=vol-0a incarnation=2 opened warm tenure=1.4"),
        ),
        (
            with_open(Some(&cold)),
            format!("{altered}{opened}open volume=vol-0a incarnation=2 opened cold tenure=1.4"),
        ),
        (
            with_open(Some(&flipped)),
            format!("{altered}{opened}open volume=vol-0a incarnation=2 opened fresh tenure=2.2"),
        ),
        (
            with_open(Some(&refused)),
            format!(
                "{altered}{opened}open volume=vol-0a incarnation=2 refused restart::Check::Held"
            ),
        ),
        (
            with_open(Some(&later)),
            format!("{altered}{opened}open volume=vol-0a incarnation=3 opened fresh tenure=1.2"),
        ),
        (
            with_open(Some(&elsewhere)),
            format!("{altered}{opened}open volume=vol-0b incarnation=2 opened fresh tenure=1.2"),
        ),
        (with_open(Some(b"")), format!("{altered}{opened}")),
        (
            with_registrant(None),
            format!("{unshown}the registrant file does not read"),
        ),
        (
            with_registrant(Some(&another)),
            format!(
                "{altered}{holder}{}",
                String::from_utf8_lossy(&another).trim_end()
            ),
        ),
        (
            with_registrant(Some(&foreign)),
            format!(
                "{altered}{holder}{}",
                String::from_utf8_lossy(&foreign).trim_end()
            ),
        ),
        (
            with_registrant(Some(&unheld)),
            format!(
                "{altered}{holder}{}",
                String::from_utf8_lossy(&unheld).trim_end()
            ),
        ),
        (
            with_registrant(Some(&unlisted)),
            format!(
                "{altered}{holder}{}",
                String::from_utf8_lossy(&unlisted).trim_end()
            ),
        ),
        (
            with_registrant(Some(third.as_bytes())),
            format!("{altered}{holder}{}", third.trim_end()),
        ),
        (
            Retained {
                kill: Some(Some(&killed)),
                ..shown
            },
            format!("{altered}the kill file's note names a child of the supervisor's record"),
        ),
        (
            Retained {
                kill: None,
                ..shown
            },
            format!("{unshown}the kill file does not read as a note"),
        ),
        (
            Retained {
                stored: Some(3),
                ..shown
            },
            format!("{altered}the state directory's file store holds 3 entries"),
        ),
        (
            Retained {
                stored: None,
                ..shown
            },
            format!("{unshown}the file store's directory does not list"),
        ),
        (
            Retained {
                serving: "start volume=vol-0a",
                ..shown
            },
            format!("{unshown}the readiness line names no child"),
        ),
        (
            Retained {
                cleared: None,
                ..shown
            },
            format!("{unshown}the volume was not read ahead of the start"),
        ),
        (
            Retained {
                cleared: Some(&strayed),
                ..shown
            },
            format!(
                "{altered}the volume that the case read as zeros whole, vol-0b, is not the one \
                 that the serving child's open file and registrant file name, vol-0a"
            ),
        ),
        // The device that was read is the bound one by its serial and its capacity: zeros read on
        // one device are not credited to another of the same name.
        (
            Retained {
                bound: Some(("S4EWNX0S", 137_438_953_472)),
                ..shown
            },
            format!(
                "{altered}the device that the case read as zeros whole, serial=S4EWNX0R of \
                 137438953472 bytes, is not the one of the mappings record, serial=S4EWNX0S of \
                 137438953472 bytes"
            ),
        ),
        (
            Retained {
                bound: Some(("S4EWNX0R", 274_877_906_944)),
                ..shown
            },
            format!(
                "{altered}the device that the case read as zeros whole, serial=S4EWNX0R of \
                 137438953472 bytes, is not the one of the mappings record, serial=S4EWNX0R of \
                 274877906944 bytes"
            ),
        ),
        (
            Retained {
                bound: None,
                ..shown
            },
            format!("{unshown}the mappings record names no device that reads"),
        ),
    ];
    for (read, clause) in rows {
        assert_eq!(read.shown(), Err(clause));
    }

    // The lock's holder, on this host's kernel.
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "exercise-owner-lock", 0o700);
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let dir = std::fs::canonicalize(&dir).unwrap();
    let lock = dir.join(crate::bind::LOCK_NAME);
    let file = std::fs::File::create(&lock).unwrap();
    let pid = std::process::id();
    let own = || {
        let table = processes(std::path::Path::new("/proc")).expect("the process table");
        let own = table.into_iter().find(|process| process.pid == pid);
        own.expect("this process")
    };
    let fdinfo = |number: &str| std::fs::read_to_string(format!("/proc/self/fdinfo/{number}")).ok();
    let holds = |lock: &std::path::Path| holds_lock(&own(), lock, &fdinfo);
    assert_eq!(holds(&lock), Some(false), "a descriptor with no lock");
    file.lock_shared().unwrap();
    assert_eq!(holds(&lock), Some(false), "a shared lock");
    file.unlock().unwrap();
    file.lock().unwrap();
    assert_eq!(holds(&lock), Some(true), "the exclusive lock");
    assert_eq!(holds(&elsewhere.join(crate::bind::LOCK_NAME)), Some(false));
    // A holder whose `fdinfo` did not read is not shown to hold no lock, in one process as in the
    // host's table: the lock's row reads `unread` for it, and never `free`.
    assert_eq!(holds_lock(&own(), &lock, &|_| None), None);
    let table = [own()];
    let theirs = |_: u32, number: &str| fdinfo(number);
    assert_eq!(lock_held(&table, &lock, &theirs), Some(true));
    assert_eq!(lock_held(&table, &lock, &|_, _| None), None);
    file.unlock().unwrap();
    assert_eq!(holds(&lock), Some(false), "behind the unlock");
    assert_eq!(lock_held(&table, &lock, &theirs), Some(false));
    assert_eq!(lock_held(&[], &lock, &theirs), Some(false));
    // A process that did not read whole is not shown to hold no lock either, with each `fdinfo` read.
    let dark = Process {
        unread: Some("the link of one of its descriptors"),
        ..own()
    };
    assert_eq!(holds_lock(&dark, &lock, &fdinfo), None);
    assert_eq!(lock_held(&[dark], &lock, &theirs), None);
    // The record's children are read only from a record that reads whole ([`recorded_whole`]), by
    // one read from its first byte: a record of the reader's bound is read, and one of a byte more
    // is turned down, since one child of a record that is longer than its reader's tail is not the
    // record's one child. A read that took the tail for the record gives the tail's children. The
    // bytes behind the last line feed of the sized record are no line.
    let record = elsewhere.join(crate::bind::supervise::RECORD_NAME);
    std::fs::write(&record, served(2)).unwrap();
    let children = |state: &std::path::Path| recorded_whole(state).map(|runs| runs.len());
    assert_eq!(children(&elsewhere).ok(), Some(1));
    let long = std::fs::OpenOptions::new()
        .write(true)
        .open(&record)
        .unwrap();
    long.set_len(crate::bind::supervise::TAIL_BYTES).unwrap();
    assert_eq!(children(&elsewhere).ok(), Some(1), "the bound's length");
    let first = recorded_whole(&elsewhere).expect("a record of the bound's length");
    assert_eq!(
        first[0].start.incarnation.get(),
        2,
        "the child of the first line"
    );
    long.set_len(crate::bind::supervise::TAIL_BYTES + 1)
        .unwrap();
    let refused = children(&elsewhere).expect_err("a record longer than the tail");
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{refused}");
    // A record whose bytes do not show every child did not read for a look, and the rows that only
    // print take the children that its bytes name.
    std::fs::write(&record, &short).unwrap();
    let hidden = children(&elsewhere).expect_err("a record whose first start line is cut");
    assert_eq!(hidden.kind(), std::io::ErrorKind::InvalidData, "{hidden}");
    assert_eq!(recorded_rows(&elsewhere).map(|runs| runs.len()), Some(1));
    assert!(children(&dir).is_err(), "a state directory with no record");
    assert!(
        recorded_rows(&dir).is_none(),
        "a state directory with no record"
    );
    // The file store's entries ([`stored_in`]): none where its name links nothing, and the count of
    // a real directory. A link at that name, to nothing or to an empty directory, is no store that
    // was read: a read that followed it takes it for no store.
    let store = dir.join(crate::soak::store::STORE_DIR);
    assert_eq!(stored_in(&dir), Some(0));
    let empty = dir.join("empty");
    std::fs::create_dir(&empty).unwrap();
    for target in [dir.join("absent"), empty] {
        std::os::unix::fs::symlink(&target, &store).unwrap();
        assert_eq!(stored_in(&dir), None, "{}", target.display());
        std::fs::remove_file(&store).unwrap();
    }
    std::fs::create_dir(&store).unwrap();
    assert_eq!(stored_in(&dir), Some(0));
    std::fs::write(store.join("object"), b"").unwrap();
    assert_eq!(stored_in(&dir), Some(1));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The look ahead of a kill form's `start` ([`Ahead::shown`]): the case starts only over a state
/// directory whose watermark log holds what the cycle's reset recorded, or that raised by the seed
/// alone, and that holds no local record. The logs are the store's own: each is the log of a client of
/// the store's test double behind its create of a shard's record, as the seed's session writes it. The
/// empty watermark passes, as on a host that seeds nothing, and so does the log behind the create of
/// shard 1's record at generation 1 with no attempt, each beside the entries a reset leaves. Each other
/// row ends the look with its reason: that log behind the bump of a first tenure, the log of a record
/// at a later generation, of another shard, and of another shard beside the seed's; bytes that do not
/// decode and a log that did not read; an entry named as the local record, as a refusal record, as an
/// unconfirmed one and as a staging entry; and a directory that did not list. A look that admitted the
/// empty log alone ends every cycle on the host that seeds; one that read shard 1's mark alone passes
/// the log that holds another shard's beside it; and one that took an unread log for the reset's
/// passes a host whose log it never saw.
#[test]
fn a_kill_form_starts_only_over_a_log_of_the_reset_and_the_seed_alone_and_no_local_record() {
    use crate::failover::records::ShardRecord;
    use crate::net::ownership::ShardGeneration;
    use crate::storage::store::Watermark;
    let logged = logged_behind;
    let other = crate::storage::store_tests::record();
    let seed = seed_record();
    let later = ShardRecord {
        generation: ShardGeneration::new(2).unwrap(),
        ..seed
    };
    let empty = Watermark::default().encode().unwrap();
    let (seeded, opened) = (logged(&[seed], false), logged(&[seed], true));
    let (flipped, elsewhere) = (logged(&[later], false), logged(&[other], false));
    let beside = logged(&[seed, other], false);
    let names = |names: &[&str]| {
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>()
    };
    let reset = names(&["bind.lock", "watermark", "supervisor", "open", "registrant"]);
    let look = |log: Option<&Vec<u8>>, entries: Option<&Vec<String>>| {
        let (log, entries) = (log.map(Vec::as_slice), entries.map(Vec::as_slice));
        Ahead { log, entries }.shown()
    };
    let line = |log: &str| {
        Ok(format!(
            "observe: retained state ahead of the start: the watermark log holds{log}; no local \
             record stands"
        ))
    };
    assert_eq!(
        look(Some(&empty), Some(&reset)),
        line(" the reset's first record alone")
    );
    assert_eq!(
        look(Some(&seeded), Some(&reset)),
        line(
            ", behind the reset's first record, the seed's one mark alone, of shard 1 at \
             generation 1 with no attempt"
        )
    );
    let beyond = "the watermark log holds a mark beyond the reset's first record and the seed's";
    let undecoded = "the watermark log does not read as a bounded regular file that decodes";
    for log in [&opened, &flipped, &elsewhere, &beside] {
        assert_eq!(look(Some(log), Some(&reset)), Err(beyond.to_owned()));
    }
    let (torn, unformed) = (seeded[..seeded.len() - 1].to_vec(), b"watermark".to_vec());
    for log in [Some(&torn), Some(&unformed), None] {
        assert_eq!(look(log, Some(&reset)), Err(undecoded.to_owned()));
    }
    let digest = "a".repeat(64);
    let local = [
        "authority".to_owned(),
        format!("authority-refused-{digest}"),
        format!("authority-unconfirmed-{digest}"),
        "authority.tmp".to_owned(),
    ];
    for name in local {
        let entries = names(&["bind.lock", "watermark", &name]);
        assert_eq!(
            look(Some(&seeded), Some(&entries)),
            Err("a local record stands ahead of the cycle's first start".to_owned()),
            "{name}"
        );
    }
    assert_eq!(
        look(Some(&seeded), None),
        Err("the state directory does not list".to_owned())
    );

    // The look's two rows, and the log as an end behind the cycle's own opens reads it: held to
    // shard 1 at generation 1 alone, with whatever attempts those opens left.
    let rows = |log: Option<&Vec<u8>>, entries: Option<&Vec<String>>| {
        let (log, entries) = (log.map(Vec::as_slice), entries.map(Vec::as_slice));
        Ahead { log, entries }.rows()
    };
    let row = |log: &str, record: &str| {
        [
            format!("LOOK\tplace\twatermark-log\t{log}"),
            format!("LOOK\tplace\tlocal-record\t{record}"),
        ]
    };
    assert_eq!(rows(Some(&empty), Some(&reset)), row("new", "new"));
    assert_eq!(rows(Some(&seeded), Some(&reset)), row("this-cycle", "new"));
    assert_eq!(rows(Some(&opened), None), row("other", "unread"));
    let local = names(&["authority"]);
    assert_eq!(rows(None, Some(&local)), row("unread", "other"));
    let behind = |log: &Vec<u8>| {
        let log = Some(log.as_slice());
        Ahead { log, entries: None }.log(true)
    };
    assert_eq!(behind(&opened), Place::ThisCycle);
    assert_eq!(behind(&seeded), Place::ThisCycle);
    for log in [&flipped, &elsewhere, &beside] {
        assert_eq!(behind(log), Place::Other);
    }
}

/// The look ahead of a kill form's `start` takes the log that the seed itself leaves ([`Ahead::log`]).
/// The seed is the owner's store session's own (`host::owner_store::seeded`), run over the store's test
/// double under the owner lock of a state directory that holds the sample mappings, behind the reset's
/// first record. The log it leaves is read from that directory and listed here: it holds one mark, of
/// shard 1 at generation 1 with no attempt, and no mark of a coverage page. The look reads the reset's
/// own log as `new` and the seed's as `this-cycle`. A session that then reads the shard's first
/// coverage page leaves that page's mark in the log: ahead of a start it is no seed's and reads
/// `other`, and behind the cycle's own opens it is this cycle's. A look that took each mark of a page
/// for the seed's passes the log of an earlier reader.
#[test]
fn the_look_ahead_of_the_start_takes_the_log_that_the_seed_itself_leaves() {
    use crate::failover::records::{CoveragePage, Host, Layout};
    use crate::host::owner_store::{Seed, WATERMARK_NAME, first_log, opened, seeded};
    use crate::storage::store::{Key, Watermark};
    let state = crate::host::config::tests::Scratch::new("exercise-seed-log");
    let mappings = crate::bind::mappings_tests::sample(None);
    mappings.write(&state.path("mappings")).unwrap();
    let nvme = mappings.nvme.expect("the sample's controller");
    let mut lock = crate::bind::OwnerLock::acquire(&state.path("")).expect("the owner lock");
    first_log(&mut lock).expect("the reset's first record");
    let held = || std::fs::read(state.path(WATERMARK_NAME)).expect("the watermark log");
    let look = |log: &[u8]| {
        let log = Some(log);
        Ahead { log, entries: None }.log(false)
    };
    assert_eq!(look(&held()), Place::New);
    let instance = "i-0123456789abcdef0";
    let seed = Seed {
        owner: (
            Host::new(7).unwrap(),
            crate::failover::attachments::InstanceId::new(instance).unwrap(),
        ),
        layout: Layout {
            units: 64,
            slots: 3,
            slot_units: 3,
            entries: 64,
        },
        keys: 1024,
    };
    let store = crate::storage::store::sim::Shared::new();
    seeded(&mut lock, &nvme, store.clone(), &seed).expect("the seed");
    let seeded = held();
    let marks = Watermark::listed(&seeded).expect("the seed's log lists");
    assert_eq!(
        marks,
        ["format 3, marks: 1", "shard 1: version 1, (g, E) = (1, 0)"]
    );
    assert_eq!(look(&seeded), Place::ThisCycle);
    let (_, mut client, (shard, _)) = opened(&mut lock, &nvme, store).expect("a session");
    let page = client.read::<CoveragePage>(Key::Page(shard, 0));
    page.expect("the seed's first coverage page");
    drop(client);
    let read = held();
    let marks = Watermark::listed(&read).expect("the reader's log lists");
    assert_eq!(marks.len(), 3, "{marks:?}");
    assert!(marks[2].starts_with("page 1#0: "), "{marks:?}");
    assert_eq!(look(&read), Place::Other);
    let behind = Ahead {
        log: Some(&read),
        entries: None,
    };
    assert_eq!(behind.log(true), Place::ThisCycle);
}

/// The record of shard 1 at generation 1 with no attempt, as a seed creates it.
fn seed_record() -> crate::failover::records::ShardRecord {
    use crate::net::ownership::{Shard, ShardGeneration};
    crate::failover::records::ShardRecord {
        shard: Shard::new(1).unwrap(),
        generation: ShardGeneration::new(1).unwrap(),
        ..crate::storage::store_tests::record()
    }
}

/// The bytes of the watermark log of one session of the store's test double behind its creates of
/// `records`, and behind a bump of each where `bumped`, as a tenure's open makes one.
fn logged_behind(records: &[crate::failover::records::ShardRecord], bumped: bool) -> Vec<u8> {
    use crate::storage::store::Client;
    use crate::storage::store::sim::{MemLog, Shared};
    let log = MemLog::default();
    let mut client = Client::open(Shared::new(), log.clone()).expect("a session");
    for record in records {
        let read = client.create_shard(*record).expect("the create");
        if bumped {
            client.bump(&read).expect("the bump");
        }
    }
    log.held().encode().expect("the log's bytes")
}

/// The starts behind the kill of the second owner-side case ([`restart_followed`], [`followed`]), over
/// the supervisor's record as it reads at each look, the last record standing for every later look. The
/// first child behind the killed one serves: the case goes on, and neither the mark is read nor the
/// stop asked. It ends at status 10 and no mark stood at the read: the follower waits for the
/// child behind it, and goes on where that child serves, which is the good cycle of a host with no
/// IOMMU. It ends at status 10 beside the mark of the running boot, or beside a mark that did not read:
/// the stop is asked once and the cycle is not met. It ends by another end with no service, or the
/// child behind a proof that passed ends with none: the same. A start that began ahead of the stop is
/// named, from the record as it reads behind the stop: a third start behind a refused proof, and a
/// fourth child. A record with no child of the readiness line, one that did not read and a stop that
/// ended above 0 each give their line. The mark is read once, and only behind a record that holds the
/// `end` line of the first child behind the killed one.
///
/// A follower that stopped at the first start which ends with no service fails the good cycle of a
/// host with no IOMMU; one that took each end at status 10 for a proof that passed waits on behind a
/// refused one, which the bound of this case's looks ends; one that read the mark ahead of the `end`
/// line reads a mark that a passing proof has yet to lift; and one that asked the stop at each look
/// asks it twice.
///
/// A successor that serves is taken only as the record's last child and as a child of the killed one's
/// volume. A child that serves with a start behind it, at the second child and at the third, and a
/// child of another volume under the next number each end the cycle as not met. A follower that took
/// the first child that serves, ahead of a look for a start behind it and of whatever volume, goes on
/// over each.
///
/// Around the case's own stop the record is read twice: ahead of it the newest child is the one that
/// the follower named, its volume with its incarnation, and serves now ([`still_served`]), and behind
/// the stop at status 0 that child is
/// the newest still and ended at status 0 ([`served_to_stop`]). A successor that ended between the two
/// looks and was followed by a further child, which the stop then ended, a successor that ended
/// otherwise than at status 0 and one with no end each give their words. A case that made no look
/// behind its stop releases behind that further child. The successor's number on another volume is
/// another child at both looks: a look that compared the number alone passes it.
#[test]
fn a_start_that_is_turned_down_behind_the_kill_stops_the_unit_once_and_the_cycle_is_not_met() {
    use std::cell::Cell;
    let serving = "start volume=vol-0a incarnation=2 serving_us=1150";
    let start = |n: u64| {
        format!(
            "start volume=vol-0a incarnation={n} at_us=100 pid=41 started=9 command=/bin/owner run\n"
        )
    };
    let serves = |n: u64| format!("status volume=vol-0a incarnation={n} at_us=110 phase=Serving\n");
    let end = |n: u64, waited: &str| {
        format!("end volume=vol-0a incarnation={n} at_us=120 {waited} label=none\n")
    };
    let killed = format!("{}{}{}", start(2), serves(2), end(2, "signal=9"));
    let second = format!("{killed}{}", start(3));
    let proved = format!("{second}{}", end(3, "exit=10"));
    // One run of the follower on a host whose IOMMU class reads `iommu` and on which the children of
    // the incarnations `gone` run no more: its lines, how often it read the mark and how often it
    // asked the stop.
    let run_on = |records: &[&str],
                  mark: Option<bool>,
                  stopped: Option<i32>,
                  iommu: Option<bool>,
                  gone: &[u64]| {
        let (looks, reads, stops, pauses) =
            (Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0));
        let at = || records[(looks.get() - 1_usize).min(records.len() - 1)];
        let mut recorded = || {
            looks.set(looks.get() + 1);
            Some(crate::bind::supervise::runs(at().as_bytes()))
        };
        let mut marked = || {
            let ended = at().contains("end volume=vol-0a incarnation=3 ");
            assert!(ended, "the mark is read behind the end line: {}", at());
            reads.set(reads.get() + 1);
            mark
        };
        let mut stop = || {
            stops.set(stops.get() + 1);
            stopped
        };
        let mut pause = || {
            pauses.set(pauses.get() + 1);
            assert!(
                pauses.get() < 8,
                "the follower waits on a record that does not change"
            );
        };
        // Each pause of the case stands for 100 s of the host's clock.
        let mut elapsed = || pauses.get() * 100;
        let host = Follower {
            iommu,
            running: &|run| !gone.contains(&run.start.incarnation.get()),
            marked: &mut marked,
            stop: &mut stop,
            elapsed: &mut elapsed,
            pause: &mut pause,
        };
        let lines = restart_followed(serving, &mut recorded, host);
        // The child that the follower names is the one of its last line.
        let lines = lines.map(|(lines, served)| {
            let named = format!("incarnation={served}, serves");
            assert!(lines.last().is_some_and(|line| line.ends_with(&named)));
            lines
        });
        // The mark's row stands ahead of the outcome's line, one for the one read of the mark.
        let word = match mark {
            Some(false) => "absent",
            Some(true) => "stands",
            None => "unread",
        };
        let row = format!("RUN\tmark\t2\t{word}");
        let strip = |mut lines: Vec<String>| {
            let rows = lines.iter().filter(|line| line.starts_with("RUN\t"));
            assert_eq!(rows.count(), reads.get(), "{lines:?}");
            assert_eq!(lines.first() == Some(&row), reads.get() == 1, "{lines:?}");
            lines.retain(|line| !line.starts_with("RUN\t"));
            lines
        };
        (lines.map(strip).map_err(strip), reads.get(), stops.get())
    };
    // The same on a host with no IOMMU, every child's process running.
    let run = |records: &[&str], mark: Option<bool>, stopped: Option<i32>| {
        run_on(records, mark, stopped, Some(false), &[])
    };
    let line = |words: &str| vec![format!("observe: restart: {words}")];
    // The line of a cycle that is not met: what ended it, a start that began ahead of the stop where
    // one did, and the stop that was asked, with its status.
    let unmet_with = |words: &str, tail: &str, status: i32| {
        line(&format!(
            "the cycle is not met: {words}{tail}; the unit's stop was asked and ended at status \
             {status}"
        ))
    };
    let unmet = |words: &str| unmet_with(words, "", 0);
    let third = "the start behind the kill, incarnation=3";
    let passed = format!("{third}, ended at exit=10 and no mark stood at the read");
    let behind = "; a start stands behind the start that was turned down, incarnation=";

    // The successor serves: no read of the mark, no stop.
    let served = format!("{second}{}", serves(3));
    assert_eq!(
        run(&[&killed, &second, &served], Some(true), Some(0)),
        (Ok(line(&format!("{third}, serves"))), 0, 0)
    );
    // The proof passed and the child behind it serves.
    let fourth = format!("{proved}{}", start(4));
    let good = format!("{fourth}{}", serves(4));
    assert_eq!(
        run(&[&second, &proved, &fourth, &good], Some(false), Some(0)),
        (
            Ok(line(&format!(
                "{passed}; the start behind it, incarnation=4, serves"
            ))),
            1,
            0
        )
    );
    // The proof was refused: the stop is asked once.
    let refused = format!(
        "{third}, ended at exit=10 beside the mark of the running boot: its proof was refused"
    );
    assert_eq!(
        run(&[&proved], Some(true), Some(0)),
        (Err(unmet(&refused)), 1, 1)
    );
    // A third start began ahead of the stop: the record behind the stop names it.
    let named = unmet_with(&refused, &format!("{behind}4"), 0);
    assert_eq!(
        run(&[&proved, &proved, &fourth], Some(true), Some(0)),
        (Err(named), 1, 1)
    );
    // A mark that did not read counts as one that stands.
    let unread = format!(
        "{third}, ended at exit=10 and the mark of the boot did not read: its proof is not shown \
         to have passed"
    );
    assert_eq!(run(&[&proved], None, Some(0)), (Err(unmet(&unread)), 1, 1));
    // Another end with no service: the mark is not read.
    let failed = format!("{second}{}", end(3, "exit=1"));
    assert_eq!(
        run(&[&failed], Some(false), Some(0)),
        (
            Err(unmet(&format!("{third}, ended at exit=1 with no service"))),
            0,
            1
        )
    );
    // The child behind a proof that passed ends with no service, and a fourth child stands behind it.
    let again = format!("{fourth}{}", end(4, "exit=10"));
    let turned =
        format!("{passed}; the start behind it, incarnation=4, ended at exit=10 with no service");
    assert_eq!(
        run(&[&again], Some(false), Some(0)),
        (Err(unmet(&turned)), 1, 1)
    );
    let fifth = format!("{again}{}", start(5));
    let named = unmet_with(&turned, &format!("{behind}5"), 0);
    assert_eq!(run(&[&fifth], Some(false), Some(0)), (Err(named), 1, 1));
    // A record of another child, and a stop that ended above 0.
    let other = format!("{}{}", start(7), serves(7));
    let none = "the supervisor's record holds no child of the readiness line";
    assert_eq!(
        run(&[&other], Some(false), Some(0)),
        (Err(unmet(none)), 0, 1)
    );
    let unstopped = unmet_with(none, "", 1);
    assert_eq!(run(&[&other], Some(false), Some(1)), (Err(unstopped), 0, 1));
    // A record that did not read: the stop is asked once, and the line stands as it is behind the
    // stop, whatever the record then reads, since the stop gives the awaited child an end. A
    // follower that took the second look's line names an end that its own stop made.
    let unread = "the supervisor's record does not read";
    for behind in [None, Some(failed.as_str())] {
        let (looks, stops) = (Cell::new(0), Cell::new(0));
        let host = Follower {
            iommu: Some(false),
            running: &|_| true,
            marked: &mut || panic!("no mark is read behind a record that did not read"),
            stop: &mut || {
                stops.set(stops.get() + 1);
                Some(0)
            },
            elapsed: &mut || 0,
            pause: &mut || panic!("no pause behind a record that did not read"),
        };
        let mut recorded = || {
            looks.set(looks.get() + 1);
            let behind = behind.filter(|_| looks.get() > 1);
            behind.map(|record| crate::bind::supervise::runs(record.as_bytes()))
        };
        let lines = restart_followed(serving, &mut recorded, host);
        assert_eq!((lines, stops.get()), (Err(unmet(unread)), 1), "{behind:?}");
    }
    // A wait that ran out: the starts behind the kill gave no child that serves and no end inside
    // the follower's bound, 480 s, here five pauses of 100 s. The stop is asked once, and the line
    // stands behind it where the record then holds the end that the stop gave the child. A
    // follower with no bound waits to the case's deadline, which the bound of this case's pauses
    // ends.
    let waited = "the starts behind the kill gave no child that serves and no end inside 480 s";
    assert_eq!(
        run(&[&second], Some(false), Some(0)),
        (Err(unmet(waited)), 0, 1)
    );
    // A successor that keeps its custody serves nothing, whatever status follows its custody line.
    let kept = format!(
        "{second}line volume=vol-0a incarnation=3 at_us=105 text=custody kept\n{}",
        serves(3)
    );
    assert_eq!(
        run(&[&kept], Some(false), Some(0)),
        (Err(unmet(waited)), 0, 1)
    );
    let stopped = format!("{second}{}", end(3, "signal=15"));
    let looks = [&second[..]; 6];
    let looks = [&looks[..], &[&stopped[..]]].concat();
    assert_eq!(
        run(&looks, Some(false), Some(0)),
        (Err(unmet(waited)), 0, 1)
    );

    // A proof under the mark is a host with no IOMMU's alone: an end at status 10 with no mark left
    // is no passed proof where the class lists a unit or did not read.
    for (class, word) in [(Some(true), "present"), (None, "unread")] {
        let turned = format!(
            "{third}, ended at exit=10 and no mark stood at the read, on a host whose IOMMU class \
             reads {word}: a proof under the mark is a host with no IOMMU's alone"
        );
        assert_eq!(
            run_on(&[&proved], Some(false), Some(0), class, &[]),
            (Err(unmet(&turned)), 1, 1)
        );
    }
    // A child serves only while it runs. One that served and ended is no service, behind the kill
    // as behind a proof that passed; one that runs no more with no end line is waited for, to its
    // end.
    let ended = format!("{served}{}", end(3, "exit=1"));
    let turned = format!("{third}, served and ended at exit=1");
    assert_eq!(
        run(&[&ended], Some(false), Some(0)),
        (Err(unmet(&turned)), 0, 1)
    );
    let crashed = format!("{served}{}", end(3, "signal=11"));
    let turned = format!("{third}, served and ended at signal=11");
    assert_eq!(
        run_on(
            &[&served, &crashed],
            Some(false),
            Some(0),
            Some(false),
            &[3]
        ),
        (Err(unmet(&turned)), 0, 1)
    );
    let ended = format!("{good}{}", end(4, "exit=1"));
    let turned =
        format!("{passed}; the start behind it, incarnation=4, served and ended at exit=1");
    assert_eq!(
        run(&[&ended], Some(false), Some(0)),
        (Err(unmet(&turned)), 1, 1)
    );
    // The third child serves only while its process runs: one whose process runs no more is waited
    // for, and its end then turns the cycle down. A follower that took its `Serving` status alone
    // goes on at the first look.
    assert_eq!(
        run_on(
            &[&good, &good, &ended],
            Some(false),
            Some(0),
            Some(false),
            &[4]
        ),
        (Err(unmet(&turned)), 1, 1)
    );
    // A child that reached `Serving`, reads another phase and has no end left its service: the
    // cycle is not met at that look, with its process running, and the stop is asked once. A
    // follower that took the first `Serving` status for service goes on, and one that read the
    // phase alone waits on.
    for phase in ["Withdrawn", "Held", "Closing", "Parked"] {
        let status =
            |n: u64| format!("status volume=vol-0a incarnation={n} at_us=130 phase={phase}\n");
        let left = format!("left its service with no end: its phase reads {phase}");
        let second = format!("{served}{}", status(3));
        assert_eq!(
            run(&[&second], Some(false), Some(0)),
            (Err(unmet(&format!("{third}, {left}"))), 0, 1),
            "{phase}"
        );
        let fourth = format!("{good}{}", status(4));
        let turned = format!("{passed}; the start behind it, incarnation=4, {left}");
        assert_eq!(
            run(&[&fourth], Some(false), Some(0)),
            (Err(unmet(&turned)), 1, 1),
            "{phase}"
        );
    }
    // A child with no end line and a later start behind it is no cycle, at the second child and at
    // the third: one stop each.
    let orphan = format!("{second}{}", start(4));
    let what = format!("{third}, has no end line and a start stands behind it");
    assert_eq!(
        run(&[&orphan], Some(false), Some(0)),
        (Err(unmet(&what)), 0, 1)
    );
    let orphan = format!("{fourth}{}", start(5));
    let what = format!(
        "{passed}; the start behind it, incarnation=4, has no end line and a start stands behind it"
    );
    assert_eq!(
        run(&[&orphan], Some(false), Some(0)),
        (Err(unmet(&what)), 1, 1)
    );

    // A successor that serves is taken only as the record's last child and as a child of the
    // killed one's volume. A follower that took the first child that serves goes on over a record
    // whose supervisor started a further child behind it, at the second child and at the third, and
    // over a child of another volume under the next number.
    let followed_on = format!("{second}{}{}", serves(3), start(4));
    let what = format!("{third}, has no end line and a start stands behind it");
    assert_eq!(
        run(&[&followed_on], Some(false), Some(0)),
        (Err(unmet(&what)), 0, 1)
    );
    let followed_on = format!("{fourth}{}{}", serves(4), start(5));
    let what = format!(
        "{passed}; the start behind it, incarnation=4, has no end line and a start stands behind it"
    );
    assert_eq!(
        run(&[&followed_on], Some(false), Some(0)),
        (Err(unmet(&what)), 1, 1)
    );
    let on = |volume: &str, n: u64| {
        format!(
            "start volume={volume} incarnation={n} at_us=100 pid=41 started=9 command=/bin/owner run\n\
             status volume={volume} incarnation={n} at_us=110 phase=Serving\n"
        )
    };
    let strange = "is a child of another volume than the readiness line's, volume=vol-0b";
    let elsewhere = format!("{killed}{}", on("vol-0b", 3));
    assert_eq!(
        run(&[&elsewhere], Some(false), Some(0)),
        (Err(unmet(&format!("{third}, {strange}"))), 0, 1)
    );
    let elsewhere = format!("{proved}{}", on("vol-0b", 4));
    let what = format!("{passed}; the start behind it, incarnation=4, {strange}");
    assert_eq!(
        run(&[&elsewhere], Some(false), Some(0)),
        (Err(unmet(&what)), 1, 1)
    );

    // Ahead of the case's own stop the record's newest child is the one that the follower named,
    // its volume with its incarnation, and serves now: the record's bytes held, the probe's answer
    // decides.
    let children = |record: &str| crate::bind::supervise::runs(record.as_bytes());
    let fourth_child = ("vol-0a", 4);
    assert_eq!(
        still_served(Some(&children(&good)), fourth_child, &|_| true),
        Ok(())
    );
    let child = "the child that served behind the kill, volume=vol-0a incarnation=4";
    assert_eq!(
        still_served(Some(&children(&good)), fourth_child, &|_| false),
        Err(format!(
            "{child}, is not shown to run ahead of the case's stop"
        ))
    );
    let parked = format!("{good}status volume=vol-0a incarnation=4 at_us=130 phase=Parked\n");
    assert_eq!(
        still_served(Some(&children(&parked)), fourth_child, &|_| true),
        Err(format!(
            "{child}, left its service with no end ahead of the case's stop: its phase reads Parked"
        ))
    );
    // A child that keeps its custody is named so, in the words of the look ahead of the kill.
    let kept = format!(
        "{good}line volume=vol-0a incarnation=4 at_us=130 text=custody kept\n{}",
        serves(4)
    );
    assert_eq!(
        still_served(Some(&children(&kept)), fourth_child, &|_| true),
        Err(format!(
            "{child}, keeps its custody and serves nothing ahead of the case's stop"
        ))
    );
    let later = format!("{ended}{}{}", start(5), serves(5));
    let refused = [
        (
            Some(children(&ended)),
            "the child that served behind the kill, volume=vol-0a incarnation=4, ended at exit=1 \
             ahead of the case's stop",
        ),
        (
            Some(children(&later)),
            "the newest child of the supervisor's record, volume=vol-0a incarnation=5, is not the \
             one that served behind the kill, volume=vol-0a incarnation=4",
        ),
        (Some(Vec::new()), "the supervisor's record holds no child"),
        (
            None,
            "the supervisor's record does not read ahead of the case's stop",
        ),
    ];
    for (runs, what) in refused {
        let served = still_served(runs.as_deref(), fourth_child, &|_| true);
        assert_eq!(served, Err(what.to_owned()));
    }
    // An incarnation counts inside one volume: the successor's number on another volume is another
    // child, at the look ahead of the stop and at the one behind it. A look that compared the number
    // alone passes both.
    let apart = ("vol-0b", 4);
    assert_eq!(
        still_served(Some(&children(&good)), apart, &|_| true),
        Err(
            "the newest child of the supervisor's record, volume=vol-0a incarnation=4, is not the \
             one that served behind the kill, volume=vol-0b incarnation=4"
                .to_owned()
        )
    );

    // Behind the case's own stop at status 0 the record is read once more ([`served_to_stop`]): the
    // child that the look above judged is the record's newest still and ended at status 0. Between
    // the two looks that child can end and the supervisor can start a further one, which the stop
    // then ends: a case that made no look behind its stop releases behind that further start.
    let behind = |record: &str| served_to_stop(Ok(children(record)), fourth_child);
    let stopped = format!("{good}{}", end(4, "exit=0"));
    assert_eq!(behind(&stopped), Ok(()));
    assert_eq!(
        served_to_stop(Ok(children(&stopped)), apart),
        Err(
            "the newest child of the supervisor's record behind the case's stop, volume=vol-0a \
             incarnation=4, is not the one that served behind the kill, volume=vol-0b incarnation=4"
                .to_owned()
        )
    );
    let further = format!("{ended}{}{}{}", start(5), serves(5), end(5, "exit=0"));
    let refused = [
        (
            further,
            "the newest child of the supervisor's record behind the case's stop, volume=vol-0a \
             incarnation=5, is not the one that served behind the kill, volume=vol-0a incarnation=4"
                .to_owned(),
        ),
        (
            ended,
            format!("{child}, ended at exit=1 behind the case's stop, and not at status 0"),
        ),
        (
            format!("{good}{}", end(4, "signal=9")),
            format!("{child}, ended at signal=9 behind the case's stop, and not at status 0"),
        ),
        (good, format!("{child}, has no end behind the case's stop")),
        (
            String::new(),
            "the supervisor's record holds no child behind the case's stop".to_owned(),
        ),
    ];
    for (record, what) in refused {
        assert_eq!(behind(&record), Err(what), "{record}");
    }
    let unread = std::io::Error::other("longer than the reader's bound");
    assert_eq!(
        served_to_stop(Err(unread), fourth_child),
        Err(
            "the supervisor's record does not read behind the case's stop: longer than the \
             reader's bound"
                .to_owned()
        )
    );

    // The line of an end where a command behind the marker ended above 0.
    let what = "kill ended at Some(1), and a signal may have been sent: refused";
    assert_eq!(
        unmet_line("kill", what, Some(0)),
        format!(
            "observe: kill: the cycle is not met: {what}; the unit's stop was asked and ended at \
             status 0"
        )
    );
    assert_eq!(
        unmet_line("restart", "supervised-restart ended at Some(3): ", Some(3)),
        "observe: restart: the cycle is not met: supervised-restart ended at Some(3): ; the \
         unit's stop was asked and ended at status 3"
    );
    assert_eq!(
        unmet_line("kill", what, None),
        format!(
            "observe: kill: the cycle is not met: {what}; the unit's stop was asked and ended \
             with no status"
        )
    );
}

/// The rows of a kill form, which the one who orders a kill cuts from the case's standard error: each a
/// tag, `LOOK` or `RUN`, and its fields, one tab between two. The look ahead of the signal on the
/// cycle's first owner ([`look_rows`]) gives its twelve rows in order, the last the run's first; each
/// other row of this case changes one reading. A read that failed or was not made reads `unread` and
/// leaves no row out: with nothing read, every row stands and reads so. The host's row reads `no` for
/// a check that found another run and `unread` for one whose reason is a read that failed. The status
/// of the owners is 0 for a newest child that does not serve and `unread` above one owner. The state
/// directory reads `this-cycle` only behind a check of retained state that holds, `other` where a read
/// found other state and `unread` where one failed. The volume's two rows stand only behind that
/// check, and
/// the fresh open is the row of the volume's roots. A row set that left a row out for an unread value,
/// or that read the volume from the fresh open, fails here.
///
/// At a case's end the record gives one row a child ([`start_rows`]) and the marker that stays gives
/// its boot ([`marker_row`]). At an end where the cycle is not met ([`Unmet::rows`]) the rows show the
/// starts, the unit, the marker, the owner lock, and the state directory's two files read again.
#[test]
fn the_rows_of_a_kill_form_state_each_term_and_read_unread_where_a_read_failed() {
    let rows = |text: &str| text.split('\n').map(str::to_owned).collect::<Vec<_>>();
    let boot = "6f2a9a1c-0000-4000-8000-000000000001";
    let serving = "start volume=vol-0a incarnation=2 serving_us=1150";
    let start = |n: u64| {
        format!(
            "start volume=vol-0a incarnation={n} at_us=100 pid=41 started=9 command=/bin/owner run\n"
        )
    };
    let serves = |n: u64| format!("status volume=vol-0a incarnation={n} at_us=110 phase=Serving\n");
    let end = |n: u64, waited: &str| {
        format!("end volume=vol-0a incarnation={n} at_us=120 {waited} label=none\n")
    };
    let children = |record: &str| crate::bind::supervise::runs(record.as_bytes());
    let (one, unserved) = (
        children(&format!("{}{}", start(2), serves(2))),
        children(&start(2)),
    );
    let fresh = b"open volume=vol-0a incarnation=2 opened fresh tenure=1.2\n".to_vec();
    let warm = b"open volume=vol-0a incarnation=2 opened warm tenure=1.4\n".to_vec();
    let digest = "a".repeat(64);
    let registrant = |volume: &str| {
        format!(
            "registrant volume={volume} incarnation=2 local={digest} own={digest} holder={digest}\n"
        )
        .into_bytes()
    };
    let (own, elsewhere) = (registrant("vol-0a"), registrant("vol-0b"));
    let zeros = Cleared {
        volume: "vol-0a".to_owned(),
        bytes: 137_438_953_472,
        seconds: 612,
        serial: "S4EWNX0R".to_owned(),
        capacity: 137_438_953_472,
    };
    let moved_read = Cleared {
        volume: "vol-0b".to_owned(),
        ..zeros.clone()
    };
    let kept = Retained {
        serving,
        runs: Some(&one),
        running: true,
        lock: Some(true),
        files: [Some(&fresh), Some(&own)],
        kill: Some(None),
        stored: Some(0),
        cleared: Some(&zeros),
        bound: Some(("S4EWNX0R", 137_438_953_472)),
    };
    let shown: Result<String, String> = Ok("observe: exclusive use: shown".to_owned());
    // The status row is written from the observation that the check of retained state judged. The
    // process of this record's child runs at no probe of this host, and the look's one observation
    // says that it ran: the check passes, the marker is laid behind it, which the signal's command
    // follows, and the row reads 1 as the verdict does. Rows that asked the host once more read 0
    // here, under a kill that goes on.
    assert!(
        !crate::bind::supervise::running(&one[0]),
        "the scene: no such process runs on this host"
    );
    let verdict = kept.shown();
    let observed = look_rows(
        Some(1),
        (Some(&shown), Place::ThisCycle),
        Some((&kept, &verdict)),
        Some(&zeros),
        Some(boot),
        Some(false),
    );
    let laid = std::cell::Cell::new(false);
    let mark = |_: &str| {
        laid.set(true);
        Ok(std::path::PathBuf::from("/run/marker"))
    };
    let reserved = reserved_ahead(1, shown.clone(), verdict, Some(boot), mark);
    assert_eq!(
        (observed[1].as_str(), reserved.is_ok(), laid.get()),
        ("LOOK\towners\tstatus\t1", true, true),
        "the row and the verdict of one observation"
    );
    let look =
        |owners, sole: Option<&Result<String, String>>, custody, kept: Option<&Retained<'_>>| {
            let held = kept.map(Retained::shown);
            let retained = kept.zip(held.as_ref());
            let (boot, iommu) = (Some(boot), Some(false));
            look_rows(owners, (sole, custody), retained, Some(&zeros), boot, iommu)
        };
    let whole = look(Some(1), Some(&shown), Place::ThisCycle, Some(&kept));
    let stated = format!(
        "LOOK\towners\tconfig\t1\nLOOK\towners\tstatus\t1\nLOOK\thost\towner\tsole\tyes\n\
         LOOK\thost\towner\tboot\t{boot}\nLOOK\thost\towner\tiommu\tnone\nLOOK\tvolume\tid\tvol-0a\n\
         LOOK\tplace\tstate-directory\tthis-cycle\n\
         LOOK\tplace\tvolume\tthis-cycle\tcleared-whole\tvol-0a\t137438953472\t612\n\
         LOOK\tplace\tvolume-roots\tthis-cycle\nLOOK\tplace\tcustody-directory\tthis-cycle\n\
         LOOK\tplace\tcell-directories\tunread\nRUN\tboot\towner\t{boot}"
    );
    assert_eq!(whole, rows(&stated));

    // Nothing read: every row stands, and reads `unread`.
    let nothing = look_rows(None, (None, Place::Unread), None, None, None, None);
    let unread = "LOOK\towners\tconfig\tunread\nLOOK\towners\tstatus\tunread\n\
                  LOOK\thost\towner\tsole\tunread\nLOOK\thost\towner\tboot\tunread\n\
                  LOOK\thost\towner\tiommu\tunread\nLOOK\tvolume\tid\tunread\n\
                  LOOK\tplace\tstate-directory\tunread\nLOOK\tplace\tvolume\tunread\n\
                  LOOK\tplace\tvolume-roots\tunread\nLOOK\tplace\tcustody-directory\tunread\n\
                  LOOK\tplace\tcell-directories\tunread\nRUN\tboot\towner\tunread";
    assert_eq!(nothing, rows(unread));

    // One reading changed: the rows that differ from the whole look's, by their place in it.
    let differs = |changed: Vec<String>| {
        let differing = changed.into_iter().zip(&whole).enumerate();
        let differing = differing.filter(|(_, (row, whole))| row != *whole);
        differing
            .map(|(at, (row, _))| (at, row))
            .collect::<Vec<_>>()
    };
    let row = |at: usize, row: &str| vec![(at, row.to_owned())];
    let found: Result<String, String> =
        Err("process 60 executes the owner program outside the unit".to_owned());
    let failed: Result<String, String> = Err("this process's group does not read".to_owned());
    let unusable: Result<String, String> =
        Err("/var/tmp/custody/fis.lock does not read: Permission denied (os error 13)".to_owned());
    assert_eq!(
        differs(look(Some(1), Some(&found), Place::ThisCycle, Some(&kept))),
        row(2, "LOOK\thost\towner\tsole\tno")
    );
    for reason in [&failed, &unusable] {
        assert_eq!(
            differs(look(Some(1), Some(reason), Place::ThisCycle, Some(&kept))),
            row(2, "LOOK\thost\towner\tsole\tunread")
        );
    }
    assert_eq!(
        differs(look(Some(1), Some(&shown), Place::Other, Some(&kept))),
        row(9, "LOOK\tplace\tcustody-directory\tother")
    );
    let several = differs(look(Some(2), Some(&shown), Place::ThisCycle, Some(&kept)));
    let two = [
        (0, "LOOK\towners\tconfig\t2".to_owned()),
        (1, "LOOK\towners\tstatus\tunread".to_owned()),
    ];
    assert_eq!(several, two);
    // A child that does not serve now is one that the check of retained state refuses: the status
    // reads 0, the state directory `other`, and the volume's two rows `unread`.
    let unserving =
        |kept: &Retained<'_>| differs(look(Some(1), Some(&shown), Place::ThisCycle, Some(kept)));
    let refused = [
        (1, "LOOK\towners\tstatus\t0".to_owned()),
        (5, "LOOK\tvolume\tid\tunread".to_owned()),
        (6, "LOOK\tplace\tstate-directory\tother".to_owned()),
        (7, "LOOK\tplace\tvolume\tunread".to_owned()),
    ];
    let waiting = Retained {
        runs: Some(&unserved),
        ..kept
    };
    assert_eq!(unserving(&waiting), refused);
    // The child serves only while its process runs: the record's bytes held, the row reads 0 where
    // the probe says that it runs no more.
    let dead = Retained {
        running: false,
        ..kept
    };
    assert_eq!(unserving(&dead), refused);
    // A child that keeps its custody serves nothing, whatever status follows its custody line.
    let custody = "line volume=vol-0a incarnation=2 at_us=105 text=custody kept\n";
    let parked = children(&format!("{}{custody}{}", start(2), serves(2)));
    let parked = Retained {
        runs: Some(&parked),
        ..kept
    };
    assert_eq!(unserving(&parked), refused);
    // A warm open: state that is retained, and roots that are not this cycle's. The volume's two
    // rows read `unread` with it: the two files name one volume, and the check that holds them to
    // the child of the readiness line refused.
    let loaded = Retained {
        files: [Some(&warm), Some(&own)],
        ..kept
    };
    let other = [
        (5, "LOOK\tvolume\tid\tunread".to_owned()),
        (6, "LOOK\tplace\tstate-directory\tother".to_owned()),
        (7, "LOOK\tplace\tvolume\tunread".to_owned()),
        (8, "LOOK\tplace\tvolume-roots\tother".to_owned()),
    ];
    assert_eq!(
        differs(look(Some(1), Some(&shown), Place::ThisCycle, Some(&loaded))),
        other
    );
    // An open file that did not read, and a registrant file of another volume.
    let unopened = Retained {
        files: [None, Some(&own)],
        ..kept
    };
    let none = [
        (5, "LOOK\tvolume\tid\tunread".to_owned()),
        (6, "LOOK\tplace\tstate-directory\tunread".to_owned()),
        (7, "LOOK\tplace\tvolume\tunread".to_owned()),
        (8, "LOOK\tplace\tvolume-roots\tunread".to_owned()),
    ];
    assert_eq!(
        differs(look(
            Some(1),
            Some(&shown),
            Place::ThisCycle,
            Some(&unopened)
        )),
        none
    );
    let moved = Retained {
        files: [Some(&fresh), Some(&elsewhere)],
        ..kept
    };
    let two = [
        (5, "LOOK\tvolume\tid\tunread".to_owned()),
        (6, "LOOK\tplace\tstate-directory\tother".to_owned()),
        (7, "LOOK\tplace\tvolume\tunread".to_owned()),
    ];
    assert_eq!(
        differs(look(Some(1), Some(&shown), Place::ThisCycle, Some(&moved))),
        two
    );
    // A read of another volume than the serving child's: the volume's row reads `unread`.
    let strayed = Retained {
        cleared: Some(&moved_read),
        ..kept
    };
    let held = strayed.shown();
    let stray = look_rows(
        Some(1),
        (Some(&shown), Place::ThisCycle),
        Some((&strayed, &held)),
        Some(&moved_read),
        Some(boot),
        Some(false),
    );
    let two = [
        (5, "LOOK\tvolume\tid\tunread".to_owned()),
        (6, "LOOK\tplace\tstate-directory\tother".to_owned()),
        (7, "LOOK\tplace\tvolume\tunread".to_owned()),
    ];
    assert_eq!(differs(stray), two);
    let present = look_rows(
        Some(1),
        (Some(&shown), Place::ThisCycle),
        None,
        None,
        None,
        Some(true),
    );
    assert_eq!(present[4], "LOOK\thost\towner\tiommu\tpresent");
    // The standby's two rows.
    let standby = host_rows("standby", Some(&shown), Some(boot));
    let two = [
        "LOOK\thost\tstandby\tsole\tyes".to_owned(),
        format!("LOOK\thost\tstandby\tboot\t{boot}"),
    ];
    assert_eq!(standby, two);

    // The two checks' rows inside the minute, each with the second of its reads: `ok`, `failed` for
    // a read that found what refuses the kill, and `unread` for one that failed or was not made.
    let seconds = [Some(1_798_742_405), Some(1_798_742_406)];
    let at = |words: [&str; 2]| {
        [
            format!(
                "RUN\tcheck\texclusive-use\t{}\t2026-12-31T18:40:05Z",
                words[0]
            ),
            format!(
                "RUN\tcheck\tretained-state\t{}\t2026-12-31T18:40:06Z",
                words[1]
            ),
        ]
    };
    let (held, altered, unshown) = (kept.shown(), loaded.shown(), unopened.shown());
    assert_eq!(
        check_rows(Some(&shown), Some(&held), seconds),
        at(["ok", "ok"])
    );
    assert_eq!(
        check_rows(Some(&found), Some(&altered), seconds),
        at(["failed", "failed"])
    );
    assert_eq!(
        check_rows(Some(&failed), Some(&unshown), seconds),
        at(["unread", "unread"])
    );
    assert_eq!(check_rows(None, None, seconds), at(["unread", "unread"]));
    // A sample of the clock that did not read gives a row no second: it reads `unread` in the
    // second's place, and never the first second of 1970.
    assert_eq!(
        check_rows(Some(&shown), Some(&held), [None; 2]),
        [
            "RUN\tcheck\texclusive-use\tok\tunread",
            "RUN\tcheck\tretained-state\tok\tunread"
        ]
    );

    // The record's rows at a case's end, and the marker's.
    let killed = format!("{}{}{}", start(2), serves(2), end(2, "signal=9"));
    let proved = format!("{killed}{}{}", start(3), end(3, "exit=10"));
    let serve = children(&format!("{proved}{}{}", start(4), serves(4)));
    assert_eq!(
        start_rows(Some(&serve), &|_| true),
        rows("RUN\tstart\t1\tsignal=9\nRUN\tstart\t2\texit=10\nRUN\tstart\t3\tserving")
    );
    let begun = children(&format!("{proved}{}", start(4)));
    assert_eq!(
        start_rows(Some(&begun), &|_| true)[2],
        "RUN\tstart\t3\tstarted"
    );
    // A child whose supervisor was ended with it has no end line: it serves by the record alone,
    // and its row says so only where its process runs.
    assert_eq!(
        start_rows(Some(&one), &|_| false),
        rows("RUN\tstart\t1\tno-end")
    );
    assert_eq!(
        start_rows(Some(&one), &|_| true),
        rows("RUN\tstart\t1\tserving")
    );
    // A child that reached `Serving` and reads another phase, with no end, has a word of its own.
    let parked = format!(
        "{}{}status volume=vol-0a incarnation=2 at_us=130 phase=Parked\n",
        start(2),
        serves(2)
    );
    assert_eq!(
        start_rows(Some(&children(&parked)), &|_| true),
        rows("RUN\tstart\t1\tleft-serving")
    );
    // A child that keeps its custody serves nothing, whatever status follows its custody line.
    let kept = format!(
        "{}line volume=vol-0a incarnation=2 at_us=105 text=custody kept\n{}",
        start(2),
        serves(2)
    );
    assert_eq!(
        start_rows(Some(&children(&kept)), &|_| true),
        rows("RUN\tstart\t1\tcustody-kept")
    );
    assert_eq!(start_rows(None, &|_| true), rows("RUN\tstart\tunread"));
    let marker = marker_line(
        boot,
        "owner-supervised-sigkill",
        "kestrike-owner@lab.service",
    );
    assert_eq!(
        marker_row(Some(marker.as_bytes())),
        format!("RUN\tmarker\tkept\t{boot}")
    );
    for unread in [None, Some(&b"{}"[..]), Some(&b"kill"[..])] {
        assert_eq!(marker_row(unread), "RUN\tmarker\tunread");
    }

    // An end where the cycle is not met, behind the stop.
    let seed = seed_record();
    let opened = logged_behind(&[seed], true);
    let flipped = crate::failover::records::ShardRecord {
        generation: crate::net::ownership::ShardGeneration::new(2).unwrap(),
        ..seed
    };
    let flipped = logged_behind(&[flipped], false);
    let entries = ["bind.lock", "watermark", "authority", "cell-unstopped"].map(str::to_owned);
    let unmet = Unmet {
        runs: Some(&begun),
        running: &|_| true,
        unit: Some("inactive"),
        marker: Some(marker.as_bytes()),
        held: Some(false),
        state: Ahead {
            log: Some(&opened),
            entries: Some(&entries),
        },
    };
    let stopped = format!(
        "RUN\tstart\t1\tsignal=9\nRUN\tstart\t2\texit=10\nRUN\tstart\t3\tstarted\n\
         RUN\tunit\tstopped\nRUN\tmarker\tkept\t{boot}\nRUN\tlock\tfree\n\
         RUN\tplace\twatermark-log\tthis-cycle\nRUN\tplace\tlocal-record\tthis-cycle\n\
         RUN\tplace\tstate-directory\tthis-cycle"
    );
    assert_eq!(unmet.rows(), rows(&stopped));
    let tail = |unmet: Unmet<'_>| unmet.rows().split_off(3);
    let last = |unit: &str, lock: &str, log: &str, state: &str| {
        rows(&format!(
            "RUN\tunit\t{unit}\nRUN\tmarker\tkept\t{boot}\nRUN\tlock\t{lock}\n\
             RUN\tplace\twatermark-log\t{log}\nRUN\tplace\tlocal-record\tthis-cycle\n\
             RUN\tplace\tstate-directory\t{state}"
        ))
    };
    let active = Unmet {
        unit: Some("activating"),
        ..unmet
    };
    assert_eq!(
        tail(active),
        last("activating", "free", "this-cycle", "this-cycle")
    );
    let unshown = Unmet {
        unit: None,
        ..unmet
    };
    assert_eq!(
        tail(unshown),
        last("unread", "free", "this-cycle", "this-cycle")
    );
    let held = Unmet {
        held: Some(true),
        ..unmet
    };
    assert_eq!(tail(held), last("stopped", "held", "this-cycle", "other"));
    let unwalked = Unmet {
        held: None,
        ..unmet
    };
    assert_eq!(
        tail(unwalked),
        last("stopped", "unread", "this-cycle", "unread")
    );
    let other = Unmet {
        state: Ahead {
            log: Some(&flipped),
            entries: Some(&entries),
        },
        ..unmet
    };
    assert_eq!(tail(other), last("stopped", "free", "other", "other"));
    let unlogged = Unmet {
        state: Ahead {
            log: None,
            entries: Some(&entries),
        },
        ..unmet
    };
    assert_eq!(tail(unlogged), last("stopped", "free", "unread", "unread"));
    // The state directory is this cycle's only where the log and the local record both read so. A
    // start that wrote no record, and one that left the record's staging entry alone, which is no
    // record, read `new` in both rows; so does the directory under the reset's own log.
    let places = |log: &[u8], names: &[&str]| {
        let entries = names.iter().map(|name| (*name).to_owned());
        let entries = entries.collect::<Vec<_>>();
        let (log, entries) = (Some(log), Some(entries.as_slice()));
        let state = Ahead { log, entries };
        let rows = Unmet { state, ..unmet }.rows().split_off(6);
        let word = |row: &String| row.rsplit('\t').next().map(str::to_owned);
        rows.iter().filter_map(word).collect::<Vec<_>>()
    };
    let reset = logged_behind(&[], false);
    assert_eq!(places(&opened, &[]), ["this-cycle", "new", "new"]);
    let staged = places(&opened, &["authority.tmp"]);
    assert_eq!(staged, ["this-cycle", "new", "new"]);
    assert_eq!(places(&reset, &["authority"]), ["new", "this-cycle", "new"]);
    assert_eq!(places(&reset, &[]), ["new", "new", "new"]);
    // A record that did not read: the starts' one row reads `unread`, and the state directory is
    // not shown to be this cycle's, with every other read as it stood.
    let unrecorded = Unmet {
        runs: None,
        ..unmet
    };
    let mut unread = rows("RUN\tstart\tunread");
    unread.extend(last("stopped", "free", "this-cycle", "unread"));
    assert_eq!(unrecorded.rows(), unread);
}

/// The script ahead of the bind, which `KESTRIKE_OWNER_AHEAD_OF_BIND` names. With the word unset, and
/// with a value of no characters, the words of `start` are the ones a case sent ahead of that word, byte
/// for byte: `start --config FILE --` and the bind command, written out here. With a script named, its
/// path stands between the two and the bind command behind it whole, so the script receives the bind
/// command as its arguments and the bind command's own first word stays the binder. A value that is no
/// full path, or holds a space, a tab or a character that is no text, is refused by the word's name
/// ([`ahead_named`]). The script is held to a regular file that reads, and its line holds the SHA-256
/// of its bytes, here the digest of `abc` as the standard states it; a directory, a path that names
/// nothing and a link to the script are refused ([`ahead_shown`]). A `start` whose first line reports
/// another status than 0 gives that status, and nothing behind it is read ([`ahead_ended`]).
///
/// Words that put the script behind the bind command, or in its first word's place, hand the binder the
/// script as a word or lose the binder; a word read with no refusal runs a file of the working
/// directory; and a script taken unread runs whatever a link names.
#[test]
fn the_script_ahead_of_the_bind_stands_between_the_start_s_words_and_the_bind_command() {
    let config = "/etc/kestrike/owner/lab.conf";
    let bind = [
        "/usr/local/bin/kestrike-bind",
        "--state-dir",
        "/var/lib/kestrike/lab",
        "--volume",
        "vol-0a",
    ];
    let today = [
        "start",
        "--config",
        "/etc/kestrike/owner/lab.conf",
        "--",
        "/usr/local/bin/kestrike-bind",
        "--state-dir",
        "/var/lib/kestrike/lab",
        "--volume",
        "vol-0a",
    ];
    assert_eq!(start_words(config, None, &bind), today);
    let script = "/opt/cell/ahead-of-bind.sh";
    let ahead = [
        "start",
        "--config",
        "/etc/kestrike/owner/lab.conf",
        "--",
        "/opt/cell/ahead-of-bind.sh",
        "/usr/local/bin/kestrike-bind",
        "--state-dir",
        "/var/lib/kestrike/lab",
        "--volume",
        "vol-0a",
    ];
    assert_eq!(start_words(config, Some(script), &bind), ahead);

    let named = |value: Option<&str>| {
        let word = "KESTRIKE_OWNER_AHEAD_OF_BIND";
        ahead_named(&|name| value.filter(|_| name == word).map(str::to_owned))
    };
    assert_eq!(named(None), Ok(None));
    assert_eq!(named(Some("")), Ok(None));
    assert_eq!(named(Some(script)), Ok(Some(script.to_owned())));
    for value in [
        "ahead-of-bind.sh",
        "./ahead-of-bind.sh",
        "/opt/cell/ahead of bind.sh",
        "/opt/cell/ahead\tof-bind.sh",
        " /opt/cell/ahead-of-bind.sh",
        "/opt/cell/\u{fffd}.sh",
    ] {
        let refused = format!("KESTRIKE_OWNER_AHEAD_OF_BIND={value} is no full path with no space");
        assert_eq!(named(Some(value)), Err(refused));
    }

    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "exercise-ahead", 0o700);
    let (file, link) = (dir.join("ahead.sh"), dir.join("link.sh"));
    std::fs::write(&file, "abc").unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let path = |path: &std::path::Path| path.to_str().unwrap().to_owned();
    let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(
        ahead_shown(&path(&file)),
        Ok(format!(
            "observe: ahead of the bind: {} sha256={abc}",
            file.display()
        ))
    );
    for other in [dir.clone(), dir.join("absent.sh"), link] {
        let refused = format!(
            "KESTRIKE_OWNER_AHEAD_OF_BIND={} is no regular file that this case can read",
            other.display()
        );
        assert_eq!(ahead_shown(&path(&other)), Err(refused));
    }
    std::fs::remove_dir_all(&dir).unwrap();

    let served = "bind status=0 line=bound\nstart volume=vol-0a incarnation=2 serving_us=1150\n";
    assert_eq!(ahead_ended(served), None);
    assert_eq!(ahead_ended("bind status=3 line=\n"), Some("3"));
    assert_eq!(
        ahead_ended("bind status=signal:9 line=bound\n"),
        Some("signal:9")
    );
    assert_eq!(ahead_ended("bind status=1 line=status=0\n"), Some("1"));
    assert_eq!(ahead_ended(""), None);
    assert_eq!(
        ahead_ended("start volume=vol-0a\nbind status=3 line=\n"),
        None
    );
}

/// A kill form's read of its whole volume ahead of its `start` ([`cleared`]), over a file in the
/// device's place and with the read's own clock, so that the case waits for nothing. A file of zeros
/// whose length is the stated size passes, with the bytes read and the seconds the clock gave. One byte
/// that is not zero in the last piece is refused with its place: a read that stopped at its first piece
/// passes it. A file that ends short of the stated size, and one that goes on beyond it, are refused
/// with the byte at which the read ended: a loop that counted pieces and not bytes passes the first,
/// whose three pieces would hold the stated size. A clock that passes the bound of 1,500 s ends the
/// read where it stands. A read that failed is refused with its error.
///
/// The device is the one that the bind command names, as the bind tool reads its own words
/// ([`bind_device`]): the volume, with the kind and the serial where they stand; words with no volume,
/// with an option twice, with an option's value missing or with a kind that is none name no device.
/// The volume's row ([`volume_row`]) holds the volume's ID, the bytes and the seconds behind
/// `this-cycle cleared-whole`, and `unread` with no word behind it otherwise.
///
/// What only a host shows: the resolution of the volume's controller under the real sysfs, the bind
/// tool's claim of its namespace, and the direct read of the device.
#[test]
fn a_kill_form_reads_its_whole_volume_as_zeros_ahead_of_its_start() {
    use crate::bind::{DeviceKind, DeviceRequest};
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "exercise-cleared", 0o700);
    // One read of the file that holds `bytes`, in pieces of 4,096 bytes, held to `size`, under a clock
    // that gives `seconds` at each look.
    let read = |bytes: &[u8], size: u64, seconds: &[u64]| {
        let file = dir.join("device");
        std::fs::write(&file, bytes).unwrap();
        let mut device = std::fs::File::open(&file).unwrap();
        let mut looks = seconds.iter().copied();
        let mut last = 0;
        let mut clock = || {
            last = looks.next().unwrap_or(last);
            last
        };
        cleared(&mut device, &mut [0_u8; 4096], (size, size), &mut clock)
    };
    let zeros = vec![0_u8; 10_000];
    assert_eq!(read(&zeros, 10_000, &[0, 1, 2, 3, 7]), Ok((10_000, 7)));
    let mut dirty = zeros.clone();
    dirty[9_999] = 1;
    assert_eq!(
        read(&dirty, 10_000, &[0]),
        Err("the byte at 9999 is not zero".to_owned())
    );
    assert_eq!(
        read(&zeros, 12_288, &[0]),
        Err("the read ended at byte 10000 of 12288".to_owned())
    );
    assert_eq!(
        read(&zeros, 8_192, &[0]),
        Err("the read ended at byte 10000 of 8192".to_owned())
    );
    assert_eq!(
        read(&zeros, 10_000, &[0, 1_500, 1_501]),
        Err("the read passed its bound of 1500 s at byte 8192 of 10000".to_owned())
    );
    // The bound is held once more behind the last piece: a read that came to its end and took
    // longer than the bound is no read inside it.
    assert_eq!(
        read(&zeros, 10_000, &[0, 1, 2, 1_500, 1_501]),
        Err("the read passed its bound of 1500 s at byte 10000 of 10000".to_owned())
    );
    // A device of no byte is no volume that was read: an empty file passes every other holding.
    assert_eq!(
        read(&[], 0, &[0]),
        Err("the device holds no byte: a capacity of 0 is no volume".to_owned())
    );
    std::fs::remove_dir_all(&dir).unwrap();
    struct Failing;
    impl std::io::Read for Failing {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("the device is gone"))
        }
    }
    assert_eq!(
        cleared(&mut Failing, &mut [0_u8; 4096], (10_000, 10_000), &mut || 0),
        Err("the read failed at byte 0: the device is gone".to_owned())
    );
    // A device whose end is not the capacity that its resolution gave is not read at all.
    assert_eq!(
        cleared(&mut Failing, &mut [0_u8; 4096], (8_192, 10_000), &mut || 0),
        Err("the device ends at byte 8192 and its capacity reads 10000".to_owned())
    );

    let bind = [
        "/usr/local/bin/kestrike-bind",
        "--state-dir",
        "/var/lib/kestrike/lab",
        "--volume",
        "vol-0a",
        "--eni",
        "eni-0b",
    ];
    assert_eq!(
        bind_device(&bind),
        Some(DeviceRequest::stated(None, "vol-0a", None))
    );
    let stated = [&bind[..], &["--kind", "nvme", "--serial", "S4EWNX0R"][..]].concat();
    assert_eq!(
        bind_device(&stated),
        Some(DeviceRequest::stated(
            Some(DeviceKind::Nvme),
            "vol-0a",
            Some("S4EWNX0R")
        ))
    );
    let none: [&[&str]; 5] = [
        &bind[..3],
        &["kestrike-bind", "--volume"],
        &["kestrike-bind", "--volume", "vol-0a", "--volume", "vol-0b"],
        &["kestrike-bind", "--volume", "vol-0a", "--kind", "tape"],
        &["kestrike-bind", "--volume", "vol-0a", "--serial"],
    ];
    for words in none {
        assert_eq!(bind_device(words), None, "{words:?}");
    }

    let read = Cleared {
        volume: "vol-0a".to_owned(),
        bytes: 137_438_953_472,
        seconds: 612,
        serial: "S4EWNX0R".to_owned(),
        capacity: 137_438_953_472,
    };
    assert_eq!(
        volume_row(Some(&read)),
        "LOOK\tplace\tvolume\tthis-cycle\tcleared-whole\tvol-0a\t137438953472\t612"
    );
    assert_eq!(volume_row(None), "LOOK\tplace\tvolume\tunread");
}

/// The minute of a kill's signal, which `KESTRIKE_KILL_MINUTE` names in its one form,
/// `2026-12-31T18:40Z`. The form reads as the minute's first second of UTC, held here to seconds that
/// the calendar gives by hand: the first of 1970, the first of March 2000 behind a leap day of a
/// century, the leap day of 2024, and 18:40 on the last day of 2026, which stands 20,818 days and
/// 67,200 s behind the first of 1970. Every other form is no minute: one with seconds, with no `Z`,
/// with a space or a small letter in a separator's place, with two digits of a year, a thirteenth
/// month, a thirtieth of February, an hour 24 and a minute 60. A second of UTC prints as its date and
/// its time of day ([`stamped`]).
///
/// With the word unset or empty a kill form sends no signal and says `kill skipped: no minute is
/// given`; a minute whose last second has passed is skipped by name; a value in another form is
/// refused by the word's name ([`minute_named`]).
///
/// The request for the signal is made behind a last look inside the minute or not at all
/// ([`signal_in`]), under a clock of the case's own,
/// so that the case waits for nothing. The wait pauses to the minute's first second and looks at the
/// clock again: a reading that still stands ahead of the minute is paused on, inside the wait's
/// bound of 2,100 s in all, and a reading of 0, or one behind the reading ahead of it, as a clock
/// that stepped back gives, ends the kill with a line of its own. The checks run inside the minute, the
/// signal behind them, and the row holds the second read behind the signal. A minute that has passed
/// when the wait would start sends nothing and runs no check. Checks that end in the minute's last
/// 10 s or behind it send nothing, and the reservation they made is ended; so do checks behind which
/// the clock reads ahead of the minute. A signal whose command returns outside the minute gives its
/// row and the words of a cycle that is not met.
///
/// A wait that paused once and trusted it runs its checks ahead of the minute behind a clock that
/// stepped back; a signal with no look at the clock behind the checks is sent behind the minute; one
/// that held the minute's upper end alone is sent ahead of it; one that read no clock behind its
/// command counts a signal that returned outside the minute; and a
/// word read with no refusal takes a date that the calendar does not hold for another day's.
#[test]
fn a_kill_s_request_is_made_behind_a_look_inside_its_minute_or_not_at_all() {
    use std::cell::{Cell, RefCell};
    assert_eq!(minute_of("1970-01-01T00:00Z"), Some(0));
    assert_eq!(minute_of("2000-03-01T00:00Z"), Some(951_868_800));
    assert_eq!(minute_of("2024-02-29T00:00Z"), Some(1_709_164_800));
    let minute = 20_818 * 86_400 + 67_200;
    assert_eq!(minute_of("2026-12-31T18:40Z"), Some(minute));
    for other in [
        "2026-12-31T18:40:00Z",
        "2026-12-31T18:40",
        "2026-12-31 18:40Z",
        "2026-12-31t18:40z",
        "26-12-31T18:40Z",
        " 2026-12-31T18:40Z",
        "2026-13-01T00:00Z",
        "2026-02-30T00:00Z",
        "2026-00-10T00:00Z",
        "2026-12-31T24:00Z",
        "2026-12-31T18:60Z",
        "",
    ] {
        assert_eq!(minute_of(other), None, "{other}");
    }
    assert_eq!(stamped(0), "1970-01-01T00:00:00Z");
    assert_eq!(stamped(951_868_799), "2000-02-29T23:59:59Z");
    assert_eq!(stamped(minute + 7), "2026-12-31T18:40:07Z");

    let named = |value: Option<&str>, now: Option<u64>| {
        minute_named(
            &|name| {
                value
                    .filter(|_| name == "KESTRIKE_KILL_MINUTE")
                    .map(str::to_owned)
            },
            now,
        )
    };
    let none = Err("kill skipped: no minute is given".to_owned());
    assert_eq!(named(None, None), none);
    assert_eq!(named(Some(""), None), none);
    // The minute begins at the most 2,100 s behind the case's start: a later one is refused by the
    // word's name ahead of every act, since the case's deadline holds no later minute.
    assert_eq!(
        named(Some("2026-12-31T18:40Z"), Some(minute - 2_100)),
        Ok(minute)
    );
    let late =
        "KESTRIKE_KILL_MINUTE=2026-12-31T18:40Z begins more than 2100 s behind the case's start";
    assert_eq!(
        named(Some("2026-12-31T18:40Z"), Some(minute - 2_101)),
        Err(late.to_owned())
    );
    assert_eq!(
        named(Some("2026-12-31T18:40Z"), Some(minute - 3_000)),
        Err(late.to_owned())
    );
    assert_eq!(
        named(Some("2026-12-31T18:40Z"), Some(minute + 59)),
        Ok(minute)
    );
    // A sample of the clock that did not read is no reading: the case says so, and names no minute
    // as too late. No second stands for such a sample: the first second of 1970 is a reading, inside
    // the first minute of 1970, and a sample that did not read is none there either.
    let dark = "kill skipped: the clock does not read";
    assert_eq!(named(Some("2026-12-31T18:40Z"), None), Err(dark.to_owned()));
    assert_eq!(named(Some("1970-01-01T00:00Z"), Some(0)), Ok(0));
    assert_eq!(named(Some("1970-01-01T00:00Z"), None), Err(dark.to_owned()));
    let passed = "kill skipped: the minute has passed";
    assert_eq!(
        named(Some("2026-12-31T18:40Z"), Some(minute + 60)),
        Err(passed.to_owned())
    );
    let refused = "KESTRIKE_KILL_MINUTE=18:40 is no minute of UTC in the form 2026-12-31T18:40Z";
    assert_eq!(named(Some("18:40"), None), Err(refused.to_owned()));

    // One kill under a clock that gives `readings` in their order, the last of them at every later
    // look: what the kill gave, and its acts in their order, a pause with its seconds. A reading of
    // 0 in a row stands for a sample of the clock that did not read. The checks
    // give `checked`, the acts ahead of the signal's command `readied`, and that command `sent`.
    type Parts = (Result<(), String>, Result<bool, Unready>, Sent);
    let kill_with = |readings: &[u64], (checked, readied, sent): Parts| {
        let (looks, acts) = (Cell::new(0), RefCell::new(Vec::new()));
        let read = || readings[(looks.get() - 1_usize).min(readings.len() - 1)];
        let mut now = || {
            looks.set(looks.get() + 1);
            assert!(looks.get() <= 16, "the kill reads its clock without end");
            Some(read()).filter(|at| *at != 0)
        };
        let mut pause = |seconds: u64| acts.borrow_mut().push(format!("pause {seconds}"));
        let mut checks = || {
            assert!(read() >= minute, "the checks run inside the minute");
            acts.borrow_mut().push("checks".to_owned());
            checked.clone()
        };
        let mut unmark = || acts.borrow_mut().push("unmark".to_owned());
        let mut ahead = || {
            acts.borrow_mut().push("ahead".to_owned());
            readied.clone()
        };
        let mut signal = || {
            acts.borrow_mut().push("signal".to_owned());
            sent.clone()
        };
        let sent = signal_in(
            minute,
            &mut now,
            &mut pause,
            &mut checks,
            &mut unmark,
            &mut ahead,
            &mut signal,
        );
        (sent, acts.into_inner().join(", "))
    };
    let kill = |readings: &[u64]| kill_with(readings, (Ok(()), Ok(false), Sent::Signalled));
    let row = |stamp: &str| Ok(format!("RUN\tsignal\t9\t{stamp}"));
    let skip = |line: &str| Err(Unsent::Skipped(line.to_owned()));
    // A sample of the clock that did not read is no reading at any of the four looks, also where
    // the minute is the first of 1970, inside which the second 0 stands. The clock reads that second
    // at the first `read` looks and does not read behind them: at each of the three looks ahead of
    // the signal's command nothing is sent, and behind that command a return whose second did not
    // read is not shown inside the minute. A sender that took a sample that did not read for the
    // second 0 sends in the second and the third row, and counts the cycle in the fourth.
    let first = |read: usize| {
        let (looks, acts) = (Cell::new(0_usize), RefCell::new(Vec::new()));
        let mut now = || {
            looks.set(looks.get() + 1);
            (looks.get() <= read).then_some(0)
        };
        let act = |name: &str| acts.borrow_mut().push(name.to_owned());
        let sent = signal_in(
            0,
            &mut now,
            &mut |_| act("pause"),
            &mut || {
                act("checks");
                Ok(())
            },
            &mut || act("unmark"),
            &mut || {
                act("ahead");
                Ok(false)
            },
            &mut || {
                act("signal");
                Sent::Signalled
            },
        );
        (sent, acts.into_inner().join(", "))
    };
    let dark = |look: &str| skip(&format!("kill skipped: the clock does not read{look}"));
    assert_eq!(first(0), (dark(""), String::new()));
    assert_eq!(
        first(1),
        (dark(" behind the checks"), "checks, unmark".to_owned())
    );
    assert_eq!(
        first(2),
        (
            dark(" directly ahead of the signal's command"),
            "checks, ahead, unmark".to_owned()
        )
    );
    let unshown = Unsent::Outside(
        "RUN\tsignal\t9\tunread".to_owned(),
        "the clock does not read behind the signal's command, so its return is not shown inside \
         its minute"
            .to_owned(),
    );
    assert_eq!(first(3), (Err(unshown), "checks, ahead, signal".to_owned()));
    assert_eq!(
        first(4),
        (
            row("1970-01-01T00:00:00Z"),
            "checks, ahead, signal".to_owned()
        )
    );
    // The request inside the minute, with the signal's row: the clock is read in the wait, behind
    // the checks,
    // directly ahead of the signal's command and behind it.
    assert_eq!(
        kill(&[minute - 100, minute, minute + 2, minute + 3, minute + 4]),
        (
            row("2026-12-31T18:40:04Z"),
            "pause 100, checks, ahead, signal".to_owned()
        )
    );
    // The wait pauses 2,100 s in all at the most, what the word admits ahead of a minute: a first
    // reading further ahead, and a clock that stands still behind a pause, are turned down, and so
    // are a reading of 0 and a reading behind the one ahead of it. In both rows of the bound the
    // clock reaches the minute behind the reading that is turned down, so a wait with no bound
    // pauses on, runs its checks and sends: it fails the row by its acts. A wait that paused at
    // each reading ahead of the minute sleeps as long as a clock that does not read, or that
    // stepped back, tells it.
    assert_eq!(
        kill(&[minute - 2_100, minute, minute, minute, minute]),
        (
            row("2026-12-31T18:40:00Z"),
            "pause 2100, checks, ahead, signal".to_owned()
        )
    );
    let bound = "kill skipped: the wait for the minute would pass its bound of 2100 s";
    assert_eq!(
        kill(&[minute - 2_101, minute]),
        (skip(bound), String::new())
    );
    assert_eq!(
        kill(&[minute - 1_500, minute - 1_500, minute]),
        (skip(bound), "pause 1500".to_owned())
    );
    assert_eq!(
        kill(&[0]),
        (skip("kill skipped: the clock does not read"), String::new())
    );
    assert_eq!(
        kill(&[minute - 10, 0]),
        (
            skip("kill skipped: the clock does not read"),
            "pause 10".to_owned()
        )
    );
    let back = "kill skipped: the clock stepped back in the wait for the minute, from \
                2026-12-31T18:39:50Z to 2026-12-31T18:39:40Z";
    assert_eq!(
        kill(&[minute - 10, minute - 20, minute + 1]),
        (skip(back), "pause 10".to_owned())
    );
    // A minute that has passed when the wait would start, and one that passes inside the wait.
    let passed = || Err(Unsent::Skipped(passed.to_owned()));
    assert_eq!(kill(&[minute + 60]), (passed(), String::new()));
    assert_eq!(
        kill(&[minute - 5, minute + 60]),
        (passed(), "pause 5".to_owned())
    );
    // A check that turns the kill down: its line, and nothing behind it. No act ahead of the signal
    // and no signal's command runs, and the marker is left to the checks, which write it last. A
    // sender that went on behind a check that only printed its line sends the signal.
    let refusal = "kill skipped: exclusive use of this host is not shown: process 60 executes the \
                   owner program outside the unit";
    assert_eq!(
        kill_with(
            &[minute + 1],
            (Err(refusal.to_owned()), Ok(false), Sent::Signalled)
        ),
        (skip(refusal), "checks".to_owned())
    );
    // Checks that end behind the minute's last second, and checks that end in its last 10 s: no
    // signal's acts begin there, since their command could return behind the minute.
    assert_eq!(
        kill(&[minute + 10, minute + 60]),
        (passed(), "checks, unmark".to_owned())
    );
    for late in [50, 59] {
        assert_eq!(
            kill(&[minute + 1, minute + late, minute + late]),
            (passed(), "checks, unmark".to_owned()),
            "{late}"
        );
    }
    // The last second in which the signal's acts begin, and its row.
    assert_eq!(
        kill(&[minute + 1, minute + 49, minute + 49]),
        (
            row("2026-12-31T18:40:49Z"),
            "checks, ahead, signal".to_owned()
        )
    );
    // A clock that stepped back during the checks stands ahead of the minute, and a sample behind
    // them that did not read is no reading: no signal is sent, and the marker goes.
    let ahead = |stamp: &str| {
        let line =
            format!("kill skipped: the clock reads {stamp} behind the checks, ahead of the minute");
        (Err(Unsent::Skipped(line)), "checks, unmark".to_owned())
    };
    assert_eq!(
        kill(&[minute + 1, minute - 5]),
        ahead("2026-12-31T18:39:55Z")
    );
    assert_eq!(
        kill(&[minute + 1, 0]),
        (
            skip("kill skipped: the clock does not read behind the checks"),
            "checks, unmark".to_owned()
        )
    );
    // The clock is read once more directly ahead of the signal's command, behind the acts that
    // stand ahead of it, which wait on the service manager with no deadline of their own: where it
    // passed the minute's last 10 s, stepped back ahead of the minute or did not read, no signal is
    // sent. Where those acts laid nothing the marker goes; where they laid a mask it stays, and the
    // line says that the mask is kept. A sender that held the minute behind the checks alone sends
    // in each of these rows.
    let late = |stamp: &str, kept: &str| {
        skip(&format!(
            "kill skipped: the clock reads {stamp} directly ahead of the signal's command, outside \
             the seconds of its minute in which a signal is sent{kept}"
        ))
    };
    let kept = "; the case takes no mask back, a runtime mask that was laid stands for the running \
                boot, and the case's marker stays";
    assert_eq!(
        kill(&[minute + 1, minute + 2, minute + 50]),
        (
            late("2026-12-31T18:40:50Z", ""),
            "checks, ahead, unmark".to_owned()
        )
    );
    assert_eq!(
        kill(&[minute + 1, minute + 2, minute - 1]),
        (
            late("2026-12-31T18:39:59Z", ""),
            "checks, ahead, unmark".to_owned()
        )
    );
    assert_eq!(
        kill(&[minute + 1, minute + 2, 0]),
        (
            skip("kill skipped: the clock does not read directly ahead of the signal's command"),
            "checks, ahead, unmark".to_owned()
        )
    );
    assert_eq!(
        kill_with(
            &[minute + 1, minute + 2, minute + 50],
            (Ok(()), Ok(true), Sent::Signalled)
        ),
        (
            late("2026-12-31T18:40:50Z", kept),
            "checks, ahead".to_owned()
        )
    );
    // A signal whose command returned outside the minute was sent and does not count: its row, and
    // the words of a cycle that is not met. The reservation stays.
    let outside = |stamp: &str| {
        let what = format!("the signal's command returned outside its minute, at {stamp}");
        let sent = format!("RUN\tsignal\t9\t{stamp}");
        (
            Err(Unsent::Outside(sent, what)),
            "checks, ahead, signal".to_owned(),
        )
    };
    assert_eq!(
        kill(&[minute + 1, minute + 49, minute + 49, minute + 60]),
        outside("2026-12-31T18:41:00Z")
    );
    assert_eq!(
        kill(&[minute + 1, minute + 2, minute + 2, minute - 1]),
        outside("2026-12-31T18:39:59Z")
    );
    // An act ahead of the signal's command that ended above 0 with nothing laid: no signal was
    // sent, the reservation ends, and the kill is skipped with the act's words.
    let held = "the mask of kestrike-owner@lab.service ended at Some(1): masked";
    assert_eq!(
        kill_with(
            &[minute],
            (Ok(()), Err(Unready::Bare(held.to_owned())), Sent::Signalled)
        ),
        (
            skip(&format!("kill skipped: {held}")),
            "checks, ahead, unmark".to_owned()
        )
    );
    // An act that did not hold behind a mask that ended at 0, in each of its two ends, a unit that
    // does not read `masked` and a child that the look turned down: no signal was sent, and the
    // marker stays, since the unit may stand masked for the boot. A sender that ended the
    // reservation there leaves a changed host that the lane reads as free.
    let unmasked = "the mask of kestrike-owner@lab.service is not shown to hold: its LoadState \
                    reads \"loaded\" at status Some(0); the case takes no mask back, a runtime mask \
                    that was laid stands for the running boot, and the case's marker stays";
    let turned = "the child is not shown to run: start volume=vol-0a incarnation=2 \
                  serving_us=1150; the case takes no mask back, a runtime mask that was laid stands \
                  for the running boot, and the case's marker stays";
    for laid in [unmasked, turned] {
        assert_eq!(
            kill_with(
                &[minute],
                (
                    Ok(()),
                    Err(Unready::Masked(laid.to_owned())),
                    Sent::Signalled
                )
            ),
            (
                skip(&format!("kill skipped: {laid}")),
                "checks, ahead".to_owned()
            ),
            "{laid}"
        );
    }
    // The signal's command ended above 0: a signal may have been sent, and the reservation stays.
    let unknown = "kill ended at Some(1), and a signal may have been sent: refused";
    assert_eq!(
        kill_with(
            &[minute],
            (Ok(()), Ok(false), Sent::Unknown(unknown.to_owned()))
        ),
        (
            Err(Unsent::Unknown(unknown.to_owned())),
            "checks, ahead, signal".to_owned()
        )
    );
}

/// The owner's case of a takeover ends with custody kept to its host's boot only under the mark of the
/// running boot on a host that reads no IOMMU: a row a posture. An end chosen by the mark alone admits it
/// on a host that reads an IOMMU unit and on one whose class did not read, where the release stays
/// required. The end's four lines stand on its three readings ([`Kept::lines`]), with the bind tool's
/// lines written out here as the tool prints them: the release ended at status 1 on the tool's refusal of
/// a mark of the running boot and on no other error, the owner lock's notes aside; the mappings file has
/// one SHA-256 ahead of the release and behind it; the unit reads `failed` or `inactive` and no child
/// runs. A reading that took any release at status 1 for that refusal gives the lines behind a release
/// that the owner lock refused, beside a process that holds the directory. Ahead of a case's first bind
/// ([`booted_behind`]) no mark and a mark of another boot pass, the second with its line, and a mark of
/// the running boot, one that names no boot and one beside a boot id that did not read are refused. The
/// mark's bytes are read by the mark's name in the state directory ([`mark_in`]): none where the name
/// links nothing, and no bytes for an entry that is longer than a mark or is no regular file.
#[test]
fn the_owner_of_a_takeover_keeps_custody_to_the_boot_only_under_its_mark_on_a_host_with_no_iommu() {
    assert_eq!(End::of(Some(false), true), End::Kept);
    for (iommu, marked) in [
        (Some(false), false),
        (Some(true), true),
        (Some(true), false),
        (None, true),
        (None, false),
    ] {
        assert_eq!(End::of(iommu, marked), End::Released, "{iommu:?} {marked}");
    }
    let refusal = "kestrike-bind: Marked: cell-unstopped holds this boot's id: a process may have \
                   taken this state directory's device in this boot, and no stop of it was proven; \
                   reboot the host before the next start";
    let slip = "kestrike-bind: cause: the owner of the state directory \"/var/lib/kestrike/owner\" \
                ended in this boot with no stop of its devices proven, as a killed owner does, and \
                its devices can still write its memory; this command took no device lock, read no \
                record and wrote no driver file, no network state and no record\nkestrike-bind: \
                remedy: reboot the host, then bind with --earlier-boot; inside this boot release no \
                device of this directory, bind none and remove no entry of the mark's name\n";
    let errors = format!("{refusal}\n{slip}");
    const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000001";
    const UNIT: &str = "kestrike-owner@lab.service";
    fn kept<'r>(
        release: (Option<i32>, &'r str, &'r str),
        sums: [Option<[u8; 32]>; 2],
        state: &'r str,
        running: usize,
    ) -> Kept<'r> {
        Kept {
            release,
            sums,
            unit: (UNIT, state),
            running,
            populated: Some(false),
            boot: BOOT,
        }
    }
    let (boot, unit, earlier) = (BOOT, UNIT, "6f2a9a1c-0000-4000-8000-000000000000");
    let sums = [Some([0xab; 32]); 2];
    let refused = (Some(1), "", errors.as_str());
    let lines = kept(refused, sums, "failed", 0).lines().expect("the end");
    let expected = [
        format!("observe: custody: the release ended at status 1 on the one refusal {refusal}"),
        format!(
            "observe: custody: the mappings file stands with the SHA-256 it had ahead of the release, {}",
            "ab".repeat(32)
        ),
        format!(
            "observe: custody: no process of the owner runs: unit={unit} state=failed, its control \
             group holds no process and no child of the supervisor's record runs"
        ),
        format!(
            "observe: release refused under the mark of the running boot {boot}: custody of the \
             owner's devices is kept to this host's boot, and the host gave no device back"
        ),
    ];
    assert_eq!(lines, expected);
    let noted = format!("kestrike-bind: owner lock: kept a staging file\n{errors}");
    assert!(
        kept((Some(1), "", &noted), sums, "inactive", 0)
            .lines()
            .is_ok()
    );
    let lock = "kestrike-bind: Lock(Kind(WouldBlock)): operation would block\n";
    let beside = format!("{lock}{errors}");
    let aside = errors.replace("cell-unstopped holds", "cell-unstopped.41.aside holds");
    for release in [
        (Some(0), "released\n", ""),
        (Some(1), "", lock),
        (Some(1), "", beside.as_str()),
        (Some(1), "", aside.as_str()),
        (Some(1), "", slip),
        (Some(1), "released\n", errors.as_str()),
        (Some(75), "", errors.as_str()),
        (None, "", errors.as_str()),
    ] {
        let failed = kept(release, sums, "failed", 0).lines();
        let failed = failed.expect_err("another release than the mark's refusal");
        let opening =
            "the release under the mark of the running boot is not refused by that mark alone: ";
        assert!(failed.starts_with(opening), "{failed}");
    }
    let moved = Err("the refused release did not leave the mappings file as it stood".to_owned());
    for sums in [
        [Some([0xab; 32]), Some([0xac; 32])],
        [Some([0xab; 32]), None],
        [None, Some([0xab; 32])],
        [None, None],
    ] {
        assert_eq!(kept(refused, sums, "failed", 0).lines(), moved);
    }
    for (state, running) in [("active", 0), ("activating", 0), ("failed", 1), ("", 0)] {
        let failed = kept(refused, sums, state, running).lines();
        let failed = failed.expect_err("a process of the owner");
        let opening = "a process of the owner runs behind the refused release: ";
        assert!(failed.starts_with(opening), "{failed}");
    }
    // The unit's control group holds no process: a unit that reads `failed` with no child that the
    // probe shows running, and whose control group holds a process or did not read, gives no witness.
    for (populated, read) in [(Some(true), "populated"), (None, "unread")] {
        let held = Kept {
            populated,
            ..kept(refused, sums, "failed", 0)
        };
        let failed = format!(
            "a process of the owner runs behind the refused release: {unit} reads failed, its \
             control group reads {read} and 0 of the supervisor's children run"
        );
        assert_eq!(held.lines(), Err(failed));
    }
    // Whether the control group holds a process ([`group_populated`]): none for a unit with no
    // group, for a group that is gone and for one whose `cgroup.events` reads `populated 0`; one
    // where it reads `populated 1`. An answer that did not end at 0, a file that did not read for
    // another cause or that holds neither line, and a group that is absent under a tree that does
    // not read as a unified hierarchy (`unified`), are no reading.
    let group = "/system.slice/system-kestrike\\x2downer.slice/kestrike-owner@lab.service";
    let listed = format!("{group}\n");
    // The group's `cgroup.procs` lists its direct members alone. A read that took an empty list
    // there for an empty unit gives the readiness line and the kept end beside a process of a
    // group beneath, which the group's own `cgroup.events` shows.
    let beneath = |path: &str| {
        let file = path.strip_prefix("/sys/fs/cgroup");
        let file = file.and_then(|file| file.strip_prefix(group));
        match file {
            Some("/cgroup.procs") => Ok(String::new()),
            Some("/cgroup.events") => Ok("populated 1\nfrozen 0\n".to_owned()),
            _ => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
        }
    };
    let populated = group_populated((Some(0), &listed), &beneath);
    let ready = held_stopped(unit, "failed", Ok(()), populated);
    let end = Kept {
        populated,
        ..kept(refused, sums, "failed", 0)
    };
    let end = end.lines();
    assert!(
        ready.is_err() && end.is_err(),
        "a process stands in a group beneath the unit's: {ready:?} {end:?}"
    );
    let events = format!("/sys/fs/cgroup{group}/cgroup.events");
    let tree = |answer: (Option<i32>, &str), file: Result<&str, std::io::ErrorKind>, unified| {
        group_populated(answer, &|path| {
            let root = path == "/sys/fs/cgroup/cgroup.controllers";
            let file = match (root, unified) {
                (true, true) => Ok(""),
                (true, false) => Err(std::io::ErrorKind::NotFound),
                (false, _) => file,
            };
            assert!(root || path == events, "{path}");
            file.map(str::to_owned).map_err(std::io::Error::from)
        })
    };
    let read = |answer, file| tree(answer, file, true);
    let gone = Err(std::io::ErrorKind::NotFound);
    assert_eq!(
        read((Some(0), &listed), Ok("populated 0\nfrozen 0\n")),
        Some(false)
    );
    assert_eq!(read((Some(0), &listed), gone), Some(false));
    assert_eq!(tree((Some(0), &listed), gone, false), None);
    assert_eq!(
        read((Some(0), &listed), Ok("populated 1\nfrozen 0\n")),
        Some(true)
    );
    for unread in [
        "",
        "frozen 0\n",
        "populated 2\n",
        "populated\n",
        " populated 0\n",
    ] {
        assert_eq!(read((Some(0), &listed), Ok(unread)), None, "{unread:?}");
    }
    let denied = Err(std::io::ErrorKind::PermissionDenied);
    assert_eq!(read((Some(0), &listed), denied), None);
    assert_eq!(read((Some(1), &listed), Ok("populated 0\n")), None);
    assert_eq!(
        group_populated((Some(0), "\n"), &|_| unreachable!()),
        Some(false)
    );

    assert_eq!(booted_behind(None, Some(boot)), Ok(None));
    assert_eq!(booted_behind(None, None), Ok(None));
    let differs =
        format!("observe: boot {boot} differs from the boot of the mark that stands, {earlier}");
    assert_eq!(
        booted_behind(Some(earlier.as_bytes()), Some(boot)),
        Ok(Some(differs))
    );
    let running = booted_behind(Some(boot.as_bytes()), Some(boot));
    let running = running.expect_err("a mark of the running boot");
    let opening = format!("the mark of the running boot {boot} stands in KESTRIKE_OWNER_STATE: ");
    assert!(running.starts_with(&opening), "{running}");
    let fed = format!("{earlier}\n");
    for (mark, boot) in [
        (&b""[..], Some(boot)),
        (fed.as_bytes(), Some(boot)),
        (earlier.as_bytes(), Some("unread")),
        (earlier.as_bytes(), None),
    ] {
        let unread = booted_behind(Some(mark), boot).expect_err("a mark that names no boot");
        let opening =
            "a mark stands in KESTRIKE_OWNER_STATE that does not read as the mark of another boot";
        assert!(unread.starts_with(opening), "{unread}");
    }

    let base = crate::bind::fixture::temp_base();
    let state = crate::scratch::own_dir(&base, "exercise-mark", 0o700);
    assert_eq!(mark_in(&state), None);
    let mark = state.join("cell-unstopped");
    std::fs::write(&mark, boot).unwrap();
    assert_eq!(mark_in(&state), Some(boot.as_bytes().to_vec()));
    std::fs::write(&mark, format!("{boot}\n")).unwrap();
    assert_eq!(mark_in(&state).map(|held| held.len()), Some(37));
    std::fs::write(&mark, format!("{boot}\n\n")).unwrap();
    assert_eq!(
        mark_in(&state),
        Some(Vec::new()),
        "a byte past a mark's length"
    );
    std::fs::remove_file(&mark).unwrap();
    std::fs::create_dir(&mark).unwrap();
    assert_eq!(
        mark_in(&state),
        Some(Vec::new()),
        "a directory at the mark's name"
    );
    // A removal that was cut short leaves the mark under an aside name, on which the owner's
    // admission still refuses: beside no mark it reads as a mark that did not read, and never as
    // a mark that is gone. Another entry of the directory changes nothing.
    std::fs::remove_dir(&mark).unwrap();
    std::fs::write(state.join("cell-unstopped-notes"), boot).unwrap();
    assert_eq!(mark_in(&state), None);
    assert_eq!(
        mark_read(mark_in(&state).as_deref(), Some(boot)),
        Some(false)
    );
    std::fs::write(state.join("cell-unstopped.4242.aside"), boot).unwrap();
    assert_eq!(
        mark_in(&state),
        Some(Vec::new()),
        "an aside entry beside no mark"
    );
    // The follower reads no proof from it: the mark did not read.
    assert_eq!(mark_read(mark_in(&state).as_deref(), Some(boot)), None);
    assert_eq!(mark_read(Some(boot.as_bytes()), Some(boot)), Some(true));
    assert_eq!(mark_read(Some(boot.as_bytes()), None), None);
    std::fs::remove_dir_all(&state).unwrap();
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
