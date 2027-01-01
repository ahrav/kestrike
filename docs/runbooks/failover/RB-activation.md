# RB-activation: opening the production gate

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 298 |
| Status | DRAFT |
| Outcome | Every condition of activation that no code enforces is confirmed and recorded before the change that opens the production gate or a production gate of a sealed kind (step 9), that ships or enables an owner process or its supervisor under a gate an earlier change opened, that wires or enables the reconciler service, a caller of `ZoneLoop::open_deploy` or a request transport under a gate an earlier change opened, that ships or enables a production build that seals a host report under a gate an earlier change opened, or that gives an ungated pairing write a caller outside the zone loop's actuation (step 8), ships; or the gate stays closed and no such owner process, supervisor, service, transport, report-sealing build or caller ships, or is wired or enabled. Behind step 13's signature, a change of an input that step 12's retake rule names or that the record of one of steps 1 to 11 names ships once each step that the Applies to row selects for it is taken again and step 13 is signed again; or it does not ship, and no owner process starts, restarts or takes over a shard warm on a host that a changed input of step 12's retake rule bears on. On an open gate, whether or not such a change is proposed, step 11's per-release entry passes for a release and its send, its `Resume` or its move of a host outside the gate goes on at the step of RB-wave or RB-rollback that asked for the entry; or the entry records why it failed and RB-wave or RB-rollback withholds the send, the `Resume` or the move at that step. Ahead of each install of a reconciler executable at the path its unit starts, step 11's status reader entry shows the evaluator's reader for the schema that executable seals, or records the check as waived, and the install goes on; or the entry records why it failed and that executable is kept from that path, or is taken out of it again by a put-back that is read back; behind a put-back that fails or is cut, the file at that path is recorded as unconfirmed. The entry holds no start. |
| Applies to / excludes | A change that gives one of `HostGate`, `StandbyGate` and `OperatorRelease` a production constructor, ships an owner process or its supervisor, or lets the reconciler service actuate, alone or with the others, and a change that ships or wires such a part ahead of its gate enters with the change that opens that gate; a change that ships or enables an owner process or its supervisor under a gate an earlier change opened; a change that wires or enables the reconciler service, a caller of `ZoneLoop::open_deploy` or a request transport under a gate an earlier change opened; a change that ships or enables a production build that seals a host report under a gate an earlier change opened; a change that opens a production gate of a sealed kind (step 9); and a change that gives an ungated pairing write a caller outside the zone loop's actuation, an operator's retire command among them. Behind step 13's signature it applies also to a change of an input that step 12's retake rule names, wherever it is made, and to a change of an input that the record of one of steps 1 to 11 names. A change that this row's first sentence admits runs from step 1, and it also takes again each later step whose recorded input it changes. Every other such change takes again, in step order, each step whose recorded input it changes, step 12 among them where its retake rule names a changed input, and then step 13 once; it enters at the first of them. Each step so taken holds by a new pass of its Action, with every reading that the Action asks for but the one that step 12's retake rule keeps from the record, and a Precondition that reads false for the change closes none of them. A directory version, a reported digest and a stored record that change by a step of another runbook are no such change. The ungated pairing writes are the seven that take no gate and take a volume and a shard from their caller as separate inputs: `Reconciler::provision_first`, `Reconciler::provision`, `Reconciler::record_attach_bound`, `Reconciler::retire`, `Reconciler::retire_spare`, `Reconciler::add_spare` and `Reconciler::create_shard` (step 8). On an open gate it applies also to a release sent through [RB-wave](RB-wave.md) step 2 or [RB-rollback](RB-rollback.md) step 2, to an installed release ahead of its `Resume` (RB-wave step 6, RB-rollback step 3) and to one ahead of a move of a host outside the gate (RB-wave step 3, RB-rollback step 3), whether or not such a change is proposed: that release takes step 11's per-release entry alone. On a closed gate as on an open one it applies also to each install of a reconciler executable at the path its unit starts, an install, an upgrade or a rollback of the reconciler service alone and one that a change which enters at step 12 brings among them: that install takes step 11's status reader entry alone, which on an open gate also makes the comparisons of the staged executable's declared set, and a start of the file that stands at that path takes none. Excludes the readiness gates of `verification/readiness/failover.json`, which `bash scripts/tool.sh readiness judge --inputs F` judges through `judge` of `crates/kestrike-tools/src/readiness/receipt.rs`. Excludes also a constructor of `HostGate` or `StandbyGate` that compiles only under the lab cfg `kestrike_lab`, which is no production constructor, and a binary whose default build holds its refusal alone, which is no shipped owner process or supervisor. The exclusion of a build made with the lab cfg holds under three conditions. A setter of the cfg built it: on this tree that is the lab step of the `workspace` lane alone, and a lab run of the hardware sweep becomes a setter when a role's lab build names the owner binary's package with a target directory of its own. Every artifact of the build stays on the test host that built it and runs there alone. None is shipped, released or enabled as a production artifact. A build made with the lab cfg that does not meet all three, or is not known to meet them, is moved, released and run nowhere. Step 13 decides the change that would open a default build, and it waives none of the three for a lab build. The change that makes such a constructor, or such a binary's serving path, compile in a default build gives a gate a production constructor or ships an owner process: this procedure applies to it, and step 13 decides it. |
| Entry conditions | A change that opens one of the gates or a production gate of a sealed kind, that ships or enables an owner process or its supervisor under a gate an earlier change opened, that wires or enables the reconciler service, a caller of `ZoneLoop::open_deploy` or a request transport under a gate an earlier change opened, that ships or enables a production build that seals a host report under a gate an earlier change opened, or that gives an ungated pairing write a caller outside the zone loop's actuation, is proposed. Behind step 13's signature, a change of an input that step 12's retake rule names, wherever it is made, is proposed. Behind step 13's signature, a change of an input that the record of one of steps 1 to 11 names is proposed: the Applies to row selects the steps it takes again. A directory version, a reported digest and a stored record that change by a step of another runbook are no such change. For step 11's per-release entry: an open gate, and a release to send through RB-wave step 2 or RB-rollback step 2, to resume through RB-wave step 6 or to move a host to outside the gate through RB-wave step 3 or RB-rollback step 3, that holds no format comparison record of its own or whose deployment differs from its deployment evidence. For step 11's status reader entry: a reconciler executable is to be installed at the path its unit starts. Step 12's architecture condition stands for every change whose deployment can run an owner process: a warm deployment on AArch64 needs the three conditions of check 12.12's Pass on each host, and one on x86-64 needs the reading of the daemon's writer in machine order and the commit of the owner's reader that step 12 states (checks 12.13 and 12.14). For step 5's check of the alarm evaluator and the alarm catalog as a pair: a switch of the catalog that the deployment's evaluator loads to one of another SHA-256, or of that evaluator to another build, a reload and a rollback of either among them, is proposed, with or without a change that this row's other sentences name. |
| Global abort | Any step below whose Precondition holds for the change fails or reads `TBD - BLOCKS EXECUTION`: a gate that is closed stays closed, no change ships or enables an owner process or its supervisor under a gate an earlier change opened, no change wires or enables the reconciler service, a caller of `ZoneLoop::open_deploy` or a request transport under such a gate, no change ships or enables a production build that seals a host report under such a gate, and no caller of an ungated pairing write outside the zone loop's actuation ships; and behind step 13's signature, no owner process starts, restarts or takes over a shard warm on a host that a change of an input that step 12's retake rule names bears on. Behind that signature, a change of a recorded input does not ship until each step that the Applies to row selects for it holds by a new pass of its Action and step 13 is signed again; a per-release entry or a status reader entry of step 11 that is taken alone keeps its own rule, which follows. On an open gate, a per-release entry of step 11 that fails or reads `TBD - BLOCKS EXECUTION` leaves the release without the format comparison record or the deployment evidence its send, its `Resume` or its move of a host outside the gate needs: the entry records why it failed, and RB-wave or RB-rollback withholds that act at the step that asked for the entry. A status reader entry of step 11 that fails, or that needs a read step 11 marks as blocking, holds the install of its executable and no start: the entry records why it failed, the running service stays as it is where the entry made no rename or its read of the running file behind a put-back or a removal shows no run of the file taken out, and the file at the unit's path is the one that stood there ahead of the entry, or none where none stood there, where the entry made no rename or its put-back, the sync behind it and the read-back of the path passed; behind a put-back that fails or is cut that file is unconfirmed, a file that a writer without the unit's lock placed there is left in place, and the entry escalates in both cases as step 11 states. A put-back of the replaced file that completes a failed upgrade or rollback, as step 11 states it, takes no reader check. |
| Required access | The proposed change, the fleet's deployment configuration, `{config}` and `{directory_file}` of each zone, and `{report_viewer}`. The stored shard records whose format step 11 reads, and the stored receipts and shard records that step 2's table reads: `{store_read_role}`. For step 2's table: root on each host of a listed disk, and on `{reconciler_host}` the sudo right to read `{directory_file}` as `{reconciler_user}`. The release descriptor, the executable of each digest, the `kestrike-inspect` file of each build whose declared set step 11 reads and the command that prints a release's listed sets, which step 11 reads, and their access: `TBD - BLOCKS EXECUTION`. A build's declared set, which step 11 reads: `kestrike-inspect format-set`, run from that build, under the marks of step 11's Action. Each other program of a build prints that set by its own word `format-set`, under the SHA-256 of the file the kernel started, which is the program's own where it is started by the path of its executable (`kestrike-bind format-set`, `kestrike-client format-set`, `env -i {soak_executable} format-set`, `kestrike-reconciler format-set` and `kestrike-record format-set`), started from the executable of the digest by a user who may read and execute that file, on a host that shows the kernel's process files at `/proc`, with no privilege and no other file, the soak program's under an empty environment alone, which holds neither `KESTRIKE_MAPPINGS` nor `KESTRIKE_DEVICE_ACCEPTANCE`, since an executable of it built before the program read its command line runs the mode its environment selects, and by `{soak_executable}`, the absolute path of the `kestrike-soak` executable of the digest under check, so that no search path chooses the program; for a build whose program answers no such word, an owner build that is no lab build and an artifact built before the word among them: `TBD - BLOCKS EXECUTION`. The words `kestrike-inspect formats listed` and `kestrike-inspect formats compare`, which step 11 names, with read access to the files of sets they are given and no other access. The word `kestrike-inspect formats built`, which step 11 names, with read access to the build record, the laid files and the captured prints it is given and no other access, and the tool `bash scripts/tool.sh build-record write`, which step 11 names, in a checkout of the build's commit, as a user who may build there and make the build's directory. The reconciler service's running build and each reconciler executable the service's deployment can start, which steps 11 and 13 read, and the read that binds a deployed report-sealing build's digest to its source revision, which step 11 reads, and their access: `TBD - BLOCKS EXECUTION`. The first two are read by `kestrike-reconciler running-file`, run on `{reconciler_host}` as `{reconciler_user}` or as root, with read access to each kept copy it is given: the kernel checks the word's read of the running process's link, and a read that it refuses prints `unread` on the `running` line with the system's error. Their mark stands until a run of the word on a deployment is recorded, and the kept copies it reads are the ones its command line names, a list that rests on the operator's naming. Each listed host's launch record, which step 11 reads and `{approver}` reads again at step 13's signature, and its access: `TBD - BLOCKS EXECUTION`. On a lab host, for one volume, what that volume's supervisor recorded of its newest start: `kestrike-owner launch --config FILE`, a word of a lab build of the owner's program alone, started from that build's executable by the user that holds the volume's lab configuration and state directory. The word needs a configuration and places that the build's word `status` admits. The admission opens, reads and parses the configuration's file, a regular file of that user or of root that no group and no other user may access, in a directory private to that user. It walks the state directory that file names by its metadata, holds it private to that user and opens it as a directory. That directory's store may be absent; where an entry stands at its name, the admission opens it as a directory through the state directory, with no link followed. Of the key file's place it checks the file's directory, private to that user, the file's own name and its staging name by their metadata alone, with no byte of a key read and with no need for the key file to exist. The word also needs the kernel's process files at `/proc`, its table of mounts and its overflow user ID among them, and, for three digests, a readable image of its own, a readable file at its executable's path and a readable supervisor's record in that state directory; a user who may read those three and does not pass that admission gets the configuration's refusal and no line. The word takes no lock and makes no entry, and it writes to its two inherited output streams alone, so it leaves the record's bytes as they stood where neither stream is directed into the record or into another file it reads: direct both elsewhere. It is no read of a listed host's launch record, as step 11's Target proof states. Each listed host's deployment record, each zone's set of retired hosts, which is the hosts its `{directory_file}` lists `retired` with the hosts that the deployment's records show retired from the zone, and each retired host's deployment record, which step 11 reads and its retired-host evidence rule reads again at each use of the deployment evidence, and their access: `TBD - BLOCKS EXECUTION`. The reads of step 12 on each host that runs an owner process, a host of a zone's directory whose launch record shows one among them (its architecture, its clock daemon's package and running executable, the daemon's arguments and configuration files, the reading of that executable's writer in machine order, the read that binds each owner executable's digest to its source revision and the proof that the revision holds the commit of the reader's repair, the deployment's evidence that binds each owner reader's paths to the daemon's segment and the hypervisor's device, the sources of the contracts' rate-error bounds, of the daemons' declared values and of the hosts' suspends, and the preflight's three reads), and the reread of each host's architecture, its daemon's running executable digest, its daemon's arguments and configuration files, the four reads of chronyd of check 12.8, its order of starts, its time source with its leap-second policy, the compared links of its time namespace (the clock daemon's `ns/time`, each running owner process's `ns/time` and the `ns/time_for_children` of each process that starts an owner, and the `ns/time` link of each role of step 1 that runs there, the supervisor's core, the host agent, each owner process and each standby, beside that of the host's first process), the launch configuration of each role of step 1 whose changed start a retake of step 12 recorded and, where that record holds it, the `ns/time_for_children` link of the process that starts the role, read again until the role's first process under the changed configuration has run and its own `ns/time` link is recorded, each owner process's configured clock contract, the deployment revision, the change's commit, the owner processes each host runs with each one's executable digest from its launch record, the builds each one's supervisor would start, the read, independent of both lists, of the hosts that run or can start an owner process, the revision that executable is built from and the commit of the reader's repair that it holds, the paths, the settings, the user and the access each owner's reader takes, the objects those paths resolve to in each owner's mount view, the deployment's evidence that binds those paths to the daemon's segment and the hypervisor's device, the deployment's records of the retained state's contracts and of its writing hosts' time sources and leap-second policies, daemon executables with the values they declared, owner executables, owner readers' bindings to the daemon's segment and the hypervisor's device and the time namespaces its writers ran in, and the source of each contract's rate-error bound, of each daemon's declared error bound and drift rate and of each host's suspends, or the maintainers' recorded decision on them, with the three reads taken again and each running owner reader's current reading, that `{approver}` makes at step 13's signature, and their access: `TBD - BLOCKS EXECUTION`. Each owner reader's own reading behind its construction with its bounds and the evidence that its monotonic sample preceded it, the read of the objects that the probe's paths and each owner's paths resolve to, each host's time source with its leap-second policy, the deployment's records of the contract in effect when each retained checkpoint or suffix was written and its record, across the lineage of the retained state, of the contract and of each writing host's time source and leap-second policy, daemon executable with the values it declared and owner executables, and the maintainers' recorded decision on the rate-error bound, on the daemons' declared values and on the suspend premise where no source shows them, which step 12 reads, and their access: `TBD - BLOCKS EXECUTION`. The read, independent of the deployment's configuration and the zones' directories, of the hosts that run or can start an owner process, which step 12 reads, and its access: `TBD - BLOCKS EXECUTION`. For step 11's status reader entry: the reconciler executable to be installed; on `{reconciler_host}`, the journal of the unit `kestrike-reconciler` and the right to read the unit's state, the file its `ExecStart=` names, by its SHA-256, and the executable of the unit's running process, `/proc/PID/exe` with the unit's `MainPID` for `PID`, as root or as the service's user; root there for the entry's acts in the directory of the unit's path, the staged copy, the kept name, the syncs and the rename, and write access to `{hold_file}` there, the unit's lock as [RB-store-degraded step R1](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) states it, and a user other than root to run the staged file with `--version`; the right to restart the unit behind an upgrade or a rollback; and the evaluator's readers, whose read and access wait with step 11's mark on that read. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{escalation_owner}` approves; `{approver}` checks each step's evidence. |
| Highest effect and overlays | IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (step 13, the decision to open the gate or to ship a change that opens none) |
| Execution ownership | `{runbook_owner}` executes; `{approver}` checks. For step 11's per-release entry and its status reader entry, `{oncall}` executes and `{approver}` checks. |
| Verification | A record of each step's evidence, signed by both persons. The record is one JSON file, and `bash scripts/tool.sh activation-records -h` states its form. `bash scripts/tool.sh activation-records check --record FILE --partial` checks the steps the record holds so far; the same command without `--partial` checks the whole record of steps 1 to 12. Either reads this runbook from the commit that `--commit` names, or from HEAD of the checkout it runs in, so a record is checked with `--commit` and the commit it was written against. The check reads the record's form, its completeness and its signers, and resolves no run, decision or commit that the record cites. It reads no entry of checks 12.1 to 12.14, so a record whose step 12 holds none of them can pass it: the two persons read those. A whole record passes unsigned, with the line `handed over`, whether its steps read `holds`, `precondition-false` or `blocked`: the two persons read each step's result in the record. With `--operator FILE`, the operator file's path, the check binds step 13's two role slots to the persons that file lists for each, in the form `bash scripts/tool.sh activation-records -h` states, and a whole record that two of them signed, one from each slot's list, passes with the line `two-person`. The check refuses every name under `signed_by` with exit status 1 where no `--operator` is given, where a signer is no person the file lists for a slot, and where a step of the record reads `blocked`. A pass shows that the signers' names match that file, and proves neither who wrote a name nor that step 13's reread was made. |
| Escalation | `{escalation_owner}` |
| Entry points | A proposed gate-opening change, a proposed change that ships or enables an owner process or its supervisor under a gate an earlier change opened, a proposed change that wires or enables the reconciler service, a caller of `ZoneLoop::open_deploy` or a request transport under a gate an earlier change opened, a proposed change that ships or enables a production build that seals a host report under a gate an earlier change opened, or a proposed caller of an ungated pairing write outside the zone loop's actuation, an operator's retire command among them. Behind step 13's signature, a proposed change of an input that step 12's retake rule names, wherever it is made. Behind step 13's signature, a proposed change of an input that the record of one of steps 1 to 11 names enters at the first step that the Applies to row selects for it. A directory version, a reported digest and a stored record that change by a step of another runbook are no such change. A release to send, to resume or to move a host to outside the gate on an open gate, from RB-wave step 1, 2, 3 or 6 or RB-rollback step 1, 2 or 3, enters at step 11's per-release entry. An install of a reconciler executable at the path its unit starts, from the reconciler guide's Deployment, enters at step 11's status reader entry. No alarm links this procedure. |
| Evidence | The record of steps 1 to 13, in `{evidence_store}`. For step 11's status reader entry taken alone, the record that step's Evidence names for the entry, in `{evidence_store}`. |

Each step is a blocking check: the code does not enforce its condition, so the gate opens only once a person has
confirmed it. Steps 1 to 12 are READ-ONLY: they read what each step's target proof and action name and change nothing.

On this tree no production path reaches an owner process (`HostGate::qualified` and `HostGate::serving`, the
gate's two test constructors, are `#[cfg(test)]`, and its one other constructor, `HostGate::lab`, compiles under
the lab cfg `kestrike_lab` alone, in a lab build, which no shipped binary is; `host/gate.rs`) or a reconciler
write. The gated writes take a
`StandbyGate` or an `OperatorRelease`: `StandbyGate::qualified`, the standby gate's one test constructor, and `OperatorRelease::diagnosed`, the one constructor of the operator's release, are `#[cfg(test)]`, and the
standby gate's one other constructor, `StandbyGate::lab`, compiles under the lab cfg `kestrike_lab` alone, in a lab build, which no shipped binary is
(`failover/reconcile.rs`). Nine writes of the same file take no gate: `Reconciler::create_first`, `provision_first`, `create_shard`, `provision`,
`record_attach`, `record_attach_bound`, `add_spare`, `retire` and `retire_spare`. No production binary calls them: the zone loop
reaches `record_attach`, `add_spare`, `retire` and the two halves of `retire_spare`, `judge_spare` and
`retire_judged`, only from its actuation, which takes a
`StandbyGate`, and the service runs the survey alone. Below the host module the entry points of the owner sequences are private to the library: the `run` of `failover::fresh::Fresh`, of `failover::restart::Restart`, of `failover::takeover::Takeover` and of `failover::single_reach`'s `Restart` and `Fresh`, the takeover's `nominated` and `at_mark`, `ServingAuthority::restarted` and `activated`, and the store client's `take_over`. Outside test code their callers are `recover` and `stand_by` of `host/recover.rs`, which take a `HostGate`, and the constructors of `host::inputs`, which build the takeover's value; the cases of `sequences_closed_tests.rs` hold each declaration to `pub(crate)` and read the sources compiled outside the library for the forms of their names that the guard's documentation lists. These writes stay public below the host module and take no gate: the store client's `Client::create`, `create_shard`, `replace`, `replace_all`, `bump` and `bump_bound`; the road by which the soak owns a volume, `Client::bump`, `Session::activate`, `Machine::gated`, `ServingAuthority::new` and `Volume::attach`, with the attached volume's own public methods that take no gate, `owner_poll` among them, while its `format` and `begin_replay`, and the owner's, are private to the library; `Owner::start`; the soak's run and its device acceptance mode, `soak::soak_bound` and `soak::device_acceptance`, with the `soak::Soak` that the run steps over an attached volume; and the store client's open, `Client::open`, which makes its watermark log durable through `WatermarkLog::reload`, as `FileLog`'s `record` and `raise` write that log, and sends no store write. Of the binaries a default build makes, the reconciler service calls `Client::open` and hands the client to the zone loop, and `kestrike-soak` calls `soak::soak_bound` and `soak::device_acceptance` on the mappings its operator names; no other calls one of them, and `kestrike-measure` is built under the feature `measure` alone. This list is a record and grants no write. Every runbook step that drives a reconciler write or an
owner process reads `TBD - BLOCKS EXECUTION` until the change names its command. Steps that control the
reconciler unit or edit its configuration or the directory file run on this tree, under their own target proofs
and approvals. A lab build is no production path: `HostGate::lab` and `StandbyGate::lab` compile only under the
lab cfg `kestrike_lab`, which no manifest, Cargo configuration, workflow or unit file sets, so a constructor
compiled only under that cfg is no production constructor. The binary `kestrike-owner` holds its refusal alone
in a default build, so it is no shipped owner process or supervisor. Under the lab cfg it answers fourteen words,
`init`, `reset`, `format-set`, `retire`, `abandon`, `run`, `supervise`, `status`, `launch`, `start`, `kill`, `supervised-restart`, `stop` and `page`. `run` judges its command line, the configuration that line names, that configuration's key file and the values its start is planned from, reads the mark of the boot under the state directory's owner lock, verifies the state directory's assignment, builds both gates from that assignment's qualification (`HostGate::lab` and `StandbyGate::lab`; outside the lab cases `run` and the construction of the supervisor's host agent in `bind/mod.rs` call the first, and `run` and `abandon` call the second), opens the file store's client and starts the dataplane with the owner's stage, whose claim of the mapped device holds the function at the recorded address, ahead of every acquisition, to the mark of the instance that the record's bind bound, and is refused over a record of mappings format 4, which states no mark. Behind a claim that held it calls the incarnation function (`incarnate` of the host module) and runs one incarnation of an owner on a lab host; a default build compiles none of it. `init`, `reset` and `format-set` construct no gate and reach no owner process, device or reconciler write: `init`
writes a lab host's principal key file, its host key and an assignment the host signs itself, through a signer
that compiles for tests and under the lab cfg alone, `reset` empties a volume's
store records, their watermark and its local records, those in each `owner.<k>` of a drive that several owners share among them, empties in place the supervisor's record and the open
file of the state directory where they stand, leaves the kill file of a lab exercise as it stands, and seeds nothing, and `format-set` prints the format set the build declares, under the SHA-256 of the file the kernel started, which is the program's executable where it is started by its path, and writes no file. `retire --config FILE --shard ID --volume ID` runs `Reconciler::retire`, and `abandon --config FILE --shard ID --volume ID --others N` runs it for the volume that the shard's receipt records, where ID names it, and then `Reconciler::abandon`, under a standby gate from the state directory's verified assignment. The two work on that directory's file store under its owner lock, and open no device and no store table. `supervise` opens no device and starts `run`
as its child: it is the owner's supervisor on this tree, a parent process that starts the next incarnation
behind an end of its child (step 1 states its policy, the two ends no start follows and its unit's settings). The owner program serves no local drive in any build on this tree, for one owner or for several: the serving gate refuses the drive, and a run of several owners then ends with status 2 and a line that holds `this build's serving gate refuses a drive of kind`. A figure on such a drive comes from the measuring program. A unit of several owners has its own stop time in a drop-in ahead of its first start, `TimeoutStopSec=` with 526 s for 2 owners, 662 s for 4 and 934 s for 8 ([the stop of several owners](RB-hold-device.md#the-stop-of-several-owners)). One owner of several can end for good while the others serve. Its child has not ended, so `supervise` starts nothing and the unit reads active; a line of the run holds `starts no more` with that owner's index and the cause. Nothing serves its range until the process starts again: the range's shard has no standby, and no command starts one owner alone. Leave the process running and choose the time, since a stop of the unit ends every owner of the drive. At that time stop the unit. Where a line of the run holds `its next start follows a reset`, run `reset`, which empties the store of every owner of the drive, stop each client of those owners and wipe the metadata prefix of every range, as this section states for a new cycle: over the roots that stand there each owner opens `refused MetadataOutcome::OtherDevice`, parks and serves nothing. Then start the unit, and follow the line of that start where it asks for a reboot ([one owner of several](RB-hold-device.md#one-owner-of-several-that-share-a-drive)). Two ends have no entry of their own in the host's report. Where an owner ends in the last two seconds of a process that then keeps its devices and parks, no start follows: the process's own line names the end, and no row reads the parked process; its ranges fall silent, and `shard-silent` counts them for their zone. A range that waits for the first range's format has no entry either: owner 0's entry carries the alarm of its own end (`owner-ended-fault`, a ticket, where its start was refused ahead of a status), and the process's line names the range that waits. `status` prints, from the
supervisor's record, the newest start with its latest phase, the newest end with its `label=` word as the record holds it and the withdrawal label of the
last tenure that withdrew ahead of it (neither the phase nor that label for a unit of several owners: [one owner of several](RB-hold-device.md#one-owner-of-several-that-share-a-drive)), and the newest sixteen lines of another tag that the newest start's child printed,
and opens no device. The record carries no number of its format, so the build that reads it can hold fewer exit labels than the build that wrote it. Where the word of the last `end` line is a label's word, ASCII lowercase letters and `-`, that the reading build's table does not hold, `status` prints that end under the word: the child of that incarnation has ended, and the word names its label in the writing build's table. A `status` of a build without this rule passes such a line over and prints the end ahead of it, so a record is read with the build that wrote it or a later one. A `status` line whose phase or withdrawal label the reading build's tables lack is passed over by every build, and `status` then prints the phase and the withdrawal label of the lines ahead of it. The supervisor reads its record into no start and no backoff, so no restart turns on such a word. `launch` prints three digests, each read from the thing its line names or `unread` with its cause: the lab executable that answers it, the digest that the newest complete start in the part of the record it examines states for the file its child executed when its supervisor opened it, and the file at the path the kernel names for this invocation's executable at that lookup. It takes no lock, makes no entry, opens no device and writes to its two output streams alone, and step 11's Target proof states what it shows and what it does not. `start`, `kill`, `supervised-restart` and `stop` are the commands of a lab exercise: `start` runs, once, the bind command that its words give it, asks the supervisor's unit to start behind a bind that ended at status 0, and ends at 0 once the record shows its newest child at the phase `Serving`, with no end and no custody line of it, and the process that child's `start` line names runs; it ends at status 1, behind one line that names the child, where that child has no end, keeps its custody and its process runs, a process that the word can hold to the process ID, the start tick and the command line of the child's `start` line: over a parked child whose `start` line holds no start tick it waits on; `kill` sends `SIGKILL` to the record's newest child alone, through a process descriptor held to the process ID, the start tick and the command line that the record states of it, and notes the two readings of the boot clock around the signal in the state directory's kill file; `supervised-restart` starts nothing and prints the times of a restart from that note and from the record; and `stop` asks the unit to stop, ends once the unit reads inactive, and releases no binding. None of the four constructs a gate, and a default build compiles none of them. The words themselves open no device and take no owner lock; `start` runs the bind command its caller gives, which acts on what its own words name, and no word checks that those name the configuration's volume or state directory; the child that `kill` ends holds its device. That child held its devices' queues: the volume's controller and the host's card can go on writing into memory that was the process's, and the card can send such memory to the other host. Run `kill` only on a host that carries no other measured owner, no other job and no process whose memory matters, and take no counted run on that host behind the kill until the mark of the boot is lifted. A kill leaves the mark of the boot and the pool's files where the killed child had laid the mark, as a start does on a host that its configuration lists as one that may run with no IOMMU: the owner's next start under that mark proves its devices quiet, lifts the mark and ends with status 10, and the start behind it goes on; where that start is refused, [RB-hold-device](RB-hold-device.md#a-start-that-the-mark-of-the-boot-refuses) restores the host. The four words' forms, report lines and statuses stand in the usage text the lab build prints, with one rule that is an act and no status: behind `kill` at status 5 no second `kill` is sent. `page --config FILE --run NAME --at open|close` hands one request for a reading of the volume's statistics page to the owner that serves the state directory on the same host, through files of that directory's `page-requests`, and prints that owner's answer, the raw volume case's lines of one reading, on standard output and nothing else there; it takes no gate, no owner lock and no device, and ends with status 1 and an empty standard output where no answer comes. `reset` runs at the start of a lab
cycle alone: a restart and a takeover run no `reset`. It neither wipes nor reads the volume, and the store's
sessions start again behind it. A client process of the earlier cycle can still run. The new owner refuses every frame of a session of the earlier cycle: each frame of a session names the boot nonce of the owner process that opened it, and the new process admits a frame under a session of its own alone (`Sessions::admit`). Such a client opens a new session, and it sends requests on that session only where the new tenure's `(g, a)` stands at or above the highest that its shard route holds, on the same host where the two are equal (`Client::routable`); below it the client refuses its own requests as `Unrouted` until a tenure of the new cycle reaches it, or passes it where the equal tenure names another host. Where its requests are sent they are a new client's, to a store that holds no coverage interval: the new owner admits a fill of a key and version that an INVALIDATE acknowledged in the earlier cycle had excluded (`Fencing::admits` in `storage/cache/coverage.rs`). The stop of those clients ahead of a `reset` is its operator's, as the wipe is, and no code checks it. The wipe of a volume ahead of a lab cycle is its operator's precondition, and
no code checks it: the refusal of a bootstrap over roots that hold a session at or above the store's next one
compares one open's session with the roots' and is no wipe interlock: the sessions start again behind a
`reset` and rise with each run, so they can come to pass the roots' of a volume that was not wiped, which
then passes this refusal; runs alone pass no roots of a higher generation than the new store's. A lab host's state directory is never put back from a copy: the file store keeps its watermark in the directory of its records, so a copy takes both back, no check tells it, and a warm start over it can serve bytes that an acknowledged INVALIDATE had taken away. A wipe of the volume with a `reset` stands in the place of such a restore. The wipe covers the volume's whole metadata prefix and not its root slots alone: the root area is the volume's first 32,768 bytes, and an earlier store's delta blocks lie behind it under sessions that the new store issues again. A first format, which runs over two invalid root slots alone, reads the delta region ahead of its roots and zeros each unit that holds a delta block of the shard at or above the start's session, so a volume whose root area alone was cleared replays none of those blocks; a start that zeroed a unit writes no root and ends for a rerun, and the next start formats. A volume whose roots stand takes no format, and the cold reset over its roots reads the region and zeros by the same rule. A change of the clock that an owner's configuration names by its key `clock`, from `segment` to `fixture` or back, an absent line reading as `fixture`, goes with the same two acts where the volume is kept, a wipe of the volume and a `reset`: no record names the provider that wrote a deadline, no load detects the change, and no code checks it. Ahead of the new cycle's first start its operator also detaches the earlier cycle's volume from every host it is attached to, reads a listing of the volume that shows no attachment left and attaches it anew and binds it again ([RB-bind-volume](RB-bind-volume.md)), and no code checks it: an orderly stop leaves the earlier owner's registration and its reservation on the volume ([the row REGISTRATION-END](../../storage-assumptions.md#the-assumptions)), and the new cycle's first start comes with another host identifier, since `reset` empties the local record that held the earlier one, where a warm start keeps its own. In three readings on one lab host the first start over a volume that was not so detached was refused: its `open` line held `refused fresh::Check::HostId` and the run's last line `the connect's install is refused: Install(HostIdUnconfirmed(Status(16647)))`, and with a second host attached to the volume the `open` line held `refused fresh::Check::Acquire failed=Failed(Some(Nvme(16647)))`; the detach is a lab cycle's alone, whose `reset` and wipe give up the volume's records and bytes, so that nothing is retained, where [RB-hold-device](RB-hold-device.md#step-h2-escalate-with-the-owners-unit-running) orders no detach behind a production owner's refusal at its host ID step. A build made with the lab cfg stands
outside this procedure under three conditions. The kernel crate's lab guard holds part of the first: a build of that crate that received the cfg from an environment naming no setter in `KESTRIKE_LAB_SETTER` fails. A build whose environment carries both the cfg and that variable compiles. The program holds part of the second by itself. Its build's environment names, in `KESTRIKE_LAB_INSTANCE`, the instance that builds it (the text of `/sys/devices/virtual/dmi/id/board_asset_tag`), and the binary keeps the name. `run`, `abandon` and the measuring cell's word for the product's owner ask the host for its instance (`BuiltHere::ask`), `run` ahead of the owner lock and of every device, and end with a line that names both where the two differ, where the host shows none or where the build named none. An image or a snapshot of a host is another host: a program found in one is built again there. The supervisor asks nothing, since it opens no device and its child asks. A rig that makes a gate by a patch of the kernel crate goes past that question and stands under the same rule: its own start calls `BuiltHere::ask` ahead of its first device. The lane's build names no instance, so its programs open no device; its cases that take a gate state that they open none (`BuiltHere::no_device`), and so do the cases that start `run` on a host of their own. No code enforces the third condition. A setter of the cfg built it: on this
tree that is the lab step of the `workspace` lane alone, and a lab run of the hardware sweep becomes a setter
when a role's lab build names the owner binary's package with a target directory of its own. Every artifact of
the build stays on the test host that built it and runs there alone. A lab build opens a gate that no shipped program opens, on a device that no shipped program serves, and nothing in the file says for which host it was made, so its stay on the host that built it is the one thing that keeps it on a test device. Source, patches and compiler that agree are no leave to carry it: build it again where it runs. None is shipped, released or enabled as a
production artifact. A build made with the lab cfg that does not meet all three, or is not known to meet them,
is moved, released and run nowhere. Step 13 decides the change that would open a default build, and it waives
none of the three for a lab build. The change that makes a lab
constructor, or that binary's serving path, compile in a
default build opens the gate, and step 13 decides it.

A lab host starts, stops and restarts its owner by the unit
`crates/kestrike-aws/kestrike-owner@.service`, one instance a volume. The unit runs
the lab build at `/usr/local/bin/kestrike-owner` over the configuration `/etc/kestrike-owner/NAME.conf`, the file that
`init` reads. The binary holds the native libraries it was linked with, so a host that runs it needs no native install. A start that prints `the linked ENA driver lacks ena_start_and_stop_keep_held_queues` serves, over a driver whose stop can free a ring that the card still addresses: on the host that builds the binary, run `crates/spdk-sys/native/install.sh build PREFIX`, build the binary over that install, and start the owner from it.

`systemctl start kestrike-owner@NAME` returns once the supervisor runs, ahead of any serving. The file `open` in the
owner's state directory holds the newest line of an open, such as `opened fresh` or `opened warm`, and the unit's journal holds none, since the supervisor takes the owner's standard output; until a start of
this run opens, it is missing or tells of an earlier one. The owner binary's word `status`, given the same
configuration, prints the newest start with the last phase recorded for it and the newest end, each with its
incarnation and with its time as `at_us=`, a count of microseconds of the host's boot clock that names no date ([RB-blocker](RB-blocker.md#a-record-read-failed-or-a-host-local-refusal) holds it to the uptime). An end of that incarnation ends the phase, and a phase alone is no proof that the owner serves now.

Behind its open an owner prints one line on its standard output that begins `kestrike-owner: run: shape=`. The
supervisor keeps it in its record, and `status` prints it while it stands among the newest sixteen lines of the
newest start. It says what the owner runs its volume under. The JSON object behind `shape=` holds the bounds read
from the attached volume, which lie below the plan's where the driver keeps fewer commands. `body_check_threads=` counts
the threads that check bodies beside the owner's own. `volume_iops=` and `volume_bytes_per_sec=` repeat the two rates
of the configuration, or read `unstated`. An owner of an `ebs` volume with no stated rate runs 8 reads at once
(`read_ops`) and no checking thread, whatever the volume is provisioned for. An owner of an `hdd` or `nvme` device
reads `unstated` for both, since its start refuses a stated rate ([sizing](../../sizing.md#under-a-stated-rate)).

An owner of an `ebs` volume of `keys_max` 1,165,536 with no stated rate prints, where its driver keeps what the plan asks:

`kestrike-owner: run: shape={"queue_pairs":1,"table_depth":16,"read_ops":8,"read_commands":8,"read_ahead":0,"metadata_commands":1,"write_commands":5,"open_writes":13,"write_join":262144,"buffer_bytes":262144,"read_buffers":64,"write_buffers":8,"maintenance_buffers":16,"submit_burst":8,"terminal_burst":8,"validate_bytes":1048576,"events":18} body_check_threads=0 volume_iops=unstated volume_bytes_per_sec=unstated`

Behind the end of a tenure that served, the run writes one line on standard error that begins `kestrike-owner: run: tenure:`,
so it stands in the unit's journal. `views=` counts the reads of the shard and volume records that the owner submitted, and
`view_age_most_us=` is the greatest age that the latest view naming the tenure reached, from its submission, as read each
10 ms. The other five are read once, by the owner's shutdown, behind the tenure's last fill, and read `none` where the
owner did not shut down: `following_reads=`, the reads that an owner of an `hdd` device on a network volume sends on its own
behind a short GET; `kept_reads=`, the read commands that took a record's last bytes from memory; `undated_fills=`, the
published fills to which the clock gave no durable deadline; `journal_waits=`, the times a PUT waited for the journal's room; and `page_waits=`, the fills on a local drive that waited for the write of a shared tail page, because 256 answered fills stood ahead of theirs.

At each end of a checkpoint pass, the run writes one line on standard error that begins `kestrike-owner: run: pass:`, up to
10 ms behind the end. `capture=` numbers the pass. `published=` reads `yes`, or `no:` and one word: `stopped` where the
tenure ended while the pass ran, `dropped` where a planned exit used the standing checkpoint, `halted` where the owner stopped
serving, `walk`, `stage`, `unit` or `proof` for the part of the pass that failed, `refused` for a Publish that did not commit
and `unknown` for one that can have committed. `began_us_ago=` is the time from the pass's start to its end. `cut=` is the
journal block that the pass started at and `head=` the journal's next block at its end, so `head=` less `cut=` counts the
blocks sealed while it ran. `objects=` counts the objects that the pass copied. `reach=` is the most blocks that a checkpoint's
cut may lie behind the head for a planned exit to use it. `head=` and `reach=` read `none` where the storage closed ahead of
the end.

`systemctl stop kestrike-owner@NAME` asks the owner to end. Ahead of the next start, read the printed end and hold it to
the start that ran in this boot, by its incarnation and a time behind that start's: a later boot can count from the same
number, and the exits of `stop` and `status` show nothing of it. Status 0: the devices were proven stopped, and the next
start tries a warm open where a checkpoint stands. Statuses 2 and 9 wait for an operator, as the unit's rules below
state. An end that is missing, that a signal made or that names another start proves nothing: neither start nor reset on
it, and escalate. An owner that cannot prove its devices stopped ends by itself where its configuration lists its host
as one that may run with no IOMMU and its start read no IOMMU that contains its devices: with status 13, or with the status of its end where the release alone was held. The
end removes neither its files nor the mark of the boot, and a next start that finds the mark takes the proofs below; [RB-hold-device](RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of)
gives the act for its line. On every other host it keeps its process, `status` prints that start with
`phase=KeepsCustody`, and the unit ends it by force at its stop timeout of 150 s.

Behind status 1, a line `the mappings are not this host's from this boot: Boot` says that a record of an earlier boot stands: take [The bind at boot](RB-bind-volume.md#the-bind-at-boot). A line `the mappings:` with `NotFound`, which the supervisor opens with `kestrike-owner: supervise:` and its child with `kestrike-owner: run:`, says that no record stands at all: begin at [step 1 of RB-bind-volume](RB-bind-volume.md#step-1-read-the-volumes-type-and-name-the-controller-and-the-namespace). A line that holds `the bound claim: Identity(Pci`, `the bound claim: Identity(Instance)`, `the network interface's mark:` or `KernelBinding` says that a recorded device left its address, is off `vfio-pci` or did not read: stop the unit, then begin at that step 1. A line that holds `the bound claim: DeviceLock(` says that another process holds the device's lock, or that the lock's directory refused it, and shows no device that left: stop the unit, make the read of the record and its devices that [step 3 of RB-bind-volume](RB-bind-volume.md#step-3-bind) states, `kestrike-inspect bind-record`, and escalate to `{escalation_owner}` with the line and the read. Behind every other line of status 1, stop the unit and escalate to `{escalation_owner}` with the line, but for six lines, which have an act of their own. A line that holds `this owner's earlier files keep their pages` asks for the reboot of [step M1 of RB-hold-device](RB-hold-device.md#step-m1-read-the-refused-start-and-ask-for-the-reboot), with status 1 as well. `init: the host's instance or its boot cannot be read` and `init: the host's zone cannot be read` wrote nothing: run `init` again, in the host's own mount namespace behind the first and behind the metadata read of [step 1 of RB-bind-volume](RB-bind-volume.md#step-1-read-the-volumes-type-and-name-the-controller-and-the-namespace) behind the second, and escalate where the line stays. `init: refused: the state directory's lock is held`, or the same line of `reset`: wait for the end of the bind, the release or the soak that holds the lock, leave `bind.lock` in place and run the word again; under an owner that runs, `init` is owed nothing, since its files stand. `supervise: refused: another supervisor holds this state directory`: stop the unit that was started last; the first one runs on. `status: the supervisor's record:` behind which the error reads `No such file or directory`: no supervisor ran over this directory, so hold the configuration's `state` line to the directory meant, then start the unit. Four other statuses name their act by their line. Status 2 behind `the configuration is refused:`, of `init`, `run`, `supervise` or `status`: correct the file as the line says and run the word again; where the unit ended so, start the unit by hand, since it starts nothing again behind status 2. Status 7, `the records name this host standby` or `the records name this host in no role`: stop the unit and read the shard record's owner, since this host does not own the shard; a move of the role is [RB-handoff](RB-handoff.md)'s. Status 6, `ended fault:`: keep the line, and where the next start ends so again, escalate with it and with the output of `status`. Status 8, `a line was not written whole:`: act by the line ahead of it, which names the end, and report to `{escalation_owner}` that the unit's stream took no whole line. `ended stopped:` at status 0 and `ended rerun: Rerun(Planned)` at status 11 ask for nothing: the stop that was asked for is done with the devices proven stopped, and behind a roll at its bound, a restart request or a transfer the next start follows by itself.

So the stop and the start go out as two commands with that read between them. The devices stay bound across both.

An owner that was killed on a host with no IOMMU leaves the mark of the boot. The next start proves its devices quiet, lifts the mark and ends with status 10,
and the start behind it goes on; or it is refused, with status 10 too. Take [RB-hold-device](RB-hold-device.md) for either line.

These are the lab host's commands. For a production owner the stop and the restart stay blocked
([RB-blocker](RB-blocker.md)).

The files of a lab host, which a lab build's `init` reads and writes: `init` reads the
configuration at the path it is given and never writes it. It writes the principal key file that the
configuration's `keys` line names, then the host key, then the assignment, each only where absent, each created
exclusively and closed to group and others ahead of its first byte, synced, and published by one rename whose
directory is synced. Where the configuration states `owners` above 1, `init` runs once over [the drive's root](RB-bind-volume.md#the-root-of-a-drive-that-several-owners-share) behind the binds of every `owner.<k>`: it also writes the root's host key and an assignment for owner k's range into each `owner.<k>`, and its line names each owner's files and ends `no shipped build starts several owners`. A drive that carries several ranges is named `vol-` and 14 hexadecimal digits: the name of a range then has 16, which no volume ID of EC2 has. A drive under a name of another length takes no ranges, a name of 15 digits among them: `init` and the run refuse, the run with status 2 and a line that holds `names no drive that splits into`. State `owners` as 1 then, or bind the drive under a new name of 14 digits by [the disk of an instance](RB-bind-volume.md#the-bind-of-an-instances-nvme-disk), which only a disk whose content may go takes. A refusal there writes nothing, opens with the owner and its directory where the cause stands in one, and ends with the owners whose assignment stands and those whose does not. Behind a line that says `is not written`, or behind an `init` that was killed, run `init` again: it writes what is absent. An assignment of another host, drive or count of owners stands as it was; the line says what it names, and its operator escalates to `{escalation_owner}` with that line. Those files are all that `init` seeds: it writes neither the shard's record nor the volume's, and a lab build's first `run` makes both behind the admission of its assignment and ahead of the device, for the volume of one owner as for each range of a drive that several share: `init` writes what belongs to the drive and to an owner, and the first start what belongs to a volume or a range. A `run` that finds a shard record and no record of its volume makes none and ends `ended rerun: Rerun(Records)` with status 3. A default build makes neither record: `Reconciler::create_first` has no caller there, and the change that gives it one is part of activation ([step 8](#step-8-a-retirement-proves-that-its-volume-is-its-shards)). Ahead of the file's first byte and of the link at its staging name, `init` sets the
staged file's mode to 0600 through the descriptor that created it and reads the mode back, and ahead of that
rename it sets the mode again through a descriptor of the staged file and reads it back. So a staged file
reads 0600 under its staging name, where an `init` that ended ahead of the rename leaves it, and a file
`init` publishes reads 0600, whatever the process's mask or the directory's default access rules took from
the mode at the file's creation; where the mode cannot be set or does not read back, it publishes nothing.
That rename replaces no entry: where a file took the name between `init`'s look and the
publication, `init` ends with status 1, says that a file took the name during the run and is kept, leaves it
byte for byte as it stood, unlinks its own staging file where the staging name still links it, and writes nothing behind it. It refuses a configuration whose own path or whose `keys` line names, in the owner's
state directory, a name the owner uses there (the lock's file, the host key, the assignment, the authority
record, the mappings, the store directory, the supervisor's record, the open file, the report file of a supervised host, the kill file of a lab exercise, which a `reset` leaves as it stands, the directory `page-requests` of the page exchange, a retained record, or the mark of the boot, `cell-unstopped`, and each name that opens with its name in any ASCII case, which a `reset` keeps; of the other names in that directory, one
of plain ASCII with no period or space at its end is admitted, and another spelling is refused, since a
directory that folds names could read it as one of the owner's), names such a name in another directory that holds an entry of any kind under the owner lock's name `bind.lock`, which is another configuration's state directory, where that owner and its supervisor write those entries, names the lock's own name, in any ASCII case, in any directory but its own state directory, where nothing stands under it as where a file does, since an entry under that name tells a state directory, or stands at or below such a directory's store directory, whose files that configuration's `reset` removes,
names a staging name or a displaced name of the record writer (a name that ends in `.tmp` or in `.displaced`, in any ASCII case) anywhere, names, in the device lock directory `/run/kestrike-bind`, a name that the owners' budget table takes for an entry or for a file beside one (`budgets.` and a number, or that name with `.held` or `.checks` behind it), since each start's scan of that table removes such an entry once its owner has ended, stands at or below the store directory, whose files `reset`
removes, or reaches its file through a process's own view, a view mounted at the file's own name among
them; a `keys` path that continues past its file's name, or whose directory is a file, is refused as well,
and so is one whose last component is a link, whatever the link names, since no start follows a final link,
and one whose file's name the directory cannot hold with the staging suffix `.tmp` behind it, whether a key
file stands under the name or not, since `init` stages the key file under that longer name;
`reset` refuses the same places ahead of the owner
lock. Both refuse a path that runs through an entry of the state directory under such a name or under a
staging name or a displaced name, the entries of a link's target among them, through an entry under such a name, a staging name or a displaced name in another configuration's state directory, whether a record of that name stands there or not, through the store directory, or through the entry
under the key file's staging name beside the key file. A path through such a name is refused whether an entry stands under the name or its writer has removed it, and a path through any other name that links nothing, with a component behind it, is refused as a path that cannot be read; a name that links nothing ends a path only as its last component, the file to write. The admission reads another configuration's lock file at this configuration's own commands and reserves nothing: a directory that becomes another owner's state directory during a command or behind it is not seen, and a key file admitted under a name that owner writes can be replaced ahead of this configuration's next command. A mount that shows another configuration's store directory under another name is not seen either: that directory is told by its name beside that configuration's lock file, so a file below the mount is admitted, and that configuration's `reset` removes it. The lock's own name is refused by its ASCII case variants, and the state directory alone is held to no case folding: in a keys directory apart from it that folds names beyond ASCII, a name that the directory reads as `bind.lock` is admitted while no entry stands under the lock's name, `init` writes the key file there, and each later command refuses the unchanged configuration as standing in another owner's state directory; nothing is lost, and with the key file under another name and the `keys` line changed to it, `init` and `reset` admit the configuration again. Neither removes an
entry that is no regular file: `init` ends with status 1 over a link or a directory under the staging name of
a file it is about to write, and `reset` over one under a local record's name, each with that entry as it stood. Either command's acquire of the owner lock sweeps the state directory, and can have removed a whole or empty staging file of the mappings or of the authority's records. A `reset` that ends so has removed nothing else. An `init` that ends so can also have removed a staging file of its own ahead of that end: it sweeps the host key's staging name ahead of the assignment's, and within one name's sweep it removes a whole or empty file under the exact name beside a kept entry under another spelling. Each command prints one line for each such removal, which opens `kestrike-owner: init: removed the staging entry`, or with `reset` in the place of `init`, names the entry and its directory, and ends with the file's user, `with one name` and `empty`, or a count of `bytes that its record's proof accepts` in the place of `empty`, ahead of the line of its end.
`init` removes an entry under the staging name of a host key or an assignment it is about to write where that
entry is a regular file of its own user with one name that is empty or whole: a whole host key is 32 bytes,
and a whole assignment verifies under the host key that stands. It ends with status 1, with the entry as it
stood and nothing written, over an entry under such a name that another user owns, that has a second name or
whose bytes are neither empty nor whole, over an entry under another spelling of such a name, and over any
entry under the staging name of a key file it is about to write, the staged key file that an `init` which
ended ahead of the rename leaves among them; that refusal's line holds `the staging name of` and names the file.
An entry under the staging name of a host key or an assignment, or under another spelling of one, stays until the lab
host's operator moves it aside and runs `init` again. The move is the command of the item on a kept staging entry in
[RB-bind-volume](RB-bind-volume.md) step 3's Deviation, `kestrike-bind --move-kept` with `--state-dir` and the
configuration's `state` directory, run and read by its three ends as that item states: the command takes the state
directory's owner lock, which `init` and `reset` take, and takes the entry by the bytes of its name, so another spelling,
as `host.key.TMP`, moves as well. Run it only where the configuration's `keys` path names no entry of the state directory
whose name ends in `.legacy`: the command moves an entry to such a name, and could put it at the key file's. For such a
configuration move nothing, and escalate to `{escalation_owner}` with `init`'s line. An entry under the staging name of a
key file stays outside the command: it stands in the key file's own directory, which a second configuration can share and
which no lock of one state directory covers for both. For it, move nothing, and escalate to `{escalation_owner}` with
`init`'s line and the configuration's `keys` path. `init` also ends with status 1, with nothing written, behind a line
that holds `the staging sweep ahead of the write of`: its sweep failed to list the state directory, to read its user, to
open or read an entry, to unlink one or to sync the directory behind an unlink, and an entry it unlinked ahead of a failed sync can stand again behind a power cut. Run `init` again, and where the line repeats, escalate to `{escalation_owner}` with it.
`init` reads the host's instance and boot as the binder stamps them and as a start reads them, each only
where no mount covers its file, and ends with status 1 ahead of the owner lock where either cannot be read
so. `init` signs the assignment for the zone the host's metadata reports, read ahead of the owner lock; where
that zone cannot be read it ends with status 1 and writes nothing, and an assignment that stands for another
zone is refused as one no start accepts, as is one whose deletion observation the admission of a start
refuses for the volume of the mappings: `init` holds an assignment that stands to that admission. Where a write or a sync fails and the file's name links a file,
`init` stops and says that a file stands under the name behind a write of this run that failed, that the
write may have published nothing, and that the file is compared before any removal: the write may have
failed ahead of its rename with another writer's file under the name, or behind it with its own file
published and unproven, and `init` does not report which step failed. It names the file neither as absent
nor as this run's publication. Where the name cannot be read behind the failure it says so; it
reports no earlier state as kept, and the next `init` syncs the directory of each file it keeps. That later
sync covers a sync an earlier run did not reach; it proves no publication whose own sync failed. A file of
the failed run's own is proven only by a new write behind its removal, with an assignment signed under such
a host key, and that removal is for a file its operator has compared and knows to be that run's. A file
that `init` only kept, and whose
directory's sync failed in that run, is reported as kept with that sync failed, which is no ground to remove
it, since `init` writes no kept file again as it was; where an earlier run reported a failed write under
the same file's name, that run's line stands. A file that
stands is kept only where a start accepts it: `init` loads a key file that stands and verifies an assignment
that stands, and where either refuses it ends with status 1, names the file and writes nothing. A later change
of the keys is no `init`'s. Its writer writes the whole new key file under a name no configuration has named,
created exclusively and closed to group and others ahead of its first byte, as the new configuration is,
syncs that file and its directory, and then replaces the configuration: it writes the new configuration, whose
`keys` line names the new file, beside the old one, syncs that file, renames it into place and syncs the
directory. That rename is the one publication point of both files. The
earlier key file stays until every owner process that started before the replacement has ended and the
directory sync behind the replacement has succeeded; until then both key files stand. The configuration, each
key file and the directories that lead to them stand on storage that outlasts a boot and honours a sync. The
state directory has no case folding: a lookup there matches a name byte for byte, which no code checks. The
spellings by ASCII case and by a trailing period or space that `init` and `reset` refuse or remove are a
guard beyond that premise, and a file system that gives a name a second spelling by another rule is outside
what they tell. `init` and `reset` judge the places once, at their admission, and
guard their paths against other users alone: they read the configuration through one descriptor and admit
its place by a second resolution of its path, so a move of it by the same user or root between the two
is not seen; they hold the key file's directory from its walk on, by the descriptor through which the walk judged it, and look up, stage, load, create and sync the key file through that descriptor, so a link on the `keys` path that names another directory behind the walk sends no file of `init`'s there, while a start resolves the path again by the loader's rules; `reset` keeps the key file that the `keys` path names when it holds its files, beside the one under the key file's name in that directory, and ends with nothing removed on a `keys` path it cannot open, other than a path that names no file, behind which it goes on as it does where no key file stands;
where its admission read a store directory, `reset` compares the directory under the store's
name with it once, ahead of its first removal, and refuses another one with nothing removed; the admitted
store directory is held open from the admission through the reset, so a directory made under the name
behind the admitted one's removal is another one, whatever inode number the file system gives it. Over a
store that holds no shard record, `reset` reads, before its first removal, whether its removals would take
away the only reason for which the next open refuses the store: a second name of the watermark's file, in
the store directory or among the local records; a staging entry of the watermark's that the sweep of that
open keeps; an entry that the watermark's staging name resolves to under another spelling; an entry that the watermark's displaced name, `watermark.displaced`, resolves to and that the reload of that open keeps, beside a watermark of any format or beside none; a staging entry
that the store's sweep keeps of a record a first run creates, the shard record's or, where no first
coverage page stands, that page's; an entry that such a record's staging name resolves to under another
spelling; or a first coverage page that the create of the shard refuses. Where they would, it ends with
status 1 and removes nothing, and its line names the entry and the step that lets a reset run; a reset that
stopped behind such an entry's removal would otherwise leave a store the open takes for a first run beside
the volume's local records. That step is the operator's removal of the named entry, with three exceptions. An entry at the watermark's displaced name is moved out of the store directory as the line states, and kept: it can hold a newer log than the watermark. The move is a rename: with no owner started over the store, and only where the watermark is the file the store's owner last wrote and holds every mark that owner raised, the operator renames the entry to an unused name on the store's file system, outside the store directory and in a place the reset does not empty, syncs the store directory and the directory of the new name, and runs the reset again. Where that condition is not shown, both files are kept. A `reset` removes a copy of the watermark at that name itself, as the next open would: a file of the store's user alone, with mode 0600 and under one name, whose marks the watermark holds. A staging entry of the watermark's, or an entry at its displaced name, beside a watermark that this build did not read is neither removed nor moved. Where the watermark's header states a format version that the build does not read, and where the look's read of the watermark failed, a staging entry of the watermark's that the sweep keeps, or that holds bytes, and an entry at the watermark's displaced name may be another build's to judge, and the line names no removal and no move. On either line remove, move and restore nothing, and start no owner and no `kestrike-soak` run of any build over the store until a `reset` has ended with status 0: a run of another build can take the store for a first run and create a shard record over it. For the unread version the line names the version, which the header's first 64 bytes state and which shows nothing of the rest of the file, and says to keep both files in place, to start no owner over the store and to run the reset of a lab build that reads that version. That `reset` is the one run the second exception admits: where the deployment's record of the builds run over the store names a lab build that reads the stated version, run its `reset`, whose look judges the stage by that build's own rule and whose line, where it refuses, goes by that build's procedure. Where no such build is named, or that build refuses the watermark itself, keep both files in place and escalate to `{escalation_owner}` with the line. For the failed read the line holds the read's own error and says to keep both files in place, to start no owner over the store and to run the reset again once the watermark reads; where the read fails again, escalate to `{escalation_owner}` with the line. The third exception is a first coverage page whose open or read failed: there the line says to keep the page and end what refused the open, or, for an open that was refused, to remove the page where its own mode or attributes refuse it. No owner is started
over the store from that removal, or from the move of the entry at the watermark's displaced name, until a `reset` has ended with status 0: with the entry gone the open can
take the store for a first run, and a `reset` that ends with status 1 can leave local records beside it.
For a second name of the watermark's file the line asks for the removal of the watermark's other names,
which `find -samefile` lists on its mount. Of those names `reset` reads the ones in the store directory and
among the local records alone: their removal is what its refusal waits on, and a name elsewhere on the
mount is no ground of that refusal and may stay. A `reset` line that reads `cannot be held to` the store directory's, the state directory's or the directory's `mount, and nothing is removed` names the watermark's file or an entry that `reset` did not hold to the mount of its directory, as a file mounted at the entry's name is and as an entry is whose mount could not be read, and that line asks for no removal: remove, move and unmount nothing, start no owner and no further run over the store, and escalate to `{escalation_owner}` with the line, the kernel release (`uname -r`) and what `findmnt` prints for that name. `reset` also
compares each entry it is about to remove, in the store directory and among the local records, with the
configuration and the key file by device and inode, and removes nothing where an entry is one of them under
another name, as a hard link or a file system's second spelling gives one; a key file that does not stand at
the reset has no numbers to compare, and for it the rule on the state directory's file system is the one
protection. A configuration that no longer stands at its path at the reset is no such file: it stood there
when the command read it, so it was moved since, and `reset` ends with status 1 and removes nothing. On a state
directory that does not fold case, `reset` also removes the regular files whose
names are an ASCII-case spelling of `authority` or a staged spelling of it (`.tmp` in any ASCII case, with a
trailing period behind it among them), or that open with
`authority-refused-` or `authority-unconfirmed-` in any ASCII case; no writer of the owner's makes such a
name, the admission refuses the configuration and the key file under each, and only the directory's user or
root can place one. A name that holds a byte outside ASCII is no spelling of `authority` or of its staged
name, and `reset` leaves a file under one, though the admission still refuses the configuration and the key
file under such a name, as a staging name.

The table below lists each mark of this runbook that waits for a read, a proof or a condition, grouped by what it waits for, with the step and the line of this revision that hold it. The other nine marks name the mark
itself or another step's mark: the two of the Global abort, the one of the paragraph above, the two of step 5,
the one of step 8's Action, the one of step 11's Target proof that names its Action's read, the one of step 11's
Deviation and the one of step 13's Target proof. While a row stands, a change for which the row's step holds its
Precondition, or which takes that step again behind step 13's signature, and whose take of that step owes the row's read cannot pass this procedure: no gate opens, no owner process or supervisor ships or is enabled, no
reconciler service, caller of `ZoneLoop::open_deploy` or request transport is wired or enabled, no build that
seals a host report ships, no ungated pairing write gains a caller, no release passes step 11's per-release
entry, no install of a reconciler executable passes step 11's status reader entry where its check is not
waived, and, behind step 13's signature, no change of a recorded input ships and no owner process starts, restarts or takes over a shard warm on a host
that a change of an input of step 12's retake rule bears on. A take owes a row's read only on the path that
reads it: a source read of checks 12.7 to 12.9 that a recorded decision of the maintainers stands for is no
blocked read of a take that holds the decision, and the row of check 12.13 blocks a take only where
a host of the deployment runs on x86-64. Check 12.12, the check of an AArch64 host, holds no mark: it reads
blocked for a host that lacks one of the three conditions of its Pass. Check 12.14 holds none either: it reads
blocked for an x86-64 host that lacks a condition of its Pass.

| What the mark waits for | Step | Line | The read, proof or condition |
| --- | --- | --- | --- |
| Step 1's receipt times | Step 1 | 350 | the instrument that reads the host agent's receipt times of two statuses |
| Step 4's refusal age | Step 4 | 764 | the read of the detector window a host agent is built with, of the longest local record read of a standby, of the longest time between two turns of an agent, and of a sealed report with a refused takeover |
| Steps 7, 9 and 10's conditions | Step 7 | 1122 | a bound on a planned request in transit, or an absolute expiry its owner checks at receipt |
| Steps 7, 9 and 10's conditions | Step 9 | 1456 | the carrier that hands a cold incarnation the recovery status of the one that cleared its checkpoint |
| Steps 7, 9 and 10's conditions | Step 9 | 1463 | the bound of a recovery on `1d0f:cd02`, adopted against its measured figure with its margin |
| Steps 7, 9 and 10's conditions | Step 10 | 1537 | the stated rollout of a change of the report schema |
| Step 7's entry read | Step 7 | 1132 | the read that shows an owner entry's status published after the bound |
| Step 7's entry read | Step 7 | 1141 | the read of the send the bound counts from |
| Step 11's launch records | Required access | 12 | the access to each listed host's launch record |
| Step 11's launch records | Required access | 12 | the access to each listed host's deployment record, to each zone's set of retired hosts and to each retired host's deployment record |
| Step 11's launch records | Step 11 | 1587 | the read of a host's launch record |
| Step 11's format sets | Required access | 12 | the release descriptor, the executables, each build's `kestrike-inspect` file and the command that prints a release's listed sets, with their access |
| Step 11's format sets | Required access | 12 | the declared set of a build whose program answers no word `format-set` |
| Step 11's format sets | Step 11 | 1779 | the read of a release's listed sets, the read of the declared set of a build whose program answers no word `format-set`, and the read that binds an entry's digest to the build whose program printed a set; `build-record write` binds the outputs of a build it made to their digests and their prints, and this mark still waits for a recorded run of it and of `kestrike-inspect formats built` on a deployment |
| Step 11's reconciler builds | Required access | 12 | the reconciler service's running build and the executables its deployment can start, and the read of a report-sealing build's revision, with their access; the first two wait for a recorded run of `kestrike-reconciler running-file` on a deployment and for a list of kept files that rests on the operator's naming |
| Step 11's reconciler builds | Step 11 | 1590 | the read of which build each zone's reconciler service runs, which waits for a recorded run of `kestrike-reconciler running-file` on a deployment |
| Step 11's reconciler builds | Step 11 | 1679 | the read of which build the reconciler service runs and of the executables its deployment can start, which waits for a recorded run of `kestrike-reconciler running-file` on a deployment and for a list of kept files that rests on the operator's naming |
| Step 11's gate and controller evidence | Step 11 | 1840 | the evidence that each send carries the builds this step read |
| Step 11's gate and controller evidence | Step 11 | 1867 | the controller's evidence that a sent descriptor equals, in every field, the descriptor the gate installed |
| Step 11's gate and controller evidence | Step 11 | 1894 | the controller's evidence of a restart's target, and the read of a restarted owner's executable |
| Step 11's gate and controller evidence | Step 11 | 1902 | the evidence that the checked builds hold through the tick that decides the queued command |
| Step 11's gate and controller evidence | Step 11 | 1904 | the evidence that the shard record read holds until the sending step's hold ends |
| Step 11's gate and controller evidence | Step 11 | 1911 | the evidence that the shard record read holds until a move has ended |
| Step 11's executables | Step 11 | 1853 | the read that binds a deployed build's digest to its source revision; a build record names the commit of the build it records with each output's digest, and this mark still waits for a recorded run of `build-record write` and of `kestrike-inspect formats built` on a deployment |
| Step 11's executables | Step 11 | 1703 | the read of the evaluator's readers for the status schema an executable seals |
| Step 11's descriptor reads | Step 11 | 1915 | the reads of the descriptor, the comparison record and the deployment evidence |
| Step 12's digest revisions | Step 12 | 2028 | the read that binds an executable's digest to its source revision (checks 12.1 and 12.14) |
| Step 12's time source | Step 12 | 2232 | the read of a host's time source and its leap-second policy (check 12.6) |
| Step 12's clock contract | Required access | 12 | the access to step 12's reads on each host (its architecture and daemon, the writer's reading, each executable's revision and repair, the segment's evidence, the bounds' sources and the preflight's reads) and to their reread at step 13's signature; checks 12.1 to 12.3 and 12.7 to 12.14 wait on it as well |
| Step 12's clock contract | Required access | 12 | the access to each owner reader's reading, the read of the objects the paths resolve to, each host's time source, the contract records across the lineage and the maintainers' decision (checks 12.2 to 12.9) |
| Step 12's clock contract | Step 12 | 2225 | the read of the contract's record across the lineage (check 12.5) |
| Step 12's clock contract | Step 12 | 2226 | the read of that record for the writers' time namespaces (check 12.5) |
| Step 12's clock contract | Step 12 | 2247 | the read of the maintainers' decision on the rate-error bound (check 12.7) |
| Step 12's clock contract | Step 12 | 2264 | the read of a source for a daemon's declared values (check 12.8) |
| Step 12's clock contract | Step 12 | 2282 | the read of a source for a host's suspends (check 12.9) |
| Step 12's preflight reads | Step 12 | 2175 | the read of the objects the probe's paths and an owner's paths resolve to (check 12.2) |
| Step 12's owner hosts | Required access | 12 | the access to the read of the hosts that run or can start an owner process |
| Step 12's owner hosts | Step 12 | 2294 | the read of the hosts that run or can start an owner process (check 12.10) |
| Step 12's segment evidence | Step 12 | 2311 | the evidence that binds the segment's path and the marker device (check 12.11) |
| Step 12's architecture condition | Step 12 | 2369 | a reading of the daemon's writer in machine order on x86-64 (check 12.13) |
| Step 5's switch | Step 5 | 899 | the act of a switch of the evaluator's build or of the catalog's SHA-256, with the one publication bound to both checked identities |

### Step 1: The supervisor backs off and keeps retrying

- **Effect:** READ-ONLY
- **Precondition:** the deployment the change leaves can run an owner process: the change ships one or its
  supervisor under an open gate or with the gate it opens, enables one or its supervisor under a gate an earlier change opened, or opens a gate for an owner
  process or a supervisor that an earlier change shipped.
- **Target proof:** the supervisor's restart policy, the owner process's last status at each end and its
  start time up to its first status, and the detector window of each standby's agent, in the code the
  deployment the change leaves runs, in this change or in the earlier change that shipped it; and the road's figure, the longer of the two measured times that the Action defines on the host agent's silence clock, on the deployment's hosts and devices, for each of a warm restart, a takeover and a cold restart that the deployment can take.
- **Action:** confirm that the supervisor reruns an ended owner incarnation after a backoff between incarnations,
  or with no wait behind a planned end of an incarnation that ran 50 s or longer, and never gives up. A parked or waiting process whose store client withdrew ends `Rerun::Records` so that the
  next incarnation reopens a client from the durable watermark (`host/exit.rs`); a hold that no takeover or
  fresh-host attach ends ends at the caller's rerun (`failover/restart.rs`, DEVICE-FAILURE-HOLD). A warm load refused with a cause the cold fallback covers can be followed by a cold bootstrap ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)): where the refusing tenure's clear of the named checkpoint commits, a bootstrap that an incarnation reaches over the cleared record is cold; [step 9](#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake) holds the conditions of a composition that drops. The
  supervisor's rate is the only bound on those reruns. Confirm three more rules: two that no code enforces and
  the code states for the supervisor, and one that is this runbook's own and that each role checks at its start:
  - STARTING-ORDER, an invariant of the host module: the supervisor runs one incarnation of a volume at a time,
    gives each the incarnation number after the volume's last (`Incarnation::next`), and finishes or abandons
    the previous incarnation's hand-over of its final status (`recover::hand_over`) before the next one publishes
    its `Starting` status.
  - HOST-HEALTH, the host agent's rule (`Agent::healthy`), which [the health bit of a host](RB-blocker.md#the-health-bit-of-a-host) states whole, with its silence clock and its takeover mark: the agent reads a process silent once
    the role's silence clock is more than `RESTART_GRACE_US` (60 s) old, and it sets a row of phase `Parked` or `Closing` aside from that rule only while the row's own receipt is at most `STALE_US` (3 s) old, so a process that ended behind such a status reads silent as every other does. It reads
    a role that has had no status for that long the same way. One silent process of a shard whose record names a
    standby on another host turns the host's health bit false. The bit is host-wide, and the host's heartbeat
    carries it beside the tenures the host serves. An unhealthy heartbeat lists each tenure whose last Report
    is at most `RESTART_GRACE_US` old (`Agent::beat`). The agent keeps a volume's last Report while later statuses of the volume carry none, so a tenure whose status arrives late, and one whose process starts again, stays listed until that Report is 60 s old. A stalled owner's tenure leaves the list at that age,
    and a process that holds or parks leaves it at once. A standby's detector that
    reads the host failed by that declaration nominates each of the host's shards whose tenure the host's
    last unhealthy heartbeat leaves out, and keeps each shard that the heartbeat lists on an active volume at the tenure `(g, 2E)` of its record or at the tenure of the attempt before it, which the heartbeat names from the bump of an owner process that starts again until that process reports (`Watch::kept` of the host
    detector). A restart that takes longer than 60 s behind its tenure's last Report leaves the list, and so does a neighbour that has served no tenure on the host, such as a takeover's load: each moves with the
    declaration, though its load progresses. A host whose
    heartbeats stop reads silent, and every shard it owns with a standby on another host is then open to a
    takeover; so is a tenure past the 128 entries that one heartbeat holds. The agent counts the grace on the role's silence clock
    (`Received::since`, set in `Agent::receive`; `silent` in `Agent::healthy`):
    from its own receipt of the last status that renewed the clock and, once the role's count of starts has turned the clock, from the first start it counted. The final status of a bring-up held on a `collided` or `metadata-failed` load, whose entry matches the held-load
    form in the Target proof of [RB-hold-device](RB-hold-device.md) step D1, takes no status row and moves no receipt, so for owned roles with a standby on another host the bit and the grace
    read by the statuses the agent kept ahead of it or, for a role with none, by the start of that role's wait for a status, which this item states below. Which status renews that clock, how the agent counts a role's starts and turns the clock (`Agent::renews`, `Agent::count`), and which role its takeover mark keeps out of the bit stand in [the health bit of a host](RB-blocker.md#the-health-bit-of-a-host), and this item takes all three from there. The agent judges an incarnation at the first status of a later start alone, so a start that keeps publishing reads no older for its length. Under a backoff of 1 s doubling to 8 s a process that never serves reads silent 63 s after its first start's status: at its eleventh start where each start ends at once, and at its sixth where each start runs for 8 s. An owner whose every incarnation serves a tenure and then ends stands outside the count, since each `Serving` status that names a tenure ends it. A process that ends behind every start so turns its host's bit false, and the standby then takes the shard over; where the fault travels with the shard, the next owner's process ends the same way. So the build the change leaves holds two rules, and the change names the source of each. The first is the zone loop's bound on moves (MOVE-BOUND, `ZoneLoop::slots` in `failover/zone_loop/slot.rs` and `Zone::assess` in `failover/zone_loop/plan.rs`): from the second change of a shard record's owner with no served tenure between the two (`MOVES_MAX`), or from one takeover whose new owner the loop reads short of service, the loop names no new standby for a shard whose need reads `Standby`, one whose owner it does not read lost, until an owner serves it or 3,600 s have passed behind the last change (`MOVE_WINDOW_US`). A shard whose owner the loop reads lost beside no usable standby, the need `Fresh`, passes the bound: the loop names it a standby and it can move again inside the window, as the row `moved-unserved` of [RB-route-standby-capacity](RB-route-standby-capacity.md#decision-table) states. A build of this tree holds it. The second counts the restart grace of a run of starts that serve nothing from the first start of that run. A build of this tree holds it, as this item states. On a build that lacks either rule the gate stays closed. So after an end that leaves a last
    status of phase `Starting`, `Recovering`, `Standby`, `Serving`, `Withdrawn`, `Closing` or `Parked`, the span the 60 s cover runs
    from the last status that renewed the agent's clock, whichever incarnation published it, to the successor's first status. A second `Starting` status of one incarnation renews nothing, and once the count has turned the clock neither does any status short of a served tenure. Where the ended incarnation published that last status, three times add up to the span: the time the ended
    incarnation ran behind it, the backoff, and the successor's start time up to its first status
    at the agent. Where the ended incarnation renewed nothing, its whole run and the backoff ahead of it stand in the span as well, and so for each incarnation back to the one that renewed the clock. For the end of a no-holder park the first of the three counts from the agent's last receipt of the parked status that renewed its clock through the last park call and the role read behind it. That sum does not pass `RESTART_GRACE_US`, or the change names each wait that passes it and
    accepts that effect. One more time stands against the same 60 s. Between its `Starting` status, or a standby's last `Standby` status, and its first status of a served tenure a start publishes a status only while its coverage fence fences pages or its volume's load completes commands (the progress statuses of a fence that gains and of `bring_up`, which this item states below; `begin` and `incarnate`, `host/incarnation.rs`), so the agent counts as silence the role read, the sequence's record writes and device steps outside a fence that gains and the volume's attach, each stretch of the bootstrap that completes no command, and the steps of the bring-up behind the load. On a shard of single reach (a `reach:` line of `instance` or `attached` in the shard record), a tenure above generation 1 whose shard record held no label at its open waits 20 s of its own clock behind its fencing boundary, ahead of its first device command and its first answer (`GENERATION_WAIT_US`), and no status leaves it in that time: a measured stretch of such a start holds the 20 s, which are no fault of the start. The change records, for each of a warm restart, a takeover and a cold restart, two measured times, and the road's figure is the longer. The first is the longest stretch between two receipts that renew the agent's clock, from the last such receipt ahead of the start, whichever incarnation published its status, to the receipt of the first status of a served tenure. The second stands for a road that takes three starts or more ahead of that status: the time from the agent's receipt of the first status of the first of those starts to its receipt of the first status of a served tenure, since behind a third or later start the agent counts from the first one. Starts at 0 s, 30 s and 61 s ahead of a served tenure at 65 s read 35 s by the first time and 65 s by the second, and the agent reads the host unhealthy from 61 s on. No figure passes `RESTART_GRACE_US`, and a cold restart's is held to it as a warm one's is. For a road that the deployment at no time takes, as a warm restart with no warm load or a takeover with no shard record that can name a standby, it records the fact that rules the road out in place of the figure. The instrument that reads the agent's receipt times: `TBD - BLOCKS EXECUTION` (no surface of this tree prints the agent's receipt times). A measured start that reaches no served tenure counts as a figure past the grace. This step's Evidence holds each figure, the largest observed in at least 60 runs of its road on one build, one set of launch settings and one device class, and each fact that rules a road out, with its source. The figure is the largest value those runs gave, and the count of runs states no chance that a slower start stands among them: that would take runs drawn independently over the hosts, devices and loads of the deployment, which this step does not ask for. While one of them is missing there, the gate stays closed and no wave starts on the change. A change of the build, the launch settings, the device class or such a fact takes its entry again. A supervisor sized so that the backoff plus the start time alone stay below the grace
    can pass it by the first term. The change names for each end which status it leaves last and which status ahead of it renewed the agent's clock last, its own incarnation's or an earlier one's, and the longest time from that status to the end: on this tree the serving duties publish a tenure's last status in
    the phase its authority holds, a waiting host publishes `Standby`, and an incarnation that reads its role has published a
    `Starting` status ahead of that read: `begin` publishes it (`host/incarnation.rs`) and reads no role where the status cell refused it on every try, and outside test code `incarnate` of
    the same file is the one caller of `begin`. An incarnation that ends on that refusal, on a refusal of the time namespace check, which `begin` takes ahead of its first clock reading and of that status, on an open that `incarnate` refuses ahead of `begin`, which it does for serving periods outside the window of its inputs' bounds, for suffix bounds that are not admitted and for a capture configuration that `CapturePolicy::new` or `CaptureRefusal::of` refuses (`unserved` in the same file), or on an unwind of the clock reading that dates its start has published no status, so its end leaves the volume's last status as it stood, its predecessor's where one ran. The sum of three times above holds for one restart whose successor reaches its first status: each start that reaches no status adds its own run and one more backoff, which doubles up to its cap, to the span the agent counts from the last status that renewed its clock, and since no count of ends stops the restarts, the span through such starts has no bound of its own: the change names that wait and accepts its effect. A role named with a standby on another host of which the agent holds no status is counted from the start of its wait for one, as this item states below. `begin` and `incarnate` take a `HostGate`, and the callers of `incarnate` on this
    tree are test code, the gated hardware test and a lab build of the owner binary (its word `run`), so no shipped binary publishes a `Starting` status, a parked
    one or a held final one. The supervisor on this tree is a lab build's as well: the owner binary's word `supervise`,
    the command of the unit `crates/kestrike-aws/kestrike-owner@.service`, runs the supervisor core
    (`host/supervise.rs`) in a parent process (`bind/supervise/shell.rs`) that starts each incarnation as its
    child `run` and reads each end through the child's process descriptor. Its policy is the core's backoff of
    1 s, which doubles to 8 s, with no retry limit, and it states 42 s for the time an incarnation runs behind
    its last status that renewed the agent's clock and 10 s for a start up to its first status, a sum at the 60 s of the grace; both are
    working values until a run on hardware records the times. The supervisor gives each `run` the write end
    of a status pipe, by its number on that child's command line, and such a `run` writes there, as one
    frame of the link codec each, each status its relay takes from the link's cell, its `Starting` status
    first: a status that a later one replaced in that cell ahead of the relay's take is not written. A `run`
    that no supervisor started publishes no status in its tenure. The supervisor publishes each status of
    the running child to the volume's status cell, from which the supervisor's own host agent takes where the supervisor built one, behind its read of the state directory's host key and assignment, and which nothing reads otherwise, writes the
    child's first status, each change of its phase and a withdrawn tenure's later withdrawal label to its record, a label only where the entry that holds it is the status's own (it names the status's volume and shard, and its tenure fits the status's), and steps the core with it: behind an
    incarnation that published `Serving`, behind a planned end (status 11 of `run`) and behind the end of a child that ran longer than the 60 s of the restart grace the core's count of ends starts over and the next start waits 1 s, or no time behind a planned end of a child that ran 50 s or longer (`ROLL_LEAST_US` of `host/plan.rs`, the least time a roll over a record that names no standby stands behind its tenure's open), so a change that wires a host agent to that cell takes from it more often than the shortest time from a child's end to its successor's first status; an end under the label `role-changed` that follows an end under another label leaves the count as it stood, and the table of `run`'s statuses names that label for no status; every other end adds one, and the backoff
    doubles with the count up to 8 s. Behind an end by exit status it hands the child's newest status over to that cell, in three
    tries at the most, published or abandoned ahead of the next start, only where the cell refused that
    status when it came and its phase is `Held`, `Closing` or `Parked`: it publishes no status twice, and
    none of a phase behind which the agent counts an owner's silence for a process that has ended. A status
    of another phase that the cell refused is dropped with its child, a final status the owner built under
    such a phase among them. The next start carries the end's exit label, which the exit status names
    whatever the child's last status says, and `fault` in the place of `rerun` behind a served tenure that ended with no plan. Behind a death by signal the supervisor hands nothing over, the
    cell keeps the status it held until the supervisor's agent, where one was built, takes it behind the wait that reaped the child, and the next start carries the label `fault`, or `takeover` while the core keeps one. Behind its own stop the supervisor
    hands nothing over either: it ends at the stopped child's end, and a status of that child that the cell
    refused is dropped. A default build ends with status 2 ahead of any claim of a device, and a lab build's `run` goes on behind a
    claim that succeeds. Of the ends ahead of a served status the core counts each but a planned one and the end of a run longer than the restart grace, and the backoff stands
    at the cap from the fourth counted end in a row on. The unit's stop time (`TimeoutStopSec=150`) stands above the 126 s that the bounds of a stop's stages sum to, one behind another: the 30 s drain of the owner's teardown (`PATIENCE_US` of the word `run`), the 30 s of the controller's proven stop (`PATIENCE` of the run's stage), the 60 s of the dataplane's release (`Plan::dataplane` of `host/plan.rs`), the 2 s drain of each of the owner's two line handoffs and the 2 s drain of the supervisor's (a `DRAIN` each). Over a volume that answers no write, the teardown waits 22.5 s of its 30 s for the journal's block and leaves 7.5 s for the 500 ms of its other open commands and the driver's stop.
    An owner's end that runs each of its four stages to its bound takes 124 s behind its last status, which passes the 42 s the policy states: the change names that wait and accepts its effect, as this step asks of each wait that passes the grace. A core dump's
    collector, where one runs under the unit's core limit of 1 byte, adds a term of its own to the
    supervisor's wait for a child's end: whether a dump is written or collected under that limit on a host of
    the kind is read on such a host, and until that read stands the bound names the collector's term and
    states no time for it. The unit starts the supervisor directly (`Type=exec`) and restarts an ended one a
    second later with no limit on its starts (`Restart=always`, `RestartSec=1`, `StartLimitIntervalSec=0`),
    except behind its statuses 2 and 9 (`RestartPreventExitStatus=2 9`). Status 2 is a refused command line or
    configuration, the supervisor's own or its child's: behind a `run` that ends with status 2 the supervisor
    starts no child and ends with status 2 itself. Status 9 is the end of the owner's store cycle, behind which
    the supervisor starts no child either, and the next start follows a `reset`. Where that end left a device in reach of memory, the run's line says the same in the same order: no start follows until an operator has made the `reset`, and the start behind it takes the proofs where it finds the mark of the boot. Statuses 2 and 9 both wait for an operator.
    Every other end of a `run` is followed by the next start, a start that the mark of the boot refused among
    them: under a mark of the running boot each such start is refused again, behind the backoff, until a start's proofs of the controller and of the network function lift the mark or the host boots again. The refused run's line asks for
    the reboot by name ([RB-hold-device](RB-hold-device.md#a-start-that-the-mark-of-the-boot-refuses)). A `run` that keeps its process is no end, and the supervisor waits on it. A stop sends
    SIGTERM to the unit's control group (`KillMode=control-group`, `KillSignal=SIGTERM`); the supervisor
    forwards it through the child's descriptor, sends no SIGKILL and exits behind the child's end, and the
    unit's stop time is the bound on a child that does not end, a kept process among them, which takes no
    stop request. Behind it the service manager kills the child, and on a host with no IOMMU the child's device memory then stays in the pool's files until the next start's proofs give it back or the host boots ([RB-hold-device](RB-hold-device.md#what-an-ended-owner-leaves-in-the-pool)). A stop whose stages each end inside their bounds ends by its own exit inside that time: read the end in the unit's journal, and take a kill there as the end of a child that passed a bound or kept its process. A stop whose teardown left records of the journal on no completed write, or read no count of them, ends `run` with status 6 under the label `fault`, and the run's last line holds the fault, `journal: the next start can miss this stop's last changes, at most N`, where `N` is never less than the changes that were lost and can stand above them, or the same words with no count where none was read (`TAIL_LEFT` and `TAIL_UNREAD` of the host module's `serve`): the next start can lack those changes, as behind a power cut. A stop of a serving tenure that ends `run` with status 0 read its journal's log with no pending record at the owner's shutdown. An owner that the kernel ends for want of memory ends alike, and the unit's `OOMPolicy=continue` leaves the supervisor at work, which starts the next. The unit sets `LimitMEMLOCK=infinity`, `LimitCORE=1` and `UMask=0077`. An owner that could not lock its program's pages in memory writes one line that opens `line=program-unlocked shard=` at its start and goes on: the line names the step, `maps` or `lock`, the error code, the bytes locked and unlocked and both limits of locked memory. Keep the line. The owner serves as it would, and a page of its code that leaves the page cache is read from the program file at its next run, inside a turn. Under this unit both limits read `unlimited`; a finite one shows an owner that runs outside the unit or under a changed one. On a host with no IOMMU, an owner started by hand under a limit that holds its arena and not the pages that its native libraries map ends its start by name, with `Environment(Pin(` and `Page` in the run's line: the process ends with status 1, its files and the boot's mark stay, and the next start on that boot proves the devices quiet and lifts the mark, or is refused for it. For a diagnosis an
    operator raises the core limit by a drop-in of the unit on an isolated host whose data and credentials are
    disposable and are thrown away afterward: a dump of an owner carries the wire key ring, the store client's
    credentials and cached object bytes. The override changes no step's marking and stands outside this
    runbook's timing and confidentiality claims. The unit holds no line that waits for the record of the
    clock daemon's writer: on a host that runs that daemon the `ExecStartPre=` line that
    `crates/kestrike/clock-daemon/README.md` gives each owner's unit goes in by a drop-in of the unit
    (check 12.12). Under this unit that line runs ahead of the supervisor's start alone, since the
    supervisor starts each child itself: a child's start waits for no record, and an owner whose warm load
    is refused for the clock ends `held` and is started again behind the backoff. The policy's bounds cover
    one restart whose successor reaches its first status. An owner that
    parks is a child that runs: the supervisor starts nothing beside it and waits for the park's life. A park
    that publishes no parked status behind its `Starting` status (`host/incarnation.rs`) leaves that status as
    its last, so this wait passes `RESTART_GRACE_US`: the agent reads the process silent, and the host's
    standby may be nominated. The supervisor's policy names no such wait; the change that ships a supervisor
    names it and accepts that effect, as this step asks of each wait that passes the grace. A held end is outside the bound: the agent reads the
    process held from its final status only if it keeps that status as the volume's current row, or from a successor row it keeps with the exit label `held` in a phase other than `Serving`. Host health tests the row the agent keeps now. A row that does not read held ends the held reading; this can happen before a successor serves. A row whose own entry reads `suspend` for withdrawal inherits the held reading of the row it replaced for the same shard and volume.
    Without such a held row it does not read held. For a final held status recognized by `Agent::diagnostic` (a restart refused at a named check, or a `lineage` refusal at `recorded-holder`; the unknown and unsent bump shapes are excluded), the agent keeps the volume's row if it is of that incarnation. Otherwise it writes a `Starting` row, labelled `held` if the volume already had a latch and unlabelled otherwise.
    A final status of a bring-up held on a `collided` or `metadata-failed` load that matches the held-load form in [RB-hold-device](RB-hold-device.md) step D1 writes no row.
    Host health still uses the row kept for the role, or the role's wait for a status if it has no row.
    A role that the last sync names with this host as owner and a standby on another host, and for which the
    agent's table holds no status, has a span of its own under the same 60 s, which the agent keeps by shard and
    volume while the role stays so named (`unreported`, set in `Agent::sync` and `Agent::receive`). The span
    starts at the first sync of the role's current run of such mentions, or, where a status of the volume that
    names another shard replaced the role's row, at the receipt that row's silence counted from. The first
    status of the role that the agent keeps ends the wait: it starts the grace anew where it renews the
    silence clock. Where it renews nothing, its row counts from the receipt of the count's first start once
    the count has turned the clock, and from the start of the wait before that. Two times add up to that span: the wait from its start to the start of the reporting process, a
    backoff behind an incarnation that ended ahead of its first status included, and the remaining time to
    the receipt of that first status. That sum does not pass `RESTART_GRACE_US` either, or the change names it and accepts that effect.
    Behind its `Starting` status an incarnation that reaches its volume's load has three spans, each under the
    same 60 s and each counted at the agent from receipt to receipt: from the `Starting` status, or for a
    standby from its last `Standby` status, to the first progress status, which holds the role read, the
    restart or takeover sequence, the attach and the wait for the load's first completed command; from one
    progress status to the next; and from the last progress status to the tenure's first status, which holds
    the steps of the bring-up that complete no command of the load, the conversion, the install and the
    publication of the loaded entries and a record-basis owner's wait for its record window among them.
    `bring_up` publishes a progress status, phase `Recovering` with no tenure and no entry, under the run of
    the incarnation's `Starting` status and, for a restart and a fresh acquisition, its exit label, while the
    volume's bootstrap runs, where a metadata command of that bootstrap completed with success, or a warm read of slot units or suffix blocks ended in the NVMe status Unrecovered Read Error, since the last
    progress status and at least one status period (`STATUS_US`, 1 s) has passed since it. A command that failed with another status, a refused or
    expired command, a turn of the loop, a reservation report and a timer publish none. So the grace bounds the
    time a bring-up goes without such an answer of the device to a command of its load. A coverage fence that gains is the second publisher of that status: at a store class with a clock, `begin` and `stand_by` set a watch on the store client for the length of the restart or takeover sequence (`gaining`, `host/recover.rs`), and each pass of the fence that fenced a page and left another unfenced publishes it under the start's run, first once a status period has passed behind the fence's begin, then at most once a status period, and for at most 600 s behind that begin (`FENCE_LIMIT_US` of `storage/cache/coverage.rs`, which `host/agent.rs` holds equal to `PROGRESS_US`), so the first span of such a start ends at the fence's first status, and the time from the fence's last status to the bring-up's first, which holds the rest of the sequence, the attach and the wait for the load's first completed command, is a span from one progress status to the next. A bring-up's progress renews the grace for at most 600 s
    (`PROGRESS_US`, ten graces) behind the start of the incarnation's recovery attempt, which the reading ahead
    of its `Starting` status dates for a restart and a fresh acquisition and the takeover's start dates for a
    standby. Past it a bring-up publishes no progress status, so a load that still runs then reads silent one
    grace behind its last progress status, about 661 s behind that start at the latest. A stuck load reads
    silent about 61 s behind the last such answer. Both figures are computed from the constants, and no
    run on a device stands behind them. Each incarnation's attempt has its own 600 s, and the count of starts
    above bounds a load that ends its process again and again: at the first status the agent takes of its
    third or later start that comes more than `RESTART_GRACE_US` behind the first start's receipt, the bit
    turns false, and from then on no progress status renews the clock. The first and the second start are
    judged by their own spans alone. One command or one pause of the device longer than the grace reads silent, and nothing on
    the host ends a stalled bring-up whose shard names no standby on another host. Each of the three spans
    does not pass `RESTART_GRACE_US`, or the change names it and accepts that effect, and the change names each
    load it expects to pass 600 s and accepts its takeover, and each end of an owner process inside its load.
    A restart of an owner process delays the takeover that a false bit opens. The restart raises the attempt
    count of its shard record, and at its next sync the detector of that record's standby starts its suspicion
    of the host and its probe cycle again, for every shard the two hosts share, while it keeps its count of
    the windows in which the host reported itself unhealthy and the start of its holder grace (`Watch::sync`
    of the host detector). The earliest nomination behind a rise takes one whole detector window that admits
    a heartbeat of the host and the votes of one probe round by the next close. So where the rises that one
    standby reads across the records it shares with a host, from one process or from several, fall two
    detector windows apart or less, they can keep that standby from taking over any shard of the host. Where
    they fall further apart, the standby can nominate between them while the host's unhealthy heartbeats
    reach it. A host whose heartbeats do not reach the standby is nominated on a silent reading, behind the
    onset count of empty windows (`DetectBounds::d`) and the votes of one probe round, and a rise starts
    that count and the probe cycle again: its rises let the standby nominate only where they fall more
    than the onset count plus one window apart. With an onset count of three, rises two and a half and
    three and a half windows apart nominate never, and rises four and a half windows apart nominate behind
    each (`failover::detect::tests::attempt`). The standby's agent passes a nomination on a declared
    reading to its process once a further heartbeat of the host, which the agent admits in a turn at or
    after the tick that published the nomination and the host's last window close, still reports the host
    unhealthy, or, with no such heartbeat, once two detector windows have passed since the first tick at
    which a nomination of that host stood published on a declared reading (DECLARED-CONFIRMED of the host
    detector). A rise of the attempt count, a window with no heartbeat and a vote that lapses keep that
    first tick. A healthy heartbeat of the host, a prober's ALIVE vote that the detector accepts, a reboot
    of the host, its move to another partition and every other change of its targets end it, and the two
    windows count again from the next such tick. The host's agent sends one heartbeat in each detector
    window of its own, so a heartbeat confirms the nomination up to one such period and the heartbeat's
    delivery behind it. The two windows end the wait for a heartbeat and no other check: the agent's turn
    deadline names their end (`Watch::wait_end`), and at that turn the nomination passes where the reading
    is still declared, the quorum's votes count, fewer declarations stand than the brake asks, the standby
    trusts its clock and does not suspect itself, and its process shows a fresh
    `Standby` status. A heartbeat that reports the host healthy stops further witnesses on a declared
    reading and recalls none: a witness is valid for one detector window from its mint, and a takeover
    that it started goes on to the fence below. A host that serves again is taken over in three more
    cases. An unhealthy heartbeat that the host sent ahead of its first `Serving` status and that the agent
    admits at or after the publishing tick confirms a nomination. From two windows behind that first tick
    every nomination of the host on a declared reading, one published behind a later rise among them,
    passes with no heartbeat, also where the host's first `Serving` status falls ahead of its next
    heartbeat: in the five-agent harness (`host::agent_restart_tests`), at a window of 3 s behind a store
    outage of 137 s, the owner reads healthy from 142 s and its shard moves at 144 s. And the two
    windows also run while the standby itself cannot nominate, with its clock
    untrusted, the brake held or a suspicion of itself, so a nomination whose two windows ended meanwhile
    passes with no heartbeat at the first turn at which the standby can. So a restart through a store outage can end this way wherever the standby can nominate and its agent holds no nomination: an agent built with a sync period (`WatchBounds::sync`) holds each nomination on a declared reading while its own record syncs fail and for `RESTART_GRACE_US` behind the first sync it accepts again, for twice that at the most over a run of gaps ([RB-shard-unserved](RB-shard-unserved.md#what-the-code-does) states the limits). Each start that ends on a failed record read serves nothing, and at the third or a later one that comes more than `RESTART_GRACE_US` behind the first the host's bit turns false, by the count this item states above. From then on it reads false while the agent's row of the process is no fresh `Parked` or `Closing` one, so a start that parks reads healthy while its parked receipt is fresh, and a status of a served tenure ends the count. The takeover's fence then ends the owner's attach inside a recovery that would have served, and the shard has no serving process until its standby serves. While the declarations of three hosts stand at the standby's detector (`SELF_SUSPECT` of `host/agent.rs`, DECLARED-BRAKE of the host detector), no such nomination passes. A nomination published on a
    declared reading also passes on a silent reading. A host
    that sends no further heartbeat reads silent behind the onset count of empty windows, and its
    nomination then waits for no heartbeat. Where the standby admits a healthy heartbeat of a host that it
    reads silent, the detector declines that host's nominations for its dwell plus its exit windows from
    the first such heartbeat (`Watch::nomination`), so a healthy heartbeat in the turn whose close read
    the host silent passes no witness. So for a host whose unhealthy heartbeats reach the standby, rises
    more than two detector windows apart let the takeover start by the nomination behind the next rise at
    the latest, and `host::agent_restart_tests` holds that a shard whose owner restarts every two and a
    half windows and never serves moves within ten windows of the turn its host reads unhealthy.
    A takeover then still needs the quorum's votes and its compare-and-swap on the record as the
    nomination names it, which the next bump of the restarting shard's own process refuses. It also waits
    for the zone loop's fence mark of the owner: the loop plans the end of the owner's live attach only on
    that standby's report of a takeover refused `Unfenced` at the tenure of the record's current
    `(g, owner, E)`. The end reads the shard record, checks that tenure and then ends the attach in the
    volume record under the volume record's own version (`Reconciler::end`), so a bump of that host that
    commits between the check and the volume write still loses its attach, and the end then returns a
    conflict. The loop writes the mark behind that end, once it has detached the owner's instance and
    two listings a settle time apart omit it (TAKEOVER-FENCE of the takeover, `Zone::fences` of the zone
    loop's plan). The holder grace
    counts from the start of the standby's observation of the host, which such a rise keeps: under a holder
    grace longer than one window, a tenure that a restart began is nominated before that grace has passed
    since its own start. The detector window is `WatchBounds::detect.h`, which the caller of `Agent::new`
    supplies, so the change names it for each standby. The onset count is `WatchBounds::detect.d` of the same caller, and the change names it for each standby as well. `DetectBounds::validate` asks that the count is 2 or more and that its product with the window is above the window, the jitter and the clock-error bound together. The count times the window stands above the longest pause that a healthy host and its agent can have: a host whose heartbeats stop for that product, for one probe round and up to the seal of the standby's next report loses its attach of each shard that standby stands for, as a lost host does, whatever is heard of it behind that seal, and the shard has no serving process until its takeover ([Sizing a zone](../../sizing.md#when-a-host-or-a-volume-is-lost) gives the sum of that time). Each second of the count times the window adds one second to the first term of that sum behind a true loss. The change also names the shortest time between two
    rises of the attempt count that one standby can read across the shard records it shares with a host,
    counted between the syncs that read them. Two rises can be read closer than they were written by the
    longest time between two syncs that the standby's agent accepts, a refused or late sync included, so
    the change names that time too. The shortest time between two rises is more than two detector windows,
    and more than the onset count plus one window where the host's heartbeats may not reach that standby,
    or the change names it and accepts that effect.
  - The time namespace, this runbook's own rule: every process of a
    host, the supervisor's core, the host agent, each owner process and each standby, runs in one boot of the
    host and in the host's initial time namespace. The supervisor's backoff and the agent's grace count
    microseconds of the host's `CLOCK_BOOTTIME`, which their callers pass in
    (`supervise::Core`, `Agent::turn`). No code holds a caller to that clock, so the change names the clock
    call behind each reading its callers pass. That clock counts time in suspend, so both sums
    against `RESTART_GRACE_US` above count suspended time: a suspend of the host inside either span counts
    toward the 60 s. An owner's reader reads `CLOCK_MONOTONIC` and `CLOCK_BOOTTIME` of its own process against
    the clock daemon's stamps on `CLOCK_MONOTONIC_COARSE` (the module doc of
    `storage/portable/segment_v2.rs`). A time namespace gives its processes an offset of the monotonic clock
    and one of the boot-time clock: a process started in another one counts the incarnation's times, the grace and
    the clock daemon's stamps (step 12, check 12.2) against clocks the others do not read. Each of the four roles checks its time namespace at its start: `time_namespace::check`, which `Core::new`, `Agent::new`, `begin`, `recover`, `bring_up` and `stand_by` call first, reads the calling thread's `ns/time` entry, and a role whose entry names another namespace than the host's initial one, or whose namespace the check cannot tell, ends with a refusal that names ONE-TIME-NAMESPACE: the supervisor's core and the agent are not built, and an owner's or a standby's phase ends with that refusal as its cause, as `Rerun::TimeNamespace`, or as `Rerun::Unwound` where a drop of what the phase held unwinds. Where the lookup of that entry finds none, the check lists the thread's `ns` directory to its end and passes a listing that holds `mnt` and neither `time` nor `time_for_children`; a role that cannot list the directory is refused there. The check reads the role's own mount view of `/proc` and does not show that the directory it reads is the calling thread's: the row ONE-TIME-NAMESPACE of `docs/storage-assumptions.md` states that premise. A start in a container that has a time namespace of its own, or by a unit whose command makes one, meets this refusal, also where every process of the host shares that one namespace, since the check holds each role to the host's initial namespace and to no other role's: start each of the four in the host's initial time namespace. On this tree the callers of those starts are test code, the gated hardware test and a lab build, in the owner binary's word `run` and the shell of the owner's supervisor. That check runs in a process that has started. This step's comparison comes ahead of the start: the change names
    how each of the four is started, and the thread that creates the role's process: a child takes the time namespace that the thread that creates it holds for its children, unless its start asks for a new one, by a `clone3` call with `CLONE_NEWTIME` or by an `unshare` of the child ahead of its `exec`, which the starter's link does not show and the role's own check refuses, and the entry `ns/time_for_children` directly under a process directory is that of the process's first thread. The link `ns/time_for_children` under that thread's directory, which stands in the `task` directory of the process that starts the role, reads the same
    text as the link `ns/time` of the host's first process; where the change names no such thread, the link of every thread under that process's `task` directory reads that text. A role whose starter's link differs, or cannot be read, is not started. Where the process that creates a role lives only for that start, the change names its nearest ancestor that stands ahead of the start, that ancestor's link is the one read, and the change states that no process between that ancestor and the role changes the time namespace. Each `ns/time_for_children` link of a process that starts a role or an owner that this runbook reads is read so, in check 12.2, at step 12's retake and at the reread at step 13's signature, and a thread's `ns` directory stands for the process's wherever an absent entry is read. Once a role runs, its own `ns/time` link is compared in the same way. An absent entry `ns/time` or `ns/time_for_children` is read as [reading the clock probe](README.md#reading-the-clock-probe) reads one: where the `ns` directory of the compared process and that of the host's first process each list another namespace entry and no `time`, and for a starter's `ns/time_for_children` neither `time` nor `time_for_children`, the host keeps one time namespace, the two listings stand in the record in the links' place and the two read as the same text; a link on one side beside an absent entry on the other reads as another text; and an `ns` directory that is missing, cannot be listed or lists no namespace entry, like a link that stands and cannot be read, is a link that cannot be read. The same reading holds for each link that step 12's retake and the reread at step 13's signature read beside that of the host's first process: a role's `ns/time`, the `ns/time_for_children` of the process that starts a role, and the `ns/time` of a role's first process under a changed launch configuration. No code checks the one boot, and these links do not show it. Confirm one rule of the zone's builds as well: every build whose owner a host of the zone runs or can start, the release's target and each artifact kept for a rollback among them, makes the closing write of a start (`close` in `failover/fresh.rs`). A start finishes an interrupted first acquisition of its host by itself ([RB-blocker](RB-blocker.md#what-the-start-tries-by-itself)), and its bump refuses the closing write of an earlier, paused start of that host. A paused start of a build with no closing write has none to refuse and returns its tenure beside the finished one, and the one holder of the function's VFIO group alone then parts the two. A build that makes the closing write and finishes no interrupted first acquisition is a sound rollback target for safety: a first start that was interrupted parks `unheld` under it until the zone is forward again. The read, for the source revision of each such build, by the read that step 11 marks as blocking: `git grep -n -e '^ \{8\}close(client, &confirmed)' -e '^ \{12\}None => close(client, &committed)' REVISION -- crates/kestrike/src/failover`. The value that passes: two lines, one of `fresh.rs` and one of `restart.rs`. They show that the source holds the write, and not that a start of that build runs it. The count of spaces belongs to the read: a revision that makes the write under a test's switch alone holds the first line further in and the second in another form, and prints neither. A default build of a revision ahead of the first change that opens `HostGate` runs no owner at all, so the first opening meets the rule with its own build and its rollback target alone.
- **Expected invariant:** a backoff value is named and is above zero; the policy has no retry limit; one
  incarnation of a volume runs at a time, each with the next incarnation number; the hand-over ends before the
  next start; every process of the host runs in the host's initial time namespace; after every end whose last status reads phase `Starting`, `Recovering`, `Standby`, `Serving`, `Withdrawn`, `Closing` or
  `Parked`, the end of a no-holder park among them, whose run behind its last status counts from the agent's last receipt of the parked status that renewed its clock through the last park call and the role read behind it, the time from the last status that renewed the agent's clock, whichever incarnation published it, to the successor's first status, the run behind that status and the run and the backoff of each incarnation between them that renewed nothing included, does not pass `RESTART_GRACE_US` or is named with its effect. A held end
  is outside this bound. For each of a warm restart, a takeover and a cold restart, the road's figure, the longer of the two measured times that the Action defines, is recorded from at least 60 runs, or the fact that rules the road out is, and no figure passes `RESTART_GRACE_US`.
  For a role with no status at the agent, the time from the start of its wait for one, as the Action's item states it, to its first status does
  not pass `RESTART_GRACE_US` or is named with its effect. The agent counts so a role whose record names this host owner and a standby on another host.
  The rises of the attempt count that one standby reads across the shard records it shares with a host fall
  more than two detector windows apart, and more than the onset count plus one window apart where the host's
  heartbeats may not reach that standby, or the shorter time is named with its effect. The build holds the zone loop's bound on moves and the rule that counts the restart grace of a run of starts that serve nothing from the first start of that run.
  Behind a `Starting` status, the time to the first progress status, the time between two progress statuses
  and the time from the last progress status to the tenure's first status each do not pass `RESTART_GRACE_US`
  or are named with their effect, and each load the change expects to pass 600 s is named with its takeover.
- **Timeout:** none.
- **Deviation:** a build that a host of the zone runs or can start, or that is kept for a rollback, makes no closing write; no backoff behind an end other than a planned end of an incarnation that ran 50 s or longer, or a retry limit; two incarnations of a volume can run at once, or a hand-over can
  outlive the next start; a process of the host can start in another time namespace than the host's initial
  one, or its link or the link of the thread that starts it cannot be read; a caller passes the supervisor's core or a turn of the agent a reading of another
  clock than the host's `CLOCK_BOOTTIME`, or the change does not name the clock call; the time from the last status that renewed the agent's clock to the successor's first status can pass
  `RESTART_GRACE_US` after an end inside the bound and the change does not name it, or the change counts that
  time from the incarnation's end, or from a last status that renewed nothing, and not from that status, or leaves out an incarnation between them that renewed nothing; the road's figure of a warm restart, a takeover or a cold restart that the deployment can take, the longer of the two measured times that the Action defines, is not recorded, leaves out the time from the first start of a run of three starts or more, comes from fewer than 60 runs or passes `RESTART_GRACE_US`, or a road is left out with no fact on record that rules it out; the rises of the attempt count that one
  standby reads for a host can fall two detector windows apart or less, or the onset count plus one window apart or less where the host's heartbeats may not reach that standby, and the change does not name it with its effect; the build lacks the zone loop's bound on moves; the build lacks the rule that counts the restart grace of a run of starts that serve nothing from the first start of that run; the change builds a host agent with no sync period (`WatchBounds::sync`), or one whose caller hands it a sync for a record read that failed, and does not name it with its effect, a shard that moves behind a store outage beside one restart of its owner process; or one of the three spans behind a `Starting` status can pass `RESTART_GRACE_US` and the change does not name it, or the change expects a load to pass 600 s and does not name it, or an owner process can end inside its load, again and again, and the change does not name it; or the time from the start of the wait of a role with no status at the agent to that role's first status can pass `RESTART_GRACE_US` and the change does not name it: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the source revision of each build of the zone with the two lines of its closing writes, the policy text and its values, the numbering and hand-over order, how each of the four
  processes is started and the thread that starts it, with that thread's link `ns/time_for_children` ahead of the role's first start, or the link of each thread of the process that starts the role, and the role's own link `ns/time` once it runs, each beside the link `ns/time` of the host's first process, or the listing of each `ns` directory where it lists no `time`, the clock call
  behind each reading passed to the supervisor's core and to the agent, and for each end its last
  status and the last status ahead of it that renewed the agent's clock, with the incarnation that published it; for each end inside the bound also the longest time from the latter to the end, the backoff and the start
  time, with their sum beside `RESTART_GRACE_US`; and the road's figure of each of a warm restart, a takeover and a cold restart, each with its two times, its runs and their count, the build, the launch settings, the hosts and the device they ran on, the two statuses each time counts between and the number of starts ahead of the served tenure, beside `RESTART_GRACE_US`, or for a road the deployment cannot take the fact that rules it out, with its source; and for the starts that renew nothing, the span as the agent counts it beside `RESTART_GRACE_US`, or the named wait and its accepted effect.
  For a role with no status at the agent, the wait from its start, with what set that start, to its process's start
  and the start time, with their sum beside `RESTART_GRACE_US`.
  For the rises of the attempt count, the detector window and the onset count of each standby, the longest
  time between two syncs its agent accepts, and the shortest time between two rises across the shard records
  the host shares with that standby, beside two detector windows and beside the onset count plus one window. For the two rules of the build, the commit the build is made from and the source lines that hold each rule.
  For an incarnation that reaches its volume's load, the longest of each of the three spans behind its
  `Starting` status beside `RESTART_GRACE_US`, with the longest command of the load, the steps of the bring-up
  that complete no command, and the longest load the change expects beside 600 s.

### Step 2: The gone rule's settle time covers every detach in flight

- **Effect:** READ-ONLY
- **Precondition:** each zone's `{config}`.
- **Target proof:** `detach_settle_us` of each zone, each owner's periods and deadlines, and the deployment's
  reconciler count per zone.
- **Action:** the loop refuses a `detach_settle_us` at or below `DETACH_SETTLE_FLOOR_US` (120 s) plus the zone's
  `tick_us` (`ZoneConfig::validate` in `failover/zone_loop/config.rs`). The floor equals the owner's listing hold
  `LISTING_HOLD_US`. Confirm the other half, in two parts. The owners: an owner's periods come only from
  `Periods::new` (`host::duties::Periods`), which refuses a listing deadline above 1 s and periods that hold a
  listing for `LISTING_HOLD_US` or longer. That bound holds while each store request ends within the
  `store_deadline_us` the owner passed. An owner's start compares the two (`unserved` in `host/incarnation.rs`):
  where its store class states a longer request (`Store::request_us`) the start ends ahead of its first store
  request with the fault `incarnation: a store request can outlast the periods' store deadline` and both numbers. `Periods::new` admits a `store_deadline_us` of 833,333 microseconds at the most, under a third of the longest view period `VIEW_US`, and the DynamoDB store class ends a request at 1 s (`kestrike_aws::DYNAMODB`), so an owner's program takes that class at its file's value, `DYNAMODB.within(store_deadline_us)`, which gives none at 250,000 microseconds (`ASK`) or below. Confirm two things that no code holds. The start of a store class that states no longest request prints the line `store states no longest request` with `store_deadline_us`: where an owner prints it, confirm that each request of its store ends within that value. And the watermark-log write behind a raised mark, a write of the host's own disk, ends within what the request leaves of it. A listing that returns after its deadline needs no check: the owner drops it. A view whose volume read lands `LISTING_HOLD_US` or longer behind its listing's request leaves that listing unjudged. The reconcilers: one
  reconciler runs in a zone at a time, since each loop tracks only its own requests in its process memory
  (`failover/zone_loop/actuate.rs`, RECORD-SETTLED).
  One order holds where two loops overlap all the same, and where a loop starts after another ended. A detach starts
  on a clock reading less than one tick past its survey's time, or is not sent (CALL-IN-TICK, same file), and its
  witness is read behind that time. A host whose earlier entry on the volume closed takes a new entry one tick and
  `detach_settle_us` behind the survey that follows the loop's first one that finds the entry gone
  (`ZoneLoop::detach_reaches` in `failover/zone_loop/reclaim.rs`). So the detach of one loop takes no attachment that
  another loop made since, under REQUEST-SETTLE below and one `{config}` for both loops. A rollout that changes
  `tick_us` or `detach_settle_us` ends the old loop before the new one starts.
  The margin: the owner measures `LISTING_HOLD_US` on its own clock and the reconciler measures `detach_settle_us` on its own, and a provider's answer that shows an earlier state reads as fresh by the clock of the host that asked. Confirm that `detach_settle_us` exceeds `LISTING_HOLD_US` by the largest difference of the two clocks' rates over the settle time plus one listing call's duration, the longest lag of a provider's answer and the longest landing delay of an earlier request. The least settle time the loop accepts has one `tick_us` of that margin, and the default `DETACH_SETTLE_US` of 300 s has 180 s. A listing answer that lags longer than the margin can still retire the owner of a healthy volume.
  The overlap stays forbidden for what that order leaves out. An attach request of a second loop can act up to one
  tick behind the second of the two listings that a gone entry or a fence's mark rests on, and attaches the instance
  again. An instance that it attaches, and a detach takes again between two surveys, starts no wait. A thread that
  stands still between its last clock reading and its request sends that request late. Each loop spaces its own
  requests and holds its own budgets alone. The write-back that settles a fence's last write covers one loop at a
  time (`ZoneLoop::settle_marks`). So two loops at once can end the attach of a host on the takeover fence and name that host standby of the shard, since the end's write holds the volume record's version and the designation's the shard record's: no second owner follows, and the shard waits for a person where the volume's three pairs are spent at a pair cap of 3.
  The loss attempt: under an open standby gate the loop detaches every host that is bound on a volume of shared reach
  that it displaces, the named standby's among them. Confirm that the change's tree holds the order that keeps such a
  detach off a successor: the barrier's last write ends each such host but the owner in the volume's record
  (`Reconciler::end_named` in `failover/reconcile.rs`), and the planned transfer refuses beside a spare that
  awaits its flip (`admits_transfer` in `host/lane.rs`). The change that opens the standby gate cites in its
  commit message the case
  `the_barrier_s_volume_write_and_the_takeover_s_compare_and_swap_commit_in_one_order` of
  `failover/zone_loop_tests/replace_closure.rs`, passed at that commit. It runs the loop's step beside the
  standby's takeover in both orders of the two writes, and in a tree whose barrier writes no end it fails on its
  claim, with a detach of the new owner's device. That case orders the writes and shows nothing of a request that
  acts late: a detach names the volume and the instance alone, so one that acts behind a later attachment of the
  same pair takes it. The row REQUEST-SETTLE of `docs/storage-assumptions.md` states the time within which a request
  acts, `detach_settle_us` behind its start. No run proves it, and the settle behind an attempt, the settle of the
  loss flip and RECORD-SETTLED rest on it. Record who accepts it as a premise of this zone, and the longest time
  that the provider's record shows from a request to its effect, beside the zone's `detach_settle_us`.
  The fence mark: confirm that the build that is to act writes it ahead of the loop's first act (`marks_written` in
  `failover/loss.rs` returns true in that build). Behind its own detach a loop of such a build flips over a volume
  that lists another state than `error` with no status value; a loop of a build that writes none waits there under `Alarm(Fence)` until a person acts
  ([RB-correlated-hold step 5](RB-correlated-hold.md#step-5-watch-the-replacement)). On this tree `marks_written` returns false outside tests, since `RECEIPT_WRITE_MAX` stands at format 1 and a receipt that carries the mark is of format 2 (`RECEIPT_FENCE_VERSION`). That is the reading of the reader build, the first of the two builds that bring format 2 in, which reads a receipt of format 2, keeps a stored mark at each rewrite inside its attempt and introduces none, and it is no fault of this step: the reconciler service of this tree installs `NoReports` (step 4), so no loop of it sends a detach and no build of this tree is the build that is to act. The confirmation binds from the first change that lets a reconciler service of this tree send a detach: the change that gives the service a report source in the place of `NoReports`, or any other change behind which a loop of the service can act (the entry of 2026-12-29 on the fence mark's confirmation in `docs/DECISIONS.md`).
  The disks that one host reaches: under an open standby gate the loop replaces the lost disk of a shard of `Instance`
  or `Attached` reach by itself ([RB-retirement](RB-retirement.md#a-single-reach-shard)). Where a zone's directory lists
  a disk, or its store holds a shard record of such a reach, a person checks the premises below ahead of the change that
  opens that loop, and ahead of the first raise of either ceiling of the receipt's writers (`RECEIPT_WRITE_MAX` and
  `RECEIPT_JUDGED_WRITE_MAX` in `failover/loss.rs`). A premise whose value differs, and a read that cannot be made, keeps
  the gate closed. Premise 7 is checked as well ahead of each change that lets an owner serve such a shard, whether or
  not that change opens the loop (step 9).

  1. No build of the zone, running or kept for a rollback, is older than the commit `b30788b80f`, from the zone's
     first shard record of such a reach for as long as one stands. With that commit every owner of such a shard
     refuses, at its start, a serving window above 10 s, and an owner that opens a later generation under no label
     waits 20 s, which covers the last window of the owner it displaced
     ([RB-rollback](RB-rollback.md#what-the-code-does)). The read: For the source revision of each build that a host
     of the zone runs or can start, of the release's target and of each artifact kept for a rollback, by the read that
     step 11 marks as blocking: `git merge-base --is-ancestor b30788b80f REVISION`, and
     `git grep -n -e 'WINDOW_MAX_US: u64' -e 'GENERATION_WAIT_US: u64' REVISION -- crates/kestrike/src/failover`. On
     each host, for each owner's configuration file: `grep '^window_us' FILE`. The value that passes: For each
     revision the first command exits 0 and the second prints two lines: one ends in `10_000_000;`, the other in
     `20_000_000;` or `2 * WINDOW_MAX_US;`. Each file prints one `window_us` of 10000000 or less. A revision or a file
     that prints no line fails. The commit says where the rule came in and shows it for no build: a later revision can
     have taken it out, and a build can come from a tree with changes that no commit holds. The showing is about the
     exact build, whose digest is bound to a revision that passes both commands. Step 1 of
     [RB-rollback](RB-rollback.md#step-1-compare-the-format-sets) and of
     [RB-wave](RB-wave.md#step-1-check-the-zone-before-the-wave) holds each later release to it.
  2. Every build of the zone, the rollback's among them, reads receipt format 3 ahead of the build that opens its
     writer, and that build names a record above its read range by a word of its own. The read:
     `kestrike-inspect format-set`, run from each host build, the release's target and its planned rollback;
     `kestrike-reconciler --version` of the running file and of each executable that the service's deployment can
     start; and the section [a record that does not decode](RB-route-store.md#a-record-that-does-not-decode) as the
     opening build's revision holds it. The value that passes: Each `family=Receipt` line reads `reads=1-3`, or a
     higher end. The section names a word of the shard's row for a format above the read range, apart from the word of
     a cut record. While it names none, the premise fails.
  3. The format of every stored receipt was read, and the target build reads each. The read: The scan of
     [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records), and
     `kestrike-record 'replacement#N'` for each `replacement#` key it lists, with the shard's number for `N` ([reading
     a store record](README.md#reading-a-store-record)). [RB-wave step
     1](RB-wave.md#step-1-check-the-zone-before-the-wave) makes the same read ahead of each wave. The value that
     passes: Each `format:` line lies inside the `reads=` range of the target, of its planned rollback and of each
     reconciler of the zone, as premise 2 printed them. A receipt that cannot be read fails; a whole scan that lists none
     passes.
  4. The directory names each local disk of the zone, in service or free, until its volume record reads retired. The
     read: On `{reconciler_host}`: `sudo -u {reconciler_user} jq -c '.version, (.disks // [])[]' -- {directory_file}`.
     From the same scan: each shard record whose `reach:` line reads `instance` or `attached`. On each host, as root,
     for each bind state directory it has:
     `grep -e '^nvme.kind=' -e '^nvme.volume=' -e '^nvme.serial=' {bind_state_dir}/mappings`. The value that passes:
     The `active:` volume of each such record stands in `disks` under the record's owner and reach, and so does each
     volume that a host's mappings hold under kind `nvme` or `hdd`. A volume that an earlier version of the file
     listed and this one lacks has a volume record whose `state:` line reads `retired`. A mappings record left on a host for such a retired volume fails the premise once the volume's row is gone, and that record is the cause.
  5. Each listed disk was read blank ahead of its bind, and is bound again behind each boot of its host. The read:
     Ahead of the bind, as root on the disk's host, over the disk's block device:
     `kestrike-inspect --image DEVICE --range 0:32768 --serial SERIAL` and `cmp -n 16384 DEVICE /dev/zero`, or
     `cmp -n 4096` for a disk of reach `attached`. Behind each boot: `systemctl is-enabled kestrike-bind.service` and
     `kestrike-inspect bind-record --state-dir {bind_state_dir} --volume VOLUME --address 0000:00:00.0`. The value
     that passes: The scan exits 1, since it finds no record, and its `roots:` line reads `not whole (invalid)` for
     each slot it names; `cmp` prints nothing and exits 0: a new network volume reads zero in its first 4,096 bytes
     alone. The unit prints `enabled`, or the record of this step names who binds the disk by hand behind each boot,
     and `boot=` of the `record:` line equals the value of the `boot now:` line. For a disk that is bound already the
     kept output of the first two reads stands. A disk whose volume record reads `state: active` owes none, since no
     pick takes it; a free one with none kept fails.
  6. The loops of one zone run under one `tick_us` and one `detach_settle_us`. The read: On each host that runs a
     reconciler of the zone: the line `times in force` of the unit's running invocation, by step 4's read of that
     line. On each host that runs or can start one: the two fields of its `{config}`, where an absent field stands for
     the default, 10000000 and 300000000. The value that passes: Both values are equal in each such line and in
     each file. A rollout that changes either one ends the old loop first: `sudo systemctl stop kestrike-reconciler`
     on its host, and `systemctl show kestrike-reconciler -p ActiveState` reads `ActiveState=inactive` ahead of the
     start of the loop with the new value.
  7. No program that a host starts by itself writes a file system, a partition table or a discard over a listed
     disk. A pool carries the product's own magic in its root blocks and no signature that `blkid` or a partition
     tool reads, so such a program takes the disk for an empty one. A disk bound to `vfio-pci` has no block device,
     so the exposure is each boot ahead of the bind and each release of the disk. The read has three parts, on each
     host of a listed disk, as root, each recorded with its commands' output and exit statuses. The units that a
     boot starts: `systemctl list-dependencies --all --plain default.target`, for each timer, path and socket unit of that list the units it starts, `systemctl show -p Triggers -- UNIT`,
     and for each unit so found the same list with its name in the place of `default.target` and the same read, until a pass adds no unit.
     The programs they call: for each of those units `systemctl show -p LoadState -- UNIT` and `systemctl show -- UNIT | grep '^Exec'`, which prints every `Exec` line of the unit, those of `ExecStop` and `ExecStopPost` among them, which run where a start fails, and reads
     a vendor unit under `/usr/lib/systemd` as it reads a local one, and the text of each script that a line
     names, wherever it stands, with each program that script starts. The launch data: `cloud-init query userdata`
     and `cloud-init query vendordata`, with `cat /etc/cloud/cloud.cfg /etc/cloud/cloud.cfg.d/*.cfg` and
     `ls /etc/repart.d /usr/lib/repart.d`. The value that passes: each command exits 0, an `ls` of a path that
     does not exist and the `grep` of a unit that prints no `Exec` line apart; each unit reads `LoadState=loaded`, or `not-found` or `masked` under the name as a command of this read printed it, for which systemd starts no program; the record names each unit, each program and each item of launch data that was read;
     and none of them makes a file system, a partition table, an array, a volume group or a discard over a local
     disk, or each that does names its disks by serial and none of those is listed. A part that was not read
     fails: a command that failed, a unit of another load state or under a name that no command of this read printed, since a name that systemd does not know prints no command and exits 0, a unit whose programs were not read, a program that is no script and whose
     manual does not state what it writes, and a host whose launch data another program than `cloud-init`
     applies, until the record names that program and its read. A unit, a program or an item that can act on a
     listed disk fails until it is out of the host's image and its launch data. The read covers the units that the
     default target pulls in, what their timers, paths and sockets start and what those units pull in. It shows nothing of a program that a
     udev rule, a generator or the initial RAM disk starts, and nothing of a command that a person enters: where
     the host's image holds such a program that can act on a local disk, the record names its read as well, or
     the premise fails.

- **Expected invariant:** one reconciler per zone at a time, and a reconciler that starts after another ended
  waits `tick_us + detach_settle_us` from its second survey (RECORD-SETTLED); every owner's store client ends
  each call, its watermark-log write with it, within the `store_deadline_us` its periods were built with; the cited case passes at the commit
  that opens the standby gate; REQUEST-SETTLE is accepted by name, with a longest observed time below
  `detach_settle_us`; for the change from which the fence mark's confirmation binds and for each later one, the build writes the fence mark; and, in a zone with a disk that one host reaches, each of
  those premises holds. `detach_settle_us` exceeds `LISTING_HOLD_US` by more than the stated bounds on the clocks' rates, on a listing call's duration, on the provider's lag and on a request's landing delay.
- **Timeout:** none.
- **Deviation:** two reconcilers can run in one zone with overlapping lives, an owner's store call can
  outlast its `store_deadline_us`, the cited case fails or is absent, REQUEST-SETTLE is accepted by nobody or a
  recorded request acted later than `detach_settle_us`, the build writes no fence mark for the change from which that confirmation binds or for a later one, one of those premises fails or its
  read cannot be made in a zone with a disk that one host reaches, or no stated bound on the clocks' rates, on a listing call's duration, on the provider's lag and on a request's landing delay fits inside `detach_settle_us` less `LISTING_HOLD_US`: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the configuration values, each owner's period and deadline values beside its store client's call
  deadline, the deployment's reconciler count per zone, the output of the cited case's run with the commit it
  ran on, the acceptance of REQUEST-SETTLE with the observed time and its source, the build's reading of
  `marks_written` (for a change ahead of the change from which the fence mark's confirmation binds, with the report source that the reconciler service of the change's tree installs and the file it was read in), the output of each premise's read with its time and its host, and the stated bounds on the clocks' rates, on a listing call's duration, on the provider's lag and on a request's landing delay beside `detach_settle_us` less `LISTING_HOLD_US`.

### Step 3: Every host runs on storage with no sequence arena

- **Effect:** READ-ONLY
- **Precondition:** the deployment the change leaves can run an owner process: the change ships one or its
  supervisor under an open gate or with the gate it opens, enables one or its supervisor under a gate an earlier change opened, or opens a gate for an owner
  process or a supervisor that an earlier change shipped. Every owner process publishes checkpoints
  ([step 9](#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake)), so the condition binds
  every host, and not only a host on which a change enables capture.
- **Target proof:** each host's storage layout. An operator reads that a storage has no sequence arena in two places. The build: the storage values of every owner's plan hold `block_roots` at 0 (`Plan::of`, `host/plan.rs`), a storage with no block root has no sequence arena, and no key of the owner configuration sets that count, so the source of the change's build at that line is the proof for each host that runs it. The owner's own start: an incarnation over a storage with a sequence arena ends ahead of its `Starting` status with the fault `capture SequenceArena`, as the Action states, so an owner that shows `Starting` or a later status runs on none.
- **Action:** confirm that every host runs on a storage with no sequence arena, and that its operators accept the
  limit this sets: a deployed host caches no object above `EXTENT_PAYLOAD` (253,952 bytes,
  `storage/geometry.rs`) until a warm installer for multi-extent entries exists. An incarnation over a storage with a sequence arena ends ahead of its `Starting` status with the fault `capture SequenceArena`, with or without a capture policy (`unserved`, `host/incarnation.rs`). `Duties::capturing` refuses a
  storage with a sequence arena (`CaptureRefusal::SequenceArena`, `host/duties_capture.rs`) and returns the duties
  with no capture policy, which step 9 admits to no deployed host. An owner's plan refuses a configured largest object that needs more than one extent with the 64 bytes its metadata may take, ahead of any device or store act (`Plan::of`, `host/plan.rs`), so a start from such a configuration ends refused: for a configured 300,000 bytes the refusal reads `the values of object_bytes are refused: the largest object of 300000 bytes passes its limit of 253888 bytes: an owner caches objects of one extent, whose payload of 253952 bytes holds an object with the 64 bytes of its metadata; set object_bytes to the limit, and over a volume that a larger value laid out set keys_max to the count the start then names for the volume's record`. Confirm that the owner configuration of each host that owns a volume or stands by for one holds `object_bytes` at 253,888 or less. A host above it does not pass until that file holds 253,888. For the key count, a plan lays out an entry for each key, 64 spare entries and, above them, one for each 16 of those up to 7,016, where the earlier plan laid out two entries a key, so each owner and each standby of a volume that the earlier plan laid out takes a new `keys_max` as well, the count that its start's refusal names for that volume's record. With the earlier `keys_max` the start ends on a fault at the vetting of the volume record (`Plan::vet`), whose words name the `keys_max` that plans the record or say that none does. The earlier build lays out twice that key and refuses the record, so the file changes between the stop of the earlier build and the start of this one, and back at a rollback. Every host that owns a volume or stands by for it states the same `engine_bytes`, or none of them states it: a standby whose file omits the key refuses a sizing past the default's keys at its plan, ahead of the volume. A build from before the key refuses a file that states it, so the line is added behind that build's stop and taken out ahead of an earlier build's start, and a volume of more keys than the default's budget admits has no plan under an earlier build. Where the entries are 64 or fewer, or the delta region changes, the volume is replaced and starts cold, with the new plan's layout in the shard's `layout` of the directory file first. A plan lays out four delta blocks a key, at least 256 and at most 16,384, 65,536 or 262,144 by the volume's kind, its keys, its stated rates and its bytes, where a plan from before the commit `cc3880686c` laid out at most 16,384 on every kind and one before it at most 1,024. Beside that last plan the region stays where the earlier plan laid out two entries a key and its `keys_max` was 64 or less, and where it laid out an entry a key and 64 more and its `keys_max` was 256 or less. Above that the vetting's words say that no `keys_max` plans the record and name the blocks of its delta region, and the refusal stands ahead of every write, so the record, its checkpoint and its prefix stay as they are: no start moves a volume's prefix. On a lab host the way to the longer region is the owner's `reset`, then the wipe of the volume's whole metadata prefix and the detach from every host with the attach anew that this guide's opening states, then the start, which lays the volume out by this plan and starts cold: `reset` neither wipes nor reads the volume, the roots record the prefix, and a start over roots that record another prefix ends `FormatMismatch` and serves nothing. For a zone's volume the way is a replacement volume, a repair that [RB-blocker](RB-blocker.md) holds blocked for a layout that no `keys_max` plans. An owner that starts refuses each put above its own `object_bytes` for its size, status 11 to the client, so a workload that holds larger objects caches none of them on any host; and without an arena a FILL of a larger object
  refuses `Layout(MultipleExtents)` at its reservation (`storage/layout.rs`) where the storage's own cap admits its length. No warm installer
  for multi-extent entries exists.
- **Expected invariant:** no host on a storage with a sequence arena, so no tenure whose capture policy was
  refused for one.
- **Timeout:** none.
- **Deviation:** a host runs on a storage with a sequence arena, or a workload needs larger objects on any host:
  the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the layouts, each host's `object_bytes`, `keys_max` and `engine_bytes`, and the acceptance.

### Step 4: The service has a report source

- **Effect:** READ-ONLY
- **Precondition:** the deployment the change leaves runs a reconciler service that actuates under an open gate.
- **Target proof:** the service's report source in `crates/kestrike-reconciler/src/run.rs`, and the path from a host
  agent's seal to that source's read, in the source of each part; each zone's silent window, `silent=` of the times in
  force that its service prints at its start, with its `report_period_us` and `tick_us` from `{config}`; and, for each host agent of the zone, the detector window (`h` of the
  `DetectBounds` in its `WatchBounds`), the longest read of a standby's local record on its host, the longest time between two of its turns in a row, and one sealed report that holds a refused takeover of a waiting standby.
  The read of those four is `TBD - BLOCKS EXECUTION`: no production build on this tree constructs an agent, so the
  change that ships one names the reads.
- **Action:** confirm that the service reads host reports. On this tree it installs `NoReports`, which answers
  `Unreachable` for every host (`crates/kestrike-reconciler/src/sources.rs`): every
  active or draining host reads `Unknown`, `complete.reports` stays false, the warm-up hold stays on for a run whose
  every admitted directory listed a host in the zone, and no candidate is ever chosen.
  Then confirm that each read of the source returns the newest report its host has sealed. The loop dates a
  standby's nomination by the spacing of its own reads and does not check this premise. A source that serves each
  report late, in order and evenly keeps that spacing short, so a nomination that ended long ago can start a
  takeover fence and end the attach of an owner that serves ([the reconciler
  guide](../../agents/reconciler.md#a-tick-that-runs-over)).
  Then compare each zone's silent window with the longest age that a standing refusal can have when the loop acts on
  it, the sum of five terms. Record each with the place it was read:
  1. Two detector windows: twice the longest `h` of the zone's agents.
  2. The longest of those local record reads.
  3. The time from the sample of the standby's last status to the seal: twice `STALE_US` (6 s) and the longest time between two turns of an agent. It is that long because the waiting process publishes a sample again while it is less than `STALE_US` (3 s) old, and the agent seals it for `STALE_US` behind the turn that takes it.
  4. The part of the gap between two reports above one report period and one tick: the longest difference of `observed_us` between two consecutive documents of one run that reads this source, less `report_period_us` and `tick_us`, and 0 where that is negative.
  5. The time from the survey to the end's last reading of the clock: one `tick_us`, since the loop begins no end later than that (CALL-IN-TICK in `failover/zone_loop/actuate.rs`).

  The silent window has to exceed that sum. Where a term has no read, put no figure in its place: the gate stays closed, as the Deviation says. This is a condition of liveness: it makes no end safer. At or below the sum each refusal can be too old where the loop acts on it. The loop then ends no lost owner, and its shard keeps no owner.
  `fence-overdue` stays quiet where the first three terms alone pass the window, since the loop counts no wait on a refusal that is past it at the survey. It fires at its bound where only the fourth or the fifth takes the age past.
  The service cannot read an agent's window and compares nothing, so this step does. Compare also each zone's bound of a nomination that is due, twice the silent window and the fresh window (`ZoneBounds::nomination_due_us`), with the time a sound standby takes from its owner's loss to the report that states its nomination: its detector's onset count, one probe cycle with its judging window, one retry, twice `STALE_US`, one `report_period_us` and one `tick_us`. The bound has to exceed that time. It follows the report period down and the detector's times do not, so at or below that time a row reads `StandbyStalled` beside a standby that is about to take its shard, and the loop names another host for that standby's place ([RB-blocker](RB-blocker.md#the-loop-names-another-host-for-the-standbys-place)). Read also the loop's times on which a recovery now rests, from the line `times in force` of the unit's running invocation, on each host that runs a reconciler of the zone, as [RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service) reads a line of the running invocation: take `systemctl show -p ActiveState -p InvocationID kestrike-reconciler`, and where it reads `ActiveState=active` enter, with the `InvocationID` it prints in the place of `ID`, `journalctl -o cat '_SYSTEMD_INVOCATION_ID=ID' | grep 'times in force'`, then take the reply once more. The read is one printed line between two equal replies that read `active`. No line, two lines or more, a reply that reads another state and two replies that differ are no read, and the gate stays closed until the line is read: a start that fails prints no line, so the last such line of the journal can be an earlier run's. Record its `attach_stuck_us`, its `stopped_dwell_us`, its `enroll_inflight_max` and its words `serves=N of M shards inside standby_target_us`. Those words count attach starts and state nothing of service: M is the number of shards that the directory listed when that run loaded it, and N is the attach starts that `attach_starts_per_window` admits inside `standby_target_us`, at most M. The loop reads the directory again on each tick and prints no new line of its times, and a tick's status line names in `shards=` the number of shards of the directory that the loop last admitted (`status::line` of the service). So compare M with that number, between the same two replies: `journalctl -o cat '_SYSTEMD_INVOCATION_ID=ID' | grep -E '^tick=[0-9]+ zone=' | tail -n 1`, where no line is no read. Go on where N equals M, M equals that line's `shards=`, and the service's owner accepts on record that a shard can stand without a standby for `attach_stuck_us`, 900 s by default, behind a host that does not enroll: a new loop counts that time from its own first survey, so each restart of the reconciler starts it again. Otherwise raise `attach_starts_per_window` or lower `attach_stuck_us` in `{config}`, or where M differs from that `shards=` start the service again, behind the reads that step 11 makes ahead of a planned restart (`zones.owners_ended` and `gate.unreleased`; [RB-control-plane](RB-control-plane.md#step-3-restart-a-stopped-service) step 3), and read both lines again, or the gate stays closed. Where the zone's directory lists a disk, or its store holds a shard record of `instance` or `attached` reach, one more acceptance stands on the same line: `{escalation_owner}` accepts on record that a zeroed disk counts as a lost one. Under an open gate an owner whose disk reads zero in both root slots under a committed label parks with `entries.metadata` `blank-device`, and the loop replaces the disk once that entry has stood for `stopped_dwell_us`, 300 s by default, with no question to a person. Go on where that value is at least the time in which `{oncall}` answers the parked entry; otherwise raise it in `{config}`, or the gate stays closed.
  Confirm also that each agent's detector window and its jitter come to 2 s or less: an owner counts a peer's store
  read only while it is at most `P_US` (10 s) old, and under a longer window an owner cut off alone beside one peer
  serves hits in the gaps between heartbeats, which can keep `owner-stalled` from firing. Confirm also that each zone's `{directory_file}` places its hosts that are not retired in four partitions or more with two hosts or more in each, or in three partitions with three hosts or more in each ([the partitions a zone needs](../../agents/reconciler.md#the-partitions-a-zone-needs)). Below that rule the loss of one host can leave a named standby whose possible probers span one partition, and the owner's loss then leaves the shard to a person under `QuorumUnreachable`. The directory's load refuses no count of partitions, so this step holds the rule. In a partition of three hosts or more, the loss of the whole partition leaves its shards to a person under `SelfSuspect`, whatever the count of partitions: record for each zone that holds such a partition that its owner accepts this, or give the zone two hosts in each. Confirm also that each zone's survey ends inside its tick with room for the step ([a tick that runs over](../../agents/reconciler.md#a-tick-that-runs-over)). Take the zone's count of listed shards from `{directory_file}` and its `tick_us` from `{config}`. Take the two listings' times and the store's call time from the journal of the zone's running invocation, read as the line `times in force` is read above: `<i>`, `<v>` and `<s>` divided by `<c>` of a line `tick <n> took <d> us, longer than tick_us (<t> us)`. An invocation that printed no such line ended each of its ticks inside `tick_us` at the zone's present count of shards: record that with the `tick=` of its last status line, and take the call time from another zone of the same table and Region where the change adds shards. The survey of a quiet tick takes `instances + volumes + (1 + 3 x ceil(shards / 16)) x c` for a call time `c`. A tick of a loss adds calls to that sum, each of the time `c`: for each group of 16 shards, one where a record of the group names a spare, one where a receipt of the group names a volume that its shard's record does not name, and one where the group has a read of page 0; one for each 16 volume records of the lookups and one for each receipt that the lookups read of a shard the directory no longer lists; for `debt_max_us` from a run's first tick, the restart read's calls, one for each 16 due volume records, one for each receipt it reads and up to six for each shard the directory omits that such a record names; and, in a zone that lists disks, one for each 16 listed disks while the replacement of a single-reach shard stands open or issued. Take the sum with those calls as the zone's worst tick of a loss holds them, at most three for each group beside the lookups', the restart read's and the disks', and record their count. The survey has to end at least one second and the step's own time ahead of `tick_us`. The second is the second send of a lost read. The step's own time is the time of its requests: one store call for each record that it reads again and for each record that it writes, and its provider requests. A step acts only within `tick_us` of its survey's time, so a zone whose survey takes `tick_us` has every step discarded and repairs nothing, and one whose survey ends inside that margin starts steps that find no time for their requests. The service refuses no zone for its size, so this step holds the rule.
  Then confirm that a refusal reaches a seal at all, in two parts. Each host's longest local record read is shorter than `STALE_US`: the waiting process publishes nothing during that read and the agent drops the status before it, so behind
  a longer read each report can be sealed with no entry of the shard, and the sum above does not show it. And one report that the build of each host sealed holds the entry of a waiting standby with `entries.recovery.kind` `takeover`,
  `entries.recovery.outcome` `refused`, `entries.recovery.check` `unfenced` and a number in `entries.recovery.age_us`: the loop ends no owner on a refusal with no age.
- **Expected invariant:** a report source that answers the zone's hosts, each read with the newest report the host
  has sealed, in each zone a silent window above the sum of the five terms, a bound of a due nomination above a sound standby's time to its nomination, hosts in the partitions a zone needs, and a survey that ends at least one second and the step's own time ahead of the zone's `tick_us`, by the zone's own times and with the calls that a tick of a loss adds, on each host a longest local record read below `STALE_US`, and from each host's build a sealed report with such an entry. In each zone the running invocation's `serves=` admits a start for each shard that it loaded, that number of shards is the `shards=` of the invocation's last status line, and the wait of `attach_stuck_us` behind a host that does not enroll is accepted on record; in a zone with a disk that one host reaches, a zeroed disk is accepted on record as a lost one and `stopped_dwell_us` is at least the time in which `{oncall}` answers a parked entry.
- **Timeout:** none.
- **Deviation:** the service still runs `NoReports`, a read can return an earlier report while a newer sealed one
  waits, the source of the path does not settle that, a host's longest local record read is `STALE_US` or longer, no sealed report of a host's build holds such an entry, a zone's hosts stand below the partitions a zone needs, a
  zone's silent window is at or below that sum, or one of its terms is not read: the gate stays closed. It stays closed too where a zone's bound of a due nomination is at or below a sound standby's time to its nomination, or a term of that time is not read. It stays closed where a zone's survey, by the sum of the Action with the calls that a tick of a loss adds, ends less than one second and the step's own time ahead of its `tick_us`, or a term of that sum is not read. It stays closed as well where a zone's line `times in force` of the running invocation is not read, where its `serves=` admits fewer starts than it names shards or names another number of shards than the invocation's last status line, where nobody accepts the wait of `attach_stuck_us`, or, in a zone with a disk that one host reaches, where nobody accepts a zeroed disk as a lost one or `stopped_dwell_us` is below the time in which `{oncall}` answers a parked entry.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the source the change installs, or the one an earlier change installed for the service, and the
  lines of the path that show that a read returns the newest sealed report; each zone's silent window beside the five
  terms of the sum, each with the place it was read; each zone's bound of a due nomination beside the terms of a sound standby's time; each zone's hosts by partition; each zone's count of listed shards, its `tick_us`, the two listings' times and the store's call time, each with the line or the document it was read from, the count of calls taken for a tick of a loss, the step's own time, and the survey's time by the sum beside `tick_us`; each host's longest local record read beside `STALE_US`; and the sealed report with the refusal's entry, by its host, boot and sequence. Each zone's line `times in force` with its host, its two replies and the invocation's last status line beside it, and each acceptance of this step with the person who gave it.

### Step 5: Operator commands exist for the gated steps

- **Effect:** READ-ONLY
- **Precondition:** the change, but one behind step 13's signature for which the Applies to row does not select this step; or a switch of the alarm catalog's SHA-256 or of the alarm evaluator's build, which enters at this step's check of the pair.
- **Target proof:** each runbook step that reads `TBD - BLOCKS EXECUTION`.
- **Action:** for each such step, confirm that the change names the command, its access and its approvers, and
  that the runbook is revised to name them. Confirm also that an alarm row or a named monitor opens each procedure
  whose Entry points row names a state that only a report entry shows. Seven such states exist today, and a row of
  the alarm catalog reads each, at ticket severity. `retirement-parked-fresh` reads a fresh acquisition that
  parked at `E = 0` with a retirement request: its entry reads `entries.ended` `retire`, kind `fresh`, `next`
  `flip` and `entries.flip` false, names no tenure and so joins no shard and sets no class; the row tests neither the record's `E` nor the shard's class, and it fires as well on a fresh acquisition that parked behind its own bump, over a record at `E = 1`; so neither `retirement-requested` nor `shard-blocked` fires on
  it ([RB-retirement](RB-retirement.md)). The row reads `next` `flip` so that it stays silent on the successor of
  the parked incarnation, which carries the label `retire` on its own entry and requests nothing once it acquires
  its tenure. `fresh-refused` reads a fresh acquisition that refuses with no retirement request and reruns at
  `E = 0`, or parks over a shard record of single reach: it reads kind `fresh`, outcome `refused` and `next` `stop`, at `E = 0` with class `fresh`, on each attempt (a fresh
  refusal reads `next` `restart` only beside a record whose `E` is above 0), so neither `shard-blocked` nor
  `recovery-stuck` fires on it, and the row fires on three consecutive reports of it. A start that finishes an interrupted first acquisition (`Fresh::resume`) and whose own bump the store refused or left unanswered reads kind `fresh`, outcome `refused` and `next` `stop` as well, at an `E` above 0
  ([RB-blocker](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request)). `owner-stalled` reads an owner
  that stalls while its health bit reads true, which keeps `entries.served` flat on fresh reports
  ([RB-blocker](RB-blocker.md#an-owner-that-stalls-while-its-health-bit-reads-true)). Its window is six
  consecutive reports of one tenure that show no rise behind a baseline report: six times the zone's configured
  `report_period_us`, which is 60 s at a period of 10 s.
  That section names the baseline report, and
  it is none of the six. The six is an assumed number of the alarm catalog, ruled in the owner's place by an
  entry of the campaign's decision ledger that `docs/DECISIONS.md` records with its terms; no measured span
  stands behind it, and the owner has adopted no value. The window's terms hold for a zone whose
  `silent_periods` reads 6, the zone loop's default, and whose `report_period_us` is longer than the host
  agent's bound on a status's freshness (`STALE_US`, 3 s): at a period at or below that bound
  one owner status can stand in more than one report, and its count reads flat between them. Read both values
  from each zone's `{config}`. From this revision's build on, the zone's reconciler refuses a `{config}` whose report period is at or below that bound (`zone configuration refused: ReportPeriod`, [RB-control-plane](RB-control-plane.md) step 3); a reconciler of an earlier build loads one, so the read stays. The report holds no count of reads offered, so the row
  also fires on an idle owner, and step T1 of the stall procedure tells the two apart from the client's side.
  The row fires once on a flat run and raises nothing more until the count rises or the run ends another way,
  so step T1 keeps an idle owner's ticket open and repeats its reads meanwhile. The count is of completed reads alone,
  and step T1 confirms a stall only where
  one named read, still unanswered, is linked to its receipt by the tenure's process and has waited on the
  owner's work for no less than the window counted from that receipt, with the owner process's own counts as
  supporting evidence. The device-hold rows read no such stall on this tree: a
  stalled serving owner keeps its tenure and a true health bit,
  so the stall starts no restart
  and reaches no device check
  ([RB-hold-device](RB-hold-device.md#step-d1-read-the-hold)).
  `owner-ended-fault` reads an owner entry that reads `entries.ended` `fault`, which is a refused root area,
  another setup fault, a death by a signal or a served tenure that ended with no plan, and `metadata-unsupported` reads an entry that reads `entries.metadata` `unsupported` in
  phase `recovering` or `withdrawn`. The row reads the host's entry, and the shard's class is apart from it: an entry at the shard record's tenure classes the shard as
  [RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses) states, and an entry that names no tenure, as the one the host code builds for a hold over a root of an unsupported version, joins no shard and sets no class. `first-format-held` reads an entry that reads `entries.metadata` `unformatted` in the same two phases, the entry of a bring-up whose first format the volume's guard held back ([RB-blocker](RB-blocker.md#a-volume-whose-first-format-is-held-back)). An entry that reads
  `unsupported` in phase `starting`, `standby` or `closing` at the record's tenure would class the shard the same way, and no row reads it. The host code builds one in phase `closing`,
  under a closed authority, with no tenure, and hands it over as its incarnation ends; it builds none in phase `starting` or `standby`. It is none of the seven: a change whose build can publish
  one names a row or a monitor for it, or the gate stays closed. Of the seven rows, these read an entry that code of
  this tree publishes. `owner-stalled` and `command-unanswered` read a serving owner's entry: the serving duties publish it, and the host
  agent seals it. `retirement-parked-fresh` reads the entry of a fresh acquisition's retirement request: its park
  offers the status that carries it ahead of each of its waits, and a report carries the entry only while the host agent's last receipt of that status is within `STALE_US`, no later status of the volume has replaced it and the entry fits under the cap of 128 entries; a report without the entry does not show that the park ended. So does `fresh-refused` over a shard record of single reach, whose parked refusal publishes its entry
  (`single_refused_status` in `host/incarnation.rs`). Three rows, `fresh-refused`,
  `metadata-unsupported` and `first-format-held`, read the entry of a final status the host code hands over as its incarnation ends, unless
  that end unwound ahead of the hand-over: a fresh refusal that reruns, a hold over a root of an unsupported version, and a bring-up whose first format the volume's guard held back. An unwind behind the hand-over, of the cold fallback or of the custody's release, leaves the status the cell accepted. The supervisor that
  hands such a status to a host agent ships on no tree. It stands in a lab build alone, where its own host agent (`supervised_agent` in `bind/mod.rs`) takes the statuses its child wrote to the status pipe and seals them into its host report. None of these three fires in a deployment until a shipped build seals
  its entry. The entry of `owner-ended-fault` has two sources, and a third in a process of several owners ([one owner of several](RB-hold-device.md#one-owner-of-several-that-share-a-drive)). A bring-up that ends on a setup fault leaves a final entry of its own under the label `fault`: the host code hands it over as the bring-up ends, unless that end unwound ahead of the hand-over, and the supervisor that hands it to a host agent stands in a lab build alone and ships on no tree. A serving successor's entry carries its predecessor's label, and only that source shows that a rerun served: the next incarnation carries its
  predecessor's exit label on every status, the serving duties publish it and the host agent seals it, so
  `owner-ended-fault`, which reads the label and no phase, fires on the first report that carries the faulted
  incarnation's own entry or the entry of a successor that serves behind it, behind a death by a signal or behind a served tenure that ended with no plan, to which the supervisor gives the same label at the next start. The row reads no tenure: it fires once on a run of
  consecutive reports of the host whose owner entry for the shard and the volume reads the label, fires again
  behind a report that omits the entry or carries it under another role or with another exit label or none, and
  raises nothing more for a second successor whose entry reads the label on the next report, which continues the
  run ([RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses)). A firing on a serving
  successor's entry reports a fault a rerun cured; it is no alarm for a bring-up that keeps faulting: the host code builds the entry of a bring-up that ends on a
  setup fault and hands it over as the bring-up ends, the supervisor that hands such a status to a host agent ships on no tree, and that state keeps the gate closed until a shipped build
  seals that entry. A row opens its procedure only where the alarm evaluator the deployment runs evaluates it.
  `owner-stalled` is the one row under the condition `flat`, which a reader of the catalog's conditions as they
  stood before it does not hold, and the catalog's `version` reads 1 with and without the condition, so the
  version tells no such reader apart. Confirm that the evaluator the deployment runs loads the catalog the change
  ships, fires `owner-stalled` on the row's control, a served count that stays flat for six consecutive reports
  of one tenure behind a baseline report, and stays silent on its clean twin, where the count rises on the
  report that would fill the six. `shard-blocked`, `store-unread` and `owner-lost-unfenced` state `again`, a member that a reader of
  the row shape as it stood before it does not hold, and the version tells no such reader apart either. Confirm
  that the evaluator build the deployment runs, with the catalog bytes the change ships, fires `shard-blocked`
  once over three statuses that count a blocked shard, 29 that count none and three that count one, and twice
  over a second history, from a fresh state, where 30 that count none stand between the two runs of three. The
  statuses that count none read their store and their volume listing (`zones.flags.store` and
  `zones.flags.volumes` true), since the row's guards hold a zero beside a read that was incomplete. The row's control pair does not show this: it fires once under either rule.
  Confirm the same of `store-unread` over its own window: once over six statuses that count an unread shard, 29
  that count none and six that count one, and twice with 30 that count none between the two runs of six. Confirm the same of `owner-lost-unfenced` over its window and its count: once over six statuses that count a shard, 35 that count none and six that count one, and twice with 36 that count none between the two runs of six, where the statuses that count none read their store, their instance listing and their volume listing (`zones.flags.store`, `zones.flags.instances` and `zones.flags.volumes` true). Those histories pass an evaluator that skips a guard, so confirm each guard by a history of its own, from a fresh state: for `shard-blocked`, once for each of its two flags, three statuses that count a blocked shard, 29 that count none, one that counts none and reads that one flag false, and three that count one; for `owner-lost-unfenced`, once for each of its three flags, six statuses that count a shard, 35 that count none, one that counts none and reads that one flag false, and six that count one. The evaluator fires once over each: it holds the status whose flag reads false, and an evaluator that counts it as a clear status fires twice. Each history so far holds one boot of the status writer, and a run goes on over a restart of the reconciler, so confirm that `shard-blocked` fires once, on the third status, over each of two more: six statuses of one writer host that all count a blocked shard, the first two of one boot and the last four of another, and six with the first three of one boot and the last three of another. An evaluator that ends a run at a new boot fires on the fifth status of the first and twice over the second. `fence-foreign`, `fence-overdue` and `shard-unserved` state `again` 0, which a reader that holds the member may still refuse or skip: confirm that the evaluator fires each of them twice over three statuses of one writer whose `zones.events.begun` count of the row reads 0, 1 and 2, and once over 0, 1 and 1. `volume-lost`, `quorum-unreachable`, `replacement-held`, `replacement-exhausted`, `stale-serving`, `moved-unserved`, `standby-silent` and `no-standby-past-target` state `again` 0 under the condition `positive`, which a reader that takes the member's 0 on a `delta` row alone refuses or skips: confirm that the evaluator fires each of them twice over statuses of one writer whose count of the row reads 0, 1 and 2 with every source flag true, once over 0, 1 and 1, twice over 2, 1 and 2, and, over 1, 0 and 1 where the status that counts 0 reads `zones.flags.store` false, once for `quorum-unreachable`, `replacement-held`, `replacement-exhausted`, `standby-silent` and `no-standby-past-target`, whose guard holds that zero, and twice for `volume-lost`, `stale-serving` and `moved-unserved`, which state no guard on that flag. `moved-unserved` and `no-standby-past-target` state a guard on `zones.flags.warm-up`, so each status of their histories reads that flag false. `surveys-late` states `above` on a zone field, which the evaluator reads as a run over one report where it reads an `above` row of the report once for each shard and tenure: confirm that it fires `surveys-late` once over statuses of one writer whose `zones.surveys_late` reads 1, 2, 3 and 4, a second time behind a status that reads 0 and one that reads 3, and on none of three statuses that read 1. That zero alone does not show how the evaluator reads a status that counts an alarm: confirm also, where the middle status reads `zones.flags.store` false, that over 2, 1 and 2 it fires each of the five guarded rows once and `volume-lost`, `stale-serving` and `moved-unserved` twice, and that over 1, 2 and 2 it fires each of the eight twice, the second time on the middle status.
  That check is of a pair, the evaluator's build and the catalog's SHA-256, and
  it holds for that pair alone. A switch of either, the catalog that the evaluator loads to one of another
  SHA-256 or the evaluator to another build, a reload and a rollback among them, enters this check again, with
  or without a change that the Entry conditions row's other sentences name. Before the switch, verify on the
  exact candidate pair that the candidate evaluator loads the catalog as shipped, fires `owner-stalled` on the
  row's control and stays silent on its clean twin, and fires `surveys-late` and each row that states `again` over the histories
  of its check as this Action states them, the history of each guard among them, and bind that evidence to both
  identities.
  Where the check
  fails or its outcome is unknown, make no switch: the deployment keeps the last pair that this check verified,
  and where it verified none, activation stays blocked. A row that the candidate skips has no credit there. The
  entry displaces none of this step's provisions for a named monitor and waives no step of 11 to 13 that
  applies to a change the switch comes with.
  At a switch the candidate pair passes the check itself: a named monitor stands in for the stall row only
  where no pair was verified, and for no load of the catalog and no firing of `surveys-late` or of an `again` row.
  The act of a switch is `TBD - BLOCKS EXECUTION`: this tree defines neither which act is the switch nor the
  one publication that is bound to both checked identities, and each pair that can run between the first act
  and the last is a candidate pair of its own. Nor does it define how the candidate pair is run apart from the
  deployed evaluator with the build that ran and the catalog it loaded read back, which read behind the switch
  shows that each running evaluator runs the checked pair, or who checks the record of a switch taken alone
  where no signature of step 13 stands, and where that record is kept. The check, the kept pair and the record are those of each evaluator with each catalog
  it loads, and a record of this step that names another pair, a signed one among them, is no evidence for the
  candidate pair. This check is a condition of a switch and not the whole of it: it shows nothing of a plateau
  at a served count of zero, of the runs, the baselines
  and the latches that are open when input passes to the replacement, of the other rows that the deployment
  credits to the evaluator, the retry loop of `fresh-refused` among them, of the states and the schemas that
  the builds running or startable at the switch can write, also for a rollback to a pair that passed earlier,
  or of the status readers that step 11 retains. The blocked act stays blocked until its procedure shows each.
  A sealed refusal is not yet a ticket of `fresh-refused`: the row fires on
  three consecutive reports of the refusal, and a build that seals a refusal on each failed attempt and puts a
  report that reads the next attempt in flight, or one that omits the entry, between them ends the run of three
  each time, so its retry loop opens no ticket. So credit `fresh-refused` for the build and the configuration
  of the change only where a fresh acquisition that refuses and reruns at `E = 0`, kept refusing across the
  row's run of three at the zone's configured `report_period_us`, opens the row's ticket through the publisher
  and the sealer of the build each owner host runs behind the change and through the alarm evaluator the
  deployment runs. `exit-restarting` reads `entries.ended_exit`, which an agent seals from schema 10 on: a host whose agent seals schema 9 gives the row nothing to fire on ([RB-route-deploy](RB-route-deploy.md)). The seventh row, `command-unanswered`, reads a serving owner whose device held a command with no answer for 30 s or longer: `entries.unanswered` rises inside one tenure, and the row fires on the first rise of a run of reports ([RB-hold-device](RB-hold-device.md#a-device-command-that-the-device-held-with-no-answer)). The row has the standing form of `read-failed`: a rise on the report next to a rise raises nothing more, a report at the count's largest value fires each time, and a tenure's first count above zero is a rise from zero where the report one sequence below, of the same writer boot, held no entry of that tenure; like every rise it fires where the report before it showed none, of whatever tenure. The tenure's serving duties keep that count. Each status they build takes a sighting, which notes each command that the driver accepted and that has no answer. The sighting that first sees a command dates nothing, a sighting of a later sample whose turn's tick proved the device's completion queue empty knows it sent, and the next sighting of a sample later still dates it by that sample. A later sighting whose own turn's tick proved the device's completion queue empty counts each one that still stands there, where that turn's sample stands 30 s or more above the date (`host/duties_unanswered.rs`). The count misses an admin command and a command whose driver call never returned. It never counts a command ahead of its thirtieth second, and no bound holds on how far behind it counts one: the duties' knowledge that a command sent and the count each wait for a turn whose tick proved the queue empty, so a held command stays uncounted while each status turn's pick delivers a completion or has no room. A command short of its count at the tenure's end stays uncounted, and the tenure's last status still counts one that qualifies on it. The SPDK driver counts a timed-out command only where its configuration names a timeout for I/O commands, and a host's plan names no timeout for I/O commands for the owner it starts (`timeout_io_us` in `host/plan.rs`), so no entry carries a count of the driver's. The field, the row and the procedure stand on this tree, and the gate of the unanswered device command stays closed on a check that no case of this tree makes. A field name, a row and a procedure can all stand while the row selects standby entries alone or routes nowhere, so `{runbook_owner}` confirms them as for `owner-stalled` above, and `{approver}` checks it with the alarm evaluator the deployment runs and the catalog the change ships. The inputs are reports that the publisher and the sealer of the build each owner host runs behind the change made from a serving owner: the reports of a run in which the owner's device held one command with no answer, the only command of that run that can add to the count, and the report that the same build sealed from that owner in a run with no such command. The check holds the command for 30 s by a clock of its own and on until a report reaches it whose entry of that owner, of role `owner` in phase `serving`, carries the count. The check passes where the evaluator fires `command-unanswered` on that report, for the series of that owner's shard and volume, the firing opens the row's procedure, and the evaluator stays silent on the report of the run with no such command. The check's clock starts at the command's submit, which the check can see; the command's send and its date come later, the date as a status turn's sample. The count comes with the first sighting that qualifies, which stands 30 s or more above the date: behind the clock's thirtieth second by at least the time from the submit to the date. So the check holds the command on behind that second until a report carries the count. The check reads its clock at the receipt of each report, and a report that carries the count and reaches the check ahead of the clock's thirtieth second fails the check. The check sees when a report reaches it and not when the entry in it was built: the duties count ahead of the status they build, a status can be turned down or replaced, the seals are paced, and `sealed_at_us` dates the seal. No member of the entry states the time of the count, so a count made early and sealed late is not shown by this check. The row fires on a rise and has a latch, so the check hands the evaluator that owner's reports in their order, as one series of one tenure of which the evaluator holds nothing yet: a report whose entry of the tenure holds a known 0, and then the report whose entry holds 1. The report ahead of the one that carries the count shows no rise itself. The silent history is a run of its own, whose report the evaluator accepts and whose entry of the tenure holds a known zero: a report with no entry of the tenure, with an unknown count, or one that the evaluator dropped as a duplicate is silent for another reason, and a count above zero there fails the check. A first count above zero and below the largest value, 4,294,967,294, that the evaluator reads with no report ahead of it is a baseline and fires nothing; a count at the largest value fires on each report. The catalog's control and its clean twin show neither: a build whose owner never fills the field passes on them. Without both results the gate stays closed. Two more states have no row, and each keeps a gate closed. The first is a held checkpoint name of a shard of `instance` or `attached` reach. The hold is a file of an owner's state directory whose name is `authority-unconfirmed-` and 64 lowercase hexadecimal digits with nothing behind them; a name that goes on behind the digits, as with `.tmp` or `.legacy`, is no hold ([RB-blocker](RB-blocker.md#a-single-reach-sequence-that-refused)). On each host of a listed disk, as root, in Bash, with `{bind_state_dir}` and then each `{other_state_dir}` in the place of `DIR`: `command ls -A --quoting-style=literal -- DIR | grep -xE 'authority-unconfirmed-[0-9a-f]{64}'; echo "${PIPESTATUS[*]}"`, where `command` and the option keep an alias, a function and the shell's `QUOTING_STYLE` from changing a name. The last line prints the exit statuses of `ls` and of `grep`: `0 1` where the listing read whole and shows no hold, `0 0` behind each hold it shows, and a first status above 0 where the listing failed, which is no read. An empty directory and another one than the owner's read `0 1` as well, so a listing counts for a listed disk only where the same `DIR` holds the `mappings` file that premise 4 of step 2 reads, with that disk's volume in it: `grep -xF 'nvme.volume=VOLUME' DIR/mappings` prints one line and exits 0. Go on where each listed disk of the host has such a listing and each listing ends `0 1`. A listing that failed, and a listed disk with no such listing, keep the gate closed for the host's shards of such a reach until the listing is made. Behind a hold, read the `checkpoint:` line of the shard's stored record, as step 11 reads it. The digits digest the instance, the volume, the attachment and the key incarnation of the host-local record (`unconfirmed_name` of the bind module), and no tool of this tree prints the name of the present binding's hold, so a hold that is found is taken as the present binding's. With `checkpoint: none` this step goes on and records the name. With a named checkpoint, or a record that is not read, every start of the shard can park ahead of its connect and its bump (`SingleReachCheck::Unconfirmed`) and no command ends that state: the gate stays closed for the shard, and the name goes to `{escalation_owner}` with the record. The file stays in place, and no person removes it: a sequence alone removes it, behind its own acknowledged write of a record that names neither a checkpoint nor ancestry, and no start is owed that write. The second is a named standby that keeps refusing `unfenced`, as it does while the reconciler is stopped beside a lost owner ([RB-control-plane](RB-control-plane.md#what-the-code-does)). The lost host's shards then stay unserved, and `status-late` and `status-absent` alone fire, which name no shard. So the gate stays closed until the change that opens it brings an alarm row that reads `entries.recovery.check` `unfenced` where `entries.role` reads `standby`, and the procedure that the row opens. In simulation such a row over a window of 80 reports fired in 704 of 704 runs with the loop lost and in none of 704 with the loop running; the probe is none of this tree's.
  Confirm one road more for a change that gives `HostGate` a production constructor for a volume of shared
  reach. A first acquisition whose activation write ends with a medium status, or with none, leaves its refusal
  marker, and each later start asks for a flip. While neither its volume nor its owner's host reads lost, no
  writer of this tree gives such a shard a spare ([RB-retirement step 3](RB-retirement.md#step-3-choose-the-exit)). So that
  change carries a road out of the refusal, with a passing case for a new shard and one for a shard whose first
  acquisition runs on the spare of a flip. Behind a flip, the further spare inherits and fences the coverage of
  every invalidation that was acknowledged ahead of the first flip, it starts a new generation, and the volume
  that is retained serves never again. Records that are made again on another volume are a road for the new
  shard alone: one that never flipped, where a strongly consistent read shows that nobody served from it. An
  attempt of 1 with no fence is no such reading until the change shows that it is one. The change that gives
  `OperatorRelease` a production constructor lands ahead of that change or with it. Its flip takes the spare
  that the two persons approved as an input and refuses another one at its first read of the shard record as at
  a later one, where `Reconciler::flip_for` takes none on this tree and holds its later reads to the spare that
  the first one named; and it carries an operator's command for the retirement of a volume and one that moves a
  receipt past the volume it created to the receipt's next attempt. The change also shows whether an ordinary
  crash or a power cut inside the activation write can leave the marker over a healthy device. Where one can,
  that conflict with the rule that a healthy device opens again by itself is an entry of its own in
  `docs/DECISIONS.md`, and the gate stays closed until it is ruled.
  Confirm the reads that a first acquisition of shared reach still lacks. The first change that gives `HostGate` a
  production constructor for a volume of that reach brings the record of each. Each is a run of the program that the
  change opens, over its store and its hosts' settings, on a real volume of the kind:
  - one whole first start of a shard with two or more coverage pages;
  - a start killed at each step from its bump to its closing write, and between the fences of two pages, each with the
    start behind it;
  - a reboot, a stop and a power cut of the host, each once between the bump and the Acquire and once between page 0's
    fence and the closing write;
  - the store refusing, throttling and leaving unanswered the first bump and the closing write: on a first start, on one
    that finishes an interrupted first start, and on a restart whose record names no checkpoint;
  - an alarm row that fires on a start whose closing write is refused at every try;
  - a first start on a host whose state directory has no space left, and one while the host's instance metadata service
    gives no answer, each with the real fault on the host: the start runs again and goes on by itself once the fault
    ends, and while the fault stands `shard-unserved` pages ([RB-shard-unserved](RB-shard-unserved.md)). That page needs
    a source of host reports in the reconciler service that the deployment runs, so the source is live ahead of the
    opening;
  - a start killed with data writes open, and the same units filled again by the start behind it;
  - a start stopped and woken with the device in place, and once more behind a forced detach and a new attach.

  Beside the runs stands the digest of each artifact that a host can run or be rolled back to, with the source lines of
  its closing write and of `Fresh::resume`. A change that enrolls a standby brings one run more: an owner that has
  bumped is stopped, a second host takes the shard over through a store that both reach, and the first one, woken, gives
  no hit and no acknowledgment and writes nothing to the volume.

  Confirm the record of an owner's end at its full command table. Every change that opens a gate of service for a
  volume of shared reach brings one. On this tree no such record stands for any table, of 16 commands or of 192: every
  exercise of the measuring cell ran its owner at a table of 8, one operation at a time. The record holds:
  - the owner's configuration as the deployment gives it, the sizes of the writes the deployment sends, and
    `table_depth`, `open_writes` and `write_join` of the line `run: shape=` of the owner's start. These three are inputs
    of this step's record, so a later change of one of them takes this step again;
  - rounds that end the owner's process with no warning, rounds that stop it in good order, and rounds in which the
    standby on the other host takes the volume over while the owner serves, both owners over one store. Each round
    states how many commands stood open at that instant, and that count is the full table;
  - what stands behind each round: no wrong byte served, no version served that an acknowledged INVALIDATE covers, no
    block of the volume changed behind the fence, and a later start that opens with nobody's act;
  - each acknowledged fill that a round lost, with its age at the end, beside the time that
    [the durability page](../../durability-guarantees.md) states for the owner's plan. That page states a time and no
    bound, so an older one stands in the record with its cause, and the rule below says whether the round passes;
  - the count of rounds for each volume, and each refused start with the time to the one that opened;
  - each program's digest with the host that built it, which is the host that ran it;
  - the rule by which a round passes, written ahead of the first round.

  Confirm what bounds the acknowledged fills that a sudden end takes, where the change opens a gate of service for an
  owner on `ebs` whose shard names a standby and whose configuration states both rates of its volume. No run of this
  tree tells how old such a fill is behind a journal write held for longer than 3 milliseconds. One of two stands:
  - the record of rounds that end the owner with no warning while one journal write is held for 50 milliseconds, and of
    rounds in which two such writes are held one behind the other, with the age of each fill that a round lost and the
    rule by which a round passes, written ahead of the first round;
  - the deployment's acceptance of a count as the only bound, with the person who gave it: such an end takes at the most
    what the journal's queue of up to 32 blocks holds, as [the durability page](../../durability-guarantees.md) counts
    it, whatever the age.
- **Expected invariant:** no runbook step a paging alarm reaches reads `TBD - BLOCKS EXECUTION` on a path the
  owner wants verified, and every state named above, the stalled owner included, has an alarm row of the catalog
  whose entry the build that runs on the deployment's owner hosts behind the change publishes and seals, the
  change's own or one an earlier change shipped that still runs there, or a named
  monitor, that opens its procedure. The stall row names its window with a value, six consecutive reports of one
  tenure, and the operator file's `{stall_window}` states that window for the zone as six times its configured
  `report_period_us`. Each zone's `silent_periods` reads 6, and its `report_period_us` is longer than `STALE_US`.
  The alarm evaluator the deployment runs loads the catalog the change ships, and it fires `owner-stalled` on
  the row's control and stays silent on its clean twin, or a named monitor reads the stalled owner. It fires
  `shard-blocked` once over the history with 29 clear statuses and twice over the one with 30, and `store-unread`
  alike over its two histories, and `owner-lost-unfenced` once over the history with 35 clear statuses and twice over the one with 36, and it fires each of the two guarded rows once over each history whose last status ahead of the second run reads one guarded flag false. A fresh
  acquisition that refuses and reruns at `E = 0`, kept refusing across the run of three of `fresh-refused` at
  the zone's configured `report_period_us`, opens that row's ticket through the publisher and the sealer of the
  build each owner host runs behind the change and through that evaluator, or a named monitor is shown to open
  the procedure for that retry loop. The evaluator's build and the catalog's SHA-256 that the deployment runs
  are a pair that this step's check verified, with no switch of either, a reload or a rollback among them,
  ahead of that check on the candidate pair, or, for the stall row alone, a named monitor reads the stalled
  owner. For the row `command-unanswered` the build of the owner hosts published and sealed each input. Two are reports of one tenure of a serving owner whose device held one command with no answer, in the order of their acceptance: a report whose entry of the tenure holds a known 0, and then the report whose entry, of role `owner` in phase `serving`, carries the count. The third is the report of the silent run, in which that owner's device held no such command and whose entry holds a known count of zero. The check's clock, started at the command's submit, held the command for 30 s and on until a report carried the count, and no report that carries the count reached the check ahead of that clock's thirtieth second. The alarm evaluator the deployment runs fires the row on the report that carries the count, for the series of that owner's shard and volume, the firing opens the row's procedure, and the evaluator stays silent on the silent run's report. Each listed disk has a listing of the state directory whose `mappings` file holds its volume, each listing read whole, and none shows a hold beside a shard record that names a checkpoint or is not read.
  A change that opens `HostGate` for a volume of shared reach names the road out of a retained refusal of a
  first acquisition, the runs of its two cases, the change that carries the approved spare and the two
  operator's commands, and the showing on a crash and on a power cut.
  For a volume of shared reach, the record of an owner's end at its full table stands under the configuration that the
  change leaves, and each of its rounds met the rule written ahead of it.
  For an owner on `ebs` with a standby and both rates stated, the record of its sudden end beside held journal writes
  stands, or the acceptance of the count as the only bound.
- **Timeout:** none.
- **Deviation:** a step stays unknown: its runbook cannot read `VERIFIED` for that path. A state named above has
  no alarm row and no named monitor, or the stall row names no window: the gate stays closed. A row reads an
  entry that no build running on the deployment's owner hosts behind the change publishes and seals, a host that
  runs another build included: no report of such a host carries the entry, the row fires on none, its state has
  no alarm there, and the gate stays closed until every such host runs a build that publishes and seals the entry
  or a named monitor reads the state. A zone's `{config}` states another count of silent periods than 6, or a
  report period at or below `STALE_US`: the window's terms do not hold for that zone, and the gate stays closed
  for it until the window is ruled again for it or a named monitor reads the state. The operator file states no
  `{stall_window}` for a zone, or another span than six times its configured `report_period_us`: the gate stays
  closed. The alarm evaluator the deployment runs refuses the catalog the change ships: it evaluates no row of
  it, no state named above has an alarm there, and the gate stays closed until that evaluator loads the catalog.
  That evaluator loads the catalog and raises nothing on the row's control, as a reader that skips a condition
  it does not hold does, or fires on its clean twin: the row does not read the stalled owner there as the
  catalog states it, and the gate stays closed until that evaluator fires the row on its control and stays
  silent on its clean twin, or a named monitor reads the state. That evaluator fires `shard-blocked` twice over
  the history with 29 clear statuses, as a reader that skips `again` does, or once over the one with 30: the
  gate stays closed until that evaluator fires the row as the catalog states it, and `store-unread` and `owner-lost-unfenced` alike, each over its own two histories. Or it fires `shard-blocked` or `owner-lost-unfenced` twice over a history whose last status ahead of the second run reads a guarded flag false: it counts a held status as a clear one, and the gate stays closed the same way. It fires `fence-foreign`, `fence-overdue` or `shard-unserved` once over the counts 0, 1 and 2, as a reader that skips `again` 0 does: a second shard's page is lost there, and the gate stays closed until it fires twice. The same holds where it fires one of the eight `positive` rows of `again` 0 once over the counts 0, 1 and 2, where it fires `quorum-unreachable`, `replacement-held`, `replacement-exhausted`, `standby-silent` or `no-standby-past-target` twice over 1, 0 and 1 with the store flag false on the 0, or where it fires `volume-lost`, `stale-serving` or `moved-unserved` once over that history. It holds too where, with the store flag false on the middle status, it fires one of the five guarded rows twice over 2, 1 and 2, as a reader that drops the guard or holds it for a count of 0 alone does, where it fires `volume-lost`, `stale-serving` or `moved-unserved` once over that history, or where it fires one of the eight anywhere but on the first and the middle status over 1, 2 and 2, as a reader that skips every guarded status does. The retry loop of a fresh acquisition that keeps
  refusing at `E = 0` opens no ticket of `fresh-refused` through the build each owner host runs behind the
  change and that evaluator: the row has no credit there, and the gate stays closed until that loop opens the
  row's ticket there or a named monitor is shown to open the procedure for that loop. A switch of the catalog's
  SHA-256 or of the evaluator's build is proposed, a reload or a rollback among them, and the check of the
  candidate pair fails or its outcome is unknown: make no switch; the deployment keeps the last pair that this
  step verified, and where it verified none, activation stays blocked until a candidate pair passes the check
  or, for the stall row alone, a named monitor reads the state. The build holds no `entries.unanswered`, no row `command-unanswered` or no procedure for it: the gate stays closed. One of the three inputs is a fixture's and not that build's (the report with the known 0, the report with the count accepted behind it, the report of the silent run), or the silent run's report holds no entry of the tenure, an unknown count or a count above zero where it has to hold a known zero, or the evaluator dropped it as a duplicate: the gate stays closed. A report that carries the count reaches the check ahead of the thirtieth second of the check's clock: the gate stays closed. The evaluator the deployment runs does not fire the row on the report that carries the count, for the series of that owner's shard and volume, or fires it on the silent run's report, or the firing opens no procedure: the gate stays closed. A listing of a state directory on a host of a listed disk failed, or a listed disk has no listing of the directory whose `mappings` file holds its volume: the gate stays closed for that host's shards of such a reach. A listing shows a hold and its shard's record names a checkpoint or is not read: the gate stays closed for that shard, and the file stays in place.
  A change that opens `HostGate` for a volume of shared reach carries no road out of a retained refusal of a
  first acquisition, lacks the run of one of the road's two cases, lands ahead of the approved spare or of one of
  the two operator's commands, or shows nothing on a crash or a power cut inside the activation write: the gate
  stays closed. It stays closed as well where that showing finds that one of the two can leave the marker over a
  healthy device. It stays closed where the record of one of the runs for a first acquisition of shared reach is missing,
  or a run ended with two tenures of one generation, with a service behind a refused closing write, or with a shard that
  waits for a person in a state that [RB-blocker](RB-blocker.md#the-state-that-waits-for-a-person) does not name.
  It stays closed where the record of an owner's end at its full table is missing, was made under another
  `table_depth`, `open_writes` or `write_join` than the change leaves, counts a round whose table was not full, ran a
  program that another host built, or holds a round that missed its rule.
  It stays closed for an owner on `ebs` with a standby and both rates stated where neither the record of its sudden end
  beside held journal writes nor the acceptance of the count stands.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the revised runbooks; for a change that opens `HostGate` for a volume of shared reach, the road
  out of a retained refusal of a first acquisition with the runs of its two cases, the commit that carries the
  approved spare and the two operator's commands, and the showing on a crash and on a power cut, with the record of
  each run for a first acquisition of shared reach and the digest of the artifact that it ran; for each state
  named above, the id of its alarm row with the function that
  publishes the entry in the row's state and the one that seals it, in the build each owner host runs behind the
  change, or the name and definition of its monitor;
  for `fresh-refused`, beside the row's id, the ticket that the retry loop of a fresh acquisition kept refusing
  at `E = 0` opened, with the build, the zone's `report_period_us` and the alarm evaluator it opened through, or
  the named monitor with the showing that it opens the procedure for that retry loop: the two functions, one
  sealed refusal and copied fixture entries give no credit for the row;
  the build of the alarm evaluator the deployment runs, with the SHA-256 of the catalog it loaded, its firing of
  `owner-stalled` on the row's control and its silence on the clean twin;
  its firings of `shard-blocked`, of `store-unread` and of `owner-lost-unfenced` over the two histories of each row's `again` check, each
  with the status it fired on; its firings of each row of `again` 0 over the histories of its check, each with the status it fired on;
  for each switch of the catalog's SHA-256 or of the evaluator's build, the candidate pair's two identities
  with its load of the catalog, its firing on the control, its silence on the clean twin and its firings over
  the histories of `surveys-late` and of each row's `again` check, taken before the
  switch, and the pair the deployment kept where the check failed or stayed unknown;
  the publishers read for an entry of `unsupported` in phase `starting`, `standby` or `closing`, with what each
  can publish; the stall row's window with its basis as the Action states it: six reports, an assumed number
  ruled in the owner's place, with no measured span; and for each zone its `silent_periods` and
  `report_period_us` as `{config}` states them, with the operator file's `{stall_window}` beside them. For an unanswered device command: the row's id, `command-unanswered`, with the inputs, the timing and the decision that follow, or the words that the build holds no such row. The inputs: the build that published and sealed the three reports, with each report's host, boot and sequence, which are the report with the known 0 and the report with the count, in the order of their acceptance, and the report of the silent run with its known zero, as the evaluator accepted it. The timing: the time the check's clock held the command from its submit, and the clock's reading at the receipt of the first report that carries the count, with that report's host, boot and sequence. The decision: the evaluator's build with the SHA-256 of the catalog it loaded, its firing on the report with the count, with the firing's shard and volume and the procedure that opened, and its silence on the silent run. Where the row stands and the check fails: the same records, with what failed. For each host of a listed disk: the output of each listing with its line of statuses and the `mappings` line of each listed disk, with the `checkpoint:` line of the shard of each name it printed. For a change that opens a gate of service for a volume of shared reach: the record of an owner's end at its full table. For an owner on `ebs` with a standby and both rates stated: the record of its sudden end beside held journal writes, or the acceptance of the count with the person who gave it.

### Step 6: Registrant room

- **Effect:** READ-ONLY
- **Precondition:** each zone's `{config}`.
- **Target proof:** `owner.registrant_max` and the most registrations that can stand on one volume.
- **Action:** confirm that `owner.registrant_max` leaves room above the most registrations that can stand on a
  volume at once: the owner, its standbys (`MAX_ATTACHED` live attaches, 3, `failover/records.rs`) and the ended
  pairs an owner past its fencing boundary has not yet dropped. The loop checks only that the pair cap
  `min(registrant_max, MAX_REGISTRANTS)` is at least 3 (`ZoneConfig::validate`); no code checks room above that.
  A takeover's Register has no room check (`failover/takeover.rs`); the Report buffer holds one row above the
  bound, so a takeover that registered into a full table and stopped before its preempt completes on its own
  restart, and a fresh host designated over that table, or the predecessor designated over it while its own pair
  still holds the reservation, holds with no flip until a registration leaves it
  ([RB-hold-device](RB-hold-device.md#step-f0-tell-a-table-at-the-bound-from-one-above-it)).
- **Expected invariant:** a full registrant table cannot arise from registrations the fleet makes in normal
  operation.
- **Timeout:** none.
- **Deviation:** the bound leaves no room: the gate stays closed. A table that counts above the bound all the
  same has no exit in the code. The one removal of a registration under an ended key refuses a Report above the
  bound under every tenure, so the hosts that the Action names as holding on such a table keep holding
  ([RB-hold-device step F2](RB-hold-device.md#step-f2-remove-the-registration-and-let-the-restart-run-again)),
  and a retirement request that a serving owner raised on it (`entries.registrants` `excess`) stands at its
  escalation ([RB-retirement step 2](RB-retirement.md#step-2-read-the-cause)). Three questions about such a
  table are open for `{escalation_owner}`, and no code or owner ruling answers one of them:
  1. whether the code removes a registration from a table above the bound before activation, for example a
     serving owner that preempts an ended key above the bound before it withdraws;
  2. whether a retirement request raised on such a table may take exit B as a declared loss;
  3. whether a raise of `owner.registrant_max` is an exit.

  Record the answer to each, or that it stands open, with this step's evidence: step 13 decides with them in
  the record.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the bound and the count; the answer to each question of the Deviation, or that it stands open.

### Step 7: A planned request in transit has a bound

- **Effect:** READ-ONLY
- **Precondition:** the deployment the change leaves can actuate the deploy gate: a production caller of
  `ZoneLoop::open_deploy` and a request transport stand under an open gate, whichever change shipped each.
- **Target proof:** the request transport the change installs, or the one an earlier change shipped, and the
  request layout of `failover/planned/request.rs`.
- **Action:** confirm one of two things: the production request transport states how long a copy of a planned
  request can stay in transit before its owner takes it or the transport drops it, or a planned request carries an
  absolute expiry that the owner's machine checks at receipt. On this tree neither holds:
  `TBD - BLOCKS EXECUTION`. A request's deadline counts from its receipt on the owner's clock
  (`failover/planned/request.rs`), `RequestSink::deliver` answers only `Delivered` or `Unknown`
  (`failover/zone_loop/sources.rs`), and no production sink exists. The bound ends one wait of the emergency
  stop procedure `RB-emergency-stop`, step 4: the wait for a copy of an abandoned action's request that reached
  no owner. That end is read from the owner's entry for the action's shard and volume at the action's tenure,
  built from a status the owner published after the bound has passed, where the entry shows no mark of the
  operation. A held restart's diagnostic entries fit those words and are no such entry (`VolumeEntry::held_shape` in `failover/report.rs`, a held load apart). `held_status` in `host/recover.rs` builds each with role owner and the tenure of the shard record its refusal names (`Refused::recovery` in `failover/restart.rs`): ahead of a bump the restart saw commit, the record it read, whose tenure names no session of the held incarnation and can equal the earlier session's, and behind one, the record that bump wrote, whose tenure the held incarnation never served under. Neither shows a turn of the owner, and the loop's own join leaves out those of the two bump holds alone (`shard_records` in `failover/zone_loop/observe.rs`). A report sealed after the bound does not give that reading by itself: the host agent seals a
  status for `STALE_US` after its arrival (`Received::fresh_at` of the host agent), so such a report can carry a status the owner
  published ahead of the bound and ahead of its taking of the copy. A report with no entry for the shard at
  that tenure, and an entry whose exit names another operation, show nothing of this one. The read that shows
  the entry's status published after the bound is `TBD - BLOCKS EXECUTION`; until it exists, and wherever the entry's session is unread, that step's three
  proofs alone end the wait. The bound counts from the last copy of the operation that a loop can still send:
  the deploy phase whose decision of the `Abandon` reads `Accepted` and each later phase of that gate send
  none, a `Refused` decision starts no bound, and a rebuild from the log alone makes it unreleased
  again, so the bound starts at the `Accepted` decision on the last gate that held the action unreleased, once
  the controller's log holds it no longer (`ZoneLoop::deploy`, `Gate::rebuild`; that step's
  Timeout). A restored action returns to that procedure's step 2 for a new `Abandon`, which on a new gate with no authorization goes out only on the proof that procedure's step 4 states. The send's tick is read on the loop's clock and the status's publication on the owner's, so the
  read that applies the bound orders the two, by a stated bound on their offset that is added to the transit
  bound or by readings of one clock; an absolute expiry names the clock it is minted on and the clock its
  owner checks it against. The read of that send is `TBD - BLOCKS EXECUTION` as well. A take of this step owes both reads
  with the bound: the step passes only where the deployment the change leaves gives the bound, the read of the
  send it counts from and the read of an entry's status published after it. With the bound and without either
  read, that step's wait still ends by its three proofs alone, and its stop holds the zone's dispatch as it
  does with no bound. It ends no hold for an action whose owner's report shows the
  request taken (`received`, `draining`, `withdrawn`, `waiting`, `exited`, `overtaken` or `restarting-*`), and it shows
  nothing of a transfer write an owner already submitted: there that step's three proofs, and for a transfer
  its read of the write, stand past the bound. An `Abandon`
  cancels no request, so without the bound that step keeps a zone's deploy dispatch stopped, a rollback included,
  until an escalation decides.
- **Expected invariant:** a stated time after which no copy of an abandoned action's request that has reached
  no owner can start its owner's exit, with the read of the send that time counts from and the read of an
  owner's entry built from a status published after it.
- **Timeout:** none.
- **Deviation:** neither holds, or one holds and a read this step owes with it, of the send the bound counts
  from or of an entry's status published after it, does not exist: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the transport's stated bound, or the request's expiry field and the check that reads it; and
  the read that gives the send the bound counts from and the read that shows an entry's status published after
  the bound, each with one reading, or the words that it reads blocked.

### Step 8: A retirement proves that its volume is its shard's

- **Effect:** READ-ONLY
- **Precondition:** the change gives `Reconciler::provision_first`, `Reconciler::provision`, `Reconciler::record_attach_bound`, `Reconciler::retire`, `Reconciler::retire_spare`, `Reconciler::add_spare` or
  `Reconciler::create_shard` a production caller. None of the seven takes a gate (`failover/reconcile.rs`), and
  each takes its volume and its shard from its caller as separate inputs, so three changes do: the one that opens
  the standby gate, under which the zone loop's actuation calls `retire` and `add_spare` and makes the spare
  retirement through `judge_spare` and `retire_judged`, the one that wires or enables
  the service's actuation under a standby gate an earlier change opened, and one that gives any of the seven a
  caller outside that actuation, whether or not it opens a gate. An operator's retire command is such a caller,
  and so is a path of the service or a command that creates a shard. On this tree, outside the tests, the
  actuation is the one caller of `add_spare`, `judge_spare` and `retire_judged`, and `retire_spare`
  has none. `retire` has a second caller, `failover/acts.rs`, which compiles in every build and whose two functions the words `retire` and `abandon` of a lab build of `kestrike-owner` alone call: a default build of that program refuses both words. `provision` has one caller, the replacement's create, which the actuation reaches under the standby gate; `record_attach_bound` has one as well, the single-reach step of that actuation (`ZoneLoop::cross`). `provision_first` and `create_shard` have one caller, `Reconciler::create_first`, the act that creates a shard's first records, which takes no gate and has no caller outside the tests. A caller of `create_first` is a caller of `provision_first` and of `create_shard` for this step. A caller of `judge_spare` or `retire_judged` outside that actuation is a caller
  of `retire_spare` for this step. The change that opens the
  operator's release takes this step as well, for the flip's refusal alone: `Reconciler::flip_for` runs under an
  `OperatorRelease`.
- **Target proof:** `retire` and `retire_spare` and the tests of their refusals in the change's tree, with
  `Reconciler::add_spare` and the flip (`Reconciler::flip`, `flip_to` and `flip_for`), and each caller of
  `create_shard` that the change adds.
- **Action:** confirm that the proof of the pairing of volume and shard holds for each of the four steps
  the Target proof names: each refuses, before its first write, a volume that the store's records do not show to
  be the given shard's. On this tree `retire`, `retire_spare` and `add_spare` each do, and the flip refuses a
  spare whose record names another shard or none and a displaced volume whose record names another shard. Each step of
  `Reconciler` takes the shard and the volume it
  acts on as separate inputs and judges the volume against that shard's record, so the caller supplies a volume
  the shard owns (the doc of `Reconciler`). A volume record names its shard where the create that stored it or a
  flip wrote it (SHARD-FROM-RECORDS), and the retirement steps read that name (RETIRE-UNDER-NAMED-SHARD in
  `failover/reconcile.rs`), as the spare naming and the flip do (NAME-UNDER-NAMED-SHARD there). `retire` reads
  the volume record and the record of the shard it is given, and no
  other shard's. It refuses `Named` where that shard record names the volume active, or spare before the volume
  reads retired, and then refuses `ForeignVolume`, before any write, unless the volume record names that shard,
  for a volume already retired too. A record that names no shard is refused as one that names another shard is.
  `retire_spare` makes the same check for a volume that its shard record names in no role (its third case, and
  its first case for such a volume). It removes a spare that its shard record names only where the volume
  record names that shard too, and refuses `ForeignVolume`, before any write, where the volume record names
  another shard or none. A first volume that a build ahead of the create's rule below provisioned names no shard while its shard names it active, so a spare slot
  that another shard's record holds over it is no proof of the pairing (ACTIVE-NOT-RETIRED in
  `failover/reconcile.rs`). For a named spare whose record reads provisioning it refuses `Conflict`, before any
  write, while the shard's receipt reads issued. A named spare that already reads retired it clears from the
  slot whatever the volume record names, by the settling shard write alone. The flip gives no spare its name.
  It activates a spare only where the spare's record names its shard, and its write of that record stores the
  record as it read it, so a flip that fails leaves no name on a record that held none. So where a spare slot
  that a writer other than `add_spare` wrote names another shard's first volume, under the host of that
  volume's one attach event, a flip of the slot's shard refuses `ForeignVolume` before any write, and
  `retire_spare` under the slot's shard refuses the volume as well, whose record names the other shard or, for a first volume of such an earlier build, none. The test
  `a_flip_leaves_no_name_on_another_shard_s_first_volume_and_the_removal_refuses_it` holds that on this tree.
  Such a slot stands until an operator repairs it: the loop neither flips to that spare nor retires it.
  Confirm that `add_spare` is the one writer of a spare slot in the change's tree, or name the other
  writer and the check that holds its slot to the volume record's name. `retire_spare` makes its reads and
  every pairing refusal in `judge_spare`, before any write, and its writes in
  `retire_judged`, which takes only the reads `judge_spare` returned; a write of `retire_judged` can still fail
  behind an earlier one that committed; the zone loop's rejection and its abandon
  each call the two in turn and spend the write between them. So a
  retirement writes a volume's retired state only where the volume's own record names the shard it is given,
  and a call that carries a shard whose record does not name the volume writes nothing unless the volume's own
  record names that shard: the tests
  `retire_refuses_a_volume_whose_record_names_another_shard` and
  `retire_refuses_a_volume_whose_record_names_no_shard`, and their `retire_spare` siblings, hold the refusals,
  and `retire_spare_refuses_a_first_volume_that_another_shard_names_spare` and
  `retire_spare_refuses_a_spare_whose_record_names_no_shard` hold the refusal of a named spare. A
  retired record stays retired (RETIRED-IS-FINAL). `Reconciler::add_spare` writes the spare slot only for a
  volume whose record names the shard it is given: after its `Stale` and `Conflict` refusals it refuses
  `ForeignVolume`, before its receipt read and any write, for a record that names another shard or none, and it
  returns a shard record that already names the spare as it is, with no write. The flip reads the record of the
  spare it activates and the record of the active volume it displaces before its first write, and refuses
  `ForeignVolume` where the spare's record names another shard than the shard record it read, or none, and where
  the displaced volume's record names another shard; it names its shard on the displaced volume's record where
  that record names none, and on no spare. Where two shard records name one spare, the flip of the shard that the spare's record names goes on, and the other shard's flip refuses at its read of that record. The tests
  `add_spare_refuses_a_volume_whose_record_names_another_shard`,
  `add_spare_refuses_a_volume_whose_record_names_no_shard`,
  `a_flip_refuses_a_spare_whose_record_names_another_shard_before_any_write`,
  `a_flip_refuses_a_spare_whose_record_names_no_shard_before_any_write` and
  `a_flip_refuses_a_displaced_volume_whose_record_names_another_shard_before_any_write` hold these refusals, and
  `two_shards_cannot_both_name_and_activate_one_volume` holds the two steps together. So those two name and
  activate no volume that the records show under another shard, and the removal of a spare that `add_spare`
  named rests on a naming that the records bear out.
  `Reconciler::create_shard` creates a shard record only under the witness of `Reconciler::provision_first`, the conditional create that stored the record of the shard's first volume, naming the shard, in the same flow (NAMED-AT-CREATE in `failover/reconcile.rs`). The witness holds the shard and the volume, and `create_shard` refuses `Conflict`, before any request, a shard record that names another of either. It creates the shard's `B` empty coverage pages and then its shard record, each by conditional create, and returns a stored shard record of the same creation with no page write, so a repeat behind an unknown outcome makes what the first call left absent.
  Its caller runs both under the shard-provisioning principal, which cannot read a volume record: the create is conditional on an absent record, so the deployment grants that principal the conditional create of a volume record and no read or other write of one. The long-running reconciler principal is denied the first page create. Where `provision_first` meets an existing record it returns `Conflict` and no witness, for the shard that the record names as for any other, since the principal cannot read which shard the record names. A create whose reply is lost returns no witness either, and its repeat meets the record. `Reconciler::create_first` is that flow on this tree: one act creates a shard's first records, for a shared volume and for a device that one host reaches. Before any request it refuses what the store would refuse behind a write: an unclean record, a layout that `Layout::check_created` refuses, an era below `MIN_ERA`, a record of reach `Instance` or `Attached` with no instance of its owner's host, and the store client's own refusals of the shard record (`Client::check_shard`), since a refusal behind the volume's create would leave the volume closed. Among the client's refusals stands the coverage ceiling: a record whose `pages` times the entries that a page of `page_cap` bytes holds, `(page_cap - 19) / 48`, pass 3,670,015 is refused `CodecError::Coverage` with both numbers, and that ceiling is `coverage_ceiling` of `host/plan.rs`, the most entries for which one reservation builds a table inside a fifth of a start's budget of 2^30 bytes: `7 * 2^19 - 1`, for a table of 2^22 slots at 49 bytes a slot. It then reads the shard record, creates the volume's record, which holds the owner's attach event from that create, bound to the instance that the caller gives, then the coverage pages and the shard record last (SHARD-RECORD-LAST, the entry of 2026-12-26 on the act in `docs/DECISIONS.md`). A start finds its shard by the shard record, so no start opens ahead of the last write. A call that finds the shard record returns a stored record of the same creation and refuses another creation `Conflict`. A call whose volume create meets a record returns `VolumeRecorded` with the volume's name. Neither writes. A write whose reply is lost returns `Unknown`, and the next call meets one of these states.
  The record of a flow that stopped ahead of its shard record names a shard whose record never followed. No host serves a volume under it, `provision_first` refuses it for every shard, and no step takes it up as a first volume: `create_first` returns `VolumeRecorded` for it on every rerun, for the shard that the record names as for any other, and adopts, completes or overwrites nothing. The act reads no volume record, so its error names the volume and not the shard that the record names: read the record of the named volume. Where it names this shard and no record of that shard stands, the creation was cut: an instance's disk is bound again under a new volume name, a shard of an `st1` or `ebs` volume takes another volume, and the act then runs whole under that name. The record left behind gives no authority. It reads fresh with the owner's attach event, and `Reconciler::retire` then retires it under the shard it names and under no other, by an act that no production command reaches, as the act of [RB-orphan-cleanup step 4](RB-orphan-cleanup.md#step-4-retire-a-volume-left-provisioning) is. Where the record names another shard or none, the volume is not this creation's, and this shard is created on another volume.
  `provision`, which takes no gate, creates a volume's own record and names the shard it is given, the shard of the replacement receipt whose create returned the volume; `record_attach`, which takes none either, writes a volume's own record and names no shard, and `record_attach_bound`, the third without one, writes the first attach event with its instance only where the shard's receipt records the volume as created and the volume's record names that shard and holds the receipt's layout. `provision` names the shard it is given also, where its caller passes shared reach, on a stored record that names no shard and equals the record it creates in every other field, as a build ahead of the create's rule left an unattached volume it provisioned, and `provision_first` names the shard it is given on the record it creates. Neither reads a record that shows the volume to be that shard's, so confirm for each caller of either that the change adds that it passes the shard a record names for the volume: the shard of the replacement receipt whose create returned the volume, or for `provision_first` the shard whose record the same flow then creates under the witness.
  The fresh acquisition, the owner's poll, the restart and the takeover refuse a volume whose record names no shard (`judged_volume`, the judgment the four share): the fresh acquisition and the restart refuse `Deposed`, the poll returns `Deposed`, the takeover refuses at its step 1, and none of them sends a device command, writes a local record or requests a flip for it. So the rule rolls out in this order. First, show that the deployment holds no active volume whose record names no shard, by a read of every shard record of the store table and of the record of the volume it names active, as [RB-volume-unnamed step 1](RB-volume-unnamed.md#step-1-find-the-stranded-volume) lists the keys; or name each such volume under its shard with `Reconciler::name_active`, which runs under an `OperatorRelease`, a gate with no production constructor on this tree.
  That act names a volume only where the given shard's record names it active and its own record names no shard, and it reads no other shard's record: where the read of every shard record shows two that name one volume active, name it under neither, hold both shards and escalate to `{escalation_owner}`. Second, install the build that holds the refusal on every host that can activate a volume. Third, enable a caller of `create_shard`. No shipped binary, which is a default build, calls `create_first`, `create_shard` or `provision_first` on this tree, so no deployment that a shipped binary made holds a first volume.
  No runbook act drives `add_spare` or `create_shard`. Three runbook acts drive `retire` for an
  operator, and each reads `TBD - BLOCKS EXECUTION`:
  [RB-volume-unnamed step 3](RB-volume-unnamed.md#step-3-retire-the-stranded-volume), which names the same
  issue, [RB-retirement step 6](RB-retirement.md#step-6-exit-b-declare-the-loss) and
  [RB-orphan-cleanup step 4](RB-orphan-cleanup.md#step-4-retire-a-volume-left-provisioning). The lab word `kestrike-owner retire` runs the act of the first and the third on a lab host's file store. It is no production command, so the three keep their marks.
  Size each shard that a new caller of `create_shard` creates, and size again where a recorded input of the sizing changes; record the result:
  a shard record keeps its page count `B` and its page cap `C_page` through every successor (SUCCESSOR-RULES in
  `failover/records.rs`), and the room they give is spent once for the shard's life
  ([a shard's coverage room](RB-route-store.md#a-shards-coverage-room)). Ask the service's owner for one figure:
  the count of distinct keys that the service invalidates over the shard's planned life, with that life. A
  coverage page encodes a header of 19 bytes and 48 bytes for each entry (`ENTRY_LEN` and `page_len` in
  `storage/cache/coverage.rs`), and a merge whose page would pass `C_page` is written saturated, so a shard takes
  `B x floor((C_page - 19) / 48)` entries in its whole life. That is about `B x C_page / 48`: at a `C_page` of
  64 KiB a page takes 1,364 entries, one fewer than `C_page / 48` gives. An invalidated key is one entry where
  each INVALIDATE of it names an interval of versions that contains the key's earlier ones, and up to four
  entries (`INTERVALS` in `host/plan.rs`) where its intervals lie apart. Hold the figure, counted in entries, at
  or under three quarters of that allowance, and give each page 426 entries or more for each entry that a key takes: a `C_page` of 20,467 bytes or more at one entry a key, 852 entries (40,915 bytes) at two, 1,278 (61,363) at three and 1,704 (81,811) at four, where the ceiling below admits at most 2,153 pages. A key's entries stand on one page, so pages of `k` times 426 entries spread keys of `k` entries as pages of 426 spread keys of one. The margin of one quarter is assumed: no service's rate or spread
  of invalidated keys is measured. It leaves the tenth at which the row `coverage-page-near-cap` warns, nine
  tenths of the largest page, and room for the lead of the fullest page over the mean, which grows as a page
  takes fewer entries. Three quarters held that lead from 426 entries a page: in 1,000 counts of evenly spread keys of one entry each by `page_of` at each of 16, 64, 256, 1,024 and 2,400 pages, no page was past its entries at three quarters of the allowance. A page of fewer entries saturates under it, in one count of 1,000 at 341 entries and 2,400 pages and in every count at 85 entries and 2,400 pages, and each key of a saturated page is refused every later fill. A key's page is a fixed hash of the whole key, modulo `B`
  (`page_of`), and the fullest page decides: keys that share their first bytes spread over the pages as any
  others do, so the figure holds for a shard's keys together, whatever form the service gives them.
  The allowance has a ceiling as well. A tenure holds its shard's coverage in memory that no budget is charged
  for: each entry of its pages in the page's value, as a mark, and in a table whose slots double where its
  entries pass seven eighths of them (`groups_for` in `storage/cache/coverage.rs`). The create of a shard record
  bounds that memory: it refuses pages that take more than 3,670,015 entries (`coverage_ceiling` in
  `host/plan.rs`), the most whose table one reservation builds inside a fifth of a start's budget (`BUDGET` in
  `host/plan.rs`, 1 GiB). Hold `B x floor((C_page - 19) / 48)` at or under 3,670,015. A warm start reads that
  table through the fencing's own pointer and charges its budget nothing for it, so its load fits whatever keys
  the shard's pages hold. A table of the ceiling's entries also fits the room that a start's budget leaves
  beside the terms of an owner planned at the engine budget, with its checkpoint slot and its journal full, and
  a table of one entry more does not; a start charges neither. A page has a limit of its own, the largest value that the shard's store class commits under a page's key (`Store::limit` in `storage/store/contract.rs`): the create of a shard record refuses a `C_page` above it, `CodecError::PageCap` with both sizes, since a write that the store rejects for its size saturates the page below the count its `C_page` gives. The production class commits a page of at most 409,600 bytes less 38 and the length of its key `page#<shard>#<page>`, 409,554 bytes at the most, which is 8,531 entries. Hold `C_page` at or under that limit. Where the figure does not fit, record one of
  three ways. More pages: a
  larger `B`, or a larger `C_page` up to the store's limit on a page,
  inside the ceiling; every tenure fences each page before it serves. More shards:
  the service's keys are split over shards, each with its own pages. A planned end of the shard ahead of its
  first saturation, with a successor shard: the store guide's section on a shard's coverage room names what this
  tree holds for it and what it lacks.
  One owner's plan bounds the keys that a shard's volume takes (`Plan::of` in `host/plan.rs`), by a ceiling
  that a key of the configuration sets. The engine budget (`engine_bytes`, 256 MiB where the configuration omits the key) bounds the plan's entries
  with the volume's units: under 256 MiB, over a volume of 1 TiB the plan admits at most 1,533,878 keys where the largest object
  holds 4 KiB, 64 KiB or 253,888 bytes, the most the plan admits. The warm load's guard holds a
  bit for each object slot and each payload unit of 4 KiB, and the start's allowance holds it, so the plan admits a
  volume as large as a drive: a guard of 64 MiB holds the object slots and the payload units of a volume of 2 TiB at 17,043 keys.
  So under 256 MiB a service of 10 million keys takes 7 owners, each over a volume of 1 TiB, at each of these sizes. A higher `engine_bytes` admits more keys to one owner, whose host then holds the larger budgets that [step 9](#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake) sums. Above 3,358,679 entries on an EBS volume and a rotating disk (`ROLL_PASS_ENTRIES` in `host/plan.rs`), and above 10,009,740 on an NVMe device, a capture pass's paced writes alone pass the roll cap of 10 seconds: above this a restart request that meets a pass with more than the cap left, or that owes a pass of its own behind the one under way, ends `resumed-deadline` in the owner's report while the shard goes on, and the operator sends it again ([the sizing guide](../../sizing.md#a-larger-owner) gives the runs). Above 20,152,197 entries on an EBS volume and a rotating disk, and above 60,058,563 on an NVMe device, the paced writes alone pass the capture ceiling of 60 seconds.
  The plan refuses a larger object, and
  [step 3](#step-3-every-host-runs-on-storage-with-no-sequence-arena) holds a deployed host to objects of one
  extent. Two cases of `host/plan_tests.rs` compute these counts by `Plan::of` and the storage's own estimates:
  `one_owner_s_plan_admits_the_table_s_keys_at_one_tib_and_a_payload_past_two_tib` and
  `the_start_s_budget_holds_a_coverage_of_the_stated_entries_beside_a_plan_at_the_engine_budget_and_none_of_one_more`.
- **Expected invariant:** in the change's tree `retire` and `retire_spare` each refuse to write the retired
  state of a volume under a shard that the volume's record does not name, and write nothing for it; the one
  write `retire_spare` makes under any name is the settling shard write that clears a named spare already
  retired or deleted from the given shard's slot; `add_spare` and the flip refuse a volume that the
  records show under another shard, and the flip a spare whose record names no shard; a test that fails without
  its refusal holds each of those four refusals; no test holds a retirement under another shard as its expected
  outcome; a caller of `create_shard` that the change adds passes it the witness of its own flow's `provision_first`; a caller of `provision` or `provision_first` that the change adds passes the shard that a record or its own flow names for the volume; and no host of the deployment that can activate a volume runs a build ahead of the
  refusal of a record that names no shard. Each shard that a caller of
  `create_shard` creates holds pages of 426 entries or more for each entry that a key takes, a `C_page` at or under its store class's limit on a page, pages that take 3,670,015 entries or fewer and a recorded figure of invalidated
  keys that fits three quarters of the shard's allowance or one of the three recorded ways.
- **Timeout:** none.
- **Deviation:** `retire`, `retire_spare`, `add_spare` or the flip still takes its caller's word for the shard,
  a caller of `create_shard` builds its witness by another road than its own flow's `provision_first`, a caller of `provision` or `provision_first` takes its shard on its caller's word, or an active volume's record names no shard: the gate stays closed, and no
  caller of an ungated pairing write outside the zone loop's actuation ships. A shard that a caller of
  `create_shard` creates holds pages of fewer than 426 entries for each entry that a key takes, a `C_page` above its store class's limit on a page, pages that take more than 3,670,015 entries, no recorded figure, or a figure
  above three quarters of its allowance with none of the three ways recorded: that caller does not ship.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the commits of the proof, the names of the tests that hold the four refusals, for a caller
  of `create_shard` the lines that make its witness, and the read that shows every active volume's record named. For each
  shard that a new caller of `create_shard` creates, and for each shard sized again: its `B`, `C_page`, planned life, figure of invalidated keys,
  intervals a key and, where the figure does not fit, the way recorded.

### Step 9: Serving duties hold a capture policy, a roll cap and the request intake

- **Effect:** READ-ONLY
- **Precondition:** the deployment the change leaves can run an owner process: the change ships one or its
  supervisor under an open gate or with the gate it opens, enables one or its supervisor under a gate an earlier change opened, or opens a gate for an owner
  process or a supervisor that an earlier change shipped; or the change opens a production gate of a sealed kind.
- **Target proof:** each place that builds an owner process's serving duties in the code the deployment the
  change leaves runs, in this change or in the earlier change that shipped it (`Duties::new`,
  `host/duties.rs`), with the builder calls behind it, each place of that code that calls `bring_up` or the cold
  fallback, and each sealed kind whose production gate the change opens, with the measured figure of the bootstrap deadline for each device type of that
  kind that the gate admits and, for a kind served over the SPDK driver, the case of a sealed warm open over the native
  fake through the real tick. Each host on which the deployment places an owner process, with the count of owner processes planned for it, its memory and the hugepages their arenas map.
- **Action:** confirm that every such place builds the duties through `Duties::capturing`, `Duties::rolling`,
  `Duties::requesting` and `Duties::linked` (`host/duties_status.rs`), and ends the tenure before it serves when
  `Duties::capturing` refuses the policy (`Uncaptured`, `host/duties_capture.rs`). Confirm the capture configuration each such place passes: `Duties::capturing` refuses a policy whose side list holds fewer than `min(n_max, slot_bound)` entries (`CaptureRefusal::SideList`), which `CapturePolicy::new` does not check, since its own floor is `min(2 * reserve, n_max)`; so read the `q_cap`, `n_max` and `slot_bound` of the `CaptureConfig` the place passes (`storage/recovery/capture_policy.rs`) and hold `q_cap` at or above the lower of the two bounds. That floor is one condition of an admitted policy: `CapturePolicy::new`, the sequence-arena check and the capture budget each still refuse on their own. Hold the two bounds to the pool the place serves as well. `Storage::try_start_capture` refuses each due start `SlotBoundExceeded` where the pool holds more record slots than `slot_bound`, its empty slots counted, and `Capture::start` refuses it `TooManyEntries` where more members than `n_max` are eligible at the start; a policy under either bound is admitted and serves. Under a `slot_bound` below the slot count its owner publishes no checkpoint; under an `n_max` below the most members the pool can hold, a start at which more members than `n_max` are eligible publishes none. So read the slot count of the pool from the storage configuration the place passes, hold `slot_bound` at or above it, and hold `n_max` at or above the most members that pool can hold, for which the slot count suffices. Confirm as well that each such place hands the request intake the composition of its host's next start: an incarnation whose serving inputs hold a request key and no composition ends ahead of its `Starting` status and its first store request with the fault `next start: a request intake with no composition` (`unserved` and `Serving::next_start`, module `host::incarnation`), and the serving values that the start plan gives hold a roll cap and neither of the two (`Plan::serving`, module `host::plan`), so a place that sets the request key there sets the composition with it (`Composes`, module `host::duties`; [RB-blocker](RB-blocker.md#a-planned-restart-held-on-the-next-starts-composition) states what its author owes). Confirm as well, and record with the step's evidence, where each value of that composition comes from: the check judges the values it is handed, so the composer returns at each call the storage, index, buffer and placement configuration, the driver's answers, the bounds, the fencer's limits and the clock reader's settings that the host's next start runs under, and a composition that states other values passes a restart that this start refuses. Confirm the same composition wherever a roll cap stands over a record that names no standby, as every record of `Instance` or `Attached` reach does and a record of shared reach behind a takeover: duties that hold a roll cap and no composition start no roll over such a record (`roll_starts`, `host/duties_roll.rs`), so the tenure serves hits on to its journal's bound with `entries.roll_due` true, as an owner from the start plan's serving values does. Where the change lets an incarnation start over such a record, confirm as well who ends a start that parks, since its supervisor does not and a passed start admission does not rule the park out: `single_exit` (`host/recover.rs`) parks, among others, a host-local record that is absent, altered or of another binding, a volume record that contradicts the holder, a driver configuration that the attach refuses, and a damaged or missing coverage page. `Duties::begin` stops the open of a tenure whose suffix bounds `SuffixBounds::admitted_over` refuses over the delta region of its volume's layout, ahead of any shard-record write and with no fault (`host/duties.rs`): a stored volume whose delta region holds fewer than six blocks, which no admitted step fits, and bounds whose step passes the region or whose margin reaches it. That tenure runs no suffix step, records no suffix and publishes no checkpoint, and its entry reads `entries.suffix.blocks`, `entries.publication_due` and `entries.roll_due` unavailable on every report. One that loaded warm serves hits and refuses each membership change that needs a suffix record. `publication-stuck` stays silent for it while `entries.publication_due` reads unavailable. The zone configuration, the replacement step and the EC2 adapter create no volume with fewer than six delta blocks (`Layout::check_created`, `failover/records.rs`), so such an entry names a volume created before that rule or bounds wider than the region. Every deployed owner publishes
  checkpoints, and a tenure bound starts one cooperative same-host restart where the record names a standby, or, where it names none, 50 s or more behind the tenure's open, or sooner behind a failed write of the tenure's metadata area, under duties that hold the composition of the next start (R1
  and D22 of failover-completion). No code enforces the builders that make this hold: `Duties::new` builds serving duties with
  none of the four, each builder is optional, and duties without one serve. What duties built without one of them
  do (`host/duties_roll.rs`):
  - No capture policy: the tenure publishes no checkpoint and completes no planned exit. It starts no bound roll
    (ROLL-START), and a requested restart or transfer resumes `cut` before any drain stage (REQUEST-START). At a
    suffix bound it sets `entries.roll_due` (`stepped` in `host/duties.rs`), refuses mutations before their
    acknowledgment and serves hits. No turn of the tenure lowers the flag. A restart of the owner lowers the flag
    and leaves the bound, since only a Publish raises the floor its capacity counts from. Where the next tenure's
    suffix reservation is refused, as it is after every due publication (`reserve_suffix` in
    `storage/checkpoint.rs`), that tenure's open stops (`settle` in `host/duties.rs`): it runs no suffix step,
    reports the flag unavailable on every report, and its log stays closed and refuses each mutation. Where the
    reservation is admitted, the next tenure reports the flag unavailable until a suffix step samples its log, and
    it records no mutation past the bound. A Publish by a tenure with a capture policy moves the bound. While the
    flag reads true the deploy gate refuses the restart of the standby's host with `roll` (`Reason::Roll`,
    `failover/rollout/gate.rs`); it refuses nothing for a flag that reads unavailable (`owner_ready`).
    The `start` and `end` of a tenure's `suffix:` line show a reserved range. They do not show that the log is
    open. If you hold the result of the call that opens the log, `true` means that this call opened it. `false`
    does not mean that the log is closed, since it can have been open already. To see whether the log was open,
    read `entries.suffix.blocks` in a report of the same writer, shard, volume and tenure. A number there, also
    0, shows that the log was open when the field was read. It does not show that the log took a record. Where
    the field reads unavailable, the report does not tell whether the log was open.
    For a record of shared reach, read the standby from the shard record: the `standby:` line, with the `ver:`
    line of the same read. If you hold only the result of a successful call that opens the log, its standby
    belongs to an earlier moment. It is the standby of the record that the call was given or, where the call
    wrote, of its last write that the store acknowledged. It does not show the standby at the time the call
    ended. If nobody read the record at that time, write that the standby at that time is unknown.
    A call that opens the log can succeed and still report that it did not open it. While the tenure is still
    opening its log over a record that names a checkpoint, the owner schedules another try. Its earliest time is
    the starting sample of the turn that took the result, plus one view period, or plus 1 microsecond if
    placement or opening found the lock busy. A due try still needs a free lane and an owner able to submit it.
    If you know only when the call was sent, write that the time of the next try is unknown, and read the next
    report.
  - No roll cap: the tenure starts no bound roll, whatever its capture policy (`roll_starts`). At a due handoff,
    a capture start with no free checkpoint slot or a stage refused for placement it sets `entries.roll_due` and
    serves hits, its log refuses a mutation only at its own bound (`record` in `storage/recovery/suffix.rs`), and
    the gate refuses the restart of its standby's host with `roll` for as long as the flag reads true.
  - No request intake: a planned request changes nothing on the tenure (`admit_request`), so it starts neither
    the deploy gate's restart nor a transfer.
  - No link: the turn drains no inbox and publishes no status (`inbound` and `publish` in
    `host/duties_status.rs`). No planned request reaches the intake that `Duties::requesting` sets, so the deploy
    gate's restart and a transfer start nothing, and no peer read time reaches the owner's authority. The host's
    agent receives no status of the serving tenure, and reads the process silent once the role's silence clock is older
    than `RESTART_GRACE_US` (HOST-HEALTH, step 1).

  `entries.publication_due` does not show whether the owner's log has taken up a longer reservation. The step
  that extends the reservation samples the log before it writes to the store, so that sample describes the log
  ahead of the write, and the field can also read true for another owed publication. To see which range the store
  holds, read `start` and `end` on the matching `suffix:` line of the shard record. If the record has no such
  line, it names no range for this tenure.

  Where a place of the change calls the cold fallback behind a held bring-up (`fall_back`, `host/fallback.rs`;
  [RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)), the owner's composition drops a
  named checkpoint. Confirm five conditions that no code enforces. The first four are of such a composition. The
  fifth is of each place that calls `bring_up`, in a composition that drops and in every other:
  - The order of builds: every store client that can hold a checkpoint as adopted (owners, standbys, former
    owners that restart from their logs, the reconciler) and the retained rollback artifact run a build whose
    watermark admits the cleared record before any composition drops ([RB-rollback](RB-rollback.md)).
  - A store client keeps the checkpoint presence it last observed across its own restart. The build that keeps
    it is the writer of the watermark log's format 3 (`FORMAT` in `storage/store/watermark.rs`; `Family::Watermark`
    reads 2 to 3 and writes 3): its log holds that presence in the mark's slot, written with the mark before the
    result returns, and a client that reopens on the log compares it. A build that writes format 2 holds the
    presence in the process alone, and a client that opens on a log with no presence, as the conversion of a
    format 2 log and the open of a build that writes format 2 leave it, takes its first observation of each shard
    record as given. Confirm from the inventory of the processes that open a watermark log (owners, standbys,
    former owners that restart from their logs, the reconciler, the soak's store) and of the retained rollback
    artifact that each runs the writer, in the order of builds that [RB-rollback](RB-rollback.md) states, and that
    no log that holds a known observation is rolled back to a build that writes format 2 while the observation
    must be kept, a rollback the gate admits; where that inventory is incomplete, this condition stops the
    change.
  - A bootstrap metadata command whose completion never arrives ends the open held. On this tree the open ends held
    at a check of the metadata step in a drained tick, a tick whose pick ran with room, returned no completion and
    whose driver stated its queue empty (`Disk::drained`), on a valid sample of the platform's monotonic clock
    strictly more than `BOOTSTRAP_COMMAND_BOUND_US` (30,000,000 microseconds of awake time, so a suspend of the host
    adds nothing; `storage/volume/metadata.rs`) past the stamp of a command still outstanding, and only where one more pick, made behind that sample, also ran with room, returned
    no completion and read the driver's queue empty. An accepted submit leaves its command without a stamp, and the command takes as its stamp, once, the first valid sample at or
    above the highest sample the bootstrap has observed that a check of the metadata step which reads no command overdue takes in a drained tick behind that submit. The count starts at that check, behind the
    driver's poll of that tick, by which on the SPDK driver the command's doorbell has rung, in that poll or an earlier one: it omits the awake time between the acceptance and the stamp, a
    stall of the owner ahead of that poll included, can run short of the command's awake age and never over it, and is no admission age. The cases of a stall ahead of that poll stand over the reserving test double, and none runs the SPDK driver's native poll across a stall. A failed sample, and a sample below that
    highest one, starts no count and shows no expiry, and nothing is rebased; while samples keep failing no count starts, no check reads an expiry and no finite time to a held
    exit holds, while the count of a stamped command is the next valid sample less its stamp, so the time across failed samples counts in full at that check. The bound
    assumes faithful monotonic readings: a single false forward reading raises the highest sample, so every lower
    reading after it starts no count and shows no expiry until the clock reaches that reading, and a check in a
    drained tick that takes that reading compares every older stamp with it, while a check in any other tick
    compares none. A terminal that the tick's own pick delivered, ahead of its sample, is applied ahead of the deadline's check, so the deadline does not act in that tick,
    while a loss the same pick observed still ends the bootstrap lost. A completion that the pick behind an overdue sample returns defers
    the hold, and a terminal that pick took waits for a later tick or terminals call of the owner, which applies it ahead of the next check; a loss that pick observes ends the bootstrap
    lost. No finite time to a held exit holds without drained ticks and progress of
    the clock: not while every tick skips its pick, its pick returns a completion, a stale one among them, or its driver does not state
    the queue empty. A driver that states nothing reads no expiry. The measurement cell's capped driver forwards its inner driver's
    statement, latched loss and loss word, and a run of the measurement cell shows nothing of this check, which reads one fixed clock sample there. With a standing authority, a stamp
    and valid advancing samples, the open ends held at the first drained tick strictly past the bound whose pick behind the sample is
    empty and drained as well and observed no loss, with the command still outstanding. The device command itself stays in the command table's custody. The
    bound of 30,000,000 microseconds is adopted for the two device types that the condition below the list names, against their measured figures, and stays assumed and unmeasured on every other.
  - The caller hands the fallback the checkpoint its load refused as a value of its own. On this tree `fall_back`
    and `settle` take that checkpoint as a parameter and read none from the read the drop conditions on, and
    `incarnate` (module `host::incarnation`) hands `settle` the checkpoint the tenure's warm source names, read
    ahead of the bring-up, which no write of that read reaches. Under a verdict of drop the drop's writer refuses,
    before any store request, a caller's value that differs from the checkpoint the read names, and the fallback
    refuses a caller that hands no value. Confirm for each place that calls `settle` or `fall_back` itself that it
    hands them that reading of its own tenure, and no checkpoint taken from the shard record's read.
  - Each place that calls `bring_up` also calls `fall_back` on each `Unbrought` that the call returns. Under a
    verdict of drop the bring-up keeps the held load's final status for the fallback, and the fallback alone
    settles it. Where the fallback's one attempt establishes that the clear did not commit (the drop writer's
    refusal before any request, a write the store denies, a withdrawn store client, a hold behind the verdict, a
    custody with no owner or a read the custody no longer holds), it moves the status to
    `Unbrought::unpublished` for the supervisor's hand-over. A committed clear, an unanswered write, a log write
    that failed behind the commit and a regression put no held status out. A place that calls
    `bring_up` and not `fall_back` hands over no held final status for a refusal the fallback covers, so no entry
    of that incarnation reads `unloadable`, and the shard record keeps the checkpoint. On an `Unbrought` that
    holds no verdict of drop, `fall_back` issues no store request. On this tree the incarnation function (`incarnate` of the host module) is the one place outside the tests that calls `bring_up`; it calls `fall_back` once on each bring-up that ends short of `Live` (`settle`),
    and a lab build of the owner binary is its one caller outside the test build.

  A composition that drops meets a sixth condition that no code enforces: an incarnation that opens cold behind a
  committed clear is handed the volume's recovery status of the incarnation that cleared the checkpoint. On this
  tree that status holds the drop's record in the clearing process alone (`RecoveryStatus::fell_back`), `incarnate`
  takes the status from its caller (`Composition::recovery`), and a caller whose incarnation is one process gives
  `RecoveryStatus::NO_ATTEMPT`. The cold incarnation's entry then reads no `entries.load_refusal` and no
  `entries.load_cause`, and the row `load-refused` does not fire for the clear. A rollout gate halts that restart
  `load-damage` with no such status where the action's checkpoint reading is set (`Action::saved`; [RB-wave](RB-wave.md) states when it is): it reads the cold open from the entry,
  `entries.metadata` `open` with no `entries.retention` (`unhealthy` in `failover/rollout/grade.rs`; RB-wave step 5). A restart that
  no gate admitted reports the clear in no row, and neither does a clear that committed behind an unanswered write or an unwound attempt, which records no drop in any status.
  The carrier of the status and of such a clear's outcome across a process end and a host reboot:
  `TBD - BLOCKS EXECUTION`.

  Every change that opens a production gate of a sealed kind, whether or not a place of it calls the cold fallback,
  meets one more condition: a measured figure of the bootstrap deadline stands for each device type it gates (a PCI pair, and on `1d0f:8061`
  the volume type as well), on real devices of that type under load and the recovery share's throttle, from just
  ahead of the accepted submit to just behind the driver's pick of its completion, poll delay included, a span that on the platform's monotonic clock is at or above the deadline's count, which starts at the command's stamp: a healthy warm recovery, a refused load's scan with long slots and its
  confirming read, and a cold bootstrap with its RESET writes and retries. The case `storage::device::spdk::hardware_tests::warm_cycle::bootstrap_deadline::the_bootstrap_commands_are_timed` measures it over four opens: a cold one, a warm one, one whose checkpoint load is refused, and the cold fallback behind that. Each runs beside random reads of 4 KiB, one seeded sequence over 1 GiB, whose number the case checks at each accepted bootstrap submit alone. The bound is adopted for two device types, at four times the figure or more. On `1d0f:cd01`, kind `nvme`, one disk of 1,900 GB, the longest wait of twenty runs at commit `ac7f594d80a4` is 0.669 ms, beside 88 reads, the rest of that disk's queue grant of 96. On an `st1` volume, `1d0f:8061`, kind `hdd`, one volume of 2,000 GiB whose burst balance the operator read at 90 percent or more ahead of each run, the longest wait of twenty runs at commit `8cfc47a0b9ab` is 381.024 ms, beside 120 reads, the rest of a queue grant of 128. That volume's root area is atomic: its refused load ran no scan and no confirming read, and a sealed area on `1d0f:8061` has no figure for either. Both commits hold the product's code as `main` held it at `143bc8536b55`. No run of the two series was refused or left out; one run on the NVMe disk ahead of them ended ahead of its first write, on that disk's queue grant. No figure stands for an `sc1` volume, a volume of kind `ebs`, a smaller `st1` volume or an `st1` volume whose burst credit is spent. The case paces its warm load under a share of two owners, and no figure stands for the unpaced load of the plan's one owner.
  On `1d0f:cd02`, which the case refuses ahead of any write, no figure stands, and the bound waits for one with its margin: `TBD - BLOCKS EXECUTION`. A sealed warm attempt over the SPDK driver's native fake through the
  real tick keeps its overdue slot read loading behind a native poll that returns its whole effective budget and
  stages nothing, applies the read at the next pick and opens warm with the root gate's two root reads, writing nothing
  to the medium, and its index finds each checkpoint object but the one the suffix removes; its medium is a tenure's
  checkpoint and suffix block copied into the fake's sector map, its attach carries the sealed verdict of an `nvme`
  record under a committed label that names the format ID of the tenure's roots, and the attach gate opens on the
  driver's single-reach statement
  (`storage::device::spdk::reach_tests::an_overdue_slot_read_behind_a_native_poll_that_spends_its_budget_waits_and_the_sealed_attempt_opens_warm`).
  Three cases stand beside it: over the native fake the SPDK driver
  reads `drained` false behind a poll that returns its whole effective budget and stages nothing, and true behind
  the next poll below that budget
  (`storage::device::spdk::disk_tests::a_poll_that_spends_its_effective_budget_reads_false`); a sealed warm attempt
  over the reserving test double, whose spent pick models the driver's false `drained` and runs no native poll, keeps
  an overdue read loading behind it and opens warm with the root gate's two root reads
  (`storage::volume::bootstrap_deadline_tests::an_overdue_read_whose_success_waits_behind_a_pick_that_proved_nothing_opens_warm`);
  and on a cold bootstrap over the fake the SPDK driver's own report reaches the tick through the command table, and
  the overdue probe read stays outstanding and applies at the next pick
  (`storage::device::spdk::reach_tests::an_overdue_bootstrap_read_behind_a_native_poll_that_spends_its_budget_stays_outstanding_and_applies_next`).
  They compose because the deadline check reads every outstanding bootstrap command alike, warm or cold
  (`Volume::deadline` in `storage/volume/metadata.rs`). The three bootstrap cases read the test platform's scripted
  clock samples, the driver's case reads no clock, and the four show no figure of the bound; the figures are those of the measured case above, and no gate of
  a device type without one rests on the bound over the SPDK driver. Each host with no guest IOMMU on which the deployment places an owner process holds [its two kernel settings](RB-bind-volume.md#a-host-whose-kernel-can-move-its-huge-pages) ahead of that process's first start: a start on such a host without them is refused, and again behind each backoff, while its unit reads active. Every deployment that can run an owner process meets one further condition, which code holds at a start alone and for the plan's budgets alone: the heap budgets of the owner processes planned for a host fit that host's memory. Each owner is a process of its own with a configuration of its own, and no program of this tree reads the owners planned for a host: a start counts the running owners whose entries stand in the directory it reaches. The plan builds the recovery I/O share for a host of one owner, and a warm load reads outside such a share at the device's own pace (`IoShare::charges_load`), so a host with more than one owner process waits for a count of its owners in the plan. The plan gives each owner three budgets (the module `host::plan`): the engine budget, `engine_bytes` of its configuration and 268,435,456 bytes where the configuration omits the key, with the bytes of the tables of shared tail pages beside them on `nvme` and `hdd`, for the storage's initialization with its index; the start's allowance (`Plan::allowance`), 1,073,741,824 bytes or, where they are more, a warm start's charges for the plan's entries and its volume's units, for the start's stages, the arena's backing, the volume's attach with its warm load, the endpoint and the capture policy's side list; and a capture headroom (`Plan::headroom`), 1,073,741,824 bytes or, where they are more, a pass's charges for the plan's entries, which `Plan::serving` gives the tenure apart from the start's allowance, for a capture pass's copy of its cut and its stage's units. Their sum is the plan's own (`Plan::budgets`), which `kestrike-inspect plan` prints as `sum_bytes` of its line `budgets`: 2,415,919,104 bytes at the least for an owner whose configuration omits `engine_bytes`, and the tables of a kind that plans them. Run it with the `--volume-bytes`, `--keys-max` and `--object-bytes` of the owner's file, with `--engine-bytes` where the file states that key, and for an owner on `ebs`, the one kind that takes them, with `--volume-iops` and `--volume-bytes-per-sec` where the file states its volume's two rates. A start whose file states the two rates gives a new volume the longer delta region and takes its memory ([The delta region of a volume](../../sizing.md#the-delta-region-of-a-volume)). So 4,000,000 keys of 1,024 bytes on 64 GiB under an `engine_bytes` of 1,073,741,824 sum to about 6,873 MB at 64,000 stated operations and 4,000,000,000 stated bytes a second, and to about 4,793 MB with no rate stated. For an owner on `nvme` or `hdd` give `--kind` with that word: the command plans `ebs` without it, and the same keys on `nvme` sum to about 7,252 MB. So read, for each host, the owner processes planned for it with the sum of each one's plan, the host's memory and the hugepages their arenas map (`Plan::dataplane`: 2 MiB pages of the NUMA node of the owner's processor, and of node 0 where the host states none for it), and confirm that the owners' sums together, plus the bytes of those hugepages, stay under the memory that the host's other programs leave: `MemAvailable` of `/proc/meminfo` with the owners stopped, since an owner's start asks that. The hugepages are added though the start's allowance is charged for the arena's backing, so the check errs high by those bytes. The start spreads a host's owners over its nodes by the bytes of their entries, so reserve the arenas' pages on each node for the owners that will stand there, on a host of two nodes half of the owners' arenas on each, beside what the native environment takes there (`/sys/devices/system/node/node<n>/hugepages`): the arena takes its pages from the node of the owner's processor alone. The native environment asks the owner's node as well, for the ENA port's rings, 1,024 transmit descriptors and at most 512 receive descriptors for the plan's 1,024 receive buffers, and for the structures of its packet pools, 256 payload descriptors among them, whose buffers are the arena's; no document states their count of pages ([Sizing](../../sizing.md)). Behind its bring-up the start prints how far each node's free 2 MiB hugepages fell since ahead of the arena, in a line that begins `the free 2 MiB hugepages across the bring-up:`. A start passes over a node whose free 2 MiB pages read fewer than its arena maps where another node's cover them. It passes over no node whose count does not read, and over none where no node's count covers the arena: a start whose node then holds fewer pages than its arena maps ends with status 1 behind its storage's initialization. The sum holds the host's memory and no node's: an owner's memory is bound to its processor's node, and where that node has no room the kernel refuses no start and ends the largest task of that node, which can be a serving owner, so hold the sums of the owners that can stand on a node under that node's `MemTotal` (`/sys/devices/system/node/node<n>/meminfo`) as well. An owner's own start holds less: the word `run` of `kestrike-owner` reads `MemAvailable` of `/proc/meminfo` once, ahead of its storage's initialization, and ends with status 1 where the reading fails or lies below its plan's sum. Behind that reading the start takes the lock `budgets.lock` of the device lock directory `/run/kestrike-bind` and enters the bytes of its plan's sum there under its configuration's path, in an entry `budgets.<n>` whose lock it keeps until the run ends (`OwnerBudgets::enter`). It ends with status 1 where those bytes and the bytes of each entry whose owner runs exceed `MemTotal` of `/proc/meminfo`, and its line then names the host's bytes, the sum and each owner with its bytes; it ends with status 1 as well where `MemTotal`, the lock or an entry whose owner runs does not read. So of owners that start at once behind a reboot, each reads the entries of the ones ahead of it. The same entry names the owner's processor. Under that lock the start reads which of the processors its thread is permitted no running owner's entry names, the free ones. Of those it keeps the ones on the nodes on which the entries take the fewest bytes, those of the running owners and those of the ended owners whose files stand, so a host's owners spread over its nodes: an entry's bytes are the sum of its owner's plan, an ended owner's entry counts for the node of the processor it names, which reads free, and an entry that names no processor counts for node 0, where the build that wrote it places its owner's memory. Ahead of that it passes over a node whose free 2 MiB hugepages read fewer than its arena maps where another node's cover them. Where one of the kept processors stands on the node the kernel states for its device's controller (`numa_node`) it keeps that node's alone: the controller's node decides between nodes whose entries take the same bytes, and no more. Of these it keeps the ones that the fewest check files of running owners name, and where one stands that no such file names, those alone. Among these it takes the processor its thread stands on, and the highest where that one is not among them. It binds its thread to that processor ahead of its storage's initialization, places its memory on that processor's node, and prints the seat with its recovery processors on its error stream; `kestrike-inspect owners` prints each running owner with its bytes and its processor, and each ended owner whose files stand in a line that begins `ended`. Behind that initialization the start prints one line that begins `bytes in 2 MiB pages:`, with how many bytes of the storage's control and index mappings lie in such pages: a start that got none hashes and looks up slower, and the host's setting `/sys/kernel/mm/transparent_hugepage/enabled` is what to look at. Its recovery runs on the free processors that the choice and the check processors left, and an owner that starts later can take one of those. An owner of a local drive, kind `nvme`, checks its bodies on three threads that poll without rest. Under the same lock the start takes their processors: free ones above the lowest of its recovery's that no running owner's check file names, those on its own processor's node first and the highest first. It writes them into a file `budgets.<n>.checks` beside its entry and holds that file's lock as long as the entry's. A later start takes none of them for its own checks, takes one for its own thread where each of its free processors is such a one, and leaves them out of its recovery where another processor remains. Where fewer are free the owner runs fewer threads and the start goes on: with three free processors beside its own it runs two threads, with two one, and with one it runs none and checks on its own thread. An owner that finds none for its three threads where other owners' check files name the rest runs one thread on the processor that the fewest of those files name. The start's line `body checks: <k> of <n> threads` on its error stream says how many threads have a processor of their own and whose check file names the processor of a thread that shares, the plan names the same (`Plan::body_check_shortfall` in `host/plan.rs`), and each thread that runs carries the name `body-check`. An owner of an `ebs` volume whose file states more than 2,980,000,000 bytes a second runs one such thread by the same rule, and where it finds no processor for it, it runs none and shares none. An owner of a build that writes no such file names no check processor, and a start beside it says so in a line that begins `no check file stands beside the entry of`: until each owner of a host runs a build that writes the file, permit each owner of a local drive five processors, and each owner of such a volume three, that no other owner is permitted. Remove no file `budgets.<n>.checks` by hand: a later start then takes its owner's check processors. A start that finds one free processor takes it and recovers on its thread's other permitted processors, on which running owners poll, and its line says so: an owner whose recovery shares a polled processor serves, and a refused one serves nothing. The start ends with status 1, naming each running owner with its processor, where none of its permitted processors is free. A start whose thread is permitted one processor alone ends with status 1 ahead of the table, with the line `recovery CPUs: none apart from the owner's CPU <n>`. On a host with more owners than the table admits, by their bytes or by their processors, the owner that is refused can change: a restart of a serving owner frees its entry, a refused owner's next try behind the supervisor's backoff can take the place, and the owner that served is then the refused one. The table reads the owners whose entries stand in it and no other poller: a hosted client, an owner of a build that enters no processor and an owner of another mount namespace poll on processors that no entry names, the start takes the processor its thread stands on, where the kernel placed it beside them, and such a poller can still share a processor with an owner. An owner that ends, by a crash as well, leaves its entry with no lock on it; the next start on the host counts that entry's bytes while a directory of one of the owner's starts under the hugepage pool holds a file and reads its processor as free, and otherwise removes it and counts nothing for it, and a reboot empties the directory. Remove no entry `budgets.<n>` by hand: its owner runs on and no later start counts it. A start that takes a directory under the hugepage pool writes the directory's path into a file `budgets.<n>.held` beside its entry and holds that file's lock as long as the entry's. Remove no such file by hand: a later start then counts nothing for its ended owner. A build that writes no such file passes over it and removes an ended owner's entry at its own next start, so while a host runs owners of both builds an ended owner's bytes count until such a start. A start counts no owner of a build that enters none, no owner whose entry a person removed, and no owner of another mount namespace, which has a `/run` of its own. So an upgrade from a build that enters none starts a host's owners again one by one under this build, and on a host whose owners' budgets together exceed `MemTotal` the start of the last owner is refused. The table came with the commit `0e6cccb429`: each start under a build that holds it whose bytes take the entries' sum past `MemTotal` ends with status 1, and while a host runs owners of both builds those starts can admit more than the host's memory holds. A second `run` of a configuration whose owner serves makes an entry of its own ahead of the owner lock that refuses it, so for that moment another owner's start can be refused; the supervisor starts that owner again behind its backoff. Neither check is a substitute for the sum over the host: a start that is refused serves nothing, an entry holds its owner's three budgets alone, and `MemTotal` counts the memory that the host's other programs and its hugepage pools take. The pages of a hugepage pool that no owner's arena maps are memory that neither check counts: size the pool to the owners' arenas, or take its excess off the host's memory in this step's sum. The sum is of the plan's three budgets alone: memory an owner process takes that no budget is charged for stands outside it. Add for each owner 264 bytes for each entry its shard's pages take, of which 56 stand while a grown table still holds its old form, and at most 763,363,120 bytes at the create's ceiling. A change that lets an owner serve a sealed kind, or a shard of `instance` or `attached` reach, meets three more conditions, and one that lets an owner serve a shard of such a reach also takes premise 7 of step 2 on each host of such a shard's disk, whether or not it opens that step's loop. The first two are the build's, and four cases that pass at the build's own revision show them: each fails in a tree without its rule, where a search of that tree for a declaration reads the same, and a tree older than a rule holds no case of its name. In the checkout that runs them, `git rev-parse --verify 'REVISION^0'` and `git rev-parse HEAD` print the same commit, `git status --porcelain` prints nothing, and each exits 0, with each output on record. There `cargo test --locked -p kestrike --test storage_unit -- --exact` with the first three names behind it ends `test result: ok. 3 passed; 0 failed`, and `cargo test --locked -p kestrike --test failover_unit -- --exact` with the fourth ends `test result: ok. 1 passed; 0 failed`: `storage::volume::bootstrap_tests::a_probe_read_that_moves_no_byte_is_read_once_more_and_refuses_slot_unreadable_where_that_read_moves_none`, `storage::volume::format_clear_tests::a_survey_read_that_moves_no_byte_twice_has_its_units_zeroed_and_a_unit_that_holds_the_first_fill_is_kept`, `storage::volume::bootstrap_tests::format_refuses_and_writes_nothing_under_a_label_state_other_than_shared_and_format_from_formats` and `host::serve::record_tests::label_tests::a_refused_or_unanswered_commit_holds_the_bring_up_short_of_live`. The first two hold a root probe and a survey read that report their whole length and move no byte to one further read, and to the end of a failed read where that read moves none, so such a read admits neither a RESET nor a format. The third holds `Volume::format` to the shared label, so a format under a label passes through the host's bring-up, which writes the label ahead of its format and commits it ahead of the replay; the fourth holds that bring-up short of the replay behind a commit that is refused or unanswered, so a build that commits behind the replay fails it. A revision that does not resolve, a checkout at another commit or with a change, a count below 3 or below 1 and a case that fails are of a build without the rule, and the gate stays closed for that build. The third is the end of a tenure behind a device command that is never answered. No line of `host/duties.rs` acts on such a command in a serving tenure, and step T2 of [RB-blocker](RB-blocker.md), the stop of a stalled owner, asks for a standby that can take over, which a shard of such a reach lacks. So `{runbook_owner}` reads two things, and `{approver}` checks them. One is the proof of the stop: a run on a disk of the gated type of the case `storage::device::spdk::hardware_tests::a_stop_with_commands_held_back_from_the_disk_names_its_outcome_and_ends_each_once_at_the_most` that ended `test result: ok. 1 passed; 0 failed`, with its four `held stop:` lines, one for each arm, none of which reads `unproven by`. The case prints its fourth line ahead of its last assertions, so the lines of a run that failed show nothing. The case stops a driver and no owner serves in it, so the other is read on a serving owner of such a shard, on a host of the deployment, with a device command held unanswered past the driver's timeout: the supervisor's record on that host holds an `end` line of that tenure whose `label=` is the word of the exit label that the opening change names, and behind it, in the same boot, a `status` line with `phase=Serving` under a later `incarnation=`. A `start` line shows no successor that serves: the supervisor writes it when it launches a child, ahead of any attach. The record holds no mark between two boots' lines, so `cat /proc/sys/kernel/random/boot_id` prints one value ahead of the held command and behind the read of the record. No build of this tree ends a serving tenure behind such a command, so the gate of the kind stays closed until the opening change brings that exit with this reading. Without the passed run and its four lines, or without the end under the named label and the serving status behind it in one boot, the gate of the kind stays closed. Every change that lets an owner serve, of any kind, meets one more condition, a cold tenure's first checkpoint. Until the entry of an owner that opened cold reads a named `entries.checkpoint`, its `entries.publication_due` reads true, and a restart of the owner opens cold again and loses the whole refill. Confirm that the deployment's procedure starts, stops and moves no owner behind a cold start until its entry reads a named `entries.checkpoint`, and that the service's owner accepts on record that fills can be refused while that checkpoint is written. Go on with both; without one of them the gate stays closed. Where `publication-stuck` fires behind a cold start, restart no owner to clear it. This check saves the refill from a planned restart and from no crash. Confirm as well, and record with the step's evidence, the volume type behind each kind that a host's mappings file states, by the provider's read of the type that [RB-bind-volume](RB-bind-volume.md#step-1-read-the-volumes-type-and-name-the-controller-and-the-namespace) makes: an owner reads no volume type and plans on the stated kind. Kind `ebs` states an `io2` volume with Multi-Attach, kind `nvme` an instance drive, and kind `hdd` the instance's own rotating disk or, of the provider's volume types, an `st1` volume alone. A `gp3` volume is stated under no kind, and never as `hdd`: under each kind a tenure writes its journal's units and its checkpoint slots a second time behind its own completions, and the row COMPLETED-LANDS-NO-LATER of [the storage assumptions](../../storage-assumptions.md) records a run for an instance drive, an `io2` volume and an `st1` volume and none for a `gp3` volume. The recorded controller of a `gp3` volume showed the model and the PCI pair `1d0f:8061` of an `io2` volume's, and no recorded run shows a field of the Identify data that tells the types apart, so the stated kind is the one place that holds this. A deployment that states a `gp3` volume under a kind fails this step.

  Every change that opens a gate of service for a kind or a volume that one host reaches, sealed or not, meets one
  more condition: the record of an owner's end at its full command table, as step 5 states it, made on a device of that
  kind. It holds no takeover, since no second host reaches the device: each round ends the owner's process, with no
  warning or by a stop in good order, and no block changes behind the next start's reset of the device. A later change
  of `table_depth`, `open_writes` or `write_join` takes this step again.

  Two runs are missing on this tree for the kind `nvme`. A gate of service for it stays closed until the record of each
  stands, or until an entry of `docs/DECISIONS.md` names the one that stays open and why:
  - a fill that an acknowledged INVALIDATE covers, that arrives behind a sudden loss of power and that the owner of the
    next start refuses. For this kind the refusal is read in the code alone (`Fencing::admits`);
  - a sudden loss of power beside a serving owner whose journal command of 5 to 16 blocks stands at the drive. The
    simulated cuts of this kind held four blocks a command at the most.
- **Expected invariant:** every tenure of a deployed owner serves under duties built through all four builders, under a capture policy whose side list holds at least `min(n_max, slot_bound)` entries, whose `slot_bound` is at or above the slot count of its pool and whose `n_max` is at or above the most members that pool can hold,
  a composition that drops meets the first four conditions, and every `Unbrought` that a `bring_up` returns
  reaches `fall_back`. A composition that drops meets the sixth condition as well. A change that opens a production gate of a sealed kind carries the bootstrap deadline's measured figure for each device
  type it gates and, for a kind served over the SPDK driver, stands on the case of a sealed
  warm open over the native fake through the real tick. On each host on which the deployment places an owner process, the sum of the budgets of the owner processes planned for it (`Plan::budgets` of each, 2,415,919,104 bytes at the least where the configuration omits `engine_bytes`, and the tables of a kind that plans them), plus the bytes of the hugepages their arenas map and 264 bytes for each entry that the pages of each owner's shard take, stays under the memory that the host's other programs leave. Duties that hold the request key, or a roll cap over a record that names no standby, hold the composition of their host's next start. A build that serves a sealed kind, or a shard of `instance` or `attached` reach, passes the four named cases in an unchanged checkout of its own revision; a run of the stop's case on the gated disk type ended with no failure and its four `held stop:` lines read proven; and a serving owner of such a shard ended under the named exit label behind an unanswered device command, with a successor that reached `Serving` behind that end in the same boot. For a shard of such a reach, premise 7 of step 2 holds on each host of its disk. For every kind, the deployment's procedure leaves an owner in place behind a cold start until its entry names a checkpoint, and the refusal of fills during that checkpoint is accepted on record.
  For a kind or a volume that one host reaches, the record of an owner's end at its full table stands as in step 5.
  For `nvme`, the records of the two missing runs stand, or the entry that leaves one open by name.
- **Timeout:** none.
- **Deviation:** a place builds serving duties without one of the four builders, or lets a tenure serve after
  `Duties::capturing` refused its policy: the gate stays closed. A place passes a capture configuration whose side list holds fewer than `min(n_max, slot_bound)` entries, or whose `q_cap`, `n_max` and `slot_bound` are not read: the gate stays closed. A place passes a `slot_bound` below the slot count of its pool or an `n_max` below the most members that pool can hold, or the pool's slot count is not read, or its `n_max` lies below that count and the membership maximum it relies on is not read or no code holds the pool to it: the gate stays closed. A place calls the cold fallback with one of the
  first four conditions unmet, or a place calls `bring_up` and leaves an `Unbrought` it returns without the call
  of `fall_back`: the gate stays closed. A place calls the cold fallback while no carrier of the sixth condition stands: the gate stays closed. A change opens a production gate of a sealed kind with no measured figure of the bootstrap deadline for
  a device type it gates: the gate stays closed. A change opens a production gate of a
  sealed kind served over the SPDK driver while the case of a sealed warm open over the native fake through the real
  tick does not stand: the gate stays closed. On a host the sum of the budgets of the owner processes planned for it, plus the bytes of the hugepages their arenas map and 264 bytes for each entry that the pages of each owner's shard take, does not stay under the memory that the host's other programs leave, or the owners' budgets, the hugepages or the memory of a host are not read: the gate stays closed. A place sets the request key and hands its duties no composition of its host's next start, or a place's roll cap stands over a record that names no standby while its duties hold no composition, or what a place hands as the composition is not read: the gate stays closed. For a sealed kind, or a shard of `instance` or `attached` reach: the build's revision does not resolve, the checkout that ran stands at another commit or holds a change, or fewer than the four named cases pass at it; the run of the stop's case failed, or a `held stop:` line is missing or reads `unproven by`; no serving owner's end reads the named exit label behind an unanswered device command, or no `status` line with `phase=Serving` of a later incarnation stands behind that end in the same boot; or, for a shard of such a reach, premise 7 of step 2 fails or a part of its read was not made: the gate stays closed. For every kind, the deployment's procedure can start, stop or move an owner behind a cold start ahead of its first named checkpoint, or nobody accepts the refusal of fills during that checkpoint: the gate stays closed.
  For a kind or a volume that one host reaches, that record is missing or has one of the faults that step 5's
  Deviation names: the gate stays closed.
  For `nvme`, the record of one of the two missing runs does not stand and no entry leaves that run open by name: the
  gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** each place that builds serving duties, with its four builder calls and what it does with
  `Uncaptured`, and the `q_cap`, `n_max` and `slot_bound` of the capture configuration it passes, with the slot count of the pool it serves and the place that count was read at, and, for an `n_max` below that count, the membership maximum it relies on and the code that holds the pool to it; each place that calls the cold fallback, with the evidence of each of the first four conditions and, for the sixth, the carrier that hands its next incarnation the recovery status;
  each place that calls `bring_up`, with its call of `fall_back` on each `Unbrought` returned; for a change that
  opens a production gate of a sealed kind, the measured figure for each device type it gates, on `1d0f:8061` with the volume type
  that step 1 of RB-bind-volume read, and the margin the bound is adopted with, and for a kind served over the SPDK driver the case of a sealed warm open over the native fake
  through the real tick with its result. For each host on which the deployment places an owner process: the owner processes planned for it with each one's `engine_bytes`, its volume's two rates where its file states them, and the sum of its plan's budgets, the bytes of the hugepages their arenas map and the host's memory, each with the place it was read at, and the two sides of the comparison. For each place that sets the request key, and for each place whose roll cap stands over a record that names no standby: the composition it hands its duties (`Serving::next_start`, module `host::incarnation`), with the place it was read at and the type that implements `Composes`. For a sealed kind, or a shard of `instance` or `attached` reach: the revision with the commit it resolves to, the outputs of `git rev-parse HEAD` and of `git status --porcelain` in the checkout that ran, and the two result lines of the four cases; the result line and the four `held stop:` lines of the stop's run with the disk type, the host and the commit of the run; the `end` line and the `status` line of the serving owner's supervisor record with the host, its two readings of the boot ID and the command that was held; and, for a shard of such a reach, the record of premise 7 of step 2. For every kind: the deployment's rule on an owner behind a cold start, and the acceptance with the person who gave it. For a kind or a volume that one host reaches: the record of an owner's end at its full table. For `nvme`: the records of the two missing runs, or the entry that leaves one open.

### Step 10: A change of the report schema has a stated rollout

- **Effect:** READ-ONLY
- **Precondition:** the change ships a production build that seals a host report, or opens a gate over a
  deployment in which a build that an earlier change shipped seals one, or enables, under a gate an earlier
  change opened, a build that an earlier change shipped and that seals one.
- **Target proof:** `SCHEMA` in `failover/report.rs` as the change builds it, or as the build an earlier change
  shipped holds it, and the rollout rule the change states for a later schema.
- **Action:** confirm that the change states how a build that writes another report schema than a zone's readers
  accept rolls out: which side moves first, the hosts that write the reports or the loop that reads them, and
  what a reader does with the other schema while builds of both run. On this tree no rule states it:
  `TBD - BLOCKS EXECUTION`. The one rule this tree holds refuses the wave and states no rollout: a
  build reads report schemas 9 to 16 and writes one (`Family::Report` of `FormatSet::current` in
  `failover/rollout/formats.rs`), `compatible` there asks each of two builds to read
  every report version the other writes, and `Gate::start` refuses `incompatible` a start or a rollback whose target's format set fails that
  against the set the release lists for the build of a host with a fresh report (`failover/rollout/gate.rs`). So
  where the release lists each build's own set, the deploy gate admits a wave between host builds of two report
  schemas only where each reads the other's. It also refuses one whose target writes a report version that its own build does not read (`own_build`), so under the gate the loop that reads the reports moves first. The change from schema 13 to schema 14, which appends the check label `geometry-mismatch` and adds no byte, takes that rule and states no other: a build that writes schema 13 reads no report of schema 14, so where the release lists each build's own set the deploy gate refuses `incompatible` a wave that joins the two builds, for the report's family, against the set of a host with a fresh report. The change from schema 14 to schema 15, which adds the count `unstarted_owners` to the host part and 86 bytes to each volume's entry, moves the readers first: a build that reads schemas 9 to 15, each under the label tables of its schema, and writes schema 14 stands ahead of the first one that writes schema 15, so the gate admits a wave between the two, and refuses `incompatible` a wave that joins a build that writes schema 15 and one that reads to 14. The change from schema 15 to schema 16, which adds 28 bytes to each volume's entry and, behind the entries, the place of one part for each volume that two owners serve, which no build of this tree seals, moves the readers first too: this build and the build before it read schemas 9 to 16, each under the label tables of its schema, this build writes schema 16 and the build before it schema 15, so the gate admits a wave between the two, and refuses `incompatible` a wave that joins this build and a build that reads to 15. The link between an owner process and its host's agent is a format family of its own (`Family::Link`), whose version moved from 14 to 15 with schema 14, from 15 to 16 with schema 15 and from 16 to 17 with schema 16, the readers first as well: this build and the build before it read link versions 10 to 17, this build writes version 17 and the build before it version 16, and an owner process or a host agent of a build that reads to version 16 refuses this build's messages at the version. A reader of a build that reads to 13 refuses a schema-14 report at the schema field, counts the refusal and accepts no report of that host, as this Action states below. The question opens with the change that ships such a build: the first report a production build seals
  freezes schema 16, and from then on a change to its layout, its unavailable encodings, its decoder's field rules
  or its units uses a new schema; a label joins one of its label tables with a new schema alone, before that report as behind it (the module documentation of
  `failover/report.rs`). A reader accepts schemas 9 to 16. `authenticated` refuses other bytes at the schema
  field, before it reads the writer or verifies the tag, so the zone's loop counts the refusal under
  `zones.events.refused.schema` and accepts no report of a host that writes another schema (the `report-schema`
  row of [RB-route-deploy](RB-route-deploy.md)). Once that host's last accepted report is older than the loop's
  fresh window, the deploy gate reads the host without a fresh report (`Observation::report` in
  `failover/rollout/gate.rs`): it refuses `stale` an admission that needs the report and grades the host's own
  restart `Inconclusive` (`failover/rollout/grade.rs`), and an action unverified past the progress bound halts
  the wave `progress-unverified` (`Gate::action_halt`). The same holds for a loop whose build reads no
  schema a host writes. Where the change raises the report schema, read in `decode` of `failover/report.rs` which rule holds the flip bit, and record it with the step: on this tree the decoder holds the flip bit beside each withdrawal label to the label's cause (`Withdrawal::requests_flip`), set for a cause that requests a flip and clear for every other, takes a label beside the serving states `withdrawn` and `closed` alone, and holds the bit to nothing where no label stands. No gate waits for a wider rule: a build with an earlier rule takes a set bit beside a cause that requests no flip, and its loop then shows a `RetirementRequested` row that no step of the loop serves.
- **Expected invariant:** a stated order of the two sides and a stated reader rule, under which no host of a wave
  reads without a fresh report to its zone's loop only for the schema it writes.
- **Timeout:** none.
- **Deviation:** the change states no rule: the gate stays closed.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the rule, the schema that the change's build, or the build an earlier change shipped, writes and
  the schemas its reader accepts. Where the change raises the schema, the rule on the flip bit as `decode` holds it.

### Step 11: Each release entry lists the format set its artifact declares

- **Effect:** READ-ONLY
- **Precondition:** the release the change would roll out. The step applies to every change this runbook applies
  to but one behind step 13's signature for which the Applies to row does not select this step, and it is a prerequisite of every change that would open a production gate
  for a target that reads or writes sealed roots. The separate per-release entry in this step's Action applies
  on an open gate even when there is no activation change or the change does not take this step. The status reader entry in
  this step's Action names no release: its precondition is a reconciler executable that is to be installed at
  the path its unit starts, as that entry states it.
- **Target proof:** the release descriptor (`Release` in `failover/rollout/gate.rs`): its id, its target digest
  and its format list, one format set for each digest it lists; the version of each zone's `{directory_file}` and
  each host it lists short of `retired`; for each such host, its deployment record, at the revision the change
  ships, of the builds that have run there and of those it can start there, and the build digest its host report
  carries where a build that seals a host report has run there (`build.digest`, `BuildIdentity` in
  `failover/report.rs`; [reading a host report](README.md#reading-a-host-report)); for each host it lists
  `retired`, and for each host that the deployment's records show retired from the zone, its deployment
  record of the builds that have run there. A running loop admits a later directory only where it still lists
  each retired host (`Directory::succeeds`), and a loop's first directory is held to no earlier one, so the
  deployment's records complete the list: a retired host of this step is one that the directory lists `retired` or that those records show retired from the zone; the change's code that builds
  the identity a report-sealing process passes to its report writer; and for each digest the
  format list names, a host reports or a host can start, the executable whose SHA-256 is that digest, as
  `BuildIdentity::running` computes it from `/proc/self/exe`. For each listed host, its launch
  record: the processes that read or write a format family with the build each runs, and the builds its
  supervisor would start there. The read of a launch record: `TBD - BLOCKS EXECUTION`
  (no production surface prints a host's processes with their builds or the builds its supervisor would
  start). A lab build of the owner's program prints, on its lab host, what one volume's supervisor recorded of its newest start, by its word `kestrike-owner launch --config FILE`: three lines, each one line with a SHA-256 behind `executable-sha256=`, or with `unread` there and its cause. `answering` is the lab executable that answered, read from its own image; `newest-start` is the newest complete start in the part of the supervisor's record that the word examined, in the state directory that configuration names, which is the whole record or, of a record longer than 16 MiB, what stands behind the first line feed of its last 16 MiB, so that the first line of such a tail is passed over, a whole line among them; it holds that start's volume, its incarnation, its process ID and the digest that start's line states, the SHA-256 of the bytes the supervisor read from the file the child's process executed when the supervisor's helper thread opened it, the kernel's link of that process: the supervisor reads that file beside its loop, behind the spawn, and takes the digest only where it holds it inside 1 s of the spawn's return, so a start whose read was not done by then, whose read the supervisor had not offered by then, or that was made while an earlier start's read was still out, states `unread`, which is no finding against its build, as does a child that ended ahead of the open, while one that ends behind the open does not for that reason; the file is the program the supervisor started only where that program had not replaced itself by a further exec ahead of the open, which the line does not show, and where it replaced itself more than once ahead of the open the digest is of the image the process ran at the open; and bytes of that file that another hand changes behind the open are not excluded; `would-start` is a read of the file at the path the kernel names for this invocation's executable, at this lookup, with that path behind `path=` to the line's end. That line says nothing of the path that a supervisor which already runs holds and promises nothing behind a later rename. The word looks up the literal path the kernel names: where the executable's file was replaced, that name ends with a blank and `(deleted)`, and the line reads `unread` where no readable regular file stands at that literal name, while a file that is so named is read. Equal digests on two lines do not show one file. The path is printed in the escapes of Rust's `escape_ascii`: a backslash, a single quote and a double quote stand behind a backslash, a tab, a carriage return and a line feed read `\t`, `\r` and `\n`, and every other byte outside printable ASCII reads `\x` and its two lowercase hexadecimal digits; turn each escape back into its byte to name the file. A cause holds no line feed and no carriage return. A third line whose cause opens with `this executable's path:` holds that cause to its end and no path, since the lookup gave none, whatever text the cause holds. The word exits 0 only where all three were read and written; 1 where one reads `unread`, where no complete start stands in the part of the record that the word examined, and also where standard output refuses the lines; and 2 for a command line or a configuration it refuses. It shows less than a launch record: its first line is the running supervisor's own digest only where that supervisor was started from the same file and the file was not replaced since, which the word does not show; it reads no process but itself, so it lists no process of the host and no build that a process runs now; it reads one volume's state directory; a start that a build before the digest's field recorded reads `unread`; and a default build of the owner's program refuses the word as it refuses every invocation, so no production host answers it. The mark above stands for every listed host. The reconciler service's running build and each reconciler executable the service's deployment can start: the digest of each and the executable with that digest, whose read the Action marks `TBD - BLOCKS EXECUTION`. For each zone, the
  reconciler service's running build and the format set it declares: a reconciler executable prints its own digest and the set it declares by its word `kestrike-reconciler format-set`, and the read of which build the service runs: `TBD - BLOCKS EXECUTION`. That read is the reconciler's word `kestrike-reconciler running-file`, run on `{reconciler_host}` as `{reconciler_user}` as the Action states it: its `running` line holds the SHA-256 of the file that the unit's main process executes at the word's read, which is the file the service was started from for a unit whose main process is the program itself, as the shipped unit's is, and the service's build is then the build of the executable with that digest. The shipped unit is `Type=exec`, which keeps it `activating`, with no digest on the `running` line, until the program was executed; under `Type=simple` that file could be the service manager's own in the instant ahead of the `execve`. The mark stands until a run of the word on a deployment is recorded.
- **Action:** for every entry of the release's format list, the target's among them, confirm family by family,
  over each family that `Family::ALL` names in `failover/rollout/formats.rs` and any family either set names beyond
  them, that the listed set equals `FormatSet::current` of the artifact with that digest, in its read range and
  its write range; and confirm that the list holds an entry for the target and for each digest a zone host may
  still report. A set listed for a build before `Family::CheckpointUnit` holds that family at reads and writes of checkpoint form 0, the form such a build reads and writes. That build's artifact declares its families before `Family::CheckpointUnit`: compare its declaration as holding that family at reads and writes of form 0, and name each artifact compared so in the format comparison record. A build before `Family::TakeoverFence` and `Family::WaveGrade` prints neither line, so its printed set and the set of a build that declares them refuse each other by the family's name, and `format-compare` gives no verdict for the pair. For such a build as a release's target or as the build of a digest a zone host may still report, list its set with the two rows of the first build that declares them, the takeover fence at reads 2 to 4294967295 and writes 2 and the wave grade at reads 1 to 4294967295 and writes 1. Compare its declaration as holding those rows: append the lines `family=TakeoverFence reads=2-4294967295 writes=2-2` and `family=WaveGrade reads=1-4294967295 writes=1-1` to a copy of its printed set, read the copy with the `kestrike-inspect` of a build that declares both, keep the artifact's own text beside the copy, and name each artifact compared so in the format comparison record. The gate reads the two read ranges of such a set alone, and they hold every version that a gate which declares the families writes. For such a build as a zone's reconciler the comparison fails: it declares neither what its loop marks nor what its gate grades, so the reconciler moves to a build that declares both families ahead of the entry. A build before `Family::GenerationWait` prints no such line either, so the two procedures above, for form 0 and for the two appended lines, hold only where neither build of the comparison declares that family: a `kestrike-inspect` that declares it refuses such a build's printed set, and a copy with those lines appended, at exit 2 with no verdict, by the first family of its own that the text lacks. No line is appended for it: its printed set states no window ceiling and no generation wait, and a build before both starts an owner on a single-reach device with any serving window its file gives and waits nothing behind its fence. The comparison fails for such a build, beside one that declares the family, as a release's target and as the build of a digest a zone host may still report: no wave and no rollback crosses from the one to the other, and a zone starts at a build that declares the family. For such a build as a zone's reconciler the comparison fails by the refused set alone, since the wait's ranges are compared between two host builds (the gate's own comparison, below): no `kestrike-inspect` reads both a set that holds the row and a set that lacks it, so no family of that pair gets a verdict, and the reconciler moves to a build that declares the family ahead of the entry. A build that declares `Family::GenerationWait` and stands before `Family::SuffixRun` prints no line for the last, so its printed set and the set of a build that declares it refuse each other by that name, in either direction. Such a build writes and reads single blocks alone. Compare its declaration as holding that family at reads and writes of form 0: append the line `family=SuffixRun reads=0-0 writes=0-0` to a copy of its printed set, and read, keep and name the copy as for the two lines above. Beside a build that writes form 0 the row passes, and beside one that writes form 1 it fails. A build that declares `Family::GenerationWait` and no `Family::SuffixBound` prints no line of the suffix bound, and a `kestrike-inspect` that declares the family refuses its printed set at exit 2 by that name. Where the source revision of such a build holds a tenure's records above a settled cut to the payload of 1,027 delta blocks (the constant `PAYLOAD_BLOCKS` of its delta blocks), list its set with the suffix bound at reads 1 and writes 1, the version of that bound, whose records its warm start charges: append the line `family=SuffixBound reads=1-1 writes=1-1` to a copy of its printed set, read the copy with the `kestrike-inspect` of a build that declares the family, keep the artifact's own text beside the copy, and name each artifact compared so in the format comparison record. Where that source revision is `ef933e428d04` or descends from `a12af4648720`, its log records every delta block of the region above a settled cut and its warm start charges each of them, so list its set with the suffix bound at reads 1 to 2 and writes 2: append the line `family=SuffixBound reads=1-2 writes=2-2` to the copy in the place of that line, and read, keep and name the copy in the same way. Where that source revision holds neither bound or is unread, no line is appended and the comparison fails for the build as a release's target and as the build of a digest a zone host may still report. Record all the listed set-to-artifact comparison results with the release id, target digest
  and whole format list in the **format comparison record**, before checking compatibility between builds.
  This record establishes which listed sets match their artifacts. A failed compatibility check still blocks
  activation. The step keeps one other record, the **deployment evidence**, and names its two records by
  these two names alone. The deployment evidence holds what this step read of the deployment and what it
  compared between builds: each zone's directory version; the deployment revision; each listed host with its
  deployment record, its launch record, the digest it reports and its reference build; the build that each
  process that reads or writes a format family runs on a listed host, and each build its supervisor would
  start there; the reconciler service's build; the code that builds each report-sealing process's identity;
  and each comparison between the declared sets of two builds, with its result in each direction. A host's
  deployment record and its launch record are the deployment's own records, which this step reads: the first
  names the builds that have run on the host and those it can start there, the second the host's processes
  with their builds and the builds its supervisor would start.

  In the deployment evidence, identify each known payload writer by host, volume, tenure and executable SHA-256.
  Give an immutable reference to its effective storage profile, or `unknown`: object body and metadata caps in
  bytes, object slots, addressable payload and reserve in units, and record and extent representation, including
  record chunk length.

  Record target fit for the retained set: `shown` or `not shown`, with the cut and target limits compared. For
  `shown`, the evidence must cover the set as well as its members. Compare the checkpoint and post-replay entry
  counts with the layout's entry cap. Check that keys and slots are distinct and each slot number is below the
  target pool's slot count. Check disjoint extents within the addressable payload and compare both the checkpoint
  and post-replay unit totals with capacity after reserve. For a member whose body ends on a shared tail page,
  check two things more: that its input gives the place for that member's own allocation, and that the page's
  unit is below the target pool's bound for tail units and below its payload units. Count each shared page once
  in the unit totals, apart from the other extents.

  For each target index shard, check that the entries to restore there fit its visible limit and have distinct
  fingerprints. Use `not shown` if the evidence covers only some members or limits, or only compares format sets.
  Where a writer profile is missing, keep the partial comparisons:
  `cut reference | retained identity / payload-writer session | named target limits this member meets or fails by reference to the writer profile or matched record | unchecked fields or members`.
  A larger writer cap alone does not show that this member exceeded the target cap. For lengths taken from an
  inspector line on a saved image, use a `valid` line and match its offset and identity to the retained member at
  that cut.

  A digest a host may still report is the one its report carries and that of each build its
  deployment can start there. Confirm in the change that each process that seals a host's report takes its
  identity from `BuildIdentity::running` in that same process at each of its starts, the first, after a restart
  and after a replacement of its executable. A host's reference build is the build its report carries when the
  gate accepts the `Start` or the `Rollback` that installs the release, or, on a host whose deployment record shows that no
  build that seals a host report has run there, the build its deployment starts there to seal its first report.
  A build that a listed host's deployment record names as having run there, and that the host neither reports
  nor can start, may have written items that remain: sealed roots on the host's devices, and items of the
  families that stand elsewhere, a watermark or a coverage page among them. A retired host, as the Target proof
  names one, is read the same way, for every build its deployment record names as having run there, whatever
  report of it the loop still holds: a volume it attached or a store item it wrote can remain past the
  retirement. For each such build confirm, on
  the declared set of the executable with its digest, family by family, that the release's target reads every
  version that build writes (the half of `rollout::compatible` that refuses `TargetReads`). For the recovery block family take the build as a writer of `0x8005` where it is a possible writer of it, as [RB-rollback](RB-rollback.md#a-possible-writer-of-the-sealed-root) defines one, an entry whose kind reads unknown among them, whatever write range it declares: where the target's declared recovery block read range leaves `0x8005` out, the family fails for that build. The same rule holds for the roots that a possible writer which the host reports or can start left on its devices, beside the comparison of its declared set. Record each such build's kind in the deployment evidence, with the driver of a build from outside this repository, or that its kind reads unknown. The comparison of a listed set with its artifact stays on the declared set. For each family
  that fails, record in the deployment evidence the evidence that each retained item of that family the build
  wrote was migrated or removed: evidence of the roots stands for the roots alone and for no family whose items
  stand elsewhere. Where the build's declared set cannot be read, that evidence is owed for every family. This
  step records a migration or a removal that was made and makes none: it deletes and resets nothing. **Retired-host evidence:** for each retired host it read, the deployment evidence holds an entry that names the host, by the number and the instance of its directory row (`HostEntry::instance`) or, for a host that no directory version lists, by the number and the instance that the deployment's record of its retirement gives; the directory version, or the deployment's record of the retirement, that names the host retired; the release the read serves, by its id and its target digest; each build the host's deployment record named at the read, or the words that the record was unread; the time of the read; and the person who made it. The evidence of a migration or a removal that this step records for a build of that host names the same host, instance and build, with the time and the person of its own read. An entry serves the host, the instance and the release it names and no other, and of two entries with those three names equal the one read later counts. Each use of the deployment evidence holds each entry to its names. At the signature of step 13 `{approver}` makes the check; at a per-release entry `{approver}` makes it with the entry's check of the evidence; and ahead of each send, each `Resume` and each move of a host outside the gate in RB-wave and RB-rollback, the person who makes the act's last deployment check makes it with that check. The check reads again the set of retired hosts, from each zone's directory version and from the deployment's record of the hosts retired from the zone, and each retired host's deployment record, and compares them with the entries. Each of these is a mismatch: a retired host of that set with no entry; an entry under another instance than the host's; an entry that names another release id or target digest than the decision or the act carries; a build that the host's deployment record names now and the entry does not; an entry that names no time or no person; an entry that names no directory version and no record of a retirement under which the host reads retired; a record that the entry read and that cannot be read again; and a source of the set, a zone's directory version or the deployment's record of the hosts retired from it, that cannot be read, which fails the check for that zone with no one host to take again and ends once the source is read and the whole check is made again for that zone. A mismatch leaves that host's entry unread: this step's read of the host's deployment record, its comparison of each build with the target and the migration or removal evidence a failed family calls for are taken again for that host. Ahead of step 13's signature that retake of the one host is the whole retake only where no input that this Action's sentence on a change before step 13 is signed names has changed since this step's last take; where one has, a directory version or the deployment revision that a retirement behind that take changed among them, this step is taken again whole, as that sentence states. `{approver}` does not sign until the retake passes. On an open gate the per-release entry fails, the send, the `Resume` or the move is withheld as the Deviation states, and the entry is taken again whole, as Retry or reconcile states, with that host's read among it. An artifact comparison whose digest and listed set are unchanged stays reusable. The check is a person's: no code of this repository reads the deployment evidence or the deployment's records of a host's builds and of its retirement, and the tool `activation-records` holds the evidence entries of a step record to their form and resolves no run or decision they cite.
  For each digest a zone host may still report, whatever the host's report shows, fresh, stale or none yet,
  confirm, before the deployment evidence is complete, that the build with that digest and the release's target pass [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) on their
  declared sets, in the direction that section states for the command that the release goes out as; on a host whose
  deployment record shows that no build that seals a host report has run there, the digest of the build its
  deployment starts there to seal its first report is one of them. The first isolated submission of the
  GD-13 drill ([RB-rollback](RB-rollback.md#rehearsal-game-day-gd-13)) is the one exception: its deployment
  evidence is complete with that check recorded as failing by design,
  so RB-rollback step 2 sends it and the drill observes `Refused(Incompatible)`. That submission is isolated
  where, as the rehearsal states, it carries a release id the gate has neither installed nor holds a restart
  of, and it goes out while the gate holds no unfinished wave, no latched halt and no unreleased action and
  the controller holds no undecided command. A submission outside those conditions takes no exception. The exception covers the comparison with a host's build alone: the drill's first artifact passes the comparison with the reconciler's build, below, in the seven rows that the gate's own comparison reads at a `Rollback`, or it is not submitted. The
  reconciler service's build stands in this proof beside the hosts' builds. Its zone loop seals the planned
  request that each owner decodes (`PlannedRequest` in `failover/planned/request.rs`), a wave's restart
  request reaches an owner on the build the wave has yet to replace as well as an owner on the target, and
  the zone loop reads each host's report under its own report read range. So confirm that the reconciler's build and the release's
  target pass that comparison, and that the reconciler's build
  and the build with each digest a zone host
  may still report do the same (`rollout::compatible` on their declared sets). The gate makes part of the first comparison itself, for the build that runs it, at each `Start` and `Rollback` and on each tick over an installed release (`own_build` in `failover/rollout/gate.rs`): its build reads the target's shard record, volume record, report and coverage page versions and its attachment era, and the target reads its build's shard record, volume record and request versions and the takeover fence that its build keeps, and at a `Start`, or at a `Rollback` that names an installed release which a `Start` installed, the wave grade that its build keeps. `compatible` reads neither of those two rows (LOOP-RULES in `failover/rollout/formats.rs`), so for the target and for each host build of this comparison read the two lines in its printed set: its read range of each holds the version that the reconciler's build writes. The generation wait and the suffix bound are rules between two hosts: the printed set of a build that runs as a zone's reconciler alone holds both rows, and their ranges are compared with no other build's, and [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) states which lines are still read where `format-compare` names `Link`, `GenerationWait` or `SuffixBound` for such a pair. It also refuses a `Start` or a `Rollback` while a build that a fresh report names does not read those request versions. Under an installed release it admits, retries and sends no action while the fresh report of the action's host names such a build. Every other family, every other pair of builds and each reconciler executable that does not run stay with this step. Make the same comparison
  between the reconciler's build and the build of every process a launch record binds on a listed host and
  every build a supervisor would start there, an owner whose build no host reports and no supervisor can
  start among them: that each is compatible with the target is no comparison of the two. Each zone runs its
  own reconciler service, and every statement of this step on the reconciler service's build holds for the
  build of each zone's reconciler: read each, compare it with the target and with the builds of its own
  zone's hosts, and ahead of a send, a `Resume` or a move read the reconciler of the act's own zone. Each reconciler executable the service's deployment can start in a zone stands beside that zone's running build, for an activation change and for a per-release entry alike, and every statement of this step on the reconciler service's build holds for it: read each, make the same comparisons for it and hold the one read of the shard records below against its read range as well. A zone's reconciler decodes the shard records of the store under its own read range. So make RB-wave step
  1's read of the stored shard records for it: where a retained shard record is stored in a format that lies outside the shard record read range a zone's reconciler build declares, as format 4 does for a build that reads shard
  formats 2 to 3 and as formats 5 to 7 do for a build that reads 2 to 4, also where the
  release's target reads it, or a shard record or its format cannot be read, this step fails. Where a retained shard record is stored in a format inside that read range and outside the shard record write range the reconciler build declares, as formats 5 to 7 are for a build that reads shard formats 2 to 7 and writes 2 to 4, that reconciler plans no step for the shard: it reserves, designates and replaces nothing for it ([RB-rollback](RB-rollback.md), What the code does). Put the shard on the park list of the acting runbook's step 1, and this step fails unless `{approver}` has accepted, on record, a park list that holds that shard. Ahead of a send, a `Resume` or a move, that read is the acting step's own read of the stored shard records, which applies this stop for the reconciler read ranges beside its own and counts only under the hold on writes of a format-4 shard record that step 2 of the runbook that asked for the entry states (RB-wave step 2, or RB-rollback step 2 for a rollback): that step states the hold for each reader of the zone, this zone's reconciler build and each reconciler executable its deployment can start among them, whatever the target reads, with its condition on a write admitted before the hold and its end. `kestrike-record`, given the record's key, `shard#` and the shard's number, prints a stored shard record's format in its `format:` line ([reading a store record](README.md#reading-a-store-record)), and a record it refuses shows no format. The GD-13 exception
  covers the reconciler's comparison with the drill's target alone, recorded as failing by design where it
  fails. The reconciler's comparisons with the builds the zone's hosts run and report, and its read of the
  shard records, stay required of the drill. A take of this step for an activation change reads three more things from that read of the stored shard records, and a per-release entry reads none of them. First, for each stored shard record, the `checkpoint:` and `ancestry:` lines that `kestrike-record` prints for it. Go on where no record reads `checkpoint: none` beside an `ancestry:` above 0. Every start refuses such a record ([RB-blocker](RB-blocker.md#a-suffix-only-record)), so where one stands the gate stays closed for its shard, and the record goes to `{escalation_owner}`. A build whose `ShardRecord::succeeds` holds the term `unnamed` (`failover/records.rs`) stores no such record through the store client's replace, so the read finds a record that an earlier build or another writer stored. Second, for each record whose `reach:` line reads `instance` or `attached`, take the number of its `pages:` line as B and read the key `page#<shard>#<B>` as [reading a store record](README.md#reading-a-store-record) states. A shard's pages are numbered from 0, so that key is the page behind the last. Go on where the read prints `no item:` and the key, or `ver: 1` with `fence: 0`, `saturated: false` and `entries: 0 bytes`. Any other page was written by a tenure that held more pages, and a start fences pages 0 to B - 1 alone (`Fencing::fence_all` in `storage/cache/coverage.rs`), so it would serve without the invalidations of that page: the gate stays closed for the shard, and the page goes to `{escalation_owner}`. Third, for each such record, read the key `volume#VOLUME` of the volume that its `active:` line names, by the store read of [reading a store record](README.md#reading-a-store-record): `kestrike-record` decodes the bytes it is given and reads no store. An `attach` line stays in the record behind its host's `detach`, so take, for each host that an `event:` line names, that host's last `event:` line. Go on where the record prints `state: active` and `modification: none`, where the last line of one host alone reads `attach` and that host is the number of the shard record's `owner:` line, where a shard record whose `attempts:` line reads 0 stands beside a volume record that prints `next: 1`, `events: 1` and the one line `event: seq 0 attach` of that host, and where `{escalation_owner}` has accepted on record that an owner of such a shard which asks to retire leaves the shard without service until a person decides: the loop plans no step for that request (`requests_retirement` in `failover/zone_loop/plan.rs`), and [RB-retirement](RB-retirement.md#a-single-reach-shard) replaces no healthy disk. A start over a record at `attempts: 0` asks for the owner's attach as the volume's whole history (`VolumeRecord::attached_once` in `failover/records.rs`), so it refuses an attach, a detach and an attach, whose last lines read as one attach. Otherwise the gate stays closed for that shard.
  The read of a reconciler executable's digest and declared set is that executable's own word, `kestrike-reconciler format-set`: it reads no configuration, opens neither the state directory nor the store table and sends no request, and it prints, in the form `kestrike-inspect format-set` prints its own, the line `format-set=1`, the line `executable-sha256=` with the SHA-256 of the file the kernel started, which is that executable where it is started by its path, and one `family=` row for each family of `Family::ALL`, with the read range and the write range that build declares, each bound a decimal number. Once the program's startup is done it exits 0, or 2 where it could not read its executable, and then prints no set, or could not write its set; where the startup's step for the core limit or for the file size signal's action fails, the program first writes that step's line to standard error, exits 1 once that write returns and prints no set, for this word as for every command. The read of which build the reconciler service runs and of which reconciler executables the service's deployment can start: `TBD - BLOCKS EXECUTION` (the reconciler's word `running-file` makes the read, as stated next; no run of it on a deployment is recorded, and the kept files it reads are the ones its command line names, a list that rests on the operator's naming and that the word cannot show complete). The read is `sudo -u {reconciler_user} <reconciler executable> running-file --kept <file>` on `{reconciler_host}`, with one `--kept` and the absolute path for each kept copy of a reconciler executable and with none where the deployment keeps none; the executable that answers is one whose build holds the word, the file at the unit's path or, where that file refuses the word as an unknown command, a newer executable at a path that no unit starts ([the reconciler guide](../../agents/reconciler.md#commands) states the word's lines and its exits). Its `running` line holds the SHA-256 of the file that the unit's main process executes at the word's read, with that run's `InvocationID` and process ID, only where two replies of the service manager, one ahead of the word's read of `/proc/PID/exe` and one behind it, are equal and read an active unit. For a unit whose main process is the program itself, as the shipped unit's is, that file is the one the service was started from: the shipped unit is `Type=exec`, so the service manager reads it `activating`, and the word prints no digest, until the process's `execve` of the program has succeeded. Under `Type=simple` a unit reads `active` from the manager's fork on, and in the instant ahead of the `execve` the line can hold the digest of the service manager's own file at exit 0. Its `can-start` lines hold the SHA-256 of the file at the path the unit starts and of each kept file, in the command line's order. A digest that was not read reads `unread` on its line with its cause, as the running file's does, with the system's error, where the kernel refuses the word's read of the process's link: run the word as `{reconciler_user}`, as the command above does, or as root. The word then exits 1 and still reads every other file. It starts no file that it names. Each file's declared set is read by that file's own `format-set` and held to the word's line for the file by the digest that both print. The running build's set is the set of the named file whose `can-start` line bears the digest of the `running` line, and it is unread where no line bears it.
  The reconciler status is no family of these sets: the reconciler seals each status whole at its tick and the
  evaluator built from its build's status contract reads it. So a reconciler build that seals another status
  schema than a host build's code holds passes these comparisons, and neither side waits for the other on the
  status ([RB-rollback](RB-rollback.md#what-the-code-does) states the break and its migration).
  That migration is a check of this step, the reader check: the zone's evaluator holds a reader for the status schema that
  a reconciler executable seals, built from the status contract of that executable's build, with the alarm catalog of that
  build, which pins that contract. The status reader entry below is the one statement of the check: what it reads, when it
  is waived, what a zone with no running line takes and what a missing reader does. A take of this step for an activation
  change and a per-release entry make the check by that entry's rule, for each reconciler executable that the change or
  the release would
  install at the path a unit starts, and record it in the deployment evidence. An equal schema waives no check for an executable whose service opens a deploy phase: a gate reason appended to `labels.gate.reason` at an unchanged schema (`operator-hold`, `own-build`, `owner-ended`) stands in no earlier contract of that schema, a reader built from such a contract refuses each status that carries the reason, and neither `--version` nor the `status_schema=` line names the contract, so confirm that reader by the SHA-256 of the status contract that the executable's build pins in its alarm catalog. The schema is read from
  the executable: `--version` reads no file and sends no request
  ([the reconciler guide](../../agents/reconciler.md#commands)), and among the lines it prints
  `family=status.sealed writes=N-N` names the schema, N, at both ends. At exit 0 that line is the schema. At exit 1 it is
  the schema only where standard error holds the line
  `kestrike-reconciler: this build recorded no source revision: its build command gave no KESTRIKE_SOURCE_REVISION`: that
  build printed its format lines whole. Every other exit 1 leaves the schema unread, the one whose standard error opens
  `kestrike-reconciler: the version text:` among them: standard output refused the text, and the format lines can be
  absent or cut short. A file that answers `unknown command` at exit 2 is of a build earlier than `--version`: its schema
  is the one that its running-file record names (the entry below), and without that record it is unread. The status
  contract of a checkout is no read of the schema an executable seals. A build of this revision seals schema 13, so the
  evaluator takes its reader for 13 ahead of the first reconciler that seals it. From schema 13 on a label joins a table of the status under a new schema alone. A passing comparison of format sets, a
  `status_schema=` line and a fresh status document of the unit show no reader. Beside this check the install holds the file's report read range against the report schemas the zone's hosts seal: a schema outside it leaves those hosts unread from the loop's first tick (the `report-schema` row of [RB-route-deploy](RB-route-deploy.md)). The range is a row of the executable's declared set, which the file's word `kestrike-reconciler format-set` prints, as the Action states. A build that holds the word `report` prints the same range on the line `family=Report reads=N-M` of its `--version`, and an earlier build's `--version` prints no report line. A range that is read and leaves out a schema that a zone host seals withholds the install, as a missing reader does; a range that cannot be read is recorded as unread with the install, which then rests on the reader check alone. The read of the evaluator's readers:
  `TBD - BLOCKS EXECUTION`.
  **Status reader entry:** an install puts no file at the path a unit starts whose sealed status no evaluator reads. Each install of a reconciler executable at that path takes this entry: the install of
  the service on a host, an upgrade and a rollback of its executable. The one exception is the put-back that completes a failed upgrade or rollback, which the restart paragraph below states. No record of an earlier entry, of an earlier take of this step or of an earlier run exempts an install, since a reader can have been
  retired since. `{oncall}` takes the entry on `{reconciler_host}` and `{approver}` checks its record. The entry holds no start: a start behind a stop, a failure or a boot runs the file that stands at the
  unit's path and takes no reader check.
  What is read: one staged file, by its SHA-256 first and then by the schema it seals. `unit` is the path that `systemctl show -p ExecStart kestrike-reconciler` prints as `path=`, `staged` and `kept` are
  two names in the directory of that path that no entry holds, and each of the three is set as one shell-quoted word. `namei -l -- "$unit"` shows that directory and each directory above it owned by root
  and writable by no group and no other user, or the entry fails. On a host whose service manager holds no unit of that name, as ahead of the service's first install, the reply holds no `ExecStart=` line and names no path: [the reconciler guide](../../agents/reconciler.md#deployment) puts the unit file in place and has the manager read it ahead of this entry, so the entry begins behind a reply that holds a `path=`. Where no file stands at that path yet, `namei` lists the directories and exits 1 with `No such file or directory` on the path's last name: the directories' lines are the reading, and that exit fails no entry. Root makes the staged file as a fresh copy of the executable to be installed, `FILE`: `install -m 0755 -T -- FILE "$staged"` puts a new
  file of root's under that name, also where a file or a link took the name since. Ahead of its first digest the entry reads the staged entry itself: `LC_ALL=C stat -c '%F %U %a %h' -- "$staged"` prints
  `regular file root 755 1`, a regular file that root owns, that no group and no other user can write and that has one hard link. A symbolic link, another owner, a group or other write bit or a second
  hard link fails the entry. Then read `sha256sum -- "$staged"`, run `"$staged" --version` as a user other than root, and read `sha256sum -- "$staged"` once more: the two digests are equal, or the entry
  fails. The answer of `--version` gives the schema as the paragraph above states, and an unread schema fails the entry. A run that ends at status 126 with the line `<name>: refused: this host's CPU lacks ...` on standard error, where `<name>` is the staged file's name, is the CPU check's refusal of that file on this host ([the reconciler guide](../../agents/reconciler.md#exit-codes)): it prints nothing on standard output, so the schema is unread and the entry fails, and the remedy is another host or another build, as that guide states. Every digest of this entry stands behind a read of its name's own type, which follows no link: `sha256sum -- "$unit"`, `sha256sum -- "$staged"` and `sha256sum -- "$kept"` are each read as `t=$(LC_ALL=C stat -c '%F' -- "$name") && printf '%s\n' "$t" && [ "$t" = 'regular file' ] && sha256sum -- "$name"`, with `name` set to that name. The command prints the type of the entry at the name, and a digest only behind `regular file`. A name that prints another type, or none, has no digest, and where this entry asks for that digest the read has failed.
  The install that a passed or a waived check admits places the staged file alone, and on an open gate only behind the passed comparisons of its declared set that this entry states below. Read `sha256sum -- "$staged"` once more, which prints the recorded digest or the entry fails. Ahead of the link the entry takes the unit's lock as [RB-store-degraded step R1](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) states its rule, and keeps it until the install is recorded as passed or the put-back is synced and read back. Each install, upgrade and rollback at the path takes that lock. Where the lock is not taken, the listing of [that step's Action](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) finds its holder, and an entry that is taken up again ends a shell of its own that was lost and still holds the lock as that step's Retry or reconcile ends one. The lock is advisory: it excludes the installs that take it, and a writer that places a file at the path without it is found by the digest reads below. A hold of that step that stands gates the restart below and no install, which starts nothing. Where a file stands at the
  unit's path, `ln -T -- "$unit" "$kept"` keeps it under the second name, `sha256sum -- "$kept"` reads the replaced file's digest, and `sync -- "$(dirname -- "$unit")"` syncs the directory so that the kept name stands. An entry that is taken up again behind that link, with the rename not made, takes the unit's lock again and makes no second link, since `ln` exits 1 with `File exists` on a name that stands. It reads the staged file and the standing link by one command that follows no symbolic link and prints what it read ahead of its word: `t=$(LC_ALL=C stat -c '%F %U %a %h' -- "$staged") && printf '%s\n' "$t" && [ "$t" = 'regular file root 755 1' ] && d=$(sha256sum -- "$staged") && u=$(LC_ALL=C stat -c '%F %d:%i' -- "$unit") && k=$(LC_ALL=C stat -c '%F %d:%i' -- "$kept") && printf '%s\n' "$d" "$u" "$k" && [ "$u" = "$k" ] && [ "${u#regular file }" != "$u" ] && echo resumed`. Its first line is the staged entry's own, and behind a line that reads `regular file root 755 1`, and behind no other, its second is the staged file's digest, which equals the recorded one or the entry fails, and its third and fourth the type, the device and the inode of the entry at the unit's path and of the entry at the kept name. A read that fails prints no line. `resumed` prints only where the staged entry is a regular file of root's with one hard link and the last two lines are equal and open with `regular file`: both names are hard links of one regular file, the kept name stands from the take that was cut, and the entry reuses it and goes on from the read of its digest. The standing link stands in for the `ln` alone. Ahead of the rename the entry takes the reader check or its waiver again, against the invocation that runs now, and on an open gate the comparisons of the staged file's declared set again: the cut take's record of them admits no rename, and where one of them fails or cannot be read, the entry fails ahead of the rename. Without `resumed` on a kept name that stands, a read failed, the kept name is a symbolic link or it holds another file than the path does: the entry makes no rename and removes nothing, and it is read as a cut entry below where its record names the kept name, or fails to `{escalation_owner}` with the lines the command printed and the SHA-256 of both names where the record names none. A unit's path that is a symbolic link fails the entry at the kept name's digest: the kept name then keeps the link and not the file it names, and the read prints `symbolic link` and no digest. Ahead of the rename the entry's record names the kept name and that digest, or states that no file stood at the unit's path, so that a second person can finish an entry that was cut; where the link, that read, that sync or the record's write fails, the entry fails ahead of the rename. Under the unit's lock and ahead of the rename the entry also takes `systemctl show -p ActiveState -p InvocationID kestrike-reconciler` and writes the reply into its record, anew where it is taken up again: behind a put-back or a removal the last such reply shows how the unit stood ahead of the rename. `sync -- "$staged"` syncs the staged file, `mv -T -- "$staged" "$unit"` renames it onto the unit's path, and
  `sync -- "$(dirname -- "$unit")"` syncs the directory behind the rename. Ahead of any start, read the file at the unit's path as the staged file was read: the same `stat` command on `"$unit"` prints
  `regular file root 755 1`, and `sha256sum -- "$unit"` prints the recorded digest. The install is recorded as passed only where each sync exits 0 and both of those reads hold. The kept name stays until the restart below closes the record, and each ending of the entry removes it or names it in the record as left in place.
  An entry that fails ahead of the rename, a failed sync of the staged file among them, makes no rename and removes the staged file, `rm -- "$staged"`, and the kept name where it
  made one; an entry taken up again that read no `resumed` removes nothing, as stated above. Where the directory's sync fails or the `stat` line differs, and `sha256sum -- "$unit"` prints the recorded digest, take the file out again: `k=$(LC_ALL=C stat -c '%F %d:%i' -- "$kept") && printf '%s\n' "$k" && [ "${k#regular file }" != "$k" ] && d=$(sha256sum -- "$kept") && printf '%s\n' "$d" && { s=$(LC_ALL=C stat -c '%F %d:%i' -- "$staged" 2>&1); x=$?; printf '%s\n' "$s"; if [ "$x" -eq 0 ]; then [ "$s" = "$k" ] && rm -- "$staged"; else [ "${s%: No such file or directory}" != "$s" ]; fi; } && ln -T -- "$kept" "$staged" && echo linked` prints the type, the device and the inode of the kept entry itself and, only for a regular file, its digest, which is the replaced file's recorded one. Then it prints what stands at the staged name and acts on it. A staged name whose line equals the kept entry's is a hard link of the kept name, which a put-back that was cut behind its link left: the command removes it and makes the link anew. A staged name that is absent, where the `stat` printed `No such file or directory`, gets the link. A staged name that is anything else, or that did not read, stops the step: the command removes nothing, makes no link and prints no `linked`, and the entry escalates to `{escalation_owner}` with the lines it printed. So `linked` shows that the replaced file has the staged name once more. Where it printed another digest, make no rename: remove the staged name, keep the kept name and escalate to `{escalation_owner}` with both lines. Behind the recorded digest `mv -T -- "$staged" "$unit"` puts it back by that rename, so the kept name still stands behind the move, or `rm -- "$unit"`
  removes the file where the install replaced none, and the directory is synced once more. Behind it read the path back: `sha256sum -- "$unit"` prints the replaced file's recorded digest, or `stat -- "$unit"` exits 1 with `No such file or directory` where the install replaced none. Behind a read-back that holds, and no earlier, `rm -- "$kept"` removes the kept name and the directory is synced. The entry then fails, and its record names each digest read and each command's exit. Where the put-back or the removal, its sync or that read-back fails, the file at the unit's path is unconfirmed: keep the kept name, record the `stat` line and the SHA-256 of what stands at both names, record that nothing was restored, and escalate to `{escalation_owner}`. Whoever finds an entry whose record names a kept name, or states that no file stood at the unit's path, and holds no passed install and no read-back, reads the names against that record first. Read ahead of any act whether a later entry records an install at the same path: where one does, this entry's file is no longer the one that entry placed, whatever digest stands there, so make no put-back and no removal and escalate to `{escalation_owner}` with both entries. Where none does and `sha256sum -- "$unit"` prints the staged file's recorded digest, the rename took effect: make the put-back or the removal, its sync and its read-back. Where it prints the replaced file's recorded digest, or no file stands at the path of an install that replaced none, the path is as it stood ahead of the entry: make the sync and the read-back alone, and remove a staged name that a cut put-back left. Where `sha256sum -- "$unit"` prints a digest that is neither the staged file's nor the replaced file's recorded one, at the read behind the rename or at a put-back, a writer without the lock placed that file: leave it in place, keep the kept name, make no put-back and no removal, record both digests, fail the entry and escalate to `{escalation_owner}`. Behind a put-back or a removal, read which file the unit's process runs, as the running-file record below reads it: the `running` line of `kestrike-reconciler running-file`, which holds a digest only between two equal replies of the service manager that read an active unit. The unit restarts itself 75 s behind each exit but 2, 3, 4 and 126 (`RestartSec=75`), so a start can fall between the rename and the put-back. A digest of the file taken out shows such a start: record that run, and bring the unit to the file put back by the stop, the read of the exit status and the start that the restart's paragraph below states for a put-back, under the unit's lock and behind the read of its holds. Where that run stands and no file was put back, start nothing and escalate to `{escalation_owner}`. A running digest that is unread goes by the cause on its line. Behind `cause=ActiveState=inactive` or `cause=ActiveState=failed` the unit runs no main process: take `systemctl show -p ActiveState -p ExecMainStatus -p InvocationID kestrike-reconciler` and record the line and the reply. Where the reply's `ActiveState` and `InvocationID` lines equal those of the last reply that the entry recorded ahead of the rename, the unit stood so ahead of the rename: its state asks no escalation of its own, and the failed entry escalates as the Deviation states. In every other case, another `ActiveState` or another `InvocationID` ahead of the rename and a record that holds no such reply among them, a start between the rename and the put-back can have left the unit stopped, and nothing starts it again: start nothing and escalate to `{escalation_owner}` with the reply's `ExecMainStatus` and `InvocationID`. Behind another `cause=ActiveState=`, of a unit that starts, stops or reloads, the 75 s ahead of an automatic restart among them, read the word once more when the state has settled, 75 s later at the latest, and record the two lines: a second line that holds a digest or one of those two causes is read as a first one, and one that is still unread with another cause is escalated to `{escalation_owner}`. Behind every other cause, as two replies that differ, a process whose file does not read or a reply with no single line of a property, start nothing and escalate to `{escalation_owner}`.
  When the check is waived: the zone's running invocation prints, on its `status_schema=` line, the schema that the staged file seals.
  [RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service) makes that read, with the unit's state in one reply ahead of the match and one equal reply behind it. The
  install leaves the evaluator as it stands, so a reader that reads the running service's status reads the installed file's, where the installed file's service opens no deploy phase. For one that opens it the
  SHA-256 of the status contract decides, as this entry states above. The equal line shows no reader, and the record claims none: the record reads
  that the check was waived.
  Every other install takes the check: on a stopped unit, a unit that is not `active`, a zone's first install, a running invocation whose line is unread and a line of another schema. The check waits on
  the read of the evaluator's readers, which this step marks as blocking above. Where neither an equal running line nor the evaluator's reader can be had, the install is held and no start is:
  `rm -- "$staged"` removes the staged file, and the unit and the file at its path stay as they stand.
  What a missing reader does: it ends no run and pages no one. Where the evaluator holds no reader of the schema a run seals, it accepts no status of the zone from that run on. At the catalog's windows
  `status-late` fires 20 s and `status-absent` 60 s behind the zone's last accepted status, each at severity `ticket`, and every other row that reads the status stays quiet meanwhile, the pages among
  them, as each row's `missing` member states (`failover/report/alarms.json`). [RB-control-plane step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service) names the reader as the cause,
  and the reconciler keeps running. A zone whose status the evaluator never accepted has no series that the two rows read absent, since a row reads a zone's series from its first accepted status on, so
  there a missing reader fires no row. The two rows fire only for a writer and zone of which the evaluator accepted a status ahead of the silence. At a zone's first start with no reader they stay quiet: their silence shows no
  reader, and this entry's check ahead of the install is the one guard.
  An upgrade or a rollback over a running unit changes no run by its install: the running process runs the replaced file until it ends. `{oncall}` restarts the unit,
  `sudo systemctl restart kestrike-reconciler`, behind the read of the unit's holds that [RB-control-plane](RB-control-plane.md) step 3 makes under the unit's lock ahead of each start and behind the `verdict` run that
  [the reconciler guide](../../agents/reconciler.md#deployment) states, behind a read of `sha256sum -- "$unit"` under that lock, which prints the recorded digest, and reads the new run's `status_schema=` line as RB-control-plane step 1 reads it. Ahead of that restart, make the reads that [RB-control-plane](RB-control-plane.md#step-3-restart-a-stopped-service) step 3 makes ahead of the restart of a running unit, of a wave at work with its `gate.unreleased` and of a second reconciler of the zone, and the read of `zones.owners_ended` ([what the code does](RB-control-plane.md#what-the-code-does)). A planned restart waits while that reads above 0, and while `gate.unreleased` does it waits for the word of the wave's owner, since the new run's gate holds no record of the wave ([RB-wave](RB-wave.md) step 5). Another digest at that read shows a file that another writer placed: restart nothing, record both digests and escalate to `{escalation_owner}`. A line that reads the recorded schema closes the
  record, and `rm -- "$kept"` then removes the kept name. A line that is not read while the restart's invocation still runs is recorded as unread with the kept name left in place, and is no failed start. Where the new run has ended ahead of its line, the unit reading `failed` or `activating (auto-restart)` or its `InvocationID` no longer the restart's, the entry completes as failed by a put-back under the unit's lock, on three conditions: no later entry records an install at the same path, by the read that the paragraph on a cut entry above states, since the lock was released between the install and the restart, and a later entry that installed the same bytes and restarted the unit changes the `InvocationID` as well; `sha256sum -- "$unit"` prints the staged file's recorded digest; and the digest recorded for the kept name equals the digest of the running-file record taken ahead of the install. Ahead of the put-back, read the ended run's exit status and the program's line ahead of it, as [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) reads them from the unit's state and the journal, and record the exit status and, of the line, what that step lets a record carry: for a `configuration file: ...` line that it withholds, the opening words `configuration file:` and the label `diagnostic withheld` alone, with the line itself handled as that step rules. The stop below replaces both in the unit's state. Then the put-back is made as the install's paragraph makes it, by its guarded second link and its rename, with its sync and its read-back, which prints that record's digest, and the kept name is removed behind that read. The put-back is made whatever the exit status reads. No start follows it on the exit status read ahead of it: the unit restarts itself 75 s behind an exit 1, and the run that such a restart started can end by exit 3 behind that read. Ahead of the stop the entry's record states that a start of the unit is owed, and that statement stays in the record until the record names the start that ran, with its time, or the case below that refused it, with what was read. So `{oncall}` first stops the unit, `sudo systemctl stop kestrike-reconciler`, which ends a run that an automatic restart started from the file taken out and cancels a restart that waits, and no run then ends behind the next read. Five cases start nothing. A hold that stands, at the read of the unit's holds under its lock: the command below is not run, and the hold's lines go to `{escalation_owner}` as RB-control-plane step 3 states for a hold that stands. Exit 3, a run that withdrew its store client: the put-back is all this entry makes for it, and the unit goes to that step's branch for exit 3, which starts nothing on `Regression`, `Checkpoint` or `Namespace`. An exit status that is unread: escalate to `{escalation_owner}`. A unit that reads neither `inactive` nor `failed` behind the stop, which a start that took no lock reached: escalate to `{escalation_owner}` with the reply. A failed rollback away from a build that was ruled out: the put-back returned that build and a start runs it again, so escalate to `{escalation_owner}`, who rules which file runs. In every other case the unit is started, and one command, under the unit's lock, reads the unit's state and the exit status from one reply, prints the reply and makes the start: `r=$(systemctl show -p ActiveState -p ExecMainStatus -p InvocationID kestrike-reconciler) && printf '%s\n' "$r" && printf '%s\n' "$r" | awk -F= '$1 == "ActiveState" && ($2 == "inactive" || $2 == "failed") { a = 1 } $1 == "ExecMainStatus" && $2 ~ /^[0-9]+$/ && $2 != "3" { e = 1 } $1 == "InvocationID" && $2 != "" { i = 1 } END { exit !(a && e && i) }' && sudo systemctl start kestrike-reconciler`. The reply holds the unit's state, the exit status that the service manager kept of the last run that ended and that run's `InvocationID`, and the command issues the start only where the reply reads `ActiveState=inactive` or `ActiveState=failed`, a status that is a number other than 3 and an `InvocationID`: the read of the exit status and the start stand behind a unit that reads inactive under the lock. A line `ExecMainStatus=3` is the second case. No reply, or an empty `InvocationID=`, which a unit shows of which the manager kept nothing, is the third, and another `ActiveState` the fourth. A printed reply that fits none of those three cases passed the `awk`, so an exit above 0 behind it is the start command's own: where the start command itself exits above 0, or has not returned at 300 s, start nothing further, record what it printed with the journal read, and escalate to `{escalation_owner}`, as the start rule of RB-control-plane step 3 states, and that outcome closes the statement that a start is owed. The unit's automatic restart follows no exit 3, so an exit 3 of any run since this entry's restart is the last run's. This put-back completes the failed entry and takes no reader check: it returns only the file that this entry replaced and that the zone's running invocation ran immediately ahead of the install. It returns the file and promises no run of it, since a fault in the configuration or the state directory stops either file. Where a condition fails, or the put-back, its sync or its read fails, leave both names, record them and escalate to `{escalation_owner}`. A first install holds no kept name and has no put-back, and a later rollback to the replaced file takes this entry. While the kept name stands, the kept file is an executable the deployment can still start under the retirement rule below. A line of another schema shows a run of another file than the record names: take that run's running-file record, record both schemas and
  escalate to `{escalation_owner}`. That line holds no start and stops no run.
  The replaced file gets its record ahead of the install, so that a way back stands: the running-file record. It is the digest of the file that the unit's main process executes at the word's read, the SHA-256 of the `running` line that
  `kestrike-reconciler running-file` prints, run as `{reconciler_user}` or as root, with the `InvocationID` of that line, with the path of each kept copy, which the run names with `--kept`, beside the copy's `can-start` line,
  and with that invocation's `status_schema=` line, which is still read from the unit's journal, since the word prints no schema. The word prints the digest and the `InvocationID` only between two equal replies of the service manager that read `ActiveState=active`, a `MainPID` above 0 and an `InvocationID`, so the line binds the file that process executed at the read to the run. The record is taken at the word's exit 0, and also at its exit 1 where the `running` line holds a digest and standard output holds the `running` line, the unit's line and one line for each kept path the run named, each ended by a newline: a line that reads `unread` goes into the record as it reads. A write that standard output refused ends 1 as well and can leave a first part of the lines, so where a line is missing or cut, run the word again. For a unit whose main process is the program itself, as the shipped unit's is, it shows that the file
  ran in the zone and what it seals. It shows no reader and exempts no install but the put-back above that completes a failed entry: a later rollback to the file it names takes this entry, with the record's schema for a file that answers `--version` with
  `unknown command`. Where the `running` line reads `unread`, as it does with the system's error for its cause where the read of `/proc/PID/exe` is refused, record the line and that the running file's digest is unread, and take no running-file record; a replaced file of a build
  earlier than `--version` is then no rollback target under this entry, and the record says so. [RB-control-plane](RB-control-plane.md) step 3, [RB-census](RB-census.md) step 3 and the rollback of
  [RB-store-degraded](RB-store-degraded.md) step R1 take the same record behind a start they issue, where no running-file record of the zone names the SHA-256 of the file at the unit's path, with this
  paragraph's access, its evidence and its unread outcome.
  Ahead of an install that replaces a file that runs, keep that file at a path that no unit starts, under the digest of its running-file record: the install removes the file's name, and the process holds the file only until it ends. Copy it from `/proc/PID/exe`, with the unit's `MainPID` for `PID`, go on only where `sha256sum` of the copy prints that digest, and keep a copy of the installed unit file beside it. Write the copy's path into the running-file record: each later run of `kestrike-reconciler running-file` names it with `--kept`, and the copy's `can-start` line then holds the digest of the copy as it stands. The kept name of this entry is no such copy: each ending of the entry removes it or names it in the record as left in place. Ahead of that install, read where each input of `{config}` stands, by the read of the three paths that [the reconciler guide](../../agents/reconciler.md#deployment) gives: the start of a build that holds that guide's rule for the state directory refuses, with exit 2, an input that stands there, the unit does not start again behind exit 2, and where the read prints other than six `outside` lines the file is not installed; an `inside` line does not hold the return of a kept file that started with that input where it stands.
  The entry makes the reader check on a closed gate and on an open one. On an open gate it also makes, ahead of the rename and also where the reader check is waived, this step's comparisons of the staged executable's declared set with the release's target and with the builds of the zone's hosts. A comparison that fails or cannot be read holds the install alone: `rm -- "$staged"` removes the staged file, the file at the unit's path stays, and no start is held. A set that a comparison needs and that cannot be read holds an open-gate install in that way; the reads this step still marks as blocking above are among them. An equal status schema and a waived reader check waive neither comparison. On a closed gate the entry makes the reader check alone.
  The entry makes no read of the stored shard records against the executable's shard record read range, and its record says so: that read holds no install and no start. On an open gate the per-release entry makes the comparisons again, and that read, ahead of the next send,
  `Resume` or move of a host outside the gate, where the acting step reads the shard records under its hold: an installed file is a reconciler executable the deployment can start, and its change takes
  that entry's deployment checks again. Until then the service that surveys decodes the shard records under its own range, and a record outside it leaves its shard `Unobserved` with a `Codec` error, or
  withdraws the store client where the record stands at or below its mark ([the reconciler guide](../../agents/reconciler.md#status-output)).
  A passed check and a waived one cover the reader alone. The schema names the status contract's layout and not the alarm rows: two builds of one schema can carry two alarm catalogs, and the entry reads
  no catalog at an equal schema. Where the executable's build carries another `failover/report/alarms.json` than the evaluator applies, the evaluator's catalog is its owner's change, and the entry's
  record names the catalog of the executable's build by that file's SHA-256 at the build's revision, or states that it was not read. The entry grants no activation approval and lifts no other step's
  block.
  A reader that this check shows stays under the retirement rule that [the sealed status's schema](../../agents/reconciler.md#the-sealed-statuss-schema) states, with its three conditions: on the processes
  that run, on the executables a zone's deployment can start, and on the statuses sealed and not yet read. The removal of an executable from a zone's deployment, a retained rollback executable among them,
  retires no reader by itself: record with it the schema the zone's running service seals and the schema of each executable the deployment can still start, read as this entry reads them, for each zone
  whose statuses the evaluator reads with that reader. That record is evidence of the first two conditions alone, and an unread schema in it retires no reader. The third condition waits on the reads of
  the collector's queue and of the evaluator's acceptance, which [RB-rollback](RB-rollback.md#what-the-code-does) marks as blocking: until those reads exist the evaluator's owner retires no reader.
  An artifact built while the status was a family declares a row for it, the family `Status` of
  that build's table, and a set that this revision's gate takes holds no such row. Leave that one row out of
  the comparison of a listed set with its artifact and record its read range and its write range in the format
  comparison record beside the result. Step 11 takes six rows out of the exact comparison: the status row, which it leaves out, `Family::CheckpointUnit` of an artifact built before that family, which it compares under the form-0 rule above, `Family::TakeoverFence` and `Family::WaveGrade` of an artifact built before those two, which it compares under the rule of the two appended lines above, and `Family::SuffixRun` of an artifact built before that family, which it compares under the rule of its one appended line above; the first two of these rules hold only where neither build of the comparison declares `Family::GenerationWait`. The sixth is `Family::SuffixBound` of an artifact built before that family, which it compares under the rule of its appended line above. Compare every family but those six exactly, each row the artifact declares with the listed set's row of the same family. A family other than those six that only
  one of the two holds fails the comparison.
  Confirm too that every process of the host that reads or writes a format family, the report-sealing process and
  each owner process its supervisor starts after a restart or after a replacement of the executable on disk among
  them, runs the reference build or a listed build whose declared set equals the reference build's in every
  family at that acceptance, and, from it on, until the gate accepts a `Start` or a `Rollback` of another
  release, runs the release's target, or the build it ran then where the deployment
  evidence shows that the two pass that comparison (`rollout::compatible`). An
  entry is one 32-byte digest with one format set, and the artifact's declaration is the `FormatSet::current`
  compiled into the build with that digest, not the set of the checkout the person reads. A declared range is the build's statement and no test of its reader: `rollout::compatible` and the gate read the ranges and no stored record, so they pass a build that declares a read range its reader does not keep, and the first retained record that the named reader has to decode shows it. The read of a build's declared set: `kestrike-inspect format-set`, run from that build with no further argument. It prints the line `format-set=1`, the line `executable-sha256=` with the SHA-256 of the file the kernel started, which is the `kestrike-inspect` file where the program is started by that file's path, and one line for each family with the read range and the write range its build declares, each bound in decimal, so the recovery block versions `0x8004` and `0x8005` print as 32772 and 32773; it exits 0 where it printed the set whole and 2 otherwise. Started so, that digest names the `kestrike-inspect` file and no other executable of the build. The rows are the `FormatSet::current` compiled into that file, so they stand for the executable that seals a host's report only where a record of the build names both files, each by its SHA-256, as outputs of one build of one source tree: the read of that record is the binding read below. The tool `bash scripts/tool.sh build-record write --directory DIRECTORY` makes one release build of a checkout's commit and writes such a record of it, `DIRECTORY/build-record`: each of its seven outputs by the SHA-256 the tool computed over the file, the commit, and the set each output printed under that digest, with the inspector's print for the owner's file, which prints none. `kestrike-inspect formats built --record RECORD --laid FILE --printed FILE`, with one `--laid` for each laid file and one `--printed` for each captured print, computes the SHA-256 of each laid file, holds it to the record's output of the file's last name and holds each capture to the record's set of its digest: exit 0 only where every output has an equal laid file and every capture given is equal, exit 1 for another verdict, exit 2 and no line for a record it refuses. An answer that does not open with the line `build-record-sha256=` is no verdict, the version answer that `--version` or `-V` among the arguments takes among them. A build earlier than the word `format-set` answers it with `unknown argument format-set` at exit 2: the word reads no such build's set, and no other build's `kestrike-inspect` prints it. `kestrike-inspect format-compare --present PRESENT --target TARGET [--command start|rollback]` reads two printed sets, each row by its family's name, and answers as `rollout::compatible` does for the command named, for a `Start` where none is named, with the set of the file PRESENT as the present build and the set of the file TARGET as the target: exit 0 with the one line `compatible`; exit 1 with the one line `incompatible refusal=PresentReads(FAMILY)` or the one line `incompatible refusal=TargetReads(FAMILY)`, where FAMILY is the name of the first family that fails; exit 2 and no verdict for a file it refuses, one of another form and one that does not name each family of its own build once among them. Every other output is no verdict, the version answer that `--version` or `-V` among the arguments takes among them. The line of exit 1 names one family and one direction: a pair that fails can fail in further families and in the other direction, which the word does not print. The read of a
  release's listed sets, the read of the declared set of a build whose program answers no word `format-set`, an
  owner build that is no lab build and an artifact built before the word among them, and the read that binds the
  digest an entry names to the build whose program printed a set: `TBD - BLOCKS EXECUTION` (no command of this
  repository reads a release descriptor, and none writes one, and this repository holds no record that binds the
  two digests but the build record that `build-record write` writes of its own build's outputs, of which no run on a deployment is recorded); the artifacts this Action compares under its status row and its form-0 rule are built before the
  word.
  No code of this repository compares a listed set with an
  artifact but `kestrike-inspect formats compare`, which holds a file of listed sets to a file of the sets that builds printed. The other programs of a build answer the word `format-set` as its `kestrike-inspect` does, each under the SHA-256 of the file the kernel started, which is the program's own file where the program is started by its path: `kestrike-bind format-set`,
  `kestrike-client format-set`, `env -i {soak_executable} format-set`, `kestrike-reconciler format-set` and `kestrike-record format-set` each print the line `format-set=1`, the line
  `executable-sha256=` with the SHA-256 of the file the kernel started and the rows of the set that build declares, as the sentence on the reconciler's word
  above states the set, to a user who may read and execute that executable, on a host that shows the kernel's
  process files at `/proc`, with no privilege and no other file, and each exits 0 where it printed the set whole: any other end, by a status or by a signal, gives no set to record, and 2 is the word's own refusal and its own failure to read its executable, with no set, or to write the set. Start each program by the path of its executable: a start through another program that loads it, the ELF loader's name among them, prints that program's digest, and this step's check of a capture's `executable-sha256` line against the digest of its artifact rejects a capture made so. Start `kestrike-soak` with the word in that guarded form alone,
  under an empty environment, which holds neither `KESTRIKE_MAPPINGS` nor `KESTRIKE_DEVICE_ACCEPTANCE`: an executable of it
  built before the program read its command line reads no argument and runs the mode its environment selects, a soak run where the
  environment names its mappings file, and one built behind that change and before the word refuses `format-set` with status 2 and prints nothing, so its declared set is read as that of a build whose program answers no such word. The
  owner's program answers the word in a lab build alone (`kestrike-owner format-set`, behind its lab line): a default
  build of it exits 2 for every invocation and prints its refusal alone where its standard error takes the line: it sets the three write signals ignored ahead of the line, so where its standard error refuses the write, as a file at its size limit does, the status is 2, standard output stays empty and no complete line is owed, the stream holding none of it or a prefix of it, and a pipe that takes no write holds it. `kestrike-inspect formats listed`, given one file of sets,
  the text the word `format-set` writes, prints each entry of it, and
  `kestrike-inspect formats compare`, given a listed file and then a printed file, holds each listed entry of a printed set's
  digest to that set, family by family, over each family that `Family::ALL` names and any family
  either names beyond them, in the read range and in the write range, a family that one side alone holds being a
  difference, and a family that `Family::ALL` names and neither holds being one as well. It prints `equal`, `absent` where the listed file holds no entry of the digest, or `differs` with
  the first family that differs and the side that holds it, `neither` where neither holds the family, and exits 0 for `equal`, 1 for `absent` or
  `differs`, and 2 for a file it cannot read, a file of more than 8,390,656 bytes among them, the bound in bytes of each file the two words read, or one that holds a line that is no line of an entry in its place, a family twice
  in one entry or a range that runs high to low. It gives a verdict for each set of the printed file alone: a
  listed entry whose digest no set of the printed file states gets no line, and exit 0 says nothing of it.
  `equal` shows neither that the listed file holds the release's whole list nor where either file came from, and it
  says nothing of compatibility. Equality of each listed set with its artifact's comes first; the gate's rule over
  two sets is `kestrike-inspect format-compare`, a separate result
  that never stands for equality and whose status binds the result to no digest: hold the `executable-sha256` line of each file to
  the digest compared. A printed file counts only as the output of the word `format-set` that this step ran from the executable of that digest, with exit status 0: the digest is of the executable alone and holds no row of a saved set to what the build wrote. Each comparison, by either word, is made over fresh captures, taken for that comparison alone, whose bytes and whose names stay unchanged from the successful run of the word that printed each and from the identity checks, each capture's `executable-sha256` line held to the digest of its artifact, until the comparing process has returned and the copy of each capture stands in the evidence: a name that a second collection writes again between a check and the comparison's read gives the comparison another build's set under a name already checked, a check made behind the comparison leaves the same gap, and a capture written again ahead of its copy puts another set into the evidence than the one compared. Where that cannot be established, record no verdict. A comparison that [RB-rollback](RB-rollback.md) step 1 makes is held to this rule.
  The two words open the files they are given for reading alone and open no file for writing; direct their standard output and their standard error away from those files, since an output that appends to an input changes it. Status 2 of each of the two is no result, a report that could not be written among its causes, and the line on standard error names the cause. No code of this
  repository writes a release's listed sets into a file of sets, so a `compare` over such a file counts for
  this step only beside the read that shows the file holds the descriptor's list. The gate's start takes the listed sets as given: `Release::formats` returns the one set the
  release lists for a digest, and none where it lists none or two unequal sets, and `Gate::start` refuses `digest` or `incompatible` on those sets and on the set of
  the build that runs it, which it compares with the target's first (`own_build` in `failover/rollout/gate.rs`). [RB-wave](RB-wave.md) and
  [RB-rollback](RB-rollback.md) each require the format comparison record in steps 1 and 2 for every release
  they check for a send, including the first after activation. [RB-rollback](RB-rollback.md) step 1 compares the earlier
  artifact's declared set with the set of each digest a fresh host of the zone reports (`rollout::compatible`).
  The binding of a digest to its set is made by the release pipeline or by the controller that builds the
  descriptor, and this repository holds neither: its tool `build-record write` binds the outputs of a build it made to their digests and their prints, and binds no entry of a release's list to a build. So an entry whose version ranges pass the gate's checks can describe a build other
  than the one its digest names, while recovery on a device reads the formats that its own binary holds.
  The format comparison record holds for the release id, its target digest and the whole format list. The
  deployment evidence holds for the directory versions, each host's reported digest, the deployment
  revision, the reconciler service's build and the change's code that this step read, and it lists how each
  listed host's processes are bound to their builds: the build each process that reads or writes a format
  family runs and each build its supervisor would start there. A change of the release id, its target
  digest, the format list, a directory version, a reported digest, the deployment revision, the reconciler service's build and each reconciler executable its deployment can start, the change's code or a process binding before step 13 is signed takes this step again,
  and step 13 decides on the new records;
  an entry whose digest and set are unchanged keeps
  its comparison with its artifact, and a digest a zone host may still report keeps its comparison with the
  target only where its entry, the target digest and the target's set are unchanged. A retired host's entry is held to its names at that signature and at each later use, as the retired-host evidence rule above states. At the signature of step 13, `{approver}`
  confirms from current launch evidence, the read of each listed host's launch record made again then, that each
  recorded binding still holds and that no process that reads or writes a format family runs on a listed host
  beyond those the deployment evidence lists: a changed binding or a process beyond those takes this step again, also
  where every version and revision this step read is unchanged, and a binding that cannot be shown blocks the
  signature. A binding that moved to the target of the release the format comparison record names, with that release's wave, still holds: this Action admits that target for a process from the gate's acceptance on. The build each zone's reconciler service runs is one of the recorded bindings: `{approver}` reads it
  again at the signature, beside the launch records, a changed build takes this step again, and a build that
  cannot be read blocks the signature. The two records
  cover the first send and each resend of the release they name, by a `Start`
  ([RB-wave](RB-wave.md) step 2) or a `Rollback` ([RB-rollback](RB-rollback.md) step 2), after the decision as
  before it, and no other release. The proof that the release id, target digest and format list each such send
  carries, and the deployment revision, the listed hosts, their reported digests, their processes' builds,
  the build each supervisor would start, the reconciler service's build and each reconciler executable its deployment can start at that send, are the ones this step read: `TBD - BLOCKS EXECUTION` (the
  authorization names the target digest alone,
  `Authorization` in `failover/rollout/gate.rs`, and a gate binds a release id to its whole descriptor only while
  that release is installed). A release whose every entry matches lifts no other step's block.

  **Per-release entry on an open gate:** before a send, `{oncall}` takes this step's Target proof, Action and
  Evidence for an unrecorded planned, replacement or rollback release, including one re-identified after an
  authorization refusal. `{approver}` checks the evidence. The entry serves a `Resume` of an installed release
  (RB-wave step 6, RB-rollback step 3) and a move of a host outside the gate (RB-wave step 3, RB-rollback
  step 3) as it serves a send: each of them takes this entry's checks for the installed release ahead of the
  act.
  If no activation change is proposed, read the code that builds the report identity in the source revision
  of each deployed build that seals a host report. The read that binds a deployed build's digest to its
  source revision: `TBD - BLOCKS EXECUTION`. A build record names the commit of the build that `bash scripts/tool.sh build-record write` made, with the SHA-256 of each output, and `kestrike-inspect formats built` holds a laid file to that record; the read stays blocked until a run of both on a deployment is recorded.
  A new release id, target digest or whole format list needs
  its own format comparison record. Reuse an entry's artifact comparison only when both the digest and listed
  set are unchanged.
  When the deployment revision, listed hosts, reported digests, process builds, the build a supervisor would start, the reconciler service's build, a reconciler executable its deployment can start or a build the record lists for a host in mixed builds change, repeat the deployment and compatibility checks, the
  reconciler's comparison among them, before the send, the `Resume` or the move. The check of the retired-host evidence rule above is one of those checks, and a mismatch it finds fails the entry, whose retake reads that host again. Deployment evidence counts for a host in mixed builds only where it holds that comparison of each
  build the record lists for that host with
  the target and with the reconciler service's build; evidence that holds no such comparison is taken again before the act.
  Part-way through a wave a host can run the
  target in one process and an earlier build in another. A send of the descriptor that the controller's
  evidence shows the gate installed, equal to it in every field, also where a reopened or rebuilt gate holds
  no wave of it, as
  a renewal of its authorization, a `Start` for a later color or a resend, and a `Resume` or a move of a host
  outside the gate under that descriptor set no new reference build: the
  acceptance that installed the release set each host's. That evidence is `TBD - BLOCKS EXECUTION`: the gate's
  action rows name a release id and a target digest and show no descriptor.
  The repeated checks admit such a host where each process that reads or writes a format family runs the
  release's target or the build the deployment evidence shows it ran at that acceptance, which is the
  reference build, a listed build with an equal set or, behind a first rollback installation admitted as
  below, a build that admission recorded, and the deployment evidence shows that build compatible, by that
  comparison, with the target and with the reconciler service's build.
  A supervisor bound to that earlier
  build passes only for a process the wave has not restarted; for an owner the wave restarted, the supervisor
  starts the target.
  A restarted owner found on a build other than the release's target fails the check: the pending act is withheld, and the
  installed wave is stopped as the step that asked for the entry states. At a send (RB-wave step 2,
  RB-rollback step 2) and ahead of a move of a host outside the gate (RB-wave step 3, RB-rollback step 3)
  that stop is by [RB-emergency-stop](RB-emergency-stop.md), also where the wave reads `Done`; ahead of a
  `Resume` (RB-wave step 6, RB-rollback step 3) the halt stays latched. A process or a supervisor binding
  outside those builds fails the check. A rollback release first accepted part-way through a forward wave is
  a new release at the acceptance that installs it, and it meets that mixed-build state there: on one host
  the report-sealing process and the owner processes can run different builds. The equal-set rule of this
  Action does not judge that acceptance. The entry admits the first installation of such a rollback where
  the release lists a set for the build of every process of the host that reads or writes a format family
  and for each build its supervisor would start, the format comparison record shows each of those sets equal
  to its artifact's declaration, and the deployment evidence shows that each of those builds passes that comparison with every other of them, with the zone's reconciler build and, as a `Rollback` asks it, with the rollback's target (`rollout::compatible`). A supervisor binding passes at that installation by the rule of every later check: it starts the build its process runs then or the rollback's target, and a third build fails the entry also where its set is verified and compatible. The admission is a rollback's alone. A replacement `Start` of another release id first accepted in that state stays under the equal-set rule, which withholds it on a host of unequal builds: the way on is the rollback, and where the rollback fails its entry too, escalate to `{escalation_owner}`. The deployment
  evidence records the build each process ran at that acceptance. From it on each process runs the
  rollback's target or the build it ran then, and the host's reference build is the build its report carried
  at that acceptance. A process whose build has no verified set, and a
  pair of those builds that fails that comparison, fail the entry. The controller's evidence that a restart of the wave starts the target,
  and the read of the executable a restarted owner runs at its new tenure, are
  `TBD - BLOCKS EXECUTION`.
  If a rollout relies on a planned rollback, prepare that rollback's format comparison record before starting the rollout, with a verified set for each build RB-wave step 1 names for it: RB-wave steps 1 and 2 check it, that each of those builds passes that comparison with the rollback's target as a `Rollback` asks it, and the gate's second check on `Link` over a host that owns two shards or more ([RB-wave step 1](RB-wave.md#step-1-check-the-zone-before-the-wave)), ahead of each `Start` the rollback would undo.
  Confirm the actual outgoing
  descriptor and current deployment at each send. **Last deployment check:** the current deployment check
  that counts for a send is the last one, made for the command about to be queued, behind the sending step's
  reads of its two history lists and behind any return to its step 1.
  It counts only with the controller's evidence that the deployment revision, listed hosts, reported
  digests, process builds, the build each supervisor would start, the reconciler service's build, each reconciler executable its deployment can start, the set of retired hosts and each retired host's deployment record, as it checked them, hold through the tick that decides the queued command, apart from a process's move to the
  release's target that the deployment evidence admits: `TBD - BLOCKS EXECUTION`. The `directory_version` and shard list that the step's shard
  record read recorded, and each record it read in a format inside the target's shard record read range, hold
  until the sending step's hold ends, as that step states: `TBD - BLOCKS EXECUTION`.
  Where that evidence cannot be
  shown, withhold the send. The last deployment check makes the check of the retired-host evidence rule above on the records as read again then, for a send, a `Resume` and a move alike. A move of a host outside the gate is no command: its last deployment check is
  made behind the move's list read and its fresh-report reads, and it counts only with the controller's
  evidence that the checked deployment, the set of retired hosts and each retired host's deployment record among it, the `directory_version` and shard list that the move's shard
  record read recorded, and each record it read in a format inside the target's shard record read range, hold
  until the move has ended, apart from the moved host's own move
  to the target: `TBD - BLOCKS EXECUTION`. Where that evidence cannot be shown, the host is not moved. Where the
  unshown evidence is of the shard record read, the installed wave is stopped as well, as RB-wave step 3 and
  RB-rollback step 3 state.
  The reads of the descriptor, of the format comparison record and of the deployment evidence are
  `TBD - BLOCKS EXECUTION`.
  This read-only entry
  grants no activation approval. A change subject to activation still needs the applicable steps and step
  13's signature. The first isolated GD-13 submission takes the format comparison record and the
  deployment evidence even though its between-build compatibility check fails by design; the rehearsal
  governs that send and its refusal. The compatibility failure still blocks production activation.
- **Expected invariant:** the release lists one format set for the target and for each digest a zone host may
  still report, in one entry or in several entries with equal sets, every listed set equals the declared set of
  the artifact with its digest in every family, every process of a host that reads or writes a format family
  runs a build as the action states, and the build with each digest a zone host may still report and
  the release's target pass [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) (`rollout::compatible`), as each zone's reconciler
  service's build does with the release's target, with the build of each
  such digest, with the build of every process a launch record binds and with each build the record lists for a host in mixed builds; and each zone's reconciler build reads the format of every retained shard
  record.
  The release's target reads every version written by each build that ran on a listed host and that the host
  neither reports nor can start, and by each build that ran on a retired host, as the Target proof names one, or, for each family in which it does not, the deployment evidence shows each
  retained item of that family such a build wrote migrated or removed. Where such a build's declared set
  cannot be read, or a retired host's deployment record cannot be read, the deployment evidence shows each
  retained item that the build, or any build of that host, wrote migrated or removed in every
  family. In the `Link` family `rollout::compatible` reads one direction, by the command and the restart order of [RB-wave](RB-wave.md) step 1 and [RB-rollback](RB-rollback.md) step 1, as that comparison states it. For an activation change, no stored shard record names a suffix beside no checkpoint; and for each record of `instance` or `attached` reach the page behind its page count is absent or empty at version 1, its volume's record, read from the store, reads `state: active` and `modification: none` with the last event of one host alone an attach, its owner's, and the acceptance of what an owner that asks to retire leaves is on record.
- **Timeout:** none.
- **Deviation:** the change names no release; a listed host's deployment record cannot be read; a retired
  host's deployment record cannot be read and the deployment evidence does not show each item that a build
  wrote from that host migrated or removed, in every family; or a host on
  which a build that seals a host report has run shows no readable build digest; the change does not show that
  each report-sealing process takes its identity from `BuildIdentity::running` in that process, or that every
  process of a host that reads or writes a format family runs a build as the action states; the executable of a
  digest that the format list names, a host reports or a host can start cannot be obtained, or the SHA-256
  computed over it differs from that digest; an entry is missing for
  the target or for a digest a zone host may still report; a digest is listed more than once with unequal sets;
  the declaration of such a digest's artifact cannot be read; a listed set differs from the artifact's declared set in any
  family, a family that only one of the two holds among them, the status row that the Action leaves out
  and, for an artifact the Action compares at form 0, `Family::CheckpointUnit` at reads and writes of form 0 and, for an artifact built before them, the two rows of `Family::TakeoverFence` and `Family::WaveGrade` and, for one built before it, the row of `Family::SuffixRun` at reads and writes of form 0 excepted;
  or a build with a digest a zone host may still
  report, the build a host's deployment starts on that host to seal its first report among them,
  fails `rollout::compatible` with the release's target; or the reconciler service's
  build or its declared set cannot be read, or that build fails `rollout::compatible` with the release's target, with the build of a digest a zone host may still report, with the build of a process a launch record binds or a supervisor would start or with a build the record lists for a host in mixed builds, an `incompatible` that names `Link`, `GenerationWait` or `SuffixBound` excepted where that build runs as a zone's reconciler alone and the lines that the Action still asks pass (Action); or a retained shard record is stored in a format outside the shard record read range a zone's reconciler build declares, or a shard record or its format cannot be read: the gate stays closed. On an open gate, a per-release entry fails where it meets one of these or needs a read that is `TBD - BLOCKS EXECUTION`, apart from the comparisons with the drill's target that the first isolated GD-13 submission records as failing by design: the entry records why it failed, and RB-wave or RB-rollback withholds the send, the `Resume` or the move of a host
  outside the gate at the step that asked for the entry. The status schema a reconciler executable seals is
  not read as the Action's status reader entry reads it, or that entry does not waive the check and the
  evaluator's reader for that schema is not shown: hold that executable's install until the schema is read
  and, where the check is not waived, the reader is shown. On an open gate, a comparison of the staged executable's declared set with the release's target or with the builds of the zone's hosts fails or cannot be read, the reads this step marks as blocking among them: hold that executable's install, and no start of the file at the unit's path. A wave or a rollback of host builds alone starts no
  reconciler executable and goes on. A status reader entry that fails holds the install and no start: the unit
  stays as it stands where the entry's read of the running file behind a put-back or a removal shows no run of the file taken out, the file at its path stays, is put back and read back, or is recorded as unconfirmed where the put-back, its sync or its read-back fails or was cut, or is another writer's file that the entry leaves in place, as the entry states, and the entry escalates to
  `{escalation_owner}` with its record.
  A build that ran on a listed host, and that the host neither reports nor can start, or a build that ran on a retired host, as the Target proof names one, writes in some family a
  version the release's target does not read, or its declared set cannot be read, and the deployment evidence
  does not show each retained item it wrote migrated or removed, of that family, or of every family where the
  set cannot be read: the gate stays closed, and on an open gate the per-release entry fails. The stops
  above for an executable that cannot be obtained and for a declaration that cannot be read hold for each
  digest the Target proof names, also where a build of that digest ran on a retired host. For a build of this
  paragraph whose digest the Target proof does not name, an unread set stops the
  step only where that evidence is missing for a family. An entry of a retired host that mismatches under the Action's retired-host evidence rule counts as unread: the gate stays closed and `{approver}` does not sign until this step's read of that host is taken again and passes, as the Action bounds that retake; on an open gate the per-release entry fails and is taken again whole, as Retry or reconcile states. For an activation change, a stored shard record reads `checkpoint: none` beside an `ancestry:` above 0, the page behind the page count of a record of `instance` or `attached` reach was written or cannot be read, the volume record of such a shard reads another state, a modification or another attach, or nobody accepts on record what an owner that asks to retire leaves: the gate stays closed for that shard.
- **Retry or reconcile:** none for an activation change. On an open gate, a per-release entry that failed is
  taken again whole before the act that asked for it, and it keeps from the failed entry only an artifact
  comparison whose digest and listed set are unchanged.
- **Rollback or roll-forward:** none for this step's reads and records. A status reader entry whose new run ends ahead of its `status_schema=` line puts the replaced file back from its kept name as the Action's restart paragraph states: that put-back completes the failed entry and takes no reader check.
- **Evidence:** the release id, its target digest and its whole format list as read; each zone's directory
  version and the deployment revision; each listed host with its deployment record, the digest it reports where
  a build that seals a host report has run there, and its reference build; the code that builds each
  report-sealing process's identity, and how each host's processes
  were bound to their builds; for each digest, where its executable was obtained and the SHA-256 computed over
  it, the listed set and the declared set read for that executable, how each was read, and for a set that `format-set` printed the executable that ran the word and the SHA-256 it printed for that executable, and for a build record that was read its SHA-256, the command line of each `kestrike-inspect formats built` run with its exit status and its lines, and where the record was obtained; and for each digest
  a zone host may still report, the comparison of its build's declared set with the target's,
  in each direction that the comparison asks, and its result; the reconciler service's build and each reconciler executable the service's deployment can start, each with its declared set and how it was read, and its
  comparison, in each direction that the comparison asks, with the target's set, with the set of each digest a zone host may still report and with the set of each
  build a launch record binds or a supervisor would start, with each result, for each zone's reconciler; the
  format of each stored shard record as read for the reconciler's check; for a first rollback installation on a host in mixed builds, each build a process
  of the host ran at that acceptance and each comparison the entry made of them, with the reconciler service's
  build among them; and for
  a per-release entry that failed on an open gate, why it failed and the act that was withheld.
  For each build that ran on a listed host and that the host neither reports nor can start, and for each build that ran on a retired host, as the Target proof names one, the target's read
  of each version it writes, family by family, with its result, and for each family that failed the evidence
  that each retained item of that family it wrote was migrated or removed. For such a build whose declared set
  could not be read, the words that it was unread, how the read was tried, and that evidence for every family;
  and the same for a retired host whose deployment record could not be read. For each retired host, the entry that the Action's retired-host evidence rule names: the host's number and instance, the directory version or the deployment's record of the retirement that names it retired, the release id and the target digest, each build its deployment record named or the words that the record was unread, the time of the read and the person who made it; and for each check of that rule, the use it was made at, the person who made it, the time, the records as read again and each mismatch found.
  For the reader check, in an activation change, a per-release entry and a status reader entry alike: the file
  of each reconciler executable read, its SHA-256 and the answer of its `--version` with its exit and its
  standard error, or the words that its schema is unread; the `status_schema=` line of the zone's running
  invocation with the two replies of its read, or the words that the running schema is unread; whether the
  check was waived; the evaluator's reader as shown, or the words that it was not shown; and each install that
  was held. For a status reader entry, also the staged name with its `stat` line, its SHA-256 as read there ahead of the `--version` run, behind it and ahead of the rename, each sync's exit, the `stat` line and the SHA-256 of the file at the unit's path behind the install, the kept name and the replaced file's SHA-256 as recorded ahead of the rename, or the words that no file stood at the unit's path, each reply on the unit's state taken under its lock ahead of the rename, what was put back or removed where the file was taken out again with the read-back behind it, or the words that the file at the unit's path is unconfirmed with what stands at both names, each read of the running file behind a put-back or a removal, with the lines that `kestrike-reconciler running-file` printed, its exit status and, behind `cause=ActiveState=inactive` or `cause=ActiveState=failed`, the reply on the unit's state, each running-file record taken, with those lines, that exit status and the path of each kept copy, or the `running` line that reads `unread` with the words that the running file's digest is unread, the new run's `status_schema=` line behind a restart, or that run's exit status ahead of the line, with of the program's line what RB-control-plane step 3 lets a record carry, the put-back that completed the entry, the statement that a start of the unit is owed, written ahead of the stop, with the start that ran or the case that refused it, and the reply that the start's command printed behind the stop or the words that it printed none, the kept name's removal or the words that it stands, the SHA-256 of the build's alarm
  catalog or the words that it was not read, on an open gate each comparison of the staged executable's declared set with its result, or the words that it was unread and the install held, on a closed gate the words that those comparisons were not made,
  and the words that this step's read of the shard records was not made. For an activation change, the `checkpoint:`, `ancestry:`, `reach:`, `pages:` and `active:` lines of each stored shard record, and for each record of `instance` or `attached` reach the read of the page behind its count, the decoded record of its active volume and the acceptance with the person who gave it.

### Step 12: A warm restart reads a trusted clock

- **Effect:** READ-ONLY
- **Precondition:** the deployment the change leaves can run an owner process: the change ships one or its
  supervisor under an open gate or with the gate it opens, enables one or its supervisor under a gate an earlier change opened, or opens a gate for an owner
  process or a supervisor that an earlier change shipped, or the change, made behind step 13's signature, changes
  an input this step's retake rule names,
  wherever it is made.
- **Target proof:** each host that runs an owner process, as the deployment's configuration at the revision the
  change ships lists them, and each host that a zone's `{directory_file}` lists short of `retired` and whose
  launch record (step 11) shows an owner process, whether or not that configuration lists it: its architecture;
  the bounded-clock daemon it runs, with the daemon's package, version and build, or the words that no package is
  deployed; for an executable built from source, its source revision, lock, profile and toolchain; the SHA-256
  digest of the daemon's running executable; the daemon's arguments and configuration files, named whole: `--max-drift-rate` sets the drift rate the daemon declares, and
  this tree does not show which of its settings bears on the error bound it declares; the
  order in which the host starts the daemon and each owner process; for each owner process the host runs, one for
  each volume it serves, the segment and marker paths, the scale, the read attempts and the suspend-bracket limit
  that it passes to `SegmentV2::open`, whose default paths are `DEFAULT_SEGMENT` and `DEFAULT_MARKER`, and the
  user and the access it runs under, with its executable's digest as the host's launch record binds it (step 11),
  the source revision that executable is built from and, on x86-64, the commit of the reader's repair that the
  revision holds, and the same three for each build that step 11's launch record names as one the host's
  supervisor would start for that owner process, the release's target among them; the host's time source with its
  leap-second policy; the clock contract the change configures (`ClockContract`) for each owner process that
  writes a shard's checkpoint or suffix and for each owner process that can recover it by a restart or a
  takeover; the deployment's records of the contract in effect when each retained checkpoint or suffix was
  written; and the deployment's record, across the lineage of each shard's retained state, of the contract and of
  the time source and leap-second policy, the daemon executable with the error bound and the drift rate it
  declared, and the owner executables of each host that wrote it, of that host's owner readers' bindings to the daemon's segment and the hypervisor's device, and of the time namespace each owner process
  that wrote it ran in beside that of its host's clock daemon. The read that binds an executable's digest to
  its source revision: `TBD - BLOCKS EXECUTION`.
- **Action:** confirm on each host each check below, from 12.1 to 12.14, and record a take of this step by check
  number: the record holds one entry for each check, under its number, with the pass, the failure or the blocked
  read the check reads and what the Evidence names for that check. Each check's failure is a case of the
  Deviation, and a check that reads blocked holds the gate closed as a failure does. A warm restart loads saved
  state only under a trusted reading of the bounded-clock daemon's segment. The warm stage takes one reading and,
  where no earlier refusal stands and a saved pair may be present, refuses the load where the reading is
  untrusted, no monotonic sample precedes it, or it is wider than the configured clock contract's maximum
  uncertainty (`Recovery::verdict`). An earlier refusal stands: where the slot's verdict refuses nothing, a load with
  an unread unit and a clock error reads `unreadable`. A tenure whose record names no checkpoint and no suffix starts
  cold, and no warm stage runs for it; a record that names suffixes and no checkpoint is refused at the restart's
  first step ([RB-blocker](RB-blocker.md#a-suffix-only-record)). What a refused load leaves, and the clock step of
  its route: [the recovery route's section](RB-route-recovery.md#a-warm-load-refused-unrestorable). While an
  owner's reader reads the clock untrusted, a FILL ends as it ends under a trusted reading and its object is served by its monotonic deadline; a FILL that is published takes an absent portable
  expiry pair (`Absent::Untrusted` of `portable` in `storage/portable/expiry.rs`) and is counted in the volume's
  own clock report (`ClockReport::absent`) and in the owner entry's `entries.absent_pairs`. Recovery follows the pair
  stored at that publication: no later load restores an entry whose stored pair is absent, whatever the clock reads at that load,
  and a load whose conversion pieces all land with no refusal counts the entry in `entries.retention.omitted` of the owner's
  entry, with every other entry it omits. The count tells how many such publications the tenure made, and the row `absent-pair` fires on the count's rise: hold
  activation until the clock provider reads trusted on each host, and read a load behind an untrusted span as a cold start for
  the objects published in it.

  - 12.1 The order of starts: the daemon starts before the cache's process constructs its reader
    (`SegmentV2::open`). The daemon is ClockBound's daemon, `clockbound`. The reader takes its protocol v2
    segment, the layout that the daemon's 2.x releases write, at `/var/run/clockbound/shm0`, and compares the
    segment's marker with the one the hypervisor clock device `/dev/vmclock0` gives; the two paths are the
    reader's `DEFAULT_SEGMENT` and `DEFAULT_MARKER` on x86-64. On AArch64 `DEFAULT_SEGMENT` is
    `/run/kestrike-clock/shm0`, the path the daemon's audited build writes (check 12.12), and the daemon there
    is that build. The reader opens each for reading alone, so the user the
    cache's process runs under needs read access to the segment's file and to the device, search access to
    the directories above them, and write access to neither. A segment (by default `DEFAULT_SEGMENT`) or a marker device (by default
    `DEFAULT_MARKER`) that the reader cannot open at its construction stays absent for the reader's life on
    x86-64, and a
    path created behind the start of the cache's process but ahead of the reader's construction is read. So on x86-64, where the reader opens each input once, both paths are readable by the owner's user ahead of the owner's start, as reads 1 and 2 of check 12.2 show. On
    AArch64 a reader that opened its two paths itself (`SegmentV2::open`) opens the segment's path again ahead
    of each admission of a writer, at most once in 100 ms and only while no process is admitted: it takes the
    file the path names where that is another file than the one it holds or it holds none, judged by the new
    descriptor's own status against the record read in the same admission, and it opens the marker device then
    where it holds none; a reader given opened files (`SegmentV2::from_files`) keeps them for its life. A
    start through `SegmentV2::open_waiting`, which the soak's start takes with `START_WAIT` (30 s), waits for a
    trusted reading no wider than the clock contract's maximum uncertainty, up to that bound and only while
    the daemon shows that it lives: the wait ends once a second has passed in which the segment's generation
    did not move or in which, on AArch64, no admitted process stood;
    it ends at once where no wait changes the reading (on either target where the segment did not open, at a segment of another layout version or with disruption support off; on x86-64 where the marker device did not open and, where the segment's file stands on another file system than a tmpfs, at the first reading whose cause is `UnorderedWriter` (check 12.14); and on AArch64 where the recorded process lives with a digest outside the table of audited executables, or in a build whose table holds no entry;
    check 12.12), the soak's wait ends at a SIGTERM, and at a SIGINT or a SIGHUP that the run was not started with ignored, and at each end the start goes on with the reader it has. A daemon that is stopped and
    whose segment file stands therefore costs a start about one second. On AArch64 an owner's unit waits for the record
    by the `ExecStartPre=` line that the readme of `crates/kestrike/clock-daemon` gives it, and is ordered behind neither
    unit of that directory (check 12.12): it starts once the record stands, or 30 s later without it, also where the
    daemon's own start is refused, and the record's unit goes on asking; where no record could
    be made, the reader's wait behind those 30 s ends inside a second. A start that holds for the clock ends
    its process, and the supervisor's rule of step 1 starts the owner again behind its backoff, so a clock
    that synchronizes late is met with nobody's act: each start waits at most 30 s, holds and ends, and the
    start that reads a trusted clock opens warm. A unit that starts an owner therefore restarts it on that
    end. The
    reader trusts only a snapshot whose `as_of` instant lies at or after its first clock bracket that succeeds,
    the one its construction takes where the clocks answer, and, once the reader detects a suspend, at or after
    the bracket that detected the last suspend; on AArch64 also at or after the bracket behind the sample that
    admitted the writer's process (check 12.12). A host runs one owner process for each volume it serves, each
    with its own reader, whose files, user and floor are its own: the record lists each owner process of a listed
    host, and what this step says of the cache's process and of the owner's reader holds for each of them. Each
    observation of this step is bound to the owner executable that runs: the record names each owner process by
    host, served volume and executable digest, as step 11's launch record binds each process to its build, and
    holds for that executable its source revision and, on x86-64, the commit of the reader's repair that the
    revision holds; it holds the same for each build the supervisor would start there, and the condition of
    check 12.14 on the owner's executable reads for each such build. The two steps' records join on that host,
    volume and digest: step 11's holds the build each process runs, and this step's holds what that build's
    reader was observed to read. The lab owner, `kestrike-owner` in a lab build, takes its provider from the key `clock` of its configuration. Under `clock=segment` it reads the segment through two readers of its own over `DEFAULT_SEGMENT` and `DEFAULT_MARKER`, on the scale of its plan's clock contract, and its start polls for a first trusted reading inside that contract (`SegmentV2::open_waiting`) within a budget of 5 s, ahead of its bring-up and with no dataplane device held: beside the owner lock it holds, for reading alone, its first reader's descriptors of the segment and of the marker device. The 5 s are a polling budget inside the start and no reserved share of it: the wait reads, sleeps 10 ms and reads again, so it can end one read and one sleep past the budget, no run measured a start's time to its first status with the wait in it, and the 10 s that the supervisor's policy gives a start up to that status (`START_US`) are a working value. Under a writer that publishes readings wider than the contract for the whole budget the start is later by up to that budget, and a start that then passes `START_US` lengthens a restart past the sum that the supervisor's policy states. An input that cannot be awaited ends the wait at once, and its idle timers end it after 1 s. Under `clock=fixture`, and with no `clock` line, the lab owner reads the fixture's fixed reading and no segment. A run under `fixture` is no evidence for any check of this step. A run's evidence holds the owner's line that names its clock, `kestrike-owner: run: the clock source this start loaded: segment` or the same line with `fixture`, which the start writes to standard error ahead of the wait; that line is provenance and no pass of a check of this step. A change of the word over a kept volume goes with the two acts that the text on a lab cycle ahead of step 1 names.
    - Pass: on each host the daemon starts before each owner process constructs its reader, and the record
      lists each owner process of the host by served volume and executable digest, with its source revision and,
      on x86-64, the repair's commit, and the same for each build its supervisor would start there.
    - Blocked: the read that binds each owner executable's digest to its source revision, which the Target proof
      marks.
  - 12.2 The preflight is three reads by an operator's probe on each host, taken behind the daemon's start and
    ahead of the start of the cache's process, on the paths and with the settings the owner passes to
    `SegmentV2::open` and with no more access than the cache's process holds:
    1. the segment is readable;
    2. the marker device is readable and its marker equals the one the segment's snapshot records;
    3. a fresh trusted reading inside the clock contract stands behind a writer's update: the status is
       synchronized or free-running, the monotonic clock has not passed the snapshot's void-after instant,
       disruption support is on, the snapshot's `as_of` lies at or after the probe reader's first clock bracket,
       and the reading is no wider than the contract's maximum uncertainty; a synchronized system clock or a
       running daemon alone is not that check.

    The word `clock-reading` of `kestrike-soak` prints one reading of a reader that its executable constructs as its own start does, which check 12.3 holds (the soak's receipt prints the
    reader's trust, `clock_trust`, and no bounds). The probe's command of the three reads is the word
    `clock-probe` of the image inspector, `kestrike-inspect clock-probe`, which makes them in one run on one host
    and prints its own reader's reading with its bounds;
    [reading the clock probe](README.md#reading-the-clock-probe) states its words, its lines and its exit
    statuses. Run it as the user the owner's process runs under, with the two paths, the scale, the read
    attempts and the suspend-bracket limit the owner passes to `SegmentV2::open`, the maximum uncertainty of the
    owner's clock contract, and the bound the Timeout names as `--wait-ms`, or `--no-wait-bound` for a change
    that names no bound or a bound of zero: `--wait-ms 0` is given to no run. The probe runs in the time namespace of the clock daemon and of the owner's process:
    compare the link it prints as the word `time-ns` of its first line, and no link of a shell, with the link
    `ns/time` that `readlink` gives under the process directory of the clock daemon, and with the link
    `ns/time_for_children` of the process that starts the owner, whose child the owner is, read as step 1 reads a starter's link. A run
    whose printed link is not shown equal to theirs reads each of its three reads blocked and not passed, and
    so does a link or an `ns` directory that cannot be read; an absent `ns/time` or `ns/time_for_children` entry is read as [reading the clock probe](README.md#reading-the-clock-probe) reads one. Read 1 passes at `readable`, read 2 at `equal`, and
    the probe's part of read 3 at `trust=trusted` with `width=inside` and a waited time no greater than the
    bound, in a run that was given a bound by `--wait-ms`. A read's result is taken from a run whose exit status is recorded beside its whole report, the first line and the three lines `read=1`, `read=2` and `read=3`: the three reads pass together at exit status 0 alone, a run that exits 1 reads each read as its line prints it, and a run that exits with another status, that a signal ends or whose report lacks one of the four lines reads each of its three reads blocked, whatever lines it printed. Where the owner reader's own fresh trusted reading
    behind its construction cannot be observed (check 12.3), read 3 reads blocked and not passed. Read 3 passes on a
    trusted verdict of the probe reader whose reading is no wider than the contract's maximum uncertainty,
    inside the wait the Timeout names, and where the owner reader's own reading is observed; a wait that ends
    with no such verdict fails the read. Where the probe's paths, settings or access cannot be shown to match the
    owner's, each read reads blocked. On a host whose owner processes pass different paths, settings or users,
    hold different access, configure contracts of different maximum uncertainty or run in different time
    namespaces, the probe makes the three reads once for each
    distinct set. A set counts the inputs the probe takes and no others: the two paths, the scale, the read
    attempts, the suspend-bracket limit, the contract's maximum uncertainty, the user, the access and the time
    namespace; contracts that differ in their rate-error bound or their provenance alone share one run. One run
    stands for every owner process of its set, whatever executable each runs, since the probe constructs its own
    reader: the record lists under the run each owner process it stands for, by its served volume and its
    executable's digest, and each owner reader's own observation stays owed for each executable. A path of the
    probe matches the owner's only where both resolve it to one object, the segment's path to one file and the
    marker device's path to one device by device number and inode number, each in its own process's mount view;
    two owner processes whose paths resolve to other objects are two sets. On AArch64 the reader also reads
    the writer's record at `/run/kestrike-clock-writer` and the recorded process's `stat` file under `/proc`
    (check 12.12): the probe matches the owner there only where both resolve the record's path to one file,
    each in its own mount view, and both run in the PID namespace in which the recorded process id names the
    daemon; a probe that reads another record or another process table reads each of its three reads blocked. The three reads are necessary and not
    sufficient: the cache's own reader also checks the
    marker's length and magic, that the reading is not in the future, its floor behind its own construction and
    a suspend, the generations that bracket the snapshot and the writer's order, and a probe that passes ahead of
    the start is another reader than the cache's.
    The soak's receipt prints, in its line of the section `soak`, the reader's trust at the soak's end as `clock_trust`
    (`Some(Trusted)`, `Some(Untrusted(Stale))` with the reading's cause in the place of `Stale`, or `None` where the volume took no
    reading) and, as `absent_expiry`, the count of publications that held no portable expiry pair. A
    reading names the first check that fails, in the reader's order (`Reader::read` and `Reader::verdict` in
    `storage/portable/segment_v2.rs`). Ahead of the snapshot's checks: a header of another layout version
    (`Unsupported`) or of a size below the segment's (`Missing`), a body with a field outside its domain
    (`Malformed`), no snapshot behind every attempt (`Missing` where a read fell short, `NoSnapshot`
    otherwise), and no clock bracket inside the limit (`UnboundedBracket`). Then, on the snapshot: a status
    that reads disrupted (`Disrupted`) or anything but synchronized and free-running (`Unknown`), an `as_of`
    later than the reader's monotonic sample (`Malformed`), a monotonic sample past `void_after` (`Stale`),
    disruption support off (`DisruptionSupportOff`), a marker device that gives no marker
    (`MarkerUnavailable`) or another marker than the snapshot's (`MarkerMismatch`), an `as_of` earlier than
    the reader's floor, or the generation and body the reader last found ahead of the clock, with an `as_of` later than a monotonic sample taken behind their read (`Suspended` behind a detected suspend, `NoWriterUpdate` otherwise), and last the
    writer's order of stores (`UnorderedWriter`). The snapshot's `as_of` and `void_after` are instants of
    `CLOCK_MONOTONIC_COARSE` that the daemon writes, and the reader holds them to its own `CLOCK_MONOTONIC`
    sample: it trusts a snapshot up to its `void_after` and reads `Stale` past it. Each 2.x release of the daemon
    sets `void_after` 1,000 s behind the whole second of `as_of` (`write_clock_error_bound` in the daemon's
    `clock_bound_runner.rs`), so the last snapshot of a daemon that stopped passes the `void_after` check for
    up to 1,000 s and reads `Stale` behind them.
    - Pass: each of the three reads passes on each host for each distinct set of reader inputs, maximum
      uncertainty and time namespace.
    - Blocked: a run whose printed `time-ns` link is not shown equal to the two compared links, a link or an
      `ns` directory that cannot be read, an input that opens as a pipe, a run whose exit status or whole report is not recorded, or, on a host where the wait applies, a
      run for a change that names no bound or a bound of zero; the read that shows the device number and inode number of each
      path's object for the probe's process and for an owner process: `TBD - BLOCKS EXECUTION`.
  - 12.3 The owner reader's own fresh trusted reading behind its construction is an observation apart from the
    three reads, which the probe cannot supply before the cache's process starts. The word `clock-reading` of
    `kestrike-soak` constructs that reader as the soak's start does, waits as that start waits, and judges one
    reading by `Recovery::verdict`. Its line names trusted or not with the reason, the earliest and latest
    bounds, the contract's maximum uncertainty, whether a monotonic sample stood ahead, and the daemon's digest
    it saw. It exits 0 only where a warm load would take that reading. It opens no cache device, sends no store
    request and changes no record. A reading it prints ahead of a start is no reading at the start: the start
    judges its own again. The word takes no setting: it reads with the paths, the scale, the read attempts, the suspend-bracket limit, the wait and the clock contract of its own executable's start. So it is run from the owner process's own executable, shown by its digest, and from each build its supervisor would start there, by the act that started check 12.2's probe for that owner process: as its user, with its access, in its mount view, and in the time and PID namespaces that check 12.2 states. On x86-64 its line ends `digest=absent`, since the reader there reads no writer's record. The lab owner's executable, `kestrike-owner`, has no word `clock-reading`, so this check stays blocked for it, under either word of its key `clock`.
    - Pass: the word exits 0 on each host for each owner process and for each build its supervisor would start
      there, and the line reads trusted, no wider than the contract's maximum uncertainty, behind a monotonic
      sample.
    - Blocked: a run whose exit status is not 0, that a signal ends, or whose line lacks a field; a line that
      reads untrusted, wider than the contract's maximum uncertainty, or with no monotonic sample ahead; an owner process or a build whose executable has no such word; a run whose executable, user, access, mount view or namespaces are not shown to be the owner's; a run that cannot be made; and the access to a host for the run, which the Required access row marks.
  - 12.4 The one contract: a checkpoint carries no clock contract, and its expiry pairs convert under the
    contract the recovering owner process configures, whose scale attach compares with the scale the owner names
    to its reader alone (ONE-CONTRACT of the warm stage); the segment names no time scale, so that scale is the
    one the host's time source fixes. Confirm that the scale each owner process passes to `SegmentV2::open`
    equals the `scale` of its own `ClockContract`; where they differ and no earlier check of attach refuses,
    attach refuses with `AttachError::ClockScale`. Confirm, from the deployment's evidence, that the contract in
    effect when each retained checkpoint or suffix was written equals the one each owner process that can
    recover it configures, and that every owner process that writes a shard's checkpoint or suffix and every
    owner process that can recover it, by a restart or a takeover, configures one `ClockContract`.
    - Pass: the scale each owner process passes to its reader equals its own contract's scale, and every owner
      process that writes or can recover a shard's saved state configures one clock contract, the one the
      shard's retained checkpoints and suffixes were written under.
    - Blocked: the read of the deployment's evidence of the contract each retained checkpoint or suffix was
      written under, whose access the Required access row marks.
  - 12.5 The contract across the lineage: a checkpoint's write time is not the time its pairs were formed: a
    warm install copies each expiry pair into its restored entry (`Placed::restored`), and the next capture
    writes that pair into a newer checkpoint unchanged. Confirm, from a record of the deployment, that the
    contract did not change across the lineage of each shard's retained state for as long as a carried pair can
    survive, so that the contract each retained pair was first formed under equals the one each recovering owner
    process configures, and that across the same lineage the time source and the leap-second policy of each host
    that wrote that state followed that contract's scale: a pair formed on another scale keeps its deadline when
    the host's time source is corrected later. Confirm, from the same record, that across that lineage each host
    that wrote that state was an x86-64 host whose daemon executable and whose owner executables met the two
    conditions of checks 12.13 and 12.14, or an AArch64 host that met the three conditions of check 12.12's
    Pass, and that on each such host the evidence of check 12.11's Pass bound each owner reader's paths to the daemon's segment and the hypervisor's device: a pair formed behind a writer that no reading in machine order covers,
    through a reader without the repair, or through a reader on another segment or marker device, keeps its deadline when the executables or the paths are replaced later. Confirm,
    from the same record, that across that lineage each owner process that formed a retained expiry pair ran in
    the time namespace of its host's clock daemon: the comparison of links that check 12.2 makes names the run
    at hand alone, and a pair formed by a reader whose monotonic clock was not the daemon's keeps its deadline
    when the namespaces are set right later. Where
    that evidence is missing or two contracts differ, the gate stays closed.
    - Pass: the record shows the contract unchanged across each shard's retained lineage for as long as a
      carried pair can survive, each writing host's time source and leap-second policy following its scale,
      each writing host an AArch64 host that met the conditions of check 12.12 or an x86-64 host that met the
      conditions of checks 12.13 and 12.14 across it, each writing host's owner readers bound across it to the daemon's segment and the hypervisor's device as check 12.11's Pass states, and each
      owner process that formed a retained expiry pair in the time namespace of its host's clock daemon.
    - Blocked: the read of that record: `TBD - BLOCKS EXECUTION`; the read of that record for the writers'
      time namespaces: `TBD - BLOCKS EXECUTION`.
  - 12.6 The time source: confirm, from the deployment's evidence, that each host's time source and its
    leap-second policy follow the scale of every contract its owner processes configure. No read of the preflight
    shows this agreement: a trusted reading inside the contract's width says nothing of the scale the host's time
    source follows. A host agent's start takes a stamp from its caller, and its peers order its boots by that stamp (`Agent::new` in `host/agent.rs`). The function states the stamp as the host's wall clock at that start, and no code holds the caller to that clock; step 1's rule on `CLOCK_BOOTTIME` holds the readings of the agent's turns and leaves this stamp out. Where the caller reads the stamp from the host's time source, behind an agent's start under a clock that ran ahead by X, each restart of that agent inside X carries a stamp at or below the highest its peers admitted. A peer that kept the earlier boot refuses a heartbeat of such a boot until two things hold together: it suspects the host, and the heartbeat acknowledges one of the last heartbeats that the peer sent in its own boot. A peer that kept no boot of the host admits the first heartbeat at once (`Watch::observe` of the host detector). So the restart's silence has no one length: at each peer it lasts until both conditions hold there, and a peer whose heartbeats do not reach the agent refuses for as long as that lasts.
    - Pass: the host's time source and its leap-second policy follow that scale on each host.
    - Blocked: the read of a host's time source and its leap-second policy: `TBD - BLOCKS EXECUTION`.
  - 12.7 The rate-error premise stands beside the agreement of checks 12.4 to 12.6, which the repository does not
    check: that the contract's rate-error bound (`rate_error_ppb`) covers how far the rate of `CLOCK_MONOTONIC`
    on the writing host and on each recovering host departs from true time, clock-discipline slew included.
    Recovery converts a pair's remaining life through the recovering owner process's configured bound, and equal
    contracts do not show that the bound holds on a host; the converted deadline is bounded so from the
    conversion until the host's first suspend. This step does not choose between the two answers to that
    premise: whether a deployment serves late under a stated clock-fault budget or withholds on an unproven
    bound is the maintainers' decision. Where no source shows that a contract's rate-error bound covers its
    writing and recovering hosts, the step passes only beside the maintainers' recorded decision to accept late
    service under a clock-fault budget that the record states; without that record the line reads blocked.
    - Pass: a source shows that each contract's rate-error bound covers each host that wrote the retained state,
      across that state's lineage, and each recovering host, the source being the one the bound's provenance
      names, or the record holds the maintainers' decision to accept late service under a stated clock-fault
      budget for that bound.
    - Blocked: the read of that decision's record: `TBD - BLOCKS EXECUTION`.
  - 12.8 The declared values' premise stands beside it, which the repository does not check either: a trusted
    reading's bounds lie to either side of the reader's realtime sample by the error bound the daemon's segment
    declares at the snapshot's `as_of` instant, grown to the reader's monotonic sample by the drift rate the
    segment declares, and the reader takes both values as the daemon wrote them; it rounds the growth up, stops
    the lower bound at zero, and refuses a reading whose grown bound or upper bound cannot be represented. Where
    a recovering host's clock reads behind true time while its daemon declares it right, the load's check of a
    backward step compares the reading's latest bound with the earliest bound that each pair was written from,
    so it refuses an error larger than the age of the youngest pair the load keeps, with the widths of the two
    readings added, and under an error at or below that sum the load opens and each recovered entry lives longer by the error. The
    same decision governs it: where no source shows that the error bound and the drift rate a host's daemon
    declares hold that host's realtime error, on each host that wrote the retained state, for as long across
    that state's lineage as a carried pair can survive, and on each recovering host, the step passes only beside
    that recorded decision, and without it the line reads blocked. The daemon's declared bound starts from chronyd's root dispersion, which grows at chronyd's `maxclockerror`, 1 ppm by default. So on each host, on either architecture, the record holds four reads of chronyd, and the decision stands in for none of them: the last `maxclockerror` line that `chronyd -p` prints, chronyd's own reading of its configuration, equals the daemon's `--max-drift-rate` (the unit of `crates/kestrike/clock-daemon` gives the daemon 50 and starts it only where that line reads `maxclockerror 50`); chronyd's start, as `systemctl show --timestamp=us -p ExecMainStartTimestamp chronyd.service` prints it, is later than the last change of the file that holds the line, as `stat -c %z` prints it, since a running chronyd keeps the value it started with and a file laid with an older time passes a read of `%y`; `chronyd -p` prints no `refclock PHC` line, since the daemon counts the error of the network card's hardware clock only with `--phc-ref-id` and `--phc-interface`, which the unit does not give, and the unit starts the daemon beside no such line; and each source that chronyd can select has `maxpoll` 6 or less, since at 50 ppm half of a contract of 10 ms is filled in less than 100 s. Where one of the first three fails, the daemon's bound is too narrow between two updates of chronyd and a reader trusts an interval that may not hold the time; where the fourth fails, a reading is trusted and too wide for a part of each interval, so a fill stores no deadline and a start waits. In each case the line reads blocked.
    - Pass: a source shows that the error bound and the drift rate each host's daemon declares hold so, or the
      record holds the maintainers' decision to accept late service under a stated clock-fault budget for those
      values; and on each host the four reads of chronyd pass.
    - Blocked: the read of a source for a daemon's declared values: `TBD - BLOCKS EXECUTION`.
  - 12.9 The suspend premise takes the same form: the reader detects a suspend only where it lasts longer than
    twice the suspend-bracket limit the owner passes to `SegmentV2::open`, and behind a shorter one it can keep
    trusting a snapshot whose bound did not grow across the suspend (the module doc of
    `storage/portable/segment_v2.rs`). A suspend that the owner's serving clock detects ends the serving tenure
    at the deadline pass that meets it (`Volume::authority_deadlines`), and the next incarnation's load converts
    each stored pair from its own reader's reading; that clock detects each suspend longer than 1 microsecond
    plus the gap between its two reads, and a resident is served late by the length of a suspend below that.
    Where no source shows that a host does not suspend or that each of its
    suspends lasts longer than twice that limit, on each host that wrote the retained state, across that state's
    lineage, and on each recovering host, the step passes only beside that recorded decision, and without it the
    line reads blocked. For checks 12.7 to 12.9, a bound's two reads stand for each other, and the suspend
    premise's two reads likewise: where the maintainers' decision for a bound is recorded, that bound's source
    read is not made and is no blocked read of this step, at this take and at the reread; where no decision is
    recorded, the source's read is owed, and its mark blocks.
    - Pass: a source shows that each such host does not suspend or that each of its suspends lasts longer than
      twice the suspend-bracket limit its owner processes pass to their readers, or the record holds the
      maintainers' decision to accept late service under a stated clock-fault budget for the suspend premise.
    - Blocked: the read of a source for a host's suspends: `TBD - BLOCKS EXECUTION`.
  - 12.10 The hosts outside both lists: a host of a zone's directory, short of `retired`, whose launch record
    shows an owner process and that the configuration does not list is a host of this step all the same: the
    step covers it as it covers a listed host, or the gate stays closed until its launch record shows that no
    owner process runs there. A host that a zone's directory lists as `retired`, or that stands in no zone's
    directory and in no deployment configuration, and on which an owner process runs or a supervisor can start
    one, writes retained pairs and recovers warm outside this step: the step passes only beside a read that
    shows no such host.
    - Pass: the record covers each host of a zone's directory, short of `retired`, whose launch record shows an
      owner process, and a read independent of the deployment's configuration and the zones' directories shows
      no host outside this step's record on which an owner process runs or a supervisor can start one.
    - Blocked: the read of the hosts that run or can start an owner process, independent of both lists:
      `TBD - BLOCKS EXECUTION`.
  - 12.11 The segment and the marker device: no read shows that the file at the segment's path is the one the
    daemon executable of this step writes, or that the marker device is the host's hypervisor clock device.
    The segment's file also has to outlive each stop of the daemon. On x86-64 the reader opens the path once and reads
    through that descriptor for its life, so the daemon's rewrite in place (check 12.13) reaches the reader
    only while the file stands across the stop. Under systemd a unit that names the segment's directory in
    `RuntimeDirectory=` removes that directory when the unit stops, unless it sets
    `RuntimeDirectoryPreserve=yes`, as the unit of the daemon's own guide does. Where the directory goes at
    the stop, the daemon's next start makes another file at the path, and the reader's descriptor stays on
    the removed file, which the daemon no longer writes: the removal moves that file's status-change time, so, where each earlier check of the reader's verdict passes, the reader's next reading is `UnorderedWriter` and ends the snapshot it held (check 12.14), each reading behind it is `NoWriterUpdate`
    until the monotonic clock passes the `void_after` of the removed file's last body and `Stale` from then on, and no reading shows an update of the new
    daemon for the life of the cache's process. On AArch64 a reader that opened its paths itself takes the
    file made anew at its next admission (check 12.1), and the daemon's unit of check 12.12 keeps the
    directory with `RuntimeDirectoryPreserve=yes`. A reader holds the marker device that it opened first, on either architecture: where that device's driver is bound again on a host, each owner process of that host is restarted.
    - Pass: the deployment's evidence binds each owner reader's paths to the daemon's segment and the
      hypervisor's device, and shows that the segment's file outlives each stop of the daemon: the daemon
      unit's `RuntimeDirectory=` beside `RuntimeDirectoryPreserve=yes`, or what else keeps the file.
    - Blocked: the deployment's evidence of both, bound to the paths the owner opens: `TBD - BLOCKS EXECUTION`.

  Checks 12.12 to 12.14 cover every host a reader exists on, since the reader's constructor refuses every
  architecture but x86-64 and AArch64:

  - 12.12 AArch64: the shipped reader trusts a reading there only behind a recorded writer: a root-owned
    record at `/run/kestrike-clock-writer` names the daemon's living process, and the SHA-256 of that
    process's executable is an entry of the table `AUDITED_WRITERS` in `storage/portable/clock_writer.rs`
    (`LinuxHost::writer_stores_ordered`). The vendor's executable is no entry. The text of the reader's AArch64
    case in `storage/portable/segment_v2_tests.rs` says that on AArch64 the
    daemon's release store of its odd generation orders only the accesses before it, so its body stores can
    reach the reader first, and the module doc of `storage/portable/segment_v2.rs` says that a reading over
    such a snapshot reports `UnorderedWriter` when every other check passes. The executable that the recipe of
    `crates/kestrike/clock-daemon/README.md` builds executes a barrier behind the odd store, holds an exclusive
    lock on the segment's file from ahead of its first read or write of it until the process ends, so a second
    instance of that build ends at its start, and writes the segment at `/run/kestrike-clock/shm0`; it is
    linked static, so its digest covers all code of the process.
    `crates/kestrike/clock-daemon/README.md` states what an audit of an executable reads, the audit of that
    build, how an operator lays it on a host, and its two units: `kestrike-clock.service`, which runs the
    daemon and withdraws the record ahead of each start, and `kestrike-clock-record.service`, which asks the
    inspector until the record stands and whose failure leaves the daemon running. The inspector prints a
    record only for a process that maps the segment file shared and writable and holds the exclusive lock on
    that same file. The table holds one entry, that executable, under the SHA-256 that the readme states
    beside its audit; a living process of another executable reads `unaudited`. The probe's
    read 3 ends in the member `writer`, which names what its reader found (`admitted` behind a record whose living
    process runs that executable; the readme lists each word, and each act it names beside a word changes the host and is no part of this step). An owner's build whose table holds the entry takes a present expiry pair for each FILL whose portable conversion succeeds: the conversion needs a trusted reading inside its contract's width and can still fail, and a FILL whose conversion fails is published with the absent pair. So behind the audited daemon an AArch64 volume stores a deadline with each such fill. From the first fill that stored a deadline a start of that volume with no trusted reading holds it, with the clock named as its cause; a volume that only builds without the entry filled holds no deadline and opened empty at such a start. A daemon that is replaced in service by a build outside the
    table turns each owner's readings untrusted while the owner still serves, at the first reading that falls 100 ms or more behind the look that opened the sample the owner's reader holds: put the audited
    build back ahead of the owner's next start. The lock keeps a second process of the audited build out. What is left is a program that is no daemon of that build and that root or the user `chrony` lets write into the segment's directory, a link from the vendor's path `/var/run/clockbound/shm0` to the segment among them: no such writer and no such link stands on a host with an owner, since two writers of one segment can leave a mixed body that no reader sees. Two premises stand there that no check of the repository holds: no program that is no daemon of that build writes to the segment's file, and the daemon is started by its unit alone, since it opens the segment's path a second time behind its lock. The vendor's daemon does not run beside this one on a host: the two share chronyd, and each start of either resets chronyd's sources. The two premises and this rule each have a read on the host, which the readme states with its command under "What second writer is left", and the record holds what each printed: the vendor's unit reads `disabled` or `masked`, or the host holds no such unit file, and it reads `inactive`; the daemon's unit reads the shipped `ExecStart` and no override file beside its fragment; and no process but that unit's main one holds the segment's file open for writing or maps it. A daemon that does not stay up is started again each second, and each start resets chronyd's sources, so chronyd does not synchronize while the loop lasts: two starts within five seconds took chronyd 24 s to synchronize on one host, where one start takes 5 to 9 s. Its remedy is to stop the daemon's unit, let chronyd synchronize and start the unit, an act that changes the host and is no part of this step. Where the probe prints `writer=record-refused:segment` beside a running owner, the record names another file than the one at the reader's path; an owner takes a segment file made anew at its next admission and needs no restart. Where the record cannot be made, or an owner's build whose table holds no entry is rolled back to, each AArch64 volume whose entries carry a deadline is held at its next start, with the clock named as its cause and its state kept: the way back is the build whose table holds the entry or, where the record alone is missing, the cause that `crates/kestrike/clock-daemon/README.md` reads under "A record that cannot be made": a restart of the record's unit (`systemctl restart kestrike-clock-record.service`) helps only where the record was removed behind a start that made it. The volume keeps every record and every byte it holds. Where the daemon's own start is refused, `systemctl status kestrike-clock.service` shows it and that unit's journal names the check that failed: the way back is a corrected chronyd configuration and a restart of chronyd, behind which the unit tries again each second. Until the audited build stands again, a warm load that needs the clock is
    refused with the clock named as its cause, and the volume and its records stay. Under a reader that reads untrusted throughout, as an owner's build whose table holds no entry does on AArch64, a restart that no earlier
    refusal ends opens empty with no operator, since no entry written under that reader survives; a present
    pair or a failed data unit ends it unloadable and held.
    - Pass: no host that runs an owner process of a deployment enabled for warm recovery runs on AArch64; or
      each such AArch64 host runs a daemon executable whose digest is an entry of the table in the build of
      each owner process, of each build its supervisor would start there and of the probe, carries the
      two units and passes the three reads of this check's premises, and gave a probe run whose read 3 is trusted and ends in `writer=admitted`.
    - Blocked: a warm deployment on an AArch64 host that lacks one of the three, a host whose daemon
      executable has another digest than the table's entry among them.
  - 12.13 x86-64, the daemon's writer: the trusted reading rests on a premise that the repository does not
    check: x86-64's total store order, together with a read of the daemon executable's machine order in which
    the odd generation's store stands ahead of every store of the body, the whole body ahead of the even
    generation's store, and no non-temporal store. The reader's other assumptions that the module doc of
    `storage/portable/segment_v2.rs` states stand as premises beside it, which the repository does not check
    either: among them, that each header read takes the generation from one daemon store, that the daemon's
    update rate times the longest stall between one attempt's two header reads stays below 32,767 updates, and
    that every suspend lasts longer than twice the bracket limit. Beside them stands what a restart does to the
    file: a daemon that restarts rewrites the file in place, where the file outlived
    its stop (check 12.11), and starts its
    generations again where it finds the file unusable, and the header holds no field that
    names the daemon's start (the marker the reader compares later is the hypervisor's), so behind a restart two
    equal generations can belong to two lifetimes of the daemon and bracket a body that was not written whole:
    the reader of check 12.14 refuses a reading across such a restart where the restart moves the status-change time of the segment's file, which the kernel does at a truncation, at a write call and at a store through a new shared mapping that no load through that mapping preceded. A reading in machine order therefore holds two things beside that order, and shows the order only with both: the process's first access through its mapping of the segment is a store, and the process resets the segment by a truncation or a write call alone. The host's row in this step's record holds the
    architecture, the daemon's package with its version and build or the words that no package is deployed, the
    source revision, lock, profile and toolchain of the executable that runs where it was built from source, and
    the running executable's digest. It blocks a warm deployment unless that digest equals the digest of an
    executable whose writer a reading in machine order showed in the order this check's premise states; another
    executable needs its own reading.
    - Pass: the running daemon executable's digest equals the digest of an executable whose writer a reading in
      machine order showed in that order.
    - Blocked: this tree records no such reading: `TBD - BLOCKS EXECUTION`.
  - 12.14 x86-64, the owner's reader: beside the writer's condition of check 12.13 the row holds one more
    blocking condition: whatever the writer's digest reads, a warm deployment on x86-64 stays blocked
    until the owner's executable is built from a revision that holds the commit at which
    a reader that refuses a read spanning a restart of the daemon landed, and the record names that commit; a
    restart policy of the daemon, a quiet interval at the preflight or a fixed wait behind a restart is not that
    condition. That reader is the one of `storage/portable/segment_v2.rs` whose `LinuxHost` holds a `Stamp`, and the commit is the first that holds it. On x86-64 it reads the status-change time of the segment's file, through the descriptor it holds, ahead of each attempt's first read and behind its last. It trusts no body of an attempt across which that time moved or which followed the time's last move inside one value of the kernel's coarse clock, and the snapshot it held ends there; an attempt that reads generation zero or another magic number ends that snapshot as well. Behind either it trusts only a body that the daemon stamps at or behind the reader's next reading of a whole body across which that time stood, so the first whole publication it reads of a new lifetime raises its floor and a later one is trusted. The kernel moves that time at each truncation and at each write call of a file, and at the first store through a new shared mapping of it that no load through that mapping preceded, so a process whose first access through its mapping is a store, or that resets the segment by a truncation or a write call, moves it ahead of its first store, and check 12.13 holds the daemon's executable to both; a later store through the same mapping does not move it on a tmpfs. A tmpfs takes that time from the kernel's coarse clock and, from Linux 6.13, from a finer clock for the first change behind a read of it, as the reader's own read is. The reader asks the kernel for the file system of the descriptor it holds (`fstatfs`) and holds a `Stamp` for a file on a tmpfs alone, since a file there ends with its boot and a file elsewhere can hold a body that an earlier boot wrote: over a file on another file system each reading that passes every earlier check is `UnorderedWriter` for the life of the reader, and the wait of a start ends at the first such reading. A person therefore shows on each host that the segment's file stands on a tmpfs in the owner process's mount view: `stat -f -c %T` on the segment's path, run in that view, prints `tmpfs`. Where it prints another type, the way back is to put the segment on a tmpfs and to start the owner process again. The condition reads for the executable of each owner process: one owner process whose executable
    is built from a revision that does not hold that commit blocks.
    - Pass: the executable of each owner process, and each build its supervisor would start there, is built
      from a revision that holds that commit, the record names the commit, and the segment's file stands on a tmpfs.
    - Blocked: an executable built from a revision that does not hold that commit, a record that names no commit, or a segment's file on another file system than a tmpfs.

  The retake rule, with the reread at step 13's signature, stands in this step's Retry or reconcile item.
- **Expected invariant:** every host that runs an owner process of a deployment enabled for warm recovery is an
  AArch64 host that meets the three conditions of check 12.12's Pass, or an
  x86-64 host whose daemon executable has the digest of an executable whose writer a reading in machine order
  showed in the order check 12.13 states and whose segment's file stands on a tmpfs, the owner's executable is built from a revision that holds the
  commit, named in the record, at which a reader that refuses a read spanning a restart of the daemon landed,
  which holds for the executable of each owner process the record lists, by its observed digest, which agrees
  with the binding of its host and volume in the launch record, the daemon starts before the cache's process
  constructs its reader, each of the three reads passes on each host for each distinct set of reader inputs and
  maximum uncertainty, the owner reader's own fresh trusted reading behind its construction is observed on each host for
  each owner process and for each build its supervisor would start there, no wider than the contract's maximum
  uncertainty and behind a monotonic sample, the record lists every owner process of each listed host and of each
  host of a zone's directory, short of `retired`, that runs one, and for each owner process each build its
  supervisor would start there, with its source revision and, on x86-64, the commit of the reader's repair that
  the revision holds, no owner process runs, and no supervisor can start one, on a host outside this step's
  record, as a read independent of the deployment's configuration and the zones' directories shows, the
  deployment's evidence binds each owner reader's paths to the daemon's segment and the hypervisor's device and
  shows that the segment's file outlives each stop of the daemon, the
  scale each owner process passes to its reader equals its own contract's scale, and every owner process that
  writes or can recover a shard's saved state configures one clock contract, the one the shard's retained
  checkpoints and suffixes were written under and its retained expiry pairs were first formed under, whose scale
  its host's time source and leap-second policy follow, which did not change across the lineage of the shard's
  retained state for as long as a carried pair can survive, and whose scale the time source and the leap-second
  policy of each host that wrote that state followed across the same lineage, each such host having been an
  AArch64 host that met check 12.12's three conditions across it or an
  x86-64 host whose daemon executable and owner executables met the two conditions of checks 12.13 and 12.14 across it,
  each such host's owner readers having been bound across it to the daemon's segment and the hypervisor's device as check 12.11's Pass states, each owner process that formed a retained expiry pair having run in the time namespace of its host's clock
  daemon,
  and, for each contract's rate-error bound and for the error bound and the drift rate each host's daemon
  declares, a source shows that the bound covers each host that wrote the retained state, across that state's
  lineage, and each recovering host, the rate-error bound's source being the one its provenance names, or the
  record holds the maintainers' decision to accept late service under a stated clock-fault budget for that bound,
  which stands in for the missing source of that bound alone and waives no other check of this step, and a source
  shows that each such host does not suspend or that each of its suspends lasts longer than twice the
  suspend-bracket limit its owner processes pass to their readers, or the record holds that decision for the
  suspend premise, and on each host chronyd's `maxclockerror` equals the daemon's `--max-drift-rate`, chronyd started behind the last change of the file that holds that line, chronyd's configuration holds no `refclock PHC` line, and each source that chronyd can select has `maxpoll` 6 or less; a pass of the three reads is a necessary condition of a trusted reading and no more.
- **Timeout:** read 3 waits for a trusted verdict of the probe reader whose reading is no wider than the
  contract's maximum uncertainty, up to a bound above zero that the change names, which the probe takes as `--wait-ms` and counts
  from its start across every attempt; a change that names no bound, or a bound of zero, leaves read 3 blocked on a host where the wait
  applies, an x86-64 or AArch64 host on which the probe's reader opened both inputs, and the probe is then given
  `--no-wait-bound` in the place of `--wait-ms`, takes one reading, prints reads 1 and 2 as that reading observed
  them and prints read 3 as `blocked` there, with exit status 1, whatever the reading shows: the members behind
  the word `blocked` are what the one sample showed and pass nothing; a
  trusted reading that is wider does not end the wait, and a wait that reaches the bound with no such verdict
  fails the read. The owner reader's own observation stands outside this wait and is held to the same width. On
  an AArch64 host the wait ends at once, and a run with no bound prints read 3 as failed with its cause, where the probe's reader finds a record whose process lives and whose
  digest is no entry of the table of audited executables (`writer=unaudited`), which no wait changes, as a segment of another layout version and disruption support off end it on either target; a probe
  of a build whose table holds no entry ends its wait the same way, and its read 3 fails. On an x86-64 host whose segment's file stands on another file system than a tmpfs the wait ends at the first reading whose cause is `UnorderedWriter` (check 12.14), and a run with no bound whose reading has that cause prints read 3 as failed with it. Where the probe's
  reader cannot open the segment or the marker device at its construction, it takes one reading and waits for
  none as well: that input stays absent for the reader's life, so read 3 fails at that reading.
- **Deviation:** a host of a deployment enabled for warm recovery runs on AArch64 and lacks one of the three
  conditions of check 12.12's Pass: a daemon executable whose digest is an entry of the table of audited
  executables, the two units that run the daemon and record the writer with the three reads of that check's premises, or a probe run whose read 3 is trusted and ends in
  `writer=admitted`; a daemon is replaced in service by a build outside that table; on x86-64, a host's daemon executable has
  no reading of its writer in machine order, a reading shows a body store ahead of the odd generation's store, a
  body store behind the even generation's store or a non-temporal store, its digest cannot be read, or its digest
  is read and differs from the digest of the executable whose writer was read; on x86-64, the owner's executable is built
  from a revision that does not hold the commit at which a reader that refuses a read spanning a restart of the
  daemon landed, the record names no such commit, or the segment's file stands on another file system than a tmpfs; an owner process runs an
  executable whose digest, source revision or repair commit the record does not hold, or whose digest differs
  from the one its launch record binds; a supervisor would start for an owner process a build that the record
  does not hold, or, on x86-64, one whose revision does not hold the repair's commit; the daemon starts after the
  cache's process constructs its reader; the owner reader's own fresh trusted reading behind its construction
  is one the word `clock-reading` does not exit 0 for; that reading is wider than the contract's maximum uncertainty, no monotonic sample stands
  ahead of it, or its bounds cannot be observed; a listed host runs an owner process that the record does not
  list; a host of a zone's directory, short of `retired`, runs an owner process and this step's record does not
  cover it, or its launch record cannot be read; an owner process runs, or a supervisor can start one, on a host
  that a zone's directory lists as `retired` or that neither a directory nor the deployment's configuration
  lists, or the read that would show such a host cannot be made, until this step covers the host or its owner
  process and its supervisor are stopped; the deployment's evidence that binds an owner reader's paths to the
  daemon's segment and the hypervisor's device is missing or does not bind them, or does not show that the
  segment's file outlives each stop of the daemon; the scale an owner process
  passes to its reader differs from its own contract's scale or cannot be read; two owner processes that write or
  can recover one shard configure different clock contracts, the contract a retained checkpoint or suffix was
  written under cannot be shown or differs from the recovering owner process's, the contract a retained expiry
  pair was first formed under cannot be shown or differs from the recovering owner process's, the contract
  changed across the lineage of the retained state while a carried pair could survive, or its continuity across
  that lineage cannot be shown, the time source or the leap-second policy of a host that wrote that state did not
  follow the contract's scale across that lineage, or that cannot be shown, a host that wrote that state was neither an AArch64 host that met the three conditions of check 12.12's Pass nor an x86-64 host whose daemon executable and owner
  executables met the two conditions of checks 12.13 and 12.14 across that lineage,
  or that cannot be shown, an owner reader of a host that wrote that state was not bound across that lineage to the daemon's segment and the hypervisor's device as check 12.11's Pass states, or that cannot be shown, an owner process that formed a retained expiry pair did not run in the time
  namespace of its host's clock daemon, or that cannot be shown, or a host's time source or its leap-second policy does not follow the scale of a
  contract its owner processes configure or cannot be read; no source shows that a contract's rate-error bound,
  or the error bound and the drift rate a host's daemon declares, covers each host that wrote the retained state,
  across that state's lineage, and each recovering host, and the record holds no decision of the maintainers to
  accept late service under a stated clock-fault budget for that bound; no source shows that such a host does not
  suspend or that each of its suspends lasts longer than twice the suspend-bracket limit, and the record holds no
  such decision for the suspend premise; on a host of either architecture chronyd's configuration holds no `maxclockerror` line at the daemon's `--max-drift-rate`, chronyd started ahead of the last change of the file that holds that line, chronyd's configuration holds a `refclock PHC` line, or a source that chronyd can select has a `maxpoll` above 6; or a read this step owes fails or reads blocked: the gate stays closed.
- **Retry or reconcile:** The retake rule, which no check of the list reads: a change, before step 13 is signed, of any input this step
  records takes this step again: a host's architecture; its daemon's running executable, with which the daemon's
  package, version and build, its build inputs and the reading of its writer in machine order stand; its daemon's
  arguments or configuration files; any input of the four reads of chronyd of check 12.8; on AArch64, one of the two units that run the daemon and record its
  writer, as `systemctl cat` prints it, or the table of audited executables of an owner build or of the
  probe's build; an owner process's executable, by its digest, the revision it is built from or
  the commit of the reader's repair that the revision holds; a build an owner process's supervisor would start, by
  its digest; the order of starts; the paths, the settings, the user or the access an owner's reader takes, or
  the object one of those paths resolves to in the owner's mount view, by its device number and inode number; the
  deployment's evidence that binds those paths to the daemon's segment and the hypervisor's device; a host's time
  source or its leap-second policy; an owner process's configured clock contract; the deployment's records of the
  retained state's contracts and of its writing hosts' time sources and leap-second policies, daemon executables
  with the values they declared, owner executables, owner readers' bindings to the daemon's segment and the hypervisor's device and the time namespaces its writers ran in; the source of a contract's rate-error bound, of a daemon's
  declared error bound and drift rate and of a host's suspends, or the maintainers' recorded decision on them; the
  deployment revision or the change's code; or the hosts and the owner processes the deployment's configuration
  lists, the hosts of a zone's directory, short of `retired`, whose launch record shows an owner process, or the
  hosts that the read independent of both lists shows. So does a change of a time namespace
  that this step compared: a compared link, the clock daemon's `ns/time` or the starter's
  `ns/time_for_children`, that reads another value at the owner's start than it read at the probe's run; and
  the owner's own `ns/time`, which the operator reads once the owner's process runs,
  where it differs from the link the probe printed. In either
  case the three reads count as blocked and not passed, and the probe makes them again in the owner's time
  namespace. So does a change of the time namespace of a role of step 1, or of how that role is started: it voids step 1's evidence of the time namespace on its host. At the retake the operator compares again the `ns/time` link of each role of step 1 on that host, the supervisor's core, the host agent, each owner process and each standby, each by `readlink` under its process directory, with the link of the host's first process, an absent entry read as step 1 reads one, for this link and for each link this retake reads beside that of the host's first process, and records each link beside that one; a role whose link reads another text, or cannot be read, is not started, and the step reads blocked for its host. A link read from a process that an earlier launch configuration started shows the time namespace that configuration gave it, and none that a changed one gives the role's next process. So where the change alters how a role of step 1 is started, the retake takes step 1's launch evidence for that role again: the operator records the changed launch configuration as the host holds it, and the time namespace that configuration gives the role, by one of two links, each read by `readlink` and recorded beside the link of the host's first process: the `ns/time` link of a process of the role that the changed configuration started, under its process directory, or the `ns/time_for_children` link of the process that starts the role under that configuration, as step 1 reads a starter's link. The record names which of the two it holds. Where that link reads another text than the link of the host's first process, where neither link can be read, or where the changed configuration cannot be read, the role is not started under it, and the step reads blocked for its host. A record that holds the `ns/time_for_children` link stands only until the role's first process under the changed configuration runs: the operator then reads that process's own `ns/time` link by `readlink` under its process directory, beside the link of the host's first process, and records it, and a link that reads another text, or that cannot be read, takes this step again, and the step reads blocked for its host. A same-host restart of an owner process that the deploy
  gate admits under a `Start` or a `Rollback` of the release that step 11's record names, onto a build that this
  step's record holds for it so, is no change of an input of this rule. The owner reader's own observation for
  that build is the word `clock-reading` of that build's own executable, as check 12.3 states it.
  A reading the word prints ahead of a start is no reading at the start: the start judges its own again.
  The signed record stands for the inputs it holds: a change of an input this rule names, made
  behind the signature, wherever it is made, puts each host it bears on outside the record, and a host the
  deployment's configuration lists that the record does not list was never inside it. A change bears on each host
  that the changed input describes and on each host whose owner process can recover, by a restart or a takeover, a shard whose
  checkpoint or suffix an owner process of such a host writes or wrote. Behind the signature, a new deployment revision is
  such a change where it changes another input this rule names, and it is none where it changes no such input. No
  owner process is started or restarted warm on such a host, by an operator or by its supervisor, and no standby
  there takes over a shard on a nomination, until this step is taken again and step 13 is signed again. No code
  enforces that. At the signature of step 13, `{approver}` reads again, against this step's record, the deployment
  revision and the change's commit; the hosts the deployment's configuration lists, with each host of a zone's
  directory, short of `retired`, whose current launch evidence shows an owner process, and with the hosts that the
  read independent of both lists, made again then, shows to run or to be able to start an owner process, and the
  owner processes each runs, each by its served volume and its executable's digest from current launch evidence,
  which is the digest of a build the record holds for that process, and each build its supervisor would start
  there, by the same evidence, each of which the record holds for that process, with the revision that executable
  is built from and, on x86-64, the commit of the reader's repair that it holds; each listed host's architecture, its daemon's
  running executable digest, on AArch64 the two units as `systemctl cat` prints them and the entry of that digest in the table of each owner build and of the probe's build, its daemon's arguments and configuration files, the four reads of chronyd of check 12.8, its order of starts and its time
  source with its leap-second policy; the compared links of each listed host's time namespace, each
  by `readlink` under its process directory, and a starter's link as step 1 reads one: the clock daemon's `ns/time`, each running owner process's
  `ns/time` and the `ns/time_for_children` of each process that starts an owner, and, beside the `ns/time` link of the host's first process, the `ns/time` link of each role of step 1 that runs there, the supervisor's core, the host agent, each owner process and each standby, an absent entry read as step 1 reads one, for these links and for the starter's link below, and as check 12.2 reads one for the links it compares; the launch configuration of each role of step 1 whose changed start a retake of this step recorded, against that retake's record of it, and, where that record holds the `ns/time_for_children` link of the process that starts the role, that link, read again beside the link of the host's first process until the role's first process under the changed configuration has run and its own `ns/time` link is recorded; each owner process's configured clock contract and the paths, the settings,
  the user and the access its reader takes, with the objects those paths resolve to in its mount view; the deployment's evidence that binds those paths to the daemon's
  segment and the hypervisor's device; the deployment's records of the retained state's contracts and of its
  writing hosts' time sources and leap-second policies, daemon executables with the values they declared, owner
  executables, owner readers' bindings to the daemon's segment and the hypervisor's device and the time namespaces its writers ran in; and the source of each contract's rate-error bound, of each daemon's declared error bound and drift
  rate and of each host's suspends, or the maintainers' recorded decision on them: a difference, a
  compared link that reads another text than the record holds, a role of step 1 whose link, or whose starter's link that this reread reads again, reads another text than that of the host's first process and a launch configuration of a role of step 1 that reads otherwise than its retake recorded it among them, or an owner
  process on a listed host that the record does not list, takes this step again, and a value this step owes that
  cannot be read, a compared link, the link of a role of step 1 or of its starter, or a launch configuration that a retake recorded among them, blocks the signature. A deployment revision or a change's commit that differs from the record's is such a difference only where, as this rule states for a new revision behind the signature, it changes another input the rule names; `{approver}` records both as read, and does not sign where that cannot be shown. At the signature the probe takes the three reads of check 12.2 again, for each distinct set, and the word `clock-reading` is run again there, as check 12.3 states it, for each owner process and each build the record holds:
  a read that fails or reads blocked, a read 3 on an AArch64 host that does not end in `writer=admitted`, or a run of the word that does not exit 0 or cannot be made, blocks the signature. Those reads narrow the time in which a daemon can stop updating its segment, change its status or let a snapshot's void-after instant pass unseen; the warm stage's own reading at each load still decides. The reading
  of the daemon's writer in machine order of check 12.13 stands from the record at the signature for an x86-64 host: it rests on the daemon executable whose digest the
  record names, and a change of that digest takes it again with the step.
  Step 11's recheck at the same signature, whose first half is made for every change but one that enters at step 12 and whose second half for every change, confirms
  from current launch evidence that each process runs the build its record binds and that no process of the kind
  step 11 counts, beyond the record's, runs on a listed host; it reads no source revision and no commit of the
  reader's repair, which this reread reads for each owner process's executable. The record covers the daemon
  executable whose digest it names alone.

  The owner reader's own observation ahead of a start is the reading the word `clock-reading` takes, with
  the monotonic sample the word takes ahead of it, the two that `Recovery::verdict` judges. It is not the
  warm stage's deciding reading, which `recovery_sample` takes at each load with its own sample ahead of
  it. A sample taken behind a reading passes nothing of check 12.3.
  A retake of this step keeps one reading from the record: the reading of the
  daemon's writer in machine order rests on the daemon's running executable alone, so a retake for another input
  keeps it where that executable's digest reads as the record holds it, and every other reading is taken
  again. An owner process that already serves on a host a change bears on keeps serving, and the pairs it
  forms from the changed input until the retake are among those the retake's read of the retained state's
  lineage covers. A shard whose writer's host changed has no warm standby under that rule until step 13 is signed
  again, and this guide gives it no cold route: a tenure starts cold only where its record names no checkpoint
  and no suffix.
- **Rollback or roll-forward:** none.
- **Evidence:** the deployment revision and the change's commit that this step read, and under each check's number
  what that check records:
  - 12.1: the order of starts; each owner process the host runs, by its served volume and its executable's digest
    as the launch record binds it, with how the running executable was shown to have that digest, the source
    revision that executable is built from, and each build its supervisor would start there with its digest, its
    source revision and, on x86-64, the repair's commit.
  - 12.2: the paths, settings, user and access each owner process's reader takes and those the probe used for it;
    the device number and inode number of the object each of the two paths resolves to, the segment's file and
    the marker's device, in the probe's mount view and in each owner process's, or the words that the read is
    blocked;
    the three reads for each distinct set of reader inputs and maximum uncertainty, each with its result and its time against
    the daemon's start and against the start of the cache's process; each run's exit status, or the signal that ended it, with the lines it printed, its message on standard error and the words that name each of the report's four lines it did not print; the word `time-ns` of the probe's first
    line, the link of each process it was compared with and, once the owner's process runs, that process's own
    `ns/time` link, or, for each of them, the words that its `ns` directory lists another namespace entry and
    no `time`, with that listing, or the words that a link could not be read or that an `ns` directory is
    missing, cannot be listed or lists no namespace entry; and, at a retake behind a change of the time namespace of a role of step 1 or of how that role is started, and at the reread at step 13's signature, the `ns/time` link of each role of step 1 on the host, the supervisor's core, the host agent, each owner process and each standby, beside that of the host's first process, or the words that a link could not be read; and, at a retake behind a change of how a role of step 1 is started, that role's changed launch configuration and the time namespace it gives the role, by the `ns/time` link of a process of the role that the changed configuration started or by the `ns/time_for_children` link of the process that starts the role under it, named as the one or the other, beside the link of the host's first process, or the words that neither link, or the configuration, could be read; and, where that record holds the `ns/time_for_children` link, the `ns/time` link of the role's first process under the changed configuration, read once that process runs, beside the link of the host's first process, or the words that it could not be read; and, at the reread at step 13's signature, that launch configuration as read again, beside the retake's record of it, and, where that record holds the `ns/time_for_children` link, that link as read again, beside the link of the host's first process, until the role's first process under the changed configuration has run and its own `ns/time` link is recorded, or the words that it could not be read. Where an entry is absent, each clause of this item records the listings that step 1's rule takes in the links' place.
  - 12.3: each owner reader's own reading behind its construction, for the build that runs and for each build its
    supervisor would start there, with its trust, the cause the reader gives where it is untrusted, its earliest
    and latest bounds and whether a monotonic sample stood ahead of it, with the run's exit status, its whole line, the digest of the executable it ran from, and the user, the access, the mount view and the namespaces it ran in, or the words that it cannot be observed, in
    which case the line reads blocked.
  - 12.4: the scale each owner process passes to its reader beside its own contract's scale; the configured clock
    contract of each owner process that writes or can recover a shard; the contract in effect when each retained
    checkpoint or suffix was written, with the deployment's evidence of it.
  - 12.5: the deployment's record, across the lineage of the retained state, of the contract and of each writing
    host's time source and leap-second policy, daemon executable with the error bound and the drift rate it
    declared, owner executables and owner readers' bindings to the daemon's segment and the hypervisor's device, and, for each owner process that formed a retained expiry pair, of the
    time namespace it ran in beside that of its host's clock daemon, or the words that no record holds it, in
    which case the line reads blocked.
  - 12.6: the host's time source and its leap-second policy.
  - 12.7: that contract's `rate_error_ppb`; its `provenance`; the read of the source the provenance names, with
    what it shows of each host that wrote the retained state and of each recovering host, or the words that no
    source shows the bound, which the record carries to step 13's decision in those words, or the words that the
    read was not made beside a recorded decision; and, where no source shows the bound, the maintainers' recorded
    decision to accept late service with its stated clock-fault budget, or the words that none is recorded, in
    which case the line reads blocked.
  - 12.8: the error bound and the drift rate the daemon declares; the read of the source that shows that they
    hold the realtime error of each host that wrote the retained state, across that state's lineage, and of each
    recovering host, or the words that no source shows them, or the words that the read was not made beside a
    recorded decision; and, where no source shows them, the maintainers' recorded decision to accept late service
    with its stated clock-fault budget, or the words that none is recorded, in which case the line reads blocked; and for each host what `chronyd -p` printed for `maxclockerror` and for `refclock`, the file that holds the line with its last change beside chronyd's start, the daemon's `--max-drift-rate`, and each source that chronyd can select with its `maxpoll`.
  - 12.9: the suspend-bracket limit each owner process passes to its reader, with the read of the source that
    shows that each host that wrote the retained state and each recovering host does not suspend or suspends for
    longer than twice that limit, or the words that no source shows it, or the words that the read was not made
    beside a recorded decision; and, where no source shows it, the maintainers' recorded decision to accept late
    service with its stated clock-fault budget for the suspend premise, or the words that none is recorded, in
    which case the line reads blocked.
  - 12.10: the read, independent of the deployment's configuration and the zones' directories, of the hosts that
    run or can start an owner process, with each host it shows outside this step's record, or the words that the
    read cannot be made, in which case the line reads blocked.
  - 12.11: the deployment's evidence, or a reference to it, that binds each owner reader's paths to the daemon's
    segment and the hypervisor's device, with the daemon unit's `RuntimeDirectory=` and
    `RuntimeDirectoryPreserve=` settings or what else keeps the segment's file across a stop of the daemon.
  - 12.12: for each host its architecture; for each AArch64 host of a warm deployment, the digest of the
    daemon's running executable, the entry of that digest in the table of each owner build the record holds
    and of the probe's build, each by the build's source revision, the two units as `systemctl cat` prints
    them on the host, what the three reads of the check's premises printed, the record's line, and the probe run whose read 3 is trusted and ends in
    `writer=admitted`.
  - 12.13: the daemon's package, version and build, or the words that no package is deployed; for an executable
    built from source its source revision, lock, profile and toolchain; the running executable's digest; the
    daemon's arguments and configuration files; and on x86-64 the reading of the executable in machine order whose
    digest the running executable's digest equals, with the order it shows.
  - 12.14: on x86-64, for each owner process's executable, the revision it is built from and the commit at which a
    reader that refuses a read spanning a restart of the daemon landed, and what `stat -f -c %T` printed for the segment's path, with the line read blocked where
    that revision does not hold the commit, where the record names no such commit, where the file system is no tmpfs, or
    where one of them cannot be read.

### Step 13: Decide

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** steps 1 to 12 hold with evidence, a step whose Precondition reads false for the change
  holding by the record of that reading, but for a step that the change takes again for a changed recorded input, as the Applies to row states.
  Such a step holds by a new pass of its Action, with every reading that the Action asks for but the one that step 12's retake rule keeps from the record, which no record of a false Precondition stands for. For a change that does not run from step 1, each step it does not take holds by the signed record of its last take. That record carries no result of step 1 on the time namespace past a recorded change, on a host, of a compared time-namespace link or of how a role of step 1 is started: behind such a change the result holds for that host only by the comparison of each role of step 1 with the host's first process that step 12's retake and its reread at the signature make, and behind a change of how a role is started only with the retake's record of the changed launch configuration, which the reread reads again, and of the time namespace that configuration gives the role.
- **Target proof:** the change's commit; the launch record of each host step 11 lists, read again at the
  signature as step 11's Target proof reads it; the build each zone's reconciler service runs and each reconciler executable the service's deployment can start, read again then by the read step 11 marks `TBD - BLOCKS EXECUTION`; the set of retired hosts and each retired host's deployment record, read again then for step 11's retired-host evidence rule; and the inputs of step 12's reread, as step 12's sentence on that
  reread names them.
- **Action:** `{escalation_owner}` decides whether the change ships; `{approver}` makes both halves of step 11's
  recheck from current launch evidence, that each recorded binding still holds and that no process that reads or
  writes a format family runs on a listed host beyond those step 11's deployment evidence lists, and step 12's reread, and signs the record only where the two halves and the reread hold. The first half takes in the reconciler: the build each zone's reconciler service runs and the set of reconciler executables its deployment can start equal those step 11 recorded with their comparisons and their reads of the shard records; on a difference step 11 is taken again, and where that set cannot be read `{approver}` does not sign. Beside the two halves, for every change, one that enters at step 12 among them, `{approver}` makes the check of step 11's retired-host evidence rule on the records read again then, against the release id and the target digest that the format comparison record of step 11's last take names, and on a mismatch does not sign until step 11's read of that host is taken again and passes. The rest of step 11's last take stands only where no input that step 11's Action takes the step again for has changed since that take; where one has, a directory version or the deployment revision that a retirement behind that take changed among them, step 11 is taken again whole and this step decides on the new records. For a change that enters at step 12, `{approver}` makes
  step 12's reread and the second half of step 11's recheck, against the deployment evidence of step 11's last take, and signs where both hold: this step's clauses on the first half of step 11's recheck apply to every other
  change.
  For a change that does not take step 12, step 12's reread reads against step 12's record of the
  last signature that holds one; where no signature holds one, the reread is not made and the record says so.
- **Expected invariant:** the record names both persons and the commit, and both halves of step 11's recheck and
  step 12's reread hold; for a change that enters at step 12, the record names both persons and the commit, and
  step 12's reread and the second half of step 11's recheck hold. For every change the check of step 11's retired-host evidence rule holds as well.
  For a change that does not take step 12, that reread holds against step 12's record of the last
  signature that holds one, or the record says that no signature holds one.
- **Timeout:** none.
- **Deviation:** a changed binding, the build of a zone's reconciler service and each reconciler executable its deployment can start among the bindings, or a process beyond
  those step 11's deployment evidence lists: `{approver}` does not sign, and step 11 is taken again; a binding that cannot be shown: `{approver}` does not sign; a mismatch under step 11's retired-host evidence rule, a record of a retired host that cannot be read again among them: `{approver}` does not sign, and step 11's read of that host is taken again, or step 11 whole where this step's Action calls for it; a source of the set of retired hosts that cannot be read, a zone's directory version or the deployment's record of the hosts retired from it: `{approver}` does not sign until the source is read and the whole check of step 11's retired-host evidence rule is made again; a difference in step 12's reread, or
  an owner process on a listed host that step 12's record does not list: `{approver}` does not sign, and step 12
  is taken again; a value of that reread that cannot be read: `{approver}` does not sign. For a change that
  enters at step 12 the cases on a binding do not arise, since the first half of step 11's
  recheck is not made for it; the case on a process beyond that evidence's, the case on a retired host's entry and the cases on step 12's reread hold as they stand.
  For a change that does not take step 12, a difference in the reread against the last signature's
  record is a change of an input behind that signature: `{approver}` does not sign, and step 12 is taken again
  as for such a change. A binding that moved to the target of the release step 11's format comparison record names, with that release's wave, still holds, as step 11's Action states.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** a gate opened in production is closed by a later change; ownership writes made in
  between stay.
  A part that ships, or is wired or enabled, under a gate an earlier change opened is withdrawn or disabled by a
  later change, and so is a caller of an ungated pairing write; the ownership and pairing writes made in between
  stay. A change, behind the signature, of an input that step 12's retake rule names has no rollback of its own:
  a later change that restores the input is a change of that input, which takes each step that the Applies to row selects, and then this step once.
- **Evidence:** the signed record; the current launch evidence of every host step 11 lists; the build each zone's reconciler service runs and each reconciler executable the service's deployment can start, as read at the signature; `{approver}`'s
  recheck of each recorded binding against it; `{approver}`'s check of step 11's retired-host evidence rule, with the records as read again and each mismatch; `{approver}`'s recorded finding that no process beyond those step 11's
  deployment evidence lists reads or writes a format family on a listed host; and step 12's reread; for a change that enters
  at step 12, the signed record, the current launch evidence that step 12's reread reads, that reread, with its comparison of each role of step 1 with the host's first process and its reading of each launch configuration a retake recorded against that record, `{approver}`'s recorded finding on a process beyond those step 11's deployment evidence lists and `{approver}`'s check of step 11's retired-host evidence rule.
  For a change that does not take step 12, the signature whose record of step 12 the reread read
  against, or the words that no signature holds one.
