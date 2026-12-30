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
//!   file of mode 0600 or narrower. It holds one line a client in peer order.
//! - `KESTRIKE_EXERCISE_KEYS` is the count of keys, from 1; `KESTRIKE_EXERCISE_FIRST_KEY` is the number
//!   of the first, 0 where unset. A key's number is at most 255, [`KEY_MAX`]: a first key and a count
//!   that pass it are refused ahead of the first PUT. The count is held to 255 as a key's number is, so
//!   `check`, which reads from key 0, reads the keys 0 to 254 at the most.
//! - `KESTRIKE_EXERCISE_BYTES` is an object's length, from 1 to the module's body cap.
//! - `KESTRIKE_EXERCISE_GENERATION` is the generation of the objects, a whole number of 64 bits: it is
//!   the version each PUT carries, and an object's bytes are derived from its key's number, its
//!   generation and its length, so `check` holds no record of a fill. A GET names a key and no version:
//!   `check` holds the generation of what it reads by the object's bytes alone and sees nothing of the
//!   version a PUT carried.
//! - `KESTRIKE_EXERCISE_PASSES` is the count of `fill`'s passes, a whole number of 32 bits from 1, 1
//!   where unset. Each pass PUTs the same keys at the next generation: the generation of the input plus
//!   the number of the pass, wrapping at 64 bits.
//! - `KESTRIKE_OPEN_LINE` is the carried copy of the serving owner's open file, `open` of its state
//!   directory: the newest open line and its line feed.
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
//! fails the case. At the first PUT that does not end `Published` it fails, with that PUT's key,
//! generation and outcome in the line. At the end of its passes it waits the owner's capture ceiling
//! ([`CAPTURE_CEILING_NS`]) behind the last PUT and passes; the wait lets a capture pass fall due and
//! proves no checkpoint. And at `SIGTERM` it stops itself: the case installs one handler, which sets a
//! flag and does nothing else. Behind the flag the load starts no further PUT, lets the PUT in flight end
//! inside the case's patience and ends the wait it keeps behind its last pass, which reads the flag
//! between slices of at most 100 ms ([`SLICE_US`]); it passes with a line that names the signal, the last
//! pass and the load's last PUT. The handler's path stands behind every timed part: no figure is taken
//! between the signal and the exit.
//!
//! These are the ends of a load whose session opened. Where none opens, the case takes its transport
//! back, stops its port and fails with the closing line of a fill that opened no session. The words of
//! the load, the mappings file and the owner's address are read ahead of the bring-up: one that is
//! refused fails the case as the module's other client cases fail theirs, with no port to stop. The key
//! file and the client's index are read behind the bring-up, where the session is opened: one that is
//! refused panics with no closing line, and the case ends behind the runner's own stop of the port's
//! function, which holds the process where that stop is not shown.
//!
//! The handler stands from the case's first act until its port's stop has returned: a `SIGTERM` during
//! the bring-up or the opening of the session ends the load ahead of its first PUT, behind the same close
//! and stop, and a `SIGTERM` anywhere in that span, a second one among them, sets the flag and ends
//! nothing by itself. A `SIGKILL`, as every other end that the handler does not serve, is a kill of a
//! process that holds a card's queues: the card can go on writing into memory that was the process's and
//! can send such memory to the other host. So `fill` runs on a host that carries no other measured owner,
//! no other job and no process whose memory matters, and no counted run is taken on that host behind such
//! an end ahead of a boot. A process whose port's stop has not returned inside the case's patience is
//! ended by no signal either: the plan of its run names a stop of the run there, the host is held, and
//! its restoration is a boot.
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
//! open), `check:takeover-fresh` (the serving owner's line reads `opened fresh`), `check:takeover-tenure`
//! (the line's tenure is not above the former owner's, by the generation and then by the activated
//! epoch), `check:one-pair` (the two registrant files do not read as two registrant lines whose `local=`
//! digests differ) and, where the former owner's record is given, `check:former-owner`: the record's
//! reader (`bind::supervise::read`) shows no end, a newest end whose exit label is neither `deposed` nor
//! `rerun`, or a start behind that end that reached `Serving`. So behind a takeover `ok` is true where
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
//! `check` passes where it printed its line and stopped its port. The line stands ahead of that stop and
//! of the runner's release of the dataplane, each of which can still fail the case, so its reader takes
//! it together with the case's own end. A read whose request gives no outcome inside the module's patience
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
//!    `inactive`. The unit stays masked through the cycle's release, whose last act on that host is
//!    `systemctl unmask --runtime kestrike-owner@<i>.service`. The owner program's `kill` is not this
//!    part's word: it ends the owner's child alone and leaves the supervisor to start the next.
//! 2. On the standby's host: `kestrike-owner start --config FILE -- BIND-PROGRAM [WORD...]`, which ends
//!    at 0 on a child that waits at the phase `Standby` and prints `standby_us`; then
//!    `kestrike-owner nominate --config FILE`, which ends at 0 once the standby's record shows a child
//!    that serves. A nomination takes 600 s at the least: it waits the two settle times of its fence
//!    whole, and no option, configuration member or environment value shortens one.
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
//! the reconciler's own functions: the end of that owner's attach entry, once the standby's owner took
//! the witness file or the witness expired, and then the fence's mark, behind two listings stated from
//! the standby's configuration, the first 300 s behind the end's return and the second 300 s behind the
//! first. In the standby's wait that mark starts the takeover: a witness with no mark starts a takeover
//! that its first step refuses with no write and no device command. So the mark that the lab command
//! wrote started the takeover, or the run cannot tell from its records which of the two the wait took
//! first; what the nomination did is the designation, the witness and the fence. A cycle counts only
//! where the former owner's processes are ended and its unit is held stopped ahead of `nominate` and
//! through the cycle's release, as part 1 does, and `check:former-owner` fails the check of a run whose
//! carried record shows otherwise. A `nominate` that stops behind the end of the owner's attach entry,
//! or whose write ends unknown, ends the cycle: the store is reset ahead of the next start of either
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
//!   command writes starts the takeover, and a witness with no mark starts one that its first step
//!   refuses, so a run cannot tell from its records which of the two that wait took first; what the
//!   nomination does is the designation, the witness and the fence.
//! - The report line of `nominate`, `nominate volume=V incarnation=N serving_us=T witness=G.H.E`.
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
//! case's start. Each case runs on a host that carries no other measured owner, no client of another
//! run, no other job and no process whose memory matters, and behind it that host is restored by a boot,
//! as the profiles' texts state: no time and no rate taken on that host between a case's end and the next
//! boot is counted.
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
//!   bind never wrote gives no witness of a release. A bind command whose words send its records to
//!   another directory is not these cases'. No plain case holds the two readings: they are of the bound
//!   host alone.
//! - `KESTRIKE_OWNER_DEFAULT_BINARY`, for the first case alone, is a default build of the owner program.
//! - `KESTRIKE_SERVE_SECONDS` is the time from the readiness line to the stop, 600 where unset. It is a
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
//! time, runs `stop`, and releases the binding with the bind program's `--release --state-dir`; once the
//! mappings file is gone it prints `observe: release status 0 ...`. A refused bind and a release that
//! left its record print no such line. The second case runs no default build; half its time behind its
//! readiness line it runs `kill`
//! and `supervised-restart` and prints the kill's note and the restart's line as `observe:` lines, both
//! behind its reading that each names the incarnation of the readiness line: witnesses of another
//! child's kill are printed by no run.
//!
//! The second case reads its configuration through the owner's loader and fails ahead of every command
//! where `no_iommu` is set. With that key set, whatever IOMMU the host has, each start of the owner lays
//! the mark of the boot ahead of its bring-up and lifts it behind a stop that it proved; a killed owner
//! lifts none, a start that finds a mark of the running boot is refused, and the mark goes by a boot of
//! the host alone, behind which an admission reads it as stale: no word and no option lifts it. So under
//! such a configuration the restart behind the kill cannot be admitted, and the case would leave a bound
//! volume, a killed holder and a host that needs a boot. The first case stays open to such a
//! configuration.
//!
//! Neither case has run on a host. The lab build answers each command line a case sends, and the owner
//! program's `reset --config FILE fresh` seeds a fresh volume's records in the table its configuration
//! names: the volume's record with the layout a start plans, and the shard's with the configuration's own
//! host as the owner. `init` writes neither record, and `reset` with no word behind its file seeds
//! nothing. The cases send neither: the seed is a step of the cell ahead of them, with the table, its key
//! `pk` and the hosts' role for it. Over a table with no record of the volume the first child of the unit
//! ends ahead of its plan, refused at status 2, the supervisor starts no child behind a refusal, and
//! `start`, which waits for a serving child only while its unit stays active, ends short where the unit
//! reads `inactive` or `failed`, as it reads behind that end. The cases give `start` and
//! `supervised-restart` no bound of their own: the lane's deadline bounds a case, and a run by hand has
//! none.
//!
//! Each case waits its serve time behind one reading of readiness and reads no service in between: an
//! owner that ended behind its readiness line still gives a `stop` at status 0 and the case's last
//! witness.
//!
//! A case that ends short restores nothing: it leaves the volume bound and, behind `start`, the unit
//! started. Behind the first case `kestrike-owner stop --config` stops the unit and
//! `kestrike-bind --release --state-dir` of the state directory restores the devices its mappings file
//! records. Behind the second the host first awaits the deployment owner's containment: a failure behind
//! the kill releases nothing. The lane's gate reads the deployment owner's abrupt-death evidence for a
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
//!   `KESTRIKE_HOLD_SECONDS`, 1800 where unset, a word of a run by hand as the serve time is; unmasks
//!   the unit; and releases the binding. It runs no `stop`: no process of the unit is left.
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

