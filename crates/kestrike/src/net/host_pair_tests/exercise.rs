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
//!      [KESTRIKE_FORMER_RECORD=FILE] [KESTRIKE_NOMINATED_LINE=FILE KESTRIKE_FORMER_SHARD_LINE=FILE \
//!       KESTRIKE_FORMER_PEER=OWNER-ADDRESS]] \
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
//! - `KESTRIKE_NOMINATED_LINE`, where set, states that the former owner ran at the nomination: it is the
//!   carried copy of the standby's `nominate` line, and `KESTRIKE_FORMER_SHARD_LINE` that of the line
//!   `shard` printed on the former owner's host. Under it the former owner's record is required, and
//!   `KESTRIKE_FORMER_PEER`, the one of the two addresses of `KESTRIKE_PEER` that is the former
//!   owner's, as the section on the takeover states for its third form.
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
//! host, and the words of part 1 have run under no service manager. Part 1 has a second, orderly form,
//! in which the case and its word send no signal of their own, which the paragraph behind the three
//! parts states, and the step a third form that stops
//! nothing, which the paragraph behind that one states.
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
//! The orderly form of part 1 is the owner's case of the profile `owner-standby-takeover-orderly`, for a
//! pair of hosts on which the exercise sends no owner a signal of its own: the unit's stop is the
//! service manager's `SIGTERM` and, behind the unit's stop timeout, its `SIGKILL`, and a stop that the
//! manager ended so gives no proof, is not counted, and holds the host for a boot.
//! `kestrike-owner stop-proven --config FILE` stops the
//! unit by its own stop and ends at 0 only with the proof of an orderly end: the child that the word
//! held ahead of its request as the newest of the supervisor's record, with no end and a process that
//! runs, is the record's newest still and shows its end as an exit at status 0, and the unit reads as
//! loaded, under the
//! invocation that the word read ahead of its request, as inactive with the result `success` and a main
//! process that exited by its own code at status 0 with a stamp of that exit, and the kernel shows the
//! unit's control group, which the word saw at its path with a process in it ahead of its request, as
//! empty or gone. Ahead of its stop request the word names the unit under
//! `multi-user.target` for the running boot (`systemctl add-wants --runtime`): the service manager
//! unloads a stopped unit that no loaded unit names, and its results with it, and the proof would then
//! read a unit loaded anew. The link lies under `/run` and enables the unit for the running boot alone:
//! the request starts nothing, and nothing stands for a later boot. No
//! case removes it; a later start of that target's wants would start a unit that is stopped and not
//! masked. The case holds the proof's line to the child of its serving line, ahead of the mask. Then
//! `systemctl mask --runtime kestrike-owner@<i>.service` holds
//! the unit down, and one read more holds it `masked` and `inactive` with no process in the group the
//! proof names, and holds the supervisor's record to the proof's child as its newest, ended at exit 0.
//! The proof stands
//! ahead of the mask, since a masked unit does not read as loaded. The service manager starts no process
//! of a unit behind a stop that was asked for, so nothing starts the unit between the two; the kill form
//! masks first, since behind a kill the unit's `Restart=always` starts the next supervisor. A later
//! child that started in between ends the case at the read behind the mask, with no readiness line; a
//! supervisor that started and ended there with no child writes no line, and that read does not see
//! it. A stop with no
//! proof is no event of the exercise: the cycle is not counted, the host is held and it owes a boot.
//! Parts 2 and 3 are the same in both forms, and so is the premise of the nomination: the former owner's
//! processes have ended and its unit is held down, ahead of `nominate` and through the cycle's release.
//! The exercise's client, which neither profile starts, is started with both owners as peers. An
//! orderly cycle shows nothing of a client behind an
//! owner that died, and its time to the first hit is a figure of an orderly change and of no abrupt one.
//! It carries no former record: that record's newest end is the stopped child's, with the label
//! `stopped`, which `check:former-owner` does not take.
//!
//! A third form of the step stops nothing, in the two cases of the profile
//! `owner-standby-takeover-unstopped`. The owner's case prints
//! `owner serves and nothing was stopped: unit=U start volume=V incarnation=N serving_us=T` and sends no
//! signal of its own and asks its unit nothing while the standby's case runs
//! `nominate --config FILE --former-runs`
//! beside it. The standby's case has one waiting point, behind its readiness line and ahead of its one
//! `nominate`. Where `KESTRIKE_NOMINATE_MINUTE` names a minute of UTC in the form `2026-12-31T18:40Z`,
//! the case prints `standby waits for its minute: seconds=S`, waits until that minute begins, prints
//! `nominate called: second=T`, the second of UTC at the call, and runs `nominate`: in that wait its
//! caller reads that the former owner's child still serves with no end, that both bindings stand and
//! that the client's load writes. Where the word is unset or holds no character the case does not
//! wait, and every line reads as with no such word. A value in another form is refused by the word's
//! name ahead of every act. Where the minute's last second has passed at the waiting point, or the
//! minute begins more than 600 s behind the readiness line, the case runs no `nominate`: it prints
//! `nominate skipped: the minute has passed` or
//! `nominate skipped: the minute begins more than 600 s behind the readiness line`, stops its unit,
//! releases its binding and fails, and the cycle is not met.
//! The former owner reads the end of its attach entry at its next view of the records and
//! withdraws. The owner's case reads its own supervisor's record: at the first look that shows the
//! serving child withdrawn or ended it runs `kestrike-owner shard --config FILE` and prints its line
//! behind `observe:`, and fails where that record names another owner than its host; it then holds that
//! child's end, an exit under `rerun` or `deposed` with a withdrawal label, and prints
//! `observe: end volume=V incarnation=N label=L` and `observe: withdrawal=W`. At the end of its hold it
//! looks for a child at work, holds behind that look that no later child of its host served, and stops
//! the unit with `stop-proven`, whose proof it prints, and releases. The look stands ahead of the stop
//! because the word refuses a stop where the record's newest child does not run, as between two
//! children of the supervisor: the case reads its record a quarter of a second apart, for 30 s at the
//! most, until the newest child has no end and its process runs, and prints
//! `observe: child at work ahead of the stop: volume=V incarnation=N looked_ms=M`. Where none comes it
//! runs no `stop-proven`, prints
//! `stop skipped: no child of the unit ran with no end inside 30000 ms: unit=U state=S, not asked to stop, and its binding stands`
//! and fails: the cycle is not met, and the host is held until its next boot. That stop is the unit's
//! own, the manager's `SIGTERM` as in the orderly form,
//! and it ends the child the supervisor started behind the withdrawal, which
//! parks or waits as a standby and, with no IOMMU, holds the mark of the boot until then.
//! A cycle of this form counts where `check` passes under `KESTRIKE_NOMINATED_LINE`, the carried copy of
//! the standby's `nominate` line, which states the form. The former owner's record is then required
//! (`check:former-owner`: no record, one that does not read, a newest end under another label, a
//! withdrawal with no label, a later child that served), and `check:store-order` holds that line and
//! `KESTRIKE_FORMER_SHARD_LINE`, the carried copy of the former host's `shard` line, to the store's
//! counter: the former line's `owner=` is its `host=` and the `H` of `witness=G.H.E`, and its `version=`
//! and the report's `ended=` each stand below `owned=`. Between `version=` and `ended=` the rule holds
//! no order: both are reads between the end's write and the takeover's, one on each host, and the store
//! orders neither against the other. Both are versions of reads and no commit's own. The former owner's
//! stop of serving is no write of the store, and no command of that owner comes back refused by the
//! device in such a cycle.
//! Under that input `check` reads its keys through the other owner alone and, behind its last read and
//! ahead of its port's stop, sends the former owner one request: a session opened inside 5 s and, where
//! one opened, one GET of key 0 with a wait of 1 s. `check:former-served` fails a check that this owner
//! answered with a hit, a miss, a mismatch or a part of an object. A refusal and silence pass, behind a
//! session that opened as with none: the answer to a handshake serves no request. The line
//! `FORMER {...}`, behind the result's in the same write, keeps each end apart with the session's
//! state, and says in words where a session opened and no request was served. No listener and the
//! limit are one observation for this client, silence. A child of the former host that waits as a
//! standby turns no session table, and one that parks holds a stopped port: a session can open against
//! one child alone, a tenure that withdrew and has not ended, which ends once it reads its successor.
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
//! seconds behind the reading of the standby host's boot clock taken ahead of its write, and whether or
//! not the standby's owner took the witness file in what that write left of them, and then the
//! fence's mark, behind two listings stated from
//! the standby's configuration, the first 300 s behind the end's return and the second 300 s behind the
//! first's return. In the standby's wait that mark starts the takeover: a witness with no mark starts a takeover
//! that is refused with no write and no device command. So the mark that the lab command
//! wrote started the takeover, or the run cannot tell from its records which of the two the wait took
//! first; what the nomination did is the designation, the witness and the fence. A cycle counts only
//! where the former owner's processes are ended and its unit is held stopped ahead of `nominate` and
//! through the cycle's release, as part 1 does; a cycle of the third form counts by `check` alone, as
//! its paragraph states. No rule of `check` shows the first: a counted cycle of it carries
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
//!   `nominate volume=V incarnation=N serving_us=T witness=G.H.E ended=S1 owned=S2`.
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
//! Three further ignored cases run on the owner host, as root: the cases of the hardware lane's profiles
//! `owner-supervised`, `owner-supervised-sigkill` and `owner-supervised-orderly`. Each drives the lab build of the owner program by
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
//!   word of a run by hand: no profile declares it, and the lane hands a case no `KESTRIKE_` word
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
//! The third case is the orderly restart, in which the case and its words send no signal of their own.
//! Half its time behind its readiness line it
//! runs `stop-proven`, which ends at 0 only with the proof of an orderly end as the section on the
//! takeover states it, and then `start-kept`, which asks for the unit on the binding that stands, with
//! no bind command and no reset, and ends at 0 once a child started behind that end serves. The case
//! prints both words' lines as `observe:` lines behind its reading of them: the proof's line names the
//! volume and the incarnation of the readiness line, which the case holds ahead of `start-kept`, and
//! the restart's line a later child of that volume
//! behind the proof's child, `ended=N`, with a tenure that stands above its `above=` by its numbers,
//! which `start-kept` prints only where the serving child's open line stands at
//! a tenure above the stopped child's. The same-host restart bumps the shard's attempt counter ahead of
//! service whatever ended the earlier incarnation, so the tenure rises with no reset. That start sends the
//! device one Preempt-and-Abort that names the owner's own key as both keys, as each start of an owner on
//! its own host does (step 7 of `failover::restart`), and no Register and no Acquire: an orderly restart
//! is no evidence that nothing was aborted at the device. An end of the owner at status 0 shows of the
//! device that the owner closed its admission, left its driver running for the terminals of its open
//! commands for half a second at the most and then disabled its controller, a stop read from the
//! controller's enable and ready bits (STOP-TAKES-TERMINALS of `host::serve`), with no record of its
//! journal left pending. It does not show that every write the owner sent had completed: a command still
//! out behind that wait ends with the disable, and the next start's ready wait and its preempt are where
//! the code ends such a write (NoPredecessorEffectAfterFB of `failover::restart`). The case prints no
//! second readiness line: a client's side reads the change as another owner boot nonce at a higher
//! tenure, at the same endpoint, and no owner-side line holds that nonce. A stop with no proof ends the
//! case ahead of `start-kept`: it is no event of the exercise, and the host is held and owes a boot. The
//! case shows nothing of a client behind an owner that died, and a time to the first hit taken across it
//! is a figure of an orderly change and of no abrupt one. The client is started with both owners as
//! peers.
//!
//! `start` ends at 0 on a child that serves and on one that waits as a standby. The owner-side cases
//! take their readiness from a `start` line that holds `serving_us=` alone: over a child that waits
//! they end ahead of their readiness line, and so ahead of every kill, since a kill of a waiting child
//! is no kill of an owner.
//!
//! The cases run under a configuration that sets `no_iommu` as under any other. An owner lays the mark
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
//! No run of any of the three cases on a host is recorded. The lab build answers each command line a case sends, and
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
//! one from the `start` on. The third case's end at a stop without the proof, `stop-proven` at status
//! 6, has a branch of its own ahead of the next one: nothing more is started, stopped or released on
//! that host, which is held until its next boot. An end of `stop-proven` at status 1, ahead of its stop
//! request, is restored as one from the `start` on. From its `start` on the volume can be bound and the
//! unit started:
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
//! `owner` printed its readiness line. A third, the last of the list below, runs the owner's part in its
//! orderly form. Each takes `KESTRIKE_OWNER_BINARY`, `KESTRIKE_OWNER_CONFIG`,
//! `KESTRIKE_OWNER_BIND` and `KESTRIKE_OWNER_STATE` of its own host as the cases above do, reads its
//! times and holds its state word to its configuration ahead of its first act on the host as they do,
//! binds inside itself, releases with `--volume` of its own start's line, and prints the bind's and the
//! release's witness lines as they do: the release's behind the tool's one verdict `released`.
//!
//! - The owner's case runs `start`, prints `owner supervised and serving`, serves its time, masks its
//!   unit for the running boot and has the service manager send `SIGKILL` to the unit's control group,
//!   part 1 of the step. Once the unit reads `failed` or `inactive` it prints its readiness line,
//!   `owner killed and its unit held stopped: unit=U state=S`. It then holds the unit masked for
//!   `KESTRIKE_HOLD_SECONDS`, a word of a run by hand as the serve time is, which it read ahead of its
//!   start, and releases the binding.
//!   Where the word is unset the hold is 2,820 s: the deadline and the grace of the standby's case in
//!   the profile and a start margin of 120 s. The hold counts from the readiness line and the standby's
//!   deadline from its own case's start, so no release of the owner's binding stands inside a standby's
//!   case that started inside that margin, and one that starts later can outlast the hold by what it
//!   started late. No case reads when the standby's case started: the lane's record holds the owner
//!   case's readiness event and the standby case's start, and whether that start stood inside the
//!   margin is read there. The serve time, the wait for the unit's state and that hold end inside the
//!   owner's own deadline. It runs no `stop`,
//!   since no process of the unit is left, and no unmask: the mask ends with the running boot.
//! - The standby's case runs `start`, which must name a child that waits (`standby_us`), prints
//!   `standby supervised and waiting`, runs `nominate` and prints its report line as
//!   `observe: nominate volume=...`, serves its time, runs `stop` and releases the binding. What
//!   `nominate` writes to standard error, its premise line, its limit line and its line on what starts
//!   the takeover among it, goes to the
//!   case's own.
//! - The owner's case of the orderly form, of the profile `owner-standby-takeover-orderly`, runs `start`,
//!   prints `owner supervised and serving`, serves its time, runs `stop-proven`, holds the proof's line
//!   to the child of its serving line, masks its unit for the
//!   running boot behind the proof, and reads once more that the unit is `masked` and `inactive`, that
//!   the group the proof names holds no process, and that the supervisor's record still ends with the
//!   proof's child at its exit 0. It then prints its readiness line,
//!   `owner stopped in order and its unit held down: unit=U invocation=I result=success stopped=N`,
//!   with the unit, the invocation the proof was held to and the stopped child, so the standby's role
//!   starts behind a proven stop. It holds the unit masked for the hold time as the kill form's case
//!   does, releases the binding, and unmasks nothing. The standby's role of that profile runs the
//!   standby's case above.
//! - The two cases of the profile `owner-standby-takeover-unstopped` run the step's third form, as its
//!   paragraph in the section on the takeover states: the owner's case holds for the hold time from its
//!   readiness line, and the standby's case is the standby's case above with `nominate --former-runs`.
//!
//! The owner's hold is a time and no reading of the standby: it covers the standby's case where that
//! case ends inside it. The kill is sent inside the case, outside the lane's kill custody, and what it
//! leaves on the owner's host is what the section on the takeover states. None of the five cases has
//! run on a host.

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
    /// Under the form of a former owner that ran at the nomination, which `KESTRIKE_NOMINATED_LINE`
    /// states: the carried files of the standby's `nominate` line and of the former host's `shard` line,
    /// each `None` for a file that did not read. `None` where no input states the form.
    ran: Option<[Option<Vec<u8>>; 2]>,
    /// Under that form, the former owner's station, which `check` takes from `KESTRIKE_FORMER_PEER`.
    peer: Option<(Ipv4Addr, u16)>,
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
            ran: file("KESTRIKE_NOMINATED_LINE")
                .map(|nominated| [nominated, file("KESTRIKE_FORMER_SHARD_LINE").flatten()]),
            peer: None,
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
        let ran = |run: &crate::bind::supervise::Run| {
            run.start.volume.as_str() == was.0 && run.start.incarnation.get() == was.1
        };
        if !crate::bind::supervise::runs(record).iter().any(ran) {
            return Some("former-owner");
        }
        let reading = crate::bind::supervise::read(record);
        let label = reading.end.map(|end| end.label);
        let stood_down = matches!(
            label,
            Some(EndLabel::Known(Some(Exit::Deposed | Exit::Rerun)))
        );
        (!stood_down || reading.served).then_some("former-owner")
    }

    /// The line `check` prints behind its result where it was given the former owner's record: the
    /// withdrawal label that the record's reader returns for that owner, or `none`. `None` where no input
    /// names a record.
    fn withdrawal(&self) -> Option<String> {
        let reading = crate::bind::supervise::read(self.record.as_deref()?);
        let label = reading.withdrawal;
        Some(label.map_or_else(|| "none".to_owned(), |label| format!("{label:?}")))
    }

    /// The fact of the first rule that fails under the form of a former owner that ran at the nomination,
    /// behind the rules of [`Former::fact`]: the former owner's record is required, with a withdrawal
    /// label of its newest end, and the two carried lines show the store's order ([`store_ordered`]).
    /// `None` where each holds, and for a check of another form.
    fn ran_fact(&self) -> Option<&'static str> {
        let [nominated, shard] = self.ran.as_ref()?;
        let withdrew = |record: &Vec<u8>| crate::bind::supervise::read(record).withdrawal.is_some();
        if !self.record.as_ref().is_some_and(withdrew) {
            return Some("former-owner");
        }
        let lines = nominated.as_deref().zip(shard.as_deref());
        let ordered = lines.and_then(|(nominated, shard)| store_ordered(nominated, shard));
        ordered.is_none().then_some("store-order")
    }
}

