//! Warm-load histories: a first tenure publishes a capture pass as a
//! checkpoint and closes, and its successor attaches the same media warm
//! from the record that names that checkpoint.
//!
//! `WARM_LOADS` lists the `wl` histories below. `collision-behind-restart`
//! stands outside it and in no catalog: it is the restart run of the
//! boundary-collision case, and `stranger_behind_restart` builds its
//! scenario for the tests of `net/world_tests/boundary`. Its tenure
//! publishes a pass over key 1 alone and closes, and its successor loads
//! that checkpoint warm, serves key 1 and passes the restore judgment of its
//! `judge-warm` step. Client 1 then reads a key nothing was published
//! under, and the world's read action judges that read by the rule "a hit
//! of a version no linearized fill published", array `ORACLE` of
//! `crates/kestrike/src/net/world_tests/narrate/rules.rs`, under
//! `Obligation::History`.
//!
//! Three more plans ask that read of the stranger key behind another end of
//! the tenure, each outside `WARM_LOADS` and every catalog as well.
//! `collision-behind-crash-cut` runs the steps of
//! `wl7-covered-live-entry-omitted` up to its judgment: the proven stop
//! drops the write of the removal's block, which stays unwritten.
//! `collision-behind-power-cut` runs over the sealed layout and cuts power
//! while a unit write of a second pass waits.
//! `collision-behind-sealed-close` is `collision-behind-restart` over the
//! sealed layout.
//!
//! - `wl1-closed-pass-lost`: key 2 is filled and published, a capture pass
//!   is published, the tenure's suffix opens, key 3 is filled and published,
//!   the storage closes and drains, and a second pass is attempted after the
//!   drain and published when its start succeeds. The storage refuses that
//!   start `Drained`, so the successor loads the first pass's checkpoint and
//!   the suffix after it. The history marks its witness of the attempt on
//!   that refusal alone. `wl1-closed-without-pass` runs the same steps with
//!   no pass after the drain. The control
//!   `wl1-drain-unmarked-pass-lost` clears the drain's mark before the
//!   attempt through `forget_drain`, a test function of
//!   `storage/volume/warm_sim_tests.rs` that reports whether a mark stood.
//!   The storage then admits the start, the pass cuts a membership without
//!   the drained keys and publishes, and the successor's load omits keys 1
//!   to 3.
//! - `wl2-fill-in-pass-lost`: the first pass starts, then key 2 is filled
//!   and published while that pass is in flight. The unrecorded insertion
//!   releases the pass, `publish_raced` ends it and publishes one
//!   replacement pass, and the successor serves key 2. `wl2-fill-before-pass`
//!   publishes key 2 before the pass starts. The control
//!   `wl2-join-unmarked-fill-lost` clears the mark the fill left on the pass
//!   through `forget_join`, a test function of
//!   `storage/volume/warm_sim_tests.rs` that reports whether the pass held
//!   that mark. The storage then proves that pass, whose cut omits key 2,
//!   and the successor's load omits key 2.
//! - Each `wl1` and `wl2` control is its passing sibling with one key's
//!   restore row withheld from the judgment: key 3 for
//!   `wl1-without-pass-judged-unrestored` and key 1 for
//!   `wl2-before-pass-judged-unrestored`. The key's data and its GET stay as
//!   in the sibling, and the control still needs an `Open` load and every
//!   published key served.
//! - The violation of `wl1-drain-unmarked-pass-lost` counts only when the
//!   run records that the pass started with the drain's mark cleared, that it
//!   published, and the loss mark of each published key. The violation of
//!   `wl2-join-unmarked-fill-lost` counts only when the run records that the
//!   fill's mark was cleared, that the pass it raced published, and the loss
//!   mark of key 2. Each of the two cleared marks is recorded only when the
//!   mark stood before the control cleared it.
//!
//! The `wl1` and `wl2` histories then close the first owner, relaunch it
//! warm, GET each published key from the successor and judge the restore
//! rows.
//!
//! Property: "a retained entry outside every damage set was lost on host
//! loss", array `ORACLE` of
//! `crates/kestrike/src/net/world_tests/narrate/rules.rs`, under
//! `Obligation::Restart`.
//!
//! The `wl3` histories judge the same rule text under `CAPPED`, whose entry
//! cap of 3 lies below the eight slots of the `Geometry::Warm` pool. The
//! tenure publishes keys 1 to 3, publishes a capture pass, opens its suffix
//! and attempts the fill of key 4. The entry-cap guard of a fill
//! publication (`install` in `storage/publication.rs`) refuses key 4
//! `History`, the history's witness, and the successor serves keys 1 to 3.
//! The control's tenure records under `WIDE`, acknowledges key 4, and its
//! successor loads under `CAPPED`, which refuses `Entries`. The world's next
//! scene starts only after an `Open` load, so `Mixed::probe_warm` reads the
//! load of a tenure that acknowledged key 4 over a copy of its media. That
//! control starts no successor and issues no GET: the judgment records a
//! restore row for each published key resident in the probe's storage.
//!
//! The `wl4` histories judge the obligation record
//! `warm-activation-commits-allocation-before-fills` of
//! `verification/obligations.json`, "Restored entries grant nothing below
//! Live and serve their exact bytes at Live", through the rule text "a
//! retained entry outside every damage set was never served after host
//! loss" of the same array. Two warm loads of one record sample scripted
//! clocks placed by key 2's portable deadline. The first load is of a
//! tenure with no owner, which `Mixed::relaunch_warm_after` runs between
//! the incarnations: it reads key 2 expired and keeps its units, and the
//! tenure writes a fill whose publication is refused. The second load, the
//! next incarnation's, reads key 2 alive, and the passing history's
//! witnesses are the first load's `Expired` lookup of key 2, the tenure's
//! allocator holding key 2's unit across the fill, the unit the fill left
//! and the GET that serves key 2's exact bytes. The control steps the clock
//! back between the loads: its first load reads two seconds past the
//! deadline and frees key 2's units, the fill rewrites them, and the second
//! load restores key 2 over the rewritten unit, whose GET reads a header
//! that names another key and serves no exact bytes.
//!
//! The `wl5` histories judge the lost-entry rule over the hold order of a
//! coverage page write (`Owner::cover_begin`). They follow "The history" of
//! `net/takeover_history_tests/hold_order.rs` on one tenure and its warm
//! successor. The tenure fences both coverage pages over a store the family
//! keeps and installs the fencing. It takes four INVALIDATEs of key 2 at
//! versions 1, 5, 9 and 13, each acknowledged by its page write, which
//! brings the key to the fencing's four intervals. It then holds a burst
//! without writing it: key 2 at 17, key 2 at 30, then 20 other keys of key
//! 2's page, the first 16 each after a key of the other page, all at
//! version 1 and of no object: 38 entries, 22 of them on key 2's page. A
//! held entry is named by its key, its interval, its page and its position
//! in the hold order: key 2 at [17, 17] on its page holds position 1 of the
//! burst and key 2 at [30, 30] position 2. With the burst held, the
//! coverage admits key 2 at version 20, and the tenure publishes key 2 at
//! that version. `Owner::cover_pending` then writes the pages. Held in
//! order, key 2's intervals stay clear of version 20. The tenure publishes
//! a capture pass and closes, and its successor fences the stored pages and
//! loads warm under their coverage. The successor must serve key 2.
//! Witnesses: more than 20 entries of key 2's page were held, and after the
//! writes the coverage admits key 2 at version 20. The control runs one
//! step before the writes. `Owner::reverse_held_on_page`, a test method of
//! `net/owner_tenure_tests.rs`, reverses the held entries of key 2's page.
//! The stable sort keeps that order, so the write merges version 30 before
//! 17, and the hull [1, 30] covers version 20. The successor's load omits
//! key 2, and the judgment records no restore row for it. The control's
//! premise holds the mark that the written coverage covers key 2 at version
//! 20. No INVALIDATE names version 20 of key 2, and the other keys name no
//! object, so the judgment's rows hold no INVALIDATE and key 2 lies outside
//! every damage set.
//!
//! `wl6-next-generation-load-refused` pairs the first tenure's generation
//! `g` record from `wl2-fill-before-pass` with a generation `g + 1` reader.
//! `probing_session` seeds the second store at generation `g + 1` with
//! `checkpoint` set to `None`, matching the record a flip writes, and with
//! the first tenure's attempts. It reads, bumps and activates that record.
//! `probe_generation` requires the activated session's generation to be
//! `g + 1` and its epoch even, nonzero and at or above the checkpoint's,
//! then loads the first tenure's record under the `g + 1` session through
//! `Mixed::probe_warm`, over a copy of the closed incarnation's media. The
//! next-generation probe marks `STALE_REFUSED` when the load returns
//! `Unloadable(StaleWrite)`, with an empty set of resident keys.
//! `probe_judged` checks rows from `judgment_rows`: the publications and
//! captures, a whole-volume damage row, an activation of the `g + 1`
//! session with the cut the bumped record names, `None` here, and a
//! restore row for each key resident in the probe's storage. Because the
//! activation names `cut = None`, any restore row for the probe violates
//! `Obligation::History` through the rule `UNNAMED` of the `ORACLE` array.
//! The script then runs the family's relaunch under the bump of generation
//! `g`, its look-ups and its judgment. The case constructs the
//! cross-generation pairing directly, and credit is the constructed
//! warm-load refusal alone; the obligation record
//! `a-next-generation-load-restores-nothing-of-a-superseded-record` of
//! `verification/obligations.json` states this limit. The sibling
//! `wl6-same-generation-probe-restored` uses a generation `g` session from
//! the checkpoint's store. The same-generation probe marks `PROBE_OPEN`
//! when the load returns `Open`, and its activation names the record's cut.
//! The control `wl6-next-generation-judged-restored` runs the case's steps
//! with `judge_handed`, which supplies a restore row for key 2 to the
//! judgment.
//!
//! The `wl7` histories judge a warm load that is offered a covered live
//! entry, through the rule text "a recorded restore of a covered version"
//! of the `ORACLE` array, under `Obligation::History`. The production code
//! states the property in two places: CARRY-FORWARD of
//! `storage/cache/coverage.rs`, by which a successor that fenced every
//! page holds each INVALIDATE an earlier tenure acknowledged, and
//! `convert` of `storage/volume/warm.rs`, which omits an entry its
//! coverage excludes. The tenure fences its coverage pages over the
//! family's store, publishes key 2 at version 0, publishes a capture pass
//! whose checkpoint holds keys 1 and 2, opens its suffix and waits until
//! the suffix is idle. It halts the device and takes INVALIDATE(key 2,
//! `[0, 0]`), which its coverage page write acknowledges. The suffix holds
//! the removal's record, and the write of its block waits on the halted
//! device. A proven stop ends the tenure and drops that write, so the
//! media keeps the suffix as it stood at the halt, and the successor's
//! load reads key 2's captured entry whole. A tenure whose device resumes
//! ahead of a close under the default quiesce lands the block, and the
//! load replays the removal and drops the entry ahead of the conversion;
//! the planted row `removal-landed` holds that ending. The successor bumps
//! the record, fences the stored pages, loads warm under their coverage,
//! installs the fencing and GETs
//! each published key. Witnesses: the INVALIDATE was acknowledged; the
//! one command the device held at the stop was a write in the suffix's
//! blocks, and its block decoded, as the tenure's block at the LSN of its
//! unit, to one record, the REMOVE of key 2's identity as the capture
//! pass walked it with the cause of an invalidation; that unit read its
//! earlier bytes after the stop; key 2's
//! captured entry carried a deadline past the physical reading each load
//! takes, and a probe of the same record at the same tick under a coverage
//! that holds no entry ended `Open` and kept key 2 resident, so no expiry
//! verdict and no replayed removal kept the entry from the load; the
//! successor's coverage excludes key 2; the load ended `Open`, neither the
//! probe under the successor's coverage nor the successor held key 2, and
//! key 1 was served its exact bytes; and the GET of key 2 ended `Missing`
//! by the client's report, its outcome and the bytes handed to the
//! application, with no byte handed out. The judgment writes the
//! publications, the captured
//! entries, the INVALIDATE of key 2 the run marked acknowledged, the
//! activation, a restore row for each key the successor holds and for key
//! 2 where the probe under the successor's coverage held it, and each
//! look-up, and requires the whole verdict to pass with Restart and
//! History activated. The acknowledged INVALIDATE row accounts for the
//! omitted entry, and a restore of key 2 or a hit of it fails the run. The
//! control `wl7-covered-live-entry-judged-restored` runs the same steps
//! and hands the judgment a restore row of key 2. The proven stop stands
//! for the self preempt of a same-host restart. The obligation record
//! `a-warm-load-omits-a-covered-live-entry` of
//! `verification/obligations.json` states the class and the limits. The
//! catalog's `live` profile `warm-covered-entry` runs the script and the
//! witnesses of `wl7-covered-live-entry-omitted`, for a sweep to take under
//! roots of its own, and stands outside `WARM_LOADS`.

use std::rc::Rc;

use crate::failover::records::{Layout, ShardRecord, UNIT_ENTRIES, VolumeRecord};
use crate::failover::restart::tests as restart_tests;
use crate::failover::retire::Target as Own;
use crate::failover::takeover::tests::with_c;
use crate::net::ownership::ShardGeneration;
use crate::oracle::{
    CutId, Hypothesis, KeyId, MAX_KEYS, NEVER_SERVED, Outcome as Answer, Recorder, Script, Tenure,
    Verdict, check, preserved,
};
use crate::storage::checkpoint::tests::open_loaded;
use crate::storage::checkpoint::{
    Checkpoint, PossiblyNamed, StagedCheckpoint, SuffixBounds, SuffixLimits, publish,
};
use crate::storage::owner_fixture::{last_sample, units_free};
use crate::storage::page_coverage::{Coverage, Entry, Fencing, Interval, page_of};
use crate::storage::portable::scripted::{TEST_EARLIEST, TEST_WIDTH};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key as StoreKey, Read};
use crate::storage::store_tests::{client, record_under, shard};
use crate::storage::warm_sim::{
    FillRefused, LoadClock, fill_beside, forget_drain, forget_join, invalidation_of, suffix_idle,
    whole_block_records,
};
use crate::storage::{
    CacheVersion, CaptureEntry, CaptureError, Crc32c, EngineBudget, FillPublishError, IO_UNIT,
    LoadRefusal, LookupError, MetadataOutcome, QuiesceProgress, Quiesced, Session, Storage,
    UnitDone, finish_test_capture,
};

use super::super::super::observe::UNCHECKED_RECORD;
use super::super::relaunch::{Named, loaded_over};
use super::covered_successors::{fence_over, fenced_pages};
use super::keyops::{close_storage, drain_closed};
use super::power_cuts::{
    DROPPED, HONEST, NAMED, ONLY_WAITING, OTHER_SLOT, SEALED, SECOND_STARTED, arm_sealed, cut_unit,
    delta_unit, halt, sealed, seen, start_second, waiting_metadata,
};
use super::*;

pub(in super::super) use super::power_cuts::cut_was_torn;

/// The records layout `arm_warm` binds and requires the volume to admit.
/// `units` is the warm fixture storage's metadata prefix, which
/// `admits_layout` compares exactly; `slots` is `MIN_SLOTS`; each slot spans
/// `slot_units(UNIT_ENTRIES)` units and holds `UNIT_ENTRIES` entries, one
/// checkpoint data unit's worth.
const LAYOUT: Layout = Layout {
    units: crate::storage::owner_fixture::PREFIX_UNITS,
    slots: 3,
    slot_units: 2,
    entries: UNIT_ENTRIES as u32,
};

const CAPPED: Layout = Layout {
    entries: 3,
    ..LAYOUT
};

const WIDE: Layout = Layout {
    entries: 4,
    ..LAYOUT
};

/// The suffix bounds of the first tenure: a block seals at the next delta
/// stage, and the tenure reserves eight blocks.
const BOUNDS: SuffixBounds = SuffixBounds {
    limits: SuffixLimits {
        flush_ns: 0,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 16,
        rest_ns: 50_000_000,
    },
    step: 8,
    margin: 5,
};

/// The hypothesis the judgment's captured and activate rows cite: the warm
/// relaunch from the published checkpoint.
const EVIDENCE: Hypothesis = Hypothesis("warm-relaunch");
pub(super) const CUT: CutId = CutId(9);
/// The length of each published key's body, in bytes.
pub(super) const BODY: u64 = 1000;

