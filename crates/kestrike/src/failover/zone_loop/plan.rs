//! [`plan`] turns one observation into a [`Plan`] for the survey.
//!
//! - ADVISORY: enrollment steps carry the `Target` of the observed shard record. A release names its shard, and
//!   `Reconciler::release` reads the census, then the shard record, then the active volume's record, and drops the
//!   entry only when `Census::released` returns `Some(next)`.
//!   The census must list the same entry the plan judged and the release step carries.
//! - UNKNOWN-BLOCKS: `Zone::choose` considers only `Live` candidates whose host differs from `record.owner`. A
//!   standby need whose owner reads other than live gives `OwnerNotReady`, and a named standby or slot incumbent that
//!   reads unknown or in conflict gives `LossUnconfirmed`; both outcomes yield zero planned steps. When the owner reads `Live`,
//!   a named standby whose host reads `Unknown` plans steps in two cases: its shard is in [`Context::silent`]
//!   (QUIET-HOST in `zone_loop::silent`), or a census entry host displaces it ([`displaced`]).
//! - QUORUM-PREMISE: a shard whose owner reads `Lost` while its named standby's possible probers (the hosts outside
//!   the owner's partition, other than the owner and the standby, that do not read `Lost`, or are retired and not
//!   shown down by their evidence apart from the retirement) span fewer than [`QUORUM_MIN`] partitions carries
//!   `Blocker::QuorumUnreachable` (`Zone::quorum_unreachable`) in state `Protected`. The blocker names the condition
//!   and plans no step.
//! - SILENT-STANDBY: a shard in [`Context::silent`] (`zone_loop::silent`), whose owner and named standby read live
//!   while no accepted report shows the standby waiting, is not protected (`Zone::protected`), so its exposure
//!   clock runs, and it needs a standby: its need is [`Need::Standby`], which the owner's live verdict admits, and
//!   never `Need::Fresh`. The silent standby has failed for the shard's census slot (`Zone::slot_failed`) and is no
//!   incumbent and no candidate of that start, so the plan reserves another host that `Zone::choose` accepts, and
//!   the reservation's loss evidence names the silent standby (`Tick::lost` in `zone_loop::actuate`). From that
//!   reservation on the shard is under SLOT-HOST: the silent standby stays named, with its attach, until the entry
//!   host's designation wins the shard record's write. A host whose pair is enrolled on the active volume is a
//!   candidate, and takes the designation, only while its held report holds its own wait entry
//!   (`Zone::waits`). From the volume checks on, the shard's row carries `Blocker::StandbySilent` for as long as the
//!   standby reads silent, or `Blocker::ForeignVolume` where the active volume's record names another shard, and reads
//!   `StandbySilent` where no host holds or takes the census slot
//!   (`ShardPlan::name_silent`). The rule ends no attach.
//! - HELD-RESTART: a shard whose owner's live report holds a held restart's diagnostic entry at the record's tenure or
//!   one attempt below it (`ShardRecords::held`) carries `Blocker::RestartHeld` as its host-side blocker, ahead of the
//!   owner entry's holds, with QUORUM-PREMISE's blockers first. The match is diagnostic evidence only: it inhibits no
//!   enrollment, no takeover and no other step, and orders no rerun; `device_hold` reads the entry as no device hold.
//! - ATTACH-EVIDENCE: host evidence and the active volume's record determine standby need. For a `Shared` record,
//!   `Zone::protected` requires a live attach between the named standby and the active volume with its pair enrolled. A census entry's host with
//!   no live attach whose
//!   own entries admit no new attach of the active volume (`standbys::own_entry_closed`: a retained ended attach, or
//!   a latest detach or force-detach) loses its census slot to another candidate regardless of its host evidence,
//!   while a census host whose entry is gone or absent keeps
//!   its slot and takes a new attach entry. An entry at the record's target whose host holds no attach entry takes
//!   an attach record only while `Zone::opens` admits the host, as `Zone::choose` requires of a new attach; with a
//!   readable listing, the shard reads `NoEligibleHost` when `Zone::vacant` refuses the host.
//! - ONE-CANDIDATE-PER-SLOT: a census slot keeps its host until the shard record names that host owner or
//!   `Zone::slot_failed` returns `true` for it (see ONE-HOST-PER-SLOT in `failover::standbys`): the host reads
//!   `Lost`; ATTACH-EVIDENCE, DRAIN-YIELDS or SILENT-STANDBY moves the slot; the slot's clock passed
//!   `attach_stuck_us` at the host (`zone_loop::slot`), though the host is alive, where an enrolled named standby
//!   fails by that clock under LISTED-STANDBY alone; the host's report counts its attachments and leaves no room for
//!   the attach that the shard record gives it (`outgrown`); the host stands at the unhealthy count while the record
//!   names another standby or none; or its report states a refused check of its local record of the shard.
//!   `plan` emits `Release` for a slot at a stale target when the record names no standby and the slot's host is
//!   the record's owner, reads `Lost`, or meets `standbys::own_entry_closed` on the active volume. A live non-owner
//!   host with no retained `Ended`, `Detach` or `Force` entry keeps such a slot. One host keeps it though it reads
//!   `Lost` or its entry reads ended: the host for which `reconcile::exit_awaits` returns `true`
//!   (HOLD-UNDER-NAMED-SHARD), and behind the gone mark while `Zone::relists` returns `true` for it.
//! - DRAIN-YIELDS: the plan gives a draining host no new standby role. `Zone::choose` passes an active host, or the
//!   draining named standby as the fixed host, which keeps its role and its census entry while it holds a live
//!   attach. A census slot's host that the directory drains or retires and the record names neither owner nor
//!   standby takes no attach record, attach request or designation: `Zone::ends` ends its live attach, and the slot
//!   moves once the end is recorded. Where the host holds no live attach, or one `end_ready` refuses (an entry that
//!   binds no instance, or a recorded pair under a key other than the entry's that is no spent key), it has failed
//!   for its slot (`drained`, `Zone::slot_failed`) as a host read `Lost` has: the slot holds no in-flight unit, the
//!   plan reserves it for another host, or under SLOT-HOST for the live named standby alone, and the attach stays
//!   live with no end from this rule. An unenrolled attach that binds no instance takes its end once it is stuck,
//!   with the instance the directory lists for its host bound to it, where the end has that instance to bind
//!   (`Zone::ends`).
//! - DEVICE-HOLD: `Zone::choose` excludes a host whose report shows a device-failure hold on the shard's active
//!   volume. A census slot at the record's target that names such a host keeps its in-flight unit until the slot's
//!   clock passes `attach_stuck_us` and the slot leaves the host (ONE-CANDIDATE-PER-SLOT), and `Zone::enroll`
//!   withholds the step for that census slot meanwhile. Under SLOT-HOST, such a host with no live attach that
//!   displaces a live named standby holds no in-flight unit while the hold stands.
//!   `Zone::crowded` defers the capacity end while the current entry host reports a device-failure hold on the
//!   shard's active volume.
//!   `holds_at_device` classifies a reported entry for this rule and for DEVICE-HOLD-GUARD.
//! - DEPOSED-WAITS: `Zone::choose` excludes a host while its last accepted report shows a serving machine that
//!   stands on the shard's active volume (`Zone::unwithdrawn`). `Zone::unwithdrawn` also applies to hosts named
//!   by a census entry or the record's standby field.
//! - HOST-SHARE: `Zone::admit` takes new starts in queue order and checks each host's limits and attachment
//!   headroom against the census plus the reservations it admitted before. A host's displaced designations and the
//!   tick's unread shards count toward its `standbys_per_host_max` for a reservation that raises the sum of its
//!   entries and displaced designations. A designation is displaced while its shard's census entry names another
//!   host and the named standby holds a live attach of the active volume: while it does not read `Lost`, that standby
//!   alone takes the entry once the entry's host has failed (`Zone::incumbent`), so the count keeps it the place. A
//!   named standby with no live attach there, its entry ended, detached, gone or absent, takes no reclaim: behind a
//!   failed entry host its shard's start is open to every candidate, so its designation holds no place, and a
//!   reservation of the entry for it counts as any new entry does. A reservation of the host's own entry at a new
//!   target and a reclaim, the reservation of a displaced designation's entry for its standby, keep that sum and are
//!   held to its entries alone, and a reservation that turns the host's designation into its census entry counts
//!   once toward each limit.
//! - DIRECTORY-SCOPE: only directory-listed shards contribute to `inflight`. A census entry of any other shard
//!   counts toward `Roles::named` for the host it names. The survey reads the records of listed shards alone, so
//!   the store judges such an entry: each tick that plans steps gives one of them a `Release` that carries the
//!   entry as the census holds it, and `Reconciler::release` drops it for a `Shared` shard where `Census::released` does
//!   (CENSUS-COVERS in `failover::standbys`). The census keeps the entry while the shard's record names a standby
//!   or holds the entry's `(g, owner, E)`, or while the entry's host, another host than the owner, holds a live
//!   attach of the active volume and does not read `Lost`, or `reconcile::exit_awaits` returns `true` for that host.
//!   A census holds one entry per shard, so the kept entries
//!   number at most the shards the directory leaves out. The entries take turns in shard order by the survey's
//!   tick number, so every entry gets its turn whichever entries the census keeps. `ZoneLoop::actuate` runs the
//!   release after the steps of the listed shards and after RETIRE-DISPLACED, on a write they leave (ONE-ATTEMPT
//!   in `zone_loop::actuate`), so a tick charges at most one write for these entries and none that a listed shard
//!   or a displaced volume's retirement can use. The places FRESH-FIRST counts as freeable are those of listed
//!   shards.
//! - UNITS: [`Plan::inflight`] counts at most `enroll_inflight_max` units, each the census slot of one listed
//!   shard, and a slot takes a unit in two ways only: by its reservation, which `Zone::admit` admits under the
//!   limit, and by asking. [`Context::units`] names the slots that held a unit behind the loop's last survey that
//!   read a census: those that survey counted and those the loop reserved behind it, each added where its census
//!   write commits (`ZoneLoop::actuate`). A slot whose clauses hold
//!   (`Zone::holds_slot`) keeps its unit where that list names it. Every other such slot asks: a slot that gave
//!   its unit away on an earlier survey, by whichever clause, a slot another writer reserved, and every slot at a
//!   new loop's first survey, whose list is empty; so does a kept slot past the limit. The slots that ask take the
//!   units the kept slots leave, a fresh need first, then by shard, ahead of the tick's new starts. A slot that
//!   finds none free holds no unit, takes no `RecordAttach` and no `Attach`, and asks again on the next survey;
//!   its shard keeps its state with no blocker for the limit. A clause that fails on one survey and holds on a
//!   later one therefore returns no unit by itself. The slot of a shard whose records the survey did not read
//!   keeps the unit the list names for it while its host does not read lost, and asks for none.
//!   [`ShardPlan::unit`] marks the slots a plan counts and the slots that wait. One slot has a step and no unit: a named standby whose live
//!   entry is in the stuck set or past its bound fails its clause, asks for nothing, and keeps its attach step,
//!   so the attach steps a plan holds are at most the limit and one for each such standby. A new loop cannot tell
//!   the slot that gave its unit away from the start that took it and asks both in that order, so a start admitted
//!   ahead of a restart can wait behind the other slot, until that slot enrolls or gives its unit away
//!   `attach_stuck_us` behind the new loop's first request or sighting of it.
//! - FRESH-FIRST: `admit` counts a `Need::Fresh` start of a shard with no census entry as refused when the census
//!   alone stops it: the active volume's health is known, so the start enters the queue; the tick has an in-flight
//!   unit left under `enroll_inflight_max` when the start is judged; and its candidate passes the tick's tally, the
//!   holds and the start window. A fresh need of unknown volume health, or one judged when no in-flight unit is left,
//!   reads `CensusFull` and leaves the count of withheld reservations unchanged. It judges these starts
//!   after the tick's other fresh starts, when the places the tick can free are known: the entries
//!   `Zone::releasing` drops whose shard no fresh start reserved, less the `e` entries above the cap. The first
//!   counted starts, one for each such place, keep that host's role and attachment, their start credit and an
//!   in-flight unit from the later starts of the tick; a counted start past them leaves all three to the later
//!   starts. A tick that counts `n` such starts, finds `e` entries above the cap and plans `r` releases withholds the
//!   reservation of up to `n + e - r` shards, by shard, whose `Need::Standby` start the tick reserves on an entry
//!   that `Zone::releasing` identifies for release. `Census::releases` matches a parsed entry for `record.shard` when
//!   `record.standby` is `None`, `entry.target` differs from `Target::of(record)`, and the entry's host is the
//!   record's owner, reads `Lost`, or meets `standbys::own_entry_closed` on the active volume, and
//!   `reconcile::exit_awaits` and `Zone::relists` return `false` for that host.
//!   Each withheld shard keeps its state, takes `Blocker::CensusFull`, and
//!   takes its release in place of its reservation; ordinary admission admits the fresh need on a later tick. A
//!   `Need::Standby` start whose entry the tick releases reads `CensusFull` the same way when the start window
//!   leaves it unadmitted after a charged start took a new start credit, or the in-flight limit does after a charged
//!   start took its unit: up to one shard for each credit taken, by shard, then the in-flight limit's by shard, and up
//!   to one shard for each charged start in all. A start the in-flight limit leaves unadmitted whose new attach a
//!   hold (HOLDS) or the full start window would stop with a unit free is judged by that hold or window: under the
//!   hold it takes no `CensusFull`, and under the window it counts among the starts the window leaves unadmitted. The
//!   withheld reservation's tally, start credit and in-flight unit stay counted for the rest of the tick. An entry
//!   whose record names a standby stays listed, and a tick that counts no fresh start keeps the order above. The
//!   precedence covers the re-reservations this loop would make on the tick it counts the fresh need; a reservation
//!   already written stays, whoever wrote it. A fresh need that appears after another shard's re-reservation was
//!   written, or whose owner a loop does not yet read lost (a second loop whose view lags, or this loop after a
//!   restart, until its silence window passes), stays refused `CensusFull` while that reservation stands, until an
//!   entry becomes releasable or the cap rises.
//! - SLOT-HOST: the census entry selects the enrollment candidate, and the shard record names the standby authorized
//!   to take over. When the record names an attached standby S that [`displaced`] accepts (S reads `Live`, or
//!   reads `Unknown` on a survey whose silent set holds the shard) and the shard's entry names another host X than
//!   the owner, at the record's generation and owner and at its attempt or an earlier one, the shard needs a standby
//!   and does not read `Protected`. While X is not failed (`Zone::slot_failed`, or an attach of X the plan ends this
//!   tick), the plan resumes X's enrollment: a re-reservation of X at the record's target where the entry holds an
//!   earlier attempt, then attach, enrollment and `Designate` of X over S, each step only while `Zone::choose`
//!   accepts X alone; otherwise the shard carries the blocker `choose` returns, and an entry of X with no live attach
//!   holds no in-flight unit. `Zone::crowded` frees a full volume's reclaimable attach for X only when `choose`
//!   accepts X with a new attach on the freed volume. That end serves a new attach alone, for X as for any other
//!   entry host or candidate: a host whose live attach holds no enrolled pair and reads `Closed::PairCap` gets no
//!   end of another host's attach, and its shard reads `Closed` with that bound until the owner drops an ended
//!   entry's pair or the pair cap rises. Once that host reads lost or its attach ends, the entry goes to a host
//!   `choose` accepts with a live, enrolled attach; no host takes a new attach while the pairs stand at the cap.
//!   Once X is failed, the plan selects S alone for the entry.
//!   A named standby that holds a live attach of the active volume and does not read `Lost` is the one host the
//!   plan reserves behind every entry whose host is the owner or has failed, at any target of the entry and whether
//!   or not its pair is enrolled, as it is with no entry (`Zone::incumbent`): while it reads unknown or in conflict
//!   `Zone::enroll` stops at `LossUnconfirmed` and the entry stays as the census holds it (UNKNOWN-BLOCKS).
//!   S stays named, with its takeover authority, until X's designation wins the shard record's exact-version write.
//!   When `Zone::protected` returns true for a displaced shard, its exposure clock stays closed and the start order
//!   counts it among its owner's shards with a live named standby whose pair is enrolled.
//! - TRANSFER-HOLD: a shard in [`Context::withheld`] gets no reservation, designation or release. Its start is left
//!   out of the queue before `admit`, so it takes no in-flight unit, start credit, host tally or census place from
//!   the tick's other starts, and its entry counts as no place a release frees. Its state stays as `Zone::assess`
//!   gives it.
//! - MOVE-BOUND (`zone_loop::slot`): `Zone::assess` returns `ShardState::NoCandidate` with `Some(Blocker::MoveBound)`
//!   when `need == Need::Standby` and `self.slots.bound(shard)` returns `true`.
//!   For `Need::Standby`, `MoveBound` takes precedence over `OwnerNotReady` when `self.slots.bound(shard)` is true.
//!   When `self.silent(records)` triggers the `Need::Standby` fallback and `self.slots.bound(shard)` is true,
//!   `Zone::assess` returns `MoveBound` before enrollment.
//!   For a standby need, `Zone::choose` sorts a host that `self.slots.owned(shard, host)` marks behind every host
//!   for which `self.slots.owned(shard, host)` returns `false`, regardless of the remaining sort keys.
//!   `Blocker::MoveBound` clears the slot's claim on an in-flight unit.
//! - MOVE-EXCLUDED: only hosts outside a move qualify for new standby, fresh-host or replacement roles. `Zone::choose`
//!   applies this to a host that a census entry fixes as well, and every host counts as moving while
//!   `ZoneLoop::moving` reads `Moves::Unknown` (SERVED in `zone_loop::deploy`). The capacity end follows the
//!   same rule: `Zone::crowded` ends no attach on a full volume for a current entry host under a move.
//! - UNPROVEN-LAST: a new standby, a fresh host and a replacement's host other than the shard's live owner go to a
//!   host with a restart in the deploy gate's flight only where no other host qualifies (`Zone::choose_under`,
//!   `Zone::replacement_host`). A restart stays in the flight from its admission to its verified evidence, and an
//!   abandoned one until it is spent.
//! - REPLACE: one `Replace` per shard that reads `Replacing` or `ReplacementHeld` with no held receipt, in shard
//!   order after the releases. Each unheld receipt of a later generation at an issued or created attempt holds one
//!   of `replacements_inflight_max` units, also when a release puts the count above the limit; an open receipt over
//!   a loss `complete_loss` admits and a new start take a free unit; an open receipt over any other reading gets its
//!   step with no unit, as does an open receipt above `create_attempts_max`, whose step raises its alarm and calls
//!   no provider; and the hold's start or latch takes none. A created receipt whose volume's row of the tick's
//!   listing `Layout::check_listed` refuses (LAYOUT-LISTED in `failover::records`) holds no unit either: it keeps
//!   its step, which raises the refusal, and that step names no host, so it charges no host's tally and the
//!   deploy phase reads no designation from it; `ZoneLoop::replace` takes the attaching host of a recorded attach
//!   from the replacement's record. A listing that failed or holds no row of the volume refuses nothing, and
//!   that receipt keeps its unit. A shard whose active volume's record names another shard holds and takes no unit
//!   and keeps its step, which refuses `ForeignVolume` on every tick (NAME-UNDER-NAMED-SHARD in
//!   `failover::reconcile`), so the unit stays free for the next shard. Any other created replacement's host is the
//!   host of its record's first retained event, whatever that event's kind (`attacher`),
//!   else the live owner with attachment and recovery headroom, else the active, live, reporting host of fewest roles
//!   below `host_roles_max` with that headroom, a standby role a shard record names with no census entry counted, and
//!   one role and one attachment charged to the same tally for each earlier `Reserve` of the plan and for each
//!   host the plan chose for an earlier shard's replacement that holds no retained event. A replacement with no such
//!   event whose shard record names another spare keeps its host and charges that tally nothing: its step raises
//!   `Spare` and writes no attach record (ATTACH-ENTRY in `zone_loop::replace`). The host of the first retained
//!   event of a pending replacement's record, whatever that event's kind, holds a role, while that record reads
//!   short of retired and the host does not own
//!   the shard, and owes one attachment slot where ATTACH-DEBT sets the volume's debt on it.
//!   The step sends the replacement's attach request for that host, names the replacement spare under that host and
//!   flips to the replacement only where the event is the replacement's attach and `reconcile::unused` admits the
//!   record under that host. The flip then names that host the shard's owner. Over any other record short of
//!   retired that retains an event, a step that holds that host raises `Conflict` at its check of the record,
//!   ahead of those three effects (VERIFY-BEFORE-NAMING in `zone_loop::replace`). The step reaches that check
//!   only after admitting the loss and finding the replacement listed as `Health::Available`.
//!   A created replacement whose surveyed record reads `Retired` or `Deleted` (`retired`) keeps its step and its
//!   host, and the step attaches, names and flips nothing. It raises `Foreign` where it reaches its read of that
//!   record (VERIFY-BEFORE-NAMING in `zone_loop::replace`). Ahead of that read it goes to the abandon where the
//!   volume reads lost on a complete loss run (ABANDON-ENTRY) and where the loop keeps the entry of its own
//!   abandon of that receipt attempt, which goes on to the receipt's write (ABANDON-OWED). The role count of
//!   `Zone::new`, the `picked` tally and the deploy phase's designations (DESIGNATING in `zone_loop::deploy`)
//!   each count a replacement only while its record reads short of retired.
//!   A step whose receipt's layout the create step refuses ahead of its spend (CREATE-AFTER-ISSUE in
//!   `zone_loop::replace`) raises its alarm with no write and no call.
//! - ATTACH-DEBT: a created replacement of a shard at reach `Shared` owes one attachment slot to the host of its
//!   record's attach event, once a survey has read that record as `reconcile::unused` admits it, or to the host
//!   of this loop's attach record write, where that write may have committed. The loop keeps each debt in
//!   memory under the replacement's volume (`Debts`), so the loop charges each host once per volume.
//!   A debt starts on the write's host at the write's time when the attach record write of
//!   `ZoneLoop::record_replacement` returns `Ok` or an error that `may_hold` in `zone_loop::replace` accepts
//!   (`Debts::wrote`); `Debts::owe` keeps the later of two debt starts for the same volume and host.
//!   If a write follows a debt that charged the same host for the same volume at survey time, the write marks its
//!   own new debt (`Debt::retried`).
//!   A survey starts a debt where it reads a pending receipt whose created volume's record
//!   `reconcile::unused` admits under the host of its one attach event, while `Debts` holds no entry of that
//!   volume for that host (`Debts::observe`). A survey reads a listed shard's receipt after reading its shard record,
//!   active volume and named spare, and the restart read covers the shards the directory omits (Restart).
//!   One attach record starts one debt:
//!   `Debts` keeps an ended debt's entry while a survey still reads records that start that debt (`recorded`),
//!   or leaves the shard's records unread.
//!   Count: `Zone::headroom` and `Zone::attachable` add the debts that charge a host to the census reservations
//!   and the plan's own charges where they read the attachment gauge: `Zone::attachable` for every host, the
//!   shard's owner included, and `Zone::headroom` for a candidate whose attach reads `Attach::Open`.
//!   `Zone::headroom` checks the attachment gauge for an `Attach::Live` candidate when a debt charges its host.
//!   `Attach::Live` reflects the volume record. The gauge counts the volumes attached to the instance at the
//!   producer's sample for the seal (`report::attached`). The plan credits the candidate's attach against the
//!   gauge only when the report lists the shard as a standby on the active volume (`standbys::lists_standby`).
//!   The check counts the census reservations, the debts and the plan's own charges against the host's free
//!   slots. A credited candidate passes when the free slots cover that count. Any other candidate needs one
//!   more slot for its own attach. With no debt on its host, the candidate passes on its recovery slot alone
//!   (HEADROOM). Every candidate needs a free recovery slot.
//!   End, by evidence: a debt ends when the host's report counts the attachment, on the second of two reports of
//!   the host from one boot, the second of a later sequence, each with a known attachment gauge and an entry of
//!   the volume, in any role. A host seals an attached volume's entry in the report that carries its gauges, and
//!   takes the gauge of each seal after the boot's previous seal (`report::headroom`), so the second report's
//!   gauge counts the attachment the first one listed. A report of another boot starts the pair again. A debt
//!   ends when two listings that surveys read both omit the host's instance on the volume and stand
//!   `detach_settle_us` or more apart: rows of the volume that `ZoneView::listing` reads, without the instance,
//!   or a whole listing with no row of the volume. The first of them leaves an absence with no time. The next
//!   survey gives that absence its own loop time (`now_us`) at its start, whatever its listing then shows
//!   (`Debts::date`), as a release's kept listing takes its time (RELEASE-SETTLED in `zone_loop::reclaim`). The
//!   debt ends at a survey whose listing omits the instance and whose loop time is `detach_settle_us` or more
//!   behind that time. The caller reads a survey's loop time at the survey's entry, ahead of its reads
//!   (REQUEST-RETURNED in `zone_loop::actuate`), so the first absence's time follows the first listing's read
//!   and the last survey's time precedes its own: the two reads stand the settle time apart, and the debt ends
//!   no earlier than the settle time behind the survey that followed its first omitting listing. A listing that
//!   shows the instance starts that pair again, with or without its time, and so does a sighting of a refused
//!   listing that holds the instance on the volume (`ZoneView::sighted`; SIGHTING-RESETS in
//!   `zone_loop::reclaim`). The replacement
//!   step's read of the volume's attachments starts the pair again where it holds the instance of the host the
//!   debt charges, as the survey's view lists that host (`Debts::shown`). A read that holds another host's
//!   instance alone changes nothing, the instance of the attacher in the volume record the step read among
//!   them, and neither does a view with no entry of the debt's host. The step's attach request starts the pair
//!   again by the volume alone (`Debts::sighted`), with no read of the debt's host, where it is answered
//!   `Accepted`, `AlreadyListed` or `Unknown`: it can only hold a slot longer, up to the debt's bound, and never
//!   ends a debt early. A refused listing
//!   counts for neither of the two. By a listing the text means one that a survey read: no reply that a survey
//!   read between the two may show the volume on the instance, and the listing and the sightings of a view that
//!   `ZoneLoop::observe` returns to another caller reach no debt. A report that such a call accepted stays in the
//!   loop's memory of reports, and a later survey's view hands it to `Debt::counted`. A debt ends
//!   when a survey reads
//!   the shard's records and the pending receipt no longer names the volume as created.
//!   End, by bound: every debt ends at the latest `debt_max_us` after it started. A debt past its bound charges
//!   nothing, whatever the loop has read of its attachment. Where the plan then gives the slot to another attach
//!   and both attachments land, the later request is refused `AttachRefused(Limit)` and its step repeats it, as
//!   for an attachment that holds no debt.
//!   Omission: a debt whose shard the directory omits, or whose shard's records the survey left unread, stands
//!   until its evidence or its bound ends it, and the loop reads no record by key for it. A pass of the restart
//!   read is the exception, inside the loop's first `debt_max_us`: where it reads the records of the debt's
//!   shard by key, for the debt's volume or for another, it judges the debt by them (Restart).
//!   Restart: a new loop holds no debt until a survey reads the records that start one, and a survey reads the
//!   records of the shards its directory lists. For the shards the directory omits, the loop makes the restart
//!   read (`ZoneLoop::recall`): one pass on each survey of its first `debt_max_us` whose observation the store
//!   answered (`Observation::answered`) and whose volume listing the survey read. A pass reads the record of each
//!   due volume. Among volumes missing from the surveyed shard records, `ZoneLoop::due` selects listed volumes
//!   whose rows state a layout and volumes an earlier survey left unread. A volume record selects the shard it
//!   names when `reconcile::unused` admits the record under the host of the volume's one attach event. The pass
//!   reads an omitted shard's records once and uses that read for every volume in the pass that selects it.
//!   The loop owes the read from its start until a survey reads a volume listing, then at each survey that
//!   leaves a due volume unread without a loop debt entry for that volume, for at most `debt_max_us` after the
//!   loop's first survey.
//!   While the read is owed, every host owes every slot (`Debts::unread`, `Zone::owing`).
//!   A due volume stays due until a survey reads it, whatever a later listing states for it (`Memory::unread`):
//!   a volume whose record fails to read or decode, each due volume of a survey that makes no pass, each volume
//!   due on the last listing if the survey reads no listing, and a volume whose attach record write by this loop
//!   returns an error that `may_hold` or `changed` in `zone_loop::replace` accepts.
//!   The survey reads a listed shard's records before the pass reads a volume that selects the shard, so the
//!   pass rereads the shard's receipt (`ZoneLoop::surveyed`). A receipt that names the volume as created, or a
//!   failed receipt read, counts the shard's records as unread for that volume, as do a failed survey read of a
//!   listed shard's records and a failed pass read of an omitted shard's. While the selected shard's records are
//!   unread, the pass starts the volume's debt from the volume's record alone, on the host of its one attach
//!   event, and the survey retains the debt entry (`Debts::name`).
//!   `Debts::recall` ends a debt of an omitted shard whose pending receipt names another volume, or none.
//!   `ZoneLoop::recall` dates each debt it starts to the loop's first survey, so the debt bound counts from
//!   restart.
//!   `Zone::headroom` counts every debt of a host. For the volume being placed, `Zone::replacement_host` counts
//!   only the other volumes' debts on each host (`Zone::owing_beside`): the placed volume's own debt already
//!   accounts for its attachment on the charged host.
//!   `Zone::owing_beside` counts debts marked `Debt::retried`.
//! - LOSS-NEEDS-EVIDENCE, CORRELATED-HOLD: for a shard with no retirement request and no receipt of a later
//!   generation (ONE-STATE in `zone_loop::status` orders those first), `Zone::assess` passes a lost active volume to
//!   `loss::decide` only once the loss is decided, and reads `LossUnconfirmed` before. A loss beside another
//!   impaired or lost volume of the zone is confirmed by `VolumeJudgement::confirmed`, whether or not this tick's
//!   view is complete, while this view still counts another impaired or lost volume and the same active volume
//!   still reads lost; a volume the tick could not judge leaves the view incomplete and adds nothing to the count.
//!   It then reads `ReplacementHeld`. An isolated loss is decided when the view is complete, no shard is unread, and the
//!   shard's `VolumeJudgement::streak` is at least `loss_run(loss_ticks)`; it then reads `Replacing` at `Open`. A
//!   decided loss of either kind reads `ReplacementExhausted` when no later generation remains. Each tick decides
//!   from its own count: a tick that counts no other impaired volume takes the isolated rule, so a confirmed loss
//!   whose only impaired neighbor reads unvalued on a tick reads `LossUnconfirmed` on that tick, and the hold
//!   returns on the next tick that counts the neighbor impaired. A hold that outlasts the count is the held
//!   receipt's, which ONE-STATE reads first.
//! - HOLDS: the operator hold withholds `RecordAttach`, `Attach` and reservations that need a new attach; the zone
//!   host hold withholds `RecordAttach` and those reservations. Each hold also withholds the `End` by which
//!   `Zone::crowded` frees a full volume's slot for a new attach; the ends of `Zone::ends` and the steps of
//!   `Zone::unwinds` run under both. Under either hold a `Replace` runs only when its one write is the correlated
//!   hold, the start of a held receipt or the latch, or the claim of a shard of `Instance` or `Attached` reach, which
//!   records the loss evidence in the receipt. A survey whose directory read fails or is refused reports the
//!   operator hold of the last admitted directory.
//! - `Zone::fences` plans the owner's `End` only when the record's named standby reads `Live` and the report the loop
//!   holds for it carries its nomination (`Zone::nominated`): an entry at the record's own tenure `(g, 2E)`, role
//!   `Standby`, `named` true, the shard and its active volume, whose last recovery attempt is a takeover refused
//!   `Unfenced`, at a known age no older than the zone's silent window. A takeover attempt nominates the record's
//!   predecessor only when the entry's reported tenure matches `held_tenure(Target::of(record))`, the tenure of the
//!   `(g, owner, E)` the standby's takeover aimed at. The same nomination requirement applies to `Live`, `Conflict`,
//!   `Unknown` and `Lost` owners. The `Detach` and the mark follow the ended entry. While the deposed host's entry on
//!   the active volume reads ended, `Attach::of` classifies the host as `Closed` with `OwnEntry`, including behind
//!   the mark, until reclaim marks the entry gone, so a shard whose only candidate is the deposed host reads `Closed`
//!   with `AttachClosed`. The invariant (TAKEOVER-FENCE): the loop ends a predecessor's attach only at its named
//!   standby's nomination of that predecessor's own tenure, so a routine designation leaves every serving owner
//!   attached. The `Detach` and the mark follow the ended entry at the attempt the shard record then names. Step
//!   1 of a takeover waits for the fence for the tenure that takeover preempts (I3). A running, paused, stalled,
//!   isolated or lost predecessor reaches the fence once its standby nominates.

