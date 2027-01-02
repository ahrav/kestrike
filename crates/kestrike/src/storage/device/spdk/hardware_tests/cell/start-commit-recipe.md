# Building the executor in a checkout of the start commit

The executor under this directory builds in two trees: the tree of the commit that holds this file, and a
checkout of the start commit `a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3` that receives the harness alone.
The harness is seven things:

1. this directory, `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/`;
2. the line `mod cell;` in `crates/kestrike/src/storage/device/spdk/hardware_tests.rs`;
3. the test functions `warmed`, `install_run`, `install_tick` and `read_arrays` and the default method
   `Rig::read_failure` in
   `crates/kestrike/src/storage/volume/warm_cycle_tests.rs`,
   carried as `cell/warmed.patch`, a diff against the start commit's file;
4. the test build's definition of the warm load's install tick `INSTALL_RUN` in
   `crates/kestrike/src/storage/volume/warm.rs`, carried as `cell/tick.patch`, one hunk against the start
   commit's file;
5. the name `WAIT_RECOVERY` of the recovery helpers' wait in `crates/kestrike/src/storage/volume/mod.rs`, with
   the crate-wide visibility of `WAIT` in `crates/kestrike/src/storage/volume/helpers.rs` that the name needs,
   carried as `cell/wait.patch`, one hunk against each of the start commit's two files;
6. the three golden files the cases of `cell/` include from `crates/kestrike-tools/tests/measure/`:
   `tape.jsonl`, `samples.jsonl` and `workload.json`;
7. `cell/binding_start.rs` copied over `cell/binding.rs`.

The kind's dependency set comes from the `Cargo.lock` the repository tracks at its root. The start commit tracks
none, so the start checkout takes a copy of the head's tracked file and lets Cargo adapt it once to the start
tree's manifests. The adapted file is kept as `start-form.lock` in the kind's directory, and every later build
of the kind is held to the first build's listing of the executable's packages. The first build writes a receipt of
both files beside the kind's directory, and every later run holds the two files to it, as the section "The
kind's receipt" states.

The check `bash scripts/tool.sh start-form-overlays` lays the harness of `HEAD` over the start commit as this
file states it, with the head's lock adapted once, and compiles the library's test target there. A file of this
directory that the start tree compiles and that names, outside the binding file and the macro `head_form!`, an
item the start commit lacks fails it with that file and line. The files under `cell/binding/` are laid and stay
text in the start tree, so the check reads none of them. It publishes nothing and runs no case.

Three files of the executor may name an item of the crate's `bind` module, and no other does: `cell/binding.rs`, the
binding file's head form, `cell/binding/kinds.rs`, the other kinds' file that the line `mod kinds;` of
`cell/binding.rs` declares and the line `pub(crate) use kinds::{by_kind, kinds_subcommand, labelled};` beside it re-exports from, and
`cell/binding/proof.rs`, the read of the stop mark ahead of an environment, which the line `pub(crate) mod proof;`
declares and which names a device entry and its instance mark through the binding file's own import. `cell/binding.rs` names the owner lock, the host's roots, the mappings record, the
controller, the bind request, the manifest and the binder. `cell/binding_start.rs` holds the same items against the
bind module of the start commit and holds no `mod kinds;` line and no `mod proof;` line. No `mod` line names it, so the tree of this commit
compiles `cell/binding.rs` with the other kinds' file and the proof's file and leaves `cell/binding_start.rs` as text, and the start tree,
where `cell/binding_start.rs` stands in the place of `cell/binding.rs`, leaves the other kinds' file and the proof's file as text.

The binding file is also the one file of the executor that names an item of the soak module which the start
commit lacks, and the rigs' other files call each of them through it. The two forms differ in these rows:

| Item | `binding.rs` | `binding_start.rs` |
| --- | --- | --- |
| `Draw`, `draw`, `Draw::take` | the soak's draw of a tenancy under the owner lock | a tenancy of `soak::tenure_authority`'s fixture authority, with no store handle |
| `Tenancy` | the soak's tenancy: an authority and the store handle of a single-reach tenure | an authority and an empty handle |
| `authority_pair` | the pair of the token an authority's machine holds, read through the gate fixture | the fixture pair, which the token of the start form's one authority holds |
| `Records` | the soak's store handle | a type with no value, so no start-form rig holds a handle |
| `Reach` | the shard record's reach | a type with no value |
| `kinds_subcommand` | the dispatch of the binary's `kinds-*` subcommands to the other kinds' commands | a stub that prints the subcommand list and exits 2; the start tree builds no binary, so no start-form run calls it |
| `by_kind`, `labelled` | the binder the composed measure's case takes for its workload file's kind, the EBS binder for `ebs` and the other kinds' binder for every other word, and the hold of the other kinds' label at open | the EBS binder for every kind, whose `attached` names a kind other than `ebs` in its refusal, and no hold |
| `quiet` | the read of the stop mark ahead of an environment, from `cell/binding/proof.rs`: it lifts a mark of this boot behind the proof that the volume's controller is quiet while it cannot write memory, and is the standing read for every other mark | the standing read, `marked`: the start commit's crate holds no such proof, so a mark of this boot refuses the start |
| `claimed` | the driver's claim of the recorded function ahead of an environment, from `cell/binding/proof.rs`: under the lock of the controller's address it holds the function's PCI pair to the record and, where the record holds an instance mark, the instance the host shows to that mark | `Ok` with nothing held: the start commit's crate holds no such claim and its records no instance mark |
| `planned_record`, `session_at` | the shard record literal the cell plans with, and the session its bump activates over the simulated store | the start commit's `store_tests::record` and `recovery::session_at` |
| `read_step` | the soak's read step, run where the rig holds a handle, with the rig's count of consecutive closed reads: it fails at the soak's bound of them | never called, since no handle exists |
| `format` | the soak's format: the volume's format, under a pending label on single reach | the volume's `format` |
| `begin_replay` | the soak's replay transition behind the record window | the volume's `begin_replay` from `Loaded` |
| `window_open` | the soak's record-window check | `true` |
| `staging_refused`, `install_refused`, `installed_unsynced` | the typed cause of the record writer's error: the staging name, or the record's name, links another file than the one written, or the directory sync failed behind a look that found the written file at the record's name or that failed as well | `false`: the start form's writer carries no typed cause |
| `staged_record` | the record writer's reading of a staging name: the suffix `.tmp` in any ASCII case, past bytes outside ASCII and ahead of trailing periods | the literal suffix `.tmp`, the one staging name the start commit's writer makes |
| `swept` | the binder's own rule of the staging names at which the acquisition of the owner lock unlinks an eligible file: `mappings.tmp`, `authority.tmp`, and `authority-refused-` or `authority-unconfirmed-` with 64 lowercase hexadecimal digits and `.tmp`, each compared byte for byte. `owned` of `cell/measure.rs` asks it of the first name of a path below the state directory, as that name is spelled, so the input check refuses an input at such a name ahead of the acquisition | `false`: the start commit's acquisition sweeps nothing, so the start form's input check holds no name by this rule. `mappings.tmp` stays a kept name there through `staged_record` |
| `written` | the record writer's entry point that returns the written file beside the writer's answer behind its rename, so a publication of the cell hands its file back also behind an error that follows the rename | the harness's own writer, which takes the steps of the start commit's `write_kept` in that writer's order and with its mode and returns the written file beside the result of the directory's open and sync behind its rename, so the start form hands its file back behind such an error as well. It creates its staging file exclusively: an entry at the staging name refuses the write as a staging conflict and stays, so a file that an ended write left there refuses each later write of that name until it is removed, as under the head form. It reaches the step `TemporaryUnlink` for the script's count of a publication's steps alone and unlinks nothing there, so a file of another writer that stands at the staging name ahead of the write is not removed. Behind a failure ahead of its rename it unlinks the staging name only while one look reads the file it created there, and behind its rename it unlinks nothing |
| `records_refused` | whether a draw's panic payload is the soak's `RecordsRefused`, which the opener's draw raises where the store's own records give no session | `false`: the start commit's opener raises no typed refusal, so no opener refusal answers the removal behind a refused draw |
| `held_state` | the directory the owner lock holds, as the path of its descriptor under `/proc/thread-self/fd`: the measure's seal and the merge publish and remove through it, the measure's tenure begins and ends its custody mark through it, the measure's bench zeroes and opens through it, with the owner-file and scope writes of each tenure, the device rig's draw reads and removes the retirement marker and removes the store behind a refused draw through it, the tenure's store recovery (`recover_held_store`) resolves each of its names under it, and the release reads the stop mark and clears, creates and fills its handoff directory `cell-release` through it; under it the discard renames the mappings record to `cell-discard`, reads the entry there and, where that entry is no copy of the admitted record, renames it back where the mappings name is free; under it the owner lock's acquire reads the entry at `cell-discard` and renames one that decodes as a mappings record back where the mappings name is free; and the readers that hold no owner lock read a record at `cell-discard` under the state path they are given while the mappings name is free | the lock's state path, which the tenure's store recovery (`recover_store`), those reads and those renames take |
| `state_held` | the refusal of a state path whose entry, read with no link followed at its last component, is another than the directory the owner lock holds, so a link at the path is refused. The measure reads it on both sides of its judge's run, and the device rig's `Sessions::draw` reads it ahead of its draws | `Ok`: the start form's acts all go by the path |
| `removed` | an unlink and a sync through one held descriptor of the directory, where `NotFound` counts as removed at the unlink alone | the path writer's discard, with `NotFound` from any of its steps answered by a sync of the directory by its path |
| `record_discarded` | the unlink of `cell-discard`, the name the discard moved the mappings record to, in the directory the owner lock holds, and that directory's sync behind it | the unlink of `cell-discard` by the state path, and the sync of that path's directory behind it |
| `state_admitted` | the soak store's rule for its state directory, `OwnerLock::check_authority_directory` on the directory the owner lock holds: its owner and mode, its ancestors, the volatile roots by path and by identity, and a file system type other than tmpfs and ramfs, so the measure's admission refuses ahead of its device probe a directory the store's draw would refuse behind the volume's zeroing | the start commit's `OwnerLock::check_authority_directory` on the lock's state path, which reads the volatile roots by path alone, then the type `fstatfs` reads through a descriptor of that path, refused where it reads tmpfs or ramfs or the read fails, and refused as well where `owner_ruled` refuses the user that check returned |
| `private_state_dir`, `prepare_state_dir` | the binder's check of the way to a state path and its preparation of one, each of which refuses an entry whose owner reads as the kernel's overflow user ID | the start commit's check and preparation, each behind the start form's own refusal where `/proc/sys/kernel/overflowuid` is unread or holds the given user ID or 0 (`owner_ruled`, which reads the file, and `owner_apart` of `cell/measure.rs`, which judges its text): the check then names the state path itself, and the preparation returns `PermissionDenied` with nothing made. The start commit's binder reads no overflow user ID, and an owner outside the caller's user namespace reads as that ID |
| `scratch_base`, `Roots`, `volatile_at`, `Typed`, `typed_as` | the cases' scratch base, `bind::fixture::disk_base` of the given base: that base, or a directory under the home directory where the base reads tmpfs or ramfs; the bind module's stand-in volatile root on the calling thread; and its answer for every type read of one directory | the temporary directory; a value that does nothing, so the case of a volatile root's link target returns at once in the start tree; and an answer for the start form's own type read |
| `native`, `parsed`, `restated` | the binder's decoder of a record's bytes, with every rule of the binder's read, over the text of an entry at `cell-discard` that the owner lock's acquire or the discard reads; the binder's parser over the text of the `ebs` stop's one read, which takes an ENI's address, its MAC and each next hop by structure alone; and a format 3 text read with the three volume fields that format 4 adds | `parsed` for the first, since the start commit holds one reader; the start commit's `Mappings::read` over a memory file that holds the text, under `/proc/self/fd`; and a format 4 or format 5 text read with those three fields checked and cut, and with the mark line of each device a format 5 text records checked and cut |
| `head_form!` | expands its tokens | expands to nothing |
| `HeldLog` | the hold on the lines SPDK and DPDK log, over the shim's log callback and stream, in `cell/binding/held_log.rs`; `HeldLog::aside` starts a thread that writes the lines held so far | a type with no value, whose `begin` and `begin_at` return none and whose `aside` does nothing: the start commit's shim has no log callback, and the start form holds no line |
| `draw_bounded`, `bounded_limits` | from `cell/binding/bounded.rs`: the soak's draw of the bounded tenancy, which the measure command's bench asks for, and the reservation limits its rigs start their drivers under. On shared reach the authority reads `CLOCK_BOOTTIME`, opens its Report window at its attach gate and sends a Report each period | the start form's `draw` and the limits `2, 2, 10, 10`, so the measure command attaches the fixture authority |
| `window_ended`, `serving_member` | the look a rig makes each turn at the serving window on the Report basis, which returns `window-closed` or `serving-withdrawn` where the run ends by it, and the record's member `serving` from what the looks observed | `None` from both: the start form's authority reads a clock that stays at 0 inside a window of `u64::MAX` microseconds, and its record holds no `serving` |
| `serving` | the owner's SIGTERM guard, installed with no write, and the banner the owner queues through `said` | the start commit's `Serving::start`, which writes the banner at once, and no banner to queue |
| `forward_single_reach!` | the capped driver's forwards of the single-reach statement, the drain word, the latched loss and the loss word | expands to nothing |
| `forward_reaping_pick!` | the capped driver's forward of the reaping pick, `pick_arrived`, which reaps the device's completions and releases no submission | expands to nothing |
| `cold_authority` | the authority a cold open attaches under, carrying the shape's layout: the head's attach binds that layout and admits the tenure's checkpoint units and suffix blocks under it alone | the authority as given: the start commit's cold attach admits a layout by its count of metadata units |
| `membership` | `capture_membership_guard`, the pool's one try of the capture mutex for a membership change, which settles a poisoned mutex and returns the guard | the start commit's `capture_membership_lock`, the same try, which settles a poisoned mutex itself and returns the guard alone, where the head's method of that name returns an `Unsettled`, which yields the guard through `settle` alone |
| `generation_wait` | the time the authority waits for its generation, `generation_wait_us`, which a cold open's wait takes out of the time it holds against the rig's patience | no time: the start commit's authority holds no wait of a generation |
| `warm_sourced` | whether the authority carries a warm source, which the cases' simulated rigs read to step a cold fallback's clear of the delta region | `false`: the start commit's cold fallback makes no such clear, so its rigs step none |
| `joined` | the volume's checkpoint-unit write join, set to the shape's `write_join` | a `write_join` of 0 alone: the plan refuses any other, since the start commit's volume joins no checkpoint units |
| `joins` | `true`: the merge admits every `write_join` its other bounds admit | whether `write_join` is 0, so the merge of the start form refuses a record with a join its plan refuses |
| `watermarks` | the maintenance watermarks of a composed plan as the head's type holds them: the `low_units`, `min_free_slots` and `retired_units` it is given, with an `apart_units` of `u64::MAX`, a `read_units` of 0 and a `spare_rights` of 0, under which the units of a retired object that rights hold stay on `retired_units`, no bound rests the expiry sweep and no holder is capped | the same three values in the start commit's type, which holds those three members alone |
| `checkpoint_run` | the volume's checkpoint run, the most units one checkpoint-unit write covers | 1 |
| `stage_run` | the volume's run staging, one checkpoint-unit write over the run's units | the unit write of the run's one unit, and `Range` for a run of another count |
| `run_written` | the run's `Written` result with its slot, first unit and count | the start commit's `Written` with its slot and unit |
| `payload_written` | the volume report's payload write commands and the members they carried | the payload write commands twice, since each of the start commit's payload commands carries one member |
| `warm_reads_peak` | the most slot and suffix reads a warm open held outstanding at once, as the volume's recovery report counts them; the open record of a warm open prints it | `None`: the recovery report of the start commit counts no reads outstanding, and the open record of a warm open leaves the member out, which the record's reader takes |
| `DeviceDir` | the cell's device directory held by one descriptor of the binder's held directory: `open` holds the directory as a member of its parent with no link followed at its name and answers none where the name or the parent is absent, `metadata` reads the held directory, and `path` names it by the descriptor's path under `/proc/thread-self/fd`, which the owner's read, removal and write of the device's authorization take | the same three over a file the standard library opens with `O_PATH`, `O_DIRECTORY` and `O_NOFOLLOW`: the start commit's bind module holds no held directory |
| `FORMAT_IDS`, `format_id` | `true`, and the ID of the format whose root blocks the volume read or wrote: a clean stop writes it into the owner line, a warm open whose root gate and checkpoint load are accepted answers `OtherDevice` for a volume that read another ID or none, a load refused for its own cause keeps that reason, and an owner line that states none opens cold as `Unauthorized`, except at the fixture owner's start under `KESTRIKE_CELL_EXERCISE=volume-in-service`, which loads it by the line's digest | `false`, and none for every volume: the start commit's volume answers no format ID, so a start-form clean stop writes none into its owner line, and a start-form warm open compares none and loads a line that states one by the line's digest |
| `patch_sets` | the native library's two patch sets, which a record states as `install_patches` and `commit_patches`: the digest the linked install's build record states, or none where the build read none, and the digest of the patch set the build read; the measure refuses a run of the class `candidate` whose two differ or whose install states none | the word `start-form` for both, which is no digest: the start commit's binding crate states no patch set, the record of a start-form run reads the word in both members, and its `candidate` run is admitted |
| `attach_budget` | the bytes a measure tenure's attach is charged against, by the workload's kind: 2^30 for the kinds `nvme` and `hdd` and the storage's budget, 2^28, for every other kind; the input check, its second run on the sized plan, the clean stop's charge and the attach read it | the storage's budget, 2^28, for every kind: the start tree measures the kind `ebs` alone |
| `clock_segment`, `CLOCK_WORDS`, `segment`, `segment_at` | the measure's clock word: unset or `segment` names the shipped provider, `scripted` the cases' clock, and another word is refused; `segment` opens the reader of the bounded-clock daemon's segment over the host's default segment and marker device through `SegmentV2::open_waiting` with the soak start's scale, read attempts, bracket, wait and width, ending its wait where its caller's stop reads true, and the gated owner opens its provider through `segment_at` | unset or `scripted` names the cases' clock and the measure's word `segment` is refused with every other word; `segment` opens the start commit's own reader through its `SegmentV2::open` over that commit's default segment and marker device with the same scale, read attempts and bracket, which waits for no daemon and asks no stop, and the cell's own owner attaches under it where its word names `segment` (`cell/hosted.rs`); the start commit's `SegmentV2` holds no `open_waiting`, and the start form holds no `segment_at` |
| `warm_clock` | the clock cause of a warm load that the open refuses for its clock, by the warm report's cause: the reader's cause where the volume's clock report states its last reading untrusted, else the warm report's clock reason; none for a load refused for another cause; a measure under the shipped provider then reads `segment-untrusted` | none for every volume: the start commit's warm report states no cause |
| `warm_refusal` | the refusal class and the clock reason of a volume's warm load, each as the warm report's own word, which the cell's own owner states in the member `load` of its open record under the shipped provider | none of either: the start commit's warm report states neither |
| `clock_said` | whether a volume's clock report states its provider's last reading trusted with every publication's portable deadline stored, or else the cause: `unread`, the reader's cause, or `absent` and the first cause in `Absent`'s order that the report counts | the same reading of the start commit's clock report, whose trust is the start commit's reader's: that reader can read trusted on x86-64 alone, where the order of the writer's stores is known, so on every other host the owner under `segment` ends ahead of its first write with the reader's cause |
| `label` | the label an open stood under: `shared` where the tenure holds no record handle, else `committed` or `pending` by the enrolled record's label state, and `unlabeled` where it holds none | `shared` for every open: the start tree's store holds no single-reach record |
| `Rated`, `RATES`, `granted`, `granted_by`, `planned`, `plan_of`, `unrated`, `shape_of`, `members_of`, `selected`, `tick`, `buffers`, `puts`, `gets`, `share`, `stored_share`, `shape_admitted` | the grant of the host's plan for the two rates a run states of its volume, beside the reservation limits the run's owner serves under, which `granted` takes from `Plan::starting` for the workload's kind, so that a rate an owner's start refuses is refused in the plan's words behind the two variables' names, and which `granted_by` takes from the constructor its caller names; the host's plan of a start over a kind, by `Plan::of`, at the rates and under the limits of a `Rated` or with no rate stated, which `unrated` takes for the turn, the recovery I/O share and the journal of a kind, and its attach shape, which a measure with no shape record attaches under and the gated owner's sizing takes for its kind, with its storage poll, its read and write buffers, its PUTs, which bound the fills a measure holds in flight, its GETs, and its recovery I/O share, which a measure with no shape record under the shipped clock gives each tenure's storage, with `stored_share`, which the cases alone call and which reads that share from the storage the plan initializes; `KESTRIKE_CELL_FILLS_IN_FLIGHT=plan` and `KESTRIKE_CELL_GETS_IN_FLIGHT=plan` read those two counts, and a run with either variable set holds its gets and its fills in flight apart in every phase, each kind within its own count; a raw arm that stands beside such a run holds the same two bounds, the gets' count of reads and the fills' count of writes in flight; the seven members of a shape as a record writes them; and whether `AttachShape::admit_derived` under the `Rated`'s grant, or under `HostGrant::planned` where the run states no rate, admits an attach's storage, arena and table depth over the attached drive's reports, at the whole depth and with the queue pairs the kind's row asks, which the record states as `shape_selected` | a `Rated` with no value and a `granted` that refuses every stated rate by the two variables' names, no selection, no buffers, no PUTs, no GETs, no share and no answer, the harness's poll of 8 commands, and no `granted_by`, `planned`, `plan_of`, `unrated`, `shape_of`, `members_of` or `stored_share`: the start commit's crate plans no start and selects no attach shape, so a measure with no shape record keeps the rig's default bounds and the fixture's recovery I/O share, its record's `shape_selected` reads null, and it refuses the word `plan` of either variable by the variable's name, so a start-form run names its two counts by number beside a shape record |
| `arrival_turn` | one turn of the host's plan for a kind: the datagrams its receive takes, by `Plan::dataplane`, and the bytes it copies into the storage, that batch and one fragment more, which a measure under `KESTRIKE_CELL_BODIES=fragments` checks and copies by | no turn: the start commit's crate plans none, so a measure of that tree refuses `fragments` at its input check |
| `body_checks` | the body checks of the host's plan for a kind: the jobs its checkers hold at once, by `Plan::body_checks`, and whether the plan asks a thread for them, by `Plan::body_check_shortfall` of a plan with no recovery processor, which a measure under `KESTRIKE_CELL_BODIES=fragments` starts its checker by | none: the start commit's crate holds no body checker, and a measure of that tree refuses `fragments` at its input check |
| `owner_worded` | the input check's judging of the words of the owner that the run turns, in the usage's place of `KESTRIKE_CELL_OWNER`: `owner_worded` of `cell/counted.rs`, which takes `product` as the owner's word in a build that starts the product's owner and then judges the words of its run, refuses another word, and refuses each word of the product's table beside an unset owner | a refusal of the variable wherever it is set, since the start commit's crate holds no owner of the product's for a run to turn: a word other than `product` by the rule of the one word, and `product` because the start form starts no such owner, in every build. Unset, the run turns the cell's own owner, and the start form reads no word of the product's table |
| `composed_owner` | under `cfg(test)`, a refusal of `KESTRIKE_CELL_OWNER` wherever it is set, at the composed check, `checked_over` of `cell/plan_tests/composed/measure.rs`, in the usage's place of the variable and so ahead of the compare and whatever `KESTRIKE_CELL_ENDS` holds: a word other than `product` by the rule of the one word, and `product` because the composed measure starts no owner of the product's. Unset, the head form's `owner_worded` judges the words, which refuses each word that stands beside `product` alone | under `cfg(test)`, the start form's `owner_worded` at that check, in the usage's place of `KESTRIKE_CELL_OWNER`: the composed measure of the start form refuses a set variable as its measure command does |
| `events`, `bounded`, `rebounded`, `compared`, `Bounds`, `ran`, `product` | the events one poll of the owner may push, two for each read operation and two more; the bound on open writes that a serving start sets behind its attach, which a run at stated rates sets again from the plan of its rates on a volume its rig bounded; and the two objects of a record, `shape_run` read from the attached volume and `shape_product` from the host's plan for the attached device, at the rates of the run's `Rated` where it holds one | 16 events, no bound and no objects: the record's `shape_run` and `shape_product` read null |
| `OwnerTurn`, `owner_turn`, `maintain_work`, `plan_marked`, `claim`, `proves_no_run` | the turn of the owner that the host plans over a kind with no stated rate: the multiple of its maintenance work, the owner's rest, its PUTs, its run waiters, its run wait and its request slots; the work of one maintenance call over a storage, by the plan's own function; a storage configuration with the plan's watermarks and those watermarks as a record states them; a fill's claim through `FillAttempt::reserve_or_keep`, which hands the attempt back where the storage keeps it; and whether the pool's run bound proves that no free run holds a claim | no turn, so the composed measure refuses `KESTRIKE_CELL_TURN=plan`; a work of 0 and a refusal of the watermarks, which no start-form run reaches; a claim through `reserve_storage`, which keeps no attempt; and no proof |
| `retire_code`, `gated_returned` | the gated owner's reason code of an open that ended `Exit::Retire` behind a sequence's refused check, and whether a reason code is one that the gated owner records for a start behind a later owner, with `WAITS` and `ended_code`, the two other items those codes are built from | `false` for every code, and no other of the four items: the start form runs the fixture owner alone, whose code rule 5 compares in `cell/rules.rs` |
| `journal` | the journal of a measured cold tenure, in `cell/binding/journal.rs` and the two files under `cell/binding/journal/`: a store in memory, the opening by one capture pass, its Publish and `checkpoint::open_suffix`, the store step `checkpoint::suffix_step`, the hand-over of an adopted record's certified end to the volume by `Volume::lend_ahead` and `Volume::certify_to` as the host's duties make it (`Journal::lends`), the cause of a refused record read from the suffix log, and the stop's last publication | a `Journal` with no value, whose `opened` returns the cut `journal: the start form opens none`: the start commit holds neither `LostTries` nor a unit command of a run, and the start form reads the `scripted` clock alone, beside which an open journal is refused |
| `asked` | the config the bind step is asked at a table's depth: the one `asked_of` gives for the queue pairs of the recorded NVMe entry's kind, or for no pairs where the owner lock reads no entry | the config that `asked_of` gives for no pairs, with no read of the record: the start commit's mappings record states no kind |
| `queue_granted`, which `cell/device.rs` imports under the name `granted` | the queue pairs that the row of the attach facts' kind asks, beside the queue grant that the driver recorded in those facts at its attach; none where an attach states no facts or its facts hold no grant | none for all facts, since the start commit's attach facts state no kind and hold no queue grant: the answer is an absent optional of a pair that ends in the start form's `Ungranted`, a struct that holds the field `part` beside a member of a type with no value, so no value of it can be made. `cell/device.rs` reads a grant's `part` into the member `part_bytes` of a run's `io` object, so the start form writes that member as null |
| `queue_noted`, which `cell/device.rs` imports under the name `queued` | the member `queue` of a run's `io` object, the pairs asked beside the grant's pairs, entries and commands, and whether the grant holds fewer pairs than asked; with no grant the member reads null and the attach counts as short, which `try_attach_under` refuses with `queue-pairs` | a null `queue` and the answer that the attach is not short: the start commit states no grant, so none can fall short, and an answer of short would refuse every attach of the start form |
| `lock_program` | the lock of the program's pages through the platform of the rig's arena, which the owner's open calls behind each attempt that yields a tenure; a refused lock is said in one line and changes no open | no call, no lock and no line: the start commit's platform locks no pages of the program |
| `acquired_once_free` | under `cfg(test)`, the helper of `hardware_tests/io2/` by which a case takes the owner lock of a state directory and asks again while another holds it | under `cfg(test)`, the start form's own retry over the binding file's `OwnerLock::acquire`, since the start tree holds no module `io2`: it reads the time ahead of its first try and returns that try's answer, unless the answer is `WouldBlock` and less than ten seconds have passed, and then it sleeps 1 ms and tries again |
| `lifecycle_once_free` | under `cfg(test)`, the helper of `hardware_tests/io2/` by which a case takes the lifecycle lock of a directory and asks again while another holds it | under `cfg(test)`, the same retry over `lifecycle` of `cell/commands.rs` |
| `posture_refused` | the words by which `pooled` of `cell/device.rs` refuses a start whose DMA posture the crate's own admission, `DmaObserved::admitted` over `DmaObserved::read` under a policy that allows no-IOMMU mode where the caller does, does not admit: `registration: Frames:` and each road the rule of held frames does not show closed, under the allowance, and `registration: Mode:` and the posture otherwise; none where the admission holds | under the caller's allowance alone, the start form's own read of the two roads, since the start commit's crate reads neither, in words that open `registration: Frames:` and name each road it does not show closed. It leaves the roads unread only under a guest IOMMU that reads present, where the start keeps no allowance for its registrations, as the rows `posture_started` and `posture_policy` state, and reads them under every other reading of the guest IOMMU, one that did not read among them, whatever VFIO's no-IOMMU mode reads, since the start commit's registration reads that mode again and holds no check of the roads: `CmaTotal` of `meminfo` must read 0, or the text hold no line of the areas and one `Hugepagesize` line, each a count of kibibytes whose bytes fit a `u64`, and `vm.enable_soft_offline` must read 0, or be absent with `vm.memory_failure_recovery` absent too; a file or a value of the roads that does not read shows no closed road. It holds the root of `proc` and `sys/vm` below it as directories of that mount, each name looked up through the descriptor of the directory held ahead of it with no link followed, so a name that a held directory lacks reads as the kernel's own absence and no other failure does, where the descriptor alias does not resolve as well. It reads `meminfo` and the switch by the steps of the cell's own checked reader, `reopened` of `cell/state.rs` and `base` and `shown_on` of `cell/measure.rs`: the entry is pinned through the held directory with no link followed, a regular file alone is opened again through the pin's alias, with no wait, and it is read where it stands on the mount of its root; a pin that does not open again is no reading. `memory_failure_recovery` is never opened: its entry is judged by the metadata that the held `vm` gives for its name. Where the allowance is clear it reads nothing and refuses nothing. The start form rebuilds no rule of the mode. Itself it refuses, in words that open `registration: Frames:`, a start under the allowance whose guest IOMMU does not read present and whose roads are not both shown closed, whatever VFIO's mode reads. Every other start it leaves to the start commit's registration, which reads the posture again behind the environment's start and refuses at its own mode step each posture that its rule, `DmaMode::select`, does not admit: the rule admits a guest IOMMU with the mode off where the environment addresses memory by virtual addresses and, under the allowance alone, no guest IOMMU with the mode on where it addresses memory by physical ones. The head form refuses ahead of its environment each start that the crate's admission does not admit, in words that open `registration: Frames:` where the allowance is set and the reading names roads, and `registration: Mode:` otherwise; neither form makes a measured run there |
| `posture_through`, which only a build of the cases holds | `posture_refused` under the allowance; the crate's reader takes no root of the descriptor alias from the cell, so the root that a case hands changes no answer | the read of the two roads that `posture_refused` makes under the allowance, with the root that a case hands in the place of the root under which a thread opens a descriptor it holds again: under a root that does not stand, an entry of a held directory is still told from a name the directory lacks, and a file whose pin does not open again gives no reading |
| `posture_started` | the start that `pooled` of `cell/device.rs` makes behind the words of `posture_refused`: it calls the environment's start only where those words are none, and refuses in them where they are some | the same over the start form's own read of the two roads, which it makes here, ahead of the environment's start, and at no registration. Each call makes its thread's answer anew, which `posture_policy` reads: from the call's first line the answer allows nothing, and it holds that the start read both roads and found both closed only once the environment's start has made its environment. So a start under a clear allowance, a start that left the roads unread under a guest IOMMU, a start that the read refuses and a start whose environment's start is refused each leave an answer that allows nothing, whatever a start ahead of them left. The crate's environment belongs to the thread that initialized it and a registration borrows it, so a registration runs on the thread of its start, and no start of another thread changes its answer |
| `posture_policy` | the policy a registration gets under the caller's allowance of a start with no IOMMU, which `Spdk::start_by` of `cell/device.rs` hands to each registration: the allowance as given, since the crate's registration reads the posture and the roads of held frames itself at each registration | the allowance only where the last start of the thread, a call of `posture_started`, read both roads, found both closed and got its environment. The start commit's registration looks for the guest IOMMU again and reads no road, and its rule, `DmaMode::select`, takes physical addresses where that look finds none, VFIO's mode reads on and the policy allows it. So where the start saw a guest IOMMU and left the roads unread, and where the thread made no start, the policy allows nothing, and a registration that finds no guest IOMMU refuses at its own mode step. The answer is one cell of the thread: no file is read for it |
| `asked_of`, which `cell/device.rs` exports again under its own name for the gated owner | the config a bind step is asked at a table's depth for a count of queue pairs: the queue depth that `queue_depth` of `cell/device.rs` gives, with the pairs, or the harness's own count where none is given, and with no report of a slow command registered, a `timeout_io_us` of none | a config of that queue depth alone, with no word of the pairs and with the harness's own `timeout_io_us`: the start commit's `SpdkConfig` holds `queue_depth`, `timeout_io_us` and `timeout_admin_us` alone, and its `timeout_io_us` is no option |
| `waiting_runs` | the runs of the attached volume that wait for a flush, which `Local::spent` of `cell/ops.rs` reads where a fill waits for a command in a turn: the turn stages no further waiting fill once the volume has no write room and no waiting run | 0 for every volume: the start commit's volume joins no writes into runs, so none waits there, and the turn stages no further waiting fill once the volume has no write room |
| `forward_write_list!` | the capped driver's forwards of the longest write and the longest read one command takes, of a write list that ends at or below the cap, of whether a service call waits, of the statistics handle, of the ring and of the write lane, which `cell/cap.rs` expands inside the capped driver's `Disk` impl beside `forward_single_reach!` | expands to nothing: the start commit's `Disk` holds no `long_write`, no `long_read`, no list write, no `service_waits`, no `statistics_handle`, no `ring` and no `write_lane` |
| `dry_ring!` | the dry driver's `ring`, which `cell/shape.rs` expands inside the `Disk` impl of `Dry` and which answers 0: the dry driver accepts no command, so it holds none to ring, and the head's `Disk` requires the method of each driver | expands to nothing: the start commit's `Disk` holds no `ring` |
| `suffix_limits` | under `cfg(test)`, the limits of a suffix log that a case opens: the `flush_ns`, `queue_blocks`, `oldest_ns` and `uncertified` it is given, with a `rest_ns` of 50,000,000, the cap of the pacing deadline from an open block's first record | the same four values in the start commit's type, which holds those four members alone and `flush_ns` as a `u64` |
| `fitted` | the two switches of joined writes on the volume's config, `best_fit` and `hold_full`, set to the shape's at its plan. The head's volume reads `best_fit` under a nonzero `write_join` alone, in `places` of `storage/tables.rs`, behind `volume.write_join > 0`. It reads `hold_full` in `by_place` of `storage/volume/write.rs`, which three functions of that file call: `write_segment`, behind a write it submits with `ordered` clear, `owed_runs`, at each count of the runs owed, and `flush_open_runs`, which `flush_runs` calls with a run open. A run is opened by `write_at` under `self.write_join > 0` alone, so at a `write_join` of 0 the first two read the switch and change nothing by it, and the third is not reached | nothing: the start commit's `VolumeConfig` holds neither switch. `joined`, ahead of the call, refuses every nonzero `write_join` there, so at the one join the start form admits the head's volume reads `best_fit` nowhere and `hold_full` with no effect; the start commit's volume places a record at the best fit of its free-run index and holds no run |
| `parted` | the parts the volume lays its payload in, `payload_parts` of the volume's config, set at the shape's plan where the shape's record states them | nothing: the start commit's `VolumeConfig` holds no `payload_parts`, and its volume lays its payload in one part. No run of the start form calls it: its `selected` answers no shape, so no record states parts or kept bytes |
| `fit` | the two switches that the attach shape's row states for a kind, by `AttachShape::named`, which `Record::selected` of `cell/shape.rs` writes into the selected record's values: both for `ebs`, `best_fit` alone for `nvme`, neither for `hdd` or for a word that names no kind | neither, for every kind: the start commit holds no attach shape, so no row states a switch |
| `kept_bytes` | the bytes of a kept tail that the attach shape's row states for a kind, by `AttachShape::named`, which `Record::selected` of `cell/shape.rs` writes into the selected record's values beside the two switches, and the caller's `none` for a word that names no kind | the caller's `none`, for every kind: the start commit holds no attach shape, so no row states the bytes, and no type of them, so the function takes and returns any type. No run of the start form calls it: its `selected` answers no shape, so no record states parts or kept bytes |
| `kept` | the validated config with the tails the host's plan keeps, by `keeping` of `host/plan.rs`, which a shape's plan in `cell/owner.rs` takes where `keeps` answers that the plan keeps tails for the kind | the validated config as given: the start commit holds no host plan and its volume keeps no tails. `keeps` answers false there, so the plan does not ask |
| `Arrival`, `Buffers`, `arrival_over` | the arrival of a fill's body in fragments and its buffers, which `cell/arrival.rs` holds inside `head_form!` with the product's body checker, the lending fill and the edged hold, and `over` of that file, which lays an arrival over a pool where a turn is asked | two types of which the start form makes no value, and an `arrival_over` that returns the pool as given where no turn is asked or no pool stands and else the error `arrival: the start form lays no fragment`: the start commit's crate holds no body checker, no lending fill and no edged hold. The start form's input check refuses the word `fragments`, so no pool of a start-form run holds an arrival and no method of the two types is reached |
| `KeptBytes`, `kept_tail` | the crate's type of the bytes of a kept tail, and the assignment of a shape's bytes to `kept_bytes` of the volume's config, which a shape's plan in `cell/owner.rs` makes where the shape keeps tails | a marker with the one value `NONE` and nothing: the start commit's `VolumeConfig` holds no such member and its crate no type of those bytes. No run of the start form calls `kept_tail`: its `keeps` answers false, so no shape keeps tails |
| `Rest`, `rested` | under `cfg(test)`, the crate's type of the owner's rest until its certified end, and `Storage::rest_until_certified` over the storage that the composed measure's rig builds | under `cfg(test)`, a marker with the one value `NONE` and `Ok`: the start commit's storage rests on no certified end |
| `LOG_PASS` | the pass of the log's stage in `tended` of `cell/ops.rs`, the owner's `MAINTAIN_PASS_TURNS` and `MAINTAIN_PASS_US`: a turn that started or ended a request skips the stage while fewer than the first number of consecutive turns skipped it and less than the second number of microseconds passed since it last ran | `(0, 0)`, under which no turn skips the stage: the start commit's owner holds no such pass, and runs its maintenance stage in each turn outside the rest behind a call that found no work |
| `UNMAPPED`, `Unkinded` | under `cfg(test)`, `AttachShape::UNMAPPED`, the kind of a turn that a case writes by hand | under `cfg(test)`, the one value of `Unkinded`, the type that the start form's `OwnerTurn` and `plan_marked` take for a kind: the start commit's mappings record states none |
| `history_refused` | whether a publication's refusal is the suffix log's, `FillPublishError::History` with its shortage | the same of the start commit's `FillPublishError::History`, which carries no shortage |
| `holding_mib` | under `cfg(test)`, the part of the test process's shared memory that a large case takes, by `host::plan::tests::holding_mib` | under `cfg(test)`, nothing held: the cases of the start commit share no bound of their process's memory |
| `lends_checked` | the lends that the volume's write commands checked, `lends_checked` of its report, which `Local::waited` of `cell/ops.rs` reads for an arrival | 0: the start commit's volume lends no fill, and no start-form run holds an arrival that reads the count |
| `invalidated` | `Storage::invalidate_sparing`, which hands each resident's version to the caller ahead of its removal; `Local::invalidate` of `cell/ops.rs` takes the first version it is handed as the journal's resident endpoint | the start commit's `Storage::invalidate` with the same key, tries and budget, which hands no version on: the start form opens no journal, so nothing reads the endpoint |
| `seated` | `CpuSet::seat_current`, which seats the calling thread on its set under the local memory policy, in `cpus` of `cell/owner.rs` | no seat and no error: the start commit's `CpuSet` seats no thread, so the owner's thread keeps the memory policy it was started under |
| `cold_lent` | behind a cold open, `Volume::lend_ahead(true)` and `Volume::certify_to(0)`: the tenure's volume lends ahead of its certified end, which starts at 0 | nothing: the start commit's volume lends no fill ahead of a certified end and holds no such end |
| `cut_keyed` | the key pair that the storage's capture states, written into a clean stop's cut where the capture states one | nothing: the start commit's capture states no key pair and its cut holds none |
| `returning`, `arena_returning` | `TestPlatform::returning` on the platform of a storage and of an arena that the input check builds for a figure, so the platform's drop unmaps the ranges its kernel backing still maps | nothing: the start commit's test platform holds no such word and its arena names no platform, so the ranges of an input check's storage stay mapped as that platform's drop leaves them |
| `domain_short`, `filling_slots` | under `cfg(test)`, `DomainReport::short` and the report's `filling_slots`, which the planned turn of `cell/plan_tests/composed/turn.rs` reads | under `cfg(test)`, the rule of the start commit's `DomainReport::short`, which that crate keeps private, stated over the report's public members, and 0: the start commit's report counts no slot of a fill apart. The start form plans no turn, so only a case that writes a turn by hand reaches either |
| `shared_tail` | the word of shared tails on the volume's config, `shared_tails`, set at a shape's plan in `cell/owner.rs` to what the plan is asked for: the record's word first and, where that plan is refused, no sharing | nothing: the start commit's `VolumeConfig` holds no such word. The start form's `shares` answers false for every kind, so a start-form plan is asked for no sharing |
| `shortens` | whether a drive of the workload's kind shortens its removals, by `AttachShape::shortens_removals` of that kind, and false for a word that names no kind: the cell's values take it as `short_removals` (`cell/shape.rs`), and a shape's plan in `cell/owner.rs` sets that word on the volume's config inside `head_form!` | false for every kind: the start commit's crate holds no such answer of an attach shape and its `VolumeConfig` no such word, so a start-form plan shortens no removal and the start tree compiles no assignment of the word |
| `cut_pushed` | one step of the walk that a clean stop makes over the storage's capture, in `staged` of `cell/owner.rs`: `Storage::capture_walk` over one entry and `Cut::push_captured`, which copies the entry into the cut with the read mark and the tail unit that the capture hands beside it | the same step by the start commit's `Storage::capture_visit` over one slot and `Cut::push` on the entry that the capture lends, as the start commit's own walk of a capture makes it: its capture hands an entry alone, and its cut holds no read mark and no tail unit of a member |
| `queue_reset`, `queue_ended` | under `cfg(test)`, the two calls that `stop_driver` of `cell/sim.rs` makes around its drop of a simulated drive's driver, so that behind either answer of the stop no copy of the drive's control holds or runs a command of the queue: nothing ahead of the drop, and behind it `SimControl::drop_pending` on the control | under `cfg(test)`, ahead of the drop the driver's `quiesce` under `QuiesceMode::Reset`, which the call sets on the drive's control and which drops each pending command and each posted completion, and nothing behind the drop: the start commit's control holds no call that drops a queue, so the start form ends the queue through the driver. That reset also marks the device gone, as the head form's `drop_pending` does, and it logs `Event::Stopped` and counts one call of the driver, which `drop_pending` does not. A quiesce that a case scripted holds up to the stop. `dropped` of `cell/sim.rs`, the end of a driver that proves no stop, calls neither and leaves the queue as it stands in both forms |
| `executable_blocks` | under `cfg(test)`, `exact_child::executable_blocks`, which hands the bytes of the running test executable to its caller in file order, at most 1 MiB at a time; the case of `cell/merge_tests.rs` on an executable whose path is removed reads the image through it | under `cfg(test)`, the start form's own read of the file that `std::env::current_exe` answers, whole and as one block: the start commit's crate holds no reader that hands the executable in blocks |