pub(super) const ADMITTED: &str = "the volume admits the warm layout";
const KEY_1: &str = "key 1 has a resident slot";
const FILL_SUBMITTED: &str = "the key's fill submitted every unit";
pub(super) const KEY_2: &str = "key 2 published";
pub(super) const KEY_3: &str = "key 3 published";
pub(super) const PASS_STARTED: &str = "a capture pass started";
pub(super) const PASS_PUBLISHED: &str = "the capture pass published";
pub(super) const SUFFIX_OPENED: &str = "the tenure's suffix opened";
pub(super) const SUFFIX_LANDED: &str = "every suffix block landed";
const AFTER_DRAIN: &str = "the start after the drain refused Drained";
const ATTEMPT_ENDED: &str = "the attempted pass ended";
const UNMARKED_STARTED: &str = "a pass started with the drain unmarked";
const UNMARKED_PUBLISHED: &str = "the pass after the drain published";
const JOIN_UNMARKED: &str = "the fill's mark on the pass was cleared";
const RACED_PUBLISHED: &str = "the pass the fill raced published";
pub(super) const OWNER_CLOSED: &str = "the first tenure's owner closed";
pub(super) const RELAUNCHED: &str = "owner relaunched warm";
pub(super) const LOADED_OPEN: &str = "the warm load ended Open";
pub(super) const LOOKED_UP: &str = "each published key was looked up";
const ALL_SERVED: &str = "every published key served";
const STRANGER_MISSING: &str = "the stranger's read ended Missing";
pub(super) const KEPT: &str = "the warm load kept every captured entry";
const RESTORED: &str = "every published key restored";
const UNJUDGED: &str = "the warm load reached no restart verdict";
const PAST_CAP_REFUSED: &str = "the fill past the cap was refused";
const PAST_CAP_ACKED: &str = "the fill past the cap was acknowledged";
pub(super) const PROBED: &str = "the successor's load was probed";
const DEADLINE_READ: &str = "key 2's portable deadline was read";
const FIRST_OPEN: &str = "the first warm load ended Open";
const FILL_REFUSED: &str = "the unrecorded fill was refused";
const UNSERVED: &str = "the first load left key 2 unserved";
const READ_EXPIRED: &str = "the first load read key 2 expired";
const FILL_WRITTEN: &str = "the unrecorded fill's bytes were written";
const UNIT_REWRITTEN: &str = "the unrecorded fill wrote key 2's unit";
const UNIT_KEPT: &str = "the unrecorded fill left key 2's unit";
const RESTORED_OVER: &str = "the second load restored key 2";
const UNIT_HELD: &str = "the first load held key 2's unit";
const READ_REWRITTEN: &str = "key 2's GET read the rewritten unit";
pub(super) const PAGES_FENCED: &str = "the tenure fenced its coverage pages";
const FOUR_ACKED: &str = "four INVALIDATEs of key 2 acknowledged";
const BURST_HELD: &str = "over 20 entries of key 2's page held";
const HELD_ADMITS: &str = "the held coverage admits key 2 at 20";
const ALL_ACKED: &str = "every held INVALIDATE acknowledged";
const WRITTEN_ADMITS: &str = "the written coverage admits key 2 at 20";
const WRITTEN_COVERS: &str = "the written coverage covers key 2 at 20";
const REVERSED: &str = "the held entries of key 2's page reversed";
const SUCCESSOR_FENCED: &str = "the successor fenced the stored pages";
const KEY_2_ALONE: &str = "key 1 served its exact bytes and the pass staged key 2";
const NEXT_GENERATION: &str = "the probe's session is next-generation";
const SAME_GENERATION: &str = "the probe's session is same-generation";
const STALE_REFUSED: &str = "the probe's load refused StaleWrite";
const PROBE_OPEN: &str = "the probe's load ended Open";
const PROBE_JUDGED: &str = "the probe's rows passed the oracle";
const KEY_2_INVALIDATED: &str = "an INVALIDATE of key 2 acknowledged";
const REMOVAL_NAMED: &str =
    "the waiting block held one REMOVE of key 2's captured identity with the cause Invalidate";
const BLOCK_UNWRITTEN: &str = "the removal record's block was unwritten at the stop";
const KEY_2_LIVE: &str = "key 2's deadline had not expired at the load";
const UNCOVERED_OPEN: &str = "the probe under no coverage ended Open";
const KEY_2_COVERED: &str = "the successor's coverage excludes key 2";
const KEY_2_OMITTED: &str = "the load omitted key 2 and key 1 served its exact bytes";
const KEY_2_MISSING: &str = "the read of key 2 ended missing with no byte";
const UNCOVERED_KEPT: &str = "the warm load kept every uncovered captured entry";
const COVERED_UNSERVED: &str = "no covered version was restored or served";

/// The keys of the other coverage page the `wl5` burst interleaves, so the
/// page sort moves entries. With rustc 1.99.0's `sort_unstable_by_key` in
/// `Owner::cover_begin`, the sort of this burst moves key 2 at 30 ahead of
/// key 2 at 17, and the passing history ends in the lost-entry rule.
const ACROSS: usize = 16;
/// The other keys of key 2's page the `wl5` burst holds.
const ALONGSIDE: usize = 20;
/// The version the `wl5` tenure publishes key 2 at.
const BETWEEN: CacheVersion = CacheVersion(20);

const SECOND_NS: u64 = 1_000_000_000;

/// The latest bound of the physical reading a load with no scripted clock
/// takes: the earliest bound of `ScriptedClock::trusted` plus its width,
/// both the clock's own constants. Recovery measures an entry's remaining
/// life from the latest bound.
const LOAD_LATEST_NS: u64 = TEST_EARLIEST + TEST_WIDTH;
const SECOND_I64: i64 = 1_000_000_000;
const ENTRIES_REFUSED: &str = "the warm load refused Entries";

pub(super) const LOST: &str = "a retained entry outside every damage set was lost on host loss";
const UNNAMED: &str = "a recorded restore from a checkpoint the store did not name";
const COVERED_RESTORE: &str = "a recorded restore of a covered version";

/// For published key `k` in `1..=4`, `UNRESTORED[k - 1]` is its loss mark.
/// Key 4 is published only by the `wl3` control's `WIDE` tenure.
const UNRESTORED: [&str; 4] = [
    "key 1 was not restored",
    "key 2 was not restored",
    "key 3 was not restored",
    "key 4 was not restored",
];

/// The obligation each warm-load check's mark judges.
pub(super) const CHECKS: [(&str, Obligation); 4] = [
    (KEPT, Obligation::Restart),
    (STALE_REFUSED, Obligation::History),
    (UNCOVERED_KEPT, Obligation::Restart),
    (COVERED_UNSERVED, Obligation::History),
];

/// The state a warm-load history carries from `arm_warm` to its judgment.
pub(super) struct Warm {
    /// The client of the seeded record store that holds the shard record.
    host: Client<Shared, MemLog>,
    /// The seeded record store, which holds the shard record and its
    /// coverage pages.
    pub(super) records: Shared,
    /// The shard record as last read, which the relaunch step takes to bump.
    pub(super) read: Option<Read<ShardRecord>>,
    /// The ownership target the shard record names.
    own: Own,
    /// The records layout the tenure publishes and records under.
    pub(super) layout: Layout,
    /// The checkpoint the first tenure may have named, which a publication
    /// advances.
    pub(super) possible: PossiblyNamed,
    /// The first tenure's encoded session.
    session: u64,
    /// The capture pass in flight, if any.
    pub(super) pass: Option<Pass>,
    /// Each key the first tenure published: its number, its label and the
    /// first device unit its slot occupies.
    pub(super) published: Vec<(u8, Label, u64)>,
    /// The successor's encoded session, 0 until the relaunch step sets it.
    pub(super) successor: u64,
    /// The published keys whose GET on the successor served their exact
    /// bytes.
    pub(super) served: Vec<u8>,
    /// The GET of the key at this index of `published` that the look-up
    /// step waits for.
    looking: (usize, Option<RequestId>),
    /// The owner's count of lookup false positives when the pending GET
    /// was issued.
    issued_false: u64,
    /// The published keys whose GET ended `Missing` after a read whose
    /// first header named another key, which the owner counts as a lookup
    /// false positive.
    read_foreign: Vec<u8>,
    /// The published keys whose GET on the successor ended `Missing` with
    /// no byte.
    missed: Vec<u8>,
    /// The world time the look-up step began waiting to issue its next GET.
    waiting: Option<u64>,
    /// The published keys resident in the probe's storage after the probe
    /// read the successor's load.
    pub(super) probed: Option<Vec<u8>>,
    /// The published keys resident in the probe that `relaunched_after`
    /// last read: the probe of the successor's load under the coverage the
    /// successor then loads under, at that load's end.
    probe_kept: Option<Vec<u8>>,
    /// The published keys resident in the probe that `relaunch_offered` ran
    /// under a coverage that holds no entry, at that probe's end, once it
    /// ended `Open`.
    uncovered_kept: Option<Vec<u8>>,
    /// Key 2's portable deadline in nanoseconds since the Unix epoch, read
    /// from the entry the capture pass staged.
    deadline_ns: Option<u64>,
    /// Key 2's entry as the capture pass walked it, whose identity a
    /// removal record of the key names.
    captured_2: Option<CaptureEntry>,
    /// The `wl5` burst the tenure holds, in hold order.
    burst: Vec<Entry>,
    probe: Option<Probe>,
    pub(super) probe_sampled: Option<u64>,
}

struct Probe {
    session: u64,
    cut: Option<CutId>,
    resident: Vec<u8>,
}

type Probed = Option<Result<Vec<u8>, MetadataOutcome>>;

/// One capture pass's progress through staging, its unit writes and their
/// read-back.
#[derive(Default)]
pub(super) struct Pass {
    counter: u32,
    pub(super) staged: Option<StagedCheckpoint>,
    unit: u32,
    reading: bool,
    submitted: bool,
    replacement: bool,
    polled: u64,
    deadline: u64,
}

pub(super) fn warm_state<'w>(world: &'w mut Mixed<'_, '_, '_>) -> &'w mut Warm {
    world.history.warm.as_mut().expect("the warm-load state")
}

/// The device unit of key `n`'s resident slot, or `None` where the slots `storage` holds include no such slot.
///
/// # Panics
///
/// When `storage` routes no key, as one that is not live, holds no index or has no enabled shard does, and when
/// `storage` has no live pool to give its slot facts. Neither shows that the key has no resident slot.
pub(super) fn resident_unit(storage: &Storage<TestPlatform>, n: u8) -> Option<u64> {
    let route = storage.fingerprint_of(&key(n));
    let fingerprint = route.expect("premise: a live index routes the key").2;
    let mut facts = Vec::new();
    let read = storage.slot_facts_into(&mut facts);
    read.expect("premise: a live pool gives its slot facts");
    facts
        .iter()
        .find(|fact| fact.resident && fact.fingerprint == fingerprint)
        .map(|fact| fact.device_unit)
}

/// The saved row of published key `n`.
fn published_key(warm: &Warm, n: u8) -> Option<(u8, Label, u64)> {
    warm.published.iter().copied().find(|row| row.0 == n)
}

pub(super) fn arm_warm(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    armed(world, LAYOUT)
}

fn arm_capped(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    armed(world, CAPPED)
}

fn arm_wide(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    armed(world, WIDE)
}

/// Seeds the tenure's shard record and volume record under `layout` and
/// starts the warm-load state with key 1, the scene's resident object. The
/// scene's first tenure attached under the fixture authority, which carries
/// no volume record's layout, so the step records `layout` in the storage's
/// shared words as the layout that attach bound, and the premise forms when
/// the volume then admits it: when `layout` spans the storage's metadata
/// units.
fn armed(world: &mut Mixed<'_, '_, '_>, layout: Layout) -> u64 {
    let bound = world.storage().set_attached_layout(layout).is_ok();
    if !bound || !world.scene.owner.admits_layout(&layout) {
        return premised(world, false, ADMITTED);
    }
    let Some(unit) = resident_unit(world.storage(), 1) else {
        return premised(world, false, KEY_1);
    };
    let tenure = world.scene.owner.tenure();
    let session = tenure.get();
    let target = tenure.target();
    let records = restart_tests::store(
        ShardRecord {
            generation: target.generation,
            active: tenure.active(),
            ..restart_tests::shard_record(target.attempts)
        },
        VolumeRecord {
            volume: tenure.active(),
            layout,
            ..with_c()
        },
    );
    let mut host = client(&records);
    let read = host
        .read::<ShardRecord>(StoreKey::Shard(shard()))
        .expect("the seeded shard record");
    let own = Own::of(read.value());
    world.history.warm = Some(Box::new(Warm {
        host,
        records,
        read: Some(read),
        own,
        layout,
        possible: PossiblyNamed::new((shard(), session), layout, None),
        session,
        pass: None,
        published: vec![(1, Label(1), unit)],
        successor: 0,
        served: Vec::new(),
        looking: (0, None),
        issued_false: 0,
        read_foreign: Vec::new(),
        missed: Vec::new(),
        waiting: None,
        probed: None,
        probe_kept: None,
        uncovered_kept: None,
        deadline_ns: None,
        captured_2: None,
        burst: Vec::new(),
        probe: None,
        probe_sampled: None,
    }));
    mark(world, ADMITTED)
}

/// Fills `version` of key `n` in one step, which repeats while the storage
/// refuses the fill. A fill that has not submitted every unit is never
/// written, and the next step waits on its write, so the step then ends the
/// run unsuccessful under `FILL_SUBMITTED`.
fn fill_key(world: &mut Mixed<'_, '_, '_>, n: u8, version: CacheVersion) -> u64 {
    let object = payload(BODY as usize, u64::from(n));
    if !fill_key_with(world, n, version, &object, Label(u64::from(n))) {
        return STAY;
    }
    if !fill_submitted(world) {
        world.first.record(Failure::Unsuccessful(FILL_SUBMITTED));
        return 0;
    }
    1
}

pub(super) fn fill_2(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fill_key(world, 2, CacheVersion(0))
}

pub(super) fn fill_3(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fill_key(world, 3, CacheVersion(0))
}

fn fill_4(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fill_key(world, 4, CacheVersion(0))
}

/// Publishes the written fill of key `n`; an acknowledged key joins the
/// published keys with the first device unit of its resident slot. The error
/// is the publication's refusal, or `None` for an acknowledged key with no
/// resident slot.
fn publish_written(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    n: u8,
) -> Result<(), Option<FillPublishError>> {
    let fill = world.history.fill.take().expect("a written fill");
    let deadline = ticks(now + 60 * super::super::SECOND_US);
    let published = world
        .scene
        .owner
        .publish_fill(fill, deadline, 2, &mut budget());
    world.owner_due = now;
    let _lease = published.map_err(Some)?;
    let unit = resident_unit(world.storage(), n).ok_or(None)?;
    let label = Label(u64::from(n));
    warm_state(world).published.push((n, label, unit));
    Ok(())
}

/// Publishes the written fill of key `n`, or ends the run Unsuccessful under
/// `witness`.
fn publish_key(world: &mut Mixed<'_, '_, '_>, now: u64, n: u8, witness: &'static str) -> u64 {
    let formed = publish_written(world, now, n).is_ok();
    premised(world, formed, witness)
}

/// Attempts to publish key 4 while keys 1 through 3 are members and the
/// suffix is open. Key 4 would exceed `CAPPED`'s three-entry cap. Under
/// `CAPPED`, the entry-cap guard rejects key 4 with `History`; under
/// `WIDE`, the tenure acknowledges it. The history continues after either.
fn attempt_past_cap(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match publish_written(world, now, 4) {
        Ok(()) => mark(world, PAST_CAP_ACKED),
        Err(Some(FillPublishError::History(_))) => mark(world, PAST_CAP_REFUSED),
        Err(_) => premised(world, false, PAST_CAP_REFUSED),
    }
}

pub(super) fn publish_2(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    publish_key(world, now, 2, KEY_2)
}

/// A control: publishes key 2 while the pass is in flight and clears the
/// mark its unrecorded insertion left on that pass, the planted defect. A
/// pass that held no such mark ends the run Unsuccessful under
/// `JOIN_UNMARKED`.
fn publish_2_unmarked(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if publish_key(world, now, 2, KEY_2) == 0 {
        return 0;
    }
    let unmarked = forget_join(world.storage());
    premised(world, unmarked, JOIN_UNMARKED)
}

pub(super) fn publish_3(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    publish_key(world, now, 3, KEY_3)
}

/// Starts a capture pass and keeps it as the history's pass. A refused
/// start returns the storage's refusal and leaves the history's pass as it
/// stood.
fn started(world: &mut Mixed<'_, '_, '_>) -> Result<(), CaptureError> {
    let entries = warm_state(world).layout.entries as usize;
    let counter = world.storage().start_capture(entries, true, 1024)?;
    warm_state(world).pass = Some(Pass {
        counter,
        ..Pass::default()
    });
    Ok(())
}

pub(super) fn start_pass(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let formed = started(world).is_ok();
    premised(world, formed, PASS_STARTED)
}

/// Attempts a pass after the drain. The refusal `Drained` marks
/// `AFTER_DRAIN` and leaves no pass for the next step to publish. An
/// admitted pass marks nothing and runs on to `publish_attempted` and the
/// restore judgment, which records the loss of a key its cut omits. Any
/// other refusal ends the run Unsuccessful under `AFTER_DRAIN`.
fn attempt_pass(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match started(world) {
        Err(CaptureError::Drained) => mark(world, AFTER_DRAIN),
        Ok(()) => 1,
        Err(_) => premised(world, false, AFTER_DRAIN),
    }
}

/// A control: clears the mark the close's drain set, the planted defect, and
/// starts the pass the storage then admits. A drain that left no mark, or a
/// refused start, ends the run Unsuccessful under `UNMARKED_STARTED`.
fn start_unmarked(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let unmarked = forget_drain(world.storage()) && started(world).is_ok();
    premised(world, unmarked, UNMARKED_STARTED)
}