use super::*;
use crate::exact_child;
use crate::host::incarnation::{OPEN, REGISTRANT};
use crate::host::keys::{EPOCH, PrincipalKeys};
use crate::host::plan::CAPTURE_CEILING_NS;
use crate::storage::CacheVersion;

/// The greatest number of a key: a key is [`key`] of its number, one byte.
const KEY_MAX: u32 = 255;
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
        let bytes = number("KESTRIKE_EXERCISE_BYTES", None, (1, BODY_CAP as u64))?;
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
fn word(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
}

/// The load of the process's environment, or a panic with the refusal's line.
fn stated() -> Load {
    Load::of(&word).unwrap_or_else(|refused| panic!("{refused}; see the module docs"))
}

/// The bytes of the object of key `n` at `generation`, `bytes` long, the same in every process. The seed
/// keeps every bit of the generation beside the key's number, so for one key two generations never share
/// their bytes' seed.
fn object(n: u8, generation: u64, bytes: usize) -> Vec<u8> {
    payload(bytes, generation.rotate_left(8) ^ u64::from(n))
}

/// One PUT of `body`, with no metadata, under `key` at `version`, to its end and through its retire.
///
/// # Errors
///
/// The outcome's words, where the PUT did not end `Published`.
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
    let count = body.len().div_ceil(FRAGMENT_LEN as usize) as u32;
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
        while next < count {
            let start = next as usize * FRAGMENT_LEN as usize;
            let piece = &body[start..body.len().min(start + FRAGMENT_LEN as usize)];
            match client.supply(id, next, piece) {
                Ok(_) => next += 1,
                Err(SupplyRefused::Slots | SupplyRefused::NotReady) => break,
                Err(refused) => return Err(format!("fragment {next}: {refused:?}")),
            }
        }
        pump.turn(client);
    };
    if outcome != UploadOutcome::Published {
        return Err(format!("{outcome:?}"));
    }
    retire_put(client, id, pump);
    Ok(())
}

