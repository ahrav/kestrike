//! The three client cases of an exercise of the supervised lab owner on a host pair: `fill` writes a set
//! of keys through the owner, `check` reads them back and prints one `RESULT` line, and `load` reads keys
//! from one owner until it is asked to stop. Each is ignored by
//! default and runs on the client host as the module's other client cases do, as root with the client's
//! ENI bound by `kestrike-bind`; each drives the client through the module's helpers, which are generic
//! over the transport, and the plain cases below run the same code over the module's simulated owner.
//! The module also holds the exercise's cases of the owner hosts, which its last section states, its
//! section on the takeover states the cycle's step `successor` by its words, and its section on the
//! exercise `unreachable` states that exercise's cycle and what a run's record is held to.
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
//!     [KESTRIKE_EXERCISE_PLACE=ahead|inside|behind [KESTRIKE_CELL_ARM=event|control] \
//!      [KESTRIKE_FORMER_PEER=OWNER-ADDRESS]] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::check --nocapture
//! env KESTRIKE_MAPPINGS=FILE KESTRIKE_PEER=OWNER-ADDRESS KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_BYTES=N KESTRIKE_EXERCISE_GENERATION=N \
//!     KESTRIKE_EXERCISE_FIRST_KEY=N [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::load --nocapture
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
//! - `KESTRIKE_EXERCISE_PLACE`, where set, makes the check one of the exercise `unreachable`: `ahead` of
//!   the cut, behind `fill`; `inside` the cut, behind the successor; or `behind` the restore.
//!   `KESTRIKE_CELL_ARM` is read with it, as the cell's own cases read it: `event`, or unset, holds the
//!   event's rules, and `control` is the sibling's check, which holds none of them and asks nothing of a
//!   former owner. An event's check carries `KESTRIKE_REGISTRANT`, the registrant file of the owner that
//!   serves. Inside the cut and behind the restore it is a takeover's check as well, with the former
//!   owner's files, and it names the former owner by `KESTRIKE_FORMER_PEER`, one of the two addresses of
//!   `KESTRIKE_PEER`: the case reads through the other owner alone and, behind its reads, takes its port
//!   into a burst toward the former owner and sends it a GET of each key, each with a wait of one second.
//!   A check ahead of the cut and a sibling's check name no former owner and carry none of its files. A
//!   word that does not read so is refused by its name, ahead of the bring-up.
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
//! Under its port a client case's own code writes nothing to its standard streams, but for the one line
//! that a load's paragraph states, since a write
//! that no reader takes would wait with the port up: `fill` keeps the count of its passes that published
//! whole, the close report and the closing line, `check` the close report and the `RESULT` line, `load`
//! the close report and the `LOAD` line, and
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
//! `load` reads the keys from `KESTRIKE_EXERCISE_FIRST_KEY` through the one owner that `KESTRIKE_PEER`
//! names, a GET a key and again from its first key behind its last, each GET with a wait of one second,
//! until a `SIGTERM` asks it to stop: it reads the request ahead of each GET, under the handler `fill`
//! stands under, and starts none behind a reading that shows it. Its first key is stated and is not 0: a
//! check reads its keys from key 0, a load reads keys that the cycle's `fill` wrote and its checks do not
//! read, and whoever orders them keeps the two ranges apart. It takes no `KESTRIKE_EXERCISE_PASSES`. It
//! sends GETs and no PUT: a GET makes no store request of its owner, so an owner that is cut off from the
//! store still sends a GET's read to its device, where the journal of such an owner stops admitting PUTs.
//! The load holds a hit to no bytes and compares no generation: it counts what the owner answered, as
//! the client counted the ends of its GETs. Behind its first hit it writes `INSTANT load` on standard
//! output, at once and with its port up, the one write of a client case's own code under its port: a
//! cycle holds its cut and its successor on that line, so the line cannot wait for the port's stop, and
//! where its reader has stopped taking, the load waits there with its port up. A line that standard
//! output refuses is named among the case's lines, and the load goes on. At its end, behind its port's
//! stop, it prints `LOAD {...}` on standard output, one JSON object of five members: `hit`, `miss` and
//! `refused`, the GETs that the owner answered with an object, as a miss and with another status;
//! `unanswered`, the GETs that the client's wait or the end of its session decided and those that it could
//! not send; and `first_not_hit_us`, the reading of the client host's boot clock, in microseconds, right
//! behind the first GET that did not end as a hit, or `null`. That clock is the client host's and no
//! owner's, so a reader holds it against no line of an owner's record without the two hosts' offset. The
//! case passes where a session opened and its port's stop was proven, whatever it counted; a load whose
//! session did not open prints no `LOAD` line and fails behind its port's stop.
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
//! owner) and, where the former owner's record is given, `check:former-owner`: the record holds no start
//! of the former open's volume and incarnation, or the record's
//! reader (`bind::supervise::read`) shows no end, a newest end whose exit label is neither `deposed` nor
//! `rerun`, or a start behind that end that reached `Serving`. So a pass of a takeover's check is of one
//! run's files: a file of another volume or of another run fails the rule of its own file. Behind a takeover `ok` is true where
//! the line reads `opened warm` or `opened cold` at a tenure above the former owner's last and every key
//! read with exact bytes or as a miss. A file that does not read fails its rule: no value that the case
//! did not read makes `ok` true. The files are carried copies, held to their text alone: the case reads
//! no state directory, no device and no record of the store, so the two digests are what the two owners
//! printed and no reading of the device's registrants.
//!
//! Where the former owner's record is given, the case writes one line more behind the `RESULT` line, in
//! the same write: `WITHDRAWAL <label>`, the withdrawal label that reader returns for the former owner, in
//! the report's spelling, or `none`. The label decides nothing of `ok`: a former owner that stood down on
//! a Report or on a later shard record passes by the three clauses of `check:former-owner`. `Conflict`
//! and `PreemptAborted` are the labels of a former owner whose command the device refused or aborted.
//! The `RESULT` object keeps its six members.
//!
//! A check of the exercise `unreachable` holds the rules above and, in the event's arm, these. Ahead of
//! the cut: `check:registrant`, ahead of the first read: the serving owner's registrant file reads as one
//! line of its open file's volume and incarnation whose `own=` and `holder=` are one digest, so that
//! owner's Report named its own pair the reservation's holder. Inside the cut and behind the restore:
//! the takeover's five rules with two changes, and one rule behind the reads. `check:registrant` stands
//! ahead of `check:one-pair`: the serving owner's line reads as it does ahead of the cut, and its
//! `holder=` is not the `own=` of the former owner's line. `check:former-owner` judges no end's label,
//! since the former owner of this exercise lives and the label of its withdrawal is the exercise's
//! reading and no rule: it fails a record with no start of the former open's volume and incarnation and
//! one whose newest end stands ahead of a start that reached `Serving`, and it passes a record with no
//! end. `check:former-hit`: a GET that the former owner answered with an object, whole, in part or past
//! the GET's caps, fails a check that passed every other rule; its miss, its refusal and its silence
//! pass. A former owner whose session does not open inside the patience is silent to every key. The
//! sibling's arm holds the rules of a check of one owner alone.
//!
//! Such a check writes one line more, ahead of the `RESULT` line and in the same write:
//! `UNREACHABLE {...}`, one JSON object of five members. `place` and `arm` are the two words. `former` is
//! the former owner's answers by kind, `hit`, `miss`, `refused` and `silent`, as the client counted the
//! ends of its GETs, or `null` where the check asked no former owner. `registrants` holds `former` and
//! `serving`, each carried registrant line as its text, or `null` for a file that was not given or does
//! not read as one line. `withdrawal` is `{"label": L, "at_us": T}`, the former owner's withdrawal label
//! with the time of its `status` line on that owner's boot clock; the word `none` where its record holds
//! no label ahead of its newest end; and `null` where no record was carried. The record's reader returns
//! a label ahead of an end alone, so a tenure that withdrew and has not ended reads `none`: one that
//! withdrew on its Report and reads no store ends by no exit of its own. The `WITHDRAWAL` line stands
//! behind the `RESULT` line as for a takeover's check and names the same label. The case compares no
//! time: the two instants of the cut are the cell's.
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
//!    `inactive`. The unit stays masked through the cycle's release and for the rest of the running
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
//! lifts no mark of the boot, so a start of that host ahead of its boot is refused.
//!
//! The standby that waits holds no disk handle: ahead of its wait its `run` stops its controller to its
//! proven stop, and the controller stays attached under its device lock with no reservation command and
//! no read or write sent. It holds its port and, with `no_iommu`, the mark of the boot through the wait.
//! A takeover's write commits in that wait, its connect finds no handle, and the run ends as a rerun,
//! with status 3. The supervisor's next start, one backoff behind that end, runs the same-host restart
//! over the record that names the standby's host owner, and that restart's lineage arm preempts the
//! former owner's registration. So the open line that `check` holds is that start's, `opened warm` or
//! `opened cold` at a tenure above the former owner's, and between the takeover's write and that start's
//! preempt the former owner's registration still holds the device's reservation.
//!
//! Behind the witness `nominate` writes the takeover fence of the owner the shard's record names, through
//! the reconciler's own functions: the end of that owner's attach entry, once the witness expired, four
//! seconds behind its write and whether or not the standby's owner took the witness file, and then the
//! fence's mark, behind two listings stated from
//! the standby's configuration, the first 300 s behind the end's return and the second 300 s behind the
//! first. In the standby's wait that mark starts the takeover: a witness with no mark starts a takeover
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
//!   a lab command nominated; the fixture clock ran. It is evidence for none of: a loss the control plane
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
//! - The report line of `nominate`, `nominate volume=V incarnation=N serving_us=T witness=G.H.E`.
//! - For each owner host that stands attached, its registrant file, `registrant` of its state directory:
//!   the line its owner printed at its last accepted open,
//!   `registrant volume=<id> incarnation=<n> local=<d> own=<d> holder=<d>`, with the digests of the pair
//!   in the host's local record, of its own pair as the device's Report listed it, and of the pair that
//!   Report named as the reservation's holder. `check` holds the two `local=` digests to differ
//!   (`check:one-pair`). A reader of the standby's file sees that its Report named the standby's pair as
//!   the holder where `holder=` equals `own=`, which a takeover's check does not compare and a check of
//!   the exercise `unreachable` holds (`check:registrant`).
//! - The two open files and the `RESULT` line of the takeover's `check`, with its `WITHDRAWAL` line where
//!   the former owner's record was carried.
//!
//! # The exercise `unreachable`
//!
//! The exercise cuts the cycle's first owner from the store while that owner lives, and a standby takes the
//! volume over. The former owner keeps its process, its supervisor, its data-path interface and the
//! volume's controller, so the client still reaches it, and what stands between it and the volume is the
//! device's reservation. The exercise is the cell's step list and no file of this tree: `wipe`, `start`,
//! `fill`, a `check` with the place `ahead`, the cut, the successor, a `check` with the place `inside`, the
//! restore, a `check` with the place `behind`, `stop`, `release`. The cut is the cell's to make and to end:
//! an interface of the owner's host that carries the path to the store and is not the data path's, a
//! length that covers the successor and the check inside it, and its two instants on the owner host's boot
//! clock. No case and no command of this tree acts on a host's interface.
//!
//! The successor is the standby's `start` and `nominate`, parts 2 and 3 of the takeover's step, with no
//! part 1: no process of the former owner is ended. The standby starts in the successor, as in a
//! takeover's cycle, so the two exercises share their step list. The order decides nothing of a first
//! cause that is a device status: the history `net::takeover_history_tests::cut_owner` withdraws its
//! cut-off owner on its held write's status whether the standby enrolled ahead of the cut or inside it.
//!
//! `load` reads from the former owner across the cut and the successor: the cell starts it behind `fill`
//! on keys that `fill` wrote above the checks' count, holds its cut on the line `INSTANT load`, and ends
//! it by `SIGTERM`.
//!
//! A cycle's record is held to three readings beside each check's `RESULT` with `ok` true:
//!
//! 1. The former owner's withdrawal. The `UNREACHABLE` line of the checks inside the cut and behind the
//!    restore carries the label of the former owner's last withdrawal with the time of its `status` line.
//!    The cycle counts where the label reads `Conflict` or `PreemptAborted` at a time between the cut's two
//!    instants and behind the standby's preempt; a withdrawal of another cause passes the checks and counts
//!    for nothing. The case compares no time and reads no instant.
//! 2. The load across the nomination. The `LOAD` line carries the former owner's answers to the load's GETs
//!    and the time of the first that did not hit, on the client host's boot clock.
//! 3. The registrant lines. The `UNREACHABLE` line of each check carries them. Ahead of the cut the standby
//!    holds none: a standby that waits prints no registrant line, since an owner prints one at an accepted
//!    open. The line ahead is the first owner's own, the three digests that `host::incarnation` prints at
//!    that open: of the pair in its local record, of its own pair as the device's Report listed it and of
//!    the pair that Report named the holder. It names no key, no host identifier, no reservation type and
//!    no generation. Inside the cut and behind the restore the standby's line names the standby's pair the
//!    holder, and `check:registrant` holds it. One `check` sees one place: that the standby's line reads the
//!    same inside the cut and behind the restore is the reader's comparison of the two checks' lines.
//!
//! Reading 3 alone adds that the standby becomes the volume's one holder while the former owner is cut off
//! from the network and nothing is done on its host. It shows no command of the live former owner that the
//! volume turned back, so by itself it is not the witness that the limit of S3 asks. S3 is the supply of
//! `docs/storage-assumptions.md` under which the device enforces exclusive ownership.
//!
//! What a pass states and what it does not. A pass is of one lab cell under the takeover's premise, which
//! `nominate` prints, with the cut's reach added: the cut takes the store's path from the former owner's
//! host alone, and the data path, the device and the standby's path to the store stand. No run of the
//! exercise on a host is recorded. Three limits bound what a run can show:
//!
//! - The lab owner's run ends its store cycle at a store request that ended unknown or failed as
//!   unavailable (CYCLE-ENDS-THE-RUN of the owner program's `run`). A serving owner reads a view of its
//!   records each view period, so a former owner that the cut takes from the store ends its tenure by a
//!   fault seconds into the cut, with no withdrawal, and its supervisor starts no child behind that end.
//!   A run over that owner shows the former owner's silence to the checks and to the load, and `none` for
//!   its withdrawal; it shows no withdrawal under `Conflict` or `PreemptAborted` and no command refused
//!   behind the preempt.
//! - With the library's serving loop alone the first reading is a race. An owner with no store keeps
//!   serving on its Reports, and a GET's read still reaches its device. It withdraws on a command's status
//!   where its poll reads that status ahead of every Report that shows the standby holding; where the
//!   status and the first such Report complete in one poll, and where no command is in flight, it
//!   withdraws on the Report (`host::serve::loop_tests`, the case of a tenure cut off for 600 seconds).
//!   A tenure that withdrew on its Report and reads no store ends by no exit of its own, so its record
//!   holds a `Withdrawn` status and no end, and the lines read `none` for it.
//! - The load is GETs because a PUT of a cut-off owner stops at its journal: the suffix step that a PUT
//!   makes due is a store write, and behind the reserved end that the store last committed the owner
//!   admits no PUT (`cut_owner`'s case of the journal).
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
//! with status 10 as well and leaves the mark; the supervisor starts the next child behind it, and while
//! each is refused `supervised-restart` waits, up to the lane's deadline of the case. The hold-device
//! runbook (`docs/runbooks/failover/RB-hold-device.md`) then restores the host. No recorded run has
//! shown a restart under the mark.
//!
//! No run of either case on a host is recorded. The lab build answers each command line a case sends, and
//! the owner program's `reset --config FILE fresh` seeds a fresh volume's records in the table its
//! configuration names: the volume's record with the layout a start plans, and the shard's with the
//! configuration's own host as the owner. `init` writes neither record, and `reset` with no word behind
//! its file seeds nothing. The cases require only that no mappings file stands ahead of their `start`, and
//! call neither `init` nor `reset`, so they send no seed: the seed is a step of the cell ahead of them,
//! with the table, its key `pk` and the hosts' role for it. Over a table that holds the volume's records a
//! child can reach `Serving`, and the second case its kill. Over a table with no record of the volume the
//! first child of the unit ends ahead of its plan, refused at status 2, the supervisor starts no child
//! behind a refusal, and `start`, which waits for a serving child only while its unit stays active, ends
//! short where the unit reads `inactive` or `failed`, as it reads behind that end. The cases give `start` and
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
//! Two more ignored cases run the step `successor` of a takeover's cycle, one on each owner host, as
//! root: the cases of the profile `owner-standby-takeover`, whose role `standby` starts once the role
//! `owner` printed its readiness line. Each takes `KESTRIKE_OWNER_BINARY`, `KESTRIKE_OWNER_CONFIG`,
//! `KESTRIKE_OWNER_BIND` and `KESTRIKE_OWNER_STATE` of its own host as the cases above do, binds inside
//! itself and prints the bind's and the release's witness lines as they do.
//!
//! - The owner's case runs `start`, prints `owner supervised and serving`, serves its time, masks its
//!   unit for the running boot and has the service manager send `SIGKILL` to the unit's control group,
//!   part 1 of the step. Once the unit reads `failed` or `inactive` it prints its readiness line,
//!   `owner killed and its unit held stopped: unit=U state=S`. It then holds the unit masked for
//!   `KESTRIKE_HOLD_SECONDS`, a word of a run by hand as the serve time is, and releases the binding.
//!   Where the word is unset the hold is 2,700 s, the deadline and the grace of the standby's case in
//!   the profile, so no release of the owner's binding stands inside a standby's case that the lane
//!   still runs; the serve time and that hold end inside the owner's own deadline. It runs no `stop`,
//!   since no process of the unit is left, and no unmask: the mask ends with the running boot.
//! - The standby's case runs `start`, which must name a child that waits (`standby_us`), prints
//!   `standby supervised and waiting`, runs `nominate` and prints its report line as
//!   `observe: nominate volume=...`, serves its time, runs `stop` and releases the binding. What
//!   `nominate` writes to standard error, its premise line, its limit line and its line on what starts
//!   the takeover among it, goes to the
//!   case's own.
//!
//! The owner's hold is a time and no reading of the standby: it covers the standby's case where that
//! case ends inside it. The kill is sent inside the case, outside the lane's kill custody, and what it
//! leaves on the owner's host is what the section on the takeover states. Neither case has run on a
//! host.