/// The pass's walk: every member the cursor visits, then its side list.
fn walked(storage: &Storage<TestPlatform>, counter: u32) -> Option<Vec<CaptureEntry>> {
    let mut entries = Vec::new();
    loop {
        let visited = storage.capture_visit(counter, 64, |entry| entries.push(entry.clone()));
        match visited {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    entries.extend(storage.capture_saved(counter).ok()?);
    Some(entries)
}

/// Walks the pass, takes its proof and stages its checkpoint. The state
/// keeps key 2's walked entry and its portable deadline, `None` when the
/// walk holds no entry of key 2.
fn staged(world: &mut Mixed<'_, '_, '_>, counter: u32) -> Option<StagedCheckpoint> {
    let storage = world.storage();
    let entries = walked(storage, counter)?;
    let warm = warm_state(world);
    let second = entries.iter().find(|entry| entry.key == key(2));
    warm.deadline_ns = second.map(|entry| entry.deadline_ns);
    warm.captured_2 = second.cloned();
    let checkpoint = Checkpoint {
        shard: shard(),
        session: warm.session,
        capture: counter,
    };
    StagedCheckpoint::new(
        (
            Crc32c::detect(),
            storage
                .block_write()
                .unwrap_or(crate::storage::device::BlockWrite::Atomic),
        ),
        &mut warm.possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .ok()
}

pub(super) enum Advanced {
    /// A unit command is outstanding or was just submitted.
    Waiting,
    Published,
    /// The start was refused, or `cut_intact` refused the pass's proof.
    Refused,
    /// A released pass frees its stage's reservation so a replacement pass
    /// can stage.
    Released,
    /// A step after the start failed: the walk or staging, a unit command,
    /// the record-store Publish or the capture's end.
    Failed,
}

/// Moves the history's pass one command on: stages its checkpoint, writes
/// and reads back each unit through the owner, then publishes it to the
/// record store and ends it. On `Published`, `Refused`, `Released` or
/// `Failed`, `advance` abandons any remaining stage, which releases an
/// unpublished stage's reservation.
pub(super) fn advance(world: &mut Mixed<'_, '_, '_>, now: u64) -> Advanced {
    let Some(mut pass) = warm_state(world).pass.take() else {
        return Advanced::Refused;
    };
    let advanced = advance_pass(world, now, &mut pass);
    if matches!(advanced, Advanced::Waiting) {
        warm_state(world).pass = Some(pass);
        return advanced;
    }
    world.history.wake = None;
    if let Some(stage) = pass.staged.take() {
        stage.abandon(&mut warm_state(world).possible);
    }
    advanced
}

fn advance_pass(world: &mut Mixed<'_, '_, '_>, now: u64, pass: &mut Pass) -> Advanced {
    if pass.staged.is_none() {
        let Some(stage) = staged(world, pass.counter) else {
            return Advanced::Failed;
        };
        pass.staged = Some(stage);
    }
    let storage = world.storage();
    let warm = world.history.warm.as_mut().expect("the warm-load state");
    let stage = pass.staged.as_mut().expect("a staged checkpoint");
    if pass.unit == stage.units().len() as u32 {
        let proof = match storage.cut_intact((shard(), warm.session), pass.counter) {
            Ok(proof) => proof,
            Err(CaptureError::Released) => return Advanced::Released,
            Err(_) => return Advanced::Refused,
        };
        let read = warm.read.take().expect("the shard record");
        let known = read.value().checkpoint;
        let epoch = storage.capture_epoch();
        let committed = publish(
            &mut warm.host,
            &mut warm.possible,
            &read,
            (warm.own, known),
            (&proof, epoch),
            stage,
        );
        let Ok(committed) = committed else {
            warm.read = Some(read);
            return Advanced::Failed;
        };
        warm.read = Some(committed);
        if finish_test_capture(storage, pass.counter).is_err() {
            return Advanced::Failed;
        }
        return Advanced::Published;
    }
    let owner = &mut world.scene.owner;
    let slot = stage.slot();
    if !pass.submitted {
        let submitted = if pass.reading {
            owner.stage_unit_read(&warm.possible, (slot, pass.unit))
        } else {
            owner.stage_unit_write(&warm.possible, stage, pass.unit)
        };
        if submitted.is_err() {
            return Advanced::Failed;
        }
        (pass.submitted, pass.polled) = (true, world.owner_polls);
        pass.deadline = now + BOUND_US;
        world.history.wake = Some(pass.deadline + 1);
        world.owner_due = now;
        return Advanced::Waiting;
    }
    let unit = pass.unit;
    match owner.take_unit_for(stage) {
        None if now > pass.deadline => Advanced::Failed,
        None => {
            pass.polled = world.owner_polls;
            Advanced::Waiting
        }
        Some(UnitDone::Written {
            slot: at,
            unit: of,
            count: 1,
        }) if !pass.reading && (at, of) == (slot, unit) => {
            (pass.reading, pass.submitted) = (true, false);
            Advanced::Waiting
        }
        Some(UnitDone::Read {
            slot: at, unit: of, ..
        }) if pass.reading && (at, of) == (slot, unit) => {
            (pass.reading, pass.submitted) = (false, false);
            pass.unit += 1;
            Advanced::Waiting
        }
        Some(_) => Advanced::Failed,
    }
}

pub(super) fn pass_ready(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    warm.pass.as_ref().is_none_or(|pass| {
        !pass.submitted || pass.polled != world.owner_polls || now > pass.deadline
    })
}

/// Advances the pass and marks `witness` once it publishes; a pass that
/// ends any other way ends the run Unsuccessful under `witness`.
fn published(world: &mut Mixed<'_, '_, '_>, now: u64, witness: &'static str) -> u64 {
    match advance(world, now) {
        Advanced::Waiting => STAY,
        Advanced::Published => mark(world, witness),
        Advanced::Refused | Advanced::Released | Advanced::Failed => {
            premised(world, false, witness)
        }
    }
}

pub(super) fn publish_pass(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    published(world, now, PASS_PUBLISHED)
}

/// A control: the pass started after the drain must publish.
fn publish_unmarked(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    published(world, now, UNMARKED_PUBLISHED)
}

/// A control: the pass the fill raced must publish.
fn publish_unjoined(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    published(world, now, RACED_PUBLISHED)
}

/// When `advance` returns `Advanced::Released` for the original pass,
/// `publish_raced` requires `finish_test_capture` to succeed before
/// attempting one replacement pass, which must publish to mark
/// `PASS_PUBLISHED`.
fn publish_raced(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let pass = warm_state(world).pass.as_ref();
    let (counter, replacement) = pass.map_or((0, true), |pass| (pass.counter, pass.replacement));
    match advance(world, now) {
        Advanced::Waiting => STAY,
        Advanced::Published => mark(world, PASS_PUBLISHED),
        Advanced::Released if !replacement => {
            let ended = finish_test_capture(world.storage(), counter).is_ok();
            if !(ended && started(world).is_ok()) {
                return premised(world, false, PASS_PUBLISHED);
            }
            let pass = warm_state(world)
                .pass
                .as_mut()
                .expect("the replacement pass");
            pass.replacement = true;
            STAY
        }
        Advanced::Refused | Advanced::Released | Advanced::Failed => {
            premised(world, false, PASS_PUBLISHED)
        }
    }
}

/// `publish_attempted` accepts `Published`, a refused start, and a proof
/// `cut_intact` refused or released as completed attempts. A failure after
/// the start ends the run Unsuccessful under `ATTEMPT_ENDED`.
fn publish_attempted(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match advance(world, now) {
        Advanced::Waiting => STAY,
        Advanced::Published | Advanced::Refused | Advanced::Released => 1,
        Advanced::Failed => premised(world, false, ATTEMPT_ENDED),
    }
}

pub(super) fn open_tenure_suffix(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let storage = world.storage();
    let ends = (world.scene.owner.certified()).expect("the owner's attach committed");
    let warm = warm_state(world);
    let read = warm.read.take().expect("the shard record");
    let opened = open_loaded(
        &mut warm.host,
        &mut warm.possible,
        (read, warm.own),
        (storage, &ends),
        BOUNDS,
    )
    .0;
    let Ok((read, opened)) = opened else {
        return premised(world, false, SUFFIX_OPENED);
    };
    warm.read = Some(read);
    premised(world, opened, SUFFIX_OPENED)
}

pub(super) fn suffix_landed(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    suffix_idle(world.storage())
}

pub(super) fn mark_landed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, SUFFIX_LANDED)
}

pub(super) fn close_first(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    stop(world, now);
    mark(world, OWNER_CLOSED)
}

pub(super) fn relaunchable(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.relaunchable()
}

/// Bumps the record's attempts and relaunches the closed owner warm under
/// the session of the bumped record. The successor's device must share the
/// run's one media handle for `RELAUNCHED` to hold.
pub(super) fn relaunch_warm(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let layout = warm_state(world).layout;
    relaunched_under(world, now, layout)
}

/// Bumps the shard record's attempts for the next tenure and returns the
/// record the bump wrote with the session it activates, which becomes the
/// successor the judgment names. The state keeps the record the bump
/// committed, at the version it wrote, which a later bump compares against.
/// `None` when the state holds no record, the bump fails or its activation
/// is refused.
pub(super) fn bumped(world: &mut Mixed<'_, '_, '_>) -> Option<(ShardRecord, Session)> {
    let warm = warm_state(world);
    let read = warm.read.take()?;
    let bumped = warm.host.bump(&read).ok()?;
    let committed = bumped.committed().clone();
    let record = *committed.value();
    let session = Session::activate(bumped).ok()?;
    warm.read = Some(committed);
    warm.successor = session.get();
    Some((record, session))
}

fn probed_open(
    world: &Mixed<'_, '_, '_>,
    now: u64,
    (record, layout): (&ShardRecord, Layout),
    successor: u64,
    inputs: (Option<LoadClock>, Option<&Coverage>),
) -> Option<Result<Vec<u8>, MetadataOutcome>> {
    let session = crate::storage::session_at(record.generation.get(), record.attempts - 1);
    assert_eq!(
        session.get(),
        successor,
        "the probe loads under the successor's session"
    );
    world.probe_warm(now, (record, layout, session), inputs, resident_keys(world))
}

fn resident_keys(world: &Mixed<'_, '_, '_>) -> impl Fn(&Storage<TestPlatform>) -> Vec<u8> + use<> {
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    let keys: Vec<u8> = warm.published.iter().map(|p| p.0).collect();
    move |storage| {
        let held = |&&n: &&u8| resident_unit(storage, n).is_some();
        keys.iter().filter(held).copied().collect()
    }
}

fn relaunched_under(world: &mut Mixed<'_, '_, '_>, now: u64, layout: Layout) -> u64 {
    let Some((record, session)) = bumped(world) else {
        return premised(world, false, RELAUNCHED);
    };
    relaunched_fenced(world, now, (&record, layout, session))
}

/// Relaunches the owner warm from `record` under `session`, the session its
/// bump activated. `PAGES_FENCED` identifies `Warm::records` as the store
/// of the successor's fenced pages: after a tenure that fenced its pages,
/// the successor fences the stored pages first, loads under their coverage
/// and installs the fencing once the load ended `Open`.
fn relaunched_fenced(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    (record, layout, session): Named<'_>,
) -> u64 {
    let fenced = world.history.marks.contains(&PAGES_FENCED);
    let pages = fenced.then(|| warm_state(world).records.clone());
    let fencing = match pages.map(|store| fenced_pages(&store, &session)) {
        Some(None) => return premised(world, false, SUCCESSOR_FENCED),
        fenced => fenced.flatten(),
    };
    let inputs = (None, fencing.as_ref().and_then(Fencing::coverage));
    let open = relaunched_covered(world, now, (record, layout, session), inputs);
    let Some(fencing) = fencing.filter(|_| open != 0) else {
        return open;
    };
    let installed = world.scene.owner.install_coverage(fencing).is_ok();
    premised(world, installed, SUCCESSOR_FENCED)
}

/// If the successor's probe opens the earlier tenure's checkpoint under
/// `coverage`, `relaunched_covered` relaunches the owner warm under the
/// same coverage.
fn relaunched_covered(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    (record, layout, session): Named<'_>,
    (clock, coverage): (Option<LoadClock>, Option<&Coverage>),
) -> u64 {
    let inputs = (clock, coverage);
    let probed = probed_open(world, now, (record, layout), session.get(), inputs);
    relaunched_after(world, now, (record, layout, session), inputs, probed)
}

fn relaunched_after(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    (record, layout, session): Named<'_>,
    (clock, coverage): (Option<LoadClock>, Option<&Coverage>),
    probed: Option<Result<Vec<u8>, MetadataOutcome>>,
) -> u64 {
    match probed {
        Some(Ok(resident)) => warm_state(world).probe_kept = Some(resident),
        Some(Err(MetadataOutcome::Unloadable(_))) => {
            warm_state(world).probed = Some(Vec::new());
            return match restored_judged(world, None) {
                0 => 0,
                _ => premised(world, false, LOADED_OPEN),
            };
        }
        None | Some(Err(_)) => return premised(world, false, LOADED_OPEN),
    }
    let media = world.scene.control.shared_media();
    let named = (record, layout, session);
    let loaded = match clock {
        Some(clock) => {
            let relaunched = world.relaunch_warm_after(now, (named, clock), coverage, |_| ());
            relaunched.0
        }
        None => world.relaunch_warm(now, named, coverage),
    };
    let shared = Rc::ptr_eq(&media, &world.scene.control.shared_media());
    if premised(world, shared, RELAUNCHED) == 0 {
        return 0;
    }
    premised(world, loaded == MetadataOutcome::Open, LOADED_OPEN)
}

/// Loads the successor under `CAPPED`. A tenure that refused the fill past
/// the cap relaunches the owner warm. A tenure that acknowledged it, which
/// `PAST_CAP_ACKED` marks, has its successor's load read by a probe with no
/// relaunch: an `Open` probe marks `LOADED_OPEN` and keeps the published
/// keys resident in the probe's storage, an `Entries` refusal marks
/// `ENTRIES_REFUSED` and keeps none, and a probe with no device or any other
/// outcome ends the run Unsuccessful under `LOADED_OPEN`.
fn relaunch_capped(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if !world.history.marks.contains(&PAST_CAP_ACKED) {
        return relaunched_under(world, now, CAPPED);
    }
    let Some((record, session)) = bumped(world) else {
        return premised(world, false, RELAUNCHED);
    };
    let probed = probe_published(world, now, (&record, CAPPED, session));
    mark(world, PROBED);
    let (resident, witness) = match probed {
        Some(Ok(resident)) => (resident, LOADED_OPEN),
        Some(Err(MetadataOutcome::Unloadable(LoadRefusal::Entries))) => {
            (Vec::new(), ENTRIES_REFUSED)
        }
        None | Some(Err(_)) => return premised(world, false, LOADED_OPEN),
    };
    warm_state(world).probed = Some(resident);
    mark(world, witness)
}

/// After an `Open` load of `named` at `now`, the probe returns the published
/// keys resident in its storage.
fn probe_published(world: &mut Mixed<'_, '_, '_>, now: u64, named: Named<'_>) -> Probed {
    let resident = resident_keys(world);
    let read = |storage: &Storage<TestPlatform>| (resident(storage), last_sample(storage));
    let probed = world.probe_warm(now, named, (None, None), read);
    let sampled = probed.as_ref().and_then(|probed| probed.as_ref().ok()?.1);
    warm_state(world).probe_sampled = sampled;
    probed.map(|probed| probed.map(|(resident, _)| resident))
}

fn probing_session(
    world: &mut Mixed<'_, '_, '_>,
    next: bool,
) -> Option<(ShardRecord, Option<CutId>, Session)> {
    let warm = warm_state(world);
    let first = *warm.read.as_ref()?.value();
    let named = |record: &ShardRecord| record.checkpoint.map(|_| CUT);
    if !next {
        let (record, session) = bumped(world)?;
        return Some((first, named(&record), session));
    }
    let generation = ShardGeneration::new(first.generation.get() + 1)?;
    let seeded = ShardRecord {
        generation,
        ..restart_tests::shard_record(first.attempts)
    };
    let mut host = client(&restart_tests::store(seeded, with_c()));
    let read = host.read::<ShardRecord>(StoreKey::Shard(shard())).ok()?;
    let bumped = host.bump(&read).ok()?;
    let cut = named(bumped.committed().value());
    let session = Session::activate(bumped).ok()?;
    Some((first, cut, session))
}

fn pairs(reader: u64, written: u64, next: bool) -> bool {
    let (epoch, checkpoint) = (reader & 0xFFFF_FFFF, written & 0xFFFF_FFFF);
    reader >> 32 == (written >> 32) + u64::from(next)
        && epoch & 1 == 0
        && epoch != 0
        && epoch >= checkpoint
}

fn probe_generation(world: &mut Mixed<'_, '_, '_>, now: u64, next: bool) -> u64 {
    let probing = probing_session(world, next);
    probe_under(world, now, next, probing)
}

fn probe_under(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    next: bool,
    probing: Option<(ShardRecord, Option<CutId>, Session)>,
) -> u64 {
    match probe_loaded(world, now, next, probing) {
        Some((reader, probed)) => probe_kept(world, reader, probed),
        None => 0,
    }
}

fn probe_loaded(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    next: bool,
    probing: Option<(ShardRecord, Option<CutId>, Session)>,
) -> Option<((u64, Option<CutId>), Probed)> {
    let premise = if next {
        NEXT_GENERATION
    } else {
        SAME_GENERATION
    };
    let Some((first, cut, session)) = probing else {
        premised(world, false, premise);
        return None;
    };
    let reader = session.get();
    let named = first.checkpoint;
    let formed = named.is_some_and(|named| pairs(reader, named.session, next));
    if premised(world, formed, premise) == 0 {
        return None;
    }
    let layout = warm_state(world).layout;
    let probed = probe_published(world, now, (&first, layout, session));
    Some(((reader, cut), probed))
}

fn probe_kept(
    world: &mut Mixed<'_, '_, '_>,
    (session, cut): (u64, Option<CutId>),
    probed: Probed,
) -> u64 {
    let (resident, witness) = match probed {
        Some(Ok(resident)) => (resident, PROBE_OPEN),
        Some(Err(MetadataOutcome::Unloadable(LoadRefusal::StaleWrite))) => {
            (Vec::new(), STALE_REFUSED)
        }
        None | Some(Err(_)) => return premised(world, false, PROBED),
    };
    warm_state(world).probe = Some(Probe {
        session,
        cut,
        resident,
    });
    mark(world, PROBED);
    mark(world, witness)
}

fn probe_next_generation(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    probe_generation(world, now, true)
}

fn probe_same_generation(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    probe_generation(world, now, false)
}

/// The clocks of a load whose physical reading lies `offset_ns` after key
/// 2's portable deadline, before it when negative, at the monotonic sample
/// `monotonic_ns`; `None` when no pass staged key 2's entry.
fn load_clock(
    world: &mut Mixed<'_, '_, '_>,
    offset_ns: i64,
    monotonic_ns: u64,
) -> Option<LoadClock> {
    let deadline = warm_state(world).deadline_ns?;
    Some(LoadClock {
        physical_ns: deadline.checked_add_signed(offset_ns)?,
        monotonic_ns,
    })
}

/// The monotonic sample of the `wl4` histories' second load, 0.8 s into a
/// second, which every later owner turn samples.
const SUCCESSOR_TICK: u64 = 200 * SECOND_NS + 8 * SECOND_NS / 10;

/// The body of the fill the tenure between the incarnations writes.
const UNRECORDED: [u8; 40] = [0xa5; 40];

/// What the tenure between the incarnations left.
struct Between {
    /// After a load that ended `Open`: the error key 2's lookup returned in
    /// the tenure, `None` for a hit or a refused reader registration, and
    /// the fill's outcome.
    tenure: Option<(Option<LookupError>, Result<(), FillRefused>)>,
    /// The tenure's allocator held key 2's unit both before the fill and
    /// after its refusal settled.
    held: bool,
    /// The tenure changed the media.
    written: bool,
    /// The tenure changed key 2's first device unit.
    rewritten: bool,
}

/// Relaunches the owner warm through two loads of one record. The first is
/// of a tenure with no owner, between the incarnations: it reads
/// `first_ns` from key 2's deadline, 0.1 s into a monotonic second, and
/// writes a fill of key 3 whose publication is refused, since the tenure
/// opens no suffix and no record names the write. The second is the next
/// incarnation's: it reads 0.5 s before the deadline, 0.8 s into a second,
/// which reads key 2 alive, and every later owner turn samples its
/// monotonic tick. Each premise is read from state the loads leave whether
/// or not key 2's units stayed held: the first load ended `Open`, key 2's
/// lookup ended `Missing` or `Expired` in its tenure, the fill wrote bytes
/// and its publication was refused `History`, and the second load ended
/// `Open`. The step marks a lookup that ended `Expired`, which a held entry
/// gives and an omitted one does not, the tenure's allocator holding key
/// 2's unit before the fill and after its refusal settled, and whether the
/// fill changed key 2's first device unit.
fn relaunched_through_a_planted_hand_out(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    first_ns: i64,
) -> u64 {
    let first = load_clock(world, first_ns, 100 * SECOND_NS + SECOND_NS / 10);
    let second = load_clock(world, -(5 * SECOND_I64 / 10), SUCCESSOR_TICK);
    let (Some(first), Some(second)) = (first, second) else {
        return premised(world, false, DEADLINE_READ);
    };
    let Some(tenure) = bumped(world) else {
        return premised(world, false, RELAUNCHED);
    };
    let Some(successor) = bumped(world) else {
        return premised(world, false, RELAUNCHED);
    };
    let warm = warm_state(world);
    let Some((_, _, unit)) = published_key(warm, 2) else {
        return premised(world, false, KEY_2);
    };
    let (layout, unit) = (warm.layout, unit as usize);
    let named = (&successor.0, layout, successor.1);
    let media = world.scene.control.shared_media();
    let (loaded, between) = world.relaunch_warm_after(now, (named, second), None, |media| {
        let before = media.borrow().clone();
        let named = (&tenure.0, layout, tenure.1);
        let payload = (unit as u64 - layout.units, 1);
        let ran = loaded_over(
            media,
            named,
            (Some(first), None),
            None,
            |storage, device| {
                // `Volume::replaced` ends the hold before the fill to simulate a premature hand-out.
                device.volume.replaced();
                let (volume, control) = (&mut device.volume, &device.control);
                let held = !units_free(storage, payload);
                let tenure = fill_beside(storage, volume, control, &key(2), (&key(3), &UNRECORDED));
                (tenure, held && !units_free(storage, payload))
            },
        );
        let after = media.borrow();
        let span = unit * IO_UNIT..(unit + 1) * IO_UNIT;
        let (tenure, held) = match ran {
            Some(Ok((tenure, held))) => (Some(tenure), held),
            _ => (None, false),
        };
        Between {
            tenure,
            held,
            written: *after != before,
            rewritten: after[span.clone()] != before[span],
        }
    });
    let Some((looked, filled)) = between.tenure else {
        return premised(world, false, FIRST_OPEN);
    };
    mark(world, FIRST_OPEN);
    let refused = matches!(
        filled,
        Err(FillRefused::Publish(FillPublishError::History(_)))
    );
    if between.held {
        mark(world, UNIT_HELD);
    }
    let unserved = matches!(looked, Some(LookupError::Missing | LookupError::Expired));
    if looked == Some(LookupError::Expired) {
        mark(world, READ_EXPIRED);
    }
    if premised(world, unserved, UNSERVED) == 0
        || premised(world, between.written, FILL_WRITTEN) == 0
        || premised(world, refused, FILL_REFUSED) == 0
    {
        return 0;
    }
    let unit = if between.rewritten {
        UNIT_REWRITTEN
    } else {
        UNIT_KEPT
    };
    mark(world, unit);
    let shared = Rc::ptr_eq(&media, &world.scene.control.shared_media());
    if premised(world, shared, RELAUNCHED) == 0 {
        return 0;
    }
    premised(world, loaded == MetadataOutcome::Open, LOADED_OPEN)
}

/// The first load reads 0.6 s before the deadline: the rounded local
/// deadline falls in the sample's own second, so the load reads key 2
/// expired and keeps its units held.
fn relaunch_through_expired(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    relaunched_through_a_planted_hand_out(world, now, -(6 * SECOND_I64 / 10))
}

/// A control: the first load reads two seconds past the deadline, where
/// every later trusted reading judges key 2 expired, so the load omits the
/// entry and frees its units, and the second load's reading steps back. The
/// run is Unsuccessful unless the tenure's fill wrote key 2's unit and the
/// second load restored key 2 at that unit. The script's later steps run at the
/// relaunch's world instant, so the judgment records the first failure; a
/// stopped boundary after the second load would fail the restored slot
/// first, under the observer's record check.
fn relaunch_through_past(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if relaunched_through_a_planted_hand_out(world, now, 2 * SECOND_I64) == 0 {
        return 0;
    }
    if !world.history.marks.contains(&UNIT_REWRITTEN) {
        return premised(world, false, UNIT_REWRITTEN);
    }
    let Some((_, _, rewritten)) = published_key(warm_state(world), 2) else {
        return premised(world, false, KEY_2);
    };
    let restored = resident_unit(world.storage(), 2) == Some(rewritten);
    premised(world, restored, RESTORED_OVER)
}

/// Issues no GET where `Warm::probed` holds a probe's result in place of a
/// successor's load, as after the capped tenure's probe with no relaunch or
/// a probe whose load was refused `Unloadable`, since no successor lives; a
/// probe that ended `Open` ahead of a relaunch leaves the GETs to the
/// successor. Otherwise GETs each key the first tenure published from
/// the successor through client 0, one at a time, and keeps the keys whose GET completed with their
/// exact bytes and the keys whose GET ended `Missing` with no byte. `misread` judges each decided GET first, and a failure it
/// reports ends the history through `misread_failed`.
/// `look_ready` resumes a pending GET step when client 0 has an
/// outcome. Waiting longer than `BOUND_US` to issue the next GET, a refused
/// GET, or a GET that ends other than `Complete` or `Missing` ends the run
/// Unsuccessful under `LOOKED_UP`.
pub(super) fn look_up(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    looked_up(world, now, issuable)
}

fn look_up_emptied(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    looked_up(world, now, emptied)
}

fn looked_up(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    ready: fn(&Mixed<'_, '_, '_>) -> bool,
) -> u64 {
    if warm_state(world).probed.is_some() {
        return 1;
    }
    let (at, pending) = warm_state(world).looking;
    if let Some(id) = pending {
        if world.scene.clients[0].outcome(id).is_none() {
            return STAY;
        }
        let bytes = drain(&mut world.scene.clients[0], id);
        let outcome = world.collect_get(0, id);
        let _ = world.scene.clients[0].retire(id);
        let n = warm_state(world).published[at].0;
        if let Some(decided) = outcome {
            let failure =
                super::super::misread(&world.registry.borrow(), &key(n), true, decided, &bytes);
            if let Some(failure) = failure {
                return super::misread_failed(world, failure);
            }
        }
        let foreign = world.scene.owner.report().false_positives > warm_state(world).issued_false;
        let warm = warm_state(world);
        match outcome {
            Some(Outcome::Complete) if bytes == payload(BODY as usize, u64::from(n)) => {
                warm.served.push(n);
            }
            Some(Outcome::Missing) => {
                if foreign {
                    warm.read_foreign.push(n);
                }
                if bytes.is_empty() {
                    warm.missed.push(n);
                }
            }
            Some(Outcome::Complete) => {}
            _ => return premised(world, false, LOOKED_UP),
        }
        warm.looking = (at + 1, None);
        return STAY;
    }
    let warm = warm_state(world);
    let Some(&(n, _, _)) = warm.published.get(at) else {
        let all = warm.served.len() == warm.published.len();
        world.history.wake = None;
        let looked = mark(world, LOOKED_UP);
        if !all {
            return looked;
        }
        return mark(world, ALL_SERVED);
    };
    let waited = *warm_state(world).waiting.get_or_insert(now);
    if now > waited + BOUND_US {
        return premised(world, false, LOOKED_UP);
    }
    world.history.wake = Some(waited + BOUND_US + 1);
    if !ready(world) {
        return STAY;
    }
    let issued = world.scene.clients[0].get(key(n), 0, 1 << 20, now, super::super::WAIT_US);
    let Ok(id) = issued else {
        return premised(world, false, LOOKED_UP);
    };
    world.history.wake = None;
    let issued_false = world.scene.owner.report().false_positives;
    let warm = warm_state(world);
    warm.looking = (at, Some(id));
    warm.issued_false = issued_false;
    warm.waiting = None;
    STAY
}

pub(super) fn look_ready(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    looks_ready(world, now, issuable)
}

fn look_ready_emptied(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    looks_ready(world, now, emptied)
}

fn looks_ready(world: &Mixed<'_, '_, '_>, now: u64, ready: fn(&Mixed<'_, '_, '_>) -> bool) -> bool {
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    match warm.looking {
        (_, Some(id)) => world.scene.clients[0].outcome(id).is_some(),
        (at, None) => {
            let expired = warm.waiting.is_none_or(|waited| now > waited + BOUND_US);
            at >= warm.published.len() || ready(world) || expired
        }
    }
}

fn issuable(world: &Mixed<'_, '_, '_>) -> bool {
    let census = world.scene.owner.peer_census(PeerId(0));
    world.active(0) && census.draining == 0 && census.active <= 1
}

fn emptied(world: &Mixed<'_, '_, '_>) -> bool {
    let census = world.scene.owner.peer_census(PeerId(0));
    world.active(0) && census.active + census.draining == 0
}

/// The client's end of a link, as a link capture's `toward` names it.
const TOWARD_CLIENT: usize = 0;

/// Issues client 1's GET as `old_get` does and, on the turn the client
/// admits it, puts a passive tap on client 1's link to the living owner
/// through `pressured_gets::set_rules`. From that turn the link captures
/// each datagram it is handed while both its ends live: the kind of its
/// frame, its direction and its committed decision. The tap changes no
/// decision, so the request and every frame of its answer stand in the
/// captures [`requested_without_data`] reads; a datagram that packs
/// several GET frames is captured once, as a GET. The tap replaces the
/// link's chain, so the link must hold neither a rule nor a tap of its
/// own.
fn tapped_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let issued = old_get(world, now);
    if issued != STAY {
        assert!(
            world.scene.nets[1].borrow().rules().is_empty(),
            "the tap replaces the chain of client 1's link"
        );
        super::pressured_gets::set_rules(world, Vec::new());
    }
    issued
}