use core::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use crate::failover::arbiter::QUORUM_MIN;
use crate::failover::attachments::{InstanceId, Peer};
use crate::failover::loss::{self, Decision, Evidence, Health, Phase, Receipt, Request, Rows};
use crate::failover::reconcile::{
    self, Binding, PageZero, ReconcileError, bind_listed, bind_misstated, bind_stated,
    bindings_hold, bound, detach_ready, end_binds, end_misstated, end_ready, end_refused,
    exit_awaits, exit_entry, exit_slot, exit_unnamed, flip_pends, foreign, relist_ready, replaced,
    reservable, shed_of, sheds,
};
use crate::failover::records::{
    AttachmentEvent, EventKind, Host, LayoutRefusal, MAX_ATTACHED, MIN_ERA, Reach, RecordedPair,
    ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::report::status::serves;
use crate::failover::report::{
    ClockTrust, Ended, Gauge, Health as HostHealth, HeldShape, HostReport, Metadata,
    Phase as OwnerPhase, RecordedRole, RecoveryCheck, RecoveryKind, RecoveryOutcome, VolumeEntry,
    Withdrawal, held_tenure,
};
use crate::failover::retire::Target;
use crate::failover::serving::State as ServingState;
use crate::failover::standbys::{
    self, Attach, Census, Closed, Need, attach_crowds, lists_standby, room,
};
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::actuate::writes;
use crate::failover::zone_loop::config::{ZoneBounds, ZoneConfig};
use crate::failover::zone_loop::directory::{
    Directory, DirectoryState, DiskEntry, HostEntry, ReconcilerProjection, ShardEntry,
};
use crate::failover::zone_loop::disks::{DiskRecords, NoDisk, pick};
use crate::failover::zone_loop::evidence::{
    HostEvidence, VolumeJudgement, blind_on, loss_run, waits_on,
};
use crate::failover::zone_loop::observe::{
    Completeness, Exit, HostView, Observation, ShardRecords, ShardView, Source, ZoneView,
    active_in, debtor,
};
use crate::failover::zone_loop::reclaim::rows_of;
use crate::failover::zone_loop::replace::{UNSTARTED, Unissued};
use crate::failover::zone_loop::silent::{Named, Owed, Returns, Taking, UNHEALTHY_REPORTS};
use crate::failover::zone_loop::slot::Slots;
use crate::failover::zone_loop::sources::{
    InstanceSource, ReportSource, Unreachable, VolumeSource,
};
use crate::failover::zone_loop::status::{
    Blocker, EnrollPhase, Exposure, Holds, Limit, Service, ShardState, ShardStatus, VerdictCounts,
    ZoneStatus,
};
use crate::failover::zone_loop::succession::{
    Crossing, Drive, Picks, crossing, destined, drive, row, unfit,
};
use crate::failover::zone_loop::unserved::Clocks;
use crate::net::ownership::Shard;
use crate::storage::store::{Store, StoreError, WatermarkLog};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Reserve {
        shard: Shard,
        host: Host,
        target: Target,
    },
    RecordAttach {
        shard: Shard,
        host: Host,
        target: Target,
    },
    Attach {
        shard: Shard,
        host: Host,
        target: Target,
    },
    Designate {
        shard: Shard,
        host: Host,
        target: Target,
    },
    /// `host` and `target` are those of the census entry the plan read. The entry of a shard in the view is one the
    /// plan judged against the shard's record, whose target differs; the entry of any other shard goes to
    /// `Reconciler::release` unjudged (DIRECTORY-SCOPE).
    Release {
        shard: Shard,
        host: Host,
        target: Target,
    },
    /// `fenced` distinguishes an end planned by the takeover fence from one planned by reclaim.
    End {
        shard: Shard,
        host: Host,
        fenced: bool,
    },
    Detach {
        shard: Shard,
        host: Host,
    },
    ReleaseAttach {
        shard: Shard,
        host: Host,
    },
    /// One effect of the replacement of the shard's lost active volume at `target`. `host` is `None` until the
    /// receipt records a created volume; from then on it is the host of that volume's record's first retained
    /// event, whatever that event's kind (`attacher`), else the
    /// host the plan chose to attach it, else `None` when no host qualifies. It is `None` as well for a created
    /// receipt whose volume's row of the listing refuses its layout (`listed_layout`), with or without an attach
    /// event; a failed listing and one with no row of the volume refuse nothing and leave the host as above.
    /// For a `host` taken from the first retained event, the step sends the replacement's attach request, names the
    /// replacement spare under `host` and flips to the replacement only where that event is an attach and
    /// `reconcile::unused` admits the record under `host`.
    /// For a shard of `Instance` or `Attached` reach, `host` is the picked disk's host at `Open` and `Issued` and the
    /// created disk's host at `Created`, and `None` for a claim and for a receipt that waits.
    Replace {
        shard: Shard,
        target: Target,
        host: Option<Host>,
    },
}

impl Step {
    pub fn shard(&self) -> Shard {
        match *self {
            Self::Reserve { shard, .. }
            | Self::RecordAttach { shard, .. }
            | Self::Attach { shard, .. }
            | Self::Designate { shard, .. }
            | Self::Release { shard, .. }
            | Self::End { shard, .. }
            | Self::Detach { shard, .. }
            | Self::ReleaseAttach { shard, .. }
            | Self::Replace { shard, .. } => shard,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardPlan {
    pub shard: Shard,
    pub state: ShardState,
    pub blocker: Option<Blocker>,
    pub target: Option<Target>,
    /// The exposure clock and the start order's per-owner count use the result of `Zone::protected`.
    pub protected: bool,
    /// For a shard in [`ShardState::Closed`] because its active volume admits no attach of the host the plan judged,
    /// the bound [`Closed::reserving`] names for that host, or [`Closed::EntryCap`] where a pending receipt's flip is
    /// owed the row its attach would take: the slot host's, or the lowest-numbered candidate's when no candidate's
    /// attach is open. [`Closed::EntryCap`] also stands on a `Protected` row whose owner's fence finds no row for its
    /// mark, and on an `Enrolling` row whose first attach record is parked for that row. `None` otherwise, for a
    /// volume no census reservation accepts, and for one whose record names another shard.
    pub closed: Option<Closed>,
    /// What the shard's census slot reads of the in-flight units (UNITS).
    pub unit: Unit,
    /// [`ShardStatus::limit`] reports the admission limit that held back this shard's step.
    pub limit: Option<Limit>,
}

impl ShardPlan {
    /// SILENT-STANDBY: the row of a shard whose named standby is silent carries `Blocker::StandbySilent`, and
    /// reads `StandbySilent` where no host holds or takes the census slot.
    fn name_silent(&mut self) {
        self.blocker = Some(Blocker::StandbySilent);
        if !matches!(self.state, ShardState::Enrolling { .. }) {
            (self.state, self.closed) = (ShardState::StandbySilent, None);
        }
    }
}

impl ShardPlan {
    pub(super) fn name_foreign(&mut self, records: &ShardRecords) {
        let named = match self.blocker {
            None
            | Some(
                Blocker::CensusFull
                | Blocker::NoEligibleHost
                | Blocker::AttachClosed
                | Blocker::Headroom
                | Blocker::OwnerNotReady
                | Blocker::Placement
                | Blocker::PerHostCap
                | Blocker::StandbySilent
                | Blocker::StandbyStalled
                | Blocker::OwnerRetired,
            ) => true,
            Some(
                Blocker::ControlPlaneUnavailable
                | Blocker::StoreUnavailable
                | Blocker::SelfSuspect
                | Blocker::RecordedHolderHold
                | Blocker::DeviceFailureHold
                | Blocker::VolumeImpaired
                | Blocker::CorrelatedHold
                | Blocker::RetirementRequested
                | Blocker::LossUnconfirmed
                | Blocker::ReplacementExhausted
                | Blocker::QuorumUnreachable
                | Blocker::RestartHeld
                | Blocker::ForeignVolume
                | Blocker::MoveBound,
            ) => false,
        };
        if named && foreign(&records.active, records.record.shard) {
            (self.blocker, self.closed) = (Some(Blocker::ForeignVolume), None);
        }
    }
}

/// What a shard's census slot reads of the in-flight units on one plan (UNITS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// The shard has no slot that takes a unit on this plan: it has no census slot, one of the slot's clauses
    /// fails (`Zone::holds_slot`), or the survey did not read the shard and the loop holds no unit for its slot.
    Absent,
    /// The slot holds one of the units [`Plan::inflight`] counts.
    Held,
    /// The slot's clauses hold, it asked for a unit and none was free: the plan gives it no `RecordAttach` and
    /// no `Attach`, and it asks again on the next survey.
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// END-BINDS: an `End` of each stuck entry whose end has no instance to bind (`Zone::refused`). The plan holds no
    /// step for such an entry, and `ZoneLoop::actuate` reports each of these with `Alarm(Binding)`, the line that
    /// names the entry's host, and runs nothing for it.
    /// `Plan::refused` includes the `End` of each stuck entry that lacks an instance to bind or fails BIND-LISTED
    /// (`Zone::binds`).
    ///
    /// HOLD-UNDER-NAMED-SHARD (`failover::flip`): behind those, the step of each shard's enrollment that the plan
    /// holds back because the survey shows the active volume's record naming another shard: the `Reserve` of its
    /// start, or the `RecordAttach`, `Attach` or `Designate` of its slot. No reservation, attach or designation
    /// passes over such a volume, so the plan gives the shard no census place, in-flight unit, headroom or write,
    /// and `ZoneLoop::actuate` reports the line with the verdict of the conflict the step would meet and runs
    /// nothing for it.
    pub refused: Vec<Step>,
    /// Each `End` in `Plan::capped` yields an `Alarm(EntryCap)` verdict.
    pub capped: Vec<Step>,
    /// Each fenced `End` that the plan drops because the listing does not prove the nominated standby attached, while
    /// it shows an instance that no attach or ended entry binds, or one instance twice. Each yields an
    /// `Alarm(Foreign)` verdict.
    pub strays: Vec<Step>,
    pub relisted: Vec<Step>,
    pub mismatched: Vec<Step>,
    /// `Plan::parked` contains `RecordAttach` steps classified as `Parked::Listed`.
    pub parked: Vec<Step>,
    pub deferred: Vec<Step>,
    /// `awaited` records the step each displaced host of a running takeover fence awaits, independently of membership
    /// in `Plan::steps`.
    pub awaited: Vec<Step>,
    pub(crate) kept: BTreeSet<Shard>,
    pub(crate) withholds: BTreeMap<Shard, bool>,
    pub shards: Vec<ShardPlan>,
    pub holds: Holds,
    pub inflight: usize,
    /// The shard and host of each unit `Zone::admit` counted beyond `inflight`, in admission order.
    pub taken: Vec<(Shard, Host)>,
    pub starts: Vec<(Shard, Host, VolumeId)>,
    pub(crate) picks: Picks,
    /// Membership records which shards received a replacement unit on this plan.
    pub(crate) replacing: BTreeSet<Shard>,
}

impl Plan {
    /// The slots of `census`, the census the plan read, that the plan counted (UNITS). With the reservations the
    /// loop writes behind the plan they are the next survey's [`Context::units`].
    pub(crate) fn units<'a>(
        &'a self,
        census: &'a Census,
    ) -> impl Iterator<Item = (Shard, Host, Target)> + 'a {
        let counted = (self.shards.iter()).filter(|held| held.unit == Unit::Held);
        let counted = counted.filter_map(|held| Some((held.shard, census.slot(held.shard)?)));
        counted.map(|(shard, slot)| (shard, slot.host, slot.target))
    }
}

pub struct Context<'a> {
    pub bounds: &'a ZoneBounds,
    pub now_us: u64,
    /// The survey's tick number, by which the census entries outside the directory take turns (DIRECTORY-SCOPE).
    pub tick: u64,
    pub warming: bool,
    pub starts: &'a BTreeMap<(Shard, Host, VolumeId), u64>,
    pub exposure: &'a Exposure,
    pub stuck: &'a BTreeSet<(VolumeId, u32)>,
    /// The live, unenrolled entries of named standbys whose first attach request is `attach_stuck_us` old
    /// (`ZoneLoop::overdue`).
    pub overdue: &'a BTreeSet<(VolumeId, u32)>,
    /// `ZoneLoop::silent` supplies the survey's silent shards.
    pub silent: &'a BTreeSet<Shard>,
    /// NOMINATION-WAIT: the shards for which `ZoneLoop::silent` returned a waiting takeover.
    pub taking: &'a BTreeSet<Shard>,
    pub orphaned: &'a BTreeSet<Shard>,
    /// `ZoneLoop::silent` supplies the shards whose standby's nomination is due.
    pub due: &'a BTreeSet<Shard>,
    pub slots: &'a Slots,
    /// The census slots that held an in-flight unit behind the loop's last survey that read a census: the slots
    /// that survey counted and those the loop reserved behind it (UNITS). Empty for a loop that has read no
    /// census.
    pub units: &'a [(Shard, Host, Target)],
    /// The shards an unreleased transfer of the deploy phase holds at its admitted tenure.
    pub withheld: &'a BTreeMap<Shard, Host>,
    pub unissued: &'a Unissued,
    /// The loop's attachment debts behind this survey's observation (ATTACH-DEBT). `Debts::default()` holds none.
    pub debts: &'a Debts,
    /// The hosts under a move outside the deploy gate (MOVE-EXCLUDED).
    pub moving: &'a Moves,
    /// UNPROVEN-LAST: the hosts with a restart in the deploy gate's flight ([`Gate::unproven`]).
    pub unproven: &'a BTreeSet<Host>,
    /// ONE-FENCE: the shards whose loss fence is overdue and still awaits its first detach (`ZoneLoop::lapsed`).
    pub lapsed: &'a BTreeSet<Shard>,
    pub kept: &'a BTreeSet<Shard>,
    pub replacing: &'a BTreeSet<Shard>,
    pub stalled: &'a BTreeSet<Shard>,
    pub fenced: &'a BTreeSet<Shard>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Moves {
    Known(BTreeSet<Host>),
    Unknown,
}

impl Moves {
    pub const NONE: Self = Self::Known(BTreeSet::new());

    pub fn holds(&self, host: Host) -> bool {
        match self {
            Self::Known(hosts) => hosts.contains(&host),
            Self::Unknown => true,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// When `FRESH_FIRST` is false on a thread, the planner on that thread treats a census refusal of a `Need::Fresh`
    /// start as final for the tick and leaves every re-reservation eligible.
    pub(crate) static FRESH_FIRST: core::cell::Cell<bool> = const { core::cell::Cell::new(true) };
    /// [`Stated::of`] counts two visits per host view, and [`keyed`] adds one for each statement it compares with
    /// the wanted host or instance.
    pub(crate) static STATEMENT_VISITS: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
}

/// BIND-STATED for one plan: the statements of a survey's host views (`HostView::stated`), read once and held
/// in host and instance order so `misstates` can locate both matching runs by key.
struct Stated {
    by_host: Vec<Peer>,
    by_instance: Vec<Peer>,
    last: Vec<Peer>,
}

impl Stated {
    fn of(hosts: &[HostView]) -> Self {
        #[cfg(test)]
        STATEMENT_VISITS.set(STATEMENT_VISITS.get() + 2 * hosts.len() as u64);
        let mut by_host = stated(hosts);
        by_host.sort_unstable_by_key(|peer| peer.host);
        let mut by_instance = by_host.clone();
        by_instance.sort_unstable_by_key(|peer| peer.instance);
        Self {
            by_host,
            by_instance,
            last: last_stated(hosts),
        }
    }

    fn rows(&self) -> &[Peer] {
        &self.by_host
    }

    fn last(&self) -> &[Peer] {
        &self.last
    }

    /// [`misstated`](reconcile::misstated) over the plan's statements: a statement gives `host` another instance
    /// than `instance`, or gives `instance` to another host.
    fn misstates(&self, host: Host, instance: InstanceId) -> bool {
        let own = keyed(&self.by_host, |peer| peer.host, host);
        let named = keyed(&self.by_instance, |peer| peer.instance, instance);
        own.iter().any(|peer| peer.instance != instance)
            || named.iter().any(|peer| peer.host != host)
    }
}

/// The run of `rows`, which `key` orders, whose key is `wanted`.
fn keyed<K: Ord + Copy>(rows: &[Peer], key: impl Fn(&Peer) -> K, wanted: K) -> &[Peer] {
    let key = |peer: &Peer| {
        #[cfg(test)]
        STATEMENT_VISITS.set(STATEMENT_VISITS.get() + 1);
        key(peer)
    };
    let from = rows.partition_point(|peer| key(peer) < wanted);
    let run = rows[from..].iter().take_while(|peer| key(peer) == wanted);
    &rows[from..from + run.count()]
}

#[derive(Clone, Copy)]
struct Start<'a> {
    need: Need,
    incumbent: Option<Host>,
    records: &'a ShardRecords,
    next: Option<Step>,
}

enum Work<'a> {
    Idle,
    InFlight(Need, Step),
    Start(Start<'a>),
    /// The plan retains the `RecordAttach` step and its binding conflict.
    Parked(Step, Parked),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Parked {
    Listed,
    Capped,
    Stated,
}

enum Fill<'r> {
    Stored(&'r VolumeRecord),
    Bound(VolumeRecord),
    Unlisted,
    Misstated,
    Unfilled,
}

impl Fill<'_> {
    fn record(&self) -> Option<&VolumeRecord> {
        match self {
            Self::Stored(filled) => Some(filled),
            Self::Bound(filled) => Some(filled),
            Self::Unlisted | Self::Misstated | Self::Unfilled => None,
        }
    }
}

/// What a census slot that can hold an in-flight unit reads of the units (UNITS).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Claim {
    /// The loop's last survey that read a census counted the slot or reserved it: the slot keeps its unit.
    Kept,
    /// The slot gave its unit away, or the loop has not read it: it takes a unit only where one is free.
    Asks,
}

/// `Ranked` selects which slot marks `Zone::choose_under` uses to rank candidates.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ranked {
    /// `Both` ranks by failure time and, for `Need::Standby`, by slot ownership.
    Both,
    /// `Moved` ranks by slot ownership for `Need::Standby`.
    Moved,
    /// `Plain` ranks by the keys that every order shares.
    Plain,
    /// `Attached` ranks a host with a live attach ahead of every other, and then as `Both`. A hold bars every new
    /// attach for as long as it stands, so under one the shard takes an attached host that other keys rank last.
    Attached,
}

/// Whether the owner entry requests the active volume's retirement: the serving machine holds a flip request, or the
/// attach refused a volume another build formatted (`foreign-format`) while the entry carries a serving state other
/// than `Withdrawn` or `Closed` (STORED-FORMAT-RETIRES in `host::serve`) and `reach` is `Reach::Shared`. An entry
/// whose machine withdrew with no
/// flip request, or closed, held its bring-up over such a volume and requests nothing. An entry with no serving
/// state requests nothing by that label: no serving machine stands behind it. Neither request plans a step: an
/// operator serves it.
fn requests_retirement(entry: &VolumeEntry, reach: Reach) -> bool {
    let stands = stands(entry);
    let foreign = stands && entry.metadata == Some(Metadata::ForeignFormat);
    entry.flip || (foreign && reach == Reach::Shared)
}

fn stands(entry: &VolumeEntry) -> bool {
    entry
        .serving
        .is_some_and(|state| !matches!(state, ServingState::Withdrawn | ServingState::Closed))
}

/// A recorded-holder hold: a withdrawal for a recorded holder, or a held restart refused `recorded-holder`. A held
/// attempt of kind `lineage` refused `recorded-holder` failed a device command of the lineage arm or met a full
/// registrant table before the arm's bump, which is a device hold.
fn recorded_holder(entry: &VolumeEntry) -> bool {
    withdrawn(entry.withdrawal) == Withdrawn::RecordedHolder
        || (entry.phase == Some(OwnerPhase::Held)
            && matches!(
                entry.recovery.check,
                Some(RecoveryCheck::RecordedHolder | RecoveryCheck::Unfenced)
            )
            && entry.recovery.kind != Some(RecoveryKind::Lineage))
}

/// What an owner entry's withdrawal label says about its hold: a recorded holder, a question of records with no
/// device in it (nobody holding, or a lapsed deferral's unverified registrant), or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Withdrawn {
    RecordedHolder,
    Records,
    Other,
}

/// The reading of every withdrawal label, with no wildcard arm, so a new label compiles only with a reading.
fn withdrawn(withdrawal: Option<Withdrawal>) -> Withdrawn {
    use Withdrawal as W;
    #[cfg(test)]
    if withdrawal == Some(W::Unverified) && unverified_plant::AS_DEVICE.get() {
        return Withdrawn::Other;
    }
    match withdrawal {
        Some(W::RecordedHolder) => Withdrawn::RecordedHolder,
        Some(W::Unheld | W::Unverified) => Withdrawn::Records,
        None
        | Some(
            W::Report
            | W::Conflict
            | W::PreemptAborted
            | W::ForceDetach
            | W::Attachment
            | W::Modification
            | W::RestartCheck
            | W::ActivationRecord
            | W::Exhausted
            | W::Planned
            | W::Flipped
            | W::NewerFence
            | W::LaterTenure
            | W::Regression
            | W::HolderVolume
            | W::Suspend,
        ) => Withdrawn::Other,
    }
}

/// When `AS_DEVICE` is true, an entry with `OwnerPhase::Held` and `Withdrawal::Unverified` blocks its shard with
/// `Blocker::DeviceFailureHold`.
#[cfg(test)]
mod unverified_plant {
    thread_local! {
        pub(crate) static AS_DEVICE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
}

#[cfg(test)]
pub(crate) use unverified_plant::AS_DEVICE as UNVERIFIED_AS_DEVICE;

#[cfg(test)]
thread_local! {
    /// When true, `probes` counts every host, whatever its verdict and its report show.
    pub(crate) static LOST_PROBERS_COUNTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When true, QUORUM-PREMISE reads a retired host read `Lost` as silent while [`HostView::down`] is false.
    pub(crate) static RUNNING_RETIRED_SILENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A held entry with a device in it. A held restart's diagnostic entry ([`VolumeEntry::held_restart`]) is none: its
/// bump is a store write after Report #1 completed, so its fencer holds no device command. The final entry of a
/// bring-up held on a load that ended `collided` or `metadata-failed` ([`VolumeEntry::held_unrefused_load`]) is none
/// either: the device hold reads it as it reads no entry of the held process, where an unloadable hold's final
/// entry is a device hold.
pub(super) fn device_hold(entry: &VolumeEntry) -> bool {
    let unheld = withdrawn(entry.withdrawal) == Withdrawn::Records
        || entry.recovery.check == Some(RecoveryCheck::Unheld);
    entry.phase == Some(OwnerPhase::Held)
        && !recorded_holder(entry)
        && !unheld
        && !entry.held_restart()
        && !entry.held_unsent()
        && !entry.held_unrefused_load()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Short {
    Held,
    Began,
    Refused,
}

pub(super) fn short_of_service(entry: &VolumeEntry) -> Option<Short> {
    let early = matches!(
        entry.phase,
        Some(OwnerPhase::Starting | OwnerPhase::Recovering)
    );
    let unobserved = entry.tenure.is_none() && entry.role.is_none() && entry.serving.is_none();
    let held_short = entry.tenure.is_none() && entry.ended == Some(Ended::Held);
    if holds_at_device(entry) {
        Some(Short::Held)
    } else if device_hold(entry) {
        Some(Short::Refused)
    } else {
        ((early && unobserved) || held_short).then_some(Short::Began)
    }
}

/// The hold an owner's entry shows: its recorded-holder hold, else its device hold.
#[inline]
fn entry_hold(entry: &VolumeEntry) -> Option<Blocker> {
    if recorded_holder(entry) {
        Some(Blocker::RecordedHolderHold)
    } else {
        device_hold(entry).then_some(Blocker::DeviceFailureHold)
    }
}

/// Classifies a reported entry for the reservation rules DEVICE-HOLD and DEVICE-HOLD-GUARD: true for a
/// [`device_hold`] entry whose process can hold a device command. A held restart's refusal at `Bump`, `Coverage` or
/// `Confirm` returns false because each of these checks is a store step.
fn holds_at_device(entry: &VolumeEntry) -> bool {
    let store_step = || {
        let check = entry.recovery.check;
        entry.held_shape() == Some(HeldShape::Refusal)
            && matches!(
                check,
                Some(RecoveryCheck::Bump | RecoveryCheck::Coverage | RecoveryCheck::Confirm)
            )
    };
    device_hold(entry) && !store_step()
}

#[inline]
fn owner_side(records: &ShardRecords, owner: Option<&VolumeEntry>) -> Option<Blocker> {
    if records.held {
        return Some(Blocker::RestartHeld);
    }
    (owner.and_then(entry_hold))
        .or_else(|| (records.unformatted).then_some(Blocker::DeviceFailureHold))
}

/// `owner_hold` returns `RestartHeld` for `ShardRecords::unsent`, else [`owner_side`]'s result for the owner's entry.
/// `Zone::assess` names one blocker a shard and answers or ranks other labels ahead of this one, so a reader that
/// must see the hold under every label reads it here (OWNER-HOLD in `zone_loop::deploy`).
#[inline]
pub(crate) fn owner_hold(records: &ShardRecords) -> Option<Blocker> {
    if records.unsent {
        return Some(Blocker::RestartHeld);
    }
    owner_side(records, Zone::owner_entry(records))
}

fn nominates(entry: &VolumeEntry, record: &ShardRecord) -> bool {
    let attempt = &entry.recovery;
    let current = attempt.outcome == Some(RecoveryOutcome::Refused)
        && attempt.check == Some(RecoveryCheck::Unfenced);
    entry.shard == record.shard
        && entry.volume == record.active
        && entry.phase == Some(OwnerPhase::Standby)
        && entry.waiting_takeover()
        && held_tenure(Target::of(record)).is_some_and(|tenure| entry.tenure == Some(tenure))
        && entry.role == Some(RecordedRole::Standby)
        && entry.named == Some(true)
        && current
}

/// `nominated` returns `true` when the survey's `view` of the named standby permits the takeover fence to end `host`'s
/// attach.
pub(crate) fn nominated(
    bounds: &ZoneBounds,
    view: &HostView,
    records: &ShardRecords,
    host: Host,
    elapsed_us: u64,
) -> bool {
    let config = bounds.config();
    let period_us = config.report_period_us.saturating_add(config.tick_us);
    let measured = |gap_us: &u64| *gap_us <= period_us.saturating_add(view.over_us);
    let Some(gap_us) = view.gap_us.filter(measured) else {
        return false;
    };
    let record = &records.record;
    if host != record.owner && records.active.ended(record.owner) {
        return refusals(view, record).next().is_some();
    }
    let elapsed_us = elapsed_us.checked_add(gap_us.saturating_sub(period_us));
    elapsed_us.is_some_and(|elapsed_us| reported(bounds, view, record, elapsed_us))
}

/// `fence_ends` returns `true` when the named standby's nomination permits the takeover fence to end `host`'s attach
/// ([`nominated`]).
pub(crate) fn fence_ends(
    bounds: &ZoneBounds,
    zone: &ZoneView,
    (view, silent): (&HostView, bool),
    records: &ShardRecords,
    host: Host,
    elapsed_us: u64,
) -> bool {
    let record = &records.record;
    let census = zone.census.as_ref().ok();
    let slot = census.and_then(|census| census.slot(record.shard));
    let spared = || {
        let owner = |seen: &HostView| seen.entry.host == record.owner;
        let live = |seen: &HostView| owner(seen) && seen.verdict == HostEvidence::Live;
        omits(zone, record, view.entry.host) == Some(true)
            || zone.hosts.iter().any(live)
                && !nominated(bounds, view, records, record.owner, elapsed_us)
    };
    nominated(bounds, view, records, host, elapsed_us)
        && !(displaced(zone, records, slot, silent) == Some(host) && spared())
}

/// `omits` returns `Some(true)` when the survey's listing of the record's active volume lacks the directory instance
/// of `host`, and `None` when the survey lacks that listing or the directory lacks the host's row.
pub(super) fn omits(view: &ZoneView, record: &ShardRecord, host: Host) -> Option<bool> {
    let entry = view.directory.host(host)?;
    let ids = view.listing(record.active)?;
    Some(ids.iter().all(|id| id != entry.instance.as_str()))
}

/// `takes_over` returns `true` when the owner's active-volume attach has ended and `waits` is true, or when the
/// named standby's `view` permits the takeover fence to end the attach ([`nominated`]).
pub(super) fn takes_over(
    bounds: &ZoneBounds,
    view: &HostView,
    records: &ShardRecords,
    waits: bool,
) -> bool {
    let owner = records.record.owner;
    (waits && records.active.ended(owner)) || nominated(bounds, view, records, owner, 0)
}

pub(super) fn gone(owner: &HostView, fresh_us: u64) -> bool {
    match owner.verdict {
        HostEvidence::Live => false,
        HostEvidence::Lost => true,
        HostEvidence::Conflict => owner.answered,
        HostEvidence::Unknown => owner.answered && owner.held_us > fresh_us,
    }
}

pub(super) fn suspects_itself(view: &HostView) -> bool {
    let report = view.report.as_ref();
    let left = report.and_then(|report| report.host.detector.self_suspect_us);
    left.is_some_and(|left| left > 0)
}

fn refusals<'a>(
    view: &'a HostView,
    record: &'a ShardRecord,
) -> impl Iterator<Item = &'a VolumeEntry> {
    let report = view.report.as_ref();
    let entries = report.into_iter().flat_map(|report| report.entries.iter());
    entries.filter(|entry| nominates(entry, record))
}

fn reported(bounds: &ZoneBounds, view: &HostView, record: &ShardRecord, elapsed_us: u64) -> bool {
    let elapsed_us = elapsed_us.saturating_add(view.held_us);
    let whole = |age_us: u64| age_us.checked_add(elapsed_us);
    let stands = |age_us: u64| whole(age_us).is_some_and(|age_us| age_us <= bounds.silent_us());
    refusals(view, record).any(|entry| entry.recovery.age_us.is_some_and(stands))
}

pub(crate) fn takes_mark(records: &ShardRecords, host: Host) -> bool {
    let volume = &records.active;
    let pinned = |(seq, entry): (u32, &AttachmentEvent)| {
        entry.kind == EventKind::Ended && volume.pinned(host, seq).is_some()
    };
    host == records.record.owner || volume.latest_entry(host).is_some_and(pinned)
}

/// Whether the owner's tenure reached serving, also where it withholds or refuses reads now. [`owner_serves`] asks
/// whether it serves them.
fn serving(entry: &VolumeEntry) -> bool {
    entry.phase == Some(OwnerPhase::Serving)
        || (entry.phase.is_none()
            && entry.serving == Some(ServingState::Serving)
            && !entry.withheld)
}

fn service<'v>(
    bounds: &ZoneBounds,
    records: &ShardRecords,
    host: impl Fn(Host) -> Option<&'v HostView>,
    now_us: u64,
) -> Service {
    let record = &records.record;
    let standby = record.standby.and_then(&host);
    let held_us = host(record.owner).map_or(0, |view| view.held_us);
    let serves = Zone::owner_entry(records).is_some_and(serving);
    let advanced_us = standby.and_then(|view| view.advanced_us);
    let gap_us = standby.and_then(|view| view.gap_us).unwrap_or(0);
    Service {
        target: Target::of(record),
        standby: record.standby,
        read_us: serves.then(|| now_us.saturating_sub(held_us)),
        advanced_us,
        prior_us: advanced_us.map(|at_us| at_us.saturating_sub(gap_us)),
        nominated: standby.is_some_and(|view| nominated(bounds, view, records, record.owner, 0)),
    }
}

/// Whether the plan may end `host`'s attach of the record's active volume: the host is neither the owner nor the
/// named standby, the record has at least one attempt, and the record is of `Shared` reach. Each of the four is
/// a condition of the answer: a record of `Instance` or `Attached` reach names no attach the plan may end,
/// wherever its test stands among them. The owner's test stands first: every volume holds its owner's attach,
/// which one comparison then leaves out.
fn reclaimable(record: &ShardRecord, host: Host) -> bool {
    host != record.owner
        && record.attempts > 0
        && record.standby != Some(host)
        && record.reach == Reach::Shared
}