The cell's own owner takes its clock by one word in both forms, `KESTRIKE_CELL_CLOCK`, which `cell/hosted.rs`
reads and whose guide that file holds. A run of an exercise that counts as one under the host's own clock takes
`segment` on each of its commands, on the start form's side and on the head form's: the start, which hands the
word to its owner, the fill and the check. A run with no word, or with `scripted`, is a made clock's: each of its
records says so, a record with no member of the clock reads the same, and such a run counts as no restart under
the host's clock. For the start form's reading to be trusted the host is an x86-64 host on which the clock daemon
writes its segment at `/var/run/clockbound/shm0` and the marker device `/dev/vmclock0` stands, since the start
commit's reader opens those two and trusts no other writer; the head form's reader opens the segment and the
marker device that the measure's usage text states for its host. The measure's own clock word and its default
stay as the table's row states them for each form.

The start form therefore runs no record-window pause and no shard-record read. The measure command attaches a
cell of `ebs` alone, in both forms: the head form's device rig refuses a mapping of another kind at its admission
with the code `mappings`, ahead of the soak store, and the start commit's mappings record holds no kind. A
baseline measured on the start form and a run on the head form are therefore both runs on `ebs`, where the head
form's rig draws a tenancy with no store handle, its window check reads open off the record basis, and its format
and replay are the volume's own, so the two differ by none of those calls. The head form makes those calls on
single reach in its simulated cases alone (`cell/owner_tests/reach.rs` over `cell/sim.rs`), whose body the start
tree expands to nothing.

The two forms differ in the measure command's serving authority. The head form's bench asks for the bounded
tenancy, whose authority on `ebs` reads the boot clock, sends a Report each period behind its attach gate and
ends a run where a turn's look finds its window closed or the owner withdrawn. The start form's authority reads
a clock that stays at 0 and sends the three commands of its gate alone. RECORD states the head form's side under
`serving`, and the start form's record holds no such member. `cell/binding/bounded.rs` and its cases' file
`cell/binding/bounded_tests.rs` name what the start commit's volume and soak lack for it; the one line
`mod bounded;` of `cell/binding.rs` names the first, a `path` attribute in it names the second, and
`cell/binding_start.rs` holds the start form's four items in their place, so the start tree leaves both files
as text.