use std::io::Write as _;

use serde_json::{Value, json};

use super::super::client::ClientError;
use super::super::fetch::OutcomeCounts;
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
    fn numbers(&self) -> impl Iterator<Item = u8> + Clone {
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

/// One PUT of `body`, with no metadata, under `key` at `version`, to its end and through its retire.
/// The object is cut by the first fragment's length that the owner grants.
///
/// # Errors
///
/// The outcome's words, where the PUT did not end `Published`; and both counts where it ended
/// `Published` with fewer fragments supplied than the object has, which is no PUT of the object.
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
            while let Some(piece) = piece(body, first, next) {
                match client.supply(id, next, piece) {
                    Ok(_) => next += 1,
                    Err(SupplyRefused::Slots | SupplyRefused::NotReady) => break,
                    Err(refused) => return Err(format!("fragment {next}: {refused:?}")),
                }
            }
        }
        pump.turn(client);
    };
    if outcome != UploadOutcome::Published {
        return Err(format!("{outcome:?}"));
    }
    if u64::from(next) != count {
        return Err(format!(
            "Published with {next} of {count} fragments supplied"
        ));
    }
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
        Self::read(&|name| std::env::var_os(name).map(|path| std::fs::read(path).ok()))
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
    /// at `tenure`, in the order the module's text gives the rules; `None` where each holds. With `placed`
    /// the check is of the exercise `unreachable`, inside its cut or behind its restore, whose former owner
    /// lives: the rule `registrant` stands ahead of `one-pair`, and `former-owner` judges no end's label and
    /// passes a record with no end.
    fn fact(&self, opened: Opened, tenure: (u64, u32), placed: bool) -> Option<&'static str> {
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
        let lines = (self.registrants.each_ref()).map(|file| file.as_deref().and_then(registered));
        if placed && !holds_alone(lines[1].as_ref(), is, lines[0].as_ref()) {
            return Some("registrant");
        }
        match lines {
            [Some(former), Some(serving)]
                if former.local != serving.local && former.of_open(was) && serving.of_open(is) => {}
            _ => return Some("one-pair"),
        }
        let record = self.record.as_deref()?;
        let ran = |run: &crate::bind::supervise::Run| {
            run.start.volume.as_str() == was.0 && run.start.incarnation.get() == was.1
        };
        if !crate::bind::supervise::runs(record).iter().any(ran) {
            return Some("former-owner");
        }
        let reading = crate::bind::supervise::read(record);
        let fails = match placed {
            true => reading.end.is_some() && reading.served,
            false => {
                let label = reading.end.map(|end| end.label);
                let stood_down = matches!(
                    label,
                    Some(EndLabel::Known(Some(Exit::Deposed | Exit::Rerun)))
                );
                !stood_down || reading.served
            }
        };
        fails.then_some("former-owner")
    }

    /// What the former owner's record holds of its last withdrawal, where an input names a record: the label
    /// that the record's reader returns, in the report's spelling, with the time of its `status` line on the
    /// former owner's boot clock, or `None` where the reader returns no label. `None` where no input names a
    /// record.
    fn withdrew(&self) -> Option<Option<(String, u64)>> {
        let reading = crate::bind::supervise::read(self.record.as_deref()?);
        let labelled = reading.withdrawal.zip(reading.withdrawn_us);
        Some(labelled.map(|(label, at_us)| (format!("{label:?}"), at_us)))
    }

    /// The line `check` prints behind its result where it was given the former owner's record: the
    /// withdrawal label that the record's reader returns for that owner, or `none`. `None` where no input
    /// names a record.
    fn withdrawal(&self) -> Option<String> {
        let labelled = self.withdrew()?;
        Some(labelled.map_or_else(|| "none".to_owned(), |(label, _)| label))
    }
}

/// Whether `serving`, the registrant line of the owner that serves, shows its owner the one holder: it reads
/// as a line, it names the volume and the incarnation of `open`, that owner's open file, its Report named
/// its own pair the holder, and that holder is not the pair `former`'s line names as the former owner's own.
/// A former line that does not read holds nothing here: its own rule fails it.
fn holds_alone(
    serving: Option<&Registrant<'_>>,
    open: &(String, u64),
    former: Option<&Registrant<'_>>,
) -> bool {
    serving.is_some_and(|serving| {
        let apart = former.is_none_or(|former| former.own != serving.holder);
        serving.of_open(open) && serving.holds() && apart
    })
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
    registered(file).map(|line| line.local)
}

/// One registrant line by its five words: the volume and the incarnation of the open it was printed at, and
/// its three digests, of the pair in the host's local record, of the host's own pair as the device's Report
/// listed it, and of the pair that Report named the reservation's holder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Registrant<'f> {
    volume: &'f str,
    incarnation: u64,
    local: &'f str,
    /// 64 lowercase hexadecimal digits, or `none` where the Report listed no pair of the host.
    own: &'f str,
    /// 64 lowercase hexadecimal digits, or `none` where the Report named no holder.
    holder: &'f str,
}

impl Registrant<'_> {
    /// Whether the line's Report named the host's own pair the reservation's holder: `own` is a digest, and
    /// `holder` is the same one.
    fn holds(&self) -> bool {
        self.own != "none" && self.own == self.holder
    }

    /// Whether the line names the volume and the incarnation of `open`, an open file's.
    fn of_open(&self, open: &(String, u64)) -> bool {
        (self.volume, self.incarnation) == (open.0.as_str(), open.1)
    }
}