/// Whether the plan may detach and release `host`'s ended entry of the active volume: the host is reclaimable, or it
/// is the record's standby, holds no live attach, and `alone`, the plan enrolls no other host for the shard. The
/// takeover of such a standby refuses `Local::Ended` ahead of its CAS, and its ended entry closes the volume to the
/// host's next attach, so the entry leaves by the reclaim and the enrollment judges the host for an attach again
/// (ATTACH-AFTER-GONE). A pending receipt leaves the standby's entry to the loss fence, whose barrier ends it.
fn unwindable(records: &ShardRecords, alone: bool, host: Host) -> bool {
    let record = &records.record;
    let returns = alone && pending(records).is_none() && records.active.ended(host);
    let unnamed = ShardRecord {
        standby: record.standby.filter(|_| !returns),
        ..*record
    };
    reclaimable(&unnamed, host)
}

/// Whether `host` is the record's standby with a live attach of the active volume that holds no enrolled pair.
/// Its takeover refuses `Local::Unenrolled` before the CAS, so [`need_of`] and `Zone::protected` read such a standby
/// as lost, whether or not the census entry names it, until its pair enrolls. `Zone::incumbent` reads the host's
/// verdict instead: with no census entry, or behind one whose host is the owner or has failed, such a standby is the
/// one host the shard's start may reserve while it reads live, and the start reserves no host while it reads unknown
/// or in conflict (UNKNOWN-BLOCKS).
fn unfinished(records: &ShardRecords, host: Host) -> bool {
    let (record, active) = (&records.record, &records.active);
    record.standby == Some(host)
        && active.volume == record.active
        && active.live(host).is_some()
        && active.enrolled(host).is_none()
}

/// The shard's need under the caller's loss evidence `lost`: [`standbys::need_of`] with an [`unfinished`] standby
/// read as lost. The plan, the transfer hold (`zone_loop::deploy`) and the status part's need counts
/// (`report::status`) all read the need here. The plan alone adds a standby need for an entry host that displaces
/// a live named standby and for the successor of a silent one (`Zone::assess`).
pub(crate) fn need_of(records: &ShardRecords, lost: impl Fn(Host) -> bool) -> Option<Need> {
    let lost = |host| lost(host) || unfinished(records, host);
    standbys::need_of(&records.record, &records.active, lost)
}

/// `reaches` returns true when `slot` and `to` have the same generation and owner and `slot`'s attempt is at most
/// `to`'s attempt.
pub(super) fn reaches(slot: Target, to: Target) -> bool {
    slot.generation == to.generation && slot.owner == to.owner && slot.attempts <= to.attempts
}

pub(super) fn displaced(
    view: &ZoneView,
    records: &ShardRecords,
    slot: Option<standbys::Entry>,
    silent: bool,
) -> Option<Host> {
    let record = &records.record;
    let standby = record.standby?;
    let slot = slot?;
    let other = slot.host != standby && slot.host != record.owner;
    let tenure = reaches(slot.target, Target::of(record));
    let reads = |host: Host| {
        let at = (view.hosts).binary_search_by_key(&host, |seen| seen.entry.host);
        at.ok().map(|at| view.hosts[at].verdict)
    };
    let named = || {
        let stands = match reads(standby) {
            Some(HostEvidence::Live) => true,
            Some(HostEvidence::Unknown) => {
                let owner = record.owner;
                let serves = reads(owner) == Some(HostEvidence::Live);
                silent && serves && records.active.live(owner).is_some()
            }
            Some(HostEvidence::Lost | HostEvidence::Conflict) | None => false,
        };
        stands && records.active.live(standby).is_some()
    };
    (other && tenure && named()).then_some(slot.host)
}

/// Whether the owner's host reads live and its accepted entry serves reads, as the outage clock counts them.
pub(super) fn owner_serves(view: &ZoneView, records: &ShardRecords) -> bool {
    let owner = records.record.owner;
    let live = |view: &HostView| view.entry.host == owner && view.verdict == HostEvidence::Live;
    Zone::owner_entry(records).is_some_and(serves) && view.hosts.iter().any(live)
}

pub(super) fn unlisted_standby(
    bounds: &ZoneBounds,
    view: &ZoneView,
    records: &ShardRecords,
    host: Host,
    (since_us, taking): (u64, bool),
) -> bool {
    let record = &records.record;
    let seen = |host: Host| {
        let at = (view.hosts).binary_search_by_key(&host, |seen| seen.entry.host);
        at.ok().map(|at| &view.hosts[at])
    };
    let live = seen(record.owner).is_some_and(|seen| seen.verdict == HostEvidence::Live);
    // A nomination can keep the standby waiting through the takeover deadline, measured from the slot failure.
    let fencing = since_us <= bounds.takeover_us()
        && seen(host).is_some_and(|seen| nominated(bounds, seen, records, record.owner, 0));
    let waits = fencing || taking;
    live && !waits && omits(view, record, host) == Some(true)
}

fn end_deferred(view: &ZoneView, records: &ShardRecords, host: Host) -> bool {
    records.active.enrolled(host).is_some() && !owner_serves(view, records)
}

/// Whether the directory lists `host` draining or retired.
pub(super) fn retiring(view: &ZoneView, host: Host) -> bool {
    let entry = view.directory.host(host);
    entry.is_some_and(|entry| entry.state != DirectoryState::Active)
}

/// DRAIN-YIELDS: whether `host`, draining or retired in the directory, yields the census slot of `records`' shard.
/// It yields with no live attach of the active volume, and with a live attach that `Zone::ends` would end
/// (`reclaimable`: the record holds `E > 0` and names the host neither owner nor standby) and `end_ready` refuses,
/// which takes no end from the host's retirement: `Zone::ends` ends such an attach only once it is stuck, and
/// then only where its end has an instance to bind, so the host yields the slot while the attach stands live.
/// A live attach `end_ready` admits holds the slot until its end is recorded, and the owner's
/// and the named standby's live attaches hold it. `Zone::slot_failed` and the reservation's loss evidence
/// (`Tick::lost` in `zone_loop::actuate`) read this one rule, so the reservation moves the slot the plan read as
/// failed.
pub(super) fn drained(view: &ZoneView, records: &ShardRecords, host: Host) -> bool {
    let (record, volume) = (&records.record, &records.active);
    let unended = || {
        reclaimable(record, host)
            && (end_ready(volume, host).is_none() || end_deferred(view, records, host))
    };
    retiring(view, host) && (volume.live(host).is_none() || unended())
}

/// Whether `report` holds, for `record`'s shard and active volume, the entry of a waiting process whose check of its
/// host-local record refuses (`VolumeEntry::local_refused`). `Zone::waits`, `Zone::slot_failed`, the reservation's
/// loss evidence (`Tick::lost` in `zone_loop::actuate`) and the silent reading (`ZoneLoop::silent`) read this one
/// rule.
pub(super) fn refuses(report: Option<&HostReport>, record: &ShardRecord) -> bool {
    let stated = |entry: &VolumeEntry| {
        (entry.shard, entry.volume) == (record.shard, record.active) && entry.local_refused()
    };
    report.is_some_and(|report| report.entries.iter().any(stated))
}

fn borrows(records: &ShardRecords, host: Host) -> bool {
    attacher(records) == Some(host) && records.active.live(host).is_none()
}

pub(super) fn outgrown(view: &ZoneView, records: &ShardRecords, host: Host) -> bool {
    let found = view.hosts.iter().find(|view| view.entry.host == host);
    let report = found.and_then(|view| view.report.as_ref());
    let gauge = report.map(|report| report.host.headroom.attachments);
    let full = gauge.is_some_and(|gauge| gauge != Gauge::Unavailable && !room(gauge, 0));
    full && borrows(records, host)
}

/// `items` as a list that takes one allocation, of `bound` entries, at its first item, and none for no item.
/// `bound` is the count the caller expects `items` to stay within; past it the list grows as any list does. A list
/// collected from a filter starts at four entries and doubles: a reallocation at the fifth, ninth and seventeenth
/// item.
pub(super) fn presized<T>(bound: usize, items: impl Iterator<Item = T>) -> Vec<T> {
    let mut items = items;
    let Some(first) = items.next() else {
        return Vec::new();
    };
    let mut list = Vec::with_capacity(bound);
    list.push(first);
    list.extend(items);
    list
}

fn free(gauge: Gauge) -> u64 {
    match gauge {
        Gauge::Known { used, limit } => limit.get().saturating_sub(used),
        Gauge::Unavailable => 0,
    }
}

#[derive(Clone, Copy, Default)]
struct Roles {
    named: usize,
    owned: usize,
    designated: usize,
    /// The displaced designations among `designated`: the shard's census entry names another host and the standby
    /// holds a live attach of the active volume, the record-side condition under which `Zone::incumbent` gives the
    /// entry of a failed host to that standby alone. A named standby with no live attach there takes no reclaim, so
    /// its designation is not displaced.
    displaced: usize,
}

#[derive(Default)]
struct Tally {
    named: BTreeMap<Host, usize>,
    /// The reservations among `named` that turn the host's designation by their shard into its census entry.
    converted: BTreeMap<Host, usize>,
    /// The reservations among `converted` that are reclaims (`Zone::reclaims`).
    reclaimed: BTreeMap<Host, usize>,
    owed: BTreeMap<Host, u64>,
    added: usize,
}

impl Tally {
    fn named(&self, host: Host) -> usize {
        self.named.get(&host).copied().unwrap_or_default()
    }

    fn converted(&self, host: Host) -> usize {
        self.converted.get(&host).copied().unwrap_or_default()
    }

    fn reclaimed(&self, host: Host) -> usize {
        self.reclaimed.get(&host).copied().unwrap_or_default()
    }

    fn owed(&self, host: Host) -> u64 {
        self.owed.get(&host).copied().unwrap_or_default()
    }
}

fn fresh(view: &HostView, fresh_us: u64) -> bool {
    view.advanced_us.is_some() && view.held_us <= fresh_us
}

fn probes(view: &HostView, fresh_us: u64, named: bool) -> bool {
    #[cfg(test)]
    let (counted, retired_silent) = (LOST_PROBERS_COUNTED.get(), RUNNING_RETIRED_SILENT.get());
    #[cfg(not(test))]
    let (counted, retired_silent) = (false, false);
    let retired = view.entry.state == DirectoryState::Retired;
    let retired_prober = retired && view.entry.placed(named) && !view.down;
    let silent = view.verdict == HostEvidence::Lost && !(retired_prober && !retired_silent);
    let unreporting = view.verdict == HostEvidence::Unknown && gone(view, fresh_us);
    let suspecting = fresh(view, fresh_us) && suspects_itself(view);
    counted || !(silent || unreporting || suspecting)
}

pub(super) struct Zone<'a> {
    view: &'a ZoneView,
    /// The view's shards, ascending by shard, which the standby credit looks a shard's record up in.
    ordered: &'a [&'a ShardView],
    census: &'a Census,
    bounds: &'a ZoneBounds,
    warming: bool,
    hosts: BTreeMap<Host, &'a HostView>,
    probers: BTreeMap<u32, u32>,
    recorded: BTreeSet<Host>,
    roles: BTreeMap<Host, Roles>,
    /// The shards whose record names a standby that their census entry does not name, with that standby.
    designations: BTreeSet<(Shard, Host)>,
    /// The displaced designations among `designations`, which `Roles::displaced` counts by host.
    displaced: BTreeSet<(Shard, Host)>,
    unread: usize,
    peers: Vec<Peer>,
    stated: Stated,
    owing: BTreeMap<Host, u64>,
    debts: &'a Debts,
    now_us: u64,
    exposure: &'a Exposure,
    /// The loop's restart read is owed (`Debts::unread`), so every host owes every slot.
    unrecalled: bool,
    stuck: &'a BTreeSet<(VolumeId, u32)>,
    overdue: &'a BTreeSet<(VolumeId, u32)>,
    silent: &'a BTreeSet<Shard>,
    taking: &'a BTreeSet<Shard>,
    orphaned: &'a BTreeSet<Shard>,
    due: &'a BTreeSet<Shard>,
    slots: &'a Slots,
    units: &'a [(Shard, Host, Target)],
    withheld: &'a BTreeMap<Shard, Host>,
    unissued: &'a Unissued,
    moving: &'a Moves,
    unproven: &'a BTreeSet<Host>,
    lapsed: &'a BTreeSet<Shard>,
    kept: &'a BTreeSet<Shard>,
    stalled: &'a BTreeSet<Shard>,
    /// END-BINDS: an `End` of each stuck entry `Zone::ends` has left out so far because its end has no instance
    /// to bind, in the order it met them: by rising shard number and by attach in entry order, since `plan`
    /// calls `Zone::ends` once for each shard it read, ascending by shard. `Zone::ends_stuck` is the one place
    /// that adds to it, and `plan` takes it for `Plan::refused` behind the last call of `Zone::ends`. `plan`
    /// takes it and leaves the `Zone` whole, so the `Zone` is dropped by its one drop and not field by field
    /// inside `plan`.
    refused: Vec<Step>,
    mismatched: Vec<Step>,
    capped: Vec<Step>,
    strays: Vec<Step>,
    relisted: Vec<Step>,
    deferred: Vec<Step>,
    stood: Vec<Step>,
    awaited: Vec<Step>,
    picks: Picks,
    replacing: &'a BTreeSet<Shard>,
    granted: BTreeSet<Shard>,
}