/// Whether the store's counter orders the former owner ahead of the takeover's write, by two carried
/// lines: `nominated`, the standby's report line `nominate ... witness=G.H.E ended=S1 owned=S2`, and
/// `shard`, the line `shard version=S owner=O attempts=E host=H0` that the former host read behind its
/// withdrawal, each alone on its line or behind `observe: `. It holds where the former host's record
/// named that host owner (`O` is `H0`), that host is the `H` of the witness, and `S` and `S1` each stand
/// below `S2`: the takeover's write lies above `S1` and at or below `S2`, and at `S` the record still
/// named the former host. `S` and `S1` are versions of reads on two hosts, both between the end's write
/// and the takeover's, and the store orders neither read against the other: the rule holds no order
/// between them. `None` where a line or a word is absent or is no number, `ended=none` among them.
fn store_ordered(nominated: &[u8], shard: &[u8]) -> Option<()> {
    fn words<'f>(file: &'f [u8], tag: &str) -> Option<impl Fn(&str) -> Option<&'f str>> {
        let mut lines = std::str::from_utf8(file).ok()?.lines();
        let line = lines.find_map(|line| {
            let line = line.strip_prefix("observe: ").unwrap_or(line);
            line.starts_with(tag).then_some(line)
        })?;
        Some(move |key: &str| line.split(' ').find_map(|word| word.strip_prefix(key)))
    }
    let (nominated, shard) = (words(nominated, "nominate ")?, words(shard, "shard ")?);
    let number = |word: Option<&str>| word?.parse::<u64>().ok();
    let named = number(nominated("witness=")?.split('.').nth(1))?;
    let (ended, owned) = (number(nominated("ended="))?, number(nominated("owned="))?);
    let (owner, host) = (number(shard("owner="))?, number(shard("host="))?);
    let version = number(shard("version="))?;
    (owner == host && host == named && version < owned && ended < owned).then_some(())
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
        _ => former.and_then(|former| former.fact(opened, tenure).or_else(|| former.ran_fact())),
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
    let mut owners: Vec<_> = (peers().into_iter())
        .map(|owner| (owner, OWNER_PORT))
        .collect();
    assert!(
        matches!(owners.len(), 1 | 2),
        "KESTRIKE_PEER names one owner, or the two owner hosts of a pair"
    );
    let mut former = Former::stated();
    // Under the form of a former owner that ran, the keys are read through the other owner alone.
    if let Some(former) = former.as_mut().filter(|former| former.ran.is_some()) {
        let hop = |peer| stations(&mappings, CLIENT_PORT, &[peer]).map(|_| peer);
        let hop = |peer| {
            hop(peer).map_err(|_| "KESTRIKE_FORMER_PEER names no recorded next hop".to_owned())
        };
        let peer = former_peer(&word, &mut owners).and_then(hop);
        former.peer = Some(peer.unwrap_or_else(|refused| panic!("{refused}; see the module docs")));
    }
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
    let asked = kept.iter().position(|line| line.starts_with("FORMER "));
    let asked = asked.map(|at| kept.remove(at));
    for line in &kept {
        eprintln!("{line}");
    }
    if let Some(found) = &found {
        let withdrawal = former.as_ref().and_then(Former::withdrawal);
        // One write holds the result's line, the withdrawal's and the former owner's.
        let mut lines = Vec::new();
        printed(&mut lines, found, withdrawal.as_deref()).expect("a write to memory");
        lines.extend(
            asked
                .iter()
                .flat_map(|asked| format!("\n{asked}\n").into_bytes()),
        );
        let mut out = std::io::stdout();
        (out.write_all(&lines).and_then(|()| out.flush()))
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
    // Under the form of a former owner that ran: the one request to that owner alone, behind the last
    // read and with the result kept, ahead of the port's stop.
    let (found, port) = match former.and_then(|former| former.peer) {
        Some(peer) => kept_ahead(result, found.clone(), || {
            let (local, station) = stations(mappings, CLIENT_PORT, &[peer])
                .expect("the former owner's station, as the case read it ahead of the bring-up");
            let burst = over(port, (local, &station), pools, registration);
            let releases = Releases::new(4, &mut EngineBudget::new(1 << 24)).unwrap();
            let (asked, burst) = asked_alone(who, (view, &releases), burst, &mut pump, load);
            kept.push(format!("FORMER {}", former_line(&asked)));
            (former_judged(asked.0, found), burst.into_port())
        }),
        None => (found, port),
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

/// The limit of the opening of the session that a check of the form with no stop asks of the former
/// owner alone, in microseconds.
const FORMER_OPEN_US: u64 = 5_000_000;
/// The wait of the one GET that such a check sends the former owner, in microseconds.
const FORMER_WAIT_US: u64 = 1_000_000;
/// What the `FORMER` line says of a session that opened with no answer to the GET behind it.
const HANDSHAKE: &str = "the former host answered a handshake and served no request";

/// The object of the `FORMER` line, for the one request to the former owner alone: the GET's `end`
/// (`hit`, `miss`, `mismatch`, `part`, `refused` or `silent`), the owner's `status` for a refusal, the
/// session's state (`opened`, or `opening` or `failed` at the limit), and [`HANDSHAKE`] where a session
/// opened and the GET had a refusal or no answer. No listener and the limit are one observation for
/// this client, silence: its transport has no connect that a host could refuse.
fn former_line((end, status, session): &(&str, Option<String>, &str)) -> String {
    let answered = *session == "opened" && matches!(*end, "refused" | "silent");
    let handshake = answered.then_some(HANDSHAKE);
    let line = json!({
        "asked": "get", "end": end, "status": status, "session": session, "handshake": handshake
    });
    line.to_string()
}

/// `found`, or the failure `check:former-served:<end>` where `found` passed and the former owner
/// answered the one GET with a hit, a miss, a mismatch or a part of an object. A refusal and silence
/// pass, behind a session that opened as with none: the answer to a handshake is the transport's and
/// serves no request. A check that failed another rule keeps that rule's fact.
fn former_judged(end: &str, found: Checked) -> Checked {
    match found.ok && matches!(end, "hit" | "miss" | "mismatch" | "part") {
        true => Checked::failed(
            found.open,
            &format!("former-served:{end}"),
            found.first_hit_us,
        ),
        false => found,
    }
}

/// One GET of key 0 of `load` through `client`, whose session is the former owner's, with a wait of
/// [`FORMER_WAIT_US`]: its end and, for a refusal, the owner's status. An end that the client's own
/// clock or its session's end decided is silence.
fn asked<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    load: &Load,
) -> (&'static str, Option<String>) {
    let now = pump.now_us();
    let Ok(id) = client.get(key(0), 0, BODY_CAP as u32, now, FORMER_WAIT_US) else {
        return ("silent", None);
    };
    let fetched = fetch(client, id, pump);
    let counts = client.fetch_report().outcomes;
    let owner = counts.pressure + counts.failed > 0;
    match fetched.outcome {
        Outcome::Complete if fetched.bytes == object(0, load.generation, load.bytes) => {
            ("hit", None)
        }
        Outcome::Complete => ("mismatch", None),
        Outcome::Missing => ("miss", None),
        _ if counts.incomplete + counts.cancelled > 0 => ("part", None),
        Outcome::Pressure(status) | Outcome::Failed(status) if owner => {
            ("refused", Some(format!("{status:?}")))
        }
        _ => ("silent", None),
    }
}

/// The one request that a check of the form with no stop sends the former owner alone, over `burst`, a
/// burst of the case's port toward that owner: a session opened inside [`FORMER_OPEN_US`], and where
/// one opened [`asked`]. Gives the request's end, the status and the session's state, and the transport
/// back behind the session's close.
fn asked_alone<'m, D: Datagrams<'m>>(
    (principal, key): (u32, [u8; crate::net::KEY_LEN]),
    (view, releases): (&'m PacketPool<'m>, &'m Releases),
    burst: D,
    pump: &mut impl Pump<'m, D>,
    load: &Load,
) -> ((&'static str, Option<String>, &'static str), D) {
    let memory = ClientMemory {
        receive: view,
        releases,
        requests: RequestTable::new(SLOTS, 1, SLOTS),
        sources: Box::default(),
        routes: super::super::client_tests::routes(),
    };
    let mut config = client_config(0);
    config.principal = principal;
    let keys = [KeyEntry {
        principal,
        key: &key,
    }];
    let mut budget = EngineBudget::new(1 << 24);
    let client = Client::initialize(config, memory, burst, &keys, EPOCH, &mut budget);
    let mut client = client.expect("the client that opened the check's session initializes again");
    let opening = pump.now_us();
    client.session(opening);
    while client.state() == SessionState::Opening && pump.now_us() - opening <= FORMER_OPEN_US {
        pump.turn(&mut client);
    }
    let ended = match client.state() {
        SessionState::Active => {
            let (end, status) = asked(&mut client, pump, load);
            (end, status, "opened")
        }
        SessionState::Failed => ("silent", None, "failed"),
        _ => ("silent", None, "opening"),
    };
    (ended, client.close(pump.now_us()).1)
}

/// The former owner's station under the form of a former owner that ran: the one of `owners`, the two
/// that `KESTRIKE_PEER` names, that `word` gives as `KESTRIKE_FORMER_PEER`. It is taken out of `owners`,
/// so that the check reads its keys through the other owner alone. `Err` with the refusal's line, by the
/// input's name, for a word that is unset or names none of two owners.
fn former_peer(
    word: &dyn Fn(&str) -> Option<String>,
    owners: &mut Vec<(Ipv4Addr, u16)>,
) -> Result<(Ipv4Addr, u16), String> {
    let named = word("KESTRIKE_FORMER_PEER").and_then(|peer| peer.parse::<Ipv4Addr>().ok());
    let at = named.and_then(|named| owners.iter().position(|owner| owner.0 == named));
    let at = at.filter(|_| owners.len() == 2);
    let refused = "KESTRIKE_FORMER_PEER names one of the two owners of KESTRIKE_PEER";
    at.map(|at| owners.remove(at))
        .ok_or_else(|| refused.to_owned())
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
        ran: None,
        peer: None,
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
/// than the former owner's, a serving 4.4 behind a former 3.8, two tenures an owner prints, passes, and
/// a check that compared the two members each by itself fails it.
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

/// A takeover's `check` under the form of a former owner that ran at the nomination, which
/// `KESTRIKE_NOMINATED_LINE` states. The former owner's record is required: each row of `unread` fails at
/// `check:former-owner`, where a check that took the form for the kill form's passes with no record and
/// one that asked no label passes the bare withdrawal. The two carried lines are held to the store's
/// order ([`store_ordered`]): each row of `unordered` fails at `check:store-order`, where a check that
/// read the two words for their presence passes the rows of their order, and one that held the former
/// line to no host the rows of its hosts. A check of the kill form, which states no such form, reads as
/// before.
#[test]
fn a_check_of_a_former_owner_that_ran_holds_its_record_and_the_store_s_order_of_the_two_lines() {
    let above = (Opened::Warm, (3, 6));
    let found = |former: &Former| {
        let found = judged(
            above,
            Some(above.1),
            Some(former),
            &mut vec![],
            0..0,
            |_| panic!(),
        );
        (found.ok, found.reason_code)
    };
    let head = "status volume=vol-0a incarnation=7 at_us=115 phase=Withdrawn";
    let end =
        |label: &str| format!("end volume=vol-0a incarnation=7 at_us=120 exit=3 label={label}\n");
    let stood = format!("{head} withdrawal=RecordedHolder\n{}", end("rerun"));
    let served = "start volume=vol-0a incarnation=8 at_us=130 pid=42 started=9 command=owner run\n\
                  status volume=vol-0a incarnation=8 at_us=140 phase=Serving\n";
    let (line, read) = (
        "witness=3.1.4 ended=5 owned=7",
        "version=5 owner=1 attempts=4 host=1",
    );
    let carried = |head: &str, words: &str| Some(format!("{head} {words}\n").into_bytes());
    let ran = |record: Option<Vec<u8>>, line: Option<&str>, read: Option<&str>| Former {
        record,
        ran: Some([
            line.and_then(|line| {
                carried("nominate volume=vol-0b incarnation=2 serving_us=9", line)
            }),
            read.and_then(|read| carried("observe: shard", read)),
        ]),
        ..former()
    };
    let passes = (true, above.0.words().to_owned());
    assert_eq!(
        found(&ran(record_of(&stood), Some(line), Some(read))),
        passes
    );
    let unread = [
        None,
        Some(Vec::new()),
        record_of(&format!(
            "{head} withdrawal=RecordedHolder\n{}",
            end("stopped")
        )),
        record_of(&format!("{head}\n{}", end("rerun"))),
        record_of(&format!("{stood}{served}")),
    ];
    for (row, record) in unread.into_iter().enumerate() {
        let failed = found(&ran(record, Some(line), Some(read)));
        assert_eq!(failed, (false, "check:former-owner".to_owned()), "{row}");
    }
    let unordered = [
        (None, Some(read)),
        (Some("witness=3.1.4 owned=7"), Some(read)),
        (Some("witness=3.1.4 ended=5"), Some(read)),
        (Some("witness=3.1.4 ended=none owned=7"), Some(read)),
        (Some("witness=3.1.4 ended=7 owned=7"), Some(read)),
        (Some("witness=3.1.4 ended=8 owned=7"), Some(read)),
        (Some(line), Some("version=5 owner=4 attempts=5 host=1")),
        (Some(line), Some("version=5 owner=2 attempts=4 host=2")),
        (Some(line), Some("version=7 owner=1 attempts=4 host=1")),
        (Some(line), Some("version=five owner=1 attempts=4 host=1")),
        (Some(line), None),
    ];
    for (line, read) in unordered {
        let failed = found(&ran(record_of(&stood), line, read));
        assert_eq!(
            failed,
            (false, "check:store-order".to_owned()),
            "{line:?} {read:?}"
        );
    }
    assert_eq!(found(&former()), passes);
}

/// The one request to the former owner alone. Over the module's simulated owner `asked` reads key 0 as
/// a hit where the owner holds the load's bytes, as a mismatch where it holds other bytes and as a miss
/// where it holds none. The verdict fails a check that passed, with the end in its fact, for a hit, a
/// miss, a mismatch and a part, and passes a refusal and silence, behind a session that opened as with
/// none; a check that failed another rule keeps that rule's fact. A verdict that failed a hit alone
/// passes the rows of the miss, the mismatch and the part, and one that failed an opened session
/// fails the rows of the refusal and of the silence behind one. The line says in words what a session
/// that opened with no answer shows, and nothing of it otherwise. `former_peer` takes the former owner
/// out of the two owners, and refuses a word that is unset, one that names neither, and a check of one
/// owner.
#[test]
fn the_one_request_to_the_former_owner_fails_a_check_that_this_owner_answered_and_no_other() {
    let load = load_of(0, 1);
    let bytes = object(0, load.generation, load.bytes);
    let held = [
        (Some(&bytes[..]), "hit"),
        (Some(&bytes[..9]), "mismatch"),
        (None, "miss"),
    ];
    for (stored, end) in held {
        let objects: Vec<_> = stored.iter().map(|bytes| (key(0), 0, *bytes)).collect();
        simulated_over(1, &objects, |mut client, pump| {
            assert_eq!(asked(&mut client, pump, &load), (end, None));
            drop(client.close(pump.now_us()));
        });
    }
    let passed = judged(
        (Opened::Warm, (3, 6)),
        Some((3, 6)),
        None,
        &mut vec![],
        0..0,
        |_| panic!(),
    );
    for end in ["hit", "miss", "mismatch", "part"] {
        let failed = Checked::failed(passed.open, &format!("former-served:{end}"), None);
        assert_eq!(former_judged(end, passed.clone()), failed);
    }
    let other = Checked::failed(passed.open, "miss", None);
    assert_eq!(former_judged("hit", other.clone()), other);
    let refused = Some("Contended".to_owned());
    let ends = [
        ("refused", refused, "opened"),
        ("silent", None, "opened"),
        ("silent", None, "failed"),
    ];
    for (at, ended) in ends.into_iter().enumerate() {
        assert_eq!(former_judged(ended.0, passed.clone()), passed);
        let line: Value = serde_json::from_str(&former_line(&ended)).expect("an object");
        let handshake = (at < 2).then_some(HANDSHAKE);
        let (end, status, session) = ended;
        let members = json!({
            "asked": "get", "end": end, "status": status, "session": session, "handshake": handshake
        });
        assert_eq!(line, members);
    }
    let pair = [1, 2].map(|last| (Ipv4Addr::new(10, 0, 0, last), OWNER_PORT));
    let word = |value: Option<&'static str>| move |_: &str| value.map(str::to_owned);
    let mut two = pair.to_vec();
    assert_eq!(former_peer(&word(Some("10.0.0.1")), &mut two), Ok(pair[0]));
    assert_eq!(two, pair[1..]);
    let rows = [
        (None, &pair[..]),
        (Some("10.0.0.9"), &pair[..]),
        (Some("10.0.0.1"), &pair[..1]),
    ];
    for (value, owners) in rows {
        assert!(
            former_peer(&word(value), &mut owners.to_vec()).is_err(),
            "{value:?}"
        );
    }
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
        Some(&former),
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

/// The proof's line where it names the child that the readiness line allows, without its line feed: the
/// one line of `out`, the standard output of `stop-proven`, that opens with that word, where it holds
/// the volume and the incarnation of `serving`, the readiness line, each as a whole word. The child that
/// the stop ended is then the one that served; a proof of a later child of that volume, as one started
/// behind a served child that died in its serve time, is none of it.
fn proven<'o>(serving: &str, out: &'o str) -> Option<&'o str> {
    let named = |key: &str| (serving.split_whitespace()).find_map(|word| word.strip_prefix(key));
    let volume = format!("volume={}", named("volume=")?);
    let child = format!("incarnation={}", named("incarnation=")?);
    let proof = opening_with(out, "stop-proven")?;
    let holds = |word: &str| proof.split(' ').any(|held| held == word);
    (holds(&volume) && holds(&child)).then_some(proof)
}

/// The word behind `key` in `line`, a line of words with one space between two.
fn word_of<'l>(line: &'l str, key: &str) -> Option<&'l str> {
    line.split(' ').find_map(|word| word.strip_prefix(key))
}