/// Whether client 1's link, tapped by [`tapped_get`], was handed the GET
/// toward the owner and no DATA frame toward the client, carried or
/// dropped, with every frame since the tap captured. A DATA frame counts
/// whatever the client did with it: a client that ends a GET on an ERROR
/// drops the fragments it had not handed out, so its report of the read
/// shows none of them.
fn requested_without_data(world: &Mixed<'_, '_, '_>) -> bool {
    let net = world.scene.nets[1].borrow();
    let chain = net.rules();
    let handed = |kind: Kind, to_client: bool| {
        let matches = |capture: &super::super::super::rules::Capture| {
            capture.kind == Some(kind) && (capture.toward == TOWARD_CLIENT) == to_client
        };
        chain.captures().iter().any(matches)
    };
    chain.overflow().is_none() && handed(Kind::Get, false) && !handed(Kind::Data, true)
}

/// Collects client 1's GET, a read of the stranger key under a plan that
/// sets `read_stranger`, through the world's read action, which judges the
/// outcome and the bytes by `misread` and records a failure itself. Nothing
/// registers the stranger key, so a complete read of it fails the run
/// through the rule "a hit of a version no linearized fill published";
/// `Plant::UnpublishedHit` turns a `Missing` read into such a complete
/// read. A read that ended `Missing` with no byte handed to the client's
/// application, whose request the tapped link was handed and toward whose
/// client the link was handed no DATA frame ([`requested_without_data`]),
/// marks `STRANGER_MISSING`; any other ending that the read action left
/// unjudged ends the run Unsuccessful under that mark.
fn collect_stranger(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.read(1);
    let get = world.gets[1].as_ref().expect("the stranger's GET");
    let missed = get.outcome == Some(Outcome::Missing) && get.bytes.is_empty();
    let bare = requested_without_data(world);
    premised(world, missed && bare, STRANGER_MISSING)
}

/// `CUT` stands for the published checkpoint together with the suffix the
/// first tenure opened after it. The judgment asserts a captured row for each
/// key the first tenure acknowledged. A key counts as restored from one of
/// two sources: after a probe read the successor's load, the key is
/// resident in the probe's storage, which an `Entries` refusal leaves with
/// none; otherwise its slot is resident on the successor and its GET served
/// its exact bytes. The judgment asserts a restore row for each restored
/// key except key `withheld`. With a `withheld` key, an unrestored
/// published key fails the `RESTORED` premise before `check` runs.
///
/// When the oracle reports a violation, `restored_judged` marks each
/// unrestored published key before `judged` records it, so a history
/// premise can identify those keys.
fn restored_judged(world: &mut Mixed<'_, '_, '_>, withheld: Option<u8>) -> u64 {
    let storage = world.storage();
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    let restored = |n: u8| match &warm.probed {
        Some(resident) => resident.contains(&n),
        None => warm.served.contains(&n) && resident_unit(storage, n).is_some(),
    };
    if withheld.is_some() && !warm.published.iter().all(|&(n, _, _)| restored(n)) {
        return premised(world, false, RESTORED);
    }
    let tenure = Tenure {
        g: warm.successor >> 32,
        a: warm.successor & 0xFFFF_FFFF,
    };
    let mut failed = None;
    for group in warm.published.chunks(MAX_KEYS) {
        let rows = judgment_rows(group, tenure, Some(CUT), |n| {
            withheld != Some(n) && restored(n)
        });
        let verdict = check(&rows.finish());
        if !verdict.satisfies(&[Obligation::Restart]) {
            failed = Some(verdict.violated());
            break;
        }
    }
    if let Some(Some(_)) = failed {
        let unrestored = warm.published.iter().filter(|&&(n, _, _)| !restored(n));
        let lost: Vec<_> = unrestored
            .map(|&(n, _, _)| UNRESTORED[usize::from(n) - 1])
            .collect();
        for key in lost {
            mark(world, key);
        }
    }
    judged(world, failed)
}

fn judgment_rows(
    group: &[(u8, Label, u64)],
    tenure: Tenure,
    cut: Option<CutId>,
    restored: impl Fn(u8) -> bool,
) -> Script {
    let mut rows = Script::new();
    for &(n, label, _) in group {
        rows.publish(KeyId(n), label, BODY);
    }
    for &(n, label, unit) in group {
        rows.captured(EVIDENCE, (KeyId(n), label), CUT, (0, unit as u32));
    }
    if cut.is_none() {
        rows.damaged(EVIDENCE, None);
    }
    rows.activate(EVIDENCE, Some(tenure), cut);
    rows.in_tenure(Some(tenure));
    for &(n, label, _) in group {
        if restored(n) {
            rows.restore(KeyId(n), label, CUT);
        }
    }
    rows
}

fn probe_judged(world: &mut Mixed<'_, '_, '_>, handed: Option<u8>) -> u64 {
    let warm = warm_state(world);
    let Some(Probe {
        session,
        cut,
        resident,
    }) = warm.probe.take()
    else {
        return premised(world, false, PROBED);
    };
    let tenure = Tenure {
        g: session >> 32,
        a: session & 0xFFFF_FFFF,
    };
    for group in warm.published.chunks(MAX_KEYS) {
        let rows = judgment_rows(group, tenure, cut, |n| {
            handed == Some(n) || resident.contains(&n)
        });
        let verdict = check(&rows.finish());
        let passed = match cut {
            Some(_) => verdict.satisfies(&[Obligation::Restart]),
            None => matches!(verdict, Verdict::Pass(_)),
        };
        if !passed {
            return judged(world, Some(verdict.violated()));
        }
    }
    mark(world, PROBE_JUDGED)
}

fn judge_probe(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    probe_judged(world, None)
}

/// The control supplies a restore row for key 2 to the judgment.
fn judge_handed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    probe_judged(world, Some(2))
}

/// Records a judgment's verdict: `None` marks the kept check, a violation
/// fails the run under the rule the oracle returned, and any other verdict
/// ends it Unsuccessful.
pub(super) fn judged(
    world: &mut Mixed<'_, '_, '_>,
    verdict: Option<Option<(Obligation, &'static str)>>,
) -> u64 {
    match verdict {
        None => mark(world, KEPT),
        Some(Some((obligation, rule))) => fail(world, obligation, cataloged(rule)),
        Some(None) => premised(world, false, UNJUDGED),
    }
}

/// Judges key 2 after the second load through the oracle's preservation
/// judgment. The captured row is asserted, since the first tenure
/// acknowledged the key before its pass; the restore row is read from the
/// second successor's resident slot, and the hit with its complete delivery
/// from the GET that served the key's exact bytes. A restored key with no
/// such GET fails as never served.
fn judge_served(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let storage = world.storage();
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    let tenure = Tenure {
        g: warm.successor >> 32,
        a: warm.successor & 0xFFFF_FFFF,
    };
    let Some((n, label, unit)) = published_key(warm, 2) else {
        return premised(world, false, KEY_2);
    };
    let mut rows = Script::new();
    rows.publish_sized(KeyId(n), label, 0, BODY);
    rows.captured(EVIDENCE, (KeyId(n), label), CUT, (0, unit as u32));
    rows.activate(EVIDENCE, Some(tenure), Some(CUT));
    rows.in_tenure(Some(tenure));
    if resident_unit(storage, n).is_some() {
        rows.restore(KeyId(n), label, CUT);
    }
    if warm.served.contains(&n) {
        let op = rows.lookup(KeyId(n), Answer::Hit, Some(label));
        let bytes = Recorder::content(KeyId(n), label, 0, BODY);
        rows.deliver_sized(op, KeyId(n), label, (0, BODY), Answer::Complete, bytes);
    }
    let failed = preserved(&rows.finish()).err();
    judged(world, failed.map(|verdict| verdict.violated()))
}

/// A control: `judge_served` once key 2's GET ended `Missing` after a read
/// whose first header named another key, the unit the tenure's fill
/// rewrote; otherwise the run ends Unsuccessful under `READ_REWRITTEN`.
fn judge_rewritten(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let read = warm_state(world).read_foreign.contains(&2);
    if premised(world, read, READ_REWRITTEN) == 0 {
        return 0;
    }
    judge_served(world, now)
}

fn judge_warm(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    restored_judged(world, None)
}

/// Serving key 1's exact bytes and staging key 2 let `judge_reversed`
/// attribute a detected loss to key 2.
fn judge_reversed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let warm = warm_state(world);
    let alone = warm.served.contains(&1) && warm.deadline_ns.is_some();
    if premised(world, alone, KEY_2_ALONE) == 0 {
        return 0;
    }
    judge_warm(world, now)
}