`head_form!` holds what the start commit's crate cannot express: the simulated rig's statement of
single reach (`cell/sim.rs`), the assignment of a shape's `short_removals` to the volume's config at the shape's
plan (`cell/owner.rs`), the body of the owner's single-reach cases (`cell/owner_tests/reach.rs`, the
module that the plain line `mod reach;` of `cell/owner_tests.rs` names and that the start tree compiles empty),
three items of the binding cases (`cell/binding_tests.rs`), the head form's value in three cases whose figure the
head's write room changes, three items of the owner's cases (`cell/owner_tests.rs`), two that name the read
share and the case of a warm open over the cell's arena with its fixtures, the bodies of the cases of a
nonzero `write_join`, the joined part of the case in `cell/measure_tests.rs`, the head form's answer in three
cases of rule 5 (two in `cell/rules_tests.rs` and one in `cell/returned_tests.rs`), and the head form's answer
in the case of an input at a swept staging name (`cell/measure_steps_tests.rs`): the refusal of the input and
the premise that the admission removes a file at such a name. It also holds the body of
the case of the program lock (`cell/owner_tests/program_lock.rs`, the module that the plain line
`mod program_lock;` of `cell/owner_tests.rs` names and that the start tree compiles empty), the comparison with
the attach shape in the case of the maintenance count and, in the case of a record's two switches, the read of
the plan's config and the rows of the kinds (both `cell/shape_tests.rs`), and in `cell/device_tests.rs`
the queue pairs of the config a bind step is handed and the rows of the case of a queue grant.
The first item of the binding cases is seven methods of the case kernel `Settled`: the start of a plain listing
(`start_listing`), the start of a settled listing (`start_settled_listing`) and the five block-device methods
(`open_device`, `device_geometry`, `block_size`, `set_block_size` and `sync_device`). The start commit's `Kernel`
declares none of the seven, so the start tree compiles `Settled` with the other methods of `Kernel`
alone. The second is the case `the_gated_ebs_binder_preserves_the_unread_model_answer`, which names the gated rig
of `hardware_tests/gated/`, a module the start tree does not hold. The third is the first line of the case
`the_planned_record_and_session_are_the_store_and_recovery_fixtures`, which sets `store_tests::PAGE_CAP`, the
page cap that the head's store fixture reads for its record, to the 4096 of the planned record: the start
commit's fixture states that page cap itself and holds no such word. The three cases of the write room are the
commands in flight at the cut of
`exercise_tests::a_fill_in_flight_at_a_quarter_of_the_limit_cuts_the_tenure_behind_its_unproven_stop` (four in
the start form, seven in the head form, whose fill writes also hold the idle read share's slots but one), the
samples digest of `phases_tests::an_ungated_run_writes_the_bytes_its_build_form_seals`, and the digest of the
samples through the restart's opening line in
`phases_tests::an_ungated_run_keeps_its_rows_and_the_restart_s_intended_instants`. Each of those three cases
states the start form's value and sets the head form's inside the macro. The first item of the owner's cases
stands in `idle_room`, which gives the write room of an idle volume as the table's depth less the read commands
and, in the head form, adds each read command but one where the device's attach facts lend the read share. The
cases `owner_tests::a_closed_load_that_keeps_its_fills_in_start_order_ends_every_fill_within_64_polls` and
`owner_tests::a_fill_that_fails_behind_a_pending_fill_ends_alone_and_the_later_fills_end_in_start_order` take
their room from it: four slots in the start form, and seven in the head form on the simulated rig's own facts,
which lend the read share. The second item is the attach facts `kept_share`, the rig's own with the read share
kept, and the case
`owner_tests::a_closed_load_on_a_kept_read_share_holds_its_order_and_its_64_polls_at_four_write_slots`, which
runs the closed load under them. The third item, the warm-open case, holds the open to the peak and the polls
of several slot reads outstanding at once, a depth that the volume of the start commit holds to
`metadata_commands`, one at the case's shape. The cases of a nonzero `write_join` are two in
`cell/owner_tests.rs` and one
in each of `cell/shape_tests.rs` and `cell/merge_tests.rs`, each a test function whose body stands inside the
macro, since the start form refuses such a join at the plan; the start form declares each such case with an empty
body. The start form runs the measure case's load at a `write_join` of 0, with its check of one member a command,
which stand outside the macro. The three cases of rule 5 are
`rules_tests::rule_5_passes_the_codes_each_owner_records_behind_a_later_owner_and_fails_every_other_refusal`,
`rules_tests::a_passed_return_s_order_is_shown_by_a_ledger_line_of_a_later_generation_alone` and
`returned_tests::a_return_to_the_gated_owner_passes_its_stated_code_alone`. The first and the third state the
start form's verdict on the gated owner's codes, a failure of rule 5, and the second states the start form's
order for a gated record, none. Each sets the head form's answer inside the macro.
The case of the program lock,
`owner_tests::program_lock::each_open_that_yields_a_tenure_locks_the_program_once_and_a_refused_lock_changes_no_open`,
counts the calls of the test platform's `LockProgram`, which the start commit's platform lacks. The case
`shape_tests::the_cell_s_maintenance_rule_and_the_attach_shape_s_function_give_one_count_for_every_shape`
compares the cell's maintenance count with the attach shape's inside the macro and holds the cell's count of 8
outside it. The case
`shape_tests::a_record_s_best_fit_and_hold_full_reach_the_plan_and_the_ebs_kind_s_record_states_both` reads the
two switches of the plan's volume config and the records the plan selects for the three kinds inside the macro;
outside it, it holds in both forms that a record's two switches parse and plan, each by itself: a switch that
the record states false or leaves out reads false, and the json leaves a false switch out and writes a true one. The case
`device_tests::the_bind_step_is_asked_the_queue_pairs_of_the_recorded_entry_s_kind_and_one_with_no_entry` reads
the queue pairs of the handed config inside the macro and holds the depth and the refusal in both forms. The
case `device_tests::a_volume_attach_states_its_queue_grant_and_is_short_under_the_pairs_its_row_asks` runs its
rows over a grant and reads the grant of the fixture's facts inside the macro; outside it, it holds in both
forms that no facts give no grant and that an attach with no grant writes a null `queue`, which is short in the
head form and not short in the start form.
Three of the four cases of a start with no IOMMU start through `pooled`,
`device_tests::a_start_with_no_iommu_reaches_its_environment_only_where_no_road_moves_a_huge_page`,
`device_tests::a_start_with_no_iommu_waits_on_no_fifo_at_a_file_of_its_roads` and
`device_tests::a_registration_is_allowed_no_iommu_only_where_its_start_read_both_roads_closed`, and each of the
three writes the function at the
recorded address into its host inside the macro, with the record's PCI pair, since the head form's `pooled`
claims that function ahead of its checks and the start form's `claimed` holds nothing.
Five files stand whole in the macro behind their `//!` lines, as `cell/counted.rs` stands in it: `cell/ahead.rs`,
`cell/memory.rs` and `cell/peer.rs`, the peer of the product's own owner with its rings, and their cases' files
`cell/memory_tests.rs` and `cell/peer_tests.rs`. One search of the cell's Rust files for each of the five
names as a module's path, the name ahead of `::` or behind `mod`, finds these lines beside the five `mod` lines
of `cell/mod.rs`. `ahead` is named by `cell/peer.rs`, `cell/peer_tests.rs` and one case of
`cell/loads_tests.rs`, `an_answer_that_contradicts_its_send_fails_the_phase`. `memory` is named by
`cell/ahead.rs`, `cell/peer.rs`, `cell/memory_tests.rs`, `cell/peer_tests.rs`, `cell/counted.rs`,
`cell/owners.rs` and `cell/shipped.rs`. `peer` is named by `cell/ahead.rs`, `cell/peer_tests.rs`,
`cell/counted.rs`, `cell/counted/sealed_tests.rs`, `cell/owners.rs`, `cell/owners_tests.rs`,
`cell/shipped.rs`, `cell/shipped_tests.rs` and the same case of `cell/loads_tests.rs`. No file names
`memory_tests` or `peer_tests`. Each of those lines stands in a body of the macro: the files beside the five
hold their items in it, and the case of `cell/loads_tests.rs` stands in a body of its own.
`cell/medium.rs`, the device of a rig with no volume attached, stands whole in the macro in the same way: it
reads the two root slots through the recovery's `probe` and that function's answer `Probe`, and the start
commit's recovery holds neither. Of the cell's Rust files the `mod` line of `cell/mod.rs` alone names `medium`
as a module's path. Beside it, the hardware tests name the module in two imports, of
`hardware_tests/gated/damage.rs` and `hardware_tests/gated/damage_tests.rs`. The start tree holds
no module `gated`, so it compiles `medium` empty and no line of it names the module.
`cell/arrival_tests.rs` stands whole in the macro in the same way, so that the cell start
scan reads the file's cases as items and credits the one start among them to the crate's spawner. Its macro
`over` is defined in `cell/mod.rs`, under `cfg(test)`: the test selector admits no macro's definition among the
tokens of a call. `cell/arrival.rs` holds its engine in one body: the buffers, the body checker, the lends and
the record of a fill that arrives in fragments, with the imports and the constants that the engine alone reads.
The word, its rules, the turn and the lengths of a body's parts stand outside that body, and the binding file's
two forms give shared code `Arrival`, `Buffers` and `arrival_over`. The cases of `cell/arrival_tests.rs` drive that engine.
Two cases read what stands outside the engine and run in both forms, and they stand in other files, since a
case beside the macro would end the scan's reading of that file's cases as items: the case of the word and the
pace in `cell/inputs_tests.rs`, and the case of a kind's turn, which holds no turn for any kind in the start
form, in `cell/binding_tests.rs`. The cases of
`cell/plan_tests/composed/fragments_tests.rs` stand in the macro too, but the one that runs with the word unset, and the case of
`cell/plan_tests/composed/young_tests.rs` that runs in fragments.
The macro also holds each case that asks a thing the start commit does not have. The cases of the planned owner
turn build an `OwnerTurn` by hand, and the start form's `plan_marked` answers that this build plans no owner:
fourteen cases of `cell/plan_tests/composed/turn_tests.rs` that stand one to a body, one of which also writes a
report's `filling_slots` by hand, two more that stand together in one body with the one history that both run,
the cell's planned turn held to an owner's and a fill in fragments held to a whole body's, and the half of two
more that runs under such a turn, four of `cell/plan_tests/composed/standing_tests.rs`,
two of `cell/plan_tests/composed/measure_tests.rs` and one of `cell/plan_tests/composed/young_tests.rs`. The two
cases of `cell/plan_tests/composed/turn_tests.rs`, of the stage's calls and of a fill whose start finds every fill
record held, stand outside the macro: each keeps its run under the hand-built turn in a body of the macro inside
the case and runs its control, under the cell's own turn, in both forms. One more
case of `cell/plan_tests/composed/standing_tests.rs` compares the cell's charge with the host plan's sizing. The
cases of the product's own owner are
`composition_tests::a_composed_file_is_admitted_beside_the_words_of_the_played_road_alone` and
`measure_tests::a_run_of_the_product_s_owner_reads_its_workload_under_the_engine_bytes_it_states`. Seven cases
hold a get that is reported from the draining state, one in `cell/owner_tests.rs`, three in
`cell/phases_tests.rs` and three in `cell/measure_tests.rs`: their fixture arms on the two commands of one get
that stand at the simulated drive together, which a read whose commands leave side by side gives and the start
commit's volume does not send. The lines of `cell/ops.rs` that report such a get stand outside the macro, and
the start tree holds no case of them. The macro holds as well the case of the journal's pass with its `turn`
(`cell/journal_tests.rs`), the case of a kind's payload parts (`cell/clocked_tests.rs`), the case of the memory
policy of the owner's thread and the case of the index key pair of a clean stop's cut (`cell/owner_tests.rs`),
the case of a pick that unwinds behind a pushed completion and the case of a second's payload writes by length,
whose arena the head's volume fixture builds with `arena_classed` (`cell/seconds_tests.rs`), and the case of a record's
kept bytes (`cell/shape_tests.rs`), which reads the member `kept_bytes` of the plan's volume config.
The macro holds the case of `cell/owner_tests.rs` on the lines beside the line of a volume in service as well: each of its
rows turns on an owner line whose format ID was taken out, and a start-form line states none, so the line that
the case writes there is the one its clean stop authorized.
The macro holds the case of `cell/plan_tests/composed/measure_tests.rs` on the owner's word at the head form's
composed check as well: three of its ten rows state the head form's own refusal of `product`, two a word of the
product's table, which the start form does not read, four the rule of the one word, in which the two forms
agree, and the last the pass of an unset owner beside a set end. The case beside it runs in both forms: it holds
an owner's word that is no UTF-8 beside a set end in both, and behind that the start form's refusals of a set
owner, with the end's word unset and set.
`cell/shipped_tests.rs` stands whole in the macro, the case of the checks' node with it,
which reads `near` of `cell/shipped.rs`.
The case `binding_tests::the_soak_items_the_start_commit_lacks_stand_behind_the_binding_file` holds one use in
`cell/ahead.rs`, one in `cell/arrival.rs`, one in `cell/arrival_tests.rs`, three in
`cell/binding_tests.rs`, one in `cell/clocked_tests.rs`, one in `cell/commands_tests.rs`, one in
`cell/commands_tests/replaced.rs`, one in `cell/composition_tests.rs`, one in `cell/counted.rs`, one in
`cell/counted/sealed.rs`, one in `cell/counted/sealed_tests.rs`, one in
`cell/device.rs`, seven in `cell/device_tests.rs`, one in `cell/exercise_tests.rs`, one in
`cell/holds_tests/gone.rs`, one in `cell/journal_tests.rs`, one in `cell/lent.rs`, two in
`cell/loads_tests.rs`, three in `cell/measure.rs`, two in `cell/measure_steps_tests.rs`, five in
`cell/measure_tests.rs`, one in `cell/medium.rs`, one in
`cell/memory.rs`, one in `cell/memory_tests.rs`, two in `cell/merge_tests.rs`, one in `cell/owner.rs`,
ten in `cell/owner_tests.rs`, one in `cell/owner_tests/program_lock.rs`, one in `cell/owner_tests/reach.rs`,
one in `cell/owners.rs`, one in `cell/owners_tests.rs`, one in `cell/peer.rs`, one in `cell/peer_tests.rs`, one
in `cell/phases.rs`, seven in `cell/phases_tests.rs`, two in `cell/plan_tests/composed/fragments_tests.rs`,
five in `cell/plan_tests/composed/measure_tests.rs`, one in `cell/plan_tests/composed/rig_tests.rs`, two in
`cell/plan_tests/composed/run_tests.rs`, five in `cell/plan_tests/composed/standing_tests.rs`, nineteen in
`cell/plan_tests/composed/turn_tests.rs`, two in `cell/plan_tests/composed/young_tests.rs`, one in
`cell/replace_tests/act.rs`, one in `cell/returned_tests.rs`, two in `cell/rules_tests.rs`, two in
`cell/seconds_tests.rs`, five in `cell/shape_tests.rs`, one in `cell/shipped.rs`, one in
`cell/shipped_ebs_tests.rs`, one in `cell/shipped_hdd_tests.rs`, one in `cell/shipped_tests.rs`, one in
`cell/sim.rs`, one in `cell/volumes_tests.rs`, and none in any
other `.rs` file of this directory beside the two binding files, `cell/binding.rs` and
`cell/binding_start.rs`, which the case leaves out of its count and which hold one use each, in `shard_held`,
and the files under `cell/binding/`, which the case's walk reads and leaves out of its count.
The capped driver (`cell/cap.rs`) names
`forward_single_reach!` alone for its forwards of the single-reach statement, the drain word, the latched loss
and the loss word, `forward_write_list!` alone for its forwards of the longest write, the longest read, a write list, the
service's wait, the statistics handle, the ring
and the write lane, and `forward_reaping_pick!` alone for its forward of the reaping pick. Their bodies stand
in the binding file, as the next two paragraphs state, and the cases of the
first four and of the write list stand in `cell/binding/forward_tests.rs`.

The binding file also holds the macro `forward_single_reach!`, which `cell/cap.rs` expands inside the capped
driver's `Disk` impl. In `cell/binding.rs` it expands to four methods, each of which returns the inner driver's
answer unchanged: `single_reach`, the single-reach statement; `drained`, the drain word of the
latest pick; `lost`, the latched device loss; and `loss_word`, the handle on the driver's loss flag. Their cases
stand in `cell/binding/forward_tests.rs`, which the one line `mod forward_tests;` of `cell/binding.rs` names. In
`cell/binding_start.rs` the macro expands to an empty item list, since the `Disk` trait of the start commit holds
none of the four, and the form holds no `mod forward_tests;` line, so the start tree leaves the cases' file as
text. The timing driver of `hardware_tests/warm_cycle/bootstrap_deadline.rs`, a file the start tree does not
hold, expands the macro in its own `Disk` impl too. The macro `forward_write_list!` stands beside it, and the
capped driver's impl expands it as well. In `cell/binding.rs` it gives seven methods: `long_write` and `long_read`, which
return the inner driver's longest write and longest read of one command; `submit_write_list`, which
forwards a write list that ends at or below the cap, refuses one past it and, in a test build, each list of a
driver whose `unlisted` a case set, and counts and notes an accepted list as the driver's `submit_write` does a
write; `service_waits` and `statistics_handle`, each of which returns the inner driver's answer unchanged;
`ring`, which returns the inner
driver's count unchanged, and so shows nothing of what that driver sent; and `write_lane`, which hands the lane of a write to the inner
driver. The cases of the write list stand in `cell/binding/forward_tests.rs`. In `cell/binding_start.rs` it
gives nothing, since the start commit's trait holds none of the seven. The timing driver of
`bootstrap_deadline.rs` defines those seven itself, so they stand in no macro that it expands.
The macro `dry_ring!` serves the dry
driver of `cell/shape.rs`, whose `Disk` impl expands it: in `cell/binding.rs` it gives the one method `ring`,
which answers 0, since the head's trait requires the method of each driver, and in `cell/binding_start.rs` it
gives nothing.
The head's command table reads `drained` behind each pick of a poll. It reads `lost` in three places:
behind each pick and each accepted submit while it has recorded no loss; at each call of its own loss query,
`CommandTable::lost`, while its admission is open; and ahead of a quiesce call's stop request,
where the table still reaches its driver, a command is still outstanding behind that call's pick and the table
has recorded no loss. It hands out `loss_word` at each call of `CommandTable::loss_word`. The volume makes that
loss query by four lines: `volume.table.lost()` of `Volume::is_lost` and of `Volume::close`
(`storage/volume/attach.rs`), each while the volume has observed no loss and holds no arm,
`self.observe_loss(CommandTable::lost)` of `observe_driver_loss`, while the volume has observed no loss, and
`spare(out) < 2 && self.table.lost()` of `lost_at_turn`, while the table has recorded no loss (both
`storage/volume/tick.rs`). The cell hands `poll_storage` an output of 16 slots that each settle empties, so
its polls pass the line of `lost_at_turn` with no query. Inside a timed span these lines reach the other
three. A read: `if self.is_lost()` of `past_gate`, which `admission` calls at the read's
admission; `Err(unsubmitted) if !self.is_lost() && unsubmitted.waits()` and
`Unsubmitted::Refused(refusal) if !self.is_lost()` of `Volume::begin`, which `Volume::read` calls, where the
submit of the read's first command fails, the second where that failure does not leave the read waiting;
and `let lost = self.is_lost();` of `Volume::grant_read`, at each
grant of a later command. A fill's receive, `WritableFill::receive_piece` of `storage/writable.rs`:
`if volume.is_lost()` ahead of its copy loop and again at the top of each pass of that loop, and
`ReceiveError::of_submit(refusal, volume.is_lost())` of `submit_segment`, where the volume refuses a
segment's write. A fill's publication, `WritableFill::publish` of `storage/publication.rs`:
`if volume.is_lost()` ahead of its authority check, and `&& !volume.is_lost()` in the closure that `install`
calls inside the visibility step. A poll, `poll_storage` of `storage/volume/tick.rs`:
`let lost = self.observe_driver_loss();` of `apply_run` (`storage/volume/write.rs`), at a write run's
`Written` terminal. A write's submit, which a fill's receive reaches through `write_at` and a poll through
`flush_runs` (`storage/volume/write.rs`): `self.flush_reads_loss()` of `ending_before_submit`, where the
volume ends a segment or a run ahead of its submit for a closed volume or storage, a withheld or closed
readiness, metadata that is not open or a refused authority, and `let lost = self.flush_reads_loss();` of
`flush_runs`, where the table refuses a run's submit. The cell's settle, `settle` of
`cell/ops.rs`: `!self.volume.is_lost()`, behind a read of whether the suffix log is open in a turn with a fill
or an invalidation to settle, and with no such read in a turn with none. An open,
which the intervals of the `restart` span and of the `refill` span each hold, reaches the query on its own
lines where its path runs them:
`self.observe_loss_between_ticks()`, which calls `is_lost`, in `format_from` (`storage/volume/metadata.rs`)
at an open that formats, and in `begin_replay` and `complete_replay` (`storage/volume/readiness.rs`); and
`self.observe_driver_loss()` in `pass_gate` (`storage/volume/fence.rs`), in `authority_terminal` behind the
terminal of the gate's Report (`storage/volume/authority.rs`), and in `metadata_step` at
the bootstrap's expired deadline and in `confirmed` (`storage/volume/metadata.rs`). The `restart` span's
interval also holds the first `Volume::close` of a refused warm load's teardown. A timed
span's polls, submits, read admissions and grants, fills' receives and publications, and settles are among
the table's reads of `lost`. The volume makes the query of `apply_unit` (`storage/volume/metadata.rs`) at a
checkpoint-unit command's success while it has observed no loss, for a loss the driver latched behind the
table's last record; the cell stages those commands in a clean stop, between spans. A run whose success a pick delivers as the inner driver latches its loss ends `Failed`
through the read behind that pick: the poll records the loss, the volume's tick observes the recorded loss and
halts its metadata ahead of applying the pick's terminals, and `apply_unit` then reads the volume's own loss
flag, with no query of the driver, and keeps the run's `Failed`. A clean stop whose run ends `Failed` is cut
there with `checkpoint-unit` and that result, and publishes no owner file. The cut ends the run's plan at the
stop: the run makes no restart and no refill, its samples file closes the saturation and holds no restart
line, so the run gives no stop time, and RECORD's `cut` keeps the stop's cut, with exit 1 and no MEASURE
line. A run on the head form therefore
makes those reads of the inner driver, and the table of the start commit makes none of them.

The binding file also holds the macro `forward_reaping_pick!`, which `cell/cap.rs` expands inside the same
impl. In `cell/binding.rs` it expands to one method, `pick_arrived`, which returns the inner driver's answer
unchanged: the pick that reaps the device's completions and releases no submission. In `cell/binding_start.rs`
it expands to an empty item list, since the `Disk` trait of the start commit holds no such method, so the
forward adds no method to the capped driver's impl that the start tree's trait lacks. The case
`binding_tests::the_capped_driver_defines_each_method_of_the_tree_s_disk_trait` holds that the impl does not
name `pick_arrived` itself, and that its own methods with the methods of the three macros' arms are the methods of
the tree's trait, each once. The head's command table calls `pick_arrived` in its
reaping poll alone, `CommandTable::poll_arrived`, which `Volume::take_arrived` makes for the soak's deadline
collection. No line of this directory makes that poll or calls `take_arrived`, so no step of the cell reaches
the forward, inside a timed span or outside one.

The binding file also holds `HeldLog`, which `cell/commands.rs` opens around the owner's run, `cell/measure.rs`
around the measure command, and whose `aside` the stop mark's hold calls. `cell/binding/held_log.rs` and its
cases' file `cell/binding/held_log_tests.rs` are the two files of the executor that name a log function of the
shim or the environment's latch, neither of which the start commit holds. The one line `mod held_log;` of
`cell/binding.rs` names the first, a `path` attribute in it names the second, and no line of
`cell/binding_start.rs` names either, so the start tree leaves both as text. A case that needs the hold
therefore stands in `cell/binding/held_log_tests.rs`, or returns at its first statement where the two forms of
the binding file are one text. The usage text's sentence on the held lines states the head form: an executable
of the start form holds no line and writes its banner at once. The case
`binding_tests::the_shim_s_log_functions_and_the_environment_s_latch_are_named_in_the_hold_s_two_files_alone`
holds the rule.

The binding file also holds the macro `refusal_cases!`, which `cell/measure_tests.rs` puts around the case
of a flush whose key reservation the test allocator refuses. That case arms the one-shot refusal of the
crate's test allocator, a test helper the start commit's tree does not hold. The crate compiles that refusal
in a test build with debug assertions on. In `cell/binding.rs` the macro expands the case under
`cfg(debug_assertions)`, and in `cell/binding_start.rs` it expands to nothing. So the case runs in the head
form's lane pass alone. A second case arms the same refusal: the case of a gate whose read buffer the test
allocator refuses, in `cell/phases_tests.rs`. It stands under `cfg(debug_assertions)`, and the part of it
that arms the refusal stands inside `head_form!`, so the start form runs its first part alone. The head
form's release pass runs two cell cases fewer than its lane pass, and the start form's one fewer.

The binding file also holds the functions `seal` and `area`, which `cell/owner.rs` calls for a clean stop's
checkpoint and for a zeroing's metadata area. In `cell/binding.rs` the seal is the CRC kernel with the
block-write verdict the storage holds, and the area is built under the verdict of the driver's attach facts,
each with its case. In `cell/binding_start.rs` the seal is the CRC kernel and the area is built from the
profile and the units, which are the arguments the checkpoint and the metadata area of the start commit take.
In the binding file's calls for the seal, the area and the driver's teardown, apart from the capped driver's
forwards that the paragraphs on `forward_single_reach!` and on `forward_reaping_pick!` list, a baseline on the
start form and a run on the head
form differ by the verdict's read at those two places and by the detach's form at the driver's teardown, and
neither read stands inside a
timed span: a clean stop's checkpoint and a zeroing each end ahead of the next span's first clock reading. The
teardown of a clean stop, of a stop behind a run's last span and of a zeroing ends ahead of the next span's
first clock reading too; the teardown of a driver whose warm load was refused stands inside the `restart`
span's interval, ahead of the cold open and of the span's first operation, and that open's record reads
`fallback`. Four calls of the table's rows stand inside an open, and so inside the interval of a span that
holds one, as `restart` holds its opens: at each driver start the head form's `asked` reads the mappings
record where the start form's reads none, and the head form's `posture_policy` gives the registration the
caller's allowance as given where the start form's reads the answer that the start kept, one cell of its
thread and no file; behind each attach the head form reads the queue grant and writes it
into the record's `queue` member, and its part into `part_bytes`, where the start form writes null into both;
and behind each attempt that yields a tenure
the head form tries the lock of the program's pages where the start form locks nothing. `posture_started`,
which refuses in the words of `posture_refused`, runs ahead of the environment's start in both forms, and so
inside no open: the start form reads the two roads there and at no registration. One call of the
table's rows stands on the fill path, and so inside each span whose turns stage fills: where a fill waits for
a command in a turn, the head form's `waiting_runs` reads the volume's count of the runs that wait for a flush
where the start form's answers 0, and both forms carry `#[inline]`. Three more stand in the plan of the storage
that an open builds for each of its attaches, beside
`joined`: the head form's `parted` sets the parts of the payload where the shape's record states them, its `fitted`
sets the two switches of joined writes, and where the plan keeps tails for the kind its `kept` sizes them, where
the start form's three do nothing. `fit` and `kept_bytes` run where the measure command
selects its shape, ahead of every open. This list is of the rows named here, and
the table holds further rows whose two forms differ inside an open. The start form is the start tree's library
test executable, and the head form is the binary `kestrike-measure`, which the crate compiles outside tests with
the feature `measure`. So the two differ outside the binding file as well: each value that the crate compiles
under `cfg(test)` is the test build's in the start form and the shipped one in the head form. The warm load's
publication run is one, `PUBLISH_RUN` of `storage/volume/warm.rs`: 4 pairs in a test build and 4096 in the
binary, as the section "The install tick" states. The recipe does not hold their compiled code equal outside the
closure listing: the compiler may inline a function in one form and call it in the other, on a timed path too. A
comparison of the two forms is a comparison of their rows and of those values.

The binding file also holds the functions `joined`, `checkpoint_run`, `stage_run` and `run_written`, which
`cell/owner.rs` calls for a shape's write join at its plan and for each checkpoint-unit write of a clean stop. In
`cell/binding.rs` they forward to the volume's write join, its checkpoint run and its run staging, and build the
run's `Written` result with its count, so a clean stop writes its units in runs of at most the checkpoint run. In
`cell/binding_start.rs` the plan takes a `write_join` of 0 alone, the run is one unit, a run stages the unit write
of its one unit, and the result is the start commit's `Written`, so a clean stop writes one unit a command, as the
start commit's stop does. A shape with no `write_join` member reads 0 in both forms, so a baseline on the start
form and a run on the head form under such a shape each write one unit a command; under a nonzero join the head
form writes runs and the start form refuses the shape at its plan. The start form is no base of the
measure of a clean stop in runs: the start commit predates the merges of `main` that this tree holds, so a run on
the start form against a run on the head form would measure those merges beside the join. That measure's base
is the second parent of the head's last merge of the commit it lands on, `main` with the changes that land ahead
of it, the commit that the head was last brought up
to, built from its own tree: `f9ce5c094a86f745ae672dae123e4a35089a66a4` at the head that holds this text. The
command `git merge-base HEAD origin/main` names the same commit ahead of the landing and behind a fetch of
`origin` whose `main` holds that commit: before such a fetch it can name an older commit of `main`, and behind the
landing it names the head itself. The measure's stop time is the saturation's `end_us` to the restart's
`begin_us` of the run's samples file, less
RECORD's `restart_wait_us`, the restart gate's wait on a gated run (null on an ungated run, which makes no
wait). A tree that holds no `restart_wait_us` member records no such wait, so a base run of the measure runs
ungated.

The binding file also holds the function `payload_written`, which `cell/ops.rs` calls for the payload write
commands of a phase and the members they carried: in `cell/binding.rs` it reads the volume report's two counts,
and in `cell/binding_start.rs` it reads the start commit's count of payload write commands for both, since each of
that commit's payload commands carries one member.

The binding file also holds the function `detached`, the forward of the driver's detach that `cell/device.rs`
calls at the driver's teardown, which returns whether the controller detached: in `cell/binding.rs` the detach
takes the driver by value and answers with a `Result`, and in `cell/binding_start.rs` it takes the driver by
mutable reference and answers with a `bool`, as the start commit's detach does.

The binding file also holds the function `filtered`, which installs a seccomp filter on the calling thread and
which the cell's cases alone call: one case of `cell/device_tests.rs` in a one-case child process, for a `statx`
answer that writes no record, and the filters that `cell/tools_tests.rs` builds, on a thread of a one-case child
process or on a probe's own thread; one case of `cell/measure_steps_tests.rs`, on a scoped worker thread of the
test process, for a targets copy whose `memfd_create` is refused; and the cases of `cell/measure_tests.rs`,
`cell/exercise_tests.rs` and `cell/commands_tests.rs` for a read of the thread's affinity mask, which returns
`EINVAL` on a scoped worker thread of the test process or of a one-case child process, or ends a one-case child
process with `SIGSYS`. In
`cell/binding.rs` it forwards to the crate's
`seccomp::install`, and in `cell/binding_start.rs` it makes the two `prctl` calls itself, since the crate of the
start commit holds no `seccomp` module. No command of the cell calls it, so a baseline and a run differ by no call
of it.

The binding file also holds the function `volume_on`, through which `Shape::fixture` of `cell/owner.rs` builds the
volume of a shape that holds a CPU pair, with the recovery placed on the pair's recovery CPUs; `Shape::plan` takes
its volume from `Shape::fixture`. In `cell/binding.rs` it forwards to the fixture's `test_volume_on`, which builds
the volume on the CPUs it is given. In `cell/binding_start.rs` it writes the fields of the start commit's
`test_volume_with` out with the recovery on the CPUs it is given, since the fixture of the start commit takes no
CPU set and reads the calling thread's affinity mask itself. The case
`binding_tests::the_volume_on_the_thread_s_own_cpus_is_the_fixture_s_volume` holds each form's volume, on a thread
whose mask reads, to the volume of `test_volume_with` in the tree it is built in. Neither form reads the mask in
the plan of a shape that holds a pair, so a baseline and a run differ by no read of the mask there. The two forms
build that volume by different calls: the head form calls the fixture's entry, and the start form writes the
fields out. The measure command's input check reads the thread's CPUs as its first step in both forms,
and the exercise's `owner` command reads them ahead of its plan in both, so a failed read is refused ahead of the
plan in both.

The binding file also holds the function `eio_on`, the scripted outcome with which a retry row of
`cell/device_tests.rs` fails a directory sync, and the cell's cases alone call it. In `cell/binding.rs` it is the
record step's outcome by directory, `ErrnoOn` with the device and inode of the directory it is given: the sync
fails where it syncs that directory, and a sync of another directory runs. In `cell/binding_start.rs` it is the
plain `Errno`, which fails the next directory sync whichever directory it syncs, since the `Scripted` of the start
commit holds an outcome by its step alone. No command of the cell calls it, so a baseline and a run differ by no
call of it.

The binding file also holds the function `exercise_serial`, the read of the mappings record that `cell/exercise.rs`
makes ahead of `fill` and `check`. In `cell/binding.rs` it returns the serial of a format 4 record of kind `ebs`,
`nvme` or `hdd`: the serial of the recorded volume ID for `ebs` and `hdd`, and the stated serial for `nvme`. In
`cell/binding_start.rs`, whose record holds no kind, it is `recorded_serial`. The `ebs` owner's preflight reads
through `recorded_serial` in both forms.

Beside it stands the function `attached_volume`, the read of the mappings record that `cell/boundary.rs` makes
ahead of a check of a refused successor. In `cell/binding.rs` it returns the recorded volume ID where the
record's kind and PCI pair map to attached reach, as the kind `hdd` on the EBS controller does, and none for
every other record it reads, a format 3 record among them. In `cell/binding_start.rs`, whose record holds no
kind, it returns none for each record that `recorded_serial` reads, so a check in the start tree refuses the
record of a refused successor with exit 2. Both forms refuse a state directory that holds no mappings record.

## The install tick

The warm load installs at most `INSTALL_RUN` entries a lane, and publishes as many pairs a destination, in one
tick. A build outside tests compiles `1 << 20`. A test build reads `KESTRIKE_MEASURE_INSTALL_RUN` at compile
time: unset, the tick is 16; `shipped`, it is `1 << 20`; any other value, the empty one included, fails the
build. Each block builds the crate's test executable with the lane's values and with `--release`, each with the
variable unset. The first block builds it once more with `--release` and the variable set to `shipped` as the
prefix of that one command, the start form's measure build; that executable keeps the test build's publication
run of 4 pairs and group bits of 2, so a measure on it is no timing of a shipped build's warm open. A later
build's measure build is the binary `kestrike-measure`, which the crate compiles outside tests with the feature
`measure`: its tick is `1 << 20` whatever the variable holds, its publication run and group bits are the shipped
build's, and the later block sets the variable nowhere. No workflow, hook or lane script sets the variable.

The ignored case `storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick`, the probe,
asserts that the tick reads `1 << 20` and names the tick it found when it fails; it opens no real device: the
fixture attaches a simulated one. At that
tick it then runs one install tick of a warm load over the simulated device, where one lane holds 23
entries, and asserts that the tick makes all of them resident, leaves none pending and moves the load to its
publication stage; it names the three counts when it fails. The first block
starts it by its exact name on each of its three executables, and a later build on its two test executables,
with no build of that file between an executable's build and
its probe: the block holds each ordinary executable's SHA-256 from its build to its probe and ends where a
command between them rebuilt the file. It ends unless the two ordinary executables each read one case failed
with `install_run found 16` and exit 101, and the first block's measure executable reads one case passed and
exit 0; the binary holds no case, and a later build checks its copy's symbols in its place, as the section "The
symbol check" states. The
exit is the probe's own status, which the block compares apart from the probe's output. The probe and the
capture of its output run together 300 seconds at most and are killed five seconds later where they outlive
their end signal, so a process that the probe left behind with the output open ends the capture at that
bound and the block ends there. The block takes 65,536
bytes of its output at most, counts the bytes it took, and ends where that count reached the bound or where
the output holds another count of result lines than one. Ahead of the shell's substitution, which drops a
NUL, `tr` turns each NUL of those bytes into a byte of value 1, so the count is of the bytes taken.

## The codegen units

The start form uses the start commit's source with the cell harness, built at one codegen unit rather than its
own manifest's default of sixteen, and its measured executable is a release test build. The head form also uses
one unit, and its measured executable is the binary `kestrike-measure`, a release build of the crate outside
tests with the feature `measure`. The first block sets `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1` as the prefix
of each of its four release commands: the ordinary release test build, the release test run behind it, the
measure build and the binder's build. A later block builds under its manifest's `codegen-units = 1` line and
sets no override. Each block builds its measure executable with `-v`. In the first block the function `units` reads that
build's compiler output and the executable's path, which `-v` prints between backticks behind the word
`Executable`: it ends the block unless the output holds exactly one compiler line of the library
test target of `kestrike` (`--crate-name kestrike` with `--test`) and that line reads `-C codegen-units=1`. A
line that names the option more than once, in any spelling rustc takes (`-C codegen-units`, `-Ccodegen-units`,
`--C=codegen-units`, `--codegen codegen-units` or `codegen_units`), counts as none at one unit. A spelling
counts where it opens an argument, behind a space: `-C`, `--C` or `--codegen` with the value behind one space
or one equals sign, or the short form with the value joined to it. The option's text inside a path, behind
another character than a space, is not counted. The arguments start behind the line's
` --crate-name kestrike `, which Cargo puts first, so the program's path ahead of it is not read for the
option, and a line that holds that text twice, apart or with one space between the two, counts as none at
one unit. Cargo prints the compiler's program unquoted at the start of a running line, so a line end in the
program's path splits that line. Each block therefore calls `compiler` directly ahead of its measure build, in
that build's directory: it takes the program from the command that Cargo states behind
`cargo --explain E0000`, a code rustc refuses, and ends the block where the statement has another form, where
the program or its resolved path, each read whole with its trailing line ends, holds a control byte (a value
of 1 to 31, or 127), or where that text resolves to no one program, as where Cargo names a wrapper ahead of
the compiler. Behind that Cargo command the substitution holds `|| :`, so the command's expected failure ends
no substitution that keeps `set -e`, as one does under `inherit_errexit` and in POSIX mode, ahead of the read
of the statement. `units` ends the block where a line that holds ` --crate-name kestrike ` opens as no running
line, where a running line holds a control byte, or where the library test target's line does not open with
the program `compiler` checked; these refusals read what Cargo prints and authenticate neither the compiler
nor the executable. The check reads
the options the printed line shows; an option from an argument file or a compiler wrapper stands outside that
line. `units` counts a compiler line and an executable line of one fresh run of a pinned, unwrapped Cargo; it
does not prove their association by itself, and a replaced Cargo, a compiler wrapper or hidden arguments stand
outside the recipe. A build that Cargo reports fresh prints no such line, and the block ends there. `units` also ends the block
where the output holds no `Executable` line or more than one, and where that line's path holds a quote, a
backtick or white space, or the line does not end at the backtick that closes the path; Cargo prints a path
that holds a space or a quote with its shell quoting: a build directory whose path holds a space or a quote
is refused, and the refusal names the line. Each refusal of `units` ends with the counts it read: the compiler
lines of the library test target, those at one codegen unit and the executable lines. On a pass it prints the
executable's path alone on its standard output.

A later build runs `cargo clean --locked --release -p kestrike` ahead of `compiler`, so its measure build compiles
both of the crate's units and prints both compiler lines, and then builds the binary with
`cargo build -v --locked --release -p kestrike --features measure --bin kestrike-measure --message-format=json-render-diagnostics`.
Cargo prints the compiler lines on standard error and the artifact records on standard output; the block hands
the first stream to its own `units` and the second to `emitted`. That `units` reads the command of each running
line, between its backticks, as the words of Cargo's shell quoting: a space outside quotes ends a word, a
single quote opens and closes a quoted part, and a backslash outside quotes takes the next character as written,
as Cargo writes `'\''` for a quote and `'\!'` for an exclamation mark. It ends the block where a running line
does not end at the backtick that closes its command or holds a quote that does not close. It reads a running
line as one of the crate `kestrike` or `kestrike_measure` where a `--crate-name` word stands ahead of that
crate's name. It ends the block unless the stream holds exactly one running line of the crate `kestrike` and one
of `kestrike_measure`, each opening with the program `compiler` checked, written unquoted, and the words
`--crate-name` and the crate, each holding one `--crate-name` word, each naming the option once, read as words in
the spellings above, as the words `-C` and `codegen-units=1`, and holding the words `--cfg` and
`feature="measure"`, and neither holding the word `--test`. It refuses a line that holds a `--cfg=` word, or a
`--cfg` word ahead of another word that sets `feature`, with or without spaces around the name. A quoted path's text is part of that path's word and
counts as none of these words. It refuses a line that holds either crate name argument and opens as no running
line, and a running line that holds a control byte, as the first block's does; its refusal names the counts of
the two compiler lines and of those at one unit with the feature, and on a pass it prints nothing. It reads the
crate of each `--extern` word's value and of each `--extern=` word of the two lines, the text ahead of its first
`=`: each line links the product build's
dependencies of the crate's manifest, `kept_threads`, `libc`, `memchr`, `polyval`, `sha2`, `spdk_sys` and
`subtle`, and the feature `measure`'s entries, `serde` and `serde_json`, and the binary's line links `kestrike`
beside them. It ends the block naming each other crate that a line links and each crate of that set that a line
does not link. The kind's listing reads the crate's resolution under its default features, and this read holds
the direct dependencies of the measure build's own selection. `emitted` reads the binary's path from the bin target's
artifact record, as `bound` reads the binder's: each starts the tool `bin-executable` through the launcher on its
build's messages, and the block ends unless the tool counts one path that begins with `/` and holds only scalar
values at or above U+0020 other than `"` and `\`. The clean removes the release
artifacts of the crate that the block's release test pass built ahead of it; that pass ran and was probed first.

The count is recorded beside the executable's digest in a file of its own. Each block writes one line,
the measure copy's SHA-256 and `codegen-units=1`, the count `units` verified, into `$kind/measure-<T>-<H>.units`
beside the measure copy, staged under a fresh name and renamed behind both copies and ahead of the pair file.
It then takes the SHA-256 of the copy under its final name again, ends with an error where the file's bytes
are not that one line of that digest and the count 1, or where that digest is not the one it took from the
staged file it probed, and prints the file's line as the fourth line of its
receipt, which the section "Reading a pair" gives. The block of the section
"Reading a pair" compares the count file, under the reader's lock, with the line of the digest it verified for
the measure copy it took and the count 1, and prints that line. Whoever starts a measured run copies the line
that block printed into the run's notes beside the executable's digest; the measure command's own record holds
the digest and no count. A digest alone is no proof of the count.

Each block also ends, ahead of its first build and beside its check of the measure variable, where its
environment holds `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS`, `CARGO_INCREMENTAL`,
`CARGO_BUILD_INCREMENTAL`, `CARGO_BUILD_TARGET`, a variable whose name starts with `CARGO_PROFILE_` or a variable
`CARGO_TARGET_<TRIPLE>_RUSTFLAGS`, `CARGO_TARGET_<TRIPLE>_LINKER` or `CARGO_TARGET_<TRIPLE>_RUNNER` for any
target triple, and it names the variable. Each block refuses either incremental variable at any value; under
a true value Cargo adds `-C incremental` to the release compiler line, which still names one codegen unit
once. Each block refuses `CARGO_BUILD_TARGET` at any value too: its Cargo commands name no target, so under
that variable Cargo builds the measure executable for the triple the variable names. A target's linker variable names the
program that links the measured executable, and a target's runner variable names a program under which Cargo
runs the block's cases. It reads the two incremental names, `CARGO_BUILD_TARGET` and the names of the four patterns from the list of exported
names that `compgen -e` prints, and it ends with an error where that list cannot be read, so a failed listing
never reads as an empty one.
It excepts the names it sets itself as command prefixes, whose
prefix overrides an inherited value: in each block the lane's two, `CARGO_PROFILE_DEV_OPT_LEVEL` and
`CARGO_PROFILE_DEV_DEBUG`, on its lane builds, and in the first block `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` on
its release builds. A later block refuses that third name, which would override its manifest's line. The
refusal reads the environment. The configuration of the tree a block builds is its commit's
`.cargo/config.toml`: at both of its reads a later block holds that file in its checkout to the blob of the
captured commit, and the first block holds it in the start tree to the blob of the start commit. Each refuses
an entry `.cargo/config` at that tree's root, which Cargo reads ahead of that file and an ignore rule hides
from the status. It also refuses a `.cargo/config.toml` that holds the letters `include` or a backslash in any
line, or whose first three bytes are a byte order mark, read by `awk` under `LC_ALL=C`: Cargo loads the files
that the key `include` names, and an ignore rule hides such a file from the status. Cargo 1.99.0 loaded
the named file for the plain key, for a quoted key with its first letter written as the escape `\u0069`,
`\U00000069` or `\x69`, and for the plain key behind a byte order mark, in one run each. The commit's file
holds none of the three in the start commit and in this one. A Cargo configuration file outside the tree, in a parent directory or in Cargo's home, is the
operator's to keep empty.

A host that runs a publishing block holds at least 32 GiB of memory for the block's builds. The first block's
measure build, its `cargo test -v --locked -p kestrike --lib --release --no-run` under
`KESTRIKE_MEASURE_INSTALL_RUN=shipped` and `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1` in the start tree, completed
twice on an aarch64 host of 32 vCPUs (Neoverse V2) and 256 GiB, in 31 minutes and 47 seconds and in 31 minutes
and 26 seconds, and `/usr/bin/time -v` read the peak resident size of its largest process as 27,759,384 KiB and
27,760,652 KiB, about 26.5 GiB. A later block's measure build, under its manifest's one unit, read
17,638,220 KiB in one run of 18 minutes on the same host; it built the tree that first held the entry of
2026-12-15 on a publishing block's memory in `docs/DECISIONS.md`. The entry of 2026-12-05 on the release profile in
`docs/DECISIONS.md` records an earlier one-unit build of the library test target that passed 23 GiB and did not
finish inside 24 GiB.

## The symbol check

A later build checks its measure copy with the tool `measure-symbols` of `crates/kestrike-tools`, run as
`timeout -k 5 300 bash scripts/tool.sh measure-symbols /dev/fd/7` on the copy it holds on descriptor 7, behind
the copy's digest. The tool reads the file's ELF symbol table and no source. It reads each row of the kinds
`STT_NOTYPE`, `STT_FUNC` and `STT_GNU_IFUNC`, and refuses each such symbol that the table defines and that is of
libtest's crate `test`; that is named `bcmp`, `memcmp`, `__sanitizer_weak_hook_memcmp` or `LLVMFuzzer*`, or is of
libFuzzer's namespace `fuzzer`, local names, qualified members, thunks and thread-local wrappers included, or of the crate
`libfuzzer_sys`; or that is of the crate `kestrike` or `kestrike_measure` through a module `tests` or `*_tests`
other than the library's `storage::device::spdk::hardware_tests` and `storage::volume::warm::cycle_tests`, each
read from the crate root through modules. It refuses a table that defines no `main`, no
function of the two crates or no function of them with local binding (`STB_LOCAL`), where only an `STT_FUNC` row whose section index names an `SHT_PROGBITS` section header
with `SHF_EXECINSTR` counts. A symbol that the table names undefined passes, as `bcmp` and `memcmp` stand in a binary that
takes them from the C library. A pass covers the rows of the three kinds alone: code that the compiler inlined has no
row of its own in the table, and the tool skips the rows of every other type, `STT_OBJECT` and `STT_TLS` among them.
It reads Rust's v0 mangling, the paths of a name's generic arguments, impl types,
bounds and instantiating crate included, and the legacy one behind a suffix that opens with `.`, whose last component
before its hash it reads as the item. It reads a name that opens with `_ZN` as a legacy Rust name only where
its last component, at the name's end or ahead of such a suffix, is a hash, `h` and 16 hex digits: a `_ZN`
name with no such hash is read as no Rust name, as a C++ name is, and passes this reading. It refuses as a
Rust name it cannot read a legacy name that holds `$LT$`, the form in which that mangling writes an impl type or
a generic argument, or that holds more than 500
components or more than 1 MiB of their text, a v0 name with a Punycode identifier, and a v0 name that nests its path, type and constant
entries past 500 deep, enters them more than 65,536 times or reads more than 1 MiB of identifiers, of
constants' digits and of base-62 numbers, its backrefs' reads included. On a pass it prints one line, the
SHA-256 of the bytes it read, two spaces and `passed`, and exits 0; it prints one line a refusal behind the same
digest and exits 1, and it writes one line on standard error and exits 2 where it reads no symbol table of whole rows linked to a string table, where
the table's names hold more bytes than the file or where its refusal lines would. The block
ends, with the tool's lines, unless the tool exits 0 and its line is the digest the block took of the copy and
`passed`.

The verdict is recorded beside the count. A later block writes the tool's line into
`$kind/measure-<T>-<H>.symbols` beside the count file, staged under a fresh name on descriptor 4 and renamed behind
the count file and ahead of the pair file. Behind the renames it ends where that file's bytes are not the line of
the copy's digest and `passed`, and it prints the line as the fifth and last line of its receipt. The first block
writes no symbols file: the start form's copy is a test executable, whose cases the probe runs. The block of the
section "Reading a pair" holds the symbols file of a pair whose tree is not the start commit to the line of the
digest it verified and `passed`, as it holds the count file.

## Commands

Run them in bash from the root of a checkout of the commit that holds this file. `head` is that commit. Each
block is one parenthesized command, which runs in a subshell: paste or run it whole, as a command of its
own. The run form of a publishing block, the first block or a later build's, is a fresh, non-interactive
bash that reads no startup file, under an
environment that its command line names, with the block's text in a file:
`env -i PATH="$PATH" HOME="$HOME" LANG=C.UTF-8 TMPDIR="${TMPDIR:-/tmp}" bash --noprofile --norc <block-file>`.
It hands the block the calling shell's `TMPDIR`, or `/tmp` where that shell holds none or an empty one: the
cell's cases make their scratch directories under it, and `Scratch::new` takes an absolute value as given and
resolves a relative one against the test process's working directory, so an empty value, which the form
replaces with `/tmp`, puts a case's scratch directory in that working directory itself. The scratch path is
UTF-8 text: the start tree's cases hand a child's environment entries to the start commit's launcher as text,
through `child_env` of `cell/tools_tests.rs`, and a case panics there on an entry outside UTF-8.
The form passes no `CARGO_HOME`, `RUSTUP_HOME` or `RUSTUP_TOOLCHAIN`: under it Cargo's home is `$HOME/.cargo`,
whose configuration file is the one the operator keeps empty, rustup's home is `$HOME/.rustup`, and the
toolchain is the one rustup selects there.
What this text states of a publishing block's byte comparisons holds for a block run in that form. A block
pasted into another shell runs under that shell's options, functions, signal handlers, hash table of command
locations and aliases, and this text bounds none of them. The block of "Reading a pair" takes its four
inputs from the shell it is pasted into, so it has no run form, and it holds neither the opening `hash -r`
nor the unset of `LC_ALL`. The guards in a block's own lines (`hash -r` at its opening,
the unsets of its names, `command` and the `LC_ALL=C` prefixes) stay as a second defense behind the run form.
The opening `hash -r` empties bash's table of remembered command locations, so a location that the calling
shell held for a name starts no command of the block; in a shell whose hashing is turned off (`set +h`) that
line fails and ends the block. A block sets
`set -e -o pipefail` inside the parentheses, so it ends at the first failure that its own text
does not handle, a command that feeds a pipeline included, and nothing of the block runs behind such a
refusal: a `cargo tree` that fails ends its block at the command that holds it, a later build ahead of the
listing's hash and comparison, a further tree of the start form at the assignment that takes its listing,
ahead of its compare with the kind's listing, and
a seeding ahead of both renames and the receipt, with its two staged files removed, and the one
inside `depends` ends it ahead of the filters. A block handles some failures itself, in an `if` or with
`||`, where its text names the next step. That holds for a block run as a command of its own. As the
condition of an `if`, or ahead of `||` or `&&`, bash ignores the `set -e` inside the parentheses and the
block runs past a refusal, and bash's manual names a command behind `!` beside them: a block is run in
none of those places. Behind that line each block, the block of "Reading a pair" included, turns
`nocasematch` off, so its patterns match by exact case in a shell whose caller set that option. Each block
sets every name it uses, `kind`
included, so the later block needs nothing of the first block's shell. Its subshell inherits the variables of
the shell it is pasted into with their attributes, so each block first unsets `IFS`, `LC_ALL` and every name
that it assigns or exports outside a command's prefix, first as a name reference and then as a variable: a
lower-case, upper-case or integer attribute or a name reference that the caller's shell declared on one of
them changes no value the block stores, and a read-only one ends the block at that line. `unset -v` removes
the variable of the nearest scope alone: where the block runs inside a function, a name that the function
declares stays declared, and a name that two calling scopes declare then shows the outer declaration with its
attributes. Behind the two unsets the block therefore ends, with a message, where `declare -p` still prints
one of those names, and behind its unset of `GIT_NO_REPLACE_OBJECTS` it ends the same way for that name. A
block is pasted at a shell's top level, or run in a function that declares none of its names. With them it removes
a name reference, and no ordinary variable, from `GIT_NO_REPLACE_OBJECTS`, `KESTRIKE_MEASURE_INSTALL_RUN` and
four names it sets as a command's prefix alone, the two dev profile values, the codegen unit count and `ROOT`:
an assignment or an export through a name reference sets the
variable it refers to, and the command gets no variable of the name the block wrote. `LC_ALL` is set as a
command's prefix alone and stands among the names the block unsets as a variable and checks: behind a name
reference that a second calling scope declares, the prefix `LC_ALL=C` would set the variable it refers to and
its command would read its lines under the caller's locale, so the block ends there with the message. An
`LC_ALL` that the calling shell exports is unset with the other names, and a command of the block that
carries no prefix runs under the locale that the caller's `LANG` and other `LC_` variables give. Behind its refusal of
the names that `git rev-parse --local-env-vars` lists and ahead of its export, it unsets
`GIT_NO_REPLACE_OBJECTS` as a variable: bash exports no array, and the refusal reads an inherited empty
array of that name as unset, so the export of that array would reach no Git command. A
block that ends at a failed command while a staged file of its own stands in `$kind` removes that file as
it ends.

```bash
(
set -e -o pipefail
hash -r
shopt -u nocasematch
set -- IFS name exported names start head cell measure volume parent overlay probe root tree kind seeded closure sown noted \
  listed whole lane held release program measured copy kept pair staged paired earlier summed counted made mated aside filed tallied \
  digest binder second sums locksum listsum treesum compared counts mask CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR CARGO_RESOLVER_LOCKFILE_PATH CARGO_TERM_COLOR \
  CARGO_TERM_QUIET CARGO_TERM_VERBOSE LC_ALL
unset -n "$@" GIT_NO_REPLACE_OBJECTS KESTRIKE_MEASURE_INSTALL_RUN CARGO_PROFILE_DEV_OPT_LEVEL \
  CARGO_PROFILE_DEV_DEBUG CARGO_PROFILE_RELEASE_CODEGEN_UNITS ROOT
unset -v "$@"
test -z "$(declare -p "$@" 2>/dev/null)" || { echo "a calling scope declares a name this block sets" >&2; false; }
test -z "${KESTRIKE_MEASURE_INSTALL_RUN+set}"
for name in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS; do
  test -z "${!name+set}" || { printf 'the environment sets %s\n' "$name" >&2; false; }
done
exported="$(compgen -e)" || { echo "the environment's names cannot be listed" >&2; false; }
while IFS= read -r name; do
  case "$name" in
    CARGO_PROFILE_DEV_OPT_LEVEL | CARGO_PROFILE_DEV_DEBUG | CARGO_PROFILE_RELEASE_CODEGEN_UNITS) ;;
    CARGO_PROFILE_* | CARGO_TARGET_*_RUSTFLAGS | CARGO_TARGET_*_LINKER | CARGO_TARGET_*_RUNNER | CARGO_INCREMENTAL | CARGO_BUILD_INCREMENTAL | CARGO_BUILD_TARGET)
      printf 'the environment sets %s\n' "$name" >&2; false ;;
  esac