/// The restart's line where it is of a later child than the one of `proof`, a proof's line
/// ([`proven`]), at a tenure above that child's, without its line feed. It is the one line of
/// `restart`, the standard output of `start-kept`, that opens with that word. It holds the proof's
/// volume as a whole word and names the proof's child as the one that had ended, `ended=N`: the tenure
/// it stands above is then that child's and no other's. Its incarnation is greater than the proof's as
/// a number, and its `tenure=G.A` stands above its `above=G.A`, each read as two numbers and compared
/// by the first and then the second, as `start-kept` compares them.
fn one_stop<'o>(proof: &str, restart: &'o str) -> Option<&'o str> {
    let restart = opening_with(restart, "start-kept")?;
    let volume = format!("volume={}", word_of(proof, "volume=")?);
    let stopped = word_of(proof, "incarnation=")?;
    let pair = |key: &str| {
        let (g, a) = word_of(restart, key)?.split_once('.')?;
        Some((g.parse::<u64>().ok()?, a.parse::<u32>().ok()?))
    };
    let later = word_of(restart, "incarnation=")?.parse::<u64>().ok()? > stopped.parse().ok()?;
    let one = restart.split(' ').any(|word| word == volume)
        && word_of(restart, "ended=") == Some(stopped);
    (one && later && pair("tenure=")? > pair("above=")?).then_some(restart)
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