/// A control: the judgment withholds key 1's restore row.
fn judge_withheld(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    restored_judged(world, Some(1))
}

/// A control: the judgment withholds key 3's restore row.
fn judge_withheld_3(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    restored_judged(world, Some(3))
}

pub(super) fn fence_pages(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let store = warm_state(world).records.clone();
    let installed = fence_over(world, &store);
    premised(world, installed, PAGES_FENCED)
}

fn one(version: u64) -> Interval {
    Interval::new(CacheVersion(version), CacheVersion(version)).expect("an ordered interval")
}

/// A successful `hold` leaves the invalidation pending for the next page
/// write.
fn hold(world: &mut Mixed<'_, '_, '_>, (key, interval): Entry) -> bool {
    let owner = &mut world.scene.owner;
    (owner.invalidate_interval(&key, interval, 4, &mut budget())).is_ok()
}

/// Writes the held pages over the family's store: the entries the writes
/// acknowledged, `None` when the fencing withdrew.
fn write(world: &mut Mixed<'_, '_, '_>, now: u64) -> Option<Vec<Entry>> {
    let mut client = client(&warm_state(world).records.clone());
    let mut acknowledged = Vec::new();
    let owner = &mut world.scene.owner;
    (owner.cover_pending(&mut client, &mut acknowledged, now)).ok()?;
    world.owner_due = now;
    Some(acknowledged)
}

/// Whether the tenure's coverage admits key 2 at `BETWEEN`.
fn admits_between(world: &mut Mixed<'_, '_, '_>) -> bool {
    let fencing = world.scene.owner.coverage_mut();
    fencing.is_some_and(|fencing| fencing.admits(&key(2), BETWEEN))
}

/// Takes INVALIDATE(key `n`, `[version, version]`) and writes its coverage
/// page over the family's store; whether that write acknowledged exactly
/// the entry.
pub(super) fn invalidate_at(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    (n, version): (u8, u64),
) -> bool {
    let entry = (key(n), one(version));
    hold(world, entry) && write(world, now).is_some_and(|acked| acked == [entry])
}

/// Four INVALIDATEs of key 2, at versions 1, 5, 9 and 13, each acknowledged
/// by its page write before the next.
fn invalidate_acked(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let acked = [1, 5, 9, 13]
        .into_iter()
        .all(|version| invalidate_at(world, now, (2, version)));
    premised(world, acked, FOUR_ACKED)
}

/// The `wl5` entries in the order the owner holds them. With `s` candidate
/// keys on key 2's page and `d` on the other pages, the burst holds
/// `2 + n + min(n, ACROSS, d)` entries, where `n = min(s, ALONGSIDE)`.
fn burst_of(pages: std::num::NonZeroU16) -> Vec<Entry> {
    let on = page_of(&key(2), pages);
    let of = |own| {
        (100..=u8::MAX)
            .map(key)
            .filter(move |k| (page_of(k, pages) == on) == own)
    };
    let mut across = of(false).take(ACROSS);
    let mut burst = vec![(key(2), one(17)), (key(2), one(30))];
    for other in of(true).take(ALONGSIDE) {
        burst.extend(across.next().map(|k| (k, one(1))));
        burst.push((other, one(1)));
    }
    burst
}

fn hold_burst(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let pages = record_under(world.scene.owner.tenure()).pages;
    burst_held(world, burst_of(pages))
}

/// `BURST_HELD` requires a burst that spans pages, which exercises the page
/// sort in `Owner::cover_begin`.
fn burst_held(world: &mut Mixed<'_, '_, '_>, burst: Vec<Entry>) -> u64 {
    let pages = record_under(world.scene.owner.tenure()).pages;
    let on = page_of(&key(2), pages);
    let own = burst
        .iter()
        .filter(|(k, _)| page_of(k, pages) == on)
        .count();
    let spread = own == ALONGSIDE + 2 && burst.len() == own + ACROSS;
    let held = spread && burst.iter().all(|&entry| hold(world, entry));
    let formed = held && world.scene.owner.held_invalidations() == burst.len();
    warm_state(world).burst = burst;
    if premised(world, formed, BURST_HELD) == 0 {
        return 0;
    }
    let admits = admits_between(world);
    premised(world, admits, HELD_ADMITS)
}

fn fill_between(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fill_key(world, 2, BETWEEN)
}

/// A control: reverses the held entries of key 2's page, more than 20.
fn reverse_held(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let reversed = world.scene.owner.reverse_held_on_page(&key(2));
    premised(world, reversed > 20, REVERSED)
}

/// The write premise requires the acknowledgments to match `Warm::burst`
/// by multiplicity, in any order, and the owner's held count after the
/// write to be zero.
fn write_pages(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let mut burst = warm_state(world).burst.clone();
    burst.sort_unstable();
    let acked = write(world, now).is_some_and(|mut acked| {
        acked.sort_unstable();
        acked == burst
    });
    let formed = acked && world.scene.owner.held_invalidations() == 0;
    if premised(world, formed, ALL_ACKED) == 0 {
        return 0;
    }
    let admits = admits_between(world);
    mark(
        world,
        if admits {
            WRITTEN_ADMITS
        } else {
            WRITTEN_COVERS
        },
    )
}

/// The INVALIDATE of key 2 at the version the tenure published it,
/// acknowledged on its coverage page write. The step starts the bounded
/// wait of `stop_proven` for the removal record's block.
fn invalidate_2(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let acked = invalidate_at(world, now, (2, 0));
    world.history.since = now;
    world.history.wake = Some(now + BOUND_US + 1);
    premised(world, acked, KEY_2_INVALIDATED)
}

/// The block of the one command the halted device holds, when that command
/// is a write waiting in the suffix's blocks: the block and its byte
/// offset on the device. The tenure's suffix was idle before the halt, so
/// the write carries what the suffix recorded since; `removal_named` reads
/// it. An overflowed device capture yields `None`.
fn waiting_block(world: &Mixed<'_, '_, '_>) -> Option<(Vec<u8>, usize)> {
    let control = &world.scene.control;
    let seen = seen(control);
    let layout = world.history.warm.as_ref()?.layout;
    let alone = seen.0.len() == 1 && !seen.1.overflow;
    let (token, start) = waiting_metadata(&seen, &layout).filter(|_| alone)?;
    Some((control.submitted(token)?, usize::try_from(start).ok()?))
}

/// Whether `block`, which waits at byte `start` of the device, holds one
/// record whole and that record is the REMOVE of key 2's identity with the
/// cause of an invalidation. The identity is the one the capture pass
/// walked for key 2, at version 0, the version the tenure published. The
/// block is read as a recovery reads it: decoded as the block of the
/// tenure's session at the LSN its unit names. The tenure's suffix holds
/// fewer blocks than the delta region, so the unit's place in the region
/// is the LSN.
fn removal_named(world: &Mixed<'_, '_, '_>, block: &[u8], start: usize) -> bool {
    let Some(warm) = world.history.warm.as_ref() else {
        return false;
    };
    let first = delta_unit(&warm.layout, 0).and_then(|unit| usize::try_from(unit).ok());
    let offset = first.and_then(|unit| start.checked_sub(unit * IO_UNIT));
    let (Some(offset), Some(entry)) = (offset, warm.captured_2.as_ref()) else {
        return false;
    };
    let records = whole_block_records(block, warm.session, (offset / IO_UNIT) as u64);
    entry.version == 0 && records.is_some_and(|records| records == [invalidation_of(entry)])
}

/// Whether one write waits in the suffix's blocks on the halted device or
/// the wait passed its bound.
fn stop_ready(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    waiting_block(world).is_some() || now > world.history.since + BOUND_US
}

/// Ends the tenure by a proven stop while the write of the removal
/// record's block is the one command the halted device holds.
/// `REMOVAL_NAMED` forms ahead of the stop when the waiting block decodes
/// to the one REMOVE record of key 2's captured identity with the cause of
/// an invalidation. `BLOCK_UNWRITTEN` forms when that write waited alone,
/// the device proved its stop to the owner's close, the stop left no
/// command on the device and the block's unit on the media reads its bytes
/// from before the stop, which differ from the block the write carried.
fn stop_proven(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.wake = None;
    let Some((block, start)) = waiting_block(world) else {
        return premised(world, false, BLOCK_UNWRITTEN);
    };
    let named = removal_named(world, &block, start);
    if premised(world, named, REMOVAL_NAMED) == 0 {
        return 0;
    }
    let control = world.scene.control.clone();
    let media = control.shared_media();
    let span = start..start + block.len();
    let old = media.borrow().get(span.clone()).map(<[u8]>::to_vec);
    reset_stop(world, now);
    let unwritten = old.is_some_and(|old| media.borrow()[span] == old[..] && old != block);
    let stopped = Some(QuiesceProgress::Quiesced(Quiesced::DeviceStopped));
    let proven = world.scene.owner.quiesce() == stopped;
    premised(
        world,
        unwritten && proven && control.outstanding() == 0,
        BLOCK_UNWRITTEN,
    )
}

/// Whether key 2's captured entry carries a portable deadline more than a
/// second past the latest bound of the physical reading each load of the
/// run takes.
fn deadline_ahead(world: &mut Mixed<'_, '_, '_>) -> bool {
    let deadline = warm_state(world).deadline_ns;
    deadline.is_some_and(|deadline| deadline > LOAD_LATEST_NS + SECOND_NS)
}

/// Relaunches the owner warm behind a probe of the same record at the same
/// tick under a coverage that holds no entry. A probe that ends other
/// than `Open` ends the run Unsuccessful under `UNCOVERED_OPEN`.
/// `KEY_2_LIVE` forms when key 2's captured entry carries a portable
/// deadline more than a second past the latest bound of the physical
/// reading each load of the run takes, and the probe keeps key 2
/// resident: no expiry verdict omits the entry and no replayed removal
/// drops it, so the successor's load, which reads the same record and
/// media under the same clock samples, is offered the entry live.
/// `KEY_2_COVERED` is marked when the coverage the successor fenced,
/// loaded under and installed holds for key 2 exactly the interval the
/// tenure's page write acknowledged, `[0, 0]`, which excludes key 2 at
/// the version the tenure published; a coverage excludes version 0 of a
/// key while it holds any interval of the key, so the mark reads the
/// interval and not the exclusion. The mark compares the two bounds of the
/// one interval the coverage holds for key 2 with zero, so the expected
/// side passes through no constructor that built the request. A successor
/// whose coverage lacks the entry runs on to the judgment.
fn relaunch_offered(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let layout = warm_state(world).layout;
    let Some((record, session)) = bumped(world) else {
        return premised(world, false, RELAUNCHED);
    };
    let uncovered = probed_open(world, now, (&record, layout), session.get(), (None, None));
    let Some(Ok(kept)) = uncovered else {
        return premised(world, false, UNCOVERED_OPEN);
    };
    mark(world, UNCOVERED_OPEN);
    let live = deadline_ahead(world) && kept.contains(&2);
    warm_state(world).uncovered_kept = Some(kept);
    if premised(world, live, KEY_2_LIVE) == 0 {
        return 0;
    }
    let open = relaunched_fenced(world, now, (&record, layout, session));
    if open == 0 {
        return 0;
    }
    let fencing = world.scene.owner.coverage_mut();
    let coverage = fencing.and_then(|fencing| fencing.coverage());
    let held = coverage.map(|coverage| coverage.intervals_of(&key(2)));
    let bounds = |interval: &Interval| (interval.low().0, interval.high().0);
    if held.is_some_and(|held| held.iter().map(bounds).eq([(0, 0)])) {
        return mark(world, KEY_2_COVERED);
    }
    open
}

/// The judgment of a load that was offered key 2's covered entry. Its rows
/// hold each publication, each captured entry, the INVALIDATE of key 2
/// where the run marked its acknowledgment, the successor's activation, a
/// restore row for each published key the successor holds and for key
/// `handed`, and each look-up: a hit with its complete delivery for a key
/// served its exact bytes, a miss for every other. Key 2 also counts as
/// restored where the probe under the successor's coverage held it at its
/// load's end, so an entry the load restored and a later turn dropped
/// keeps its row. The rows stand in one script, and `check` admits at
/// most `MAX_KEYS` keys a history. The omission and the read with no byte
/// are marked, where the run observed them, before the verdict is
/// recorded, so a control's premise can form. The whole verdict is judged:
/// a violation fails the run under its rule once every premise the plan
/// declares is marked, and otherwise ends it Unsuccessful under the first
/// unmarked premise; a verdict that names no violation and does not
/// activate Restart and History ends it Unsuccessful under `UNJUDGED`; a
/// pass that activated both marks the two checks.
fn covered_judged(world: &mut Mixed<'_, '_, '_>, handed: Option<u8>) -> u64 {
    let storage = world.storage();
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    let tenure = Tenure {
        g: warm.successor >> 32,
        a: warm.successor & 0xFFFF_FFFF,
    };
    let probe = warm.probe_kept.as_ref();
    let probe_held_2 = probe.is_some_and(|kept| kept.contains(&2));
    let restored = |n: u8| resident_unit(storage, n).is_some() || (n == 2 && probe_held_2);
    let omitted = !restored(2) && warm.served.contains(&1);
    let missing = warm.missed.contains(&2);
    let mut rows = Script::new();
    for &(n, label, _) in &warm.published {
        rows.publish_sized(KeyId(n), label, 0, BODY);
    }
    for &(n, label, unit) in &warm.published {
        rows.captured(EVIDENCE, (KeyId(n), label), CUT, (0, unit as u32));
    }
    if world.history.marks.contains(&KEY_2_INVALIDATED) {
        rows.invalidate(KeyId(2), Answer::Acknowledged);
    }
    rows.activate(EVIDENCE, Some(tenure), Some(CUT));
    rows.in_tenure(Some(tenure));
    for &(n, label, _) in &warm.published {
        if handed == Some(n) || restored(n) {
            rows.restore(KeyId(n), label, CUT);
        }
    }
    for &(n, label, _) in &warm.published {
        if warm.served.contains(&n) {
            let op = rows.lookup(KeyId(n), Answer::Hit, Some(label));
            let bytes = Recorder::content(KeyId(n), label, 0, BODY);
            rows.deliver_sized(op, KeyId(n), label, (0, BODY), Answer::Complete, bytes);
        } else {
            rows.lookup(KeyId(n), Answer::Missing, None);
        }
    }
    let verdict = check(&rows.finish());
    if omitted {
        mark(world, KEY_2_OMITTED);
    }
    if missing {
        mark(world, KEY_2_MISSING);
    }
    if !verdict.satisfies(RESTART_HISTORY) {
        return judged(world, Some(verdict.violated()));
    }
    mark(world, UNCOVERED_KEPT);
    mark(world, COVERED_UNSERVED)
}

fn judge_covered(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    covered_judged(world, None)
}

/// A control: the judgment is handed a restore row of key 2.
fn judge_covered_restored(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    covered_judged(world, Some(2))
}

const RELAUNCHED_STEPS: [Step; 5] = [
    step("close-owner", always, close_first),
    step("relaunch", relaunchable, relaunch_warm),
    step("look-up", look_ready, look_up),
    step("judge-warm", always, judge_warm),
    JUDGE,
];

/// The script of [`STRANGER_BEHIND_RESTART`]. The pass cuts key 1 alone,
/// the resident object the warm-load state starts with. The restore
/// judgment runs ahead of the stranger's read, so a successor that did not
/// restore and serve key 1 ends the run before that read is issued.
const STRANGER_STEPS: [Step; 10] = [
    step("arm", always, arm_warm),
    step("start-pass", always, start_pass),
    step("publish-pass", pass_ready, publish_pass),
    step("close-owner", always, close_first),
    step("relaunch", relaunchable, relaunch_warm),
    step("look-up", look_ready, look_up),
    step("judge-warm", always, judge_warm),
    step("get-stranger", active_get, tapped_get),
    step("collect-stranger", old_decided, collect_stranger),
    JUDGE,
];

const STRANGER_WITNESSES: &[&str] = &[
    ADMITTED,
    PASS_STARTED,
    PASS_PUBLISHED,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
    STRANGER_MISSING,
];

/// The restart run of the boundary-collision case, whose scenario
/// [`stranger_behind_restart`] builds and which no catalog lists. A tenure
/// publishes a capture pass that holds key 1 and closes, and its successor
/// loads that checkpoint warm. The successor serves key 1 its exact bytes,
/// and client 1 then reads the stranger key, which nothing was published
/// under. The marks hold an `Open` load, key 1 restored and served, and
/// the stranger's read ended `Missing` with no byte handed to the client
/// and no DATA frame handed to the client's link from the read's issue on.
///
/// Property: "a hit of a version no linearized fill published", array
/// `ORACLE` of `crates/kestrike/src/net/world_tests/narrate/rules.rs`,
/// under `Obligation::History`: a read of the stranger key that completes
/// fails the run through it. The world's read action judges that rule.
/// The history declares the family's own obligation, `Obligation::Restart`,
/// which `judge-warm` judges over key 1's restore row. The obligation
/// record `a-key-on-a-resident-fingerprint-reads-missing-on-roots-1-to-16`
/// of `verification/obligations.json` states the run and its limits.
static STRANGER_BEHIND_RESTART: History = warm_load(
    "collision-behind-restart",
    &STRANGER_STEPS,
    STRANGER_WITNESSES,
    Expect::Pass,
);