impl<'a> Zone<'a> {
    pub(super) fn new(
        view: &'a ZoneView,
        ordered: &'a [&'a ShardView],
        census: &'a Census,
        context: &Context<'a>,
    ) -> Self {
        let bounds = context.bounds;
        let mut roles: BTreeMap<Host, Roles> = BTreeMap::new();
        for (_, entry) in census.entries() {
            roles.entry(entry.host).or_default().named += 1;
        }
        let mut designations = BTreeSet::new();
        let mut displaced = BTreeSet::new();
        let mut recorded = BTreeSet::new();
        let mut unread = 0;
        for shard in &view.shards {
            unread += usize::from(shard.unread(census));
            let Ok(Some(records)) = &shard.records else {
                continue;
            };
            let record = &records.record;
            recorded.extend([Some(record.owner), record.standby].into_iter().flatten());
            roles.entry(record.owner).or_default().owned += 1;
            let slot = census.slot(record.shard).map(|slot| slot.host);
            if let Some(standby) = record.standby.filter(|&standby| slot != Some(standby)) {
                let roles = roles.entry(standby).or_default();
                roles.designated += 1;
                designations.insert((record.shard, standby));
                if slot.is_some() && records.active.live(standby).is_some() {
                    roles.displaced += 1;
                    displaced.insert((record.shard, standby));
                }
            }
            let future = attacher(records).or_else(|| destined(view, records));
            let future = future.filter(|_| !retired(records));
            if let Some(host) = future.filter(|&host| host != record.owner) {
                roles.entry(host).or_default().designated += 1;
            }
        }
        let hosts = (view.hosts.iter())
            .map(|host| (host.entry.host, host))
            .collect();
        let mut probers: BTreeMap<u32, u32> = BTreeMap::new();
        let named = |host: &HostView| unread > 0 || recorded.contains(&host.entry.host);
        let probing = |host: &&HostView| probes(host, bounds.fresh_us(), named(host));
        for host in view.hosts.iter().filter(probing) {
            *probers.entry(host.entry.placement.partition.0).or_default() += 1;
        }
        Self {
            view,
            ordered,
            census,
            bounds,
            warming: context.warming,
            hosts,
            probers,
            recorded,
            roles,
            designations,
            displaced,
            unread,
            peers: view.directory.peers(),
            stated: Stated::of(&view.hosts),
            owing: (context.debts).by_host(context.now_us, context.bounds.config().debt_max_us),
            debts: context.debts,
            now_us: context.now_us,
            exposure: context.exposure,
            unrecalled: context.debts.unread(),
            stuck: context.stuck,
            overdue: context.overdue,
            silent: context.silent,
            taking: context.taking,
            orphaned: context.orphaned,
            due: context.due,
            slots: context.slots,
            units: context.units,
            withheld: context.withheld,
            unissued: context.unissued,
            moving: context.moving,
            unproven: context.unproven,
            lapsed: context.lapsed,
            kept: context.kept,
            stalled: context.stalled,
            refused: Vec::new(),
            mismatched: Vec::new(),
            capped: Vec::new(),
            strays: Vec::new(),
            relisted: Vec::new(),
            deferred: Vec::new(),
            stood: Vec::new(),
            awaited: Vec::new(),
            picks: Picks::new(),
            replacing: context.replacing,
            granted: BTreeSet::new(),
        }
    }

    /// The attachment slots `host` owes for its debts (ATTACH-DEBT): every slot while the restart read is owed,
    /// when a debt may stand that the loop has not read.
    fn owing(&self, host: Host) -> u64 {
        match self.unrecalled {
            true => u64::MAX,
            false => self.owing.get(&host).copied().unwrap_or_default(),
        }
    }

    /// `owing_beside` counts the slots other volumes' debts charge `host`, or every slot while the restart read
    /// is owed. `placed`'s own debt already accounts for its attachment on the host `Debts::retry` names.
    /// `placed`'s debt marked `retried` counts with the other volumes' debts.
    fn owing_beside(&self, host: Host, placed: Option<VolumeId>) -> u64 {
        let max_us = self.bounds.config().debt_max_us;
        let retry = |volume| self.debts.retry(volume, self.now_us, max_us);
        let own = !self.unrecalled && placed.and_then(retry) == Some(host);
        self.owing(host).saturating_sub(u64::from(own))
    }

    fn verdict(&self, host: Host) -> HostEvidence {
        self.hosts
            .get(&host)
            .map_or(HostEvidence::Unknown, |view| view.verdict)
    }

    fn lost(&self, host: Host) -> bool {
        self.verdict(host) == HostEvidence::Lost
    }

    fn nominated(&self, records: &ShardRecords, standby: Host, host: Host) -> bool {
        let view = self.hosts.get(&standby);
        let silent = self.silent.contains(&records.record.shard);
        view.is_some_and(|view| {
            fence_ends(self.bounds, self.view, (view, silent), records, host, 0)
        })
    }

    fn unconfirmed(&self, record: &ShardRecord, host: Host) -> bool {
        let verdict = self.verdict(host);
        host != record.owner && matches!(verdict, HostEvidence::Unknown | HostEvidence::Conflict)
    }

    fn cap(&self) -> usize {
        self.bounds.config().population_cap
    }

    fn roles(&self, host: Host, shard: Shard) -> Roles {
        let mut roles = self.roles.get(&host).copied().unwrap_or_default();
        if self
            .census
            .slot(shard)
            .is_some_and(|slot| slot.host == host)
        {
            roles.named -= 1;
        }
        if self.designations.contains(&(shard, host)) {
            roles.designated -= 1;
            roles.displaced -= usize::from(self.displaced.contains(&(shard, host)));
        }
        roles
    }

    /// Whether `host` takes the census entry of `shard` under `standbys_per_host_max` and `host_roles_max`. A
    /// reservation that turns the host's designation into its census entry counts once toward each limit.
    ///
    /// `standbys_per_host_max` counts the host's entries and the tally's reservations. For a reservation that raises
    /// the sum of the host's entries and displaced designations (`Roles::displaced`), the limit also counts the
    /// displaced designations and every unread shard, whose record may hold one. A reservation of the host's own
    /// entry at a new target and a reclaim keep that sum, so they are held to the entries alone.
    fn fits(&self, host: Host, shard: Shard, tally: &Tally) -> bool {
        let config = self.bounds.config();
        let roles_max = self.view.directory.host_roles_max().get() as usize;
        let roles = self.roles(host, shard);
        let named = roles.named + tally.named(host);
        let own = (self.census.slot(shard)).is_some_and(|slot| slot.host == host);
        let kept = if own || self.reclaims(host, shard) {
            0
        } else {
            roles.displaced.saturating_sub(tally.reclaimed(host)) + self.unread
        };
        let held = (named + roles.owned + roles.designated).saturating_sub(tally.converted(host));
        named + kept < config.standbys_per_host_max as usize && held + self.unread < roles_max
    }

    /// Whether a reservation of `shard`'s census entry for `host` is a reclaim: the shard's record names `host` its
    /// standby and that designation is displaced (`Roles::displaced`), the census entry naming another host while
    /// `host` holds a live attach of the active volume.
    fn reclaims(&self, host: Host, shard: Shard) -> bool {
        self.displaced.contains(&(shard, host))
    }

    fn headroom(
        &self,
        view: &HostView,
        record: &ShardRecord,
        attach: Attach,
        tally: &Tally,
    ) -> bool {
        let Some(report) = view.report.as_ref() else {
            return false;
        };
        let headroom = report.host.headroom;
        let host = view.entry.host;
        let shard = record.shard;
        let owed = || {
            (self
                .census
                .pending(Some(shard), report, |held| active_in(self.ordered, held)))
            .saturating_add(self.owing(host))
            .saturating_add(tally.owed(host))
        };
        let attaches = || room(headroom.attachments, 0) && room(headroom.attachments, owed());
        let credited = || lists_standby(report, shard.get(), record.active);
        room(headroom.recovery, 0)
            && match attach {
                _ if self.unrecalled => false,
                Attach::Live if self.owing(host) == 0 => true,
                Attach::Live if credited() => room(headroom.attachments, owed().saturating_sub(1)),
                Attach::Live | Attach::Open | Attach::Closed => attaches(),
            }
    }

    fn listed(&self, records: &ShardRecords, host: Host) -> Option<bool> {
        let instance = self.view.directory.host(host)?.instance;
        self.shows(records, instance)
    }

    fn records_next(&self, records: &ShardRecords, host: Host) -> bool {
        let Some(row) = self.view.directory.host(host) else {
            return true;
        };
        let listing = self.view.listing(records.record.active);
        let opens = match self.hosts.get(&host) {
            Some(view) => self.opens(view, listing),
            None => listing.is_some_and(|ids| ids.iter().all(|id| id != row.instance.as_str())),
        };
        opens && !self.moving.holds(host) && self.unlisted(records, host).is_none()
    }

    fn unlisted(&self, records: &ShardRecords, host: Host) -> Option<Parked> {
        let volume = &records.active;
        if volume.live(host).is_some() {
            return None;
        }
        let row = self.view.directory.host(host)?;
        let listing = self.view.listing(volume.volume)?;
        if listing.iter().any(|id| id == row.instance.as_str()) {
            return None;
        }
        let fill = self.fill(volume, listing);
        self.parks(&fill, records, row, listing)
    }

    fn fill<'r>(&self, volume: &'r VolumeRecord, listing: &[String]) -> Fill<'r> {
        let unbound = |(seq, _): (u32, Host)| {
            (volume.event(seq)).is_some_and(|event| event.instance.is_none())
        };
        if !volume.live_attaches().any(unbound) && bindings_hold(volume) {
            return Fill::Stored(volume);
        }
        let stated = self.stated.rows();
        let misstated = || reconcile::fills_misstated(volume, &self.peers, Some(listing), stated);
        match bind_listed(volume, &self.peers, Some(listing), stated) {
            Ok(_) if misstated() => Fill::Misstated,
            Ok(filled) => Fill::Bound(filled),
            Err(ReconcileError::RowUnlisted) => Fill::Unlisted,
            Err(_) => Fill::Unfilled,
        }
    }

    fn candidate(&self, host: Host) -> (Host, Option<InstanceId>) {
        let row = self.view.directory.host(host);
        (host, row.map(|row| row.instance))
    }

    fn closed(&self, records: &ShardRecords, host: Host) -> Option<Closed> {
        let (record, volume) = (&records.record, &records.active);
        let candidate = self.candidate(host);
        let closed = Closed::reserving(volume, record, candidate, self.bounds.bounds());
        let crowds = || pending(records).is_some() && attach_crowds(volume, record, candidate);
        closed.or_else(|| crowds().then_some(Closed::EntryCap))
    }

    fn attaches(&self, records: &ShardRecords, host: Host) -> Attach {
        match (self.closed(records, host), records.active.live(host)) {
            (Some(_), _) => Attach::Closed,
            (None, Some(_)) => Attach::Live,
            (None, None) => Attach::Open,
        }
    }

    fn parks(
        &self,
        fill: &Fill<'_>,
        records: &ShardRecords,
        row: &HostEntry,
        listing: &[String],
    ) -> Option<Parked> {
        let taken = |filled: &VolumeRecord| {
            let unmarked =
                || !attaches_alone(records, filled) && self.tight(filled, records, row, listing);
            let taken = bound(filled, row.instance) || !sheds(filled, row.host, listing);
            let capped = || unmarked().then_some(Parked::Capped);
            taken.then_some(Parked::Listed).or_else(capped)
        };
        let stated = || {
            let misstated = self.stated.misstates(row.host, row.instance);
            misstated.then_some(Parked::Stated)
        };
        match fill {
            Fill::Stored(filled) => stated().or_else(|| taken(filled)),
            Fill::Bound(filled) => stated().or_else(|| taken(filled)),
            Fill::Misstated => Some(Parked::Stated),
            Fill::Unlisted | Fill::Unfilled => Some(Parked::Listed),
        }
    }

    fn tight(
        &self,
        filled: &VolumeRecord,
        records: &ShardRecords,
        row: &HostEntry,
        listing: &[String],
    ) -> bool {
        let entry = (row.host, Some(row.instance));
        let fence = (
            &records.record,
            attaches_alone(records, filled),
            &self.peers[..],
        );
        let shed = shed_of(filled, entry, fence, Some(listing), self.stated.rows());
        shed.is_ok_and(|shed| !shed.roomy)
    }

    /// `row_bound` returns whether an attach or ended entry of `volume` binds the instance the directory lists for
    /// `host`. The planner skips an open attach when an existing entry binds `host`'s directory instance.
    fn row_bound(&self, volume: &VolumeRecord, host: Host) -> bool {
        let row = self.view.directory.host(host);
        row.is_some_and(|row| bound(volume, row.instance))
    }

    fn end_misstated(&self, volume: &VolumeRecord, host: Host) -> bool {
        let listing = self.view.listing(volume.volume);
        let stated = self.stated.rows();
        end_ready(volume, host).is_none()
            && listing.is_some_and(|ids| end_misstated(volume, &self.peers, ids, stated, host))
    }

    /// BIND-LISTED for the `End` of `host`, over every directory row, which `ZoneLoop::end` hands
    /// `Reconciler::end_attach_bound`. A row from another zone can fill an unbound entry during `End`.
    /// `ZoneLoop::binding` uses `Directory::host` to look up the ending host's instance across zones.
    /// The survey builds one `HostView` per `Directory::zone_hosts` row.
    fn end_unlisted(&self, volume: &VolumeRecord, host: Host) -> bool {
        let listing = self.view.listing(volume.volume);
        let stated = self.stated.rows();
        listing.is_some_and(|listing| end_refused(volume, &self.peers, listing, stated, host))
    }

    fn end_waits(&self, volume: &VolumeRecord, host: Host) -> bool {
        end_ready(volume, host).is_none() && self.view.listing(volume.volume).is_none()
    }

    fn shows(&self, records: &ShardRecords, instance: InstanceId) -> Option<bool> {
        let ids = self.view.listing(records.record.active)?;
        Some(ids.iter().any(|id| id == instance.as_str()))
    }

    fn opens(&self, view: &HostView, listing: Option<&[String]>) -> bool {
        self.vacant(view, listing) && !self.disowned(view.entry.host)
    }

    /// Whether `view`'s host can take a new attach entry: its report's era is `MIN_ERA` or later and `listing`, the
    /// active volume's readable listing, omits its directory instance.
    fn vacant(&self, view: &HostView, listing: Option<&[String]>) -> bool {
        let era = view.report.as_ref().map(|report| report.host.build.era);
        let instance = self
            .view
            .directory
            .host(view.entry.host)
            .map(|entry| entry.instance);
        let unlisted = listing
            .zip(instance)
            .is_some_and(|(ids, instance)| ids.iter().all(|id| id != instance.as_str()));
        era.is_none_or(|era| era >= MIN_ERA) && unlisted
    }

    fn disowned(&self, host: Host) -> bool {
        let row = self.view.directory.host(host);
        row.is_some_and(|row| self.stated.misstates(host, row.instance))
    }

    fn record_misstated(
        &self,
        volume: &VolumeRecord,
        host: Host,
        listing: Option<&[String]>,
    ) -> bool {
        let Some(row) = self.view.directory.host(host) else {
            return false;
        };
        let binding = Binding {
            instance: row.instance,
            unbound: &self.peers,
            listing,
            stated: self.stated.rows(),
        };
        let recorded = || bind_stated(volume, host, &binding);
        bind_misstated(volume, host, &binding)
            || matches!(recorded(), Err(ReconcileError::RowMismatch))
    }

    /// Only the owner reaches the device of an `Instance` or `Attached` record ([`standbys::need`]). A `Shared` record
    /// needs a live named standby attached to the active volume whose reports show its process waiting
    /// (SILENT-STANDBY). When the survey reads the active volume's listing whole, that listing must include the
    /// standby host's directory instance (LISTED-STANDBY).
    fn protected(&self, records: &ShardRecords) -> bool {
        let record = &records.record;
        record.reach != Reach::Shared
            || record.standby.is_some_and(|standby| {
                self.verdict(standby) == HostEvidence::Live
                    && !standbys::standby_ended(record, &records.active, standby)
                    && !unfinished(records, standby)
                    && self.silent(records).is_none()
                    && self.omitted(records).is_none()
            })
    }

    fn resumes(&self, records: &ShardRecords) -> bool {
        let record = &records.record;
        let omitted = self.omitted(records);
        let helped = omitted.is_some() && self.withheld.get(&record.shard) == omitted.as_ref();
        omitted.is_none() || (self.verdict(record.owner) == HostEvidence::Live && !helped)
    }

    fn omitted(&self, records: &ShardRecords) -> Option<Host> {
        let record = &records.record;
        let attached = |standby: Host| {
            self.verdict(standby) == HostEvidence::Live
                && !standbys::standby_ended(record, &records.active, standby)
                && !unfinished(records, standby)
        };
        let standby = record.standby.filter(|_| record.reach == Reach::Shared)?;
        (attached(standby) && self.listed(records, standby) == Some(false)).then_some(standby)
    }

    /// SILENT-STANDBY: the record's standby where its shard is in the context's silent set.
    fn silent(&self, records: &ShardRecords) -> Option<Host> {
        let record = &records.record;
        let kept = || {
            let held = || self.quorum_unreachable(record) || self.fence_capped(records);
            self.lost(record.owner) && held()
        };
        (record.standby).filter(|_| self.silent.contains(&record.shard) && !kept())
    }

    fn succeeds(&self, records: &ShardRecords) -> bool {
        self.lost(records.record.owner) && self.silent(records).is_some()
    }

    fn tried(&self, records: &ShardRecords, host: Host) -> bool {
        self.succeeds(records) && records.active.latest(host).is_some()
    }

    fn sealed_wait(&self, records: &ShardRecords, host: Host) -> bool {
        let report = (self.hosts.get(&host)).and_then(|view| view.report.as_ref());
        waits_on(report, records.record.shard, records.record.active)
    }

    fn waits(&self, records: &ShardRecords, host: Host) -> bool {
        let record = &records.record;
        let named = (record.standby).is_some_and(|named| named != host);
        let paired = records.active.enrolled(host).is_some();
        let asked = named && paired;
        let report = (self.hosts.get(&host)).and_then(|view| view.report.as_ref());
        let blind = paired && blind_on(report, record.shard, record.active);
        !self.refuses(records, host) && !blind && (!asked || self.sealed_wait(records, host))
    }

    fn timed_out(&self, records: &ShardRecords, host: Host) -> bool {
        let record = &records.record;
        if !self.slots.failed(record.shard, host) {
            return false;
        }
        let named = record.standby == Some(host) && records.active.enrolled(host).is_some();
        // LISTED-STANDBY: beside a live owner, the slot's clock fails an enrolled named standby that a whole
        // listing omits.
        let taking = self.taking.contains(&record.shard);
        let failed_us = self.slots.failed_us(record.shard, host).unwrap_or(0);
        let since_us = self.now_us.saturating_sub(failed_us);
        !named || unlisted_standby(self.bounds, self.view, records, host, (since_us, taking))
    }

    fn unhealthy(&self, host: Host) -> bool {
        (self.hosts.get(&host)).is_some_and(|view| view.unhealthy >= UNHEALTHY_REPORTS)
    }

    fn refuses(&self, records: &ShardRecords, host: Host) -> bool {
        let report = (self.hosts.get(&host)).and_then(|view| view.report.as_deref());
        refuses(report, &records.record)
    }

    fn name_silent(&self, plan: &mut ShardPlan, records: &ShardRecords, standby: Host) {
        if self.lost(records.record.owner) {
            plan.blocker = (self.standby_side(records)).or(Some(Blocker::StandbyStalled));
            if !matches!(plan.state, ShardState::Enrolling { .. }) {
                (plan.state, plan.closed) = (ShardState::Protected, None);
            }
            return;
        }
        plan.name_silent();
        let live = self.verdict(standby) == HostEvidence::Live;
        if plan.state == ShardState::StandbySilent && live && self.unhealthy(standby) {
            plan.state = ShardState::StandbyUnhealthy;
        }
    }

    fn paused(&self, records: &ShardRecords) -> bool {
        self.slots.doubted(records.record.shard)
    }

    /// For the shard's census entry, [`displaced`] identifies the SLOT-HOST.
    fn displaced(&self, records: &ShardRecords) -> Option<Host> {
        let shard = records.record.shard;
        displaced(
            self.view,
            records,
            self.census.slot(shard),
            self.silent.contains(&shard),
        )
    }

    /// Whether `host` has failed for the census slot of `records`' shard: it reads `Lost`, its own entries close its
    /// attach of the active volume, it yields the slot under DRAIN-YIELDS (`drained`), it is the shard's silent
    /// standby (SILENT-STANDBY), it stands at the unhealthy count while the record names another standby or none, or
    /// its held report states a refused check of its host-local record for the shard (`refuses`).
    fn slot_failed(&self, records: &ShardRecords, host: Host) -> bool {
        self.lost(host)
            || standbys::own_entry_closed(&records.active, host)
            || drained(self.view, records, host)
            || outgrown(self.view, records, host)
            || self.silent(records) == Some(host)
            || self.timed_out(records, host)
            || (records.record.standby != Some(host) && self.unhealthy(host))
            || self.refuses(records, host)
    }

    /// What the shard's census slot reads of the in-flight units of `enroll_inflight_max`, with the slot: `None`
    /// where it can hold none. It can hold one where the slot is at the record's
    /// target, its host has not failed and the shard is not `stalled`, and a host the record names standby still
    /// needs enrollment, its live attach or the attach it records next holding no enrolled pair and no `Closed`
    /// bound on a volume that accepts census reservations, and its live attach standing outside the context's stuck
    /// and overdue sets. A slot host that is enrolled beside another named standby holds an in-flight unit only
    /// while its held report contains its wait entry for the shard and its active volume. A named standby's attach is
    /// never ended as stuck and takes requests past the stuck bound, so its entry in either set is what returns its
    /// unit to the tick's other starts. Such a slot keeps its unit where the context's units hold it, and asks for
    /// one otherwise (UNITS): a clause that fails on one survey and holds on a later one gives the slot no unit
    /// back by itself. The invariant this keeps is the limit: a slot is counted only by its reservation, which
    /// `Zone::admit` took under the limit, or by a unit `plan` found free.
    fn holds_slot(&self, records: &ShardRecords) -> Option<(standbys::Entry, Claim)> {
        let record = &records.record;
        let volume = &records.active;
        // HOLD-UNDER-NAMED-SHARD: no step enrolls a standby on a volume whose record names another shard, so a
        // slot written before the name landed claims no unit. The slot itself stays in the census, with its place
        // under the population cap: `Census::released` keeps it while the shard record holds its `(g, owner, E)`
        // or names a standby. Behind a move of that target, for a shard the directory lists, `Zone::releasing`
        // plans its release only once its host is the record's owner, reads lost or holds a closed entry of the
        // volume, which another live host that never attached does not; for a shard the directory omits,
        // `Zone::release_outside` plans the release with no such test.
        if foreign(volume, record.shard) {
            return None;
        }
        let waited = |host| {
            let entry = volume.live(host).map(|seq| (volume.volume, seq));
            entry.is_some_and(|entry| self.stuck.contains(&entry) || self.overdue.contains(&entry))
        };
        let enrolling = |host| {
            volume.enrolled(host).is_none()
                && reservable(volume)
                && self.closed(records, host).is_none()
                && !waited(host)
        };
        let idle = |host: Host| {
            (record.standby).is_some_and(|named| named != host)
                && volume.enrolled(host).is_some()
                && !self.sealed_wait(records, host)
        };
        let slot = self.census.slot(record.shard).filter(|slot| {
            record.reach == Reach::Shared
                && slot.target == Target::of(record)
                && !self.slot_failed(records, slot.host)
                && (record.standby != Some(slot.host)
                    || (enrolling(slot.host) && !self.unconfirmed(record, slot.host)))
                && !self.stalled(records)
                && (volume.live(slot.host).is_some() || self.records_next(records, slot.host))
                && !(self.hosts.get(&slot.host))
                    .is_some_and(|view| Self::unwithdrawn(view, records))
                && !(self.hosts.get(&slot.host)).is_some_and(|view| self.undated(view, records))
                && !idle(slot.host)
                && !self.slots.unready(record.shard, slot.host)
        })?;
        let kept = (self.units).contains(&(record.shard, slot.host, slot.target));
        Some((slot, if kept { Claim::Kept } else { Claim::Asks }))
    }

    /// SLOT-HOST: a displaced shard whose entry host holds no live attach and that `choose` refuses holds no
    /// in-flight unit, so its refusal leaves the unit to other starts.
    fn stalled(&self, records: &ShardRecords) -> bool {
        self.displaced(records).is_some_and(|host| {
            records.active.live(host).is_none()
                && !self.slot_failed(records, host)
                && (self.choose(records, Need::Standby, Some(host), &Tally::default())).is_err()
        })
    }

    fn owner_entry(records: &ShardRecords) -> Option<&VolumeEntry> {
        let record = &records.record;
        let owned = |(host, entry): &&(Host, VolumeEntry)| {
            *host == record.owner && entry.volume == record.active
        };
        records.entries.iter().find(owned).map(|(_, entry)| entry)
    }

    fn host_side(&self, records: &ShardRecords, owner: Option<&VolumeEntry>) -> Option<Blocker> {
        owner_side(records, owner).or_else(|| self.standby_side(records))
    }

    /// The named standby's host-side blocker: `SelfSuspect` while its fresh report shows a self-suspicion dwell and
    /// the owner reads other than live or reports itself unhealthy.
    fn standby_side(&self, records: &ShardRecords) -> Option<Blocker> {
        let record = &records.record;
        let standby = record.standby.and_then(|standby| self.hosts.get(&standby));
        let live = standby.filter(|view| view.verdict == HostEvidence::Live);
        let report = live.and_then(|view| view.report.as_ref());
        let suspecting = report.and_then(|report| report.host.detector.self_suspect_us);
        let owner = self.hosts.get(&record.owner);
        let unhealthy = (owner.and_then(|view| view.report.as_ref()))
            .is_some_and(|report| report.host.health == Some(HostHealth::Unhealthy));
        let takes_over = self.verdict(record.owner) != HostEvidence::Live || unhealthy;
        (takes_over && suspecting.is_some_and(|left| left > 0)).then_some(Blocker::SelfSuspect)
    }

    fn quorum_unreachable(&self, record: &ShardRecord) -> bool {
        let fresh_us = self.bounds.fresh_us();
        let owner = self.hosts.get(&record.owner);
        let gone = owner.is_some_and(|owner| gone(owner, fresh_us));
        gone && (record.standby).is_some_and(|standby| self.probers_short(record.owner, standby))
    }

    /// QUORUM-PREMISE: true when the possible probers of `standby` span fewer than [`QUORUM_MIN`] partitions, where
    /// `standby` is the named standby of a shard that `owner` owns or a candidate for that role.
    /// `Zone::choose_under` and `Zone::quorum_unreachable` share this partition-threshold test.
    fn probers_short(&self, owner: Host, standby: Host) -> bool {
        let Some(owner) = self.hosts.get(&owner) else {
            return false;
        };
        let partition = |view: &&HostView| view.entry.placement.partition.0;
        let apart = partition(owner);
        let named = |view: &&HostView| self.unread > 0 || self.recorded.contains(&view.entry.host);
        let fresh_us = self.bounds.fresh_us();
        let standby = self.hosts.get(&standby);
        let standby = standby.filter(|view| probes(view, fresh_us, named(view)));
        let own = standby.map(partition);
        let spans = |(&at, &hosts): (&u32, &u32)| at != apart && hosts > u32::from(own == Some(at));
        let spanned = self.probers.iter().filter(|&entry| spans(entry));
        spanned.take(QUORUM_MIN).count() < QUORUM_MIN
    }

    /// The blocker of a `Protected` shard: under QUORUM-PREMISE the standby's own `SelfSuspect`, else
    /// `QuorumUnreachable`.
    fn protected_blocker(
        &self,
        records: &ShardRecords,
        host_side: Option<Blocker>,
    ) -> Option<Blocker> {
        let record = &records.record;
        if self.quorum_unreachable(record) {
            let named = self.standby_side(records);
            return named.or(Some(Blocker::QuorumUnreachable));
        }
        if self.orphaned(records) {
            return Some(Blocker::StandbyStalled);
        }
        host_side.or_else(|| self.owner_retired(record))
    }

    fn owner_retired(&self, record: &ShardRecord) -> Option<Blocker> {
        let owner = self.view.directory.host(record.owner);
        let retired = owner.is_some_and(|row| row.state == DirectoryState::Retired);
        (record.reach != Reach::Shared && retired).then_some(Blocker::OwnerRetired)
    }

    fn orphaned(&self, records: &ShardRecords) -> bool {
        let record = &records.record;
        if self.due.contains(&record.shard) {
            return true;
        }
        if self.verdict(record.owner) != HostEvidence::Lost {
            return false;
        }
        let standby = record.standby.and_then(|standby| self.hosts.get(&standby));
        let live = standby.filter(|view| view.verdict == HostEvidence::Live);
        let report = live.and_then(|view| view.report.as_ref());
        let untrusted =
            report.is_some_and(|report| report.host.detector.clock == Some(ClockTrust::Untrusted));
        untrusted || self.orphaned.contains(&record.shard)
    }

    fn fence_capped(&self, records: &ShardRecords) -> bool {
        let (record, volume) = (&records.record, &records.active);
        let owner = record.owner;
        let shared = record.reach == Reach::Shared && volume.volume == record.active;
        let standby = (record.standby).filter(|&host| volume.enrolled(host).is_some());
        let listing = self.view.listing(record.active);
        let attached = (volume.latest(owner)).filter(|(_, event)| event.kind == EventKind::Attach);
        let (Some(standby), Some(listing), Some((_, event))) = (standby, listing, attached) else {
            return false;
        };
        if !shared || record.attempts == 0 || foreign(volume, record.shard) {
            return false;
        }
        let row = || self.view.directory.host(owner).map(|row| row.instance);
        let own = event.instance.or_else(row);
        !reconcile::rows_spare(volume, 0)
            && !reconcile::mark_room(volume, (standby, owner), own, &self.peers, listing)
    }

    /// DEVICE-HOLD-GUARD: true while another attached host reports a device hold ([`holds_at_device`]) for the shard's
    /// active volume and the owner is unresolved. A matched hold (`ShardRecords::held` or `ShardRecords::unsent`)
    /// resolves the owner. Every other owner is unresolved while its entry is absent, is a device hold under
    /// [`holds_at_device`], is the final entry of a hold on a `collided` or `metadata-failed` load, or is non-serving
    /// with phase `None`, `Starting` or `Recovering`. The guard still checks a deposed host for a device hold after
    /// the takeover fence ends its entry and records the mark's `Detach`.
    fn device_guard(&self, records: &ShardRecords, owner: Option<&VolumeEntry>) -> bool {
        let record = &records.record;
        let matched = records.held || records.unsent;
        let unresolved = !matched
            && owner.is_none_or(|entry| {
                let early = matches!(
                    entry.phase,
                    None | Some(OwnerPhase::Starting | OwnerPhase::Recovering)
                );
                holds_at_device(entry) || entry.held_unrefused_load() || (early && !serving(entry))
            });
        let active = &records.active;
        let attached = (active.hosts_with_attach_event())
            .filter(|&host| active.live(host).is_some() || active.deposed(host).is_some());
        let mut others = attached.filter(|&host| host != record.owner);
        unresolved && others.any(|host| self.holds_device(host, records))
    }

    /// Whether `host`'s last accepted report holds the device-failure hold on `records`' shard and active volume.
    fn holds_device(&self, host: Host, records: &ShardRecords) -> bool {
        let record = &records.record;
        let report = self.hosts.get(&host).and_then(|view| view.report.as_ref());
        let mut entries = report.into_iter().flat_map(|report| report.entries.iter());
        entries.any(|entry| {
            entry.shard == record.shard && entry.volume == record.active && holds_at_device(entry)
        })
    }

    /// DEPOSED-WAITS: `Zone::choose` excludes a host while its last accepted report shows a serving machine that
    /// stands on the shard and active volume in `records`.
    fn unwithdrawn(view: &HostView, records: &ShardRecords) -> bool {
        let record = &records.record;
        let mut entries = view.report.iter().flat_map(|report| report.entries.iter());
        entries.any(|entry| {
            entry.shard == record.shard && entry.volume == record.active && stands(entry)
        })
    }

    fn undated(&self, view: &HostView, records: &ShardRecords) -> bool {
        let record = &records.record;
        if records.active.enrolled(view.entry.host).is_none() || self.protected(records) {
            return false;
        }
        let open_us = self.exposure.of(record.shard, self.now_us).unwrap_or(0);
        let owned_us = (self.exposure).owned_us(record.shard, Target::of(record), self.now_us);
        let opened_us = self.now_us.saturating_sub(open_us).max(owned_us);
        let answered = (view.preceded_us).is_some_and(|read_us| read_us >= opened_us);
        view.advanced_us.is_some_and(|advanced_us| {
            advanced_us < opened_us || (advanced_us > opened_us && !answered)
        })
    }

    fn unwritten(&self, records: &'a ShardRecords) -> ShardPlan {
        let record = &records.record;
        let shard = record.shard;
        let listed = |standby: Host| {
            let report = (self.hosts.get(&standby)).and_then(|view| view.report.as_ref());
            report.is_some_and(|report| lists_standby(report, shard.get(), record.active))
        };
        let protected = self.protected(records)
            && (record.reach != Reach::Shared || record.standby.is_some_and(listed));
        let (assessed, ..) = self.assess(records, &[]);
        let read = matches!(
            assessed.state,
            ShardState::RetirementRequested
                | ShardState::ReplacementHeld
                | ShardState::Replacing { .. }
                | ShardState::ReplacementExhausted
                | ShardState::LossUnconfirmed
                | ShardState::VolumeImpaired
        );
        let (state, blocker) = match (read, record.attempts) {
            (true, _) => (assessed.state, assessed.blocker),
            (false, 0) => (ShardState::Initial, self.owner_retired(record)),
            (false, _) => {
                let host_side = self.host_side(records, Self::owner_entry(records));
                match protected {
                    true => (
                        ShardState::Protected,
                        self.protected_blocker(records, host_side),
                    ),
                    false => (ShardState::NoCandidate, host_side),
                }
            }
        };
        ShardPlan {
            shard,
            state,
            blocker,
            target: self.census.slot(shard).map(|slot| slot.target),
            protected,
            closed: None,
            unit: Unit::Absent,
            limit: None,
        }
    }

    fn assess(
        &self,
        records: &'a ShardRecords,
        ends: &[Host],
    ) -> (ShardPlan, Work<'a>, bool, (ShardState, Option<Blocker>)) {
        let record = &records.record;
        let shard = record.shard;
        let target = self.census.slot(shard).map(|slot| slot.target);
        let protected = self.protected(records);
        let done = |state, blocker| {
            let plan = ShardPlan {
                shard,
                state,
                blocker,
                target,
                protected,
                closed: None,
                unit: Unit::Absent,
                limit: None,
            };
            (plan, Work::Idle, false, (state, blocker))
        };
        if let Some((state, blocker)) = row(self.view, records) {
            return done(state, blocker);
        }
        let owner = Self::owner_entry(records);
        if owner.is_some_and(|entry| requests_retirement(entry, record.reach)) {
            return done(
                ShardState::RetirementRequested,
                Some(Blocker::RetirementRequested),
            );
        }
        if let Some(receipt) = flips(records).filter(|_| !resumes(records)) {
            return match receipt.held {
                true => done(ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold)),
                false => done(
                    ShardState::Replacing {
                        phase: receipt.phase,
                    },
                    None,
                ),
            };
        }
        let judged = records.judgement;
        let decidable = match judged.others {
            0 => {
                let run = loss_run(self.bounds.config().loss_ticks);
                complete_loss(&judged, run) && self.unread == 0
            }
            _ => judged.confirmed,
        };
        match judged.health {
            Some(Health::Lost) if !decidable => {
                return done(ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed));
            }
            Some(Health::Lost) => {
                match loss::decide(record, (record.active, Health::Lost), judged.others) {
                    Decision::Provision(_) => {
                        return done(ShardState::Replacing { phase: Phase::Open }, None);
                    }
                    Decision::Hold(Some(_)) => {
                        return done(ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
                    }
                    Decision::Hold(None) => {
                        let blocker = Some(Blocker::ReplacementExhausted);
                        return done(ShardState::ReplacementExhausted, blocker);
                    }
                    Decision::Retain => {}
                }
            }
            Some(Health::Impaired) => {
                return done(ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired));
            }
            Some(Health::Available) | None => {}
        }
        if let Some((state, blocker)) = exit_state(unfenced_exit(self.bounds, self.view, records)) {
            return done(state, blocker);
        }
        let fresh_us = self.bounds.fresh_us();
        let answers = (self.hosts.get(&record.owner)).is_some_and(|view| fresh(view, fresh_us));
        if record.reach != Reach::Shared && !answers && !self.warming {
            let blocker = self.owner_retired(record);
            let blocker = blocker.unwrap_or(Blocker::LossUnconfirmed);
            return done(ShardState::LossUnconfirmed, Some(blocker));
        }
        if record.attempts == 0 {
            return done(ShardState::Initial, self.owner_retired(record));
        }
        let host_side = self.host_side(records, owner);
        let Some(need) = self.need(records) else {
            // LISTED-STANDBY: a whole listing that omits the standby host's directory instance gives the shard
            // its `Attach` step while the active volume's health is known.
            let omitted = (!protected).then(|| self.omitted(records)).flatten();
            if let Some(host) = omitted {
                let need = Need::Standby;
                let phase = EnrollPhase::Recorded;
                let step = Step::Attach {
                    shard,
                    host,
                    target: Target::of(record),
                };
                let (blocker, work) = match judged.health {
                    None => (Some(Blocker::ControlPlaneUnavailable), Work::Idle),
                    Some(_) => (host_side, Work::InFlight(need, step)),
                };
                let state = ShardState::Enrolling { need, phase, host };
                let (plan, _, silent, own) = done(state, blocker);
                return (plan, work, silent, own);
            }
            let capped = protected && self.fence_capped(records);
            let (mut plan, work, silent, own) = match protected {
                true => {
                    let short = self.slots.short(shard).then_some(Blocker::MoveBound);
                    let blocker = self.protected_blocker(records, host_side).or(short);
                    done(ShardState::Protected, blocker)
                }
                false => done(ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed)),
            };
            if capped {
                let kept = plan.blocker.filter(|_| self.quorum_unreachable(record));
                plan.blocker = kept.or(Some(Blocker::AttachClosed));
                plan.closed = Some(Closed::EntryCap);
            }
            return (plan, work, silent, own);
        };
        if need == Need::Standby && self.slots.bound(shard) {
            return done(ShardState::NoCandidate, Some(Blocker::MoveBound));
        }
        if need == Need::Standby && self.verdict(record.owner) != HostEvidence::Live {
            return done(ShardState::OwnerUnknown, Some(Blocker::OwnerNotReady));
        }
        let guarded = || records.unformatted || self.device_guard(records, owner);
        if need == Need::Standby && guarded() {
            return done(ShardState::NoCandidate, Some(Blocker::DeviceFailureHold));
        }
        if need == Need::Standby && self.slots.short(shard) {
            return done(ShardState::NoCandidate, Some(Blocker::MoveBound));
        }
        let silent = self.silent(records);
        let enrollment = self.enroll(records, need, ends);
        let own = (enrollment.0, enrollment.1);
        // LISTED-STANDBY: a standby whose clock alone gives the shard its need keeps its `Attach` step where the
        // enrollment reserves no other host, and the row shows that enrollment's blocker.
        let enrolled = match (enrollment, self.unlisted_alone(records)) {
            ((_, blocker, Work::Idle, closed), Some(host)) => {
                let phase = EnrollPhase::Recorded;
                let step = Step::Attach {
                    shard,
                    host,
                    target: Target::of(record),
                };
                let state = ShardState::Enrolling { need, phase, host };
                (state, blocker, Work::InFlight(need, step), closed)
            }
            (enrolled, _) => enrolled,
        };
        let (state, blocker, work, closed) = match enrolled {
            (state, blocker, Work::InFlight(..) | Work::Start(_), closed)
                if judged.health.is_none() =>
            {
                let blocker = blocker.or(Some(Blocker::ControlPlaneUnavailable));
                (state, blocker, Work::Idle, closed)
            }
            enrolled => enrolled,
        };
        let plan = ShardPlan {
            shard,
            state,
            blocker: blocker.or(host_side),
            target,
            protected,
            closed,
            unit: Unit::Absent,
            limit: None,
        };
        (plan, work, silent.is_some(), own)
    }

    /// SLOT-HOST: the one host the shard's start may reserve, `None` when any candidate may take it. The census
    /// entry's host is the incumbent unless it is the owner, has failed or is in `ends`. Behind such an entry, at any
    /// target, and with no entry, the incumbent is a named standby that holds a live attach of the active volume and
    /// reads neither lost nor silent, whether or not its pair is enrolled: a failed entry host yields its entry to that standby
    /// alone, and with no entry, or an entry of the owner, that standby is the incumbent `Population::admit` judges.
    /// While that standby reads unknown or in conflict `Zone::enroll` stops the shard at `LossUnconfirmed`, also
    /// behind a failed entry host, where `Population::admit` judges the entry host alone and its loss opens the slot
    /// to every candidate.
    fn incumbent(&self, records: &ShardRecords, ends: &[Host]) -> Option<Host> {
        let record = &records.record;
        let volume = &records.active;
        let slot = self.census.slot(record.shard);
        let failed = |host| self.slot_failed(records, host) || ends.contains(&host);
        let waits = |standby| self.silent(records) != Some(standby);
        let named = (record.standby).filter(|&standby| {
            volume.live(standby).is_some()
                && !self.lost(standby)
                && waits(standby)
                && !self.timed_out(records, standby)
        });
        (slot.map(|slot| slot.host))
            .filter(|&host| host != record.owner && !failed(host))
            .or(named)
    }

    fn keeps_room(&self, records: &ShardRecords, host: Host) -> bool {
        let open = |view: &&HostView| {
            self.headroom(view, &records.record, Attach::Open, &Tally::default())
        };
        !borrows(records, host) || self.hosts.get(&host).is_some_and(open)
    }

    fn enroll(
        &self,
        records: &'a ShardRecords,
        need: Need,
        ends: &[Host],
    ) -> (ShardState, Option<Blocker>, Work<'a>, Option<Closed>) {
        let record = &records.record;
        let shard = record.shard;
        let volume = &records.active;
        let target = Target::of(record);
        let blocked = |state, blocker| (state, Some(blocker), Work::Idle, None);
        let slot = self.census.slot(shard);
        let failed = |host| self.slot_failed(records, host) || ends.contains(&host);
        let displaced = self.displaced(records);
        let incumbent = self.incumbent(records, ends);
        if incumbent.is_some_and(|host| self.unconfirmed(record, host)) {
            return blocked(ShardState::NoCandidate, Blocker::LossUnconfirmed);
        }
        if slot.is_none() && self.census.len() >= self.cap() {
            let queued = need == Need::Fresh
                && reservable(volume)
                && self
                    .choose(records, need, incumbent, &Tally::default())
                    .is_ok();
            let start = Start {
                need,
                incumbent,
                records,
                next: None,
            };
            // `admit` refuses this start at the census check and counts it for FRESH-FIRST; it reserves nothing.
            let work = if queued {
                Work::Start(start)
            } else {
                Work::Idle
            };
            return (
                ShardState::NoCandidate,
                Some(Blocker::CensusFull),
                work,
                None,
            );
        }
        if !reservable(volume) {
            return blocked(ShardState::Closed, Blocker::AttachClosed);
        }
        let resume = |host: Host| {
            let parked = core::cell::Cell::new(None);
            let unlisted = displaced == Some(host) && self.listed(records, host) == Some(false);
            let (phase, blocker, step) = if volume.enrolled(host).is_some() && unlisted {
                let step = Step::Attach {
                    shard,
                    host,
                    target,
                };
                (EnrollPhase::Recorded, None, Some(step))
            } else if volume.enrolled(host).is_some() {
                let step = Step::Designate {
                    shard,
                    host,
                    target,
                };
                (EnrollPhase::Enrolled, None, Some(step))
            } else if let Some(bound) = self.closed(records, host) {
                let blocker = Some(Blocker::AttachClosed);
                return (ShardState::Closed, blocker, Work::Idle, Some(bound));
            } else if volume.live(host).is_some() {
                match self.listed(records, host) {
                    None => (
                        EnrollPhase::Recorded,
                        Some(Blocker::ControlPlaneUnavailable),
                        None,
                    ),
                    Some(true) => (EnrollPhase::Attached, None, None),
                    Some(false) => {
                        let step = Step::Attach {
                            shard,
                            host,
                            target,
                        };
                        (EnrollPhase::Recorded, None, Some(step))
                    }
                }
            } else if self.listed(records, host).is_none() {
                let blocker = Some(Blocker::ControlPlaneUnavailable);
                (EnrollPhase::Reserved, blocker, None)
            } else if !(self.hosts.get(&host))
                .is_some_and(|view| self.vacant(view, self.view.listing(record.active)))
            {
                // The host `choose` passes over for a new attach takes no attach record.
                (EnrollPhase::Reserved, Some(Blocker::NoEligibleHost), None)
            } else if let Some(cause) = self.unlisted(records, host) {
                parked.set(Some(cause));
                let stated = cause == Parked::Stated && self.disowned(host);
                let blocker = stated.then_some(Blocker::NoEligibleHost);
                (EnrollPhase::Reserved, blocker, None)
            } else if !self.records_next(records, host) {
                (EnrollPhase::Reserved, None, None)
            } else if !self.keeps_room(records, host) {
                (EnrollPhase::Reserved, Some(Blocker::Headroom), None)
            } else {
                let step = Step::RecordAttach {
                    shard,
                    host,
                    target,
                };
                (EnrollPhase::Reserved, None, Some(step))
            };
            let held = self.holds_device(host, records);
            // SLOT-HOST: an entry host that replaces the named standby takes each step only while `choose` accepts it.
            let disowned = parked.get().is_some() && self.disowned(host);
            let refused = displaced
                .filter(|&named| named == host && !disowned)
                .and_then(|_| {
                    self.choose(records, need, Some(host), &Tally::default())
                        .err()
                })
                .map(|(_, blocker, _)| blocker)
                .or((self.moving.holds(host)).then_some(Blocker::NoEligibleHost))
                .or((self.hosts.get(&host))
                    .is_some_and(|view| Self::unwithdrawn(view, records))
                    .then_some(Blocker::NoEligibleHost))
                .or((self.hosts.get(&host))
                    .is_some_and(|view| self.undated(view, records))
                    .then_some(Blocker::NoEligibleHost))
                .or((self.hosts.get(&host))
                    .is_some_and(|view| view.unhealthy > 0 && volume.enrolled(host).is_some())
                    .then_some(Blocker::NoEligibleHost))
                .or((self.hosts.get(&host))
                    .is_some_and(|view| {
                        let detached = blind_on(view.report.as_ref(), shard, record.active);
                        detached && volume.enrolled(host).is_some()
                    })
                    .then_some(Blocker::NoEligibleHost));
            let unopened = blocker == Some(Blocker::NoEligibleHost);
            let blocker = blocker
                .filter(|_| !unopened)
                .or(held.then_some(Blocker::DeviceFailureHold))
                .or(refused)
                .or(unopened.then_some(Blocker::NoEligibleHost));
            let waits = self.waits(records, host);
            let step = step.filter(|_| !held && refused.is_none() && waits);
            let parked = parked.get().filter(|_| !held && refused.is_none() && waits);
            let record = Step::RecordAttach {
                shard,
                host,
                target,
            };
            let closed = (parked == Some(Parked::Capped)).then_some(Closed::EntryCap);
            let work = match (step, parked) {
                (Some(step), _) => Work::InFlight(need, step),
                (None, Some(cause)) => Work::Parked(record, cause),
                (None, None) => Work::Idle,
            };
            (
                ShardState::Enrolling { need, phase, host },
                blocker,
                work,
                closed,
            )
        };
        if let Some(slot) = slot.filter(|slot| slot.target == target && !failed(slot.host)) {
            return resume(slot.host);
        }
        let renewed = slot.filter(|slot| {
            need == Need::Standby && reaches(slot.target, target) && !failed(slot.host)
        });
        let next = renewed.and_then(|slot| match resume(slot.host) {
            (_, _, Work::InFlight(_, step), _) => Some((slot.host, step)),
            _ => None,
        });
        match self.choose(records, need, incumbent, &Tally::default()) {
            Ok((host, _)) => {
                let phase = EnrollPhase::Unreserved;
                let next = next.filter(|&(held, _)| held == host);
                let start = Start {
                    need,
                    incumbent,
                    records,
                    next: next.map(|(_, step)| step),
                };
                let state = ShardState::Enrolling { need, phase, host };
                (state, None, Work::Start(start), None)
            }
            Err((state, blocker, bound)) => (state, Some(blocker), Work::Idle, bound),
        }
    }

    fn choose(
        &self,
        records: &ShardRecords,
        need: Need,
        fixed: Option<Host>,
        tally: &Tally,
    ) -> Result<(Host, Attach), (ShardState, Blocker, Option<Closed>)> {
        self.choose_by(records, need, fixed, tally, Ranked::Both)
    }

    fn choose_by(
        &self,
        records: &ShardRecords,
        need: Need,
        fixed: Option<Host>,
        tally: &Tally,
        marks: Ranked,
    ) -> Result<(Host, Attach), (ShardState, Blocker, Option<Closed>)> {
        let listing = self.view.listing(records.record.active);
        self.choose_under(records, listing, need, fixed, tally, marks)
    }

    fn choose_under(
        &self,
        records: &ShardRecords,
        listing: Option<&[String]>,
        need: Need,
        fixed: Option<Host>,
        tally: &Tally,
        marks: Ranked,
    ) -> Result<(Host, Attach), (ShardState, Blocker, Option<Closed>)> {
        let record = &records.record;
        let shard = record.shard;
        let none = |blocker| (ShardState::NoCandidate, blocker, None);
        // A draining named standby keeps its role, so it takes back its shard's census entry. DRAIN-YIELDS leaves no
        // other draining host as `fixed`: such a slot host has failed for its slot or is among the tick's ends.
        let keeps = |host| fixed == Some(host);
        // The directory lists a host once, so at most one view passes for a `fixed` host.
        let bound = fixed.map_or(self.view.hosts.len(), |_| 1);
        let eligible = (self.view.hosts.iter())
            .filter(|view| {
                let state = view.entry.state;
                state == DirectoryState::Active
                    || (state == DirectoryState::Draining && keeps(view.entry.host))
            })
            .filter(|view| view.verdict == HostEvidence::Live && view.entry.host != record.owner)
            .filter(|view| !Self::unwithdrawn(view, records))
            .filter(|view| !self.undated(view, records))
            .filter(|view| self.silent(records) != Some(view.entry.host))
            .filter(|view| fixed.is_some() || !self.tried(records, view.entry.host))
            .filter(|view| !self.timed_out(records, view.entry.host))
            .filter(|view| self.waits(records, view.entry.host))
            .filter(|view| view.unhealthy == 0 || keeps(view.entry.host))
            .filter(|view| fixed.is_none_or(|host| view.entry.host == host))
            .filter(|view| !self.moving.holds(view.entry.host))
            .filter(|view| !self.stuck(records, view.entry.host));
        let mut hosts: Vec<&HostView> = presized(bound, eligible);
        if hosts.is_empty() {
            return Err(none(Blocker::NoEligibleHost));
        }
        let owner = self.view.directory.host(record.owner);
        if let (Need::Standby, None, Some(owner)) = (need, fixed, owner) {
            let owner = owner.placement;
            hosts.retain(|view| {
                let placement = view.entry.placement;
                placement.partition != owner.partition && placement.color != owner.color
            });
            if hosts.is_empty() {
                return Err(none(Blocker::Placement));
            }
        }
        hosts.retain(|view| !self.holds_device(view.entry.host, records));
        if hosts.is_empty() {
            return Err(none(Blocker::DeviceFailureHold));
        }
        hosts.retain(|view| self.fits(view.entry.host, shard, tally));
        if hosts.is_empty() {
            return Err(none(Blocker::PerHostCap));
        }
        let first = hosts.iter().map(|view| view.entry.host).min();
        let candidates = hosts.len();
        let open = (hosts.into_iter())
            .map(|view| (view, self.attaches(records, view.entry.host)))
            .filter(|(_, attach)| *attach != Attach::Closed);
        let mut attachable: Vec<(&HostView, Attach)> = presized(candidates, open);
        if attachable.is_empty() {
            let bound = first.and_then(|host| self.closed(records, host));
            return Err((ShardState::Closed, Blocker::AttachClosed, bound));
        }
        attachable.retain(|(view, attach)| {
            let host = view.entry.host;
            *attach == Attach::Live
                || (self.opens(view, listing) && !self.row_bound(&records.active, host))
        });
        if attachable.is_empty() {
            let blocker = match listing {
                None => Blocker::ControlPlaneUnavailable,
                Some(_) => Blocker::NoEligibleHost,
            };
            return Err(none(blocker));
        }
        let volume = &records.active;
        let near = listing.filter(|_| !reconcile::rows_spare(volume, 1));
        let fill = near.map(|listing| (listing, self.fill(volume, listing)));
        let mut outsider = None;
        let mut first_record = |row: &HostEntry| {
            let Some((listing, fill)) = &fill else {
                return 0;
            };
            let filled = fill.record();
            let rank = || {
                if self.parks(fill, records, row, listing).is_some() {
                    return 2;
                }
                let tight = |filled| self.tight(filled, records, row, listing);
                u8::from(filled.is_some_and(tight))
            };
            let known = |event: &AttachmentEvent| {
                event.host == row.host || event.instance == Some(row.instance)
            };
            match filled.unwrap_or(volume).events.iter().any(known) {
                true => rank(),
                false => *outsider.get_or_insert_with(rank),
            }
        };
        attachable.sort_by_cached_key(|(view, attach)| {
            let report = view.report.as_ref();
            let recovery = report.map_or(0, |report| free(report.host.headroom.recovery));
            let host = view.entry.host;
            let named = self.roles(host, shard).named + tally.named(host);
            let moved = marks != Ranked::Plain && need == Need::Standby;
            let owned = moved && self.slots.owned(shard, host);
            let failed = matches!(marks, Ranked::Both | Ranked::Attached)
                .then(|| self.slots.failed_us(shard, host))
                .flatten();
            let first = match attach {
                Attach::Open => first_record(&view.entry),
                Attach::Live | Attach::Closed => 0,
            };
            // A detector quorum requires possible probers from at least `QUORUM_MIN` distinct partitions.
            (
                marks == Ranked::Attached && *attach != Attach::Live,
                suspects_itself(view),
                self.probers_short(record.owner, host),
                self.unproven.contains(&host),
                owned,
                first,
                failed,
                *attach != Attach::Live,
                named,
                Reverse(recovery),
                host,
            )
        });
        let mut ranked = attachable.into_iter();
        let best = ranked.find(|(view, attach)| self.headroom(view, record, *attach, tally));
        let best = best.map(|(view, attach)| (view.entry.host, attach));
        best.ok_or(none(Blocker::Headroom))
    }

    /// For hosts outside the record's owner and standby roles, the plan ends a live attach of the active volume when the
    /// record has at least one attempt and any of three conditions holds: the host has a Lost verdict, the directory
    /// marks the host as draining or retired, or `self.stuck(records, host)` returns true. The end of a lost or
    /// retiring host takes an attach `end_ready` admits. The end of a stuck entry takes every attach it can end: an
    /// entry that can take no attach request has no exit but its clock, so the stuck set must be able to end it,
    /// and a stuck entry holds no enrolled pair, so `end_ready` can refuse it only for binding no instance. For
    /// that entry the end step binds the instance the directory lists for the host in the write that ends it
    /// (END-BINDS in `failover::reconcile`, `ZoneLoop::end`).
    ///
    /// Whether that end has an instance to bind is the plan's to decide, once an entry (`Zone::ends_stuck`), from
    /// the directory and the volume record the end step reads. A stuck entry whose end has none takes no end:
    /// `Zone::refused` names an `End` of its host and the plan holds no step for it, so the entry charges no
    /// write and stops no step of its shard, and the hosts returned leave it out, so `Zone::incumbent` and
    /// `Zone::crowded` read the shard as they do with the entry live. A lost or retiring host's entry that
    /// binds none and is not stuck takes no end here (DRAIN-YIELDS).
    /// `Zone::refused` includes a stuck entry when its end lacks an instance to bind or fails BIND-LISTED
    /// (`Zone::end_unlisted`).
    ///
    /// `plan` calls this once for each shard it read, ascending by shard, which is the order of
    /// `Plan::refused`.
    ///
    /// HOLD-UNDER-NAMED-SHARD (`failover::flip`): over an active volume whose record names another shard the plan
    /// ends one attach at most, that of the shard's own candidate (`Zone::exits`), and ends it at the first survey
    /// that shows the name: this shard can never enroll the candidate there, so its entry waits for no step of
    /// this shard. The exit takes an entry that binds its instance alone, so that end leaves the entry's instance
    /// as it stands and has none to bind from the directory; a candidate's entry that binds no instance takes no
    /// end here. Every other entry there may be the attach of a host that the other shard's record names owner or
    /// standby, and `Reconciler::end_attach_bound` refuses it `ForeignVolume`.
    fn ends(&mut self, records: &ShardRecords) -> Vec<Host> {
        if foreign(&records.active, records.record.shard) {
            let slot = self.census.slot(records.record.shard);
            let candidate = slot.map(|slot| slot.host).filter(|&host| {
                records.active.live(host).is_some()
                    && reclaimable(&records.record, host)
                    && self.exits(records, host) == Some(true)
            });
            return candidate.into_iter().collect();
        }
        (records.active.live_attaches())
            .filter(|&(_, host)| reclaimable(&records.record, host))
            .filter(|&(_, host)| self.ended(records, host))
            .map(|(_, host)| host)
            .collect()
    }

    /// The exit under HOLD-UNDER-NAMED-SHARD, as the survey shows it: whether the plan holds the end, the detach
    /// and the gone mark of `host`'s attach entry of `records`' active volume while that volume's record names
    /// another shard. It holds them for the shard's own candidate alone, by the three tests of
    /// `Reconciler::entry_exits`, which each of those steps repeats on its own reads: the record holds no pair of
    /// `host` and the host's latest entry binds an instance; the census lists the shard's slot on `host` and the
    /// named shard's slot on another host or not at all (`exit_slot`); and the named shard's record, which this
    /// survey read, names `host` in no role (`exit_unnamed`).
    ///
    /// The answer has three values. `Some(true)`: the survey shows the exit, and the plan holds its steps.
    /// `Some(false)`: the survey refutes it, by the pair test, the entry's instance, the census or the named
    /// shard's record, or the named shard is one the view does not hold or that has no record. `None`: those tests
    /// of the volume record and the census pass and the survey's read of the named shard failed. The plan then
    /// holds no step, since the reconciler would refuse it on a record the survey could not show, and
    /// `Zone::releasing` keeps the census slot, since the next survey may show the exit again.
    fn exits(&self, records: &ShardRecords, host: Host) -> Option<bool> {
        let (record, volume) = (&records.record, &records.active);
        let Some(named) = volume.shard.filter(|&named| named != record.shard) else {
            return Some(false);
        };
        let slotted = exit_slot(self.census, record.shard, named, host);
        if !slotted || exit_entry(volume, host).is_none() {
            return Some(false);
        }
        let Ok(found) = self.ordered.binary_search_by_key(&named, |held| held.shard) else {
            return Some(false);
        };
        match &self.ordered[found].records {
            Ok(Some(other)) => Some(exit_unnamed(&other.record, host)),
            Ok(None) => Some(false),
            Err(_) => None,
        }
    }

    /// The rule of `Zone::ends` for one host `reclaimable` admits: whether the plan ends the host's live attach of
    /// the active volume. A stuck entry is decided by `Zone::ends_stuck`, which this asks only where neither
    /// the lost nor the retiring rule ends the entry: an entry those rules end binds an instance (`end_ready`),
    /// so its end is none the plan refuses.
    fn ended(&mut self, records: &ShardRecords, host: Host) -> bool {
        let failed = self.lost(host) || retiring(self.view, host);
        (failed
            && end_ready(&records.active, host).is_some()
            && !end_deferred(self.view, records, host))
            || (self.stuck(records, host) && self.ends_stuck(records, host))
    }

    /// END-BINDS: decides the end of `host`'s stuck entry, once a plan. Returns whether its end has an instance
    /// to bind (`Zone::binds`); where it has none, the entry's `End` joins the refused list, so every entry
    /// `Zone::ends` leaves out for that reason is one `Zone::refused` names, and no other. The function stands
    /// outside `Zone::ended` and is marked cold: it runs only for a stuck entry, and its instructions stay out of
    /// the path of every other attach.
    /// `Zone::refused` includes the entry's `End` when its end fails BIND-LISTED (`Zone::end_unlisted`).
    #[cold]
    #[inline(never)]
    fn ends_stuck(&mut self, records: &ShardRecords, host: Host) -> bool {
        let binds = self.binds(&records.active, host);
        let misstated = binds && self.end_misstated(&records.active, host);
        let end = Step::End {
            shard: records.record.shard,
            host,
            fenced: false,
        };
        if !binds {
            self.refused.push(end);
        } else if misstated {
            self.mismatched.push(end);
        }
        binds && !misstated
    }

    /// END-BINDS: whether the end of `host`'s live attach of `volume` leaves an entry that names an instance: the
    /// attach binds one (`end_ready`), or the directory lists a row for `host` whose instance no attach or ended
    /// entry of `volume` binds (`end_binds`), which the end's write binds to it.
    /// BIND-LISTED: `end_refused` rejects an end if `listing` contains an invalid or unaccounted ID, or if
    /// `of_another` identifies the host's instance as another host's (`Zone::end_unlisted`).
    fn binds(&self, volume: &VolumeRecord, host: Host) -> bool {
        let listed = || self.view.directory.host(host);
        end_ready(volume, host).is_some()
            || (listed().is_some_and(|row| end_binds(volume, host, row.instance).is_some())
                && !self.end_unlisted(volume, host))
    }

    /// Whether `host`'s live unenrolled entry of the active volume is in the context's stuck set. The named standby's
    /// entry is exempt, with or without a census entry of its shard. The plan never ends that entry (`reclaimable`),
    /// so a bar would free nothing and would keep the standby from the reservations only it may take: its own entry
    /// at a new target, a failed entry host's entry and, with no entry, the shard's start (`Zone::incumbent`), whose
    /// refusal leaves the shard no host to reserve. `Zone::holds_slot` reads the stuck set itself, so the standby's
    /// entry in it still returns the slot's in-flight unit.
    fn stuck(&self, records: &ShardRecords, host: Host) -> bool {
        let record = &records.record;
        let volume = &records.active;
        let keeps = record.standby == Some(host);
        let seq = volume
            .live(host)
            .filter(|_| !keeps && volume.enrolled(host).is_none());
        seq.is_some_and(|seq| self.stuck.contains(&(volume.volume, seq)))
    }

    /// LISTED-STANDBY: the enrolled named standby whose timed-out clock alone gives the shard its need, where no
    /// host of the shard reads lost, displaced or silent.
    fn unlisted_alone(&self, records: &ShardRecords) -> Option<Host> {
        let (record, volume) = (&records.record, &records.active);
        let other = need_of(records, |host| self.lost(host)).is_some()
            || (self.resumes(records)
                && (self.displaced(records)).is_some_and(|host| !self.slot_failed(records, host)))
            || self.silent(records).is_some();
        (record.standby)
            .filter(|&host| volume.enrolled(host).is_some() && self.timed_out(records, host))
            .filter(|_| !other)
    }

    fn need(&self, records: &ShardRecords) -> Option<Need> {
        let displaced = || self.displaced(records).is_some() && self.resumes(records);
        let replaced = || displaced() || self.silent(records).is_some();
        let (record, volume) = (&records.record, &records.active);
        let unlisted = |host: Host| {
            let enrolled = record.standby == Some(host) && volume.enrolled(host).is_some();
            enrolled && self.timed_out(records, host)
        };
        let stalled = |host: Host| record.standby == Some(host) && self.succeeds(records);
        let lost = |host: Host| self.lost(host) || unlisted(host) || stalled(host);
        need_of(records, lost).or_else(|| replaced().then_some(Need::Standby))
    }

    /// The capacity end: the host whose live attach the plan ends to free a place on a full volume, `None` when it
    /// ends none. The end applies to a shard with a need whose `plan` reads `Closed` under `AttachClosed` or
    /// `NoCandidate` under `Headroom`, on a reservable volume of known health that holds `MAX_ATTACHED` live
    /// attaches, in a tick that plans no other end for the shard (`ends`) under no hold that withholds it (`held`).
    /// The plan judges a copy of the records with the chosen attach ended.
    ///
    /// The end serves a new attach alone: it is planned only when the current entry host, or with no current entry
    /// the host `choose` picks, takes a new attach (`Attach::Open`) on the copy. During a move (MOVE-EXCLUDED), the
    /// current entry host retains its entry. The plan defers the host's enrollment and the capacity end that would
    /// serve it. A host whose live attach holds no
    /// enrolled pair and reads `Closed::PairCap` never reads `Open` there, so it gets no end of another host's attach
    /// and its shard stays `Closed` with that bound: ending an enrolled attach frees no pair place until the owner
    /// drops that attach's pair. The exits are the owner's drop of an ended entry's pair and a higher pair cap, each
    /// of which lets that host enroll, and the loss or end of that host's attach, after which the entry goes to a
    /// host `choose` accepts with a live, enrolled attach.
    ///
    /// `crowded` defers the capacity end while the current entry host reports a device-failure hold on the shard's
    /// active volume, and plans none over an active volume whose record names another shard: the one end the plan
    /// holds there is the exit of the shard's own candidate (`Zone::ends`).
    fn crowded(
        &mut self,
        records: &ShardRecords,
        enrolled: (ShardState, Option<Blocker>),
        ends: &[Host],
        held: bool,
    ) -> Option<Host> {
        let record = &records.record;
        let volume = &records.active;
        let closed = matches!(
            enrolled,
            (ShardState::Closed, Some(Blocker::AttachClosed))
                | (ShardState::NoCandidate, Some(Blocker::Headroom))
        );
        if self.succeeds(records) {
            return None;
        }
        let full = volume.live_hosts().count() >= MAX_ATTACHED;
        let timed_out =
            |host: Host| volume.enrolled(host).is_some() && self.timed_out(records, host);
        let paired = volume.pairs.len() >= self.bounds.bounds().pair_cap()
            && volume.live_hosts().any(timed_out);
        let known = records.judgement.health.is_some();
        let foreign = foreign(volume, record.shard);
        let crowded = full || paired;
        if !closed
            || !crowded
            || held
            || !known
            || !ends.is_empty()
            || !reservable(volume)
            || foreign
        {
            return None;
        }
        let waits = |host| {
            (self.hosts.get(&host)).is_some_and(|view| {
                view.verdict == HostEvidence::Live
                    && (Self::unwithdrawn(view, records) || self.undated(view, records))
            })
        };
        let takes =
            |host: Host| reclaimable(record, host) && !waits(host) && (full || timed_out(host));
        let attaches = || volume.live_attaches().filter(|&(_, host)| takes(host));
        let bound = attaches().find(|&(_, host)| end_ready(volume, host).is_some());
        let binds = |host: Host| !self.end_waits(volume, host) && self.binds(volume, host);
        let (seq, host) = bound.or_else(|| attaches().find(|&(_, host)| binds(host)))?;
        if (self.withheld.get(&record.shard)).is_some_and(|&target| target != host) {
            return None;
        }
        let misstated = self.end_misstated(volume, host);
        let need = self.need(records)?;
        let mut freed = records.clone();
        let entry = freed
            .active
            .events
            .iter_mut()
            .find(|event| event.seq == seq)?;
        entry.kind = EventKind::Ended;
        if need == Need::Standby && owner_serves(self.view, records) {
            let pinned = |held: &RecordedPair| held.host == host && held.attach == seq;
            freed.active.pairs.retain(|held| !pinned(held));
        }
        let surveyed = self.view.listing(record.active);
        let ended = &freed.active;
        let released =
            detach_ready(ended, host, &self.peers, self.stated.last()).filter(|&(at, _)| at == seq);
        let detached = released.zip(surveyed).map(|((_, left), ids)| {
            let stays = |id: &&String| id.as_str() != left.as_str();
            ids.iter().filter(stays).cloned().collect::<Vec<String>>()
        });
        let gone = detached.as_ref().map(|_| {
            let mut behind = freed.active.clone();
            let entry = behind.events.iter_mut().find(|event| event.seq == seq);
            entry
                .into_iter()
                .for_each(|entry| entry.kind = EventKind::Gone);
            behind
        });
        if detached.is_some() {
            let entry = freed
                .active
                .events
                .iter_mut()
                .find(|event| event.seq == seq);
            entry.into_iter().for_each(|entry| entry.instance = None);
        }
        let listing = detached.as_deref().or(surveyed);
        let copy = gone.as_ref().unwrap_or(&freed.active);
        let admits = |host: Host| {
            let row = self.view.directory.host(host);
            row.zip(listing).is_some_and(|(row, listing)| {
                let fill = self.fill(copy, listing);
                self.parks(&fill, records, row, listing).is_none()
            })
        };
        let failed = |host| self.slot_failed(records, host);
        let slot = self.census.slot(record.shard);
        let displaced = self.displaced(records);
        let incumbent = self.incumbent(records, ends);
        let current = slot.filter(|slot| slot.target == Target::of(record) && !failed(slot.host));
        let chosen = |fixed: Option<Host>| match self.choose_under(
            &freed,
            listing,
            need,
            fixed,
            &Tally::default(),
            Ranked::Both,
        ) {
            Ok((picked, Attach::Open)) if admits(picked) => Some(picked),
            _ => None,
        };
        let candidate = match current {
            // SLOT-HOST: the entry host that replaces the named standby frees an attach only when `choose` accepts it
            // on the freed volume with a new attach.
            Some(slot) if displaced == Some(slot.host) => chosen(Some(slot.host)),
            Some(slot) => {
                let view = self.hosts.get(&slot.host);
                let open = !self.moving.holds(slot.host)
                    && !self.holds_device(slot.host, records)
                    && !view.is_some_and(|view| Self::unwithdrawn(view, records))
                    && self.attaches(&freed, slot.host) == Attach::Open
                    && self.keeps_room(records, slot.host)
                    && view.is_some_and(|view| self.opens(view, listing))
                    && admits(slot.host);
                open.then_some(slot.host)
            }
            None => chosen(incumbent),
        }?;
        if self.record_misstated(copy, candidate, listing) {
            return None;
        }
        if misstated {
            let end = Step::End {
                shard: record.shard,
                host,
                fenced: false,
            };
            if !self.mismatched.contains(&end) {
                self.mismatched.push(end);
            }
            return None;
        }
        Some(host)
    }

    /// `fences` returns at most one step for each displaced host of the active volume.
    fn fences(&mut self, records: &ShardRecords, ends: &[Host]) -> Vec<Step> {
        let record = &records.record;
        let volume = &records.active;
        let (shard, owner) = (record.shard, record.owner);
        let shared = record.reach == Reach::Shared && volume.volume == record.active;
        if record.attempts == 0 || !shared || foreign(volume, shard) {
            return Vec::new();
        }
        if records.unformatted && volume.live(owner).is_some() {
            return Vec::new();
        }
        self.awaits(records);
        let Some(standby) = (record.standby).filter(|&host| volume.enrolled(host).is_some()) else {
            return Vec::new();
        };
        let live = self.verdict(standby) == HostEvidence::Live;
        let stays = self.slots.bound(shard) || self.slots.short(shard);
        let succeeded = self.silent.contains(&shard) && !stays;
        let acts = live && !succeeded;
        let deposes = |host| acts && self.nominated(records, standby, host);
        if volume.live(owner).is_some() && (!deposes(owner) || self.newly_serves(records)) {
            return Vec::new();
        }
        let others: BTreeSet<Host> = volume.events.iter().map(|event| event.host).collect();
        let others = others
            .into_iter()
            .filter(|&host| host != owner && host != standby);
        let hosts: Vec<(Host, bool)> = core::iter::once(owner)
            .chain(others)
            .filter(|host| !ends.contains(host))
            .map(|host| (host, deposes(host)))
            .collect();
        hosts
            .into_iter()
            .filter_map(|(host, deposes)| self.fence(records, (standby, host), deposes))
            .collect()
    }

    fn newly_serves(&self, records: &ShardRecords) -> bool {
        let host = |host: Host| self.hosts.get(&host).copied();
        let reading = service(self.bounds, records, host, self.now_us);
        self.exposure.waits(records.record.shard, &reading)
    }

    fn awaits(&mut self, records: &ShardRecords) {
        let record = &records.record;
        let volume = &records.active;
        let shard = record.shard;
        let standby = (record.standby).filter(|&host| volume.enrolled(host).is_some());
        let view = standby.and_then(|host| self.hosts.get(&host));
        let nominated = view.is_some_and(|view| reported(self.bounds, view, record, 0));
        if !nominated && volume.live(record.owner).is_some() {
            return;
        }
        let hosts: BTreeSet<Host> = volume.events.iter().map(|event| event.host).collect();
        let others = hosts.into_iter().filter(|&host| host != record.owner);
        let hosts = core::iter::once(record.owner).chain(others);
        let held = pending(records).is_some_and(|receipt| receipt.held);
        for host in hosts.filter(|&host| record.standby != Some(host)) {
            let Some((seq, entry)) = volume.latest_entry(host) else {
                self.awaited.push(Step::ReleaseAttach { shard, host });
                continue;
            };
            let shown = entry.instance.and_then(|bound| self.shows(records, bound));
            let relisted = volume.marked(host).is_some() && shown == Some(true);
            let releases = volume.pinned(host, seq).is_some() && shown == Some(false);
            let fenced = reconcile::takeover_fenced(volume, record.owner, host);
            if entry.kind == EventKind::Attach {
                if held || !self.defers(records, host) {
                    self.awaited.push(Step::End {
                        shard,
                        host,
                        fenced: true,
                    });
                }
            } else if relisted || (!fenced && shown == Some(true)) {
                self.awaited.push(Step::Detach { shard, host });
            } else if !fenced && (held || !(releases && self.defers(records, host))) {
                self.awaited.push(Step::ReleaseAttach { shard, host });
            } else if !fenced && standby.is_none() && self.stalled.contains(&shard) {
                self.stood.push(Step::ReleaseAttach { shard, host });
            }
        }
        let complete = |standby| {
            let marked = volume.deposed(record.owner).is_some();
            marked && volume.fenced_beside(standby).is_ok()
        };
        let named = self.awaited.iter().any(|step| step.shard() == shard);
        if nominated && !named && standby.is_some_and(complete) {
            let host = record.owner;
            self.awaited.push(Step::ReleaseAttach { shard, host });
        }
    }

    fn defers(&self, records: &ShardRecords, host: Host) -> bool {
        let (record, volume) = (&records.record, &records.active);
        let lapsed = self.lapsed.contains(&record.shard) && marked(records).is_none();
        let behind = host != record.owner && volume.deposed(record.owner).is_some();
        flip_awaits(records) && !lapsed && !behind
    }

    fn refuse_end(&mut self, shard: Shard, host: Host) {
        let end = |fenced| Step::End {
            shard,
            host,
            fenced,
        };
        self.refused.retain(|step| *step != end(false));
        self.refused.push(end(true));
    }

    fn fence(
        &mut self,
        records: &ShardRecords,
        (standby, host): (Host, Host),
        deposes: bool,
    ) -> Option<Step> {
        let record = &records.record;
        let volume = &records.active;
        let shard = record.shard;
        let Some((seq, event)) = volume.latest(host) else {
            self.deferred.push(Step::ReleaseAttach { shard, host });
            return None;
        };
        let (view, peers, stated) = (self.view, &self.peers, &self.stated);
        let shared = || reconcile::owner_shares_instance(volume, host, peers, stated.last());
        let shared_by_rows = || reconcile::owner_shares_instance(volume, host, peers, &[]);
        if let Some((_, instance)) = volume.deposed(host) {
            let detach = Step::Detach { shard, host };
            return match self.shows(records, instance)? {
                true if shared() => {
                    self.refused.push(detach);
                    None
                }
                true => Some(detach),
                false => None,
            };
        }
        let row = self.candidate(host);
        let listing = view.listing(record.active).unwrap_or(reconcile::UNREAD);
        let said = (stated.rows(), stated.last());
        let binds = reconcile::bindable(volume, row, peers, listing, stated.rows());
        let barred =
            || reconcile::set_barred(volume, (record.owner, standby), row, peers, listing, said);
        let own = event.instance.or(row.1);
        let full = || !reconcile::mark_room(volume, (standby, host), own, peers, listing);
        let rows = stated.rows();
        let attached = || reconcile::standby_listed(volume, standby, own, peers, listing, rows);
        let by_row = || reconcile::standby_listed(volume, standby, own, peers, listing, &[]);
        let disowned = || {
            let given = row.1.filter(|_| event.instance.is_none());
            given.is_some_and(|given| stated.misstates(host, given))
                || reconcile::fence_misstated(volume, peers, listing, stated.rows())
        };
        let awaits = self.defers(records, host);
        let fenced = reconcile::takeover_fenced(volume, record.owner, host);
        let end = Step::End {
            shard,
            host,
            fenced: true,
        };
        match event.kind {
            EventKind::Attach if awaits => {
                if deposes && self.stalled.contains(&shard) {
                    self.stood.push(end);
                }
                None
            }
            EventKind::Attach if deposes && shared() => {
                self.refuse_end(shard, host);
                None
            }
            EventKind::Attach if deposes && full() => {
                self.capped.push(end);
                None
            }
            EventKind::Attach if deposes && !attached() && by_row() => {
                self.mismatched.push(end);
                None
            }
            EventKind::Attach if deposes && !attached() => {
                let stray = reconcile::unrecorded(volume, peers, listing.iter());
                if stray || reconcile::repeats(listing) {
                    self.strays.push(end);
                }
                None
            }
            EventKind::Attach if deposes && binds && disowned() => {
                self.mismatched.push(end);
                None
            }
            EventKind::Attach if deposes && binds && barred() => None,
            EventKind::Attach if deposes && binds => Some(end),
            EventKind::Attach if deposes => {
                self.refuse_end(shard, host);
                None
            }
            EventKind::Ended if shared_by_rows() => {
                self.refused.push(Step::Detach { shard, host });
                None
            }
            EventKind::Ended if volume.pinned(host, seq).is_some() && event.instance.is_some() => {
                let release = Step::ReleaseAttach { shard, host };
                match self.shows(records, event.instance?) {
                    Some(true) if shared() => {
                        let detach = Step::Detach { shard, host };
                        self.refused.push(detach);
                        None
                    }
                    Some(true) => Some(Step::Detach { shard, host }),
                    Some(false) if awaits => {
                        if self.stalled.contains(&shard) {
                            self.stood.push(release);
                        }
                        None
                    }
                    Some(false) => Some(release),
                    None => None,
                }
            }
            EventKind::Ended if event.instance.is_none() || host == record.owner => {
                self.deferred.push(Step::ReleaseAttach { shard, host });
                None
            }
            EventKind::Detach | EventKind::Force | EventKind::Gone if !fenced => {
                self.deferred.push(Step::ReleaseAttach { shard, host });
                None
            }
            _ => None,
        }
    }

    /// `ZoneLoop::actuate` reports each `Plan::relisted` step with `Alarm(Fence)` alone.
    fn sightings(&mut self, records: &ShardRecords, planned: &[Step]) {
        let volume = &records.active;
        let shard = records.record.shard;
        if foreign(volume, shard) {
            return;
        }
        let hosts: BTreeSet<Host> = volume.events.iter().map(|event| event.host).collect();
        for host in hosts {
            let Some((_, instance)) = volume.marked(host) else {
                continue;
            };
            let detach = Step::Detach { shard, host };
            let sighted = || rows_of(self.view, volume.volume).any(|id| id == instance.as_str());
            if !planned.contains(&detach) && sighted() {
                self.relisted.push(detach);
            }
        }
    }

    /// For each host whose latest entry has ended and whose pair is gone, the owner left out ([`unwindable`]),
    /// `unwinds` returns a `Detach` while the listing shows its instance and a `ReleaseAttach` once it omits it. Over
    /// an active volume whose record names another shard it returns them for the shard's own candidate alone
    /// (`Zone::exits`): `Reconciler::detachable`, `Reconciler::relisted` and `Reconciler::release_attach` refuse
    /// every other entry of such a record `ForeignVolume` (HOLD-UNDER-NAMED-SHARD in `failover::flip`).
    fn unwinds(&mut self, records: &ShardRecords, alone: bool) -> Vec<Step> {
        let record = &records.record;
        let volume = &records.active;
        let shard = record.shard;
        let peers = &self.peers;
        let (mut steps, mut held, mut doubted) = (Vec::new(), Vec::new(), Vec::new());
        let named = foreign(volume, shard);
        let misstated = |host: Host, stated: &[Peer]| {
            let listing = self.view.listing(record.active);
            reconcile::fence_waits(volume, record.owner, host)
                && listing.is_some_and(|ids| reconcile::fence_misstated(volume, peers, ids, stated))
        };
        let hosts: BTreeSet<Host> = volume.events.iter().map(|event| event.host).collect();
        for host in (hosts.into_iter()).filter(|&host| unwindable(records, alone, host)) {
            if named && self.exits(records, host) != Some(true) {
                continue;
            }
            let (stated, last) = (self.stated.rows(), self.stated.last());
            if let Some((_, instance)) = relist_ready(volume, host, peers, stated, last) {
                if self.shows(records, instance) == Some(true) {
                    steps.push(Step::Detach { shard, host });
                }
                continue;
            }
            let Some((_, instance)) = detach_ready(volume, host, peers, &[]) else {
                let unstated = relist_ready(volume, host, peers, stated, &[]);
                if unstated.is_some_and(|(_, instance)| self.shows(records, instance) == Some(true))
                {
                    held.push(Step::Detach { shard, host });
                }
                continue;
            };
            let stated_hold = detach_ready(volume, host, peers, last).is_none();
            match self.shows(records, instance) {
                Some(true) if stated_hold => held.push(Step::Detach { shard, host }),
                Some(true) => steps.push(Step::Detach { shard, host }),
                Some(false) if misstated(host, stated) => {
                    doubted.push(Step::ReleaseAttach { shard, host });
                }
                Some(false) => steps.push(Step::ReleaseAttach { shard, host }),
                None => {}
            }
        }
        let target = self.withheld.get(&shard).copied();
        let waited = |host: Host| reconcile::fence_waits(volume, record.owner, host);
        let kept_back = |host: Host| target.is_some_and(|to| to != host) && !waited(host);
        let due = |step: &Step| !matches!(*step, Step::Detach { host, .. } if kept_back(host));
        self.refused.extend(held.into_iter().filter(due));
        self.mismatched.extend(doubted);
        steps
    }

    /// One `Replace` step per shard whose replacement advances on this tick, in shard order, under REPLACE and HOLDS.
    /// A receipt of a later generation that records an issued or created attempt holds one of the
    /// `replacements_inflight_max` units, except a created one that `listed_layout` refuses, which keeps its step
    /// with no unit and no host. A shard whose active volume's record names another shard holds and takes no unit in
    /// any phase and keeps its step, which refuses `ForeignVolume`. An open receipt over a loss that `complete_loss`
    /// admits, and a shard with no receipt that provisions, take a free unit in shard order and wait with no step
    /// while none is free. A step whose
    /// one write is the hold takes no unit: the start of a held receipt, and the latch over a pending receipt of any
    /// phase that is neither held nor released beside another impaired volume. An open receipt above
    /// `create_attempts_max` gets its step, which raises `Reason::Attempts`, and takes no unit. Under the operator hold or the zone host hold only
    /// those hold steps run. `steps`, the plan's earlier steps, seeds the replacement hosts' tally with each
    /// reservation's host.
    fn replacements(
        &mut self,
        ordered: &[&ShardView],
        shards: &[ShardPlan],
        (holds, steps): (Holds, &[Step]),
    ) -> Vec<Step> {
        let config = self.bounds.config();
        let max = config.replacements_inflight_max as usize;
        let read = || {
            ordered
                .iter()
                .filter_map(|shard| shard.records.as_ref().ok()?.as_ref())
        };
        let owns = |records: &ShardRecords| !foreign(&records.active, records.record.shard);
        let (view, bounds) = (self.view, self.bounds);
        let stopped = |receipt: &Receipt| matches!(listed_layout(receipt, view), Some(Err(_)));
        let unit =
            |receipt: &Receipt| !receipt.held && receipt.phase != Phase::Open && !stopped(receipt);
        let exits = |records: &ShardRecords| {
            let counted = matches!(records.exit(), Exit::Outside | Exit::Sealed | Exit::Unread);
            flips(records).is_some_and(unit) && !counted
        };
        let goes = |records: &ShardRecords| evidenced(bounds, view, records) && !retired(records);
        let mut inflight = read()
            .filter(|records| owns(records) && flips(records).is_some_and(unit) && !exits(records))
            .count();
        let mut units = BTreeSet::new();
        for records in read().filter(|records| owns(records) && exits(records) && goes(records)) {
            if inflight < max {
                inflight += 1;
                units.insert(records.record.shard);
            }
        }
        self.grant_replacements(ordered, max.saturating_sub(inflight));
        inflight += self.granted.len();
        let held = holds.operator || holds.zone_host;
        let mut picked = Self::taken(steps);
        let mut owners: BTreeMap<Host, usize> = BTreeMap::new();
        for (shard, disk) in &self.picks {
            let disk = disk.as_ref().ok().filter(|disk| !self.recorded(disk));
            if let Some(disk) = disk.filter(|_| self.granted.contains(shard)) {
                *owners.entry(disk.host).or_default() += 1;
            }
        }
        let mut replaces = Vec::new();
        for (shard, plan) in ordered.iter().zip(shards) {
            let Ok(Some(records)) = &shard.records else {
                continue;
            };
            if !records.record.storable() {
                continue;
            }
            if records.record.reach != Reach::Shared {
                let tallies = (&picked, &mut owners);
                replaces.extend(self.succession(records, held, (&mut inflight, max), tallies));
                continue;
            }
            let receipt = pending(records);
            let parked = exits(records) && !units.contains(&shard.shard);
            let state = match receipt.filter(|_| resumes(records)) {
                Some(receipt) if plan.state != ShardState::RetirementRequested => {
                    ShardState::Replacing {
                        phase: receipt.phase,
                    }
                }
                _ => plan.state,
            };
            let advances = match (state, receipt) {
                (_, Some(receipt)) if receipt.held => false,
                (ShardState::ReplacementHeld, None) => true,
                (ShardState::Replacing { .. }, Some(_))
                    if hold_due(records, self.kept.contains(&shard.shard))
                        || exit_hold_due(self.bounds, self.view, records)
                        || end_hold_due(self.bounds, records, self.kept.contains(&shard.shard)) =>
                {
                    true
                }
                _ if held => false,
                (ShardState::Replacing { .. }, _) if !owns(records) => true,
                (ShardState::Replacing { .. }, Some(receipt)) if unit(receipt) => {
                    !(parked && goes(records))
                }
                (ShardState::Replacing { .. }, Some(receipt)) if stopped(receipt) => true,
                (ShardState::Replacing { .. }, Some(_))
                    if !evidenced(self.bounds, self.view, records) =>
                {
                    true
                }
                (ShardState::Replacing { .. }, Some(receipt))
                    if receipt.attempt > config.create_attempts_max =>
                {
                    true
                }
                (ShardState::Replacing { .. }, Some(receipt))
                    if unissuable(receipt, self.unissued.get(&shard.shard)).is_some() =>
                {
                    true
                }
                (ShardState::Replacing { .. }, None)
                    if unstarted(records, self.unissued.get(&shard.shard)) =>
                {
                    true
                }
                (ShardState::Replacing { .. }, _) if inflight < max => {
                    inflight += 1;
                    true
                }
                _ => false,
            };
            if !advances {
                continue;
            }
            let created = receipt.is_some_and(|receipt| matches!(receipt.phase, Phase::Created(_)));
            let host = match receipt.is_some_and(stopped) {
                false if created && !parked => self.replacement_host(records, &mut picked, &owners),
                _ => None,
            };
            replaces.push(Step::Replace {
                shard: shard.shard,
                target: Target::of(&records.record),
                host,
            });
        }
        replaces
    }

    fn driven<'r>(
        &'r self,
        ordered: &'r [&'r ShardView],
    ) -> impl Iterator<Item = (&'r ShardRecords, &'r Receipt)> {
        let read = (ordered.iter()).filter_map(|shard| shard.records.as_ref().ok()?.as_ref());
        let own = read.filter(|records| !foreign(&records.active, records.record.shard));
        own.filter_map(|records| match drive(self.view, records)? {
            Drive::Runs(_) => Some((records, pending(records)?)),
            Drive::Claim { .. } | Drive::Held | Drive::Exhausted => None,
        })
    }

    fn taken(steps: &[Step]) -> BTreeMap<Host, usize> {
        let mut taken = BTreeMap::new();
        for step in steps {
            if let Step::Reserve { host, .. } = *step {
                *taken.entry(host).or_default() += 1;
            }
        }
        taken
    }

    fn recorded(&self, disk: &DiskEntry) -> bool {
        matches!(self.view.disks.get(&disk.volume), Some(Ok(Some(_))))
    }

    fn pick_disks(&mut self, ordered: &[&ShardView], shards: &mut [ShardPlan], steps: &[Step]) {
        let (mut hosts, mut disks) = (Self::taken(steps), self.view.named.clone());
        let (mut picks, mut waits) = (Picks::new(), BTreeMap::new());
        for turn in [Phase::Issued, Phase::Open] {
            for (records, receipt) in self.driven(ordered) {
                let record = &records.record;
                if receipt.phase == turn {
                    let taken = (&mut hosts, &mut disks);
                    let pick = self.disk((record, receipt), &self.view.disks, taken);
                    let blocker = pick.err().and_then(NoDisk::blocker);
                    waits.extend(blocker.map(|blocker| (record.shard, blocker)));
                    picks.insert(record.shard, pick);
                }
            }
        }
        for (records, receipt) in self.driven(ordered) {
            let crossing = (receipt.phase.volume())
                .map(|volume| crossing(self.view, (records, volume), self.moving));
            let blocker = crossing.and_then(Crossing::blocker);
            waits.extend(blocker.map(|blocker| (records.record.shard, blocker)));
        }
        for plan in shards {
            plan.blocker = plan.blocker.or(waits.get(&plan.shard).copied());
        }
        self.picks = picks;
    }

    /// Grants `free` units of `replacements_inflight_max` to the receipts of `Instance` and `Attached` shards at
    /// `Issued` or `Created` that a step can move: first the shards that held a unit on the last survey, then the
    /// receipts whose disk has a record, then the rest, each group ascending by shard. A receipt past the last unit
    /// waits with [`NoDisk::Unit`].
    fn grant_replacements(&mut self, ordered: &[&ShardView], free: usize) {
        let asks = |(records, receipt): (&ShardRecords, &Receipt)| {
            let shard = records.record.shard;
            let holds = match receipt.phase {
                Phase::Open => return None,
                Phase::Issued => match self.picks.get(&shard)? {
                    Ok(disk) => self.recorded(disk),
                    Err(NoDisk::Unread(_) | NoDisk::Unsurveyed) => true,
                    Err(_) => return None,
                },
                Phase::Created(volume) => {
                    match crossing(self.view, (records, volume), self.moving) {
                        Crossing::Unfit(_) => return None,
                        _ => true,
                    }
                }
            };
            Some((!self.replacing.contains(&shard), !holds, shard))
        };
        let mut asking: Vec<(bool, bool, Shard)> = self.driven(ordered).filter_map(asks).collect();
        asking.sort_unstable();
        let shards = asking.into_iter().map(|(.., shard)| shard);
        for (at, shard) in shards.enumerate() {
            if at < free {
                self.granted.insert(shard);
            } else if !matches!(self.picks.get(&shard), Some(Err(_))) {
                self.picks.insert(shard, Err(NoDisk::Unit));
            }
        }
    }

    fn succession(
        &mut self,
        records: &ShardRecords,
        held: bool,
        (inflight, max): (&mut usize, usize),
        (picked, owners): (&BTreeMap<Host, usize>, &mut BTreeMap<Host, usize>),
    ) -> Option<Step> {
        let of = |tally: &BTreeMap<Host, usize>, host| tally.get(&host).copied().unwrap_or(0);
        let shard = records.record.shard;
        let host = match drive(self.view, records)? {
            Drive::Held | Drive::Exhausted => return None,
            Drive::Claim { .. } => None,
            Drive::Runs(_) if held => return None,
            Drive::Runs(phase) => match (phase, self.picks.get(&shard)) {
                (_, Some(Err(_))) => None,
                (Phase::Created(volume), _) => {
                    crossing(self.view, (records, volume), self.moving).host()
                }
                (Phase::Issued, Some(Ok(disk))) => Some(disk.host),
                (Phase::Open, Some(Ok(disk))) if *inflight < max => {
                    let host = disk.host;
                    let extra = of(picked, host) + of(owners, host);
                    let view = self.hosts.get(&host)?;
                    if !self.fits_owner(view, shard, extra) {
                        return None;
                    }
                    *inflight += 1;
                    *owners.entry(host).or_default() += 1;
                    self.granted.insert(shard);
                    Some(host)
                }
                (Phase::Open, Some(Ok(_))) => return None,
                (_, None) => None,
            },
        };
        Some(Step::Replace {
            shard,
            target: Target::of(&records.record),
            host,
        })
    }

    /// The host the plan gives the step of `records`' created replacement: the host of its record's first
    /// retained event, whatever that event's kind (`attacher`), else the shard
    /// record's owner while it reads live, is active in the directory, stands under no move outside the deploy gate
    /// (MOVE-EXCLUDED), reports an era of `MIN_ERA` or later, holds no device-failure hold of the shard and shows
    /// attachment and recovery headroom, else the host of fewest roles that meets the same conditions and that
    /// `fits_owner` admits, lowest first among equals. A host the census or a shard record names standby holds that
    /// role in the count (`Zone::roles`). `picked` tallies the hosts this plan chose for earlier replacements and the
    /// hosts of its reservations; a host chosen with no retained event joins `picked`, unless the shard record names
    /// a spare other than the created volume under that host (`names_other_spare`). The step of such a replacement
    /// raises `Spare` and writes no attach record (ATTACH-ENTRY in `zone_loop::replace`), so its choice takes no
    /// attachment and no role of the host from a later shard of this plan.
    /// A host's attachment headroom counts the debts of the other volumes alone (`Zone::owing_beside`): the
    /// debt of the replacement's own attach record write counts the attachment the plan places.
    /// `Zone::owing_beside` counts debts marked `Debt::retried`.
    /// A retired replacement record makes the chosen host `inert`, and an `inert` choice leaves `picked` unchanged.
    fn replacement_host(
        &self,
        records: &ShardRecords,
        picked: &mut BTreeMap<Host, usize>,
        owners: &BTreeMap<Host, usize>,
    ) -> Option<Host> {
        let record = &records.record;
        if let Some(host) = attacher(records) {
            return Some(host);
        }
        let placed = made(records);
        let extra = |host: Host| picked.get(&host).copied().unwrap_or_default();
        let taken = |host: Host| extra(host) + owners.get(&host).copied().unwrap_or_default();
        let eligible = |view: &&HostView| {
            self.takes_owners(view)
                && !self.holds_device(view.entry.host, records)
                && self.attachable(view, (placed, records), extra(view.entry.host))
        };
        let owner = (self.hosts.get(&record.owner).copied()).filter(eligible);
        let roles = |host: Host| {
            let roles = self.roles(host, record.shard);
            roles.named + roles.owned + roles.designated + taken(host)
        };
        let chosen = owner.map(|view| view.entry.host).or_else(|| {
            (self.view.hosts.iter())
                .filter(eligible)
                .filter(|view| self.fits_owner(view, record.shard, taken(view.entry.host)))
                .min_by_key(|view| {
                    let host = view.entry.host;
                    (self.unproven.contains(&host), roles(host), host)
                })
                .map(|view| view.entry.host)
        })?;
        if !inert(records, chosen) {
            *picked.entry(chosen).or_default() += 1;
        }
        Some(chosen)
    }

    fn takes_owners(&self, view: &HostView) -> bool {
        let era = view.report.as_ref().map(|report| report.host.build.era);
        view.entry.state == DirectoryState::Active
            && view.verdict == HostEvidence::Live
            && !self.moving.holds(view.entry.host)
            && !self.disowned(view.entry.host)
            && era.is_some_and(|era| era >= MIN_ERA)
    }

    /// A listed disk already occupies an attachment slot, so its host needs only a recovery slot for selection.
    pub(super) fn disk(
        &self,
        (record, receipt): (&ShardRecord, &Receipt),
        read: &DiskRecords,
        (hosts, disks): (&mut BTreeMap<Host, usize>, &mut BTreeSet<VolumeId>),
    ) -> Result<DiskEntry, NoDisk> {
        let waits = |disk: &DiskEntry| {
            let view = self.hosts.get(&disk.host)?;
            unfit(self.view, disk, view.entry.instance)
        };
        let takes = |disk: &DiskEntry| {
            let host = disk.host;
            let extra = hosts.get(&host).copied().unwrap_or_default();
            waits(disk).is_none_or(|none| none == NoDisk::Unsurveyed)
                && self.hosts.get(&host).is_some_and(|view| {
                    let headroom = view.report.as_ref().map(|report| report.host.headroom);
                    self.takes_owners(view)
                        && self.fits_owner(view, record.shard, extra)
                        && headroom.is_some_and(|headroom| room(headroom.recovery, 0))
                })
        };
        let listed = self.view.directory.disks();
        let disk = pick(listed, read, (record, receipt), disks, takes)?;
        if let Some(none) = waits(&disk).filter(|_| !self.recorded(&disk)) {
            return Err(none);
        }
        disks.insert(disk.volume);
        if !self.recorded(&disk) {
            *hosts.entry(disk.host).or_default() += 1;
        }
        Ok(disk)
    }

    /// Whether `view`'s host can take one more role, the owner of a replacement volume: its roles, the unread shards
    /// and `extra` roles this plan gave it included, stay below the directory's `host_roles_max`.
    fn fits_owner(&self, view: &HostView, shard: Shard, extra: usize) -> bool {
        let roles_max = self.view.directory.host_roles_max().get() as usize;
        let roles = self.roles(view.entry.host, shard);
        roles.named + roles.owned + roles.designated + self.unread + extra < roles_max
    }

    /// Whether `view`'s report shows a recovery slot and an attachment slot beyond the census reservations awaiting
    /// a standby entry in `view`'s report (HEADROOM), the host's debts for volumes other than `placed`
    /// (ATTACH-DEBT) and the `extra` attachments this plan gave the host.
    fn attachable(
        &self,
        view: &HostView,
        (placed, records): (Option<VolumeId>, &ShardRecords),
        extra: usize,
    ) -> bool {
        let Some(report) = view.report.as_ref() else {
            return false;
        };
        let headroom = report.host.headroom;
        let unattached = records.active.live(view.entry.host).is_none();
        let exempt = unattached.then_some(records.record.shard);
        let owed = (self
            .census
            .pending(exempt, report, |held| active_in(self.ordered, held)))
        .saturating_add(self.owing_beside(view.entry.host, placed))
        .saturating_add(extra as u64);
        room(headroom.recovery, 0)
            && room(headroom.attachments, 0)
            && room(headroom.attachments, owed)
    }

    /// Admits `queue`'s starts in order. It judges the `Need::Fresh` starts the census alone refused after the
    /// queue's other fresh starts and charges the first of them, one for each place the tick can free (FRESH-FIRST).
    fn admit(
        &self,
        context: &Context<'_>,
        holds: Holds,
        (inflight, exchanges): (usize, &BTreeSet<Shard>),
        (queue, ordered): (&[(usize, Start<'a>)], &[&ShardView]),
        shards: &mut [ShardPlan],
        steps: &mut Vec<Step>,
    ) -> Admission {
        let config = self.bounds.config();
        let window = config.attach_window_us;
        let in_window = |at: u64| context.now_us.saturating_sub(at) < window;
        let mut opened = context.starts.values().filter(|&&at| in_window(at)).count();
        let mut reserved = inflight;
        let mut tally = Tally::default();
        let mut admitted = Vec::new();
        let mut refused = 0;
        let mut charged = 0;
        let mut credits = 0;
        let mut skipped = Vec::new();
        let mut paced = Vec::new();
        let mut taken = Vec::new();
        let mut waiting: Vec<Start<'a>> = Vec::new();
        let silenced = self.silent;
        let half = (config.attach_starts_per_window as usize).div_ceil(2);
        let mut held = (context.starts.iter())
            .filter(|((shard, ..), at)| in_window(**at) && silenced.contains(shard))
            .count();
        let shares = |start: &Start<'a>, held: usize| {
            let record = &start.records.record;
            let asks = start.need == Need::Standby || self.lost(record.owner);
            asks && held >= half && silenced.contains(&record.shard)
        };
        // The start credit an attach under `key` takes once admitted with `opened` starts in the window, or what
        // stops it. A live attach meets neither a hold nor the window and takes no credit. A hold stops every new
        // attach. A new attach whose start the window already holds takes no credit, and the full window does not
        // stop it.
        let bars = |attach: Attach, key: &(Shard, Host, VolumeId), shared: bool, opened: usize| {
            if attach != Attach::Open {
                return Ok(0);
            }
            if holds.operator || holds.zone_host {
                return Err(Bar::Hold);
            }
            let known = (context.starts.get(key)).is_some_and(|&at| in_window(at));
            if !known && shared {
                return Err(Bar::Share);
            }
            if !known && opened >= config.attach_starts_per_window as usize {
                return Err(Bar::Window);
            }
            Ok(usize::from(!known))
        };
        let chooses = |start: &Start<'a>, tally: &Tally, shared: bool, opened: usize| {
            let record = &start.records.record;
            let choose =
                |marks| self.choose_by(start.records, start.need, start.incumbent, tally, marks);
            let barred = |(host, attach): (Host, Attach)| {
                bars(attach, &(record.shard, host, record.active), shared, opened).is_err()
            };
            let ranked = choose(Ranked::Both)?;
            if !barred(ranked) {
                return Ok(ranked);
            }
            let admitted = |marks| choose(marks).ok().filter(|&chosen| !barred(chosen));
            let other = admitted(Ranked::Moved).or_else(|| admitted(Ranked::Plain));
            let stops = holds.operator || holds.zone_host;
            let other = other.or_else(|| admitted(Ranked::Attached).filter(|_| stops));
            Ok(other.unwrap_or(ranked))
        };
        let unplaced = |start: &Start<'a>| start.need == Need::Standby && !holds.operator;
        let fresh = queue.partition_point(|(_, start)| start.need == Need::Fresh);
        #[cfg(test)]
        let fresh = if FRESH_FIRST.get() { fresh } else { usize::MAX };
        for index in 0..=queue.len() {
            if index == fresh && !waiting.is_empty() {
                // Every fresh start that keeps a census entry has reserved it by now, so the entries the release step
                // drops among the other shards, less those above the cap, are the places the tick can free: each is
                // released, or reserved by a `Need::Standby` start that `plan` can withhold.
                let reserving: BTreeSet<Shard> = steps
                    .iter()
                    .filter(|step| reserves(step))
                    .map(Step::shard)
                    .collect();
                let excess = self.census.len().saturating_sub(self.cap());
                let freeable = self.releases(ordered, shards, &reserving).len();
                let places = freeable.saturating_sub(excess);
                for start in waiting.drain(..) {
                    if reserved >= config.enroll_inflight_max as usize {
                        break;
                    }
                    let record = &start.records.record;
                    let shard = record.shard;
                    // A fresh start counts as refused only when the census alone stops it: an in-flight unit is
                    // left (checked above), and its candidate passes the tally, the holds and the start window; a
                    // start enters the queue only with its volume's health known. A counted start the tick can free a
                    // place for keeps that host, start credit and in-flight unit from the later starts of the tick,
                    // so the start the freed place admits finds them next tick.
                    let Ok((host, attach)) = chooses(&start, &tally, false, opened) else {
                        continue;
                    };
                    let Ok(credit) = bars(attach, &(shard, host, record.active), false, opened)
                    else {
                        continue;
                    };
                    refused += 1;
                    if refused <= places {
                        opened += credit;
                        credits += credit;
                        self.charge(&mut tally, host, record);
                        reserved += 1;
                        charged += 1;
                        taken.push((shard, host));
                    }
                }
            }
            let Some(&(at, start)) = queue.get(index) else {
                break;
            };
            let record = &start.records.record;
            let shard = record.shard;
            let exchange = exchanges.contains(&shard);
            let standby = charged > 0 && start.need == Need::Standby;
            let slot = self.census.slot(shard);
            if slot.is_none() && self.census.len() + tally.added >= self.cap() {
                let plan = &mut shards[at];
                (plan.state, plan.blocker) = (ShardState::NoCandidate, Some(Blocker::CensusFull));
                if start.need == Need::Fresh {
                    waiting.push(start);
                }
                continue;
            }
            if reserved >= config.enroll_inflight_max as usize && !exchange {
                // A hold or the full window that would stop this start's new attach with a unit free judges
                // it: a start under a hold enters neither list, and one the window stops is the window's.
                let shared = shares(&start, held);
                let chosen = chooses(&start, &tally, shared, opened);
                let bar = (chosen.ok()).and_then(|(host, attach)| {
                    bars(attach, &(shard, host, record.active), shared, opened).err()
                });
                let enrolling = matches!(shards[at].state, ShardState::Enrolling { .. });
                if enrolling && !matches!(bar, Some(Bar::Hold)) {
                    shards[at].limit = Some(Limit::EnrollInflightMax);
                }
                if enrolling && matches!(bar, Some(Bar::Hold)) && unplaced(&start) {
                    shards[at].blocker = shards[at].blocker.or(Some(Blocker::NoEligibleHost));
                }
                if standby {
                    match bar {
                        Some(Bar::Hold | Bar::Share) => {}
                        Some(Bar::Window) => paced.push(at),
                        None => skipped.push(at),
                    }
                }
                continue;
            }
            let plan = &mut shards[at];
            let shared = shares(&start, held);
            let chosen = chooses(&start, &tally, shared, opened);
            let (host, attach) = match chosen {
                Ok(chosen) => chosen,
                Err((state, blocker, bound)) => {
                    (plan.state, plan.blocker, plan.closed) = (state, Some(blocker), bound);
                    continue;
                }
            };
            let phase = EnrollPhase::Unreserved;
            plan.state = ShardState::Enrolling {
                need: start.need,
                phase,
                host,
            };
            let key = (shard, host, record.active);
            let credit = match bars(attach, &key, shared, opened) {
                Ok(credit) => credit,
                Err(Bar::Hold) => {
                    if unplaced(&start) {
                        plan.blocker = plan.blocker.or(Some(Blocker::NoEligibleHost));
                    }
                    continue;
                }
                Err(bar) => {
                    let full = opened >= config.attach_starts_per_window as usize;
                    if full || matches!(bar, Bar::Window) {
                        plan.limit = Some(Limit::AttachStartsPerWindow);
                    }
                    if standby && matches!(bar, Bar::Window) {
                        paced.push(at);
                    }
                    continue;
                }
            };
            if attach == Attach::Open {
                opened += credit;
                held += credit * usize::from(silenced.contains(&shard));
                admitted.push(key);
            }
            if slot.is_none_or(|slot| slot.host != host) {
                self.charge(&mut tally, host, record);
            }
            tally.added += usize::from(slot.is_none());
            reserved += usize::from(!exchange);
            if !exchange {
                taken.push((shard, host));
            }
            steps.push(Step::Reserve {
                shard,
                host,
                target: Target::of(record),
            });
        }
        Admission {
            admitted,
            refused,
            charged,
            credits,
            skipped,
            paced,
            taken,
        }
    }

    /// The tally counts a new census role on `host` for `record`'s shard, and marks it converted when the record
    /// names `host` its standby, reclaimed as well when the reservation is a reclaim (`Zone::reclaims`). If `host`'s
    /// report lists that shard in the standby role on `record`'s active volume, the tally counts zero attachments
    /// owed; otherwise, it counts one.
    fn charge(&self, tally: &mut Tally, host: Host, record: &ShardRecord) {
        *tally.named.entry(host).or_default() += 1;
        if self.designations.contains(&(record.shard, host)) {
            *tally.converted.entry(host).or_default() += 1;
            if self.reclaims(host, record.shard) {
                *tally.reclaimed.entry(host).or_default() += 1;
            }
        }
        let report = (self.hosts.get(&host)).and_then(|view| view.report.as_ref());
        let listed = |report: &HostReport| lists_standby(report, record.shard.get(), record.active);
        if !report.is_some_and(|report| listed(report)) {
            *tally.owed.entry(host).or_default() += 1;
        }
    }

    /// Whether the plan releases the census entry of `records`' shard: [`Census::releases`] under the survey's loss
    /// evidence and each host's entries of the active volume. A host that reads `Lost` or meets
    /// [`standbys::own_entry_closed`] releases the entry; every other host keeps it.
    fn releasing(&self, records: &ShardRecords) -> bool {
        let (active, shard) = (&records.active, records.record.shard);
        let relisted =
            |host| self.relists(records, host) && self.exits(records, host) != Some(false);
        let stays = |host| {
            exit_awaits(active, shard, host)
                || relisted(host)
                || (!self.lost(host) && !standbys::own_entry_closed(active, host))
        };
        records.record.reach == Reach::Shared
            && records.record.storable()
            && self.census.releases(&records.record, stays)
    }

    fn relists(&self, records: &ShardRecords, host: Host) -> bool {
        let rows = (&self.peers[..], self.stated.rows());
        relists(self.view, rows, &records.record, &records.active, host)
    }

    /// The releases of the shards outside `reserving` and outside the withheld shards whose entry
    /// [`Zone::releasing`] drops, by shard.
    fn releases(
        &self,
        ordered: &[&ShardView],
        shards: &[ShardPlan],
        reserving: &BTreeSet<Shard>,
    ) -> Vec<Step> {
        let mut steps = Vec::new();
        for (shard, plan) in ordered.iter().zip(shards) {
            let Ok(Some(records)) = &shard.records else {
                continue;
            };
            if plan.state == ShardState::RetirementRequested
                || reserving.contains(&shard.shard)
                || self.withheld.contains_key(&shard.shard)
            {
                continue;
            }
            if self.releasing(records)
                && let Some(held) = self.census.slot(shard.shard)
            {
                steps.push(Step::Release {
                    shard: shard.shard,
                    host: held.host,
                    target: held.target,
                });
            }
        }
        steps
    }

    /// DIRECTORY-SCOPE: the release of one census entry whose shard is outside the view, `None` when the view holds
    /// the shard of every census entry. Of `n` such entries in shard order, the survey of tick number `tick` asks
    /// for entry `tick % n`, so `n` surveys in a row over one census ask for each entry once.
    fn release_outside(&self, tick: u64) -> Option<Step> {
        let listed = |shard: Shard| {
            (self.ordered)
                .binary_search_by_key(&shard, |held| held.shard)
                .is_ok()
        };
        let outside = || (self.census.entries()).filter(|&(shard, _)| !listed(shard));
        let turn = tick.checked_rem(outside().count() as u64)?;
        let (shard, entry) = outside().nth(turn as usize)?;
        Some(Step::Release {
            shard,
            host: entry.host,
            target: entry.target,
        })
    }
}