/// How a load that failed no PUT ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// Every pass was written, and the wait behind the last pass was kept.
    Written,
    /// A stop was asked for, and no PUT was started behind the request. `last` is the pass, the key and
    /// the generation of the load's last PUT, which ended published: the one in flight at the request, or
    /// the last pass's last where the request ended the wait behind it; `None` where the request stood
    /// ahead of the first PUT.
    Asked { last: Option<(u32, u8, u64)> },
}

/// Writes `load` through `client`: each pass PUTs each key at the pass's generation, and `passed` is told
/// each pass that ended, with the pump's clock at its end. Behind the last pass it waits `settle_us`,
/// idle in slices of at most [`SLICE_US`]. `asked` is read ahead of each PUT, ahead of that wait and
/// behind each of its slices. Once it reads true the load starts no further PUT, and a request ends a
/// wait the load keeps: the load's last PUT is then the one in flight at the request or, for a request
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
            if asked() {
                return Ok(Ended::Asked { last });
            }
            let body = object(n, generation, load.bytes);
            let named = (key(n), CacheVersion(generation));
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
/// the port and says whether its DMA stop was proven, and gives the closing line with whether the case
/// passes ([`closed`]).
fn finished<'m, D: Datagrams<'m>>(
    client: Client<'m, D>,
    now_us: u64,
    ended: &Result<Ended, String>,
    signal: &str,
    stop: impl FnOnce(D) -> Result<(), String>,
) -> (String, bool) {
    let (report, transport) = client.close(now_us);
    eprintln!("close {report:?}");
    closed(ended, signal, stop(transport))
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
    /// The line of `bytes`, the whole of a carried open file, taken as text with the replacement
    /// character for each run of bytes that is no character. The owner's supervisor cuts an open line at
    /// a count of bytes, so a cut can fall inside a character of a refusal's cause, and the refused open
    /// still reads with its code.
    fn of(bytes: &[u8]) -> Option<Self> {
        Self::read(&String::from_utf8_lossy(bytes))
    }

    /// The line of `text`, the whole of a carried open file: one line of the owner's form and its line
    /// feed. `None` for an empty file, as a reset leaves it, and for every other text.
    fn read(text: &str) -> Option<Self> {
        let line = text
            .strip_suffix('\n')
            .filter(|line| !line.contains('\n'))?;
        let mut words = line.strip_prefix(OPEN)?.splitn(3, ' ');
        let volume = words.next()?.strip_prefix("volume=")?;
        if volume.is_empty() {
            return None;
        }
        let incarnation = words.next()?.strip_prefix("incarnation=")?;
        incarnation.parse::<u64>().ok()?;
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
        let file = |name: &str| std::env::var_os(name).map(|path| std::fs::read(path).ok());
        let line = file("KESTRIKE_FORMER_OPEN_LINE")?;
        let registrant =
            |name| file(name).unwrap_or_else(|| panic!("set {name}; see the module docs"));
        Some(Self {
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
        if opened == Opened::Fresh {
            return Some("takeover-fresh");
        }
        if tenure <= former {
            return Some("takeover-tenure");
        }
        fn pair(file: &Option<Vec<u8>>) -> Option<&str> {
            local_pair(file.as_deref()?)
        }
        match self.registrants.each_ref().map(pair) {
            [Some(former), Some(serving)] if former != serving => {}
            _ => return Some("one-pair"),
        }
        let reading = crate::bind::supervise::read(self.record.as_deref()?);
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
}

/// The digest of the local record's pair in `file`, the whole of a carried registrant file: the `local=`
/// word of one registrant line of the owner's form and its line feed, 64 lowercase hexadecimal digits.
/// `None` for every other text.
fn local_pair(file: &[u8]) -> Option<&str> {
    let line = std::str::from_utf8(file).ok()?.strip_suffix('\n')?;
    let mut words = line.strip_prefix(REGISTRANT)?.split(' ');
    words.next()?.strip_prefix("volume=")?;
    words.next()?.strip_prefix("incarnation=")?;
    let digest = words.next()?.strip_prefix("local=")?;
    words.next()?.strip_prefix("own=")?;
    let holder = words.next()?.strip_prefix("holder=")?;
    if words.next().is_some() || holder.contains('\n') {
        return None;
    }
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    (digest.len() == 64 && digest.bytes().all(hex)).then_some(digest)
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
/// at its end, and is asked for no key behind the first that fails a rule.
fn judged(
    (opened, tenure): (Opened, (u64, u32)),
    session: Option<(u64, u32)>,
    former: Option<&Former>,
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
                eprintln!("check: key {n}: {ended}");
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
) -> Checked {
    let session = client.observe().active.map(|active| {
        let tenure = active.tenure;
        (tenure.generation.get(), tenure.epoch.get())
    });
    judged(accepted, session, former, load.numbers(), |n| {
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

/// The principal and the key of the client at `index`, from the carried key file that
/// `KESTRIKE_PRINCIPAL_KEYS` names. The case first reads the file's text for the principal of each line,
/// and the owner's loader then takes the file, under its rules for a key file's place and mode, with
/// those principals as its peers: the loader's rules stand behind the case's own read.
fn carried(index: usize) -> (u32, [u8; crate::net::KEY_LEN]) {
    let path = std::env::var_os("KESTRIKE_PRINCIPAL_KEYS")
        .expect("set KESTRIKE_PRINCIPAL_KEYS; see the module docs");
    let path = std::path::Path::new(&path);
    let text = std::fs::read_to_string(path).expect("the carried key file reads");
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

/// A client of the lab owner with an active session, as the carried key file names it; or the transport
/// back where no session opened.
fn carried_client<'m, D: Datagrams<'m>>(
    view: &'m PacketPool<'m>,
    releases: &'m Releases,
    sources: Box<[SourceSlot<'m>]>,
    transport: D,
    pump: &mut impl Pump<'m, D>,
) -> Result<Client<'m, D>, Box<D>> {
    let (principal, key) = carried(client_index());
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

/// Writes the keys of the module's text through the lab owner (the module's text states the inputs, the
/// three ends of a load whose session opened, the end of a fill that opened none, and the wait).
#[test]
#[ignore = "needs a cell: root, the client host's dataplane ENI bound by kestrike-bind and named by KESTRIKE_MAPPINGS, KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS and the KESTRIKE_EXERCISE_* values of the module's text"]
fn fill() {
    // The handler stands from here until the port's stop has returned, so a `SIGTERM` during the bring-up
    // or the opening of the session ends the load ahead of its first PUT; behind that stop the signal's
    // earlier action is back.
    let handler = Serving::installed_on(libc::SIGTERM).expect("SIGTERM accepts the handler");
    let load = stated();
    let (mappings, lock) = mappings();
    eprintln!("fill: {load:?}");
    let owner = [(peer(), OWNER_PORT)];
    served_alone(&mappings, lock, (CLIENT_PORT, &owner), move |dataplane| {
        fill_the_keys(dataplane, &load, handler)
    });
}

/// The body of `fill` over the bound port, with the case's `handler` of `SIGTERM`, which it drops once
/// the port's stop has returned, behind a load and where no session opened alike.
fn fill_the_keys<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    load: &Load,
    handler: Serving,
) -> EnaPort<'e> {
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
        port.stop().map_err(|unproven| format!("{unproven:?}"))
    };
    let (line, passed) = match carried_client(view, &releases, sources, burst, &mut pump) {
        Ok(mut client) => {
            let ended = loaded(
                &mut client,
                &mut pump,
                load,
                (WAIT_US, SETTLE_US),
                Serving::requested,
                |pass, _| eprintln!("fill: pass {pass} published"),
            );
            finished(client, pump.now_us(), &ended, Serving::asked(), stop)
        }
        // No session opened: the transport comes back, and the port is stopped as at a load's end.
        Err(burst) => {
            let unopened = Err("fill: no session opened".to_owned());
            closed(&unopened, Serving::asked(), stop(*burst))
        }
    };
    drop(handler);
    eprintln!("{line}");
    assert!(passed, "{line}");
    stopped.expect("the port, behind its stop")
}

/// Reads the keys of the module's text back through the lab owner and prints the `RESULT` line (the
/// module's text states the inputs and the line's members).
#[test]
#[ignore = "needs a cell: root, the client host's dataplane ENI bound by kestrike-bind and named by KESTRIKE_MAPPINGS, KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS, its open file named by KESTRIKE_OPEN_LINE and the KESTRIKE_EXERCISE_* values of the module's text"]
fn check() {
    let started = Instant::now();
    let load = read_load(&word).unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    let (mappings, lock) = mappings();
    eprintln!("check: {load:?}");
    let owners: Vec<_> = (peers().into_iter())
        .map(|owner| (owner, OWNER_PORT))
        .collect();
    assert!(
        matches!(owners.len(), 1 | 2),
        "KESTRIKE_PEER names one owner, or the two owner hosts of a pair"
    );
    served_alone(&mappings, lock, (CLIENT_PORT, &owners), |dataplane| {
        check_the_keys(dataplane, (&mappings, &owners), &load, started)
    });
}

/// The load `check` reads, from the words `word` gives: the keys from 0 at the stated generation, in one
/// pass. The two words that only `fill` takes are not read, whatever they hold.
///
/// # Errors
///
/// As [`Load::of`], for the words `check` reads.
fn read_load(word: &dyn Fn(&str) -> Option<String>) -> Result<Load, String> {
    let fills = ["KESTRIKE_EXERCISE_FIRST_KEY", "KESTRIKE_EXERCISE_PASSES"];
    Load::of(&|name| word(name).filter(|_| !fills.contains(&name)))
}

/// The body of `check` over the bound port. Its clock counts from `started`, the case's start, so the
/// first hit's time holds the bring-up that ran ahead of the body. Given one owner it opens its session
/// over the transport the bring-up built. Given two it takes the port into a burst of its own toward each
/// owner in turn, so a session's one peer is that owner, and reads through the first whose session opens.
fn check_the_keys<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    (mappings, owners): (&Mappings, &[(Ipv4Addr, u16)]),
    load: &Load,
    started: Instant,
) -> EnaPort<'e> {
    let Dataplane {
        transport,
        view,
        pools,
        registration,
        ..
    } = dataplane;
    let file = std::env::var_os("KESTRIKE_OPEN_LINE")
        .expect("set KESTRIKE_OPEN_LINE; see the module docs");
    let line = std::fs::read(file).ok();
    let line = line.as_deref().and_then(OpenLine::of);
    let former = Former::stated();
    let mut pump = Wall {
        start: started,
        corpus: Corpus::new(),
    };
    let (found, mut port) = match accepted(line.as_ref()) {
        Err(found) => (found, transport.into_port()),
        Ok(open) => {
            let mut found = Checked::failed(Some(open.0.open()), "session", None);
            let (mut built, mut port) = (Some(transport), None);
            for owner in owners {
                let (local, peer) = stations(mappings, CLIENT_PORT, &[*owner])
                    .expect("the owner's station, as the bring-up read it");
                let burst = match built.take() {
                    Some(burst) if owners.len() == 1 => burst,
                    built => {
                        let port = built.map(Burst::into_port).or(port.take());
                        let port = port.expect("the port, between two sessions");
                        over(port, (local, &peer), pools, registration)
                    }
                };
                let releases = Releases::new(4, &mut EngineBudget::new(1 << 24)).unwrap();
                match carried_client(view, &releases, Box::default(), burst, &mut pump) {
                    Ok(mut client) => {
                        let former = former.as_ref();
                        found = checked(open, former, &mut client, &mut pump, load, WAIT_US);
                        let (report, burst) = client.close(pump.now_us());
                        eprintln!("close {report:?}");
                        port = Some(burst.into_port());
                        break;
                    }
                    // The reclaim stands ahead of a burst toward the pair's other owner.
                    Err(mut burst) => {
                        if owners.len() > 1 {
                            burst.reclaim();
                        }
                        port = Some(burst.into_port());
                    }
                }
            }
            (found, port.expect("the port, behind the last session"))
        }
    };
    let withdrawal = former.as_ref().and_then(Former::withdrawal);
    printed(&mut std::io::stdout(), &found, withdrawal.as_deref())
        .expect("standard output takes the RESULT line");
    port.stop().expect("the port's DMA stop is proven");
    port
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
    let (mut owner, control) = start(&storage, &buffers, &receive, &[], ends);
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
        Ok(open) => checked(open, None, client, pump, load, SIM_WAIT_US),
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
/// generation's top bits would read them as exact.
#[test]
fn two_passes_end_at_the_second_generation() {
    let of = |n, generation| object(n, generation, 64);
    assert_ne!(of(0, 7), of(1, 7), "an object holds its key's number");
    assert_ne!(of(0, 7), of(0, 8), "an object holds its generation");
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
/// the third, key 0 of the second pass, named as its last; the test owner answered three PUTs and no
/// more, and the pump's clock stays below the wait. A request that stands ahead of the first PUT ends the
/// load with none named and none made. A request ends a wait the load keeps: over one pass of two keys,
/// whose third reading stands ahead of the wait, a request that reads true from the fifth reading on,
/// inside the wait, ends the load as asked with the pass's second PUT named as its last, and the pump's
/// clock has moved behind the pass's end, by less than the wait; a request that reads true at the third
/// reading ends the load the same way with the clock where the pass's end left it. A wait that read no
/// request would end the first of these as written, and a wait that idled ahead of its first reading
/// would move the second's clock. The closing line says how the load ended and, in words, whether
/// the port's DMA stop was proven: a stop that was not proven fails the case whatever the load did, and a
/// load that failed a PUT, or a fill whose session did not open, fails it behind a proven stop.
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
        let ended = loaded(client, pump, &load, waits, from(4), |_, _| ());
        assert_eq!(ended, third);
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
/// one bound of a key's number, which a first key and a count of keys pass together. `check` reads
/// neither of the two words of `fill`: given both, with values that move a fill's load, its load is the
/// keys from 0 in one pass, where a check that honoured the first key would read the keys a load beside
/// it is writing.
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
    let given = |name: &str| {
        let word = moved.iter().find(|(word, _)| *word == name);
        word.map(|(_, value)| (*value).to_owned())
    };
    assert_eq!(read_load(&given), Ok(load));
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
        (bytes, "0", "KESTRIKE_EXERCISE_BYTES=0 is below 1"),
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
/// read as no line. The three accepted words are the ones the owner's open reason prints. A refused open
/// whose cause was cut inside a character reads with its code, and a tenure with such bytes reads as no
/// line.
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
        let found = judged(open, session, None, 0..reads.len() as u8, |n| {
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
/// read gave and for the `open` of a line that did not read. A writer that refuses the line is an error.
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
    let local: String = std::iter::repeat_n(digit, 64).collect();
    let line = format!(
        "registrant volume=vol-0a incarnation=2 local={local} own={local} holder={local}\n"
    );
    Some(line.into_bytes())
}

/// The former owner's files of a takeover's check that holds each rule: its last open at tenure 3.4, its
/// registrant line and the serving owner's with two pairs, and no record.
fn former() -> Former {
    Former {
        line: Some(OpenLine::Accepted(Opened::Warm, (3, 4))),
        registrants: [registrant_of('a'), registrant_of('b')],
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
    let rows: [Taken; 15] = [
        ("each rule holds", above, former(), None),
        ("a cold open", (Opened::Cold, (3, 6)), former(), None),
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
                registrants: [registrant_of('a'), registrant_of('a')],
                ..former()
            },
            Some("check:one-pair"),
        ),
        (
            "a registrant file that did not read",
            above,
            Former {
                registrants: [registrant_of('a'), None],
                ..former()
            },
            Some("check:one-pair"),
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
        let found = judged(open, Some(open.1), Some(&former), 0..2, |n| {
            read += 1;
            reads[usize::from(n)].clone()
        });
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
    let found = judged(above, Some(above.1), Some(&former()), 0..2, |n| {
        changed[usize::from(n)].clone()
    });
    assert_eq!((found.ok, &*found.reason_code), (false, "check:bytes"));
}

/// The digest of a registrant file is the `local=` word of its one line: a file with no line feed, a line
/// of another tag, a digest of another length or with an uppercase digit, and the word `none` give none.
#[test]
fn a_registrant_file_gives_the_digest_of_its_local_pair_or_none() {
    let line = registrant_of('7').expect("a line");
    let digest = "7".repeat(64);
    assert_eq!(local_pair(&line), Some(&*digest));
    let text = String::from_utf8(line.clone()).expect("text");
    let unread = [
        text.trim_end().to_owned(),
        text.replacen("registrant ", "open ", 1),
        text.replacen(&digest, &digest[1..], 1),
        text.replacen(&digest, &format!("A{}", &digest[1..]), 1),
        text.replacen(&digest, "none", 1),
        format!("{text}{text}"),
        String::new(),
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
/// further PUT behind the signal would leave the owner one answer ahead of the closing line, and an end
/// that skipped the stop of its port would leave that report out.
#[test]
fn a_load_that_no_run_ends_stops_itself_on_sigterm_and_ends_at_0() {
    if exact_child::is_child(TERM_CASE) {
        let handler = Serving::installed_on(libc::SIGTERM).expect("SIGTERM accepts the handler");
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
            let (line, passed) = finished(client, pump.now_us(), &ended, Serving::asked(), |_| {
                exact_child::report("the port stopped");
                Ok(())
            });
            drop(handler);
            exact_child::report(&line);
            assert!(passed, "{line}");
            pump.idle(SIM_WAIT_US);
            let (census, answered) = (pump.owner.census(), pump.owner.answered());
            let live = census.active + census.draining;
            exact_child::report(&format!(
                "the owner answered {answered} PUTs and holds {live} requests"
            ));
        });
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

/// Whether the kill's witnesses name the child that the readiness line named: `serving`, the line
/// `start volume=V incarnation=N ...`, gives the incarnation, which stands in the kill's note `note` as
/// the word `incarnation=N` and in the restart's line `restart` as the word `killed=N`, each whole.
fn one_child(serving: &str, note: &str, restart: &str) -> bool {
    let holds = |line: &str, word: &str| line.split_whitespace().any(|held| held == word);
    let named = (serving.split_whitespace()).find_map(|word| word.strip_prefix("incarnation="));
    named.is_some_and(|incarnation| {
        holds(note, &format!("incarnation={incarnation}"))
            && holds(restart, &format!("killed={incarnation}"))
    })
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

/// The owner side of an exercise on the owner host, as the module's text states it for the two cases:
/// the lab build's `start`, the serve time, the unit's stop and the release of the binding, with the act
/// that `beside` names.
fn supervised(beside: Beside) {
    let (refusing, kill) = match beside {
        Beside::Refusal(word) => (Some(word), false),
        Beside::Kill => (None, true),
    };
    let word = |name: &str| {
        std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the module docs"))
    };
    let (binary, config) = (word("KESTRIKE_OWNER_BINARY"), word("KESTRIKE_OWNER_CONFIG"));
    let (bind, state) = (word("KESTRIKE_OWNER_BIND"), word("KESTRIKE_OWNER_STATE"));
    let seconds = std::env::var("KESTRIKE_SERVE_SECONDS").map_or(600, |text| text.parse().unwrap());
    let serve = Duration::from_secs(seconds);
    let bind: Vec<&str> = bind.split(' ').collect();
    if kill {
        // Under `no_iommu` every start lays the mark of the boot, and a killed owner lifts none: the
        // restart would be refused. So nothing is bound and no signal sent for such a configuration.
        let loaded = crate::host::config::Config::load(std::path::Path::new(&config));
        let loaded = loaded.unwrap_or_else(|refused| panic!("{config} loads: {refused:?}"));
        assert!(
            !loaded.no_iommu,
            "{config} sets `no_iommu`: the mark of the boot refuses the start behind a kill"
        );
    }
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
    let serving = out.lines().find(|line| line.starts_with("start volume="));
    let serving = serving.expect("start printed the child that serves");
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
        assert!(
            one_child(serving, &note, &restart),
            "the kill's note and the restart's line name the child of the readiness line: {note}{restart}"
        );
        eprintln!("observe: {}", note.trim_end());
        eprintln!("observe: {}", restart.trim_end());
    }
    std::thread::sleep(serve.saturating_sub(since.elapsed()));
    let (status, out) = ran(&binary, &["stop", "--config", &config]);
    assert_eq!(status, Some(0), "stop: {out}");
    let (status, out) = ran(bind[0], &["--release", "--state-dir", &state]);
    assert_eq!(status, Some(0), "the release: {out}");
    assert!(absent(), "the release left the mappings file");
    eprintln!("observe: release status 0 and no mappings file");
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
            let serving = out.lines().find(|line| line.starts_with("start volume="));
            let serving = serving.filter(|_| waiting(&out).is_none());
            let serving = serving.expect("start printed the child that serves");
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
            std::thread::sleep(seconds("KESTRIKE_HOLD_SECONDS", 1800));
            let (status, out) = ran("systemctl", &["unmask", "--runtime", &unit]);
            assert_eq!(status, Some(0), "the unmask of {unit}: {out}");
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
/// serves, as the owner's `start` prints, is no such line. A reading that took any `start` line for a
/// waiting child fails the second row, and one that named a unit for a file that is no `<i>.conf` the
/// last three.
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
/// restart's line, a restart's line with no kill, and a readiness line that names no incarnation give no
/// witness.
#[test]
fn the_kill_s_witnesses_are_held_to_the_child_that_the_readiness_line_named() {
    let serving = "start volume=vol-0a incarnation=2 serving_us=1150";
    let note = "kill volume=vol-0a incarnation=2 pid=41 start_us=9 before_us=20 after_us=21\n";
    let restart = "supervised-restart volume=vol-0a killed=2 successor=3 signal_sent_us=20..21\n";
    assert!(one_child(serving, note, restart));
    let later = note.replace("incarnation=2", "incarnation=3");
    let longer = note.replace("incarnation=2", "incarnation=21");
    let other = restart.replace("killed=2", "killed=3");
    let beyond = restart.replace("killed=2", "killed=21");
    let unkilled = "supervised-restart volume=vol-0a serving=2\n";
    for (serving, note, restart) in [
        (serving, later.as_str(), restart),
        (serving, longer.as_str(), restart),
        (serving, note, other.as_str()),
        (serving, note, beyond.as_str()),
        (serving, note, unkilled),
        ("start volume=vol-0a", note, restart),
    ] {
        assert!(!one_child(serving, note, restart), "{note}{restart}");
    }
}