/// The scenario of [`STRANGER_BEHIND_RESTART`] under `root`: the history's
/// plan with client 1's read turned from the resident key to the stranger
/// key. With `collide`, each incarnation's index hashes the stranger key to
/// key 1's word, so the successor's read of the stranger key finds the
/// restored entry of key 1; without it every key hashes apart.
pub(in super::super) fn stranger_behind_restart(
    root: u64,
    collide: bool,
) -> super::super::bundle::Scenario {
    stranger_behind(&STRANGER_BEHIND_RESTART, root, collide)
}

/// [`stranger_behind_restart`] over the plan of `history`, one of the four
/// that read the stranger key.
pub(in super::super) fn stranger_behind(
    history: &'static History,
    root: u64,
    collide: bool,
) -> super::super::bundle::Scenario {
    let (profile, plan, goal) = scenario_of(history, root);
    let plan = Plan {
        read_resident: false,
        read_stranger: true,
        collide,
        ..plan
    };
    (profile, plan, goal)
}

/// The steps of [`STRANGER_STEPS`] behind its restore judgment: the
/// stranger's read, its collection and the final judgment.
const STRANGER_READ: [Step; 3] = *STRANGER_STEPS.last_chunk().unwrap();

/// `marks` and then `last`.
const fn marked<const N: usize>(marks: &[&'static str], last: &'static str) -> [&'static str; N] {
    let mut out = [last; N];
    out.split_last_mut().unwrap().1.copy_from_slice(marks);
    out
}

/// [`WL7_OMITTED`] up to its judgment and then the stranger's read. The
/// relaunch and the judgment take the names that the boundary tests find
/// those steps by.
const STRANGER_CRASH_STEPS: [Step; 17] = joined(
    replaced(
        replaced(
            *WL7_OMITTED.first_chunk::<14>().unwrap(),
            "relaunch-offered",
            step("relaunch", relaunchable, relaunch_offered),
        ),
        "judge-covered",
        step("judge-warm", always, judge_covered),
    ),
    STRANGER_READ,
);

const STRANGER_CRASH_WITNESSES: [&str; WL7_WITNESSES.len() + 1] =
    marked(WL7_WITNESSES, STRANGER_MISSING);

/// The restart run behind a crash cut on the atomic layout: the proven stop
/// drops the one write the halted device holds, the block of key 2's
/// removal, and the mark `BLOCK_UNWRITTEN` holds that the block keeps its
/// earlier bytes. The successor restores key 1, on whose fingerprint the
/// stranger key stands, and omits key 2 by its coverage.
pub(in super::super) static STRANGER_BEHIND_CRASH_CUT: History = warm(relaunching(
    history(
        "collision-behind-crash-cut",
        &STRANGER_CRASH_STEPS,
        &STRANGER_CRASH_WITNESSES,
        RESTART_HISTORY,
        Expect::Pass,
    ),
    1,
));

const STRANGER_CUT_STEPS: [Step; 13] = joined(
    [
        step("arm", always, arm_sealed),
        step("start-pass", always, start_pass),
        step("publish-pass", pass_ready, publish_pass),
        step("halt", always, halt),
        step("start-pass-2", always, start_second),
        step("cut-unit", pass_ready, cut_unit),
        step("close-owner", always, close_first),
        step("relaunch", relaunchable, relaunch_warm),
        step("look-up", look_ready, look_up),
        step("judge-warm", always, judge_warm),
    ],
    STRANGER_READ,
);

const STRANGER_CUT_WITNESSES: &[&str] = &[
    SEALED,
    ADMITTED,
    PASS_STARTED,
    PASS_PUBLISHED,
    SECOND_STARTED,
    OTHER_SLOT,
    NAMED,
    ONLY_WAITING,
    DROPPED,
    HONEST,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
    STRANGER_MISSING,
];

/// The restart run behind a power cut on the sealed layout: the cut catches
/// the first unit write of a second capture pass, and the successor loads
/// the first pass's checkpoint, which holds key 1. The tenure takes no
/// INVALIDATE of key 1, unlike the `pc1` histories', since a successor that
/// omits key 1 holds no entry on the stranger key's fingerprint. A cut may
/// leave the caught block whole, which [`cut_was_torn`] tells.
pub(in super::super) static STRANGER_BEHIND_POWER_CUT: History = sealed(
    "collision-behind-power-cut",
    &STRANGER_CUT_STEPS,
    STRANGER_CUT_WITNESSES,
    Expect::Pass,
);

/// [`relaunchable`], once the owner's close found every command returned.
fn close_completed(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    let returned = Some(QuiesceProgress::Quiesced(Quiesced::AllReturned));
    relaunchable(world, now) && world.scene.owner.quiesce() == returned
}

const STRANGER_SEALED_STEPS: [Step; 10] = replaced(
    replaced(STRANGER_STEPS, "arm", step("arm", always, arm_sealed)),
    "relaunch",
    step("relaunch", close_completed, relaunch_warm),
);

const STRANGER_SEALED_WITNESSES: [&str; STRANGER_WITNESSES.len() + 1] =
    marked(STRANGER_WITNESSES, SEALED);

/// The restart run behind an orderly close on the sealed layout. Its
/// relaunch waits until the owner's close found every command returned, so a
/// close that never completes keeps the run from its end.
pub(in super::super) static STRANGER_BEHIND_SEALED_CLOSE: History = sealed(
    "collision-behind-sealed-close",
    &STRANGER_SEALED_STEPS,
    &STRANGER_SEALED_WITNESSES,
    Expect::Pass,
);

const WL1_ATTEMPTED: [Step; 18] = joined(
    [
        step("arm", always, arm_warm),
        step("fill-2", always, fill_2),
        step("publish-2", fill_written, publish_2),
        step("start-pass", always, start_pass),
        step("publish-pass", pass_ready, publish_pass),
        step("open-suffix", always, open_tenure_suffix),
        step("fill-3", always, fill_3),
        step("publish-3", fill_written, publish_3),
        step("suffix-landed", suffix_landed, mark_landed),
        step("close-storage", always, close_storage),
        step("drain-closed", always, drain_closed),
        step("attempt-pass", always, attempt_pass),
        step("publish-attempt", pass_ready, publish_attempted),
    ],
    RELAUNCHED_STEPS,
);

const WL1_KEPT: [Step; 18] = replaced(
    replaced(
        WL1_ATTEMPTED,
        "attempt-pass",
        step("no-pass", always, removed_step),
    ),
    "publish-attempt",
    step("no-publish", always, removed_step),
);

const WL1_UNMARKED: [Step; 18] = replaced(
    replaced(
        WL1_ATTEMPTED,
        "attempt-pass",
        step("start-unmarked", always, start_unmarked),
    ),
    "publish-attempt",
    step("publish-unmarked", pass_ready, publish_unmarked),
);

const WL1_KEPT_UNRESTORED: [Step; 18] = replaced(
    WL1_KEPT,
    "judge-warm",
    step("judge-withheld", always, judge_withheld_3),
);

const WL2_LOST: [Step; 12] = joined(
    [
        step("arm", always, arm_warm),
        step("start-pass", always, start_pass),
        step("fill-2", always, fill_2),
        step("publish-2", fill_written, publish_2),
        step("publish-pass", pass_ready, publish_raced),
        step("open-suffix", always, open_tenure_suffix),
        step("suffix-landed", suffix_landed, mark_landed),
    ],
    RELAUNCHED_STEPS,
);

const WL2_UNMARKED: [Step; 12] = replaced(
    replaced(
        WL2_LOST,
        "publish-2",
        step("publish-2-unmarked", fill_written, publish_2_unmarked),
    ),
    "publish-pass",
    step("publish-unjoined", pass_ready, publish_unjoined),
);

const WL2_KEPT: [Step; 12] = joined(
    [
        step("arm", always, arm_warm),
        step("fill-2", always, fill_2),
        step("publish-2", fill_written, publish_2),
        step("start-pass", always, start_pass),
        step("publish-pass", pass_ready, publish_pass),
        step("open-suffix", always, open_tenure_suffix),
        step("suffix-landed", suffix_landed, mark_landed),
    ],
    RELAUNCHED_STEPS,
);

const WL2_KEPT_UNRESTORED: [Step; 12] = replaced(
    WL2_KEPT,
    "judge-warm",
    step("judge-withheld", always, judge_withheld),
);

const WL6_REFUSED: [Step; 14] = [
    step("arm", always, arm_warm),
    step("fill-2", always, fill_2),
    step("publish-2", fill_written, publish_2),
    step("start-pass", always, start_pass),
    step("publish-pass", pass_ready, publish_pass),
    step("open-suffix", always, open_tenure_suffix),
    step("suffix-landed", suffix_landed, mark_landed),
    step("close-owner", always, close_first),
    step("probe-next-generation", relaunchable, probe_next_generation),
    step("judge-next-generation", always, judge_probe),
    step("relaunch", relaunchable, relaunch_warm),
    step("look-up", look_ready, look_up),
    step("judge-warm", always, judge_warm),
    JUDGE,
];

const WL6_SAME: [Step; 14] = replaced(
    replaced(
        WL6_REFUSED,
        "probe-next-generation",
        step("probe-same-generation", relaunchable, probe_same_generation),
    ),
    "judge-next-generation",
    step("judge-same-generation", always, judge_probe),
);

const WL6_HANDED: [Step; 14] = replaced(
    WL6_REFUSED,
    "judge-next-generation",
    step("judge-handed-restore", always, judge_handed),
);

static WL7_OMITTED: [Step; 15] = [
    step("arm", always, arm_warm),
    step("fence-pages", always, fence_pages),
    step("fill-2", always, fill_2),
    step("publish-2", fill_written, publish_2),
    step("start-pass", always, start_pass),
    step("publish-pass", pass_ready, publish_pass),
    step("open-suffix", always, open_tenure_suffix),
    step("suffix-landed", suffix_landed, mark_landed),
    step("halt", always, halt),
    step("invalidate-2", always, invalidate_2),
    step("stop-proven", stop_ready, stop_proven),
    step("relaunch-offered", relaunchable, relaunch_offered),
    step("look-up", look_ready, look_up),
    step("judge-covered", always, judge_covered),
    JUDGE,
];

const WL7_RESTORED: [Step; 15] = replaced(
    WL7_OMITTED,
    "judge-covered",
    step("judge-covered-restored", always, judge_covered_restored),
);

const WL3_CAPPED: [Step; 16] = replaced(
    joined(
        [
            step("arm", always, arm_capped),
            step("fill-2", always, fill_2),
            step("publish-2", fill_written, publish_2),
            step("fill-3", always, fill_3),
            step("publish-3", fill_written, publish_3),
            step("start-pass", always, start_pass),
            step("publish-pass", pass_ready, publish_pass),
            step("open-suffix", always, open_tenure_suffix),
            step("fill-4", always, fill_4),
            step("attempt-4", fill_written, attempt_past_cap),
            step("suffix-landed", suffix_landed, mark_landed),
        ],
        RELAUNCHED_STEPS,
    ),
    "relaunch",
    step("relaunch-capped", relaunchable, relaunch_capped),
);

const WL3_WIDE: [Step; 16] = replaced(WL3_CAPPED, "arm", step("arm-wide", always, arm_wide));

const WL4_KEPT: [Step; 10] = [
    step("arm", always, arm_warm),
    step("fill-2", always, fill_2),
    step("publish-2", fill_written, publish_2),
    step("start-pass", always, start_pass),
    step("publish-pass", pass_ready, publish_pass),
    step("close-owner", always, close_first),
    step("relaunch-expired", relaunchable, relaunch_through_expired),
    step("look-up", look_ready, look_up),
    step("judge-served", always, judge_served),
    JUDGE,
];

const WL4_PAST: [Step; 10] = replaced(
    replaced(
        WL4_KEPT,
        "relaunch-expired",
        step("relaunch-past", relaunchable, relaunch_through_past),
    ),
    "judge-served",
    step("judge-rewritten", always, judge_rewritten),
);

const WL4_PAST_WAITED: [Step; 10] = replaced(
    WL4_PAST,
    "look-up",
    step("look-up-emptied", look_ready_emptied, look_up_emptied),
);

const WL5_IN_ORDER: [Step; 15] = joined(
    [
        step("arm", always, arm_warm),
        step("fence-pages", always, fence_pages),
        step("invalidate-acked", always, invalidate_acked),
        step("hold-burst", always, hold_burst),
        step("fill-2", always, fill_between),
        step("publish-2", fill_written, publish_2),
        step("keep-order", always, removed_step),
        step("write-pages", always, write_pages),
        step("start-pass", always, start_pass),
        step("publish-pass", pass_ready, publish_pass),
    ],
    RELAUNCHED_STEPS,
);

const WL5_REVERSED: [Step; 15] = replaced(
    replaced(
        WL5_IN_ORDER,
        "keep-order",
        step("reverse-held", always, reverse_held),
    ),
    "judge-warm",
    step("judge-reversed", always, judge_reversed),
);

const WL1_ATTEMPTED_WITNESSES: &[&str] = &[
    ADMITTED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    KEY_3,
    SUFFIX_LANDED,
    AFTER_DRAIN,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
];

const WL1_UNMARKED_WITNESSES: &[&str] = &[
    ADMITTED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    KEY_3,
    SUFFIX_LANDED,
    UNMARKED_STARTED,
    UNMARKED_PUBLISHED,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
];

const WL1_KEPT_WITNESSES: &[&str] = &[
    ADMITTED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    KEY_3,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
];

const WL2_LOST_WITNESSES: &[&str] = &[
    ADMITTED,
    PASS_STARTED,
    KEY_2,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
];

const WL2_UNMARKED_WITNESSES: &[&str] = &[
    ADMITTED,
    PASS_STARTED,
    KEY_2,
    JOIN_UNMARKED,
    RACED_PUBLISHED,
    SUFFIX_OPENED,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
];

const WL2_KEPT_WITNESSES: &[&str] = &[
    ADMITTED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
];

const WL3_CAPPED_WITNESSES: &[&str] = &[
    ADMITTED,
    KEY_2,
    KEY_3,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    PAST_CAP_REFUSED,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
];

const WL3_WIDE_WITNESSES: &[&str] = &[
    ADMITTED,
    KEY_2,
    KEY_3,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    PAST_CAP_ACKED,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    PROBED,
    KEPT,
];

const WL4_WITNESSES: &[&str] = &[
    ADMITTED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    OWNER_CLOSED,
    FIRST_OPEN,
    UNSERVED,
    READ_EXPIRED,
    FILL_WRITTEN,
    FILL_REFUSED,
    UNIT_HELD,
    UNIT_KEPT,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
];

/// The marks the stepped-clock control's run holds when its plant formed
/// and its judgment found no violation.
const WL4_PAST_WITNESSES: &[&str] = &[
    ADMITTED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    OWNER_CLOSED,
    FIRST_OPEN,
    UNSERVED,
    FILL_WRITTEN,
    FILL_REFUSED,
    UNIT_REWRITTEN,
    RELAUNCHED,
    LOADED_OPEN,
    RESTORED_OVER,
    LOOKED_UP,
    READ_REWRITTEN,
    KEPT,
];

const WL5_WITNESSES: &[&str] = &[
    ADMITTED,
    PAGES_FENCED,
    FOUR_ACKED,
    BURST_HELD,
    HELD_ADMITS,
    KEY_2,
    ALL_ACKED,
    WRITTEN_ADMITS,
    PASS_STARTED,
    PASS_PUBLISHED,
    OWNER_CLOSED,
    SUCCESSOR_FENCED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
];

/// The marks the reversed control's run holds when its judgment found no
/// violation.
const WL5_REVERSED_WITNESSES: &[&str] = &[
    ADMITTED,
    PAGES_FENCED,
    FOUR_ACKED,
    BURST_HELD,
    HELD_ADMITS,
    KEY_2,
    REVERSED,
    ALL_ACKED,
    WRITTEN_COVERS,
    PASS_STARTED,
    PASS_PUBLISHED,
    OWNER_CLOSED,
    SUCCESSOR_FENCED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    KEY_2_ALONE,
    KEPT,
];

/// The marks the reversed control's run holds before its judgment.
const REVERSED_PREMISE: &[&str] = &[REVERSED, WRITTEN_COVERS, LOADED_OPEN, KEY_2_ALONE];

const WL6_REFUSED_WITNESSES: &[&str] = &[
    ADMITTED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    NEXT_GENERATION,
    PROBED,
    STALE_REFUSED,
    PROBE_JUDGED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
];

const WL6_SAME_WITNESSES: &[&str] = &[
    ADMITTED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    SAME_GENERATION,
    PROBED,
    PROBE_OPEN,
    PROBE_JUDGED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    ALL_SERVED,
    KEPT,
];

/// The marks the control's run holds before its judgment on either
/// outcome of the probe's load.
const NEXT_PREMISE: &[&str] = &[NEXT_GENERATION, PROBED];

const WL7_WITNESSES: &[&str] = &[
    ADMITTED,
    PAGES_FENCED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    SUFFIX_LANDED,
    KEY_2_INVALIDATED,
    REMOVAL_NAMED,
    BLOCK_UNWRITTEN,
    UNCOVERED_OPEN,
    KEY_2_LIVE,
    SUCCESSOR_FENCED,
    RELAUNCHED,
    LOADED_OPEN,
    KEY_2_COVERED,
    LOOKED_UP,
    KEY_2_OMITTED,
    KEY_2_MISSING,
    UNCOVERED_KEPT,
    COVERED_UNSERVED,
];

/// The marks the control's run holds before its judgment's verdict.
const RESTORED_PREMISE: &[&str] = &[
    KEY_2_INVALIDATED,
    REMOVAL_NAMED,
    BLOCK_UNWRITTEN,
    KEY_2_LIVE,
    LOADED_OPEN,
    KEY_2_COVERED,
    KEY_2_OMITTED,
    KEY_2_MISSING,
];

const RESTART_HISTORY: &[Obligation] = &[Obligation::Restart, Obligation::History];

/// The marks the stepped-clock control's run holds once its relaunch step
/// ended, before its judgment.
const REWRITTEN_PREMISE: &[&str] = &[
    FIRST_OPEN,
    FILL_REFUSED,
    UNIT_REWRITTEN,
    LOADED_OPEN,
    RESTORED_OVER,
    READ_REWRITTEN,
];

const RESTORED_PREMISE_WAITED: &[&str] = &[
    FIRST_OPEN,
    FILL_REFUSED,
    UNIT_REWRITTEN,
    LOADED_OPEN,
    RESTORED_OVER,
];

const BYTES: &[Obligation] = &[Obligation::Bytes];

/// The marks the planted tenure's run holds before its judgment: the tenure
/// acknowledged the fill past the cap and the probe's load refused
/// `Entries`.
const PAST_CAP_PREMISE: &[&str] = &[PAST_CAP_ACKED, ENTRIES_REFUSED];

/// The marks each control's run holds before its withheld judgment.
const UNRESTORED_PREMISE: &[&str] = &[LOADED_OPEN, ALL_SERVED];

/// The premise of `wl1-drain-unmarked-pass-lost`: the pass started with the drain's mark cleared and published,
/// and the loss mark of each published key.
const UNMARKED_PREMISE: &[&str] = &[
    UNMARKED_STARTED,
    UNMARKED_PUBLISHED,
    UNRESTORED[0],
    UNRESTORED[1],
    UNRESTORED[2],
];

/// The premise of `wl2-join-unmarked-fill-lost`: the fill's mark on the pass was cleared, that pass published, and
/// the loss mark of key 2, which its script fills while the pass is in flight.
const UNJOINED_PREMISE: &[&str] = &[JOIN_UNMARKED, RACED_PUBLISHED, UNRESTORED[1]];

const JUDGED: &[Obligation] = &[Obligation::Restart];

const LOST_ON_HOST_LOSS: Expect = Expect::Violation(Obligation::Restart, LOST);

const fn warm_load(
    name: &'static str,
    script: &'static [Step],
    witnesses: &'static [&'static str],
    expect: Expect,
) -> History {
    warm(relaunching(
        history(name, script, witnesses, JUDGED, expect),
        1,
    ))
}