/// What [`Zone::admit`] decided: the attach starts it admitted, the `Need::Fresh` starts the census alone refused,
/// the number of them it charged, each taking an in-flight unit, and the new start credits they took. `skipped` and
/// `paced` list the queue's `Need::Standby` starts, by their index in the plan's shards, that the in-flight limit and
/// the start window left unadmitted after a charge. A start past the in-flight limit whose new attach a hold would
/// stop is in neither list, and one whose new attach the full window would stop is in `paced`.
struct Admission {
    admitted: Vec<(Shard, Host, VolumeId)>,
    refused: usize,
    charged: usize,
    credits: usize,
    skipped: Vec<usize>,
    paced: Vec<usize>,
    taken: Vec<(Shard, Host)>,
}

/// What stops a start's new attach in [`Zone::admit`]: the operator or zone host hold (HOLDS), or the start window
/// at `attach_starts_per_window`.
#[derive(Clone, Copy)]
enum Bar {
    Hold,
    Window,
    Share,
}

/// The layout refusal that the create step raises for `receipt` ahead of its spend, also on a tick whose budgets
/// are spent: for an open receipt the refusal of `Layout::check_created`, else the provider refusal `kept` holds
/// for the receipt's own request and attempt; for an issued receipt the refusal of `Layout::check_floor`, under
/// which `Reconciler::create_attempt` returns before any provider call.
pub(super) fn unissuable(
    receipt: &Receipt,
    kept: Option<&(Request, u32, LayoutRefusal)>,
) -> Option<LayoutRefusal> {
    match receipt.phase {
        Phase::Open => {
            let kept = kept.filter(|kept| (kept.0, kept.1) == (receipt.request, receipt.attempt));
            let refused = receipt.layout.check_created().err();
            refused.or(kept.map(|kept| kept.2))
        }
        Phase::Issued => receipt.layout.check_floor().err(),
        Phase::Created(_) => None,
    }
}