/// What one of the three owner-side cases does beside the start, the serve time, the stop and the release.
#[derive(Clone, Copy)]
enum Beside {
    /// Ahead of the start, it runs the default build that this word of the environment names, which
    /// must refuse.
    Refusal(&'static str),
    /// Half its serve time behind the readiness line, it kills the serving child and reads the restart.
    Kill,
    /// Half its serve time behind the readiness line, it stops the unit with the proof of an orderly end
    /// and starts it again on the binding that stands.
    Stop,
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

/// The owner side of an exercise on the owner host, as the module's text states it for the three cases:
/// the lab build's `start`, the serve time, the unit's stop and the release of the binding, with the act
/// that `beside` names.
fn supervised(beside: Beside) {
    let (refusing, kill) = match beside {
        Beside::Refusal(word) => (Some(word), false),
        Beside::Kill => (None, true),
        Beside::Stop => (None, false),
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
    if matches!(beside, Beside::Stop) {
        std::thread::sleep(serve / 2);
        let (status, proof) = ran(&binary, &["stop-proven", "--config", &config]);
        // A stop with no proof is no event of the exercise: nothing is started behind it, and the host
        // is held until its next boot, as the profile's text says.
        assert_eq!(status, Some(0), "stop-proven gave no proof: {proof}");
        // Ahead of the start: a proof of another child than the one that served starts nothing.
        let Some(proof) = proven(serving, &proof) else {
            panic!("the proof names the child of the readiness line: {proof}");
        };
        let (status, restart) = ran(&binary, &["start-kept", "--config", &config]);
        assert_eq!(status, Some(0), "start-kept: {restart}; the proof: {proof}");
        let Some(restart) = one_stop(proof, &restart) else {
            panic!(
                "the restart names a later child than the proof's, behind that child's end and at a \
                 tenure above it: {proof}\n{restart}"
            );
        };
        eprintln!("observe: {proof}");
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

/// The owner side of the profile `owner-supervised-orderly` (the module's text states the inputs and the
/// lines).
#[test]
#[ignore = "needs the owner host of a lab pair: root, the supervisor's unit installed, the owner's volume and ENI unbound once scripts/bind-holders.sh showed no process holds the volume, and the KESTRIKE_OWNER_* values of the module's text"]
fn the_supervised_owner_restarts_behind_a_proven_stop_and_releases_its_volume() {
    supervised(Beside::Stop);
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

/// The word that names the minute of the one nomination in the form with no stop.
const NOMINATE_MINUTE: &str = "KESTRIKE_NOMINATE_MINUTE";

/// The most seconds the standby's case of the form with no stop waits at its waiting point, from its
/// readiness line to the first second of the minute that [`NOMINATE_MINUTE`] names.
const NOMINATE_WAIT_SECONDS: u64 = 600;

/// The second of UTC at the call, counted from 1 January 1970, by the host's clock.
fn utc_second() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs())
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
    let number = |digits: std::ops::Range<usize>| text[digits].parse::<u64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute) = (number(11..13)?, number(14..16)?);
    let leap = u64::from(year % 4 == 0 && (year % 100 != 0 || year % 400 == 0));
    let months = [31, 28 + leap, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let ahead = months.get(..usize::try_from(month).ok()?.checked_sub(1)?)?;
    let held = (1..=*months.get(ahead.len())?).contains(&day);
    // The days from 1 January 1970 to the year's first day: 365 a year and one for each leap year.
    let years = 365 * (year.checked_sub(1970)?) + (year - 1969) / 4 - (year - 1901) / 100
        + (year - 1601) / 400;
    let days = years + ahead.iter().sum::<u64>() + day - 1;
    (held && hour < 24 && minute < 60).then_some(days * 86_400 + hour * 3_600 + minute * 60)
}

/// The first second of the minute that [`NOMINATE_MINUTE`] names, as `word` gives it; `None` where the
/// word is unset or holds no character, under which the case has no waiting point.
///
/// # Errors
///
/// The refusal's line, by the word's name, for a value in any other form than the word's one.
fn nominate_minute(word: &dyn Fn(&str) -> Option<String>) -> Result<Option<u64>, String> {
    let Some(text) = word(NOMINATE_MINUTE).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    let refused =
        || format!("{NOMINATE_MINUTE}={text} is no minute of UTC in the form 2026-12-31T18:40Z");
    minute_of(&text).map(Some).ok_or_else(refused)
}

/// The seconds the standby's case of the form with no stop waits at its waiting point, behind its
/// readiness line and ahead of its one `nominate`, for `minute`, a minute's first second: the seconds
/// from `now`, the second of UTC at the call, to that second, and 0 inside the minute.
///
/// # Errors
///
/// The line of a nomination that is skipped, for a cycle that is not met: the minute's last second has
/// passed, or the minute begins more than [`NOMINATE_WAIT_SECONDS`] behind the readiness line.
fn nominate_wait(minute: u64, now: u64) -> Result<u64, String> {
    match minute.saturating_sub(now) {
        _ if now > minute + 59 => Err("nominate skipped: the minute has passed".to_owned()),
        ahead if ahead > NOMINATE_WAIT_SECONDS => Err(format!(
            "nominate skipped: the minute begins more than {NOMINATE_WAIT_SECONDS} s behind the \
             readiness line"
        )),
        ahead => Ok(ahead),
    }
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
    Ok("observe: release status 0 with the verdict released and no mappings file")
}

/// Which owner host of a takeover's cycle a case runs on.
#[derive(Clone, Copy)]
enum Side {
    /// The cycle's owner: it serves its time, its unit is held and its processes are killed, and behind
    /// its hold time it releases its volume.
    Owner,
    /// The standby: it waits, is nominated, serves its time, stops and releases its volume.
    Standby,
    /// The cycle's owner in the orderly form: it serves its time, its unit is stopped with the proof of
    /// an orderly end and held down, and behind its hold time it releases its volume.
    Stopped,
    /// The cycle's owner in the form with no stop: it serves, nothing of its host is stopped ahead of
    /// the nomination, it holds its own child's withdrawal and end, and behind its hold time its unit
    /// is stopped in order and it releases its volume.
    Runs,
    /// The standby beside an owner that runs: as [`Side::Standby`], with the nomination's second premise.
    Beside,
}

/// One owner host's part of the step `successor`, as the module's text states it for the cases of the
/// profiles `owner-standby-takeover` and `owner-standby-takeover-orderly`.
fn succeeded(side: Side) {
    // Ahead of every act on the host: the two times read as numbers, each refused by its word's name,
    // and the owner's hold for the owner's side of the three forms, the kill's, the orderly one's and
    // the one with no stop. The standby's side reads no hold.
    let serve = Duration::from_secs(serve_seconds());
    let hold = matches!(side, Side::Owner | Side::Stopped | Side::Runs).then(|| {
        let hold = hold_seconds(&word);
        Duration::from_secs(hold.unwrap_or_else(|refused| panic!("{refused}; see the module docs")))
    });
    let word = |name: &str| {
        std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the module docs"))
    };
    let (binary, config) = (word("KESTRIKE_OWNER_BINARY"), word("KESTRIKE_OWNER_CONFIG"));
    let (bind, state) = (word("KESTRIKE_OWNER_BIND"), word("KESTRIKE_OWNER_STATE"));
    // The configuration loads, and its state directory is the stated one.
    one_directory(std::path::Path::new(&config), std::path::Path::new(&state))
        .unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    // The minute of the form with no stop: a value in another form is refused ahead of every act.
    let minute = matches!(side, Side::Beside).then(|| nominate_minute(&self::word));
    let minute = minute.and_then(|minute| minute.unwrap_or_else(|refused| panic!("{refused}")));
    let mut unmet = None;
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
    // The line of the role's own child, whose volume the release names.
    let child = match side {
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
                    since.elapsed() < Duration::from_secs(UNIT_STATE_SECONDS),
                    "{unit} reads {state} a minute behind its kill"
                );
                std::thread::sleep(Duration::from_millis(250));
            };
            eprintln!("owner killed and its unit held stopped: unit={unit} state={ended}");
            // The unit stays masked: the mask is the running boot's, and the release below is the
            // case's last act on the host.
            std::thread::sleep(hold.expect("the owner's hold, read ahead of the start"));
            serving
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
            waits
        }
        Side::Stopped => {
            let serving = serving(&out).expect("start printed the child that serves");
            eprintln!("owner supervised and serving: {serving}");
            std::thread::sleep(serve);
            let stopped = stopped_in_order(&binary, &config, &unit, serving, &state);
            eprintln!("{stopped}");
            // The unit stays masked, as in the kill form: the mask is the running boot's.
            std::thread::sleep(hold.expect("the owner's hold, read ahead of the start"));
            serving
        }
        Side::Runs => {
            let serving = serving(&out).expect("start printed the child that serves");
            let hold = hold.expect("the owner's hold, read ahead of the start");
            let host = [
                binary.as_str(),
                config.as_str(),
                unit.as_str(),
                state.as_str(),
            ];
            stood_down_beside(host, serving, hold);
            serving
        }
        Side::Beside => {
            let waits = waiting(&out).expect("start printed a child that waits");
            eprintln!("standby supervised and waiting: {waits}");
            // The waiting point: with a minute given, the case waits for it ahead of its one nominate,
            // and runs none where the minute has passed or lies beyond the limit.
            unmet = minute.and_then(|minute| match nominate_wait(minute, utc_second()) {
                Ok(seconds) => {
                    eprintln!("standby waits for its minute: seconds={seconds}");
                    std::thread::sleep(Duration::from_secs(seconds));
                    eprintln!("nominate called: second={}", utc_second());
                    None
                }
                Err(skipped) => Some(skipped),
            });
            if let Some(skipped) = &unmet {
                eprintln!("{skipped}");
            } else {
                let nominate = ["nominate", "--config", &config, "--former-runs"];
                let (status, out) = ran(&binary, &nominate);
                assert_eq!(status, Some(0), "nominate: {out}");
                let nominated = opening_with(&out, "nominate");
                eprintln!(
                    "observe: {}",
                    nominated.expect("nominate printed the child that serves")
                );
                std::thread::sleep(serve);
            }
            let (status, out) = ran(&binary, &["stop", "--config", &config]);
            assert_eq!(status, Some(0), "stop: {out}");
            waits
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
    eprintln!("{}", witness.unwrap_or_else(|failed| panic!("{failed}")));
    // A nomination that was skipped ends the case behind its stop and its release: the cycle is not met.
    if let Some(skipped) = unmet {
        panic!(
            "{skipped}: the cycle is not met, and the standby's unit is stopped and its binding \
             released"
        );
    }
}

/// The owner's side of the profile `owner-standby-takeover` (the module's text states the inputs and the
/// lines).
#[test]
#[ignore = "needs the owner host of a lab pair of two owner hosts: root, the supervisor's unit installed, the owner's volume and ENI unbound once scripts/bind-holders.sh showed no process holds the volume, the KESTRIKE_OWNER_* values of the module's text and the deployment owner's abrupt-death evidence"]
fn the_owner_of_a_takeover_serves_is_killed_with_its_unit_held_and_releases_its_volume() {
    succeeded(Side::Owner);
}

/// The standby's side of the profiles `owner-standby-takeover` and `owner-standby-takeover-orderly`
/// (the module's text states the inputs and the lines): behind an owner that was killed in the first,
/// and behind one that was stopped in order in the second.
#[test]
#[ignore = "needs the standby host of a lab pair of two owner hosts: root, the supervisor's unit installed, the standby's volume and ENI unbound once scripts/bind-holders.sh showed no process holds the volume, the KESTRIKE_OWNER_* values of the module's text, and the pair's owner ended and its unit held stopped"]
fn the_standby_of_a_takeover_waits_is_nominated_serves_and_releases_its_volume() {
    succeeded(Side::Standby);
}

/// Whether a unit is held down behind its mask, by one read more: `shown`, the unit's `LoadState` and
/// `ActiveState` as the service manager prints the two properties, reads `masked` and `inactive`, and
/// `events`, the read of the kernel's `cgroup.events` of the control group that the proof names, shows
/// no process, by its line `populated 0`, or no such group. The proof's word read that group with a
/// process in it ahead of its stop request, so a group that is not found is one that was removed. A
/// mask that ended at status 0 and left the unit `loaded` holds nothing down.
///
/// # Errors
///
/// What was read, for a unit that is not masked or that a start reached between its proof and its mask,
/// and the property that did not read, for a read that printed no value of it.
fn held_down(shown: &str, events: std::io::Result<String>) -> Result<(), String> {
    let read = |key: &str| {
        let read = shown.lines().find_map(|line| line.strip_prefix(key));
        let named = key.trim_end_matches('=');
        (read.filter(|read| !read.is_empty()))
            .ok_or_else(|| format!("the unit's {named} did not read behind its mask"))
    };
    let (load, state) = (read("LoadState=")?, read("ActiveState=")?);
    if load != "masked" {
        return Err(format!("the unit reads {load} behind its mask, not masked"));
    }
    if state != "inactive" {
        return Err(format!("the unit reads {state} behind its mask"));
    }
    match events {
        Ok(events) if events.lines().any(|line| line == "populated 0") => Ok(()),
        Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err("the unit's control group holds a process behind its mask".to_owned()),
        Err(error) => Err(format!("the events of the unit's control group: {error}")),
    }
}

/// Whether `runs`, the children of the supervisor's record as read behind the mask, end with the child
/// of `proof`, a proof's line ([`proven`]), at its exit 0. A child that started behind the proof shows
/// in the record with its `start` line, whether it has ended by the read or not; a supervisor that
/// started and ended there with no child writes no line, and this read does not see it.
///
/// # Errors
///
/// The record's newest child, for one that is not the proof's or does not end at exit 0.
fn ended_last(runs: &[crate::bind::supervise::Run], proof: &str) -> Result<(), String> {
    use crate::bind::supervise::Waited;
    let newest = runs
        .last()
        .ok_or("the supervisor's record shows no child behind the mask")?;
    let (volume, child) = (newest.start.volume.as_str(), newest.start.incarnation.get());
    let same = word_of(proof, "volume=") == Some(volume)
        && word_of(proof, "incarnation=") == Some(child.to_string().as_str());
    match &newest.end {
        Some(end) if same && matches!(end.waited, Waited::Exit(0)) => Ok(()),
        end => {
            let end = end
                .as_ref()
                .map_or("no end".to_owned(), |end| end.waited.to_string());
            Err(format!(
                "the record's newest child behind the mask is incarnation {child} of {volume} with {end}"
            ))
        }
    }
}

/// Part 1 of the step `successor` in its orderly form, on the owner's host: the stop of `unit` with the
/// proof of an orderly end of the child that `serving`, the readiness line of the start, names
/// ([`proven`]), the mask behind the proof, and one read more behind the mask, of the unit, of its group
/// and of the supervisor's record in `state`. Returns the owner's readiness line, which names the proof.
///
/// The proof stands ahead of the mask, since a masked unit does not read as loaded and the proof holds
/// the unit to its own invocation. The service manager starts no process of a unit behind a stop that
/// was asked for, so nothing starts the unit between the two; the kill form masks first, since behind a
/// kill the unit's `Restart=always` starts the next supervisor. A later child that started between the
/// two all the same is read behind the mask, in the record ([`ended_last`]) where it has ended by then
/// and in the unit as well where it runs ([`held_down`]), and ends the case with no readiness line, so
/// the standby's role does not start.
fn stopped_in_order(binary: &str, config: &str, unit: &str, serving: &str, state: &str) -> String {
    let (status, out) = ran(binary, &["stop-proven", "--config", config]);
    // A stop with no proof is no event of the exercise: the host is held until its next boot.
    assert_eq!(status, Some(0), "stop-proven gave no proof: {out}");
    // Ahead of the mask and the readiness line: a proof of another child than the one that served, as
    // one started behind a served child that died, lets no standby start.
    let Some(proof) = proven(serving, &out) else {
        panic!("the proof names the child of the readiness line: {out}");
    };
    let named = |key: &str| word_of(proof, key);
    let (invocation, child) = (named("invocation="), named("incarnation="));
    let (invocation, child) = invocation
        .zip(child)
        .expect("the proof names its unit's invocation");
    let group = named("group=").expect("the proof names the unit's control group");
    let (status, out) = ran("systemctl", &["mask", "--runtime", unit]);
    assert_eq!(status, Some(0), "the mask of {unit}: {out}");
    let show = ["show", "--property=LoadState,ActiveState", unit];
    let (status, shown) = ran("systemctl", &show);
    assert_eq!(status, Some(0), "the state of {unit}: {shown}");
    let events = std::fs::read_to_string(format!("/sys/fs/cgroup{group}/cgroup.events"));
    held_down(&shown, events).unwrap_or_else(|slipped| panic!("{unit}: {slipped}"));
    let runs = crate::bind::supervise::recorded(std::path::Path::new(state));
    let runs =
        runs.unwrap_or_else(|error| panic!("the supervisor's record behind the mask: {error}"));
    ended_last(&runs, proof).unwrap_or_else(|slipped| panic!("{unit}: {slipped}"));
    format!(
        "owner stopped in order and its unit held down: unit={unit} invocation={invocation} \
         result=success stopped={child}"
    )
}

/// The owner's side of the profile `owner-standby-takeover-orderly` (the module's text states the inputs
/// and the lines).
#[test]
#[ignore = "needs the owner host of a lab pair of two owner hosts: root, the supervisor's unit installed, the owner's volume and ENI unbound once scripts/bind-holders.sh showed no process holds the volume, and the KESTRIKE_OWNER_* values of the module's text"]
fn the_owner_of_a_takeover_serves_is_stopped_in_order_with_its_unit_held_and_releases_its_volume() {
    succeeded(Side::Stopped);
}

/// Whether `run` is the child `(volume, incarnation)`.
fn is_child(run: &crate::bind::supervise::Run, child: (&str, u64)) -> bool {
    (run.start.volume.as_str(), run.start.incarnation.get()) == child
}

/// The words of the end and of the withdrawal label of `child`, a child of `record`, an owner host's
/// supervisor record, once that child stood down beside a nomination; `Ok(None)` while it has no end.
/// `Err` by name for an end that is no standing down: one by a signal, an exit under another label than
/// `rerun` or `deposed`, and one whose run the reader gives no withdrawal label, which it gives for the
/// record's newest end alone.
fn stood_down(record: &[u8], child: (&str, u64)) -> Result<Option<[String; 2]>, String> {
    use crate::bind::supervise::{EndLabel, Waited, read, runs};
    use crate::failover::report::Ended as Exit;
    let own = runs(record).into_iter().find(|run| is_child(run, child));
    let Some(end) = own.and_then(|run| run.end) else {
        return Ok(None);
    };
    let label = match (end.waited, &end.label) {
        (Waited::Exit(_), EndLabel::Known(Some(Exit::Rerun))) => "rerun",
        (Waited::Exit(_), EndLabel::Known(Some(Exit::Deposed))) => "deposed",
        (waited, label) => return Err(format!("the serving child ended {waited} under {label:?}")),
    };
    let reading = read(record);
    let newest = (reading.end).is_some_and(|newest| newest.incarnation.get() == child.1);
    let withdrawal = reading.withdrawal.filter(|_| newest);
    let withdrawal =
        withdrawal.ok_or("the record gives the serving child's run no withdrawal label")?;
    let end = format!(
        "end volume={} incarnation={} label={label}",
        child.0, child.1
    );
    Ok(Some([end, format!("withdrawal={withdrawal:?}")]))
}

/// The incarnation of the first child of `record` behind `child` that reached `Serving`, where one did.
fn served_behind(record: &[u8], child: (&str, u64)) -> Option<u64> {
    let runs = crate::bind::supervise::runs(record);
    let mut later = runs.iter().skip_while(|run| !is_child(run, child)).skip(1);
    let served = later.find(|run| run.serving_us.is_some());
    served.map(|run| run.start.incarnation.get())
}

/// The most seconds the owner's side of the form with no stop looks for a child at work ahead of its
/// one `stop-proven`: above the supervisor's backoff at its cap and the bound of a start.
const STOP_LOOK_SECONDS: u64 = 30;

/// The newest child of the supervisor's record where it has no end and `running` reads its process as
/// one that runs, with the milliseconds the looks took: `record` gives the record's bytes at each look,
/// a quarter of a second of `pause` apart, for [`STOP_LOOK_SECONDS`] at the most. `stop-proven` refuses
/// a stop where the record's newest child does not run, as between two children of the supervisor.
///
/// # Errors
///
/// The milliseconds the looks took, where none of them gave such a child.
fn child_at_work(
    record: &dyn Fn() -> Vec<u8>,
    running: &dyn Fn(&crate::bind::supervise::Run) -> bool,
    pause: &dyn Fn(Duration),
) -> Result<(u64, String, u64), u64> {
    let mut looked = 0;
    loop {
        let newest = crate::bind::supervise::runs(&record()).pop();
        if let Some(run) = newest.filter(|run| run.end.is_none() && running(run)) {
            let volume = run.start.volume.as_str().to_owned();
            return Ok((looked, volume, run.start.incarnation.get()));
        }
        if looked >= STOP_LOOK_SECONDS * 1_000 {
            return Err(looked);
        }
        pause(Duration::from_millis(250));
        looked += 250;
    }
}

/// The two reads of the owner's side ahead of its one `stop-proven`, in their order: the look for a
/// child at work ([`child_at_work`]) and, on the record as it reads behind that look, the hold that no
/// child behind `child`, the one that served, reached `Serving` ([`served_behind`]). The error is the
/// incarnation of a later child that served, and `None` where no child was at work inside the bound.
fn ahead_of_the_stop(
    record: &dyn Fn() -> Vec<u8>,
    running: &dyn Fn(&crate::bind::supervise::Run) -> bool,
    pause: &dyn Fn(Duration),
    child: (&str, u64),
) -> Result<(u64, String, u64), Option<u64>> {
    let found = child_at_work(record, running, pause).map_err(|_| None)?;
    served_behind(&record(), child).map_or(Ok(found), |later| Err(Some(later)))
}

/// Whether `line`, the line of the word `shard`, is of a record that names the word's own host owner: its
/// `owner=` equals its `host=`, each present.
fn names_its_host(line: &str) -> bool {
    let named = |key: &str| line.split(' ').find_map(|word| word.strip_prefix(key));
    matches!(named("owner=").zip(named("host=")), Some((owner, host)) if owner == host)
}

/// Part 1 of the step `successor` in its form with no stop, on the owner's host, from the readiness line
/// to the stop at the release, `hold` behind that line; `serving` is the line of the child that serves.
///
/// Nothing of the host is stopped or asked ahead of the nomination. The case reads its own supervisor's
/// record a quarter of a second apart. At the first look that shows the serving child withdrawn or ended
/// it runs `shard`, prints its line as read and fails where the record names another owner than this
/// host; it then holds that child's end ([`stood_down`]) and prints its two lines. At the end of the
/// hold it looks for a child at work and holds behind that look that no later child served
/// ([`ahead_of_the_stop`]), and stops the
/// unit with the proof of an orderly end. Where no child runs with no end inside the look's bound it
/// runs no stop, prints the unit's state and fails with the unit left as it stands. That
/// stop ends the child that the supervisor started behind the withdrawal, which parks or waits as a
/// standby and, on a host with no IOMMU, holds the mark of the boot until then. The proof names that
/// child, which `stop-proven` held as the record's newest with no end and a process that runs, and not
/// the child that served.
fn stood_down_beside([binary, config, unit, state]: [&str; 4], serving: &str, hold: Duration) {
    use crate::bind::supervise::{RECORD_NAME, runs};
    use crate::failover::report::Phase;
    let named = |key: &str| serving.split(' ').find_map(|word| word.strip_prefix(key));
    let child = named("volume=").zip(named("incarnation=").and_then(|n| n.parse().ok()));
    let child: (&str, u64) = child.expect("the start's line names its volume and its incarnation");
    eprintln!("owner serves and nothing was stopped: unit={unit} {serving}");
    let since = Instant::now();
    let record = std::path::Path::new(state).join(RECORD_NAME);
    let record = || std::fs::read(&record).unwrap_or_default();
    let mut read = false;
    let stood = loop {
        let lines = record();
        let gone = |run: &crate::bind::supervise::Run| {
            is_child(run, child) && (run.end.is_some() || run.phase == Some(Phase::Withdrawn))
        };
        if !read && runs(&lines).iter().any(gone) {
            let (status, out) = ran(binary, &["shard", "--config", config]);
            assert_eq!(status, Some(0), "shard behind the withdrawal: {out}");
            let line = opening_with(&out, "shard").expect("shard printed its line");
            eprintln!("observe: {line}");
            let own = names_its_host(line);
            assert!(
                own,
                "the read behind the withdrawal names another owner than this host"
            );
            read = true;
        }
        match stood_down(&lines, child) {
            Ok(Some(stood)) => break stood,
            Ok(None) => {}
            Err(refused) => panic!("{refused}"),
        }
        let inside = since.elapsed() < hold;
        assert!(inside, "the serving child has no end inside the hold");
        std::thread::sleep(Duration::from_millis(250));
    };
    eprintln!("observe: {}\nobserve: {}", stood[0], stood[1]);
    std::thread::sleep(hold.saturating_sub(since.elapsed()));
    // The supervisor can stand between two children here, and the word refuses a stop there: the case
    // looks for a child at work first, and behind the look holds that no later child served.
    let pause = |span: Duration| std::thread::sleep(span);
    match ahead_of_the_stop(&record, &crate::bind::supervise::running, &pause, child) {
        Ok((looked, volume, incarnation)) => eprintln!(
            "observe: child at work ahead of the stop: volume={volume} incarnation={incarnation} \
             looked_ms={looked}"
        ),
        Err(Some(later)) => {
            panic!("a later child of this host served behind the nomination: incarnation {later}")
        }
        Err(None) => {
            let show = ["show", "--property=ActiveState", "--value", unit];
            let (_, state) = ran("systemctl", &show);
            let (state, looked) = (state.trim_end(), STOP_LOOK_SECONDS * 1_000);
            let skipped = format!(
                "stop skipped: no child of the unit ran with no end inside {looked} ms: unit={unit} \
                 state={state}, not asked to stop, and its binding stands"
            );
            eprintln!("{skipped}");
            panic!("{skipped}: the cycle is not met, and the host is held until its next boot");
        }
    }
    let (status, out) = ran(binary, &["stop-proven", "--config", config]);
    // A stop with no proof holds the host until its next boot, as in the orderly forms.
    assert_eq!(status, Some(0), "stop-proven gave no proof: {out}");
    let proof = opening_with(&out, "stop-proven").expect("stop-proven printed its proof");
    eprintln!("observe: {proof}");
}

/// The owner's side of the profile `owner-standby-takeover-unstopped` (the module's text states the
/// inputs and the lines).
#[test]
#[ignore = "needs the owner host of a lab pair of two owner hosts: root, the supervisor's unit installed, the owner's volume and ENI unbound once scripts/bind-holders.sh showed no process holds the volume, and the KESTRIKE_OWNER_* values of the module's text"]
fn the_owner_of_a_takeover_serves_stands_down_by_the_record_with_nothing_stopped_and_releases_its_volume()
 {
    succeeded(Side::Runs);
}

/// The standby's side of the profile `owner-standby-takeover-unstopped` (the module's text states the
/// inputs and the lines).
#[test]
#[ignore = "needs the standby host of a lab pair of two owner hosts: root, the supervisor's unit installed, the standby's volume and ENI unbound once scripts/bind-holders.sh showed no process holds the volume, the KESTRIKE_OWNER_* values of the module's text, and the pair's owner serving with nothing of its host stopped"]
fn the_standby_of_a_takeover_is_nominated_beside_an_owner_that_runs_serves_and_releases_its_volume()
{
    succeeded(Side::Beside);
}

/// Ahead of its one `stop-proven` the owner's side of the form with no stop looks for a child at work:
/// the record's newest child with no end whose process runs. Found at once, the look takes no pause. In
/// a gap between two children of the supervisor it looks on a quarter of a second at a time and names
/// the child that started behind the gap: a case that called `stop-proven` there would meet the word's
/// refusal with its unit at work. A newest child
/// whose process does not run is no child at work, which a look that read the record alone would take.
/// Where none comes, the look ends at its bound of [`STOP_LOOK_SECONDS`], behind 120 pauses. The hold
/// that no later child served is read behind the look: a child that reached `Serving` inside the gap
/// fails the case, which a hold read ahead of the look would pass.
#[test]
fn the_owner_that_runs_looks_for_a_child_at_work_ahead_of_its_stop_and_no_longer_than_its_bound() {
    let served = "start volume=vol-0a incarnation=3 at_us=100 pid=41 started=9 command=owner run\n";
    let ended = format!("{served}end volume=vol-0a incarnation=3 at_us=900 exit=3 label=rerun\n");
    let next = format!(
        "{ended}start volume=vol-0a incarnation=4 at_us=1900 pid=43 started=12 command=owner run\n"
    );
    let pauses = std::cell::Cell::new(0_u32);
    let pause = |span: Duration| {
        assert_eq!(span, Duration::from_millis(250));
        pauses.set(pauses.get() + 1);
    };
    let runs = |_: &crate::bind::supervise::Run| true;
    let at_once = child_at_work(&|| served.as_bytes().to_vec(), &runs, &pause);
    let found = |looked, child| Ok((looked, "vol-0a".to_owned(), child));
    assert_eq!((at_once, pauses.get()), (found(0, 3), 0));
    // The gap: two looks show the ended child as the newest, the third the child behind it.
    let gap = || match pauses.get() {
        0 | 1 => ended.as_bytes().to_vec(),
        _ => next.as_bytes().to_vec(),
    };
    assert_eq!(
        (child_at_work(&gap, &runs, &pause), pauses.get()),
        (found(500, 4), 2)
    );
    for (record, running) in [(&ended, true), (&next, false)] {
        pauses.set(0);
        let never = child_at_work(&|| record.as_bytes().to_vec(), &|_| running, &pause);
        assert_eq!((never, pauses.get()), (Err(30_000), 120), "{record}");
    }
    // The hold stands behind the look: a child that reached service inside the gap fails it.
    let served_in = format!("{next}status volume=vol-0a incarnation=4 at_us=2000 phase=Serving\n");
    pauses.set(0);
    let slipped = || match pauses.get() {
        0 => ended.as_bytes().to_vec(),
        _ => served_in.as_bytes().to_vec(),
    };
    let own = ("vol-0a", 3);
    assert_eq!(
        ahead_of_the_stop(&slipped, &runs, &pause, own),
        Err(Some(4))
    );
    let quiet = ahead_of_the_stop(&|| next.as_bytes().to_vec(), &runs, &pause, own);
    assert_eq!(quiet, Ok((0, "vol-0a".to_owned(), 4)));
    let idle = ahead_of_the_stop(&|| ended.as_bytes().to_vec(), &runs, &pause, own);
    assert_eq!(idle, Err(None));
}

/// The owner's side of the form with no stop holds its own child's end by the record alone:
/// `stood_down` gives nothing while the child that served has no end, and its two lines for an exit
/// under `rerun` or `deposed` behind a withdrawal that carries a label. Each row of `refused` fails by
/// name: an end by a signal and an exit under `stopped`, which a reading that took any end passes; a
/// withdrawal with no label, which one that asked none passes; and a later child's end as the record's
/// newest, whose label the reader gives in this run's place. `served_behind` names a later child that
/// served and none that parks, and `names_its_host` takes a `shard` line whose owner is its host alone.
#[test]
fn the_owner_that_runs_stood_down_only_by_an_exit_under_rerun_or_deposed_with_a_withdrawal_label() {
    let own = ("vol-0a", 7);
    let record = |behind: &str| record_of(behind).expect("a record");
    let head = "status volume=vol-0a incarnation=7 at_us=115 phase=Withdrawn";
    let end = |how: &str| format!("end volume=vol-0a incarnation=7 at_us=120 {how}\n");
    let labeled = |how: &str| format!("{head} withdrawal=RecordedHolder\n{}", end(how));
    assert_eq!(stood_down(&record(&format!("{head}\n")), own), Ok(None));
    for (how, label) in [
        ("exit=3 label=rerun", "rerun"),
        ("exit=5 label=deposed", "deposed"),
    ] {
        let end = format!("end volume=vol-0a incarnation=7 label={label}");
        let lines = [end, "withdrawal=RecordedHolder".to_owned()];
        assert_eq!(
            stood_down(&record(&labeled(how)), own),
            Ok(Some(lines)),
            "{how}"
        );
    }
    let parks = "start volume=vol-0a incarnation=8 at_us=130 pid=42 started=9 command=owner run\n";
    let stood = format!("{}{parks}", labeled("exit=3 label=rerun"));
    let refused = [
        (labeled("signal=9 label=none"), "signal=9"),
        (labeled("exit=0 label=stopped"), "Stopped"),
        (
            format!("{head}\n{}", end("exit=3 label=rerun")),
            "no withdrawal label",
        ),
        (
            format!("{stood}{}", end("exit=3 label=rerun").replace("=7", "=8")),
            "no withdrawal label",
        ),
    ];
    for (behind, named) in refused {
        let refused = stood_down(&record(&behind), own).expect_err(&behind);
        assert!(refused.contains(named), "{refused}");
    }
    assert_eq!(served_behind(&record(&stood), own), None);
    let served = format!("{stood}status volume=vol-0a incarnation=8 at_us=140 phase=Serving\n");
    assert_eq!(served_behind(&record(&served), own), Some(8));
    assert!(names_its_host("shard version=9 owner=1 attempts=4 host=1"));
    assert!(!names_its_host("shard version=9 owner=4 attempts=5 host=1"));
    assert!(!names_its_host("shard version=9 attempts=4 host=1"));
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

/// The owner's hold covers a standby's case that starts inside the start margin, and the owner's own
/// case fits its deadline, in both forms. The numbers are the manifest's, read by profile from the
/// cases' lines of
/// `scripts/hardware-profiles.json`: the standby's case may run its deadline of 2,400 s and its grace of
/// 300 s from its own start, which may stand [`START_MARGIN_SECONDS`] behind the owner's readiness line,
/// where the hold starts; and the owner's case serves 600 s, the serve time's value where its word is
/// unset, waits up to [`UNIT_STATE_SECONDS`] for its unit's state behind the kill and holds, inside its
/// deadline of 3,600 s, which leaves 120 s for its start, its mask, its kill and its release. A hold of
/// 2,700 s, which a standby's case that started a second behind the readiness line could outlast, fails
/// the first comparison, and one of an hour the second. The orderly owner's deadline is the sum of its
/// terms: the serve time, the stop timeout of the supervisor's unit, read from the unit file, inside
/// which a stop can still prove, the hold, and the kill form's reserve of 120 s. A row left at the kill
/// form's 3,600 s, under which the lane would end a case behind a slow stop that proved, masked and
/// bound, fails that comparison, and so does a later change of one term. The orderly standby's row is
/// read from its own profile and held to the kill form's two numbers, which the hold rests on: a read
/// that took the first line that names the standby's case would read the kill profile's row twice. The
/// standby's row of the form with no stop holds the same two numbers, and its deadline holds the most
/// that its case waits at its waiting point, [`NOMINATE_WAIT_SECONDS`], beside the fence's two settle
/// times, the serve time and the kill form's reserve: a wait of 1,200 s would not fit. The owner's row
/// of that form holds its hold, its look for a child at work of [`STOP_LOOK_SECONDS`], the unit's stop
/// timeout and the reserve, and the look stands above the supervisor's backoff at its cap and the
/// bound of a start, 18 s: a look of 10 s could end inside one wait of the supervisor.
#[test]
fn the_owner_s_hold_covers_a_standby_s_case_inside_the_start_margin_and_fits_its_own_deadline() {
    let manifest = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/hardware-profiles.json"
    );
    let manifest = std::fs::read_to_string(manifest).expect("the hardware manifest");
    // A profile's rows: the lines behind the one that opens it, as far as they stand deeper than it.
    let budget = |profile: &str, case: &str| {
        let opens = format!("    \"{profile}\": {{");
        let rows = manifest
            .lines()
            .skip_while(|line| !line.starts_with(&opens));
        let mut rows = rows.skip(1).take_while(|line| line.starts_with("      "));
        let line = rows.find(|line| line.contains(case));
        let line = line.unwrap_or_else(|| panic!("the profile {profile} names {case}"));
        let seconds = |word: &str| {
            let behind = line.split_once(word).expect("the case's budget").1;
            let digits = behind.split(|letter: char| !letter.is_ascii_digit());
            digits.take(1).collect::<String>().parse::<u64>().unwrap()
        };
        (seconds("\"deadline\": "), seconds("\"grace\": "))
    };
    let waits = "the_standby_of_a_takeover_waits_is_nominated_serves_and_releases_its_volume";
    let standby = budget("owner-standby-takeover", waits);
    let owner = budget(
        "owner-standby-takeover",
        "the_owner_of_a_takeover_serves_is_killed_with_its_unit_held_and_releases_its_volume",
    );
    assert_eq!((standby, owner), ((2_400, 300), (3_600, 300)));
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
    assert!(
        serve + UNIT_STATE_SECONDS + HOLD_SECONDS <= owner.0,
        "the serve time, the wait for the unit's state and the hold fit the deadline"
    );
    // The orderly form: the standby's row of its own profile, and the owner's deadline by its terms.
    let orderly = "owner-standby-takeover-orderly";
    assert_eq!(budget(orderly, waits), standby);
    let stopped = budget(
        orderly,
        "the_owner_of_a_takeover_serves_is_stopped_in_order_with_its_unit_held_and_releases_its_volume",
    );
    let unit = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../kestrike-aws/kestrike-owner@.service"
    );
    let unit = std::fs::read_to_string(unit).expect("the supervisor's unit file");
    let stop = unit
        .lines()
        .find_map(|line| line.strip_prefix("TimeoutStopSec="));
    let stop: u64 = stop
        .and_then(|stop| stop.parse().ok())
        .expect("the unit's stop timeout");
    let reserve = owner.0 - (serve + UNIT_STATE_SECONDS + HOLD_SECONDS);
    assert_eq!((stop, reserve), (150, 120));
    assert_eq!(stopped, (serve + stop + HOLD_SECONDS + reserve, owner.1));
    // The form with no stop: the standby's wait at its waiting point, the fence's two settle times of
    // 300 s, the serve time and the kill form's reserve end inside its row's deadline.
    let beside = budget(
        "owner-standby-takeover-unstopped",
        "the_standby_of_a_takeover_is_nominated_beside_an_owner_that_runs_serves_and_releases_its_volume",
    );
    assert_eq!((beside, NOMINATE_WAIT_SECONDS), (standby, 600));
    assert!(NOMINATE_WAIT_SECONDS + 2 * 300 + serve + reserve <= beside.0);
    // The owner's side of that form: its hold, its look for a child at work, the unit's stop timeout and
    // the reserve end inside its row's deadline, and the look stands above the supervisor's longest wait.
    let runs = budget(
        "owner-standby-takeover-unstopped",
        "the_owner_of_a_takeover_serves_stands_down_by_the_record_with_nothing_stopped_and_releases_its_volume",
    );
    assert!(HOLD_SECONDS + STOP_LOOK_SECONDS + stop + reserve <= runs.0);
    let restart_us = crate::host::supervise::BACKOFF_CAP_US + crate::bind::supervise::START_US;
    assert_eq!(restart_us, 18_000_000);
    assert!(STOP_LOOK_SECONDS * 1_000_000 > restart_us);
}

/// The standby's case of the form with no stop has no waiting point where no minute is given: the word
/// unset and the word with no character each give none, so the case calls `nominate` right behind its
/// readiness line and prints what it printed. A reading that took an empty word for a value in another
/// form would refuse a lane's run that hands the declared word with no character.
#[test]
fn the_standby_beside_an_owner_that_runs_has_no_waiting_point_where_no_minute_is_given() {
    assert_eq!(nominate_minute(&|_| None), Ok(None));
    assert_eq!(nominate_minute(&|_| Some(String::new())), Ok(None));
    let asked = |name: &str| (name == NOMINATE_MINUTE).then(|| "2026-12-31T18:40Z".to_owned());
    assert_eq!(nominate_minute(&asked), Ok(Some(1_798_742_400)));
}

/// With a minute given, the case waits to the minute's first second and no longer: 600 s for a minute
/// that begins 600 s behind the readiness line, and none inside the minute, its last second among
/// them. The seconds of the three minutes are the calendar's, worked outside this code: the first
/// second of 1970, a leap day and the last hour of 2026. A value in another form is refused by the
/// word's name, and so are a day, a month, an hour and a minute that the calendar does not hold: a
/// reading that took 29 February of a common year would wait for 1 March, and one that waited to the
/// minute's last second would call `nominate` 59 s late.
#[test]
fn the_standby_beside_an_owner_that_runs_waits_to_the_first_second_of_the_minute_it_is_given() {
    for (text, second) in [
        ("1970-01-01T00:00Z", 0),
        ("2024-02-29T00:00Z", 1_709_164_800),
        ("2026-12-31T18:40Z", 1_798_742_400),
    ] {
        assert_eq!(minute_of(text), Some(second), "{text}");
    }
    let minute = 1_798_742_400;
    assert_eq!(nominate_wait(minute, minute - 600), Ok(600));
    assert_eq!(nominate_wait(minute, minute - 1), Ok(1));
    assert_eq!(nominate_wait(minute, minute), Ok(0));
    assert_eq!(nominate_wait(minute, minute + 59), Ok(0));
    for text in [
        "18:40",
        "2026-12-31T18:40:00Z",
        "2026-12-31 18:40Z",
        "2026-02-29T00:00Z",
        "2026-04-31T00:00Z",
        "2026-13-01T00:00Z",
        "2026-00-10T00:00Z",
        "2026-12-00T00:00Z",
        "2026-12-31T24:00Z",
        "2026-12-31T18:60Z",
        "1969-12-31T23:59Z",
    ] {
        let refused =
            format!("{NOMINATE_MINUTE}={text} is no minute of UTC in the form 2026-12-31T18:40Z");
        let asked = |name: &str| (name == NOMINATE_MINUTE).then(|| text.to_owned());
        assert_eq!(nominate_minute(&asked), Err(refused));
    }
}

/// At its limit the case runs no `nominate`: a minute that begins more than [`NOMINATE_WAIT_SECONDS`]
/// behind the readiness line, and one whose last second has passed, each give the line of a nomination
/// that is skipped, under which the case stops its unit, releases its binding and fails as a cycle that
/// is not met. A reading with no limit would hold the standby's host for a minute a day ahead, past
/// its row's deadline, and one that nominated behind a minute that has passed would start a takeover
/// that its caller no longer watches.
#[test]
fn the_standby_beside_an_owner_that_runs_skips_its_nomination_at_the_limit_of_its_wait() {
    let minute = 1_798_742_400;
    let beyond = "nominate skipped: the minute begins more than 600 s behind the readiness line";
    assert_eq!(nominate_wait(minute, minute - 601), Err(beyond.to_owned()));
    assert_eq!(nominate_wait(minute, 0), Err(beyond.to_owned()));
    let passed = Err("nominate skipped: the minute has passed".to_owned());
    assert_eq!(nominate_wait(minute, minute + 60), passed);
    assert_eq!(nominate_wait(0, minute), passed);
}

/// Behind its mask a unit is held down only where it reads `masked` and `inactive` and the kernel shows
/// no process in its control group, by `populated 0` or by no such group. A unit that reads `loaded`
/// behind a mask that ended at status 0, which a read of the state alone would pass, one that reads
/// `active`, `activating`, `failed` or `deactivating`, each beside a group that is gone, where a read
/// that refused the first two alone would pass the others, a group that holds a process and a group
/// whose events do not read each end the owner's side with no readiness line, by the name of what was
/// read. A property with no value, and a read with no such property, is named as a read that failed
/// and not as a state. A read that took the state alone would pass the group that holds a process. The record read
/// behind the mask must end with the proof's child at its exit 0: a later child that came and went at
/// exit 0 between the proof and the mask, which the unit's state and its group do not show, one that
/// runs, the proof's child under a signal's end, a child of that number of another volume and a record
/// with no child are each refused by the name of the record's newest child.
#[test]
fn a_unit_is_held_down_behind_its_mask_only_where_it_reads_inactive_and_its_group_holds_no_process()
{
    let gone = || Err(std::io::ErrorKind::NotFound.into());
    let events = |text: &str| Ok(text.to_owned());
    let masked = "LoadState=masked\nActiveState=inactive\n";
    assert_eq!(held_down(masked, gone()), Ok(()));
    assert_eq!(held_down(masked, events("populated 0\nfrozen 0\n")), Ok(()));
    let loaded = held_down(&masked.replace("masked", "loaded"), gone());
    let unmasked = "the unit reads loaded behind its mask, not masked";
    assert_eq!(loaded, Err(unmasked.to_owned()));
    for state in ["active", "activating", "failed", "deactivating"] {
        let slipped = Err(format!("the unit reads {state} behind its mask"));
        let shown = masked.replace("inactive", state);
        assert_eq!(held_down(&shown, gone()), slipped);
    }
    let unread = Err("the unit's ActiveState did not read behind its mask".to_owned());
    assert_eq!(held_down(&masked.replace("inactive", ""), gone()), unread);
    assert_eq!(held_down("LoadState=masked\n", gone()), unread);
    let unread = Err("the unit's LoadState did not read behind its mask".to_owned());
    assert_eq!(held_down("inactive\n", gone()), unread);
    let held = Err("the unit's control group holds a process behind its mask".to_owned());
    assert_eq!(held_down(masked, events("populated 1\nfrozen 0\n")), held);
    let denied = Err(std::io::ErrorKind::PermissionDenied.into());
    let unread = held_down(masked, denied).expect_err("events that do not read");
    assert!(
        unread.starts_with("the events of the unit's control group: "),
        "{unread}"
    );
    let proof = "stop-proven unit=u invocation=5f volume=vol-0a incarnation=2 end_us=5200";
    let served =
        "start volume=vol-0a incarnation=2 at_us=1130 pid=43 started=12 command=owner run\n";
    let stopped = "end volume=vol-0a incarnation=2 at_us=5200 exit=0 label=stopped\n";
    let later =
        "start volume=vol-0a incarnation=3 at_us=6000 pid=45 started=20 command=owner run\n";
    let read = |record: String| ended_last(&crate::bind::supervise::runs(record.as_bytes()), proof);
    assert_eq!(read(format!("{served}{stopped}")), Ok(()));
    let newest = "the record's newest child behind the mask is incarnation";
    let went = "end volume=vol-0a incarnation=3 at_us=6500 exit=0 label=stopped\n";
    for (record, read_as) in [
        (
            format!("{served}{stopped}{later}{went}"),
            "3 of vol-0a with exit=0",
        ),
        (
            format!("{served}{stopped}{later}"),
            "3 of vol-0a with no end",
        ),
        (
            format!("{served}{}", stopped.replace("exit=0", "signal=15")),
            "2 of vol-0a with signal=15",
        ),
        (
            format!("{served}{stopped}").replace("vol-0a", "vol-0b"),
            "2 of vol-0b with exit=0",
        ),
    ] {
        assert_eq!(read(record), Err(format!("{newest} {read_as}")));
    }
    let none = Err("the supervisor's record shows no child behind the mask".to_owned());
    assert_eq!(read(String::new()), none);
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

/// An orderly restart's two lines are held as a kill's two are: the proof's line to the child of the
/// readiness line, and the restart's line to a later child of that volume, behind the proof's child and
/// at a tenure above it. A proof of another child, as one of a later child of that volume or of one
/// whose number only begins with the served one's digits, or of another
/// volume, also beside a second line of the output that names the served volume, two proofs in one
/// output, an output of `stop` alone and a readiness line that names no
/// incarnation give no proof's line: a reading that took any line of `stop-proven` would start the
/// restart behind a child that did not serve, and one that joined the words of every line would take
/// the volume from one line and the incarnation from the other. A restart's line of incarnation 21
/// behind a proof of incarnation 2 is one of a later child. A restart's line gives no witness where it names the
/// stopped child or an earlier one, another volume, another ended child than the proof's or none,
/// `tenure=unread`, an empty `above=`, a tenure equal to the one it stands above, and one that fell
/// under a higher second number: a reading that took the presence of `above=` and any other incarnation
/// would pass each of the last six. A line of another volume beside a second line that names the served
/// one, and two lines of `start-kept` in one output, give none.
#[test]
fn the_orderly_restart_s_witnesses_are_the_served_child_s_proof_and_a_later_child_at_a_tenure_above()
 {
    let serving = "start volume=vol-0a incarnation=2 serving_us=1150";
    let line = "stop-proven unit=u invocation=5f volume=vol-0a incarnation=2 end_us=5200 \
                result=success group=/g kept=multi-user.target";
    let proof = format!("stop unit=u state=inactive\n{line}\n");
    assert_eq!(proven(serving, &proof), Some(line));
    let another = proof.replace("incarnation=2", "incarnation=3");
    let longer = proof.replace("incarnation=2", "incarnation=21");
    let elsewhere = proof.replace("volume=vol-0a", "volume=vol-0b");
    let beside = format!("{elsewhere}status volume=vol-0a at_us=22\n");
    let twice = format!("{proof}{line}\n");
    for (serving, proof) in [
        (serving, another.as_str()),
        (serving, longer.as_str()),
        (serving, elsewhere.as_str()),
        (serving, beside.as_str()),
        (serving, twice.as_str()),
        (serving, "stop unit=u state=inactive\n"),
        ("start volume=vol-0a", proof.as_str()),
    ] {
        assert_eq!(proven(serving, proof), None, "{serving}: {proof}");
    }
    let restart =
        "start-kept volume=vol-0a incarnation=4 serving_us=9150 tenure=3.6 above=3.4 ended=2\n";
    assert_eq!(one_stop(line, restart), Some(restart.trim_end()));
    let rose = restart.replace("tenure=3.6 above=3.4", "tenure=10.0 above=9.7");
    assert_eq!(one_stop(line, &rose), Some(rose.trim_end()));
    let longer = restart.replace("incarnation=4", "incarnation=21");
    assert_eq!(one_stop(line, &longer), Some(longer.trim_end()));
    let moved = restart.replace("volume=vol-0a", "volume=vol-0b");
    let joined = format!("{moved}status volume=vol-0a at_us=22\n");
    let twice = format!("{restart}{restart}");
    for restart in [joined, twice] {
        assert_eq!(one_stop(line, &restart), None, "{restart}");
    }
    let unread = "start-kept volume=vol-0a incarnation=4 serving_us=9150 tenure=unread ended=2\n";
    for (from, to) in [
        ("incarnation=4", "incarnation=2"),
        ("incarnation=4", "incarnation=1"),
        ("volume=vol-0a", "volume=vol-0b"),
        ("ended=2", "ended=3"),
        (" ended=2", ""),
        (restart, unread),
        ("above=3.4", "above="),
        ("tenure=3.6", "tenure=3.4"),
        ("tenure=3.6", "tenure=2.8"),
    ] {
        let restart = restart.replace(from, to);
        assert_eq!(one_stop(line, &restart), None, "{restart}");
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