/// The registrant line of `file`, the whole of a carried registrant file: one registrant line of the owner's
/// form and its line feed. Each word is held to the form its writer prints: a volume's name, an incarnation
/// in decimal digits that is not 0, the `local=` digest in 64 lowercase hexadecimal digits, and `own=` and
/// `holder=` each such a digest or `none`. `None` for every other text.
fn registered(file: &[u8]) -> Option<Registrant<'_>> {
    let line = std::str::from_utf8(file).ok()?.strip_suffix('\n')?;
    let mut words = line.strip_prefix(REGISTRANT)?.split(' ');
    let (volume, incarnation) = identity(&mut words)?;
    let local = words.next()?.strip_prefix("local=")?;
    let own = words.next()?.strip_prefix("own=")?;
    let holder = words.next()?.strip_prefix("holder=")?;
    if words.next().is_some() {
        return None;
    }
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    let digested = |word: &str| word.len() == 64 && word.bytes().all(hex);
    let stated = |word: &str| word == "none" || digested(word);
    (digested(local) && stated(own) && stated(holder)).then_some(Registrant {
        volume,
        incarnation,
        local,
        own,
        holder,
    })
}

/// Where a check of the exercise `unreachable` stands in its cycle, by the word of `KESTRIKE_EXERCISE_PLACE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Behind `fill` and ahead of the cut: the cycle's first owner serves.
    Ahead,
    /// Inside the cut, behind the successor.
    Inside,
    /// Behind the restore.
    Behind,
}

impl Place {
    /// The place's word.
    fn word(self) -> &'static str {
        match self {
            Self::Ahead => "ahead",
            Self::Inside => "inside",
            Self::Behind => "behind",
        }
    }
}

/// The words of a check of the exercise `unreachable`, with what it carries of the owner that serves.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unreachable {
    place: Place,
    /// Whether the check is the sibling's, `KESTRIKE_CELL_ARM=control`, which holds no rule of the event.
    control: bool,
    /// The former owner's address, `Some` where the check asks the former owner: an event's check inside the
    /// cut or behind the restore.
    former: Option<Ipv4Addr>,
    /// The carried registrant file of the owner that serves, as its bytes; `None` where no input names one
    /// or the file did not read.
    registrant: Option<Vec<u8>>,
    /// The volume and the incarnation that the carried open file of the owner that serves names.
    open: Option<(String, u64)>,
}

impl Unreachable {
    /// The words of the process's environment and the files they name, with the owners `KESTRIKE_PEER`
    /// names: `None` where `KESTRIKE_EXERCISE_PLACE` is unset, which is a check of another exercise.
    fn stated(owners: &[Ipv4Addr]) -> Result<Option<Self>, String> {
        let file = |name: &str| std::env::var_os(name).map(|path| std::fs::read(path).ok());
        Self::of(&word, &file, owners)
    }

    /// The check that `word` and `file` state, each by an input's name: `word` gives a word's text, and
    /// `file` gives `None` for an input that is unset and `Some(None)` for one whose file did not read.
    /// `owners` are the addresses `KESTRIKE_PEER` names.
    ///
    /// # Errors
    ///
    /// The refusal's line, by the input's name: a place that is none of the three words; an arm that is
    /// neither `event` nor `control`; for a check that asks the former owner, a `KESTRIKE_FORMER_PEER` that
    /// is unset or is none of two named owners, and an unset `KESTRIKE_FORMER_OPEN_LINE`; for a check that
    /// asks none, either of those two set; for an event's check, an unset `KESTRIKE_REGISTRANT`; and a
    /// `KESTRIKE_FORMER_PEER` with no place.
    fn of(
        word: &dyn Fn(&str) -> Option<String>,
        file: &dyn Fn(&str) -> Option<Option<Vec<u8>>>,
        owners: &[Ipv4Addr],
    ) -> Result<Option<Self>, String> {
        let peer = word("KESTRIKE_FORMER_PEER");
        let Some(stated) = word("KESTRIKE_EXERCISE_PLACE") else {
            let placeless = "KESTRIKE_FORMER_PEER is read under KESTRIKE_EXERCISE_PLACE alone";
            return peer.map_or(Ok(None), |_| Err(placeless.to_owned()));
        };
        let places = [Place::Ahead, Place::Inside, Place::Behind];
        let place = places.into_iter().find(|place| place.word() == stated);
        let place = place
            .ok_or_else(|| format!("KESTRIKE_EXERCISE_PLACE={stated}: ahead, inside or behind"))?;
        let control = match word("KESTRIKE_CELL_ARM").as_deref() {
            None | Some("event") => false,
            Some("control") => true,
            Some(arm) => return Err(format!("KESTRIKE_CELL_ARM: {arm}: event or control")),
        };
        let asks = !control && place != Place::Ahead;
        let takeover = file("KESTRIKE_FORMER_OPEN_LINE").is_some();
        let former = match (asks, peer) {
            (false, None) if !takeover => None,
            (false, _) => {
                return Err(
                    "KESTRIKE_FORMER_PEER and KESTRIKE_FORMER_OPEN_LINE are a former owner's: a check \
                     ahead of the cut and a sibling's check ask none"
                        .to_owned(),
                );
            }
            (true, Some(peer)) if takeover => {
                let named = peer.parse::<Ipv4Addr>().ok();
                let named = named.filter(|named| owners.len() == 2 && owners.contains(named));
                Some(named.ok_or_else(|| {
                    format!(
                        "KESTRIKE_FORMER_PEER={peer} is none of the two owners KESTRIKE_PEER names"
                    )
                })?)
            }
            (true, _) => {
                return Err(
                    "set KESTRIKE_FORMER_PEER and KESTRIKE_FORMER_OPEN_LINE: an event's check inside \
                     the cut or behind the restore asks the former owner"
                        .to_owned(),
                );
            }
        };
        let registrant = file("KESTRIKE_REGISTRANT");
        if !control && registrant.is_none() {
            return Err(
                "set KESTRIKE_REGISTRANT: an event's check holds the serving owner's registrant line"
                    .to_owned(),
            );
        }
        let open = file("KESTRIKE_OPEN_LINE").flatten();
        Ok(Some(Self {
            place,
            control,
            former,
            registrant: registrant.flatten(),
            open: open.as_deref().and_then(opened_as),
        }))
    }

    /// The fact of the event's rule that fails for a check that asks no former owner, `None` where it holds
    /// or the check is the sibling's: ahead of the cut the registrant line of the owner that serves shows
    /// that owner the one holder at its open's volume and incarnation, else `registrant`.
    fn fact(&self) -> Option<&'static str> {
        let line = self.registrant.as_deref().and_then(registered);
        let held = (self.open.as_ref()).is_some_and(|open| holds_alone(line.as_ref(), open, None));
        (!self.control && !held).then_some("registrant")
    }
}

/// What a check holds beside the rules of a check of one owner, by the kind of its cycle.
#[derive(Debug, Clone, Copy)]
enum Files<'f> {
    /// Nothing: the cycle has one owner.
    Alone,
    /// A takeover's carried files.
    Takeover(&'f Former),
    /// The words of the exercise `unreachable`, with the takeover's files where the check asks the former
    /// owner and with none where it asks nobody.
    Cut(&'f Unreachable, Option<&'f Former>),
}

impl<'f> Files<'f> {
    /// The kind of the check that carries `cut` and `former`, each where its inputs name it.
    fn of(cut: Option<&'f Unreachable>, former: Option<&'f Former>) -> Self {
        match (cut, former) {
            (Some(cut), former) => Self::Cut(cut, former),
            (None, Some(former)) => Self::Takeover(former),
            (None, None) => Self::Alone,
        }
    }

    /// The fact of the first rule over the carried files that fails for the serving owner's open `opened`
    /// at `tenure`, `None` where each holds.
    fn fact(&self, opened: Opened, tenure: (u64, u32)) -> Option<&'static str> {
        match self {
            Self::Alone => None,
            Self::Takeover(former) => former.fact(opened, tenure, false),
            Self::Cut(_, Some(former)) => former.fact(opened, tenure, true),
            Self::Cut(cut, None) => cut.fact(),
        }
    }

    /// The former owner's address, where the check asks the former owner.
    fn former(&self) -> Option<Ipv4Addr> {
        match self {
            Self::Cut(cut, _) => cut.former,
            Self::Alone | Self::Takeover(_) => None,
        }
    }

    /// The owners of `owners` that the check reads through, in their order: each but the former owner it
    /// asks, so that a former owner whose session still opens is never the owner that serves.
    fn serving<O: Copy>(&self, owners: &[(Ipv4Addr, O)]) -> Vec<(Ipv4Addr, O)> {
        let former = self.former();
        let reads = |(owner, _): &(Ipv4Addr, O)| Some(*owner) != former;
        owners.iter().copied().filter(reads).collect()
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
/// session, `None` where none is active, the files the check carries beside its open line (`beside`), and
/// the read of each of `keys` in order: `read` gives a key's read and the microseconds since the case's start
/// at its end, and is asked for no key behind the first that fails a rule. The words of a read that ended
/// otherwise go to `kept`, which the case writes behind its port's stop.
fn judged(
    (opened, tenure): (Opened, (u64, u32)),
    session: Option<(u64, u32)>,
    beside: &Files<'_>,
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
        _ => beside.fact(opened, tenure),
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
    beside: &Files<'_>,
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
    judged(accepted, session, beside, kept, load.numbers(), |n| {
        let read = read(client, pump, load, n, wait_us);
        (read, pump.now_us())
    })
}

/// What the former owner answered to the GETs of a check, by kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Answers {
    /// The GETs it answered with an object: whole, in part, or with a manifest past the GET's caps.
    hit: u32,
    /// The GETs it answered as a miss.
    miss: u32,
    /// The GETs it answered with another status.
    refused: u32,
    /// The GETs that no answer of the owner ended: the client's wait passed, its session ended, or no
    /// session opened and the GET was not sent.
    silent: u32,
}

impl Answers {
    /// The answers that `counts` states, a client's own count of how its GETs ended, with `unsent` GETs that
    /// never left the client. The client counts a GET under its outcome where the owner decided it and under
    /// its decider where the client did; a GET that the client cancelled is one whose manifest passed the
    /// GET's caps, since the check cancels none, and the owner that sent that manifest answered an object.
    fn of(counts: &OutcomeCounts, unsent: u32) -> Self {
        let sum = |kinds: &[u64]| u32::try_from(kinds.iter().sum::<u64>()).unwrap_or(u32::MAX);
        Self {
            hit: sum(&[counts.complete, counts.incomplete, counts.cancelled]),
            miss: sum(&[counts.missing]),
            refused: sum(&[counts.pressure, counts.failed]),
            silent: sum(&[counts.timed_out, counts.session_ended]).saturating_add(unsent),
        }
    }

    /// `found`, or the failure `check:former-hit` where `found` passed and the former owner answered a GET
    /// with an object. A check that failed another rule keeps that rule's fact.
    fn judged(&self, found: Checked) -> Checked {
        match found.ok && self.hit > 0 {
            true => Checked::failed(found.open, "former-hit", found.first_hit_us),
            false => found,
        }
    }
}

/// The wait of one GET that a check sends to the former owner, in microseconds: an owner that serves
/// answers inside it, and a GET with no answer inside it counts as silence.
const FORMER_WAIT_US: u64 = 1_000_000;

/// Sends one GET of key `n` through `client` with a wait of `wait_us` and reads it to its end. `false` where
/// the client admitted no GET inside one such wait, as it does without a session: none was sent.
fn sent<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    n: u8,
    wait_us: u64,
) -> bool {
    let begun = pump.now_us();
    loop {
        match client.get(key(n), 0, BODY_CAP as u32, pump.now_us(), wait_us) {
            Ok(id) => {
                drop(fetch(client, id, pump));
                return true;
            }
            Err(_) if pump.now_us() - begun >= wait_us => return false,
            Err(_) => pump.turn(client),
        }
    }
}