done <<<"$exported"
names="$(git rev-parse --local-env-vars)"
test -n "$names"
for name in $names; do
  test -z "${!name+set}" || { printf 'the environment sets %s\n' "$name" >&2; false; }
done
unset -v GIT_NO_REPLACE_OBJECTS
test -z "$(declare -p GIT_NO_REPLACE_OBJECTS 2>/dev/null)" || { echo "a calling scope declares GIT_NO_REPLACE_OBJECTS" >&2; false; }
export GIT_NO_REPLACE_OBJECTS=1
test "$(git rev-parse --show-toplevel)" = "$(pwd -P)"
case "$(pwd -P)" in *[{}]*) echo "the checkout's path holds a brace" >&2; false ;; esac
export CARGO_TERM_COLOR=never CARGO_TERM_QUIET=false CARGO_TERM_VERBOSE=false
start=a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3
head="$(git rev-parse HEAD)"
cell=crates/kestrike/src/storage/device/spdk/hardware_tests/cell
measure=crates/kestrike-tools/tests/measure
volume=crates/kestrike/src/storage/volume
parent=crates/kestrike/src/storage/device/spdk/hardware_tests.rs
overlay=("$cell" "$measure/tape.jsonl" "$measure/samples.jsonl" "$measure/workload.json")
probe=storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick
root="$(pwd -P)"
tree="${root%/*}/kestrike-start"
export CARGO_TARGET_DIR="$tree/target" CARGO_BUILD_BUILD_DIR="$tree/target" \
  CARGO_RESOLVER_LOCKFILE_PATH="$tree/Cargo.lock"