pub(super) const WARM_LOADS: [History; 20] = [
    warm_load(
        "wl1-closed-pass-lost",
        &WL1_ATTEMPTED,
        WL1_ATTEMPTED_WITNESSES,
        Expect::Pass,
    ),
    control(
        warm_load(
            "wl1-drain-unmarked-pass-lost",
            &WL1_UNMARKED,
            WL1_UNMARKED_WITNESSES,
            LOST_ON_HOST_LOSS,
        ),
        UNMARKED_PREMISE,
    ),
    warm_load(
        "wl1-closed-without-pass",
        &WL1_KEPT,
        WL1_KEPT_WITNESSES,
        Expect::Pass,
    ),
    control(
        warm_load(
            "wl1-without-pass-judged-unrestored",
            &WL1_KEPT_UNRESTORED,
            WL1_KEPT_WITNESSES,
            LOST_ON_HOST_LOSS,
        ),
        UNRESTORED_PREMISE,
    ),
    warm_load(
        "wl2-fill-in-pass-lost",
        &WL2_LOST,
        WL2_LOST_WITNESSES,
        Expect::Pass,
    ),
    control(
        warm_load(
            "wl2-join-unmarked-fill-lost",
            &WL2_UNMARKED,
            WL2_UNMARKED_WITNESSES,
            LOST_ON_HOST_LOSS,
        ),
        UNJOINED_PREMISE,
    ),
    warm_load(
        "wl2-fill-before-pass",
        &WL2_KEPT,
        WL2_KEPT_WITNESSES,
        Expect::Pass,
    ),
    control(
        warm_load(
            "wl2-before-pass-judged-unrestored",
            &WL2_KEPT_UNRESTORED,
            WL2_KEPT_WITNESSES,
            LOST_ON_HOST_LOSS,
        ),
        UNRESTORED_PREMISE,
    ),
    warm_load(
        "wl3-fill-past-cap-refused",
        &WL3_CAPPED,
        WL3_CAPPED_WITNESSES,
        Expect::Pass,
    ),
    control(
        warm_load(
            "wl3-wide-tenure-loaded-capped",
            &WL3_WIDE,
            WL3_WIDE_WITNESSES,
            LOST_ON_HOST_LOSS,
        ),
        PAST_CAP_PREMISE,
    ),
    warm_load(
        "wl4-expired-then-alive-served",
        &WL4_KEPT,
        WL4_WITNESSES,
        Expect::Pass,
    ),
    control(
        warm_load(
            "wl4-clock-stepped-back-unserved",
            &WL4_PAST,
            WL4_PAST_WITNESSES,
            Expect::Violation(Obligation::Restart, NEVER_SERVED),
        ),
        REWRITTEN_PREMISE,
    ),
    control(
        warm(relaunching(
            history(
                "wl4-clock-stepped-back-look-up-waited",
                &WL4_PAST_WAITED,
                RESTORED_PREMISE_WAITED,
                BYTES,
                Expect::Violation(Obligation::Bytes, UNCHECKED_RECORD),
            ),
            1,
        )),
        RESTORED_PREMISE_WAITED,
    ),
    warm_load(
        "wl5-burst-held-in-order-served",
        &WL5_IN_ORDER,
        WL5_WITNESSES,
        Expect::Pass,
    ),
    control(
        warm_load(
            "wl5-burst-reversed-lost",
            &WL5_REVERSED,
            WL5_REVERSED_WITNESSES,
            LOST_ON_HOST_LOSS,
        ),
        REVERSED_PREMISE,
    ),
    warm(relaunching(
        history(
            "wl6-next-generation-load-refused",
            &WL6_REFUSED,
            WL6_REFUSED_WITNESSES,
            RESTART_HISTORY,
            Expect::Pass,
        ),
        1,
    )),
    warm_load(
        "wl6-same-generation-probe-restored",
        &WL6_SAME,
        WL6_SAME_WITNESSES,
        Expect::Pass,
    ),
    control(
        warm(relaunching(
            history(
                "wl6-next-generation-judged-restored",
                &WL6_HANDED,
                WL6_REFUSED_WITNESSES,
                RESTART_HISTORY,
                Expect::Violation(Obligation::History, UNNAMED),
            ),
            1,
        )),
        NEXT_PREMISE,
    ),
    warm(relaunching(
        history(
            "wl7-covered-live-entry-omitted",
            &WL7_OMITTED,
            WL7_WITNESSES,
            RESTART_HISTORY,
            Expect::Pass,
        ),
        1,
    )),
    control(
        warm(relaunching(
            history(
                "wl7-covered-live-entry-judged-restored",
                &WL7_RESTORED,
                WL7_WITNESSES,
                RESTART_HISTORY,
                Expect::Violation(Obligation::History, COVERED_RESTORE),
            ),
            1,
        )),
        RESTORED_PREMISE,
    ),
];

/// The profile `warm-covered-entry`: `wl7-covered-live-entry-omitted` under
/// a name of the catalog's class `live`, so a sweep draws its roots. It
/// stands outside [`WARM_LOADS`] and `every`.
static COVERED_ENTRY: History = warm(relaunching(
    history(
        "warm-covered-entry",
        &WL7_OMITTED,
        WL7_WITNESSES,
        RESTART_HISTORY,
        Expect::Pass,
    ),
    1,
));