/// Sends a GET of each of `load`'s keys through `client`, whose session is the former owner's, each with a
/// wait of `wait_us`, and gives that owner's answers by kind: the client's count of how its GETs ended, over
/// its whole life, so a client that sent other GETs ahead counts those too. A GET that the client does not
/// admit inside one such wait is not sent, and counts as silence.
fn asked<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    load: &Load,
    wait_us: u64,
) -> Answers {
    let unsent = (load.numbers()).filter(|n| !sent(client, pump, *n, wait_us));
    let unsent = u32::try_from(unsent.count()).expect("a count of keys");
    Answers::of(&client.fetch_report().outcomes, unsent)
}

/// What a load of GETs read of the owner it addressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Got {
    /// The owner's answers by kind, as the client counted the ends of its GETs.
    answers: Answers,
    /// The reading of the load's clock right behind the first GET that did not end as a hit; `None` where
    /// each GET hit, and where the clock gave no reading there.
    first_not_hit_us: Option<u64>,
}

/// Reads `load`'s keys through `client`, a GET a key and again from the first key behind the last, each with
/// a wait of `wait_us`, until `asked` reads true ahead of a GET. `first_hit` is called once, right behind the
/// first of these GETs that ended as a hit, and `clock` is read once, right behind the first that ended
/// otherwise. The load holds a hit to no bytes: it counts what the owner answered ([`Answers`]), and the
/// answers it gives are the client's count over its whole life, as [`asked`] gives them.
fn got<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    load: &Load,
    wait_us: u64,
    asked: impl Fn() -> bool,
    (mut first_hit, clock): (impl FnMut(), impl Fn() -> Option<u64>),
) -> Got {
    let (mut unsent, mut hit_once, mut first_not_hit_us) = (0, false, None::<Option<u64>>);
    // The client counts the GETs of its whole life, so a hit of this load is a count above the one it began at.
    let mut hits = Answers::of(&client.fetch_report().outcomes, 0).hit;
    for n in load.numbers().cycle() {
        if asked() {
            break;
        }
        unsent += u32::from(!sent(client, pump, n, wait_us));
        let hit = Answers::of(&client.fetch_report().outcomes, unsent).hit;
        match hit > hits {
            true if !hit_once => {
                hit_once = true;
                first_hit();
            }
            true => {}
            false => _ = first_not_hit_us.get_or_insert_with(&clock),
        }
        hits = hit;
    }
    Got {
        answers: Answers::of(&client.fetch_report().outcomes, unsent),
        first_not_hit_us: first_not_hit_us.flatten(),
    }
}

/// The `LOAD` line of `got`, with the line feed ahead of its tag that the case's other lines carry: one JSON
/// object of five members, the GETs that the owner answered as a hit, as a miss and with another status
/// (`hit`, `miss`, `refused`), those that no answer ended (`unanswered`), and `first_not_hit_us`, `null` where
/// the load read none.
fn load_line(got: &Got) -> String {
    let Answers {
        hit,
        miss,
        refused,
        silent,
    } = got.answers;
    let object = json!({
        "hit": hit,
        "miss": miss,
        "refused": refused,
        "unanswered": silent,
        "first_not_hit_us": got.first_not_hit_us,
    });
    format!("\nLOAD {object}\n")
}