built() {
  awk '{ print > "/dev/stderr" }
    /^ *Executable unittests src\/lib\.rs \(/ { sub(/^[^(]*\(/, ""); sub(/\)$/, ""); print; n++ }
    END { exit n != 1 }'
}
units() {
  awk 'BEGIN { program = ARGV[1]; delete ARGV[1] } { print > "/dev/stderr" }
    / --crate-name kestrike / && !/^ *Running `/ { print "units: line " NR " holds the crate name argument and does not open as a running line: " $0 > "/dev/stderr"; bad++ }
    /^ *Running `/ && /[\001-\037\177]/ { print "units: line " NR " is a running line that holds a control byte" > "/dev/stderr"; bad++ }
    /^ *Running `/ && / --crate-name kestrike / && / --test / { n++; a = $0; c = 0
      t = a; sub(/^ */, "", t)
      if (index(t, "Running `" program " --crate-name kestrike ") != 1) { print "units: line " NR " does not open with the program that the block checked: " $0 > "/dev/stderr"; bad++ }
      for (t = a; (i = index(t, " --crate-name kestrike ")) > 0; t = substr(t, i + 1)) c++
      if (c == 1 && sub(/^.* --crate-name kestrike /, " ", a) == 1) { s = a
        if (gsub(/ ((-[A-Za-z]*C|--C|--codegen)[ =]|-[A-Za-z]*C)codegen[-_]units=/, "", s) == 1 && a ~ / -C codegen-units=1[ `]/) one++ } }
    /^ *Executable `/ { e++; path = $0; sub(/^ *Executable `/, "", path)
      if (sub(/`$/, "", path) != 1 || path ~ /[[:space:]\047"`]/) { print "units: line " NR " names a path with a quote, a backtick or white space, or no closing backtick: " $0 > "/dev/stderr"; bad++ } }
    END { ok = n == 1 && one == 1 && e == 1 && !bad
      if (ok) print path
      else printf "units: read %d compiler lines of the library test target, %d at one codegen unit, and %d executable lines\n", n, one, e > "/dev/stderr"
      exit !ok }' "$program"
}
compiler() {
  local said found
  said="$(cargo --locked --explain E0000 2>&1 || :; printf x)"
  program="${said#*"error: process didn't exit successfully: \`"}"
  found="${program%" --explain E0000\` (exit status: 1)"$'\n'x}"
  test "$program" != "$said" && test "$found" != "$program" || {
    printf 'compiler: Cargo states no command of its compiler in the form this block reads:\n%s\n' "${said%x}" >&2; return 1; }
  program="$found"
  awk 'BEGIN { exit ARGV[1] ~ /[\001-\037\177]/ }' "$program" || {
    printf 'compiler: the program that Cargo runs as its compiler holds a control character: %q\n' "$program" >&2; return 1; }
  found="$(type -P -- "$program" && printf x)" && found="$(realpath -e -- "${found%$'\n'x}" && printf x)" || {
    printf 'compiler: no program resolves from the one that Cargo runs as its compiler: %q\n' "$program" >&2; return 1; }
  found="${found%$'\n'x}"
  awk 'BEGIN { exit ARGV[1] ~ /[\001-\037\177]/ }' "$found" || {
    printf 'compiler: the resolved path of the program that Cargo runs as its compiler holds a control character: %q\n' "$found" >&2; return 1; }
  printf 'compiler: Cargo runs %s, which resolves to %s\n' "$program" "$found" >&2
}
bound() {
  env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" bin-executable kestrike-bind
}
clean() {
  local status marked
  status="$(git -C "$1" status --porcelain --untracked-files=all)" || return 1
  marked="$(git -C "$1" ls-files -v | awk '!/^H /')" || return 1
  test -z "$status$marked" || {
    { printf 'clean: %s reads\n' "$1"; printf '%s\n' ${status:+"$status"} ${marked:+"$marked"}; } >&2
    return 1; }
  test "$(git -C "$1" rev-parse HEAD)" = "$head"
}
overlaid() {
  local entry path blob marked found wanted
  test "$(git -C "$tree" rev-parse HEAD)" = "$start" || return 1
  marked="$(git -C "$tree" ls-files -v | awk '!/^H /')" || return 1
  test -z "$marked" || { printf 'clean: %s reads\n%s\n' "$tree" "$marked" >&2; return 1; }
  git -C "$root" ls-tree -r -z "$head" -- "${overlay[@]}" | while IFS= read -r -d '' entry; do
    path="${entry#*$'\t'}" blob="${entry%%$'\t'*}"
    blob="${blob##* }"
    test "$path" != "$cell/binding.rs" || blob="$(git -C "$root" rev-parse "$head:$cell/binding_start.rs")"
    test -f "$tree/$path" && test ! -L "$tree/$path" || exit 1
    test "$(git hash-object --no-filters -- "$tree/$path")" = "$blob" || exit 1; done || return 1
  found="$(git -C "$tree" status --porcelain -z --untracked-files=all "$@" | LC_ALL=C sort -z \
    | sha256sum)" || return 1
  wanted="$({ printf ' M %s\0' "$parent" "$volume/helpers.rs" "$volume/mod.rs" "$volume/warm.rs" "$volume/warm_cycle_tests.rs"
      git -C "$root" ls-tree -r -z --name-only "$head" -- "${overlay[@]}" | sed -z 's/^/?? /'; } \
    | LC_ALL=C sort -z | sha256sum)" || return 1
  test "$found" = "$wanted" || {
    git -C "$tree" status --porcelain --untracked-files=all "$@" >&2; return 1; }
  sha256sum --quiet -c <<EOF
445e6b370a85d3290f23592fa9e0ca93971ed896c4db568779408a60398423d2  $tree/$parent
0a1480c551dc05a947804ee15e26cee97081ac7f5f7d9df826cbfadc8c0669da  $tree/$volume/warm_cycle_tests.rs
bbe11e7d81e091e459bf714ad552aca9cc3a606a28d6d491fd181a29dfa88f2e  $tree/$volume/warm.rs
3de35c42772bf2f44941e24bb340af1a06beac8672e8bdee38240afb1eb01f88  $tree/$volume/helpers.rs
113d529f6d07efbe0e5aea02c99c9f574d2dd382a5c0f8a2715f4003ebccdb8d  $tree/$volume/mod.rs
EOF
}
packages() {
  LC_ALL=C awk '/\r/ || !(/^\[\[package\]\]$/ || /^(name|version|source|checksum) = "[^"]*"$/ ||
      /^dependencies = \[$/ || /^ "[^"]*",$/ || /^\]$/ || /^version = [0-9]+$/ || /^#/ || /^$/) {
      print "packages: line " NR " stands outside the forms Cargo writes" > "/dev/stderr"; bad = 1; exit }
    /^\[\[package\]\]$/ { if (n != "") print n, v, s, c; n = v = s = c = "" }
    $1 == "name" { n = $3 } $1 == "version" { v = $3 } $1 == "source" { s = $3 } $1 == "checksum" { c = $3 }
    END { if (bad) exit 1; if (n != "") print n, v, s, c }' | LC_ALL=C sort
}
adapted() {
  local tracked own change other rows added
  tracked="$(git -C "$root" cat-file blob "$head:Cargo.lock" | packages)" || return 1
  own="$(packages < Cargo.lock)" || return 1
  change="$({ command diff /dev/fd/3 /dev/fd/4 || test "$?" = 1; } 3<<<"$tracked" 4<<<"$own" && echo closed)" || return 1
  test "${change##*$'\n'}" = closed || return 1; change="${change%closed}"; change="${change%$'\n'}"
  other="$({ LC_ALL=C command grep -c -v -E -e '^[0-9]+(,[0-9]+)?[acd][0-9]+(,[0-9]+)?$' -e '^[<>] ' -e '^---$' -e '^$' \
    || test "$?" = 1; } <<<"$change" && echo closed)" || return 1
  test "$other" = 0$'\n'closed || return 1
  rows="$({ LC_ALL=C command grep '^[<>]' || test "$?" = 1; } <<<"$change" && echo closed)" || return 1
  test "${rows##*$'\n'}" = closed || return 1; rows="${rows%closed}"; rows="${rows%$'\n'}"
  test "$tracked" = "$own" || test -n "$rows" || return 1
  printf 'adapted: packages left out (<) and packages added or moved (>):\n%s\n' "$rows" >&2
  added="$({ LC_ALL=C command grep -c '^>' || test "$?" = 1; } <<<"$rows" && echo closed)" || return 1
  test -n "$own" && test "$added" = 0$'\n'closed
}
listing() {
  cargo tree --locked -p kestrike -e normal,build,dev --prefix none -f '{p} {f}' \
    | ROOT=" ($(pwd -P)/" LC_ALL=C awk '{ at = index($0, ENVIRON["ROOT"]); if (at)
        $0 = substr($0, 1, at + 1) substr($0, at + length(ENVIRON["ROOT"])); print }' \
    | sed -e 's/ (\*)$//' -e 's/ *$//' | LC_ALL=C sort -u
}
reads() {
  local want="$1" file="$2" text code=0 line
  text="$(timeout -k 5 300 bash -c 'set -o pipefail; "$1" --ignored --exact "$2" 2>&1 | head -c 65536 | tr "\0" "\001"' \
      reads "$file" "$probe"
    code=$?; printf x; exit "$code")" || code=$?
  text="${text%x}"
  printf '%s\nexit %s\n' "$text" "$code" >&2
  test "$code" = "$want" || return 1
  test "$(printf '%s' "$text" | wc -c)" -lt 65536 || return 1
  test "$(grep -c '^test result: ' <<<"$text")" = 1 || return 1
  shift 2
  for line; do grep -qx -- "$line" <<<"$text" || return 1; done
}
unarmed() {
  local cases
  cases="$("$1" --list)" || return 1
  grep -q -x 'storage::device::spdk::hardware_tests::cell::measure::measure: test' <<<"$cases" || return 1
  test "$(grep -c -e 'an_armed_refusal_fails_the_thread_s_next_allocation_or_growth_once_and_counts_it' \
    -e 'a_flush_whose_key_reservation_is_refused_writes_its_rows_once_and_its_phase_closes_with_no_compared_sum' \
    <<<"$cases")" = 0
}
plain() {
  local name
  for name; do
    test ! -L "$name" && { test ! -e "$name" || test -f "$name"; } || return 1
  done
}
regular() {
  local name
  for name; do test -f "$name" && test ! -L "$name" || return 1; done
}
fresh() {
  test -f "/dev/fd/$2" && test "$(stat -c %d:%i:%h:%s -- "$1"):600" = "$(stat -L -c %d:%i:1:0:%a "/dev/fd/$2")" || {
    printf '%s is not the file this block staged\n' "$1" >&2; return 1; }
}
owned() {
  local found
  test -n "$2" || return 1
  if found="$(stat -c %d:%i -- "$1" 2>/dev/null)"; then
    test "$found" = "$2" || return 1
    return 0
  fi
  found="$(find "${1%/*}/" -mindepth 1 -maxdepth 1 -name "${1##*/}" -printf x)" && test -z "$found" || return 2
  return 1
}
undo() {
  local copy_read=0 kept_read=0
  owned "$copy" "$made" || copy_read=$?
  owned "$kept" "$mated" || kept_read=$?
  if test "$copy_read:$kept_read" = 0:1; then
    if test -z "$aside"; then rm -f -- "$copy" || :
    elif owned "$earlier" "$aside"; then mv -f -T "$earlier" "$copy" || :; fi
    earlier=
  fi
  case "$copy_read:$kept_read" in *2*) earlier= ;; esac
  owned "$earlier" "$aside" || earlier=
  owned "$staged" "$made" || staged=
  owned "$paired" "$mated" || paired=
  owned "$summed" "$filed" || summed=
  owned "$counted" "$tallied" || counted=
  rm -f -- ${staged:+"$staged"} ${paired:+"$paired"} ${earlier:+"$earlier"} ${summed:+"$summed"} ${counted:+"$counted"}
}
configured() {
  local blob
  test ! -e "$1/.cargo/config" && test ! -L "$1/.cargo/config" || {
    printf 'clean: %s reads\n.cargo/config\n' "$1" >&2; return 1; }
  test -f "$1/.cargo/config.toml" && test ! -L "$1/.cargo/config.toml" \
    && blob="$(git -C "$1" rev-parse --verify "$2:.cargo/config.toml")" \
    && test "$(git hash-object --no-filters -- "$1/.cargo/config.toml")" = "$blob" || {
    printf 'clean: %s reads\n.cargo/config.toml, not the blob of %s\n' "$1" "$2" >&2; return 1; }
  LC_ALL=C awk '/include/ || /\\/ || (NR == 1 && /^\357\273\277/) { held = 1 } END { exit held }' "$1/.cargo/config.toml" || {
    printf 'clean: %s reads\n.cargo/config.toml, which holds include, a backslash or a byte order mark\n' "$1" >&2; return 1; }
}
clean "$root"

git worktree add --detach "$tree" "$start"
git archive "$head" "${overlay[@]}" | tar -x -C "$tree"
sha256sum --quiet -c <<EOF
ae10efc8b20c43095a038631b847a98eedeadfd9485ec8b0d6042cf7cdfc612d  $tree/$cell/warmed.patch
40ff9a44d548f4b9290b83eb8891a9789558d1501cf20513d6d13fb65891df1f  $tree/$cell/tick.patch
06a3091250b6741a2632e5dd92c764d9c0fdb5663897e82606711fb286248ea9  $tree/$cell/wait.patch
EOF
git -C "$tree" apply "$cell/warmed.patch" "$cell/tick.patch" "$cell/wait.patch"
sed -i 's/^mod warm_cycle;$/mod cell;\nmod warm_cycle;/' "$tree/$parent"
git -C "$tree" diff --stat
test ! -L "$tree/$cell/binding.rs"
cp --remove-destination "$tree/$cell/binding_start.rs" "$tree/$cell/binding.rs"
overlaid --ignored
configured "$tree" "$start"
test ! -L "$tree/target" || { echo "target is a link in $tree" >&2; false; }
test ! -L "$root/target" || { echo "target is a link in $root" >&2; false; }
kind="$(cd .. && pwd)/kestrike-kind"
cd "$tree"
test ! -e Cargo.lock
test ! -L Cargo.lock
test ! -L "$kind"
test -e "$kind/start-form.lock" || mkdir "$kind"
test -d "$kind"
plain "$kind/.publish.lock"
exec 9>> "$kind/.publish.lock"
flock -n 9 || { echo "another run holds $kind" >&2; false; }
if test -e "$kind/start-form.lock"; then
  regular "$kind/start-form.lock" "$kind/closure.txt"
  (set -C; env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt lock "$kind" > Cargo.lock)
  compared="$(listing)"
  test -n "$compared" || { echo "no listing of this tree was taken" >&2; false; }
  env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt listing "$kind" | cmp - /dev/fd/3 3<<<"$compared"
else
  test ! -e "$kind.seed" && test ! -L "$kind.seed" || { printf '%s stands, the receipt of an earlier seeding\n' "$kind.seed" >&2; false; }
  (set -C; git -C "$root" cat-file blob "$head:Cargo.lock" > Cargo.lock)
  cargo metadata --format-version 1 > /dev/null
  adapted
  seeded= closure= sown= noted=
  trap 'owned "$seeded" "$sown" || seeded=; owned "$closure" "$noted" || closure=; rm -f -- ${seeded:+"$seeded"} ${closure:+"$closure"}' EXIT
  seeded="$(mktemp -u "$kind/start-form.XXXXXX")"
  closure="$(mktemp -u "$kind/closure.XXXXXX")"
  set -C; mask="$(umask)"; umask 077; exec 7> "$seeded"; umask "$mask"; set +C
  test ! -f /dev/fd/7 || sown="$(stat -L -c %d:%i /dev/fd/7)"
  fresh "$seeded" 7
  set -C; mask="$(umask)"; umask 077; exec 8> "$closure"; umask "$mask"; set +C
  test ! -f /dev/fd/8 || noted="$(stat -L -c %d:%i /dev/fd/8)"
  fresh "$closure" 8
  cp Cargo.lock /dev/fd/7
  whole="$(sha256sum < Cargo.lock)"
  listed="$(listing | tee /dev/fd/8 | sha256sum)"
  chmod 0644 /dev/fd/7 /dev/fd/8
  mv -T "$closure" "$kind/closure.txt"; closure=
  mv -T "$seeded" "$kind/start-form.lock" || {
    if owned "$kind/start-form.lock" "$sown"; test "$?" = 1 && owned "$kind/closure.txt" "$noted"; then rm -f -- "$kind/closure.txt"; fi
    false; }
  trap - EXIT
  exec 7<&- 8<&-
  env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt seed "$kind" "$head" "${whole%% *}" "${listed%% *}"
  env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt check "$kind"
  printf 'start-form.lock is seeded from the tracked Cargo.lock of %s\n' "$head"
fi

lane="$(CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test --locked -p kestrike --lib --no-run 2>&1 | built)"
held="$(sha256sum "$lane")"
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test --locked -p kestrike --lib -- storage::device::spdk::hardware_tests::cell::
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test --locked -p kestrike --lib -- storage::device::spdk::hardware_tests::cell:: --ignored --list
sha256sum --quiet -c <<<"$held"
reads 101 "$lane" 'install_run found 16' 'test result: FAILED\. 0 passed; 1 failed; .*'

release="$(CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 cargo test --locked -p kestrike --lib --release --no-run \
  2>&1 | built)"
held="$(sha256sum "$release")"
unarmed "$release"
CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 cargo test --locked -p kestrike --lib --release -- \
  storage::device::spdk::hardware_tests::cell::
sha256sum --quiet -c <<<"$held"
reads 101 "$release" 'install_run found 16' 'test result: FAILED\. 0 passed; 1 failed; .*'

compiler
measured="$(KESTRIKE_MEASURE_INSTALL_RUN=shipped CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 cargo test -v --locked -p kestrike --lib --release --no-run \
  2>&1 | units)"
copy="$kind/measure-$start-$head" kept="$kind/bind-$start-$head" pair="$kind/pair-$start-$head.sha256"
staged= paired= earlier= summed= counted= made= mated= aside= filed= tallied=
trap undo EXIT
staged="$(mktemp -u "$kind/measure.XXXXXX")"
set -C; mask="$(umask)"; umask 077; exec 7> "$staged"; umask "$mask"; set +C
test ! -f /dev/fd/7 || made="$(stat -L -c %d:%i /dev/fd/7)"
fresh "$staged" 7
cp -- "$measured" /dev/fd/7
chmod 0755 /dev/fd/7
exec 7< /dev/fd/7
unarmed /dev/fd/7
reads 0 /dev/fd/7 'test result: ok\. 1 passed; 0 failed; .*'
digest="$(sha256sum < /dev/fd/7)"
binder="$(CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 cargo build --locked --release -p kestrike --bin kestrike-bind \
  --message-format=json-render-diagnostics | bound)"
paired="$(mktemp -u "$kind/bind.XXXXXX")"
set -C; mask="$(umask)"; umask 077; exec 8> "$paired"; umask "$mask"; set +C
test ! -f /dev/fd/8 || mated="$(stat -L -c %d:%i /dev/fd/8)"
fresh "$paired" 8
cp -- "$binder" /dev/fd/8
chmod 0755 /dev/fd/8
exec 8< /dev/fd/8
second="$(sha256sum < /dev/fd/8)"
clean "$root"
regular "$kind/start-form.lock" "$kind/closure.txt"
overlaid
configured "$tree" "$start"
env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt lock "$kind" | cmp Cargo.lock -
locksum="$(env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt lock "$kind" | sha256sum)"
listsum="$(env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt listing "$kind" | sha256sum)"
treesum="$(sha256sum Cargo.lock)"
test "${#locksum}:${#treesum}:${#listsum}" = 67:76:67 || { printf 'no digest was taken of a kept file of %s or of Cargo.lock\n' "$kind" >&2; false; }
sums="${locksum%% *}  $kind/start-form.lock"$'\n'"$treesum"$'\n'"${listsum%% *}  $kind/closure.txt"
test "${locksum%% *}" = "${treesum%% *}" || { printf 'Cargo.lock holds other bytes than the kept lock of %s behind its compare\n' "$kind" >&2; false; }
if regular "$copy" "$kept" "$pair"; then
  (cd "$kind" && sha256sum -- "${copy##*/}" "${kept##*/}" | cmp -s -- - "${pair##*/}") \
    && echo "the earlier pair passes its check" >&2 || echo "the earlier pair fails its check" >&2
fi
plain "$copy" "$kept" "$pair" "$copy.units"
summed="$(mktemp -u "$kind/pair.XXXXXX")"
set -C; mask="$(umask)"; umask 077; exec 6> "$summed"; umask "$mask"; set +C
test ! -f /dev/fd/6 || filed="$(stat -L -c %d:%i /dev/fd/6)"
fresh "$summed" 6
printf '%s  %s\n' "${digest%% *}" "${copy##*/}" "${second%% *}" "${kept##*/}" >&6
chmod 0644 /dev/fd/6
exec 6< /dev/fd/6
counted="$(mktemp -u "$kind/units.XXXXXX")"
set -C; mask="$(umask)"; umask 077; exec 5> "$counted"; umask "$mask"; set +C
test ! -f /dev/fd/5 || tallied="$(stat -L -c %d:%i /dev/fd/5)"
fresh "$counted" 5
printf '%s  codegen-units=1\n' "${digest%% *}" >&5
chmod 0644 /dev/fd/5
exec 5< /dev/fd/5
test ! -e "$copy" || { exec 4< "$copy"; test -f /dev/fd/4; aside="$(stat -L -c %d:%i /dev/fd/4)"; }
trap '' HUP INT QUIT TERM USR1 USR2 ALRM VTALRM PROF XCPU XFSZ PIPE
test -z "$aside" || { earlier="$(mktemp -u "$kind/measure.XXXXXX")"; ln -T "$copy" "$earlier"; owned "$earlier" "$aside" || { printf '%s does not hold the earlier copy of %s\n' "$earlier" "$copy" >&2; earlier= aside=; false; }; }
mv -f -T "$staged" "$copy"; staged=
mv -f -T "$paired" "$kept"; paired=
if owned "$earlier" "$aside"; then rm -f -- "$earlier"; fi; earlier=
mv -f -T "$counted" "$copy.units"; counted=
mv -f -T "$summed" "$pair"
trap - EXIT
trap - HUP INT QUIT TERM USR1 USR2 ALRM VTALRM PROF XCPU XFSZ PIPE
owned "$copy" "$made" && owned "$kept" "$mated" && owned "$pair" "$filed" && owned "$copy.units" "$tallied" \
  || { printf '%s, %s, %s or %s does not hold the file this block staged for it\n' "$copy" "$kept" "$pair" "$copy.units" >&2; false; }
counts="$(sha256sum < /dev/fd/7)" && test "$counts" = "$digest" \
  || { printf '%s does not hold the bytes of the probed file\n' "$copy" >&2; false; }
cmp -s -- /dev/fd/5 - <<<"${counts%% *}  codegen-units=1" \
  || { printf '%s does not hold the digest of %s and the count 1\n' "$copy.units" "$copy" >&2; false; }
test "$(sha256sum < /dev/fd/8)" = "$second" || { printf '%s does not hold the bytes of the copied binder\n' "$kept" >&2; false; }
cmp -s -- /dev/fd/6 - <<<"${digest%% *}  ${copy##*/}"$'\n'"${second%% *}  ${kept##*/}" \
  || { printf '%s does not hold the digests of %s and %s\n' "$pair" "$copy" "$kept" >&2; false; }
printf '%s  %s\n' "${digest%% *}" "$copy" "${second%% *}" "$kept"
printf '%s\n' "$sums"
printf 'trees %s\n%s  %s\n%s  %s\n%s  codegen-units=1\n' "${copy##*/measure-}" "${digest%% *}" "${copy##*/}" \
  "${second%% *}" "${kept##*/}" "${counts%% *}"
)
```

## A later build of the kind

The start checkout is the first build of a kind. The start commit tracks no `Cargo.lock`, so its tree starts
with none. The block writes the head's tracked `Cargo.lock` into the start tree as a working copy, `cargo
metadata` adapts that copy once to the start tree's manifests, and the block keeps the adapted file as
`$kind/start-form.lock` beside the listing of the executable's packages. A further tree of the start form is
the same block run where `$kind/start-form.lock` stands: it creates its working copy from the bytes of the
kept lock that the receipt tool's `lock` writes behind its check, adapts nothing and compares its listing
with the bytes of the kind's listing that the tool's `listing` writes the same way. Every later build of the kind (this commit's tree, each candidate's tree) builds
under the `Cargo.lock` its own commit tracks and runs these commands from the root of its own checkout, which
stands beside the kind's directory as the first build's checkout does:

```bash
(
set -e -o pipefail
hash -r
shopt -u nocasematch
set -- IFS name exported names start head cell measure volume parent overlay probe root tree kind seeded closure sown noted \
  listed whole lane held release program measured copy kept pair staged paired earlier summed counted made mated aside filed tallied \
  digest binder second sums locksum listsum treesum compared counts mask CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR CARGO_RESOLVER_LOCKFILE_PATH CARGO_TERM_COLOR \
  CARGO_TERM_QUIET CARGO_TERM_VERBOSE LC_ALL symbols vetted sealed placed renamed left
unset -n "$@" GIT_NO_REPLACE_OBJECTS KESTRIKE_MEASURE_INSTALL_RUN CARGO_PROFILE_DEV_OPT_LEVEL \
  CARGO_PROFILE_DEV_DEBUG CARGO_PROFILE_RELEASE_CODEGEN_UNITS ROOT
unset -v "$@"
test -z "$(declare -p "$@" 2>/dev/null)" || { echo "a calling scope declares a name this block sets" >&2; false; }
test -z "${KESTRIKE_MEASURE_INSTALL_RUN+set}"
for name in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS; do
  test -z "${!name+set}" || { printf 'the environment sets %s\n' "$name" >&2; false; }
done
exported="$(compgen -e)" || { echo "the environment's names cannot be listed" >&2; false; }
while IFS= read -r name; do
  case "$name" in
    CARGO_PROFILE_DEV_OPT_LEVEL | CARGO_PROFILE_DEV_DEBUG) ;;
    CARGO_PROFILE_* | CARGO_TARGET_*_RUSTFLAGS | CARGO_TARGET_*_LINKER | CARGO_TARGET_*_RUNNER | CARGO_INCREMENTAL | CARGO_BUILD_INCREMENTAL | CARGO_BUILD_TARGET)
      printf 'the environment sets %s\n' "$name" >&2; false ;;
  esac
done <<<"$exported"
names="$(git rev-parse --local-env-vars)"
test -n "$names"
for name in $names; do
  test -z "${!name+set}" || { printf 'the environment sets %s\n' "$name" >&2; false; }
done
unset -v GIT_NO_REPLACE_OBJECTS
test -z "$(declare -p GIT_NO_REPLACE_OBJECTS 2>/dev/null)" || { echo "a calling scope declares GIT_NO_REPLACE_OBJECTS" >&2; false; }
export GIT_NO_REPLACE_OBJECTS=1
test "$(git rev-parse --show-toplevel)" = "$(pwd -P)"
case "$(pwd -P)" in *[{}]*) echo "the checkout's path holds a brace" >&2; false ;; esac
export CARGO_TERM_COLOR=never CARGO_TERM_QUIET=false CARGO_TERM_VERBOSE=false
head="$(git rev-parse HEAD)"
probe=storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick
built() {
  awk '{ print > "/dev/stderr" }
    /^ *Executable unittests src\/lib\.rs \(/ { sub(/^[^(]*\(/, ""); sub(/\)$/, ""); print; n++ }
    END { exit n != 1 }'
}
units() {
  awk 'BEGIN { program = ARGV[1]; delete ARGV[1]
      split("kept_threads libc memchr polyval sha2 spdk_sys subtle", product, " "); split("serde serde_json", feature, " ")
      for (i in product) reviewed[product[i]] = 1
      for (i in feature) reviewed[feature[i]] = 1 } { print > "/dev/stderr" }
    / --crate-name kestrike(_measure)? / && !/^ *Running `/ { print "units: line " NR " holds a crate name argument and does not open as a running line: " $0 > "/dev/stderr"; bad++ }
    /^ *Running `/ && /[\001-\037\177]/ { print "units: line " NR " is a running line that holds a control byte" > "/dev/stderr"; bad++; next }
    /^ *Running `/ { t = $0; sub(/^ *Running `/, "", t); closed = t ~ /`$/; t = substr(t, 1, length(t) - 1)
      split("", w); k = 0; word = ""; open = 0; quoted = 0
      for (i = 1; closed && i <= length(t); i++) { ch = substr(t, i, 1)
        if (quoted) { if (ch == "\047") quoted = 0; else word = word ch; continue }
        if (ch == "\047") { quoted = 1; open = 1 }
        else if (ch == "\\") { if (i == length(t)) closed = 0; else { word = word substr(t, ++i, 1); open = 1 } }
        else if (ch == " ") { if (open) w[++k] = word; word = ""; open = 0 }
        else { word = word ch; open = 1 } }
      if (!closed || quoted) {
        print "units: line " NR " is a running line whose command does not close: " $0 > "/dev/stderr"; bad++; next }
      if (open) w[++k] = word
      c = 0; crate = ""
      for (i = 1; i <= k; i++) if (w[i] == "--crate-name") { c++
        if (crate == "" && i < k && (w[i + 1] == "kestrike" || w[i + 1] == "kestrike_measure")) crate = w[i + 1] }
      if (crate == "") next
      if (index(t, program " ") != 1 || w[1] != program || w[2] != "--crate-name" || w[3] != crate) { print "units: line " NR " does not open with the program that the block checked: " $0 > "/dev/stderr"; bad++ }
      u = 0; unit = 0; featured = 0; tested = 0
      for (i = 1; i <= k; i++) { if (w[i] == "--test") tested = 1
        if (w[i] == "--cfg" && i < k && w[i + 1] == "feature=\"measure\"") featured = 1
        else if ((w[i] == "--cfg" && i < k && w[i + 1] ~ /^ *feature *=/) || w[i] ~ /^--cfg=/) {
          print "units: line " NR " sets a feature or a joined cfg other than the feature measure: " $0 > "/dev/stderr"; bad++ }
        if (w[i] ~ /^(-[A-Za-z]*C|--C|--codegen)$/ && i < k && w[i + 1] ~ /^codegen[-_]units=/) {
          u++; unit = (w[i] == "-C" && w[i + 1] == "codegen-units=1"); i++ }
        else if (w[i] ~ /^((-[A-Za-z]*C|--C|--codegen)=|-[A-Za-z]*C)codegen[-_]units=/) u++ }
      if (tested) { print "units: line " NR " builds a test target: " $0 > "/dev/stderr"; bad++ }
      split("", linked)
      for (i = 1; i <= k; i++) { name = ""
        if (w[i] == "--extern" && i < k) name = w[i + 1]; else if (w[i] ~ /^--extern=/) name = substr(w[i], 10)
        if (name != "") { sub(/=.*/, "", name); linked[name] = 1 } }
      if (crate == "kestrike_measure") reviewed["kestrike"] = 1
      for (name in linked) if (!(name in reviewed)) {
        print "units: line " NR " links the crate " name ", which is no dependency of the product build and no entry of the feature measure" > "/dev/stderr"; bad++ }
      for (name in reviewed) if (!(name in linked)) { print "units: line " NR " links no crate " name > "/dev/stderr"; bad++ }
      delete reviewed["kestrike"]
      if (crate == "kestrike") n++; else m++
      if (c == 1 && u == 1 && unit && featured) { if (crate == "kestrike") one++; else other++ } }
    END { ok = n == 1 && m == 1 && one == 1 && other == 1 && !bad
      if (!ok) printf "units: read %d compiler lines of the library and %d of the binary, %d and %d of them at one codegen unit with the feature measure\n", n, m, one, other > "/dev/stderr"
      exit !ok }' "$program"
}
compiler() {
  local said found
  said="$(cargo --locked --explain E0000 2>&1 || :; printf x)"
  program="${said#*"error: process didn't exit successfully: \`"}"
  found="${program%" --explain E0000\` (exit status: 1)"$'\n'x}"
  test "$program" != "$said" && test "$found" != "$program" || {
    printf 'compiler: Cargo states no command of its compiler in the form this block reads:\n%s\n' "${said%x}" >&2; return 1; }
  program="$found"
  awk 'BEGIN { exit ARGV[1] ~ /[\001-\037\177]/ }' "$program" || {
    printf 'compiler: the program that Cargo runs as its compiler holds a control character: %q\n' "$program" >&2; return 1; }
  found="$(type -P -- "$program" && printf x)" && found="$(realpath -e -- "${found%$'\n'x}" && printf x)" || {
    printf 'compiler: no program resolves from the one that Cargo runs as its compiler: %q\n' "$program" >&2; return 1; }
  found="${found%$'\n'x}"
  awk 'BEGIN { exit ARGV[1] ~ /[\001-\037\177]/ }' "$found" || {
    printf 'compiler: the resolved path of the program that Cargo runs as its compiler holds a control character: %q\n' "$found" >&2; return 1; }
  printf 'compiler: Cargo runs %s, which resolves to %s\n' "$program" "$found" >&2
}
bound() {
  env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" bin-executable kestrike-bind
}
clean() {
  local status marked
  status="$(git -C "$1" status --porcelain --untracked-files=all)" || return 1
  marked="$(git -C "$1" ls-files -v | awk '!/^H /')" || return 1
  test -z "$status$marked" || {
    { printf 'clean: %s reads\n' "$1"; printf '%s\n' ${status:+"$status"} ${marked:+"$marked"}; } >&2
    return 1; }
  test "$(git -C "$1" rev-parse HEAD)" = "$head"
}
reads() {
  local want="$1" file="$2" text code=0 line
  text="$(timeout -k 5 300 bash -c 'set -o pipefail; "$1" --ignored --exact "$2" 2>&1 | head -c 65536 | tr "\0" "\001"' \
      reads "$file" "$probe"
    code=$?; printf x; exit "$code")" || code=$?
  text="${text%x}"
  printf '%s\nexit %s\n' "$text" "$code" >&2
  test "$code" = "$want" || return 1
  test "$(printf '%s' "$text" | wc -c)" -lt 65536 || return 1
  test "$(grep -c '^test result: ' <<<"$text")" = 1 || return 1
  shift 2
  for line; do grep -qx -- "$line" <<<"$text" || return 1; done
}
unarmed() {
  local cases
  cases="$("$1" --list)" || return 1
  grep -q -x 'storage::device::spdk::hardware_tests::cell::measure::measure: test' <<<"$cases" || return 1
  test "$(grep -c -e 'an_armed_refusal_fails_the_thread_s_next_allocation_or_growth_once_and_counts_it' \
    -e 'a_flush_whose_key_reservation_is_refused_writes_its_rows_once_and_its_phase_closes_with_no_compared_sum' \
    <<<"$cases")" = 0
}
plain() {
  local name
  for name; do
    test ! -L "$name" && { test ! -e "$name" || test -f "$name"; } || return 1
  done
}
regular() {
  local name
  for name; do test -f "$name" && test ! -L "$name" || return 1; done
}
fresh() {
  test -f "/dev/fd/$2" && test "$(stat -c %d:%i:%h:%s -- "$1"):600" = "$(stat -L -c %d:%i:1:0:%a "/dev/fd/$2")" || {
    printf '%s is not the file this block staged\n' "$1" >&2; return 1; }
}
owned() {
  local found
  test -n "$2" || return 1
  if found="$(stat -c %d:%i -- "$1" 2>/dev/null)"; then
    test "$found" = "$2" || return 1
    return 0
  fi
  found="$(find "${1%/*}/" -mindepth 1 -maxdepth 1 -name "${1##*/}" -printf x)" && test -z "$found" || return 2
  return 1
}
undo() {
  owned "$staged" "$made" || staged=
  owned "$paired" "$mated" || paired=
  owned "$summed" "$filed" || summed=
  owned "$counted" "$tallied" || counted=
  owned "$vetted" "$sealed" || vetted=
  rm -f -- ${staged:+"$staged"} ${paired:+"$paired"} ${summed:+"$summed"} ${counted:+"$counted"} ${vetted:+"$vetted"}
  if test -n "$placed" && owned "$copy" "$made"; then rm -f -- "$copy" || :; fi
  if owned "$kept" "$mated"; then rm -f -- "$kept" || :; fi
  if owned "$copy.units" "$tallied"; then rm -f -- "$copy.units" || :; fi
  if owned "$copy.symbols" "$sealed"; then rm -f -- "$copy.symbols" || :; fi
  if owned "$pair" "$filed"; then rm -f -- "$pair" || :; fi
}
emitted() {
  env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" bin-executable kestrike-measure
}
depends() {
  local found
  test -n "$listed" || return 1
  case $'\n'"$listed" in *$'\n'"$1 v"*) ;; *) return 0 ;; esac
  found="$(cargo tree --locked -p "$1" -e normal,build,dev --target all --all-features --depth 1 \
    --prefix none -f '{p}' | sed -e 1d -e 's/ (\*)$//' | LC_ALL=C sort -u | paste -s -d ',')" || return 1
  test "$found" = "$2" || {
    printf 'depends: Cargo resolves %s with the dependencies: %s\n' "$1" "$found" >&2
    return 1; }
}
locked() {
  local blob
  test -f Cargo.lock && test ! -L Cargo.lock || return 1
  blob="$(git rev-parse --verify "$head:Cargo.lock")" || return 1
  test "$(git hash-object --no-filters Cargo.lock)" = "$blob"
}
configured() {
  local blob
  test ! -e "$1/.cargo/config" && test ! -L "$1/.cargo/config" || {
    printf 'clean: %s reads\n.cargo/config\n' "$1" >&2; return 1; }
  test -f "$1/.cargo/config.toml" && test ! -L "$1/.cargo/config.toml" \
    && blob="$(git -C "$1" rev-parse --verify "$2:.cargo/config.toml")" \
    && test "$(git hash-object --no-filters -- "$1/.cargo/config.toml")" = "$blob" || {
    printf 'clean: %s reads\n.cargo/config.toml, not the blob of %s\n' "$1" "$2" >&2; return 1; }
  LC_ALL=C awk '/include/ || /\\/ || (NR == 1 && /^\357\273\277/) { held = 1 } END { exit held }' "$1/.cargo/config.toml" || {
    printf 'clean: %s reads\n.cargo/config.toml, which holds include, a backslash or a byte order mark\n' "$1" >&2; return 1; }
}
root="$(pwd -P)"
export CARGO_TARGET_DIR="$root/target" CARGO_BUILD_BUILD_DIR="$root/target" \
  CARGO_RESOLVER_LOCKFILE_PATH="$root/Cargo.lock"
test ! -L "$root/target" || { echo "target is a link in $root" >&2; false; }
kind="$(cd .. && pwd)/kestrike-kind"
clean "$root"
locked
configured "$root" "$head"
test ! -L "$kind"
test -d "$kind"
plain "$kind/.publish.lock"
exec 9>> "$kind/.publish.lock"
flock -n 9 || { echo "another run holds $kind" >&2; false; }
listed="$(cargo tree --locked -p kestrike -e normal,build,dev --prefix none -f '{p} {f}' \
  | ROOT=" ($(pwd -P)/" LC_ALL=C awk '{ at = index($0, ENVIRON["ROOT"]); if (at)
      $0 = substr($0, 1, at + 1) substr($0, at + length(ENVIRON["ROOT"])); print }' \
  | sed -e 's/ (\*)$//' -e 's/ *$//' | LC_ALL=C sort -u)"
whole="$(sha256sum <<<"$listed")"
printf '%s  the whole listing of %s\n' "${whole%% *}" "$head"
depends unit-test-attribute ''
depends kept-threads 'libc v0.2.191,loom v0.7.2'
regular "$kind/start-form.lock" "$kind/closure.txt"
compared="$(LC_ALL=C command grep -v -x -F 'unit-test-attribute v0.1.0 (proc-macro) (crates/unit-test-attribute)' <<<"$listed" \
  | LC_ALL=C command grep -v -x -F 'kept-threads v0.1.0 (crates/kept-threads) child' \
  | LC_ALL=C command grep -v -x -F 'litrs v1.1.0' \
  | LC_ALL=C command grep -v -x -F 'proc-macro2 v1.0.107 default,proc-macro,span-locations' \
  | LC_ALL=C command grep -v -x -F 'quote v1.0.47 proc-macro' \
  | LC_ALL=C command grep -v -x -F 'syn v2.0.119 clone-impls,default,derive,full,parsing,printing,proc-macro,visit')"
test -n "$compared" || { echo "no listing of this tree was taken" >&2; false; }
env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt listing "$kind" | cmp - /dev/fd/3 3<<<"$compared"

lane="$(CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test --locked -p kestrike --lib --no-run 2>&1 | built)"
held="$(sha256sum "$lane")"
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test --locked -p kestrike --test cell_unit -- storage::device::spdk::hardware_tests::cell::
sha256sum --quiet -c <<<"$held"
reads 101 "$lane" 'install_run found 16' 'test result: FAILED\. 0 passed; 1 failed; .*'

release="$(cargo test --locked -p kestrike --lib --release --no-run \
  2>&1 | built)"
held="$(sha256sum "$release")"
unarmed "$release"
cargo test --locked -p kestrike --test cell_unit --release -- \
  storage::device::spdk::hardware_tests::cell::
sha256sum --quiet -c <<<"$held"
reads 101 "$release" 'install_run found 16' 'test result: FAILED\. 0 passed; 1 failed; .*'

cargo clean --locked --release -p kestrike
compiler
measured="$({ cargo build -v --locked --release -p kestrike --features measure --bin kestrike-measure \
  --message-format=json-render-diagnostics 2>&1 1>&3 | units >&2; } 3>&1 | emitted)"
copy="$kind/measure-$head-$head" kept="$kind/bind-$head-$head" pair="$kind/pair-$head-$head.sha256"
staged= paired= summed= counted= vetted= made= mated= filed= tallied= sealed= placed=
trap undo EXIT
staged="$(mktemp -u "$kind/measure.XXXXXX")"
set -C; mask="$(umask)"; umask 077; exec 7> "$staged"; umask "$mask"; set +C
test ! -f /dev/fd/7 || made="$(stat -L -c %d:%i /dev/fd/7)"
fresh "$staged" 7
cp -- "$measured" /dev/fd/7
chmod 0755 /dev/fd/7
exec 7< /dev/fd/7
digest="$(sha256sum < /dev/fd/7)"
symbols="$(env -u CARGO_RESOLVER_LOCKFILE_PATH timeout -k 5 300 bash "$root/scripts/tool.sh" measure-symbols /dev/fd/7)" \
  || { printf '%s\n' "$symbols" >&2; false; }
test "$symbols" = "${digest%% *}  passed" || { printf 'measure-symbols read %s\n' "$symbols" >&2; false; }
binder="$(cargo build --locked --release -p kestrike --bin kestrike-bind \
  --message-format=json-render-diagnostics | bound)"
paired="$(mktemp -u "$kind/bind.XXXXXX")"
set -C; mask="$(umask)"; umask 077; exec 8> "$paired"; umask "$mask"; set +C
test ! -f /dev/fd/8 || mated="$(stat -L -c %d:%i /dev/fd/8)"
fresh "$paired" 8
cp -- "$binder" /dev/fd/8
chmod 0755 /dev/fd/8
exec 8< /dev/fd/8
second="$(sha256sum < /dev/fd/8)"
clean "$root"
locked
configured "$root" "$head"
regular "$kind/start-form.lock" "$kind/closure.txt"
locksum="$(env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt lock "$kind" | sha256sum)"
listsum="$(env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt listing "$kind" | sha256sum)"
treesum="$(sha256sum Cargo.lock)"
test "${#locksum}:${#treesum}:${#listsum}" = 67:76:67 || { printf 'no digest was taken of a kept file of %s or of Cargo.lock\n' "$kind" >&2; false; }
sums="${locksum%% *}  $kind/start-form.lock"$'\n'"$treesum"$'\n'"${listsum%% *}  $kind/closure.txt"
if regular "$copy" "$kept" "$pair"; then
  (cd "$kind" && sha256sum -- "${copy##*/}" "${kept##*/}" | cmp -s -- - "${pair##*/}") \
    && echo "the earlier pair passes its check" >&2 || echo "the earlier pair fails its check" >&2
fi
plain "$copy" "$kept" "$pair" "$copy.units" "$copy.symbols"
summed="$(mktemp -u "$kind/pair.XXXXXX")"
set -C; mask="$(umask)"; umask 077; exec 6> "$summed"; umask "$mask"; set +C
test ! -f /dev/fd/6 || filed="$(stat -L -c %d:%i /dev/fd/6)"
fresh "$summed" 6
printf '%s  %s\n' "${digest%% *}" "${copy##*/}" "${second%% *}" "${kept##*/}" >&6
chmod 0644 /dev/fd/6
exec 6< /dev/fd/6
counted="$(mktemp -u "$kind/units.XXXXXX")"
set -C; mask="$(umask)"; umask 077; exec 5> "$counted"; umask "$mask"; set +C
test ! -f /dev/fd/5 || tallied="$(stat -L -c %d:%i /dev/fd/5)"
fresh "$counted" 5
printf '%s  codegen-units=1\n' "${digest%% *}" >&5
chmod 0644 /dev/fd/5
exec 5< /dev/fd/5
vetted="$(mktemp -u "$kind/symbols.XXXXXX")"
set -C; mask="$(umask)"; umask 077; exec 4> "$vetted"; umask "$mask"; set +C
test ! -f /dev/fd/4 || sealed="$(stat -L -c %d:%i /dev/fd/4)"
fresh "$vetted" 4
printf '%s\n' "$symbols" >&4
chmod 0644 /dev/fd/4
exec 4< /dev/fd/4
trap '' HUP INT QUIT TERM USR1 USR2 ALRM VTALRM PROF XCPU XFSZ PIPE
test ! -e "$copy" && test ! -L "$copy" || { printf '%s stands, and this block publishes no copy over it\n' "$copy" >&2; false; }
renamed=0; env -u CARGO_RESOLVER_LOCKFILE_PATH timeout -k 5 300 bash "$root/scripts/tool.sh" rename-noreplace "$staged" "$copy" || renamed=$?
left=0; owned "$staged" "$made" || left=$?
if test "$renamed" != 0 && test "$left" != 1; then
  if test -e "$copy" || test -L "$copy"; then printf '%s stands, and this block publishes no copy over it\n' "$copy" >&2
  else printf '%s was not renamed to %s\n' "$staged" "$copy" >&2; fi
  false
fi
placed=1 staged=
owned "$copy" "$made" || { printf '%s stands, and this block publishes no copy over it\n' "$copy" >&2; false; }
mv -f -T "$paired" "$kept"; paired=
mv -f -T "$counted" "$copy.units"; counted=
mv -f -T "$vetted" "$copy.symbols"; vetted=
mv -f -T "$summed" "$pair"
trap - HUP INT QUIT TERM USR1 USR2 ALRM VTALRM PROF XCPU XFSZ PIPE
owned "$copy" "$made" && owned "$kept" "$mated" && owned "$pair" "$filed" && owned "$copy.units" "$tallied" && owned "$copy.symbols" "$sealed" \
  || { printf '%s, %s, %s, %s or %s does not hold the file this block staged for it\n' "$copy" "$kept" "$pair" "$copy.units" "$copy.symbols" >&2; false; }
counts="$(sha256sum < /dev/fd/7)" && test "$counts" = "$digest" \
  || { printf '%s does not hold the bytes of the probed file\n' "$copy" >&2; false; }
cmp -s -- /dev/fd/5 - <<<"${counts%% *}  codegen-units=1" \
  || { printf '%s does not hold the digest of %s and the count 1\n' "$copy.units" "$copy" >&2; false; }
cmp -s -- /dev/fd/4 - <<<"${counts%% *}  passed" \
  || { printf '%s does not hold the digest of %s and the verdict passed\n' "$copy.symbols" "$copy" >&2; false; }
test "$(sha256sum < /dev/fd/8)" = "$second" || { printf '%s does not hold the bytes of the copied binder\n' "$kept" >&2; false; }
cmp -s -- /dev/fd/6 - <<<"${digest%% *}  ${copy##*/}"$'\n'"${second%% *}  ${kept##*/}" \
  || { printf '%s does not hold the digests of %s and %s\n' "$pair" "$copy" "$kept" >&2; false; }
printf '%s  %s\n' "${digest%% *}" "$copy" "${second%% *}" "$kept"
printf '%s\n' "$sums"
printf 'trees %s\n%s  %s\n%s  %s\n%s  codegen-units=1\n%s  passed\n' "${copy##*/measure-}" "${digest%% *}" "${copy##*/}" \
  "${second%% *}" "${kept##*/}" "${counts%% *}" "${counts%% *}"
trap - EXIT
)
```

## The kind's receipt

The first build of a kind writes a receipt of its seeding outside the kind's directory: the file
`kestrike-kind.seed` beside that directory, `$kind.seed` in a block. It holds three lines: `seeded` and the
full id of the commit whose recipe seeded the kind; the SHA-256 of `start-form.lock`, two spaces and that
name; and the SHA-256 of `closure.txt`, two spaces and that name. The first block ends, ahead of its working
copy of the lock file, where an entry stands at the receipt's name while the kind holds no `start-form.lock`.
It takes the two digests from its own bytes outside the kind's directory: the working copy of the lock in
the start tree, and the listing's output, hashed from the one stream that it stages. It stages both files
through descriptors: it takes a fresh name for each with `mktemp -u` and creates the lock's staging file on
descriptor 7 and the listing's on descriptor 8, each once, by the shell's open for writing under `set -C`
and under the umask 077, which it sets ahead of the open and restores behind it.
That open creates the file where no entry stands at the name. Where a FIFO or a device stands there, or a
link to one, it opens that entry; at every other entry, a regular file, a directory or another link, it
ends the block with the shell's own message, so an entry planted at a staging name ahead of the open
takes no write. The block then ends with a message where the file open on either
descriptor is no regular file, where either staging name, read once without following a link, names
another entry than that file, or where that file has a second name, holds a byte or has another mode
than 0600, since the open created it empty with one name at that mode; a default access control list on
`$kind` gives the created file another mode and so ends the block there. The check holds the name to the
descriptor at the moment of that read.
Behind both checks it has `cp` write
the lock's copy to `/dev/fd/7` and `tee` write the listing to `/dev/fd/8`, each of which on Linux opens
the file of that descriptor again, for writing, whatever entry the staging name then holds; and it sets
both files' mode to 0644 through `/dev/fd/7` and `/dev/fd/8`. It holds both descriptors open across both
renames of the seeding and closes them behind the trap's disarm, so the seeding's two starts of the tool,
`seed` and `check`, find both closed.
The copy, the listing and both modes therefore go to the files the checks passed, and the target of a
link put at either staging name behind its check keeps its bytes and its mode. Behind both renames of
the seeding it has the tool `kind-receipt` write the receipt from those two digests, as
`bash scripts/tool.sh kind-receipt seed <kind> <commit> <lock's SHA-256> <listing's SHA-256>` of the
checkout whose recipe runs. The tool writes the three lines into a file with no name in the directory
that holds the kind's directory, sets its mode to 0644 on the open file and links it at the receipt's name, which fails
where an entry stands there. A seeding therefore needs a filesystem that takes `O_TMPFILE` in the directory
that holds the kind's directory, and `/proc/self/fd`, through which the tool links that file and through
which its `check` opens each regular file for reading. The receipt therefore reaches its name with its mode set, whatever umask
the caller has and whatever default access control list that directory carries, and a seeding that ends
ahead of the link leaves no entry at the receipt's name and no staged file. The block then holds the
installed files to the receipt once. A file replaced in the kind between its staging and that hold ends
the block, and the receipt that then stands names the block's own bytes.

The tool's `check`, `bash scripts/tool.sh kind-receipt check <kind>`, holds the kind's two files to the
receipt. It opens the directory that holds the kind's directory once and opens the receipt, the kind's directory and the
two files from a descriptor, each once and without following a link, and it reads each file's type,
link count, mode and bytes from the file it opened. It exits 1, with one line on standard error, where
the receipt, `start-form.lock` or `closure.txt` is missing, is a symbolic link or is no regular file,
where the kind's name is no directory, where the receipt has a second name or may be written by its
group or by others, and
where the receipt's bytes, of which it reads 4,097 at most, are
not exactly those three lines for the digests it takes of the two files as they stand: a first line of
another form, a digest that differs and a fourth line each end it. It reads each of the two files whole
through that one open, 4,194,305 bytes at most, takes the digest of the bytes it read, and exits 1 with a
line that names the file where a file holds more than 4,194,304 bytes.
The tool's `lock`, `bash scripts/tool.sh kind-receipt lock <kind>`, makes the read of `check` and then
writes the bytes it read of `start-form.lock` to its standard output, and its `listing`,
`bash scripts/tool.sh kind-receipt listing <kind>`, those of `closure.txt`. Each writes behind the
comparison with the receipt and from the bytes that comparison took the digest of, so a refusal of the
kind, at any check above, writes no byte of a kept file, and a pass writes the bytes the receipt names
whatever stands at the file's name by then. A write to standard output that fails can follow bytes
already written: the tool then writes the line `kind-receipt: standard output:` and the kind of the
error, and exits 120. A start with its standard output closed
writes to no reader and exits 0; no line of a block starts the tool so.
Each block starts the tool through
the launcher with `CARGO_RESOLVER_LOCKFILE_PATH` taken out of its environment, since the launcher builds
the tools under the checkout's own lock file; the launcher's first call in a checkout compiles the tools.

A publishing block takes each byte of the kind's two files from the standard output of `lock` and of
`listing`, and opens neither file itself. A further tree of the start form creates its working copy,
under `set -C`, from the output of `lock`, takes its own listing into the variable `compared`, and compares
the output of `listing` with it. A later build takes its filtered listing into `compared` and makes the
same compare. In that compare `cmp` reads the tool's output as `-` and the tree's listing from a
here-string on descriptor 3, so the tree's listing reaches `cmp` as the block's shell holds it: with no
NUL byte, and with one line end behind its last line. At its second read each publishing block takes the
SHA-256 of the output of `lock` into `locksum`, that of the output of `listing` into `listsum` and that of
the tree's own `Cargo.lock` into `treesum`, and prints the three at its end; the first block compares
the output of `lock` with its working copy ahead of them. `treesum` is a second read of that working copy,
so the first block ends behind the three, with
`Cargo.lock holds other bytes than the kept lock of <kind> behind its compare`, unless `locksum` and `treesum`
name one digest. Each start of the tool opens both files anew and
holds them to the receipt, whichever file it writes, so a file of other bytes that stands at either name at
a later start ends the block there, at the tool's line. The one copy of a kept file that a block keeps
between two starts is a further tree's working copy `Cargo.lock`, which its second read compares with the
output of `lock`. Where a start that feeds `cmp` writes no byte, as at a refusal of the tool, `cmp` adds
its line `cmp: EOF on - which is empty`, which says nothing of the tree's listing or its working copy;
where `cmp` ends at a difference while the tool still writes, the tool's line
`kind-receipt: standard output: BrokenPipe` can stand beside `cmp`'s. The block ends in each case.
A start of `lock` that fails at a further tree's copy leaves a `Cargo.lock` in the start tree that is
empty, cut short or whole; the block ends at that line, and the start tree is removed ahead of the next
run of the block, which ends at `git worktree add` while the tree stands.

Where bash cannot make the pipe of a command substitution, it gives the assignment the empty string with
status 0 and starts no command of the substitution. A block therefore tests four names that it fills
through a substitution, each ahead of its first use: `compared` holds a byte,
or the block ends with `no listing of this tree was taken`, and `locksum`, `treesum` and `listsum` hold
67, 76 and 67 characters, the lengths of the lines that `sha256sum` prints for its standard input and for
`Cargo.lock`, or the block ends with `no digest was taken of a kept file of <kind> or of Cargo.lock`. The
line that composes the three printed values holds no command substitution. The tests hold those four
names; this section states nothing of a block's other command substitutions.

A seeding holds the files it installed with the check of
the kind alone. The block of the section "Reading a pair" calls that check under its lock, ahead of its read
of the pair file.

A kind whose `start-form.lock` and `closure.txt` were replaced together therefore passes no later build and
no reader while the receipt stands as the seeding wrote it. A kind seeded before this receipt existed holds
none and passes neither: such a kind is seeded again in fresh state. The receipt stands in the directory
that holds the kind's directory, so it holds against a writer of the kind's directory alone: a writer of
that parent directory can replace the receipt with the two files, which the recorded administration of the
kind's directory and its parents covers. The check opens the receipt, the kind's directory and the two
files one after another,
so an exchange made and taken back between two of its opens is not seen by the check, and the link count
and the mode say what stood at the check alone. No read of a publishing block rests on a name behind a
check: the bytes a block takes of a kept file are the bytes that one start of the tool read through its
one open of that file and held to the receipt before it wrote them, so an entry put at either name behind
that open, taken back or left, and a write made in place to a file that stood there reach no byte that
start writes. A later start opens the names anew: it ends the block where a file of other bytes stands at
either name then, and it passes a file of the kept file's bytes, whose bytes the block then takes. The
starts of one block are separate checks, each against the receipt as it stands then, so a writer of the
parent directory who replaces the receipt with the two files between two starts gives one block bytes
under two receipts; the recorded administration covers that writer, as above. The receipt's mode keeps
out a writer that is neither its
owner nor root.

A seeding whose process ends behind its last rename leaves one of four states. Where it ended ahead of the
receipt's link at its name, the kind holds no receipt, and every later run refuses it. Where the tool's
check at the hold behind that link refused the kind with its line of a receipt that is not the two
files', the receipt names the seeding's own bytes and a file
of the kind differs
from it, and every later run refuses the kind as the hold did. Where that check refused the kind with its
line of a file that holds more than 4,194,304 bytes, the receipt names the seeding's own bytes, every later
run refuses the kind with that line, and a seeding of the same tree ends at the same line, so such a tree
has no kind under this tool. Where it ended behind the hold, at a later
step of the block, or ended between the link and the check's verdict with the kind's files unchanged and
each of at most 4,194,304 bytes, as
where it was killed there, the launcher could not build or start the tool, or the tool ended at a read
error, the kind
passes the check and nothing of the kind is removed. A hold that ended with no refusal line of the tool
shows no mismatch: the check is run again on that kind under its lock, as
`flock -n <kind>/.publish.lock env -u CARGO_RESOLVER_LOCKFILE_PATH bash scripts/tool.sh kind-receipt check <kind>`,
and its verdict names the state. In the first three states, ahead of the next seeding
the start tree of that run is removed from the checkout
whose recipe made it, with `git worktree remove --force` while its directory stands and with
`git worktree prune` where the directory is already gone, and the kind's directory of that run and a
receipt it left are removed by hand. The four states are those of a process that ends. The seeding
syncs neither the receipt nor the kind's files nor a directory, so behind a loss of power the receipt's
name can be gone, the receipt can be empty or cut short, and a file of the kind can be cut short: the
check is run again then. A kind it refuses with its line of an entry that is no regular file or no
directory, or of a receipt that is not the two files', is removed and seeded again as in the first two
states. A kind it refuses with its line of a file that holds more than 4,194,304 bytes is removed as in
the third state. A line that ends in the kind of an error, as `<path>: PermissionDenied` does, or that says
`/proc/self/fd` does not resolve, reports an open or a read that failed and shows no mismatch: nothing
of the kind is removed, and the check is run again once that open or read succeeds.

## Reading a pair

A publishing block that succeeds, the first block or a later build, ends by printing its receipt, the last
four lines of its standard output, five in a later build: `trees <T>-<H>`, with `<T>` the full commit of the tree built and `<H>` the
full commit whose recipe ran; the pair file's two rows, the measure copy's SHA-256 and then the binder
copy's, each ahead of two spaces and the copy's name in `$kind`; the count file's line, the measure copy's
SHA-256, two spaces and `codegen-units=1`; and in a later build the symbols file's line, the measure copy's
SHA-256, two spaces and `passed`. Whoever runs a publishing block keeps those lines, byte for
byte, in a file outside the kind's directory. In December 2026 publishing blocks of this recipe built the
executables of six check runs and of ten closing runs of the kind `ebs`, and the receipts of those blocks are
kept outside this repository.

Whoever uses a pair (a measured run, the device-tests check of the cell stack) runs these commands first, as
a command of its own, from the root of a checkout of the commit that holds this file, with `kind` set to the kind's directory, `trees` to the pair's two commits as
`<T>-<H>`, `into` to a directory of its own that holds neither copy's name, and `receipt` to the file that
holds the receipt of that pair's publishing block. The block ends, with a message, where its working
directory holds no regular file `scripts/tool.sh`, where it is not the top level of a checkout, where that
checkout does not read clean, and where `target` in it is a symbolic link:

```bash
(
trap '' PIPE XFSZ
set -e -o pipefail
shopt -u nocasematch
set -- "$kind" "$trees" "$into" "$receipt" IFS kind trees into receipt measure binder pair name rows given held names root made mated mask start symbols verdict
unset -n "${@:5}"
unset -v "${@:5}"
test -z "$(declare -p "${@:5}" 2>/dev/null)" || { echo "a calling scope declares a name this block sets" >&2; false; }
kind="$1" trees="$2" into="$3" receipt="$4"
test -f scripts/tool.sh && test ! -L scripts/tool.sh || { echo "the block runs from the root of a checkout, where scripts/tool.sh stands" >&2; false; }
names="$(git rev-parse --local-env-vars)"
test -n "$names"
for name in $names; do
  test -z "${!name+set}" || { printf 'the environment sets %s\n' "$name" >&2; false; }
done
unset -v GIT_NO_REPLACE_OBJECTS
test -z "$(declare -p GIT_NO_REPLACE_OBJECTS 2>/dev/null)" || { echo "a calling scope declares GIT_NO_REPLACE_OBJECTS" >&2; false; }
export GIT_NO_REPLACE_OBJECTS=1
root="$(pwd -P)"
test "$(git rev-parse --show-toplevel)" = "$root" || { echo "the block's working directory is not the top level of a checkout" >&2; false; }
names="$(git status --porcelain --untracked-files=all && git ls-files -v | awk '!/^H /')"
test -z "$names" || { printf 'the checkout reads\n%s\n' "$names" >&2; false; }
test ! -L "$root/target" || { echo "target is a link in $root" >&2; false; }
while kind="${kind%"${kind##*[!/]}"}"; [[ "$kind" == */. ]]; do kind="${kind%.}"; done
while into="${into%"${into##*[!/]}"}"; [[ "$into" == */. ]]; do into="${into%.}"; done
test -n "$kind"; test -n "$into"; test -n "$receipt"
[[ "$trees" =~ ^[0123456789abcdef]{40}([0123456789abcdef]{24})?-[0123456789abcdef]{40}([0123456789abcdef]{24})?$ ]] || {
  echo "trees is not two object ids joined by -" >&2; false; }
case "$into" in /*) ;; *) into="./$into" ;; esac
test ! -L "$into"
into="$(cd -P -- "$into" && pwd -P && echo x)"; into="${into%$'\n'x}"
test ! -L "$kind"; test -d "$kind"; test -d "$into"
case "$receipt" in /*) ;; *) receipt="./$receipt" ;; esac
given="$(realpath -e -- "${receipt%/*}/" && echo x)"; given="${given%$'\n'x}"
receipt="$given/${receipt##*/}"
test -f "$receipt" && test ! -L "$receipt" || { printf '%s is no regular file\n' "$receipt" >&2; false; }
held="$(realpath -e -- "$kind" && echo x)"; held="${held%$'\n'x}"
case "$given/" in "$held"/*) printf '%s stands in %s\n' "$receipt" "$kind" >&2; false ;; esac
measure="measure-$trees" binder="bind-$trees" pair="pair-$trees.sha256"
for name in "$measure" "$binder"; do test ! -e "$into/$name"; test ! -L "$into/$name"; done
test -f "$held/.publish.lock"; test ! -L "$held/.publish.lock"
exec 9< "$held/.publish.lock"
flock -n -s 9 || { echo "a run holds $kind" >&2; false; }
(umask u=rwx; env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt check "$held")
for name in "$pair" "$measure" "$binder"; do
  test -f "$held/$name" && test ! -L "$held/$name" || { printf '%s is no regular file\n' "$held/$name" >&2; false; }
done
test -f "$held/$measure.units" && test ! -L "$held/$measure.units" || {
  printf '%s does not hold the digest of %s and the count 1\n' "$held/$measure.units" "$into/$measure" >&2; false; }
start=a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3
symbols= verdict=
if test "${trees%%-*}" != "$start"; then
  symbols="$held/$measure.symbols"
  test -f "$symbols" && test ! -L "$symbols" || {
    printf '%s does not hold the digest of %s and the verdict passed\n' "$symbols" "$into/$measure" >&2; false; }
fi
rows="$(head -c 4096 -- "$held/$pair" | tr '\0' '\001' && printf x)"
name="$(printf '%s' "$rows" | wc -c)"
test "$name" -le 4096 || { printf '%s reaches the bound of 4096 bytes\n' "$held/$pair" >&2; false; }
case "$rows" in *$'\001'*) printf '%s holds a NUL or a byte of value 1\n' "$held/$pair" >&2; false ;; esac
rows="$(printf '%s' "${rows%x}")"
name="$(sed -e 's/^[0123456789abcdef]\{64\}  //' -e t -e 's/^/!/' <<<"$rows")"
test "$name" = "$measure"$'\n'"$binder"
test -z "$symbols" || verdict="${rows%% *}  passed"$'\n'
given="$(head -c 4096 -- "$receipt" | tr '\0' '\001' && printf x)"
test "$given" = "trees $trees"$'\n'"$rows"$'\n'"${rows%% *}  codegen-units=1"$'\n'"$verdict"x || {
  printf '%s is not the receipt of %s\n' "$receipt" "$held/$pair" >&2; false; }
owned() {
  local found
  test -n "$2" || return 1
  if found="$(stat -c %d:%i -- "$1" 2>/dev/null)"; then
    test "$found" = "$2" || return 1
    return 0
  fi
  found="$(find "${1%/*}/" -mindepth 1 -maxdepth 1 -name "${1##*/}" -printf x)" && test -z "$found" || return 2
  return 1
}
dropped() {
  if owned "$into/$measure" "$made"; then rm -f -- "$into/$measure"; fi
  if owned "$into/$binder" "$mated"; then rm -f -- "$into/$binder"; fi
}
made= mated= mask="$(umask)"
set -C; umask 077
exec 7> "$into/$measure"
test -f /dev/fd/7 && made="$(stat -L -c %d:%i /dev/fd/7)" || false
exec 8> "$into/$binder" || { dropped; false; }
umask "$mask"; set +C
test -f /dev/fd/8 && mated="$(stat -L -c %d:%i /dev/fd/8)" && test "$(stat -L -c %a /dev/fd/7 /dev/fd/8)" = 600$'\n'600 \
  && cat -- "$held/$measure" >&7 && cat -- "$held/$binder" >&8 \
  && chmod 0755 /dev/fd/7 /dev/fd/8 && (cd -- "$into" && sha256sum --strict -c <<<"$rows") || {
  dropped; false; }
cmp -s -- "$held/$measure.units" - <<<"${rows%% *}  codegen-units=1" || {
  dropped
  printf '%s does not hold the digest of %s and the count 1\n' "$held/$measure.units" "$into/$measure" >&2; false; }
test -z "$symbols" || cmp -s -- "$symbols" - <<<"${rows%% *}  passed" || {
  dropped
  printf '%s does not hold the digest of %s and the verdict passed\n' "$symbols" "$into/$measure" >&2; false; }
printf '%s  codegen-units=1\n' "${rows%% *}" || { dropped; false; }
test -z "$symbols" || printf '%s  passed\n' "${rows%% *}" || { dropped; false; }
)
```

The block's subshell inherits the variables of the shell it is pasted into with their attributes. Behind
`set -e -o pipefail` it takes the values of its four inputs into its positional parameters, unsets `IFS`,
the inputs and every name it assigns, first as a name reference and then as a variable, and sets the inputs
again from the values it took: a name reference or a lower-case, upper-case or integer attribute that the
caller's shell declared on one of those names changes no value the block stores, and a read-only one ends the
block at that line. `unset -v` removes the variable of the nearest scope alone, so behind the two unsets the
block ends, with a message, where `declare -p` still prints one of those names, as a publishing block does:
the inputs are variables of the shell's top level or of its environment. The block takes the lock a writer holds on the kind's directory, `flock` on `$held/.publish.lock`, shared
and without waiting, ahead of its read of the pair file, and holds it to its end, behind the check of the
copies: it ends, with a message, while a publishing block, the first block or a later build, holds that
lock, and a publishing block ends while a reader holds it. Two readers do not refuse each other. The check
of the lock file's kind followed by its open by name is not free of a race; the lock coordinates cooperating
readers and publishers on one stable inode and not a writer that replaces the name; recorded exclusive
administration of the kind's directory and its parents covers it for a credited run. Under the
lock it first holds the kind's kept lock and listing to the kind's receipt, as a later paragraph states.
Ahead of its read of the pair file it then ends, with a message that names the entry, where the pair file or
either copy in the kind's directory is missing, is no regular file or is a symbolic link, and, with the
count's message, where the count file is; no copy stands in `$into` then. It reads the pair file once,
through `head -c 4096`, and ends, with a message, where that read took 4,096 bytes. Ahead of the shell's
substitution, which drops a NUL, `tr` turns each NUL of the read into a byte of value 1, so the count is the
read's own and the one byte `x` behind it, and the block ends, with a message, where the read holds a NUL or a byte of value 1. It takes
the count that `wc` prints, and the names that `sed` leaves of the rows, each into a variable ahead of its
compare, so it ends where either program exits with another status than 0. It ends
where the lock file is missing, and where the pair file holds anything but two rows, the measure copy's final name and then
the binder's, each behind a SHA-256 value and two spaces, so a row that carries no digest keeps a `!` ahead
of its name in the names `sed` leaves and ends the block there; empty lines behind the second row end nothing
below that bound. It copies both files into
`$into` and takes the SHA-256 of each copy there. It creates each copy once under its name in `$into`, the
measure copy on descriptor 7 and then the binder's on descriptor 8, each by the shell's open for writing
under `set -C` and under the umask 077, which it sets ahead of the first open and restores to the caller's
value behind the second, which ends the block at an entry put
at either name behind its check of `into`, a link to a regular file or to a directory included; a FIFO or a
device there, or one that a link there names, it opens as it finds it, and at a FIFO with no reader it
waits, with the kind's lock held. It ends where the file open on either descriptor is no regular file.
Behind each open it records the device and inode of the file on the descriptor where that file is a
regular file: the open creates a regular file, and an entry it finds there is a FIFO or a device. It ends
where either file has another mode than 0600, which the open gives a file it creates under that umask and
which a default access control list on `into` changes, ahead of any write. It writes each copy
with `cat` through its descriptor and sets both modes through `/dev/fd/7` and `/dev/fd/8`, so the target
of a link put at a copy's name keeps its bytes and its mode. It ends where an open, a copy or a mode
change fails or either digest is not the value the pair file names, and as it ends it removes each name
in `$into` whose entry, read without following a link, is the file it recorded there. An entry that
another party put at either name stands, and so does a name whose read fails: a second reader with the
same `into`, whose exclusive create is refused at a name the first reader created, removes nothing. Behind that check and under the same lock it compares the
count file `$held/measure-<T>-<H>.units` with one line, the digest the check verified for the measure copy and
`codegen-units=1`: it ends, with the copies it created removed and then a message, where the count file's bytes are not
that line, so a message that cannot be written leaves no copy. A pair beside a count file that a failed
rename left from another build ends there, and a pair that stands with no count file ends ahead of the copy.
Where the pair's tree, the first commit of `trees`, is not the start commit, the block also ends, with the
symbols file's message and ahead of the copy, where `$held/measure-<T>-<H>.symbols` is missing, is no regular
file or is a symbolic link, and behind the count file's compare it compares the symbols file with one line, the
digest the check verified and `passed`, and ends, with the copies it created removed and then that message, where
the file's bytes are not that line. On a pass it prints the count line and, for such a pair, the symbols line, last, and where that
print fails it removes the copies it created and ends; it ignores SIGPIPE and SIGXFSZ from its first line, so a print
to a pipe whose reader has gone, or to a file past a file-size limit, is such a failure. It takes `trees`
as two object ids, each of 40 or 64 lowercase hexadecimal digits, joined by `-`, and ends with a message,
ahead of any name it makes from the value, where `trees` has another form, the empty value included. Its
pattern, and the pattern that takes a digest off a row of the pair file, spell the sixteen digits out, so
they admit the same characters under every locale. A relative `into` names a
directory under the block's working directory: the block puts `./` ahead of it, so `cd` searches no `CDPATH`.
It ends where that name is a symbolic link, and then resolves it once, with `cd -P` and `pwd -P`, to its
physical path. Its checks, its copy, its `cd` for the digests and its cleanup name that one path, so a value
that holds a link followed by `..` puts the copies and their digests in one directory. Behind the copy it sets both copies' mode to 0755, so they start under a caller's umask
that strips execute bits; where that fails it removes the copies it created and ends. Behind a pass the reader uses the two
files in `$into`, and a measured run takes the printed line for its notes.

The block takes `receipt` as a required input and has one form. Ahead of the lock it ends where `receipt` is
empty. It resolves the physical path of the receipt's directory once, with `realpath`, and from there on
names the receipt by that path and the value's last component, in its checks, its read and its messages,
so the block reads the file under that resolved path, whatever a link in the caller's spelling names
behind the resolve. It
ends, with a message, where that file is no regular file or is a symbolic link, or where that directory
is the kind's directory or stands under it. Under the lock,
behind its read of the pair file and ahead of any copy, it reads the receipt once, through `head -c 4096`
with each NUL turned into a byte of value 1, and ends, with a message, where those bytes are not exactly
four lines: `trees` and the value of `trees`, the two rows it read from the pair file, and the count line
of the first row's digest, and, for a pair whose tree is not the start commit, exactly five, the symbols line of
that digest last. A pair file whose names carry other commits than the receipt's first line, a row
whose digest differs from the receipt's and a receipt whose last lines are another count or symbols line each end there,
with no copy in `$into`. The count file and the symbols file are compared, behind the copies' check, with those same lines.

Under the lock and ahead of its read of the pair file the block holds the kind's kept lock and listing to
the receipt of the kind's seeding, which the section "The kind's receipt" gives: it starts the tool
`kind-receipt` with the word `check` and the
physical path of the kind's directory, read with `realpath` and taken whole with its trailing line ends.
It reads the lock file, the pair file, both copies and the count file
under that same physical path, `$held` in the block, and its messages name those files by it, so the
block reads the files under that resolved path, whatever a link in the caller's spelling of `kind` names
behind that one read. Ahead
of its tests that `kind` and `into` are no symbolic links the block takes every trailing `/` and every
trailing `/.` off each value, so a link named with a trailing slash or a trailing `/.` ends the block as
the link's bare name does, and a value made of `/` and `/.` parts alone ends it as an empty value does;
another spelling of the root directory, as one that ends in `/..`, is read as before. Two
messages name the kind's directory itself, the one of a receipt that stands in it and the one of a run
that holds it: they print the caller's value of `kind` with those trailing parts taken off. It ends where the tool exits
with another status than 0, behind the tool's line. No
copy stands in `$into` then.

The tool that makes that check is built from the block's working directory, so the block holds that
directory ahead of its first read of an input, with the lines a publishing block holds its checkout
with. It ends, with a message that names the variable, where the environment sets one of the variables
Git lists as local to a repository, and it exports `GIT_NO_REPLACE_OBJECTS`. It ends, with a message,
where the working directory's physical path is not the top level Git names. It ends, with a message
and the lines Git printed, where the status lists a modified, staged or untracked file, ignored files
apart, or where the index marks an entry assume-unchanged or skip-worktree, and it ends where either
Git command fails. A receipt that stands in the checkout under a name Git does not ignore therefore
ends the block, and so does an `into` there once it holds a file, as it does behind an earlier read's
copies. It ends, with a message, where `target` in the
working directory is a symbolic link, since the launcher builds the tools under `target/tools` there.
It starts the launcher by the working directory's physical path, in a subshell whose umask it first
sets to keep the owner's read, write and search bits, so a build of the tools under a caller's umask
that strips them makes directories its Cargo can enter; every command of the block but the two creates
of the copies runs under the caller's umask. The block holds its checkout to that checkout's own `HEAD` and
reads no commit id of its own: which commit that is stays the caller's.

A pass says that the two files in `$into` hold the bytes whose SHA-256 values the writer recorded in the
pair file, for as long as those files stand unchanged, and that the count file held, while the reader held
the lock, the line of the measure copy's digest and the count 1, and for a later build's pair that the symbols file
held the line of that digest and the verdict `passed`. It says that the kind's kept lock and listing held,
while the reader held the lock, the digests that the receipt of the kind's seeding names, as the tool
`kind-receipt` of the working directory's commit reads them. It says that the pair file's rows and the
count line are the ones of the receipt the caller gave, under the two commits of `trees`: where that file
holds the lines that the publishing block for those commits printed, kept unchanged outside the kind's
directory, the copies are the bytes that block installed, so a pair of another build stored under the asked
names passes no reader. It does not say that the receipt is a publishing block's output: the reader takes the
caller's file as given, and a caller who writes the receipt from the kind's own files learns nothing from
the comparison. It says of the build what the publishing block's own checks say, which the sections above
give with their limits. It gives no durability: nothing here is synced, so behind a loss of power the check is run again. It
says nothing of a run's staged files, which a later run or a caller may remove. A removal of the copies
that itself fails leaves a copy, and the block's status is then non-zero: a caller takes any non-zero status
as no pair.

## What each step holds

- Each block first ends where `KESTRIKE_MEASURE_INSTALL_RUN` stands in its environment, set or empty, so every
  ordinary build of the block is made with the variable unset. It ends next where its environment holds a
  variable that the section "The codegen units" names as refused, and then where the environment sets a
  variable that `git rev-parse --local-env-vars` names, such as `GIT_DIR`, `GIT_WORK_TREE` or
  `GIT_INDEX_FILE`, and where `git rev-parse --show-toplevel` reads another directory than the block's own,
  read with `pwd -P`, so the commit the block captures and both of its reads are of the checkout it stands
  in. In a later build that is the checkout Cargo builds. In the first block it is the checkout whose recipe
  runs, and the tree Cargo builds is the start tree, which the block makes at the start commit and holds by
  the overlay's checks. Between those two checks it exports `GIT_NO_REPLACE_OBJECTS`, so a replacement ref turns no read of
  a commit, a tree or a blob. It ends, with a message, where the checkout's path holds `{` or `}`, which Cargo
  takes for a variable of the lock path. It then sets Cargo's color, quiet and verbose
  settings, so the line that names an executable reads alike under the caller's environment and configuration,
  and Cargo's target and build directories to `target` under the tree it builds, which Git ignores, whatever
  the caller's environment and configuration name. Two trees therefore share no Cargo output: Cargo calls a
  unit fresh by its sources' modification times, so in a directory that another tree's build filled, a tree
  whose files are older than that build takes the other tree's executable for its own. On the same line the
  block exports `CARGO_RESOLVER_LOCKFILE_PATH` as the path of `Cargo.lock` at the root of the tree it builds,
  ahead of its first Cargo command. In one run of `cargo metadata` under Cargo 1.99.0, with `--locked` and
  without it, that export put the read and the write of the lock at the tree's file over a lock path in
  the caller's environment; no other Cargo command and no lock path set in a configuration file was run.
  Ahead of its first Cargo command it ends, with a message, where
  `target` in the tree it builds is a symbolic link. The first block ends there as well where `target`
  in the checkout whose recipe runs is a symbolic link, ahead of its first start of the launcher, which
  builds the tools under that checkout's `target/tools`.
- Each block reads its checkout twice: ahead of its first build, and again behind every build of the block,
  the binder's included, and ahead of the copy's rename, so none of the block's own Cargo commands stands
  behind the second read. Each start of `kind-receipt` through the launcher behind that read, and a later
  build's start of `rename-noreplace` for its copy, runs
  `cargo build --locked` for the tools in the checkout whose recipe runs, with its output under that
  checkout's `target/tools`; the two reads say nothing of that build.
  A later build ends at either read where its checkout, read by its path, reads another `HEAD` than the commit
  it captured, where the status lists a modified, staged or untracked file, ignored files apart, where the
  index marks an entry assume-unchanged or skip-worktree, or where a command of the read fails; a read that
  finds a listed file or a marked entry prints what it read. Beside each read of a later build the function
  `configured`, given the checkout and the captured commit, ends the block, through the read's message, where
  an entry `.cargo/config` stands at the checkout's root, a file, a directory or a link, where `.cargo/config.toml` is no regular file, is a link
  or holds other bytes, taken without filters, than the commit's blob, and where that file holds the letters
  `include` or a backslash in a line, starts with a byte order mark, or cannot be read for them. The first block ends at its first read
  on the conditions of a later build's read of the status, the index and `HEAD` for the checkout it started in.
  At its second read it ends where that checkout, read by its
  path, fails the same read, or where the start tree reads another `HEAD` than the start commit or fails the
  checks of the overlay, which a later entry gives, run again with ignored files apart. Beside each of its
  two checks of the overlay the first block runs `configured` on the start tree against the start commit, so
  the start tree's `.cargo/config.toml` is held as a later build's is. A second read
  that ends a block removes the staged files, so it puts no file under a copy's final name, and an earlier
  copy of that name stays as it stood.
- The two reads have a limit. In a later build the checkout read the captured commit with a clean status at
  both reads. In the first block the checkout the block started in read its commit clean at both reads, and
  the start tree read the start commit with exactly the prescribed overlay at its own two reads, ahead of the
  first Cargo command and behind the block's last build. The name `measure-<T>-<H>` and the printed digests
  say that much, and they do not say that every build read those bytes. A checkout filter on a source file
  is outside what the status shows: the status compares a file through its filters, so a tree reads clean
  while that file's bytes differ from its blob's. An edit, or a switch to another
  commit, made and taken back between the two reads is not seen and may be in the measure executable or the
  binder. A later build's reads list no ignored file but `.cargo/config` at the checkout's root, and the
  first block lists ignored files at the start tree's first read alone, so what an earlier build left in a
  later tree's target directory enters by Cargo's own freshness check alone. A block therefore rests on its
  caller, who runs it in a clone or worktree made for that run that no other process writes. A later build made in a fresh private checkout of
  the captured commit closes this limit; the blocks make none.
- The functions `warmed`, `install_run`, `install_tick` and `read_arrays` and the default method
  `Rig::read_failure` reach the start checkout as the file
  `cell/warmed.patch`, a diff against the start commit's `storage/volume/warm_cycle_tests.rs`, in two hunks: four added lines for the
  default `Rig::read_failure` that the cell's rigs override, and 71 for the four functions. The test build's
  definition of `INSTALL_RUN` reaches it as the file `cell/tick.patch`, one hunk against the start commit's
  `storage/volume/warm.rs` whose changed lines stand behind the line `#[cfg(test)]`, so no line that a build
  outside tests compiles changes in either form. The name `WAIT_RECOVERY` reaches it as the file
  `cell/wait.patch`, one hunk against each of the start commit's `storage/volume/helpers.rs` and
  `storage/volume/mod.rs`: the first gives the helpers' `WAIT` the visibility `pub(crate)` in the place of
  `pub(super)`, and the second adds the re-exporting line with its `cfg` attribute as this tree's file holds
  both. Neither hunk changes what the start commit does: `WAIT` is a thread's word under `cfg(test)` that makes a
  recovery pool wait at each poll for a running job's terminal, the start commit keeps it private to its volume,
  and `polled` of `cell/plan_tests/composed/measure.rs` clears it on the thread of the composed measure's entry through that name in
  both trees, so the recovery pools of a composed measure poll alike in a baseline and in a candidate; the cell's own `measure` command clears no wait in either tree. The archive's extraction puts the three files into the start tree,
  and `git apply` reads them there behind the check of their SHA-256 values against the ones this text states.
  This commit's own files may differ from the start commit's in other lines, which the baseline does not take;
  the cases of `cell/` hold the added lines of each hunk of the three patches to one run of lines in this tree's
  file, the tick's added
  lines to the place directly behind a `#[cfg(test)]` line and ahead of a blank line of this tree's `warm.rs`,
  the tick's removed line to no line of it, and each patch's digest to the one stated above. The line
  `mod cell;` is added ahead of `mod warm_cycle;` by the `sed` command (GNU sed), since the base branch changed
  a second place of `hardware_tests.rs` (the name of the driver's attach for a test build), which the baseline
  does not take.
- Ahead of the first Cargo command the block holds the start tree to what it overlays, by path and content:
  the start tree's `HEAD` is the start commit; no entry of its index is marked assume-unchanged or
  skip-worktree, read as `clean` reads a checkout and printed as `clean` prints it; each file the archive
  brought is a regular file and no link,
  and is the head's blob at its path, compared by `git hash-object`, with `cell/binding.rs` held to the head's
  blob of `cell/binding_start.rs`, which the block put in its place: the copy ends the block at a link under
  that name and replaces the entry it finds. The start tree's status, listed down to files with ignored files
  among them, reads the five modified tracked files and the archive's paths and nothing else: the block takes
  the SHA-256 of each sorted listing with its own status and compares the two. The five
  modified files match the SHA-256 values this text states. A
  changed byte of an overlaid file, a tracked file changed outside the five, a path the archive did not bring
  or a patch that reached its file otherwise ends the block there, and the overlay is then taken by hand. The
  block runs the same checks again at its second read, with ignored files left out of the status, since the
  start commit's `.gitignore` names the two entries the block leaves in the start tree, the working copy of
  the lock file and the target directory. Where an earlier run of the block left the start tree, the block
  ends at `git worktree add`, which refuses a directory that holds an entry or is a registered worktree. Where
  the kind's directory stands and holds no `start-form.lock`, the block ends at `mkdir`, which refuses a
  directory that stands.
- The repository tracks `Cargo.lock` at its root. A kind's measured runs are built from one resolved set of
  the packages the executable links, but for the named lines: `kept-threads`, `proc-macro2`, `quote`
  and `syn` are libraries that a
  later tree's test executable links and the start form's does not, and `litrs` is such a library in the
  later trees whose `crates/kestrike/Cargo.toml` names it. A later build runs every Cargo command with `--locked` under the file
  its commit tracks, and each read of its checkout ends the block where that file is modified. Beside each
  read the function `locked` holds the file itself: a regular file and no link, whose blob, taken without
  filters, is the commit's. The start
  commit tracks no `Cargo.lock`, so the first block gives the start tree a working copy: it ends where an
  entry of that name stands in the tree, and it creates the file under `set -C`, which refuses a regular
  file at the name and opens a FIFO or a device that stands there, from the head's blob of
  `Cargo.lock`. `cargo metadata` then adapts the copy once without `--locked`, to the start tree's manifests.
  The function `adapted` prints each package of the tracked file that the adapted file leaves out, and ends
  the block where the adapted file holds a package, by name, version, source and checksum, that the tracked
  file does not hold, so the start tree takes no package from a fresh resolve. `packages`, which reads both
  files for it, ends the block with the line's number where a file holds a carriage return or a line outside
  the forms Cargo writes: the `[[package]]` header, `name`, `version`, `source` and `checksum` as
  `key = "value"`, `dependencies = [`, a quoted row with its comma, `]`, the file's `version = N`, a comment
  line and an empty line. `adapted` takes `diff`'s own
  status and ends the block above 1, and each `grep` that filters the rows stands in a step of its own that
  ends the block above 1, so a comparison that failed does not read as no package added. Each of the four
  commands stands in a group that reads its here-strings and turns the command's status 1 into 0, so a step
  that ends with another status than 0 ends the block: a here-string that bash cannot write leaves status 1
  and starts no command, and the block ends there as it does at a command that failed. Each group prints the
  line `closed` behind its command, and the step ends the block where its value does not end with that line:
  where bash cannot make the pipe of a command substitution, such as under a limit on open descriptors, the
  assignment takes the empty string with status 0. The function's other lines end the block at such a value as
  well: the line that holds two listings that differ against a comparison with no row, and the comparison
  of each count with `0`. `adapted` reads `diff`'s normal format alone. It ends the
  block where a line of the comparison is none of that format's lines (a change command such as `3a4` or
  `1,2c1,3`, a row behind `< ` or `> `, the line `---`), as with a `diff` on the `PATH` that prints the
  unified format, and where the two listings differ and the comparison holds no row. `diff` and the three
  `grep` commands start through `command`: bash takes a command's first word alone for an alias, so an
  alias of that name in the calling shell is not expanded there, and `command` passes over a function of
  that name and runs the program bash finds for the name, at a location its hash table of commands holds or
  else on the `PATH`; the block's opening `hash -r` emptied that table, and under the run form it starts
  empty. Each of those three
  `grep` commands runs under `LC_ALL=C` and so reads a line by its bytes: under another locale GNU grep prints
  no line whose bytes are no text of that locale's encoding and still exits 0, and a package added under such
  a name would be counted as none. Ahead of any read
  or write under `$kind` the block ends where that name is a link, and behind the `mkdir` of a first build
  where it is no directory. The block takes a
  lock on the kind's directory ahead of its first write there, `flock` on `$kind/.publish.lock` without
  waiting, and holds it to its end, so one run stages into a kind at a time and a second run ends with a
  message. It stages
  the adapted file and the listing of the executable's packages under fresh names in `$kind`, creates each
  exclusively on a descriptor that it checks against the file's name, writes each and sets its mode through the
  descriptor's name under `/dev/fd`, then renames the entry at the listing's staging name to
  `$kind/closure.txt` and the one at the lock file's last to `$kind/start-form.lock`, outside every tree,
  creates the kind's receipt beside the kind's directory, as the section "The kind's receipt" states,
  and prints the commit whose tracked file seeded it. A kind directory that holds `start-form.lock` therefore
  holds the whole listing. A block that ends between its staging and the lock file's rename removes each
  staging name that holds the file it staged there, by the device and inode it recorded from the file's
  descriptor ahead of `fresh`, and leaves every other entry at a staging name as it stands, an entry at whose
  name the exclusive create was refused and a name whose read fails included. Where the lock file's rename returns a failure, the block
  removes `$kind/closure.txt` where that name holds the listing it staged and `$kind/start-form.lock`
  holds another entry or none, and leaves both final names where `$kind/start-form.lock` holds the lock
  file it staged, as a rename that took effect and then reported a failure leaves them, or where the read
  of `$kind/start-form.lock` fails. The seeding's two records are `sown`, the device and inode of the lock's
  staged file, and `noted`, those of the listing's. The block compares a name with `sown` at the trap's read
  of the lock's staging name and at the failed rename's read of `$kind/start-form.lock`, and with `noted` at
  the trap's read of the listing's staging name and at the failed rename's read of `$kind/closure.txt`.
  Descriptor 7 holds the file of `sown` and descriptor 8 the file of `noted` from each file's creation to the
  close behind the trap's disarm, which follows each of those comparisons, so an entry that reads as either
  record is a name of the file the block staged. A block that ends behind both renames
  removes nothing of the kind, and a later form's run on that kind ends at the receipt's check unless the
  receipt stands and the kind's two files are the ones it names, each of at most 4,194,304 bytes. The next
  run of this block then ends at `git worktree add`, since the start tree
  stands; with the start tree removed it runs as a further tree of the start form, and ends at the
  receipt's check unless the receipt stands and the kind's two files are the ones it names, each of at
  most 4,194,304 bytes.
  Every Cargo command behind that carries `--locked`, so Cargo writes no lock file, and at its second read
  the block compares the working copy byte for byte with the bytes of the kept lock that a start of the
  receipt tool's `lock` wrote behind its check, and ends where they differ; a change
  of the working copy made and taken back ahead of that comparison is not seen. The comparison stands
  ahead of the three digests the block prints. The second value is the digest of the bytes that
  `sha256sum` reads of `Cargo.lock` then: a change of the working copy made behind the comparison and
  still standing at that read shows as a second value that differs from the first and does not end the
  block, a change made behind that read or taken back ahead of it does not show, and a read that fails
  ends the block.
- Where `$kind/start-form.lock` stands, the first block builds a further tree of the start form: it creates
  the working copy under `set -C`, which refuses a regular file at the name and opens a FIFO or a device
  that stands there, from the bytes of the kept lock that the receipt tool's `lock` wrote behind
  its check, runs no `cargo metadata`, and compares the tree's listing
  with the bytes of the kind's listing that the tool's `listing` wrote the same way, in place of writing it.
  Its Cargo commands all carry `--locked`, and its second
  read compares the working copy with the kept lock's bytes, taken from the tool again, as the first build's does.
- The `cmp` of a later build, and of a further tree of the start form, compares the packages of `kestrike`'s
  normal, build and dev dependencies, each by name, version, source and enabled features, with the first
  build's listing, byte for byte, and the build ends there where they differ. A line of the listing is a
  package as `cargo tree` prints
  it (`{p}`: the name, the version, the source of a package from a path or a Git revision, and the mark of a
  procedural macro) and its enabled features (`{f}`). The `awk` cuts one thing: the checkout's own root at the
  front of a path source, found as the bytes of ` (`, the root and `/` and compared byte for byte, so a crate
  of the workspace reads alike in every tree, whatever characters the root's path holds. The `sed` cuts the
  mark `(*)` of a package printed before, with the spaces at a line's end. The listing is sorted and its
  repeated lines dropped by their bytes (`LC_ALL=C`), so it reads alike under every locale.
- A later build prints the SHA-256 of its whole listing and then takes six lines out of it ahead of the
  `cmp`, each by a whole-line, fixed-text filter of its own, run under `LC_ALL=C`:
  `unit-test-attribute v0.1.0 (proc-macro) (crates/unit-test-attribute)`,
  `kept-threads v0.1.0 (crates/kept-threads) child`, `litrs v1.1.0`,
  `proc-macro2 v1.0.107 default,proc-macro,span-locations`, `quote v1.0.47 proc-macro` and
  `syn v2.0.119 clone-impls,default,derive,full,parsing,printing,proc-macro,visit`. They are the six lines a later tree
  may hold beyond the first build's listing. The first crate is the `#[test]` attribute of the library's
  unit-test targets, a dev-dependency of those targets. The second holds the supervisor that runs one case
  alone in a child process, which the test targets take with the feature `child` alone, and the checks under
  which the binder's tool runner owns a process descriptor, which the library takes with no feature, so the
  listing names the crate once, with that one feature. The third is a parser of Rust literals from
  crates.io, a dev-dependency of the library's test targets, taken with no feature, in the trees whose
  `crates/kestrike/Cargo.toml` names it: in those trees the
  test module `net/world_tests/narrate/rules/tests.rs` decodes a string literal with it and
  `oracle/guard_tests.rs` names it among the crate roots the manifest's dependencies bind. No file of the
  cell's directory uses it, and the listing of a tree whose manifest leaves it out holds no such line. The sixth is a parser of Rust syntax trees from crates.io, a dev-dependency of the
  library's test targets taken with the features
  `full` and `visit` beside its defaults: the test modules under `net/world_tests/narrate/rules/tests/syntax/`
  parse the cache crate's sources with it. The fourth, a dev-dependency of the same targets, gives those
  modules each token's line and column,
  through its feature `span-locations`, and the fifth is the sixth's dependency, taken with the feature
  `proc-macro` alone. `oracle/guard_tests.rs` names the fourth and the sixth among the crate roots the
  manifest's dependencies bind, and no file of the cell's directory uses the three. A listing holds a package
  once for each feature set it is built with, so the three lines stand beside the lines of the same packages
  as the build's procedural macros take them, and each filter leaves those lines to the `cmp`. The start
  commit's manifest names none of the six crates.
  The six lines are no leave to leave out test-support crates: each line is named by itself, and the `cmp`
  compares every other line of the listing. Under `LC_ALL=C` each filter compares a line by its bytes: under
  another locale GNU grep prints no line whose bytes are no text of that locale's encoding and still exits 0,
  so such a line would leave the listing ahead of the `cmp`. Each filter starts `grep` through `command`.
  Bash takes a command's first word alone for an alias, and in `command grep` that word is `command`, so
  an alias named `grep` in the shell the block is pasted into is not expanded there, whether bash parses
  the filters when it reads the block, whole and ahead of the block's first line, or when it runs the
  command substitution that holds them. `command` passes over a function named `grep` and runs the
  program bash finds for the name, at a location its
  hash table of commands holds or else on the `PATH`. The block's opening `hash -r` emptied that table. Under
  the run form the table starts empty and the
  shell holds no alias and no function; an alias or a function named `command` stands outside the recipe.
  Another version, path or feature of one of the six crates
  leaves a line that no filter takes, and so does a seventh crate's line, so the `cmp` ends the build there. A
  dependency one of the crates gains is held by the lock file: the listing holds a package once for each
  feature set it is built with, so a dependency on a package it already names, asking for no feature beyond
  those a line of the listing gives the package in the same build, leaves every line as it stood.
  Ahead of the filters the function `depends` reads the dependencies of each of the workspace's two
  crates among the six, `unit-test-attribute` and `kept-threads`, as Cargo resolves
  them under the tracked `Cargo.lock`: one `cargo tree --locked` on the crate, over every target and feature
  and over normal, build and dev edges, so the read is of the lock as Cargo reads it, whatever its spelling.
  It drops the crate's own row and the mark of a repeated row and takes each remaining row once, whole. A row
  is a package as the `cargo tree` of Cargo 1.99.0 printed it in the runs made for this text: its name and
  version and, for a package from a path or a Git revision, its source in parentheses, and for a package of a
  registry other than crates.io the registry's name in parentheses; a package from crates.io printed none. One run was made with a package from another registry, over a scratch copy of this
  tree whose `kept-threads` takes `libc` 0.2.191 from a local registry named `local`, a Git index of files that
  `CARGO_REGISTRIES_LOCAL_INDEX` names and that the copy's `Cargo.lock` records as the source
  `registry+file://` with the index's path: the `cargo tree` of Cargo 1.99.0 printed that package as
  ``libc v0.2.191 (registry `local`)``, with the registry's name in parentheses, and the check ended with exit 1
  and ``depends: Cargo resolves kept-threads with the dependencies: libc v0.2.191 (registry `local`),loom v0.7.2``.
  A row that carries a source in parentheses is refused by that source unless the reviewed set names it; a
  registry for which Cargo prints no source stands outside the runs made for this text, and the check reads its
  package as one of crates.io. The block compares
  those rows with the reviewed set, which this text states as literals: none for `unit-test-attribute`, and
  `libc v0.2.191` and `loom v0.7.2`, both from crates.io, for `kept-threads`, as the tracked `Cargo.lock`
  resolved them when the set was reviewed. It reads no expected value from the tree's own lock file. The
  block ends where either crate resolves with another row, a package of an allowed name at another version
  or from another source included, and it prints the crate and the rows it read. A crate that the
  listing does not name is skipped. The block makes no call of `depends` for `litrs`, so nothing reads that
  crate's dependencies as Cargo resolves them: Cargo 1.99.0 refuses the function's
  read, a `cargo tree -p litrs` over every feature, for a package outside the workspace
  (`cannot specify features for packages outside of workspace`). The tracked `Cargo.lock` holds that crate:
  its entry there names the version 1.1.0, crates.io as the source, a checksum and no dependency, a
  manifest that names the crate asks for the version as `=1.1.0`, and every Cargo command of the block runs with `--locked` under
  that file, which `locked` holds to the commit's blob. At that version the crate takes a dependency through
  a feature alone, and a feature the crate is taken with stands in its line of the listing, so the filter
  leaves such a line to the `cmp`. The block makes no call of `depends` for `proc-macro2`, `quote` and `syn`
  either, since Cargo refuses the same read for each. The tracked `Cargo.lock` holds the three from crates.io,
  each with a checksum: `syn` 2.0.119 with the dependencies `proc-macro2`, `quote` and `unicode-ident`,
  `quote` 1.0.47 with `proc-macro2`, and `proc-macro2` 1.0.107 with `unicode-ident`. The manifest asks for
  `syn` as `=2.0.119` and for `proc-macro2` as `=1.0.107`, and the `cmp` compares the line of `unicode-ident`.
  A change that ends the block here asks a ruling of its
  own: another version, path or feature of one of the six crates, a seventh crate's line, or another
  dependency of `unit-test-attribute` or `kept-threads`, by name, version or source.
  A kind's first build writes its whole listing as the kind's, and a further
  tree of the start form compares its whole listing with the bytes of that file that the receipt tool's
  `listing` writes behind its check.
- A `cmp` that reports a difference, behind a start of the tool that wrote the kind's listing, means the
  later tree's manifests or its tracked lock file change a package of the
  executable's closure, its source or its features, so that tree cannot be built under the kind's set. Such a
  candidate is built only by a ruling that names each line that differs.
- Each build prints three SHA-256 values ahead of its receipt: the kept file `start-form.lock`, the tree's own lock file
  as `sha256sum` reads `Cargo.lock` behind the block's checks of it (the working copy that the second read
  compared in a start tree, the file that `locked` held to the commit's blob in a later tree) and the
  kind's listing, `closure.txt`. The
  first and the third are taken of the bytes that the second read's starts of the receipt tool's `lock` and
  `listing` wrote behind their checks. A later
  build prints two digests of a listing: at its start the digest of its own whole listing, beside its commit,
  and at its end the digest of the kind's listing, which the kind's first build wrote. Whoever starts a
  measured run records the tree's lock digest beside the executable's; the command's own `RECORD` holds the
  executable's. A kind's first build fixes `start-form.lock`. The kind's listing's digest is the one that
  must be equal between the builds of one kind, on one host and on two; a later tree's whole listing reads
  another digest where it holds a named line beyond the kind's listing.
- Each `--no-run` build prints the path of its test executable, and the block reads the path from that output
  and ends where it reads none or more than one. In the start block the executable built with the lane's values
  is the one whose plain cases run with the checks on; the later block runs the plain cases of `cell/` in
  `cell_unit`, which Cargo builds with the same values. The first block's measure build writes the path the `--release` build wrote, so when that
  block ends the target directory's `--release` test executable is the measure build's, and a later ordinary
  `--release` build there compiles the crate again. A later build's measure build is the binary's, whose path
  `emitted` reads from the bin target's artifact record. The first block copies the measure executable into `$kind` under
  a fresh name and probes the file it holds on descriptor 7, through `/dev/fd/7`, and a later build copies the binary
  the same way and checks its symbols through `/dev/fd/7` in place of the probe. A block that ends ahead of the rename removes the file it staged at the staging name, so a refused
  probe or check puts no file under the final name, and an earlier copy of that name stays as it stood. Behind a pass
  it takes the SHA-256 of that file through `/dev/fd/7` and, behind the binder's build and the second read, puts the entry at the staging name at
  `$kind/measure-<T>-<H>`, with `<T>` the full commit of the tree built and `<H>` the full commit whose recipe
  ran (the start commit and `head` in the first block, the checkout's `HEAD` twice in a later build), and prints
  that SHA-256 beside the name. The first block renames it there in place
  of an earlier copy of that name. A later build publishes it only where no entry stands at that name, as a
  later bullet states.
- Each block writes the files it stages in `$kind` (the measure copy, the binder's copy, the count file and
  the pair file, in a first build the lock file and the listing, and in a later build the symbols file) through a descriptor, and both blocks
  need `/dev/fd/<N>` to resolve, for the shell and for the commands it starts, as Linux's link to
  `/proc/self/fd` gives it. It takes each staging name with `mktemp -u` and creates the file once on a
  descriptor, by the shell's open for writing under `set -C` and under the umask 077, which it sets ahead
  of the open and restores to the caller's value behind it, so the open creates the file at mode 0600: the open creates the file where no entry
  stands at the name, opens a FIFO or a device that stands there or that a link there names, and ends the
  block with the shell's own message at every other entry, a regular file, a directory or another link. The
  open, each write through `/dev/fd/<N>` and the read-only open of an executable's copy below are opens of
  their own, each held to the publisher's effective access: an unprivileged publisher whose access to
  `$kind` or to the created file lacks write or read, as a default ACL on `$kind` can leave it, ends the
  block at the first open it is refused, ahead of the next write. The open waits where the staging name
  holds a FIFO with no reader, ahead of `fresh` and with the kind's lock held, until a reader opens it or
  a signal ends the block's shell, the `bash` process that runs the block's lines. In the run form that
  shell is the subshell of the block's parentheses, the child of the `bash` that the run form starts, and
  it alone holds descriptor 9. A `TERM` sent to the subshell's process id interrupts the open with the
  shell's message `Interrupted system call` for the staging name, and the subshell ends by that signal
  without running its `EXIT` trap: each file the block staged ahead of that name stands under its staging
  name in `$kind` beside the FIFO, the end closes descriptor 9 and so releases the kind's lock, the run
  form's `bash` prints `Terminated` and exits with status 143, and the final names stand as they stood. A
  `TERM` sent to the run form's `bash` ends that process alone, and the subshell goes on waiting at the
  open with the kind's lock held. Both were observed in runs of the run form with a FIFO at the binder's
  staging name, on one aarch64 Linux host under bash 5.2.15. Behind each open and ahead of `fresh`, where
  the descriptor holds a regular file, which the open under `set -C` gives a file it created and no entry
  it found, the block records the device and inode of that file from its descriptor, for the rollback and
  for the trap's removal of the staging names, so a block that `fresh` ends removes the file its open
  created; a FIFO or a device the open admitted gets no record and stays. The function `fresh` then ends the block with
  the message `<name> is not the file this block staged` where the descriptor's file is no regular file,
  which a FIFO or a device the open admitted is, where the staging name, read once without following a
  link, names another entry than the descriptor's file, or where that file has a second name, a byte or
  another mode than 0600, since the open created the file empty with one name at that mode; a default
  ACL on `$kind` gives the created file another mode, so the block ends there. The check holds the name to the descriptor at the
  moment of that read. The block then writes the file and sets its mode through
  `/dev/fd/<N>`, which on Linux opens the descriptor's file again whatever entry the name then holds, or
  writes through the descriptor itself. The
  measure copy stays on descriptor 7 and the binder's copy on descriptor 8 to the block's end: behind its
  mode the block opens each again through `/dev/fd/<N>`, read-only, on the same descriptor, which closes
  its open for writing; the measure copy needs that close, since Linux refuses to execute a file that a
  descriptor holds open for writing.
  The first block lists and probes the measure copy as
  `/dev/fd/7`, a later build checks the symbols of its copy there, and each takes both copies' SHA-256 through `/dev/fd/7` and `/dev/fd/8`, so the probes, the check and the
  digests read the files the block wrote whatever entry the staging names then hold. The pair file stays
  on descriptor 6 and the count file on descriptor 5, and a later build's symbols file on descriptor 4, each opened again read-only through `/dev/fd/<N>`
  behind its mode and held to the block's end; a first build checks the lock file and
  the listing ahead of either write and closes both descriptors together behind both modes, as the
  section "The kind's receipt" states. A link planted at a staging name therefore takes no byte and no
  mode change at its target: the open ends the block at a link to a regular file, to a directory or to no
  entry, and opens the target of a link to a FIFO or a device for writing, which `fresh` then refuses
  ahead of every write. The renames move the entries at the staging names, and behind them the block holds the four final
  names, five in a later build, to the bytes it wrote, as the bullets below state.
- The first block lists two files with the function `unarmed`: the ordinary `--release` test executable, at the
  path its `--no-run` build named, and the measure copy as `/dev/fd/7` behind its mode change and ahead of its
  probe. A later build lists the first alone: its measure copy is the binary, which holds no case to list. At the release executable the order is: the block takes the file's SHA-256, `unarmed` lists the
  file, the cell's cases run through a Cargo command of their own, which selects its executable itself, and
  the digest check behind that pass shows that the path holds the bytes it held ahead of the listing.
  The later block's command selects the release executable of `cell_unit`: that block's one `unarmed` call
  lists the library's executable, and the digest check behind its pass reads the library's path.
  `unarmed` runs the file with `--list`, which names every case, the ignored ones included. It returns a
  failure, which ends the block, where the listing fails, where it holds no line of the measure's entry, an
  empty listing included, and where it names the test allocator's own refusal case or the cell's case of a
  refused key reservation. The head form compiles the refusal and both cases in a test build with debug
  assertions on, the allocator's case into the library's executable and the cell's case into `cell_unit`'s,
  and the release profile builds with them off, so each release test executable of the head form forwards
  every allocation call to the system allocator. A `debug-assertions` line of the workspace's release
  profile compiles the refusal and the allocator's case into the file a later build lists, and that
  build's `unarmed` call then ends its block ahead of the release pass. The start form lists neither case
  under either setting: its binding file's `refusal_cases!` expands to nothing, and the start commit's
  allocator holds no refusal.
- Ahead of the first rename the block takes the three SHA-256 values it prints at its end, and ahead of each
  of its reads of the kind's two files it ends where `$kind/start-form.lock` or `$kind/closure.txt` is a link or no regular file,
  so a later build ends ahead of both renames where either is missing. It ends where a final name stands as
  a link or as anything but a regular file. In the first block, where an earlier measure copy stands, the block opens it
  on descriptor 4, ends where that descriptor holds no regular file, and records its device and inode from that
  descriptor, the record `aside`. The open needs read access to the earlier copy: where the block's user lacks it,
  the block ends there, ahead of both renames, with the final names as they stood. The open and the record stand
  ahead of the line that ignores the twelve signals named below, so an open that waits, as on a FIFO put at the
  final name behind the block's `plain` check, ends at one of them. Behind that line the block keeps the earlier
  copy under a fresh name in `$kind` while it renames, by a
  hard link, and ends, with a message and ahead of the renames, where that fresh name does not hold the
  file whose device and inode it recorded, with the entry there left as it stands; behind both renames it removes the fresh name where that name
  holds that file. It takes the fresh name with `mktemp -u`, which creates no file, and its link replaces no
  entry: where an entry stands at the fresh name, the link is refused, the block ends there and that entry
  stays as it is. The block compares a name with
  `aside` at the keep's read of the fresh name behind the link, at the removal of the fresh name behind both
  renames, and in the trap at the put-back and ahead of the trap's removal of the fresh name. Descriptor 4
  holds the earlier copy from its open to the block's end, which follows each of those comparisons,
  so an entry that reads as `aside` is a name of the earlier copy. From the line ahead of that keep to the
  pair file's rename the block ignores `HUP`, `INT`, `QUIT`, `TERM`, `USR1`, `USR2`, `ALRM`, `VTALRM`, `PROF`,
  `XCPU`, `XFSZ` and `PIPE`, and the commands it starts there inherit that, so an interrupt sent to the
  block's process group ends neither the block nor a rename's child there; an `INT` that reaches the shell
  alone does not end bash while a child runs. Behind that rename and the
  trap's disarm it restores the twelve, ahead of the lines that print the digests, so a block held at its
  output ends at a signal. Where the block ends with the measure copy's final name holding the file it
  wrote, by the device and inode it recorded, and the binder's final name holding another entry or none, as a
  binder rename that failed ahead of its effect, a measure rename that took effect and then reported a
  failure, or a
  binder staging name gone ahead of its rename leaves it, the `EXIT` trap puts that earlier measure copy
  back under its final name, or removes the new copy where none stood, so the two final names hold the
  copies of one build or the entries that stood. The trap puts back only an entry at the fresh name with
  the device and inode `aside` holds; where another entry stands there, the trap moves nothing and
  leaves that entry and the new copy as they stand. The trap reads that an earlier copy stood from the
  device and inode `aside` holds, which the removal of the fresh name behind both renames leaves
  set, so a failure behind that removal, with the binder's final name then holding another entry or none,
  leaves the new copy under its final name. Each read of a name that the trap makes has three
  outcomes: the name holds the file whose device and inode the block recorded, it holds another entry or
  none, or the read failed. The function `owned` reads absence from a listing of the name's directory by
  `find` that exits 0 and names no entry of that name, so it reads no message. Where the read of either
  final name fails, the trap moves nothing and leaves both final names and the earlier measure copy under
  its fresh name as they stand. Where putting it back
  fails too, the earlier measure copy stays in `$kind` under its fresh name; where the removal fails, the
  new copy stays under its final name; in each case the trap goes on to remove the staging files. Behind
  the put-back, whatever its status, and behind the rename of each staging file but the pair file and the
  first build's lock file, whose renames the trap's disarm follows, the block clears the variable that
  holds the name. Ahead of its removal the trap clears each variable whose staging name, or the earlier
  copy's fresh name, holds another entry than the file whose device and inode the block recorded for it,
  holds no entry or cannot be read, so the trap removes no
  entry that another party puts at a name the block has vacated, by a rename that took effect and then
  reported a failure included, or at a name whose exclusive create was refused. The trap reads a name and then
  removes it by name, two steps; a writer outside the kind's lock that replaces the name between them loses its
  entry, and recorded exclusive administration of the kind's directory and its parents covers such a writer for a
  credited run, as for the reader of "Reading a pair". Behind both renames the block
  renames the count file `$kind/measure-<T>-<H>.units`, staged under a fresh name, and last the pair file
  `$kind/pair-<T>-<H>.sha256`, staged under a fresh name, which holds the pair's two digests in the form of
  `sha256sum` with the two final names relative to `$kind`. Where either of those two renames returns a
  failure, the block ends with an error. Where the count file's rename returns one, or the pair file's
  rename fails ahead of its effect, the earlier pair file stands, whose check the new copy fails unless its
  bytes equal the earlier copy's; where the pair file's rename took effect and then reported a failure,
  this run's pair file stands under its final name. The count file then stands as the earlier run or this one left it, and the block
  prints the count only after both renames succeed. The block of "Reading a pair" ends at a count file that
  is not the line of its measure copy's digest, so a count file left from another build's bytes passes no
  reader. Where the two final names and the pair file stand at a block's tail, the block takes the SHA-256
  of the two copies by their own names, compares that text with the pair file, says whether the earlier pair
  passes its check and goes on, since its renames replace the pair. It opens no name that a row of that file
  holds.
- A later build publishes its measure copy only where no entry stands at the copy's final name. Behind the staging
  of its count and symbols files and the line that ignores the twelve signals, and ahead of any rename, it ends,
  with a line that names the final name, where an entry stands there, a link included: it keeps no earlier copy
  aside and puts none back. It then renames the staging name to the final name with the tool `rename-noreplace`
  of `crates/kestrike-tools`, run as `timeout -k 5 300 bash scripts/tool.sh rename-noreplace` behind the removal of
  `CARGO_RESOLVER_LOCKFILE_PATH` from its environment: the launcher builds the tools under Cargo's lock while the
  block ignores the twelve signals, so the limit of 300 seconds, with a kill 5 seconds behind it, bounds that
  start, and a start that the limit ends exits other than 0. The tool's one `renameat2` call with `RENAME_NOREPLACE` is its
  only call that changes a directory: the rename replaces no entry that has come to stand at the final name behind
  the check, on any file system, and it leaves no staging name to remove behind a publish. The tool exits 0 where
  that call renamed, 1 where an entry stands at the final name, and 2 at every other failure, a kernel or file
  system that refuses the flag included. Where the tool exits other than 0 while the staging name still holds the
  file the block staged, by the device and inode it recorded, or while that read fails, the block ends: with the
  same line where an entry stands at the final name, a second name of the staged file included, and with a line
  that names both names where none stands there; the trap then removes the staging name where it still holds that
  file and leaves the final name. Where the tool exits 0, or exits otherwise behind a rename that took effect, as a
  staging name that no longer holds that file shows, the block records that its rename placed the copy and clears
  the staging name's variable, so the trap removes no entry that another party puts at that name. It then ends the
  block, with the same line, where the final name holds another entry than the file it staged, by the device and
  inode it recorded, or where that read fails.
  Where the block ends ahead of the trap's disarm, which follows the receipt's last line, the `EXIT` trap removes
  each of the five final names that holds the file the block staged for it, by the device and inode it
  recorded, the copy first and only where the block recorded that its rename placed it. A rename of the binder, the count file, the symbols file or the pair file that
  fails, one that took effect and then reported a failure included, a final read or compare that fails, and a
  receipt the block fails to write therefore leave no copy of this run under its final name, and a second run
  of the block for that commit publishes its pair. Behind the pair file's rename the block restores the twelve
  signals, and bash 5.2.15 ran the `EXIT` trap at each of them but `PROF`, one run a signal on one aarch64
  Linux host, so such a signal at the final checks or at the receipt removes the pair as well. The trap
  leaves a final name
  that holds another entry or whose read fails, and a name whose removal fails stands; a copy that stood ahead
  of the block stands as it
  stood, since the block moves no entry at that name. Behind the count file it renames the symbols file
  `$kind/measure-<T>-<H>.symbols`, staged under a fresh name, and then the pair file; the trap removes the
  symbols file's staging name as it removes the others'.
- Behind the pair file's rename and the restore of the twelve signals the block reads each of the four
  final names, five in a later build, once more, without following a link, and ends, with a message and ahead of its digests and
  its receipt, where one of them holds another entry than the file the block staged for it, by the device
  and inode it recorded, or where that read fails. It then reads the files through the descriptors
  it holds, 7, 8, 6 and 5, and 4 in a later build, and ends, with the message that names the file, where the measure copy holds
  other bytes than the SHA-256 the block took through descriptor 7, where the count file is not the line of
  that digest, where a later build's symbols file is not the line of that digest and `passed`, where the binder holds other bytes than the SHA-256 the block took through descriptor 8, and
  where the pair file holds other bytes than its two rows, in that order, so a measure copy whose bytes
  changed behind the block's digest of it ends the block with the message of the probed file, and a link at a final name to a file of the same
  bytes ends the block as well. A staging name exchanged for a file of other
  bytes, or for a link, between its write and its rename therefore ends the block with no receipt, though the renames have put
  that file under its final name; the probes ran the file the block wrote and no other. The compare says
  what the names held at that read alone: a file put under a final name behind it is a reader's to find,
  by the receipt's check of the section "Reading a pair".
- A signal outside that list that ends the shell between the first rename and the pair file's rename can
  leave the final names with copies of two builds, without the earlier measure copy, or beside the pair
  file of an earlier pair. What each signal does was observed in one run a signal, on one aarch64 Linux
  host under bash 5.2.15, with the signal sent to the shell alone while a rename's child waited. There,
  for `ILL`, `TRAP`, `ABRT`, `BUS`, `FPE`, `SEGV` and `SYS` bash ran the `EXIT`
  trap while the rename's child still ran, so that rename can land behind the trap's put-back. `KILL`, and a
  signal whose default action ends the shell with no trap, there `STKFLT`, `IO`, `PWR` and the real-time
  signals, put nothing back and removed nothing, and the rename's child finished. A signal that reaches a
  child as well can end that child or fail its command. A loss
  of power can do the same and can lose a rename that had returned: the block syncs neither the files nor
  `$kind`. The block's commands promise no state of `$kind` behind such an end; a reader relies on the
  check of the section "Reading a pair" alone. Behind such an end of a later build its copy can stand under
  its final name beside no pair that the reader passes. Each run of the block for that commit then ends at the
  standing copy, until the five names of that pair are removed by hand: `measure-<H>-<H>` with its `.units`
  and `.symbols` files, `bind-<H>-<H>` and `pair-<H>-<H>.sha256`.
- The first block's copy is the test executable a measured run of the start form starts, by its ignored case
  `storage::device::spdk::hardware_tests::cell::measure::measure`. A later build's copy is the binary, which a
  measured run starts as `<copy> measure`, with the variables that the usage text of `measure` names. A run counts where its record's
  `executable_sha256` equals the printed digest and its `warm.install_run` reads 1048576. The same copy is the
  executable the device-tests check of the cell stack runs from and whose digest its proof holds; the
  ordinary `--release` test executable is named in no gate file that runs the cache.
- Each block also builds the binder, `kestrike-bind`, in its tree under that tree's lock file: the device-tests check
  of the cell stack binds with the binder of the same tree as the test executable, since the binding record's
  form differs between the start commit and the head. The block reads the binder's path from that build's own
  artifact record through the tool `bin-executable` and ends unless the tool counts one path that begins with `/`
  and holds only scalar values at or above U+0020 other than `"` and `\`; the tool names the count it read. It copies the binder into `$kind` under a fresh name with
  `cp --`, as it copies the measure executable, so no path is read as an option, takes the
  SHA-256 of the file it holds on descriptor 8 through `/dev/fd/8` and, behind the second read, renames the entry at the staging name to `$kind/bind-<T>-<H>` beside the measure copy of the same
  two commits, in place of an earlier copy of that name, and prints that SHA-256 beside the name. That copy is
  the binder the device-tests check binds with, so a later build that writes the target directory leaves it as
  it stood. The copy is taken behind the binder build's exit: a build that writes the same target directory
  between the two is not seen.
- The start block runs the `cell::` cases in both builds of the start checkout, and each run has to pass: the
  block runs under `set -e`, so a run that fails ends it ahead of the listing, the release build and the
  publishing. Two cases of that filter fail in the start tree:
  `phases_tests::an_ungated_run_writes_the_bytes_its_build_form_seals` and
  `phases_tests::an_ungated_run_keeps_its_rows_and_the_restart_s_intended_instants`. Each pins a SHA-256 of an
  ungated run's samples for the start form, and the start tree's run gives another value. While they fail, the
  block ends at its dev run and publishes nothing. A
  reader holds the names of the failing cases against these two: a run that fails in these two alone has met
  this stop, and the reader publishes nothing from it and takes none of the block's
  later lines by hand; any other failing case is a fault of its own. Two cases more need a premise of the
  host and fail where it is absent:
  `device_tests::the_bound_rig_holds_var_lib_kestrike_cell_to_root_s_rule_and_admits_it_where_the_real_reader_sees_process_one_s_views`
  needs a `/var/lib` that passes root's rule, and
  `holds_tests::the_check_command_judges_the_boots_under_a_word_and_refuses_a_held_cycle_with_none` the
  system's own view of its host.
  The listing of the ignored cases names
  nine: `commands::check`, `commands::fill`, `commands::owner`, `commands::start`, `commands::stop`,
  `measure::built_at_the_shipped_tick`, `measure::measure`, `merge::merge` and
  `plan_tests::composed::measure::measure`. The nine names show which commands of the cell the start form's
  executable holds, each as an ignored case; they show nothing of whether a case of the filter passes. A later
  tree's ignored listing
  may hold cases the start form lacks. This tree builds the commands
  of `cell/` in the library's executable and every case of `cell/`, the commands among them, in `cell_unit`,
  so the later block runs the `cell::` cases with `--test cell_unit` in both builds, and its `--lib` builds
  give the executables it probes. The start tree has no such target and builds every case of
  `cell/` in the library's executable, so the start block runs them with `--lib`.
  The test files of `cell/` name the binding file's
  own items, so the same text runs over either form. It does not run the same set of cases: the start form
  expands each `head_form!` body to nothing and compiles no file under `cell/binding/`, so its executable
  holds fewer cases of `cell/` than `cell_unit` does.