/// The scenario of the profile `warm-covered-entry` under `root`.
pub(in super::super) fn covered_entry(root: u64) -> super::super::bundle::Scenario {
    scenario_of(&COVERED_ENTRY, root)
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::oracle::Obligation;
    use crate::sim::trace::{Infrastructure, Loaded, Outcome, Terminal, load};

    use super::super::super::bundle::{admit, run_settled};
    use super::super::super::relation::Settled;
    use super::super::super::replay::{Refused, Replayed, manifest_of, replay};
    use super::super::super::{LIMITS, completed_step, mixed_run, sites_for, ticks};
    use super::super::tests::{ends_as_it_declares, first_failure, manifest, refuse_next};
    use super::super::{Failure, History, JUDGE, Mixed, Step, always, fill_written, named, step};
    use super::{
        ADMITTED, COVERED_ENTRY, Expect, FILL_SUBMITTED, KEY_2, LOST, NEVER_SERVED, SUCCESSOR_TICK,
        UNCHECKED_RECORD, UNNAMED, WARM_LOADS, arm_warm, fill_2, pairs, publish_2, warm_load,
    };

    thread_local! {
        /// The control of the device that [`relaunch_keeping`] kept from the tenure between two incarnations, in the returning step and in the unwinding one, with the count of events the device had logged by then.
        static TENURE: std::cell::RefCell<Option<(crate::storage::owner_fixture::SimControl, u64)>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Relaunches the closed owner warm behind a tenure with no owner, as
    /// `relaunch_through_expired` does, whose body leaves a fill's write
    /// pending at the tenure's device, free to run, keeps the device's
    /// control in [`TENURE`] and, with `unwinds`, panics. The tenure's
    /// device stands over the arena `loaded_over` owns, which that call
    /// unmaps as it returns or unwinds; the unwind is caught as it leaves
    /// `loaded_over`, so the relaunch goes on behind it.
    fn relaunch_keeping(world: &mut Mixed<'_, '_, '_>, now: u64, unwinds: bool) -> u64 {
        use crate::storage::device::sim::Stage;
        use crate::storage::owner_fixture::{reserve, writes_logged_from};
        use crate::storage::volume_fixture::receive_all;

        use super::{
            DEADLINE_READ, LOADED_OPEN, RELAUNCHED, SECOND_I64, SECOND_NS, UNRECORDED, bumped,
            load_clock, loaded_over, premised, warm_state,
        };

        let first = load_clock(
            world,
            -(6 * SECOND_I64 / 10),
            100 * SECOND_NS + SECOND_NS / 10,
        );
        let second = load_clock(world, -(5 * SECOND_I64 / 10), SUCCESSOR_TICK);
        let (Some(first), Some(second)) = (first, second) else {
            return premised(world, false, DEADLINE_READ);
        };
        let (Some(tenure), Some(successor)) = (bumped(world), bumped(world)) else {
            return premised(world, false, RELAUNCHED);
        };
        let layout = warm_state(world).layout;
        let named = (&successor.0, layout, successor.1);
        let (loaded, ()) = world.relaunch_warm_after(now, (named, second), None, |media| {
            let named = (&tenure.0, layout, tenure.1);
            let load = || {
                loaded_over(
                    media,
                    named,
                    (Some(first), None),
                    None,
                    |storage, device| {
                        let mut fill =
                            reserve(storage, &super::key(3), 0, UNRECORDED.len()).expect("a fill");
                        let from = device.control.logged();
                        receive_all(
                            &mut fill,
                            &mut device.volume,
                            &device.control,
                            &UNRECORDED,
                            4096,
                        );
                        let writes = writes_logged_from(&device.control, from);
                        let ready = device.control.ready(Stage::Execute);
                        assert!(
                            !writes.is_empty() && writes.iter().all(|write| ready.contains(write)),
                            "the fill's write is pending at the tenure's device and free to run"
                        );
                        let kept = (device.control.clone(), device.control.logged());
                        TENURE.with(|cell| *cell.borrow_mut() = Some(kept));
                        assert!(
                            !unwinds,
                            "a tenure body that unwinds with a write pending at its device"
                        );
                    },
                )
            };
            let ran = crate::sim::unwind::caught(load);
            assert_eq!(ran.is_err(), unwinds, "the tenure's body unwound: {ran:?}");
        });
        premised(
            world,
            loaded == crate::storage::MetadataOutcome::Open,
            LOADED_OPEN,
        )
    }

    fn relaunch_keeping_the_tenures_control(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_keeping(world, now, false)
    }

    fn relaunch_keeping_an_unwound_tenures_control(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        relaunch_keeping(world, now, true)
    }

    /// The control of the device of a tenure between two incarnations,
    /// kept past `loaded_over`, holds no pending command, whether the
    /// tenure's body returned or unwound. `loaded_over` owns the arena the
    /// tenure's device attaches over and unmaps it as it ends, ahead of the
    /// next incarnation's attach: its own controls drop the device's
    /// pending write first, running none. Each run records no first failure
    /// and ends as a pass that counts, each required check fired, as its
    /// history declares, so the control is read behind a relaunch that went
    /// through and a script that ran to its end.
    #[test]
    fn a_tenures_control_kept_past_its_load_holds_no_pending_command() {
        use super::super::super::super::put_tests::dropped_unrun;
        use super::super::tests::ended;
        use super::{close_first, pass_ready, publish_pass, relaunchable, start_pass};

        const fn keeping(relaunch: Step) -> [Step; 8] {
            [
                step("arm", always, arm_warm),
                step("fill-2", always, fill_2),
                step("publish-2", fill_written, publish_2),
                step("start-pass", always, start_pass),
                step("publish-pass", pass_ready, publish_pass),
                step("close-owner", always, close_first),
                relaunch,
                JUDGE,
            ]
        }
        const RETURNING: [Step; 8] = keeping(step(
            "relaunch-keeping",
            relaunchable,
            relaunch_keeping_the_tenures_control,
        ));
        const UNWINDING: [Step; 8] = keeping(step(
            "relaunch-unwound",
            relaunchable,
            relaunch_keeping_an_unwound_tenures_control,
        ));
        static RETURNS: History = warm_load(
            "wl4-tenure-control-kept",
            &RETURNING,
            &[ADMITTED, KEY_2],
            Expect::Pass,
        );
        static UNWINDS: History = warm_load(
            "wl4-unwound-tenure-control-kept",
            &UNWINDING,
            &[ADMITTED, KEY_2],
            Expect::Pass,
        );
        for history in [&RETURNS, &UNWINDS] {
            TENURE.with(|cell| cell.borrow_mut().take());
            let (terminal, first) = ended(history, ROOTS[0]);
            assert_eq!(first, None, "{}: {terminal:?}", history.name);
            assert!(terminal.counts(), "{}: {terminal:?}", history.name);
            let kept = TENURE.with(|cell| cell.borrow_mut().take());
            let kept = kept.expect("the tenure's load ended Open and its body kept the control");
            dropped_unrun(&kept);
        }
    }

    /// The roots the seeded tests pin.
    const ROOTS: [u64; 3] = [1, 2, 4_302_617_955_180_736_441];

    /// The long-run case prints `wl6` histories in array order.
    const NEXT_GENERATION_LOADS: [&str; 3] = [
        "wl6-next-generation-load-refused",
        "wl6-same-generation-probe-restored",
        "wl6-next-generation-judged-restored",
    ];

    /// Runs each `wl6` history under each pinned root through `fault`. For
    /// each run that ends as declared, `line` receives
    /// `warm-loads: wl6: root R: NAME ended as declared`, in root order.
    /// When every run ends as declared, `line` receives
    /// `warm-loads: wl6: 3 histories on 3 roots, each as declared`.
    ///
    /// # Errors
    ///
    /// The error contains one diagnostic per unlisted history and root pair
    /// or failing run.
    pub(crate) fn next_generation_loads(line: impl FnMut(String)) -> Result<(), String> {
        reported(fault, line)
    }

    fn reported(
        fault: impl Fn(&History, u64) -> Option<String>,
        mut line: impl FnMut(String),
    ) -> Result<(), String> {
        let mut failed = Vec::new();
        for root in ROOTS {
            for name in NEXT_GENERATION_LOADS {
                let run = format!("warm-loads: wl6: root {root}: {name}");
                let listed = WARM_LOADS.iter().find(|history| history.name == name);
                let judged = |history| crate::sim::unwind::caught(|| fault(history, root));
                match listed.map(judged) {
                    None => failed.push(format!("{run} is not listed")),
                    Some(Ok(None)) => line(format!("{run} ended as declared")),
                    Some(Ok(Some(fault))) => failed.push(format!("{run} {fault}")),
                    Some(Err(panic)) => failed.push(format!("{run} panicked at {panic}")),
                }
            }
        }
        if !failed.is_empty() {
            return Err(failed.join("\n"));
        }
        line(format!(
            "warm-loads: wl6: {} histories on {} roots, each as declared",
            NEXT_GENERATION_LOADS.len(),
            ROOTS.len()
        ));
        Ok(())
    }

    fn ran_settled(name: &str, root: u64) -> (Option<Settled>, Loaded, Vec<u8>) {
        let mut manifest = manifest(name);
        manifest.root = root;
        let admitted = admit(&manifest).expect("admitted");
        let chooser = admitted.recorder();
        let (closed, .., settled) = run_settled(admitted, Vec::new(), chooser, ());
        let bytes = closed.sink;
        let loaded = load(&bytes, manifest.capacity().records()).expect("a loadable bundle");
        (settled, loaded, bytes)
    }

    fn ran(name: &str, root: u64) -> (Option<Failure>, Loaded, Vec<u8>) {
        let (settled, loaded, bytes) = ran_settled(name, root);
        (settled.and_then(|settled| settled.first), loaded, bytes)
    }

    fn fault(history: &History, root: u64) -> Option<String> {
        let (first, loaded, bytes) = ran(history.name, root);
        let replayed = || replay(&bytes).map(|replayed| replayed.0);
        departure((history, root), first, &loaded, replayed)
    }

    fn departure(
        (history, root): (&History, u64),
        first: Option<Failure>,
        loaded: &Loaded,
        replayed: impl FnOnce() -> Result<Replayed, Refused>,
    ) -> Option<String> {
        match manifest_of(loaded) {
            Ok(recorded) if recorded.profile == history.name && recorded.root == root => {}
            Ok(recorded) => {
                let (profile, root) = (recorded.profile, recorded.root);
                return Some(format!("recorded the profile {profile} under root {root}"));
            }
            Err(unread) => return Some(format!("recorded a manifest that reads as {unread:?}")),
        }
        let ended = |first: &Option<Failure>| match first {
            Some(Failure::Violation(obligation, rule)) => {
                format!("in a violation of {obligation:?} by the rule \"{rule}\"")
            }
            Some(Failure::Unsuccessful(witness)) => {
                format!("unsuccessful under \"{witness}\"")
            }
            other => format!("with the first failure {other:?}"),
        };
        if !matches!(loaded.terminal, Terminal::Complete { .. }) {
            let terminal = format!("recorded the terminal {:?}", loaded.terminal);
            return Some(match first {
                None => terminal,
                Some(_) => format!("{terminal} and ended {}", ended(&first)),
            });
        }
        if first != history.expect.failure() {
            let ended = ended(&first);
            return Some(format!("ended {ended}, declared {:?}", history.expect));
        }
        if let Err(ending) = history.ends_as_declared(loaded) {
            return Some(format!("recorded a bundle that {ending}"));
        }
        if history.expect == Expect::Pass && !loaded.terminal.counts() {
            let terminal = loaded.terminal;
            return Some(format!(
                "recorded a pass without its required checks: {terminal:?}"
            ));
        }
        match replayed() {
            Ok(Replayed::Reproduced) => None,
            other => Some(format!("replayed as {other:?}")),
        }
    }

    fn listed(name: &str) -> History {
        let listed = WARM_LOADS.into_iter().find(|history| history.name == name);
        listed.expect("a listed history")
    }

    #[test]
    fn a_run_that_ends_other_than_declared_is_reported_with_its_rule() {
        let passing = History {
            expect: Expect::Pass,
            ..listed(NEXT_GENERATION_LOADS[2])
        };
        let reported = fault(&passing, ROOTS[0]).expect("a fault");
        let rule = format!("in a violation of History by the rule \"{UNNAMED}\"");
        assert!(reported.contains(&rule), "{reported}");
        assert!(reported.ends_with("declared Pass"), "{reported}");
    }

    #[test]
    fn each_departure_of_a_recorded_run_from_its_declaration_is_reported() {
        let case = listed(NEXT_GENERATION_LOADS[0]);
        let (first, loaded, bytes) = ran(case.name, ROOTS[0]);
        assert_eq!(first, None);
        let reproduced = || Ok(Replayed::Reproduced);
        let replayed = || replay(&bytes).map(|replayed| replayed.0);
        let case = (&case, ROOTS[0]);
        assert_eq!(departure(case, None, &loaded, replayed), None);
        let Terminal::Complete {
            fired, required, ..
        } = loaded.terminal
        else {
            panic!("{:?}", loaded.terminal);
        };
        let truncated = Loaded {
            terminal: Terminal::Infrastructure(Infrastructure::Truncated),
            ..loaded.clone()
        };
        let stalled = Loaded {
            terminal: Terminal::Complete {
                outcome: Outcome::Inconclusive,
                fired,
                required,
            },
            ..loaded.clone()
        };
        assert_ne!(required, 0);
        let unfired = Loaded {
            terminal: Terminal::Complete {
                outcome: Outcome::Pass,
                fired: 0,
                required,
            },
            ..loaded.clone()
        };
        let diverged = || {
            Ok(Replayed::Diverged {
                at: Some(1),
                reason: String::from("another record"),
            })
        };
        let refused = || Err(Refused::Input(String::from("no manifest")));
        let ruled = Some(Failure::Violation(Obligation::History, rule!(UNNAMED)));
        let truncated_rule = format!(
            "recorded the terminal Infrastructure(Truncated) and ended in a violation of History by \
             the rule \"{UNNAMED}\""
        );
        let reported = [
            (
                departure(case, None, &truncated, reproduced),
                "recorded the terminal Infrastructure(Truncated)",
            ),
            (
                departure(case, ruled, &truncated, reproduced),
                truncated_rule.as_str(),
            ),
            (
                departure(case, None, &stalled, reproduced),
                "recorded a bundle that ",
            ),
            (
                departure(case, None, &unfired, reproduced),
                "recorded a pass without its required checks: Complete { outcome: Pass, fired: 0, ",
            ),
            (
                departure(case, None, &loaded, diverged),
                "replayed as Ok(Diverged",
            ),
            (
                departure(case, None, &loaded, refused),
                "replayed as Err(Input",
            ),
        ];
        for (departure, start) in reported {
            let departure = departure.expect(start);
            assert!(departure.starts_with(start), "{departure}");
        }
    }

    #[test]
    fn the_probe_premise_holds_the_reader_to_its_generation_and_an_activated_epoch() {
        let written = (1 << 32) | 4;
        let readers = [
            ((2 << 32) | 6, true, true),
            ((2 << 32) | 4, true, true),
            ((1 << 32) | 6, true, false),
            ((3 << 32) | 6, true, false),
            ((2 << 32) | 2, true, false),
            ((2 << 32) | 5, true, false),
            ((1 << 32) | 6, false, true),
            ((2 << 32) | 6, false, false),
        ];
        for (reader, next, paired) in readers {
            assert_eq!(pairs(reader, written, next), paired, "{reader:#x} {next}");
        }
        assert!(!pairs(2 << 32, 1 << 32, true), "a zero epoch");
    }

    /// A failed observation of a key's slot is not read as the key's absence. A live storage that holds no slot of
    /// the key gives `None`. Once the storage is drained, the same observation fails, and that call alone may.
    #[test]
    fn an_observation_of_a_drained_storage_fails_and_shows_no_key_absent() {
        use super::resident_unit;
        use crate::storage::{Finalization, WorkBudget};
        let mut storage = crate::storage::owner_fixture::storage(8);
        assert_eq!(resident_unit(&storage, 1), None, "a live storage");
        let drained = storage.finalize(&mut WorkBudget::new(1 << 16));
        assert_eq!(drained, Ok(Finalization::Drained), "the drain");
        let observed = crate::sim::unwind::caught(|| resident_unit(&storage, 1));
        let failed = observed.expect_err("the observation of a drained storage");
        let unrouted = "premise: a live index routes the key";
        assert!(failed.ends_with(unrouted), "{failed}");
    }

    #[test]
    fn a_run_recorded_under_another_root_or_profile_is_reported() {
        let case = listed(NEXT_GENERATION_LOADS[0]);
        let (first, loaded, _) = ran(case.name, ROOTS[1]);
        assert_eq!(first, None);
        let reproduced = || Ok(Replayed::Reproduced);
        let recorded = (&case, ROOTS[1]);
        assert_eq!(departure(recorded, None, &loaded, reproduced), None);
        let named = "recorded the profile wl6-next-generation-load-refused under root 2";
        let rooted = departure((&case, ROOTS[0]), None, &loaded, reproduced);
        assert_eq!(rooted.as_deref(), Some(named));
        let sibling = listed(NEXT_GENERATION_LOADS[1]);
        let profiled = departure((&sibling, ROOTS[1]), None, &loaded, reproduced);
        assert_eq!(profiled.as_deref(), Some(named));
        let unnamed = Loaded {
            fields: Vec::new(),
            ..loaded
        };
        let unread = departure(recorded, None, &unnamed, reproduced).expect("a departure");
        assert!(
            unread.starts_with("recorded a manifest that reads as "),
            "{unread}"
        );
    }

    #[test]
    fn the_next_generation_loads_report_one_line_a_history_and_root_and_no_failure() {
        let mut declared = Vec::new();
        let ended = next_generation_loads(|line| declared.push(line));
        assert_eq!(ended, Ok(()));
        let lines = [
            "root 1: wl6-next-generation-load-refused",
            "root 1: wl6-same-generation-probe-restored",
            "root 1: wl6-next-generation-judged-restored",
            "root 2: wl6-next-generation-load-refused",
            "root 2: wl6-same-generation-probe-restored",
            "root 2: wl6-next-generation-judged-restored",
            "root 4302617955180736441: wl6-next-generation-load-refused",
            "root 4302617955180736441: wl6-same-generation-probe-restored",
            "root 4302617955180736441: wl6-next-generation-judged-restored",
        ];
        let lines = lines.map(|run| format!("warm-loads: wl6: {run} ended as declared"));
        assert_eq!(declared[..9], lines);
        let closing = "warm-loads: wl6: 3 histories on 3 roots, each as declared";
        assert_eq!(declared[9..], [closing]);
    }

    #[test]
    fn a_faulted_run_ends_the_report_in_its_line_and_withholds_the_closing_line() {
        let faulted = |history: &History, root: u64| {
            let faulted = root == ROOTS[1] && history.name == NEXT_GENERATION_LOADS[0];
            faulted.then(|| String::from("ended other than declared"))
        };
        let mut declared = Vec::new();
        let ended = reported(faulted, |line| declared.push(line));
        let run = "warm-loads: wl6: root 2: wl6-next-generation-load-refused";
        assert_eq!(ended, Err(format!("{run} ended other than declared")));
        assert_eq!(declared.len(), 8, "{declared:?}");
        for line in &declared {
            assert!(!line.starts_with(run), "{line}");
            assert!(line.ends_with(" ended as declared"), "{line}");
        }
    }

    #[test]
    fn a_panicking_run_is_reported_beside_the_run_that_failed_before_it() {
        let faulted = |history: &History, root: u64| {
            let case = history.name == NEXT_GENERATION_LOADS[0];
            assert!(!case || root != ROOTS[1], "a planted panic");
            (case && root == ROOTS[0]).then(|| String::from("ended other than declared"))
        };
        let mut declared = Vec::new();
        let ended = reported(faulted, |line| declared.push(line)).expect_err("two failed runs");
        let lines: Vec<&str> = ended.lines().collect();
        let run = "wl6-next-generation-load-refused";
        let first = format!("warm-loads: wl6: root 1: {run} ended other than declared");
        let second = format!("warm-loads: wl6: root 2: {run} panicked at ");
        assert_eq!(lines.len(), 2, "{ended}");
        assert_eq!(lines[0], first);
        assert!(lines[1].starts_with(&second), "{ended}");
        assert!(lines[1].contains(file!()), "{ended}");
        assert!(lines[1].ends_with(": a planted panic"), "{ended}");
        assert_eq!(declared.len(), 7, "{declared:?}");
        for line in &declared {
            assert!(line.ends_with(" ended as declared"), "{line}");
        }
    }

    /// The family lists each named control once, and each declares its rule
    /// and a premise its run marks before the failure. Each control records
    /// exactly its declared failure under each pinned root. Every other
    /// history of the family declares a pass.
    #[test]
    fn every_warm_load_control_fails_through_its_named_check() {
        let lost = Expect::Violation(Obligation::Restart, LOST);
        let controls = [
            ("wl1-drain-unmarked-pass-lost", lost),
            ("wl1-without-pass-judged-unrestored", lost),
            ("wl2-join-unmarked-fill-lost", lost),
            ("wl2-before-pass-judged-unrestored", lost),
            ("wl3-wide-tenure-loaded-capped", lost),
            ("wl5-burst-reversed-lost", lost),
            (
                "wl4-clock-stepped-back-unserved",
                Expect::Violation(Obligation::Restart, NEVER_SERVED),
            ),
            (
                "wl4-clock-stepped-back-look-up-waited",
                Expect::Violation(Obligation::Bytes, UNCHECKED_RECORD),
            ),
            (
                "wl6-next-generation-judged-restored",
                Expect::Violation(Obligation::History, UNNAMED),
            ),
            (
                "wl7-covered-live-entry-judged-restored",
                Expect::Violation(
                    Obligation::History,
                    "a recorded restore of a covered version",
                ),
            ),
        ];
        for (name, _) in controls {
            let listed = WARM_LOADS.iter().filter(|history| history.name == name);
            assert_eq!(listed.count(), 1, "{name} is listed once");
        }
        for history in &WARM_LOADS {
            let name = history.name;
            let Some((_, declared)) = controls.iter().find(|control| control.0 == name) else {
                assert_eq!(history.expect, Expect::Pass, "{name}");
                continue;
            };
            assert_eq!(history.expect, *declared, "{name}");
            assert!(!history.premise.is_empty(), "{name} declares its premise");
            for root in ROOTS {
                assert_eq!(
                    first_failure(name, root),
                    history.expect.failure(),
                    "{name} at {root}"
                );
            }
        }
    }

    /// Refuses the device's next submit and runs `fill_2`, whose receive
    /// takes the whole body and leaves its one segment staged. The run's
    /// ending judges what the step made of the kept fill.
    fn fill_2_refused(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        refuse_next(world);
        fill_2(world, now)
    }

    /// The warm load's one-step fill ends the run unsuccessful under
    /// `FILL_SUBMITTED` when a refused submit left its segment staged: the
    /// next step waits on the fill's write, and nothing offers the kept
    /// fill an input, so the run would wait to a limit.
    #[test]
    fn a_key_fill_that_left_a_segment_staged_ends_the_run_unsuccessful() {
        const REFUSED: [Step; 4] = [
            step("arm", always, arm_warm),
            step("fill-2", always, fill_2_refused),
            step("publish-2", fill_written, publish_2),
            JUDGE,
        ];
        static FILL_2_OVER_A_STAGED_SEGMENT: History = warm_load(
            "wl1-fill-2-a-submit-refused",
            &REFUSED,
            &[ADMITTED, KEY_2],
            Expect::Unsuccessful(FILL_SUBMITTED),
        );
        ends_as_it_declares(&FILL_2_OVER_A_STAGED_SEGMENT);
    }

    /// A clocked relaunch holds the successor storage at its load's
    /// monotonic sample: the relaunch's turn and every later owner turn arm
    /// that tick and leave the platform's last sample at it, and each
    /// earlier turn arms its own time's tick.
    #[test]
    fn a_clocked_relaunch_holds_every_later_turn_at_the_loads_monotonic_sample() {
        for name in [
            "wl4-expired-then-alive-served",
            "wl4-clock-stepped-back-unserved",
        ] {
            let (profile, plan, goal) = named(name, ROOTS[0]).expect(name);
            let chooser = profile.recorder(&sites_for(&plan));
            let (ran, _, _) = mixed_run(chooser, &profile, plan, goal, LIMITS, &mut ());
            let held = Some(SUCCESSOR_TICK);
            let relaunch = ran.clocks.iter().position(|clock| clock.last == held);
            let relaunch = relaunch.expect("a turn sampled the second load's tick");
            assert!(relaunch > 0, "{name}: the first tenure sampled its clock");
            for clock in &ran.clocks[..relaunch] {
                assert_eq!(clock.projection, ticks(clock.now), "{name}: {clock:?}");
            }
            let later = &ran.clocks[relaunch..];
            assert!(
                later.len() > 1,
                "{name}: an owner turn follows the relaunch"
            );
            for clock in later {
                assert_eq!(
                    (clock.projection, clock.last),
                    (SUCCESSOR_TICK, held),
                    "{name}: {clock:?}"
                );
            }
        }
    }

    /// Each history of the family ends as it declares under each pinned
    /// root, and its bundle replays equal; a history that declares a pass
    /// also fires its bundle's required checks.
    /// The case runs every pair before it fails and names each pair that
    /// departed with its ending and each pair whose run panicked, so a tree
    /// that changes the endings of two histories shows both.
    #[test]
    fn every_warm_load_history_ends_as_declared_under_pinned_roots() {
        let mut departed = Vec::new();
        for history in &WARM_LOADS {
            for root in ROOTS {
                let run = format!("{} at {root}", history.name);
                match crate::sim::unwind::caught(|| fault(history, root)) {
                    Ok(None) => {}
                    Ok(Some(fault)) => departed.push(format!("{run} {fault}")),
                    Err(panic) => departed.push(format!("{run} panicked at {panic}")),
                }
            }
        }
        assert!(departed.is_empty(), "{}", departed.join("\n"));
    }

    /// Whether a run of the profile `warm-covered-entry` under `root` took
    /// that root, ran the script of `wl7-covered-live-entry-omitted` under
    /// its witnesses and completed that script's last step, which holds every
    /// witness against the run's marks. A bundle's manifest records the root
    /// asked for and its configuration the profile's own root, and no record
    /// of a bundle holds a mark by itself.
    fn judged_the_covered_entry(settled: &Settled, root: u64) -> bool {
        let family = listed("wl7-covered-live-entry-omitted");
        let (profile, plan) = (&settled.profile, &settled.plan);
        let last = family.script.len() as u32 - 1;
        let mut reached = settled.reached.iter().flatten();
        (profile.name, profile.root) == (COVERED_ENTRY.name, root)
            && std::ptr::eq(plan.script, family.script)
            && plan.witnesses == family.witnesses
            && reached.any(|turn| completed_step(&turn.event, turn.outcome) == Some(last))
    }

    /// The profile `warm-covered-entry` passes with every witness marked on
    /// the family's pinned roots and on roots 3 to 16: each run is one that
    /// [`judged_the_covered_entry`], ends as declared, complete with its
    /// required checks, and its bundle replays equal. The case runs every
    /// root before it fails and names each that departed or panicked.
    #[test]
    fn every_root_of_the_covered_entry_profile_omits_the_entry_and_serves_the_other_key() {
        let mut departed = Vec::new();
        for root in ROOTS.into_iter().chain(3..=16) {
            let judged = || {
                let (settled, loaded, bytes) = ran_settled(COVERED_ENTRY.name, root);
                let settled = settled.expect("a mixed run settles");
                let first = settled.first.clone();
                let replayed = || replay(&bytes).map(|replayed| replayed.0);
                let departure = departure((&COVERED_ENTRY, root), first, &loaded, replayed);
                let short = || String::from("ran short of the family's script");
                departure.or_else(|| (!judged_the_covered_entry(&settled, root)).then(short))
            };
            match crate::sim::unwind::caught(judged) {
                Ok(None) => {}
                Ok(Some(fault)) => departed.push(format!("root {root} {fault}")),
                Err(panic) => departed.push(format!("root {root} panicked at {panic}")),
            }
        }
        assert!(departed.is_empty(), "{}", departed.join("\n"));
    }

    mod planted;
}