pub(super) fn unstarted(
    records: &ShardRecords,
    kept: Option<&(Request, u32, LayoutRefusal)>,
) -> bool {
    let ahead = |&&(request, attempt, _): &&(Request, u32, LayoutRefusal)| {
        attempt == UNSTARTED && request.generation > records.record.generation
    };
    pending(records).is_none() && kept.filter(ahead).is_some()
}

/// LAYOUT-LISTED for the volume `receipt` records as created: the answer of `Layout::check_listed` for the
/// receipt's layout on that volume's row of `view`'s volume listing. `None` for a receipt that records no volume,
/// and while the listing failed or holds no row of the volume, which leaves the volume's capacity and tag unread.
pub(super) fn listed_layout(
    receipt: &Receipt,
    view: &ZoneView,
) -> Option<Result<(), LayoutRefusal>> {
    let volume = receipt.phase.volume()?;
    let rows = view.volumes.as_ref().ok()?;
    let row = rows.iter().find(|row| row.volume == volume)?;
    Some(receipt.layout.check_listed(row.units, row.layout))
}

fn reserves(step: &Step) -> bool {
    matches!(step, Step::Reserve { .. })
}

fn zone_host_hold(view: &ZoneView, bounds: &ZoneBounds) -> bool {
    let bad = |host: &&HostView| matches!(host.verdict, HostEvidence::Lost | HostEvidence::Unknown);
    let present = || (view.hosts.iter()).filter(|host| host.entry.state != DirectoryState::Retired);
    let active = || present().filter(|host| host.entry.state == DirectoryState::Active);
    let beyond_partition = present().filter(bad).count() > view.directory.largest_partition();
    let fraction = bounds.config().host_hold;
    beyond_partition && fraction.exceeded_by(active().filter(bad).count(), active().count())
}

/// The shard's receipt of a later generation than its record, at every reach.
pub(crate) fn pending(records: &ShardRecords) -> Option<&Receipt> {
    (records.receipt.as_ref())
        .filter(|receipt| receipt.request.generation > records.record.generation)
}

/// The pending receipt of a `Shared` shard, whose replacement ends in a flip to the created volume.
pub(crate) fn flips(records: &ShardRecords) -> Option<&Receipt> {
    pending(records).filter(|_| records.record.reach == Reach::Shared)
}

pub(crate) fn unfenced_exit(
    bounds: &ZoneBounds,
    view: &ZoneView,
    records: &ShardRecords,
) -> Decision {
    let record = &records.record;
    let judged = &records.judgement;
    let read = bounds.unfenced_exit().is_some()
        && judged.health == Some(Health::Available)
        && records.page() == Some(PageZero::Unfenced)
        && replaced(record, &records.active, records.receipt.as_ref());
    if !read {
        return Decision::Retain;
    }
    let owner = |held: &ShardView| Some(held.records.as_ref().ok()?.as_ref()?.record.owner);
    let owners = view.shards.iter().filter_map(owner);
    let peers: Vec<HostEvidence> = (owners.filter(|host| *host != record.owner))
        .map(|host| verdict(view, host))
        .collect();
    let beside = peers.contains(&HostEvidence::Lost);
    let undecided = |read: &HostEvidence| !matches!(read, HostEvidence::Live | HostEvidence::Lost);
    let repeat = (records.receipt.as_ref()).is_some_and(|made| made.cause.run() > 0);
    let hold = judged.others > 0 || beside || repeat;
    if !hold && (!judged.complete || peers.iter().any(undecided)) {
        return Decision::Retain;
    }
    loss::unfenced(record, verdict(view, record.owner), hold)
}

