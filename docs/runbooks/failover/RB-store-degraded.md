# RB-store-degraded: store outage and store restore

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 105 |
| Status | DRAFT |
| Outcome | Outage: the store answers again and the held work drains with no operator write. Restore: the reconciler stays stopped if step R1 holds it stopped, and the case is escalated with one of two statements ("not shown closed" without step R1). Either the fleet is closed on the restored table: no process that opened `{store_table}` before the restore runs on it, by step R2's evidence or because the name was never rebound. Or the fleet is not shown closed. This runbook has no reopen step. A host owner's failed watermark log: the withdrawal is read and the repair is escalated, and the log is neither deleted nor reset. |
| Applies to / excludes | A store that fails or times out requests (an outage), and a store table that was restored, recreated or went back (a restore), and a host owner's store client that withdrew because its own watermark log failed. Excludes one shard whose records do not decode (the store guide's entry for `store-unread`), a restart hold on one store error other than `unknown` ([RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error)) and a recovery write of unknown outcome ([RB-unknown-write](RB-unknown-write.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would write a store record, delete or reset a watermark, start the reconciler over a watermark older than its last raise, start a host owner's client over a watermark log that was deleted, reset or replaced by an older copy, or bind `{store_table}` to another table while a process that opened it runs. |
| Required access | `{report_viewer}`; `{state_dir}` on `{reconciler_host}`; for the journal lines step 1 routes by, membership of a group that reads the system journal on that host (`systemd-journal`, or `adm` where the host grants it); a shell on `{reconciler_host}` (steps 1 and H1); `{store_read_role}`; control of the unit `kestrike-reconciler` on each `{reconciler_host}` whose configuration names the table, for the restore section, with a shell on that host for step R1's `sync`, which takes no further right, and with write access to `{hold_file}` there, the lock and the record of step R1's holds; for the running-file record that step R1's rollback takes behind a start, the access of the status reader entry of [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares), as that entry states; for a unit that never ran, `{host_change_record}` and the deployment's record of its unit file (step R1's rollback); control of the owner and standby processes for step R2 (`TBD - BLOCKS EXECUTION`); access to the host's watermark log for step L2 (`TBD - BLOCKS EXECUTION`). The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` for the outage and for step H1; `{oncall}` and `{escalation_store}` for the restore; `{oncall}` and `{approver}` for steps R2 and W1; `{oncall}` for step L1, and `{oncall}` and `{escalation_store}` for step L2. |
| Highest effect and overlays | IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (step R2, the stop of every owner and standby process that opened the table name, `TBD - BLOCKS EXECUTION`); IRREVERSIBLE, TWO-PERSON-REQUIRED (step W1, a watermark restore, `TBD - BLOCKS EXECUTION`); READ-ONLY for the outage; REVERSIBLE for the reconciler stop; the effect of step L2, the repair of a host's watermark log, reads `TBD - BLOCKS EXECUTION` |
| Execution ownership | `{oncall}` executes. |
| Verification | Outage: `entries.invalidations` falls back below its limit, and `entries.store.unknown`, `entries.store.unavailable` and `entries.store.refused` stop rising on every owner; `complete.store` reads true in `status.json`. The gauge counts the held INVALIDATEs and the acknowledged ones whose INVALIDATED waits for room in its asker's reply ring, so a gauge at its limit beside store counters that stand still can be answers that wait for ring space, and is then no store outage. Restore: where a `withdrawn-regression` page opened step R3 without step R1, step R3's statement reads not shown closed; otherwise every reconciler unit of step R1 stays stopped, or step R3's statement reads not shown closed and names the unit that could not be shown stopped; the escalation is acknowledged with step R3's statement, closed or not shown closed. An outage path that ends at an escalation or at an act marked `TBD - BLOCKS EXECUTION`: the documents and the unit's state read as before, and the escalation is acknowledged. A host owner's failed watermark log (steps L1 and L2): the entry reads `entries.watermark` `log`, and the shard record reads as step L1 read it, or, where step L1 could not read or decode it, the lines its read printed are recorded with the tenure marked not read; or the entry reads `clear` on a later report, and that entry's `entries.tenure` and the shard record's `ver` at that read, or the lines its read printed where the record is not read or decoded, are recorded with the escalation; or a later report holds no entry for the volume, and the last report that held it and the shard record's `ver` at that read, or the lines its read printed where the record is not read or decoded, are recorded with the escalation; or a later report's entry for the volume is a held restart's diagnostic entry (`entries.phase` held, `entries.ended` `held`), whose `entries.watermark` is unavailable: the watermark is unread, which shows no repair of the log, and that entry's `entries.recovery.check`, `entries.recovery.store` and `entries.tenure`, the last report that read `log` and the shard record's `ver` at that read, or the lines its read printed where the record is not read or decoded, are recorded with the escalation; or, for `store-regression` whose firing named all three values of step G1 of the store guide and whose `log` label came from the firing or a later report, a later entry reads `unavailable`. In that case the entry is recorded as `unavailable` beside the firing, with the report's writer boot and sequence. Beside the `log` label and the read that gave it stand the words that the later read shows no repair of the log. The entry's `entries.tenure` as read and the shard record's `ver` at that read, or the lines its read printed where the record is not read or decoded, are recorded with the escalation that step G1 takes from step L1's `clear` branch. The same record is required for a `log` taken from the report field without all three firing values; keep the diagnostic fields above for a held restart. An `unavailable` entry that is no held restart's diagnostic entry ends no verification: read the later reports until one reads `log` or `clear`, holds no entry for the volume or holds such a diagnostic entry, and record that reading as stated for it above. Until then the verification stands open beside the escalation. A rerun's session comes from its own acknowledged write (`Rerun` in `host/exit.rs`), so under `clear` the record can read otherwise than step L1 first read it, and under a held entry whose `entries.recovery.store` reads `log` at check `bump` the store can hold that bump, so the record can stand one attempt above step L1's reading; neither is a failed verification. On each branch the escalation is acknowledged. |
| Escalation | `{escalation_store}`; `{escalation_owner}` for an outage that outlasts `{store_wait}` (step 2), for a gauge that stays at its limit beside store counters that stand still (step 3), for a restore (steps R2 and R3), for a start that step R1's Rollback refuses by the start rule of RB-control-plane step 3 (step R1), for a start or a boot setting that it withholds behind a stop by that step's Deviation (step R1), for the first start of a unit that is not shown never to have run (step R1), for a host clock that reads wrong (step H1), for a lookup that the unit's task limit or its busy helpers refused (step 1), for a start line whose host is another than `dynamodb.{region}.amazonaws.com` (step 1), and for a denial, an expired token, a refused signature or a failed credential read of the role the service signs as (step 1), and for one owner whose `entries.store.refused` or `entries.store.unavailable` rises while the reconciler reads the store and the provider's check passes (steps 1 and 3); `{escalation_network}` for a fault of the name service or the network path of `{reconciler_host}` (steps 1 and H1). |
| Entry points | `store-unknown-rate`, `store-refused-rate`, `store-unavailable-rate`, `store-unknown-rate-reconciler`, `mutation-backlog-full` (ticket, this slug); `store-unread` for a failed read, `warm-up-unended` with the source `store` and `publication-stuck` with a rising store counter (ticket, each through its guide: the store guide `RB-route-store`, the control-plane guide `RB-route-control-plane` and the recovery guide `RB-route-recovery`); `replacement-refused` whose entry reads `entries.store.unknown` and `entries.store.refused` together at its `entries.captures.abandoned` or above it (page, through step P1 of the recovery guide `RB-route-recovery`); `shard-unserved` for an owner whose entry reads `entries.withheld` true (page, through step 2 of [RB-shard-unserved](RB-shard-unserved.md#step-2-open-the-runbook-of-the-cause)); a store restore planned or detected (`store-instance-change`, `store-instance-change-reconciler`, `store-regression`, `store-regression-reconciler`, `withdrawn-regression`, read in the store guide `RB-route-store`); the line of a failed open of the store table at a start of the reconciler, which step 3 of RB-control-plane sends to step 1 (behind `status-absent`). A host owner's failed watermark log: `store-regression` with `entries.watermark` `log` (page, through the store guide). `shard-recovering` for a serving entry refused `admission` whose `entries.store.unavailable` rose (ticket, through [RB-blocker](RB-blocker.md#a-shard-that-stays-recovering)). `serving-window-closed` whose entry reads `entries.refusal` `admission` with an age of null (ticket, through the device guide `RB-route-device`). `hold-store` for a restart held on a store error of the class `unavailable` (page, through step S1 of [RB-blocker](RB-blocker.md#step-s1-check-the-store)). |
| Evidence | Report entries and `status.json` documents across the outage, the unit's exit status, in `{evidence_store}`; for a host owner's failed watermark log, the entry's fields, the shard record's decode with its `ver`, or the lines its read printed where it could not be read or decoded (step L1), and the escalation record (step L2). |

## What the code does during an outage

- Each store call has one deadline (1 s for DynamoDB, `crates/kestrike-aws/src/config.rs`; for an owner the
  `store_deadline_us` of its file where that is shorter) and makes no retry. A lower `store_deadline_us` ends more
  calls of a slow store: at 0.6 s a call, a file of 500,000 microseconds loses every read and leaves every write
  of unknown outcome, and one of 833,333 none. A serving tenure stands through that (a simulated one of single reach
  through 60 s of it), and each start whose bump falls there pages `unknown-recovery-write`.
  The reconciler's tick sends a lost read once more, for at most 16 reads
  ([Store reads](../../agents/reconciler.md#store-reads)).
  A failed read returns `Unavailable`; a write that times out with a request byte possibly written is
  `Unknown`, since it may still commit (`storage/store/dynamo.rs`, `storage/store/contract.rs`). `Unknown`
  means that a request byte of the write may have reached the service. A write whose call ended before its first request byte, at the refresh of the
  instance role's credentials or at the connect, did not commit: the store class refuses it as `Unsent`
  (`Fault::Unsent` in `storage/store/dynamo.rs`, from the call's stage in `crates/kestrike-aws/src/dynamo.rs`),
  and the client counts it as `refused` (`submit` in `storage/store/client.rs`). `store-unknown-rate` reads
  `entries.store.unknown` alone. `entries.store_silent` counts the writes among those whose first ask of 250 ms had
  no answer: where both rise together the table is slow or silent, and where `entries.store.unknown` rises alone
  the unknown outcomes have another cause. Since the row reads `entries.store.unknown` alone, an outage in which an owner's writes all end before they are sent raises that
  alarm for no owner: `entries.store.refused` rises there, beside `entries.store.unavailable` for its reads, and
  `mutation-backlog-full` reads the INVALIDATEs it holds and the INVALIDATED answers it keeps for a full reply
  ring. `store-refused-rate` reads the gain of `entries.store.refused` and `store-unavailable-rate` the gain of
  `entries.store.unavailable`, each over 600 s of one tenure. A write the store denies (`Refusal::Denied`, the
  code `AccessDeniedException`) counts as `refused` as an unsent one does: an owner whose role reads the table
  and may not write it serves its hits, acknowledges FILLs while its log's reserved end leaves the journal room
  for them and refuses each later PUT ahead of its grant, with status 5 (`ObjectPressure`) at the client and no
  payload written, a PUT of one extent at the end of its wait for that room and a PUT of several extents at its
  PREPARE, and `store-refused-rate` fires for it once the tenure has counted three refused
  writes. The owner's PUT report counts each such PUT as one refused reservation under
  `refused_journal` and counts no refused publication (`Storage::admits_prepare`, `journal_admits` and
  `PutCore::reserve_status`). A PUT that meets that end first at its publication, one whose PREPARE lost its
  one try of the capture mutex or one behind whose grant the log filled, keeps its place with its bytes
  written: the report counts it once under `record_waits` and, while it waits, under `record_waiters`. It
  tries its publication again once the owner observes room for its record, and where the owner observed none
  before it ended the wait, the PUT ends refused, counted under `failed_publish` and `record_refused`. The host's
  report adds that count to `refused_journal` in `entries.put_refusals.journal`. Its status names the last
  observed reason of the wait: 5 (`ObjectPressure`) for too little room, and 3 (`Contended`) for a required log
  that had not opened. The end of a wait reads the log no further, so the log can have gained room or opened by
  then. The
  tenure ends at the first INVALIDATE it holds: the store denies that INVALIDATE's coverage page write, the
  denial withdraws the tenure (`Owner::cover_commit` in `net/owner.rs`), and the incarnation ends
  `Rerun::Withdrawn`. Where that end comes ahead of the tenure's third refused write, `store-refused-rate`
  stays silent. The store denies each rerun's bump as well: the rerun holds with no entry in the host's
  reports, so no row that reads an entry fires for it, and its signals are `producer-missing` and
  `shard-silent` ([the store hold](RB-blocker.md#a-restart-held-on-a-store-error)). A store-wide outage fails each
  serving owner's reads, two a view, so `store-unavailable-rate` opens
  one ticket for each serving owner behind six failed views, beside `store-unread` for the reconciler's own
  reads. Read `store-unread` first: where it stands for the zone, the owners' tickets are that one outage, and
  they are folded into its ticket.
- **A shared-reach owner whose reads fail and whose writes commit keeps its tenure and loses its service in two
  parts.** Its GETs read as misses once its last own shard-record read is more than 5 s old and a peer of its zone
  reports a later one (the next item): its writes do not renew that age. Its changes end once its journal is full. A
  checkpoint pass starts, and its Publish leaves, only behind a view that read the shard record, and a journal gets
  its blocks back behind a Publish alone. So the owner takes fills and INVALIDATEs until no block is left, and from
  then on it ends each PUT with status 5 (`ObjectPressure`) and declines each INVALIDATE of a cached key. No roll
  starts, since a roll waits for the same view. Three signs tell the parts apart. `store-unavailable-rate` says that
  reads fail. `entries.withheld` true, and `shard-unserved` where it lasts, say that GETs read as misses. `publication-stuck` beside a rising `entries.store.unavailable` says that
  the journal runs full, and changes can still go on for a while. For each of them go to step 1's branch for one
  owner, and leave the owner running: a restart reads the shard record first and ends there while reads fail, and it
  gives up what the owner still serves. Behind the first view that reads the record again the same tenure publishes
  and takes changes, with no operator act. In a simulated run over a small journal, with no peer, the owner took 17
  fills, then refused each change and served each hit, and took changes again 5 status periods behind the reads'
  return. How long a journal lasts follows from its region and its load.
- A serving owner of shared reach keeps answering GETs in a store-wide outage. It answers GETs as misses only when its own
  shard-record read is older than `W_US` (5 s) and an admitted peer of its zone reports a successful
  shard-record read more than `M_US` (1 s) after this tenure's first failed one, and only while that peer read
  is no older than `P_US` (10 s) (`failover/withhold.rs`): a host-local partition, in which the peers' reads
  stay young. Where an outage reaches an owner more than 1 s ahead of the last peer it hears, that owner
  answers misses until that peer's last read is 10 s old and answers hits from then on, with the outage still
  standing. The owner's entry reads `entries.withheld` true while it withholds.
- A serving owner of shared reach whose store answers nothing keeps its tenure and its hits, finishes fills
  only while its journal has room and acknowledges no INVALIDATE that needs a page write until the store
  answers again. Its journal takes a
  change only below the log's reserved end, and no store write moves that end while the store is silent. The
  fills that still find room finish, and each later PUT ends with status 5 (`ObjectPressure`) at every try, as
  behind a denied write above. An INVALIDATE of a cached key needs a removal record in the journal, so from
  the reserved end on the owner drops each such frame as declined, with no typed reply, and holds none of
  them: `entries.invalidations` then reads far below its limit while the callers' purges wait, and
  `mutation-backlog-full` stays silent for them. An INVALIDATE of a key with no entry needs no record and is
  held up to the limit. Once the store answers, the owner finishes fills again, writes the pages of the pairs
  it holds and answers a declined purge when its caller sends it again, with no operator act.
  One set of runs gives the times, on the tree's simulated device, link and store, in the simulation's time:
  the owner of an `ebs` plan of 32 PUTs, and a store whose every call fails for 1 to 900 s, in 56 cases of one
  run each. The owner answered each GET as in the run with no silence, through 900 s, and ended no tenure.
  Under evicting
  fills at 330 a second its last fill finished 0.30 s into the silence, and 0.57 s in at a view period of 1 s.
  Under a purge of 4,096 cached keys at 1,000 a second its log met the reserved end 0.2 s in, and the owner
  held 203 to 217 pairs. Behind a store that had let each call run to its deadline of 1 s, the first fill
  finished 0.04 to 0.15 s after the store's return, the first INVALIDATED came 1.04 to 1.05 s after it and
  the last of the 4,096 waiting pairs 2.06 to 2.12 s after it; behind a store that had refused each call at
  once, 0.05 to 0.31 s, 0.02 to 0.33 s and 0.73 to 1.15 s. No provider's store and no device was read for
  these figures.
- A serving owner of single reach answers nothing in a store outage. It holds its serving window by its own
  shard-record reads, one in each view (the rule RECORD-WINDOW of the serving table), and the first view whose
  shard-record read fails closes the window. From then until a read that names its tenure answers, the owner
  sends no answer to a GET, whose client ends it, to a PUT, which the client ends `Unknown`, or to an INVALIDATE,
  and writes nothing to its metadata area: the sealed blocks of its journal wait in memory and its checkpoint
  pass waits. It keeps its tenure, its session and its volume. Nothing the owner acknowledged is lost while
  its process lives. The owner answers again behind the first view whose shard-record read names its tenure,
  and the waiting blocks are then written, one in each tick.
- An INVALIDATE stays held until a coverage page write that carries its entry is acknowledged. Behind the
  acknowledged write the owner queues the INVALIDATED of an asker whose session is still its peer's active one in
  that peer's reply ring, whose capacity the owner's configuration sets. A wire INVALIDATE whose entry an acknowledged page write of the tenure already blocks, and
  whose key and interval match no pair still held, is answered when the owner takes its frame, with no page write
  and no held pair (`Owner::hold_invalidation` in `net/owner.rs`). The owner reads that from the page value of
  its last acknowledged write, so it answers such a frame in a store outage as well, while a later write of the
  page has no outcome. Where the key is cached and the tenure's journal has not opened yet, the owner holds such
  a frame instead: it removes the object once the journal opens, then writes the page and answers. A full ring
  refuses
  the INVALIDATED and counts no drop (`queue_invalidated` in `net/serve.rs`), and the owner keeps the answer of an
  asker whose session is still its peer's active one: it offers the answer again on every turn, until the ring
  takes it or the asker's session ends (`Owner::cover_answers` and `offer_kept` in `net/owner.rs`). The kept answers
  take the slots a send frees ahead of the next turn's replies: a ring's room for a client's other replies in a
  turn is its capacity less the answers kept for that client, and where none is left the ring drops and counts
  them, the client's PUT replies among them (`ServeConfig::replies` in `net/serve.rs`). A PUT ACK is the
  exception: the owner keeps it owed and offers it again on the next turn (`PutCore::flush_acks`). The INVALIDATED of a
  frame that the owner answers when it takes it enters the ring in that turn's receive step, so a client's
  resends of committed pairs can fill its ring within one turn, and the ring then drops and counts that
  client's later replies of the turn, its PUT replies other than an ACK among them. At
  `INVALIDATIONS` (4,096) held and kept pairs together an owner that otherwise admits a new pair refuses it
  `Contended` (`net/owner.rs`), which the wire path answers by dropping the frame as declined, with no typed
  reply; `mutation-backlog-full` reads that gauge, held plus kept. A spent tenure refuses each new pair
  `History` ahead of that bound, whatever the gauge reads (`Owner::refuse_mutations`), so a place that one of
  its kept answers frees reopens nothing there. A full gauge beside quiet store counters can therefore be answers that wait
  for ring space, and no store outage. The bound is the owner's and no peer's: answers kept for one client whose
  replies leave slowly can hold every place, and the owner then refuses each new pair, a local one and every
  other client's among them, until a ring takes an answer or that client's session ends. Resends of one
  committed pair suffice for that: each one that the owner answers behind a full ring takes a place of its own.
  The client keeps 64
  untaken acknowledgments (`INVALIDATED_INBOX` in `net/client.rs`) and drops the next. So a wire caller cannot
  tell four cases apart: a hold refused at 4,096 pairs, a held pair waiting for its page write, a committed pair
  whose answer waits for room in the reply ring, and a committed pair whose acknowledgment was dropped.
- A page write carries every entry held on its page when it starts, up to the first one behind 64 whose key the
  write already carries (`REPEATED_KEYS` in `net/held.rs`), and one store call carries the writes of at most 16
  pages (`AT_ONCE` in `storage/store/contract.rs`). While the store throttles no page write, a shard of `P` pages
  therefore takes up to `P / 16` store calls, rounded up, to write each page that holds an entry once; behind throttled writes a call carries down to one page, and
  the round takes up to `P` calls and the waits between them. An entry waits for its page's next write.
  Behind the commit the owner answers at most 256 pairs a turn (`ANSWERS_A_TURN` in `net/owner.rs`), and each
  pair keeps its place in the gauge until its answer. A write that commits its page saturated answers every pair
  held on that page (`Owner::cover_commit`). A change costs its page's size in kilobytes, rounded up, in write
  units, shared among the entries that its write carries: one entry on a page of 100 KB costs 100 units, and each
  of 64 entries on that page under 2. The provider's public figures bound those writes at 1,000 write units a second for the
  partition that holds a page and, as the default quota of a table in on-demand mode, at 40,000 a second for
  the table's pages together; a write above either is throttled: the owner writes that page again a
  thirty-second of the view period later, and its other pages' writes go on (`Done::Page` in `host/duties.rs`).
  A table in that mode that is new or has seen little traffic admits 4,000 a second at first
  ([the reconciler guide](../../agents/reconciler.md#store-reads)).
  A start costs every page's size again, whatever changed: the starting owner reads and then writes each
  coverage page of its shard whole (`Fencing::fenced` in `storage/cache/coverage.rs`), a page write at one
  write unit for each started kilobyte and a page read at one read unit for each started 4 KB. An owner's
  changes set no count of its starts: a tenure takes each journal block and each checkpoint slot again
  ([How a tenure ends](../../sizing.md#how-a-tenure-ends)), and an owner starts where a restart is asked of
  it, where a standby takes over, where its process ends, and once behind a write of its metadata area that
  ended without a success the device posted. So a table is paid for the entries that
  stand in it and not for the changes alone: a shard of 2,752,430 entries on 430 pages takes 132.1 MB, 129,430
  write units and 32,680 read units at each start
  ([the sizing page](../../sizing.md#invalidated-keys) gives the rule, three rows more, and what a device
  costs that fails such a write in every tenure).
- **A purge of many keys takes the table from a start and from a serving owner.** Nothing holds an owner to a
  part of what the table admits, so owners that purge at once keep it at its limit for the purge's length. In
  runs of another session on a model of a table of 40,000 write units a second, a start of 430 pages of 110 KB
  inside a purge of 27 owners took 95 s where the model admits a write once it holds the write's whole cost,
  and 31 s where it admits a write while it holds anything; on pages of 27 KB it took 11 s and 23 s; with no
  purge it took under 0.7 s, and the bar is 30 s. The two figures of the second rule ran with a wait of 100 ms
  behind a throttled pass, where this build waits 1 ms. This runbook does not know which rule a provider's
  table follows. Such a start fenced a page inside every 15.9 s, so it does not end refused: it publishes
  `Recovering` while it gains, and `entries.recovery.check` reads no `coverage`. A serving owner whose pages
  are several times its neighbours' (`entries.coverage.largest`) can starve in the same purge under the first rule. Its
  `entries.invalidations` stands at 4,096, and `entries.store.unknown` tells it from an owner that the table
  admits: in those runs the count rose by 1.1 to 1.3 a second on the starved owner and by 68 to 76 on a
  purging neighbour whose gauge read the same. Ask the service to run one purge of the zone at a time and to
  send it to one owner after the other: with one owner purging, the start of 110 KB pages took 13 s under the
  first rule ([the order of a purge](../../agents/hosted-client.md#a-store-that-goes-back)).
- **A table that throttles single writes: the owner sends the same write again before it takes the outcome for
  unknown.** It always did for a coverage page. For the shard record it does so inside the first request's deadline
  (`Client::again` in `storage/store/client.rs`): a restart's bump and its closing write up to eight times
  more, behind pauses of 1 ms to 100 ms, and a tenure's opening writes, its journal step and its checkpoint writes up
  to six times more, behind pauses of 10 ms at the most, then of twice the last, to an eighth of the view period. In another session's simulated runs 0 of
  30 restarts ended `held` where the store refused 22 and 33 in 100 of those writes. A restart still ends `held`
  where each of them was throttled, or where a later one got no answer. The page is
  `unknown-recovery-write`, and the owner's entry reads `entries.phase` `held`, `entries.recovery.store`
  `unknown` and `entries.recovery.check` `bump` or `confirm`. No report of this tree says that the reply was a
  throttle: read the table's throttled writes with its provider. Write nothing to the record, take the page by
  [RB-unknown-write](RB-unknown-write.md) and leave the supervisor running. Its next start sends a bump of its
  own. Where start after start ends
  so, raise the table's write capacity or have the service hold its purge back. A named standby on another host
  can take the shard over meanwhile ([a held owner on a live host](RB-blocker.md#a-held-owner-on-a-live-host)).
  An owner that serves beside such a table answers its GETs. In those runs it refused none of 330 PUTs a second at
  22 to 39 in 100, and at 735 PUTs a second at most 3 in 1,000. The caller sends a refused PUT again. A throttled
  write of a tenure holds the owner's store lane in pauses for up to 3/8 of the view period, so its next view of the
  record can come that much later.
- Ownership writes wait: a restart bump that fails holds, a record read that fails ends the process
  `Rerun::Records`, and the next incarnation runs once the supervisor reruns it (`host/exit.rs`). Behind an outage that holds a third or later such start more than one restart grace behind the first, the shards of a host whose owner process kept restarting can move to their standbys once the store answers again: that is the host health rule and no second fault, and the new owner's entry at the record's tenure shows it by `entries.recovery.kind` `takeover` ([RB-activation step 1](RB-activation.md#step-1-the-supervisor-backs-off-and-keeps-retrying)). A bump that
  the store client returned as unknown pages `unknown-recovery-write`, and a bump that failed with another class pages
  `hold-store`
  ([the store hold](RB-blocker.md#a-restart-held-on-a-store-error)): of the class `refused` only a bump that was
  not sent does (`Refusal::Unsent`), and its rerun bumps from the same `E`.
- The reconciler's survey reads only. A tick that reads a shard's records in part leaves that shard `Unobserved`
  with source `Store` and clears `complete.store`; reads never tally `Unknown`, so
  `store-unknown-rate-reconciler` watches a loop that writes, which the service does not run.

### Step 1: Confirm the outage

- **Effect:** READ-ONLY
- **Precondition:** an outage entry point fired.
- **Target proof:** the store table `{store_table}` in `{region}`.
- **Action:** read the unit's state, `systemctl status kestrike-reconciler`, and `status.json`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)): `complete.store`, the shard rows
  with `state` `Unobserved` and `source` `Store` and their `error`, and `client`. A running unit names a tick's
  failed store reads in its journal, one line a tick:
  `kestrike-reconciler: tick <n>: store: GetItem of <key> returned <fault>`, the key and the fault of the tick's
  first failed read, with the count where more than one read failed and with the tick's first call that
  ended before a complete reply, as `Fault { ..., stage: <stage>, step: <step>, kind: <kind>, ... }`
  ([the reconciler guide](../../agents/reconciler.md#failed-reads)); a row's `error` reads
  `Unavailable(<fault>)` where every failed read of its tick returned that fault. Tell the faults apart by
  the line. A code, such as `AccessDeniedException`, `ThrottlingException`,
  `ProvisionedThroughputExceededException`, `ResourceNotFoundException`, `ExpiredTokenException`,
  `InvalidSignatureException` or `UnrecognizedClientException`, is the
  store's own answer. A code that is itself spelled `Transport` or `Unsent` prints with a `#` ahead of
  it, as `#Transport`, and is the store's own answer as well. `Unsent` is a call that ended before its first request byte, at the read of the
  instance role's credentials or at the connect. `Transport` is a call that may have reached the store, and
  the tick's duration is the separating read under it,
  `jq '(.ended_us - .observed_us) / 1000000'` on the document whose `tick` is the line's, of the same
  invocation: a tick shorter than one second for each read the line counts rules out that every counted read
  ran to its 1 s deadline. A longer tick shows neither a silent store nor a slow one, the count holds the
  failed reads of every fault, and where a later tick replaced that document the reading is unread. A
  journal that was not read leaves the fault unread beyond the row's `error`, and an empty reply of
  `journalctl` shows no absence of a line. The unit does not restart after
  exit 3, and a unit that stopped on exit 3 withdrew its store client whatever `client` reads: a withdrawing tick
  whose publish failed leaves the document of the tick before it. Read the hosts' `entries.store.unknown`,
  `entries.store.unavailable`, `entries.store.refused`, `entries.invalidations`, `entries.withheld` and
  `entries.watermark` ([reading a host report](README.md#reading-a-host-report)). Compare each counter across
  reports of one tenure, as step 3 does. A rise of `entries.store.refused` shows refused writes of any kind: a
  write that was not sent shares the counter with a condition that did not hold, a rejected request and a
  denied principal. Check the table's health with the provider:
  `AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws dynamodb describe-table --profile {store_read_profile} --region {region} --table-name {store_table} --output json`.
  The command asks for JSON output: the table's health is read only from a reply that is one JSON object with a `Table` object, and an absent output or one of another form is unread.
  That check runs from the operator's own host and shows nothing of the path from `{reconciler_host}`. Where
  the reconciler's `complete.store` reads false or its unit ends at exit 1, also read the name service and the
  path on `{reconciler_host}`, a few times each and each under `timeout 10`:
  `time getent ahosts dynamodb.{region}.amazonaws.com` and the `openssl s_client` read of
  [the reconciler guide](../../agents/reconciler.md#name-service-and-network-path). The service waits for a
  name lookup inside a read's one second where it keeps no answer younger than 30 s, and it accepts a
  certificate of a public authority alone.
- **Expected invariant:** the unit runs and `client` reads `Admitted`: an outage withdraws no client.
- **Timeout:** none for the step; 10 s for each of its two reads on `{reconciler_host}`.
- **Deviation:** by the client that withdrew, or by the unit's state where none did:
  - No client withdrew, the unit runs, and its journal line names a code. `AccessDeniedException`: the role
    the service signs as lacks `dynamodb:GetItem`, and a role that holds `dynamodb:DescribeTable` alone starts
    and then fails every read; it goes to the role's owner: escalate to `{escalation_owner}` with the line, as
    [RB-control-plane step 2](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)
    sends an EC2 denial. `ResourceNotFoundException`: the store found no table under the name at that read;
    escalate to `{escalation_store}` at once with the line and the provider's check of this step, go on to
    step 2 where that check or the hosts' entries show an outage, and enter [the restore section](#store-restore) only on its own entry conditions. A throttling
    code, and every code this list does not name: escalate to `{escalation_store}` with the line and its
    count, and go on to step 2 where the provider's check or the hosts' entries show an outage. `ExpiredTokenException`: the store read the service's credentials as expired.
    `InvalidSignatureException` or `UnrecognizedClientException`: the store refused the request's signature,
    its date or its key, which the host's clock or its credentials give. For each of the three
    escalate to `{escalation_owner}` with the line and the time `date -u` prints on `{reconciler_host}`
    beside a reference clock's. The line's lost call goes by its own rule, under `Unsent` and under a
    leading code alike: where it reads `stage: Credentials`
    ([the reconciler guide](../../agents/reconciler.md#credential-read)), escalate to `{escalation_owner}`
    with the line and, for `kind: InvalidData`, the time `date -u` prints on `{reconciler_host}` beside a
    reference clock's, beside the leading fault's own escalation; the line names one call of its tick, so
    another `stage` rules no credential failure out. In both cases go on to step 2 for an outage that the
    hosts' entries or the provider's check show.
  - The reconciler's: `client` reads `ClientWithdrawn`, or the unit stopped on exit 3. Read its alarm in the last
    line `ClientWithdrawn: the store client's alarm reads ...` of that run
    (`journalctl -u kestrike-reconciler -n 50`), since `status.json` can hold an earlier tick. `Regression`,
    `Checkpoint` or `Namespace`: go to [the restore section](#store-restore). `Log`: first read the unit's
    holds, as the third branch of this Deviation reads them. For a unit that no hold holds, follow
    [RB-control-plane](RB-control-plane.md#step-3-restart-a-stopped-service) for exit 3; every other unit
    stays stopped, as that branch says.
  - A host owner's: a report's `entries.watermark` names an alarm. The label is that host's alarm, and the
    reconciler's journal does not carry it: a `ClientWithdrawn` line there names the reconciler's own alarm.
    `regression`, `checkpoint` or `namespace`: go to [the restore section](#store-restore). `log`: follow
    [a host owner's failed watermark log](#a-host-owners-failed-watermark-log).
  - No client withdrew and the unit does not run: it reads `failed` after exit 2, 4 or 126 and after a stop
    that outlasted `TimeoutStopSec`, `inactive` after a stop whose run exits 0, or `activating (auto-restart)` between
    two runs, since it starts again every 75 s after exit 1,
    another exit status or a signal (`Restart=always`,
    `RestartSec=75`, `RestartPreventExitStatus=2 3 4 126`). The unit is `Type=exec`: the service manager counts
    a start as made once the program was executed and reads the unit `activating` until then, so a start
    command that exits above 0 shows a start that it did not count. The unit sends both streams of a run to one journal
    stream (`StandardOutput=journal`, `StandardError=inherit`), so its lines stand there in the order the run
    wrote them. It bounds a core at 1 byte (`LimitCORE=1`): where a signal ended the run and the journal's
    `Main process exited` line reads `code=dumped`,
    [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service)'s branch for a death by a
    signal says what stays on the host. `status.json` is then the last run's document and shows
    nothing of this outage: read the outage from the hosts' entries and the provider's check. The unit's exit
    status and `InvocationID` stand in `systemctl status` and `systemctl show` while the service manager keeps
    the unit loaded: on a unit that ended `failed`, and on a stopped unit that another loaded unit refers to,
    as `multi-user.target` does to an enabled unit. The reply classes a stopped unit, and its enablement does
    not: for one whose reply of `systemctl show -p ActiveState -p InvocationID kestrike-reconciler` prints an
    empty `InvocationID`, read
    the journal's `Main process exited, code=exited, status=<n>/<NAME>` line of its last run, whose
    `INVALIDARGUMENT`, `NOTIMPLEMENTED` and `NOPERMISSION` are the service manager's names for exits 2, 3 and
    4 and carry no cause; an exit 126 reads `status=126/n/a` there. By the last
    run's exit status and journal line (`journalctl -u kestrike-reconciler -n 50`):
    - A unit that a hold of [step R1](#step-r1-stop-the-reconciler-before-the-restore) holds stays stopped,
      whatever its exit status reads. Read the unit's holds on its host under the unit's lock, by the rule
      in that step's Action, which states when a hold stands, when it has ended and what a file that cannot
      be read shows: take the lock, read the file through the locked descriptor, and release it. This step's fields show neither
      a hold nor its end: a clean stop exits 0 and leaves a `status.json` whose `client` reads `Admitted`.
      Do not start or repair a unit under a hold and do not follow RB-control-plane step 3 for it; go on to
      step 2 with the hosts' entries where they or the provider's check show an outage. The same goes for a unit whose lock another run holds, and for a unit
      whose file stands as a hold by that rule, an absent file among them: for that one, also record that step R1's
      disposition of the unit is unknown, and never that none was recorded, and escalate to
      `{escalation_store}` with what was read. This read stops no unit, and a unit that starts again by
      itself still does so. The branches below apply to a unit that no hold holds.
    - Exit 1 with `store table ...: DescribeTable call failed` and `stage: Connect` or `stage: Exchange` in the
      line: the start asked for the table twice, one call right behind the other, and the second call, which the
      line names, ended on the wire, before its first request byte or before a complete reply, which the outage itself gives. The unit starts again by itself; read
      `status.json` once a run publishes again, and go on to step 2 where the provider's check of this step
      or the hosts' entries show an outage. Read the line's `step` and `kind` first, whatever the provider's
      check reads. A `step` of `lookup` with the `kind` `WouldBlock` is a lookup that the unit itself refused,
      at its own task limit or, under a running unit, with its four lookup helpers held by lookups that have
      not returned: the lookup did not start, so the line shows nothing of the store and nothing of the host's
      path. Escalate to `{escalation_owner}` with the line, beside a check that fails as beside one that
      passes. Where the provider's check passes and
      the runs still end so, that check shows no outage of the store, and the cause can stand on the host's
      own path: read the line's `step` with its `kind` and this
      step's two reads on
      `{reconciler_host}` by [the reconciler guide](../../agents/reconciler.md#name-service-and-network-path).
      Read first the host that the line names behind the word `at`, the endpoint that the open asked. Where
      it is another than `dynamodb.{region}.amazonaws.com`, the `region` of the unit's configuration is
      another word than `{region}`, and the provider's check and this step's two reads asked another endpoint
      than the run did: they show nothing of the run's fault. Escalate to `{escalation_owner}` with the line.
      A `step` of `lookup` with another `kind` than `WouldBlock`, or a lookup of a second or more or with no address, names the
      host's name service.
      A `step` of `unknown-issuer`, an issuer that is no public authority, or an `openssl` read that does not
      connect names the host's network path. For that `lookup`, and for a `step` that names a cause of the
      TLS handshake, follow
      [step H1](#step-h1-read-the-hosts-resolver-clock-and-peer) and keep the escalation it selects. Escalate
      every other fault of the name service or of the network path to `{escalation_network}` with the line
      and the two readings, and tell `{escalation_owner}`. In each case send `{escalation_store}` the
      provider's check alone: the store
      holds no act for it. Change no resolver file and no trust store under this runbook. Where the line names
      neither step and both readings are clean, escalate to `{escalation_owner}` with the line, the provider's
      check and both readings, and go on to step 2 only where the hosts' entries show an outage. In each case
      of this branch issue no start and stop
      nothing: the unit starts again by itself every 75 s and opens the table once the open's call answers.
    - Exit 1 with `store table ...: DescribeTable returned ...`, `DescribeTable answered HTTP ...` or
      `DescribeTable reply is unusable`: the service answered with an error code, with an HTTP status and no
      code, or with a table that fails the open checks. Read first the host
      that the line names: where it is another than `dynamodb.{region}.amazonaws.com`, escalate to
      `{escalation_owner}` with the line, as the branch above states. A code's name is the
      part behind its last `#`, or the whole code where it holds none. A code whose name reads
      `AccessDeniedException` is a denial for the role the service signs as and goes to the role's owner:
      escalate to `{escalation_owner}` with the line, as RB-control-plane step 2 sends an EC2 denial. A code
      whose name reads `ExpiredTokenException`, `InvalidSignatureException` or `UnrecognizedClientException` goes
      to `{escalation_owner}` as well, with the line and the time
      `date -u` prints on `{reconciler_host}` beside a reference clock's. For
      every other code, and for a `DescribeTable answered HTTP ...` or a `DescribeTable reply is unusable` line,
      which hold no code, escalate to
      `{escalation_store}` with the line and the provider's check of this step, and go on to step 2 for the
      hosts where their entries or that check show an outage. Issue no start and stop nothing for a unit that
      ended on such a line. A unit that reads `inactive`
      behind a line of this branch, of the one above or of the one below has no restart of its own:
      [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) states its start, once the
      line's party reports the cause ended.
    - Exit 1 with `stage: Credentials` in a `DescribeTable call failed` line: the service's read of its
      instance role's credentials failed before any request to the store, which no store outage gives
      ([the reconciler guide](../../agents/reconciler.md#credential-read)). Escalate to `{escalation_owner}`
      with the line and, for `kind: InvalidData`, the time `date -u` prints on `{reconciler_host}` beside a
      reference clock's, issue no start and stop nothing: the unit starts again by itself every 75 s. Go on to
      step 2 only where the hosts' entries or the provider's check show an outage.
    - Every other stopped state has a cause of its own. Exit 126 with the line
      `kestrike-reconciler: refused: this host's CPU lacks ...` is one: the executable was built for a CPU
      with features that this host's CPU lacks, the run ended ahead of any request to the store, and the
      remedy is the service on a host whose CPU has those features, or an executable built for this host's
      CPU. Follow
      [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) by the exit status, and
      go on to step 2 only where the hosts' entries or the provider's check show an outage.
  - No client withdrew and the unit runs, while `complete.store` reads false tick after tick and the
    provider's check of this step passes: read the `step` and its `kind` at the end of the `store:` line of
    each such tick, in the run that wrote the document. The document's `run.invocation` names that run and its
    `tick` the line: take the journal of that invocation,
    `timeout 10 journalctl -o cat '_SYSTEMD_INVOCATION_ID=ID'` with the document's `run.invocation` in the
    place of `ID`, and in it the line that opens `kestrike-reconciler: tick <n>: store:` with the document's
    `tick` as `<n>`. A `store:` line of another invocation or of another tick is no line of that document,
    and routes nothing. A document whose `run.invocation` reads `null`, or another value than the
    `InvocationID` that `systemctl show -p ActiveState -p InvocationID kestrike-reconciler` prints beside
    `ActiveState=active`, is not the running unit's: read the unit and the document again by this step's
    Action. Then make this step's two reads on `{reconciler_host}`, and read them as the exit 1 branch above does.
    Escalate as that branch does, with the readings, the `store:` lines and the status lines, and tell
    `{escalation_owner}`, also where they name neither. Go on to step 2 only where the hosts' entries show
    an outage. Clean
    readings name no fault of the host's network path, and none of its name service where the host holds an
    IPv6 address beyond its loopback's: on a host with none, `getent` can answer at once while the run waits
    for an IPv6 query that the name server drops, and the line's `step` of `lookup` then names the fault.
  - `shard-unserved` opened this step, `complete.store` reads true and the provider's check of this step
    passes: the owner's host alone cannot read the store, since an owner withholds only beside a peer of its
    zone that read it inside the last 10 s. Escalate to `{escalation_owner}` with the shard, the owner's host
    and its `entries.store` counters over several reports. Take the shard as served again once the owner that
    the shard record names passes [the serving check](README.md#the-serving-check).
  - `store-refused-rate` or `store-unavailable-rate` opened this step for one owner, `complete.store` reads true
    and the provider's check of this step passes: the store answers the reconciler, and the cause is that
    owner's own. Read its three `entries.store` counters over several reports of one tenure. A count that
    rose and then stands still is over: record the readings, since condition and size refusals of ordinary
    service count as `refused` too, as step 3's Action states. A count that still rises is escalated to
    `{escalation_owner}` with the shard, the owner's host and the counters: a denial goes to the role's
    owner, and `entries.store.refused` that rises in each report beside an `entries.store.unavailable` that
    stands still points to a denied or rejected write, since the owner's reads return. An
    `entries.store.unavailable` that rises while the two others stand still points to failed reads alone: issue no
    restart, and read the owner's course in [the first section](#what-the-code-does-during-an-outage). Go on to step 2
    only where another owner's entries or the provider's check show an outage.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the unit's state, the documents and entries, the two readings on `{reconciler_host}` where
  a branch made them, and,
  where the unit runs, a tick's line for the store's failed reads or the record that none was found.

### Step 2: Wait and observe

- **Effect:** READ-ONLY
- **Precondition:** step 1, and the provider's check or the hosts' entries show an outage.
- **Target proof:** as step 1.
- **Action:** escalate to `{escalation_store}`; take no write. Read the same fields every `{store_poll}`.
  While a shard row reads `Unobserved`, the zone's count of lost volumes holds that shard's volume only where
  an earlier tick judged it lost: a
  volume that fails while its shard is unread raises `volume-lost` on the first status of a tick that reads
  the shard, and none before it, and `store-unread` is the sign meanwhile
  ([the reconciler guide](../../agents/reconciler.md#store-reads)).
- **Expected invariant:** no shard record changes owner on store evidence; host loss during the outage still ends
  in a takeover only through a committed compare-and-swap.
- **Timeout:** `{store_wait}`.
- **Deviation:** a host's store client withdraws during the outage (`entries.watermark` names `log`): follow
  [a host owner's failed watermark log](#a-host-owners-failed-watermark-log). `{store_wait}` passes with no
  recovery: escalate again to `{escalation_owner}` and keep observing.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the series of reads.

### Step 3: Verify the backlog drains

- **Effect:** READ-ONLY
- **Precondition:** the store answers again (`describe-table` and the reconciler's `complete.store`).
- **Target proof:** as step 1.
- **Action:** read `entries.invalidations` on each owner across consecutive reports: the INVALIDATEs held through
  the outage write their pages, and the gauge falls below its limit (`INVALIDATIONS`, 4,096) and stays below it.
  INVALIDATEs of new entries that arrive after the store answers hold until a page write carries them, so a busy
  owner's gauge need
  not reach 0. A gauge that stayed low through the outage shows no purge answered: an owner of shared reach
  declines the purges of cached keys from its log's reserved end on, and those wait at their callers
  ([What the code does during an outage](#what-the-code-does-during-an-outage)). The gauge also counts each acknowledged INVALIDATE whose INVALIDATED waits for room in its asker's
  reply ring. Such an answer leaves the gauge when the ring takes it or when its asker's session ends, ahead of
  any send, so a falling gauge shows no answer sent or received. A wire caller whose INVALIDATE is unacknowledged resends it,
  and the two callers read an
  acknowledgment by rules of their own. A caller of the engine client keeps polling the client and takes each
  acknowledgment with `take_invalidated` after a poll: an `Invalidated` settles the call whose request field it
  carries (`Client::invalidate` in `net/client.rs`), and the caller itself compares the key and the bounds the
  `Invalidated` carries; each client counts its request fields from zero, so a field settles a call of the
  client that returned it alone. A caller of the hosted client reads each invalidate's completion and takes no
  acknowledgment itself: the driver ends an invalidate `Acknowledged` where the client of its own endpoint
  received an INVALIDATED whose request field, key and both bounds equal that invalidate's and that the client
  admitted under the epoch of the session that sent the INVALIDATE (`acknowledge` in
  `net/driver/mod.rs`), and every other ending of a sent invalidate, `Failed`, `Expired` at the caller's
  `deadline_us`, a cancel or the stop, reads as one that may have applied
  ([the hosted client guide](../../agents/hosted-client.md#invalidates)). An acknowledgment
  that matches no call this way settles nothing. Where none settles a call of this invalidation, its earlier
  attempts for that key and interval among them, the caller sends a new `invalidate` call: a call that returns
  `Ok` returns a new request field, or for the hosted client a new ticket, and a call that returns an error
  gives none. Neither client sends a copy by itself, so a poll alone sends none, and the caller sends one call
  at a time: the next goes only once the earlier call's own deadline has passed, which the caller sets.
  A new call is a new removal where the owner no longer holds a row of that key and interval: a newly held
  invalidate removes the key's object and ends the key's fill in flight where that object's or that fill's
  version is 0 or lies at or below the interval's high end, and leaves one at a nonzero version above it where
  the key's coverage behind the invalidate still admits that version, so a resend behind a pair that committed
  leaves a version above the interval that was filled since, while one that matches a pair still held removes
  nothing anew
  ([what an invalidate removes and fences](../../agents/hosted-client.md#what-an-invalidate-removes-and-fences)).
  A resend that the owner answers when it takes its frame, with no pair held, removes as a newly held one does.
  The caller therefore reads an acknowledgment as the fence of its interval and not as an empty key, puts a
  version of that key that it wants kept only above the high end of every invalidate it has sent for the key,
  and bounds its resends: the acknowledgment of an earlier call shows the interval covered and settles no later
  call already sent, whose removal can still end a version at or below its high end.
  The owner joins a resend to a row it still holds for that pair where the row is of the same peer and session,
  or was held with no wire asker; a resend under another session is held as a row of its own, under the same
  limit, where it can be refused `Contended` with no typed reply. One acknowledged page write answers every row
  of its pair while the owner's coverage is open and the write is in flight when its reply is applied
  (`Owner::cover_commit` and `Owner::cover_answers` in `net/owner.rs`). A withdrawal, a close or a spent tenure drops the held rows with no
  reply, and a spent tenure refuses each later INVALIDATE with no typed reply (`Owner::refuse_mutations`); the
  caller's own wait and escalation then decide. A resend of a committed pair that matches no row still held is
  answered when the owner takes its frame, with no page write, while the page value that the tenure's
  acknowledged write committed still blocks its entry: its coverage write, or the fence write by which it took
  the page over, so a successor answers the resend of a pair that its predecessor committed; behind a re-read
  of that page, or where the key is cached and the tenure's journal has not opened yet, the resend is held as a
  new pair, under the same limit, which a page write acknowledges. The resend's bound is this
  step's `{store_wait}`: counted from the Precondition (the store answering again), on the operator's clock at
  each report read, and not restarted by a resend; behind it, the Deviation's escalation stands. An INVALIDATE
  succeeds only on an acknowledged page write, the tenure's coverage write or its fence write. Read `entries.store.unknown`, `entries.store.unavailable` and `entries.store.refused` across reports
  of one tenure on each owner, the entry's `entries.tenure` equal in both reports: all three stop rising, since
  the reconciler's reads and the provider's reply do not show that the owners' own reads and writes succeed, and
  a write the store denies counts as `refused` alone.
  That counter also counts condition and size refusals (`submit` in `storage/store/client.rs`), one for each
  write whose unknown outcome committed during the outage and whose repeat at the old basis the store refuses,
  so it can rise while the backlog drains and then stops. It also counts each write that was not sent
  (`Refusal::Unsent`), so it rises on an owner whose credential refreshes or whose connects to the store fail.
  A new tenure starts each count from 0, and a same-host
  restart inside one boot starts one, so the first reading under a new tenure is a baseline and enters no
  comparison. The alarm counts otherwise: `store-unknown-rate` takes a new tenure's first reading of
  `entries.store.unknown` as a rise from 0 where its monitor holds no earlier reading of the count and holds
  the report of the same writer boot one sequence below it with no entry of the tenure, so the row can fire
  on a first reading. No entry in that report does not show that the tenure is new, and such a reading can
  carry outcomes from earlier in the tenure: by itself it does not show that writes still end unknown. A
  later rise within the same tenure shows that, and so does a count above zero in a tenure that other
  evidence shows to have started past the timeout.
  Read `entries.recovery.outcome` of held restarts: a rerun reads `running`, then completes.
- **Expected invariant:** no operator write was needed; before the timeout each of an owner's three counters,
  `entries.store.unknown`, `entries.store.unavailable` and `entries.store.refused`, stands still across
  consecutive reports of one tenure, on every owner.
- **Timeout:** `{store_wait}`.
- **Deviation:** a restart still holds with `entries.recovery.store` `unknown` after the store answers: open
  [RB-unknown-write](RB-unknown-write.md), which reads the shard record before any other act, since the write
  may have committed. A restart still holds on any other store class: open
  [RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error), whose section excludes `unknown`. A restart that
  holds again on such a class keeps its entry in the host's reports, where `entries.recovery.store`
  reads the class, and `hold-store` pages on it. Three holds are apart: a bump for which the store client returned a
  denial, a rejection or a failed condition leaves the host's reports no entry, so neither that field
  nor this step's counters show it: its signals are `producer-missing` and `shard-silent` for its volume, or a
  denied write of its restart, as [the store hold](RB-blocker.md#a-restart-held-on-a-store-error) says. A gauge
  that stays at its limit while the store answers: escalate to `{escalation_store}`, and say where the owner's
  three store counters stand still beside it: the gauge can then hold answers that wait for ring space, which is
  no store outage and which nothing `{escalation_store}` does clears, so tell `{escalation_owner}` as well. Such
  an answer leaves once its asker's reply ring takes it or its asker's session ends. An owner's
  `entries.store.unavailable` still rises past the timeout: that owner's reads still fail, and the outage is not
  over for it; escalate to `{escalation_store}` with the host and return to step 2. An owner's
  `entries.store.refused` still rises past the timeout: a denial is still in force, a writer's condition
  refusals continue, or the owner's writes still end before they are sent, at its credential refresh or its
  connect; the report carries no count by kind, and the read of a principal's denied calls tells a denial from
  the other two (`TBD - BLOCKS EXECUTION`, as [RB-blocker step S1](RB-blocker.md#step-s1-check-the-store) states).
  Escalate to `{escalation_store}` with the host, and to `{escalation_owner}` as well where that owner's
  `entries.store.unavailable` stands still beside the rise: its reads return, a denied or rejected write is
  then the likely cause, and a denial goes to the role's owner. Return to step 2. An owner's
  `entries.store.unknown` still
  rises past the timeout: that owner's writes still end with an unknown outcome, and the outage is not over for
  it. The store class reads a write so when its call times out or fails in transport with a request byte that
  may have been written, when the reply is a 5xx
  or one it cannot use, and when a 4xx reply carries any code but `ConditionalCheckFailedException`,
  `ValidationException`, `AccessDeniedException` or a throttling code (`Dynamo::write` and `classify`
  in `storage/store/dynamo.rs`, over the faults `Table` returns in `crates/kestrike-aws/src/dynamo.rs`). The
  client counts such a write as `unknown` (`submit` in `storage/store/client.rs`), and it may still commit.
  A 4xx reply that carries `ThrottlingException`, `ProvisionedThroughputExceededException` or
  `RequestLimitExceeded` is the class's throttled reply: the client counts that write as `unknown` as well
  (`judge` in `storage/store/client.rs`), and it may still commit. The owner writes a throttled coverage page
  again a thirty-second of the view period later, and its other pages' writes go on; while every reply of a
  page job is throttled it holds every page write, for that span at first and for twice as long behind each
  further such job, up to the view period (`Done::Page` in `host/duties.rs`). The job behind such a hold
  writes another held page ahead of the throttled ones, and in a larger job the pages whose wait ended go
  first in at most half of it, so a page the store throttles without end takes no other page's writes. While
  sixteen throttled pages wait, a job begins no other page and writes the waiting pages whose wait ended,
  the oldest first (`Duties::cover` in `host/duties.rs`), so sixteen pages that the store throttles without
  end hold the writes of every other page. Where
  the store throttled at
  least half of a page job's writes, the writes of pages tried again behind a throttle left out, the owner's
  next page job carries as many pages as that job had answered; where it throttled none of those writes, or
  no write of the job, the next job carries twice as many, up to sixteen. A start on that table shows the same
  cause in another row: the starting host's entry reads `entries.recovery.check` `coverage`, or
  `unresolved-page` at a fresh activation, with no store class, on each start in a row. Begin there. The
  start's fence reads and then writes every coverage page of the shard under its own session
  (`Fencing::fenced` in `storage/cache/coverage.rs`), in store calls of up to 64 pages with the requests of a
  call out together. Behind a pass with a read that returned no value it waits 100 ms, and behind a pass
  with a throttled write whose reads all returned it waits 1 ms. It carries in the next pass at most as many
  pages as that one had answered where the store refused at
  least half of its pages in one of those two ways, and starts no further pass once 30 s have passed since
  the last pass that fenced a page, or 600 s since its first; a pass with no such refusal is followed by the
  next within the fence's count of store calls. That width is the next pass's reads and writes alike only for
  a start none of whose passes read a page stored in page format 1. Over a shard that holds such a page, a pass
  that read one writes no page while a page of the shard is neither fenced nor read in it; and while one that a
  pass read stands unfenced, each pass reads every page still unfenced and the limit bounds its writes alone,
  the format-1 pages first. Such a start asks the table the reads of every unfenced page in each pass, offers
  every page it read again where a write of the pass before answered, and one page where none did. A pass kept
  from writing by a page neither fenced nor read in it, whether or not it carried that page, does not narrow
  the limit. Over such a shard the fence also tests its 600 s behind each pass with no refusal while it reads
  every unfenced page, the pass that fences the shard's last format-1 page among them: where they have passed,
  the start ends refused with a page unfenced, with the same entry as behind a refusal, `coverage` or
  `unresolved-page`.
  The next start fences
  every page again. So a start ends once the table admits it a page inside each 30 s and the shard's pages
  inside 600 s, and it ends inside 30 s at two
  capacities, each by the full page of `page_cap`. The write capacity is at or above the shard record's
  `pages` times the KB of a page, divided by 30, with a tenth more. The read capacity is at or above six
  tenths of that write capacity, beside the views' reads. A table in on-demand mode has its warm throughput for
  both, `Table.WarmThroughput` in its `DescribeTable` reply, and `UpdateTable` raises it. A pass reads each page
  it carries at a read unit for each 4 KB, 100 for a page of 400 KB, and a page whose write was throttled is read again in the next
  pass. A read the table throttles is a read that returned no value, behind which the fence waits as behind a
  throttled write, so a table raised in write capacity alone can still hold a start back: its reads then
  pace the fence. A shard of fewer than 256 pages takes the read capacity of 256
  pages, 2,253 units a second for pages of 400 KB, and a write capacity at or above the KB of one page. A
  takeover or a restart under full pages of 400 KB asks
  15,020 write units and 9,012 read units a second for 1,024 pages, and 35,200 and 21,120 for 2,400. By the
  model of [the reconciler guide](../../agents/reconciler.md#store-reads), which gives the tenth its margin
  at a store call of 10 ms and states what a slower store adds, three shapes pass the 30 s at a table of
  4,000 write units a second: 1,024 pages of 400 KB, which end fenced inside 104 s, 2,400 pages of 400 KB
  and 1,024 pages of 205 KB. The table takes what the zone's owners ask while they serve beside
  the capacity of one start, as that guide states it. No
  check refuses such a start ahead of its first write, and the row names no cause: unavailable reads and
  writes of unknown outcome end a fence the same way. Name the entry, the record's `pages` and `page_cap`
  and both capacities in the escalation, and the table's billing mode.
  Escalate to `{escalation_store}` with the host and return to step 2. A wire caller holds no acknowledgment
  for an INVALIDATE at `{store_wait}`: its coverage write is neither confirmed nor refuted. The read that shows
  it is the caller's own, its request fields against `take_invalidated` or its invalidates' completions. No
  report, status or tool of this tree gives this step's operator a caller's unacknowledged calls:
  `TBD - BLOCKS EXECUTION`, so this branch opens on the caller's own record alone. The owner's fields do not
  show it. `entries.invalidations` counts the pairs the owner holds and the answers it keeps now and names no
  caller, key or request, so it reads the same for a pair refused `Contended` at the limit, a row that a
  withdrawal, a close or a spent tenure dropped, and a committed pair whose reply the client's inbox dropped or
  the owner dropped with its asker's ended session; and the
  three store counters count the owner's store calls, which none of those moves. A gauge below its limit and
  counters that stand still therefore show no caller acknowledged. Record the key and the interval. For a
  caller of the engine client, record the client with the request field of each call that returned `Ok` and
  the local error of each call that returned one. For a caller of the hosted client, record the service's own
  name of each submit with its `attempted_us` and what the caller holds of it: its completion's outcome, that it
  was cancelled, that its ticket still reads `Pending`, that its ticket reads `Gone` with no outcome and no
  cancel on the caller's record, which shows neither an acknowledgment nor a cancel, or the `Refused` that its
  submit returned, which gave no ticket. Keep the
  invalidation unresolved, and escalate to `{escalation_store}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the gauges before and after; for an INVALIDATE with no acknowledgment at `{store_wait}`, its key,
  its interval and the Deviation's record of each call.

## Store restore

A restored or recreated table gets a new `TableId`. A store client reads the `TableId` once, at its open, as its
namespace, and addresses the table by name from then on (`crates/kestrike-aws/src/dynamo.rs`, `Table::open`);
every shard record keeps the namespace it was created under. Two kinds of process follow:

- A process that opens `{store_table}` after the name was bound to the restored table reads the new `TableId`, and
  its client withdraws under `Namespace` at its first shard-record read.
- A process that opened `{store_table}` before that keeps the namespace it read (`Table`, same file), and the
  restored shard records name that same namespace, so its `Namespace` check passes. `Regression` withdraws it only
  at a record that reads below a mark it holds, differs from the mark at the mark's version, or is absent under a
  mark (`storage/store/watermark.rs`). It reads and writes every other record of the restored table, a takeover
  compare-and-swap and coverage pages included. A shard record that names no checkpoint where the client adopted one is no `Checkpoint` regression when it is the cold fallback's clear ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)): no checkpoint, cut 0 and no suffix, where the adopted checkpoint's capturing session is one a tenure activates (a generation below `2^32 - 1` and a nonzero even epoch `2E`) and the record's `E` is above that `E`. The client keeps the adopted checkpoint as its floor, so an older checkpoint, or the adopted one under another slot or unit count, still withdraws it. This admission is in a build whose `Watermark::check_checkpoint` asks `cleared`; no record format and no watermark format carries it. A store client of an earlier artifact that adopted a checkpoint at the record's generation reads the cleared record as a `Checkpoint` regression and withdraws. [RB-rollback](RB-rollback.md) states the order of builds that follows.

A table that went back under an unchanged `TableId` withdraws a client the same way, under `Regression`, at the
first such record it reads. A process that holds no mark above a regressed record keeps reading and writing it,
and one started later opens the same `TableId`.

So the fleet is closed on a restored table only while no process that opened the name before the restore runs, and
this section keeps one rule: `{store_table}` stays bound to one table while any process that opened it runs. A
planned restore writes to a new table name and leaves `{store_table}` as it is; pointing the fleet at the new table
is the reopen step, which this runbook does not have. Where the name must be reused, step R2 comes before the
rebind. On a detected entry step R2 comes at once when the store is shown to have changed under the running
processes, by the observations its precondition lists. One client's `Regression` or `Checkpoint` shows only that
this client's watermark and one record disagree, which a watermark file from another source also produces (see
[a lost watermark file](#a-lost-watermark-file)), and so does the reconciler's own watermark behind a run whose
configuration named another table, which the `opened` lines of its journal show, and behind a way back to a build
that does not read the record's format
([RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) reads both); alone it licenses no
stop, and step R3 then says that the fleet is not shown closed.

The reconciler exits 3 on a withdrawn client, and its unit does not restart on exit 3
(`RestartPreventExitStatus=2 3 4 126`). No code reopens the fleet over a restored store: the reopen claim has
no case behind it (`verification/measurement/acceptance.json`, `reopen`).

This runbook does not cover a reopening: a restored shard record stands at the generation and `E` of its
backup, so a tenure on the restored table can activate a session number under which an earlier tenure wrote
journal blocks, and a load then applies such a block where it stands behind the later tenure's own and its
first part continues their record sequence, the
history that the premise RESTORE of `docs/storage-assumptions.md` rules out; a person asked to reopen first
keeps the fleet closed and starts no process that opens `{store_table}`, so that no host takes a tenure on
the restored table, and escalates to `{escalation_store}` for the conditions of that premise: a raise
of each shard's generation above every generation ever issued for the shard, before the restore and behind it,
the latest record and complete coverage. Where the restore wrote to a new name, owners on `{store_table}`
still run, attach volumes and issue generations, and the raise counts those up to the stop of the last of
them.

### Step R1: Stop the reconciler before the restore

- **Effect:** REVERSIBLE
- **Precondition:** a restore is planned, a person takes a zone out of service
  ([RB-control-plane](RB-control-plane.md#a-zone-taken-out-of-service)), or a read shows, as in step 1, that a client whose configuration names
  `{store_table}` withdrew under `Regression`, `Checkpoint` or `Namespace`. A `regression` or `checkpoint` that G1
  kept from the matched firing or a field read meets the withdrawal condition for a client shown to name
  `{store_table}`, even if the current field no longer shows it; so does a `Namespace` observation for that client.
  A matched firing replaces no read: make step 1's read of that client as well, of its entry in the report that the
  firing names and in the host's later ones, or of the stopped run's journal line, and record what it shows beside the
  firing, a `configuration file: ...` line only as RB-control-plane step 3 lets a record carry it. That read goes ahead
  of the first stop where the report or the line can be read at once. The stop waits for no
  other read of that client, and for no recorded answer while the unit runs; the Action's lock and its `hold` line stand
  ahead of it as ever. Where neither that read nor a field read of G1 shows the
  withdrawal, the matched firing carries the stop all the same: record that the stop stands on the firing alone, and
  take the firing and that record to `{escalation_store}`.
  Opening the section is not itself that showing. A client that withdrew under `Log` alone does not meet it, and
  neither does the reconciler's own client where
  [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) (exit 3) read another table,
  another state path or a record of a later format than the stopped build reads. Where none holds and a `withdrawn-regression` page opened this section, go to step
  R3.
- **Target proof:** every unit `kestrike-reconciler` whose configuration names `{store_table}`: the reconciler
  of each zone that shares the table, on its own `{reconciler_host}`, and such a unit on each host that a
  line of their hold files names as the host of a takeover, as the Action's last paragraph lists them. For a zone
  taken out of service, that zone's unit and the units that its hold file names.
- **Action:** on each of them, in one shell of root on its host, since root alone writes `{hold_file}`, take the unit's lock:
  `exec 8<{hold_file} && flock --nonblock 8 && [ /dev/fd/8 -ef {hold_file} ] && echo locked`. Read no hold and write no line without `locked`. Where the open
  fails, the file stands as a hold, as the rule below states, and so does a name that no longer names
  the locked file, where the comparison behind the `flock` fails. Where the `flock` exits 1,
  take the lock again until the Timeout has passed. A `flock` that exits 1 and a comparison that fails print
  no word: a lock line that prints no error and no `locked` ended at one of them, and no line of the file
  names a process that holds the lock. Find the holder: behind `exec 8<&-`, `lsof {hold_file}` lists each
  process that has the file open and exits 1 with no row where none has, and
  `ps -ww -o pid,user,lstart,tty,args -p <pid>` prints the user, the start, the terminal and the command
  of each. The lock is held through a descriptor of the file, by a shell that took it, of another run or
  of this run where the shell was lost and still runs, or by a command that such a shell started and that
  still runs with that descriptor. `lslocks` of util-linux 2.37.4 lists the lock under the process ID of
  the `flock` command, which has ended, with no path, and prints no row for a process that holds it.
  Record the listing in the Evidence. A holder of another run is that run's to release. A run makes an act on a unit only behind its own
  `hold` line shown written, as the rule below states: a unit whose lock is not taken inside the Timeout,
  and a unit whose file took no `hold` line of this run, is disabled by nothing and stopped by nothing
  here, and counts as not shown held (the Deviation).

  The hold's rule. `{hold_file}` is the lock of the unit `kestrike-reconciler` of its host and the record of
  that unit's holds. The unit's lock stands on descriptor 8 of the shell in every step that takes it, and
  descriptor 9 carries the zone's directory lock alone. A step that needs both locks takes the directory lock first
  and the unit's lock second; a `flock` on descriptor 8 that fails leaves descriptor 9 as it was, and
  `exec 8<&-` releases the unit's lock alone. The open reads and creates no file.
  Every run of this Action, every run of this step's Rollback, every start that a hold
  gates and every other read of the holds takes the lock ahead of its first read of the file and keeps it
  through its last act on the unit and its own line in the file; one that cannot take the lock enables
  nothing and starts nothing. The file is provisioned once, as [the parameter](README.md#parameters) states,
  with the first line `holds kestrike-reconciler v1`. It is never replaced, renamed or removed: it changes
  only under its lock, by an append and by the cut of a torn tail ahead of one. Each read, each append
  and each cut goes through the locked descriptor. One command reads the holds,
  `cat /dev/fd/8 && [ "$(tail -c 1 /dev/fd/8 | wc -l)" -eq 1 ] && echo whole`: it prints the locked file
  from its first line and, where the file's last byte ends a line, `whole` behind it. A read of the holds
  counts only behind `whole`. Each line is appended under the lock, behind
  a read of the file's last byte and of its size,
  `[ "$(tail -c 1 /dev/fd/8 | wc -l)" -eq 1 ] && s=$(wc -c </dev/fd/8) && { printf '%s\n' '<line>' >>/dev/fd/8 && sync /dev/fd/8 && [ /dev/fd/8 -ef {hold_file} ] && echo written || { truncate -s "$s" /dev/fd/8 && sync /dev/fd/8 && echo 'taken out'; }; }`,
  in one of three forms, each with
  the run's own name and the time:
  - `hold <run> <time> <enabled> <active>` opens a hold ahead of its first act. A run that finds no hold
    standing writes what `systemctl is-enabled kestrike-reconciler` and `systemctl is-active kestrike-reconciler`
    printed under the lock ahead of that line, the unit's own state ahead of the holds; a run that finds
    the hold of a run standing, a `hold` line without the `end` line of its run, writes `-` for both and
    changes no earlier line. On both sides of the two words the run reads the unit's jobs,
    `systemctl list-jobs --no-legend --full kestrike-reconciler.service`, once ahead of them and once behind them. Use
    the full name including `.service`: the short-name filter can print no jobs and exit 0 even when the unit has a
    job. Do not count that as an empty list. A successful listing with the full name exits 0 and prints one row for
    each job the unit has, and nothing where it has none. A row of either listing whose third word reads `start` or
    `restart`, beside an `<active>` word of `inactive` or `failed`, is a start that waits in the queue, or that
    left it between the two listings, and
    that the stop below cancels or ends: the run writes `activating` for `<active>`, the word of a unit whose start
    is owed, and records the row in the Evidence. Where a listing fails, the run writes `unknown` for
    `<active>`. Beside an `<active>` word of `deactivating` the run records the listing's rows with their
    read time: a restart issued by a responder, as in RB-census step 3,
    is a stop followed by a start, and this step's stop can replace a conflicting pending job.
  - `held <run> <time> <enabled> <active>` is the reading behind a disable and a stop, and
    `end <run> <time> <returned or left> <enabled> <active>` the Rollback's result for the unit, written
    behind its last act.

  A takeover of the zone by another host opens a hold in this file that no Rollback ends:
  [the reconciler guide](../../agents/reconciler.md#deployment) states its `hold` and `held` lines, which
  take the forms above, and gives it no `end` line. Its `<run>` word opens with
  `to:<host>:`, the name of the host the zone goes to as the fleet's records hold it, ahead of the login and the start time. A login
  holds no `:`, so no other run's word opens with `to:`: the file itself tells a takeover's hold from a
  restore's and names the host on which the zone's reconciler is to be read. This step's Rollback meets it
  as a hold of another run, and no decision under this step's Retry or reconcile ends it.

  Each field is one word, and a line with another count of words is a line of another form. `<run>` is a
  word that no other run in the file uses, the operator's login joined by `-` to the run's start time,
  behind `to:<host>:` for a takeover's run alone. A run whose
  name already stands in the file from another run takes another name ahead of its `hold` line, and a run
  uses one name in its `hold`, `held` and `end` lines, also where it resumes from a lost shell. A lost
  shell that still runs keeps the lock it took, and this step's Retry or reconcile ends it first. `<time>` is
  the word that `date -u +%Y-%m-%dT%H:%M:%SZ` prints. A reading of `is-enabled` or `is-active` that printed
  nothing is written `unknown`. A line of another form keeps every start blocked until `{escalation_store}`
  resolves it.

  A line counts as written only behind `written`: the file's last byte ended a line, its `printf` and its
  `sync` both exited 0, and the name
  still names the locked file. A try in which one of the three fails takes its bytes out again, by the
  `truncate` to the size read ahead of the `printf` and a `sync` of the file behind it, and prints `taken out`
  behind both: the file then holds what it
  held ahead of the try, also behind a power cut, so a line whose `sync` did not return 0 stands for no reader, and a hold whose
  `end` line was not written stands for every reader. The retry reads the holds again under the lock and
  appends the line anew behind that read, with the same two values, and takes it as written only behind
  that try's `written`; a `sync` alone behind a failed one shows nothing of the first line. A try that
  read a last byte that ended a line and prints neither word did not take its bytes out, or did not write
  that cut out, and the file can
  hold bytes that were not written, now or behind a power cut: the run keeps the lock, which keeps every
  other reader from the file, and escalates to `{escalation_store}` with the exit of each command. A run
  makes the disable and the stop only behind the `written` of its own `hold` line. A `hold` line that no
  try wrote out is not shown written (the Deviation): the run makes no act on the unit and escalates to
  `{escalation_store}` with the exit of each command. So this step disables and stops no unit without a
  `hold` line in its file that names the run and the state to return to. A failed `end` line leaves the hold standing, and the rollback records no return on
  it. A name that no longer names the locked file stands as a hold. The comparison shows a replacement made
  ahead of it and prevents none behind it.

  The append's first test reads the file's last byte, `tail -c 1 /dev/fd/8 | wc -l`, which prints `1` where
  that byte ends a line and `0` for every other byte, for an empty file and for a read that failed, and the
  `printf` runs only behind `1`: a line appended behind a write that was cut short of its end would join it
  into one line of no form. A file that holds bytes and whose last byte ends no line has a torn tail: the
  bytes behind its last newline are the opening of one line whose append was cut ahead of its newline and
  took nothing out. A run of this step and a takeover, which append, cut that tail under the lock ahead
  of their read of the holds, in three acts of one shell. First the read, which changes nothing:
  `n=$(tail -n 1 /dev/fd/8 | wc -c) && [ "$n" -gt 0 ] && [ "$(tail -c "$n" /dev/fd/8 | tr -d '\n' | wc -c)" -eq "$n" ] && ( set -o pipefail; tail -c "$n" /dev/fd/8 | cat -v ) && echo && echo "torn $n"`.
  It counts the bytes behind the last newline, reads that many bytes from the file's end once
  more and goes on only where it read them all and none of them is a newline, and prints them with their
  count behind the word `torn`. The print's pipe runs in a subshell under `pipefail`, so a `tail` that fails
  there ends the command ahead of the word. On an empty file, on a file whose last byte ends a line and on a read
  that fails it prints no `torn`. Second the copy: the run sends the printed lines to `{escalation_store}`
  and records them and the sending in the Evidence. Third, behind a copy that is shown sent, the cut:
  `[ "$n" -gt 0 ] && [ "$(tail -n 1 /dev/fd/8 | wc -c)" -eq "$n" ] && [ "$(tail -c "$n" /dev/fd/8 | tr -d '\n' | wc -c)" -eq "$n" ] && truncate -s -"$n" /dev/fd/8 && sync /dev/fd/8 && [ /dev/fd/8 -ef {hold_file} ] && echo cut`.
  It shortens the file by the count the read printed, only where that count is above 0, the tail still
  counts that many bytes and none of them is a newline, and syncs it: it cuts the bytes that were copied and no byte of a whole
  line, and in a shell that holds no count of the read it cuts nothing. Where the read printed no `torn`
  on a tail that is torn, or the copy is not shown sent, the run cuts nothing and escalates to
  `{escalation_store}` with the file, which stands as a hold and takes no line. Behind `cut` the run reads
  the holds again and appends only behind that read's `whole`; where the tail stays torn, the file takes
  no line and the run goes on as for a `hold` line that no try wrote out. A run of this step that cut
  bytes it did not write goes on behind their copy. A takeover that cut bytes it did not write goes no
  further until `{escalation_store}` has answered on them, as the guide states.

  The cut removes no line. `written` prints only behind a `printf` that put the whole line and its newline
  into the file, so the run that began those bytes holds its line as not written: it made no act behind a
  `hold` line that it began there, and it writes the line again where this step's Retry or reconcile
  gives it one. No reader took the bytes as a line either. A read under the lock
  counts only behind `whole`, and a reader without the lock, of the file or of a copy, that meets a last
  line with no newline behind it reads a hold, whatever the words of that line say, an `end` line that
  lacks its newline alone among them. So no start, no return and no record rests on what the cut removes,
  and behind it the file holds whole lines alone.

  A file whose first line is `holds kestrike-reconciler v1` and that holds no `hold` line without the `end`
  line of its run shows no hold. A hold stands from its `hold` line until the `end` line of its run, so a
  reader finds a restore's hold ended only
  behind the rollback's last enable and start. An absent file, an empty file, a file without that first
  line, a file that cannot be read whole, a file whose last byte ends no line and a file that holds a line of
  another form each stand as a hold: nothing is enabled and nothing started, a run of this Action writes
  `unknown` for both values of its `hold` line where the file takes a line, and whoever finds it escalates with the file, a step of this
  runbook to `{escalation_store}`. A torn tail stands as a hold for each reader that appends no line; a
  run of this step and a takeover cut it first, as above, and read the holds behind the cut. No read of the holds creates the file or writes its first line. A
  `hold` line that no `held` line of its run follows shows a run that was cut ahead of its stop: the hold
  stands and its stop is not shown. The cut run, where it finds its line under the lock, first writes the
  file out, `sync /dev/fd/8`, since it can have been cut between the line's `printf` and its `sync`, and
  behind that exit 0 makes the disable
  and the stop below and writes its `held` line; where that `sync` fails, the line is one that no try wrote
  out, and the run makes no act on the unit. Another run of this step writes its own `hold` line, with
  `-` for both values, makes the disable and the stop behind it and writes its own `held` line: no run
  writes a line under another run's word. A
  reader of any other step changes nothing and escalates to its own step's contact with the file.

  Under the lock, cut a torn tail, read the holds, read the unit's jobs, its two words and its jobs once
  more, and write this
  run's `hold` line. Behind that line's `written`, on a unit
  that reads `enabled`, `sudo systemctl disable kestrike-reconciler`. The `disable` removes the unit's link
  under `multi-user.target.wants`, prints `Removed` with the link's path and syncs nothing, so a power cut
  can leave the link in place for the next boot. Write the removal out, `sync -f /etc/systemd/system`, which
  syncs the file system of the directory
  that holds the link's directory, and read `systemctl is-enabled kestrike-reconciler` once more, which
  prints `disabled`. A disabled unit still starts where a person starts it or another unit names it in
  `Wants=` or `Requires=`, and a run started outside the unit is not the unit's.
  So read the other start paths. `systemctl list-dependencies --reverse --full kestrike-reconciler` prints the
  unit alone where no loaded unit pulls it in, and shows no timer, path or socket.
  `systemctl show -p TriggeredBy -p OnFailureOf -p OnSuccessOf kestrike-reconciler` prints three empty values
  where no loaded unit triggers it. Over the directories the service manager reads, one at a time,
  `for d in $(systemctl show -p UnitPath --value); do echo "element $d"; find -H "$d" \( -name '*kestrike-reconciler*' -o -lname '*kestrike-reconciler*' \); echo "find=$?"; grep -D skip -Rl -- kestrike-reconciler "$d"; echo "grep=$?"; done`
  prints each directory behind the word `element` and, under it, the unit's own file, its drop-in
  directory and its drop-ins alone where no other unit has its name, no link names it and no unit file
  names it, loaded or not. The `grep` follows each link, so it reads a unit file that is linked into a
  directory, and `-D skip` makes it pass over a FIFO, a socket and a device: without it the `grep` opens a
  FIFO and waits for a writer
  under the lock. An element is read where `find=0` stands under it with `grep=0` or `grep=1`. An element
  whose own path the `find` printed with `No such file or directory` is absent and counts as read. Every
  other element was not read, and neither was a reply with no `element` line: the start paths then count
  as not read. An `element` line that holds a quotation mark or a backslash was not read either and holds
  the run: the service manager prints a member that holds a blank in quotes, the loop splits it into two
  names, and `find` reports each as `No such file or directory`. These reads cover no cron job, no script, no person
  who runs `systemctl start` and no unit installed behind them. Behind that, on every unit of
  the target, whatever `is-enabled` read, `sudo systemctl stop kestrike-reconciler`, which exits 0: a stop
  job that a start replaced fails, and the unit can read `inactive` behind it while that start waits. Record the time
  and exit of the first stop and what the job listings, state and journal show it ended or replaced; record an
  unidentified outcome as unread. On any other exit make the stop again, and a unit whose stop command does not exit 0
  inside the Timeout takes no `held` line and is not shown stopped (the Deviation). The stop alone holds a
  unit until the next boot of its host, which starts an enabled unit (`WantedBy=multi-user.target` in the
  unit file). Read both values back, `systemctl is-enabled kestrike-reconciler` and
  `systemctl is-active kestrike-reconciler`, which print `disabled` and `inactive` or `failed`, and the
  host's processes, `ps -ww -eo pid,user,lstart,args`, which list no process whose arguments name the program
  `kestrike-reconciler` with its word `run` and none whose arguments end with `run --config <file>` under
  another program's name, as a run started from a kept file has them. Write the
  `held` line with both values, only behind a stop command that exited 0, and release the lock, `exec 8<&-`. Keep `{state_dir}/watermark` as it
  is; do not run `init` on the directory. Read `Table.TableId`, `Table.CreationDateTime` and, where present,
  `Table.RestoreSummary` from the provider's reply:
  `AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws dynamodb describe-table --profile {store_read_profile} --region {region} --table-name {store_table} --output json`.
  The command asks for JSON output: a reply is read only where it is one JSON object with a `Table` object, and an absent output or one of another form is unread and names no table.
  Before a planned restore this read names the table the processes opened. On a detected entry it comes after the
  event and names the table the name points at now. Behind the `held` line of each unit, also
  where a unit cannot be shown stopped (the Deviation), and immediately ahead of what follows this step (a
  planned restore to a new table name, step R2, step R3 or, where the planned restore does not take place, this
  step's Rollback), take each unit's lock again and read both values once more, with their read time. A unit
  that reads `enabled` then is disabled and synced again as above, ahead of its stop. A unit that reads
  `active`, `activating`, `reloading` or `deactivating` was started behind this run's `held` line: stop it
  again, `sudo systemctl stop kestrike-reconciler`, which also waits out a stop that is under way, and record
  the exit status of that stop command. Before releasing the lock, read `systemctl is-active kestrike-reconciler` even
  behind a failed second stop; record the read time and reply or read failure with that stop's exit. Do not write a
  further `held` line on a failed stop. Otherwise write the further `held` line with both values read behind those
  acts. Release the lock by the Action's rule. A unit whose values
  cannot be read then, or that reads neither `inactive` nor `failed` behind the stop, is not shown stopped
  (the Deviation). A unit whose second stop command does not exit 0 is not shown stopped either (the
  Deviation). A start that takes no lock, by a person or by another unit, and that lands behind this
  later read, or that leaves the unit in none of those four states at it, is caught by no read of this step.
  A unit that carries no `hold` line of this run gets no act at the later read either: the run takes the
  Action there from its first read of the unit, and counts the unit as not shown held where its file
  still takes no line.
  The Rollback goes by the words of a `hold` line and not by this later read, because the later read comes
  after this step's first stop of the unit and cannot show whether another responder stopped it, without
  the unit's lock, between the read behind the `hold` line and that stop; the rollback can therefore start
  a unit that responder meant to leave stopped.

  A takeover moves a zone's reconciler to a host that the target's list can lack. Behind this run's `hold`
  line on the last unit of its list, read the holds of each unit of the target once more, under its lock,
  and take each host that a line names in a `<run>` word that opens with `to:<host>:`, an ended hold's line
  among them, by one command:
  `c=$(mktemp) && { cat /dev/fd/8 >"$c" && [ "$(head -n 1 "$c")" = 'holds kestrike-reconciler v1' ] && [ "$(tail -c 1 "$c" | wc -l)" -eq 1 ] && awk '$2 ~ /^to:[^:]+:/ { split($2, w, ":"); if (!(w[2] in seen)) { seen[w[2]] = 1; print w[2] } }' "$c" && echo named; x=$?; rm -f -- "$c"; [ "$x" -eq 0 ]; }`.
  It takes one copy of the locked file, goes on only where the copy's first line is the file's first
  line and its last byte ends a line, prints each named host once from that copy and `named` behind
  them, removes the copy, and exits above 0 where a part of it failed. The hosts count only behind `named`: where the copy, a check of it or the
  `awk` fails, the command prints no `named` and the pass is not made (the Deviation). The unit `kestrike-reconciler` of a named host whose configuration names `{store_table}` is
  of the target: make this Action on it, on its own `{hold_file}`, and read that file's lines in the same
  way, until a pass names no host that the target lacks. Make the pass once more beside the later read
  above, immediately ahead of what follows this step. Where a hold that names the host stands and the host
  holds no such unit yet, a takeover is under way or was cut ahead of its install, and its enable there
  reads that host's holds first: write this run's `hold` line in that host's `{hold_file}` with `unknown`
  for both values, make no further act there, and write its `held` line with both values read; where that
  file is absent or takes no line, the host is not shown held (the Deviation). A named host that the
  fleet's record shows gone holds no unit, and its branch counts as read only from a kept copy of its
  `{hold_file}` that holds the file's last lines: the run reads the copy as a reader without the lock
  reads one, takes each host that a line of it names in a `<run>` word that opens with `to:<host>:` into
  the pass, and records the copy's source with that reading. Without such a copy the hosts that the gone
  host's file named are not known, and the zone is not shown closed (the Deviation). The passes read the lines of
  the hold files and no other record: a takeover that takes a unit's lock behind this run's `hold` line
  finds the hold of another run standing and waits, as the guide states. A `hold` line that a takeover
  wrote ahead of this form carries no `to:` word and names no host. So a standing hold of another run
  whose word opens with no `to:`, and that this run's records do not show to be a restore's, leaves the
  zone not shown closed (the Deviation): its reconciler can run on a host that no line names.
- **Expected invariant:** under a standing hold each unit reads `disabled`, and `inactive` or `failed`, and stays stopped
  until the reopen step, across a boot of its host; the rollback that ends the last hold returns the unit to
  its state ahead of the first; a return that the rollback refers to RB-control-plane step 3 stays due until that step
  records a checked start or names the refusal; a unit whose Rollback was cut can read `enabled` or run
  under its hold until the Retry or reconcile field's rule ends it; a unit whose Rollback kept its hold behind a start
  that exited above 0 reads `disabled` and can run under that hold until the same field's rule ends it; each watermark
  file keeps every mark its service raised.
- **Timeout:** for the tries at a unit's lock, `TimeoutStopSec` of the unit (300 s) from the first try. For each
  stop command, `TimeoutStopSec` and one minute from its start: the service manager ends a run that has not
  ended by itself at `TimeoutStopSec`, and the command exits 0 behind that with the unit `failed`.
- **Deviation:** a stop command that has not returned at its Timeout: interrupt the command, which leaves the
  stop job with the service manager, read `systemctl is-active kestrike-reconciler` and the unit's jobs, write no
  `held` line, release the lock with `exec 8<&-` and leave the unit disabled. This run's `hold` line stands, so
  each start that reads the holds waits. The unit is not shown stopped yet. At the later read of the Action take
  the lock again and give the stop command once more: it exits 0 at once on a unit that the service manager has
  ended meanwhile, and the `held` line follows it as the Action states. Where it does not return inside a second
  Timeout, the unit is not shown stopped. A run whose append printed neither `written` nor `taken out` keeps the
  unit's lock past the Timeout, until `{escalation_store}` has read the file's end and says that it is mended.
  A unit already exited 3: leave it stopped. A reconciler whose configuration names the table
  cannot be shown stopped: the fleet is not shown closed (step R3). The same statement goes for a unit whose
  lock was not taken inside the Timeout, on which this run made no act; for a unit whose `disable` is not shown written out, because its
  `sync` failed or a read behind it did not print `disabled`, where a boot of that host ahead of the reopen
  step cannot be ruled out; for a unit whose `hold` or `held` line is not shown written, because its `printf`
  or its `sync` failed in each try, the file took no line or the name no longer named the locked file, and of these a unit without this run's `hold` line was not disabled and not stopped by it; for a pass over the named hosts whose command printed no `named`; for a unit whose file holds a standing hold of another run that names no host and is not shown to be a restore's; for a named host that the fleet's record shows gone and of whose `{hold_file}` no kept copy holds the last lines; for a host that a takeover's standing hold names, which holds no unit of the table yet and whose `{hold_file}` is absent or took no line of this run; for a unit that another unit can start, because a read of the start paths prints
  a second unit, a trigger or a link, or whose start paths were not read; and for a host whose processes list a run of the
  program behind the stop, or were not listed.
- **Retry or reconcile:** a run that lost its shell takes the unit's lock again, cuts a torn tail and reads
  the holds. Where that lock is not taken and the Action's listing shows the lost shell, by its user, its
  start, its terminal and its command, the run ends that shell first, `kill -HUP <pid>`, and makes the
  listing again: the lock is free once the listing exits 1 with no row. Its
  `hold` line with no `held` line: write the locked file out, `sync /dev/fd/8`, and behind its exit 0 make
  the disable and the stop of the Action and write the `held` line; a `sync` that fails leaves a `hold`
  line that no try wrote out, and the run makes no act on the unit and escalates as the Action states for one.
  No `hold` line of its own: it made no act on the unit, since each act stands behind that line's
  `written`, so take the Action from its first read of the unit.
  Its Rollback was under way and its `end` line is absent: take the Rollback again from its condition, the
  `describe-table` read that still shows the recorded `TableId`, and from its read of the
  holds, which shows whether another hold stands now. Where one stands, first undo what the cut Rollback
  did: make the disable, its sync and the stop of the Action and read back `disabled` and `inactive` or
  `failed`, and only behind those reads write `left`. Its `end` line stands: the Rollback is complete. Where its
  Evidence still owes the `opened, TableId` line of the run that it started, read that line now, as the Rollback
  states. A Rollback whose start exited above 0 and that wrote no `end` line is not taken again: give no start. Its hold
  ends by the recorded answer of `{escalation_store}` for that start and by nothing else, with one of two `end` lines.
  This run writes it under its own name or, where this run cannot be reached, whoever `{escalation_store}` decides on
  with `{oncall}`, under the unit's lock. `returned` asks that the answer takes a run that began behind the cursor taken
  ahead of the start for the start that the `hold` line calls for, and that the line `opened, TableId` of that run names
  the recorded `TableId` and stands in the Evidence. Directly ahead of it make the Rollback's reads again from its
  condition, and give no second start: `describe-table` still shows the recorded `TableId`, this run's hold stands
  alone, no refusal of the unit stands, and a listing of the Action's form shows no job of the unit. Only behind them
  give the `hold` line's boot setting back, as the Rollback does, and write the line. In every other case, also where
  one of those reads fails, the line is `left`. It asks for no `opened, TableId` line, so it holds as well where the run
  that the answer takes ended ahead of opening the table: the recorded answer, a listing that shows no job of the unit,
  and a read of `disabled`, behind the Action's disable and its sync if needed, and of `inactive` or `failed` are
  enough. The return stays due, left over the jobs and stops that the Evidence records. What becomes of a run that goes
  on is a line of that answer: without it nobody stops the run here. While the run goes on or a job is listed, and until
  those reads were made and the line stands written, the hold stands.
  A unit that reads `enabled` or runs under a hold with a `held` line can show a Rollback that was cut: a reader that is
  not that run changes nothing and escalates to `{escalation_store}`, which with `{oncall}` decides who ends the hold of
  a run that cannot be reached. Neither decides on a hold whose `<run>` opens with `to:`: the guide gives that hold no
  end, and its own run alone goes on under that word. Under a takeover's hold a
  unit that reads `enabled` or runs shows a start that read no hold, on a zone that the named host may
  run: the reader changes nothing and escalates to `{escalation_owner}` with the file and both words. The service manager reads neither the lock nor the file, so neither stops a boot or an
  automatic restart.
- **Rollback or roll-forward:** before a planned restore, and for a zone taken out of service, while
  `describe-table` still shows the `TableId` this step recorded, the rollback ends this run's hold on each unit, under the unit's lock, taken and kept as the
  Action's rule states. Cut a torn tail and read the holds. One of four cases holds for the unit, and the
  rollback changes the unit in the last alone. This run's `end` line stands: the rollback is complete. No
  `hold` line of this run stands: the run made no act on the unit, and there is nothing to return. In both,
  enable nothing, start nothing and write no line. This run's own hold stands and a hold of another run stands beside it: the rollback enables nothing and
  starts nothing, and writes this run's `end` line with `left` and both values read: the rollback that ends
  the last hold returns the unit, and under a takeover's hold none does, since the guide gives that
  hold no end. This run's own hold stands alone: return the unit to the state of the latest
  `hold` line that carries one, the unit's own state ahead of the holds. Ahead of the enable and the start,
  follow the table check of
  [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) for each run of step R1 with an
  outstanding return for this unit on this host, as RB-control-plane step 3's Action defines it. Use the locked file,
  R1's evidence and step 3's evidence, including the records of checked starts. Require each outstanding run's reply
  to show its recorded `TableId` before the enable and the start. Omit the check for earlier runs only when those
  records account for them and show no outstanding return. This rollback still requires `describe-table` to show the
  `TableId` it recorded.
  Ahead of either act, the enable as well as the start, read each refusal of this unit that stands: each return that
  another run of this step refused for an exit, for an outcome that its reads could not establish or for a unit that it
  could not show stopped, or left over the jobs and stops that it recorded; and, in the evidence of RB-control-plane
  step 3, a stop by that step's Deviation with no later start by `{escalation_owner}`. While one stands, and until that
  evidence was read, make neither act, whatever this run's own line and reads allow, and take the return as one that is
  refused for the same reason. A refusal of another run ends as that step's start rule states for it, and this one
  ends with it. The stop by the Deviation ends with the start that `{escalation_owner}` gives: escalate to that contact
  too. Decide the return from the table, jobs, state and exit records before either act. If the
  table check refuses, or if a start owed by the saved state is refused for an exit, an unread outcome or a unit not
  shown stopped, enable nothing and start nothing. Under this run's written hold, confirm `disabled`, using the
  Action's disable, sync and read-back if needed. Refer a table refusal as step 3 states and a refused stop outcome to
  `{escalation_store}`. Record the prior setting, the reason, the escalation and both actual words with `left` when
  neither return act was made, or each that was made is undone and both stand in the Evidence. If disablement or the end
  is not established, keep the hold and escalate; do not claim
  an unread state. A deliberately inactive unit's return to its known boot setting is not a refused start, and it is
  made only where none of the refusals above stands. For an
  allowed return restore the saved setting as follows. A unit that line reads `enabled`:
  `sudo systemctl enable kestrike-reconciler`, `sync -f /etc/systemd/system`, and
  `systemctl is-enabled kestrike-reconciler` prints `enabled`. Where the `enable` or its `sync` fails, or
  `is-enabled` prints another word, start nothing and write no `end` line: this run's hold stands, and the
  rollback is made again or escalated to `{escalation_store}` with the failed command and both values read.
  Behind that, a unit that line reads `active`,
  `activating` or `reloading`: `sudo systemctl --job-mode=fail start kestrike-reconciler`, but only if the unit's status
  and journal, or the Evidence's row of a queued start, account for the run or pending start recorded at that line and
  each run that began behind it through this step's later stop or state read, and show that the first stop itself
  ended a run or cancelled a start the unit had pending
  (`Restart=always` leaves the unit `activating` between two runs, and the
  Action writes that word for a start that waited in the queue). If the run at the hold line or any run behind it
  exited 2, 3, 4 or 126, whether it ended by itself or either stop reached it, record the run and exit and leave the
  unit stopped; for 3 take this step's Deviation. A later run ending with exit 0 does not discharge that refusal. If
  the first stop reached a run that then exited 1, record that run and its exit and leave the unit stopped. An exit 1
  that came by itself ahead of that stop is no such refusal: it left a restart pending, and where the stop cancelled
  that restart the start is owed. If the records cannot tell those outcomes apart, leave it stopped,
  record which outcome is unknown and escalate to `{escalation_store}` with the file and each record of step
  R1 that was read. A start that the saved state owes, here or by the case of `deactivating` below, is refused for an
  exit as well where the start rule of [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service)
  issues none behind the unit's last two runs in a row or behind a stop by that step's Deviation: ahead of either act
  make that rule's journal read and read that step's evidence, take a read that was not made or does not count as an
  outcome that the reads cannot establish, and escalate the refusal to `{escalation_owner}` too.
  One unit has no ending to read: one that never ran, whose first start waited in the queue until the first stop
  cancelled it. Its journal read stands as made only where all of this is shown. The Evidence holds the row of that
  queued start, and its record of the first stop shows that the stop cancelled it. `{host_change_record}`, read as
  [the rule for the zone's first file](README.md#the-zones-first-file) reads it, names no start of the unit.
  `journalctl _PID=1 UNIT=kestrike-reconciler.service --no-pager -o short-iso-precise; echo "journal=$?"` prints
  `journal=0`, no `Hint:` line, no `Started` line and no ending. The journal did not turn since the unit file was laid:
  the service manager's oldest record, which `journalctl _PID=1 --no-pager -o short-iso-precise | sed -n 1p` prints, is
  older than the time that the deployment's record gives for that file. Step 3's evidence was read and holds no stop by
  its Deviation. Every other check of this field still goes ahead of the start. Where one of these is not shown, the start
  is refused as above, and the unit's first start is `{escalation_owner}`'s to give.
  Behind an issued start,
  `systemctl is-active kestrike-reconciler` prints `active` while that run goes on and prints no `InvocationID`: take
  that from `systemctl show -p ActiveState -p InvocationID kestrike-reconciler` at once. A start that exits above 0 with
  an error that reads `is destructive` met a job, as a stop, that somebody queued behind the reads: it was not made and
  counts as none issued. Give no second one. Undo the enable by the Action's disable, its sync and its read-back, and
  write the enable and its undoing into the Evidence, each with its time. Behind that record write
  `left` only behind a read of `disabled` and of `inactive` or `failed`, and escalate to `{escalation_store}` with the
  unit's jobs: this return is left over the jobs and stops that it recorded.
  A start that exits above 0 with another error is not shown made. Behind it, whatever the unit reads, make the same
  disable, sync and read-back of `disabled` with the same record, and record that the boot setting of the `hold` line is
  owed until the answer of `{escalation_store}` comes. Where one of the three fails, the escalation says that a boot can
  start the unit. To tell whether a run began, read `systemctl show -p ActiveState -p InvocationID kestrike-reconciler`
  directly ahead of each start of this rollback and again behind it. Another `InvocationID` behind it shows that a run
  began, and not that this start made it: the start does not count as issued, and that reply earns no `returned`. Leave
  that run running, and name it in the record with its `InvocationID`. Give no second start and write no `end` line, so
  that this run's hold stands, and hand the unit's jobs to `{escalation_store}` with the error and both replies. Retry
  or reconcile states how that hold ends.
  A unit that line reads
  `inactive`, `failed` or
  `deactivating` gets no start, unless the line reads `deactivating` and the jobs that its run recorded ahead
  of the first stop showed a listed `start` or `restart` job for that unit. On that showing, use that run's
  state and jobs reads, the unit's status and its journal. If the run stopping at the listing or a run that started
  behind it exited 2, 3, 4 or 126, whether before a stop or after it reached the run, record the run and its exit and
  leave the unit stopped; for 3 take this step's Deviation. If the first stop reached a run that then exited 1, also
  record the run and its exit and leave the unit stopped. A run that ended by itself with a restart-eligible exit
  ahead of that stop is not an exit refusal on that account. It bars the return all the same where it started behind
  the listing: leave the unit stopped, record that run and its exit with the jobs and the stops, and escalate to
  `{escalation_store}`, which weighs whether a service that ends again and again is brought back.
  Use the jobs, state and journal to establish what the
  first stop actually ended or cancelled; an eligible exit does not establish the listed job's outcome. If the unit is
  not shown stopped, give no start and take the Deviation. If the reads cannot account for the listed job, the
  exit of the run that was stopping at the listing and every run started behind the listing, leave the unit
  stopped, record which outcome is unknown and escalate to `{escalation_store}` with the file and each
  record of step R1 that was read. Only where none of those refusals applies and the records show that the first stop
  ended a run started after the listing, that the listed job was not replaced before a run began, and that no later
  stop ended such a run, and that no such run ended by itself before the stop, return the unit as for a line that reads
  `activating`, with one difference: this rollback gives the unit no start, as on `inactive` or `failed`. A unit that
  read `deactivating` can be one that a responder meant to stay stopped. Enable nothing, confirm `disabled`, write
  `left`, record what showed the return and the boot setting of that line, and refer the unit with that setting to
  RB-control-plane step 3 by the referral that this field states for a refused return: that step counts this run in its
  table check, decides by the exit whether to start, and gives the setting and the start back together behind its
  checks, as its start rule has it for a deferred setting. A refusal there is recorded as a refusal and not as a return.
  The return stays due behind that referral: it is outstanding for each later run of this step and for RB-control-plane
  step 3, until that step records a checked start for this run or names the refusal, behind which it counts there as a
  refused return.
  If the listed job was replaced before
  a run began, the first stop merely cancelled a pending restart, or a later stop ended a run started after the
  listing, leave the unit stopped, record the jobs and stops, and escalate to `{escalation_store}`. Cancelling a job
  is not ending a run. For the unit's own
  return, `Restart=always`, the 75-second wait and the exception for exits 2, 3, 4 and 126 do not tell the
  responder what jobs the list shows in the stop phase or during the wait. If the `deactivating` unit's list
  showed no such job or could not be read, a return is not shown; on that record, as on `inactive` or
  `failed`, the rollback gives no start even where a stop of this step
  ended a run that started behind the line. A unit that line reads `unknown` gets neither act: escalate to
  `{escalation_store}` with the file. For a return this rollback refuses because of an exit, an outcome the reads
  cannot establish, or a unit not shown stopped, `{oncall}` escalates now to `{escalation_store}` with the file, the
  run and its exit or what could not be read, and the unit's state as read. After the written `end` and release of the
  lock, if a locked read shows the file free of holds and the unit whose return was refused is shown stopped with an
  identified exit, refer it by that exit, with any earlier exit that refused the return, to
  [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service). That step decides whether to start.
  A unit returned to its intended inactive state does not take this referral. Behind the last act on the unit, read
  the file once more: each line is
  appended under the lock, so it holds the lines this run read and no other. A `hold` line that it holds
  beside them was written by a run that took no lock: undo this run's enable and start, with the disable, its
  sync and the stop of the Action, write `left`, and escalate to `{escalation_store}` with the file. Write
  that `left` only behind a read of `disabled` and of `inactive` or `failed`; where the undo fails, write no
  `end` line and escalate with the values read, and the rollback ends there for that unit. Where the file
  holds the lines this run read and no other, write
  this run's `end` line with both values read: `returned` where the unit reads the boot setting of that
  `hold` line and each start that line called for was issued, and `left` where the rollback made neither
  act, or undid each that it made, both in the Evidence. The `end` line is written behind its `written` alone: a try
  that printed
  `taken out` leaves the hold standing for every reader, and the run reads the holds again under the lock
  ahead of its next try. Then release the lock. `returned` states the boot setting and an issued start: an `active` reading
  shows the unit's state at that read alone, and neither shows the table that the run opened. So behind an issued start,
  ahead of the `end` line, write into the Evidence that the start was sent, with the time and the journal's cursor read
  ahead of it, and that the run's `opened, TableId` line is owed. Write there that the return is done only once that
  line was read and names the recorded `TableId`. Until then the return is outstanding for each later run of this step
  and for RB-control-plane step 3, whatever the `end` line reads. Where the start was issued and `is-active` prints
  another word than `active`, write the `end` line with the values read all the same, release the lock, and take the
  unit to [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) by its exit status,
  since that step repairs nothing under a standing hold. The enable and the start stand ahead of the `end`
  line, and a cut between them leaves this run's hold over a unit that reads `enabled` or runs, which a boot
  inside the cut starts. That side of a cut keeps the record: the file names the run that owes the return and
  the state to return to, each start and each repair that reads the holds waits, a run of this Action
  disables and stops the unit again, and Retry or reconcile ends the cut. What such a boot starts is the
  unit this rollback was returning, under the one hold that stood, on the table this step recorded. An `end`
  line ahead of the enable would leave a cut with no hold over a unit that reads `disabled` and inactive,
  which the next run of this step would record as the unit's own state, with no line that owes the return.
  No hold in the file admits a restore: the Action's read of both values immediately ahead of what follows
  this step does. On a detected entry there is no rollback: the name points at the table after the event, and the unit stays
  stopped.
  For a checked start, join each skipped run's table reply to this unit and host, the subsequent start time and that
  start's `status_schema=` or first status line in the Rollback evidence. Join to them the `opened, TableId` line of
  the run that the start began: the Action of
  [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) ties that line to the start and says
  who hears of one that is missing, unread or of another `TableId`, and the return then stays outstanding. The
  rollback's start runs the file that the
  unit's `ExecStart=` names as it stands on disk and waits for no
  reader check: the status reader entry of
  [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
  gates an install and holds no start. Behind the start, take the entry's running-file record, as that entry
  states. A run that this rollback starts prints `status_schema=<n>` ahead of the status line of the first tick whose
  sealed status it published, so the journal shows at that line that the run opened the table and published a
  sealed status.
- **Evidence:** each unit's state before the stop, `systemctl status kestrike-reconciler`, the journal's last status line, the start time of each
  run the journal shows admitted on `{store_table}`, and the three fields with their read time. Take the
  status ahead of the disable, which drops the exit status and the `InvocationID` of a stopped unit. A
  `configuration file: ...` line among the journal lines that the status prints goes into the record only
  as [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) lets a record carry
  it. For every unit, the words of `is-enabled` and `is-active` and the rows of `list-jobs` read under the
  lock ahead of the run's `hold` line, with their read time, whether the rows showed a listed `start` or
  `restart` job and, where the jobs could not be read, that in place of an empty list; the first stop's time, exit and
  identified run or replaced job, or what could not be identified; for each unit found started at the Action's later
  read, the time of its second stop and the exit status of the stop command, with the
  timed state read or its failure behind a failed second stop;
  beside that read, the word that `systemctl is-enabled kestrike-reconciler` prints behind the same stop, with its time;
  for each start that the Rollback made or refused under the table check, each run that was checked and
  its recorded `TableId` or what could not be identified, and for each `describe-table` attempt the time
  and the returned `Table.TableId` or why none was read; for each start that the Rollback made under it, the
  `InvocationID` of the run that it began, with that run's `Started` line and its `opened, TableId` line, or why one of
  them was not read; ahead of the `end` line, for each start that the Rollback sent, the words that it was sent, with
  the time and the cursor read ahead of it, and what is still owed; for each enable that the Rollback undid, the enable
  and its undoing, each with its time and its exits, ahead of the `left`; for a start that exited above 0, its error,
  the unit's jobs, both replies, the disable behind it with its sync and its read-back, the boot setting that is owed,
  the run that was left running, and the answer that ended the hold with the reads made ahead of the `end` line; for a
  unit that never ran, each of the reads that showed it; the lines that each read of a torn tail printed, with the time
  of their copy to `{escalation_store}`. For each refused return, the saved boot setting, why it was withheld, the
  actual boot setting and state or failed reads, and the referral for that unit. The same for a return that was shown
  and referred with no start. A copy of each host's `{hold_file}` behind each line this run wrote, with each `Removed`
  line, the exit of each `sync`, the reads of the start paths and the listing of the host's processes, and each
  escalation. The file on the host is the record that gates: a reader with no shell
  on that host reads the copy and takes a hold as standing until the copy carries its `end` line.

### Step R2: Stop every owner and standby process that opened the table name

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step R1, `{approver}`, not the requester, agrees, and one of these observations holds:
  - a planned restore must reuse the name `{store_table}`: this step comes before the rebind;
  - a client whose configuration names `{store_table}` withdrew under `Namespace`;
  - the `CreationDateTime` of step R1 is later than the start of a process that opened the name: a reconciler run
    the journal shows admitted on `{store_table}`, or an owner or standby process (`TBD - BLOCKS EXECUTION`: no
    host report ships). The two times come from two clocks; a difference too small to order shows nothing;
  - two clients that keep separate watermark files each withdrew under `Regression` or `Checkpoint`, so the store
    reads below two independent floors. Reading a host's alarm: `TBD - BLOCKS EXECUTION` on this tree.

  A `RestoreSummary` goes into the escalation as evidence and meets no precondition: it stays on a table that a
  restore made, whenever that was. A restore to a new table name skips this step.
- **Target proof:** the list of owner and standby processes to stop, each with its host, incarnation and start
  time. Before a planned reuse, and where the table went back in place: every one that has the name open. Where a
  rebind is shown: those that started before `CreationDateTime`. DynamoDB binds a table name when it creates the
  table under it, so that time is the time of the rebind, and a process that started later opened the new table.
  `TBD - BLOCKS EXECUTION` (no owner process, host agent or host report ships on this tree; see
  [RB-activation](RB-activation.md)).
- **Action:** stop each listed process and hold it stopped until the reopen step: `TBD - BLOCKS EXECUTION`. The
  change that ships the owner process and its supervisor names the command, the order of standbys and owners, the
  hold that keeps the supervisor from running a stopped incarnation again, and the wait after the last stop that
  covers a write still in flight, whose outcome is unknown (`Outcome::Unknown`, `storage/store/contract.rs`). For
  a planned reuse, bind the name only after that wait. It is two minutes at the least. The kernel of
  a stopped process goes on sending what the process had written to its connection, so a small write that a broken
  path held back can arrive once the path is whole, and the restored table takes it where the record's version
  still matches. With `net.ipv4.tcp_orphan_retries` at 0, its default, Linux 6.12 repeats such bytes for 102
  seconds at the most (`tcp_write_timeout` in its `net/ipv4/tcp_timer.c`); a trial saw them arrive 55 seconds after
  the SIGKILL of their writer. No figure here bounds the time between the store's receipt of a request and its
  effect. A restore to a new table name needs no such wait.
- **Expected invariant:** from the last stop on, no listed process runs. After a rebind, a process started later
  opens the restored table's `TableId` and withdraws under `Namespace` at its first shard-record read. After a
  table went back in place a later process opens the same `TableId`, so there the hold is the only closure. This
  step starts no process: every start belongs to the reopen step.
- **Timeout:** fixed with the stop command: `TBD - BLOCKS EXECUTION`.
- **Deviation:** a listed process still runs, or the list cannot be shown complete: do not bind the name. Where the
  name is already rebound, escalate at once to `{escalation_store}` and `{escalation_owner}` with the processes
  that still run.
- **Retry or reconcile:** read the list again, then repeat the stop for a process that still runs.
- **Rollback or roll-forward:** none. The stopped owners serve nothing until the reopen step. A write that a
  listed process committed between the store's change and its stop stays on the table. An owner that stops,
  hands over or restarts, planned or not, drops every INVALIDATE it still holds, up to 4,096, with no page write
  and no reply (`Owner::drain` and `Owner::close` in `net/owner.rs`); the hosted client sends each INVALIDATE
  once, so each of those purges ends without an answer and its service submits it again.
- **Evidence:** the approver, the observation that met the precondition, the list, each stop's time and, for a
  planned reuse, the time of the rebind.

### Step R3: State whether the fleet is closed, and escalate

- **Effect:** READ-ONLY
- **Precondition:** step R1, or a `withdrawn-regression` page from the store guide when step R1's precondition
  is not met. The page licenses neither a stop nor a write.
- **Target proof:** one of three, named in the escalation; each closed statement also needs step R1's evidence
  that every reconciler whose configuration names the table is stopped under a standing hold of that step,
  read back at its later read, with no case of that step's Deviation open for it:
  - closed, never rebound: step R1 ran before a planned restore to a new table name, and `describe-table` still
    shows the `TableId` it recorded;
  - closed, stopped: step R2's evidence that every listed process is stopped;
  - not shown closed: every other case, a step R2 that stopped at `TBD - BLOCKS EXECUTION` and one client's
    `Regression` or `Checkpoint` with none of step R2's observations included. A `withdrawn-regression` page
    alone is such a case: it shows a withdrawn tenure, but establishes neither a withdrawn client nor any of
    step R2's observations. An `entries.watermark` that reads `unavailable` does not show whether the client
    withdrew or stayed admitted. A `TableId` that step R1 read after the event shows nothing about a rebind.
- **Action:** escalate to `{escalation_store}` and `{escalation_owner}` with that statement and the alarms. Send
  step R1's fields and the run start times if step R1 ran, and the store guide's step G1 evidence for a
  `withdrawn-regression` page. For "not shown closed", say that a process that opened the name reads and writes
  every record it holds no mark above, a takeover compare-and-swap included. Where the store changed before step
  R2's last stop, read each shard record's `ver` after that stop
  ([reading a store record](README.md#reading-a-store-record)) and send it with the escalation. Reopen the fleet on
  the restored table: `TBD - BLOCKS EXECUTION` (no reopen step is defined).
  Whoever writes that step puts the raise of [Store restore](#store-restore) ahead of the first attach of
  a volume and holds two things more in it. The restored table cannot show the highest generation that was ever
  issued to a shard, so the step takes that number from another source or takes a jump that surely passes it. And
  it shows that no volume was attached since the restore.
- **Expected invariant:** by the statement. Under either closed statement, no reconciler runs on the table and no
  process that opened `{store_table}` before the restore runs on the restored table, so no host takes a tenure on
  it. Under "not shown closed", nothing is claimed of the fleet: the escalation holds that statement and the
  alarms and, for a `withdrawn-regression` page, the store guide's step G1 evidence; if step R1 ran, it names
  each reconciler and each process that is not shown stopped.
- **Timeout:** none.
- **Deviation:** none; an unclear case is "not shown closed".
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record, the table ids read and the `ver` values read.

### A lost watermark file

A state directory that ran before and lost its `watermark` has lost the floor the client checks reads against. A
copy older than the last raise lowers the floor to the copy's marks, and the client then accepts a store that went
back to any version at or above them ([the reconciler guide](../../agents/reconciler.md#state-directory)).
A `watermark` that the service refuses with exit 4 and
``state directory <path>: the file `watermark`: format version <found>, this build reads versions 2 and 3; run the binary that wrote it; the file stands as it was written``
is not shown lost or damaged by that line, which rests on the file's first 64 bytes alone, and it licenses no
step W1: run the build that wrote the file, which reads it or names its damage, and restore nothing over it.
A `watermark` beside an entry at `watermark.displaced`, which the service refuses with exit 4 and a line that
opens `the displaced name "watermark.displaced" holds an entry, and this write changed nothing`, is not shown
lost or replaced by that line, and the line licenses no step W1:
[RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) holds that exit, reads the
marks of both files with `kestrike-reconciler marks` and moves neither.
A `watermark` that a mount covers is not shown lost by that alone: the service exits 4 with
`the file watermark stands on another mount (mount ID <m>) than its directory (mount ID <n>)`, or 3 with `Log`
where the cover lands during a
run, and [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) holds both exits
and the reading of the line's two numbers. A
bind of the `watermark` at its own name keeps the file's device and inode, so it passes a raise that writes in
place. A raise that writes the whole file is refused, since the rename of the new file over the bound name fails
with `EBUSY` and the store client withdraws under `Log` (exit 3), and the next open of the file is refused with
exit 4. The
cover alone licenses no step W1 and does not show that the entry beneath the mount holds every raise; step W1
keeps its own precondition and approvals.

### Step W1: Restore the watermark file

- **Effect:** IRREVERSIBLE once the service runs over the copy, TWO-PERSON-REQUIRED
- **Precondition:** the unit is stopped; `{state_dir}` ran before and holds no `watermark`, or holds one the service
  did not last write; `{approver}` agrees.
- **Target proof:** the copy's source and time against the journal's last stop line; the check that the copy holds
  every raise the service made: `TBD - BLOCKS EXECUTION`.
- **Action:** `TBD - BLOCKS EXECUTION` until that check exists. Never run `init` over a directory that ran before.
- **Expected invariant:** the restored file holds every mark the service raised.
- **Timeout:** none.
- **Deviation:** no copy is known to hold every raise: keep the service stopped and escalate to
  `{escalation_store}`. The unit runs and another writer wrote over its `watermark`, as a copy laid over the
  file at its own length does: stop no unit to meet the Precondition, leave the unit running, start and restart
  nothing, keep the file, run no `init`, lay no copy over it, and escalate to `{escalation_store}`. The running
  service does not notice the write and prints no line on it, and no alarm row fires for it. Its process holds
  every mark in memory and checks each store result against them, and a start takes its floor from the file
  ([the reconciler guide](../../agents/reconciler.md#state-directory)).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none after the service has run over the restored file.
- **Evidence:** the copy's source, time and SHA-256, and both persons.

## A host owner's failed watermark log

`store-regression` with `entries.watermark` `log` (page, from the store guide): the owner's store client could not
make a mark it raised durable in its own watermark log, so it withdrew, and that client stays withdrawn (`record`
in `storage/store/client.rs`, WATERMARK). Every later request of that client returns `withdrawn` at the client. A
result whose mark the log did not record returns `log`, and the store may hold that write. The withdrawal ends
with the incarnation and not with a repair. A completion that shows the client withdrawn ends the tenure
(`client_withdrawn` in `host/duties.rs`): `Rerun::Withdrawn`, except that a view's completion returns the exit
its poll names where it names one (`viewed` in `host/duties.rs`). A rerun ends the process. An exit that parks it
(`Exit::parks` in `host/exit.rs`) holds it until its next role read, which fails on the withdrawn client and
ends the process `Rerun::Records` (`Rerun` in `host/exit.rs`). The next incarnation the supervisor starts opens a
client over the watermark the log then holds, and where the log reloads that client starts admitted
(`Client::open` in `storage/store/client.rs`). After a failed write the log holds each raised mark at its value
from before the raise or at the raised one (`raise` in `storage/store/watermark.rs`), so that watermark can lack
the raise the client did not record. A log can hold a raised mark at neither value where another writer cut or
lengthened its file, or where the file system ended a write call of the raise short and left a slot half written,
as where a limit on the size of a file is lowered behind the log's open. The next start can refuse such a file. A
start that refuses it writes nothing to it (`reload` in `storage/store/watermark.rs`), so a restart meets the same
file again: restart nothing for a log that does not load, and escalate as
[step L2](#step-l2-repair-the-hosts-watermark-log) states. The alarm shows a fault of the host's own log. It shows
no change of the store, so it is no ground for the steps of [a store restore](#store-restore).

### Step L1: Read the withdrawal

- **Effect:** READ-ONLY
- **Precondition:** a host report entry reads `entries.watermark` `log`, or step G1 of the store guide
  `RB-route-store` kept `log` for this host, shard and volume from a matched `store-regression` firing or a report.
  Where the Deviation asks for the last report that held the entry, or the last that read `log`, identify the latest
  such report known from the reads. If it is known from the firing alone, record the matched field and value and the
  referenced writer host, writer boot and sequence; record that the report itself was not read. The match does not
  establish whether a later report also held the entry. Mark the last report as unread if it cannot be identified, and
  mark any entry fields not established by the reads as unread.
  A matched firing opens this step and replaces no read: look for the entry that reads `log` in the report that the
  firing names and in each report that the Action reads, and record that entry with its `entries.tenure`, or that no
  report read showed one.
- **Target proof:** the host, shard and volume of the entry the alarm names.
- **Action:** read `entries.watermark`, `entries.withdrawal` and `entries.serving` of the entry over several
  reports ([reading a host report](README.md#reading-a-host-report)), and the shard record
  ([reading a store record](README.md#reading-a-store-record)): a write the client answered `log` may have
  committed, so the record decides which tenure stands. `kestrike-record 'shard#<shard>'` prints that tenure in
  its `generation:`, `owner:` and `attempts:` lines; record the item's `ver` and its decode. Where the record
  cannot be read or decoded, record the lines its read printed, the `ver:` and `val:` lines among them where the
  decoder refuses the value, record from the fresh reports'
  entries of the shard each tenure with its `entries.serving`, `entries.phase`, `entries.withheld` and
  `entries.refusal`, and mark the record's tenure as not read. With no record
  [the serving check](README.md#the-serving-check) cannot be made, and these entries name no current owner.
- **Expected invariant:** `entries.watermark` reads `log`, the first cause that withdrew the client, on the
  reports of the incarnation that raised the mark, and that client issues no store request. `log` sets no
  `entries.withdrawal`: the duties withdraw the tenure for a regression alone (`client_withdrawn` in
  `host/duties.rs`). The tenure ends on the completion that shows the withdrawal: `Rerun::Withdrawn`, or the
  exit a view's poll names (`viewed` in `host/duties.rs`), which can park the process until its next role read
  ends it `Rerun::Records`. Where a supervisor reruns it and the log reloads, the next incarnation opens an
  admitted client over the log: its entry can read `entries.watermark` `clear`, and its sequence reads the
  records again and can write them.
- **Timeout:** none.
- **Deviation:** `entries.watermark` reads `regression`, `checkpoint` or `namespace`: follow
  [a store restore](#store-restore). Several hosts read `log` in the same window: escalate to
  `{escalation_store}` with the hosts. The entry reads `clear` on a later report: a new incarnation runs over the
  log as it stands, and the alarm's end shows no repair of the log. Record that entry's `entries.tenure` and the
  shard record's `ver`, or the lines its read printed where the record cannot be read or decoded, and escalate
  as step L2 states. A later report holds no entry for the volume: that is unknown, as
  [an entry that a report leaves out](README.md#an-entry-that-a-report-leaves-out) is, since `Agent::seal` in
  `host/agent.rs` can leave out the entry of a process that runs. It does not show that the incarnation ended.
  `store-regression` is quiet on a missing entry, and that end of the alarm shows no repair of the log either.
  Record the last report that held the entry and the shard record's `ver`, or the lines its read printed where
  the record cannot be read or decoded, and escalate as step L2 states. For `store-regression` where G1 recorded
  `log`, if a later entry reads `entries.watermark` `unavailable`, record it as `unavailable` beside the firing with
  the report's writer boot and sequence. Beside `log` and the read that gave it, record that the later read shows no
  repair of the log. Record `entries.tenure` as read and the shard record's `ver` at that read, or the lines its read
  printed if unread or undecoded; escalate as on the `clear` branch. For a held restart keep the following additional
  evidence. A later report's entry for the volume is a held restart's diagnostic entry (`entries.phase` held,
  `entries.ended` `held`):
  that entry reads `entries.watermark` unavailable at every check, so the watermark is
  unread, and neither that reading nor a quiet `store-regression` shows a repair of the log. Where its
  `entries.recovery.store` reads `log` at check `bump`, the store can hold that bump, and the shard record can
  then stand one attempt above this step's first reading. Record that entry's `entries.recovery.check`,
  `entries.recovery.store` and `entries.tenure`, the last report that read `log` and the shard record's `ver`,
  or the lines its read printed where the record cannot be read or decoded, and escalate as step L2 states.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the entry's fields, and the shard record's decode with its `ver`, or, where the record cannot be
  read or decoded, the lines its read printed, the `ver:` and `val:` lines among them where the commands
  printed them, with the tenure marked not read.

### Step L2: Repair the host's watermark log

- **Effect:** `TBD - BLOCKS EXECUTION`
- **Precondition:** step L1.
- **Target proof:** the host and its watermark log.
- **Action:** `TBD - BLOCKS EXECUTION`: no owner process or supervisor ships on this tree, and no command repairs
  a host's watermark log. Where a supervisor runs, it starts the next incarnation, whose client opens over the
  log as it stands where the log reloads, with no repair (`Rerun::Withdrawn` in `host/exit.rs`). Escalate to
  `{escalation_store}` with step L1's evidence.
  Never delete or reset the log: a log older than the client's last raise lowers the floor its reads are checked
  against ([a lost watermark file](#a-lost-watermark-file)).
- **Expected invariant:** the log holds every mark the client raised. Until the repair shows that, a rerun opens
  a client where the log reloads, over a log that can lack the raise the failed write did not record.
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record.

## A store call lost on the reconciler host's own path

### Step H1: Read the host's resolver, clock and peer

- **Effect:** READ-ONLY
- **Precondition:** step 1 read, in a line of the unit, a `step` of `lookup` with a `kind` other than
  `WouldBlock`, or a cause of the TLS handshake:
  `unknown-issuer`, `expired`, `not-valid-yet`, `not-valid-for-name`, `bad-certificate` or `alert-<code>` (`Step` in
  `crates/kestrike-aws/src/wire.rs`).
- **Target proof:** the unit and `{reconciler_host}`; the line's `action`, `step` and `kind`.
- **Action:** on `{reconciler_host}`, beside step 1's two reads, by the line's `step`:
  - `lookup`: read which name servers the host asks, `cat /etc/resolv.conf`.
  - `expired` or `not-valid-yet`: read the host's clock, `date -u`, against a trusted source. The service
    holds a certificate's dates to the host's wall clock, so a host whose clock is wrong reads a sound
    certificate so: `not-valid-yet` under a clock that runs behind. A clock that runs ahead of the
    credentials' `Expiration` ends the call at its credential read, with `stage: Credentials` and
    `kind: InvalidData`, and this step is not reached.
  - Every cause of the handshake: read what the peer presents whole, in one connection. Run step 1's
    second read with `-showcerts` added to its `openssl s_client`, keep that command's standard output, and
    give the same output to the `openssl x509` with `-dates -ext subjectAltName` added, with `endpoint` set
    as that read's block sets it:
    `out="$(timeout 10 openssl s_client -connect "$endpoint:443" -servername "$endpoint" -showcerts </dev/null 2>/dev/null)"; printf '%s\n' "$out"; printf '%s\n' "$out" | openssl x509 -noout -issuer -subject -dates -ext subjectAltName`.
    The kept output holds the chain as the peer presented it, under `Certificate chain` each certificate
    with its subject (`s:`), its issuer (`i:`) and its own bytes, and the result of the check, the line
    `Verify return code: <n> (<text>)`. That result is `openssl`'s, against the trust store of the host:
    record beside it the directory that `openssl version -d` prints and the values of `SSL_CERT_FILE` and
    `SSL_CERT_DIR` in that shell. The service reads no trust store of the host and holds the chain to the
    public authorities compiled into it, so a result of `0 (ok)` shows no chain that the service accepts.
    The `openssl x509` prints the dates and the names of the chain's first certificate, the peer's own.
    `not-valid-for-name`: the certificate names another host than the endpoint.
    `bad-certificate`: it fails another check. `alert-<code>`: the peer ended the handshake with the fatal
    alert of that code in the TLS alert registry; 40, `handshake_failure`, is a peer that accepted no set of
    the parameters the service offered, as one that shares no cipher suite with it.

  Each read is made after the lost call, with a lookup and a connection of its own: it shows what the host
  and the peer answer now. Escalate to `{escalation_network}` with the line and the reads, or to
  `{escalation_owner}` where the host's clock reads wrong.
- **Expected invariant:** the reads change nothing on the host, and the unit goes on as step 1 read it.
- **Timeout:** 10 s for the read of the peer's certificate.
- **Deviation:** a read's command is absent on the host, fails or reaches its 10 s: record that result as the
  read's, and escalate with the line and the reads that were made.
- **Retry or reconcile:** each read may repeat.
- **Rollback or roll-forward:** none.
- **Evidence:** the line that names the `step`, and each read's command, output and time; for a cause of
  the handshake, the chain as presented, the check's result and the trust store that gave it.
