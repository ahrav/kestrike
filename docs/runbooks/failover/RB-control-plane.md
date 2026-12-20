# RB-control-plane: control-plane outage or a stopped reconciler

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 15 |
| Status | DRAFT |
| Outcome | The operator confirms that ownership kept its static behavior, the reconciler service runs and publishes again, and provider operations it left unknown are reconciled by the loop from its listings and receipts; or the procedure ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with the service as it was, except after step 3's stop of the unit (its Deviation, and its Action for two runs in a row that end by exit 1, by another status outside 2 to 4 or by a signal): that path ends at its escalation with the unit stopped, also where step 3 found it restarting, and with `status.json` the last document a run published. For a host report the loop refused for its tag: the directory's key for the host is corrected and the host's next report is accepted, or the procedure ends at such an act or at an escalation to `{escalation_security}`. |
| Applies to / excludes | An EC2 control plane that fails or denies its describe calls, an owner whose attachment listing fails, a reconciler service that stopped or stopped publishing, and a host report the loop refused for its tag. Excludes a store outage ([RB-store-degraded](RB-store-degraded.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would run `init` on a state directory that ran before, edit the configuration or the directory file outside step 3's approved repair and step F2's approved key correction, change the owner or mode of the status key file outside step 3's approved repair, print, copy or edit that file's content, remove, replace or edit the entry `{state_dir}/watermark`, or send a mutating provider call by hand. |
| Required access | `{state_dir}` and control of the unit `kestrike-reconciler` on `{reconciler_host}`; `{ec2_read_role}`; `{report_viewer}`; for step 2's own read of the volume listing, and for step 3's match of a refused start's directory file with the file under the lock, a sudo rule on `{reconciler_host}` that allows exactly `/usr/local/bin/kestrike-reconciler verdict --config {config}` as `{reconciler_user}`, which the read role's one sudo rule does not, and, to route a run of it that exits 2 and to read whether `{config}` changed after the unit's start, the right to read the owner, group, mode and change time of `{config}` and the owner, group, mode, type and size of `{directory_file}` and of the files that `directory` and `status_key` of `{config}` name, with no read of the content of any of those three; for step 2's comparison of the listing counts with `pages` and for the paths that `directory` and `status_key` name, the right to read the device and inode numbers, the type and the change time of `{config}`, of the file it resolves to and of every directory and link above it on its path, the device and inode numbers and the change time of `{directory_file}`, and the right to read `{config}`, which holds no key, where a load parsed it and it stands unchanged, as step 2's Action has it for each value read: a `{config}` that a run refused, or that no load is shown to have parsed, is read by `stat` alone, since what stands at that path is then not known to be a configuration; for a repair in step 3, write access to `{config}`, or to `{directory_file}` under `{directory_lock}`, or the right to read and set the owner and mode of the status key file (the file `status_key` of `{config}` names), with no read of its content, or the right to list the names of the file `{state_dir}/watermark` on its mount and to remove one other than the entry `{state_dir}/watermark`, inside `{state_dir}` or outside it; `{directory_file}`, the zone's directory lock `{directory_lock}` and `{key_custodian}` for steps F1 and F2. |
| Decision authority | `{oncall}`; `{oncall}` and `{approver}` for a repair of the configuration, of the directory file or of the owner and mode of the status key file in step 3, and for the removal of a second name of the watermark file there; `{oncall}` requests and `{approver}`, a different person, approves step F2. |
| Highest effect and overlays | REVERSIBLE (a restart of the reconciler service, while the service only reads, as on this tree; step 3 states the limit); REVERSIBLE, TWO-PERSON-REQUIRED (a repair of the configuration, of the directory file or of the owner and mode of the status key file in step 3, or the removal of a second name of the watermark file there); step F2 REVERSIBLE, TWO-PERSON-REQUIRED (a key change) |
| Execution ownership | `{oncall}` executes; `{approver}` observes step F2. |
| Verification | New `status.json` documents arrive at the tick period, `complete.instances` and `complete.volumes` read true, and `status-absent` and `enumeration-unlisted` stop. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation: the unit's state and `status.json` read as before, such as a fresh and complete `status.json` beside a status that does not reach the evaluator (step 1), and the escalation is acknowledged. After step 3's stop of the unit: the unit reads stopped, also where step 3 found it restarting after an exit 1, another exit outside 2 to 4 or a signal (the unit file's `Restart=always` beside `RestartPreventExitStatus=2 3 4`); `status.json` is the document step 1 read or a later one, and the record states which: a run this procedure started or waited for replaces the document only by the rename at the end of its publish, so a run that ended before that rename, whatever its status, leaves the document step 1 read, and a run that reached it leaves a later one, whether or not the journal holds the run's status line for the tick (the run prints that line only behind a publish that returned, and a failed write of the line stops nothing); and the escalation to `{escalation_owner}` is acknowledged. A refused report (steps F1 and F2): the host's reports are accepted, which `status.json` shows on a tick at the new `directory_version` whose `complete.instances` reads true: `live` under `verdicts` equals the number of this zone's hosts that `{directory_file}` lists short of `retired`. Where another host of the zone does not read live the counts name no host, and the record states the acceptance as not read. At its second accepted report the loop also takes the host out of the count `zones.hosts.silent`, and `zones.events.refused.tag` stands still. Those two fields stand in `status.sealed` alone, whose read is `TBD - BLOCKS EXECUTION` ([reading the reconciler status](README.md#reading-the-reconciler-status)): until that read exists, the record states that neither sealed field was read; or, where a step ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, the directory file reads as before the step and the escalation to `{escalation_security}` is acknowledged. After the repair of a key file found readable by its group or others or refused behind its open (step 3), the running service does not end the possible exposure: it stands until `{key_custodian}` confirms the keys replaced. |
| Escalation | `{escalation_provider}` for EC2; `{escalation_owner}` for the service; `{escalation_security}` for a refused report tag and for a `{config}` that step 3 refuses for its owner or its write permission, and with `{key_custodian}` for the status key file, for a directory file that step 3 refuses so, whose path fails step 3's path rule or that fails on a key, and for a directory file found readable by its group or others or refused behind its open by the line on a key file's owner and permissions; `{escalation_owner}` and `{escalation_security}` for a `{config}` whose path fails that rule. |
| Entry points | `enumeration-unlisted`, `status-absent` (ticket, this slug); the control-plane guide's rows `sources-unread` and `instances-unread` (`RB-route-control-plane`); `report-forged` (page, through the telemetry guide `RB-route-telemetry`). |
| Evidence | The journal, the unit's exit status, `status.json` before and after, in `{evidence_store}`; a journal excerpt that holds a refusal of `{config}` in a form this tree's loader does not print, which a build older than the loader's rule printed and which can quote the file, and a refused `{config}` as found stay out of it: step 3's branch for exit 2 tells such an excerpt by two counts, records a fixed label and the disposition for each and sends the whole to `{escalation_security}` alone by a protected channel, or withholds it. For a refused report: the directory versions and the alarm record of step F1, and both persons of step F2 with both version numbers, a SHA-256 of each key, never the key, and the `verdicts` readings of that step. |

## What the code does

- Hosts run without the reconciler: their restarts, takeovers and serving read the store and their own device,
  and a takeover is decided by the shard record's compare-and-swap (DETECTION-CARRIES-NO-SAFETY in
  `failover/detect/host.rs`). On this tree the reconciler writes nothing, so a stopped reconciler changes no
  ownership.
- A failed listing is no evidence: it neither vetoes nor moves state (NO-OBSERVATION in `failover/poll.rs`). The
  owner's report reads `entries.enumeration` `unlisted`.
- The loop reads a listing whole or not at all. A host that the tick has no instance evidence for reads `Unknown`,
  and a loss resting on a dwell or an absence count stays unknown while listings fail or arrive more than
  `LISTING_GAP_TICKS` (2) tick periods apart (`zone_loop/evidence.rs`).
- The service exits 0 on a stop, 1 on an open or clock failure, 2 on a refused configuration, 3 on a withdrawn
  store client and 4 on a refused state directory. The unit restarts it after 30 s on every exit but 2, 3 and 4
  (`crates/kestrike-reconciler/kestrike-reconciler.service`, [the reconciler guide](../../agents/reconciler.md#exit-codes)).
- The command `verdict` is no service and the unit never starts it. It reads the zone's volume listing once, writes
  nothing, and exits 0 on a complete volume read, 5 on an incomplete one, 2 on a refused command line or
  configuration and 1 on a boot clock that fails to read; a run that exits 2 or 1 prints no line on standard
  output and names its cause on standard error
  ([the reconciler guide](../../agents/reconciler.md#exit-codes)).
- A restarted service forgets its process memory: exposure clocks, dwells, the warm-up hold and the directory
  succession chain start again, and tick numbers count from 1.

### Step 1: Tell an outage from a stopped service

- **Effect:** READ-ONLY
- **Precondition:** an entry point of this runbook fired, or [RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard)
  referred `shard-blocked` here at its timeout beside an empty list, with the document's `format`, `zone`, `tick`
  and `observed_at_us` and the record that no document that differs from it was read inside the window.
- **Target proof:** the unit on `{reconciler_host}` whose configuration names `{zone_name}`.
- **Action:** `systemctl status kestrike-reconciler` and
  `journalctl -u kestrike-reconciler --since '{since}'`. Read the last status line and the last
  `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)).
- **Expected invariant:** one of: the unit runs, prints a line every tick and admits its directory file (a
  control-plane outage, step 2); the unit is inactive or failed with an exit status (a stopped service, step 3).
- **Timeout:** two tick periods (`tick_us`, default 10 s) for the unit's next document that counts, where the
  Deviation asks for one; none otherwise.
- **Deviation:** the unit runs but prints no line: a reader stopped draining its output, or a tick is still running
  its reads; read the journal's last overrun line. The unit runs and the journal prints a line
  `directory file {directory_file}: ...` at each tick, or the shard rows read `Unobserved` with source `Directory`
  or `Succession`, or `directory_version` reads null: the loop refuses the directory file it rereads at each
  tick (`fn read_directory` in
  `crates/kestrike-reconciler/src/run.rs`). Such a tick reads no source, so every `complete` flag reads false
  and `sources-unread` and `instances-unread` fire with no provider fault. Step 2 does not apply: go to step 3's
  repair of the directory file. A document shows this of the running unit only where the unit's process
  published it. In steps 1 and 2 take `ActiveState`, `InvocationID` and `ExecMainStartTimestamp` together in
  one `systemctl show` reply at each boundary; count no document or comparison on an incomplete reading, a
  non-active unit or a changed ID, and apply the start-time, publication and clock checks only for the same
  identified active invocation. The reply is that of
  `systemctl show -p ActiveState -p InvocationID -p ExecMainStartTimestamp kestrike-reconciler`; it identifies
  the unit at its read and no longer, and a reply that lacks one of the three values is a reading that
  failed. This step's boundaries are ahead of the document's read and behind it. Read the start of that
  process ahead of the document, in the first reply; it prints in whole seconds: the document
  counts as that process's only where its `observed_at_us`, the tick's start on the wall clock
  ([the reconciler guide](../../agents/reconciler.md#status-output)), falls at or behind the end of the second
  that the start prints, so that a document dated inside the start's second does not count. Read the start
  again behind the document. The first reply holds the `InvocationID` to record, and the second the
  `InvocationID` and the state to hold it to. The document counts only while the unit reads
  `active` and its `InvocationID` equals the one recorded ahead of the document. An `InvocationID` that
  differs reads as a restart; a unit in any other state than `active` is stopping, stopped or waiting for its
  restart, and a stopped unit keeps the `InvocationID` and the start of its last run. In both cases no
  document counts and this branch is not taken: read the unit again by this step's Action and classify it by
  what it then shows (a stopped unit by its exit status, step 3) before any repair. Where the two readings of
  the start differ, a reading fails, or a step of the
  wall clock between the times cannot be ruled out, since each of these times is that clock's, no document
  counts: escalate to `{escalation_owner}` with the journal and both readings, and this Deviation's first
  case and the journal's lines of the running process stand. Take this branch on no document that does not
  count: an older one is an earlier run's, so read the unit's next document in its place, inside this step's
  timeout. Even if no document arrived or counted, take the closing unit reading at the two-tick deadline:
  use the journal of the original invocation as a running-unit fallback only if that invocation is still
  active; otherwise classify the unit anew by step 1's Action, taking a stopped unit by its exit status to
  step 3, and escalate without repair if its state cannot be established. The closing reading is one more
  reply of the same command. The fallback is this Deviation's first case with the journal's lines of the
  running process; the escalation goes to `{escalation_owner}` with the journal and the replies; and the
  reading classifies: it gives no leave to restart a unit under the hold of step 3. The unit runs and prints
  a line every tick, `status.json` is
  fresh and `complete.instances` and `complete.volumes` read true, and `status-absent` still fires: the sealed
  status does not reach the evaluator, and step 2 does not apply. Read the journal for the tick's seal error (a
  tick whose seal fails names it on standard error and leaves no `status.sealed`; a clock that stepped back
  across a restart makes a verifier refuse the run's statuses,
  [the reconciler guide](../../agents/reconciler.md#status-output)). The reads of `status.sealed`, of its
  collection and of the evaluator's acceptance are `TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}`
  with the journal.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the unit status and the journal's excerpt, where the header's Evidence row lets it into
  `{evidence_store}`; for the directory branch, the reply of `systemctl show` at each
  boundary (`ActiveState`, `InvocationID` and `ExecMainStartTimestamp`) and the closing reading where one was
  taken, each as read, and the document the branch was taken on, or that no document counted.

### Step 2: Confirm static behavior during a control-plane outage

- **Effect:** READ-ONLY
- **Precondition:** the unit runs.
- **Target proof:** the zone's `status.json`.
- **Action:** read `complete.instances`, `complete.volumes`, `verdicts` and the shard rows' `blocker`
  (`ControlPlaneUnavailable`). Check each of the three describe calls the loop sends, since one can fail alone,
  and list every page, as the loop does: a page that fails, or a reply it cannot use, leaves the whole listing
  `Unlisted` (`ZoneListing` in `crates/kestrike-aws/src/ec2/pages.rs`):
  `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --include-all-instances --filters Name=availability-zone,Values={zone_name}`,
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name} --page-size 100` and
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`.
  Three values of `{config}` are read in this step: `pages`, for the comparison of the counts below, and
  `directory` and `status_key`, which name the file of a run's line (the Deviation). Before any of the three
  is read, establish which configuration was parsed and that it still stands. A load proves the parse, and
  this step has one: a run
  of `verdict`, made as below, that printed a first line, or that exited 2 with a `directory file: ...` or
  `status key file: ...` line other than the two on a path that is not absolute, which the loader prints only
  behind the parse of `{config}` (`fn load` in `crates/kestrike-reconciler/src/config.rs`). The unit's own
  start proves none for the file that stands at the path now: a deployment can switch a parent directory of
  `{config}` between two prepared releases, and the name and the file then both read a change time older
  than the unit's start. So an old change time is no proof that the run and the unit read one configuration,
  and a recent one shows a possible change. Two readings prove that the configuration the run parsed stands
  through the reads. Each holds the device and inode numbers and the last change of the file that `{config}`
  resolves to (`sudo stat -L -c '%d:%i %z' -- {config}`), and the device and inode numbers, the type and the
  last change of `{config}` itself and of every directory and link above it on its path, from the root down
  (`sudo stat -c '%n %d:%i %F %z' --` with each of them named). Take one just
  ahead of the run and one
  behind the last read of a value and the `stat` it serves; keep both. A value counts only where the two
  readings are equal, line for line, which sends a change between a run's load and its exit to the changed
  side, a parent directory or link switched and switched back among them.
  Where the run was left out, where it refused `{config}`, or where a
  reading fails, is not to be had or differs from the other, record the three values as unread, open
  `{config}` for none of them, make no comparison with `pages`, and route a run's line by the line alone.
  A value that counts is the run's: without a revision of the configuration known to be common to the unit's
  start and the run, record the run apart and put neither the paths it read nor its `pages` to the unit, as
  the Deviation has it.
  The loop also stops at `pages` pages of each describe action and at the listing's deadline
  ([the reconciler guide](../../agents/reconciler.md)): compare the number of volumes and instances listed with
  what `pages` of `{config}` covers for each action (the loop asks for 100 volumes a page of `DescribeVolumes`,
  1000 statuses a page of `DescribeVolumeStatus` and 1000 instances a page of `DescribeInstanceStatus`). That
  comparison reads `pages` of `{config}` as the file
  stands at the read; the unit lists with the `pages` it loaded at its start, so without a known common
  revision the comparison shows what the run's configuration covers and is not put to the unit. A first-item
  probe shows less: it
  can pass while a later page fails. The
  instance listing needs `--include-all-instances`: the loop lists stopped instances too
  (`crates/kestrike-aws/src/ec2/instances.rs`), and the CLI leaves them out by default.
  These run under the read profile and show the provider's side. They do not show the reconciler role's or an
  owner's own access. The reconciler's journal names no EC2 error: a failed call, a denial, a reply the loop
  cannot use, the `pages` stop and the deadline each end the listing `Unlisted`, with no cause kept
  (`ZoneListing`). The journal and `status.json` show such a listing only as `instances` or `volumes` absent from
  the status line's `complete=` and false under `complete`. For `enumeration-unlisted` read the owner's
  `entries.enumeration` ([reading a host report](README.md#reading-a-host-report)), which names no cause
  either. The read of a principal's failed or denied calls is `TBD - BLOCKS EXECUTION`.
  For the volume listing alone, the service's read can be made once by hand, by a process of its own, with the
  binary at the path the shipped unit's `ExecStart` names:
  `sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler verdict --config {config}` on
  `{reconciler_host}`. That process reads the instance role's credentials from the instance's metadata service
  at the run, and nothing it prints attributes its read to an authenticated principal. The read role cannot
  make this run: its one sudo rule allows the read of `status.json`
  alone ([reading the reconciler status](README.md#reading-the-reconciler-status)), and the command reads the
  directory file and the status key file as `{reconciler_user}`, neither of which it prints. It needs the sudo
  rule the Required access row names for it; where that rule is not at hand, leave the run out, and the step's
  other reads stand without it. Ahead of the run take its baseline: a document that counts for the identified
  invocation, as step 1's rule for both steps counts one, with the reply of `systemctl show` ahead of it.
  Wait for such a document, inside this step's timeout, before the run: a document read behind the run cannot
  stand for the baseline, and a run made without one is recorded apart. Before every `verdict` run, including
  the first and the one permitted retry,
  capture standard error separately from standard output in a fresh file readable only by the operator or omit
  that run if private capture is unavailable; for a configuration refusal in a form this tree's loader does
  not print, an unclassified diagnostic or an
  abnormal termination, record the status and, for standard error, only a fixed input-free label (or
  "diagnostic withheld") and its disposition, and send the whole stream, unread beyond classification, only to
  `{escalation_security}` by a protected channel or withhold it if none is available. A configuration
  refusal in a form this tree's loader prints is no such stream: its line names the place and the kind of the
  fault and no value read from the file (NO-FILE-VALUE in `crates/kestrike-reconciler/src/config.rs`, with
  `fn syntax` in `crates/kestrike-reconciler/src/file.rs`), so it is read whole, recorded and routed as every
  other line this step names, and step 3's branch for exit 2 gives the forms by which such a line is told.
  Each of the three kinds that stay under the rule can hold more than that line: a build older than the
  loader's rule printed the parser's text, which quotes the file; an unclassified diagnostic is of no form the
  program is known to print; and an abnormal termination prints what the failing statement or the runtime
  writes. The capture stays for every run, since no run shows its kind before it ends. The capture is the
  operator's own shell's and changes no `sudo` rule: make the file first (`mktemp` gives its owner alone
  access) and name it behind `2>` at the end of the command line, so that no run's standard error reaches the
  terminal. Classify a captured stream by reads that print nothing of it and are anchored where the program
  prints its label, directly behind `kestrike-reconciler:` and the path of `{config}`. No character of
  `{config}` is written into a pattern: the path stands in each as `[^:]+`, text with no colon, so a path
  that holds a character a pattern reads as an operator changes no read, and a path that holds a colon
  matches none. Count the lines first, `wc -l < <the capture>`, which prints a number alone. The program
  writes a refusal, and a failed clock, as one line (`fn report` in `crates/kestrike-reconciler/src/cli.rs`),
  and a line is released only from a capture of exactly one line: a build older than the loader's rule
  printed an unknown field's name with its line feeds, so a stream of several lines can hold lines that the
  file chose, one in a released form among them. For a capture of one line, the first read tells a
  configuration refusal by its label and exits 0 for one:
  `grep -q -E '^kestrike-reconciler: [^:]+: (configuration file: |configuration field |zone configuration refused: )' <the capture>`.
  Until the loader's rule that label alone kept the line unshown; the rule makes that unnecessary for a line
  that stands whole in one of this loader's forms, and for no other. The second read is the test of a form:
  it prints such a line and nothing else, and exits 1 for every other line:
  `grep -x -E -e 'kestrike-reconciler: [^:]+: configuration field "(region|table|state|writer|name)": invalid value' -e 'kestrike-reconciler: [^:]+: zone configuration refused: [A-Z][A-Za-z]+(\([A-Z][A-Za-z]+(\([A-Z][A-Za-z]+\))?\))?' -e 'kestrike-reconciler: [^:]+: configuration file: (a format other than 1|a value of the wrong type, an unknown variant or an unknown field at line [0-9]+ column [0-9]+|(missing|duplicate) field .[a-z_]+. at line [0-9]+ column [0-9]+|(EOF while parsing (a list|an object|a string|a value)|expected (ident|value)|invalid (escape|number|unicode code point)|number out of range|key must be a string|lone leading surrogate in hex escape|trailing (comma|characters)|unexpected end of hex escape|recursion limit exceeded) at line [0-9]+ column [0-9]+|([A-Za-z -]+|Input/output error) \(os error [0-9]+\)|the path is not absolute|not a regular file|it belongs to a user other than root and this process.s user|its group or others may write it|larger than 65536 bytes)' <the capture>`.
  A configuration refusal that the second read does not print stays under the rule with its label. Where the
  first read exits 1, the one line is shown only where its label is another one this step reads whole:
  `grep -E '^kestrike-reconciler: ([^:]+: (directory file|status key file): |the boot clock: )' <the capture>`
  prints such a line. Two kinds of stream are read whole. One is a refused command line, a capture of
  several lines: the first read exits 1 over the whole capture, its first line is the program's
  (`sed -n 1p <the capture> | grep -q '^kestrike-reconciler: '` exits 0), its second line opens the usage
  (`sed -n 2p <the capture> | grep -q -x 'usage: kestrike-reconciler init --config <file>'` exits 0), and
  every further line is a line
  of the usage, so that
  `sed 1d <the capture> | grep -c -v -x -E '(usage: |       )kestrike-reconciler (init|run|verdict) --config <file>'`
  prints 0. The other is `sudo`'s own stream, of one line or several: behind an exit 1, a stream that is not
  empty and of which no
  line opens with the program's name (`test -s <the capture>` exits 0 and
  `grep -q '^kestrike-reconciler: ' <the capture>` exits 1), as the Deviation has it for a `sudo` that
  started no run. Every other capture of several lines stays under the rule whole, a line of it in a
  released form included, and a stream that none of these reads classifies is an unclassified diagnostic and
  is not printed. The command builds the volume
  listing with the service's constructor, from
  `{config}` as the file stands at the run: at most `pages` pages of each describe action and the listing's one
  deadline for both. It calls the listing once and prints the result on standard output, the first line and
  the volume lines this step reads (`fn report` in `crates/kestrike-reconciler/src/verdict.rs`; `fn verdict`
  in `crates/kestrike-reconciler/src/process.rs` hands it standard output and prints the line of a failed
  clock on standard error). The run is not the
  unit's own read. The unit keeps the `pages`, the zone name and the `loss_ticks` it loaded at its start, and it
  may sign with credentials it holds; a run holds none at its start and reads them from the instance's metadata
  service inside its one read. The wait of at most 500 ms bounds each credential refresh and not that read,
  which the listing's deadline bounds. Where `time` stands ahead of the command, a run shorter
  than the listing's deadline (10 s) did not end there only where the host's clock did not step inside the run:
  `time` reads the wall clock, and the deadline runs on the monotonic one. A longer run rules nothing out. The
  command writes
  nothing: it opens neither `{state_dir}` nor the store table and takes no lock, so it runs beside the running
  unit, and it sends `DescribeVolumes` and `DescribeVolumeStatus` alone (the reconciler guide's
  [commands](../../agents/reconciler.md#commands) and [deployment](../../agents/reconciler.md#deployment)). Its
  first line reads `volumes=complete` with `listed=<n>`, and the command exits 0, where both actions answered
  whole and the merged listing named each volume in one form, which is the loop's own test of a volume read: each
  row the listing holds for one volume states the same state, status, attachment entries in any order, capacity
  and layout. A listed volume needs no row of the status listing (the second limit below). The first line reads
  `volumes=incomplete` with no volume line, and the command exits 5, where the listing failed or two rows of one
  volume differed, which names it in two forms; as in the journal, no cause is kept, and nothing goes to
  standard error.
  A run that exits 2 or 1 prints no line on standard output; on standard error it prints one line, and for a
  refused command line that line and the usage. A run whose standard output refuses a line can print nothing
  there as well, whatever its exit status, so a missing first line alone shows no exit 2 or 1. An exit 2 is a
  refused command line or configuration: the line names the file and the failed check as the journal's line of
  a refused start does, and step 3's branch for exit 2 lists those lines. A refusal that the run alone shows
  authorizes no repair: this step repairs nothing and leaves the unit running, and its Deviation says where
  the line goes. Where the unit's own journal or documents show that its loop refuses the directory file,
  step 1's directory branch and step 3's repair for a running unit apply, with their approval and target proof
  as they stand, beside the routing of the run's line. An exit 1 whose line reads
  `kestrike-reconciler: the boot clock: ...` is a boot clock that failed to read. `sudo` exits 1 as well where it
  refuses the command or cannot start it, with a line of its own: that run did not start. Behind a complete
  first line each listed volume has a line
  `volume=<id> state=<state> status=<status> verdict=<verdict>`, the verdict being the loop's for that volume at
  one observation: `Available`, `Impaired` or `none`
  ([the reconciler guide](../../agents/reconciler.md#verdict-output)). The lines name every volume
  `DescribeVolumes` lists for the account in the zone, the cache's and any other; a status row for a volume that
  listing does not hold adds no line. The command has two limits. First, one run is one observation: the loop
  reads a volume lost only behind at least two consecutive complete observations of state `error` with a status
  value (`loss_run` of the first line, from the `loss_ticks` of `{config}` at the run, `zone_loop/evidence.rs`)
  and the command keeps no count between runs, so a volume in state `error` prints `Impaired`, or `none` under
  `InsufficientData`, and no run prints `Lost`.
  Second, `InsufficientData` covers two cases, a status the provider reports so and a listed volume its status
  listing left out, and the verdict is `none` for both. The command reads no instance, no host report and no
  store record: it shows nothing of the instance listing and judges no shard.
- **Expected invariant:** no shard row changes `target` on control-plane evidence; a shard whose plan needs that
  evidence reads `StandbyUnknown` or `OwnerUnknown`, or carries the blocker `ControlPlaneUnavailable`; a shard
  whose plan needs none keeps its state, such as `Protected` for a live owner with a named standby
  (`zone_loop/plan.rs`); no volume reads lost from an incomplete listing.
- **Timeout:** `{control_plane_wait}`.
- **Deviation:** a describe call fails with an access denial: the principal lost an action; escalate to
  `{escalation_owner}` with the error and the principal. The three full listings pass under the read profile
  while the reconciler, an owner or a run of `verdict` still cannot list: a passing CLI listing shows the
  provider's side for the read profile and nothing of that principal's own read. That read can have met a
  denial, a failed credential read or connection, the `pages` stop, the listing's deadline, a reply the loop
  cannot use, or two rows of one volume or of one instance that differ, which for a volume names it in two
  forms. The unit and the run list through one adapter, which refuses the last two with every call allowed,
  and a CLI listing that passes can hold them as well. Neither the journal, `status.json` nor the run's first
  line tells one cause from another, except that the tick's duration can rule the deadline out for the
  reconciler's own listings: `status.json` reads it as `ended_us - observed_us`
  ([the reconciler guide](../../agents/reconciler.md#tick-timing)), a listing that ended at its deadline ran
  for the whole of it (10 s) inside its tick, and so a tick shorter than that deadline did not end a listing
  there. A longer tick rules nothing out. Name a denial only where a call's error shows one: it means the
  principal lost an action. A listing that ran past
  `pages` in one of its describe actions, or past its deadline, rests on the setting or the provider's pace: EC2
  may return fewer items a page than it is asked for, and slow pages spend the listing's one deadline, so the
  loop can fail where the CLI's listing and its counts pass. Compare the counts with what `pages` covers, name no
  cause they do not show, and escalate to `{escalation_owner}` with the counts and the status lines. A run of
  `verdict` that exits 5 shows one read of the volume listing that was incomplete, and tells no cause among
  those above, as the unit's incomplete listing tells none. It does not show that the run signed as the unit's
  role, or that a signed request was sent: a credential read that fails ends the read ahead of its first
  request. Escalate the same way, with its
  first line; where the unit's
  documents read `complete.volumes` true beside it, say so, since the run's failure is then the run's own and not
  the unit's listing. A run that exits 0 while `complete.volumes` of the document read before the run reads false
  shows one volume read that completed after that tick's, and nothing of the unit's own listing. In each
  document this comparison uses, the one read before the run and the next one, read the directory's admission
  first: where `directory_version` reads null, or the shard rows read `Unobserved` with source `Directory` or
  `Succession`, that tick refused its directory file and made no listing, so its false `complete.volumes` shows
  no failed volume listing, and step 1's directory branch applies. The wait and the escalation that follow are
  for a tick that admitted its directory. Where that
  incomplete volume listing is this step's only finding, read the next document the unit publishes, inside this
  step's timeout, before escalating it: where it reads `complete.volumes` true, the unit's listing completed
  again; where it still reads false, or the unit publishes none inside the timeout, escalate as above with the
  documents and the run's first line. A denial, a failed instance listing and an owner's failed listing are
  escalated as above without that wait. Whether `{config}` changed after the unit's start is read behind the
  run, from three readings: `sudo stat -c '%F %z' -- {config}` and `sudo stat -L -c '%z' -- {config}`, the
  last change of the name and of the file it resolves to (its content, owner or mode), of which the later
  counts, and the start of the unit's process, which loads `{config}` once, at that start. Take the start
  once ahead of the document read before the run and once behind the last document this comparison uses,
  each time together with the unit's state and `InvocationID` in one reply, as step 1's rule for both steps
  has it: `systemctl show -p ActiveState -p InvocationID -p ExecMainStartTimestamp kestrike-reconciler`. The
  run can have read another configuration than
  the unit's, or the documents can be of two runs of the unit, in each of six cases: the later change is at
  or after the start, which prints in whole seconds, so that a change inside the start's second counts as
  after it; the two readings of the start differ; a reading fails; a step of the wall clock between the
  times cannot be ruled out, since each of these times is that clock's; a document this comparison uses
  is older than the start; or at either reading the unit does not read `active`, or its `InvocationID` at the
  second differs from the first reading's. Two equal readings of the start, with one `InvocationID` and the
  state `active` at both readings, show that one invocation of the unit ran from the first reading to the
  second,
  and not that the running process published the first document: a document counts as that process's only
  where its `observed_at_us`, the tick's start on the wall clock
  ([the reconciler guide](../../agents/reconciler.md#status-output)), falls at or behind the end of the
  second that the start read ahead of it prints, so that a document dated inside the start's second does not
  count. In each of the first four cases escalate on the unit's documents and record the run apart. In the
  fifth, wait inside this step's timeout for the unit's next document and compare with that one, or escalate
  on the unit's documents and record the run apart; take step 1's directory branch on no document older
  than the start. In the sixth this step's Precondition no longer holds: the comparison counts for nothing,
  record the run apart, and take step 1 again to classify the unit before any repair. Outside the six cases
  the readings still show no common configuration: a change time older than the start is no proof that the
  run and the unit read one configuration, since a deployment can switch a parent directory of `{config}`
  between two prepared releases and leave both change times old, and a recent one shows a possible change.
  The service prints no revision of the configuration it loaded, so the read that would tie the two is
  `TBD - BLOCKS EXECUTION`. Without a revision of the configuration known to be common to the unit's start
  and the run, record the run apart there as well, and put neither the paths it read nor its `pages` to the
  unit. A run that prints no
  first line and exits 2 or 1 made no volume read: keep what it printed on standard error, which is one line
  or, for a refused command line, that line and the usage under it, and which for a refused `{config}` in a
  form this tree's loader does not print, or an
  exit 2 that may be one, is kept whole and unread beyond its classification for `{escalation_security}`
  alone, change nothing and
  leave the unit running.
  The command keeps its exit status where standard error refuses its line (`fn report` of
  `crates/kestrike-reconciler/src/cli.rs`), so an exit 2 or 1 whose standard error is empty, cut short or
  none of the lines this step names shows no file, no clock and no `sudo`: it is an unclassified diagnostic,
  and the rule ahead of every run holds its standard error, for an exit 1 as for an exit 2, which may be a
  refused `{config}`. Read no more of it than its classification takes, keep the status and standard output,
  and run the command once more, captured as every run is and never on the terminal, since the command only
  reads. Classify the further run by its own status and by the file and the failed check its line names,
  where the label stands as the program prints it, directly behind `kestrike-reconciler:` and the path of
  `{config}`, and not as words found elsewhere in the line: a run so classified takes its own branch, with
  every report, read of metadata and party that branch owes. A `directory file: the path is not absolute` or
  `status key file: the path is not absolute` line is no failed check of a key file: it names a value of
  `{config}` and asks no `stat`, as below. A further run that is a refused `{config}` in a form this tree's
  loader does not print or may be a refused `{config}`,
  is cut short, is none of the lines this step names or ends with a status other than 0, 5, 2 and 1
  stays under the rule and is passed on as no diagnostic of a key file. Where both runs classify nothing,
  escalate to `{escalation_owner}` with the status of each run, standard output and where each stream went,
  and send both runs' standard error whole and unread to `{escalation_security}` alone by a protected
  channel, or withhold it where none is at hand. The further run never releases the first run's stream:
  that run stays under the rule, and `{escalation_owner}` gets its status, standard output and where its
  stream went. No third run is made, and no run of `verdict` gives leave for a repair.
  A failed clock goes to `{escalation_owner}` with the line. A `sudo` that refuses the command or cannot start
  it started no run: its line is `sudo`'s own, where what the command prints on standard error opens with
  `kestrike-reconciler:`. Record it as no run of `verdict` and leave the run out, as the Action says of a
  rule that is not at hand; the step's other reads stand without it. An exit status other than 0, 5, 2 and 1
  is none that `verdict` returns (the exit codes of `crates/kestrike-reconciler/src/cli.rs`): the process
  ended another way, such as a panic, a signal or a start that failed ahead of the command's first statement.
  Read no line of such a run as a first line or a verdict; keep the
  status and standard output, hold its standard error under the rule ahead of every run as an abnormal
  termination's, change nothing, leave the unit running and escalate to
  `{escalation_owner}` with the status, standard output and where standard error went. An exit 2 goes by the
  file and the check its line names, in every case and whatever
  the unit shows of its directory file, and the run's refusal alone authorizes none of step 3's repairs. A
  run checks `{config}`, then the directory file, then the zone's values, then the status key file, then
  that the zone's name extends the region's name, and names the first check that fails and no other
  (`fn load` in `crates/kestrike-reconciler/src/config.rs`).
  The unit's loop also holds each reread of the directory file to the directory it last admitted
  (`fn admit` in `failover/zone_loop/observe.rs`), and a run holds it to none; the unit rereads the path it
  loaded at its start, and a run reads the path that `{config}` names at the run. So the unit can refuse by
  succession a directory file that a run accepts, a run can refuse a status key file or a `{config}` that
  changed after the unit read it at its start, and where both refuse a directory file, neither line shows
  that the file and the failed check are the same. Where the unit refuses its directory file as well (its
  journal prints a line `directory file {directory_file}: ...` at each tick, or its documents read
  `directory_version` null or `Unobserved` with source `Directory` or `Succession`), step 1's directory
  branch applies, with step 3's repair for a running unit, its approval and its target proof, on the unit's
  own journal error. It applies beside the routing of the run's line and not in its place, for a
  `directory file: ...` line as for a `status key file: ...` line and a line on `{config}`. A refused
  command line and a refused `{config}`
  (`configuration file: ...`,
  `configuration field ...` or `zone configuration refused: ...`) go to `{escalation_owner}` with the line,
  which for a refused `{config}` is the line whole where it stands in a form this tree's loader prints,
  and a refused command line with the usage under it; a
  `{config}` that another user owns or that its group or others may write goes to `{escalation_security}` as
  well, with its owner, group and mode (`sudo stat -c '%U %G %a %F %s' -- {config}`). For a refused
  `{config}` in any other form, which an older build printed and which can quote the file, or an exit 2 that
  may be a refused `{config}`, route and record by the exit status and the fixed label
  alone (`configuration file:`, `configuration field` or `zone configuration refused:` as the line opens, or
  "diagnostic withheld"): copy no other part of that line or of the stream into the ticket, a journal excerpt
  or `{evidence_store}`; send what the run printed on standard error, whole and unread beyond its
  classification, a further run's with it,
  to `{escalation_security}` alone by a protected channel, and where none is at hand withhold it and
  escalate by the status and the label. A
  `directory file: the path is not absolute` or `status key file: the path is not absolute` line names a
  value of `{config}` and no file: the loader refuses such a path ahead of any open, so read no file's
  metadata for it and route it as a refused `{config}`, with the line, which is a fixed sentence of the
  file reader and quotes nothing. For every other
  `directory file: ...` or `status key file: ...` line, the file the run refused is the one `{config}` named
  at the run: its directory file is the file that `directory` of `{config}` names, and its status key file
  the one that `status_key` names (`fn load` in `crates/kestrike-reconciler/src/config.rs`). Read the
  value that names the line's file from `{config}` ahead of the `stat`, under the Action's rule for a value
  of `{config}`: the run's own line proves the parse, and the reading taken just ahead of the run is
  taken again behind this value's read and the `stat`. Read the owner, group, mode, type
  and size of the file at that path with the same `stat`, which shows no content; read, print or copy no part
  of the file. That `stat` reads the name: where the type reads `symbolic link`, the owner and mode are the
  link's own, while the program checks the file it opened behind the link (`fn read` in
  `crates/kestrike-reconciler/src/file.rs`). Read the file the name resolves to as well,
  `sudo stat -L -c '%U %G %a %F %s' -- <the path>`, and judge by that reading alone whether a key file was
  readable; where it is not to be had, record the target as unverified, and report no key file as readable
  on a link's own mode. Where the path that `directory` names differs from `{directory_file}`, say so in the evidence
  and attach no reading of `{directory_file}` to the run's line. Where the two readings of `{config}`
  differ, or a reading, the value or the `stat` is not to be had, record the value and the file's metadata as
  not read and route by the line alone; every report the line itself owes stays owed. A file that its group
  or others could read was open to them: the report that step 3's last case under exit 2 owes goes to
  `{escalation_security}` and `{key_custodian}`, with the owner and mode as found. The `stat` shows the file
  as it stands at that read, and the run's line keeps no mode. Where the line reads
  `it belongs to a user other than root and this process's user`, `its group or others may write it` or
  `a key file must belong to this process's user and grant no group or other permission`, the run opened
  the file as `{reconciler_user}` ahead of every check on it and printed the line behind that open
  (`fn read` in `crates/kestrike-reconciler/src/file.rs`): at the run an account other than the file's owner
  opened it, or its group or others held a permission on it. The report to `{escalation_security}` and
  `{key_custodian}` is owed for every such line, on the directory file and on the status key file, as a
  possible exposure of the keys, not a proved one, with the request to replace them that step 3's last case
  under exit 2 words, whatever owner and mode the reading shows now, a mode narrowed since among them; it goes
  apart from the routing of the failed check and beside it, with the reading as evidence. Every other line of those
  two files goes to the parties step 3 names for it, or to `{escalation_owner}` where step 3 names a repair
  and no party, with the line and that reading. Where step 3 names the party by the list that holds an entry
  or a line, which neither the run's line nor this step's reading shows, as for a `host 0` or a missing or
  repeated `host`, or by its rule on the components of the file's path, which the `stat` of the last file
  does not show, as for a `Permission denied` or the line on a key file's owner and permissions, the line
  goes to `{escalation_owner}`, `{escalation_security}` and `{key_custodian}`.
- **Retry or reconcile:** one further run of `verdict` for a run that exits 2 or 1 with no line this step
  names, captured as every run is and never with standard error on the terminal, a further run that
  classifies itself taking its own branch, as the Deviation has it, and no run behind that one; none for
  every other branch.
- **Rollback or roll-forward:** none.
- **Evidence:** the documents, the status lines and the CLI call's error; the number of volumes and of
  instances each CLI listing returned, with the `pages` of `{config}` they were compared with, or that `pages`
  was not read, and whether a revision of the configuration common to the unit's start and the run was known
  or the run was recorded apart; for a describe call that failed with an access denial, the action, the error whole and, where
  the error names one, the principal; for a run of
  `verdict`, the baseline document read before it, or that the run was made without one and is recorded
  apart, its exit status, its duration where taken, and its first line or,
  where it printed none, what it printed on standard error where that line is one this step names, a
  refusal of `{config}` in a form this tree's loader prints among them (one line, or for a refused command
  line that line and the usage); for a
  configuration refusal in any other form, an unclassified diagnostic or an abnormal termination, the status,
  standard output
  with no line of it read as a first line or a verdict, and for standard error only its fixed label, or
  "diagnostic withheld", and its disposition, a further run that classifies itself being recorded as its own
  branch records it; with these, the readings of the change times of `{config}`, among them the two around
  the run and the value reads (just ahead of the run, and behind the last value read and its `stat`) with the
  load that proves the parse, or that the three values (`pages`, `directory` and `status_key`) were recorded
  as unread and why, and the reply of
  `systemctl show` at each boundary (`ActiveState`, `InvocationID` and `ExecMainStartTimestamp`),
  each as read; for a
  `sudo` that started no run, its line; for a run that exits 2 over `{config}`, the directory file or the
  status key file,
  the path read, which for those two files is the value of `directory` or of `status_key` in `{config}`,
  and, where the directory file's differs from `{directory_file}`, that it does; the file's owner, group,
  mode, type and size as found, of the name and, for a link, of the file it resolves to, or that the target
  is unverified, or that the line named a path that is not absolute
  and no file was read, or that the metadata was not read and why; and for a key file found readable by its
  group or others, or refused behind its open by one of the three lines the Deviation names for it, whatever
  owner and
  mode the reading shows, the line and the report to `{escalation_security}` and `{key_custodian}` as a
  possible exposure, with its request to replace the keys and that reading. No
  part of a key file's content reaches
  `{evidence_store}`.

### Step 3: Restart a stopped service

- **Effect:** REVERSIBLE while the service only reads, as on this tree: it writes no store record and sends no
  mutating provider call ([the reconciler guide](../../agents/reconciler.md)). A service that actuates continues
  pending creates, attaches, detaches, flips and retirements at its start, and no stop returns those: for such a
  service this step's effect class and approvals read `TBD - BLOCKS EXECUTION` until the change that opens the
  production gate names them ([RB-activation](RB-activation.md)).
- **Precondition:** the unit is inactive, failed, or restarting after an exit 1 or any other exit outside 2 to 4
  (`Restart=always`, `RestartSec=30`); or step 1 found a running unit whose loop refuses the directory file.
- **Target proof:** the exit status from step 1.
- **Action:** first read whether
  [RB-store-degraded step R1](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) recorded this
  unit and still holds it. Its target is every unit whose configuration names the store table of a restore: a
  unit that step stopped, one it stopped between two runs, and one it found stopped and left as it was. Each of
  them is held stopped until one of two ends: the reopen step, which no runbook has on this tree, or step R1's
  rollback, which returns the units before a planned restore that did not take place. For a unit under the hold
  this step starts nothing and repairs nothing, whatever the exit status reads; the hold is
  [the restore section's](RB-store-degraded.md#store-restore). Read the hold and its end from step R1's evidence,
  which names each unit, its state before the stop and, where the rollback ran, its time and what it did with
  each unit. A unit the rollback returned or left as it was is held no longer, and this step applies to it. The
  unit's own fields show neither the hold nor its end: a clean stop exits 0 and leaves a `status.json` whose
  `client` reads `Admitted`, and a unit stopped between two runs or found stopped keeps the exit status of its
  last run. For every unit not under the hold, by exit status:
  - 1, or a stop: `sudo systemctl start kestrike-reconciler` (the unit restarts by itself after 30 s).
  - 2: the journal's line names the failed check after the path of `{config}`, and its prefix names the file. A
    line with the usage text under it is a command-line error: the unit's `ExecStart` is not the shipped one.
    This step repairs no unit file; keep the unit stopped and escalate to `{escalation_owner}` with the line.
    Each repair below needs `{approver}`, who checks the change against the journal's error and the file as
    found.
    - `configuration file: ...`, `configuration field ...` or `zone configuration refused: ...`, a refused
      `{config}`. This tree's loader prints such a line in these forms alone, and none of them holds a value
      read from the file (NO-FILE-VALUE in `crates/kestrike-reconciler/src/config.rs`; `fn syntax` in
      `crates/kestrike-reconciler/src/file.rs` cuts the parser's text down):
      `configuration field "<field>": invalid value`; `zone configuration refused:` with the names of one
      check and neither a digit nor a brace; and `configuration file:` with a fault of the file itself
      (`the path is not absolute`, an operating-system error that ends in `(os error N)`,
      `not a regular file`, `it belongs to a user other than root and this process's user`,
      `its group or others may write it`, `larger than 65536 bytes`), with `a format other than 1`, or with
      a parse error that ends in `at line L column C` and reads
      `a value of the wrong type, an unknown variant or an unknown field`, `missing field` or
      `duplicate field` with a field's name, or a fault of the JSON text. The test of a form is the second
      read of step 2's Action, over the stream of one start and only where that stream is one line:
      `journalctl -u kestrike-reconciler _SYSTEMD_INVOCATION_ID=<the start's InvocationID> -o cat`, piped
      once into `wc -l` and once into that read, with no file named. Of the faults of the JSON text the read
      takes the ones the parser words in letters and blanks alone, and every other one stays with the forms
      it does not print. A refusal of
      `{config}` in any other form is not this loader's and can quote the file: a build older than this rule
      printed the parser's text whole, the file's `format` number (`format N, expected 1`) and a zone
      refusal's numbers between braces, and it printed an unknown field's name with its line feeds, so that
      its refusal can run over several journal lines of which the first alone carries a label. Such a
      refusal, in the journal of this start or of an earlier one, and
      the refused file itself are handled as step 2 handles a stream under its rule ahead of every run. Copy
      no part of such a refusal beyond its opening phrase, and no part of a refused `{config}` as found, into
      the ticket, a message, a stored journal excerpt or `{evidence_store}`; record the exit status, the
      opening phrase as the refusal's fixed label, or "diagnostic withheld", and where each went; and send the
      journal's excerpt that holds it, and the file as found where a party asks for it, whole and unread
      beyond this classification and the repair's own check, to `{escalation_security}` alone by a protected
      channel, or withhold them where none is at hand. A journal excerpt is stored or sent only where it holds
      no such refusal, which two counts show without printing a line. The first read of step 2's Action, with
      `-c` in place of `-q`, counts the excerpt's lines under the three labels
      (`journalctl -u kestrike-reconciler -o cat --since '{since}'` ahead of a pipe into it), and the second
      read, with `-c`, counts the ones of them in this loader's forms. Where the two counts differ, the
      excerpt holds a refusal in another form and is handled whole as above, or is taken again from behind
      that start, where the counts are equal. A refusal in such a form has no repair in this step: keep
      the unit stopped and escalate to `{escalation_owner}` with the exit status and the label. For a line in
      this loader's forms:
      keep a copy of the file as found beside `{config}`, under its owner and mode, change only the field,
      owner or mode the error names, and
      start; the copy put back undoes the repair, and the service reads the file only at a start. A
      `configuration file: ...` line that names none of the three has no repair in this step: a `{config}` that
      is absent (`No such file or directory`), is no regular file (`not a regular file`) or is larger than the
      service reads (`larger than 65536 bytes`), and a parse error that names a line and column and no field,
      which is what an unknown field and a value of the wrong type read.
      A file of another format has none either: `a format other than 1`, or a parse error that names a missing
      `format`. Such a file was written for another build, and a changed `format` leads to errors that each
      name one more field to add or take out. Keep the unit stopped and escalate to `{escalation_owner}` with
      the line. A
      `zone configuration refused: ...` line carries the name of the first check of the zone's values that
      failed (`ConfigRefusal`), which is not always a field of `{config}`. `Zero(<field>)`, `FreshPeriods`,
      `LossTicks`, `DetachSettle`, `CreateAttempts`, `HostHold`, `PopulationCap` and `PairCap` each name one
      field; `PairCap` is the owners' `registrant_max` below 3. `Name` and `Directory` name the fields `name`
      and `directory`, whose change is no repair of this step. `Zero(PopulationCap)` names a field of
      `{config}` only where the file holds `population_cap`: with the field absent the cap is the directory
      file's shard count, so the line names a directory file that lists no shard, and no change of `{config}`
      repairs it. Every other name states a relation between two or more values, such as `Tick` (`tick_us`
      above `report_period_us`), `Calls`, `Backoff`, `Silence`, `SilentPeriods`, `AttachStuck`, `Dwell(...)`,
      `Overflow`, `Bounds(...)` and `Layout(...)`, and neither the line nor this host says which
      of the values is the wrong one. A line of that kind, and a `Zero(PopulationCap)` beside a `{config}` with
      no `population_cap`, have no repair in this step: keep the unit stopped and escalate to
      `{escalation_owner}` with the line. A change of the file's owner or mode follows the path rule of the
      status key file's case below; a path that fails the rule, a command that fails or a second reading that
      shows another file has no repair: keep the unit stopped and escalate to `{escalation_owner}` and
      `{escalation_security}` with the path's reading. A repair that
      would change `state`, `region`, `table`, `zone`, `name`, `directory`, `status_key` or `writer` is no repair
      of this step. The first five point the service at another store, zone or state directory, and `directory`
      and `status_key` at another directory file or key file. `writer` is the number under which a verifier
      looks up the status key and keeps its replay state
      ([the reconciler guide](../../agents/reconciler.md#status-output)), and nothing on this host but `{config}`
      states it. Keep the unit stopped and escalate to `{escalation_owner}`. A `{config}` that another user owns
      (`it belongs to a user other than root and this process's user`) or that its group or others may write
      (`its group or others may write it`) has no repair in this step either: another writer can have set any
      of those fields, and a change of the file's owner or mode would start the service on them. Read its owner,
      group and mode (`sudo stat -c '%U %G %a %F %s' -- {config}`), keep the unit stopped and escalate to
      `{escalation_owner}` and `{escalation_security}` with that reading.
    - `directory file: ...`, a refused directory file. The file holds the report key and the planned-request
      key of every listed host, and the service takes it only from a regular file that `{reconciler_user}` owns
      and that grants its group and others no permission. Before any edit of `{directory_file}` under
      `{directory_lock}`, match the file the failing run read with it. A running unit's line names its file:
      `directory file <path>: ...` prints the path the unit loaded at its start and rereads at each tick
      (`fn read_directory` and the succession line of `fn run` in `crates/kestrike-reconciler/src/run.rs`); go
      on only where that path is `{directory_file}`, character for character, since a unit whose line names
      another path refuses a file other than the one under the lock. A start that refuses names `{config}`
      alone: its line reads `kestrike-reconciler: <the path of {config}>: directory file: ...` (`fn main` of
      the reconciler's `main.rs` prints a load error behind the configuration's path), and the file it read
      was the one that `directory` of `{config}` named at that start (`fn load` in
      `crates/kestrike-reconciler/src/config.rs`). No reading taken behind that start shows that `{config}`
      still stands as the start parsed it: an old change time proves no such thing (step 2's Action). So
      the repair rests on a load that is observed, and not on the failed start: one run of `verdict`, by the
      command and with the
      capture of step 2's Action and with no baseline document, between that Action's two readings of
      `{config}`, with a reading of `{directory_file}` beside each
      (`sudo stat -L -c '%d:%i %z' -- {directory_file}`). Go on only where the run exits 2 with
      a `directory file: ...` line that is the failed start's line, byte for byte
      (`journalctl -u kestrike-reconciler _SYSTEMD_INVOCATION_ID=<the failed start's InvocationID> -o cat | cmp - <the capture>`
      exits 0 and prints nothing), the readings are equal, and `directory` of `{config}`, read
      under that Action's rule, is `{directory_file}`, character for character. The observed run then shows
      that a load of `{config}` as it stands refuses `{directory_file}` with that line. It does not show
      which file the failed start read, and the repair answers the observed run's line: `{approver}` checks
      the change against that line. Read `{directory_file}` once more ahead of the edit, under the lock, and
      edit nothing where that reading differs. Where the line is not at
      hand, the path or the value is another than `{directory_file}`, the run cannot be made or prints
      another line, or a reading fails, differs or is not to be had, the failing run's file is not shown to
      be the file under the lock: edit nothing, leave the unit as it is and escalate to `{escalation_owner}`
      with the line and the readings. By the error:
      - An error of the content that names what to change and lies outside the key lists: a named field other
        than `format`, `report_keys`, `request_keys` and the fields of their entries, the number or the instance
        of a host in `hosts`, a shard, or a `refused: ...` that carries a host or a shard, or `RolesMax` (the
        field `host_roles_max`), and is none of the five of the key case below. Repair it under
        [the directory-file edit rules](README.md#editing-the-directory-file): hold `{directory_lock}`, change
        only what the error names, raise `version` by one, write and compare the new file, and rename it over the
        old one; the previous content at a higher version undoes it. The rules' status proof needs a running
        tick, which a unit stopped on exit 2 does not give, so the approver's check stands in its place. Then
        start.
      - A key error has no repair in this step. It is every error of `report_keys`, of `request_keys` or of
        one of their entries: `the report key of host N` or `the request key of host N` (a key that is not 64
        lowercase hexadecimal digits); a parse error that names `report_keys` or `request_keys`; a missing or
        repeated `key`; a missing or repeated `host` whose line lies in one of the two lists; `host 0` where
        the entry with host 0 is an entry of those lists; and `refused: MissingKey(..)`, `ForeignKey(..)`,
        `DuplicateKey(..)`, `SharedKey(..)` or `UnlistedKey(..)`. Each asks for a key's value, for the host a
        key belongs to or for a choice between keys, the approver's check reads no key, and the service takes
        any key of the right form. A new key value enters the directory file only with `{key_custodian}`'s key
        as its target proof, and no step gives one to a stopped unit.
        [Step F2](#step-f2-correct-the-directory-key) writes a listed host's report key alone, behind step F1's
        finding of a refused report tag, which a stopped unit does not give. No step replaces a listed host's
        planned-request key: `TBD - BLOCKS EXECUTION`.
        [RB-host-replacement](RB-host-replacement.md#step-3-add-the-replacement-host) writes both keys of a new
        host. Keep the unit stopped and escalate to `{escalation_security}` and `{key_custodian}` with the
        line: the escalation ends this procedure.
      - `a key file must belong to this process's user and grant no group or other permission`, or
        `Permission denied`: read the file's owner, group, mode, type and size, which shows no content
        (`sudo stat -c '%U %G %a %F %s' -- {directory_file}`). Where `{reconciler_user}` or root owns the file,
        neither its group nor others may write it, the owner and mode explain the error, and the path passes
        the path rule of the status key file's case below, the same rules
        write it again with `version` raised by one and no other change, owned by `{reconciler_user}` at mode
        0600; then start. A path that fails the rule, a command that fails or a second reading that shows
        another file has no repair: keep the unit stopped and escalate to `{escalation_security}` and
        `{key_custodian}` with the path's reading. The line on a key file's owner and permissions owes the
        report of the last case under exit 2 whatever this reading shows, and so does a file that its group or
        others could read.
      - A file that another user owns (`it belongs to a user other than root and this process's user`) or that
        its group or others may write (`its group or others may write it`) has no repair in this step. Its keys
        can be another writer's, a rewrite at mode 0600 would carry them to the service, and the approver's
        check of the change reads no key. Keep the unit stopped and escalate to `{escalation_security}` and
        `{key_custodian}` with the owner, group and mode as found. Each of the two lines owes the report of
        the last case under exit 2 as well: this escalation is for keys that can be another writer's, and that
        report for keys that may have been read.
      - `zone N, the configuration's zone is M` has no repair in this step. The file is another zone's, or
        `{config}` names another zone's file. A `zone` changed in the file would run this zone's service over
        the other zone's shards and keys with every check passed, and a change of `{config}`'s `zone` or
        `directory` is no repair of this step. Change neither value, keep the unit stopped and escalate to
        `{escalation_owner}` with the error.
      - Every other reading has no repair in this step: a file that is absent (`No such file or directory`), is
        no regular file (`not a regular file`) or is larger than the service reads
        (`larger than 4194304 bytes`), a file of another format (`format N, expected 2`, or a parse error that
        names a missing `format`), a parse error that names a line and column and no field (a JSON syntax
        error, a value of the wrong type, an unknown variant or an unknown field), `refused: TooMany`, which
        judges the whole listing (more hosts, keys or shards than a directory may hold) and names no entry, and
        an error that the owner and mode do not explain. A file of format 1 holds
        report keys alone: a changed number leaves its planned-request keys missing, and the key case above
        gives every new key to `{key_custodian}`. Keep the unit stopped and escalate to `{escalation_owner}`.
    - `status key file: ...`: the file that `status_key` of `{config}` names failed its read or its content check
      (`fn status_key` in `crates/kestrike-reconciler/src/config.rs`). The service takes the reconciler key
      only from a regular file that `{reconciler_user}` owns, that grants its group and others no permission, and
      that holds 64 lowercase hexadecimal digits and at most one newline after them
      ([the reconciler guide](../../agents/reconciler.md#status-key-file)). Never print, copy or edit the file's
      content, and put no part of it into `{evidence_store}`. Read the file's owner, group, mode, type and size,
      which shows no content:
      `sudo stat -c '%U %G %a %F %s' -- <status key file>`.
      This step repairs the owner and the mode alone, and only where the file passes the service's rule for an
      input it trusts: a regular file of 64 or 65 bytes that `{reconciler_user}` or root owns and that neither
      its group nor others may write. Its error reads
      `a key file must belong to this process's user and grant no group or other permission` or
      `Permission denied`. The repair names the path again, as root, so the path has a rule of its own. Read
      every component of it, `sudo namei -l -- <status key file>` (on a host with no `namei`, the `stat` above
      for each directory in turn), and go on only where every directory on the path belongs to root or
      `{reconciler_user}`, neither its group nor others may write it, and the last component is the regular
      file read above and no symbolic link. An account that can write one of those directories can put another
      file or a link under the name between two commands, a `chown` as root follows a link, and the service's
      next start opens whatever the name then holds. Change the owner without following a link,
      `sudo chown -h {reconciler_user} -- <status key file>`, and the mode as the service's user, who can
      change only a file of its own: `sudo -u {reconciler_user} chmod 0600 -- <status key file>`. Read the file
      again with the `stat` above: it shows the same regular file of the same size, owned by
      `{reconciler_user}` at mode 600. Then start. The owner as found undoes the repair; a mode that granted
      the group or others a permission is never put back. A path that fails the rule, a command that fails and
      a second reading that shows another file have no repair: keep the unit stopped and escalate to
      `{escalation_security}`. A file that its group or others could read was open to them, and each of the
      three lines that the reader prints behind its open shows a file that may have been read, whatever this
      reading shows: the last case under exit 2 applies to both. Every other reading has no repair in this
      step. A file
      that another user owns
      (`it belongs to a user other than root and this process's user`), or that its group or others may write
      (`its group or others may write it`), can hold another key than the reconciler's, and a change of its
      owner or mode would hand that key to the service. A file that is absent (`No such file or directory`), is
      no regular file (`not a regular file`), holds another size (`larger than 65 bytes`) or fails the digits
      (`expected 64 lowercase hexadecimal digits`) holds no key the service takes, and no operator act supplies
      one. An error that the owner and mode do not explain has no repair either. Keep the unit stopped and
      escalate to `{escalation_security}` and `{key_custodian}`. `the path is not absolute` names the value of
      `status_key` itself: it is the `{config}` case above.
    - A key file that may have been read: a directory file or a status key file that its group or others
      could read was open to them, on a stopped unit and on a running one, and a key file that the reader
      refused behind its open may have been, whatever a later reading shows. The reader opens a key file as
      `{reconciler_user}` ahead of every check on it and prints three of its lines behind that open, from the
      opened file's own owner and mode (`fn read` in `crates/kestrike-reconciler/src/file.rs`):
      `it belongs to a user other than root and this process's user`, `its group or others may write it` and
      `a key file must belong to this process's user and grant no group or other permission`. Each of the
      three, on the directory file or on the status key file, from the unit's start, from a tick of its loop
      or from a run of `verdict` (step 2), shows that at that read an account other than the file's owner
      opened it, or that its group or others held a permission on it: a possible exposure of the keys, not a
      proved one, which a mode narrowed since does not take back. Whether a key file was readable is judged
      on the file its name resolves to: where the `stat` of the name reads `symbolic link`, that owner and
      mode are the link's own and the reader checked the file it opened behind the link, so read the target
      (`stat -L` with the same format) or record it as unverified, and report no key file as readable on a
      link's mode; no repair of this step follows a link, as the path rule has it. For each such line, and
      for each key file
      found readable, report the file to `{escalation_security}` and `{key_custodian}` as a possible
      exposure, not a proved one, with the line and the owner
      and mode as found, and ask `{key_custodian}` to replace the keys: the
      report key and the planned-request key of every listed host for the directory file, the reconciler key
      for the status key file. The report is owed apart from the routing of the failed check and beside it:
      whatever the cases above did with the file, a repair or an escalation with no repair, whatever owner and
      mode a reading shows now, and whether or not the start succeeds. The repair above closes the file and
      not the exposure: a copy taken before stays good until the keys are replaced where they are checked.
      That replacement is `TBD - BLOCKS EXECUTION`: no step of these runbooks replaces
      a key at the hosts or at the verifier of the status. On this tree the start goes ahead before it. The
      service only reads and takes no host report, so nothing here checks a report; a status sealed under the
      reconciler key and a request sealed under a planned-request key are checked outside the service, and a
      stopped unit ends no use of a copy. For a service that takes host reports or actuates, the start after
      such a finding reads `TBD - BLOCKS EXECUTION` with the rest of this step's effect. A start that succeeds
      does not end the report: the exposure stands until `{key_custodian}` confirms the replacement.
  - A running unit whose loop refuses the directory file (step 1): the same repair of the directory file,
    behind the match of the path in the unit's own line with `{directory_file}` that the directory file's case
    asks ahead of any edit, with
    `{approver}` and under the same rules, and the unit left running. A unit whose line names another path is
    left running with no edit and escalated, as that match has it. A file that another user owns or that its
    group or others may write has no repair here either, and neither has a change of `zone` in a file of
    another zone: leave the unit running and escalate as that case says. The report of the last case under
    exit 2 is owed here as for a stopped unit, for each of its three lines in the unit's journal and for a
    file found readable. For a key error the one repair here is
    the restore of the last admitted content named below, its keys included; this step writes no new key value
    (the key case above).
    The rules' status proof cannot hold here
    either: the refusal gives the `Unobserved` rows that proof excludes, and the last admitted status can be
    older than the bad file. In its place `{approver}` checks the change against the journal's error and the last
    content the loop admitted, which is the previous file where an edit broke it (the rules' last line: restore
    the previous content at a version above both). With no copy of an admitted content the repair has no
    target proof: stop and escalate to `{escalation_owner}`. The loop rereads the file at its next tick; the next
    document reads the new `directory_version`, and `complete.instances`, `complete.volumes` and
    `complete.store` read true again where no listing or store read fails. `complete.reports` stays false
    while the admitted directory lists a host in the zone: the report source answers `Unreachable` for every host
    on this tree ([the reconciler guide](../../agents/reconciler.md#status-output)), so a false
    `complete.reports` does not show that the repair failed.
  - 3: read the alarm in the last line `ClientWithdrawn: the store client's alarm reads ...` of the stopped run
    (`journalctl -u kestrike-reconciler -n 50`); a `status.json` that disagrees is stale. `Regression`,
    `Checkpoint` or `Namespace`: do not start; follow [RB-store-degraded](RB-store-degraded.md#store-restore).
    `Log`: first read the watermark's link count, `sudo stat -c %h {state_dir}/watermark`. A count above 1: a raise
    refused the file for a second name, the disk needs no repair, and the branch below for exit 4 with
    `the watermark file has more than one hard link` applies. A count of 1: repair the disk under `{state_dir}`;
    start once only when the original table is unchanged and
    `{state_dir}/watermark` is the file the service last wrote (no restore, snapshot or rename touched it since the
    service started). A readable file does not show this. A lost or replaced file, or a cause you cannot confirm:
    keep the unit stopped and follow [RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file).
  - 4 with `the watermark file has more than one hard link`: `{state_dir}/watermark` has a second name, as `ln`,
    `cp -l` or `rsync --link-dest` gives a file. The service writes the watermark in place, which would change the
    bytes under that name too, so it refuses the file
    ([the reconciler guide](../../agents/reconciler.md#state-directory)). An exit 3 with `Log` whose file reads a
    link count above 1 arrives here too, and its start keeps the `Log` branch's two conditions: the original table
    is unchanged, and no restore, snapshot or rename touched the file since the service started. The refused file
    decodes and holds every raise the service recorded, so it is the watermark to keep: restore nothing, run no
    `init`, and leave the entry `{state_dir}/watermark` itself as it is. Read the count
    (`sudo stat -c %h {state_dir}/watermark`) and the file's mount point
    (`findmnt -n -o TARGET -T {state_dir}`),
    and list the file's names: `sudo find <mount point> -xdev -samefile {state_dir}/watermark`. For each listed
    name other than `{state_dir}/watermark`, establish what made it and what reads it. A name that nothing reads,
    such as a backup: with `{approver}`, who checks the name against the listing, remove it (`sudo rm -- <name>`).
    When the count reads 1, start. A backup that is still wanted is taken again as a copy
    (`sudo cp -p {state_dir}/watermark <name>`), which is a file of its own. A name inside another service's state
    directory, a name whose use you cannot establish, a listing that shows fewer names than the count, or a count
    that stays above 1: keep the unit stopped and escalate to `{escalation_owner}` with the count and the listing.
  - 4 with `another process holds the directory's lock` (`StateError::Busy` in
    `crates/kestrike-reconciler/src/state.rs`): a live process holds the directory's `flock`, and no repair of
    the directory ends that. Leave the directory and its files unedited. Find the holder: `sudo lsof {state_dir}`
    lists the processes with the directory open, and `ps -o pid,lstart,args -p <pid>` shows each one's start and
    command. A reconciler process of this host started outside the unit: stop it (`sudo kill -TERM <pid>`; it
    reads only, as this step's effect states), wait until `sudo lsof {state_dir}` lists no process, then start the
    unit. The unit's own main process (`systemctl show -p MainPID kestrike-reconciler`): the service runs; start
    nothing and return to step 1. A holder you cannot name, or one on another unit or host: keep the unit stopped
    and escalate to `{escalation_owner}` with the listing.
  - 4 with any other cause: read the cause in the journal's line `state directory: ...`. The directory
    failed a check, or a publish failed: repair the state directory as
    [the reconciler guide](../../agents/reconciler.md#state-directory) states, then start. The directory ran before
    and holds no `watermark`, or the repair would put another `watermark` file in place: keep the unit stopped and
    follow [RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file). Restoring a `watermark`
    file is that step's act, with its two approvals, and no part of this step. Never run `init` over a directory
    that ran before.
  - Any other exit status, or a death by a signal (`systemctl status kestrike-reconciler` reads `code=killed`
    or `code=dumped`; a Rust panic exits 101): record the status and the journal's last lines
    (`journalctl -u kestrike-reconciler -n 50`). The unit restarts by itself after 30 s; when it is stopped,
    start it once. When the next run also ends by exit 1, by another status of this branch or by a signal, the
    same one or another (a panic after a kill, say), stop the unit (`sudo systemctl stop kestrike-reconciler`) so that it does not
    restart every 30 s, and escalate to `{escalation_owner}` with both runs' journal lines.
- **Expected invariant:** the service reloads the recorded watermark before its first request and prints a line per
  tick.
- **Timeout:** two tick periods (`tick_us`, default 10 s).
- **Deviation:** it exits again with the same status, or two runs in a row end by exit 1, by another status
  outside 2 to 4 or by a signal, whether or not the two match: stop the unit
  (`sudo systemctl stop kestrike-reconciler`) and escalate to `{escalation_owner}`.
- **Retry or reconcile:** one start per repair; one run of `verdict` for the match of a refused start's
  directory file, and no further one.
- **Rollback or roll-forward:** `sudo systemctl stop kestrike-reconciler`; after a repair, also the file as
  found put back (`{config}`), the previous content at a higher version (the directory file) or the owner as
  found (the status key file). A mode that granted the group or others a permission of a key file is never put
  back. A removed name of the watermark file is taken again as a copy
  (`sudo cp -p {state_dir}/watermark <name>`), never as a link.
- **Evidence:** the start time and the first status line; for a repair, both persons and the error. For
  `{config}`, the repaired file, which the service loaded, and of the file as found what the repair changed,
  by the name the error gives, its owner, group, mode and size, and where its copy is kept. The copy itself,
  and every journal excerpt that holds a refusal of `{config}` in a form this tree's loader does not print,
  stay out of
  `{evidence_store}`, with the label and the disposition of each recorded, as the Action has it. For the
  directory file, the failing run's line and the match of its file with `{directory_file}`: the path in a
  running unit's line, or for a refused start the run of `verdict`, its line, the readings of `{config}` and
  of `{directory_file}` and the `directory` value read; or that the match was not made and nothing was
  edited. With it, the change
  with every key left out, and for each key that
  changed its host and a SHA-256 of the key ([evidence](README.md#evidence)); a key changes in this step only
  where the running-unit branch restores the last admitted content. The full copies stay in the file's own
  protected directory and never reach `{evidence_store}`. For the status key file, the error, the reading
  of its path and the file's owner, group, mode, type and size before and after; no part of its content reaches
  `{evidence_store}`.
  For a `{config}` or a directory file that this step refuses for its owner or its write permission, the error
  and the file's owner, group, mode, type and size as found, and for a directory file or a `{config}` repaired
  in its owner or mode the reading of its path and the same reading of the file before and after. For a key
  file found readable by its group or others, or refused behind its open by one of the three lines of the last
  case under exit 2, at a start, at a tick or by a run of `verdict`, whatever owner and mode a reading shows:
  the line, the reading and the report to
  `{escalation_security}` and `{key_custodian}` as a possible exposure, with its request to replace the keys.
  For a removed name of the
  watermark file, the link count and the listing of the names before, each removed name, both persons, and the
  count after.

### Step 4: Reconcile provider operations left unknown

- **Effect:** READ-ONLY
- **Precondition:** the service runs again.
- **Target proof:** the zone's `status.json`.
- **Action:** watch the shard rows over the next ticks. The loop reconciles without an operator: an issued create
  repeats its token on the restarted loop's first actuation, and attach and detach steps read the volume's
  attachment listing before they ask again (`crates/kestrike-aws/src/ec2/actions.rs`,
  `failover/zone_loop/actuate.rs`, RECORD-SETTLED). On this tree the service sends no mutating call, so nothing is
  left unknown; the step applies once the production gate opens.
- **Expected invariant:** the warm-up hold reads on (`holds.warm_up`) until the settle time passed and each source
  read complete once; with the report source answering `Unreachable`, it stays on while the directory lists a host
  in the zone.
- **Timeout:** `{warm_up_wait}`.
- **Deviation:** a shard row reads `Replacing` with `phase` `Issued` for many ticks: its creates keep failing or
  returning an unknown outcome. A token EC2 dropped shows instead as two or more volumes under one token value; see the
  orphan cleanup procedure [RB-orphan-cleanup](RB-orphan-cleanup.md). With one volume or none under the token, no
  step of this procedure repeats a create. The journal names no create error: a create that returns no volume
  reads `CreateError::Unknown` to the loop, whatever the provider answered
  (`crates/kestrike-aws/src/ec2/actions.rs`), and the read of the provider's create errors is
  `TBD - BLOCKS EXECUTION`. Escalate to `{escalation_provider}` and to `{escalation_owner}` with the rows, and
  stop.
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the documents.

### The status-absent window

`status-absent` reads a zone's status absent after 60 s without a new accepted status on the evaluator's receive
clock. Keep `tick_us`, plus the tick's own duration and the collection delay, below that window. After a wall-clock
step back across a restart, a verifier can refuse the new run's statuses as `Duplicate` until a new seal carries a
stamp above the lowest it kept; correct the clock against a trusted source and keep the verifier's replay state
([the reconciler guide](../../agents/reconciler.md#status-output)).

## A report the reconciler refused

`report-forged` (page, from the telemetry guide): the loop refused a host report whose tag failed under the report
key the directory holds for the report's host (`failover/report.rs`, `Reader::accept`). The cause is a key the
directory and the host disagree on, after a key change on one side, or a report the host's key did not seal.

### Step F1: Compare the keys

- **Effect:** READ-ONLY
- **Precondition:** `zones.events.refused.tag` rose.
- **Target proof:** the host whose report was refused: `TBD - BLOCKS EXECUTION`. No output names the host of a
  refused report: the sealed status carries only the count, and the service prints one status line per tick and
  no line for a refused report (`serve` in `crates/kestrike-reconciler/src/run.rs`).
- **Action:** compare the host's entry in `report_keys` of `{directory_file}` with the key the host derives
  (`TBD - BLOCKS EXECUTION`: no command prints a host's report key); read the directory's `version` history for a
  key edit. On this tree the reconciler's report source answers `Unreachable` for every host, so no report reaches
  the tag check and `report-forged` cannot fire from the service.
- **Expected invariant:** a refused report changes no state of the loop.
- **Timeout:** none.
- **Deviation:** the keys agree: treat the report as forged; escalate to `{escalation_security}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the directory versions and the alarm record of `report-forged`; the journal holds no line for a
  refused report.

### Step F2: Correct the directory key

- **Effect:** REVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step F1 found the directory's key stale; `{approver}` agrees.
- **Target proof:** the host number and its current key from `{key_custodian}`, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks.
- **Action:** `TBD - BLOCKS EXECUTION` while step F1 cannot compare the keys. Once it can: write the host's key into
  `report_keys` as [editing the directory file](README.md#editing-the-directory-file) states. The loop forgets the
  report state of each host whose report key changed.
- **Expected invariant:** the host's next report is accepted, and its second accepted report takes the host out
  of the count `zones.hosts.silent` and, beside a running instance, gives it a live verdict on the same tick. On
  the key change the loop forgets the host's report state and ends its run of refused reports (`admit` in
  `failover/zone_loop/observe.rs`). The first report the loop accepts after that sets the host's baseline, and
  the next one that advances its sequence stamps the advance (`ReportMemory::advance` in
  `failover/zone_loop/evidence.rs`). A host with no advance counts silent (`ZoneLoop::tick` in
  `failover/zone_loop/mod.rs`) and has no live verdict: short of `retired`, beside an instance the listing shows
  running with its checks not impaired, it reads unknown, and from the stamp on it reads live (`host_evidence`
  in `failover/zone_loop/evidence.rs`). The loop forgets the host's state on the tick that admits the new
  directory version, which `directory_version` in `status.json` shows, so from that tick to the stamp the host
  does not read live. `status.json` gives the verdicts as counts of the zone (`verdicts`), not by host. The
  reading that shows this host's acceptance: on a tick at the new `directory_version` whose
  `complete.instances` reads true, `live` under `verdicts` equals the number of hosts of this zone that
  `{directory_file}` lists short of `retired`, so every such host, this one included, reads live. Where another
  host of the zone does not read live, the counts cannot single this host out: `unknown` falling by one and
  `live` rising by one inside the timeout agrees with the acceptance and does not prove it, since another host's
  verdict can move on the same ticks, and the record states the acceptance as not read.
  `zones.events.refused.tag` stands still. It and `zones.hosts.silent` stand in `status.sealed` alone, and the
  command that shows a sealed field reads `TBD - BLOCKS EXECUTION`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)): until it exists neither sealed
  field is read, and the record of the step says so beside the `verdicts` reading.
- **Timeout:** one report period for a new refusal to count; two report periods for the acceptance to show, since
  the first accepted report after the key change sets the baseline alone.
- **Deviation:** refused again: escalate to `{escalation_security}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** the previous key at a raised version.
- **Evidence:** both persons, both version numbers and a SHA-256 of each key, never the key, and
  `directory_version`, `complete.instances` and `verdicts` of the tick read for the acceptance, beside the
  number of this zone's hosts the file lists short of `retired`.