fn exit_state(decision: Decision) -> Option<(ShardState, Option<Blocker>)> {
    match decision {
        Decision::Provision(_) => Some((ShardState::Replacing { phase: Phase::Open }, None)),
        Decision::Hold(Some(_)) => {
            Some((ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold)))
        }
        Decision::Hold(None) => Some((
            ShardState::ReplacementExhausted,
            Some(Blocker::ReplacementExhausted),
        )),
        Decision::Retain => None,
    }
}

pub(crate) fn evidenced(bounds: &ZoneBounds, view: &ZoneView, records: &ShardRecords) -> bool {
    let judged = &records.judgement;
    let lost = complete_loss(judged, loss_run(bounds.config().loss_ticks));
    match records.exit() {
        Exit::Outside => lost,
        Exit::Sealed => true,
        Exit::Unfenced => {
            let owner = verdict(view, records.record.owner) == HostEvidence::Lost;
            bounds.unfenced_exit().is_some() && ((owner && judged.complete) || lost)
        }
        Exit::Ended | Exit::Unread => false,
    }
}

pub(crate) fn lost_alone(bounds: &ZoneBounds, records: &ShardRecords) -> bool {
    let lost = complete_loss(&records.judgement, loss_run(bounds.config().loss_ticks));
    lost && bounds.unfenced_exit().is_none() && records.exit() == Exit::Unfenced
}

pub(crate) fn exit_hold_due(bounds: &ZoneBounds, view: &ZoneView, records: &ShardRecords) -> bool {
    let unsent = pending(records).is_some_and(|receipt| {
        receipt.phase.volume().is_none() && !receipt.held && !receipt.released
    });
    let beside = records.judgement.others > 0;
    unsent && beside && records.exit() == Exit::Unfenced && evidenced(bounds, view, records)
}

fn verdict(view: &ZoneView, host: Host) -> HostEvidence {
    let found = view.hosts.iter().find(|held| held.entry.host == host);
    found.map_or(HostEvidence::Unknown, |held| held.verdict)
}

/// Whether the marks' room exempts the attaching host alone, as `Reconciler::record_standby` reads it: the owner holds
/// a live attach of `volume` and no replacement receipt of a later generation is pending.
fn attaches_alone(records: &ShardRecords, volume: &VolumeRecord) -> bool {
    pending(records).is_none() && volume.live(records.record.owner).is_some()
}

pub(crate) fn marked(records: &ShardRecords) -> Option<loss::FenceMark> {
    let receipt = pending(records).filter(|receipt| next_generation(&records.record, receipt))?;
    let mark = receipt.fence?;
    let created = receipt.phase.volume()?;
    let named = records
        .record
        .spare
        .is_some_and(|(spare, _)| spare == created);
    (named && mark.volume == records.record.active).then_some(mark)
}

pub(crate) fn flip_awaits(records: &ShardRecords) -> bool {
    pending(records).is_some_and(|receipt| flip_pends(&records.record, receipt))
}

pub(crate) fn resumes(records: &ShardRecords) -> bool {
    let unheld = flips(records).is_some_and(|receipt| !receipt.held);
    let healthy = records.judgement.health == Some(Health::Available);
    unheld && healthy && !flip_awaits(records)
}

/// Whether the shard's own loss attempt serves the need that its ended standby left. An open attempt above
/// `attempts_max` (`ZoneConfig::create_attempts_max`) creates nothing and gives no owner, so it serves none.
pub(crate) fn attempt_serves(records: &ShardRecords, attempts_max: u32) -> bool {
    let latest = |host| records.active.latest_entry(host);
    let standby = records.record.standby.and_then(latest);
    let ended = standby.is_some_and(|(_, entry)| entry.kind == EventKind::Ended);
    let spent = |receipt: &Receipt| receipt.phase == Phase::Open && receipt.attempt > attempts_max;
    let receipt = pending(records).filter(|receipt| !receipt.held && !spent(receipt));
    let detaches = receipt.is_some_and(|receipt| receipt.attempt > 1 || flip_awaits(records));
    ended && detaches && !resumes(records)
}

/// The host of the first retained event of the volume `records`' pending receipt records as created, as its
/// replacement or spare record shows it, whatever that event's kind: no kind is asked of it. The plan counts
/// that host as holding a role while that record reads short of retired (`retired`); where the event is the
/// volume's attach, the flip names that host the shard's owner.
pub(crate) fn attacher(records: &ShardRecords) -> Option<Host> {
    let volume = created(records, made(records)?)?;
    volume.events.first().map(|event| event.host)
}

fn made(records: &ShardRecords) -> Option<VolumeId> {
    pending(records).and_then(|receipt| receipt.phase.volume())
}

/// The record the survey read of `made`, the volume a shard's pending receipt records as created.
pub(crate) fn created(held: &ShardRecords, made: VolumeId) -> Option<&VolumeRecord> {
    let read = [held.replacement.as_ref(), held.spare.as_ref()];
    let mut read = read.into_iter().flatten();
    read.find(|volume| volume.volume == made)
}

/// The plan excludes the attach host from future role holders when the volume identified by `made(records)` has
/// state `VolumeState::Retired` or higher. `SuccessorRule::State` refuses a write that moves a volume's state
/// backward. `retired` returns `false` when the survey lacks a matching volume record.
pub(crate) fn retired(records: &ShardRecords) -> bool {
    let volume = made(records).and_then(|made| created(records, made));
    volume.is_some_and(|volume| volume.state >= VolumeState::Retired)
}

/// Whether another spare or a retired record stops the created replacement's `Replace` step ahead of every effect
/// on `host`.
pub(crate) fn inert(records: &ShardRecords, host: Host) -> bool {
    let named = |made| names_other_spare(&records.record, made, host);
    made(records).is_some_and(named) || retired(records)
}

/// The created volume and the attaching host of a shard whose surveyed records start a debt (ATTACH-DEBT): the
/// pending receipt of a shard at reach `Shared` names the volume as created and `reconcile::unused` admits its
/// record under the host of its one attach event.
fn recorded(held: &ShardView) -> Option<(VolumeId, Host)> {
    let read = held.records.as_ref().ok()?.as_ref()?;
    let made = created(read, flips(read)?.phase.volume()?)?;
    debtor(made).map(|host| (made.volume, host))
}

/// A row of `volume` that lists `instance` shows the attachment, whatever else the volume's rows hold, and so
/// does a sighting of a refused listing that holds `instance` on `volume`. A whole listing with no row of the
/// volume, and rows of the volume that `ZoneView::listing` reads as one set of instance identifiers without the
/// instance, show it absent. `None` for a refused listing with no such sighting, and for rows without the
/// instance that disagree, hold an unreadable identifier or read in use with no attachment entry.
fn lists_attached(view: &ZoneView, volume: VolumeId, instance: InstanceId) -> Option<bool> {
    let Ok(rows) = &view.volumes else {
        let sighted = rows_of(view, volume).any(|id| id == instance.as_str());
        return sighted.then_some(true);
    };
    let mut held = rows.iter().filter(|row| row.volume == volume).peekable();
    if held.peek().is_none() {
        return Some(false);
    }
    if held.any(|row| row.attachments.iter().any(|id| id == instance.as_str())) {
        return Some(true);
    }
    view.listing(volume).map(|_| false)
}

/// The first of a debt's two omitting listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Absence {
    /// A survey's listing omitted the host's instance, and no survey has started since.
    Undated,
    /// The loop time of the first survey that started behind that listing. The caller reads it behind that
    /// listing's read, so a settle time counted from it stands between the two listings' reads.
    Dated(u64),
}

/// One replacement volume's attachment debt (ATTACH-DEBT): the shard the loop attributes the debt to, the host
/// it charges and the time it started, with the evidence the loop holds of the attachment. The shard has two
/// sources. Where the loop's own attach record write or a read of a shard's records starts the debt
/// (`Debts::wrote`, `recorded`), it is the shard whose pending receipt names the volume as created. Where the
/// restart pass names the volume (`Debts::name`), it is the shard the volume's record names: the pass names a
/// volume that the shard's pending receipt names as created, and one whose shard's records or receipt
/// failed to read, so such a debt can stand with no receipt read for it. The host is that of the loop's own
/// attach record write (`Debts::wrote`), or of the attach event of a record that `debtor` admits, as a survey
/// (`recorded`) or the restart read took it. The volume's record can name another host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Debt {
    shard: Shard,
    host: Host,
    /// The time the debt's bound counts from: the loop's time at the attach record write or at the survey that
    /// started the debt, and the time of the loop's first survey for a debt the restart read started.
    started_us: u64,
    /// The boot and sequence of the first report of the host's latest boot that listed the volume under a known
    /// attachment gauge.
    listed: Option<([u8; 16], u64)>,
    /// The first of the debt's two omitting listings (`Absence`), `None` while no listing behind the last
    /// sighting omitted the host's instance.
    absent: Option<Absence>,
    /// The evidence ended the debt. The entry stays in the memory while the attach record that started it can
    /// start it again, so one attach record starts one debt.
    ended: bool,
    /// This survey's restart pass named the volume (`Debts::name`).
    named: bool,
    /// The volume's previous debt charged this host at the survey whose plan placed the write that started this
    /// debt (`Debts::wrote`).
    retried: bool,
}

impl Debt {
    fn new(shard: Shard, host: Host, started_us: u64) -> Self {
        Self {
            shard,
            host,
            started_us,
            listed: None,
            absent: None,
            ended: false,
            named: false,
            retried: false,
        }
    }

    /// The debt charges its host at `now_us` while the evidence leaves it standing and it is younger than
    /// `max_us`, the configuration's `debt_max_us`.
    fn charges(&self, now_us: u64, max_us: u64) -> bool {
        !self.ended && now_us.saturating_sub(self.started_us) < max_us
    }

    /// True at the second of two reports that count the attachment: reports of the debt's host from one boot,
    /// the second of a later sequence, each with a known attachment gauge and an entry of `volume`. A report of
    /// another boot starts the pair again.
    fn counted(&mut self, view: &ZoneView, volume: VolumeId) -> bool {
        let seen = view.hosts.iter().find(|seen| seen.entry.host == self.host);
        let listing = |report: &&Arc<HostReport>| {
            let known = matches!(report.host.headroom.attachments, Gauge::Known { .. });
            known && report.entries.iter().any(|entry| entry.volume == volume)
        };
        let Some(report) = seen.and_then(|seen| seen.report.as_ref().filter(listing)) else {
            return false;
        };
        let sealed = (report.writer.boot, report.sequence);
        match self.listed {
            Some((boot, sequence)) if boot == sealed.0 => sealed.1 > sequence,
            _ => {
                self.listed = Some(sealed);
                false
            }
        }
    }

    /// The instance `view` lists for the debt's host, `None` where the view holds no entry of that host.
    fn instance(&self, view: &ZoneView) -> Option<InstanceId> {
        let seen = view.hosts.iter().find(|seen| seen.entry.host == self.host);
        seen.map(|seen| seen.entry.instance)
    }

    /// True at a survey whose listing omits the host's instance on `volume` and whose loop time, `now_us`, is
    /// `settle_us` or more behind the time of the debt's first absence. The first omitting listing leaves an
    /// absence with no time, which the next survey's start dates (`Debts::date`); an absence with no time ends
    /// nothing. A listing that shows the instance, or a refused listing's sighting of it, starts the pair again.
    fn absent(&mut self, view: &ZoneView, volume: VolumeId, now_us: u64, settle_us: u64) -> bool {
        let instance = self.instance(view);
        let attached = instance.and_then(|instance| lists_attached(view, volume, instance));
        match (attached, self.absent) {
            (Some(true), _) => self.absent = None,
            (Some(false), None) => self.absent = Some(Absence::Undated),
            (Some(false), Some(Absence::Dated(first_us))) => {
                return now_us.saturating_sub(first_us) >= settle_us;
            }
            // A survey's start dates the absence ahead of this reading, so no survey reaches this arm with an
            // absence that has no time; an absence with no time ends nothing.
            (Some(false), Some(Absence::Undated)) | (None, _) => {}
        }
        false
    }

    /// One survey's reading of the debt of `volume` at `now_us`; the return value keeps the entry in the memory.
    /// A survey that reads the shard's records with no pending receipt naming the volume as created drops the
    /// entry. A debt that charges takes the survey's report and listing as evidence. An entry that charges
    /// nothing stays while its shard's records are unread, or while they still start a debt of the volume on its
    /// host (`recorded`). An entry this survey's restart pass named reads the shard's records as unread.
    fn observe(
        &mut self,
        view: &ZoneView,
        volume: VolumeId,
        now_us: u64,
        config: &ZoneConfig,
    ) -> bool {
        let held = view.shards.iter().find(|held| held.shard == self.shard);
        let named = std::mem::take(&mut self.named);
        let pends = match held.map(|held| &held.records) {
            Some(Ok(Some(read))) if !named => Some(made(read) == Some(volume)),
            _ => None,
        };
        if pends == Some(false) {
            return false;
        }
        if self.charges(now_us, config.debt_max_us) {
            let counted = self.counted(view, volume);
            let absent = self.absent(view, volume, now_us, config.detach_settle_us);
            self.ended = counted || absent;
        }
        self.charges(now_us, config.debt_max_us)
            || pends.is_none()
            || held.and_then(recorded) == Some((volume, self.host))
    }
}

/// The loop's memory of ATTACH-DEBT: one [`Debt`] per replacement volume, so a host is charged once for a
/// volume. The default value holds no debt.
#[derive(Debug, Clone, Default)]
pub struct Debts {
    held: BTreeMap<VolumeId, Debt>,
    /// Restart: the loop's restart read is owed, so a debt may stand that `held` lacks.
    unread: bool,
}

impl Debts {
    /// While `volume` owes `host`, `owe` keeps the later `started_us`.
    pub(super) fn owe(&mut self, volume: VolumeId, (shard, host): (Shard, Host), started_us: u64) {
        let kept = |debt: &Debt| debt.host == host && debt.started_us >= started_us;
        if !self.held.get(&volume).is_some_and(kept) {
            self.held.insert(volume, Debt::new(shard, host, started_us));
        }
    }

    /// An attach request for `volume` that can land starts the debt's pair of omitting listings again by the
    /// volume alone, with no read of the debt's host: it can only hold a slot longer, up to the debt's bound.
    pub(super) fn sighted(&mut self, volume: VolumeId) {
        if let Some(debt) = self.held.get_mut(&volume) {
            debt.absent = None;
        }
    }

    /// The replacement step's read of `volume`'s attachments, `listed`: where it holds the instance of the host
    /// that the volume's debt charges, as `view` lists that host, the debt's pair of omitting listings starts
    /// again. A read without that instance changes nothing, whatever else it holds, and neither does a view with
    /// no entry of the host, as a survey's listing changes nothing there (`Debt::absent`).
    pub(super) fn shown(&mut self, view: &ZoneView, volume: VolumeId, listed: &[String]) {
        let Some(debt) = self.held.get_mut(&volume) else {
            return;
        };
        let instance = debt.instance(view);
        if instance.is_some_and(|instance| listed.iter().any(|id| id == instance.as_str())) {
            debt.absent = None;
        }
    }

    /// A survey's start at `now_us` gives each first absence that stands with no time that survey's loop time,
    /// whatever the survey's own listing then shows. The caller reads `now_us` behind the listing that omitted
    /// the instance, so the settle time `Debt::absent` counts from it stands between the two listings' reads.
    pub(super) fn date(&mut self, now_us: u64) {
        for debt in self.held.values_mut() {
            if debt.absent == Some(Absence::Undated) {
                debt.absent = Some(Absence::Dated(now_us));
            }
        }
    }

    /// The loop's attach record write for `volume` on `host` at `now_us` starts the volume's debt (`Debts::owe`).
    /// The new debt is `retried` if the previous debt charged `host` at `surveyed_us`, when the write's plan read
    /// it (`Debts::retry`).
    pub(super) fn wrote(
        &mut self,
        volume: VolumeId,
        at: (Shard, Host),
        (surveyed_us, now_us): (u64, u64),
        max_us: u64,
    ) {
        let charging = |debt: &Debt| debt.host == at.1 && debt.charges(surveyed_us, max_us);
        let retried = self.held.get(&volume).is_some_and(charging);
        self.owe(volume, at, now_us);
        if let Some(debt) = self.held.get_mut(&volume) {
            debt.retried = retried;
        }
    }

    /// For a volume in `Pass::named`, the next `Debt::observe` treats the shard's records as unread.
    fn name(&mut self, volume: VolumeId, at: (Shard, Host), started_us: u64) {
        self.owe(volume, at, started_us);
        if let Some(debt) = self.held.get_mut(&volume) {
            debt.named = true;
        }
    }

    /// One survey's reading of the debts at `now_us`. It starts the debt of each shard `view` read whose records
    /// start one (`recorded`) and whose volume the memory holds under no entry of that host, then gives each
    /// entry the survey's evidence and keeps the entries `Debt::observe` keeps.
    pub(super) fn observe(&mut self, view: &ZoneView, now_us: u64, config: &ZoneConfig) {
        for held in &view.shards {
            if let Some((volume, host)) = recorded(held)
                && (self.held.get(&volume)).is_none_or(|debt| debt.host != host)
            {
                self.owe(volume, (held.shard, host), now_us);
            }
        }
        self.held
            .retain(|&volume, debt| debt.observe(view, volume, now_us, config));
    }

    /// The restart read's judgment of `held`, the records it read of a shard the directory omits, which is a
    /// survey's judgment of a listed shard's records: a debt of the shard whose volume the pending receipt no
    /// longer names as created ends, and the debt the records start (`recorded`) starts at `started_us`.
    /// Records that failed to read, and an absent shard record, change nothing.
    fn recall(&mut self, held: &ShardView, started_us: u64) {
        let Ok(Some(read)) = &held.records else {
            return;
        };
        let pending = made(read);
        self.held
            .retain(|&volume, debt| debt.shard != held.shard || pending == Some(volume));
        if let Some((volume, host)) = recorded(held) {
            self.owe(volume, (held.shard, host), started_us);
        }
    }

    /// Whether the loop's restart read is owed (Restart of ATTACH-DEBT).
    pub(super) fn unread(&self) -> bool {
        self.unread
    }

    fn holds(&self, volume: VolumeId) -> bool {
        self.held.contains_key(&volume)
    }

    /// `retry` returns the host eligible for `volume`'s one discounted attach record write.
    fn retry(&self, volume: VolumeId, now_us: u64, max_us: u64) -> Option<Host> {
        let debt = self.held.get(&volume)?;
        (debt.charges(now_us, max_us) && !debt.retried).then_some(debt.host)
    }

    /// The count of debts that charge each host at `now_us` under the bound `max_us`.
    pub(super) fn by_host(&self, now_us: u64, max_us: u64) -> BTreeMap<Host, u64> {
        let mut owed: BTreeMap<Host, u64> = BTreeMap::new();
        for debt in (self.held.values()).filter(|debt| debt.charges(now_us, max_us)) {
            let count = owed.entry(debt.host).or_default();
            *count = count.saturating_add(1);
        }
        owed
    }
}

/// Whether `record` names a spare other than `volume` under its attaching `host`. The plan and the `Replace` step
/// read a created replacement by this one rule: the step refuses the replacement's attach record and attach request
/// with `Spare` (ATTACH-ENTRY in `zone_loop::replace`), and the plan charges its host nothing for it.
pub(crate) fn names_other_spare(record: &ShardRecord, volume: VolumeId, host: Host) -> bool {
    record.spare.is_some_and(|spare| spare != (volume, host))
}

/// LOSS-NEEDS-EVIDENCE: `zone_loop::replace` requires loss admission for an isolated receipt start, a create, the
/// replacement's attach record and attach request, spare naming, and the flip. The latch, the owed and lost abandons,
/// the rejection and the settling read remain eligible in either loss-admission state. `judged` reads the active
/// volume lost on a complete view whose run of complete views is at least `needed` (`loss_run`).
pub(crate) fn complete_loss(judged: &VolumeJudgement, needed: u32) -> bool {
    judged.health == Some(Health::Lost) && judged.complete && judged.streak >= needed
}

pub(crate) fn admitted(records: &ShardRecords, needed: u32) -> bool {
    match records.record.reach {
        Reach::Shared => complete_loss(&records.judgement, needed),
        Reach::Instance | Reach::Attached => (records.receipt.as_ref())
            .is_some_and(|receipt| reconcile::marks(receipt, &records.record).is_ok()),
    }
}

/// `closed_by_takeover` checks the active volume's record for a takeover mark.
pub(crate) fn closed_by_takeover(records: &ShardRecords) -> bool {
    let made = made(records);
    let named = (records.record.spare).is_some_and(|(spare, _)| made == Some(spare));
    named && records.active.deposed(records.record.owner).is_some()
}

pub(crate) fn next_generation(record: &ShardRecord, receipt: &Receipt) -> bool {
    Some(receipt.request.generation.get()) == record.generation.get().checked_add(1)
}

fn loss_read(records: &ShardRecords, kept: bool) -> bool {
    if records.record.reach != Reach::Shared {
        return false;
    }
    let judged = &records.judgement;
    let lost = kept || (judged.health == Some(Health::Lost) && judged.confirmed);
    let read = matches!(records.exit(), Exit::Outside | Exit::Unfenced | Exit::Ended);
    lost && read
}

fn loss_beside(records: &ShardRecords, kept: bool) -> bool {
    loss_read(records, kept) && records.judgement.others > 0
}

pub(crate) fn hold_due(records: &ShardRecords, kept: bool) -> bool {
    let unheld = pending(records).is_none_or(|receipt| !receipt.held && !receipt.released);
    loss_beside(records, kept) && unheld
}

pub(crate) fn end_hold_due(bounds: &ZoneBounds, records: &ShardRecords, kept: bool) -> bool {
    let released = pending(records)
        .is_some_and(|receipt| receipt.phase != Phase::Issued && !receipt.held && receipt.released);
    let ends = records.exit() == Exit::Ended || lost_alone(bounds, records);
    released && ends && loss_read(records, kept)
}

/// Whether the shard's enrollment serves a fresh need, which goes first among the in-flight steps and among the
/// slots that ask for a unit (UNITS).
fn fresh_need(plan: &ShardPlan) -> bool {
    let need = Need::Fresh;
    matches!(plan.state, ShardState::Enrolling { need: held, .. } if held == need)
}

pub(super) fn stated(hosts: &[HostView]) -> Vec<Peer> {
    let stated = |view: &HostView| {
        let instance = view.stated?;
        let host = view.entry.host;
        Some(Peer { host, instance })
    };
    hosts.iter().filter_map(stated).collect()
}

pub(super) fn last_stated(hosts: &[HostView]) -> Vec<Peer> {
    let stated = |view: &HostView| {
        let instance = view.last_stated?;
        let host = view.entry.host;
        Some(Peer { host, instance })
    };
    hosts.iter().filter_map(stated).collect()
}

pub(super) fn peers<'h>(hosts: impl Iterator<Item = &'h HostEntry>) -> Vec<Peer> {
    let peer = |entry: &HostEntry| Peer {
        host: entry.host,
        instance: entry.instance,
    };
    hosts.map(peer).collect()
}

/// `relists` returns true where the plan may end `host`'s attach of `record`'s active volume, [`relist_ready`] names
/// the instance of that attach as gone, and the active volume's listing shows the instance. A late or absent listing
/// counts as one that shows the instance.
pub(super) fn relists(
    view: &ZoneView,
    (peers, stated): (&[Peer], &[Peer]),
    record: &ShardRecord,
    volume: &VolumeRecord,
    host: Host,
) -> bool {
    let gone = relist_ready(volume, host, peers, stated, &[]);
    let omitted = |instance: InstanceId| {
        let listing = view.listing(record.active);
        listing.is_some_and(|ids| ids.iter().all(|id| id != instance.as_str()))
    };
    let listed = |instance| view.late_volumes || !omitted(instance);
    reclaimable(record, host) && gone.is_some_and(|(_, instance)| listed(instance))
}

/// UNITS: gives the `free` units the kept slots left to the slots of `shards` that ask, a fresh need's slot first
/// where `fresh` says one asks, then by shard, and returns the number given; a slot that gets none stays
/// `Unit::Waiting`. `plan` calls this ahead of `Zone::admit`, so a slot that asks goes ahead of the tick's new
/// starts. It gives no more than `free`, which keeps the plan's count within `enroll_inflight_max`. The function
/// stands outside `plan` and is marked cold: it runs only on a survey where a slot asks, and its instructions
/// stay out of the path of every other plan.
#[cold]
#[inline(never)]
fn grant(shards: &mut [ShardPlan], free: usize, fresh: bool) -> usize {
    let turns: &[bool] = if fresh { &[true, false] } else { &[false] };
    let mut given = 0;
    for &turn in turns {
        for plan in shards.iter_mut() {
            if plan.unit == Unit::Waiting && fresh_need(plan) == turn && given < free {
                given += 1;
                plan.unit = Unit::Held;
            }
        }
    }
    given
}