/// The keys `load` reads, from the words `word` gives: the keys from `KESTRIKE_EXERCISE_FIRST_KEY`, which a
/// load states and which is not 0, since a check reads its keys from key 0 and a load reads keys that no
/// check reads. A load runs until it is asked to stop, so it takes no count of passes.
///
/// # Errors
///
/// The line of a first key that is unset or 0, then of a count of passes that is set; behind them as
/// [`Load::of`].
fn read_gets(word: &dyn Fn(&str) -> Option<String>) -> Result<Load, String> {
    let first = "KESTRIKE_EXERCISE_FIRST_KEY";
    match word(first).as_deref().map(str::parse::<u64>) {
        None => {
            return Err(format!(
                "{first} is not set: `load` reads keys that no `check` reads"
            ));
        }
        Some(Ok(0)) => {
            return Err(format!(
                "{first}=0: `load` reads keys that no `check` reads, and a check reads from key 0"
            ));
        }
        Some(_) => {}
    }
    if let Some(passes) = word("KESTRIKE_EXERCISE_PASSES") {
        return Err(format!(
            "KESTRIKE_EXERCISE_PASSES={passes}: `load` runs until it is asked to stop"
        ));
    }
    Load::of(word)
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

impl Unreachable {
    /// The object of the `UNREACHABLE` line: the place and the arm by their words; `former`, the former
    /// owner's answers by kind, `null` where the check asked none; `registrants`, the carried registrant line
    /// of the former owner and of the owner that serves, each as its text, `null` for a file that was not
    /// given or does not read as one line; and `withdrawal`, the former owner's withdrawal label with the time
    /// of its status line on that owner's boot clock, the word `none` where its record holds none, and `null`
    /// where no record was carried. `former` are the takeover's files, where the check carries them.
    fn line(&self, asked: Option<&Answers>, former: Option<&Former>) -> Value {
        let text = |file: Option<&[u8]>| {
            let line = file.filter(|file| registered(file).is_some());
            line.map(|line| String::from_utf8_lossy(line).trim_end().to_owned())
        };
        let (was, is) = match former {
            Some(former) => former.registrants.each_ref().map(Option::as_deref).into(),
            None => (None, self.registrant.as_deref()),
        };
        let withdrawal = match former.and_then(Former::withdrew) {
            None => Value::Null,
            Some(None) => json!("none"),
            Some(Some((label, at_us))) => json!({"label": label, "at_us": at_us}),
        };
        let asked = asked.map(|asked| {
            json!({
                "hit": asked.hit,
                "miss": asked.miss,
                "refused": asked.refused,
                "silent": asked.silent,
            })
        });
        json!({
            "place": self.place.word(),
            "arm": if self.control { "control" } else { "event" },
            "former": asked,
            "registrants": {"former": text(was), "serving": text(is)},
            "withdrawal": withdrawal,
        })
    }
}

/// Writes the lines of `checked` to `out` in one call and flushes it: the `UNREACHABLE` line with `placed` as
/// its object, where the check is of that exercise; the `RESULT` line; and, where the check was given the
/// former owner's record, the `WITHDRAWAL` line with `withdrawal` as its one word. A line feed stands ahead
/// of each tag, so the first tag opens a line behind the words the test harness left on the stream.
fn printed(
    out: &mut impl std::io::Write,
    checked: &Checked,
    withdrawal: Option<&str>,
    placed: Option<&Value>,
) -> std::io::Result<()> {
    let mut lines = String::new();
    if let Some(placed) = placed {
        lines.push_str(&format!("\nUNREACHABLE {placed}\n"));
    }
    lines.push_str(&format!("\nRESULT {}\n", result(checked)));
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

/// Writes the line `INSTANT load` to `out` and flushes it, with the line feed ahead of its tag that the case's
/// other lines carry.
fn instant(out: &mut impl std::io::Write) -> std::io::Result<()> {
    out.write_all(b"\nINSTANT load\n")?;
    out.flush()
}

/// Reads keys of the module's text from the owner it addresses until it is asked to stop, and prints the
/// lines `INSTANT load` and `LOAD` (the module's text states the inputs, the two lines and the load's ends).
#[test]
#[ignore = "needs a cell: root, the client host's dataplane ENI bound by kestrike-bind and named by KESTRIKE_MAPPINGS, KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS and the KESTRIKE_EXERCISE_* values of the module's text"]
fn load() {
    let (mut kept, mut ended) = (Vec::new(), None);
    let ran = under_the_handler(|| {
        let load =
            read_gets(&word).unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
        let who = carried(client_index());
        let (mappings, lock) = mappings();
        eprintln!("load: {load:?}");
        let owner = [(peer(), OWNER_PORT)];
        served_alone(&mappings, lock, (CLIENT_PORT, &owner), |dataplane| {
            let (port, read) = get_the_keys(dataplane, &load, who, &mut kept);
            ended = Some(read);
            port
        });
    });
    // Behind the runner's return or its unwind no port of this case is up, and the signal's earlier
    // action is back: the case writes what its body kept and the `LOAD` line, once, and fails behind the
    // runner's release.
    for line in &kept {
        eprintln!("{line}");
    }
    if let Some((Some(got), _)) = &ended {
        let line = load_line(got);
        let out = &mut std::io::stdout();
        let written = out.write_all(line.as_bytes()).and_then(|()| out.flush());
        written.expect("standard output takes the LOAD line");
    }
    if let Err(unwound) = ran {
        std::panic::resume_unwind(unwound);
    }
    let (got, stopped) = ended.expect("the body's end");
    stopped.expect("the port's DMA stop is proven");
    assert!(
        got.is_some(),
        "the load opened no session: its line stands above"
    );
}

/// The body of `load` over the bound port. Behind its first hit it writes the line `INSTANT load` to standard
/// output, the one write of the case's own code under its port: the cell holds the load across its cut on that
/// line, so it cannot wait for the port's stop. It writes nothing else to a standard stream: the close report
/// and a line for an `INSTANT` line that was not written go to `kept`. It hands back the port behind its stop,
/// with what the load read, `None` where no session opened, and what that stop gave.
fn get_the_keys<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    load: &Load,
    who: (u32, [u8; crate::net::KEY_LEN]),
    kept: &mut Vec<String>,
) -> (EnaPort<'e>, (Option<Got>, Result<(), String>)) {
    let Dataplane {
        transport: burst,
        view,
        ..
    } = dataplane;
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 24)).unwrap();
    let mut pump = Wall::new();
    let mut stopped = None;
    let mut stop = |burst: Burst<'_, EnaPort<'e>>| {
        let port = stopped.insert(burst.into_port());
        port.stop_once().map_err(|unproven| format!("{unproven:?}"))
    };
    let ended = match carried_client(who, view, &releases, Box::default(), burst, &mut pump) {
        Ok(mut client) => {
            let clock = crate::storage::BootClock::default();
            let mut unwritten = None;
            let first_hit = || unwritten = instant(&mut std::io::stdout()).err();
            let read = (first_hit, || crate::storage::ServingClock::now_us(&clock));
            let waits = FORMER_WAIT_US;
            let got = got(
                &mut client,
                &mut pump,
                load,
                waits,
                Serving::requested,
                read,
            );
            let (report, burst) = client.close(pump.now_us());
            kept.push(format!("close {report:?}"));
            if let Some(error) = unwritten {
                kept.push(format!("load: the INSTANT line was not written: {error}"));
            }
            (Some(got), stop(burst))
        }
        // No session opened: the transport comes back, and the port is stopped as at a load's end.
        Err((burst, cause)) => {
            kept.push(format!("load: {}", unopened(cause)));
            (None, stop(*burst))
        }
    };
    (stopped.expect("the port, behind its stop"), ended)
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
    let named = peers();
    let owners: Vec<_> = named.iter().map(|owner| (*owner, OWNER_PORT)).collect();
    assert!(
        matches!(owners.len(), 1 | 2),
        "KESTRIKE_PEER names one owner, or the two owner hosts of a pair"
    );
    let cut = Unreachable::stated(&named);
    let cut = cut.unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    let former = Former::stated();
    let beside = Files::of(cut.as_ref(), former.as_ref());
    let (mut kept, mut found, mut asked, mut stopped) = (Vec::new(), None, None, None);
    // The handler stands across the runner as in `fill`; `check` reads no flag, so a `SIGTERM` ends
    // nothing and the one pass ends by its own bounds, behind the port's stop.
    let ran = under_the_handler(|| {
        served_alone(&mappings, lock, (CLIENT_PORT, &owners), |dataplane| {
            let carried = (who, line.as_ref(), &beside);
            let cell = (&mappings, &owners[..]);
            let kept = (&mut kept, &mut found, &mut asked);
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
        let placed = cut
            .as_ref()
            .map(|cut| cut.line(asked.as_ref(), former.as_ref()));
        let out = &mut std::io::stdout();
        printed(out, found, withdrawal.as_deref(), placed.as_ref())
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
/// session toward one owner and whose handed state is the port between two sessions. Gives the first
/// result, `None` where no attempt gave one, and what the last attempt handed back.
fn walked<O: Copy, S, T>(
    owners: &[O],
    ahead: S,
    mut attempt: impl FnMut(O, S) -> (Option<T>, S),
) -> (Option<T>, S) {
    let mut handed = ahead;
    for owner in owners {
        let (found, back) = attempt(*owner, handed);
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
/// owner in turn, so a session's one peer is that owner, and reads through the first whose session opens;
/// a check that asks the former owner leaves that owner out of the turn and, behind the reads, takes the
/// port into a burst toward it and sends it a GET of each key ([`asked`]).
/// `carried` is what the case read ahead of its bring-up: the client's principal and key, the open line
/// and the files the check carries beside it. It writes nothing to a standard
/// stream: the close reports go to `kept`, and the result and the former owner's answers to the case's own
/// places, ahead of the port's stop ([`kept_ahead`]). It hands back the port behind its stop with what that
/// stop gave, which the case reads behind its runner.
fn check_the_keys<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    (mappings, owners): (&Mappings, &[(Ipv4Addr, u16)]),
    load: &Load,
    started: Instant,
    (who, line, beside): (
        (u32, [u8; crate::net::KEY_LEN]),
        Option<&OpenLine>,
        &Files<'_>,
    ),
    (kept, result, answers): (&mut Vec<String>, &mut Option<Checked>, &mut Option<Answers>),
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
    let former = beside.former();
    let serving = beside.serving(owners);
    let (found, port) = match accepted(line) {
        Err(found) => (found, transport.into_port()),
        Ok(open) => {
            let ahead = (Some(transport), None::<EnaPort<'e>>);
            let (found, (_, port)) = walked(&serving, ahead, |owner, (built, port)| {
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
                            checked(open, beside, &mut client, &mut pump, load, WAIT_US, kept);
                        let (report, burst) = client.close(pump.now_us());
                        kept.push(format!("close {report:?}"));
                        (Some(found), (None, Some(burst.into_port())))
                    }
                    // The reclaim stands ahead of a burst toward the pair's other owner.
                    Err((mut burst, cause)) => {
                        kept.push(format!("check: {}", unopened(cause)));
                        if owners.len() > 1 {
                            burst.reclaim();
                        }
                        (None, (None, Some(burst.into_port())))
                    }
                }
            });
            let no_session = || Checked::failed(Some(open.0.open()), "session", None);
            let found = found.unwrap_or_else(no_session);
            let port = port.expect("the port, behind the last session");
            // The former owner is asked behind the reads, over a session of its own: one that does not open
            // is that owner's silence to every key.
            match former {
                None => (found, port),
                Some(former) => {
                    let (local, peer) = stations(mappings, CLIENT_PORT, &[(former, OWNER_PORT)])
                        .expect("the former owner's station, as the bring-up read it");
                    let burst = over(port, (local, &peer), pools, registration);
                    let releases = Releases::new(4, &mut EngineBudget::new(1 << 24)).unwrap();
                    let session =
                        carried_client(who, view, &releases, Box::default(), burst, &mut pump);
                    let (asked, port) = match session {
                        Ok(mut client) => {
                            let asked = asked(&mut client, &mut pump, load, FORMER_WAIT_US);
                            let (report, burst) = client.close(pump.now_us());
                            kept.push(format!("close, the former owner: {report:?}"));
                            (asked, burst.into_port())
                        }
                        Err((burst, cause)) => {
                            kept.push(format!("check: the former owner: {}", unopened(cause)));
                            let silent = Answers::of(&OutcomeCounts::default(), load.keys);
                            (silent, burst.into_port())
                        }
                    };
                    *answers = Some(asked);
                    (asked.judged(found), port)
                }
            }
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
        Ok(open) => checked(
            open,
            &Files::Alone,
            client,
            pump,
            load,
            SIM_WAIT_US,
            &mut Vec::new(),
        ),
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
            &Files::Alone,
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
    printed(&mut out, &refused, None, None).expect("a writer that takes the line");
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
    printed(&mut out, &passed, None, None).expect("a writer that takes the line");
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
    assert!(printed(&mut full, &refused, None, None).is_err());
}

/// A registrant line of the owner's form whose local record's pair has the digest of 64 digits `digit`.
fn registrant_of(digit: char) -> Option<Vec<u8>> {
    registrant_in("vol-0a", digit, 2)
}

/// A registrant line of the owner's form for `volume` at `incarnation`, whose three digests are the 64
/// digits `digit`.
fn registrant_in(volume: &str, digit: char, incarnation: u64) -> Option<Vec<u8>> {
    let local: String = std::iter::repeat_n(digit, 64).collect();
    let line = format!(
        "registrant volume={volume} incarnation={incarnation} local={local} own={local} holder={local}\n"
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
/// A tenure stands above another by its generation first: the row of a later generation at a lower epoch
/// than the former owner's passes, and a check that compared the two members each by itself fails it.
/// A pass is of one run's files: the two open files name one volume, each registrant file names the
/// volume and the incarnation of its own owner's open file, and a carried record holds a start of the
/// former open's volume and incarnation. Each row that carries a file of another volume or of another
/// run fails the rule of that file, and a check that read no volume and no incarnation of its carried
/// files passes all six.
#[test]
fn a_takeover_s_check_holds_the_tenure_the_two_pairs_and_the_former_owner_s_end() {
    let above = (Opened::Warm, (3, 6));
    let end =
        |label: &str| format!("end volume=vol-0a incarnation=7 at_us=120 exit=3 label={label}\n");
    let served_again = concat!(
        "start volume=vol-0a incarnation=8 at_us=130 pid=42 started=9 command=/bin/owner run\n",
        "status volume=vol-0a incarnation=8 at_us=140 phase=Serving\n",
    );
    let recorded = |behind: &str| Former {
        record: record_of(behind),
        ..former()
    };
    let rows: [Taken; 22] = [
        ("each rule holds", above, former(), None),
        ("a cold open", (Opened::Cold, (3, 6)), former(), None),
        (
            "a later generation at a lower epoch",
            (Opened::Warm, (4, 3)),
            former(),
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
                registrants: [registrant_in("vol-0a", 'a', 7), registrant_of('a')],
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
    ];
    let reads = [(Read::Miss, 30), (Read::Exact, 70)];
    let mut wrong = Vec::new();
    for (row, open, former, failed) in rows {
        let mut read = 0;
        let found = judged(
            open,
            Some(open.1),
            &Files::Takeover(&former),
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
        &Files::Takeover(&former()),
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
        &Files::Takeover(&former),
        &mut Vec::new(),
        0..2,
        |_| panic!("no key is read behind a former line that did not read"),
    );
    assert_eq!(
        (found.ok, &*found.reason_code),
        (false, "check:former-open-line")
    );
}

/// The walk of `check` over the owners it is given: the second owner is tried behind a first that opens
/// no session, with what the first attempt handed back; no owner is tried behind one that gave a result;
/// and where none gives one the walk ends with no result and the last hand-back. A walk that stopped at
/// the first owner, as a check of one owner does, fails the first row, and one that tried every owner
/// whatever the first gave fails the second.
#[test]
fn a_check_tries_the_pair_s_second_owner_behind_a_first_that_opens_no_session() {
    let rows = [
        ("the second owner opens", 'b', (Some('b'), 2), "ab"),
        ("the first owner opens", 'a', (Some('a'), 1), "a"),
        ("no owner opens", 'c', (None, 2), "ab"),
    ];
    for (row, opens, ended, order) in rows {
        let mut tried = String::new();
        let found = walked(&['a', 'b'], 0, |owner, handed| {
            tried.push(owner);
            ((owner == opens).then_some(owner), handed + 1)
        });
        assert_eq!((found, tried.as_str()), (ended, order), "{row}");
    }
}

/// The digest of a registrant file is the `local=` word of its one line: a file with no line feed, a line
/// of another tag, a digest of another length or with an uppercase digit, and the word `none` give none.
/// The line's other four words are held to their writer's forms: `own=` and `holder=` each read as a
/// digest or as `none`, and a volume that is no volume's name, an incarnation of 0, one with a sign or
/// no digit, and an `own=` or a `holder=` of any other text give none. A reader that held the `local=`
/// digest alone takes each of those seven for a pair.
#[test]
fn a_registrant_file_gives_the_digest_of_its_local_pair_or_none() {
    let line = registrant_of('7').expect("a line");
    let digest = "7".repeat(64);
    assert_eq!(local_pair(&line), Some(&*digest));
    let text = String::from_utf8(line.clone()).expect("text");
    let listed = format!("own={digest} holder={digest}");
    let unlisted = text.replacen(&listed, "own=none holder=none", 1);
    assert_ne!(unlisted, text, "the fixture's line holds both words");
    assert_eq!(local_pair(unlisted.as_bytes()), Some(&*digest));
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
        text.replacen(&format!("own={digest}"), "own=", 1),
        text.replacen(&format!("own={digest}"), "own=some", 1),
        text.replacen(&format!("holder={digest}"), "holder=7", 1),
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
    printed(&mut out, &passed, Some("Conflict"), None).expect("a writer that takes the lines");
    let lines = format!("{result}\nWITHDRAWAL Conflict\n");
    assert_eq!(String::from_utf8(out).expect("text"), lines);
    let mut out = Vec::new();
    printed(&mut out, &passed, None, None).expect("a writer that takes the line");
    assert_eq!(String::from_utf8(out).expect("text"), result);
}

/// A registrant line of the owner's form for `vol-0a` at `incarnation`, whose three digests are 64 times the
/// digit of `local`, of `own` and of `holder`; `-` stands for the word `none`.
fn registrant_as(incarnation: u64, [local, own, holder]: [char; 3]) -> Option<Vec<u8>> {
    let digest = |digit: char| match digit {
        '-' => "none".to_owned(),
        digit => std::iter::repeat_n(digit, 64).collect(),
    };
    let (local, own, holder) = (digest(local), digest(own), digest(holder));
    let line = format!(
        "registrant volume=vol-0a incarnation={incarnation} local={local} own={own} holder={holder}\n"
    );
    Some(line.into_bytes())
}

/// The words of an event's check of the exercise `unreachable` at `place`, over the two owners 10.0.0.1 and
/// 10.0.0.2 with the first the former: its serving registrant line as `serving` gives it, at the open of
/// `vol-0a` at incarnation 2.
fn cut_at(place: Place, serving: Option<Vec<u8>>) -> Unreachable {
    Unreachable {
        place,
        control: false,
        former: (place != Place::Ahead).then_some(Ipv4Addr::new(10, 0, 0, 1)),
        registrant: serving,
        open: opened_in("vol-0a", 2),
    }
}

/// One row of the table of an unreachable check's refused words: the words that are set, each with its
/// value; the inputs that name a file; the owners `KESTRIKE_PEER` names; and the refusal's line.
type Refused<'r> = (
    &'r [(&'r str, &'r str)],
    &'r [&'r str],
    &'r [Ipv4Addr],
    &'r str,
);

/// The words of `KESTRIKE_EXERCISE_PLACE`, `KESTRIKE_CELL_ARM` and `KESTRIKE_FORMER_PEER` are held to their
/// places, their arms and the two owners of `KESTRIKE_PEER`, each refusal by its word's name: a check with
/// no place is none of this exercise and reads no former peer; a place is one of three words and an arm
/// one of two; an event's check inside the cut or behind the restore names a former owner that is one of
/// two named owners and carries the former owner's open file; a check ahead of the cut and a sibling's
/// name neither; and an event's check carries the serving owner's registrant file. A reader that took an
/// unknown place for `ahead`, a former peer outside the pair, or a sibling's former peer would ask an owner
/// that the cycle does not hold.
#[test]
fn the_words_of_an_unreachable_check_are_held_to_their_place_their_arm_and_the_pair_s_owners() {
    let pair = [Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(10, 0, 0, 2)];
    let line = registrant_as(2, ['b', 'b', 'b']);
    let open = b"open volume=vol-0a incarnation=2 opened warm tenure=3.6\n".to_vec();
    let read = |words: &[(&str, &str)], files: &[&str], owners: &[Ipv4Addr]| {
        let word = |name: &str| {
            let stated = words.iter().find(|(word, _)| *word == name);
            stated.map(|(_, value)| (*value).to_owned())
        };
        let file = |name: &str| match name {
            "KESTRIKE_OPEN_LINE" => Some(Some(open.clone())),
            "KESTRIKE_REGISTRANT" if files.contains(&name) => Some(line.clone()),
            name if files.contains(&name) => Some(None),
            _ => None,
        };
        Unreachable::of(&word, &file, owners)
    };
    let (place, arm, peer) = (
        "KESTRIKE_EXERCISE_PLACE",
        "KESTRIKE_CELL_ARM",
        "KESTRIKE_FORMER_PEER",
    );
    let (own, was) = ("KESTRIKE_REGISTRANT", "KESTRIKE_FORMER_OPEN_LINE");
    assert_eq!(read(&[], &[own], &pair), Ok(None));
    let placeless = "KESTRIKE_FORMER_PEER is read under KESTRIKE_EXERCISE_PLACE alone";
    assert_eq!(
        read(&[(peer, "10.0.0.1")], &[own], &pair),
        Err(placeless.to_owned())
    );
    let ahead = cut_at(Place::Ahead, line.clone());
    assert_eq!(
        read(&[(place, "ahead")], &[own], &pair),
        Ok(Some(ahead.clone()))
    );
    let event = [(place, "ahead"), (arm, "event")];
    assert_eq!(read(&event, &[own], &pair), Ok(Some(ahead)));
    for at in ["inside", "behind"] {
        let asks = [(place, at), (peer, "10.0.0.1")];
        let found = read(&asks, &[own, was], &pair).expect("an event's check that asks");
        let found = found.expect("a check of this exercise");
        assert_eq!((found.place.word(), found.former), (at, Some(pair[0])));
        let sibling = read(&[(place, at), (arm, "control")], &[], &pair);
        let sibling = sibling
            .expect("a sibling's check")
            .expect("a check of this exercise");
        assert_eq!(
            (sibling.control, sibling.former, &sibling.registrant),
            (true, None, &None),
            "{at}"
        );
    }
    let asks = "set KESTRIKE_FORMER_PEER and KESTRIKE_FORMER_OPEN_LINE: an event's check inside the cut \
                or behind the restore asks the former owner";
    let none = "KESTRIKE_FORMER_PEER and KESTRIKE_FORMER_OPEN_LINE are a former owner's: a check ahead of \
                the cut and a sibling's check ask none";
    let outside = "KESTRIKE_FORMER_PEER=10.0.0.9 is none of the two owners KESTRIKE_PEER names";
    let lone = "KESTRIKE_FORMER_PEER=10.0.0.1 is none of the two owners KESTRIKE_PEER names";
    let unheld =
        "set KESTRIKE_REGISTRANT: an event's check holds the serving owner's registrant line";
    let inside = [(place, "inside"), (peer, "10.0.0.1")];
    let refused: [Refused<'_>; 11] = [
        (
            &[(place, "beside")],
            &[own],
            &pair,
            "KESTRIKE_EXERCISE_PLACE=beside: ahead, inside or behind",
        ),
        (
            &[(place, "")],
            &[own],
            &pair,
            "KESTRIKE_EXERCISE_PLACE=: ahead, inside or behind",
        ),
        (
            &[(place, "ahead"), (arm, "neither")],
            &[own],
            &pair,
            "KESTRIKE_CELL_ARM: neither: event or control",
        ),
        (&[(place, "inside")], &[own, was], &pair, asks),
        (&inside, &[own], &pair, asks),
        (
            &[(place, "behind"), (peer, "10.0.0.9")],
            &[own, was],
            &pair,
            outside,
        ),
        (&inside, &[own, was], &pair[..1], lone),
        (&[(place, "ahead"), (peer, "10.0.0.1")], &[own], &pair, none),
        (&[(place, "ahead")], &[own, was], &pair, none),
        (
            &[(place, "behind"), (arm, "control"), (peer, "10.0.0.1")],
            &[own],
            &pair,
            none,
        ),
        (&inside, &[was], &pair, unheld),
    ];
    for (words, files, owners, line) in refused {
        assert_eq!(
            read(words, files, owners),
            Err(line.to_owned()),
            "{words:?} {files:?}"
        );
    }
}

/// One row of the table of an unreachable check's file rules: its name, the check's words, the former
/// owner's files where the check asks that owner, and the rule that fails, `None` where each holds.
type Placed = (
    &'static str,
    Unreachable,
    Option<Former>,
    Option<&'static str>,
);

/// The file rules of a check of the exercise `unreachable`, each ahead of the first read. Inside the cut
/// and behind the restore the serving owner's registrant line shows that owner the one holder: its `own`
/// and `holder` are one digest, at its open's volume and incarnation, and that holder is not the former
/// owner's `own`; else `check:registrant`, which stands ahead of `check:one-pair`. The former owner lives,
/// so its record is held to two clauses alone: it holds the former open's start, and no start behind its
/// newest end served; an end under any label and a record with no end pass. Ahead of the cut the serving
/// owner's own line is held the same way and no former owner's file is read. The sibling's arm holds none
/// of it. Each row changes one input of a check that passes and names the rule that then fails with no key
/// read. A check that compared no `own` with its `holder`, that took the former owner's pair for the
/// holder, or that held the line to no incarnation, passes the first three rows of each place; a check
/// that judged the end's label as a takeover's does fails the rows of a fault's end and of no end.
#[test]
fn an_unreachable_check_holds_the_serving_owner_to_the_one_holder_and_judges_no_label_of_a_former_end()
 {
    let end =
        |label: &str| format!("end volume=vol-0a incarnation=7 at_us=120 exit=9 label={label}\n");
    let served_again = concat!(
        "start volume=vol-0a incarnation=8 at_us=130 pid=42 started=9 command=/bin/owner run\n",
        "status volume=vol-0a incarnation=8 at_us=140 phase=Serving\n",
    );
    // The former owner held at its last open; the owner that serves holds now.
    let files = |serving: Option<Vec<u8>>, behind: Option<&str>| Former {
        registrants: [registrant_as(7, ['a', 'a', 'a']), serving],
        record: behind.and_then(record_of),
        ..former()
    };
    let holder = || registrant_as(2, ['b', 'b', 'b']);
    let asks = |serving: Option<Vec<u8>>, behind: Option<&str>| {
        let cut = cut_at(Place::Inside, serving.clone());
        (cut, Some(files(serving, behind)))
    };
    let mut rows: Vec<Placed> = Vec::new();
    let mut row = |name, (cut, former): (Unreachable, Option<Former>), failed| {
        rows.push((name, cut, former, failed));
    };
    row("each rule holds", asks(holder(), None), None);
    let registrant = Some("check:registrant");
    let own_is_no_holder = asks(registrant_as(2, ['b', 'b', 'c']), None);
    row("own differs from holder", own_is_no_holder, registrant);
    let former_holds = asks(registrant_as(2, ['b', 'a', 'a']), None);
    row(
        "the holder is the former owner's own",
        former_holds,
        registrant,
    );
    let other_run = asks(registrant_as(3, ['b', 'b', 'b']), None);
    row(
        "a line of another incarnation than its open",
        other_run,
        registrant,
    );
    let unlisted = asks(registrant_as(2, ['b', '-', '-']), None);
    row("a Report that listed no own pair", unlisted, registrant);
    row(
        "a serving line that did not read",
        asks(None, None),
        registrant,
    );
    let one_local = asks(registrant_as(2, ['a', 'b', 'b']), None);
    row(
        "one local pair on both hosts",
        one_local,
        Some("check:one-pair"),
    );
    let (cut, files_of) = asks(holder(), None);
    let unread = files_of.map(|files| Former {
        registrants: [None, holder()],
        ..files
    });
    row(
        "a former line that did not read",
        (cut, unread),
        Some("check:one-pair"),
    );
    row(
        "an end under a fault",
        asks(holder(), Some(&end("fault"))),
        None,
    );
    row(
        "an end under a rerun",
        asks(holder(), Some(&end("rerun"))),
        None,
    );
    row("a record with no end", asks(holder(), Some("")), None);
    let again = format!("{}{served_again}", end("fault"));
    let owner = Some("check:former-owner");
    row(
        "a start behind the end that served",
        asks(holder(), Some(&again)),
        owner,
    );
    let (cut, files_of) = asks(holder(), Some(&end("rerun")));
    let other = files_of.map(|files| Former {
        opens: [opened_in("vol-0a", 6), opened_in("vol-0a", 2)],
        registrants: [registrant_as(6, ['a', 'a', 'a']), holder()],
        ..files
    });
    row(
        "a record with no start of the former open's run",
        (cut, other),
        owner,
    );
    let ahead = |serving: Option<Vec<u8>>| (cut_at(Place::Ahead, serving), None);
    row("ahead: the serving owner holds", ahead(holder()), None);
    row(
        "ahead: own differs from holder",
        ahead(registrant_as(2, ['b', 'b', 'c'])),
        registrant,
    );
    row(
        "ahead: a line of another incarnation",
        ahead(registrant_as(3, ['b', 'b', 'b'])),
        registrant,
    );
    row("ahead: a line that did not read", ahead(None), registrant);
    let (cut, _) = ahead(holder());
    let openless = Unreachable { open: None, ..cut };
    row(
        "ahead: an open file that names no volume",
        (openless, None),
        registrant,
    );
    let sibling = |place| Unreachable {
        control: true,
        former: None,
        ..cut_at(place, registrant_as(3, ['b', 'b', 'c']))
    };
    row(
        "the sibling ahead holds no line",
        (sibling(Place::Ahead), None),
        None,
    );
    row(
        "the sibling behind holds no line",
        (sibling(Place::Behind), None),
        None,
    );
    let reads = [(Read::Miss, 30), (Read::Exact, 70)];
    let mut wrong = Vec::new();
    for (name, cut, former, failed) in &rows {
        // Ahead of the cut and in the sibling's arm the cycle's first owner serves: its open is the fresh one
        // of its first tenure, behind which every key reads exact.
        let (open, reads) = match former {
            Some(_) => ((Opened::Warm, (3, 6)), reads.clone()),
            None => (
                (Opened::Fresh, (1, FIRST_EPOCH)),
                [(Read::Exact, 30), (Read::Exact, 70)],
            ),
        };
        let mut read = 0;
        let beside = Files::Cut(cut, former.as_ref());
        let found = judged(open, Some(open.1), &beside, &mut Vec::new(), 0..2, |n| {
            read += 1;
            reads[usize::from(n)].clone()
        });
        let expected = match failed {
            None => (true, open.0.words().to_owned(), 2),
            Some(rule) => (false, (*rule).to_owned(), 0),
        };
        let found = (found.ok, found.reason_code, read);
        if found != expected {
            wrong.push((name, found, expected));
        }
    }
    assert!(wrong.is_empty(), "(row, found, expected): {wrong:#?}");
    // The place alone moves the two rules: a takeover's check of the same files keeps its own.
    let above = (Opened::Warm, (3, 6));
    let taken = |former: &Former| {
        let beside = Files::Takeover(former);
        let found = judged(above, Some(above.1), &beside, &mut Vec::new(), 0..2, |n| {
            reads[usize::from(n)].clone()
        });
        found.reason_code
    };
    assert_eq!(
        taken(&files(holder(), Some(&end("fault")))),
        "check:former-owner"
    );
    assert_eq!(
        taken(&files(registrant_as(3, ['b', 'b', 'b']), None)),
        "check:one-pair"
    );
    assert_eq!(
        taken(&files(registrant_as(2, ['b', 'b', 'c']), None)),
        "opened warm"
    );
}

/// The former owner's answers count by the kind the client gave each GET's end: an object, whole, in part
/// or past the GET's caps, is a hit; a miss is a miss; another status of the owner is a refusal; and a GET
/// that the client's wait or its session's end decided, or that was never sent, is silence. A hit alone
/// fails a check that passed, with `check:former-hit`: a former owner that answers a miss, a refusal or
/// nothing passes, and a check that failed another rule keeps that rule's fact. A check that asked the
/// former owner nothing, or that took a hit for an answer like the others, passes the second row.
#[test]
fn a_former_owner_s_hit_fails_the_check_and_its_miss_its_refusal_and_its_silence_pass() {
    let one = |kind: fn(&mut OutcomeCounts) -> &mut u64| {
        let mut counts = OutcomeCounts::default();
        *kind(&mut counts) = 1;
        Answers::of(&counts, 0)
    };
    let kinds: [(&str, Answers, [u32; 4]); 9] = [
        ("complete", one(|counts| &mut counts.complete), [1, 0, 0, 0]),
        (
            "incomplete",
            one(|counts| &mut counts.incomplete),
            [1, 0, 0, 0],
        ),
        (
            "cancelled past its caps",
            one(|counts| &mut counts.cancelled),
            [1, 0, 0, 0],
        ),
        ("missing", one(|counts| &mut counts.missing), [0, 1, 0, 0]),
        ("pressure", one(|counts| &mut counts.pressure), [0, 0, 1, 0]),
        ("failed", one(|counts| &mut counts.failed), [0, 0, 1, 0]),
        (
            "timed out",
            one(|counts| &mut counts.timed_out),
            [0, 0, 0, 1],
        ),
        (
            "session ended",
            one(|counts| &mut counts.session_ended),
            [0, 0, 0, 1],
        ),
        (
            "three never sent",
            Answers::of(&OutcomeCounts::default(), 3),
            [0, 0, 0, 3],
        ),
    ];
    let passed = Checked {
        ok: true,
        open: Some("warm"),
        reason_code: "opened warm".to_owned(),
        first_hit_us: Some(70),
    };
    for (kind, answers, [hit, miss, refused, silent]) in kinds {
        let counted = Answers {
            hit,
            miss,
            refused,
            silent,
        };
        assert_eq!(answers, counted, "{kind}");
        let judged = answers.judged(passed.clone());
        let expected = match hit {
            0 => passed.clone(),
            _ => Checked::failed(Some("warm"), "former-hit", Some(70)),
        };
        assert_eq!(judged, expected, "{kind}");
    }
    let bytes = Checked::failed(Some("warm"), "bytes", Some(40));
    let hit = one(|counts| &mut counts.complete);
    assert_eq!(hit.judged(bytes.clone()), bytes);
}

/// A check that asks the former owner reads through the pair's other owner alone, whatever the order of
/// the two addresses, and a takeover's check and a check that asks nobody walk every owner they are given.
/// A walk that kept the former owner would read through an owner whose session still opens, as that of a
/// former owner that lives can, and hold the serving owner's open line to the wrong session.
#[test]
fn a_check_that_asks_the_former_owner_reads_through_the_other_owner_alone() {
    let (first, second) = (Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(10, 0, 0, 2));
    let owners = [(first, 'a'), (second, 'b')];
    let asks = cut_at(Place::Behind, None);
    let files = former();
    assert_eq!(
        Files::Cut(&asks, Some(&files)).serving(&owners),
        [(second, 'b')]
    );
    let second_was = Unreachable {
        former: Some(second),
        ..asks.clone()
    };
    assert_eq!(
        Files::Cut(&second_was, Some(&files)).serving(&owners),
        [(first, 'a')]
    );
    let ahead = cut_at(Place::Ahead, None);
    assert_eq!(Files::Cut(&ahead, None).serving(&owners), owners);
    assert_eq!(Files::Takeover(&files).serving(&owners), owners);
    assert_eq!(Files::Alone.serving(&owners[..1]), owners[..1]);
}

/// Over the simulated owner a GET of each filled key ends as a hit and a GET of each key that no fill wrote
/// as a miss, each counted once, and the hits fail a check that passed where the misses pass it: `asked`
/// sends one GET a key and reads the client's own count of their ends.
#[test]
fn an_owner_that_holds_the_filled_keys_answers_each_as_a_hit_and_one_that_holds_none_as_a_miss() {
    over_the_simulated_owner(1, |client, pump| {
        let filled = load_of(0, 3);
        let waits = (SIM_WAIT_US, 0);
        assert_eq!(
            loaded(client, pump, &filled, waits, || false, |_, _| ()),
            Ok(Ended::Written)
        );
        let hits = asked(client, pump, &filled, SIM_WAIT_US);
        let three = |hit, miss| Answers {
            hit,
            miss,
            refused: 0,
            silent: 0,
        };
        assert_eq!(hits, three(3, 0));
        // The client's count holds every GET of its life, so the keys behind the filled ones add to it.
        let both = asked(client, pump, &load_of(3, 3), SIM_WAIT_US);
        assert_eq!(both, three(3, 3));
        let passed = Checked {
            ok: true,
            open: Some("warm"),
            reason_code: "opened warm".to_owned(),
            first_hit_us: None,
        };
        let failed = Checked {
            ok: false,
            reason_code: "check:former-hit".to_owned(),
            ..passed.clone()
        };
        assert_eq!(hits.judged(passed.clone()), failed);
        assert_eq!(three(0, 3).judged(passed.clone()), passed);
    });
}

/// A check of the exercise `unreachable` writes its `UNREACHABLE` line ahead of the `RESULT` line, in the
/// same write, and keeps the `WITHDRAWAL` line behind it where the former owner's record was carried; the
/// result keeps its six members. The line's object holds the place, the arm, the former owner's answers by
/// kind, the two carried registrant lines as their text, and the withdrawal's label with the time of its
/// status line, 115, where the end's line reads 120. A record that holds no label reads `none`, also one
/// whose tenure withdrew and has not ended, since the record's reader returns a label ahead of an end
/// alone; a check with no record, no former owner and no answers reads `null` for each. A check that put
/// the line behind the result, or that gave the end's time for the withdrawal's, writes other bytes.
#[test]
fn the_unreachable_line_stands_ahead_of_the_result_s_and_names_the_withdrawal_with_its_time() {
    let withdrew = concat!(
        "status volume=vol-0a incarnation=7 at_us=115 phase=Withdrawn withdrawal=Conflict\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=3 label=rerun\n",
    );
    let serving = registrant_as(2, ['b', 'b', 'b']);
    let files = |behind: &str| Former {
        registrants: [registrant_as(7, ['a', 'a', 'a']), serving.clone()],
        record: record_of(behind),
        ..former()
    };
    let cut = cut_at(Place::Inside, serving.clone());
    let answers = Answers {
        hit: 0,
        miss: 2,
        refused: 0,
        silent: 1,
    };
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    let lines = format!(
        "\"registrants\":{{\"former\":\"registrant volume=vol-0a incarnation=7 local={a} own={a} holder={a}\",\
         \"serving\":\"registrant volume=vol-0a incarnation=2 local={b} own={b} holder={b}\"}}"
    );
    let asked = "\"former\":{\"hit\":0,\"miss\":2,\"refused\":0,\"silent\":1}";
    let inside = format!(
        "{{\"arm\":\"event\",{asked},\"place\":\"inside\",{lines},\
         \"withdrawal\":{{\"at_us\":115,\"label\":\"Conflict\"}}}}"
    );
    let labelled = files(withdrew);
    let line = cut.line(Some(&answers), Some(&labelled));
    assert_eq!(line.to_string(), inside);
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
    printed(&mut out, &passed, Some("Conflict"), Some(&line))
        .expect("a writer that takes the lines");
    let written = format!("\nUNREACHABLE {inside}\n{result}\nWITHDRAWAL Conflict\n");
    assert_eq!(String::from_utf8(out).expect("text"), written);
    let none = |behind: &str| {
        let line = cut.line(Some(&answers), Some(&files(behind)));
        line["withdrawal"].clone()
    };
    assert_eq!(
        none("end volume=vol-0a incarnation=7 at_us=120 exit=9 label=fault\n"),
        "none"
    );
    let unended =
        "status volume=vol-0a incarnation=7 at_us=115 phase=Withdrawn withdrawal=RecordedHolder\n";
    assert_eq!(none(unended), "none");
    let recordless = Former {
        record: None,
        ..files("")
    };
    assert!(cut.line(Some(&answers), Some(&recordless))["withdrawal"].is_null());
    let ahead = cut_at(Place::Ahead, serving.clone());
    let ahead = ahead.line(None, None).to_string();
    let lone = format!(
        "\"registrants\":{{\"former\":null,\
         \"serving\":\"registrant volume=vol-0a incarnation=2 local={b} own={b} holder={b}\"}}"
    );
    let expected = format!(
        "{{\"arm\":\"event\",\"former\":null,\"place\":\"ahead\",{lines},\"withdrawal\":null}}",
        lines = lone
    );
    assert_eq!(ahead, expected);
    let sibling = Unreachable {
        control: true,
        former: None,
        registrant: Some(b"registrant volume=vol-0a\n".to_vec()),
        ..cut_at(Place::Behind, None)
    };
    let expected = "{\"arm\":\"control\",\"former\":null,\"place\":\"behind\",\
                    \"registrants\":{\"former\":null,\"serving\":null},\"withdrawal\":null}";
    assert_eq!(sibling.line(None, None).to_string(), expected);
}

/// A pump over the simulated owner that turns the client alone: the owner takes no turn and answers nothing,
/// as an owner that has ended answers a client whose session still stands.
struct Unanswered<'p, 'o, 's, 'a, 'r, 'n>(&'p mut Simulated<'o, 's, 'a, 'r, 'n>);

impl<'m> Pump<'m, LinkEnd<'m>> for Unanswered<'_, '_, '_, '_, '_, '_> {
    fn now_us(&self) -> u64 {
        self.0.turn * TURN_US
    }

    fn turn(&mut self, client: &mut Client<'m, LinkEnd<'m>>) {
        let _ = client.poll(self.0.turn * TURN_US);
        self.0.turn += 1;
    }

    fn idle(&mut self, quiet_us: u64) {
        self.0.turn += quiet_us / TURN_US;
    }
}

/// A load of GETs counts each GET by what the owner answered, and tells its first hit and its first other
/// end. The simulated owner holds keys 3 and 4, which a fill wrote, and key 9 as an object that carries
/// metadata, which it refuses to a GET under a metadata cap of 0. Five GETs of the filled keys are five hits:
/// the load calls its first hit's hook once, behind its first GET and ahead of its second, and reads no
/// clock. One GET of key 9 is one refusal, and the load reads its clock there, once. One GET that the owner
/// never answers ends at the client's wait and is one unanswered GET. The `LOAD` line states the three counts
/// with that reading. A load that counted no hit, that took a refusal for silence or that counted no GET
/// which its owner never answered writes other counts: the case compares the three together.
#[test]
fn a_load_counts_a_hit_a_refused_and_an_unanswered_get_and_tells_its_first_hit_and_its_first_other_end()
 {
    let refused = object(9, 7, 20_000);
    simulated_over(1, &[(key(9), 1, &refused)], |mut client, pump| {
        let filled = load_of(3, 2);
        let waits = (SIM_WAIT_US, 0);
        assert_eq!(
            loaded(&mut client, pump, &filled, waits, || false, |_, _| ()),
            Ok(Ended::Written)
        );
        // The load is asked to stop ahead of the GET behind its `gets`th.
        let stops_behind = |gets: u32| {
            let read = std::cell::Cell::new(0);
            move || read.replace(read.get() + 1) == gets
        };
        let (asks, hooked, clocked) = (
            std::cell::Cell::new(0),
            std::cell::Cell::new(None),
            std::cell::Cell::new(0),
        );
        let stop = stops_behind(5);
        let asked = || {
            asks.set(asks.get() + 1);
            stop()
        };
        let hooks = (
            || assert_eq!(hooked.replace(Some(asks.get())), None, "one first hit"),
            || {
                clocked.set(clocked.get() + 1);
                Some(41)
            },
        );
        let hits = got(&mut client, pump, &filled, SIM_WAIT_US, asked, hooks);
        let counted = |hit, refused, silent| Answers {
            hit,
            miss: 0,
            refused,
            silent,
        };
        let first = Got {
            answers: counted(5, 0, 0),
            first_not_hit_us: None,
        };
        assert_eq!(hits, first);
        assert_eq!(
            (hooked.get(), clocked.get()),
            (Some(1), 0),
            "the hook ran behind the first GET and ahead of the second reading of the stop"
        );
        let clock = || {
            clocked.set(clocked.get() + 1);
            Some(41)
        };
        let other = (|| panic!("the first hit stands ahead"), clock);
        let one = got(
            &mut client,
            pump,
            &load_of(9, 1),
            SIM_WAIT_US,
            stops_behind(1),
            other,
        );
        let silent = got(
            &mut client,
            &mut Unanswered(pump),
            &filled,
            1_000,
            stops_behind(1),
            (|| panic!("the first hit stands ahead"), || Some(77)),
        );
        let read = (hits.answers, one, silent.answers, clocked.get());
        let second = Got {
            answers: counted(5, 1, 0),
            first_not_hit_us: Some(41),
        };
        assert_eq!(read, (counted(5, 0, 0), second, counted(5, 1, 1), 1));
        let line = "\nLOAD {\"first_not_hit_us\":77,\"hit\":5,\"miss\":0,\"refused\":1,\"unanswered\":1}\n";
        assert_eq!(load_line(&silent), line);
        drop(client.close(pump.now_us()));
    });
}

/// The words of a load: its first key is stated and is not 0, since a check reads from key 0 and a load
/// reads keys that no check reads, and it takes no count of passes, since it runs until it is asked to
/// stop; each refusal is by the word's name. A load from key 0 would hold its GETs on keys that the check
/// of its cycle reads through the other owner.
#[test]
fn a_load_s_first_key_is_stated_above_the_keys_a_check_reads_and_it_takes_no_count_of_passes() {
    let words = |first: Option<&'static str>, passes: Option<&'static str>| {
        move |name: &str| {
            let value = match name {
                "KESTRIKE_EXERCISE_KEYS" => Some("2"),
                "KESTRIKE_EXERCISE_BYTES" => Some("20000"),
                "KESTRIKE_EXERCISE_GENERATION" => Some("7"),
                "KESTRIKE_EXERCISE_FIRST_KEY" => first,
                "KESTRIKE_EXERCISE_PASSES" => passes,
                _ => None,
            };
            value.map(str::to_owned)
        }
    };
    assert_eq!(read_gets(&words(Some("3"), None)), Ok(load_of(3, 2)));
    let unset = "KESTRIKE_EXERCISE_FIRST_KEY is not set: `load` reads keys that no `check` reads";
    let zero = "KESTRIKE_EXERCISE_FIRST_KEY=0: `load` reads keys that no `check` reads, and a check reads \
                from key 0";
    let passes = "KESTRIKE_EXERCISE_PASSES=1: `load` runs until it is asked to stop";
    let unread = "KESTRIKE_EXERCISE_FIRST_KEY=x is no whole number up to 255";
    let refused = [
        (None, None, unset),
        (Some("0"), None, zero),
        (Some("3"), Some("1"), passes),
        (Some("x"), None, unread),
    ];
    for (first, count, line) in refused {
        assert_eq!(read_gets(&words(first, count)), Err(line.to_owned()));
    }
}

/// The line that the cell holds a load on is `INSTANT load` behind a line feed, written and flushed in
/// one call, and a writer that refuses it gives its error to the caller, which keeps it for the case's
/// lines: the load goes on.
#[test]
fn the_instant_line_of_a_load_is_one_tagged_line_and_a_refused_write_is_an_error() {
    let mut out = Vec::new();
    instant(&mut out).expect("a writer that takes the line");
    assert_eq!(out, b"\nINSTANT load\n");
    let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
    assert!(instant(&mut full.expect("the full device")).is_err());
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
    let (binary, config) = (word("KESTRIKE_OWNER_BINARY"), word("KESTRIKE_OWNER_CONFIG"));
    let (bind, state) = (word("KESTRIKE_OWNER_BIND"), word("KESTRIKE_OWNER_STATE"));
    // Ahead of every act on the host: the configuration loads, and its state directory is the stated one.
    one_directory(std::path::Path::new(&config), std::path::Path::new(&state))
        .unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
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
        eprintln!("observe: default-build status 2 and nothing on standard output");
    }
    // The stated directory is the bind's own where its mappings file is absent ahead of `start` and
    // stands behind it; the file's absence behind the release is then a change that the case saw.
    assert!(absent(), "a mappings file stands ahead of `start`");
    let start = [&["start", "--config", &config, "--"][..], &bind[..]].concat();
    let (status, out) = ran(&binary, &start);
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
    eprintln!("owner supervised and serving: {serving}");
    let since = Instant::now();
    if kill {
        std::thread::sleep(serve / 2);
        let (status, note) = ran(&binary, &["kill", "--config", &config]);
        assert_eq!(status, Some(0), "kill: {note}");
        let (status, restart) = ran(&binary, &["supervised-restart", "--config", &config]);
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
    let (status, out) = ran(&binary, &["stop", "--config", &config]);
    assert_eq!(status, Some(0), "stop: {out}");
    // The release names the volume of the readiness line, so the bind tool holds its record to it.
    let volume = (serving.split(' ')).find_map(|word| word.strip_prefix("volume="));
    let volume = volume.expect("the readiness line names its volume");
    let release = ["--release", "--state-dir", &state, "--volume", volume];
    let (status, out) = ran(bind[0], &release);
    assert_eq!(status, Some(0), "the release: {out}");
    assert!(released(&out), "the release's verdict: {out}");
    assert!(absent(), "the release left the mappings file");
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

/// The owner's hold of a takeover's cycle where `KESTRIKE_HOLD_SECONDS` is unset, in seconds: the deadline
/// and the grace of the standby's case in the profile, so the owner's binding stands through a standby's
/// case that the lane still runs.
const HOLD_SECONDS: u64 = 2_700;

/// Which owner host of a takeover's cycle a case runs on.
#[derive(Clone, Copy)]
enum Side {
    /// The cycle's owner: it serves its time, its unit is held and its processes are killed, and behind
    /// its hold time it releases its volume.
    Owner,
    /// The standby: it waits, is nominated, serves its time, stops and releases its volume.
    Standby,
}

/// One owner host's part of the step `successor`, as the module's text states it for the two cases of
/// the profile `owner-standby-takeover`.
fn succeeded(side: Side) {
    let word = |name: &str| {
        std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the module docs"))
    };
    let seconds = |name: &str, unset: u64| {
        let read = std::env::var(name).map_or(unset, |text| text.parse().unwrap());
        Duration::from_secs(read)
    };
    let (binary, config) = (word("KESTRIKE_OWNER_BINARY"), word("KESTRIKE_OWNER_CONFIG"));
    let (bind, state) = (word("KESTRIKE_OWNER_BIND"), word("KESTRIKE_OWNER_STATE"));
    let serve = seconds("KESTRIKE_SERVE_SECONDS", 600);
    let bind: Vec<&str> = bind.split(' ').collect();
    let unit = unit_of(&config).unwrap_or_else(|| panic!("{config} names no unit"));
    let mappings = std::path::Path::new(&state).join(crate::bind::MAPPINGS_NAME);
    let absent = || matches!(mappings.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound);
    assert!(absent(), "a mappings file stands ahead of `start`");
    let start = [&["start", "--config", &config, "--"][..], &bind[..]].concat();
    let (status, out) = ran(&binary, &start);
    assert_eq!(status, Some(0), "start: {out}");
    assert!(
        mappings.symlink_metadata().is_ok(),
        "the bind wrote no mappings file in the stated directory"
    );
    eprintln!(
        "observe: {}",
        bound(&out).expect("start printed the bind's status 0")
    );
    match side {
        Side::Owner => {
            let serving = serving(&out).expect("start printed the child that serves");
            eprintln!("owner supervised and serving: {serving}");
            std::thread::sleep(serve);
            // The hold stands ahead of the kill, so the service manager starts no process of the unit
            // behind it.
            let (status, out) = ran("systemctl", &["mask", "--runtime", &unit]);
            assert_eq!(status, Some(0), "the mask of {unit}: {out}");
            let (status, out) = ran("systemctl", &["kill", "--signal=SIGKILL", &unit]);
            // A signal was sent from here on: a failure releases nothing, and the host is restored as
            // the profile's text says.
            assert_eq!(status, Some(0), "the kill of {unit}: {out}");
            let show = ["show", "--property=ActiveState", "--value", unit.as_str()];
            let since = Instant::now();
            let ended = loop {
                let (status, state) = ran("systemctl", &show);
                assert_eq!(status, Some(0), "the state of {unit}: {state}");
                let state = state.trim_end().to_owned();
                if state == "failed" || state == "inactive" {
                    break state;
                }
                assert!(
                    since.elapsed() < Duration::from_secs(60),
                    "{unit} reads {state} a minute behind its kill"
                );
                std::thread::sleep(Duration::from_millis(250));
            };
            eprintln!("owner killed and its unit held stopped: unit={unit} state={ended}");
            // The unit stays masked: the mask is the running boot's, and the release below is the
            // case's last act on the host.
            std::thread::sleep(seconds("KESTRIKE_HOLD_SECONDS", HOLD_SECONDS));
        }
        Side::Standby => {
            let waits = waiting(&out).expect("start printed a child that waits");
            eprintln!("standby supervised and waiting: {waits}");
            let (status, out) = ran(&binary, &["nominate", "--config", &config]);
            assert_eq!(status, Some(0), "nominate: {out}");
            let nominated = out
                .lines()
                .find(|line| line.starts_with("nominate volume="));
            eprintln!(
                "observe: {}",
                nominated.expect("nominate printed the child that serves")
            );
            std::thread::sleep(serve);
            let (status, out) = ran(&binary, &["stop", "--config", &config]);
            assert_eq!(status, Some(0), "stop: {out}");
        }
    }
    let (status, out) = ran(bind[0], &["--release", "--state-dir", &state]);
    assert_eq!(status, Some(0), "the release: {out}");
    assert!(absent(), "the release left the mappings file");
    eprintln!("observe: release status 0 and no mappings file");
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

/// The owner's hold covers the standby's whole case, and the owner's own case fits its deadline. The
/// numbers are the manifest's, read from the two cases' lines of `scripts/hardware-profiles.json`: the
/// standby's case may run its deadline of 2,400 s and its grace of 300 s, and the owner's case serves
/// 600 s and holds inside its deadline of 3,600 s. A hold of 1,800 s, under which the owner's case
/// released its binding while the lane could still run the standby's, fails the first comparison, and
/// one of an hour the second.
#[test]
fn the_owner_s_hold_of_a_takeover_covers_the_standby_s_case_and_fits_the_owner_s_deadline() {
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
    assert_eq!((standby, owner), ((2_400, 300), (3_600, 300)));
    assert!(
        HOLD_SECONDS >= standby.0 + standby.1,
        "the hold covers the standby's case"
    );
    assert!(
        600 + HOLD_SECONDS <= owner.0,
        "the serve time and the hold fit the deadline"
    );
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