/// The plan of one observation under `context`. Each shard's [`ShardRecords::active`] is the volume record of its
/// record's active volume, which the survey reads under that volume's key; the plan reads every attach of the active
/// volume from it. The plan keeps the in-flight limit (UNITS): it counts at most `enroll_inflight_max` units,
/// whatever [`Context::units`] names, and counts a slot only where the context names it or a unit is free.
pub fn plan(observation: &Observation, context: &Context<'_>) -> Plan {
    let mut holds = Holds {
        warm_up: context.warming,
        ..Holds::default()
    };
    let idle = |holds, shards, inflight| Plan {
        steps: Vec::new(),
        refused: Vec::new(),
        mismatched: Vec::new(),
        parked: Vec::new(),
        capped: Vec::new(),
        strays: Vec::new(),
        relisted: Vec::new(),
        deferred: Vec::new(),
        kept: BTreeSet::new(),
        withholds: BTreeMap::new(),
        awaited: Vec::new(),
        shards,
        holds,
        inflight,
        taken: Vec::new(),
        starts: Vec::new(),
        picks: Picks::new(),
        replacing: BTreeSet::new(),
    };
    let Ok(view) = &observation.zone else {
        return idle(holds, Vec::new(), 0);
    };
    holds.operator = view.directory.zone_hold();
    holds.zone_host = zone_host_hold(view, context.bounds);
    let mut ordered: Vec<&ShardView> = view.shards.iter().collect();
    ordered.sort_by_key(|shard| shard.shard);
    let unobserved = |shard: &ShardView, source| ShardPlan {
        shard: shard.shard,
        state: ShardState::Unobserved(source),
        blocker: Some(Blocker::StoreUnavailable),
        target: None,
        protected: false,
        closed: None,
        unit: Unit::Absent,
        limit: None,
    };
    let census = match &view.census {
        Ok(census) => census,
        Err(source) => {
            let shards = ordered.iter().map(|shard| unobserved(shard, *source));
            return idle(holds, shards.collect(), 0);
        }
    };
    let mut zone = Zone::new(view, &ordered, census, context);
    let budget = context.bounds.config().enroll_inflight_max as usize;
    // UNITS: the slot of a shard the survey did not read keeps the unit the last survey counted for it, within
    // the limit and while its host does not read lost, and asks for none.
    let kept_unread = |zone: &Zone<'_>, shard: Shard, inflight: usize| {
        let kept = |slot: standbys::Entry| {
            !zone.lost(slot.host) && (context.units).contains(&(shard, slot.host, slot.target))
        };
        match inflight < budget && census.slot(shard).is_some_and(kept) {
            true => Unit::Held,
            false => Unit::Absent,
        }
    };
    let mut inflight = 0;
    let (mut asking, mut asking_fresh) = (false, false);
    let mut unprotected: BTreeMap<Host, usize> = BTreeMap::new();
    let mut shards = Vec::with_capacity(ordered.len());
    let mut works = Vec::new();
    let mut standing = Vec::new();
    let mut reclaims = Vec::new();
    // HOLD-UNDER-NAMED-SHARD: the steps the plan holds back over a volume whose record names another shard, in
    // shard order, for `Plan::refused`.
    let mut conflicted = Vec::new();
    let mut exchanges = BTreeSet::new();
    // The places in `shards` of the asking slots whose host's attach the tick ends.
    let mut ending = Vec::new();
    let mut capacity: Vec<(usize, usize)> = Vec::new();
    let mut withholds = BTreeMap::new();
    for shard in &ordered {
        match &shard.records {
            Err(source) => {
                let unit = kept_unread(&zone, shard.shard, inflight);
                inflight += usize::from(unit == Unit::Held);
                let plan = unobserved(shard, *source);
                shards.push(ShardPlan { unit, ..plan });
            }
            Ok(None) if census.slot(shard.shard).is_some() => {
                let unit = kept_unread(&zone, shard.shard, inflight);
                inflight += usize::from(unit == Unit::Held);
                let plan = unobserved(shard, Source::Store(StoreError::Absent));
                shards.push(ShardPlan { unit, ..plan });
            }
            Ok(None) => shards.push(ShardPlan {
                shard: shard.shard,
                state: ShardState::Initial,
                blocker: None,
                target: None,
                protected: false,
                closed: None,
                unit: Unit::Absent,
                limit: None,
            }),
            Ok(Some(records)) if !records.record.storable() => {
                let mut plan = zone.unwritten(records);
                plan.name_foreign(records);
                shards.push(plan);
                zone.sightings(records, &[]);
            }
            Ok(Some(records)) => {
                let hold = context.withheld.get(&records.record.shard).copied();
                let held_back = |host: Host| hold.is_some_and(|target| target != host);
                let mut ends = zone.ends(records);
                ends.retain(|&host| !held_back(host));
                let waits = |host: Host| zone.end_waits(&records.active, host);
                // UNITS: a refused `Step::End` for the same shard and host suppresses the slot claim and turns an
                // in-flight `Step::Attach` for that host into `Work::Idle`.
                let barred = |host| {
                    let end = Step::End {
                        shard: records.record.shard,
                        host,
                        fenced: false,
                    };
                    zone.refused.contains(&end)
                        || zone.mismatched.contains(&end)
                        || (ends.contains(&host) && waits(host))
                };
                let claim = zone.holds_slot(records);
                let claim = claim.filter(|(slot, _)| {
                    !barred(slot.host)
                        && !(held_back(slot.host) && records.active.live(slot.host).is_none())
                });
                let running: Vec<Host> = (ends.iter().copied())
                    .filter(|&host| !waits(host))
                    .collect();
                let (mut plan, work, silent, enrolled) = zone.assess(records, &running);
                let needs = matches!(
                    plan.state,
                    ShardState::NoCandidate | ShardState::Closed | ShardState::Enrolling { .. }
                );
                let alone = zone.unlisted_alone(records).filter(|_| needs);
                standing.extend(alone.map(|host| (shards.len(), host, records, barred(host))));
                let bound = plan.blocker == Some(Blocker::MoveBound);
                if bound || !context.slots.bound(shard.shard) || fresh_need(&plan) {
                    withholds.insert(shard.shard, bound);
                }
                let owed = !matches!(
                    plan.state,
                    ShardState::StandbyUnknown | ShardState::OwnerUnknown
                ) && !bound
                    && !records.unformatted
                    && !zone.paused(records);
                let claim = claim.filter(|_| owed);
                let work = match work {
                    Work::InFlight(_, Step::Attach { host, .. }) if barred(host) => Work::Idle,
                    Work::Start(start) => {
                        let stops = |step: &Step| matches!(*step, Step::Attach { host, .. } if barred(host));
                        let next = start.next.filter(|step| !stops(step));
                        Work::Start(Start { next, ..start })
                    }
                    work => work,
                };
                // HOLD-UNDER-NAMED-SHARD: `reserve`, the attach step and `designate` refuse a volume whose record
                // names another shard. The shard keeps the state `assess` reads and takes no work, so `admit`
                // gives it no census place, unit, headroom or write, and its step joins the refused lines.
                let work = match work {
                    Work::Idle => Work::Idle,
                    work if !foreign(&records.active, records.record.shard) => work,
                    Work::InFlight(_, step) | Work::Parked(step, _) => {
                        conflicted.push(step);
                        Work::Idle
                    }
                    Work::Start(_) => {
                        if let ShardState::Enrolling { host, .. } = plan.state {
                            conflicted.push(Step::Reserve {
                                shard: records.record.shard,
                                host,
                                target: Target::of(&records.record),
                            });
                        }
                        Work::Idle
                    }
                };
                match claim {
                    Some((slot, Claim::Kept)) if inflight < budget => {
                        inflight += 1;
                        plan.unit = Unit::Held;
                        if ends.contains(&slot.host) {
                            exchanges.insert(shard.shard);
                        }
                    }
                    Some((slot, _)) => {
                        plan.unit = Unit::Waiting;
                        asking = true;
                        asking_fresh |= fresh_need(&plan);
                        if ends.contains(&slot.host) {
                            ending.push(shards.len());
                        }
                    }
                    None => {}
                }
                let withheld = holds.operator || holds.zone_host;
                let crowded = zone.crowded(records, enrolled, &ends, withheld);
                if let Some(standby) = zone.silent(records).filter(|_| silent) {
                    zone.name_silent(&mut plan, records, standby);
                }
                plan.name_foreign(records);
                let shard = records.record.shard;
                let fenced = zone.fences(records, &ends);
                let planned: &[Step] = if holds.warm_up { &[] } else { &fenced };
                zone.sightings(records, planned);
                let end = |host: Host, fenced: bool| Step::End {
                    shard,
                    host,
                    fenced,
                };
                reclaims.extend(ends.iter().map(|&host| end(host, false)));
                if let Some(host) = crowded.filter(|&host| !fenced.contains(&end(host, true))) {
                    capacity.push((reclaims.len(), shards.len()));
                    reclaims.push(end(host, false));
                }
                let detaches =
                    |step: &Step| matches!(*step, Step::Detach { host, .. } if held_back(host));
                let alone = matches!(plan.state, ShardState::NoCandidate | ShardState::Closed);
                let unwinds = zone.unwinds(records, alone);
                reclaims.extend(unwinds.into_iter().filter(|step| !detaches(step)));
                reclaims.extend(fenced);
                if !plan.protected && records.record.attempts > 0 {
                    *unprotected.entry(records.record.owner).or_default() += 1;
                }
                if !matches!(work, Work::Idle) {
                    works.push((shards.len(), work));
                }
                shards.push(plan);
            }
        }
    }
    if asking {
        inflight += grant(&mut shards, budget - inflight, asking_fresh);
        // UNITS: a slot that asked and took a unit hands it to its shard's replacement like a slot that kept it.
        let granted = ending.iter().map(|&at| &shards[at]);
        let granted = granted.filter(|plan| plan.unit == Unit::Held);
        exchanges.extend(granted.map(|plan| plan.shard));
    }
    for &(at, of) in capacity.iter().rev() {
        if shards[of].unit == Unit::Waiting {
            reclaims.remove(at);
        }
    }
    if holds.warm_up {
        return Plan {
            relisted: zone.relisted,
            awaited: zone.awaited,
            ..idle(holds, shards, inflight)
        };
    }
    let mut steps = Vec::new();
    let mut flight = Vec::new();
    let mut queue = Vec::new();
    let mut parked = Vec::new();
    for (at, work) in works {
        let hold = context.withheld.get(&shards[at].shard).copied();
        match work {
            Work::InFlight(_, Step::Designate { .. }) | Work::Start(_) if hold.is_some() => {}
            Work::InFlight(_, Step::RecordAttach { host, .. })
            | Work::Parked(Step::RecordAttach { host, .. }, _)
                if hold.is_some_and(|target| target != host) => {}
            // UNITS: a slot that asked and found no unit free takes no attach record and no attach request.
            Work::InFlight(
                _,
                step @ (Step::RecordAttach { host, .. } | Step::Attach { host, .. }),
            ) if shards[at].unit == Unit::Waiting
                && census
                    .slot(shards[at].shard)
                    .is_some_and(|slot| slot.host == host) =>
            {
                let recording = matches!(step, Step::RecordAttach { .. });
                if !(holds.operator || (holds.zone_host && recording)) {
                    shards[at].limit = Some(Limit::EnrollInflightMax);
                }
                withholds.insert(shards[at].shard, true);
            }
            Work::InFlight(need, step) => flight.push((need, step)),
            Work::Start(start) => queue.push((at, start)),
            Work::Parked(step, Parked::Listed | Parked::Capped) => parked.push(step),
            Work::Parked(step, Parked::Stated) => zone.mismatched.push(step),
            Work::Idle => {}
        }
    }
    flight.sort_by_key(|(need, step)| (*need != Need::Fresh, step.shard()));
    let held = |step: &Step| {
        let attaching = matches!(step, Step::RecordAttach { .. } | Step::Attach { .. });
        let recording = matches!(step, Step::RecordAttach { .. });
        (holds.operator && attaching) || (holds.zone_host && recording)
    };
    flight.retain(|(_, step)| !held(step));
    steps.extend(flight.iter().map(|(_, step)| *step));
    let flown = steps.len();
    let gone = |step: &Step| matches!(step, Step::ReleaseAttach { .. });
    steps.extend(reclaims.iter().copied().filter(|step| !gone(step)));
    steps.extend(reclaims.iter().copied().filter(gone));
    queue.sort_by_key(|&(at, start)| {
        let shard = shards[at].shard;
        let exposure = context.exposure.of(shard, context.now_us);
        let turn = (context.silent.contains(&shard))
            .then(|| context.exposure.turn(shard))
            .flatten();
        let owner = start.records.record.owner;
        let owner = unprotected.get(&owner).copied().unwrap_or_default();
        (
            start.need != Need::Fresh,
            turn,
            Reverse(exposure),
            Reverse(owner),
            shard,
        )
    });
    let Admission {
        mut admitted,
        refused,
        charged,
        credits,
        skipped,
        paced,
        taken,
    } = zone.admit(
        context,
        holds,
        (inflight, &exchanges),
        (&queue, &ordered),
        &mut shards,
        &mut steps,
    );
    let mut reserving: BTreeSet<Shard> = (steps.iter())
        .filter(|step| reserves(step))
        .map(Step::shard)
        .collect();
    let mut releases = zone.releases(&ordered, &shards, &reserving);
    let wanted = (refused + census.len().saturating_sub(zone.cap())).saturating_sub(releases.len());
    if refused > 0 && wanted > 0 {
        let mut donors: Vec<usize> = (queue.iter())
            .filter(|(at, start)| {
                start.need == Need::Standby
                    && reserving.contains(&shards[*at].shard)
                    && zone.releasing(start.records)
            })
            .map(|&(at, _)| at)
            .collect();
        donors.sort_unstable();
        donors.truncate(wanted);
        let withheld: BTreeSet<Shard> = donors.iter().map(|&at| shards[at].shard).collect();
        if !withheld.is_empty() {
            steps.retain(|step| !reserves(step) || !withheld.contains(&step.shard()));
            admitted.retain(|(held, ..)| !withheld.contains(held));
            reserving.retain(|shard| !withheld.contains(shard));
            for at in donors {
                shards[at].blocker = Some(Blocker::CensusFull);
            }
            releases = zone.releases(&ordered, &shards, &reserving);
        }
    }
    // A standby start that a charged fresh start's start credit or in-flight unit left unadmitted, and whose entry
    // the tick releases, gives its place to the fresh need as a withheld one does, and reads so, ahead of its
    // host-side blocker. A start the window left out would have taken a unit with its credit, so it counts against
    // the charged units as well. `admit` lists no start a hold stops, and lists a start past the in-flight limit that
    // the full window stops among the window's, so a charged unit marks no start that a hold or the window stops.
    let mut units = charged;
    for (mut yielded, taken) in [(paced, credits), (skipped, charged)] {
        yielded.retain(|&at| {
            let plan = &shards[at];
            let unreserved = matches!(
                plan.state,
                ShardState::Enrolling {
                    phase: EnrollPhase::Unreserved,
                    ..
                }
            );
            unreserved && releases.iter().any(|step| step.shard() == plan.shard)
        });
        yielded.sort_unstable();
        yielded.truncate(taken.min(units));
        units -= yielded.len();
        for at in yielded {
            shards[at].blocker = Some(Blocker::CensusFull);
        }
    }
    // SILENT-STANDBY: a start that the admission or a pass above left with no host reads its silent standby.
    for &(at, start) in &queue {
        if let Some(standby) = zone.silent(start.records) {
            zone.name_silent(&mut shards[at], start.records, standby);
        }
    }
    let mut asked = Vec::new();
    for (at, host, records, barred) in standing {
        let shard = shards[at].shard;
        let enrolls = |step: &Step| {
            let enrolling = matches!(
                step,
                Step::Reserve { .. }
                    | Step::RecordAttach { .. }
                    | Step::Attach { .. }
                    | Step::Designate { .. }
            );
            enrolling && step.shard() == shard
        };
        let judged = records.judgement.health.is_some();
        let enrolling = steps.iter().chain(&conflicted).any(enrolls);
        if barred || !judged || holds.operator || enrolling {
            continue;
        }
        let step = Step::Attach {
            shard,
            host,
            target: Target::of(&records.record),
        };
        match foreign(&records.active, shard) {
            true => conflicted.push(step),
            false => asked.push(step),
        }
    }
    steps.splice(flown..flown, asked);
    let charge = |steps: &[Step]| steps.iter().filter(|step| writes(step)).count();
    let mut used = charge(&steps);
    steps.extend(releases);
    zone.pick_disks(&ordered, &mut shards, &steps);
    let replaces = zone.replacements(&ordered, &shards, (holds, &steps));
    let replaced: BTreeSet<Shard> = replaces.iter().map(Step::shard).collect();
    let paged = |shard: Shard| context.fenced.contains(&shard) && replaced.contains(&shard);
    let stood = std::mem::take(&mut zone.stood).into_iter();
    zone.deferred
        .extend(stood.filter(|step| !paged(step.shard())));
    steps.extend(replaces);
    steps.extend(zone.release_outside(context.tick));
    // The steps behind the reservations keep the writes that reach them.
    let (most, total) = (
        context.bounds.config().writes_per_tick as usize,
        charge(&steps),
    );
    let most = most.min(total.max(most) - (total - used));
    let mut renewals = Vec::new();
    let mut reserved = VecDeque::new();
    for &(_, start) in &queue {
        let of = start.records.record.shard;
        let admitted = steps
            .iter()
            .find(|step| reserves(step) && step.shard() == of);
        let admitted = admitted.copied();
        let next = (start.next.filter(|step| !held(step))).and_then(|next| match next {
            Step::RecordAttach {
                shard,
                host,
                target,
            }
            | Step::Attach {
                shard,
                host,
                target,
            }
            | Step::Designate {
                shard,
                host,
                target,
            } => Some((
                next,
                Step::Reserve {
                    shard,
                    host,
                    target,
                },
            )),
            _ => None,
        });
        let brings = next.filter(|&(_, reserve)| admitted == Some(reserve));
        if next.is_some() && brings.is_none() {
            withholds.insert(of, true);
        }
        let brings = brings.map(|(next, _)| next);
        reserved.extend(admitted.map(|reserve| (start.need, reserve, brings)));
    }
    // A slot at an earlier attempt needs its reservation and the step behind it in one tick: an owner whose attempt
    // rises ahead of each survey leaves a reservation alone one attempt behind again. So where the writes cover no
    // further step, the last reservations of the queue give theirs to the first slot that has a step to take.
    while let Some((need, reserve, next)) = reserved.pop_front() {
        let Some(next) = next else { continue };
        let needs = usize::from(writes(&next));
        let short = (used + needs).saturating_sub(most);
        if short > reserved.len() {
            withholds.insert(reserve.shard(), true);
            continue;
        }
        for (_, last, _) in reserved.split_off(reserved.len() - short) {
            steps.retain(|step| *step != last);
            withholds.insert(last.shard(), true);
        }
        used = used + needs - short;
        steps.retain(|step| *step != reserve);
        renewals.push(reserve);
        flight.push((need, next));
    }
    if !renewals.is_empty() {
        renewals.sort_by_key(Step::shard);
        flight.sort_by_key(|(need, step)| (*need != Need::Fresh, step.shard()));
        let ahead = |(need, _): &&(Need, Step)| *need == Need::Fresh;
        let first = flight.iter().filter(ahead);
        let rest = flight.iter().filter(|held| !ahead(held));
        let laid: Vec<Step> = (first.map(|(_, step)| *step))
            .chain(renewals)
            .chain(rest.map(|(_, step)| *step))
            .collect();
        steps.splice(..flown, laid);
    }
    let kept_back = |step: &Step| {
        matches!(*step, Step::End { shard, host, fenced: false }
            if context.withheld.get(&shard).is_some_and(|&target| target != host))
    };
    zone.refused.retain(|step| !kept_back(step));
    zone.mismatched.retain(|step| !kept_back(step));
    Plan {
        steps,
        refused: {
            let mut refused = std::mem::take(&mut zone.refused);
            refused.extend(conflicted);
            refused
        },
        mismatched: std::mem::take(&mut zone.mismatched),
        parked,
        capped: std::mem::take(&mut zone.capped),
        strays: std::mem::take(&mut zone.strays),
        relisted: std::mem::take(&mut zone.relisted),
        deferred: std::mem::take(&mut zone.deferred),
        kept: context.kept.clone(),
        withholds,
        awaited: std::mem::take(&mut zone.awaited),
        shards,
        holds,
        inflight,
        taken,
        starts: admitted,
        picks: std::mem::take(&mut zone.picks),
        replacing: std::mem::take(&mut zone.granted),
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Memory {
    started_us: Option<u64>,
    pub(super) last_us: Option<u64>,
    tick: u64,
    /// The identity the loop issued its last survey under, until [`Memory::revoke`] withdraws it.
    issued: Option<Arc<()>>,
    /// The sources warm-up has seen whole on some call: `reports`, `instances` and `volumes` from the flag of
    /// `Observation::complete`, and `store` from `Observation::answered`.
    seen: Completeness,
    own: bool,
    starts: BTreeMap<(Shard, Host, VolumeId), u64>,
    pub(super) exposure: Exposure,
    pub(super) unserved: Clocks,
    /// SILENT-STANDBY: each shard's current run of surveys on which the rule's evidence stands.
    pub(super) named: Named,
    /// NOMINATION-WAIT: the takeovers that the unhealthy count of SILENT-STANDBY waits for.
    pub(super) taking: Taking,
    /// RETURN-ONCE: the return of an owner that last started each shard's run anew.
    pub(super) returned: Returns,
    pub(super) owed: Owed,
    pub(super) slots: Slots,
    /// The census slots that hold an in-flight unit behind the last survey that read a census: those its plan
    /// counted, and those `ZoneLoop::actuate` reserved since (UNITS). A survey with no zone or no census leaves
    /// the list as it stands, and a new loop starts with none.
    pub(super) units: Vec<(Shard, Host, Target)>,
    replacing: BTreeSet<Shard>,
    /// ATTACH-DEBT: written by each survey and by `ZoneLoop::replace` at an attach record it writes, and read as
    /// [`Context::debts`].
    pub(super) debts: Debts,
    /// The due volumes the loop's last survey left unread: its pass failed to read or decode the record, or it
    /// made no pass.
    pub(super) unread: BTreeSet<VolumeId>,
    /// The due volumes of the last survey that read a volume listing.
    due: Option<BTreeSet<VolumeId>>,
    pub(super) retired: BTreeSet<VolumeId>,
}

/// One survey of [`ZoneLoop::survey`]: the observation, the plan made over it and the zone's status, with the
/// reading of the moves the plan was made under and the identity the loop issued the survey under.
///
/// ISSUED-WHOLE: a survey's parts are private to this module and [`ZoneLoop::survey`] is their one writer, so the
/// plan a caller hands to `ZoneLoop::actuate` is the plan the loop made over that observation. A clone shares the
/// identity and holds equal parts. `Survey::edit`, the one way to change a part, is compiled into test builds
/// alone.
///
/// A caller outside the crate reads each part through its accessor:
///
/// ```
/// # use kestrike::failover::zone_loop::plan::Survey;
/// fn steps(survey: &Survey) -> usize {
///     let _ = (survey.observation(), survey.status());
///     survey.plan().steps.len()
/// }
/// ```
///
/// It borrows no part as a field, and it finds no editor:
///
/// ```compile_fail,E0616
/// # use kestrike::failover::zone_loop::plan::Survey;
/// fn part(survey: &mut Survey) {
///     let _ = &mut survey.plan;
/// }
/// ```
///
/// ```compile_fail,E0616
/// # use kestrike::failover::zone_loop::plan::Survey;
/// fn part(survey: &mut Survey) {
///     let _ = &mut survey.observation;
/// }
/// ```
///
/// ```compile_fail,E0616
/// # use kestrike::failover::zone_loop::plan::Survey;
/// fn part(survey: &mut Survey) {
///     let _ = &mut survey.status;
/// }
/// ```
///
/// ```compile_fail,E0599
/// # use kestrike::failover::zone_loop::plan::Survey;
/// fn part(survey: &mut Survey) {
///     let _ = survey.edit();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct Survey {
    observation: Observation,
    plan: Plan,
    status: ZoneStatus,
    moves: Moves,
    /// The shards whose named standby the survey read silent (SILENT-STANDBY).
    silent: BTreeSet<Shard>,
    taking: BTreeSet<Shard>,
    failed: BTreeSet<(Shard, Host)>,
    issued: Arc<()>,
}

impl Survey {
    pub fn observation(&self) -> &Observation {
        &self.observation
    }

    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    pub fn status(&self) -> &ZoneStatus {
        &self.status
    }

    /// The reading of the moves outside the gate the plan was made under (SERVED in `zone_loop::deploy`).
    pub(super) fn moves(&self) -> &Moves {
        &self.moves
    }

    /// The shards whose named standby the plan read silent (SILENT-STANDBY), which the reservation of a successor
    /// takes as that standby's loss evidence.
    pub(super) fn silent(&self) -> &BTreeSet<Shard> {
        &self.silent
    }

    pub(super) fn failed(&self) -> &BTreeSet<(Shard, Host)> {
        &self.failed
    }

    pub(super) fn taking(&self) -> &BTreeSet<Shard> {
        &self.taking
    }

    /// The survey's parts for a case to change before it actuates. The survey keeps its identity and its reading
    /// of the moves, so `ZoneLoop::actuate` admits it as it admits the survey the loop issued. The method is public
    /// under `cfg(test)`, so the doctest of [`Survey`] that calls it compiles only where a build outside the
    /// crate's tests holds it.
    #[cfg(test)]
    pub fn edit(&mut self) -> Edit<'_> {
        Edit {
            observation: &mut self.observation,
            plan: &mut self.plan,
            status: &mut self.status,
        }
    }
}

/// The parts of a [`Survey`] that a case changes through [`Survey::edit`].
#[cfg(test)]
pub struct Edit<'a> {
    pub(crate) observation: &'a mut Observation,
    pub(crate) plan: &'a mut Plan,
    pub(crate) status: &'a mut ZoneStatus,
}

impl Memory {
    pub(crate) fn times(&self) -> Option<(u64, u64, u64)> {
        let (started_us, last_us) = self.started_us.zip(self.last_us)?;
        Some((self.tick, started_us, last_us))
    }

    /// Whether `survey` carries the identity the loop issued its last survey under and no
    /// [`Memory::revoke`] followed that survey (TICK-ORDER in `zone_loop::actuate`).
    pub(super) fn issued(&self, survey: &Survey) -> bool {
        (self.issued.as_ref()).is_some_and(|issued| Arc::ptr_eq(issued, &survey.issued))
    }

    /// Withdraws the identity of the loop's last survey, as the loop's next survey does, so
    /// `ZoneLoop::actuate` refuses that survey `Superseded`.
    pub(super) fn revoke(&mut self) {
        self.issued = None;
    }

    /// `admit` retains exposure clocks and move counts only for shards listed in `directory`.
    pub(crate) fn admit(&mut self, directory: &Directory<ReconcilerProjection>) {
        let shards = directory.shards();
        let listed = |shard| {
            shards
                .binary_search_by_key(&shard, |entry| entry.shard)
                .is_ok()
        };
        self.exposure.retain(listed);
        self.slots.retain_walks(listed);
        self.unserved.retain(listed);
    }
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// One survey's part of the restart read of ATTACH-DEBT. A survey less than `debt_max_us` after
    /// `started_us`, the loop's first survey, whose observation the store answered (`Observation::answered`)
    /// makes one pass (`ZoneLoop::omitted`). The survey judges the shard records the pass read
    /// (`Debts::recall`). Each volume in `Pass::named` starts accruing debt at `started_us`.
    fn recall(
        &mut self,
        observation: &Observation,
        (started_us, now_us): (u64, u64),
        sources: &mut impl VolumeSource,
    ) {
        let memory = &mut self.survey;
        if now_us.saturating_sub(started_us) >= self.bounds.config().debt_max_us {
            memory.unread.clear();
            memory.due = None;
            memory.retired.clear();
            return;
        }
        let view = observation.zone.as_ref().ok();
        let listed = view.and_then(|view| view.volumes.as_ref().ok());
        let listed: Option<BTreeSet<VolumeId>> =
            listed.map(|listed| listed.iter().map(|row| row.volume).collect());
        if let Some(listed) = &listed {
            memory.retired.retain(|volume| listed.contains(volume));
        }
        match view.and_then(|view| Some((view, self.due(view)?))) {
            Some((view, due)) if observation.answered => {
                let pass = self.omitted(view, &due, sources);
                let debts = &mut self.survey.debts;
                for held in &pass.omitted {
                    debts.recall(held, started_us);
                }
                for &(volume, at) in &pass.named {
                    debts.name(volume, at, started_us);
                }
                self.survey.unread = pass.unread;
                let listed = |volume: &VolumeId| {
                    (listed.as_ref()).is_some_and(|listed| listed.contains(volume))
                };
                (self.survey.retired).extend(pass.retired.into_iter().filter(listed));
                self.survey.due = Some(due);
            }
            Some((_, due)) => {
                self.survey.unread.clone_from(&due);
                self.survey.due = Some(due);
            }
            None => {
                let memory = &mut self.survey;
                memory.unread.extend(memory.due.iter().flatten());
            }
        }
    }

    /// One survey of the zone at `now_us`: the observation, its plan and the zone's status. The survey keeps the
    /// in-flight limit across surveys (UNITS): it hands the plan the slots that held a unit behind the loop's last
    /// survey that read a census, and keeps the slots this plan counted, so a slot is counted on a later survey
    /// only by a reservation the loop wrote or by a unit the plan found free.
    pub fn survey(
        &mut self,
        directory: Result<Directory<ReconcilerProjection>, Unreachable>,
        sources: &mut (impl ReportSource + InstanceSource + VolumeSource),
        now_us: u64,
    ) -> Survey {
        self.returned(now_us);
        self.survey.debts.date(now_us);
        let mut observation = self.observe(directory, sources, now_us);
        let listed = observation.complete.instances;
        if let Ok(view) = &mut observation.zone {
            self.prove(view, listed, now_us, sources);
        }
        let started_us = *self.survey.started_us.get_or_insert(now_us);
        self.recall(&observation, (started_us, now_us), sources);
        let (silent, orphaned, due, taking) = self.silent(&observation, now_us);
        let stuck = self.stuck(&observation, now_us);
        let overdue = self.overdue(&observation, now_us);
        let failed = self.slots(&observation, now_us);
        let withheld = super::deploy::held(self.deploy.as_ref(), &observation, &silent);
        let moving = self.moving();
        let unproven = self.unproven();
        let lapsed = self.lapsed(observation.zone.as_ref().ok(), started_us, now_us);
        let kept = self.losses_kept(observation.zone.as_ref().ok());
        if let Ok(view) = &observation.zone {
            self.keep_stages(view, (started_us, now_us));
            self.keep_attempts(view, now_us);
        }
        let stalled = self.stalled(observation.zone.as_ref().ok(), started_us, now_us);
        let fenced = self.fences_held(observation.zone.as_ref().ok());
        let config = self.bounds.config();
        let memory = &mut self.survey;
        memory.tick += 1;
        let issued = Arc::new(());
        memory.issued = Some(Arc::clone(&issued));
        memory.last_us = Some(now_us);
        let Completeness {
            reports,
            instances,
            volumes,
            ..
        } = observation.complete;
        let seen = &mut memory.seen;
        seen.reports |= reports;
        seen.instances |= instances;
        seen.volumes |= volumes;
        seen.store |= observation.answered;
        memory.own = memory.own || observation.records_foreign() == Some(false);
        let Completeness {
            reports: seen_reports,
            instances: seen_instances,
            volumes: seen_volumes,
            store: seen_store,
        } = memory.seen;
        let settle = config
            .report_period_us
            .saturating_mul(2)
            .max(config.attach_settle_us);
        let settled = now_us.saturating_sub(started_us) >= settle;
        let read = seen_reports && seen_instances && seen_volumes && seen_store;
        let starting = !(settled && read);
        let warming = starting || !memory.own;
        let window = config.attach_window_us;
        memory
            .starts
            .retain(|_, at| now_us.saturating_sub(*at) < window);
        if let Ok(view) = &observation.zone {
            memory.debts.observe(view, now_us, config);
        }
        let recent = now_us.saturating_sub(started_us) < config.debt_max_us;
        let read = |volume: &VolumeId| memory.debts.holds(*volume);
        let unread = memory.due.is_none() || !memory.unread.iter().all(read);
        memory.debts.unread = recent && unread;
        let context = Context {
            bounds: &self.bounds,
            now_us,
            tick: memory.tick,
            warming,
            starts: &memory.starts,
            exposure: &memory.exposure,
            stuck: &stuck,
            overdue: &overdue,
            silent: &silent,
            taking: &taking,
            orphaned: &orphaned,
            due: &due,
            slots: &memory.slots,
            units: &memory.units,
            withheld: &withheld,
            unissued: &self.unissued,
            debts: &memory.debts,
            moving: &moving,
            unproven: &unproven,
            lapsed: &lapsed,
            kept: &kept,
            replacing: &memory.replacing,
            stalled: &stalled,
            fenced: &fenced,
        };
        let mut plan = plan(&observation, &context);
        let unreachable = |row: &&ShardPlan| row.blocker == Some(Blocker::QuorumUnreachable);
        for row in plan.shards.iter().filter(unreachable) {
            memory.owed.remove(&row.shard);
        }
        let stands = |row: &ShardPlan| {
            let waits = matches!(row.state, ShardState::Protected | ShardState::OwnerUnknown);
            waits || silent.contains(&row.shard)
        };
        for row in plan.shards.iter().filter(|row| !stands(row)) {
            if let Some(wait) = memory.owed.get_mut(&row.shard) {
                wait.restart(now_us);
            }
        }
        super::deploy::withhold(self.deploy.as_ref(), &observation, &mut plan);
        let census = (observation.zone.as_ref().ok()).and_then(|zone| zone.census.as_ref().ok());
        let held_back = |row: &ShardPlan| {
            let view = observation.zone.as_ref().ok();
            let at = view.and_then(|view| {
                let at = view
                    .shards
                    .binary_search_by_key(&row.shard, |held| held.shard);
                at.ok().map(|at| &view.shards[at])
            });
            let records = at.and_then(|held| held.records.as_ref().ok()?.as_ref());
            let slot = census.and_then(|census| census.slot(row.shard));
            slot.zip(records).is_some_and(|(slot, records)| {
                let kept = withheld
                    .get(&row.shard)
                    .is_some_and(|&target| target != slot.host);
                kept && records.active.live(slot.host).is_none()
            })
        };
        let waiting = |row: &&ShardPlan| row.unit == Unit::Waiting || held_back(row);
        for row in plan.shards.iter().filter(waiting) {
            memory.slots.unit_waits(row.shard);
        }
        let holders = census.map(|census| {
            let held = plan.units(census).map(|(shard, host, _)| (shard, host));
            held.chain(plan.taken.iter().copied()).collect()
        });
        if let Some(census) = census {
            memory.units.clear();
            if plan.inflight > 0 {
                memory.units.extend(plan.units(census));
            }
        }
        if census.is_some() {
            memory.replacing.clone_from(&plan.replacing);
        }
        for &start in &plan.starts {
            memory.starts.entry(start).or_insert(now_us);
            if silent.contains(&start.0) {
                memory.exposure.took(start.0, now_us);
            }
        }
        if let (Err(source), Some(held)) = (observation.zone.as_ref(), self.directory.as_ref()) {
            let unobserved = |entry: &ShardEntry| ShardPlan {
                shard: entry.shard,
                state: ShardState::Unobserved(*source),
                blocker: None,
                target: None,
                protected: false,
                closed: None,
                unit: Unit::Absent,
                limit: None,
            };
            plan.shards = held.shards().iter().map(unobserved).collect();
            plan.holds.operator = held.zone_hold();
        }
        if let Ok(view) = &observation.zone {
            let host = |host: Host| {
                let at = (view.hosts).binary_search_by_key(&host, |view| view.entry.host);
                at.ok().map(|at| &view.hosts[at])
            };
            let read =
                (view.shards.iter()).filter_map(|shard| shard.records.as_ref().ok()?.as_ref());
            for records in read {
                let record = &records.record;
                let (shard, target) = (record.shard, Target::of(record));
                memory.exposure.own(shard, target, now_us);
                let reading = service(&self.bounds, records, host, now_us);
                memory.exposure.serve(shard, &reading);
            }
        }
        for (&shard, &withheld) in &plan.withholds {
            memory.slots.withhold(shard, withheld);
        }
        let window = (self.bounds.fresh_us(), now_us);
        (memory.unserved).survey(&observation, &self.reports, starting, window);
        let mut shards = Vec::with_capacity(plan.shards.len());
        for shard in &plan.shards {
            let protected = shard.protected || shard.state == ShardState::Initial;
            let exposure_us = match shard.state {
                ShardState::Unobserved(_) => memory.exposure.of(shard.shard, now_us),
                _ => memory.exposure.observe(shard.shard, protected, now_us),
            };
            shards.push(ShardStatus {
                shard: shard.shard,
                state: shard.state,
                blocker: shard.blocker,
                limit: shard.limit,
                target: shard.target,
                closed: shard.closed,
                exposure_us,
                overdue: exposure_us.is_some_and(|exposure| exposure > config.standby_target_us),
                unserved: (memory.unserved).of(shard.shard, self.bounds.unserved_us(), now_us),
                moved: memory.slots.moved(shard.shard),
            });
        }
        let (verdicts, census) = match &observation.zone {
            Ok(zone) => {
                let census = zone.census.as_ref().ok().map(|census| census.len());
                (Some(VerdictCounts::of(&zone.hosts)), census)
            }
            Err(_) => (None, None),
        };
        let held = self.directory.as_ref();
        let cap_below = held.and_then(|directory| self.bounds.cap_below_shards(directory));
        let status = ZoneStatus {
            shards,
            census,
            cap: config.population_cap,
            cap_below,
            inflight: census.map(|_| plan.inflight),
            holders,
            holds: plan.holds,
            verdicts,
            complete: observation.complete,
            unnamed: (observation.zone.as_ref().ok()).and_then(|zone| zone.unnamed),
            unjudged: (observation.zone.as_ref().ok()).map_or(0, |zone| zone.unjudged),
            gate: super::deploy::status(self.deploy.as_mut(), &observation, now_us),
            owed: self.owed.len(),
            tick: memory.tick,
            started_us,
        };
        if let Ok(view) = &observation.zone {
            self.turns(view, &plan.steps, now_us);
        }
        Survey {
            observation,
            plan,
            status,
            moves: moving,
            silent,
            taking,
            failed,
            issued,
        }
    }

    pub fn evidence(&self, survey: &Survey, shard: Shard) -> Option<Evidence> {
        let zone =
            (survey.observation.zone.as_ref().ok()).filter(|_| self.survey.issued(survey))?;
        self.judged(
            zone,
            super::actuate::records(zone, shard)?,
            self.survey.last_us?,
        )
    }

    pub(super) fn judged(
        &self,
        zone: &ZoneView,
        records: &ShardRecords,
        now_us: u64,
    ) -> Option<Evidence> {
        let record = &records.record;
        let shard = record.shard;
        let since_us = (self.survey.exposure).parked_us(shard, Target::of(record), now_us);
        let host = (zone.hosts.iter())
            .find(|view| view.entry.host == record.owner && !zone.late_instances);
        let config = self.bounds.config();
        let rows = Rows {
            records,
            owner: host.map(|view| view.verdict),
            parked_us: now_us.saturating_sub(since_us),
            dwell_us: config.stopped_dwell_us,
            terminated: &zone.terminated,
            error_views: match zone.late_volumes {
                true => None,
                false => self.volumes.error_views(record.active, self.ticks),
            },
            loss_ticks: config.loss_ticks,
        };
        Evidence::opened(&rows).or_else(|| Evidence::instance(&rows))
    }

    pub fn deadline(&self) -> Option<u64> {
        let tick = self.bounds.config().tick_us;
        self.survey.last_us.map(|last| last.saturating_add(tick))
    }
}
